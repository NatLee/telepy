//! 失去權限就結束每一種進行中的 session（SSH lab 上）：檔案管理（允許帳號被拿掉 → 4009 + `files_close` 說為什麼）、
//! 筆電經 gateway 的 ssh（取消分享 → 馬上斷 + `session_ended` 事件）、看終端機（降成 VIEW → 4009，被看的人照用）；
//! 停用帳號：網頁登入全部撤銷（通知 socket 4010 `disabled`、access token / refresh 立刻失效）、終端機與檔案 4009、
//! MCP agent session 關掉、個人 API token 與 OAuth app 暫停（重新啟用就回來，網頁登入不會）、筆電 ssh 也連不上。
//! 遠端瀏覽器 / 遠端桌面 / RustDesk 的同一件事在各自的測試檔（它們的假服務在那裡）。
//! Losing access ends every kind of live session: files (account removed → 4009 + why in `files_close`), laptop SSH
//! through the gateway (unshare → cut at once + a `session_ended` event), watchers (lowered to VIEW → 4009, the watched
//! shell carries on). Disabling an account revokes its web sign-ins (4010 `disabled`, tokens stop at once), ends its
//! terminals / file managers (4009) and MCP agent sessions, and suspends its API tokens and OAuth apps (back on
//! re-enable; web sign-ins are not), and laptop SSH is refused. Remote browser / desktop / RustDesk live next to their
//! fake services in their own test files.
use crate::common;

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use common::lab::{Device, Hop, Lab, LabUser};
use common::TestApp;
use telepy_server::access_recheck::ENDED_BY;

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn events(lab: &Lab, token: &str, tunnel_id: i64) -> Vec<Value> {
    lab.app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(token)).await.json.as_array().cloned().unwrap_or_default()
}

/// 等一筆 `kind` 事件，訊息含 `needle`。/ Wait for a `kind` event whose message contains `needle`.
async fn wait_event(lab: &Lab, token: &str, tunnel_id: i64, kind: &str, needle: &str) -> String {
    for _ in 0..100 {
        if let Some(e) = events(lab, token, tunnel_id).await.into_iter().rev().find(|e| e["event"] == kind && e["message"].as_str().unwrap_or("").contains(needle)) {
            return e["message"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no {kind} event with {needle:?}: {:?}", events(lab, token, tunnel_id).await);
}

async fn wait_presence(lab: &Lab, tunnel_id: i64, what: &str, ok: impl Fn(&[telepy_server::presence::Entry]) -> bool) {
    for _ in 0..100 {
        if ok(&lab.app.state.presence.for_tunnel(tunnel_id)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("presence never became {what}: {:?}", lab.app.state.presence.for_tunnel(tunnel_id));
}

fn has_kind(p: &[telepy_server::presence::Entry], kind: &str, user: &str) -> bool {
    p.iter().any(|e| e.kind.as_str() == kind && e.username == user)
}

/// 開著的檔案管理 socket（登入裝置帳號後才回）。/ An open file manager socket, returned once the device login is up.
async fn file_manager(lab: &Lab, user: &LabUser, dev: &Device, os_user: &str) -> Ws {
    let base = lab.ws_base().await;
    let (mut ws, _) = connect_async(format!("{base}/ws/filemanager/")).await.unwrap();
    let auth = json!({"type": "auth", "token": user.token, "server_id": dev.tunnel_id.to_string(), "username": os_user});
    ws.send(Message::Text(auth.to_string().into())).await.unwrap();
    wait_presence(lab, dev.tunnel_id, "a file manager", |p| has_kind(p, "files", &user.username)).await;
    ws
}

/// 等伺服器關掉 socket，回 (關閉碼, 原因)。/ Wait for the server to close the socket.
async fn closed(ws: &mut Ws) -> (u16, String) {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("the socket was not closed") {
            Some(Ok(Message::Close(Some(f)))) => return (u16::from(f.code), f.reason.to_string()),
            Some(Ok(Message::Close(None))) | None => return (1005, String::new()),
            Some(Ok(_)) => {}
            Some(Err(e)) => panic!("socket error: {e}"),
        }
    }
}

/// 從 hub 等一則 `SESSION-ENDED`（`kind`）。/ Wait for a `SESSION-ENDED` of `kind` on the user's hub channel.
async fn session_ended(rx: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>, kind: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let m: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            if m["message"]["action"] == "SESSION-ENDED" && m["message"]["kind"] == kind {
                return m["message"].clone();
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no SESSION-ENDED for {kind}"))
}

/// 通道換了裝置金鑰：開著、閒著的檔案管理關掉（列的是舊的那台，下一個改名或刪除會落到新的那台）；改名不關。/ A new device
/// key closes an open, idle file manager (it lists the earlier machine, and the next rename or delete would land on the
/// new one); renaming the tunnel does not.
#[tokio::test]
async fn a_new_device_key_closes_an_open_file_manager() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let mut fm = file_manager(&lab, &alice, &dev, "ubuntu").await;
    let one = format!("/api/reverse/server/keys/{}", dev.tunnel_id);
    let r = lab.app.patch(&one, Some(&alice.token), json!({"host_friendly_name": "renamed"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    fm.send(Message::Text(json!({"type": "ping"}).to_string().into())).await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), fm.next()).await.expect("an answer to the ping") {
            Some(Ok(Message::Text(t))) if t.contains("pong") => break,
            Some(Ok(Message::Text(_) | Message::Ping(_))) => {}
            other => panic!("a rename must not close it: {other:?}"),
        }
    }
    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": lab.keygen("another-machine").public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(closed(&mut fm).await.0, 4005);
}

#[tokio::test]
async fn losing_access_ends_files_laptop_ssh_and_watchers() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await; // owner
    let bob = lab.user("bob").await; // VIEW sharee
    let carol = lab.user("carol").await; // ADMIN sharee who watches
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service, &bob.key])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    let id = dev.tunnel_id;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    lab.share(&alice, &dev, &carol, "admin", &[]).await;
    let allowed = format!("/tunnels/share/{id}/{}/allowed-usernames", bob.id);

    // 1. 檔案管理：允許帳號被拿掉 → 4009（原因 = 存取變了）、通知、`files_close` 說為什麼。
    // Files: the account leaves the allow-list → 4009, a notification, and why in `files_close`.
    let mut hub = lab.app.state.hub.subscribe_user(bob.id);
    let mut fm = file_manager(&lab, &bob, &dev, "ubuntu").await;
    let r = lab.app.patch(&allowed, Some(&alice.token), json!({"allowed_target_username_ids": []})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(closed(&mut fm).await, (4009, ENDED_BY.to_string()));
    let note = session_ended(&mut hub, "files").await;
    assert_eq!((note["reason"].as_str(), note["by"].as_str()), (Some("login_removed"), Some(ENDED_BY)), "{note}");
    wait_event(&lab, &alice.token, id, "files_close", "the login account is no longer allowed").await;
    wait_presence(&lab, id, "without files", |p| !has_kind(p, "files", "bob")).await;

    // 2. 筆電經 gateway 的 ssh（跑 20 秒）：取消分享 → 馬上斷，記一筆 `session_ended`。
    // Laptop SSH running 20 s: unsharing cuts it at once and logs `session_ended`.
    let r = lab.app.patch(&allowed, Some(&alice.token), json!({"allowed_target_username_ids": [ubuntu]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let laptop = [(Hop::Tunnel(&dev), "ubuntu")];
    let started = Instant::now();
    let (run, _) = tokio::join!(lab.laptop_exec(&bob, &laptop, "sleep 20"), async {
        wait_presence(&lab, id, "a laptop ssh", |p| has_kind(p, "ssh", "bob")).await;
        let r = lab.app.delete(&format!("/tunnels/unshare/{id}/{}", bob.id), Some(&alice.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    });
    assert!(!run.ok, "the laptop ssh must be cut: {run:?}");
    // bob 問得到為什麼（`telepy vpn` 靠它以 4 停下、不重連）。/ bob can ask why (`telepy vpn` stops with 4 instead of reconnecting).
    let r = lab.app.get("/api/sessions/ended", Some(&bob.token)).await;
    let ssh = r.json["ended"].as_array().and_then(|l| l.iter().find(|e| e["kind"] == "ssh")).cloned().unwrap_or_default();
    assert_eq!((ssh["by_me"].as_bool(), ssh["reason"].as_str()), (Some(false), Some("access to the tunnel was removed")), "{}", r.text);
    assert!(started.elapsed() < Duration::from_secs(15), "cut at once, not after the command finished");
    let note = session_ended(&mut hub, "ssh").await;
    assert_eq!(note["reason"], "access_removed", "{note}");
    wait_event(&lab, &alice.token, id, "session_ended", "access to the tunnel was removed").await;
    wait_presence(&lab, id, "without ssh", |p| !has_kind(p, "ssh", "bob")).await;

    // 3. 看終端機：carol 被降成 VIEW → 她的觀看 4009；bob 的 shell 照用。
    // Watching: carol lowered to VIEW → her watch closes 4009; bob's shell carries on.
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let mut t = lab.terminal(&bob, &dev, "ubuntu").await.expect("bob's terminal");
    t.expect("login:ubuntu@box").await;
    let mut w = lab.watch(&carol, &t.shell_id()).await.expect("carol watches");
    wait_presence(&lab, id, "a watcher", |p| has_kind(p, "watch", "carol")).await;
    let mut carol_hub = lab.app.state.hub.subscribe_user(carol.id);
    let r = lab.app.patch(&format!("/tunnels/update-permission/{id}/{}", carol.id), Some(&alice.token), json!({"permission_type": "view"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(w.wait_closed_reason().await, Some((4009, ENDED_BY.to_string())));
    assert_eq!(session_ended(&mut carol_hub, "watch").await["reason"], "access_removed");
    wait_event(&lab, &alice.token, id, "terminal_watch_end", "they no longer manage this tunnel").await;
    t.input("echo still-here\r").await;
    t.expect("still-here").await;
    assert!(has_kind(&lab.app.state.presence.for_tunnel(id), "terminal", "bob"), "the watched shell stays");
}

// ---------------------------------------------------------------- a key that is gone

/// 這個人這把個人金鑰的 id（沒有 = None）。/ The id of this person's personal key (None when Telepy has none).
async fn key_id(lab: &Lab, user: &LabUser) -> Option<i64> {
    let r = lab.app.get("/api/reverse/user/keys", Some(&user.token)).await;
    r.json.as_array().and_then(|l| l.iter().find(|k| k["key"].as_str().is_some_and(|key| key.starts_with(&user.key.bare())))).and_then(|k| k["id"].as_i64())
}

/// gateway 事件裡這一句有幾筆（不屬於任何通道的事件也算）。紀錄是累積的，所以每一步比的是「比剛才多」。
/// How many times the gateway's log holds this sentence (events that belong to no tunnel included). The log only
/// grows, so each step asks for "more than before".
async fn logged(lab: &Lab, kind: &str, needle: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM telepy_gateway_event WHERE event = ? AND instr(message, ?) > 0").bind(kind).bind(needle).fetch_one(&lab.app.state.db.read).await.unwrap()
}

/// 等到這一句比 `before` 多。/ Wait until this sentence is there more often than `before`.
async fn wait_logged(lab: &Lab, kind: &str, needle: &str, before: i64) {
    for _ in 0..100 {
        if logged(lab, kind, needle).await > before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no new {kind} event with {needle:?}");
}

/// 被停住的那個 ssh：測試在恢復它之前就失敗的話，離開時把它結束掉。停住的行程不會自己走（它處理不了任何事，連
/// ControlPersist 的時間都不會到），留著就一直在這台機器上。
/// The ssh that was stopped: when the test fails before it resumes it, it is ended on the way out. A stopped process
/// never leaves by itself (it handles nothing, not even its ControlPersist time), so left alone it stays on this machine.
struct Stopped {
    pid: u32,
    resumed: bool,
}

impl Stopped {
    fn signal(&self, sig: &str) -> bool {
        std::process::Command::new("kill").args([sig, &self.pid.to_string()]).status().is_ok_and(|s| s.success())
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        if !self.resumed {
            self.signal("-KILL");
        }
    }
}

/// 「為什麼結束」裡這個原因的筆電 ssh 有幾筆。/ How many laptop ssh "why did it end" holds with this reason.
async fn ended_with(lab: &Lab, user: &LabUser, why: &str) -> usize {
    let r = lab.app.get("/api/sessions/ended", Some(&user.token)).await;
    r.json["ended"].as_array().map_or(0, |l| l.iter().filter(|e| e["kind"] == "ssh" && e["reason"] == why).count())
}

/// 一條以個人金鑰登入的連線，活不過那把金鑰。刪金鑰是筆電不見時做的事：只擋「之後的登入」的話，拿著那台筆電的人手上
/// 開著的 shell 會一直開著。
/// ① 金鑰沒了（在 Telepy 刪掉、換成另一把、到期），用它登入的筆電 ssh 就斷，並說是哪一種；同一個人用另一把金鑰登入的
///    那個照常；金鑰回來了又連得上。
/// ② 留著、上面沒有任何 session 的 gateway 連線（OpenSSH 的 ControlMaster）什麼都做不了：開不了到裝置的通道、登記
///    不了轉發（不然裝置離線時它可以佔住那個 port 冒充裝置）、看不到招呼；重新檢查時整條被關掉，它先前登記的轉發也放掉。
/// ③ 帳號被停用時，留著沒在用的連線也被關掉。
/// A connection signed in with a personal key does not outlive that key. Deleting a key is what one does when a laptop
/// is lost: were only later sign-ins refused, the shell open in the hands of whoever holds that laptop would stay open.
/// ① A key that is gone (deleted in Telepy, replaced by another, expired) ends the laptop ssh it signed in, and says
///    which; the same person's ssh signed in with another key carries on; with the key back it connects again.
/// ② A gateway connection that is kept with no session on it (OpenSSH's ControlMaster) can do nothing: no channel to
///    a device, no forward (or it could hold the port and pose as the device while that is offline), no greeting; the
///    recheck closes it altogether and lets go of a forward it registered earlier.
/// ③ A disabled account's kept connection is closed as well.
#[tokio::test]
async fn a_key_that_is_gone_ends_the_ssh_it_signed_in() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    // 同一個人的第二把金鑰（另一台電腦）。/ The same person's second key (another computer).
    let other = LabUser { id: alice.id, username: alice.username.clone(), token: alice.token.clone(), key: lab.keygen("alice-desk") };
    let keys = "/api/reverse/user/keys";
    let r = lab.app.post(keys, Some(&alice.token), json!({"host_friendly_name": "alice-desk", "key": other.key.public})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service, &alice.key, &other.key])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let id = dev.tunnel_id;
    let laptop = [(Hop::Tunnel(&dev), "ubuntu")];
    let mut hub = lab.app.state.hub.subscribe_user(alice.id);
    let spare = lab.keygen("alice-new");

    // ① (怎麼沒的, 告訴本人的原因, 寫進通道紀錄與「為什麼結束」的那句)
    // ① (how the key goes, the reason told, the sentence in the tunnel's log and in "why did it end")
    let cases = [
        ("deleted", "key_removed", "the SSH key it signed in with was deleted"),
        ("replaced", "key_removed", "the SSH key it signed in with was deleted"),
        ("expired", "key_expired", "the SSH key it signed in with has expired"),
    ];
    for (how, reason, why) in cases {
        let key = key_id(&lab, &alice).await.unwrap_or_else(|| panic!("{how}: alice has her key"));
        let (events, ended) = (logged(&lab, "session_ended", &format!("Laptop SSH by alice from 127.0.0.1 ended by {ENDED_BY}: {why}")).await, ended_with(&lab, &alice, why).await);
        let (run, kept, _) = tokio::join!(lab.laptop_exec(&alice, &laptop, "sleep 20"), lab.laptop_exec(&other, &laptop, "sleep 6"), async {
            wait_presence(&lab, id, "two laptop ssh", |p| p.iter().filter(|e| e.kind.as_str() == "ssh" && e.username == "alice").count() == 2).await;
            match how {
                "deleted" => assert_eq!(lab.app.delete(&format!("{keys}/{key}"), Some(&alice.token)).await.status, StatusCode::NO_CONTENT),
                "replaced" => assert!(lab.app.patch(&format!("{keys}/{key}"), Some(&alice.token), json!({"key": spare.public})).await.status.is_success()),
                _ => {
                    // 時間到了：沒有人按任何東西，下一次重新檢查接住它（正式跑的時候是每 10 秒一輪的 `access_recheck::run`）。
                    // Its time came: nobody pressed anything, the next recheck catches it (in a running server, the 10 s pass of `access_recheck::run`).
                    sqlx::query("UPDATE authorized_keys_userauthorizedkeys SET expires_at = '2001-01-01 00:00:00.000000' WHERE id = ?").bind(key).execute(&lab.app.state.db.write).await.unwrap();
                    telepy_server::access_recheck::recheck(&lab.app.state, None, None, ENDED_BY).await;
                }
            }
        });
        // 20 秒的那個沒跑完就斷了（跑完的話 `ok`）。/ The 20 s one was cut before its end (run to the end, it is `ok`).
        assert!(!run.ok, "{how}: the laptop ssh must be cut: {run:?}");
        // 另一把金鑰登入的那個跑完它的 6 秒（被切掉的話會失敗）。/ The one another key signed in runs its 6 s to the end (cut, it would fail).
        assert!(kept.ok, "{how}: the ssh another key signed in carries on: {kept:?}");
        let note = session_ended(&mut hub, "ssh").await;
        assert_eq!((note["reason"].as_str(), note["by"].as_str()), (Some(reason), Some(ENDED_BY)), "{how}: {note}");
        wait_logged(&lab, "session_ended", &format!("Laptop SSH by alice from 127.0.0.1 ended by {ENDED_BY}: {why}"), events).await;
        assert_eq!(ended_with(&lab, &alice, why).await, ended.saturating_add(1), "{how}: one more laptop ssh ended for this reason, the other key's is not among them");
        wait_presence(&lab, id, "without ssh", |p| !has_kind(p, "ssh", "alice")).await;
        // 金鑰不在時連不上；回來了（重新加入、換回來、續期）就連得上。/ Without the key nothing connects; back (added again, put back, renewed), it does.
        let run = lab.laptop_exec(&alice, &laptop, "whoami").await;
        assert!(!run.ok, "{how}: no sign-in with a key that is gone: {run:?}");
        let r = match how {
            "deleted" => lab.app.post(keys, Some(&alice.token), json!({"host_friendly_name": "alice-laptop", "key": alice.key.public})).await,
            "replaced" => lab.app.patch(&format!("{keys}/{key}"), Some(&alice.token), json!({"key": alice.key.public})).await,
            _ => lab.app.patch(&format!("{keys}/{key}"), Some(&alice.token), json!({"expires_at": "2099-12-31"})).await,
        };
        assert!(r.status.is_success(), "{how}: {}", r.text);
        let run = lab.laptop_exec(&alice, &laptop, "whoami").await;
        assert!(run.ok && run.stdout.contains("ubuntu"), "{how}: with the key back: {run:?}");
    }

    // ② 登入時金鑰還在，之後上面沒有任何 session。金鑰的時間到了（還沒輪到重新檢查）：這條連線已經什麼都做不了。
    // ② Signed in while the key was there, no session on it afterwards. The key's time comes (the recheck has not run
    // yet): the connection can already do nothing.
    let cfg = lab.laptop_config(&alice, &laptop);
    let ctl = lab.dir.path().join("gw.ctl");
    let mut text = std::fs::read_to_string(&cfg).unwrap();
    text.push_str(&format!("\nHost telepy-ssh-server\n    ControlMaster auto\n    ControlPath {}\n    ControlPersist 60\n", ctl.display()));
    std::fs::write(&cfg, text).unwrap();
    let ssh = |args: &[&str]| {
        let mut c = tokio::process::Command::new("ssh");
        c.arg("-F").arg(&cfg).args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
        async move { tokio::time::timeout(Duration::from_secs(30), c.output()).await.expect("ssh answers within 30 s").unwrap() }
    };
    let kept = || async { ssh(&["-O", "check", "telepy-ssh-server"]).await.status.success() };
    let gone = || async {
        for _ in 0..50 {
            if !kept().await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    };
    // alice 的另一條通道，裝置不在線上：她的個人金鑰可以替它登記轉發（裝置就是這樣用個人金鑰連上來的）。
    // Another tunnel of alice's whose device is not connected: her personal key may register its forward (this is how a
    // device signs in with a personal key).
    let issue = lab.app.get("/api/reverse/issue/token", Some(&alice.token)).await.json["token"].as_str().unwrap().to_string();
    let r = lab.app.post(&format!("/api/reverse/create/key/{issue}"), Some(&alice.token), json!({"host_friendly_name": "spare", "key": lab.keygen("spare-device").public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let spare_port = u16::try_from(r.json["reverse_port"].as_i64().unwrap()).unwrap();
    let gateway = lab.app.state.gateway.clone();
    let expire = "UPDATE authorized_keys_userauthorizedkeys SET expires_at = '2001-01-01 00:00:00.000000' WHERE id = ?";
    let why = "the SSH key it signed in with has expired";

    let first = ssh(&["hop0", "whoami"]).await;
    assert!(first.status.success() && String::from_utf8_lossy(&first.stdout).contains("ubuntu"), "{first:?}");
    assert!(kept().await, "the gateway connection is kept");
    let greeting = ssh(&["telepy-ssh-server"]).await;
    assert!(String::from_utf8_lossy(&greeting.stdout).contains("box"), "the greeting lists her device while the key is there: {greeting:?}");
    let _ = ssh(&["-O", "forward", "-R", &format!("{spare_port}:localhost:22"), "telepy-ssh-server"]).await;
    assert!(gateway.has_forward(spare_port), "a forward registered while the key was there");
    wait_presence(&lab, id, "without ssh", |p| !has_kind(p, "ssh", "alice")).await;
    let key = key_id(&lab, &alice).await.expect("alice has her key");
    sqlx::query(expire).bind(key).execute(&lab.app.state.db.write).await.unwrap();
    let again = ssh(&["hop0", "whoami"]).await;
    assert!(kept().await && !again.status.success(), "the same connection opens no channel to a device: {again:?}");
    wait_event(&lab, &alice.token, id, "refused_direct", why).await;
    let _ = ssh(&["-O", "forward", "-R", &format!("{}:localhost:22", dev.reverse_port), "telepy-ssh-server"]).await;
    wait_event(&lab, &alice.token, id, "refused_forward", why).await;
    let greeting = ssh(&["telepy-ssh-server"]).await;
    assert!(kept().await && !String::from_utf8_lossy(&greeting.stdout).contains("box"), "no greeting, so no list of her devices: {greeting:?}");
    // 輪到重新檢查：整條連線被關掉，它登記的轉發放掉（裝置才接得回來），紀錄說為什麼。
    // The recheck's turn: the whole connection is closed, the forward it registered is let go (so the device can take
    // the port back), and the log says why.
    // 對方不讀也不關（筆電睡著了、斷網了）：先把留著的那個 ssh 停住再檢查。Telepy 這一邊不等它：檢查照樣跑完，轉發放掉，
    // 連線離開名單；之後幾輪也不會卡在它身上。
    // The other end neither reads nor closes (a laptop asleep, or off the network): the kept ssh is stopped before the
    // recheck. Telepy's side does not wait for it: the recheck returns, the forward is let go, the connection leaves the
    // list; later passes do not get stuck on it either.
    let check = ssh(&["-O", "check", "telepy-ssh-server"]).await;
    let said = String::from_utf8_lossy(&check.stderr).to_string() + &String::from_utf8_lossy(&check.stdout);
    let master = said.split("pid=").nth(1).and_then(|p| p.split(')').next()).and_then(|p| p.trim().parse::<u32>().ok()).unwrap_or_else(|| panic!("the kept ssh's pid: {said:?}"));
    let mut stopped = Stopped { pid: master, resumed: false };
    let live = gateway.live();
    assert!(stopped.signal("-STOP"), "the kept ssh is stopped");
    let closed = logged(&lab, "session_ended", &format!("closed: {why}")).await;
    for pass in 0..14 {
        tokio::time::timeout(Duration::from_secs(20), telepy_server::access_recheck::recheck(&lab.app.state, None, None, ENDED_BY)).await.unwrap_or_else(|_| panic!("pass {pass} got stuck on a connection whose other end is silent"));
        assert!(!gateway.has_forward(spare_port), "pass {pass}: the forward is let go by the server itself, whatever the other end does");
        assert_eq!(gateway.person_conns(), 0, "pass {pass}: and the connection is off the list at once");
        assert_eq!(logged(&lab, "session_ended", &format!("closed: {why}")).await, closed.saturating_add(1), "pass {pass}: the log says why, once");
    }
    // 對方還停著，那條連線在 Telepy 這一邊已經真的結束了（不只是離開名單）。/ The other end is still stopped, and on
    // Telepy's side the connection has really ended (not just left the list).
    for _ in 0..200 {
        if gateway.live() < live {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gateway.live() < live, "the connection of a silent other end is ended from this side");
    // 金鑰後來續期了：被關掉的那條連線不會活回來。/ The key is renewed later: the connection that was closed does not come back.
    assert!(lab.app.patch(&format!("{keys}/{key}"), Some(&alice.token), json!({"expires_at": "2099-12-31"})).await.status.is_success());
    assert!(stopped.signal("-CONT"), "the kept ssh runs again");
    stopped.resumed = true;
    assert!(gone().await, "the kept connection is closed, key renewed or not");
    assert!(!gateway.has_forward(spare_port) && gateway.person_conns() == 0, "and it registered nothing on its way out");
    let _ = ssh(&["-O", "exit", "telepy-ssh-server"]).await;

    // ③ 帳號被停用：留著沒在用的連線也被關掉（以前要等它自己斷）。
    // ③ The account is disabled: a connection kept with nothing on it is closed too (it used to stay until it dropped by itself).
    let first = ssh(&["hop0", "whoami"]).await;
    assert!(first.status.success() && kept().await, "a new kept connection with the key back: {first:?}");
    wait_presence(&lab, id, "without ssh", |p| !has_kind(p, "ssh", "alice")).await;
    let r = lab.app.post(&format!("/api/user/users/{}", alice.id), Some(&lab.admin_token), json!({"is_active": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(gone().await, "a disabled account's kept connection is closed");
    assert!(logged(&lab, "session_ended", "closed: its account may no longer use personal SSH keys").await > 0);
    let _ = ssh(&["-O", "exit", "telepy-ssh-server"]).await;
}

// ---------------------------------------------------------------- disabling an account

const REDIRECT: &str = "http://localhost:33418/callback";
const VERIFIER: &str = "verifier-verifier-verifier-verifier-verifier-0123";

/// OAuth app（MCP）的 access token。/ An OAuth app's (MCP) access token.
async fn oauth_token(app: &TestApp, web: &str, scope: &str) -> String {
    let r = app.post("/api/oauth/register", None, json!({"client_name": "Test Agent", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none"})).await;
    let client_id = r.json["client_id"].as_str().unwrap().to_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let r = app
        .post(
            "/api/oauth/authorize",
            Some(web),
            json!({"response_type": "code", "client_id": client_id, "redirect_uri": REDIRECT, "code_challenge": challenge, "code_challenge_method": "S256", "scope": scope, "approve": true}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let to = url::Url::parse(r.json["redirect_to"].as_str().unwrap()).unwrap();
    let code = to.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned();
    let form = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([("grant_type", "authorization_code"), ("code", code.as_str()), ("client_id", client_id.as_str()), ("code_verifier", VERIFIER), ("redirect_uri", REDIRECT)])
        .finish();
    let req = Request::post("/api/oauth/token").header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(form)).unwrap();
    let r = app.send(req).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["access_token"].as_str().unwrap().to_string()
}

async fn mcp(app: &TestApp, token: &str, body: Value) -> common::Resp {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "telepy.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    app.send(req).await
}

fn tools_list() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
}

/// 通知 socket，認證完成（ping → pong）才回。/ A notifications socket, returned once authenticated.
async fn notifications(lab: &Lab, token: &str) -> Ws {
    let base = lab.ws_base().await;
    let (mut ws, _) = connect_async(format!("{base}/ws/notifications/")).await.unwrap();
    ws.send(Message::Text(json!({"type": "auth", "token": token}).to_string().into())).await.unwrap();
    ws.send(Message::Text(json!({"type": "ping"}).to_string().into())).await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("no pong").unwrap().unwrap() {
            Message::Text(t) if t.contains("pong") => return ws,
            Message::Close(f) => panic!("notifications refused: {f:?}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn disabling_an_account_signs_it_out_and_ends_everything_it_holds() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service, &bob.key])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    let id = dev.tunnel_id;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;

    // bob 的網頁登入（真的 session）、開著的通知 socket、個人 API token、一個 MCP app（開著一個 agent SSH session）。
    // bob's web sign-in (a real session), an open notifications socket, an API token, an MCP app with an agent session.
    let issued = telepy_server::auth::sessions::issue(&app.state, bob.id, &Default::default(), "password", None).await.unwrap();
    let (web, refresh) = (issued["access_token"].as_str().unwrap().to_string(), issued["refresh_token"].as_str().unwrap().to_string());
    let mut notes = notifications(&lab, &web).await;
    let expires = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "ci", "scopes": ["tunnels:read"], "expires_at": expires})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let pat = r.json["secret"].as_str().unwrap().to_string();
    assert_eq!(app.get("/api/auth/user/profile", Some(&pat)).await.status, StatusCode::OK);
    let agent = oauth_token(app, &web, "tunnels:read ssh:exec").await;
    let r = mcp(app, &agent, json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "ssh_session_open", "arguments": {"tunnel_id": id, "username": "ubuntu"}}})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!r.json["result"]["isError"].as_bool().unwrap_or(false), "{}", r.text);
    assert_eq!(app.state.ai.list().iter().filter(|s| s.user_id == bob.id).count(), 1);

    // 一個網頁終端機與一個檔案管理（不綁網頁登入的 token，所以是存取檢查結束它們，不是登出）。
    // A web terminal and a file manager (tokens without a sign-in session, so the access check ends them, not the sign-out).
    let mut term = lab.terminal(&bob, &dev, "ubuntu").await.expect("terminal");
    term.expect("login:ubuntu@box").await;
    let mut fm = file_manager(&lab, &bob, &dev, "ubuntu").await;

    // 停用前的預估。/ The preview before disabling.
    let preview = app.get(&format!("/api/user/users/{}/disable-preview", bob.id), Some(&lab.admin_token)).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text);
    let expect = json!({"web_sessions": 1, "live_sessions": 2, "agent_sessions": 1, "api_tokens": 1, "machine_tokens": 0, "connected_apps": 1, "device_keys": {"devices": 0, "accounts": 0, "offline_devices": 0}});
    assert_eq!(preview.json, expect);
    assert_eq!(app.get(&format!("/api/user/users/{}/disable-preview", bob.id), Some(&alice.token)).await.status, StatusCode::FORBIDDEN, "admins only");

    // 停用：回應說做了什麼。/ Disable: the response reports what was done.
    let r = app.post(&format!("/api/user/users/{}", bob.id), Some(&lab.admin_token), json!({"is_active": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["is_active"], false);
    assert_eq!(r.json["disabled"], expect);

    // 網頁：通知 socket 4010（原因 disabled）、access token 立刻 401、refresh 被拒（也說 disabled）。
    // Web: the socket closes 4010 (disabled), the access token is refused at once, so is the refresh token.
    assert_eq!(closed(&mut notes).await, (4010, "disabled".to_string()));
    let r = app.get("/api/auth/user/profile", Some(&web)).await;
    assert_eq!((r.status, r.json["signed_out"].as_str()), (StatusCode::UNAUTHORIZED, Some("disabled")), "{}", r.text);
    let r = app.post("/api/auth/token/refresh", None, json!({"refresh": refresh})).await;
    assert_eq!((r.status, r.json["signed_out"].as_str()), (StatusCode::UNAUTHORIZED, Some("disabled")), "{}", r.text);
    // 進行中的 session：終端機與檔案 4009，agent session 關掉。/ Live sessions: 4009 for both, the agent session closed.
    assert_eq!(term.wait_closed_reason().await, Some((4009, ENDED_BY.to_string())));
    assert_eq!(closed(&mut fm).await, (4009, ENDED_BY.to_string()));
    wait_presence(&lab, id, "empty", |p| p.iter().all(|e| e.user_id != bob.id)).await;
    assert!(app.state.ai.list().iter().all(|s| s.user_id != bob.id));
    wait_event(&lab, &alice.token, id, "terminal_close", "the account was disabled").await;
    wait_event(&lab, &alice.token, id, "files_close", "the account was disabled").await;
    // token 與 app：拒絕，但還在清單上。/ Token and app: refused, but still listed.
    assert_eq!(app.get("/api/auth/user/profile", Some(&pat)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(mcp(app, &agent, tools_list()).await.status, StatusCode::UNAUTHORIZED);
    // 筆電經 gateway 的 ssh：停用的帳號的金鑰被拒。/ Laptop SSH: a disabled account's key is refused.
    let run = lab.laptop_exec(&bob, &[(Hop::Tunnel(&dev), "ubuntu")], "whoami").await;
    assert!(!run.ok && !run.stdout.contains("ubuntu"), "a disabled account must not reach the device: {run:?}");

    // 重新啟用：token 與 app 回來，網頁登入不會（要重新登入）。/ Re-enable: tokens and apps are back, web sign-ins are not.
    let r = app.post(&format!("/api/user/users/{}", bob.id), Some(&lab.admin_token), json!({"is_active": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json.get("disabled").is_none(), "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&pat)).await.status, StatusCode::OK);
    assert_eq!(mcp(app, &agent, tools_list()).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.status, StatusCode::UNAUTHORIZED, "the sign-in stays revoked");
    assert_eq!(app.post("/api/auth/token/refresh", None, json!({"refresh": refresh})).await.status, StatusCode::UNAUTHORIZED);
    let run = lab.laptop_exec(&bob, &[(Hop::Tunnel(&dev), "ubuntu")], "whoami").await;
    assert!(run.ok && run.stdout.contains("ubuntu"), "laptop SSH works again: {run:?}");
}
