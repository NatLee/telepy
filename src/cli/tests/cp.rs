//! `telepy cp` 下載資料夾時的進度：編好的 `telepy` 在真的虛擬終端機裡，對一個假的 Telepy。zip 邊打包邊送來，看不出總共多少，百分比是
//! 伺服器在另一條請求上說的；沒有得聽（舊的伺服器、斷了）就只有收了多少。
//! `telepy cp`'s progress for a folder: the built `telepy` in a real pseudo-terminal, against a fake Telepy. The zip is
//! written while it is sent and its size cannot be seen; the percent comes from what the server says on another request.
//! With nothing to hear (an older server, cut off) there is only how much was received.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod rig;
use rig::*;

const HALF: &[u8] = &[b'x'; 3 << 20];

/// 伺服器在旁邊說到哪之後：等 `go` 再說完、斷掉、或根本不給聽（舊的）。
/// What the server does beside the download: says how far it is and, after `go`, the rest; breaks off; or has nothing to hear (an older one).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Says {
    All,
    Cut,
    Nothing,
}

struct Server {
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
}

fn exists(go: &PathBuf) {
    let end = Instant::now() + Duration::from_secs(30);
    while !go.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 下載給一半就等 `go`。/ A download gives half, then waits for `go`.
fn serve(stream: &mut TcpStream, path: &str, says: Says, go: &PathBuf) {
    let mut say = |text: &str| drop(stream.write_all(text.as_bytes()).and_then(|()| stream.flush()));
    if path.starts_with("/api/sftp/download-progress/1/k3y") {
        say("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
        say("event: step\ndata: {\"read\":0,\"total\":null}\n\n");
        say("event: step\ndata: {\"read\":25,\"total\":100}\n\n");
        if says == Says::Cut {
            return std::thread::sleep(Duration::from_secs(1));
        }
        exists(go);
        say("event: step\ndata: {\"read\":100,\"total\":100}\n\nevent: result\ndata: {\"status\":200,\"body\":{}}\n\n");
    } else if path.starts_with("/api/sftp/download/") {
        let key = if says == Says::Nothing || !path.contains("&follow=1") { "" } else { "X-Telepy-Progress: k3y\r\n" };
        say(&format!("HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\n{key}Connection: close\r\n\r\n"));
        let _ = stream.write_all(HALF);
        exists(go);
        let _ = stream.write_all(HALF);
    } else {
        let body = telepy_says(path);
        say(&format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()));
    }
}

fn server(says: Says, go: PathBuf) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (url, asked) = (format!("http://{}", listener.local_addr().unwrap()), Arc::new(Mutex::new(Vec::new())));
    let log = asked.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (log, go) = (log.clone(), go.clone());
            std::thread::spawn(move || {
                let (mut seen, mut buf) = (Vec::new(), [0u8; 2048]);
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(n @ 1..) => seen.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let path = String::from_utf8_lossy(&seen).split_whitespace().nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(path.clone());
                serve(&mut stream, &path, says, &go);
            });
        }
    });
    Server { url, asked }
}

impl Server {
    fn heard(&self) -> bool {
        self.asked.lock().unwrap().iter().any(|p| p.starts_with("/api/sftp/download-progress/"))
    }
}

/// 現在畫著的那一行。/ The line drawn now.
fn now(t: &Terminal) -> String {
    let all = t.text();
    let frames: Vec<&str> = all.split("\r\u{1b}[J").collect();
    strip(frames.get(frames.len().saturating_sub(2)).unwrap_or(&""))
}

#[test]
fn a_folder_has_a_percent_when_the_server_says_how_far_it_is() {
    for says in [Says::All, Says::Cut, Says::Nothing] {
        let rig = Rig::of("cp");
        let telepy = server(says, rig.at("go"));
        let t = rig.telepy(&["box:~/photos", "./"], &[("TELEPY_URL", &telepy.url)]);
        t.wait_for("cp  photos");
        t.wait_for("3.0 MB");
        if says != Says::Nothing {
            t.wait_for(" 25%");
        }
        if says != Says::All {
            let end = Instant::now() + Duration::from_secs(10);
            while now(&t).contains('%') || !now(&t).contains("cp  photos  3.0 MB") {
                assert!(Instant::now() < end, "{says:?}: {:?}", now(&t));
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        std::fs::write(rig.at("go"), "").unwrap();
        let (code, all) = t.end();
        let said = strip(&all);
        assert_eq!((code, telepy.heard()), (0, says != Says::Nothing), "{says:?}: {said}");
        assert!(said.contains("✓ cp  box:~/photos → ./photos.zip (6.0 MB") && said.contains("zipped directory)"), "{says:?}: {said:?}");
        assert_eq!(std::fs::metadata(rig.at("here/photos.zip")).unwrap().len(), 2 * HALF.len() as u64);
    }
}

/// 沒有畫面就不必聽，請求跟以前一樣。/ With no picture there is nothing to hear for: the request is what it always was.
#[test]
fn nothing_is_followed_without_a_picture() {
    let rig = Rig::of("cp");
    std::fs::write(rig.at("go"), "").unwrap();
    let telepy = server(Says::All, rig.at("go"));
    let t = rig.telepy_on(&["box:~/photos", "./"], &[("TELEPY_URL", &telepy.url)], "2> ../said", window(100, 24));
    let (code, _) = t.end();
    assert_eq!((code, rig.read("said").trim()), (0, "box:~/photos → ./photos.zip (6291456 bytes, zipped directory)"));
    let asked = telepy.asked.lock().unwrap();
    assert!(asked.iter().any(|p| p == "/api/sftp/download/1/pi?path=~%2Fphotos") && !asked.iter().any(|p| p.contains("progress")), "{asked:?}");
}
