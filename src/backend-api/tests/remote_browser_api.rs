//! Remote browser 端到端：SSH lab 上真的裝置（行程內 SOCKS 經池子連線）+ 假的 kasm session-manager（axum）+
//! 假的 KasmVNC websocket（echo），走 REST start/ping/stop 與 /ws/remote-browser 中繼。
use crate::common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message as AxMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::connect_async;

/// `.0` = 呼叫紀錄；`.1` = 每次建立 session 時收到的 `clipboard`。/ `.0` = the calls; `.1` = the `clipboard` of each create.
#[derive(Clone, Default)]
struct KasmLog(Arc<Mutex<Vec<String>>>, Arc<Mutex<Vec<String>>>);

async fn mock_kasm(log: KasmLog, ws_port: u16) -> String {
    async fn create(State((log, port)): State<(KasmLog, u16)>, headers: HeaderMap, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        if headers.get("x-internal-token").and_then(|v| v.to_str().ok()) != Some("internal-secret") {
            return (StatusCode::FORBIDDEN, Json(json!({"error": "forbidden"})));
        }
        log.0.lock().unwrap().push(format!("create proxy={} homepage={}", body["proxy"].as_str().unwrap_or(""), body["homepage"].as_str().unwrap_or("-")));
        log.1.lock().unwrap().push(body["clipboard"].as_str().unwrap_or("(none)").to_string());
        (StatusCode::CREATED, Json(json!({"session_id": "kasm-1", "ws_port": port})))
    }
    // agent / 網頁的 CDP 動作：記下來，照動作回答。/ CDP actions: logged and answered per action.
    async fn cdp(State((log, _)): State<(KasmLog, u16)>, Path(id): Path<String>, Json(body): Json<Value>) -> Json<Value> {
        log.0.lock().unwrap().push(format!("cdp {id} {} {}", body["action"].as_str().unwrap_or(""), body["url"].as_str().unwrap_or("")));
        Json(json!({"url": body["url"], "title": "Admin", "id": "T1"}))
    }
    async fn delete(State((log, _)): State<(KasmLog, u16)>, Path(id): Path<String>) -> Json<Value> {
        log.0.lock().unwrap().push(format!("delete {id}"));
        Json(json!({"status": "stopped"}))
    }
    let app = Router::new().route("/sessions", post(create)).route("/sessions/{id}", axum::routing::delete(delete)).route("/sessions/{id}/cdp", post(cdp)).with_state((log, ws_port));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// 假 KasmVNC：連上就先送 greeting（server 先說話），之後 echo。
async fn mock_vnc_ws() -> u16 {
    async fn upgrade(ws: WebSocketUpgrade, headers: HeaderMap) -> Response {
        assert!(headers.get("sec-websocket-origin").is_some(), "Sec-WebSocket-Origin must be sent");
        assert!(headers.get("authorization").map(|v| v.to_str().unwrap().starts_with("Basic ")).unwrap_or(false));
        ws.protocols(["binary"]).on_upgrade(|mut socket: WebSocket| async move {
            let _ = socket.send(AxMsg::Binary(bytes::Bytes::from_static(b"RFB 003.008\n"))).await;
            while let Some(Ok(m)) = socket.recv().await {
                match m {
                    AxMsg::Binary(b) => {
                        if socket.send(AxMsg::Binary(b)).await.is_err() {
                            break;
                        }
                    }
                    AxMsg::Close(_) => break,
                    _ => {}
                }
            }
        })
    }
    let app = Router::new().route("/websockify", get(upgrade));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

async fn setup(app: &mut common::TestApp, kasm_base: &str) -> (String, i64) {
    let mut config = app.state.config.clone();
    config.kasm_api = kasm_base.to_string();
    config.kasm_host = "127.0.0.1".to_string();
    config.hostname = "127.0.0.1".to_string();
    config.remote_browser_gc = false;
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    let token = app.login("admin", "pw").await;
    let r = app.get("/api/reverse/issue/token", Some(&token)).await;
    let t = r.json["token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/reverse/create/key/{t}"), Some(&token), json!({"host_friendly_name": "box", "key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq4u5n7tS1kO6o4m3yQ0tYQd6v7Jc5Zq8Hh3n5Vt7Wk x"})).await;
    let tunnel_id = r.json["id"].as_i64().unwrap();
    app.post("/api/reverse/server/usernames", Some(&token), json!({"reverse_server": tunnel_id, "username": "ubuntu"})).await;
    (token, tunnel_id)
}

/// 開始的進度：(step, state) 依收到的順序，只看 progress id 對得上的。/ Start progress for the "tab-1" id, in order.
fn progress(rx: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        let v: Value = serde_json::from_str(&msg).unwrap();
        let m = &v["message"];
        if m["action"] == "REMOTE-BROWSER-PROGRESS" && m["progress_id"] == "tab-1" {
            out.push((m["step"].as_str().unwrap().to_string(), m["state"].as_str().unwrap().to_string()));
        }
    }
    out
}

/// 遠端瀏覽器的剪貼簿跟遠端桌面同一套：網站設定是上限、個人設定是選擇，取窄的那個；結果送給 session manager
/// （伺服器端擋）也回給前端。以前不管怎麼設都是雙向。
/// The remote browser's clipboard follows the remote desktop's rule: the site setting is the ceiling, the person's
/// setting the choice, the narrower wins; the result goes to the session manager (enforced server-side) and back to
/// the web client. It used to be both ways whatever was set.
#[tokio::test]
async fn the_clipboard_follows_the_site_limit_and_the_persons_choice() {
    let Some(mut lab) = common::lab::Lab::start().await else { return };
    let log = KasmLog::default();
    let vnc_port = mock_vnc_ws().await;
    let kasm = mock_kasm(log.clone(), vnc_port).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm;
        c.kasm_host = "127.0.0.1".to_string();
        c.hostname = "127.0.0.1".to_string();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let (app, token, id) = (&lab.app, alice.token.clone(), dev.tunnel_id);
    let start = || async {
        let r = app.post(&format!("/api/reverse/server/{id}/remote-browser/start"), Some(&token), json!({})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let sid = r.json["session_id"].as_str().unwrap().to_string();
        let stopped = app.post(&format!("/api/reverse/server/remote-browser/{sid}/stop"), Some(&token), json!({})).await;
        assert!(stopped.status.is_success(), "{}", stopped.text);
        (r.json["clipboard"].as_str().unwrap_or("(none)").to_string(), log.1.lock().unwrap().last().cloned().unwrap_or_default())
    };
    let limit = |v: &'static str| async move {
        sqlx::query("UPDATE site_settings_sitesettings SET desktop_clipboard = ? WHERE id = 1").bind(v).execute(&app.state.db.write).await.unwrap();
    };
    let choose = |v: &'static str| {
        let token = token.clone();
        async move {
            let r = app.post("/api/user/settings", Some(&token), json!({"desktop_clipboard": v})).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        }
    };

    assert_eq!(start().await, ("both".into(), "both".into()), "nothing set: both ways, as before");
    limit("to_remote").await;
    assert_eq!(start().await, ("to_remote".into(), "to_remote".into()), "the site limit caps it");
    choose("off").await;
    assert_eq!(start().await, ("off".into(), "off".into()), "the person's narrower choice wins");
    limit("both").await;
    assert_eq!(start().await, ("off".into(), "off".into()));
    choose("both").await;
    limit("off").await;
    assert_eq!(start().await, ("off".into(), "off".into()), "the limit wins over a wider choice");
}

#[tokio::test]
async fn start_relay_and_stop() {
    let Some(mut lab) = common::lab::Lab::start().await else { return };
    let log = KasmLog::default();
    let vnc_port = mock_vnc_ws().await;
    let kasm = mock_kasm(log.clone(), vnc_port).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm;
        c.kasm_host = "127.0.0.1".to_string();
        c.hostname = "127.0.0.1".to_string();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let (app, token, tunnel_id) = (&lab.app, alice.token.clone(), dev.tunnel_id);

    // no access for a foreign tunnel → 404
    let r = app.post("/api/reverse/server/999/remote-browser/start", Some(&token), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.json["error"], "Tunnel not found");
    let r = app.post(&format!("/api/reverse/server/{tunnel_id}/remote-browser/start"), Some(&token), json!({"username": "nobody"})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.json["error"], "Username not authorized");

    // start (default username resolution); with a progress id each step is pushed to the caller only
    let mut rx = app.state.hub.subscribe_user(alice.id);
    let r = app.post(&format!("/api/reverse/server/{tunnel_id}/remote-browser/start"), Some(&token), json!({"progress_id": "tab-1"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let steps = progress(&mut rx);
    assert_eq!(steps, vec![("proxy".into(), "active".into()), ("proxy".into(), "done".into()), ("browser".into(), "active".into()), ("browser".into(), "done".into())]);
    let sid = r.json["session_id"].as_str().unwrap().to_string();
    assert_eq!(r.json["ws_path"], format!("/ws/remote-browser/{sid}/"));
    assert_eq!(r.json["max_resolution"], 3840, "the default limit: nobody on a 4K screen gets a smaller browser by upgrading");
    assert!(log.0.lock().unwrap()[0].starts_with("create proxy=socks5://127.0.0.1:"), "{:?}", log.0.lock().unwrap());

    // ping ok
    let r = app.post(&format!("/api/reverse/server/remote-browser/{sid}/ping"), Some(&token), json!({})).await;
    assert_eq!(r.json, json!({"status": "ok"}));
    // persisted for restart cleanup
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_remote_browser_session").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(rows, 1);

    // relay: auth → ready → begin → greeting → echo
    let base = lab.ws_base().await;
    let (mut ws, _) = connect_async(format!("{base}/ws/remote-browser/{sid}/")).await.unwrap();
    ws.send(Message::Text(json!({"type": "auth", "token": token}).to_string().into())).await.unwrap();
    let ready = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(ready, Message::Text(json!({"type": "ready"}).to_string().into()));
    ws.send(Message::Text(json!({"type": "begin"}).to_string().into())).await.unwrap();
    let greeting = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(greeting, Message::Binary(bytes::Bytes::from_static(b"RFB 003.008\n")));
    ws.send(Message::Binary(bytes::Bytes::from_static(b"client-bytes"))).await.unwrap();
    let echo = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(echo, Message::Binary(bytes::Bytes::from_static(b"client-bytes")));
    // 要求改桌面大小（RFB SetDesktopSize）：上限以內原樣送到顯示伺服器，超過的等比縮回來。假的顯示伺服器把收到的送回來。
    // A resize request (RFB SetDesktopSize): within the limit it reaches the display server untouched, above it it
    // arrives scaled down keeping its shape. The fake display server echoes what it received.
    let resize = |w: u16, h: u16| {
        let mut f = vec![251u8, 0];
        f.extend(w.to_be_bytes());
        f.extend(h.to_be_bytes());
        f.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
        f.extend(w.to_be_bytes());
        f.extend(h.to_be_bytes());
        f.extend([0, 0, 0, 0]);
        bytes::Bytes::from(f)
    };
    for (asked, arrives) in [((1920, 1080), (1920, 1080)), ((3840, 2160), (3840, 2160)), ((5120, 2880), (3840, 2160))] {
        ws.send(Message::Binary(resize(asked.0, asked.1))).await.unwrap();
        let echo = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(echo, Message::Binary(resize(arrives.0, arrives.1)), "asked {asked:?}");
    }

    // 別人拿到 session id 也沒用：就算他看得到這條通道、也能用同一個裝置帳號（ADMIN 分享），接不上畫面（4404）、不能保活、
    // 不能開分頁、也停不掉；回的跟不存在的 session 一樣。原本的人不受影響。
    // Someone else holding the session id gets nowhere, even an ADMIN sharee who sees the tunnel and may use the same
    // account: no attach (4404), no keep-alive, no new tab, no stop; the answers are those of a missing session.
    let mallory = lab.user("mallory").await;
    lab.share(&alice, &dev, &mallory, "admin", &[]).await;
    for action in ["ping", "stop", "open"] {
        let r = app.post(&format!("/api/reverse/server/remote-browser/{sid}/{action}"), Some(&mallory.token), json!({"url": "http://127.0.0.1:8080/"})).await;
        assert_eq!((r.status, r.json["error"].as_str()), (StatusCode::NOT_FOUND, Some("Session not found")), "{action}: {}", r.text);
    }
    let (mut theirs, _) = connect_async(format!("{base}/ws/remote-browser/{sid}/")).await.unwrap();
    theirs.send(Message::Text(json!({"type": "auth", "token": mallory.token}).to_string().into())).await.unwrap();
    match tokio::time::timeout(Duration::from_secs(5), theirs.next()).await.unwrap().unwrap().unwrap() {
        Message::Close(Some(f)) => assert_eq!(u16::from(f.code), 4404),
        other => panic!("unexpected {other:?}"),
    }
    assert!(!log.0.lock().unwrap().iter().any(|l| l.starts_with("delete")), "the session was not stopped: {:?}", log.0.lock().unwrap());
    let r = app.post(&format!("/api/reverse/server/remote-browser/{sid}/ping"), Some(&token), json!({})).await;
    assert_eq!(r.json, json!({"status": "ok"}), "the person who started it is unaffected");

    // unknown session → 4404
    let (mut bad, _) = connect_async(format!("{base}/ws/remote-browser/nope/")).await.unwrap();
    bad.send(Message::Text(json!({"type": "auth", "token": token}).to_string().into())).await.unwrap();
    match tokio::time::timeout(Duration::from_secs(5), bad.next()).await.unwrap().unwrap().unwrap() {
        Message::Close(Some(f)) => assert_eq!(u16::from(f.code), 4404),
        other => panic!("unexpected {other:?}"),
    }

    // closing the client socket tears the session down (kasm DELETE, record removed)
    ws.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(log.0.lock().unwrap().iter().any(|l| l == "delete kasm-1"), "{:?}", log.0.lock().unwrap());
    let r = app.post(&format!("/api/reverse/server/remote-browser/{sid}/stop"), Some(&token), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.json["error"], "Session not found");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telepy_remote_browser_session").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn offline_device_reports_device_offline() {
    // 沒有裝置連上（沒有 gateway、也沒有 sshd）。/ No device behind the tunnel.
    let mut app = common::spawn().await;
    let log = KasmLog::default();
    let kasm = mock_kasm(log.clone(), 1).await;
    let (token, tunnel_id) = setup(&mut app, &kasm).await;
    // 找不到瀏覽器容器也一樣：先說裝置離線。/ Even with no browser container to be found: the device being offline comes first.
    let mut config = app.state.config.clone();
    config.kasm_host = "kasm.invalid".into();
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    let me: i64 = sqlx::query_scalar("SELECT id FROM auth_user WHERE username = 'admin'").fetch_one(&app.state.db.read).await.unwrap();
    let mut rx = app.state.hub.subscribe_user(me);
    let r = app.post(&format!("/api/reverse/server/{tunnel_id}/remote-browser/start"), Some(&token), json!({"username": "ubuntu", "progress_id": "tab-1"})).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    assert_eq!(r.json["code"], "device_offline");
    // 沒有試就說離線，也沒有走到開瀏覽器。/ Said to be offline without a try; the browser step never started.
    assert_eq!(progress(&mut rx), vec![("proxy".into(), "failed".into())]);
    assert_eq!(r.json["error"], "The device is offline.");
    assert!(log.0.lock().unwrap().is_empty(), "kasm must not be called when the proxy never came up");
    let r = app.post(&format!("/api/reverse/server/remote-browser/whatever/ping"), Some(&token), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

/// 失去權限（允許帳號被拿掉）：開著的遠端瀏覽器以 4009 結束（原因 = 存取變了），session 收掉，`browser_close` 說為什麼。
/// Losing access (the account removed): an open remote browser ends with 4009, the session is torn down, and
/// `browser_close` says why.
#[tokio::test]
async fn remote_browser_ends_when_access_is_lost() {
    let Some(mut lab) = common::lab::Lab::start().await else { return };
    let log = KasmLog::default();
    let vnc_port = mock_vnc_ws().await;
    let kasm = mock_kasm(log.clone(), vnc_port).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm;
        c.kasm_host = "127.0.0.1".to_string();
        c.hostname = "127.0.0.1".to_string();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    let (app, id) = (&lab.app, dev.tunnel_id);

    let r = app.post(&format!("/api/reverse/server/{id}/remote-browser/start"), Some(&bob.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sid = r.json["session_id"].as_str().unwrap().to_string();
    let base = lab.ws_base().await;
    let (mut ws, _) = connect_async(format!("{base}/ws/remote-browser/{sid}/")).await.unwrap();
    ws.send(Message::Text(json!({"type": "auth", "token": bob.token}).to_string().into())).await.unwrap();
    let ready = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(ready, Message::Text(json!({"type": "ready"}).to_string().into()));
    for _ in 0..50 {
        if app.state.presence.for_tunnel(id).iter().any(|e| e.kind.as_str() == "browser") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let r = app.patch(&format!("/tunnels/share/{id}/{}/allowed-usernames", bob.id), Some(&alice.token), json!({"allowed_target_username_ids": []})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let closed = loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("the browser socket stayed open") {
            Some(Ok(Message::Close(Some(f)))) => break (u16::from(f.code), f.reason.to_string()),
            Some(Ok(_)) => continue,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(closed, (4009, telepy_server::access_recheck::ENDED_BY.to_string()));
    let mut msg = None;
    for _ in 0..50 {
        let ev = app.get(&format!("/api/log/ssh/events?tunnel_id={id}"), Some(&alice.token)).await;
        msg = ev.json.as_array().unwrap().iter().find(|e| e["event"] == "browser_close").and_then(|e| e["message"].as_str().map(str::to_string));
        if msg.is_some() && log.0.lock().unwrap().iter().any(|l| l == "delete kasm-1") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let msg = msg.expect("browser_close");
    assert!(msg.contains("the login account is no longer allowed"), "{msg}");
    assert_eq!(common::log::about(app, &["browser_open", "browser_close"]).await, ["browser_close bob", "browser_open bob"]);
    assert!(log.0.lock().unwrap().iter().any(|l| l == "delete kasm-1"), "the kasm session is stopped: {:?}", log.0.lock().unwrap());
}

/// 區網主機的網頁：開始時帶網址 → Chromium 先開空白頁、再經 CDP 導向（網址不進 shell）；稽核只記主機:port；
/// 同一個瀏覽器開新分頁；壞網址 400；看不到那條隧道的人碰不到這個 session。
/// A LAN host's web page: the start URL goes over CDP after a blank start (never into a shell), the audit keeps only
/// host:port, new tabs open in the same browser, bad URLs are 400, and nobody else can reach the session.
#[tokio::test]
async fn a_start_url_and_new_tabs_go_over_devtools() {
    let Some(mut lab) = common::lab::Lab::start().await else { return };
    let log = KasmLog::default();
    let vnc_port = mock_vnc_ws().await;
    let kasm = mock_kasm(log.clone(), vnc_port).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm;
        c.kasm_host = "127.0.0.1".to_string();
        c.hostname = "127.0.0.1".to_string();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let mallory = lab.user("mallory").await;
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let (app, token, id) = (&lab.app, alice.token.clone(), dev.tunnel_id);
    let start = format!("/api/reverse/server/{id}/remote-browser/start");

    for bad in ["javascript:alert(1)", "file:///etc/passwd", "http://"] {
        let r = app.post(&start, Some(&token), json!({ "url": bad })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.text);
        assert_eq!(r.json["code"], "bad_url");
    }
    assert!(log.0.lock().unwrap().is_empty(), "nothing started for a bad URL");

    let r = app.post(&start, Some(&token), json!({ "url": "http://192.168.1.10:8080/admin?token=secret" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sid = r.json["session_id"].as_str().unwrap().to_string();
    assert!(log.0.lock().unwrap()[0].ends_with(" homepage=about:blank"), "{:?}", log.0.lock().unwrap());
    let mut navigated = false;
    for _ in 0..50 {
        if log.0.lock().unwrap().iter().any(|l| l == "cdp kasm-1 navigate http://192.168.1.10:8080/admin?token=secret") {
            navigated = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(navigated, "{:?}", log.0.lock().unwrap());

    // the audit line names only host:port
    let base = lab.ws_base().await;
    let (mut ws, _) = connect_async(format!("{base}/ws/remote-browser/{sid}/")).await.unwrap();
    ws.send(Message::Text(json!({"type": "auth", "token": token}).to_string().into())).await.unwrap();
    let ready = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(ready, Message::Text(json!({"type": "ready"}).to_string().into()));
    let mut msg = String::new();
    for _ in 0..50 {
        if let Some(m) = sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'browser_open'").fetch_optional(&app.state.db.read).await.unwrap() {
            msg = m;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(msg.contains("opened at 192.168.1.10:8080"), "{msg}");
    assert!(!msg.contains("secret") && !msg.contains("/admin"), "{msg}");

    // another page = a new tab in the same browser
    let open = format!("/api/reverse/server/remote-browser/{sid}/open");
    let r = app.post(&open, Some(&token), json!({ "url": "https://192.168.1.11:8006/" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["id"], "T1");
    assert!(log.0.lock().unwrap().iter().any(|l| l == "cdp kasm-1 new_tab https://192.168.1.11:8006/"), "{:?}", log.0.lock().unwrap());
    let r = app.post(&open, Some(&token), json!({ "url": "chrome://settings" })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json["code"], "bad_url");
    // someone who can't see the tunnel gets nothing, even with the session id
    let r = app.post(&open, Some(&mallory.token), json!({ "url": "http://192.168.1.12/" })).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = app.post("/api/reverse/server/remote-browser/nope/open", Some(&token), json!({ "url": "http://192.168.1.12/" })).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    ws.close(None).await.unwrap();
}
