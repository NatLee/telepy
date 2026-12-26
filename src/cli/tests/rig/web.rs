//! 測試代替人在網頁上做的：核可一次登入（瀏覽器的同意頁，或輸入代碼的那一頁）。用在對真的伺服器跑的 `samples.rs` 與 `share.rs`。
//! What the tests do on the web in a person's place: approve a sign-in (the browser's consent page, or the page where a
//! code is typed). Used by `samples.rs` and `share.rs`, which run against the real server.
#![allow(dead_code)]

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{json, Value};

use crate::common::lab::Lab;
use crate::rig;

/// 同意頁上的選擇：自己勾的那幾個（預設不勾的），與限哪幾條通道（None = 全部）。/ The choices on the page: the boxes ticked by hand (those it leaves unticked), and the tunnels it is limited to (None = all).
#[derive(Clone, Copy, Default)]
pub struct Page<'a> {
    pub ticked: &'a [&'a str],
    pub tunnels: Option<&'a [i64]>,
}

/// 等到 telepy 印出登入網址。/ Wait until telepy has printed the sign-in URL.
pub fn link(t: &rig::Terminal) -> String {
    let found = |text: &str| text.split_whitespace().find(|w| w.contains("/oauth/authorize?") && w.contains("scope=")).map(str::to_string);
    t.wait_until("the sign-in URL", |text| found(text).is_some() && text.ends_with('\n'));
    found(&rig::strip(&t.text())).unwrap()
}

/// 登入網址的參數。/ The sign-in URL's parameters.
pub fn query(url: &str) -> HashMap<String, String> {
    url.split_once('?').unwrap().1.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), pct(v))).collect()
}

/// 代替瀏覽器核可一次登入：照 telepy 印的網址核可，再把瀏覽器會被帶去的 loopback 網址打一次。回核可的狀態碼與回答的開頭。
/// Approve a sign-in as the browser would: approve what the URL telepy printed asks for, then call the loopback
/// address the browser would be sent to. Returns the approval's status and the beginning of its answer.
pub async fn approve(lab: &Lab, web: &str, url: &str, page: Page<'_>) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let q = query(url);
    let mut choice = json!({"response_type": "code", "client_id": q["client_id"], "redirect_uri": q["redirect_uri"], "code_challenge": q["code_challenge"], "code_challenge_method": "S256", "scope": q["scope"], "state": q["state"], "resource": q.get("resource"), "approve": true});
    if !page.ticked.is_empty() {
        choice["scopes"] = json!(q["scope"].split(' ').collect::<Vec<_>>());
        choice["opt_in"] = json!(page.ticked);
    }
    if let Some(tunnels) = page.tunnels {
        choice["tunnel_ids"] = json!(tunnels);
    }
    let r = lab.app.post("/api/oauth/authorize", Some(web), choice).await;
    if let Some(to) = r.json["redirect_to"].as_str() {
        // `http://127.0.0.1:<port>/callback?code=…&state=…`
        let rest = to.strip_prefix("http://").unwrap_or(to);
        let (hostport, path) = rest.split_once('/').unwrap_or((rest, ""));
        if let Ok(mut s) = tokio::net::TcpStream::connect(hostport).await {
            let _ = s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {hostport}\r\nConnection: close\r\n\r\n").as_bytes()).await;
            let mut page = Vec::new();
            let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut page)).await;
        }
    }
    (r.status.as_u16(), r.text.chars().take(300).collect())
}

/// 在另一台裝置上輸入代碼、核可。回伺服器要人核可的那幾個權限。/ Type the code on another device and approve it. Returns the permissions the page asked to approve.
pub async fn approve_code(lab: &Lab, web: &str, code: &str, page: Page<'_>) -> Vec<String> {
    let r = lab.app.post("/api/oauth/device/lookup", Some(web), json!({"user_code": code})).await;
    assert_eq!(r.status.as_u16(), 200, "{}", r.text);
    let asked: Vec<String> = r.json["scopes"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect();
    let choice = json!({"request_id": r.json["request_id"], "user_code": code, "approve": true, "scopes": asked, "opt_in": page.ticked, "tunnel_ids": page.tunnels});
    let d = lab.app.post("/api/oauth/device/decide", Some(web), choice).await;
    assert_eq!(d.status.as_u16(), 200, "{}", d.text);
    asked
}

/// `%XX` 與 `+` 解回來（登入網址的參數）。/ Decode `%XX` and `+` (the sign-in URL's parameters).
pub fn pct(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = if b[i] == b'%' && i + 2 < b.len() + 1 { std::str::from_utf8(&b[i + 1..(i + 3).min(b.len())]).ok().filter(|h| h.len() == 2).and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        match (b[i], hex) {
            (_, Some(c)) => {
                out.push(c);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 這個登入現在有的權限，與限哪幾條通道。/ The permissions a sign-in has now, and the tunnels it is limited to.
pub fn held(profile: &Value) -> (Vec<String>, Option<Vec<i64>>) {
    let c = &profile["user"]["credential"];
    let scopes = c["scopes"].as_array().unwrap_or_else(|| panic!("{profile}")).iter().map(|s| s.as_str().unwrap().to_string()).collect();
    (scopes, c["tunnel_ids"].as_array().map(|a| a.iter().map(|id| id.as_i64().unwrap()).collect()))
}
