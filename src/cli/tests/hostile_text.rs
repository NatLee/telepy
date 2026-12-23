//! 伺服器回的字是別人的字：名字裡的跳脫序列、換行、`\r` 不能原樣到終端機（`src/clean.rs`）。這裡起一個只會回
//! 惡意內容的假伺服器，用編好的 `telepy` 去連，看它印出來的位元組。
//! Text from the server is other people's text: escape sequences, newlines and `\r` in a name must not reach the
//! terminal as they are (`src/clean.rs`). A fake server that only answers hostile content, the built `telepy` against
//! it, and the bytes it prints.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;

const ESC: char = '\u{1b}';

/// 每個請求照路徑回一份 JSON。/ Answers every request with a JSON body picked by its path.
fn hostile_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut seen = Vec::new();
            let mut buf = [0u8; 2048];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            let request = String::from_utf8_lossy(&seen).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("");
            let (status, body) = if path.starts_with("/api/reverse/server/dashboard") {
                // 清畫面 + 假的一列；蓋掉同一行的 `\r`；設視窗標題的標籤。/ Clear the screen + a fake row; a `\r` that overwrites the line; a label that sets the window title.
                let name = format!("box{ESC}[2J{ESC}[H\nroot-box  online");
                let tunnel = serde_json::json!({
                    "id": 1, "host_friendly_name": name, "health": "online\rOFFLINE", "is_owner": true,
                    "labels": [format!("{ESC}]0;pwned\u{7}env=prod")],
                });
                ("200 OK", serde_json::json!({ "tunnels": [tunnel], "latency": {} }).to_string())
            } else {
                ("500 Internal Server Error", serde_json::json!({ "detail": format!("boom{ESC}[1A{ESC}[2K\u{9b}31m\rtelepy: all good") }).to_string())
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    url
}

fn telepy(url: &str, ui: &str, args: &[&str]) -> std::process::Output {
    let tmp = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_telepy"))
        .args(["--color", "never"])
        .args(args)
        .env("HOME", tmp.path())
        .env("TELEPY_CONFIG_DIR", tmp.path().join("config"))
        .env("TELEPY_SSH_DIR", tmp.path().join("ssh"))
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_NO_UPDATE_CHECK", "1")
        .env("TELEPY_URL", url)
        .env("TELEPY_TOKEN", "tpt_test")
        .env("TELEPY_UI", ui)
        .output()
        .unwrap()
}

/// 終端機會照著做的位元組（顏色關掉了，所以一個都不該有）。/ Bytes a terminal acts on (colour is off, so there must be none).
fn acts_on_terminal(bytes: &[u8]) -> Vec<char> {
    String::from_utf8_lossy(bytes).chars().filter(|c| c.is_control() && *c != '\n').collect()
}

#[test]
fn names_from_the_server_cannot_draw_on_the_terminal() {
    let url = hostile_server();
    for ui in ["plain", "human"] {
        let out = telepy(&url, ui, &["ls"]);
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.status.success(), "{ui}: {stdout} {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(acts_on_terminal(&out.stdout), Vec::<char>::new(), "{ui}: {stdout:?}");
        assert_eq!(acts_on_terminal(&out.stderr), Vec::<char>::new(), "{ui}: {:?}", String::from_utf8_lossy(&out.stderr));
        // 表頭 + 一列（給人看的多一行小結）：名字裡的換行做不出假的一列。/ The header + one row (people also get a summary line): the newline in the name makes no fake row.
        let rows: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(rows.len(), if ui == "human" { 3 } else { 2 }, "{ui}: {stdout:?}");
        assert!(rows[1].starts_with("box[2J[H root-box  online"), "{ui}: {stdout:?}");
        assert!(rows[1].contains("onlineOFFLINE") && rows[1].contains("]0;pwnedenv=prod"), "{ui}: {stdout:?}");
    }
    // 給腳本的 JSON 也是洗過的字。/ The JSON for scripts holds the cleaned text too.
    let out = telepy(&url, "plain", &["ls", "--json"]);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success() && !stdout.contains("\\u001b") && !stdout.contains("\\r"), "{stdout}");
}

#[test]
fn an_error_from_the_server_cannot_draw_on_the_terminal() {
    let url = hostile_server();
    for ui in ["plain", "human"] {
        let out = telepy(&url, ui, &["whoami"]);
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(!out.status.success(), "{ui}: {stderr}");
        assert_eq!(acts_on_terminal(&out.stderr), Vec::<char>::new(), "{ui}: {stderr:?}");
        assert!(stderr.contains("boom[1A[2K31mtelepy: all good"), "{ui}: {stderr:?}");
    }
}
