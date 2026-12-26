//! 終端機測試共用的：編好的 `telepy` 在真的虛擬終端機裡，對一個假的 Telepy 伺服器與一個替身 `ssh`（放在 PATH 最前面，「登入」之後
//! 跑系統的 `sftp-server`，或那個指令）。用在 `scp.rs`、`rsync.rs`、`sftp.rs` 與 `cp.rs`。
//! What the terminal tests share: the built `telepy` in a real pseudo-terminal, against a fake Telepy server and a stand-in
//! `ssh` (first on PATH; once "signed in" it runs the system's `sftp-server`, or the command). Used by `scp.rs`, `rsync.rs`, `sftp.rs` and `cp.rs`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

/// 測試程式不管怎麼結束，替身都跟著結束（跟後端的 lab 同一份）。/ However the test program ends, the stand-ins end with it (the same file as the backend's lab).
#[path = "../../../backend-api/tests/common/leftovers.rs"]
pub mod leftovers;
mod pty;
pub mod signals;

/// 系統的 sftp-server；沒有就測不了。/ The system's sftp-server; without one there is nothing to test against.
pub fn sftp_server() -> &'static str {
    ["/usr/libexec/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/libexec/openssh/sftp-server", "/usr/lib/ssh/sftp-server"].into_iter().find(|p| Path::new(p).exists()).expect("no sftp-server on this computer")
}

/// 替身 `ssh`。`MODE`：空的 = 照常；`ask` = 先在終端機問密碼；`nosftp` = 裝置沒有 SFTP（但收得到指令）；`refused` = 登不進去；`old` = 沒有新擴充功能的 SFTP；
/// `short` = 一次最多給 100000 個位元組的 SFTP（說的卻比較多，Windows 的就是這樣），每次被要多少記在 `asked`；
/// `stall` = 收了 `AFTER` 個位元組之後停住，等 `go` 這個檔案出現才繼續（`gone` 出現就斷線）；`drop` = 照常，`gone` 出現就斷線，ssh 說一句。
/// The stand-in `ssh`. `MODE`: empty = as usual; `ask` = asks for a password on the terminal first; `nosftp` = the device has no SFTP (but takes commands);
/// `refused` = no way in; `old` = an SFTP server without the newer extensions; `short` = one that gives at most 100000 bytes at a time (while claiming more, as Windows' does), with how much it was asked for in `asked`; `stall` = stops after `AFTER` bytes and goes on once the file `go` is there (or drops the connection when `gone` is); told to end, it complains as the real one does when its ProxyCommand went first;
/// `drop` = as usual, until `gone` is there: the connection drops, and ssh says a word.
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
old) exec SFTP -P posix-rename,statvfs,limits,expand-path,hardlink ;;
refused) echo "pi@box: Permission denied (publickey)." >&2; exit 255 ;;
nosftp) if [ "$last" = sftp ]; then echo "subsystem request failed on channel 0" >&2; exit 255; fi; device "$@" ;;
ask)
  stty -echo < /dev/tty
  trap 'stty echo < /dev/tty; trap - INT; kill -INT $$' INT
  trap 'stty echo < /dev/tty; exit 255' TERM
  # 印提示的就是在讀的那個程式，什麼時候按 Ctrl+C 它都會死。bash 3.2 自己的 `read` 會錯過剛好在它開始之前來的那一下，然後一直等。
  # The program that prints the prompt is the one that reads, and a Ctrl+C ends it at any moment. bash 3.2's own `read` misses one that comes just before it begins, and waits for ever.
  word=$(perl -e 'open T, "+<", "/dev/tty"; syswrite T, "pi\@box\x27s password: "; print scalar <T>')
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
drop)
  # 有的 sh（dash）先把背景工作的 stdin 換成 /dev/null。/ Some sh (dash) first gives a background job /dev/null as its stdin.
  exec 3<&0
  device "$@" <&3 &
  until [ -e "$RIG/gone" ]; do kill -0 $! 2> /dev/null || exit 0; sleep 0.05; done
  echo "Connection to box closed by remote host." >&2
  kill $!
  exit 255 ;;
stall)
  trap 'echo "client_loop: send disconnect: Broken pipe" >&2; exit 255' TERM
  perl -e '$n = $ENV{AFTER}; $at = $ENV{RIG};
    while (1) {
      if ($n <= 0 && !$gone_on) {
        open F, ">$at/reached";
        # 資料夾不見 = 測試結束了，沒有人會再放行。/ Without the folder the test is over, and nobody lets go any more.
        until (-e "$at/go") { kill(9, getppid), exit if -e "$at/gone"; exit unless -d $at; select undef, undef, undef, 0.02 }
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

/// 一個很小的 shell，用在 [`SSH`] 外面：telepy 被 Ctrl+Z 停住之後拿回終端機、印提示，再照 `THEN` 做：`bg`、`fg`（先 `bg`，等 `front` 出現）、`fg later`（`bg` 之後先在 shell 打了一行；`fg` 時還送 SIGCONT，跟 dash 一樣，bash 與 zsh 只送給停住的）、`kill`。
/// A tiny shell around telepy: once Ctrl+Z stopped it, the terminal is taken back, a prompt printed, and then what `THEN` says: `bg`, `fg` (`bg` first, until `front` is there), `fg later` (after `bg` a line is typed at the shell first; `fg` then sends SIGCONT too, as dash does, while bash and zsh send it only to what is stopped) or `kill`.
pub const SHELL: &str = r#"
use POSIX ":sys_wait_h";
$SIG{TTOU} = "IGNORE";
$mode = `stty -g`;
unless ($pid = fork) { POSIX::setpgid(0, 0); POSIX::tcsetpgrp(2, $$); $SIG{TTOU} = "DEFAULT"; exec @ARGV }
waitpid $pid, WUNTRACED;
POSIX::tcsetpgrp(2, getpgrp);
$stopped = join " ", split /\n/, `stty -a`;
system "stty $mode";
syswrite STDERR, "\r\nprompt> ";
kill "TERM", $pid if $ENV{THEN} eq "kill";
kill "CONT", -$pid;
if ($ENV{THEN} =~ /^fg/) {
  if ($ENV{THEN} eq "fg later") { sysread STDIN, $_, 100; syswrite STDERR, "the shell got $_" }
  select undef, undef, undef, 0.02 until -e "$ENV{RIG}/front";
  syswrite STDERR, "\r\n";
  POSIX::tcsetpgrp(2, $pid);
  kill "CONT", -$pid if $ENV{THEN} eq "fg later";
}
waitpid $pid, 0;
$code = $? & 127 ? 128 + ($? & 127) : $? >> 8;
$whose = POSIX::tcgetpgrp(2) == getpgrp ? "the shell's" : "not the shell's";
POSIX::tcsetpgrp(2, getpgrp);
print "\r\nwhile stopped: $stopped\r\nin front: $whose\r\nleft: ", join(" ", split /\n/, `stty -a`), "\n";
exit $code;
"#;

/// 包在 telepy 外面，終端機在它結束後還在，看得到它留下的模式。telepy 自己一組、在前景，Ctrl+Z 才停得住它；停住時照樣等它（有的 `sh` 不等）。
/// Around telepy, so that the terminal outlives it and the mode it left can be seen. telepy is in a group of its own in the foreground, which Ctrl+Z can stop; while it is stopped it is still waited for (some `sh` don't).
pub const AROUND: &str = r#"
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
        let dir = leftovers::tempdir();
        for d in ["here", "dev", "bin", "home"] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        script(&dir.path().join("bin/ssh"), &SSH.replace("SFTP", sftp_server()));
        Rig { dir, tool }
    }

    /// `cp` 不登入裝置，沒有要跳過的檢查。/ `cp` does not sign in to the device: it has no check to skip.
    fn command(&self) -> &'static [&'static str] {
        match self.tool {
            "scp" => &["scp", "--no-check"],
            "sftp" => &["sftp", "--no-check"],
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

    /// 系統的 `sftp`，同一個替身 `ssh`；`lines` = 要它做的，做不成也接著做下一個。/ The system's `sftp` over the same stand-in `ssh`; `lines` = what it is to do, going on after one that fails.
    pub fn sftp(&self, lines: &str) -> std::process::Output {
        let mut c = Command::new("/bin/sh");
        self.env(&mut c);
        c.args(["-c", "umask 022; exec sftp -q -F /dev/null -S \"$RIG/bin/ssh\" box-pi"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        child.stdin.take().unwrap().write_all(lines.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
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
    pub fn open(mut c: Command, size: libc::winsize) -> Terminal {
        let (master, slave) = pty::open(size);
        let end = || Stdio::from(slave.try_clone().unwrap());
        signals::from_default(&mut c).stdin(end()).stdout(end()).stderr(end());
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
        self.wait_until(what, |text| text.contains(what));
    }

    /// 等到印過的字是 `is` 要的樣子；`what` = 那是什麼。/ Until what was printed is the way `is` wants it; `what` = what that is.
    pub fn wait_until(&self, what: &str, is: impl Fn(&str) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is(&strip(&self.text())) {
            assert!(Instant::now() < end, "never saw {what:?} in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// 等到印過 `what`（`true`），或者它還沒印就結束了（`false`）。/ Until `what` was printed (`true`), or it ended before that (`false`).
    pub fn sees(&mut self, what: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(20);
        while self.child.try_wait().unwrap().is_none() {
            if strip(&self.text()).contains(what) {
                return true;
            }
            assert!(Instant::now() < end, "never saw {what:?} in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(10));
        }
        false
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

    /// 等終端機不再顯示打的字：telepy 把它拿回去了。/ Until the terminal no longer shows what is typed: telepy has it again.
    pub fn wait_until_silent(&self) {
        self.wait_for_mode("the terminal still shows what is typed", |flags| flags & libc::ECHO == 0);
    }

    /// 等提示讓開、指令開始：從這裡起 Ctrl+C 是訊號，不是按鍵。/ Until the prompt has made way for the command: from here on Ctrl+C is a signal, not a key.
    pub fn wait_until_under_way(&self) {
        self.wait_for_mode("Ctrl+C is still a key", |flags| flags & libc::ISIG != 0);
    }

    fn wait_for_mode(&self, otherwise: &str, is: impl Fn(libc::tcflag_t) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let mut mode = unsafe { std::mem::zeroed::<libc::termios>() };
            assert_eq!(unsafe { libc::tcgetattr(self.slave.as_raw_fd(), &mut mode) }, 0);
            if is(mode.c_lflag) {
                return;
            }
            assert!(Instant::now() < end, "{otherwise}: {:?}", self.text());
            std::thread::sleep(Duration::from_millis(5));
        }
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
            assert!(mode.split([' ', ';']).any(|w| w == flag), "the terminal was left without {flag} ({status}): {all:?}");
        }
        (status.code().unwrap_or(-1), said.to_string())
    }
}

/// 在提示打字（`telepy sftp`）：打一行、等提示回來。/ Typing at a prompt (`telepy sftp`): a line, then wait for the prompt to come back.
pub struct Talk {
    pub t: Terminal,
    /// 提示的開頭。/ How the prompt begins.
    prompt: String,
    /// 看過的地方。/ What was looked at already.
    pub from: usize,
}

impl Talk {
    pub fn begin(rig: &Rig, more: &[(&str, &str)]) -> Talk {
        Talk::on(rig, more, window(100, 24))
    }

    pub fn on(rig: &Rig, more: &[(&str, &str)], size: libc::winsize) -> Talk {
        let mut talk = Talk::with(rig.telepy_on(&["box"], more, "", size), "box");
        talk.answer("Connected to box as pi.");
        talk
    }

    /// 還在登入的一次。/ One that is still signing in.
    pub fn with(t: Terminal, device: &str) -> Talk {
        Talk { t, prompt: format!("{device}:"), from: 0 }
    }

    /// 這之後新印的，沒有顏色與游標碼。/ What is new since then, without colour and cursor codes.
    pub fn new(&self) -> String {
        strip(&self.t.text()[self.from..])
    }

    /// 等到 `after` 之後又有提示；回中間印的。/ Wait for the prompt to come back after `after`; returns what is printed in between.
    pub fn answer(&mut self, after: &str) -> String {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let new = unwiped(&self.t.text()[self.from..]);
            if let Some((_, answer)) = new.split_once(after) {
                let (said, prompt) = answer.rsplit_once('\n').unwrap_or(("", answer));
                // 提示畫兩次：整行，再到游標。/ The prompt is drawn twice: the whole line, then up to the cursor.
                if prompt.starts_with(&format!("\r{}", self.prompt)) && prompt.ends_with("> ") && prompt.matches('\r').count() == 2 {
                    self.from = self.t.text().len();
                    return untimed(said.replace('\r', "").trim_end());
                }
            }
            assert!(Instant::now() < end, "no prompt after {after:?} in {new:?}: {:?}", &self.t.text()[self.from..]);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn run(&mut self, line: &str) -> String {
        self.t.press(&format!("{line}\r"));
        self.answer(&format!("> {line}\r\n"))
    }

    /// 打一行、等那個指令開始；它要有一陣子才會完。/ Type a line and wait for the command to begin; it has to be one that takes a while.
    pub fn start(&mut self, line: &str) {
        self.t.press(&format!("{line}\r"));
        self.t.wait_until_under_way();
    }

    /// 打一行會問裝置的，等到畫面說在等回答：問題已經送出去了。/ Type a line that asks the device something, until the screen says that the answer is waited for: the question is out by then.
    pub fn ask(&mut self, line: &str) {
        self.t.press(&format!("{line}\r"));
        let end = Instant::now() + Duration::from_secs(20);
        while !self.new().contains("Waiting for the device") {
            assert!(Instant::now() < end, "no answer was waited for: {:?}", self.new());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 打字、不按 Enter，等那一行變成 `want`（不含提示）。/ Type without Enter and wait for the line to become `want` (without the prompt).
    pub fn types(&mut self, keys: &str, want: &str) {
        self.t.press(keys);
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let new = self.new();
            let whole = new.rsplit('\r').nth(1).unwrap_or_default();
            if whole.starts_with(&self.prompt) && whole.split_once("> ").is_some_and(|(_, line)| line == want) {
                return;
            }
            assert!(Instant::now() < end, "the line never was {want:?}: {new:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn leave(mut self) -> (i32, String) {
        self.t.press("exit\r");
        self.t.end()
    }

    /// 傳到一半：打那一行，等替身停住、畫面上有進度。/ Halfway through a copy: type the line, wait until the stand-in has stopped and there is progress on screen.
    pub fn halfway(&mut self, rig: &Rig, line: &str) {
        self.t.press(&format!("{line}\r"));
        rig.wait_for("reached");
        self.t.wait_for("%");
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
                    "H" => (row, col) = (0, 0),
                    "2J" => rows.iter_mut().for_each(Vec::clear),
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
                // 寬的字被蓋掉一半，整個字就沒了。/ A wide character with one half written over is gone.
                rows[row].retain(|(old, at)| at + cells(*old) <= col || *at >= col + cells(c));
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
    untimed(unwiped(all.rsplit("\x1b[J").next().unwrap()).replace('\r', "").trim())
}

/// 整列擦掉的不算：電腦很忙時進度與轉圈會多畫幾格。沒有顏色與游標碼。
/// Without the rows that were wiped: on a busy computer a progress or a spinner draws some frames more. Without colour and cursor codes.
pub fn unwiped(output: &str) -> String {
    let (mut out, mut it) = (String::new(), output.chars());
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        // 還在輸出時，最後一個控制碼可能只來了一半。/ While output still comes, only half of the last code may be there.
        let mut code = String::new();
        while let Some(c) = it.next() {
            code.extend(Some(c).filter(|c| *c != '['));
            if c.is_ascii_alphabetic() {
                break;
            }
        }
        // 從行首擦的才是整列。/ Only from the start of a row does it take all of it.
        let begins = out.rfind('\n').map_or(0, |at| at + 1);
        match (code.as_str(), out.ends_with('\r')) {
            ("J" | "2K", true) => out.truncate(begins),
            (up, true) if up.ends_with('A') => {
                for _ in 0..up.trim_end_matches('A').parse().unwrap() {
                    out.truncate(out.rfind('\n').unwrap_or(0));
                }
                out.push('\r');
            }
            _ => {}
        }
    }
    out
}

/// 結果裡不要「in 1.2 s」：電腦很忙時，再小的檔案也會超過一秒。/ A result without its "in 1.2 s": on a busy computer even the smallest file can take over a second.
pub fn untimed(said: &str) -> String {
    let (mut out, mut rest) = (String::new(), said);
    while let Some((before, after)) = rest.split_once(" in ") {
        let unit = after.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        out.push_str(before);
        match unit.strip_prefix([' ', '\u{a0}']).and_then(|s| s.strip_prefix("s)")) {
            Some(end) if unit.len() < after.len() => {
                out.push(')');
                rest = end;
            }
            _ => {
                out.push_str(" in ");
                rest = after;
            }
        }
    }
    out + rest
}

pub fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// 寫一支可以執行的腳本。由別的程式寫：自己開著它寫的時候，別的執行緒剛好 fork 出去的也開著它，Linux 就不肯執行（「Text file busy」）。
/// Write a script that can be run. Another program writes it: while we have it open ourselves, whatever another thread forks right then has it open too, and Linux refuses to run it ("Text file busy").
pub fn script(path: &Path, text: &str) {
    let mut writes = Command::new("/bin/sh").args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"]).arg(path).stdin(Stdio::piped()).spawn().unwrap();
    writes.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    assert!(writes.wait().unwrap().success());
}
