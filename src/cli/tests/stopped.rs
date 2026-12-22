//! `cp`、`exec` 做到一半被停掉（Ctrl+C、`kill`）或斷線：本機原本的檔案還在、不留半個檔案，伺服器上開著的東西有關掉。
//! 編好的 `telepy` 對一個假伺服器，訊號是真的。
//! `cp` and `exec` stopped halfway (Ctrl+C, `kill`) or cut off: the file that was here is still there, no half file is left,
//! and what was opened on the server is closed. The built `telepy` against a fake server, with real signals.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const HANG: Duration = Duration::from_secs(60);

struct Fake {
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
}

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

/// 假伺服器：下載先給一半，再依路徑卡住（`slow`）、斷掉（`cut`）、過一下（`later`）或馬上給完；`exec` 與上傳的每一段卡住；開 session 花 `opening`，最多 `room` 個。
/// The fake server: a download sends half, then hangs (`slow`), breaks off (`cut`) or finishes, after a moment (`later`) or at once; `exec` and upload parts hang; opening a session takes `opening`, and there is room for `room`.
fn fake(opening: Duration, room: usize) -> Fake {
    fake_closing(opening, room, Duration::ZERO)
}

/// 同上，關一個 session（或取消上傳）花 `closing`。/ The same, where closing a session (or cancelling an upload) takes `closing`.
fn fake_closing(opening: Duration, room: usize, closing: Duration) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let log = log.clone();
            std::thread::spawn(move || {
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
                    let t = |id: i64, name: &str| json!({ "id": id, "host_friendly_name": name, "health": "online", "reverse_port": 7000 + id, "is_owner": true, "labels": [] });
                    answer(&mut stream, "200 OK", &json!({ "tunnels": [t(1, "box"), t(2, "nas")], "latency": {} }));
                } else if path.ends_with("/usernames") {
                    answer(&mut stream, "200 OK", &json!({ "usernames": [{ "id": 3, "username": "pi" }], "default_username_id": 3 }));
                } else if path.starts_with("/api/sftp/download") {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 8\r\nConnection: close\r\n\r\nnew!");
                    let _ = stream.flush();
                    if path.contains("slow") {
                        std::thread::sleep(HANG);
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
                    let id = if body_of(&mut stream, seen).contains("\"tunnel_id\":2") { "ais_nas" } else { "ais_box" };
                    answer(&mut stream, "201 Created", &json!({ "id": id }));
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
    Fake { url, asked }
}

impl Fake {
    fn command(&self, args: &[&str], home: &Path) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_telepy"));
        c.args(args).current_dir(home).env("HOME", home).env("TELEPY_CONFIG_DIR", home.join("config"));
        c.env("TELEPY_NO_KEYRING", "1").env("TELEPY_NO_UPDATE_CHECK", "1").env("TELEPY_URL", &self.url).env("TELEPY_TOKEN", "tpt_test");
        c.env_remove("TELEPY_UI").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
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
