//! 沒填通道時的選單（`src/pick.rs`、`src/cmd/choose.rs`）在真的虛擬終端機（openpty）裡：編好的 `telepy` 對一個假伺服器，
//! 測試按鍵、改視窗大小、送訊號，看它印了什麼、結束碼、終端機模式有沒有還原。
//! The menu shown when the tunnel is left out (`src/pick.rs`, `src/cmd/choose.rs`), in a real pseudo-terminal (openpty):
//! the built `telepy` against a fake server; the test presses keys, resizes the window, sends signals, and looks at what
//! was printed, the exit code, and whether the terminal's mode was put back.
#![cfg(unix)]

use std::fs::File;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "rig/pty.rs"]
mod pty;
#[path = "rig/signals.rs"]
mod signals;

fn tunnel(id: i64, name: &str, health: &str) -> Value {
    json!({ "id": id, "host_friendly_name": name, "health": health, "reverse_port": 7000 + id, "is_owner": true, "labels": [], "last_seen_at": "2026-12-01T00:00:00Z" })
}

/// 三條通道的假伺服器：`nas` 有兩個帳號、沒有預設；`slow` 秒後才回清單。/ A fake server with three tunnels: `nas` has two accounts and no default; the list takes `slow` to answer.
fn server(tunnels: Vec<Value>, slow: Duration) -> String {
    asked(tunnels, slow).0
}

/// 同上，連同它被問過的路徑。/ The same, with the paths it was asked for.
fn asked(tunnels: Vec<Value>, slow: Duration) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let paths = Arc::new(Mutex::new(Vec::new()));
    let seen_paths = paths.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (tunnels, paths) = (tunnels.clone(), seen_paths.clone());
            std::thread::spawn(move || {
                let mut seen = Vec::new();
                let mut buf = [0u8; 2048];
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => seen.extend_from_slice(&buf[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&seen).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("");
                paths.lock().unwrap().push(path.to_string());
                let (status, body) = if path.starts_with("/api/reverse/server/dashboard") {
                    std::thread::sleep(slow);
                    // 帳號有要才給（真的伺服器也是）。/ The accounts only when asked for, as the real server does.
                    let mut tunnels = tunnels;
                    if !path.contains("accounts=true") {
                        tunnels.iter_mut().filter_map(Value::as_object_mut).for_each(|t| drop(t.remove("accounts")));
                    }
                    ("200 OK", json!({ "tunnels": tunnels, "latency": { "7001": 8.0 } }))
                } else if path == "/api/sessions" {
                    // 沒有通道的伺服器也沒有 session、沒有錄影。/ A server without tunnels has no sessions and no recordings either.
                    let some = !tunnels.is_empty();
                    let of = |id: i64, tunnel: &str, user: &str, kind: &str| json!({ "id": id, "tunnel": { "name": tunnel }, "user": { "username": user }, "kind": kind, "ip": "203.0.113.7", "since": "2026-12-01T00:00:00Z", "client": "Firefox", "via": "" });
                    ("200 OK", json!({ "sessions": if some { vec![of(12, "nas", "alice", "terminal"), of(15, "box", "bob", "ssh")] } else { Vec::new() } }))
                } else if path.starts_with("/api/sessions/") {
                    ("200 OK", json!({}))
                } else if path == "/api/recordings" {
                    let of = |id: i64, account: &str| json!({ "id": id, "tunnel": { "name": "box" }, "user": { "username": "bob" }, "os_user": account, "started_at": "2026-12-01T00:00:00Z", "duration_ms": 125_000 });
                    ("200 OK", json!({ "recordings": if tunnels.is_empty() { Vec::new() } else { vec![of(6, "root"), of(5, "pi")] } }))
                } else if path == "/api/proxy/tunnels" {
                    let list = json!([{ "id": 1, "name": "box", "accounts": ["pi"], "default_account": "pi" }, { "id": 2, "name": "nas", "accounts": ["admin", "backup"] }, { "id": 3, "name": "old", "accounts": ["pi"], "blocked": "offline" }]);
                    ("200 OK", json!({ "enabled": true, "tunnels": list, "endpoints": { "websocket": "ws://127.0.0.1:9/ws/proxy/" } }))
                } else if path.ends_with("/lan/hosts") {
                    let hosts = json!([
                        { "id": 3, "address": "192.168.1.20", "label": "printer", "hostname": "", "open_ports": [631], "identity": { "kind": "printer" }, "last_seen": "2026-12-01T00:00:00Z" },
                        { "id": 1, "address": "192.168.1.1", "label": "", "hostname": "router.lan", "open_ports": [80], "gateway": true, "web": [{ "port": 80, "title": "LuCI" }], "last_seen": "2026-12-01T00:00:00Z" },
                        { "id": 5, "address": "192.168.1.30", "label": "nas", "hostname": "", "ssh_port": 22, "open_ports": [22, 2222], "services": [{ "port": 2222, "proto": "ssh" }], "last_seen": "2026-12-01T00:00:00Z" },
                    ]);
                    ("200 OK", json!({ "hosts": hosts, "lan": {} }))
                } else if path.starts_with("/api/snippets") {
                    ("200 OK", json!({ "snippets": [{ "id": 3, "name": "disk", "scope": "site", "command": "df -h" }, { "id": 4, "name": "up", "scope": "mine", "command": "uptime" }] }))
                } else if path == "/api/browser/sessions" {
                    ("200 OK", json!([{ "id": "b-1", "tunnel": { "name": "box" }, "username": "pi", "actions": 3, "last_used_at": "2026-12-01T00:00:00Z" }]))
                } else if path.starts_with("/api/browser/sessions/") {
                    ("200 OK", json!({}))
                } else if path == "/api/auth/user/profile" {
                    let mut me = json!({ "id": 7, "username": "nat", "is_superuser": true });
                    // 只有一條叫 `bot` 的：這個憑證是它的通道 token。/ With a single tunnel called `bot`, the credential is that tunnel's token.
                    if tunnels.len() == 1 && tunnels[0]["host_friendly_name"] == "bot" {
                        me["credential"] = json!({ "machine": { "tunnel_id": 1, "tunnel_name": "bot", "account": "pi" } });
                    }
                    ("200 OK", me)
                } else if path == "/.well-known/oauth-authorization-server" {
                    // 有這一份的就是一台 Telepy：`telepy login` 問來的網址先看它。/ A server that has this is a Telepy: `telepy login` looks at it before it takes an address it asked for.
                    ("200 OK", json!({ "authorization_endpoint": "http://127.0.0.1:9/authorize", "token_endpoint": "http://127.0.0.1:9/token", "registration_endpoint": "http://127.0.0.1:9/register", "scopes_supported": ["tunnels:read", "tunnels:connect", "tunnels:manage", "tunnels:delete"] }))
                } else if path == "/api/oauth/token" {
                    // 這台假伺服器不認得任何 refresh token：到期的登入就是過期了。/ This fake server knows no refresh token: a sign-in that is due has expired.
                    ("400 Bad Request", json!({ "error": "invalid_grant" }))
                } else if path == "/api/auth/mfa" {
                    // 只有一條叫 `passkey` 的：帳號只有 passkey，復原碼用光了。/ With a single tunnel called `passkey`, the account has a passkey only and its recovery codes are used up.
                    let passkey = tunnels.len() == 1 && tunnels[0]["host_friendly_name"] == "passkey";
                    ("200 OK", if passkey { json!({ "mfa_enabled": true, "totp_enabled": false, "methods": ["passkey"] }) } else { json!({ "mfa_enabled": true, "totp_enabled": true }) })
                } else if path == "/api/user/registrations" {
                    let of = |id: i64, name: &str, status: &str, method: &str, note: &str| json!({ "id": id, "username": name, "status": status, "method": method, "email": format!("{name}@example.com"), "note": note, "requested_at": "2026-12-01T00:00:00Z", "ip": "203.0.113.9" });
                    ("200 OK", json!({ "registrations": [of(9, "carol", "pending", "password", "ops team"), of(5, "erin", "approved", "password", ""), of(8, "dave", "pending", "google", "")] }))
                } else if path.starts_with("/api/user/registrations/") {
                    ("200 OK", json!({}))
                } else if path == "/api/user/users" {
                    ("200 OK", json!({ "users": [{ "id": 7, "username": "nat" }, { "id": 9, "username": "carol", "registration": "pending" }, { "id": 8, "username": "dave", "registration": "pending" }, { "id": 5, "username": "erin" }] }))
                } else if path == "/api/reverse/server/2/usernames" {
                    ("200 OK", json!({ "usernames": [{ "id": 1, "username": "admin" }, { "id": 2, "username": "backup" }] }))
                } else if path.ends_with("/usernames") {
                    ("200 OK", json!({ "usernames": [{ "id": 3, "username": "pi" }], "default_username_id": 3 }))
                } else if path.ends_with("/connections") {
                    ("200 OK", json!({}))
                } else if path == "/api/reverse/server/1/delete-check" {
                    ("200 OK", json!({ "tunnel": { "id": 1, "name": "box", "reverse_port": 7001 }, "online": true, "accounts": ["pi"] }))
                } else if path == "/api/reverse/server/2/delete-check" {
                    ("200 OK", json!({ "tunnel": { "id": 2, "name": "nas", "reverse_port": 7002 }, "online": true, "accounts": ["pi"] }))
                } else if let Some(id) = path.strip_prefix("/api/reverse/server/").and_then(|rest| rest.strip_suffix("/delete-check")).and_then(|id| id.parse::<i64>().ok()) {
                    ("200 OK", json!({ "tunnel": { "id": id, "reverse_port": 7000 + id }, "online": true, "accounts": ["pi"] }))
                } else if path == "/api/reverse/server/9/rejoin/run" {
                    // 9 號通道的裝置離線：代跑被拒，回頭路是自己在裝置上跑的那一行。/ Tunnel 9's device is offline: the run is refused, and the way back is the line to run on the device yourself.
                    ("409 Conflict", json!({ "code": "device_offline", "error": "The device is offline." }))
                } else if path.starts_with("/api/reverse/server/keys/2?") {
                    return delete_cut(&mut stream);
                } else if path.starts_with("/api/reverse/server/keys/1?") {
                    return delete_unseen(&mut stream, path.contains("stop_when_unseen=true"));
                } else {
                    // ssh 要的設定：到這裡就知道選了哪一條，不必真的連。/ The config ssh needs: by now the choice is known, no need to connect.
                    ("404 Not Found", json!({ "detail": format!("stop {path}") }))
                };
                let body = body.to_string();
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    (url, paths)
}

/// 等到它來要清單：從這時到清單回去（伺服器的 `slow`）打的，就是清單還在讀的時候打的，不管電腦多忙、它啟動得多慢。
/// Until it has asked for the list: what is typed from now until the list goes back (the server's `slow`) is typed while the
/// list loads, however busy the computer and however slowly it started.
fn wait_asked(paths: &Mutex<Vec<String>>) {
    let end = Instant::now() + Duration::from_secs(20);
    while !paths.lock().unwrap().iter().any(|p| p.starts_with("/api/reverse/server/dashboard")) {
        assert!(Instant::now() < end, "never asked for the list");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 刪 `box`：看裝置時斷了。`asks` = 停下來（409），不然照刪。/ Deleting `box`: the look at its device breaks off. `asks`: it stops there (409); otherwise it deletes.
fn delete_unseen(stream: &mut std::net::TcpStream, asks: bool) {
    let accounts = json!([{ "account": "pi", "error": "the connection to the device dropped" }]);
    let mut said = format!("event: step\ndata: {}\n\nevent: step\ndata: {}\n\n", json!({ "step": "service", "state": "active" }), json!({ "step": "service", "state": "failed", "reason": "look_failed" }));
    let end = if asks { json!({ "status": 409, "body": { "error": "not deleted", "code": "device_not_seen", "accounts": accounts } }) } else { json!({ "status": 200, "body": { "deleted": true, "steps": [] } }) };
    said.push_str(&format!("event: result\ndata: {end}\n\n"));
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{said}");
}

/// 刪 `nas`：還在看裝置的時候，連線過兩秒就斷了。/ Deleting `nas`: the connection goes after two seconds, the device still being looked at.
fn delete_cut(stream: &mut std::net::TcpStream) {
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: step\ndata: {}\n\n", json!({ "step": "service", "state": "active" }));
    let _ = stream.flush();
    std::thread::sleep(Duration::from_secs(2));
}

fn devices() -> String {
    server(vec![tunnel(1, "box", "online"), tunnel(2, "nas", "online"), tunnel(3, "old", "offline")], Duration::ZERO)
}

fn command(url: &str, args: &[&str], home: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
    c.args(args).env("HOME", home).env("TELEPY_CONFIG_DIR", home.join("config")).env("TELEPY_SSH_DIR", home.join("ssh"));
    c.env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1").env("TELEPY_URL", url).env("TELEPY_TOKEN", "tpt_test").env("TERM", "xterm-256color").env("TELEPY_LANG", "en");
    for k in ["CI", "NO_COLOR", "TELEPY_PLAIN", "TELEPY_UI", "COLORTERM", "TELEPY_TOKEN_FILE"] {
        c.env_remove(k);
    }
    c
}

struct Terminal {
    /// 主控端；[`Self::hang_up`] 之後是 None。/ The master end; None once [`Self::hang_up`] was called.
    master: Option<File>,
    slave: OwnedFd,
    child: Child,
    seen: Arc<Mutex<Vec<u8>>>,
    /// 讀主控端的執行緒（它握著主控端的另一份），與叫它停的旗子。/ The thread reading the master (it holds another copy of it), and the flag that stops it.
    reading: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
    /// 立起來時，選單的第一個畫面一開始出現就不再讀：緩衝區滿了，telepy 就停在寫到一半的地方。
    /// While set, nothing more is read once the menu's first frame has begun: the buffer fills, and telepy stands still half way through writing it.
    hold: Arc<AtomicBool>,
    home: Option<tempfile::TempDir>,
}

/// 測試沒走到結尾（斷言失敗）時，子程序整組收掉：不然 sh 與 telepy 會留下來。
/// When a test never reached its end (an assertion failed), the child's whole group is ended: sh and telepy would stay behind otherwise.
impl Drop for Terminal {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            // SAFETY: the child is its session's leader (`setsid`), so its id is the group's; still ours, not yet waited for.
            unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) };
            let _ = self.child.wait();
        }
        if let Some((stop, thread)) = self.reading.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
        }
    }
}

/// 選單畫了幾次：每個畫面都以藏起游標開頭。/ How many times the menu was drawn: every frame begins by hiding the cursor.
fn frames(seen: &[u8]) -> usize {
    seen.windows(6).filter(|w| w == b"\x1b[?25l").count()
}

fn window(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_col: cols, ws_row: rows, ws_xpixel: 0, ws_ypixel: 0 }
}

impl Terminal {
    fn open(url: &str, args: &[&str], more: &[(&str, &str)]) -> Self {
        Self::open_in(tempfile::tempdir().unwrap(), url, args, more)
    }

    /// 同 [`Self::open`]，家目錄是準備好的那一個。/ Like [`Self::open`], in a home that was prepared.
    fn open_in(home: tempfile::TempDir, url: &str, args: &[&str], more: &[(&str, &str)]) -> Self {
        let (master, slave) = pty::open(window(80, 24));
        // 外面包一層 sh：telepy 結束後終端機還在（macOS 會收走結束了的那個程序的終端機），看得到它留下的模式。
        // sh around it: the terminal outlives telepy (macOS takes it away with the process that owned it), so the mode it left can be seen.
        let telepy = command(url, args, home.path());
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "trap : TERM HUP INT; \"$@\"; s=$?; echo; echo \"left: $(stty -a | tr '\\n' ' ')\"; exit $s", "sh"]).arg(telepy.get_program()).args(telepy.get_args());
        for (k, v) in telepy.get_envs() {
            match v {
                Some(v) => c.env(k, v),
                None => c.env_remove(k),
            };
        }
        c.envs(more.iter().copied());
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
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let hold = Arc::new(AtomicBool::new(false));
        let held = hold.clone();
        // 有東西才讀，每隔一下看一次要不要停：卡在 read 裡的話，這份主控端就關不掉（`hang_up`）。
        // Reads only when there is something, and looks now and then whether to stop: stuck in `read`, this copy of the master could never be closed (`hang_up`).
        let thread = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while !stopped.load(Ordering::Relaxed) {
                let mut fd = libc::pollfd { fd: from.as_raw_fd(), events: libc::POLLIN, revents: 0 };
                if unsafe { libc::poll(&mut fd, 1, 20) } <= 0 {
                    continue;
                }
                if held.load(Ordering::Relaxed) && frames(&to.lock().unwrap()) > 0 {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                match from.read(&mut buf) {
                    Ok(n @ 1..) => to.lock().unwrap().extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
        });
        Self { master: Some(master), slave, child, seen, reading: Some((stop, thread)), hold, home: Some(home) }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    /// 等到畫面上出現這段字（去掉顏色碼之後）。/ Wait until this text was printed (colour codes left out).
    fn wait_for(&self, what: &str) {
        self.wait_for_after(0, what);
    }

    /// 同上，只看第 `from` 個位元組之後印的。/ The same, looking only at what was printed after the first `from` bytes.
    fn wait_for_after(&self, from: usize, what: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !strip(&String::from_utf8_lossy(&self.seen.lock().unwrap()[from..])).contains(what) {
            assert!(Instant::now() < end, "never saw {what:?} in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn press(&mut self, keys: &str) {
        self.master.as_mut().unwrap().write_all(keys.as_bytes()).unwrap();
    }

    /// 打進去、還沒人讀的有幾個位元組。/ How many bytes were typed and not read yet.
    fn unread(&self) -> i32 {
        let mut n = 0;
        assert_eq!(unsafe { libc::ioctl(self.slave.as_raw_fd(), libc::FIONREAD as _, &mut n) }, 0);
        n
    }

    /// 終端機沒了：主控端的每一份都關掉。sh 是這個終端機的工作階段的頭，核心只告訴它（HUP），而它接住不理、也不轉給
    /// telepy：telepy 只會發現終端機讀不到東西了。
    /// The terminal is gone: every copy of the master is closed. sh leads this terminal's session, so the kernel tells
    /// only it (HUP), and it catches that and passes nothing on: all telepy finds is a terminal with nothing left to read.
    fn hang_up(&mut self) {
        if let Some((stop, thread)) = self.reading.take() {
            stop.store(true, Ordering::Relaxed);
            thread.join().unwrap();
        }
        self.master = None;
    }

    fn signal(&self, sig: i32) {
        // 整組都送：sh 接住不理，telepy 照自己的規矩。/ To the whole group: sh catches it and goes on, telepy does what it does.
        unsafe { libc::kill(-(self.child.id() as i32), sig) };
    }

    fn cooked(&self) -> bool {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::tcgetattr(self.slave.as_raw_fd(), &mut t) }, 0);
        t.c_lflag & (libc::ECHO | libc::ICANON | libc::ISIG) == libc::ECHO | libc::ICANON | libc::ISIG
    }

    /// 等它結束；回結束狀態與印過的字。終端機模式一定要還原。/ Wait for the end; the status and what was printed. The terminal's mode must be back.
    fn end(self) -> (std::process::ExitStatus, String) {
        let (status, said, _home) = self.end_at_home();
        (status, said)
    }

    /// 同 [`Self::end`]，家目錄留著讓人看它寫了什麼。/ Like [`Self::end`], keeping the home so what it wrote can be looked at.
    fn end_at_home(mut self) -> (std::process::ExitStatus, String, tempfile::TempDir) {
        let end = Instant::now() + Duration::from_secs(20);
        let status = loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < end, "still running: {:?}", self.text());
            std::thread::sleep(Duration::from_millis(10));
        };
        // 最後那些字可能還在路上：等到 sh 的最後一行整行都到了。（以前是 60 毫秒沒有新字就算：機器忙的時候，讀的那條執行緒還沒輪到。）
        // The last bytes may be on their way: wait until sh's last line is there, whole. (It used to be 60 ms with nothing new, too short for the reading thread to get its turn on a busy machine.)
        while !self.text().split_once("\r\nleft: ").is_some_and(|(_, mode)| mode.ends_with('\n')) {
            assert!(Instant::now() < end, "no mode in {:?}", self.text());
            std::thread::sleep(Duration::from_millis(5));
        }
        let all = self.text();
        let (said, mode) = all.split_once("\r\nleft: ").unwrap();
        for flag in ["echo", "icanon", "isig"] {
            assert!(mode.split([' ', ';']).any(|w| w == flag), "the terminal was left without {flag}: {mode:?}");
        }
        (status, said.to_string(), self.home.take().unwrap())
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

/// 選完、開始之前那一頁都有的一行；在它上面按 Enter = 照預設開始。/ A line of the page between the pick and the start; Enter there starts with the defaults.
const PAGE: &str = "More options: telepy";
const GO: (&str, &str) = (PAGE, "\r");

/// 換到另一個畫面 / 回到原本的畫面。/ To the other screen, and back to the one that was there.
const OPEN: &str = "\x1b[?1049h";
const CLOSE: &str = "\x1b[?1049l\x1b[?25h";

/// 最後留在畫面上的字，沒有顏色碼：整行擦掉的就沒有了（轉圈那一行，要等一下子才會有）；沒擦掉的，和黏在它後面的，都還在。
/// What stays on screen in the end, without the colour codes: a line that was wiped whole is gone (a turning one, there only when something took a moment); one that was not, and what got stuck behind it, are not.
fn printed(s: &str) -> String {
    let mut lines = s.split("\r\x1b[2K").map(|part| strip(part).replace('\r', ""));
    let first = lines.next().unwrap();
    lines.fold(first, |mut left, next| {
        left.truncate(left.rfind('\n').map_or(0, |at| at + 1));
        left + &next
    })
}

/// 選單關掉之後印在原本畫面上的字；每次打開都要先關掉才能再開。/ What was printed on the screen that was there, after the menu closed; every menu closes before another opens.
fn after_menu(all: &str) -> String {
    let mut parts = all.split(OPEN);
    assert!(!parts.next().unwrap().contains(CLOSE), "closed before it opened: {all:?}");
    let menus: Vec<_> = parts.collect();
    assert!(!menus.is_empty() && menus.iter().all(|m| m.matches(CLOSE).count() == 1), "each menu closes before the next opens: {all:?}");
    printed(all.rsplit(CLOSE).next().unwrap())
}

const DOWN: &str = "\x1b[B";

#[test]
fn a_device_is_picked_with_the_keys_and_the_full_command_is_shown() {
    let url = devices();
    // (指令、先等到的字、按的鍵、之後印的那一行) / (command, what to wait for, keys, the line printed after)
    let cases: &[(&[&str], &[(&str, &str)], &str)] = &[
        (&["ssh"], &[("Choose a device for ssh", "\r")], "→ telepy ssh box@pi\n"),
        (&["sftp"], &[("Choose a device for sftp", "BO\r")], "→ telepy sftp box@pi\n"),
        (&["ssh", "-N", "-L", "8080:localhost:80"], &[("Choose a device", "\r")], "→ telepy ssh box@pi -N -L 8080:localhost:80\n"),
        (&["ssh", "--", "uptime"], &[("Choose a device", "\r")], "→ telepy ssh box@pi -- …\n"),
        (&["ssh"], &[("Choose a device", DOWN), ("Choose a device", "\r"), ("Choose an account", DOWN), ("backup", "\r")], "→ telepy ssh nas@backup\n"),
        // Tab 補完名稱，← → 翻頁（這裡只有一頁）。/ Tab completes the name, ← → turn pages (there is only one here).
        (&["ssh"], &[("Choose a device", "n"), ("Tab complete", "\t\x1b[C\x1b[D\r"), ("Choose an account", "\r")], "→ telepy ssh nas@admin\n"),
        (&["ssh", "nas"], &[("Choose an account", "\r")], "→ telepy ssh nas@admin\n"),
        (&["vpn", "nas", "--over", "proxy", "--check"], &[("Choose an account", "\r")], "→ telepy vpn nas@admin --over proxy --check\n"),
        (&["vpn", "--over", "proxy", "--check"], &[("Choose a device", "nas\r"), ("Choose an account", "\r"), GO], "→ telepy vpn nas@admin --over proxy --check\n"),
        (&["vpn", "10.9.0.0/24", "--check"], &[("Choose a device for the VPN", "\r"), GO], "→ telepy vpn box@pi 10.9.0.0/24 --check\n"),
    ];
    std::thread::scope(|scope| {
        for (args, steps, want) in cases {
            let url = &url;
            scope.spawn(move || {
                let mut t = Terminal::open(url, args, &[]);
                for (seen, keys) in *steps {
                    t.wait_for(seen);
                    t.press(keys);
                }
                let (status, all) = t.end();
                assert!(after_menu(&all).starts_with(want), "{args:?}: {all:?}");
                // 假伺服器不給 ssh 設定：到這裡停。/ The fake server has no ssh config: it stops here.
                assert_eq!(status.code(), Some(1), "{args:?}: {all:?}");
            });
        }
    });
    // `status` 離線的也看得了。/ `status` can look at an offline one too.
    let mut t = Terminal::open(&url, &["status"], &[]);
    t.wait_for("Choose a device");
    t.press("old\r");
    let (status, all) = t.end();
    assert!(status.success() && after_menu(&all).starts_with("→ telepy status old\n"), "{all:?}");
}

/// 這個人在這台伺服器的 ssh 設定檔（`telepy config install` 寫的那一個）在哪裡。/ Where this person's ssh file for this server is (the one `telepy config install` writes).
fn managed_file(home: &std::path::Path, url: &str) -> std::path::PathBuf {
    home.join(".ssh").join(telepy_cli::managed::DIR).join(telepy_cli::managed::file_name(url, 7))
}

/// 一個家目錄，裡面有 `telepy config install` 會寫出來的檔：這幾條通道，`nas` 有兩個主機名。
/// A home holding the file `telepy config install` would have written: these tunnels, `nas` with two host names.
fn installed(url: &str, tunnels: &[(i64, &str)]) -> tempfile::TempDir {
    use telepy_cli::managed::{render, Accounts, Entry, Header};
    let home = tempfile::tempdir().unwrap();
    let mut header = Header::new(url, 7, "nat", "auto");
    header.alias = "srv".to_string();
    header.endpoint = Some(("127.0.0.1".to_string(), "2222".to_string()));
    header.tunnels = tunnels.iter().map(|(id, name)| Entry { id: *id, name: name.to_string(), accounts: Accounts::All }).collect();
    let block = |alias: &str, lines: &str| format!("# >>> telepy {alias} >>>\nHost {alias}\n{lines}# <<< telepy {alias} <<<\n");
    let mut body = block("srv", "    HostName 127.0.0.1\n    Port 2222\n    User telepy\n");
    for (id, name) in tunnels {
        let hosts = if *name == "nas" { vec![name.to_string(), format!("{name}-backup")] } else { vec![name.to_string()] };
        for host in hosts {
            body.push_str(&block(&host, &format!("    HostKeyAlias srv-device-{id}\n    ProxyCommand ssh -W %h:%p srv\n")));
        }
    }
    let file = managed_file(home.path(), url);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, render(&header, &body)).unwrap();
    home
}

/// `config remove` / `config install` 沒說哪幾條：勾出來，印出完整的指令，然後照那條指令做。
/// `config remove` / `config install` without tunnels: they are ticked, the full command is printed, and that command is what runs.
#[test]
fn tunnels_are_ticked_for_config_remove_and_install() {
    let url = devices();
    let all_three = [(1, "box"), (2, "nas"), (3, "old")];
    // 拿掉兩條：空白鍵勾、往下、再勾；檔裡只剩沒勾的那一條。/ Two go: Space, down, Space; the file keeps the one not ticked.
    let home = installed(&url, &all_three);
    let file = managed_file(home.path(), &url);
    let mut t = Terminal::open_in(home, &url, &["config", "remove"], &[]);
    t.wait_for("Take tunnels out of your ssh config");
    t.wait_for("nas, nas-backup");
    t.press(" ");
    t.wait_for("Enter remove 1");
    t.press(&format!("{DOWN}{DOWN} "));
    t.wait_for("3 tunnels, 2 selected");
    t.press("\r");
    let (status, all, _home) = t.end_at_home();
    let said = after_menu(&all);
    assert!(status.success() && said.starts_with("→ telepy config remove box old\n✓ Removed box, old from"), "{all:?}");
    let left = telepy_cli::managed::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(left.intact && left.header.tunnels.iter().map(|e| e.name.as_str()).eq(["nas"]) && !left.body.contains("Host box") && left.body.contains("Host nas-backup"), "{}", left.body);

    // 沒勾就按 Enter 不會拿反白的那一列：說要先勾。打主機名也找得到它的通道；別名 `rm` 照打的印。
    // Enter with nothing ticked never takes the highlighted row: it says to tick first. A host name finds its tunnel; the alias `rm` is printed as typed.
    let mut t = Terminal::open_in(installed(&url, &all_three), &url, &["config", "rm"], &[]);
    t.wait_for("Esc cancel");
    t.press("\r");
    t.wait_for("Select with Space first");
    t.press("backup");
    t.wait_for("1 of 3 tunnels");
    t.press(" \r");
    let (status, all) = t.end();
    assert!(status.success() && after_menu(&all).starts_with("→ telepy config rm nas\n✓ Removed nas (nas, nas-backup) from"), "{all:?}");

    // 取消：什麼都沒動。/ Cancelled: nothing changed.
    let home = installed(&url, &all_three);
    let file = managed_file(home.path(), &url);
    let before = std::fs::read_to_string(&file).unwrap();
    let mut t = Terminal::open_in(home, &url, &["config", "remove"], &[]);
    t.wait_for("Esc cancel");
    t.press(" \x1b");
    let (status, all, _home) = t.end_at_home();
    assert!(status.code() == Some(130) && after_menu(&all).is_empty() && std::fs::read_to_string(&file).unwrap() == before, "{all:?}");

    // install：已經在檔裡的排最後、勾不了；Ctrl+A 勾其餘的全部。假伺服器沒有 ssh 設定，到要設定那一步就停。
    // install: what is in the file already comes last and can't be ticked; Ctrl+A ticks all the rest. The fake server has no ssh config, so it stops when asking for one.
    let (url, paths) = asked(vec![tunnel(1, "box", "online"), tunnel(2, "nas", "online"), tunnel(3, "old", "offline")], Duration::ZERO);
    let mut t = Terminal::open_in(installed(&url, &[(2, "nas")]), &url, &["--color", "always", "config", "install"], &[]);
    t.wait_for("Choose tunnels for your ssh config");
    t.wait_for("installed");
    t.press("\x01");
    t.wait_for("Enter install 2");
    t.press("\r");
    let (status, all) = t.end();
    assert!(status.code() == Some(1) && after_menu(&all).starts_with("→ telepy --color always config install box old\n"), "{all:?}");
    let paths = paths.lock().unwrap().clone();
    assert_eq!(paths.iter().filter(|p| p.contains("/api/reverse/server/dashboard")).count(), 1, "the list is read once: {paths:?}");
    // 整個檔重寫，所以先要的是已經在檔裡的那一條。/ The file is written whole, so the one already in it is asked for first.
    assert_eq!(paths.last().map(String::as_str), Some("/tunnels/server/config/2"), "it went on to install: {paths:?}");

    // 每一條都裝了：沒有東西可以勾，直接說。/ Everything is installed: nothing to tick, and that is said.
    let url = devices();
    let (status, all) = Terminal::open_in(installed(&url, &all_three), &url, &["config", "install"], &[]).end();
    assert!(status.success() && all.contains("Every tunnel you can use is already in") && !all.contains(OPEN), "{all:?}");

    // 已經裝過，這一行只是要換連接埠：照現在的範圍做下去，不出清單，也不是說一句「都在了」就當作做完。還有沒裝的通道
    // 時也一樣，腳本裡也一樣。
    // Installed already, and the line is there to change the port: it goes on with the scope as it is, with no list and
    // without calling "all there" done. The same while tunnels are left to add, and the same from a script.
    for there in [&all_three[..], &[(2, "nas")]] {
        let (url, paths) = asked(vec![tunnel(1, "box", "online"), tunnel(2, "nas", "online"), tunnel(3, "old", "offline")], Duration::ZERO);
        let (status, all) = Terminal::open_in(installed(&url, there), &url, &["config", "install", "--via", "web"], &[]).end();
        let seen = paths.lock().unwrap().clone();
        assert!(status.code() == Some(1) && !all.contains("already in") && !all.contains(OPEN) && seen.last().is_some_and(|p| p.starts_with("/tunnels/server/config/")), "{all:?} {seen:?}");
        let o = command(&url, &["config", "install", "--via", "web"], installed(&url, there).path()).stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.code() == Some(1) && !err.contains("Name the tunnels") && err.contains("/tunnels/server/config/"), "{err}");
    }

    // 一條通道都沒有：說出來，不是一張空的清單。/ No tunnel at all: that is said, not shown as an empty list.
    let nobody = server(Vec::new(), Duration::ZERO);
    for args in [&["config", "install"][..], &["config", "install", "--file", "/nonexistent/own.conf"]] {
        let (status, all) = Terminal::open(&nobody, args, &[]).end();
        assert!(status.code() == Some(1) && all.contains("There are no tunnels you can use.") && !all.contains(OPEN), "{args:?}: {all:?}");
    }

    // `--file`：一樣勾，檔裡有什麼不影響清單。/ `--file`: ticked the same way; what a file holds doesn't change the list.
    let home = installed(&url, &all_three);
    let own = home.path().join("own.conf");
    let mut t = Terminal::open_in(home, &url, &["config", "install", "--file", own.to_str().unwrap()], &[]);
    t.wait_for("○ offline");
    t.press("o");
    t.wait_for("2 of 3 tunnels");
    t.press(&format!("{DOWN} \r"));
    let (status, all) = t.end();
    assert!(status.code() == Some(1) && after_menu(&all).starts_with("→ telepy config install old --file "), "{all:?}");
}

/// 其他只缺「哪一個」的指令：也是選，選完印出完整的指令，然後照那條指令做。
/// The other commands that lack only "which one": picked the same way, the full command printed, and that command is what runs.
#[test]
fn other_commands_pick_the_one_thing_they_were_not_given() {
    let url = devices();
    // (指令、先等到的字與按的鍵、之後印的字、結束碼) / (command, what to wait for and the keys, what is printed after, the exit code)
    // 假伺服器沒有 ssh 設定、錄影檔，也不收掃描與指令：選完走到那一步就停（1；`run` 一台都沒跑成是 255）。
    // The fake server has no ssh config or recording files and takes no scans or commands: after the pick it stops there (1; `run` with no device done is 255).
    let cases: &[(&[&str], &[(&str, &str)], &str, i32)] = &[
        (&["keys", "check"], &[("Choose a device to check your key on", "\r")], "→ telepy keys check box@pi\n", 1),
        (&["keys", "check", "--yes"], &[("Enter check", "nas\r"), ("Choose an account on nas", "\r")], "→ telepy keys check nas@admin --yes\n", 1),
        // 只是看：離線的也選得了。/ Only looking: an offline one can be picked too.
        (&["lan", "ls"], &[("Choose a device to see the hosts behind it", "old\r")], "→ telepy lan ls old\n", 0),
        (&["lan", "map"], &[("Choose a device to map its networks", "\r")], "→ telepy lan map box\n", 0),
        (&["lan", "scan", "--subnet", "192.168.1.0/24"], &[("Enter scan", "\r"), GO], "→ telepy lan scan box --subnet 192.168.1.0/24\n", 1),
        (&["lan", "schedule", "--every", "6h"], &[("Choose a device for the scheduled scan", "\r")], "→ telepy lan schedule box --every 6h\n", 1),
        // 打使用者的名字找到那個 session。/ Typing the user's name finds the session.
        (&["sessions", "end"], &[("End a live session", "bob"), ("1 of 2 sessions", "\r")], "→ telepy sessions end 15\n✓ Ended session 15.\n", 0),
        (&["recordings", "play", "--speed", "4"], &[("Play a recording", "\x1b[B\r"), GO], "→ telepy recordings play 5 --speed 4\n", 1),
        // 兩樣都沒說：先裝置、再它後面的主機，都定了才印一次。/ Neither named: the device, then a host behind it, printed once when both are settled.
        (&["lan", "wake"], &[("Choose a device, then a host behind it", "\r"), ("Choose a host behind box", "printer\r")], "→ telepy lan wake box printer\n", 1),
        // 沒有名字的主機寫它的位址。/ A host without a name is written by its address.
        (&["lan", "show", "box"], &[("Choose a host behind box", "\r")], "→ telepy lan show box 192.168.1.1\n", 0),
        (&["lan", "remove", "box"], &[("Enter remove", "631\r")], "→ telepy lan remove box printer\n", 1),
        (&["run"], &[("Choose a device to run it on", "\r"), ("Choose a snippet to run on box", "up\r")], "→ telepy run up box\n", 255),
        (&["run", "disk", "--timeout", "5"], &[("Choose a device to run it on", "\r")], "→ telepy run disk box --timeout 5\n", 255),
        (&["browse", "close"], &[("Choose a browser", "\r")], "→ telepy browse close b-1\n✓ Closed b-1.\n", 0),
        // 打網頁的標題找到那個 port；轉到位址，標籤不一定讀得回來。/ Typing the page's title finds the port; it forwards to the address, as a label may not read back.
        (&["forward"], &[("Choose a device to forward through", "\r"), ("Choose what to reach behind box", "luci\r"), GO], "→ telepy forward box@pi 192.168.1.1:80\n", 1),
        (&["forward", "box", "--local", "0"], &[("Choose what to reach behind box", "print\r")], "→ telepy forward box 192.168.1.20:631 --local 0\n", 1),
        // 通道有好幾個帳號、沒有預設：先問帳號，再選要連到哪裡，印一次。/ A tunnel with several accounts and no default: the account first, then what to reach, printed once.
        (&["forward", "nas"], &[("Choose an account on nas", "\x1b[B\r"), ("Choose what to reach behind nas", "\r"), GO], "→ telepy forward nas@backup 192.168.1.1:80\n", 1),
        // 打的帳號原樣留著，不再接一次。/ A typed account stays as typed, not added again.
        (&["forward", "pi@box"], &[("Choose what to reach behind box", "\r"), GO], "→ telepy forward pi@box 192.168.1.1:80\n", 1),
        // `ssh box/`：選裝置後面的一台。沒看到 SSH 的列著但選不了，所以 Enter 落在有 SSH 的那一台；印出來的是位址，port 是
        // 掃描認出 SSH 的那個（跟存的不一樣才寫）。/ `ssh box/`: a host behind the device is picked. One no SSH was seen
        // on is listed and can't be taken, so Enter lands on the one with SSH; the address is printed, with the port a
        // scan knew as SSH (written because it is not the saved one).
        (&["ssh", "box/"], &[("Choose a host behind box to open a shell on", "\r")], "→ telepy ssh box/192.168.1.30:2222\n", 1),
        // 好幾個帳號、沒有預設：先問帳號，再選主機，印一次。/ Several accounts and no default: the account first, then the host, printed once.
        (&["ssh", "nas/"], &[("Choose an account on nas", "\x1b[B\r"), ("Choose a host behind nas to open a shell on", "nas\r")], "→ telepy ssh nas@backup/192.168.1.30:2222\n", 1),
        // 主機說好了、帳號沒說：一樣問帳號，印的時候主機那一段照打的留著。/ The host named and the account not: the account is asked all the same, and the host's part stays as typed in what is printed.
        (&["ssh", "nas/admin@192.168.1.30"], &[("Choose an account on nas", "\x1b[B\r")], "→ telepy ssh nas@backup/admin@192.168.1.30\n", 1),
    ];
    std::thread::scope(|scope| {
        for (args, steps, want, code) in cases {
            let url = &url;
            scope.spawn(move || {
                let mut t = Terminal::open(url, args, &[]);
                for (seen, keys) in *steps {
                    t.wait_for(seen);
                    t.press(keys);
                }
                let (status, all) = t.end();
                assert!(after_menu(&all).starts_with(want), "{args:?}: {all:?}");
                assert_eq!(status.code(), Some(*code), "{args:?}: {all:?}");
            });
        }
    });
    // 掃描要連得上的裝置：離線的選不了。/ A scan needs a device that is reachable: an offline one can't be picked.
    let mut t = Terminal::open(&url, &["lan", "scan"], &[]);
    t.wait_for("Enter scan");
    t.press("old");
    t.wait_for("Only offline devices match");
    t.press("\r\x1b");
    let (status, all) = t.end();
    assert!(status.code() == Some(130) && after_menu(&all).is_empty(), "{all:?}");
    // 沒有東西可以選：說出來，不是一張空的清單。/ Nothing to pick from: that is said, not shown as an empty list.
    let empty = server(Vec::new(), Duration::ZERO);
    for (args, said) in [(&["sessions", "end"][..], "There are no live sessions to end."), (&["recordings", "play"], "There are no recordings to play."), (&["keys", "check"], "There are no tunnels you can use.")] {
        let (status, all) = Terminal::open(&empty, args, &[]).end();
        assert!(status.code() == Some(1) && all.contains(said) && !all.contains(OPEN), "{args:?}: {all:?}");
    }
}

/// `config install` 只帶旗標（照現有的範圍做）、而檔裡的通道都不在 Telepy 了：寫出來的檔一台主機都沒有。照實說，
/// 不印「寫了 0 台：。連線方式：ssh 」那種句子。
/// `config install` with flags only (the scope as it is), when none of the file's tunnels is in Telepy any more: the
/// file is written without a single host. That is what is said, not a "Wrote 0 hosts: . Connect with: ssh " sentence.
#[test]
fn an_install_that_leaves_no_host_says_so() {
    let url = devices();
    let home = installed(&url, &[(9, "gone")]);
    let o = command(&url, &["config", "install", "--via", "ssh"], home.path()).stdin(Stdio::null()).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success() && err.contains("with no hosts in it") && err.contains("left out: gone") && !err.contains("Connect with") && !err.contains("SSH port"), "{err}");
}

/// 一個家目錄，裡面是 `telepy login` 用瀏覽器登入後存的東西（`admin users …` 不收 API token）。
/// A home holding what `telepy login` stores after a browser sign-in (`admin users …` takes no API token).
fn signed_in(url: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("config.json"), json!({ "server": url, "kind": "oauth", "client_id": "cli", "username": "nat", "store": "file" }).to_string()).unwrap();
    std::fs::write(config.join("credentials.json"), json!({ url: { "access": "at_test", "expires_at": 4_102_444_800_i64 } }).to_string()).unwrap();
    home
}

/// `admin users approve` / `decline` 沒說是誰：從等著核准的註冊裡選（已經核准的不在裡面），印出完整的指令，問驗證碼，
/// 然後才對選的那一個做。用 API token 的話在選單之前就被拒絕。
/// `admin users approve` / `decline` without a name: one of the sign-ups waiting is picked (an approved one is not
/// listed), the full command is printed, the code is asked for, and only then is it done to the one picked. With an API
/// token it is refused before any menu.
#[test]
fn an_administrator_picks_the_sign_up_to_approve_or_decline() {
    let (url, paths) = asked(vec![tunnel(1, "box", "online")], Duration::ZERO);
    for (word, keys, name, id, said) in [("approve", "\r", "carol", 9, "Approved carol: they can sign in now."), ("decline", "dav\r", "dave", 8, "Declined dave's sign-up.")] {
        let mut t = Terminal::open_in(signed_in(&url), &url, &["admin", "users", word], &[("TELEPY_TOKEN", "")]);
        t.wait_for(&format!("Enter {word}"));
        let menu = strip(&t.text());
        assert!(menu.contains(&format!("Choose a sign-up to {word}")) && menu.contains("2 sign-ups") && menu.contains("METHOD") && menu.contains("ops team") && !menu.contains("erin"), "{word}: {menu:?}");
        assert!(!paths.lock().unwrap().iter().any(|p| p.starts_with("/api/user/registrations/")), "{word}: nothing is done before the pick and the code");
        t.press(keys);
        t.wait_for("recovery code: ");
        assert!(!paths.lock().unwrap().iter().any(|p| p.starts_with("/api/user/registrations/")), "{word}: nothing is done before the code");
        t.press("123456\r");
        let (status, all) = t.end();
        assert!(status.success() && after_menu(&all).starts_with(&format!("→ telepy admin users {word} {name}\n")) && all.contains(said), "{word}: {all:?}");
        assert_eq!(paths.lock().unwrap().iter().filter(|p| p.starts_with("/api/user/registrations/")).cloned().collect::<Vec<_>>(), [format!("/api/user/registrations/{id}/{word}")], "{word}");
        paths.lock().unwrap().clear();
    }
    let (status, all) = Terminal::open(&url, &["admin", "users", "approve"], &[]).end();
    assert!(status.code() == Some(1) && !all.contains(OPEN) && paths.lock().unwrap().iter().all(|p| !p.starts_with("/api/user/")), "an API token: {all:?}");
}

/// 終端機打不出任何一種碼的管理員（只有 passkey，復原碼用光了）：選之前就說，也說該去哪裡，不叫人打一組已經沒有的復原碼。
/// An administrator who can type no code in a terminal (a passkey only, the recovery codes used up) hears so before the pick, and where to go;
/// nobody is told to type a recovery code there isn't.
#[test]
fn an_administrator_with_no_code_to_type_is_sent_to_the_web_app() {
    let (url, paths) = asked(vec![tunnel(1, "passkey", "online")], Duration::ZERO);
    let (status, all) = Terminal::open_in(signed_in(&url), &url, &["admin", "users", "approve"], &[("TELEPY_TOKEN", "")]).end();
    assert!(status.code() == Some(1) && !all.contains(OPEN), "{all:?}");
    assert!(all.contains("your recovery codes are used up") && all.contains(&format!("{url}/tunnels?prefs=security")), "{all:?}");
    assert!(paths.lock().unwrap().iter().all(|p| !p.starts_with("/api/user/")), "{all:?}");
}

/// `telepy proxy` 沒說從哪一台出去：選，帳號沒有預設再選帳號；管線照舊拿到清單。
/// `telepy proxy` without a tunnel: it is picked, then the account when there is no default; a pipe gets the list as before.
#[test]
fn the_proxy_asks_which_device_to_leave_through() {
    let url = devices();
    let mut t = Terminal::open(&url, &["proxy", "-p", "0"], &[]);
    t.wait_for("Choose a device to leave through");
    // 不能用的排最後，寫著原因。/ What can't be used is last, with the reason.
    t.wait_for("offline");
    t.press("nas\r");
    t.wait_for("Choose an account on nas");
    t.press("\x1b[B\r");
    // port 已經說了：那一頁只剩要不要開瀏覽器。/ The port was said: all the page has left is whether to open a browser.
    t.wait_for(PAGE);
    assert!(!strip(&t.text()).contains("Port on this computer"));
    t.press("\r");
    t.wait_for("→ telepy proxy nas@backup -p 0");
    // 選完就照那條指令開始；這裡不等它連上（假伺服器沒有 proxy 的那一端）。/ After the pick it starts as that command would; no waiting for a connection here (the fake server has no proxy end).
    t.signal(libc::SIGTERM);
    let (_, all) = t.end();
    assert!(after_menu(&all).starts_with("→ telepy proxy nas@backup -p 0\n"), "{all:?}");
    // 管線、`--json`：照舊是清單。/ A pipe, `--json`: the list, as before.
    let o = command(&url, &["proxy"], tempfile::tempdir().unwrap().path()).stdin(Stdio::null()).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success() && out.contains("TUNNEL") && out.contains("nas") && out.contains("offline"), "{o:?}");
    let (status, all) = Terminal::open(&url, &["proxy", "--json"], &[]).end();
    assert!(status.success() && all.contains("\"enabled\": true") && !all.contains(OPEN), "{all:?}");
}

/// 選了裝置還不會開始：先看到會怎麼做、預設是哪個、還能選什麼（`--lan-only`）。Esc 回去再選一台；換過的印在指令上。
/// 打完整的指令、說了哪一台的，都跟以前一樣馬上做。
/// A device picked is not yet started: how it is about to work is shown first, which are the defaults and what else there
/// is (`--lan-only`). Esc goes back to pick another; what was changed is in the printed command. A command that names its
/// device starts at once, as before.
#[test]
fn a_pick_shows_how_it_will_start() {
    let lan = |mut t: Value, ip: &str| {
        t["endpoint"] = json!({ "lan": [{ "iface": "eth0", "ip": ip, "prefix": 24 }] });
        t
    };
    let two = vec![lan(tunnel(1, "box", "online"), "10.77.1.2"), lan(tunnel(2, "nas", "online"), "10.77.2.2")];
    let url = server(two.clone(), Duration::ZERO);
    let mut t = Terminal::open(&url, &["vpn"], &[]);
    t.wait_for("Choose a device for the VPN");
    t.press("\r");
    t.wait_for(PAGE);
    let seen = strip(&t.text());
    for want in ["everything --all", "Websites see the device's address", "or the networks behind it --lan-only", "or yes --check", "Will run: telepy vpn box@pi"] {
        assert!(seen.contains(want), "{want:?} in {seen:?}");
    }
    // Esc：回清單，選另一台。/ Esc: back to the list, and another one.
    let page = t.seen.lock().unwrap().len();
    t.press("\x1b");
    t.wait_for_after(page, "Choose a device for the VPN");
    t.press("nas\r");
    t.wait_for("Choose an account on nas");
    t.press("\r");
    t.wait_for("Will run: telepy vpn nas@admin");
    // → 換成只有裝置的網段，走到最後一個換成只試連。/ → for only the device's networks, on to the last one for only a try.
    t.press("\x1b[C\x1b[B\x1b[B\x1b[C");
    t.wait_for("Will run: telepy vpn nas@admin --lan-only --check");
    t.press("\r");
    let (status, all) = t.end();
    // 假伺服器沒有 ssh 設定：到那裡就停。/ The fake server has no ssh config: it stops there.
    assert!(status.code() == Some(1) && after_menu(&all).starts_with("→ telepy vpn nas@admin --lan-only --check\n"), "{all:?}");
    // Ctrl+C：沒有開始，什麼都沒印。/ Ctrl+C: not started, nothing printed.
    let mut t = Terminal::open(&url, &["vpn"], &[]);
    t.wait_for("Choose a device");
    t.press("\r");
    t.wait_for(PAGE);
    t.press("\x03");
    let (status, all) = t.end();
    assert!(status.code() == Some(130) && after_menu(&all).is_empty(), "{all:?}");
    // 只有一條通道：不必選，一樣先看；Esc 就是不做了。/ A single tunnel: nothing to pick, and shown all the same; Esc is a no.
    let person = |url: &str| Terminal::open_in(signed_in(url), url, &["vpn"], &[("TELEPY_TOKEN", "")]);
    let single = server(two[..1].to_vec(), Duration::ZERO);
    let mut t = person(&single);
    t.wait_for("Will run: telepy vpn box");
    t.press("\x1b");
    let (status, all) = t.end();
    assert!(status.code() == Some(130) && after_menu(&all).is_empty(), "{all:?}");
    // 只有一條、要選帳號的：Esc 回到選帳號，再按才是不做了。/ A single one with an account to pick: Esc goes back to the accounts, and only the next one is a no.
    let accounts = server(two[1..].to_vec(), Duration::ZERO);
    let mut t = person(&accounts);
    t.wait_for("Choose an account on nas");
    t.press("\r");
    t.wait_for(PAGE);
    t.seen.lock().unwrap().clear();
    t.press("\x1b");
    t.wait_for("Choose an account on nas");
    t.press("\x1b");
    assert_eq!(t.end().0.code(), Some(130));
    // 用 token、只有一條的（通道 token、容器裡的 API token）：有終端機也不等誰按 Enter。
    // A token with a single tunnel (a tunnel token, an API token in a container): even on a terminal nobody's Enter is waited for.
    let bot = server(vec![lan(tunnel(1, "bot", "online"), "10.77.1.2")], Duration::ZERO);
    for url in [&bot, &single] {
        let (_, all) = Terminal::open(url, &["vpn", "--check"], &[]).end();
        assert!(!all.contains(OPEN) && all.contains("Only its own networks (10.77.1.0/24)? Add --lan-only."), "{all:?}");
    }
    // 名稱寫在 `--` 後面的也選得下去。/ A name typed after a `--` works too.
    let mut t = Terminal::open(&url, &["forward", "--", "box"], &[]);
    t.wait_for("Choose what to reach");
    t.press("\r");
    t.wait_for(PAGE);
    t.press("\r");
    let (_, all) = t.end();
    assert!(after_menu(&all).starts_with("→ telepy forward -- box ") && !all.contains("unexpected argument"), "{all:?}");
    // 說了哪一台：馬上做。/ The device named: at once.
    for args in [&["vpn", "box", "--check"][..], &["forward", "box", "192.168.1.1:80"], &["lan", "scan", "box"], &["recordings", "play", "5"]] {
        let (_, all) = Terminal::open(&url, args, &[]).end();
        assert!(!all.contains(OPEN), "{args:?}: {all:?}");
    }
}

/// 單獨打 `telepy`：一張指令清單。選到的那條指令照打出來的樣子跑，它還缺的由後面的選單接著問；完整的指令只印一次。
/// `telepy` alone: a list of the commands. The one picked runs as if it had been typed, what it still lacks is asked by
/// the menus that follow, and the full command is printed once.
#[test]
fn telepy_alone_lists_the_commands_to_pick_from() {
    let url = devices();
    // (先等到的字與按的鍵、之後印的字的開頭、結束碼) / (what to wait for and the keys, how what is printed after begins, the exit code)
    let cases: &[(&[(&str, &str)], &str, i32)] = &[
        // 不必再問的：印出它的寫法，照跑。/ One that asks nothing more: its line is printed and it runs.
        (&[("What would you like to do?", "ls"), ("List tunnels", "\r")], "→ telepy ls\n", 0),
        // 還缺哪一台：後面的選單問，完整的指令只印那一次。/ Still lacking the device: the next menu asks, and the full command is printed that once.
        (&[("Sign-in", "ssh"), ("A shell or one command", "\r"), ("Choose a device for ssh", "\r")], "→ telepy ssh box@pi\n", 1),
        // 有子指令的再選一層；兩樣都缺的一樣一樣問。/ One with subcommands asks one level further; two things missing are asked one after the other.
        (&[("Esc help", "lan\r"), ("telepy lan: choose what to do", "wake"), ("Wake-on-LAN", "\r"), ("Choose a device, then a host behind it", "\r"), ("Choose a host behind box", "printer\r")], "→ telepy lan wake box printer\n", 1),
        // 不加子指令也能跑的：第一列就是它自己。/ One that runs without a subcommand: itself is the first row.
        (&[("Esc help", "sessions\r"), ("as it is, with nothing more", "\r")], "→ telepy sessions\n", 0),
        // 往下一層再按 Esc 是回上一層，不是離開。/ Esc one level down goes back up, it doesn't leave.
        (&[("Esc help", "keys\r"), ("Esc back", "\x1b"), ("37 commands", "whoami"), ("Who you are", "\r")], "→ telepy whoami\n", 0),
        // 自己有清單、選完不印指令的（`examples`）：由這裡印。/ One with a list of its own that prints no command after it (`examples`): printed here.
        (&[("Esc help", "examples"), ("Examples by topic", "\r"), ("What do you want to do?", "\x1b")], "→ telepy examples\n", 130),
        // 要的不只是「哪一個」的指令：照舊是它的說明，不印一行照打也跑不起來的指令。
        // A command that needs more than "which one": its help as before, with no line that would not run when typed either.
        (&[("Esc help", "exec"), ("Run a command on one or many", "\r")], "", 2),
        // `login` 缺的是伺服器的網址：這個測試的環境裡有（`TELEPY_URL`），就用它，印出照打就能跑的那一行。沒有的話會問，見
        // `login_asks_for_the_address_it_was_not_given`。
        // What `login` lacks is the server's address: this test's environment has one (`TELEPY_URL`), so that is it, and the
        // line that runs when typed is printed. Without one it asks: `login_asks_for_the_address_it_was_not_given`.
        (&[("Esc help", "login"), ("Sign in: in a browser", "\r")], "→ telepy login http://127.0.0.1:", 0),
        // Ctrl+C 在哪一層都是離開，什麼都不印。/ Ctrl+C leaves at whatever level, with nothing printed.
        (&[("Esc help", "\x03")], "", 130),
        (&[("Esc help", "lan\r"), ("Esc back", "\x03")], "", 130),
    ];
    std::thread::scope(|scope| {
        for (steps, want, code) in cases {
            let url = &url;
            scope.spawn(move || {
                let mut t = Terminal::open(url, &[], &[]);
                let mut before = String::new();
                for (seen, keys) in *steps {
                    t.wait_for(seen);
                    // 等到的字可能是上一張清單留下的：先收起來再按，下一步才等得到新的。/ What was waited for may be left from the list before: put it aside first, so the next step waits for something new.
                    before.push_str(&String::from_utf8_lossy(&std::mem::take(&mut *t.seen.lock().unwrap())));
                    t.press(keys);
                }
                let (status, all) = t.end();
                let said = printed(all.rsplit(CLOSE).next().unwrap());
                let whole = strip(&format!("{before}{all}")).replace('\r', "");
                // 完整的指令只印一次（在最後一張清單關掉之後，或它自己有清單時在那之前）；沒有可以照打的指令就一次都不印。
                // The full command is printed once (after the last list closed, or before a list of the command's own); with no command that could be typed, not at all.
                assert!(whole.contains(want) && whole.matches("→ telepy").count() == usize::from(!want.is_empty()), "{steps:?}: {whole:?}");
                assert_eq!(status.code(), Some(*code), "{steps:?}: {all:?}");
                match (want.is_empty(), code) {
                    (true, 130) => assert_eq!(said, "", "{steps:?}"),
                    (true, _) => assert!(said.contains("Usage: telepy"), "{steps:?}: {all:?}"),
                    _ => {}
                }
            });
        }
    });
    // 在最上層按 Esc：印的就是接到管線時的那一份，結束碼也一樣。（測試的環境裡有伺服器與 token，clap 這時說的是「少了子
    // 指令」；都沒有時是整份說明。兩種都由 clap 自己印，這裡只確認跟管線一樣。）
    // Esc at the top: what a pipe gets, with the same exit code. (With a server and a token in the environment, as in this
    // test, clap says a subcommand is missing; with neither it is the whole help. clap prints both itself: all that is
    // checked here is that it is what a pipe gets.)
    let piped = command(&url, &[], tempfile::tempdir().unwrap().path()).stdin(Stdio::null()).output().unwrap();
    let help = String::from_utf8_lossy(&piped.stderr).into_owned();
    assert!(help.contains("Usage: telepy") && !help.contains(OPEN) && piped.status.code() == Some(2), "{help}");
    let mut t = Terminal::open(&url, &[], &[]);
    t.wait_for("Esc help");
    t.press("\x1b");
    let (status, all) = t.end();
    let said = after_menu(&all);
    let words = |text: &str| text.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    assert!(status.code() == piped.status.code() && words(&said) == words(&help) && !said.contains('→'), "{all:?}");
    // 不能問的地方沒有清單。/ No list where nobody can be asked.
    for more in [&[("CI", "true")][..], &[("TELEPY_PLAIN", "1")], &[("TERM", "dumb")]] {
        let (status, all) = Terminal::open(&url, &[], more).end();
        assert!(status.code() == piped.status.code() && all.contains("Usage:") && !all.contains(OPEN), "{more:?}: {all:?}");
    }
}

/// `telepy login` 沒寫網址：在終端機上問。不是網址的、連不上的都說為什麼再問一次；貼上某一頁的網址只留到主機與埠；
/// 問完印出照打就能跑的那一行（token 不印）。登出之後還記得是哪一台，Enter 就用它。Ctrl+D、Ctrl+C 什麼都不做。從指令清單
/// 選進來的也問，而且多按的那一下 Enter 不算回答。
/// `telepy login` without an address asks for it on a terminal. What is no address, or can't be reached, is answered
/// with why and asked for again; a page's address pasted in is cut down to host and port; the line that runs when
/// typed follows (without the token). After signing out the server is still remembered, and Enter takes it. Ctrl+D
/// and Ctrl+C do nothing. Coming through the command list it asks too, and a second Enter is no answer.
#[test]
fn login_asks_for_the_address_it_was_not_given() {
    let url = devices();
    let question = "Telepy server address";
    // 問了第幾次才往下打。/ Type on only once it has asked that many times.
    let asked = |t: &Terminal, times: usize| {
        let end = Instant::now() + Duration::from_secs(20);
        while strip(&t.text()).matches(question).count() < times {
            assert!(Instant::now() < end, "asked fewer than {times} times: {:?}", t.text());
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let signed_in = |home: &tempfile::TempDir| std::fs::read_to_string(home.path().join("config/config.json")).unwrap_or_default();
    let nobody = [("TELEPY_URL", ""), ("TELEPY_TOKEN", "")];
    let with_token = ["login", "--with-token", "tpt_test"];

    let mut t = Terminal::open(&url, &with_token, &nobody);
    t.wait_for("Telepy server address (for example telepy.example.com): ");
    t.press("two words\r");
    asked(&t, 2);
    t.press("\r");
    asked(&t, 3);
    t.press("127.0.0.1:1\r");
    asked(&t, 4);
    t.press(&format!("  {url}/tunnels/3?tab=keys \r"));
    let (status, said, home) = t.end_at_home();
    let said = strip(&said);
    assert!(status.success(), "{said}");
    assert!(said.contains("\"two words\" is not a server address") && said.contains("127.0.0.1:1"), "{said}");
    assert!(said.contains(&format!("→ telepy login {url} --with-token …")) && said.matches("→ telepy").count() == 1, "{said}");
    assert!(said.contains(&format!("Signed in to {url} as nat")), "{said}");
    let prefs = std::fs::read_to_string(home.path().join("config/prefs.json")).unwrap();
    assert!(prefs.contains(&format!("\"last_server\": \"{url}\"")), "{prefs}");

    // 登入著：預設是那一台。打錯之後多按的那一下 Enter（跟網址一起送進來，問題再出現之前就在了）不算回答：算的話就直接用
    // 預設的那一台登入、結束碼 0 了。Ctrl+D = 不做了，登入還在。
    // Signed in: that server is the default. After a wrong address, one more Enter (sent along with it, so there before
    // the question came back) is no answer: if it were, this would sign in to the default and end with 0. Ctrl+D = never
    // mind, and the sign-in stays.
    let before = signed_in(&home);
    let mut t = Terminal::open_in(home, &url, &with_token, &nobody);
    t.wait_for(&format!("Telepy server address [{url}]: "));
    t.press("127.0.0.1:1\r\r");
    asked(&t, 2);
    t.press("\x04");
    let (status, said, home) = t.end_at_home();
    assert!(status.code() == Some(130) && !said.contains("Signed in") && signed_in(&home) == before && !before.is_empty(), "{said}");

    // 登出之後還記得；Enter 就用它。/ Still remembered after signing out; Enter takes it.
    let o = command(&url, &["logout"], home.path()).env_remove("TELEPY_URL").env_remove("TELEPY_TOKEN").stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success() && signed_in(&home).is_empty(), "{o:?}");
    let mut t = Terminal::open_in(home, &url, &with_token, &nobody);
    t.wait_for(&format!("Telepy server address [{url}]: "));
    t.press("\r");
    let (status, said, _home) = t.end_at_home();
    assert!(status.success() && strip(&said).contains(&format!("Signed in to {url} as nat")), "{said}");

    // Ctrl+C：跟任何提問一樣就是結束，什麼都沒存。/ Ctrl+C ends it as at any question, with nothing stored.
    let mut t = Terminal::open(&url, &with_token, &nobody);
    t.wait_for(question);
    t.press("\x03");
    let (status, said, home) = t.end_at_home();
    assert!(status.code() == Some(130) && !said.contains("Signed in") && signed_in(&home).is_empty(), "{said}");

    // 從指令清單選 `login`、Enter 連按兩下，這台電腦又記得上次的伺服器：第二下不算回答（算的話就直接登入、結束碼 0 了）。
    // `login` picked from the command list with Enter pressed twice, on a computer that remembers the last server: the
    // second is no answer (if it were, this would sign in at once and end with 0).
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("config")).unwrap();
    std::fs::write(home.path().join("config/prefs.json"), json!({ "last_server": url }).to_string()).unwrap();
    let mut t = Terminal::open_in(home, &url, &[], &[("TELEPY_URL", "")]);
    t.wait_for("Esc help");
    t.press("login");
    t.wait_for("Sign in: in a browser");
    t.press("\r\r");
    t.wait_for(&format!("Telepy server address [{url}]: "));
    t.press("\x04");
    let (status, said, home) = t.end_at_home();
    assert!(status.code() == Some(130) && !said.contains("Signed in") && signed_in(&home).is_empty(), "{said}");
    // 這次回答了：印出照打就能跑的那一行，登入。/ Answered this time: the line that runs when typed, and the sign-in.
    let mut t = Terminal::open_in(home, &url, &[], &[("TELEPY_URL", "")]);
    t.wait_for("Esc help");
    t.press("login");
    t.wait_for("Sign in: in a browser");
    t.press("\r");
    t.wait_for(&format!("Telepy server address [{url}]: "));
    t.press("\r");
    let (status, said) = t.end();
    let said = strip(&said);
    assert!(status.success() && said.contains(&format!("→ telepy login {url}")) && said.matches("→ telepy").count() == 1 && said.contains("Signed in to"), "{said}");
}

/// 要登入的指令，在終端機上：沒登入、存著的登入不見了、過期了，都在開始之前問要不要當場登入；說不要（或沒回答）就是
/// 原本那個錯誤與結束碼。不在終端機上、要了給程式讀的格式、在 CI、給了 token：不問，跟以前一個字都不差。（說「好」之後
/// 真的登入、指令照跑，在 `tests/samples.rs` 對真的伺服器跑。）
/// A command that needs a sign-in, on a terminal: not signed in, the stored sign-in gone, or expired, it offers to sign
/// in right there before it starts; a no (or no answer) is the error and the exit code it always was. Without a
/// terminal, with a format for programs, in CI or with a token it asks nothing, to the letter as before. (A yes that
/// signs in and lets the command go on runs against the real server in `tests/samples.rs`.)
#[test]
fn a_command_offers_to_sign_in_before_it_starts() {
    let url = devices();
    let nothing = || tempfile::tempdir().unwrap();
    // 登入過、存著的那一份不見了。/ Signed in once, and what was stored is gone.
    let gone = || {
        let home = signed_in(&url);
        std::fs::remove_file(home.path().join("config/credentials.json")).unwrap();
        home
    };
    // 存取權杖早就到期，要先換新的（這台假伺服器會拒絕）。/ An access token long due, to be renewed first (which this fake server refuses).
    let due = || {
        let home = signed_in(&url);
        std::fs::write(home.path().join("config/credentials.json"), json!({ &url: { "access": "at_old", "refresh": "rt_old", "expires_at": 1 } }).to_string()).unwrap();
        home
    };
    let (nobody, no_token) = ([("TELEPY_URL", ""), ("TELEPY_TOKEN", "")], [("TELEPY_TOKEN", "")]);
    let not_signed_in = format!("Not signed in to {url}. Sign in now? [Y/n] ");
    let is_gone = format!("The stored sign-in for {url} is gone. Sign in again now? [Y/n] ");
    let expired = format!("Your sign-in to {url} has expired. Sign in again now? [Y/n] ");
    let run_first = format!("Not signed in. Run `telepy login {url}` first.");
    let gone_error = format!("The stored sign-in for {url} is gone. Run `telepy login {url}` again.");
    // 錯誤會照終端機的寬度折行：比的時候不看在哪裡折。/ An error is wrapped to the terminal's width: where it breaks is not compared.
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    // (家目錄, 環境, 指令, 等到的問題, 按的鍵, 結束碼, 之後說的) / (the home, the environment, the command, the question waited for, the keys, the exit code, what it says then)
    type Case<'a> = (&'a (dyn Fn() -> tempfile::TempDir + Sync), &'a [(&'a str, &'a str)], &'a [&'a str], &'a str, &'a str, i32, &'a str);
    let asked: &[Case] = &[
        (&nothing, &nobody, &["ls"], "Telepy server address (for example telepy.example.com): ", "\x04", 1, "Not signed in. Run `telepy login <url>` first."),
        (&nothing, &no_token, &["ls"], &not_signed_in, "n\r", 1, &run_first),
        (&nothing, &no_token, &["whoami"], &not_signed_in, "\x04", 1, &run_first),
        (&nothing, &no_token, &["ssh"], &not_signed_in, "no\r", 1, &run_first),
        (&gone, &nobody, &["status"], &is_gone, "n\r", 1, &gone_error),
        (&due, &nobody, &["ls"], &expired, "n\r", 3, "Your sign-in expired"),
        (&due, &no_token, &["sessions"], &expired, "\x04", 3, "Your sign-in expired"),
    ];
    std::thread::scope(|scope| {
        for (home, more, args, question, keys, code, then) in asked {
            let url = &url;
            let flat = &flat;
            scope.spawn(move || {
                let mut t = Terminal::open_in(home(), url, args, more);
                t.wait_for(question);
                t.press(keys);
                let (status, said) = t.end();
                let said = strip(&said).replace('\r', "");
                let after = said.split_once(question).map(|(_, after)| after.to_string()).unwrap_or_default();
                assert_eq!(status.code(), Some(*code), "{args:?}: {said}");
                assert!(flat(&after).contains(then) && !said.contains("Signed in") && !said.contains(OPEN), "{args:?}: {said}");
            });
        }
    });
    // 問題出現之前就按了的 Enter（在 shell 裡先打的，或等續期時按的）不算回答：算的話就是「好」，接著去登入（結束碼不會是 3）。
    // An Enter pressed before the question appeared (typed ahead in the shell, or while the renewal was awaited) is no
    // answer: if it were, it would be a yes and a sign-in would follow (and the exit code would not be 3).
    let mut t = Terminal::open_in(due(), &url, &["ls"], &[("TELEPY_URL", ""), ("TELEPY_TOKEN", ""), ("TELEPY_NO_BROWSER", "1")]);
    t.press("\r");
    t.wait_for(&expired);
    t.press("n\r");
    let (status, said) = t.end();
    assert!(status.code() == Some(3) && flat(&strip(&said)).contains("Your sign-in expired"), "{said}");
    // 本來登入著、只是過期了的人：不先問語言（那是第一次登入才問的），直接問要不要重新登入。
    // Somebody who was signed in and whose sign-in expired is not asked for the language first (that is the first
    // sign-in's question): the question is whether to sign in again.
    // （英文的電腦才看得出來：別的語言的電腦，更新後第一次執行就記下「跟著電腦」了，本來就不會再問。）
    // (Only an English computer shows it: on any other, the first run after an update has noted "follow the computer"
    // already, and nothing would be asked anyway.)
    let mut t = Terminal::open_in(due(), &url, &["ls"], &[("TELEPY_URL", ""), ("TELEPY_TOKEN", ""), ("TELEPY_LANG", ""), ("LC_ALL", "en_US.UTF-8"), ("LANG", "en_US.UTF-8")]);
    t.wait_for("[Y/n]");
    t.press("n\r");
    let (status, said) = t.end();
    assert!(status.code() == Some(3) && said.contains(&expired) && !said.contains("[1-3"), "{said}");
    // 從沒登入過的電腦（英文的）：先問語言，而且那張選單也不吃先按的 Enter（吃了就直接選了標著的那個、往下問網址）。
    // A computer that never signed in (an English one): the language comes first, and that menu takes no Enter typed
    // ahead either (taking it would pick the marked one and go on to the address).
    let mut t = Terminal::open(&url, &["ls"], &[("TELEPY_URL", ""), ("TELEPY_TOKEN", ""), ("TELEPY_LANG", ""), ("LC_ALL", "en_US.UTF-8"), ("LANG", "en_US.UTF-8")]);
    t.press("\r");
    t.wait_for("[1-3, Enter = 1]");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!strip(&t.text()).contains("server address"), "{:?}", t.text());
    t.press("1\r");
    t.wait_for("Telepy server address (for example telepy.example.com): ");
    t.press("\x04");
    let (status, said) = t.end();
    // 網址只問了一次：選單吃了那下 Enter 的話，「1」會被當成網址，然後再問一次。/ The address was asked for once: had the menu taken that Enter, the "1" would have been read as an address, and it would have asked again.
    assert!(status.code() == Some(1) && flat(&strip(&said)).contains("Not signed in. Run `telepy login <url>` first.") && strip(&said).matches("Telepy server address").count() == 1, "{said}");
    // 不問的：沒有終端機、要了 `--json` / `--plain`、在 CI、終端機吃不下控制碼、給了 token（這台電腦沒登入也照跑）。
    // Not asked: no terminal, `--json` / `--plain`, CI, a terminal that takes no control codes, a token given (it runs with nobody signed in on this computer).
    type Quiet<'a> = (&'a (dyn Fn() -> tempfile::TempDir + Sync), &'a [(&'a str, &'a str)], &'a [&'a str], i32, &'a str);
    let never: &[Quiet] = &[
        (&nothing, &no_token, &["ls", "--json"], 1, &run_first),
        (&nothing, &no_token, &["--plain", "ls"], 1, &run_first),
        (&nothing, &[("TELEPY_TOKEN", ""), ("CI", "true")], &["ls"], 1, &run_first),
        (&nothing, &[("TELEPY_TOKEN", ""), ("TERM", "dumb")], &["ls"], 1, &run_first),
        (&gone, &[("TELEPY_TOKEN", ""), ("CI", "1")], &["ls"], 1, &gone_error),
        (&due, &no_token, &["ls", "--json"], 3, "Your sign-in expired"),
        (&nothing, &[], &["ls"], 0, "box"),
        // 說了要用 token 檔（旁邊的 `TELEPY_TOKEN` 是空的，檔就沒被讀）：那是腳本的登入方式，不問。
        // A token file was named (beside an empty `TELEPY_TOKEN`, so the file went unread): that is how a script signs in, and nothing is asked.
        (&nothing, &no_token, &["--token-file", "/nonexistent/token", "ls"], 1, &run_first),
        // 給登入 shell 的啟動腳本用的報告：卡在問題上的話，每個新終端機都開不起來。/ The report a login shell's start-up script runs: stuck on a question, no new terminal would open.
        (&nothing, &no_token, &["config", "update", "--check"], 2, &run_first),
        (&due, &no_token, &["config", "update", "--check"], 3, "Your sign-in expired"),
    ];
    for (home, more, args, code, then) in never {
        let (status, said) = Terminal::open_in(home(), &url, args, more).end();
        let said = strip(&said);
        assert_eq!(status.code(), Some(*code), "{args:?} {more:?}: {said}");
        assert!(flat(&said).contains(then) && !said.contains("[Y/n]") && !said.contains("server address"), "{args:?} {more:?}: {said}");
    }
    for (home, code, then) in [(&nothing as &(dyn Fn() -> tempfile::TempDir + Sync), 1, run_first.as_str()), (&gone, 1, &gone_error), (&due, 3, "Your sign-in expired")] {
        let home = home();
        let o = command(&url, &["ls"], home.path()).env_remove("TELEPY_TOKEN").stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.code() == Some(code) && err.contains(then) && !err.contains("[Y/n]") && o.stdout.is_empty(), "{o:?}");
    }
}

/// `telepy rm` / `telepy rejoin` 沒寫通道：從清單選（不是自己能動的那幾條是暗的、寫著原因；離線的照樣能選）。選了不算
/// 確認：`rm` 照樣要把名稱打一次。`rejoin` 沒說怎麼做就再選一次（`--print` 排第一；通道離線、或已經打了不能並用的旗標的
/// 那一種是暗的；Esc 回上一張），兩樣都定了才印一次完整的指令；這次執行出現過選單，`--now` 做之前就再問一次。說了
/// 「不要問我」（`--yes`）就不出選單。
/// `telepy rm` / `telepy rejoin` without a tunnel pick it from the list (those that are not one's to touch are dimmed
/// with the reason; an offline one can be picked all the same). A pick is no confirmation: `rm` still has the name
/// typed. `rejoin` without a way picks that next (`--print` first; a way the tunnel being offline or a flag already
/// typed rules out is dimmed; Esc goes back one menu), and the full command is printed once, when both are settled;
/// after any menu in the run, `--now` asks once more before it goes ahead. With "don't ask me" (`--yes`) no menu comes up.
#[test]
fn rm_and_rejoin_pick_what_they_were_not_given() {
    let mut theirs = tunnel(4, "theirs", "online");
    theirs["is_owner"] = json!(false);
    theirs["user_permission"] = json!("view");
    let (url, paths) = asked(vec![tunnel(1, "box", "online"), tunnel(2, "nas", "offline"), theirs], Duration::ZERO);
    // 跑一次：照 `steps`（等到的字、按的鍵）回答；回結束碼、印過的字（去掉顏色碼）、這一次問過伺服器的路徑。
    // One run: answered by `steps` (the text waited for, the keys); the exit code, what was printed (colour codes
    // left out) and the paths the server was asked for in this run.
    fn answered(url: &str, paths: &Mutex<Vec<String>>, args: &[&str], steps: &[(&str, &str)]) -> (Option<i32>, String, Vec<String>) {
        paths.lock().unwrap().clear();
        let mut t = Terminal::open(url, args, &[]);
        let mut before = String::new();
        for (seen, keys) in steps {
            t.wait_for(seen);
            before.push_str(&String::from_utf8_lossy(&std::mem::take(&mut *t.seen.lock().unwrap())));
            t.press(keys);
        }
        let (status, all) = t.end();
        (status.code(), strip(&format!("{before}{all}")).replace('\r', ""), paths.lock().unwrap().clone())
    }
    let run = |args: &[&str], steps: &[(&str, &str)]| answered(&url, &paths, args, steps);
    let lines = |said: &str| said.matches("→ telepy").count();
    let deleted = |asked: &[String]| asked.iter().any(|p| p.starts_with("/api/reverse/server/keys/"));
    let ran = |asked: &[String]| asked.iter().any(|p| p.ends_with("/rejoin/run"));

    // rm：選了 box，印出指令，然後照樣要打名稱；打錯就什麼都沒刪。/ rm: box is picked, the command printed, and the name is still to be typed; a wrong one deletes nothing.
    let (code, said, asked) = run(&["rm"], &[("Choose a tunnel to delete", "\r"), ("Type the tunnel's name (box)", "nope\r")]);
    assert!(code == Some(1) && said.contains("not yours to delete") && said.contains("→ telepy rm box\n") && lines(&said) == 1 && said.contains("nothing was deleted") && !deleted(&asked), "{said} {asked:?}");
    // 離線的照樣能選（刪除不需要它在線上）。/ An offline one can be picked all the same (a delete doesn't need it online).
    let (code, said, asked) = run(&["rm", "--keep-device"], &[("Choose a tunnel to delete", "nas\r"), ("Type the tunnel's name (nas)", "x\r")]);
    assert!(code == Some(1) && said.contains("→ telepy rm nas --keep-device\n") && !deleted(&asked), "{said} {asked:?}");
    // 不是自己的那一條選不到：名稱打完整了，Enter 也沒有用。/ One that is not theirs can't be picked: its whole name typed, Enter still does nothing.
    let (code, said, asked) = run(&["rm"], &[("Choose a tunnel to delete", "theirs\r"), ("None of the tunnels that match can be picked", "\x03")]);
    assert!(code == Some(130) && lines(&said) == 0 && !deleted(&asked), "{said} {asked:?}");
    // 說了不要問：不出選單，照原本的說明與結束碼。/ Told not to ask: no menu, the help and the exit code there always were.
    for args in [&["rm", "--yes"][..], &["rm", "-y", "--keep-device"], &["rejoin", "--here", "-y"]] {
        let (code, said, asked) = run(args, &[]);
        assert!(code == Some(2) && said.contains("Usage: telepy") && !said.contains("Choose") && asked.is_empty(), "{args:?}: {said} {asked:?}");
    }

    // rejoin：通道、做法都沒說：選兩次，Enter 選到的做法是 `--print`，指令只印一次。/ rejoin with neither: two picks, Enter lands on `--print`, one printed command.
    let (code, said, asked) = run(&["rejoin"], &[("Choose a tunnel to set up again on its device", "\r"), ("How to set box up again", "\r")]);
    assert!(code == Some(1) && said.contains("only its owner can rejoin it") && said.contains("→ telepy rejoin box --print\n") && lines(&said) == 1, "{said}");
    assert!(asked.iter().any(|p| p == "/api/reverse/server/1/rejoin") && !ran(&asked), "{asked:?}");
    // 只沒說做法：選 `--now`，警告之後再問一次，而且要明確答 y：Enter 是「不」。選的時候連按兩下 Enter，第二下不管落在
    // 問題出現之前（被丟掉）還是之後（當成回答），都不會重啟通道。
    // Only the way missing: `--now` is picked, and after the warning it asks once more, and wants a plain y: Enter is a
    // no. Enter pressed twice at the pick restarts nothing, whether the second lands before the question (thrown away)
    // or after it (taken for the answer).
    let (code, said, asked) = run(&["rejoin", "box"], &[("How to set box up again", "now\r\r"), ("Continue? [y/N]", "\r")]);
    assert!(code == Some(1) && said.contains("→ telepy rejoin box --now\n") && lines(&said) == 1 && said.contains("Nothing was changed.") && !ran(&asked), "{said} {asked:?}");
    let (code, said, asked) = run(&["rejoin", "box"], &[("How to set box up again", "now\r"), ("Continue? [y/N]", "n\r")]);
    assert!(code == Some(1) && said.contains("Nothing was changed.") && !ran(&asked), "{said} {asked:?}");
    // 答了 y 才做。/ Only a y goes ahead.
    let (code, said, asked) = run(&["rejoin", "box"], &[("How to set box up again", "now\r"), ("Continue? [y/N]", "y\r")]);
    assert!(code == Some(1) && !said.contains("Nothing was changed.") && ran(&asked), "{said} {asked:?}");
    // `--now` 是打的、通道是選的：一樣再問一次（沒回答 = 不做）。/ `--now` typed and the tunnel picked: asked once more all the same (no answer = no).
    let (code, said, asked) = run(&["rejoin", "--now"], &[("Choose a tunnel to set up again on its device", "\r"), ("Continue? [y/N]", "\x04")]);
    assert!(code == Some(1) && said.contains("→ telepy rejoin box --now\n") && !ran(&asked), "{said} {asked:?}");
    // 整行都自己打的：不問，直接做（跟以前一樣）。/ A line typed in full: not asked, it goes ahead (as before).
    let (code, said, asked) = run(&["rejoin", "box", "--now"], &[]);
    assert!(code == Some(1) && !said.contains("Continue?") && lines(&said) == 0 && ran(&asked), "{said} {asked:?}");
    // 離線的通道：`--now` 那一列說為什麼不行、選不到。/ An offline tunnel: the `--now` row says why not, and can't be picked.
    let (code, said, asked) = run(&["rejoin", "nas"], &[("How to set nas up again", "now\r"), ("the device is offline", "\x03")]);
    assert!(code == Some(130) && lines(&said) == 0 && !ran(&asked), "{said} {asked:?}");
    // 已經打了 `--windows`：`--now`、`--here` 都不能並用，剩下 `--print`。/ `--windows` was typed: neither `--now` nor `--here` goes with it, which leaves `--print`.
    let (code, said, asked) = run(&["rejoin", "box", "--windows"], &[("not with --windows", "\r")]);
    assert!(code == Some(1) && said.contains("→ telepy rejoin box --print --windows\n") && said.matches("not with --windows").count() >= 2 && !ran(&asked), "{said} {asked:?}");
    // 在做法那張按 Esc：回到通道那張，不是離開。/ Esc at the ways: back to the tunnels, not out.
    let mut t = Terminal::open(&url, &["rejoin"], &[]);
    t.wait_for("Choose a tunnel to set up again on its device");
    t.press("\r");
    t.wait_for("How to set box up again");
    let seen = t.seen.lock().unwrap().len();
    t.press("\x1b");
    t.wait_for_after(seen, "Choose a tunnel to set up again on its device");
    t.press("\x03");
    let (status, all) = t.end();
    assert!(status.code() == Some(130) && !strip(&all).contains("→ telepy"), "{all:?}");

    // 選的那一列就是動的那一條：一條通道的名稱剛好是另一條的 id（`1` 是 5 號通道的名稱，1 號通道叫 box），選了 `1` 問的是 5 號。
    // The row picked is the tunnel acted on: one tunnel's name happens to be another's id (`1` names tunnel 5, and
    // tunnel 1 is called box); picking `1` asks about tunnel 5.
    //
    // 印出來的那一行照打也要能跑、動的是同一條。這兩個指令對打的字有自己的檢查，過不了的名稱印的是 id：`1` 是 5 號的名稱也是
    // 1 號的 id（`rm`、`rejoin --now` 不收；`rejoin --print` 收，讀名稱優先），`me@home` 帶 `@`（都不收），` box` 前面有空白
    // （`rm` 去掉空白後讀到的是 1 號）。每一行都真的照打一次，動到的要是選的那一條。
    // The printed line has to run when typed, on the same tunnel. Both commands check typed text in their own ways, and a
    // name that does not pass is printed as the id: `1` names tunnel 5 and is tunnel 1's id (refused by `rm` and by
    // `rejoin --now`; taken by `rejoin --print`, which reads a name first), `me@home` has an `@` (refused by all), and
    // ` box` starts with a blank (`rm` drops it and then reads tunnel 1). Every line is then typed for real, and has to
    // reach the tunnel that was picked.
    let (url, paths) = self::asked(vec![tunnel(1, "box", "online"), tunnel(5, "1", "online"), tunnel(6, "me@home", "online"), tunnel(8, " box", "online")], Duration::ZERO);
    let run = |args: &[&str], steps: &[(&str, &str)]| answered(&url, &paths, args, steps);
    // 這一次只問了這一條（清單以外）。/ Only this tunnel was asked about in the run (the list aside).
    let only = |asked: &[String], id: i64| {
        let about: Vec<&String> = asked.iter().filter(|p| p.starts_with("/api/reverse/server/") && !p.starts_with("/api/reverse/server/dashboard")).collect();
        !about.is_empty() && about.iter().all(|p| p.starts_with(&format!("/api/reverse/server/{id}/")))
    };
    const DELETE: &str = "Choose a tunnel to delete";
    const AGAIN: &str = "Choose a tunnel to set up again on its device";
    const WRONG: &str = "nope\r";
    const YES: (&str, &str) = ("Continue? [y/N]", "y\r");
    // (打的、選的時候的回答、動的是幾號、印出來的那一行、那一行照打時的回答)
    // (what is typed, the answers while picking, the tunnel acted on, the line printed, the answers when that line is typed)
    let cases: &[(&[&str], &[(&str, &str)], i64, &str, &[(&str, &str)])] = &[
        (&["rm"], &[(DELETE, "\x1b[B\r"), ("Type the tunnel's name (1)", WRONG)], 5, "telepy rm 5", &[("Type the tunnel's name (1)", WRONG)]),
        (&["rm"], &[(DELETE, "\x1b[B\x1b[B\r"), ("Type the tunnel's name (me@home)", WRONG)], 6, "telepy rm 6", &[("Type the tunnel's name (me@home)", WRONG)]),
        (&["rm"], &[(DELETE, "\x1b[B\x1b[B\x1b[B\r"), ("Type the tunnel's name ( box)", WRONG)], 8, "telepy rm 8", &[("Type the tunnel's name ( box)", WRONG)]),
        (&["rejoin", "--print"], &[(AGAIN, "\x1b[B\r")], 5, "telepy rejoin 1 --print", &[]),
        (&["rejoin", "--print"], &[(AGAIN, "\x1b[B\x1b[B\r")], 6, "telepy rejoin 6 --print", &[]),
        (&["rejoin", "--now"], &[(AGAIN, "\x1b[B\r"), YES], 5, "telepy rejoin 5 --now", &[]),
        (&["rejoin", "--now"], &[(AGAIN, "\x1b[B\x1b[B\r"), YES], 6, "telepy rejoin 6 --now", &[]),
        (&["rejoin"], &[(AGAIN, "\x1b[B\r"), ("How to set 1 up again", "now\r"), YES], 5, "telepy rejoin 5 --now", &[]),
        (&["rejoin"], &[(AGAIN, "\x1b[B\r"), ("How to set 1 up again", "\r")], 5, "telepy rejoin 1 --print", &[]),
    ];
    for (args, steps, id, line, typed_steps) in cases {
        let (code, said, asked) = run(args, steps);
        assert!(code == Some(1) && said.contains(&format!("→ {line}\n")) && lines(&said) == 1 && only(&asked, *id), "{args:?}: {said} {asked:?}");
        let typed: Vec<&str> = line.split(' ').skip(1).collect();
        let (code, said, asked) = run(&typed, typed_steps);
        assert!(code == Some(1) && lines(&said) == 0 && only(&asked, *id), "{line}: {said} {asked:?}");
    }
    // 自己打那些名稱，照舊被拒絕，伺服器上什麼都沒動。/ Those names typed by hand are refused as ever, and nothing on the server is touched.
    for (args, why) in [(&["rm", "1"][..], "which one is deleted"), (&["rejoin", "1", "--now"], "which one restarts"), (&["rm", "me@home"], "not an account on it"), (&["rejoin", "me@home", "--print"], "not an account")] {
        let (code, said, asked) = run(args, &[]);
        // 錯誤訊息照視窗寬度折行：比的時候把空白都當成一個。/ An error wraps at the window's width: every run of blanks counts as one here.
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(code == Some(2) && said.contains(why) && !asked.iter().any(|p| p.contains("/delete-check") || p.contains("/rejoin")), "{args:?}: {said} {asked:?}");
    }
}

/// 還不認得分享權限的伺服器：說要更新它或用網頁，不出選單，也不登入一次去要它給不出來的東西。
/// A server that doesn't know the sharing permission yet: say to update it or use the web, with no menu and no sign-in for what it can't give.
#[test]
fn an_older_server_says_that_sharing_is_not_there_yet() {
    let (url, paths) = asked(vec![tunnel(1, "box", "online")], Duration::ZERO);
    for args in [&["share", "add"][..], &["share", "add", "box", "bob", "--account", "pi"], &["share", "edit"], &["share", "edit", "box", "bob", "--permission", "view"], &["share", "rm"], &["share", "rm", "box", "bob"]] {
        let (status, all) = Terminal::open_in(signed_in(&url), &url, args, &[("TELEPY_TOKEN", ""), ("TELEPY_NO_BROWSER", "1")]).end();
        let said = strip(&all).split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(status.code() == Some(1) && said.contains("This Telepy can't manage sharing from the command line yet: update the server, or use the web app.") && !all.contains(OPEN), "{args:?}: {said}");
        assert!(!said.contains("Signing in") && !paths.lock().unwrap().iter().any(|p| p.contains("shared-users")), "{args:?}: {said}");
    }
}

/// 一個指令只讀一次通道清單：選完、問完帳號，或自己先查過通道（`forward`、`vpn`）之後，不再向伺服器要一次。帳號清單
/// 也只讀一次：選的時候讀過，之後寫設定用的就是那次的答案。
/// A command reads the tunnel list once: after a pick, after the account was asked, or after it looked the tunnel up
/// itself (`forward`, `vpn`), the server is not asked for it again. The account list too: read for the pick, and that
/// answer is the one the config is written with.
#[test]
fn the_tunnel_list_is_read_once() {
    // (指令、等到的字與按的鍵、結束碼、最後要的是什麼：哪一條與哪個帳號的設定，`run` 是開 session)
    // (command, what to wait for and the keys, the exit code, what it asked for last: whose config, for `run` the session)
    let config = |tunnel: i64, account: i64| format!("/tunnels/server/config/{tunnel}?username_id={account}");
    let cases: &[(&[&str], &[(&str, &str)], i32, String)] = &[
        (&["ssh"], &[("Choose a device", "\r")], 1, config(1, 3)),
        (&["ssh"], &[("Choose a device", "nas\r"), ("Choose an account", "\x1b[B\r")], 1, config(2, 2)),
        (&["sftp"], &[("Choose a device", "\r")], 1, config(1, 3)),
        (&["sftp", "nas"], &[("Choose an account", "\r")], 1, config(2, 1)),
        (&["ssh", "2"], &[("Choose an account", "\r")], 1, config(2, 1)),
        (&["ssh", "box"], &[], 1, config(1, 3)),
        (&["vpn", "10.9.0.0/24", "--check"], &[("Choose a device", "\r"), GO], 1, config(1, 3)),
        (&["vpn", "10.9.0.0/24", "--check"], &[("Choose a device", "nas\r"), ("Choose an account", "\r"), GO], 1, config(2, 1)),
        (&["vpn", "nas", "10.9.0.0/24", "--check"], &[("Choose an account", "\r")], 1, config(2, 1)),
        (&["forward", "box", "localhost:8080"], &[], 1, config(1, 3)),
        (&["keys", "check"], &[("Choose a device", "\r")], 1, config(1, 3)),
        (&["keys", "check"], &[("Choose a device", "nas\r"), ("Choose an account", "\x1b[B\r")], 1, config(2, 2)),
        (&["forward"], &[("Choose a device", "\r"), ("Choose what to reach", "luci\r"), GO], 1, config(1, 3)),
        (&["forward", "box"], &[("Choose what to reach", "\r"), GO], 1, config(1, 3)),
        (&["forward", "nas"], &[("Choose an account", "\x1b[B\r"), ("Choose what to reach", "\r"), GO], 1, config(2, 2)),
        // 假伺服器不開 session：一台都沒跑成是 255。/ The fake server opens no session: no device done is 255.
        (&["run"], &[("Choose a device", "\r"), ("Choose a snippet", "up\r")], 255, "/api/ai/sessions".to_string()),
    ];
    std::thread::scope(|scope| {
        for (args, steps, code, last) in cases {
            scope.spawn(move || {
                let (url, paths) = asked(vec![tunnel(1, "box", "online"), tunnel(2, "nas", "online"), tunnel(3, "old", "offline")], Duration::ZERO);
                let mut t = Terminal::open(&url, args, &[]);
                for (seen, keys) in *steps {
                    t.wait_for(seen);
                    t.press(keys);
                }
                let (status, all) = t.end();
                let paths = paths.lock().unwrap().clone();
                // 走到要 ssh 設定（或開 session）那一步才停（假伺服器沒有），所以清單該讀的都讀過了。/ It got as far as
                // asking for the ssh config (or a session), which the fake server has not, so every read has happened.
                assert!(status.code() == Some(*code) && paths.last() == Some(last), "{args:?}: {all:?} {paths:?}");
                let count = |what: &str| paths.iter().filter(|p| p.contains(what)).count();
                assert_eq!((count("/api/reverse/server/dashboard"), count("/usernames"), count(last)), (1, 1, 1), "{args:?}: {paths:?}");
            });
        }
    });
}

/// `telepy ls` 與 `status` 的帳號跟著清單一起來：一次請求。清單裡沒有（舊的伺服器不認得這個選項）才一條一條問，印出來的一樣。
/// The accounts `telepy ls` and `status` show come with the list, in one request. A list without them (an older server
/// does not know the option) has each tunnel asked for its own, and what is printed is the same.
#[test]
fn the_accounts_come_with_the_list() {
    let with = |id: i64, name: &str, accounts: Option<&[&str]>| {
        let mut t = tunnel(id, name, "online");
        if let Some(a) = accounts {
            t["accounts"] = json!(a);
        }
        t
    };
    let new = || vec![with(1, "box", Some(&["pi"])), with(2, "nas", Some(&["admin", "backup"])), with(3, "old", Some(&["pi"]))];
    let old = || vec![with(1, "box", None), with(2, "nas", None), with(3, "old", None)];
    let run = |tunnels: Vec<Value>, args: &[&str]| {
        let (url, paths) = asked(tunnels, Duration::ZERO);
        let home = tempfile::tempdir().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_telepy"))
            .args(args)
            .env("HOME", home.path())
            .env("TELEPY_CONFIG_DIR", home.path().join("config"))
            .envs([("TELEPY_LANG", "en"), ("TELEPY_NO_KEYRING", "1"), ("TELEPY_NO_UPDATE_CHECK", "1"), ("TELEPY_TOKEN", "tpt_test"), ("TELEPY_UI", "plain")])
            .env("TELEPY_URL", url)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let asked = paths.lock().unwrap().iter().filter(|p| p.ends_with("/usernames")).count();
        (String::from_utf8_lossy(&out.stdout).to_string(), asked)
    };
    for args in [&["ls"][..], &["ls", "--json"], &["status", "nas"], &["status", "nas", "--json"]] {
        let ((now, one), (before, each)) = (run(new(), args), run(old(), args));
        assert_eq!((one, each), (0, if args[0] == "ls" { 3 } else { 1 }), "{args:?}: requests for accounts");
        assert_eq!(now, before, "{args:?}");
        assert!(now.contains("admin") && now.contains("backup"), "{args:?}: {now}");
    }
    // 一個都沒有跟問不到是兩回事。/ None at all is not the same as unread.
    assert!(run(vec![with(1, "box", Some(&[]))], &["ls", "--json"]).0.contains("\"accounts\": []"));
}

/// 選單裡選的那一台就是用的那一台，名稱怎麼取都一樣：`@box`（寫成字會讀成「沒寫通道、帳號 box」）、別條的編號（`4`）。
/// 寫不出來的就說為什麼，照樣用它。只有一條、沒寫通道的 `vpn` 也是同一條路，不把名稱當成打的字再讀一次。
/// The device picked in the menu is the one used, whatever its name: `@box` (as text it reads as "no tunnel, account
/// box"), another tunnel's id (`4`). One that can't be written is said so, and still used. `vpn` with one tunnel and none
/// written takes the same path: the name is not read again as if it had been typed.
#[test]
fn a_picked_device_is_the_one_connected_to_whatever_its_name() {
    let clash: &[(i64, &str)] = &[(1, "box"), (4, "@box"), (5, "4")];
    let unwritable = "'@box' (id 4) can't be written";
    // (通道、指令、等到的字與按的鍵、結束碼、要過的（最後一個是最後要的）、選完印的)
    // (tunnels, command, what to wait for and the keys, the exit code, what it asked for (the last one last), what is
    // printed after the pick)
    let cases: &[(&[(i64, &str)], &[&str], &[(&str, &str)], i32, &[&str], &str)] = &[
        (clash, &["ssh"], &[("Choose a device", "@box\r")], 1, &["/tunnels/server/config/4?username_id=3"], unwritable),
        (clash, &["ssh"], &[("Choose a device", "4\r")], 1, &["/tunnels/server/config/5?username_id=3"], "→ telepy ssh 4@pi\n"),
        (clash, &["vpn", "10.9.0.0/24", "--check"], &[("Choose a device", "@box\r"), GO], 1, &["/tunnels/server/config/4?username_id=3"], unwritable),
        (&[(1, "@box")], &["vpn", "10.9.0.0/24", "--check"], &[GO], 1, &["/tunnels/server/config/1?username_id=3"], "→ telepy vpn 1 10.9.0.0/24 --check\n"),
        // #820 的選單：先選裝置、之後還要選別的，或只是看。/ #820's menus: the device first and something else after, or only looking.
        (clash, &["keys", "check"], &[("Choose a device", "@box\r")], 1, &["/tunnels/server/config/4?username_id=3"], unwritable),
        (clash, &["lan", "ls"], &[("Choose a device", "@box\r")], 0, &["/api/reverse/server/4/lan/hosts"], unwritable),
        (clash, &["lan", "wake"], &[("Choose a device", "@box\r"), ("Choose a host", "printer\r")], 1, &["/api/reverse/server/4/lan/hosts", "/api/reverse/server/4/lan/hosts/3/wake"], unwritable),
        (clash, &["forward"], &[("Choose a device", "@box\r"), ("Choose what to reach", "luci\r"), GO], 1, &["/api/reverse/server/4/lan/hosts", "/tunnels/server/config/4?username_id=3"], unwritable),
        (clash, &["run"], &[("Choose a device", "@box\r"), ("Choose a snippet", "up\r")], 255, &["/api/snippets?tunnel_id=4", "/api/reverse/server/4/usernames", "/api/ai/sessions"], unwritable),
        // 打的：名稱重複、編號又是別條的名稱，但 `02@admin` 照打的就指它，印出來的也就是它。/ Typed: a name taken twice and
        // an id that is another's name, but `02@admin` as typed names it, so that is what is printed.
        (&[(1, "box"), (2, "box"), (3, "2")], &["forward", "02@admin"], &[("Choose what to reach", "\r"), GO], 1, &["/api/reverse/server/2/lan/hosts", "/tunnels/server/config/2?username_id=1"], "→ telepy forward 02@admin 192.168.1.1:80\n"),
    ];
    std::thread::scope(|scope| {
        for (tunnels, args, steps, code, wanted, said) in cases {
            scope.spawn(move || {
                let (url, paths) = asked(tunnels.iter().map(|(id, name)| tunnel(*id, name, "online")).collect(), Duration::ZERO);
                // 用 token、只有一條的不等誰按 Enter；這裡是人登入的。/ With a token and a single tunnel nobody's Enter is waited for; here a person signed in.
                let mut t = if tunnels.len() == 1 { Terminal::open_in(signed_in(&url), &url, args, &[("TELEPY_TOKEN", "")]) } else { Terminal::open(&url, args, &[]) };
                for (seen, keys) in *steps {
                    t.wait_for(seen);
                    t.press(keys);
                }
                let (status, all) = t.end();
                let paths = paths.lock().unwrap().clone();
                assert!(status.code() == Some(*code) && wanted.iter().all(|w| paths.iter().any(|p| p == w)) && paths.last().map(String::as_str) == wanted.last().copied(), "{args:?}: {all:?} {paths:?}");
                assert!(after_menu(&all).contains(said), "{args:?}: {all:?}");
            });
        }
    });
}

/// 刪除時看裝置斷了：問要不要照刪。說好就再刪一次、不再問；不要、或在問題上按 Ctrl+C：通道還在，而且不說「還在刪除中」。
/// The look at the device broke off during a delete: it asks whether to delete anyway. Yes deletes again without asking;
/// no, or Ctrl+C at the question: the tunnel is still there, and nothing says it is still being deleted.
#[test]
fn a_delete_that_could_not_look_asks_before_it_goes_on() {
    let still = "box is still there. To try again: telepy rm box";
    std::thread::scope(|scope| {
        for (key, code, deletes, says) in [("y\r", 0, 2, "Deleted box."), ("\r", 1, 1, still), ("\x03", 130, 1, still)] {
            scope.spawn(move || {
                let (url, paths) = asked(vec![tunnel(1, "box", "online")], Duration::ZERO);
                let mut t = Terminal::open(&url, &["rm", "box"], &[]);
                t.wait_for("Type the tunnel's name (box)");
                t.press("box\r");
                t.wait_for("may stay on the device. [y/N]");
                t.press(key);
                let (status, all) = t.end();
                // 折行的地方不算。/ Where lines wrap does not matter.
                let all = strip(&all).split_whitespace().collect::<Vec<_>>().join(" ");
                let asked = paths.lock().unwrap().iter().filter(|p| p.starts_with("/api/reverse/server/keys/1?")).count();
                assert_eq!((status.code(), asked), (Some(code), deletes), "{key:?}: {all}");
                assert!(all.contains("so the tunnel is not deleted yet:") && all.contains("pi: the connection to the device dropped") && all.contains(says) && !all.contains("still being deleted"), "{key:?}: {all}");
                // 問題裡說過了，那一步不先印；照刪的那一次才印。/ The question says it, so the step is not printed first; the delete that goes on prints it.
                assert_eq!(all.matches("device service: failed (the look at the device broke off)").count(), deletes - 1, "{key:?}: {all}");
            });
        }
    });
}

/// 訊息裡的指令是給人照著打的：名稱要引號才打得進 shell（規則上線前取的名稱可以有空白）時，訊息裡就帶著引號；選出來的
/// 那一條在訊息裡寫 id。
/// A command inside a message is there to be typed: when a name needs quotes to get into a shell (a name from before
/// the rule may hold a blank) the message has them; a tunnel that was picked is written as its id there.
#[test]
fn a_command_in_a_message_can_be_typed_as_it_is() {
    let (url, paths) = asked(vec![tunnel(1, "my box", "online"), tunnel(9, "my nas", "online")], Duration::ZERO);
    let run = |args: &[&str], steps: &[(&str, &str)]| {
        paths.lock().unwrap().clear();
        let mut t = Terminal::open(&url, args, &[]);
        for (seen, keys) in steps {
            t.wait_for(seen);
            t.press(keys);
        }
        let (status, all) = t.end();
        // 折行的地方不算。/ Where lines wrap does not matter.
        (status.code(), strip(&all).split_whitespace().collect::<Vec<_>>().join(" "), paths.lock().unwrap().clone())
    };
    let unseen = ("may stay on the device. [y/N]", "\r");
    // (打的、回答、結束碼、訊息裡的那一行、問了伺服器的路徑) / (what is typed, the answers, the exit code, the line in the message, a path the server was asked for)
    let cases: &[(&[&str], &[(&str, &str)], i32, &str, &str)] = &[
        (&["rm", "my box"], &[("Type the tunnel's name (my box)", "my box\r"), unseen], 1, "my box is still there. To try again: telepy rm 'my box'", "/api/reverse/server/keys/1?"),
        (&["rm"], &[("Choose a tunnel to delete", "\r"), ("Type the tunnel's name (my box)", "my box\r"), unseen], 1, "my box is still there. To try again: telepy rm 1", "/api/reverse/server/keys/1?"),
        (&["rejoin", "my nas", "--now"], &[], 1, "Run it on the device yourself instead: telepy rejoin 'my nas' --print", "/api/reverse/server/9/rejoin/run"),
        (&["rejoin", "--now"], &[("Choose a tunnel to set up again on its device", "\x1b[B\r"), ("Continue? [y/N]", "y\r")], 1, "Run it on the device yourself instead: telepy rejoin 9 --print", "/api/reverse/server/9/rejoin/run"),
    ];
    for (args, steps, code, line, path) in cases {
        let (got, said, asked) = run(args, steps);
        assert!(got == Some(*code) && said.contains(line) && asked.iter().any(|p| p.starts_with(path)), "{args:?}: exit {got:?}: {said} {asked:?}");
    }
    // 選的時候印出來的那一行本來就有引號。/ The line printed after the pick has had its quotes all along.
    let (_, said, _) = run(&["rejoin", "--print"], &[("Choose a tunnel to set up again on its device", "\x1b[B\r")]);
    assert!(said.contains("→ telepy rejoin 'my nas' --print"), "{said}");
}

/// 還在看裝置的時候離開、或連線斷了：伺服器還可能停下來不刪，所以不說「還在刪除中」。
/// Leaving, or a cut connection, while the device is still being looked at: the server may yet stop without deleting, so
/// nothing says that it is being deleted.
#[test]
fn a_delete_left_during_the_look_is_not_called_certain() {
    std::thread::scope(|scope| {
        for (key, code, says) in [(Some("\x03"), 130, "Telepy goes on by itself and deletes nas, unless its look at the device breaks off."), (None, 0, "Telepy goes on by itself. Waiting for nas to leave the list")] {
            scope.spawn(move || {
                let (url, _) = asked(vec![tunnel(2, "nas", "online")], Duration::ZERO);
                let mut t = Terminal::open(&url, &["rm", "nas"], &[]);
                t.wait_for("Type the tunnel's name (nas)");
                t.press("nas\r");
                t.wait_for("Taking the service off nas");
                if let Some(key) = key {
                    t.press(key);
                }
                let (status, all) = t.end();
                let all = strip(&all).split_whitespace().collect::<Vec<_>>().join(" ");
                assert_eq!(status.code(), Some(code), "{key:?}: {all}");
                assert!(all.contains(says) && !all.contains("still being deleted") && !all.contains("the delete goes on"), "{key:?}: {all}");
            });
        }
    });
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let url = devices();
    std::thread::scope(|scope| {
        for (what, key) in [("Esc", "\x1b"), ("Ctrl+C", "\x03"), ("Ctrl+D", "\x04")] {
            let url = &url;
            scope.spawn(move || {
                let mut t = Terminal::open(url, &["ssh"], &[]);
                t.wait_for("Esc cancel");
                assert!(!t.cooked(), "{what}: the menu reads single keys");
                t.press(key);
                let (status, all) = t.end();
                assert_eq!(status.code(), Some(130), "{what}: {all:?}");
                assert_eq!(after_menu(&all), "", "{what}");
            });
        }
        // 被結束：照原本的樣子死掉，但終端機先還原（`end` 會檢查）。/ Told to end: it dies as it would have, the terminal put back first (`end` checks).
        for sig in [libc::SIGTERM, libc::SIGHUP] {
            let url = &url;
            scope.spawn(move || {
                let t = Terminal::open(url, &["ssh"], &[]);
                t.wait_for("Esc cancel");
                t.signal(sig);
                let (status, all) = t.end();
                assert_eq!(status.code(), Some(128 + sig), "{all:?}");
                // 外面的 sh 自己會說一句「Terminated」。/ The sh around it says "Terminated" itself.
                assert!(!after_menu(&all).contains("device"), "{all:?}");
            });
        }
    });
}

/// 清單還在讀的時候打的東西：最前面看得見的字留作篩選的字，Enter、方向鍵之類的（與它們後面的）不算，所以什麼都不會
/// 在人看到清單之前被選。終端機那時自己把打的東西印在原本的畫面上；有打就把游標那一行擦掉，選完印的那一行才不會
/// 接在它後面。一次貼上一大段（比終端機函式庫一次讀的、比 macOS 的佇列放得下的還多）也一樣：剩下的不會在選單出來後
/// 才生效。
/// What is typed while the list loads: the visible text in front becomes the filter; Enter, an arrow and the like (and
/// what follows them) do not count, so nothing is picked before the person saw the list. The terminal itself printed
/// what was typed on the screen that was there; when anything was typed the cursor's line is erased, so the line after
/// the pick does not follow it. A large paste (more than the terminal library reads at once, and more than macOS's
/// queue holds) is no different: what is left of it does not take effect once the menu is up.
#[test]
fn what_is_typed_before_the_list_is_there_only_filters() {
    let three = || vec![tunnel(1, "box", "online"), tunnel(2, "nas", "online"), tunnel(3, "net", "online")];
    // 計數寫的是全部（`3 devices`）還是篩選後的（`2 of 3 devices`）：前者是後者的結尾，所以兩個都要看。
    // Whether the count is of all (`3 devices`) or of what the filter left (`2 of 3 devices`): the first ends the second, so both are looked at.
    let counted = |screen: &str, count: &str| screen.contains(count) && (count.contains(" of ") || !screen.contains(" of 3 devices"));
    let paste = format!("nas\r{}", format!("{}\r", "y".repeat(200)).repeat(8));
    let cases: &[(&str, &str, bool)] = &[
        ("", "3 devices", false),
        ("\r\rnas\r", "3 devices", true),
        ("na", "1 of 3 devices", true),
        ("n", "2 of 3 devices", true),
        ("n\ras", "2 of 3 devices", true),
        ("\x1b[Bnas", "3 devices", true),
        // 有些終端機的 Shift+F3，讀起來像游標位置的回報。/ Shift+F3 in some terminals, which reads like a cursor position report.
        ("\x1b[1;2R\r", "3 devices", true),
        (&paste, "1 of 3 devices", true),
    ];
    for (keys, count, wiped) in cases {
        let (url, paths) = asked(three(), Duration::from_millis(700));
        let mut t = Terminal::open(&url, &["ssh"], &[]);
        wait_asked(&paths);
        t.press(keys);
        t.wait_for("Esc cancel");
        let all = t.text();
        assert!(counted(&strip(&all), count), "{keys:?}: {all:?}");
        let before = all.split(OPEN).next().unwrap();
        assert_eq!(before.ends_with("\r\x1b[K"), *wiped, "{keys:?}: {before:?}");
        // 選單出來後按一個鍵：之前打的、沒算進去的東西這時也不會跑出來。/ A key once the menu is up: what was typed earlier and did not count does not turn up now either.
        t.seen.lock().unwrap().clear();
        t.press(DOWN);
        t.wait_for("Esc cancel");
        std::thread::sleep(Duration::from_millis(300));
        let now = strip(&t.text());
        assert!(t.child.try_wait().unwrap().is_none() && counted(&now, count) && !now.contains("yy"), "{keys:?}: {now:?}");
        t.press("\x1b");
        assert_eq!(t.end().0.code(), Some(130), "{keys:?}");
    }
    // 清單到的前後一直在打同一個名稱（一個字一個字，跨過它到的那一刻）：一個字都不少。
    // A name being typed from before the list arrives until after it (a character at a time, across that moment): no letter is lost.
    let long = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
    let (url, paths) = asked(vec![tunnel(1, "box", "online"), tunnel(2, &long, "online")], Duration::from_millis(700));
    let mut t = Terminal::open(&url, &["ssh"], &[]);
    wait_asked(&paths);
    let mut before = 0;
    for c in long.chars() {
        t.press(&c.to_string());
        std::thread::sleep(Duration::from_millis(20));
        before += usize::from(!t.text().contains(OPEN));
    }
    // 這個測試要有意義，清單得在打到一半時到。/ For this test to mean anything the list has to arrive mid-name.
    assert!(before > 0 && before < long.len(), "the list came {before} characters into {}", long.len());
    t.wait_for("Esc cancel");
    // 只看最後的樣子：打到一半時，游標後面淡色的補完字會讓它看起來已經是整個名稱。少了一個字就什麼都對不上。
    // Only the final state is looked at: halfway through, the dim completion after the cursor makes it look like the whole name already. With a letter missing nothing would match.
    std::thread::sleep(Duration::from_millis(300));
    t.seen.lock().unwrap().clear();
    t.press("\x1b[A");
    t.wait_for("Esc cancel");
    let last = strip(&t.text());
    assert!(last.contains(&format!("› {long}")) && last.contains("1 of 2 devices"), "{last:?}");
    t.press("\x1b");
    assert_eq!(t.end().0.code(), Some(130));
    // 同一次執行的第二張清單也一樣（那時終端機函式庫已經在讀這個終端機了）。/ The second list of one run is no different (by then the terminal library already reads this terminal).
    let (url, paths) = asked(three(), Duration::from_millis(700));
    let mut t = Terminal::open(&url, &[], &[]);
    t.wait_for("Esc help");
    t.press("ssh\r");
    wait_asked(&paths);
    t.press("na");
    t.wait_for("Choose a device for ssh");
    t.wait_for("Esc cancel");
    assert!(counted(&strip(&t.text()), "1 of 3 devices"), "{:?}", t.text());
    t.press("\x1b");
    assert_eq!(t.end().0.code(), Some(130));
}

/// 一次貼上的比終端機的佇列放得下的多：剩下的要等前面的被讀走、貼的那個程式又輪到時才進得來，電腦忙的時候要好一會兒。
/// 裡面的 Enter 一樣不會替人選一台他還沒看到的裝置。
/// More is pasted than the terminal's queue holds: the rest gets in only once the first part was read and the program that
/// pastes has its turn again, which takes a while on a busy computer. An Enter in it still picks no device that the person
/// has not seen.
#[test]
fn the_rest_of_a_long_paste_picks_nothing() {
    for _ in 0..10 {
        let (url, paths) = asked(vec![tunnel(1, "box", "online"), tunnel(2, "net", "online")], Duration::from_millis(700));
        let mut t = Terminal::open(&url, &["ssh"], &[]);
        wait_asked(&paths);
        t.press(&format!("box\r{}", "y".repeat(600)));
        // `waiting` = 最後一次看到它還沒被讀走的時候：讀走一定在那之後。/ `waiting` = when it was last seen unread: it was read after that.
        let (pressed, mut waiting, mut seen) = (Instant::now(), Instant::now(), false);
        loop {
            let now = Instant::now();
            match t.unread() {
                1.. => (waiting, seen) = (now, true),
                _ if seen || t.text().contains(OPEN) => break,
                _ => {}
            }
            assert!(pressed.elapsed() < Duration::from_secs(20), "never read: {:?}", t.text());
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(60));
        t.press("\r");
        // 忙碌的電腦讓這個測試自己慢了太多：再來一次。/ A busy computer made this test itself much too late: once more.
        if waiting.elapsed() > Duration::from_millis(200) {
            continue;
        }
        t.wait_for("Esc cancel");
        t.press("\x1b");
        let (status, all) = t.end();
        assert_eq!(status.code(), Some(130), "{all:?}");
        assert!(strip(&all).contains("1 of 2 devices"), "{all:?}");
        return;
    }
    panic!("this computer is too busy to say");
}

/// `telepy examples`：照主題分組的清單；選一個翻到它那一頁（這類指令走哪條路、指令每一段是什麼、執行起來的樣子），
/// 左右換同一個主題的上一個／下一個，Esc 回清單而且反白停在剛看的那一個，Enter 把它印在原本的畫面上離開。整段只換到
/// 另一個畫面一次。打了字的照舊是搜尋；接到管線的照舊是主題清單。
/// `telepy examples`: the list grouped by topic; a pick turns to that example's page (the path such commands take, what
/// each part of the command is, what a run shows), left and right go to the one before or after it in its topic, Esc
/// goes back to the list with the highlight on the one just looked at, and Enter leaves with the example printed on the
/// screen that was there. The other screen is gone to once for all of it. Typed words search as before; a pipe gets
/// the list of topics as before.
#[test]
fn examples_are_looked_through_a_page_at_a_time() {
    let url = devices();
    let mut t = Terminal::open(&url, &["examples"], &[]);
    t.wait_for("Enter show it");
    let list = strip(&t.text());
    assert!(list.contains("What do you want to do?") && list.contains("  Everyday  ❯ Your tunnels"), "the list begins with its first topic: {list:?}");
    let total = list.split(" examples").next().and_then(|before| before.split_whitespace().last()).unwrap().to_string();
    // 下一個主題的標題在它第一個範例前面。/ The next topic's title sits before its first example.
    t.press(&"\x1b[B".repeat(15));
    t.wait_for("Port forwarding");
    t.seen.lock().unwrap().clear();
    t.press(&"\x1b[A".repeat(15));
    t.wait_for("❯ Your tunnels");
    // 第一個範例的那一頁。/ The first example's page.
    t.seen.lock().unwrap().clear();
    t.press("\r");
    t.wait_for("Enter print it");
    let page = strip(&t.text());
    assert!(page.contains("What a run shows") && page.contains("Everyday › Your tunnels") && page.contains("1 / 15") && page.contains("Your computer") && page.contains("Telepy") && page.contains("$ telepy ls") && page.contains("Esc list"), "{page:?}");
    // 下一個、再回來。/ The next one and back again.
    t.seen.lock().unwrap().clear();
    t.press("\x1b[C");
    t.wait_for("2 / 15");
    t.seen.lock().unwrap().clear();
    t.press("\x1b[D");
    t.wait_for("1 / 15");
    // 回清單，搜尋，翻到搜到的那一個：是埠轉發往回的那一種，圖也是那一種。
    // Back to the list, a search, and on to what it found: the kind of port forwarding that comes back, and so is its picture.
    t.seen.lock().unwrap().clear();
    t.press("\x1b");
    t.wait_for("Enter show it");
    t.press("lend");
    t.wait_for(&format!("1 of {total} examples"));
    t.seen.lock().unwrap().clear();
    t.press("\r");
    t.wait_for("Enter print it");
    let back = strip(&t.text());
    assert!(back.contains("◀══ Telepy ══") && back.contains("starts here") && back.contains("-R 9000:localhost:3000") && back.contains("6 / 7"), "{back:?}");
    // Esc 回清單時反白停在它那一列（篩選還在，所以只有它）。/ Esc goes back to the list with the highlight on its row (the filter is still there, so it is the only one).
    t.seen.lock().unwrap().clear();
    t.press("\x1b");
    t.wait_for("Enter show it");
    assert!(strip(&t.text()).contains("❯ Lend the device a port of yours"), "{:?}", t.text());
    // 再翻開，Enter：印在原本的畫面上，結束。/ Open it again, Enter: printed on the screen that was there, and done.
    t.press("\r");
    t.wait_for("Enter print it");
    t.press("\r");
    let (status, all) = t.end();
    // 從頭到尾只換到另一個畫面一次（那一次在前面清掉的字裡），這時才回來。/ The other screen was gone to once for all of it (in what was cleared above), and only now is it left.
    assert!(!all.contains(OPEN) && all.matches(CLOSE).count() == 1, "{all:?}");
    let said = printed(all.rsplit(CLOSE).next().unwrap());
    assert!(status.success() && said.contains("Lend the device a port of yours") && said.contains("$ telepy ssh <tunnel>@<account> -N -R 9000:localhost:3000") && !said.contains("starts here"), "{said:?}");
    // 那一頁的 Ctrl+C 是不做了；清單的 Esc 也是。/ Ctrl+C on a page leaves without one; so does Esc on the list.
    for keys in ["\r\x03", "\x1b"] {
        let mut t = Terminal::open(&url, &["examples"], &[]);
        t.wait_for("What do you want to do?");
        t.press(keys);
        let (status, all) = t.end();
        assert!(status.code() == Some(130) && after_menu(&all).is_empty(), "{keys:?}: {all:?}");
    }
    // 打了字、或接到管線：跟以前一樣。/ With words, or into a pipe: as before.
    let home = tempfile::tempdir().unwrap();
    let o = command(&url, &["examples"], home.path()).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("Examples by topic\n"), "{o:?}");
    let o = command(&url, &["examples", "forward"], home.path()).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("Port forwarding\n") && !String::from_utf8_lossy(&o.stdout).contains("starts here"), "{o:?}");
}

/// 選單開著時終端機沒了，而外面那一層沒把掛斷傳下來（一支接住 HUP 的腳本、不轉送訊號的包裝）：telepy 自己看得出來，
/// 像收到 HUP 一樣結束。以前它會一直讀一個讀不到東西的終端機，佔滿一顆 CPU，直到有人把它殺掉。
/// The terminal goes away while a menu is up, and whatever is around telepy does not pass the hangup on (a script that
/// catches HUP, a wrapper that forwards no signals): telepy notices by itself and ends as if it had got the HUP. Before,
/// it went on reading a terminal with nothing left to read, at a full CPU core, until someone killed it.
#[test]
fn a_menu_ends_when_its_terminal_is_gone() {
    let url = devices();
    for args in [&["ssh"][..], &[], &["config", "install"], &["examples"]] {
        let mut t = Terminal::open(&url, args, &[]);
        t.wait_for("↑↓ move");
        t.hang_up();
        // 兩秒內：它每 0.2 秒看一次，看到就照 HUP 結束；三秒後才是它自己結束的那條退路，那條不算。
        // Within two seconds: it looks every 0.2 s and then ends by the HUP; only after three would it be its own last resort, which does not count.
        let end = Instant::now() + Duration::from_secs(2);
        let status = loop {
            if let Some(status) = t.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < end, "{args:?}: still running with its terminal gone");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.code(), Some(129), "{args:?}");
    }
}

#[test]
fn a_resize_redraws_it_to_fit() {
    let mut t = Terminal::open(&devices(), &["ssh"], &[]);
    t.wait_for("Esc cancel");
    for (cols, rows, want) in [(24, 5, "box"), (90, 30, "3 devices")] {
        t.seen.lock().unwrap().clear();
        assert_eq!(unsafe { libc::ioctl(t.master.as_ref().unwrap().as_raw_fd(), libc::TIOCSWINSZ as _, &window(cols, rows)) }, 0);
        t.wait_for(want);
        t.wait_for("○ offline");
        // 每一行自己定位：不靠換行，也就不管終端機怎麼搬舊的字。/ Every line is placed by itself, with no line feeds: how the terminal moved the old text doesn't matter.
        let drawn = t.text();
        assert!(!drawn.contains('\n'), "{drawn:?}");
        for line in drawn.split("\x1b[K") {
            assert!(strip(line).chars().count() < usize::from(cols), "{line:?}");
        }
    }
    t.press("\r");
    let (_, all) = t.end();
    assert!(printed(all.rsplit(CLOSE).next().unwrap()).starts_with("→ telepy ssh box@pi\n"), "{all:?}");
}

/// 第一個畫面還沒寫完時改了視窗：也算數，畫完就照新的大小重畫，不用等按鍵。畫面大到塞不進 macOS 終端機的緩衝區，
/// 所以 `hold` 讓 telepy 停在寫到一半的地方（Linux 的緩衝區大得多，那裡不一定停得住）。
/// The window changed while the very first frame was still being written: it counts, and the menu is drawn again for the
/// new size without waiting for a key. The frame is too big for a macOS terminal's buffer, so `hold` keeps telepy half
/// way through writing it (Linux buffers far more, and may not hold it there).
#[test]
fn a_resize_during_the_first_frame_counts() {
    let many = (1..=150).map(|id| tunnel(id, &format!("device-{id:03}-{}", "x".repeat(60)), "online")).collect();
    let t = Terminal::open(&server(many, Duration::ZERO), &["ssh"], &[]);
    t.hold.store(true, Ordering::Relaxed);
    let resize = |cols, rows| assert_eq!(unsafe { libc::ioctl(t.master.as_ref().unwrap().as_raw_fd(), libc::TIOCSWINSZ as _, &window(cols, rows)) }, 0);
    let drawn = |times| {
        let end = Instant::now() + Duration::from_secs(20);
        while frames(&t.seen.lock().unwrap()) < times {
            assert!(Instant::now() < end, "not drawn {times} time(s)");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    resize(200, 140);
    drawn(1);
    resize(30, 6);
    t.hold.store(false, Ordering::Relaxed);
    drawn(2);
}

#[test]
fn nothing_to_pick_says_why() {
    let offline = server(vec![tunnel(1, "old", "offline"), tunnel(2, "new", "never")], Duration::ZERO);
    let (status, all) = Terminal::open(&offline, &["ssh"], &[]).end();
    assert_eq!(status.code(), Some(1));
    assert!(all.contains("None of your devices is online"), "{all:?}");
    // 只有一條通道的 `status` 照舊直接用它。/ `status` with a single tunnel still just uses it.
    let one = server(vec![tunnel(1, "box", "online")], Duration::ZERO);
    let (status, all) = Terminal::open(&one, &["status"], &[]).end();
    assert!(status.success() && !all.contains("Choose") && !all.contains('→'), "{all:?}");
}

/// 不能問的時候，跟沒有選單時一樣：說明 / 錯誤 / 結束碼。/ Where asking isn't possible it is as without a menu: the help, the error, the exit code.
#[test]
fn scripts_never_see_the_menu() {
    let url = devices();
    let home = tempfile::tempdir().unwrap();
    // 環境裡沒有伺服器與 token 時印整份說明（有的話 clap 只說少了什麼，本來就這樣）。/ With no server or token in the environment it is the whole help (with them clap only names what is missing, as before).
    for name in ["ssh", "sftp"] {
        let o = command(&url, &[name], home.path()).env_remove("TELEPY_URL").env_remove("TELEPY_TOKEN").stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.code() == Some(2) && err.contains(&format!("Usage: telepy {name} [OPTIONS] <TARGET>")) && err.contains("Global options:"), "{err}");
        let o = command(&url, &[name, "--help"], home.path()).stdin(Stdio::null()).output().unwrap();
        assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("[OPTIONS] <TARGET>"));
    }
    // `login` 也一樣：沒有終端機就不問網址，`--server` / `TELEPY_URL` 在這裡照舊不算數。/ `login` likewise: without a terminal no address is asked for, and `--server` / `TELEPY_URL` count for nothing here, as before.
    let o = command(&url, &["login"], home.path()).env_remove("TELEPY_URL").env_remove("TELEPY_TOKEN").stdin(Stdio::null()).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.code() == Some(2) && err.contains("Usage: telepy login [OPTIONS] <URL>") && !err.contains("server address"), "{err}");
    let o = command(&url, &["login", "--server", &url], home.path()).env_remove("TELEPY_URL").stdin(Stdio::null()).output().unwrap();
    assert!(o.status.code() == Some(2) && !home.path().join("config/config.json").exists(), "{o:?}");
    for (args, code, want) in [
        (&["ssh"][..], 2, "required arguments were not provided"),
        (&["rm"], 2, "required arguments were not provided"),
        (&["rm", "--keep-device"], 2, "required arguments were not provided"),
        (&["rejoin"], 2, "required arguments were not provided"),
        (&["rejoin", "--now"], 2, "required arguments were not provided"),
        (&["rejoin", "box"], 2, "add --now to have Telepy run it on the device through the tunnel"),
        (&["login"], 2, "required arguments were not provided"),
        (&["login", "--with-token", "tpt_test"], 2, "required arguments were not provided"),
        (&["sftp"], 2, "required arguments were not provided"),
        (&["ssh", "-N"], 2, "required arguments were not provided"),
        (&["status"], 1, "Name a tunnel. You can use: box, nas, old"),
        (&["vpn"], 1, "Name a tunnel. You can use: box, nas, old"),
        (&["ssh", "nas"], 1, "'nas' has several accounts; pick one with nas@<account>: admin, backup"),
        (&["config", "install"], 1, "Name the tunnels to install, or pass --all."),
        (&["keys", "check"], 2, "Usage: telepy keys check"),
        (&["lan", "ls"], 2, "Usage: telepy lan ls"),
        (&["lan", "scan", "--subnet", "192.168.1.0/24"], 2, "required arguments were not provided"),
        (&["sessions", "end"], 2, "Usage: telepy sessions end"),
        (&["recordings", "play"], 2, "Usage: telepy recordings play"),
        (&["lan", "wake"], 2, "Usage: telepy lan wake"),
        (&["lan", "wake", "box"], 2, "required arguments were not provided"),
        (&["run"], 2, "Usage: telepy run"),
        (&["run", "disk"], 1, "Name a tunnel. You can use: box, nas, old"),
        (&["browse", "close"], 2, "Usage: telepy browse close"),
        (&["forward"], 2, "Usage: telepy forward"),
        (&["forward", "box"], 2, "required arguments were not provided"),
        (&["config", "install", "--file", "/nonexistent/x"], 1, "Name the tunnels to install, or pass --all."),
    ] {
        let o = command(&url, args, home.path()).stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(code), "{args:?}: {err}");
        assert!(err.contains(want) && !err.contains("Choose"), "{args:?}: {err}");
        // 在終端機上，但說了要給腳本的格式，或在 CI。/ On a terminal, but the script format was asked for, or it is CI.
        for (more, flag) in [(&[("CI", "true")][..], None), (&[("TELEPY_PLAIN", "1")], None), (&[("TERM", "dumb")], None), (&[], Some("--plain"))] {
            let args: Vec<&str> = args.iter().copied().chain(flag).collect();
            let (status, all) = Terminal::open(&url, &args, more).end();
            assert_eq!(status.code(), Some(code), "{args:?} {more:?}: {all:?}");
            assert!(!all.contains("Choose") && !all.contains(OPEN), "{args:?} {more:?}: {all:?}");
        }
    }
    let (status, all) = Terminal::open(&url, &["status", "--json"], &[]).end();
    assert!(status.code() == Some(1) && !all.contains("Choose"), "{all:?}");
    // 要了 `--json` 就是給程式讀的：不問。/ `--json` is for a program to read: nobody is asked.
    for args in [&["lan", "ls", "--json"][..], &["keys", "check", "--json"], &["sessions", "--json", "end"]] {
        let (status, all) = Terminal::open(&url, args, &[]).end();
        assert!(status.code() == Some(2) && strip(&all).contains("Usage: telepy") && !all.contains(OPEN), "{args:?}: {all:?}");
    }
    // 說明與用法也是原本的寫法（必填就是必填）。/ The help and the usage are the strict ones too (required reads as required).
    let (status, all) = Terminal::open(&url, &["--plain", "lan", "wake", "--help"], &[]).end();
    assert!(status.success() && strip(&all).contains("lan wake [OPTIONS] <TUNNEL> <HOST>"), "{all:?}");
    let (status, all) = Terminal::open(&url, &["lan", "wake", "--help"], &[]).end();
    assert!(status.success() && strip(&all).contains("lan wake [OPTIONS] [TUNNEL] [HOST]"), "on a terminal both may be left out: {all:?}");
    // `config remove`：檔在那裡，但不能問。/ `config remove`: the file is there, but nobody can be asked.
    let o = command(&url, &["config", "remove"], installed(&url, &[(1, "box")]).path()).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("Name the tunnels to remove, or pass --all."), "{o:?}");
    for (more, flag) in [(&[("CI", "true")][..], None), (&[("TELEPY_PLAIN", "1")], None), (&[], Some("--plain"))] {
        let args: Vec<&str> = ["config", "remove"].into_iter().chain(flag).collect();
        let (status, all) = Terminal::open_in(installed(&url, &[(1, "box")]), &url, &args, more).end();
        assert!(status.code() == Some(1) && all.contains("Name the tunnels to remove, or pass --all.") && !all.contains(OPEN), "{more:?}: {all:?}");
    }
    // 打錯的名稱是錯誤，不是選單。/ A mistyped name is an error, not a menu.
    let (status, all) = Terminal::open(&url, &["ssh", "bax"], &[]).end();
    assert!(status.code() == Some(1) && all.contains("No tunnel called 'bax'") && !all.contains("Choose"), "{all:?}");
}

/// `telepy language`：號碼、Enter、打錯再問一次、Ctrl+D；選完用選的語言說話，下一次執行也是。接到管線時只印代號、不問。
/// `telepy language`: a number, Enter, a wrong answer asks again, Ctrl+D; afterwards it speaks the chosen language, in the
/// next run as well. Into a pipe it prints the code and asks nothing.
#[test]
fn the_language_is_asked_saved_and_spoken() {
    let saved = |home: &tempfile::TempDir| std::fs::read_to_string(home.path().join("config/prefs.json")).unwrap_or_default();
    let ask = |home: tempfile::TempDir, more: &[(&str, &str)]| {
        let all: Vec<(&str, &str)> = [("TELEPY_LANG", ""), ("LC_ALL", "zh_TW.UTF-8")].into_iter().chain(more.iter().copied()).collect();
        Terminal::open_in(home, "http://127.0.0.1:1", &["language"], &all)
    };
    let mut t = ask(tempfile::tempdir().unwrap(), &[]);
    t.wait_for("[1-3, Enter = 2]");
    assert!(strip(&t.text()).contains("2  繁體中文 (Traditional Chinese)   <- now"), "{}", t.text());
    t.press("7\r");
    std::thread::sleep(Duration::from_millis(100));
    t.press("\r");
    let (status, said, home) = t.end_at_home();
    assert!(status.success() && said.matches("[1-3, Enter = 2]").count() == 2 && said.contains("telepy 之後會用繁體中文"), "{said}");
    assert!(saved(&home).contains("\"language\": \"zh-TW\""), "{}", saved(&home));

    let mut t = ask(home, &[]);
    t.wait_for("[1-3, Enter = 2]");
    t.press("3\r");
    let (status, said, home) = t.end_at_home();
    assert!(status.success() && said.contains("telepy は日本語で表示します"), "{said}");

    // Ctrl+D（沒有要答）：什麼都沒改，結束碼跟其他選單的取消一樣。/ Ctrl+D (no answer): nothing changed, the exit code of any cancelled menu.
    let mut t = ask(home, &[]);
    t.wait_for("Enter = 3]");
    t.press("\x04");
    let (status, _, home) = t.end_at_home();
    assert!(status.code() == Some(130) && saved(&home).contains("\"ja\""), "{}", saved(&home));

    // 純文字主控台：存起來，但用英文說這裡看不到。/ The text console: saved, and told in English that it can't be seen here.
    let said = {
        let t = Terminal::open_in(home, "http://127.0.0.1:1", &["language", "zh-TW"], &[("TELEPY_LANG", ""), ("TERM", "linux"), ("LC_ALL", "zh_TW.UTF-8")]);
        let (status, said, home) = t.end_at_home();
        assert!(status.success() && saved(&home).contains("zh-TW"));
        let o = command("http://127.0.0.1:1", &["language"], home.path()).env("LC_ALL", "ja_JP.UTF-8").env_remove("TELEPY_LANG").stdin(Stdio::null()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "zh-TW\n");
        said
    };
    assert!(said.contains("Saved: Traditional Chinese.") && said.contains("TELEPY_LANG=zh-TW") && !said.contains("繁體"), "{said}");
    // `TELEPY_LANG` 排在存下的選擇前面：照存，但不說「之後都是」。/ `TELEPY_LANG` goes before the saved choice: saved, without claiming it takes over.
    let t = Terminal::open_in(tempfile::tempdir().unwrap(), "http://127.0.0.1:1", &["language", "en"], &[("TELEPY_LANG", "zh-TW")]);
    let (status, said, home) = t.end_at_home();
    assert!(status.success() && said.contains("已存下：English。") && said.contains("TELEPY_LANG（zh-TW）") && saved(&home).contains("\"en\""), "{said}");
    // 看不懂的：說有哪幾種。/ One it doesn't know: which there are.
    let o = command("http://127.0.0.1:1", &["language", "klingon"], tempfile::tempdir().unwrap().path()).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("telepy speaks en, zh-TW and ja"), "{o:?}");
}
