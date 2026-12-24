//! 終端機測試共用的：編好的 `telepy` 在真的虛擬終端機裡，對一個假的 Telepy 伺服器與一個替身 `ssh`（放在 PATH 最前面，「登入」之後
//! 跑系統的 `sftp-server`，或那個指令）。用在 `scp.rs`、`rsync.rs` 與 `cp.rs`。
//! What the terminal tests share: the built `telepy` in a real pseudo-terminal, against a fake Telepy server and a stand-in
//! `ssh` (first on PATH; once "signed in" it runs the system's `sftp-server`, or the command). Used by `scp.rs`, `rsync.rs` and `cp.rs`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

/// 系統的 sftp-server；沒有就測不了。/ The system's sftp-server; without one there is nothing to test against.
pub fn sftp_server() -> &'static str {
    ["/usr/libexec/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/libexec/openssh/sftp-server", "/usr/lib/ssh/sftp-server"].into_iter().find(|p| Path::new(p).exists()).expect("no sftp-server on this computer")
}

/// 替身 `ssh`。`MODE`：空的 = 照常；`ask` = 先在終端機問密碼；`nosftp` = 裝置沒有 SFTP（但收得到指令）；`refused` = 登不進去；`old` = 沒有新擴充功能的 SFTP；
/// `short` = 一次最多給 100000 個位元組的 SFTP（說的卻比較多，Windows 的就是這樣），每次被要多少記在 `asked`；
/// `stall` = 收了 `AFTER` 個位元組之後停住，等 `go` 這個檔案出現才繼續（`gone` 出現就斷線）。
/// The stand-in `ssh`. `MODE`: empty = as usual; `ask` = asks for a password on the terminal first; `nosftp` = the device has no SFTP (but takes commands);
/// `refused` = no way in; `old` = an SFTP server without the newer extensions; `short` = one that gives at most 100000 bytes at a time (while claiming more, as Windows' does), with how much it was asked for in `asked`; `stall` = stops after `AFTER` bytes and goes on once the file `go` is there (or drops the connection when `gone` is); told to end, it complains as the real one does when its ProxyCommand went first.
pub const SSH: &str = r#"#!/bin/sh
echo "$*" >> "$RIG/log"
cd "$RIG/dev" || exit 255
umask 022
for last; do :; done
# 登入之後：SFTP，或那個指令。/ Once signed in: SFTP, or the command.
device() {
  [ "$last" = sftp ] && exec SFTP
  while [ "$1" != box-pi ]; do shift; done
  shift
  exec sh -c "$*"
}
case "$MODE" in
old) exec SFTP -P posix-rename,statvfs,limits,expand-path ;;
refused) echo "pi@box: Permission denied (publickey)." >&2; exit 255 ;;
nosftp) if [ "$last" = sftp ]; then echo "subsystem request failed on channel 0" >&2; exit 255; fi; device "$@" ;;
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
      $r = sysread STDIN, $b, ($gone_on || $n > 65536 ? 65536 : $n);
      # openrsync 給的 stdin 不會等。/ The stdin openrsync gives does not wait.
      if (!defined $r && $!{EAGAIN}) { vec($in = "", 0, 1) = 1; select $in, undef, undef, undef; next }
      $r or exit;
      $n -= $r; $o = 0;
      $o += (syswrite(STDOUT, $b, $r - $o, $o) || exit) while $o < $r;
    }' | device "$@"
  exit ;;
esac
device "$@"
"#;

/// 一個很小的 shell，用在 [`SSH`] 外面：telepy 被 Ctrl+Z 停住之後拿回終端機、印提示，再照 `THEN` 做：`bg`、`fg`（先 `bg`，等 `front` 出現）、`kill`。
/// A tiny shell around telepy: once Ctrl+Z stopped it, the terminal is taken back, a prompt printed, and then what `THEN` says: `bg`, `fg` (`bg` first, until `front` is there) or `kill`.
pub const SHELL: &str = r#"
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

/// 包在 telepy 外面，終端機在它結束後還在，看得到它留下的模式。telepy 自己一組、在前景，Ctrl+Z 才停得住它；停住時照樣等它（有的 `sh` 不等）。
/// Around telepy, so that the terminal outlives it and the mode it left can be seen. telepy is in a group of its own in the foreground, which Ctrl+Z can stop; while it is stopped it is still waited for (some `sh` don't).
const AROUND: &str = r#"
use POSIX;
$SIG{TTOU} = "IGNORE";
$SIG{$_} = sub {} for qw(INT TERM HUP);
unless ($pid = fork) {
  POSIX::setpgid(0, 0);
  POSIX::tcsetpgrp(0, $$);
  $SIG{$_} = "DEFAULT" for qw(TTOU INT TERM HUP);
  exec "/bin/sh", "-c", "umask 022; exec \"\$@\" $ENV{TO}", "sh", @ARGV;
}
1 while waitpid($pid, 0) < 0;
$code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
POSIX::tcsetpgrp(0, getpgrp);
print "\nleft: ", join(" ", split /\n/, `stty -a`), "\n";
exit $code;
"#;

/// 這個 telepy 指令，包在 [`AROUND`] 裡。/ This telepy command inside [`AROUND`].
pub fn around(telepy: &Command) -> Command {
    let mut c = Command::new("/usr/bin/perl");
    c.args(["-e", AROUND]).arg(telepy.get_program()).args(telepy.get_args()).env("TO", "");
    if let Some(at) = telepy.get_current_dir() {
        c.current_dir(at);
    }
    for (k, v) in telepy.get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    c
}

/// 假的 Telepy 對這個路徑的回答：一條通道 `box`、帳號 `pi`。/ The fake Telepy's answer for a path: one tunnel `box`, account `pi`.
pub fn telepy_says(path: &str) -> String {
    if path.starts_with("/api/reverse/server/dashboard") {
        json!({ "tunnels": [{ "id": 1, "host_friendly_name": "box", "health": "online", "reverse_port": 7001, "is_owner": true, "labels": [] }], "latency": {} })
    } else if path.ends_with("/usernames") {
        json!({ "usernames": [{ "id": 3, "username": "pi" }], "default_username_id": 3 })
    } else {
        json!({ "known_hosts": "", "server": { "alias": "telepy-ssh" }, "hosts": [{ "alias": "box-pi" }],
            "config": "Host telepy-ssh\n    HostName 127.0.0.1\n    User telepy\nHost box-pi\n    HostName box\n    User pi\n    ProxyCommand ssh -W %h:%p telepy-ssh\n" })
    }
    .to_string()
}

pub fn telepy_server() -> &'static str {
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
                    let body = telepy_says(&path);
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        url
    })
}

/// `here` = 這台電腦、`dev` = 裝置的家目錄。/ `here` = this computer, `dev` = the device's home.
pub struct Rig {
    pub dir: tempfile::TempDir,
    /// 哪個子指令。/ Which subcommand.
    tool: &'static str,
}

impl Rig {
    pub fn of(tool: &'static str) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        for d in ["here", "dev", "bin", "home"] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        let ssh = dir.path().join("bin/ssh");
        std::fs::write(&ssh, SSH.replace("SFTP", sftp_server())).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Rig { dir, tool }
    }

    /// `cp` 不登入裝置，沒有要跳過的檢查。/ `cp` does not sign in to the device: it has no check to skip.
    fn command(&self) -> &'static [&'static str] {
        match self.tool {
            "scp" => &["scp", "--no-check"],
            "rsync" => &["rsync", "--no-check"],
            _ => &["cp"],
        }
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at(path)).unwrap_or_else(|e| format!("({e})"))
    }

    pub fn log(&self) -> String {
        self.read("log")
    }

    /// 等某個檔案出現。/ Wait for a file to appear.
    pub fn wait_for(&self, path: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.at(path).exists() {
            assert!(Instant::now() < end, "{path} never appeared");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn env(&self, c: &mut Command) {
        let path = format!("{}:{}", self.at("bin").display(), std::env::var("PATH").unwrap());
        c.current_dir(self.at("here")).env("PATH", path).env("RIG", self.dir.path()).env("HOME", self.at("home"));
        c.env("TELEPY_CONFIG_DIR", self.at("home/config")).env("TELEPY_SSH_DIR", self.at("home/ssh")).env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1");
        c.env("TELEPY_URL", telepy_server()).env("TELEPY_TOKEN", "tpt_test").env("TERM", "xterm-256color").env("TELEPY_LANG", "en");
        // 替身是 perl 寫的：這台電腦沒有測試用的語系時，別讓它抱怨。/ The stand-ins are perl: keep it from complaining when this computer lacks a test's locale.
        c.env("PERL_BADLANG", "0");
        for k in ["CI", "NO_COLOR", "TELEPY_PLAIN", "TELEPY_UI", "COLORTERM", "TELEPY_TOKEN_FILE", "MODE", "AFTER", "SSH_ASKPASS"] {
            c.env_remove(k);
        }
    }

    /// 系統的 `scp`，同一個替身 `ssh`。/ The system's `scp` over the same stand-in `ssh`.
    pub fn scp(&self, args: &[&str]) -> std::process::Output {
        let mut c = Command::new("/bin/sh");
        self.env(&mut c);
        c.args(["-c", "umask 022; exec scp -s -q -F /dev/null -S \"$RIG/bin/ssh\" \"$@\"", "sh"]).args(args);
        c.output().unwrap()
    }

    pub fn telepy(&self, args: &[&str], more: &[(&str, &str)]) -> Terminal {
        self.telepy_on(args, more, "", window(100, 24))
    }

    /// `to` = 輸出要導到哪裡（給 sh 的字）。/ `to` = where its output is redirected (words for sh).
    pub fn telepy_on(&self, args: &[&str], more: &[(&str, &str)], to: &str, size: libc::winsize) -> Terminal {
        let mut c = Command::new("/usr/bin/perl");
        self.env(&mut c);
        c.args(["-e", AROUND]).env("TO", to);
        c.arg(env!("CARGO_BIN_EXE_telepy")).args(self.command()).args(args).envs(more.iter().copied());
        Terminal::open(c, size)
    }

    /// 在 [`SHELL`] 裡面。/ Inside [`SHELL`].
    pub fn telepy_in_shell(&self, args: &[&str], more: &[(&str, &str)]) -> Terminal {
        let mut c = Command::new("/usr/bin/perl");
        self.env(&mut c);
        c.args(["-e", SHELL, env!("CARGO_BIN_EXE_telepy")]).args(self.command()).args(args).envs(more.iter().copied());
        Terminal::open(c, window(100, 24))
    }

    /// 稀疏的大檔案，開頭與結尾有字。/ A large sparse file with words at its start and end.
    pub fn big(&self, path: &str) {
        let mut f = File::create(self.at(path)).unwrap();
        f.write_all(b"begins").unwrap();
        f.set_len(BIG - 4).unwrap();
        f.seek(SeekFrom::End(0)).unwrap();
        f.write_all(b"ends").unwrap();
    }

    pub fn whole(&self, path: &str) -> bool {
        std::fs::read(self.at(path)).is_ok_and(|b| b.len() as u64 == BIG && b.starts_with(b"begins") && b.ends_with(b"ends"))
    }

    /// 兩邊都沒有留下暫存檔，也沒有還在跑的 ssh。/ No temporary file on either side, and no ssh still running.
    pub fn nothing_left(&self) {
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
pub const BIG: u64 = 40 << 20;
/// 停在 [`BIG`] 上傳到一半、下載到一半的地方（下載時裝置收到的只有一個個請求）。/ Halfway through uploading and downloading [`BIG`] (for a download all the device gets are requests).
pub const HALF_UP: (&str, &str) = ("AFTER", "20000000");
pub const HALF_DOWN: (&str, &str) = ("AFTER", "2400");

/// 一棵樹：每個東西的種類、權限、內容。/ A tree: each thing's kind, permissions and content.
pub fn tree(top: &Path) -> BTreeMap<String, String> {
    pub fn walk(top: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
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

pub struct Terminal {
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

pub fn window(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_col: cols, ws_row: rows, ws_xpixel: 0, ws_ypixel: 0 }
}

impl Terminal {
    pub fn open(mut c: Command, mut size: libc::winsize) -> Terminal {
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

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    pub fn wait_for(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !strip(&self.text()).contains(what) {
            assert!(Instant::now() < end, "never saw {what:?} in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn press(&mut self, keys: &str) {
        self.master.as_mut().unwrap().write_all(keys.as_bytes()).unwrap();
    }

    pub fn telepy(&self) -> i32 {
        let found = Command::new("pgrep").args(["-P", &self.child.id().to_string()]).output().unwrap();
        String::from_utf8_lossy(&found.stdout).trim().parse().unwrap()
    }

    /// 只送給 telepy 自己。/ To telepy alone.
    pub fn signal(&self, sig: i32) {
        assert_eq!(unsafe { libc::kill(self.telepy(), sig) }, 0);
    }

    /// 按 Ctrl+Z，等它真的停住，再像 shell 的 `fg` 那樣叫整組繼續。/ Press Ctrl+Z, wait until it has really stopped, then let its group go on as a shell's `fg` does.
    pub fn stop_and_go_on(&mut self) {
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

    pub fn resize(&self, cols: u16, rows: u16) {
        let size = window(cols, rows);
        assert_eq!(unsafe { libc::ioctl(self.slave.as_raw_fd(), libc::TIOCSWINSZ, &size) }, 0);
    }

    /// 等它結束；回結束碼與印過的字。終端機模式一定要還原。/ Wait for the end; the exit code and what was printed. The terminal's mode must be back.
    pub fn end(mut self) -> (i32, String) {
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

pub fn strip(s: &str) -> String {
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
pub fn shown(output: &str, cols: usize, wide: bool) -> Vec<String> {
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
pub fn left_on_screen(all: &str) -> String {
    strip(all.rsplit("\x1b[J").next().unwrap()).replace('\r', "").trim().to_string()
}

pub fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}
