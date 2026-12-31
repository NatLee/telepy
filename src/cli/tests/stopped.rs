//! `cp`、`exec` 做到一半被停掉（Ctrl+C、`kill`）或斷線：本機原本的檔案還在、不留半個檔案，伺服器上開著的東西有關掉；
//! `rm` 停不下來，就說清楚做到哪裡。
//! 編好的 `telepy` 對一個假伺服器，訊號是真的。
//! `cp` and `exec` stopped halfway (Ctrl+C, `kill`) or cut off: the file that was here is still there, no half file is left,
//! and what was opened on the server is closed. `rm` cannot be called off, so it says how far it is. The built `telepy`
//! against a fake server, with real signals.
#![cfg(unix)]

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "rig/signals.rs"]
mod signals;
#[path = "rig/full_disk.rs"]
mod full_disk;

const HANG: Duration = Duration::from_secs(60);

struct Fake {
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
    /// 放行：`later` 的指令、`gated` 的下載後半段等到這個才回答。/ Let go: `later`'s command and the second half of a `gated` download answer only then.
    released: Arc<AtomicBool>,
}

/// 假伺服器上的通道。/ The fake server's tunnels.
const TUNNELS: [(i64, &str); 5] = [(1, "box"), (2, "nas"), (3, "quick"), (4, "later"), (5, "held")];

fn answer(stream: &mut TcpStream, status: &str, body: &Value) {
    let body = body.to_string();
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

/// 請求的內容（可能跟標頭分開到）。/ The request's body, which may arrive apart from its headers.
fn body_of(stream: &mut TcpStream, mut seen: Vec<u8>) -> String {
    let mut buf = [0u8; 1024];
    while !seen.ends_with(b"}") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => seen.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

/// 刪除：`box` 停在還沒刪掉的地方、`nas` 停在刪掉之後的最後一步，等放行；`later` 刪掉之前就斷線；`quick` 是只在做完時才回答的舊伺服器；`held` 被拒絕。
/// A delete: `box` stops before the tunnel is gone and `nas` in the last step after it, until let go; `later` breaks off before; `quick` is an older server that answers only at the end; `held` is refused.
fn delete_told(stream: &mut TcpStream, path: &str, told: bool, log: &Mutex<Vec<String>>, let_go: &dyn Fn()) {
    let id = path.trim_start_matches("/api/reverse/server/keys/").split('?').next().unwrap();
    let ends = [
        json!({ "step": "service", "state": "done", "found": 2 }),
        json!({ "step": "keys", "state": "warn", "failed": 1 }),
        json!({ "step": "stop", "state": "done" }),
        json!({ "step": "telepy", "state": "done" }),
        json!({ "step": "disconnect", "state": "done" }),
        json!({ "step": "watch", "state": "failed", "reason": "came_back" }),
    ];
    let report = json!({ "deleted": true, "keys_left": 1, "service": { "came_back": true }, "steps": ends });
    if id == "3" {
        return answer(stream, "200 OK", &report);
    }
    assert!(told, "telepy asks to hear the steps");
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: alive\n\n");
    let mut say = |event: &str, data: &Value| {
        let _ = write!(stream, "event: {event}\ndata: {data}\n\n");
        let _ = stream.flush();
    };
    if id == "5" {
        return say("result", &json!({ "status": 403, "body": { "error": "not yours to delete" } }));
    }
    let start = |step: &str| json!({ "step": step, "state": "active" });
    // 服務與金鑰同時做，先開始的不一定先結束。/ The service and the keys go side by side; the first to start is not always the first to end.
    for step in [start("service"), start("keys"), ends[1].clone(), ends[0].clone(), start("stop"), ends[2].clone(), start("telepy")] {
        say("step", &step);
    }
    log.lock().unwrap().push(format!("HALF {id}"));
    match id {
        "1" => let_go(),
        "4" => return,
        _ => {}
    }
    // 開始看之前，伺服器先說一次報告（只差它有沒有又來）。/ Before the watch the server tells the report, all but whether it comes back.
    let so_far = json!({ "deleted": true, "keys_left": 1, "service": { "came_back": false }, "steps": ends[..5] });
    for step in [&ends[3], &start("disconnect"), &ends[4], &json!({ "step": "watch", "state": "active", "secs": 11, "report": so_far })] {
        say("step", step);
    }
    log.lock().unwrap().push(format!("GONE {id}"));
    if id == "2" {
        let_go();
    }
    say("step", &ends[5]);
    say("result", &json!({ "status": 200, "body": report }));
}

/// 假伺服器：下載先給一半，再依路徑卡住（`slow`）、斷掉（`cut`）、過一下（`later`）、等放行（`gated`）或馬上給完；`exec` 在 `quick` 上馬上跑完、`later` 等放行、`held` 要等核准，其他的跟上傳的每一段一樣卡住；開 session 花 `opening`，最多 `room` 個。`box` 後面有一台區網主機 `host`。
/// The fake server: a download sends half, then hangs (`slow`), breaks off (`cut`) or finishes, after a moment (`later`), once let go (`gated`) or at once; `exec` ends at once on `quick`, once let go on `later`, waits for approval on `held`, and hangs elsewhere, as upload parts do; opening a session takes `opening`, and there is room for `room`. Behind `box` is a LAN host `host`.
fn fake(opening: Duration, room: usize) -> Fake {
    fake_closing(opening, room, Duration::ZERO)
}

/// 同上，關一個 session（或取消上傳）花 `closing`。/ The same, where closing a session (or cancelling an upload) takes `closing`.
fn fake_closing(opening: Duration, room: usize, closing: Duration) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let released = Arc::new(AtomicBool::new(false));
    let (log, go) = (asked.clone(), released.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (log, go) = (log.clone(), go.clone());
            std::thread::spawn(move || {
                let let_go = || {
                    let end = Instant::now() + HANG;
                    while !go.load(Ordering::SeqCst) && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                };
                let mut seen = Vec::new();
                let mut buf = [0u8; 4096];
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => seen.extend_from_slice(&buf[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&seen).to_string();
                let line = request.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                // 記下來與「第幾個」同時決定：兩個一起到也只有一個是第一。/ Logged and ranked at once: of two arriving together one is still first.
                let nth = {
                    let mut log = log.lock().unwrap();
                    log.push(line.clone());
                    log.iter().filter(|l| **l == line).count()
                };
                let (method, path) = line.split_once(' ').unwrap();
                if path.starts_with("/api/reverse/server/dashboard") {
                    let t = |(id, name): &(i64, &str)| json!({ "id": id, "host_friendly_name": name, "health": "online", "reverse_port": 7000 + id, "is_owner": true, "labels": [] });
                    answer(&mut stream, "200 OK", &json!({ "tunnels": TUNNELS.iter().map(t).collect::<Vec<_>>(), "latency": {} }));
                } else if path.ends_with("/usernames") {
                    answer(&mut stream, "200 OK", &json!({ "usernames": [{ "id": 3, "username": "pi" }], "default_username_id": 3 }));
                } else if path == "/api/reverse/server/1/lan/hosts" {
                    answer(&mut stream, "200 OK", &json!({ "hosts": [{ "id": 7, "address": "10.0.0.5", "label": "host" }] }));
                } else if method == "POST" && path == "/api/reverse/server/1/lan/hosts/7/files" {
                    body_of(&mut stream, seen);
                    answer(&mut stream, "200 OK", &json!({ "session": "lanf", "login": "nat", "address": "10.0.0.5", "auth": "telepy" }));
                } else if path.starts_with("/api/sftp/download") {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 8\r\nConnection: close\r\n\r\nnew!");
                    let _ = stream.flush();
                    if path.contains("slow") {
                        std::thread::sleep(HANG);
                    } else if path.contains("gated") {
                        let_go();
                        let _ = write!(stream, "new!");
                    } else if !path.contains("cut") {
                        std::thread::sleep(Duration::from_millis(if path.contains("later") { 3000 } else { 0 }));
                        let _ = write!(stream, "new!");
                    }
                } else if path.starts_with("/api/sftp/stat") {
                    answer(&mut stream, "404 Not Found", &json!({ "error": "no such file" }));
                } else if method == "PUT" && path.contains("early") {
                    // 還沒讀內容就回答，之後不再理它。/ Answers before reading the body, and is done with it.
                    answer(&mut stream, "403 Forbidden", &json!({ "error": "can't create files here", "code": "dir_not_writable" }));
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                    while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
                } else if method == "POST" && path == "/api/ai/sessions" {
                    std::thread::sleep(opening);
                    if nth > room {
                        answer(&mut stream, "400 Bad Request", &json!({ "error": "full", "code": "session_limit" }));
                        return;
                    }
                    let body = body_of(&mut stream, seen);
                    let name = TUNNELS.iter().find(|(id, _)| body.contains(&format!("\"tunnel_id\":{id}"))).map_or("box", |t| t.1);
                    answer(&mut stream, "201 Created", &json!({ "id": format!("ais_{name}") }));
                } else if method == "POST" && (path.ends_with("/ais_quick/exec") || path.ends_with("/ais_later/exec")) {
                    if path.contains("later") {
                        let_go();
                    }
                    answer(&mut stream, "200 OK", &json!({ "stdout": "up 1 day\n", "stderr": "", "exit_code": 0 }));
                } else if method == "POST" && path.ends_with("/ais_held/exec") {
                    answer(&mut stream, "400 Bad Request", &json!({ "error": "This command needs the tunnel owner's approval (rule `reboot`). Request #1 is waiting in Telepy." }));
                } else if path.ends_with("/delete-check") {
                    answer(&mut stream, "200 OK", &json!({ "tunnel": { "name": "it" }, "online": true, "accounts": ["pi"] }));
                } else if method == "DELETE" && path.starts_with("/api/reverse/server/keys/") {
                    delete_told(&mut stream, path, request.contains("text/event-stream"), &log, &let_go);
                } else if method == "DELETE" {
                    std::thread::sleep(closing);
                    log.lock().unwrap().push(format!("DONE {line}"));
                    answer(&mut stream, "200 OK", &json!({}));
                } else {
                    // `exec`、上傳的一段。/ `exec`, a part of an upload.
                    std::thread::sleep(HANG);
                }
            });
        }
    });
    Fake { url, asked, released }
}

impl Fake {
    fn command(&self, args: &[&str], home: &Path) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
        c.args(args).current_dir(home).env("HOME", home).env("TELEPY_CONFIG_DIR", home.join("config"));
        c.env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1").env("TELEPY_URL", &self.url).env("TELEPY_TOKEN", "tpt_test");
        c.env_remove("TELEPY_UI").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        signals::from_default(&mut c);
        c
    }

    fn asked(&self, what: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|l| l.starts_with(what)).count()
    }

    fn wait_for(&self, what: &str, times: usize) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.asked(what) < times {
            assert!(Instant::now() < end, "never asked {what:?} {times} times: {:?}", self.asked.lock().unwrap());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn stop(child: Child, sig: i32) -> (Output, String) {
    unsafe { libc::kill(child.id() as i32, sig) };
    let since = Instant::now();
    let out = child.wait_with_output().unwrap();
    assert!(since.elapsed() < Duration::from_secs(5), "it ends soon");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    (out, err)
}

fn parts(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".part")).collect()
}

/// 等下載寫到一半。/ Wait until a download is halfway.
fn halfway(dir: &Path) {
    let end = Instant::now() + Duration::from_secs(20);
    while !parts(dir).iter().any(|p| std::fs::metadata(dir.join(p)).is_ok_and(|m| m.len() == 4)) {
        assert!(Instant::now() < end, "nothing was written");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `nohup telepy cp …`：一開始就不理會的訊號照舊不理會，關掉終端機也傳得完。
/// `nohup telepy cp …`: a signal ignored from the start stays ignored, so the copy outlives its terminal.
#[test]
fn a_signal_ignored_from_the_start_stays_ignored() {
    use std::os::unix::process::CommandExt;
    let server = fake(Duration::ZERO, 9);
    let home = tempfile::tempdir().unwrap();
    let mut cp = server.command(&["cp", "box:/later", "file"], home.path());
    unsafe {
        cp.pre_exec(|| {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            Ok(())
        });
    }
    let child = cp.spawn().unwrap();
    halfway(home.path());
    let (out, err) = stop(child, libc::SIGHUP);
    assert_eq!((out.status.code(), std::fs::read_to_string(home.path().join("file")).ok().as_deref()), (Some(0), Some("new!new!")), "{err}");
}

#[test]
fn a_download_that_does_not_finish_leaves_the_old_file() {
    let server = fake(Duration::ZERO, 9);
    for (path, existing) in [("slow", true), ("slow", false), ("cut", true), ("cut", false)] {
        let home = tempfile::tempdir().unwrap();
        let here = home.path().join("file");
        if existing {
            std::fs::write(&here, "the old one").unwrap();
        }
        let child = server.command(&["cp", &format!("box:/{path}"), "file"], home.path()).spawn().unwrap();
        let (code, err) = if path == "slow" {
            halfway(home.path());
            let (out, err) = stop(child, libc::SIGINT);
            assert!(err.contains("Stopped. Nothing here was changed."), "{err}");
            (out.status.signal().map(|s| 128 + s), err)
        } else {
            let out = child.wait_with_output().unwrap();
            (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
        };
        assert_eq!(code, Some(if path == "slow" { 130 } else { 1 }), "{path} {existing}: {err}");
        assert_eq!(std::fs::read_to_string(&here).ok().as_deref(), existing.then_some("the old one"), "{path}: {err}");
        assert_eq!(parts(home.path()), Vec::<String>::new(), "{path} {existing}");
    }
}

#[test]
fn a_finished_download_takes_the_old_files_place() {
    let server = fake(Duration::ZERO, 9);
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    std::fs::write(h.join("real"), "the old one").unwrap();
    std::fs::set_permissions(h.join("real"), std::fs::Permissions::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink("real", h.join("link")).unwrap();
    std::fs::create_dir(h.join("folder")).unwrap();
    // 連結留著、權限留著；資料夾就放進去。/ The link stays, so does the mode; a folder keeps the file's name.
    for (to, lands) in [("link", "real"), ("fresh", "fresh"), ("folder", "folder/file")] {
        let out = server.command(&["cp", "box:/file", to], h).output().unwrap();
        assert!(out.status.success(), "{to}: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(std::fs::read_to_string(h.join(lands)).unwrap(), "new!new!", "{to}");
    }
    assert!(std::fs::symlink_metadata(h.join("link")).unwrap().is_symlink());
    assert_eq!(mode(&h.join("real")), 0o640);
    // 不是一般檔案就直接寫。/ Not a regular file: written straight through.
    let out = server.command(&["cp", "box:/file", "/dev/stdout"], h).output().unwrap();
    assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stdout).as_ref()), (Some(0), "new!new!"), "{}", String::from_utf8_lossy(&out.stderr));
    if unsafe { libc::geteuid() } != 0 {
        // 唯讀的檔案照舊不蓋；資料夾不能放新檔案、檔案本身可以寫，照舊寫得進去。/ A read-only file is still refused; a writable file in a folder that takes no new ones still works.
        std::fs::set_permissions(h.join("real"), std::fs::Permissions::from_mode(0o440)).unwrap();
        let out = server.command(&["cp", "box:/file", "real"], h).output().unwrap();
        assert!(out.status.code() == Some(1) && String::from_utf8_lossy(&out.stderr).contains("Permission denied"), "{}", String::from_utf8_lossy(&out.stderr));
        std::fs::write(h.join("folder/file"), "the old one").unwrap();
        std::fs::set_permissions(h.join("folder"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let out = server.command(&["cp", "box:/file", "folder"], h).output().unwrap();
        std::fs::set_permissions(h.join("folder"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(std::fs::read_to_string(h.join("folder/file")).unwrap(), "new!new!");
    }
    assert_eq!(parts(h), Vec::<String>::new());
}

#[test]
fn a_stopped_upload_is_taken_off_the_device() {
    // 只有一段的檔案整個都送出去了：不能說裝置上的沒變。/ A file of one part is sent whole: it can't say the device's was not changed.
    for (size, says) in [(20_000_000, "The file on the device was not changed."), (1000, "may already be replaced"), (0, "may already be replaced")] {
        let server = fake(Duration::ZERO, 9);
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("up"), vec![7u8; size]).unwrap();
        let child = server.command(&["cp", "up", "box:/srv/up"], home.path()).spawn().unwrap();
        server.wait_for("PUT /api/sftp/upload-part/1/pi?", 1);
        let (out, err) = stop(child, libc::SIGINT);
        assert!(out.status.signal() == Some(libc::SIGINT) && err.contains(says), "{size}: {err}");
        let asked = server.asked.lock().unwrap().clone();
        let id = |l: &str| l.split("upload=").nth(1).unwrap().split('&').next().unwrap().to_string();
        let find = |m: &str| asked.iter().find(|l| l.starts_with(m)).unwrap_or_else(|| panic!("no {m} in {asked:?}"));
        assert_eq!(id(find("PUT")), id(find("DELETE /api/sftp/upload-part/1/pi?path=%2Fsrv%2Fup")));
    }
}

#[test]
fn a_stopped_exec_closes_its_sessions() {
    // 指令在跑；`kill`；session 還在開；第二台在等名額（不必等它）。
    // The command is running; `kill`; the sessions are still opening; the second device waits for a slot (which need not be waited for).
    let running = "POST /api/ai/sessions/";
    let any = "POST /api/ai/sessions";
    for (step, times, opening, room, sig) in [
        (running, 2, Duration::ZERO, 9, libc::SIGINT),
        (running, 2, Duration::ZERO, 9, libc::SIGTERM),
        (any, 2, Duration::from_millis(2500), 9, libc::SIGINT),
        (any, 3, Duration::ZERO, 1, libc::SIGINT),
    ] {
        let case = format!("{step} {times} {opening:?} {room} {sig}");
        let server = fake(opening, room);
        let home = tempfile::tempdir().unwrap();
        let child = server.command(&["exec", "box", "nas", "--", "sleep", "60"], home.path()).spawn().unwrap();
        server.wait_for(step, times);
        std::thread::sleep(Duration::from_millis(100));
        let (out, err) = stop(child, sig);
        assert!(out.status.signal() == Some(sig) && err.contains("may still finish on its device") && !err.contains("error:"), "{case}: {err}");
        assert_eq!(server.asked("DELETE /api/ai/sessions/ais_"), room.min(2), "{case}: {:?}", server.asked.lock().unwrap());
        // 停的時候 session 還在開：開好了也不能再把指令送出去。/ Stopped while the sessions were opening: once open, the command must not be sent.
        assert!(opening.is_zero() || server.asked(running) == 0, "{case}: {:?}", server.asked.lock().unwrap());
    }
}

/// 伺服器沒讀完內容就先說不行：馬上把它的話印出來，不當成斷線重送。
/// The server refuses before reading the body: its words are printed at once, not taken for a dropped connection and resent.
#[test]
fn an_answer_before_the_upload_is_read_is_heard() {
    let server = fake(Duration::ZERO, 9);
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("up"), vec![7u8; 10_000_000]).unwrap();
    let out = server.command(&["cp", "up", "box:/root/early"], home.path()).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.code() == Some(4) && err.contains("can't create files here"), "{err}");
    assert_eq!(server.asked("PUT "), 1, "asked once");
}

/// 關掉終端機時 HUP 常常來兩次：第二次不能打斷收拾。/ A closed terminal often sends HUP twice: the second must not cut the clean-up short.
#[test]
fn a_second_hangup_does_not_stop_the_clean_up() {
    let server = fake_closing(Duration::ZERO, 9, Duration::from_millis(500));
    let home = tempfile::tempdir().unwrap();
    let child = server.command(&["exec", "box", "--", "sleep", "60"], home.path()).spawn().unwrap();
    server.wait_for("POST /api/ai/sessions/", 1);
    unsafe { libc::kill(child.id() as i32, libc::SIGHUP) };
    server.wait_for("DELETE ", 1);
    let (out, err) = stop(child, libc::SIGHUP);
    assert!(out.status.signal() == Some(libc::SIGHUP) && err.contains("may still finish"), "{err}");
    assert_eq!(server.asked("DONE DELETE"), 1, "it waited for the session to close");
}

/// 一條可以確認「真的沒有人在讀」的管子（FIFO）。
/// A pipe that can tell when really nobody reads it any more (a FIFO).
struct Fifo(std::path::PathBuf);

impl Fifo {
    /// 在 `dir` 裡開一條：讀的那端，寫的那端。/ One in `dir`: its reading end, its writing end.
    fn open(dir: &Path) -> (Fifo, std::fs::File, std::fs::File) {
        use std::os::fd::AsRawFd;
        use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
        let path = dir.join("out.fifo");
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // 不等另一端：先開讀的，再開寫的，然後讀的改回會等。/ Without waiting for the other end: the reader first, then the writer, then the reader waits again.
        let reader = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&path).unwrap();
        let writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert_eq!(unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, 0) }, 0);
        (Fifo(path), reader, writer)
    }

    /// 等到沒有人在讀。關掉自己那一端還不夠：別的測試正在啟動程式的話，它 fork 出來、還沒 exec 的那個行程也握著一份，這時寫進去的
    /// 還是寫得成，SIGPIPE 就不會來了（幾項測試一起跑、機器又忙時，四次錯三次）。沒有人在讀的 FIFO，不等的寫端打不開（ENXIO）。
    /// Wait until nobody reads. Closing one's own end is not enough: while another test is starting a program, the process
    /// it forked holds a copy until it execs, a write in that moment still succeeds, and the SIGPIPE never comes (three runs
    /// out of four, with the tests side by side on a busy machine). A FIFO nobody reads refuses a writer that does not
    /// wait (ENXIO).
    fn wait_unread(&self) {
        use std::os::unix::fs::OpenOptionsExt;
        let end = Instant::now() + Duration::from_secs(30);
        while !std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&self.0).is_err_and(|e| e.raw_os_error() == Some(libc::ENXIO)) {
            assert!(Instant::now() < end, "something still reads the pipe");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// 讀輸出的那一方走了（`| head -1`、`2>&1 | grep -q .`）也是被停下來：開著的照樣關掉、什麼都不說（沒人在讀），照 SIGPIPE
/// 結束（shell 裡是 141）。沒接管訊號的指令照舊一寫就被 SIGPIPE 結束：`broken_pipe.rs` 的 `a_closed_pipe_ends_telepy_quietly`。
/// The reader of the output leaving (`| head -1`, `2>&1 | grep -q .`) is a stop too: what is open is closed all the same,
/// nothing is said (nobody reads), and it ends by SIGPIPE (141 in a shell). A command that does not take the signals over
/// still dies at its first write: `a_closed_pipe_ends_telepy_quietly` in `broken_pipe.rs`.
#[test]
fn the_reader_leaving_is_a_stop_too() {
    // （指令, stderr 也接進那條管子（`2>&1`）, 讀幾行就走（0 = 一開始就沒人讀）, 一定要關掉的）
    // 三台：第一台那行讀完就走，第二台接著印就撞上，第三台的 session 還開著。等核准：第一句「waiting for approval」就撞上
    // （`| head -1` 會在第二句，那要等 10 秒；session 一樣開著）。區網主機：讀完說登入誰的那行就走，成功那行撞上，區網的檔案
    // session 還開著。
    // (The command, whether stderr goes into the pipe too (`2>&1`), how many lines are read before leaving (0 = nobody reads
    // from the start), what must be closed.) Three devices: the first one's line is read, the second prints next and hits it,
    // the third's session is still open. Approval: the first "waiting for approval" hits it (`| head -1` would be the second,
    // 10 s later; the session is open just the same). A LAN host: the line naming the login is read, the success line hits it,
    // the LAN file session still open.
    // `--json`：工作中不寫 stdout，做完才寫的結果撞上關掉的管子：照舊以 SIGPIPE 結束，不是寫不出去卻回 0。
    // `--json`: nothing goes to stdout during the work, and the result written after it meets the closed pipe: ended by
    // SIGPIPE as before, not a result that could not be written and exit 0.
    let cases: [(&[&str], bool, usize, &[&str]); 4] = [
        (&["exec", "quick", "later", "nas", "--", "uptime"], false, 1, &["/api/ai/sessions/ais_quick", "/api/ai/sessions/ais_later", "/api/ai/sessions/ais_nas"]),
        (&["exec", "held", "--wait-approval", "--", "reboot"], true, 0, &["/api/ai/sessions/ais_held"]),
        (&["cp", "box/host:/gated", "."], true, 1, &["/api/reverse/server/1/lan/files/lanf"]),
        (&["exec", "quick", "--json", "--", "uptime"], false, 0, &["/api/ai/sessions/ais_quick"]),
    ];
    for (args, both, lines, closed) in cases {
        let server = fake(Duration::ZERO, 9);
        let home = tempfile::tempdir().unwrap();
        let (pipe, reader, writer) = Fifo::open(home.path());
        let reader = (lines > 0).then_some(reader);
        if reader.is_none() {
            pipe.wait_unread();
        }
        let mut command = server.command(args, home.path());
        if both {
            command.stderr(writer.try_clone().unwrap());
        }
        let child = command.stdout(writer).spawn().unwrap();
        drop(command);
        if let Some(reader) = reader {
            let mut reader = std::io::BufReader::new(reader);
            for _ in 0..lines {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0, "{args:?}: a line");
            }
        }
        pipe.wait_unread();
        // 每一台的指令都送到了才放行：機器忙時，第二台那行可能先撞上，第三台還沒去開 session，就沒有它的可關。
        // Let go once every device has its command: on a busy machine the second one's line can meet the closed pipe while
        // the third has not even asked for its session, and then there is none of it to close.
        for session in closed.iter().filter(|c| c.starts_with("/api/ai/sessions/")) {
            server.wait_for(&format!("POST {session}/exec"), 1);
        }
        server.released.store(true, Ordering::SeqCst);
        let since = Instant::now();
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(since.elapsed() < Duration::from_secs(5), "{args:?}: it ends soon");
        assert_eq!(out.status.signal(), Some(libc::SIGPIPE), "{args:?}: ended by SIGPIPE: {:?} {err}", out.status);
        // （stderr 也接進那條管子的，這裡讀不到它說了什麼。）/ (With stderr in the pipe too, what it said cannot be read here.)
        assert!(both || (!err.contains("Stopped") && !err.contains("error")), "{args:?}: nothing is said about it: {err}");
        for c in closed {
            assert!(server.asked(&format!("DONE DELETE {c}")) > 0, "{args:?}: {c} was closed: {:?}", server.asked.lock().unwrap());
        }
    }
}

/// 刪除邊做邊說：先結束的先印，刪掉的那一刻就說刪好了；舊的伺服器做完才一起說，字一樣。斷線、被拒絕各說各的。
/// A delete is told as it goes: what ends first is printed first, and "Deleted" comes the moment the tunnel is gone; an
/// older server's steps come together at the end in the same words. A cut connection and a refusal say what they are.
#[test]
fn a_delete_is_told_step_by_step() {
    let server = fake(Duration::ZERO, 9);
    server.released.store(true, Ordering::SeqCst);
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = server.command(args, home.path()).output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let steps = |err: &str| err.lines().filter(|l| l.contains(": done") || l.contains(": warn") || l.contains(": failed")).map(str::to_string).collect::<Vec<_>>();
    let (code, out, live) = run(&["rm", "box", "--yes"]);
    assert_eq!((code, out.trim()), (Some(0), "Deleted box."), "{live}");
    let (_, _, late) = run(&["rm", "quick", "--yes"]);
    for (err, order) in [(&live, [1, 0, 2, 3, 4, 5]), (&late, [0, 1, 2, 3, 4, 5])] {
        let said = ["device service: done", "device keys: warn", "stopping it: done", "Telepy's records: done", "disconnecting: done", "staying away: failed (the device tried to connect again)"];
        let seen = steps(err);
        assert_eq!(seen.len(), said.len(), "each step once: {err}");
        for (line, i) in seen.iter().zip(order) {
            assert!(line.contains(said[i]), "{line:?} is not {:?}: {err}", said[i]);
        }
        assert!(err.contains("Something on the device still starts this tunnel.") && err.contains("1 key Telepy installed is still on the device"), "{err}");
    }
    // `--json`：只有報告，一步都不印。/ `--json`: the report and no step.
    let (code, out, err) = run(&["rm", "box", "--yes", "--json"]);
    assert_eq!((code, serde_json::from_str::<Value>(&out).unwrap()["steps"].as_array().unwrap().len(), steps(&err)), (Some(0), 6, vec![]), "{err}");
    let (code, _, err) = run(&["rm", "held", "--yes"]);
    assert!(code == Some(4) && err.contains("not yours to delete") && !err.contains("Deleted"), "{code:?} {err}");
}

/// 停不下來的刪除：還沒刪掉時照訊號結束、說它還在做；刪掉之後是「不等了」，結束碼 0，要自己動手的事（還留在裝置上的金鑰）
/// 照樣說，只有「它有沒有又來」沒人知道；斷線就說刪除還在做。`--json` 也一樣：刪掉之後不等的，印的是那時候知道的報告。
/// A delete cannot be called off: before the tunnel is gone the command ends by the signal and says it goes on; after, it
/// is only "not waiting" with exit 0, and what is left to do by hand (keys still on the device) is said all the same,
/// only whether the device comes back stays unknown; a cut connection says the delete goes on. The same with `--json`:
/// not waiting once it is deleted prints the report as known by then.
#[test]
fn leaving_a_delete_says_how_far_it_is() {
    for (name, id, mark, code, says, not) in [("box", 1, "HALF", None, "box is still being deleted", "Deleted box"), ("nas", 2, "GONE", Some(0), "nas is deleted. Whether its device", "still being deleted")] {
        let server = fake(Duration::ZERO, 9);
        let home = tempfile::tempdir().unwrap();
        let child = server.command(&["rm", name, "--yes"], home.path()).spawn().unwrap();
        server.wait_for(&format!("{mark} {id}"), 1);
        std::thread::sleep(Duration::from_millis(300));
        let (out, err) = stop(child, libc::SIGINT);
        let all = format!("{}{err}", String::from_utf8_lossy(&out.stdout));
        assert_eq!((out.status.code(), out.status.signal()), (code, code.is_none().then_some(libc::SIGINT)), "{name}: {all}");
        assert!(all.contains(says) && !all.contains(not) && all.contains("stopping it: done"), "{name}: {all}");
        assert_eq!(all.contains("1 key Telepy installed is still on the device"), code == Some(0), "{name}: only once the report was told: {all}");
        assert!(!all.contains("Something on the device still starts this tunnel."), "{name}: nobody watched to the end: {all}");
    }
    // 報告沒有沒等的那一步；`kill` 停掉的也印，再照訊號結束。/ The report lacks the step nobody waited for; one stopped with `kill` prints it too, then ends by the signal.
    for (name, id, mark, sig, code) in [("nas", 2, "GONE", libc::SIGINT, Some(0)), ("nas", 2, "GONE", libc::SIGTERM, None), ("box", 1, "HALF", libc::SIGINT, None)] {
        let server = fake(Duration::ZERO, 9);
        let home = tempfile::tempdir().unwrap();
        let child = server.command(&["rm", name, "--yes", "--json"], home.path()).spawn().unwrap();
        server.wait_for(&format!("{mark} {id}"), 1);
        std::thread::sleep(Duration::from_millis(300));
        let (out, err) = stop(child, sig);
        assert_eq!((out.status.code(), out.status.signal()), (code, code.is_none().then_some(sig)), "{name}: {err}");
        if mark == "HALF" {
            assert!(out.stdout.is_empty() && err.contains("box is still being deleted"), "nothing is known yet: {out:?}");
            continue;
        }
        let report: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
        let steps: Vec<&str> = report["steps"].as_array().unwrap().iter().filter_map(|s| s["step"].as_str()).collect();
        assert_eq!((&report["deleted"], &report["keys_left"], steps), (&json!(true), &json!(1), vec!["service", "keys", "stop", "telepy", "disconnect"]), "{report}");
        assert!(err.contains("nas is deleted. Whether its device") && !err.contains("still on the device"), "what the report says is not said twice: {err}");
    }
    // 報告寫不出去（磁碟滿），就不說成功。/ A report that can't be written (a full disk) is no success.
    let server = fake(Duration::ZERO, 9);
    let home = tempfile::tempdir().unwrap();
    let mut rm = server.command(&["rm", "nas", "--yes", "--json"], home.path());
    rm.stdout(std::fs::File::create(home.path().join("report")).unwrap());
    let child = full_disk::no_room_left(&mut rm).spawn().unwrap();
    server.wait_for("GONE 2", 1);
    std::thread::sleep(Duration::from_millis(300));
    let (out, err) = stop(child, libc::SIGINT);
    assert!(out.status.code() == Some(1) && err.contains("could not write the output"), "{:?}: {err}", out.status);
    let server = fake(Duration::ZERO, 9);
    let home = tempfile::tempdir().unwrap();
    let child = server.command(&["rm", "later", "--yes"], home.path()).spawn().unwrap();
    server.wait_for("HALF 4", 1);
    server.wait_for("GET /api/reverse/server/keys/4", 1);
    let (_, err) = stop(child, libc::SIGINT);
    assert!(err.contains("the delete goes on at Telepy") && err.contains("later is still being deleted"), "{err}");
}
