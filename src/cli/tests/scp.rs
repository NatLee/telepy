//! `telepy scp` 自己傳檔（`src/xfer/`）：編好的 `telepy` 在真的虛擬終端機裡，對一個假的 Telepy 伺服器與一個替身 `ssh`
//! （放在 PATH 最前面，「登入」之後就跑系統的 `sftp-server`）。同一件事再叫系統的 `scp` 做一次，兩邊的檔案樹要一樣。
//! `telepy scp` copying by itself (`src/xfer/`): the built `telepy` in a real pseudo-terminal, against a fake Telepy
//! server and a stand-in `ssh` (first on PATH; once "signed in" it runs the system's `sftp-server`). The system's `scp`
//! does the same thing again, and both must leave the same files.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

/// 系統的 sftp-server；沒有就測不了。/ The system's sftp-server; without one there is nothing to test against.
fn sftp_server() -> &'static str {
    ["/usr/libexec/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/libexec/openssh/sftp-server", "/usr/lib/ssh/sftp-server"].into_iter().find(|p| Path::new(p).exists()).expect("no sftp-server on this computer")
}

/// 替身 `ssh`。`MODE`：空的 = 照常；`ask` = 先在終端機問密碼；`nosftp` = 裝置沒有 SFTP（但收得到指令）；`refused` = 登不進去；`old` = 沒有新擴充功能的 SFTP；
/// `short` = 一次最多給 100000 個位元組的 SFTP（說的卻比較多，Windows 的就是這樣），每次被要多少記在 `asked`；
/// `stall` = 收了 `AFTER` 個位元組之後停住，等 `go` 這個檔案出現才繼續（`gone` 出現就斷線）。
/// The stand-in `ssh`. `MODE`: empty = as usual; `ask` = asks for a password on the terminal first; `nosftp` = the device has no SFTP (but takes commands);
/// `refused` = no way in; `old` = an SFTP server without the newer extensions; `short` = one that gives at most 100000 bytes at a time (while claiming more, as Windows' does), with how much it was asked for in `asked`; `stall` = stops after `AFTER` bytes and goes on once the file `go` is there (or drops the connection when `gone` is); told to end, it complains as the real one does when its ProxyCommand went first.
const SSH: &str = r#"#!/bin/sh
echo "$*" >> "$RIG/log"
cd "$RIG/dev" || exit 255
umask 022
for last; do :; done
case "$MODE" in
old) exec SFTP -P posix-rename,statvfs,limits,expand-path ;;
refused) echo "pi@box: Permission denied (publickey)." >&2; exit 255 ;;
nosftp) if [ "$last" = sftp ]; then echo "subsystem request failed on channel 0" >&2; exit 255; fi; exec sh -c "$last" ;;
ask)
  stty -echo < /dev/tty
  trap 'stty echo < /dev/tty; trap - INT; kill -INT $$' INT
  trap 'stty echo < /dev/tty; exit 255' TERM
  printf "pi@box's password: " > /dev/tty
  read -r word < /dev/tty
  stty echo < /dev/tty
  trap - INT TERM
  echo > /dev/tty
  echo "said $word" >> "$RIG/log"
  [ "$word" = wrong ] && { echo "Permission denied, please try again." >&2; exit 255; } ;;
short)
  perl -e 'while (read(STDIN, $h, 4) == 4) {
      $n = unpack "N", $h; read(STDIN, $b, $n) == $n or exit;
      if (ord($b) == 5) {
        $len = unpack "N", substr($b, -4);
        open F, ">>$ENV{RIG}/asked"; print F "$len\n"; close F;
        substr($b, -4) = pack "N", 100000 if $len > 100000;
      }
      syswrite STDOUT, $h . $b;
    }' | SFTP
  exit ;;
stall)
  trap 'echo "client_loop: send disconnect: Broken pipe" >&2; exit 255' TERM
  perl -e '$n = $ENV{AFTER}; $at = $ENV{RIG};
    while (1) {
      if ($n <= 0 && !$gone_on) {
        open F, ">$at/reached";
        until (-e "$at/go") { kill(9, getppid), exit if -e "$at/gone"; select undef, undef, undef, 0.02 }
        $gone_on = 1;
      }
      $r = sysread STDIN, $b, ($gone_on || $n > 65536 ? 65536 : $n) or exit;
      $n -= $r; $o = 0;
      $o += (syswrite(STDOUT, $b, $r - $o, $o) || exit) while $o < $r;
    }' | SFTP
  exit ;;
esac
exec SFTP
"#;

/// 一個很小的 shell，用在 [`SSH`] 外面：telepy 被 Ctrl+Z 停住之後拿回終端機、印提示，再照 `THEN` 做：`bg`、`fg`（先 `bg`，等 `front` 出現）、`kill`。
/// A tiny shell around telepy: once Ctrl+Z stopped it, the terminal is taken back, a prompt printed, and then what `THEN` says: `bg`, `fg` (`bg` first, until `front` is there) or `kill`.
const SHELL: &str = r#"
use POSIX ":sys_wait_h";
$SIG{TTOU} = "IGNORE";
$mode = `stty -g`;
unless ($pid = fork) { POSIX::setpgid(0, 0); POSIX::tcsetpgrp(2, $$); $SIG{TTOU} = "DEFAULT"; exec @ARGV }
waitpid $pid, WUNTRACED;
POSIX::tcsetpgrp(2, getpgrp);
system "stty $mode";
syswrite STDERR, "\r\nprompt> ";
kill "TERM", $pid if $ENV{THEN} eq "kill";
kill "CONT", -$pid;
if ($ENV{THEN} eq "fg") {
  select undef, undef, undef, 0.02 until -e "$ENV{RIG}/front";
  syswrite STDERR, "\r\n";
  POSIX::tcsetpgrp(2, $pid);
}
waitpid $pid, 0;
$code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
$whose = POSIX::tcgetpgrp(2) == getpgrp ? "the shell's" : "not the shell's";
POSIX::tcsetpgrp(2, getpgrp);
print "\r\nin front: $whose\r\nleft: ", join(" ", split /\n/, `stty -a`), "\n";
exit $code;
"#;

/// 一個假的 Telepy：一條通道 `box`、帳號 `pi`。/ A fake Telepy: one tunnel `box`, account `pi`.
fn telepy_server() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let (mut stream, mut seen, mut buf) = (stream, Vec::new(), [0u8; 2048]);
                    while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(n @ 1..) => seen.extend_from_slice(&buf[..n]),
                            _ => return,
                        }
                    }
                    let path = String::from_utf8_lossy(&seen).split_whitespace().nth(1).unwrap_or("").to_string();
                    let body = if path.starts_with("/api/reverse/server/dashboard") {
                        json!({ "tunnels": [{ "id": 1, "host_friendly_name": "box", "health": "online", "reverse_port": 7001, "is_owner": true, "labels": [] }], "latency": {} })
                    } else if path.ends_with("/usernames") {
                        json!({ "usernames": [{ "id": 3, "username": "pi" }], "default_username_id": 3 })
                    } else {
                        json!({ "known_hosts": "", "server": { "alias": "telepy-ssh" }, "hosts": [{ "alias": "box-pi" }],
                            "config": "Host telepy-ssh\n    HostName 127.0.0.1\n    User telepy\nHost box-pi\n    HostName box\n    User pi\n    ProxyCommand ssh -W %h:%p telepy-ssh\n" })
                    }
                    .to_string();
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        url
    })
}

/// `here` = 這台電腦、`dev` = 裝置的家目錄。/ `here` = this computer, `dev` = the device's home.
struct Rig {
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        for d in ["here", "dev", "bin", "home"] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        let ssh = dir.path().join("bin/ssh");
        std::fs::write(&ssh, SSH.replace("SFTP", sftp_server())).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Rig { dir }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at(path)).unwrap_or_else(|e| format!("({e})"))
    }

    fn log(&self) -> String {
        self.read("log")
    }

    /// 等某個檔案出現。/ Wait for a file to appear.
    fn wait_for(&self, path: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.at(path).exists() {
            assert!(Instant::now() < end, "{path} never appeared");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn env(&self, c: &mut Command) {
        let path = format!("{}:{}", self.at("bin").display(), std::env::var("PATH").unwrap());
        c.current_dir(self.at("here")).env("PATH", path).env("RIG", self.dir.path()).env("HOME", self.at("home"));
        c.env("TELEPY_CONFIG_DIR", self.at("home/config")).env("TELEPY_SSH_DIR", self.at("home/ssh")).env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1");
        c.env("TELEPY_URL", telepy_server()).env("TELEPY_TOKEN", "tpt_test").env("TERM", "xterm-256color").env("TELEPY_LANG", "en");
        for k in ["CI", "NO_COLOR", "TELEPY_PLAIN", "TELEPY_UI", "COLORTERM", "TELEPY_TOKEN_FILE", "MODE", "AFTER", "SSH_ASKPASS"] {
            c.env_remove(k);
        }
    }

    /// 系統的 `scp`，同一個替身 `ssh`。/ The system's `scp` over the same stand-in `ssh`.
    fn scp(&self, args: &[&str]) -> std::process::Output {
        let mut c = Command::new("/bin/sh");
        self.env(&mut c);
        c.args(["-c", "umask 022; exec scp -s -q -F /dev/null -S \"$RIG/bin/ssh\" \"$@\"", "sh"]).args(args);
        c.output().unwrap()
    }

    fn telepy(&self, args: &[&str], more: &[(&str, &str)]) -> Terminal {
        self.telepy_on(args, more, "", window(100, 24))
    }

    /// `to` = 輸出要導到哪裡（給 sh 的字）。/ `to` = where its output is redirected (words for sh).
    fn telepy_on(&self, args: &[&str], more: &[(&str, &str)], to: &str, size: libc::winsize) -> Terminal {
        let mut c = Command::new("/bin/sh");
        self.env(&mut c);
        // 外面包一層有工作管理的 sh：telepy 結束後終端機還在，看得到它留下的模式；它自己一組，Ctrl+Z 才停得住它。
        // A sh with job control around it: the terminal outlives telepy, so the mode it left can be seen; and telepy is in a group of its own, which Ctrl+Z can stop.
        c.args(["-c", &format!("umask 022; set -m; trap : INT TERM HUP; \"$@\" {to}; s=$?; echo; echo \"left: $(stty -a | tr '\\n' ' ')\"; exit $s"), "sh"]);
        c.arg(env!("CARGO_BIN_EXE_telepy")).args(["scp", "--no-check"]).args(args).envs(more.iter().copied());
        Terminal::open(c, size)
    }

    /// 在 [`SHELL`] 裡面。/ Inside [`SHELL`].
    fn telepy_in_shell(&self, args: &[&str], more: &[(&str, &str)]) -> Terminal {
        let mut c = Command::new("perl");
        self.env(&mut c);
        c.args(["-e", SHELL, env!("CARGO_BIN_EXE_telepy"), "scp", "--no-check"]).args(args).envs(more.iter().copied());
        Terminal::open(c, window(100, 24))
    }

    /// 稀疏的大檔案，開頭與結尾有字。/ A large sparse file with words at its start and end.
    fn big(&self, path: &str) {
        let mut f = File::create(self.at(path)).unwrap();
        f.write_all(b"begins").unwrap();
        f.set_len(BIG - 4).unwrap();
        f.seek(SeekFrom::End(0)).unwrap();
        f.write_all(b"ends").unwrap();
    }

    fn whole(&self, path: &str) -> bool {
        std::fs::read(self.at(path)).is_ok_and(|b| b.len() as u64 == BIG && b.starts_with(b"begins") && b.ends_with(b"ends"))
    }

    /// 兩邊都沒有留下暫存檔，也沒有還在跑的 ssh。/ No temporary file on either side, and no ssh still running.
    fn nothing_left(&self) {
        for side in ["here", "dev"] {
            let left: Vec<String> = tree(&self.at(side)).into_keys().filter(|n| n.contains(".part")).collect();
            assert!(left.is_empty(), "{side}: {left:?}");
        }
        let end = Instant::now() + Duration::from_secs(5);
        let dir = self.dir.path().to_string_lossy().into_owned();
        loop {
            let ps = Command::new("ps").args(["-axo", "pid,command"]).output().unwrap();
            let left: Vec<String> = String::from_utf8_lossy(&ps.stdout).lines().filter(|l| l.contains(&dir)).map(str::to_string).collect();
            if left.is_empty() {
                return;
            }
            assert!(Instant::now() < end, "still running: {left:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// 比同時在路上的（64 個請求、一個最多 255 KB）還大。/ More than can be under way at once (64 requests of at most 255 KB).
const BIG: u64 = 40 << 20;
/// 停在 [`BIG`] 上傳到一半、下載到一半的地方（下載時裝置收到的只有一個個請求）。/ Halfway through uploading and downloading [`BIG`] (for a download all the device gets are requests).
const HALF_UP: (&str, &str) = ("AFTER", "20000000");
const HALF_DOWN: (&str, &str) = ("AFTER", "2400");

/// 一棵樹：每個東西的種類、權限、內容。/ A tree: each thing's kind, permissions and content.
fn tree(top: &Path) -> BTreeMap<String, String> {
    fn walk(top: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let (path, meta) = (e.path(), e.path().symlink_metadata().unwrap());
            let mode = meta.mode() & 0o7777;
            let said = if meta.is_symlink() {
                format!("link to {}", std::fs::read_link(&path).unwrap().display())
            } else if meta.is_dir() {
                // 讀得進去才看得到裡面。/ Only a folder that may be read shows what is in it.
                walk(top, &path, out);
                format!("folder {mode:o}")
            } else if meta.is_file() {
                format!("file {mode:o} {:?}", std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_else(|_| "?".into()))
            } else {
                "other".into()
            };
            out.insert(path.strip_prefix(top).unwrap().to_string_lossy().into_owned(), said);
        }
    }
    let mut out = BTreeMap::new();
    walk(top, top, &mut out);
    out
}

struct Terminal {
    master: Option<File>,
    slave: OwnedFd,
    child: Child,
    seen: Arc<Mutex<Vec<u8>>>,
}

/// 測試沒走到結尾時，整個工作階段收掉。/ When a test never reached its end, its whole session is ended.
impl Drop for Terminal {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            // telepy 自己一組。/ telepy is in a group of its own.
            let _ = Command::new("pkill").args(["-KILL", "-P", &self.child.id().to_string()]).status();
            // SAFETY: the child leads its own group (`setsid`) and is not waited for yet.
            unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) };
            let _ = self.child.wait();
        }
    }
}

fn window(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_col: cols, ws_row: rows, ws_xpixel: 0, ws_ypixel: 0 }
}

impl Terminal {
    fn open(mut c: Command, mut size: libc::winsize) -> Terminal {
        let (mut m, mut s) = (0, 0);
        // 一次開一個：macOS 的 openpty 不能好幾個執行緒同時叫。/ One at a time: macOS's openpty is not safe from several threads at once.
        static OPENING: Mutex<()> = Mutex::new(());
        let opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) }, 0, "{}", std::io::Error::last_os_error());
        let (master, slave) = unsafe { (File::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
        for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        drop(opening);
        let end = || Stdio::from(slave.try_clone().unwrap());
        c.stdin(end()).stdout(end()).stderr(end());
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = c.spawn().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (mut from, to) = (master.try_clone().unwrap(), seen.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                to.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Terminal { master: Some(master), slave, child, seen }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !strip(&self.text()).contains(what) {
            assert!(Instant::now() < end, "never saw {what:?} in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn press(&mut self, keys: &str) {
        self.master.as_mut().unwrap().write_all(keys.as_bytes()).unwrap();
    }

    fn telepy(&self) -> i32 {
        let found = Command::new("pgrep").args(["-P", &self.child.id().to_string()]).output().unwrap();
        String::from_utf8_lossy(&found.stdout).trim().parse().unwrap()
    }

    /// 只送給 telepy 自己。/ To telepy alone.
    fn signal(&self, sig: i32) {
        assert_eq!(unsafe { libc::kill(self.telepy(), sig) }, 0);
    }

    /// 按 Ctrl+Z，等它真的停住，再像 shell 的 `fg` 那樣叫整組繼續。/ Press Ctrl+Z, wait until it has really stopped, then let its group go on as a shell's `fg` does.
    fn stop_and_go_on(&mut self) {
        let pid = self.telepy();
        self.press("\u{1a}");
        let end = Instant::now() + Duration::from_secs(10);
        while !String::from_utf8_lossy(&Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap().stdout).starts_with('T') {
            assert!(Instant::now() < end, "Ctrl+Z did not stop it");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(unsafe { libc::kill(-pid, libc::SIGCONT) }, 0);
        std::thread::sleep(Duration::from_millis(500));
    }

    fn resize(&self, cols: u16, rows: u16) {
        let size = window(cols, rows);
        assert_eq!(unsafe { libc::ioctl(self.slave.as_raw_fd(), libc::TIOCSWINSZ, &size) }, 0);
    }

    /// 等它結束；回結束碼與印過的字。終端機模式一定要還原。/ Wait for the end; the exit code and what was printed. The terminal's mode must be back.
    fn end(mut self) -> (i32, String) {
        let end = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < end, "still running: {:?}", self.text());
            std::thread::sleep(Duration::from_millis(5));
        };
        while !self.text().contains("\r\nleft: ") {
            assert!(Instant::now() < end, "no mode in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(5));
        }
        let all = self.text();
        let (said, mode) = all.split_once("\r\nleft: ").unwrap();
        for flag in ["echo", "icanon", "isig"] {
            assert!(mode.split([' ', ';']).any(|w| w == flag), "the terminal was left without {flag}: {mode:?}");
        }
        (status.code().unwrap_or(-1), said.to_string())
    }
}

fn strip(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            it.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            out.push(c);
        }
    }
    out
}

/// 這些輸出在 `cols` 格寬的終端機上最後的樣子。`wide` = 把「━」「…」這類字畫成兩格寬的終端機（中日文環境的選項）。
/// What a terminal of `cols` cells shows in the end. `wide` = one that draws characters like "━" and "…" two cells wide (an option of Chinese and Japanese set-ups).
fn shown(output: &str, cols: usize, wide: bool) -> Vec<String> {
    let cells = |c: char| match c {
        '━' | '╸' | '─' | '…' | '·' | '→' | '✓' if wide => 2,
        '\u{2e80}'..='\u{ffdc}' => 2,
        _ => 1,
    };
    let (mut rows, mut row, mut col, mut wraps) = (vec![Vec::<(char, usize)>::new()], 0usize, 0usize, true);
    let mut it = output.chars();
    while let Some(c) = it.next() {
        match c {
            '\r' => col = 0,
            '\n' => row += 1,
            '\u{1b}' => {
                it.next();
                let mut code = String::new();
                while !code.ends_with(|c: char| c.is_ascii_alphabetic()) {
                    code.push(it.next().expect("an escape cut short"));
                }
                match code.as_str() {
                    "J" => {
                        rows.truncate(row + 1);
                        rows[row].retain(|(_, at)| *at < col);
                    }
                    "2K" => rows[row].clear(),
                    "?7l" => wraps = false,
                    "?7h" => wraps = true,
                    up if up.ends_with('A') => row = row.saturating_sub(up.trim_end_matches('A').parse().unwrap()),
                    colour => assert!(colour.ends_with('m'), "an escape this terminal doesn't know: {colour:?}"),
                }
            }
            c => {
                if col + cells(c) > cols {
                    if !wraps {
                        continue;
                    }
                    (row, col) = (row + 1, 0);
                }
                while rows.len() <= row {
                    rows.push(Vec::new());
                }
                rows[row].retain(|(_, at)| *at != col);
                rows[row].push((c, col));
                col += cells(c);
            }
        }
        while rows.len() <= row {
            rows.push(Vec::new());
        }
    }
    rows.iter_mut().for_each(|r| r.sort_by_key(|(_, at)| *at));
    rows.into_iter().map(|r| r.into_iter().map(|(c, _)| c).collect::<String>().trim_end().to_string()).filter(|l| !l.is_empty()).collect()
}

/// 進度擦掉之後留在畫面上的。/ What stays on screen once the progress is wiped.
fn left_on_screen(all: &str) -> String {
    strip(all.rsplit("\x1b[J").next().unwrap()).replace('\r', "").trim().to_string()
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// 兩邊都有的一套東西：各種權限、連結、死掉的連結、管線、有空白與括號的名稱。/ The same set of things on both sides: permissions of all kinds, links, a dead one, a pipe, a name with a blank and brackets.
fn furnish(top: &Path) {
    let w = |p: &str, text: &str, m: u32| {
        let p = top.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        mode(&p, m);
    };
    w("a.txt", "a", 0o664);
    w("b.sh", "bb", 0o775);
    w("private", "p", 0o600);
    w("readonly", "r", 0o444);
    w("sp ace[1].txt", "s", 0o644);
    w(".hid.txt", "h", 0o644);
    w("one/x", "from one", 0o644);
    w("two/x", "from two, longer", 0o600);
    w("tree/a.txt", "tree a", 0o664);
    w("tree/資料/深/b", "deep", 0o644);
    w("tree/sub/c.sh", "c", 0o755);
    w("tree/shut/r", "r", 0o444);
    w("dir/tree/a.txt", "what was there before", 0o600);
    w("dir/tree/mine", "stays", 0o640);
    // 名稱是別人取的：控制碼不能原樣印出來。/ Names are other people's: control codes in them must not be printed as they are.
    w("tree/\u{1b}]0;owned\u{7}", "esc", 0o644);
    w("tree/new\nline", "nl", 0o644);
    w("shut/x", "shut", 0o644);
    std::fs::create_dir(top.join("tree/empty")).unwrap();
    for (to, link) in [("a.txt", "tree/link"), ("sub", "tree/linkdir"), ("nowhere", "tree/dead"), ("nowhere", "tree/\u{1b}]0;owned\u{7}too"), ("a.txt", "to-a"), ("nowhere", "dangling"), ("dir", "to-dir")] {
        symlink(to, top.join(link)).unwrap();
    }
    let pipe = std::ffi::CString::new(top.join("tree/pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
    for (d, m) in [("tree/sub", 0o775), ("tree/shut", 0o555), ("tree/empty", 0o777), ("dir/tree", 0o700), ("shut", 0o555)] {
        mode(&top.join(d), m);
    }
}

/// 讓暫存資料夾刪得掉。/ So the temporary folder can be removed.
fn open_up(top: &Path) {
    let _ = Command::new("chmod").args(["-R", "u+rwx"]).arg(top).stderr(Stdio::null()).status();
}

/// 每一種寫法各做兩次，一次是系統的 `scp`、一次是 `telepy scp`：之後兩台電腦上的東西（名稱、內容、權限）與結束碼都要一樣。
/// Every way of writing it is done twice, by the system's `scp` and by `telepy scp`: what is then on both computers (names, content, permissions) and the exit code have to be the same.
#[test]
fn it_leaves_what_scp_leaves() {
    let cases: &[&[&str]] = &[
        // 上傳。/ Uploads.
        &["a.txt", "box:"],
        &["a.txt", "box:~"],
        &["b.sh", "box:new"],
        &["readonly", "box:~/new"],
        &["private", "box:dir"],
        &["a.txt", "box:to-dir"],
        &["b.sh", "box:to-a"],
        &["b.sh", "box:dangling"],
        &["b.sh", "box:private"],
        &["b.sh", "box:readonly"],
        &["b.sh", "box:shut/x"],
        &["b.sh", "box:shut/new"],
        &["-r", "tree", "box:shut"],
        &["a.txt", "box:nope/"],
        &["a.txt", "box:nope/x"],
        &["a.txt", "b.sh", "sp ace[1].txt", "box:dir"],
        &["one/x", "two/x", "box:dir"],
        &["tree", "box:new"],
        &["tree", "a.txt", "box:dir"],
        &["-r", "tree", "box:new"],
        // 唯一不一樣的：`scp` 上傳時不肯建立寫成 `new/` 的資料夾（下載時肯），我們兩邊都建立。
        // The one that differs: uploading, `scp` won't make a folder written as `new/` (downloading, it will); we make it both ways.
        // &["-r", "tree", "box:new/"],
        &["-r", "tree", "box:dir"],
        &["-r", "tree/", "box:dir"],
        &["-r", "tree/.", "box:dir"],
        &["-r", "one", "two", "a.txt", "box:dir"],
        &["-r", "one/.", "two/.", "box:dir"],
        &["-r", "one", "box:a.txt"],
        // 下載。/ Downloads.
        &["box:a.txt", "."],
        &["box:~/b.sh", "new"],
        &["box:readonly", "new"],
        &["box:private", "dir"],
        &["box:b.sh", "to-a"],
        &["box:b.sh", "dangling"],
        &["box:b.sh", "private"],
        &["box:b.sh", "readonly"],
        &["box:b.sh", "shut/x"],
        &["box:b.sh", "shut/new"],
        &["-r", "box:tree", "shut"],
        &["box:a.txt", "nope/x"],
        &["box:nothing", "new"],
        &["box:*.txt", "dir"],
        &["box:.h*", "dir"],
        &["box:[ab]*", "dir"],
        &["box:t*/s*/c.sh", "dir"],
        &["box:sp ace\\[1\\].txt", "dir"],
        &["box:sp ace[1].txt", "dir"],
        &["box:none*", "dir"],
        &["box:one/x", "box:two/x", "dir"],
        &["box:tree", "new"],
        &["-r", "box:tree", "new"],
        &["-r", "box:tree", "new/"],
        &["-r", "box:tree", "dir"],
        &["-r", "box:tree/", "dir"],
        &["-r", "box:tree/.", "dir"],
        &["-r", "box:one", "box:two", "dir"],
        &["-r", "box:one", "a.txt"],
    ];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(args) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (theirs, ours) = (Rig::new(), Rig::new());
                    for rig in [&theirs, &ours] {
                        furnish(&rig.at("here"));
                        furnish(&rig.at("dev"));
                    }
                    let scp = theirs.scp(args);
                    let (code, said) = ours.telepy(args, &[]).end();
                    let mut bad = Vec::new();
                    // 連線之前就停的，`scp` 是 255；我們的 255 只留給連線。/ Where it stops before connecting `scp` says 255; ours is kept for the connection.
                    if code != scp.status.code().map_or(-1, |c| if c == 255 { 1 } else { c }) {
                        bad.push(format!("exit {code}, scp {:?}", scp.status.code()));
                    }
                    if said.contains("]0;owned\u{7}") {
                        bad.push("a control code out of a name was printed".into());
                    }
                    for side in ["here", "dev"] {
                        let (want, got) = (tree(&theirs.at(side)), tree(&ours.at(side)));
                        for name in want.keys().chain(got.keys()).collect::<std::collections::BTreeSet<_>>() {
                            if want.get(name) != got.get(name) {
                                bad.push(format!("{side}/{name}: {:?}, scp {:?}", got.get(name), want.get(name)));
                            }
                        }
                        open_up(&theirs.at(side));
                        open_up(&ours.at(side));
                    }
                    if !bad.is_empty() {
                        wrong.lock().unwrap().push(format!("{args:?}\n  {}\n  said: {}\n  scp said: {}", bad.join("\n  "), left_on_screen(&said), String::from_utf8_lossy(&scp.stderr)));
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// 傳到一半被停掉（Ctrl+C、關掉終端機、`kill`）：原本的檔案一字不差、沒有暫存檔留下、那句話是真的、結束碼是那個訊號的。
/// Stopped halfway (Ctrl+C, the terminal closed, `kill`): the old file is as it was, no temporary file stays, what is said is true, and the exit code is that signal's.
#[test]
fn a_stop_leaves_everything_as_it_was() {
    for (stop, code) in [(libc::SIGINT, 130), (libc::SIGHUP, 129), (libc::SIGTERM, 143)] {
        for up in [true, false] {
            for many in [false, true] {
                let rig = Rig::new();
                let (from, to, target) = if up { ("here", "dev", "box:") } else { ("dev", "here", ".") };
                rig.big(&format!("{from}/big"));
                std::fs::write(rig.at(&format!("{to}/big")), "the old one").unwrap();
                let mut names = vec!["big"];
                if many {
                    for small in ["one", "two"] {
                        std::fs::write(rig.at(&format!("{from}/{small}")), small).unwrap();
                        names.push(small);
                    }
                }
                let args: Vec<String> = names.iter().map(|n| if up { n.to_string() } else { format!("box:{n}") }).chain([target.to_string()]).collect();
                let mut t = rig.telepy(&args.iter().map(String::as_str).collect::<Vec<_>>(), &[("MODE", "stall"), if up { HALF_UP } else { HALF_DOWN }]);
                rig.wait_for("reached");
                t.wait_for("%");
                if stop == libc::SIGINT { t.press("\u{3}") } else { t.signal(stop) }
                std::thread::sleep(Duration::from_millis(100));
                File::create(rig.at("go")).unwrap();
                let (got, said) = t.end();
                assert!(!said.contains("client_loop"), "signal {stop}, up {up}, many {many}: {said:?}");
                // sh 自己會再說一句「Hangup: 1」。/ sh adds a "Hangup: 1" of its own.
                let said = left_on_screen(&said).lines().next().unwrap_or_default().to_string();
                let what = format!("signal {stop}, up {up}, many {many}: {said}");
                assert_eq!(got, code, "{what}");
                assert_eq!(rig.read(&format!("{to}/big")), "the old one", "{what}");
                let there = ["one", "two"].iter().filter(|n| rig.at(&format!("{to}/{n}")).exists()).count();
                let true_words = match (many, there) {
                    (false, _) => "Stopped. The file was not copied.".to_string(),
                    (true, 0) => "Stopped. Nothing was copied.".to_string(),
                    (true, n) => format!("Stopped. {n} of 3 files were copied; the others were not changed."),
                };
                assert_eq!(said, format!("- {true_words}"), "{what}");
                rig.nothing_left();
            }
        }
    }
}

/// 問密碼的時候終端機是 ssh 的：Ctrl+C、Ctrl+Z、`kill` 都不會讓回顯留在關掉的樣子，也不會變成一次登入失敗。
/// While a password is asked for the terminal is ssh's: Ctrl+C, Ctrl+Z and `kill` never leave the echo off, nor turn into a failed sign-in.
#[test]
fn the_password_prompt_belongs_to_ssh() {
    let ask = || {
        let rig = Rig::new();
        std::fs::write(rig.at("here/a"), "a").unwrap();
        let t = rig.telepy(&["a", "box:"], &[("MODE", "ask")]);
        t.wait_for("password: ");
        (rig, t)
    };
    for (stop, code) in [(libc::SIGINT, 130), (libc::SIGTERM, 143), (libc::SIGHUP, 129)] {
        let (rig, mut t) = ask();
        if stop == libc::SIGINT { t.press("\u{3}") } else { t.signal(stop) }
        let (got, said) = t.end();
        assert_eq!(got, code, "{said}");
        assert!(!rig.log().contains("said"), "an answer was sent: {}", rig.log());
        assert!(!rig.at("dev/a").exists());
        rig.nothing_left();
    }
    let (rig, mut t) = ask();
    t.press("right\n");
    let (code, said) = t.end();
    assert_eq!((code, rig.read("dev/a").as_str()), (0, "a"), "{said}");
    assert!(rig.log().contains("said right"));

    let (rig, mut t) = ask();
    t.press("wrong\n");
    let (code, said) = t.end();
    assert_eq!(code, 255);
    assert!(strip(&said).trim_end().ends_with("Permission denied, please try again."), "ssh said why, nothing is added: {said:?}");
    rig.nothing_left();

    let (rig, mut t) = ask();
    t.stop_and_go_on();
    t.press("right\n");
    let (code, said) = t.end();
    assert_eq!((code, rig.read("dev/a").as_str()), (0, "a"), "{said}");
}

/// 傳到一半：按 Ctrl+Z 再 `fg`、視窗變窄、沒有資料進來，都照樣傳完，畫面上只剩結果那一行。
/// Halfway: Ctrl+Z and `fg`, a window that gets narrow, no data coming; it still finishes and only the line with the result stays.
#[test]
fn it_goes_on_after_ctrl_z_and_says_when_nothing_moves() {
    let rig = Rig::new();
    rig.big("here/big");
    let mut t = rig.telepy(&["big", "box:"], &[("MODE", "stall"), HALF_UP]);
    rig.wait_for("reached");
    t.wait_for("no data for 3 s");
    t.stop_and_go_on();
    t.resize(30, 24);
    let before = t.text().len();
    std::thread::sleep(Duration::from_millis(600));
    let drawn = strip(&t.text()[before..]);
    let widest = drawn.split('\r').map(|l| l.trim_end().chars().count()).max().unwrap();
    assert!(drawn.contains("big") && widest < 30, "{widest}: {drawn:?}");
    File::create(rig.at("go")).unwrap();
    let (code, said) = t.end();
    assert_eq!(code, 0, "{said}");
    let said = left_on_screen(&said);
    assert!(said.starts_with("✓ big → box:~/big (") && !said.contains('%'), "{said}");
    assert!(rig.whole("dev/big"));
    rig.nothing_left();
}

/// Ctrl+Z 之後不是回到前景：`bg` 的時候畫面是 shell 的，一個字都不畫、也不擦；`fg` 回來再畫；在密碼提示停住之後 `kill`，終端機留給 shell。
/// Ctrl+Z, and then not straight back: after `bg` the screen is the shell's, nothing is drawn or wiped; after `fg` it is drawn again; `kill` after a stop at the password prompt leaves the terminal to the shell.
#[test]
fn in_the_background_the_screen_is_the_shells() {
    for then in ["bg", "fg"] {
        let rig = Rig::new();
        rig.big("here/big");
        std::fs::write(rig.at("here/small"), "small").unwrap();
        let mut t = rig.telepy_in_shell(&["big", "small", "box:"], &[("MODE", "stall"), HALF_UP, ("THEN", then)]);
        rig.wait_for("reached");
        t.wait_for("%");
        t.press("\u{1a}");
        t.wait_for("prompt> ");
        std::thread::sleep(Duration::from_millis(800));
        let after = |t: &Terminal| t.text().split_once("prompt> ").unwrap().1.to_string();
        assert_eq!(after(&t), "", "{then}: something was drawn over the prompt");
        if then == "fg" {
            File::create(rig.at("front")).unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            while !after(&t).contains('%') {
                assert!(Instant::now() < end, "not drawn again: {:?}", after(&t));
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        File::create(rig.at("go")).unwrap();
        let (code, said) = t.end();
        assert_eq!(code, 0, "{said}");
        let said = said.split_once("prompt> ").unwrap().1;
        assert!(then == "fg" || !said.contains("\u{1b}[J"), "{said:?}");
        let stays = shown(said, 100, false);
        assert!(stays[0].starts_with("✓ 2 items → box:~ (2 files, ") && !stays.iter().any(|l| l.contains('%')), "{then}: {stays:#?}");
        assert!(rig.whole("dev/big"));
        rig.nothing_left();
    }
    let rig = Rig::new();
    std::fs::write(rig.at("here/a"), "a").unwrap();
    let mut t = rig.telepy_in_shell(&["a", "box:"], &[("MODE", "ask"), ("THEN", "kill")]);
    t.wait_for("password: ");
    t.press("\u{1a}");
    t.wait_for("prompt> ");
    let (code, said) = t.end();
    assert!(code == 143 && said.contains("in front: the shell's"), "{code} {said:?}");
    rig.nothing_left();
}

/// 傳很多小檔案時在各種時候斷線：每一次都會結束（函式庫在斷線那一刻之後收到的請求，不會有回答）。
/// The connection drops at all sorts of moments among many small files: it ends every time (the library never answers a request it gets just after the drop).
#[test]
fn a_connection_dropped_at_any_moment_ends_it() {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= 48 {
                    return;
                }
                let up = i % 2 == 0;
                let rig = Rig::new();
                let from = rig.at(if up { "here/many" } else { "dev/many" });
                std::fs::create_dir(&from).unwrap();
                for n in 0..200 {
                    std::fs::write(from.join(format!("f{n}")), vec![b'x'; 200]).unwrap();
                }
                File::create(rig.at("gone")).unwrap();
                let args: [&str; 3] = if up { ["-r", "many", "box:"] } else { ["-r", "box:many", "."] };
                // 下載整個送出去的請求大約 19 KB。/ The requests of the whole download come to about 19 KB.
                let after = (1500 + i * 350).to_string();
                let (code, said) = rig.telepy(&args, &[("MODE", "stall"), ("AFTER", &after)]).end();
                assert_eq!(code, 255, "{up} {after}: {said}");
                assert!(said.contains("The connection to the device was lost."), "{up} {after}: {said}");
            });
        }
    });
}

/// 傳到一半斷線：這台電腦上不留暫存檔；裝置上那個刪不到了，就說它在哪裡。/ The connection drops halfway: no temporary file stays here; the one on the device is out of reach, so where it is gets said.
#[test]
fn a_dropped_connection_is_said() {
    for up in [true, false] {
        let rig = Rig::new();
        let (from, to) = if up { ("here", "dev") } else { ("dev", "here") };
        rig.big(&format!("{from}/big"));
        std::fs::write(rig.at(&format!("{to}/big")), "the old one").unwrap();
        let args: [&str; 2] = if up { ["big", "box:"] } else { ["box:big", "."] };
        let t = rig.telepy(&args, &[("MODE", "stall"), if up { HALF_UP } else { HALF_DOWN }]);
        rig.wait_for("reached");
        File::create(rig.at("gone")).unwrap();
        let (code, said) = t.end();
        let said = left_on_screen(&said);
        assert_eq!(code, 255, "{said}");
        assert!(said.starts_with("✗ The connection to the device was lost. The file was not copied."), "{said}");
        assert_eq!(rig.read(&format!("{to}/big")), "the old one");
        let left: Vec<String> = tree(&rig.at(to)).into_keys().filter(|n| n.contains(".part")).collect();
        if up {
            assert_eq!(left.len(), 1);
            assert!(said.contains(&format!("A temporary file may still be there: ~/{}", left[0])), "{said}");
        } else {
            assert!(left.is_empty() && !said.contains("temporary"), "{left:?} {said}");
        }
    }
}

/// 數好之後才變的來源：不見的那個算失敗、其餘照傳；變長的以讀到的為準。/ Sources that change after they were counted: one that is gone fails and the rest go on; one that grew is copied as it is read.
#[test]
fn sources_that_change_meanwhile() {
    let rig = Rig::new();
    let names: Vec<String> = (0..20).map(|i| format!("f{i:02}")).collect();
    std::fs::create_dir(rig.at("here/many")).unwrap();
    for n in &names {
        std::fs::write(rig.at("here/many").join(n), n).unwrap();
    }
    let t = rig.telepy(&["-r", "many", "box:"], &[("MODE", "stall"), ("AFTER", "12")]);
    rig.wait_for("reached");
    std::fs::remove_file(rig.at("here/many/f19")).unwrap();
    std::fs::write(rig.at("here/many/f18"), "longer than it was").unwrap();
    File::create(rig.at("go")).unwrap();
    let (code, said) = t.end();
    let said = left_on_screen(&said);
    assert_eq!(code, 1, "{said}");
    assert!(said.starts_with("! many → box:~/many (19 of 20 files, ") && said.contains("f19  it is not there"), "{said}");
    assert_eq!((rig.read("dev/many/f18").as_str(), rig.at("dev/many/f19").exists()), ("longer than it was", false));
    rig.nothing_left();
}

/// 不是給人看的、或 telepy 自己做不來的，照舊交給系統的 `scp`，參數一字不差；裝置沒有 SFTP 時說一聲，再請它用舊協定傳。
/// What nobody watches, or telepy can't do by itself, goes to the system's `scp` as before, its arguments to the letter; for a device without SFTP that is said, and `scp`'s older protocol copies.
#[test]
fn everything_else_is_still_the_systems_scp() {
    let stand_in = |rig: &Rig, then: &str| {
        let scp = rig.at("bin/scp");
        std::fs::write(&scp, format!("#!/bin/sh\necho \"scp $*\" >> \"$RIG/log\"\n{then}\n")).unwrap();
        mode(&scp, 0o755);
    };
    for (args, want) in [
        (vec!["--plain", "a", "box:"], "scp -F CONF a box-pi:"),
        (vec!["--ssh-opt=-p", "a", "box:~/x y"], "scp -F CONF -p a box-pi:~/x y"),
        (vec!["-r", "--ssh-opt=-l100", "box:tree", "."], "scp -F CONF -l100 -r box-pi:tree ."),
    ] {
        let rig = Rig::new();
        stand_in(&rig, "");
        let (code, said) = rig.telepy(&args, &[]).end();
        let conf = std::fs::read_dir(rig.at("home/ssh")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".conf")).unwrap().path();
        assert_eq!((code, rig.log().trim()), (0, want.replace("CONF", &conf.display().to_string()).as_str()), "{said}");
    }
    // 接到管線。/ Into a pipe.
    let rig = Rig::new();
    stand_in(&rig, "");
    let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
    rig.env(&mut c);
    let out = c.args(["scp", "--no-check", "a", "box:"]).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert!(rig.log().starts_with("scp -F ") && !rig.log().contains("sftp"), "{}", rig.log());

    let rig = Rig::new();
    stand_in(&rig, "exec /usr/bin/scp -S \"$RIG/bin/ssh\" \"$@\"");
    std::fs::write(rig.at("here/a"), "by the older protocol").unwrap();
    let (code, said) = rig.telepy(&["a", "box:b"], &[("MODE", "nosftp")]).end();
    assert_eq!((code, rig.read("dev/b").as_str()), (0, "by the older protocol"), "{said}");
    assert!(strip(&said).contains("! This device has no SFTP, so the system's scp copies with its older protocol."), "{said}");
    let (code, said) = rig.telepy(&["a", "box:x;touch y"], &[("MODE", "nosftp")]).end();
    assert_eq!((code, rig.at("dev/y").exists()), (1, false), "{said}");

    // 登不進去：只有 ssh 自己說的，結束碼也是它的。/ No way in: only what ssh says, and its exit code.
    let (code, said) = rig.telepy(&["a", "box:"], &[("MODE", "refused")]).end();
    assert_eq!((code, strip(&said).trim()), (255, "pi@box: Permission denied (publickey)."));
}

/// 終端機做不到的，不硬畫：不吃控制碼、不是 UTF-8、輸出有一條不是它的，照舊是系統的 `scp`。
/// Nothing is drawn that a terminal can't show: one without control codes or not in UTF-8, or that gets only one of the two outputs, has the system's `scp` as before.
#[test]
fn a_terminal_that_cannot_show_it_gets_the_systems_scp() {
    for (more, to) in [
        ([("TERM", "dumb")], ""),
        ([("TERM", "")], ""),
        ([("LC_ALL", "zh_TW.Big5")], ""),
        ([("TERM", "xterm")], "> out"),
        ([("TERM", "xterm")], "2> out"),
        ([("TERM", "xterm")], "< /dev/null > out 2>&1"),
    ] {
        let rig = Rig::new();
        let scp = rig.at("bin/scp");
        std::fs::write(&scp, "#!/bin/sh\necho \"scp $*\" >> \"$RIG/log\"\n").unwrap();
        mode(&scp, 0o755);
        std::fs::write(rig.at("here/a"), "a").unwrap();
        let (code, said) = rig.telepy_on(&["a", "box:"], &more, to, window(100, 24)).end();
        assert_eq!((code, said.trim()), (0, ""), "{more:?} {to}");
        assert!(rig.log().starts_with("scp -F ") && !rig.log().contains("sftp"), "{more:?} {to}: {}", rig.log());
    }
}

/// 各種終端機上，傳的時候最多兩行、傳完只剩結果那一行：一般的、把「━」畫成兩格寬的、很窄的、量不到大小的、字型缺字的主控台。
/// On every kind of terminal there are two lines at most during the copy and only the result after it: an ordinary one, one that draws "━" two cells wide, a narrow one, one whose size can't be told, a console whose font lacks characters.
#[test]
fn the_picture_is_wiped_on_every_kind_of_terminal() {
    for (term, size, two_lines, ascii) in [
        ("xterm-256color", window(100, 24), true, false),
        ("xterm-256color", window(80, 24), true, false),
        ("xterm-256color", window(40, 24), true, false),
        ("xterm-256color", window(12, 24), true, false),
        ("xterm-256color", window(80, 3), false, false),
        ("xterm-256color", window(0, 0), false, false),
        ("linux", window(80, 25), true, true),
    ] {
        let rig = Rig::new();
        std::fs::create_dir(rig.at("here/照片")).unwrap();
        rig.big("here/照片/去年夏天在北海道拍的照片.jpg");
        std::fs::write(rig.at("here/照片/a"), "a").unwrap();
        let t = rig.telepy_on(&["-r", "照片", "box:"], &[("MODE", "stall"), HALF_UP, ("TERM", term)], "", size);
        rig.wait_for("reached");
        std::thread::sleep(Duration::from_millis(700));
        let halfway = t.text();
        File::create(rig.at("go")).unwrap();
        let (code, said) = t.end();
        assert_eq!(code, 0, "{said}");
        let cols = if size.ws_col == 0 { 80 } else { usize::from(size.ws_col) };
        for wide in [false, true] {
            let what = format!("{term} {cols}x{} wide {wide}", size.ws_row);
            let now = shown(&halfway, cols, wide);
            assert_eq!(now.len(), if two_lines { 2 } else { 1 }, "{what}: {now:#?}");
            let after = shown(&said, cols, wide);
            assert!(after[0].starts_with("✓ 照片") && !after.iter().any(|l| l.contains('%') || l.contains("/ 2")), "{what}: {after:#?}");
        }
        let drawn = strip(&halfway);
        assert_eq!(drawn.contains('━') || drawn.contains('⠋'), !ascii, "{term}: {drawn}");
        assert!(two_lines || !halfway.contains("\u{1b}[1A"));
    }
}

/// 裝置一次給的比它說的少：內容照樣完整，而且之後就照它給得出的大小要，不會每一塊都多跑幾趟。
/// A device that gives less at a time than it says: the content is whole all the same, and from then on it is asked for what it gives, without extra round trips for every piece.
#[test]
fn a_device_that_gives_less_than_it_says() {
    let rig = Rig::new();
    rig.big("dev/big");
    std::fs::write(rig.at("dev/small"), "small").unwrap();
    let (code, said) = rig.telepy(&["box:big", "box:small", "."], &[("MODE", "short")]).end();
    assert_eq!((code, rig.read("here/small").as_str()), (0, "small"), "{said}");
    assert!(rig.whole("here/big"));
    let asked: Vec<u32> = rig.read("asked").lines().map(|l| l.parse().unwrap()).collect();
    // 兩個檔案同時走，先問哪一個不一定。/ Both files go at once, and either may be asked for first.
    assert!(asked.iter().any(|len| *len > 100_000) && asked[asked.len() - 100..].iter().all(|len| *len <= 100_000), "{asked:?}");
    rig.nothing_left();
}

/// 裝置的 SFTP 很舊：照樣傳得好；不能換掉已有的檔案時直接寫進去，被停掉就說那個檔案不完整。
/// A device with an old SFTP still gets everything; where a file that is there can't be replaced it is written into, and a stop then says it is incomplete.
#[test]
fn a_device_with_an_old_sftp() {
    let rig = Rig::new();
    furnish(&rig.at("here"));
    for (args, there, want) in [
        (vec!["a.txt", "box:"], "dev/a.txt", "a"),
        (vec!["b.sh", "box:~/a.txt"], "dev/a.txt", "bb"),
        (vec!["-r", "tree/sub", "box:"], "dev/sub/c.sh", "c"),
        (vec!["-r", "tree/sub", "box:"], "dev/sub/c.sh", "c"),
        (vec!["box:~/a.txt", "back"], "here/back", "bb"),
        (vec!["-r", "box:s*", "dir"], "here/dir/sub/c.sh", "c"),
    ] {
        let (code, said) = rig.telepy(&args, &[("MODE", "old")]).end();
        assert_eq!((code, rig.read(there).as_str()), (0, want), "{args:?}: {said}");
    }
    rig.nothing_left();
    open_up(&rig.at("here"));
}
