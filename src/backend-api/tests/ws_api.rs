//! WebSocket 協定測試：以真正的 TCP 監聽 + tungstenite client 打 /ws/*。
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn serve(app: &common::TestApp) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = app.router.clone();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("ws://{addr}")
}

async fn connect(base: &str, path: &str) -> Ws {
    let (ws, _) = connect_async(format!("{base}{path}")).await.unwrap();
    ws
}

async fn send_json(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

async fn next(ws: &mut Ws) -> Message {
    tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout waiting for frame").expect("stream ended").unwrap()
}

fn close_code(m: &Message) -> Option<u16> {
    match m {
        Message::Close(Some(f)) => Some(u16::from(f.code)),
        _ => None,
    }
}

async fn next_json(ws: &mut Ws) -> Value {
    match next(ws).await {
        Message::Text(t) => serde_json::from_str(&t).unwrap(),
        other => panic!("expected text frame, got {other:?}"),
    }
}

#[tokio::test]
async fn notifications_auth_ping_and_fanout() {
    let app = common::spawn().await;
    let token = app.login("admin", "pw").await;
    let uid = app.get("/api/auth/user/profile", Some(&token)).await.json["id"].as_i64().unwrap();
    let base = serve(&app).await;

    // bad token → 4001
    let mut ws = connect(&base, "/ws/notifications/").await;
    send_json(&mut ws, json!({"type": "auth", "token": "nope"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4001));

    // not an auth frame → 4000
    let mut ws = connect(&base, "/ws/notifications/").await;
    send_json(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4000));

    // good token: `ready` once nothing can be missed any more, then the fan-out and ping/pong
    let mut ws = notifications(&base, &token).await;
    app.state.hub.notify_user(uid, &json!({"action": "UPDATED-TUNNELS", "tunnel_id": 7}));
    assert_eq!(next_json(&mut ws).await, json!({"message": {"action": "UPDATED-TUNNELS", "tunnel_id": 7}}));
    send_json(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(next_json(&mut ws).await, json!({"type": "pong"}));

    // 來不及送的丟掉了：留著的都送完之後說一次，頁面才知道要重讀（重讀的比它們都新）。
    // More than the socket can hold: told once, after what was kept, so the page reads again (and reads newer than all of it).
    for n in 0..400 {
        app.state.hub.notify_user(uid, &json!({"action": "UPDATED-TUNNELS", "tunnel_id": n}));
    }
    let mut kept = Vec::new();
    let then = loop {
        let notice = next_json(&mut ws).await["message"].take();
        match notice["tunnel_id"].as_i64() {
            Some(n) => kept.push(n),
            None => break notice,
        }
    };
    assert_eq!(then, json!({"action": "NOTICES-MISSED"}));
    assert_eq!(kept, (400 - kept.len() as i64..400).collect::<Vec<_>>(), "the newest ones are kept, in order");
    assert!((1..400).contains(&kept.len()), "{} kept", kept.len());
    nothing_more(&mut ws).await;
    ws.close(None).await.unwrap();
}

/// 通知 socket，伺服器說 `ready` 才回：從這一刻起的通知都收得到。/ A notifications socket, returned at `ready`: every notice from here on arrives.
async fn notifications(base: &str, token: &str) -> Ws {
    let mut ws = connect(base, "/ws/notifications/").await;
    send_json(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(next_json(&mut ws).await, json!({"type": "ready"}));
    ws
}

/// 沒有別的通知在等：ping 的回答就是下一則。/ No notice is waiting: the ping's answer comes next.
async fn nothing_more(ws: &mut Ws) {
    send_json(ws, json!({"type": "ping"})).await;
    assert_eq!(next_json(ws).await, json!({"type": "pong"}));
}

#[tokio::test]
async fn tunnel_connection_status_and_monitor_cycle() {
    let app = common::spawn().await;
    let token = app.login("admin", "pw").await;
    let r = app.get("/api/reverse/issue/token", Some(&token)).await;
    let t = r.json["token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/reverse/create/key/{t}"), Some(&token), json!({"host_friendly_name": "box", "key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq4u5n7tS1kO6o4m3yQ0tYQd6v7Jc5Zq8Hh3n5Vt7Wk x"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let tunnel_id = r.json["id"].as_i64().unwrap();
    let port = r.json["reverse_port"].as_i64().unwrap();
    let base = serve(&app).await;

    // no access to a foreign tunnel id → 4004
    let mut ws = connect(&base, "/ws/tunnel_connection/999/").await;
    send_json(&mut ws, json!({"type": "auth", "token": token, "tunnel_id": "999"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4004));

    // initial status: offline, no rtt
    let mut tc = connect(&base, &format!("/ws/tunnel_connection/{tunnel_id}/")).await;
    send_json(&mut tc, json!({"type": "auth", "token": token, "tunnel_id": tunnel_id.to_string()})).await;
    let initial = next_json(&mut tc).await;
    assert_eq!(initial["type"], "connection_status");
    assert_eq!(initial["tunnel_id"], tunnel_id);
    assert_eq!(initial["is_connected"], false);
    assert_eq!(initial["rtt_ms"], Value::Null);
    assert_eq!(initial["host_friendly_name"], "box");

    let mut notif = notifications(&base, &token).await;

    // feed a sample where the port is listening + a latency, run two monitor cycles (debounce)
    app.state.status.set_listen_ports([port as u16].into_iter().collect());
    app.state.status.set_latency([(port as u16, 87.3)].into_iter().collect());
    let mut runner = telepy_server::monitor::runner::Runner::default();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    // cycle 1: latency broadcast only (status held by the debouncer)
    let m = next_json(&mut notif).await;
    assert_eq!(m["message"]["action"], "UPDATE-TUNNEL-LATENCY");
    assert_eq!(m["message"]["latency"][port.to_string()], 87.3);
    let m = next_json(&mut tc).await;
    assert_eq!(m["type"], "latency_update");
    assert_eq!(m["rtt_ms"], 87.3);
    // 第一輪：raw=true 與承認值 false 不同 → 保持 false（與 Django 相同，cache 會寫入 {port: False}）。
    assert_eq!(app.state.status.committed_ports().get(&port), Some(&false), "first differing sample must be held");

    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    // cycle 2: status commits → STATUS-DATA snapshot + UPDATE-TUNNEL-STATUS + connection_status
    let m = next_json(&mut notif).await;
    assert_eq!(m["message"]["action"], "UPDATE-TUNNEL-STATUS-DATA");
    assert_eq!(m["message"]["data"], json!([port]));
    let m = next_json(&mut notif).await;
    assert_eq!(m["message"]["action"], "UPDATE-TUNNEL-STATUS");
    assert_eq!(m["message"]["port"], port);
    assert_eq!(m["message"]["status"], "connected");
    assert_eq!(m["message"]["details"], format!("Tunnel on port [{port}] has been connected"));
    let m = next_json(&mut tc).await;
    assert_eq!(m["type"], "connection_status");
    assert_eq!(m["is_connected"], true);
    assert_eq!(app.state.status.committed_ports().get(&port), Some(&true));

    // dashboard now reports the committed state via the raw sample
    let r = app.get("/api/reverse/server/dashboard", Some(&token)).await;
    assert_eq!(r.json["ports"][port.to_string()], true);
    assert_eq!(r.json["latency"][port.to_string()], 87.3);
}

/// 短暫斷一下（還沒久到算斷線）不通知，但剛好在那時讀的頁面記的是「離線」：狀態回到原樣時送一份完整的清單，那一頁才改得回來。
/// A drop too short to count is not announced, but a page that read right then holds "offline": once things are as they
/// were, the whole list goes out, so that page is right again.
#[tokio::test]
async fn a_page_read_during_a_short_drop_is_put_right() {
    let app = common::spawn().await;
    let token = app.login("admin", "pw").await;
    let r = app.get("/api/reverse/issue/token", Some(&token)).await;
    let t = r.json["token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/reverse/create/key/{t}"), Some(&token), json!({"host_friendly_name": "box", "key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq4u5n7tS1kO6o4m3yQ0tYQd6v7Jc5Zq8Hh3n5Vt7Wk x"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let port = r.json["reverse_port"].as_i64().unwrap();
    let base = serve(&app).await;
    let mut runner = telepy_server::monitor::runner::Runner::default();
    let up = || app.state.status.set_listen_ports([port as u16].into_iter().collect());
    let down = || app.state.status.set_listen_ports(Default::default());
    let list = |ports: Value| json!({"message": {"action": "UPDATE-TUNNEL-STATUS-DATA", "data": ports, "details": "Reverse server status have been updated"}});

    // 沒有連上過：連上一下又斷，誰都沒聽說——看到「在線」的那一頁要改回來。/ Never online: up for a moment, announced to nobody.
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    let mut notif = notifications(&base, &token).await;
    up();
    down();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    assert_eq!(next_json(&mut notif).await, list(json!([])), "nothing is online");
    nothing_more(&mut notif).await;

    // 連上了（兩輪）。/ Online for good (two rounds).
    up();
    for _ in 0..2 {
        telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    }
    assert_eq!(next_json(&mut notif).await, list(json!([port])));
    assert_eq!(next_json(&mut notif).await["message"]["action"], "UPDATE-TUNNEL-STATUS");
    nothing_more(&mut notif).await;

    // 兩輪之間斷一下：沒有一輪看到。/ A drop between two rounds: no round saw it.
    down();
    up();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    assert_eq!(next_json(&mut notif).await, list(json!([port])));
    nothing_more(&mut notif).await;

    // 有一輪看到了、還沒算數就回來：等回來才說。/ One round saw it but it came back before it counted: said once it is back.
    down();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    nothing_more(&mut notif).await;
    up();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    assert_eq!(next_json(&mut notif).await, list(json!([port])));
    nothing_more(&mut notif).await;

    // 真的斷了：照舊的通知，之後什麼都不欠。/ A real drop: the usual notice, and nothing owed afterwards.
    down();
    for _ in 0..3 {
        telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    }
    let m = next_json(&mut notif).await;
    assert_eq!((m["message"]["action"].as_str(), m["message"]["status"].as_str()), (Some("UPDATE-TUNNEL-STATUS"), Some("disconnected")));
    nothing_more(&mut notif).await;
}

/// 終端機在開 SSH 之前就由 Telepy 拒絕的關閉碼（PTY、resize、pong 等真正連到裝置的部分在 tests/terminal_e2e.rs）。
/// Close codes decided before any SSH happens; the PTY path itself is covered on the SSH lab (terminal_e2e).
#[tokio::test]
async fn terminal_close_codes() {
    let app = common::spawn().await;
    let token = app.login("admin", "pw").await;
    let r = app.get("/api/reverse/issue/token", Some(&token)).await;
    let t = r.json["token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/reverse/create/key/{t}"), Some(&token), json!({"host_friendly_name": "box", "key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq4u5n7tS1kO6o4m3yQ0tYQd6v7Jc5Zq8Hh3n5Vt7Wk x"})).await;
    let tunnel_id = r.json["id"].as_i64().unwrap();
    let base = serve(&app).await;

    // no usernames yet → 4006
    let mut ws = connect(&base, "/ws/terminal/").await;
    send_json(&mut ws, json!({"type": "auth", "token": token, "server_id": tunnel_id.to_string(), "username": "ubuntu"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4006));

    app.post("/api/reverse/server/usernames", Some(&token), json!({"reverse_server": tunnel_id, "username": "ubuntu"})).await;

    // wrong username → 4003
    let mut ws = connect(&base, "/ws/terminal/").await;
    send_json(&mut ws, json!({"type": "auth", "token": token, "server_id": tunnel_id.to_string(), "username": "nobody"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4003));

    // unknown tunnel → 4004; nothing listening for the device → 4005
    let mut ws = connect(&base, "/ws/terminal/").await;
    send_json(&mut ws, json!({"type": "auth", "token": token, "server_id": "999", "username": "ubuntu"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4004));
    let mut ws = connect(&base, "/ws/terminal/").await;
    send_json(&mut ws, json!({"type": "auth", "token": token, "server_id": tunnel_id.to_string(), "username": "ubuntu"})).await;
    assert_eq!(close_code(&next(&mut ws).await), Some(4005));
}
