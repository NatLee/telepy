//! 裝置代理（`/ws/proxy/`、`/api/proxy/*`）在 SSH lab 上的端到端測試：真的閘道、真的裝置 sshd，經裝置連到這台機器上
//! 的一個 TCP 服務。/ The device proxy end to end on the SSH lab: the real gateway, a real device sshd, and a TCP service
//! on this machine reached through the device.

use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use common::lab::{free_port, Lab};
use common::TestApp;

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

fn in_days(n: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::days(n)).to_rfc3339()
}

async fn token(app: &TestApp, web: &str, body: Value) -> (String, i64) {
    let r = app.post("/api/auth/tokens", Some(web), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    (r.json["secret"].as_str().unwrap().to_string(), r.json["token"]["id"].as_i64().unwrap())
}

/// 把收到的位元組轉成大寫回去的 TCP 服務（裝置的 sshd 會連到它）。/ A TCP service answering in upper case (the device's sshd connects to it).
async fn shout_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 || s.write_all(&buf[..n].to_ascii_uppercase()).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

/// 撥 `/ws/proxy/`：成功回 WebSocket，被拒回（狀態、`{error, code}`）。/ Dial `/ws/proxy/`: the socket, or (status, body) when refused.
async fn dial(base: &str, bearer: Option<&str>, query: &str) -> Result<Ws, (StatusCode, Value)> {
    let mut req = format!("{base}/ws/proxy/?{query}").into_client_request().unwrap();
    if let Some(t) = bearer {
        req.headers_mut().insert("authorization", format!("Bearer {t}").parse().unwrap());
    }
    match connect_async(req).await {
        Ok((ws, _)) => Ok(ws),
        Err(WsError::Http(resp)) => {
            let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
            let body = resp.body().as_ref().and_then(|b| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
            Err((status, body))
        }
        Err(e) => panic!("websocket: {e}"),
    }
}

async fn refused(base: &str, bearer: Option<&str>, query: &str) -> (StatusCode, String) {
    match dial(base, bearer, query).await {
        Ok(_) => panic!("{query} should have been refused"),
        Err((status, body)) => (status, body["code"].as_str().unwrap_or("").to_string()),
    }
}

/// 送一段、等回來的那一段。/ Send some bytes and wait for the answer.
async fn say(ws: &mut Ws, text: &str) -> String {
    ws.send(Message::Binary(text.as_bytes().to_vec().into())).await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("an answer in 10 s") {
            Some(Ok(Message::Binary(b))) => return String::from_utf8_lossy(&b).into_owned(),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}

/// 這條 WebSocket 在幾秒內被關掉了嗎。/ Whether the socket gets closed within a few seconds.
async fn ends(ws: &mut Ws) -> bool {
    let wait = async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(8), wait).await.is_ok()
}

async fn events(app: &TestApp, tunnel: i64, kind: &str) -> Vec<String> {
    sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE tunnel_id = ? AND event = ? ORDER BY id").bind(tunnel).bind(kind).fetch_all(&app.state.db.read).await.unwrap()
}

#[tokio::test]
async fn a_token_proxies_through_a_device_only_while_everything_allows_it() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let base = lab.ws_base().await;
    let alice = lab.user("alice").await;
    let mallory = lab.user("mallory").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let other = lab.machine("spare", &[("ubuntu", &[&lab.service])], true).await;
    let spare = lab.device(&alice, "spare", &other).await;
    lab.username(&alice, &spare, "ubuntu").await;
    let id = dev.tunnel_id;
    let shout = shout_server().await;
    let closed = free_port();

    let (tok, tok_id) = token(app, &alice.token, json!({"name": "ci", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let (no_scope, _) = token(app, &alice.token, json!({"name": "reader", "scopes": ["tunnels:read"], "expires_at": in_days(3)})).await;
    let (elsewhere, _) = token(app, &alice.token, json!({"name": "spare only", "scopes": ["proxy:use"], "tunnel_ids": [spare.tunnel_id], "expires_at": in_days(3)})).await;
    let (stranger, _) = token(app, &mallory.token, json!({"name": "m", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let q = |port: u16| format!("tunnel=box&host=127.0.0.1&port={port}");

    // 1) 預設開著；管理員關掉後 token 連不了、列不了，網頁看得到「沒開」。/ On by default; once an administrator turns it off a token can neither connect nor list, and the web sees "off".
    assert_eq!(app.get("/api/proxy/tunnels", Some(&alice.token)).await.json["enabled"], true, "on by default");
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_enabled": false})).await;
    assert_eq!(r.json["values"]["proxy_enabled"], false, "{}", r.text);
    assert_eq!(refused(&base, Some(&tok), &q(shout)).await, (StatusCode::FORBIDDEN, "proxy_disabled".into()));
    assert_eq!(app.get("/api/proxy/tunnels", Some(&tok)).await.json["code"], "proxy_disabled");
    let r = app.get("/api/proxy/tunnels", Some(&alice.token)).await;
    assert_eq!((r.status, r.json["enabled"].as_bool()), (StatusCode::OK, Some(false)), "{}", r.text);
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_enabled": true})).await;
    assert_eq!(r.json["values"]["proxy_enabled"], true, "{}", r.text);

    // 2) 每一道門。/ Every gate.
    assert_eq!(refused(&base, None, &q(shout)).await, (StatusCode::UNAUTHORIZED, "token_required".into()));
    assert_eq!(refused(&base, Some("tpt_nonsense"), &q(shout)).await, (StatusCode::UNAUTHORIZED, "token_invalid".into()));
    assert_eq!(refused(&base, Some(&alice.token), &q(shout)).await.0, StatusCode::UNAUTHORIZED, "a web sign-in token is not a proxy credential");
    assert_eq!(refused(&base, Some(&no_scope), &q(shout)).await, (StatusCode::FORBIDDEN, "token_scope".into()));
    assert_eq!(refused(&base, Some(&stranger), &q(shout)).await, (StatusCode::NOT_FOUND, "tunnel_not_found".into()));
    assert_eq!(refused(&base, Some(&elsewhere), &q(shout)).await, (StatusCode::NOT_FOUND, "tunnel_not_found".into()), "outside the token's tunnels");
    assert_eq!(refused(&base, Some(&tok), &format!("tunnel=nope&host=127.0.0.1&port={shout}")).await, (StatusCode::NOT_FOUND, "tunnel_not_found".into()));
    assert_eq!(refused(&base, Some(&tok), "tunnel=box&host=127.0.0.1").await, (StatusCode::BAD_REQUEST, "bad_request".into()));
    assert_eq!(refused(&base, Some(&tok), &format!("tunnel=box&host=-oProxyCommand%3Dx&port={shout}")).await, (StatusCode::BAD_REQUEST, "bad_target".into()));
    assert_eq!(refused(&base, Some(&tok), &format!("{}&account=root", q(shout))).await, (StatusCode::BAD_REQUEST, "username".into()));
    assert_eq!(refused(&base, Some(&tok), &q(closed)).await, (StatusCode::BAD_GATEWAY, "connect_failed".into()), "the device could not connect");

    // 3) 通了：位元組經裝置的 sshd 到服務再回來；用名稱或 id 都行。/ Through: bytes go via the device's sshd and back; by name or id.
    let mut ws = dial(&base, Some(&tok), &q(shout)).await.expect("the proxy connection");
    assert_eq!(say(&mut ws, "hello through the device").await, "HELLO THROUGH THE DEVICE");
    let mut by_id = dial(&base, Some(&tok), &format!("tunnel={id}&host=localhost&port={shout}&account=ubuntu")).await.expect("by id");
    assert_eq!(say(&mut by_id, "again").await, "AGAIN");
    assert!(boxm.logged_in("ubuntu", &lab.service), "Telepy logged in to the device as the chosen account");

    // 4) 兩條連線是同一個 session；清單與通道列表。/ Both connections are one session; the lists.
    let r = app.get("/api/proxy/sessions", Some(&tok)).await;
    let list = r.json.as_array().unwrap();
    assert_eq!(list.len(), 1, "{}", r.text);
    let s = &list[0];
    assert_eq!((s["connections"].as_u64(), s["connections_total"].as_u64(), s["username"].as_str(), s["kind"].as_str(), s["client_name"].as_str()), (Some(2), Some(2), Some("ubuntu"), Some("token"), Some("API token \"ci\"")), "{s}");
    assert_eq!(s["targets"], json!([format!("127.0.0.1:{shout}"), format!("localhost:{shout}")]));
    let sid = s["id"].as_str().unwrap().to_string();
    assert_eq!(app.get("/api/proxy/sessions", Some(&alice.token)).await.json.as_array().unwrap().len(), 1, "the owner sees it on the web");
    assert_eq!(app.get("/api/proxy/sessions", Some(&mallory.token)).await.json, json!([]));
    assert_eq!(app.get("/api/proxy/sessions", Some(&elsewhere)).await.json, json!([]), "another credential of the same person doesn't");
    assert_eq!(app.get("/api/proxy/sessions?scope=all", Some(&alice.token)).await.json["code"], "admin_only");
    let r = app.get("/api/proxy/tunnels", Some(&tok)).await;
    let names: Vec<&str> = r.json["tunnels"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["box", "spare"], "{}", r.text);
    assert_eq!((r.json["tunnels"][0]["accounts"].clone(), r.json["tunnels"][0]["default_account"].as_str(), r.json["tunnels"][0]["blocked"].clone()), (json!(["ubuntu"]), Some("ubuntu"), Value::Null));
    assert!(r.json["endpoints"]["websocket"].as_str().unwrap().ends_with("/ws/proxy/"), "{}", r.text);
    let only: Vec<i64> = app.get("/api/proxy/tunnels", Some(&elsewhere)).await.json["tunnels"].as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect();
    assert_eq!(only, [spare.tunnel_id], "an app or token lists only the tunnels it was given");
    assert_eq!(events(app, id, "proxy_open").await.len(), 1);

    // 5) 上限：同時最多 2 條。/ The limit: two at once.
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_max_connections": 2})).await;
    assert_eq!(r.json["values"]["proxy_max_connections"], 2, "{}", r.text);
    assert_eq!(refused(&base, Some(&tok), &q(shout)).await, (StatusCode::TOO_MANY_REQUESTS, "proxy_busy".into()));
    drop(by_id);
    let mut third = None;
    for _ in 0..40 {
        if let Ok(ws) = dial(&base, Some(&tok), &q(shout)).await {
            third = Some(ws);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut third = third.expect("a slot frees up once a connection closes");
    assert_eq!(say(&mut third, "third").await, "THIRD");
    // 同時經幾條通道：設成 1 時，同一把 token 經第二條通道被拒；開著的那條照常。/ Tunnels at once: at 1 the same token is refused on a second tunnel; the open one carries on.
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_max_sessions": 1})).await;
    assert_eq!(r.json["values"]["proxy_max_sessions"], 1, "{}", r.text);
    assert_eq!(app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_max_sessions": 0})).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get("/api/proxy/tunnels", Some(&tok)).await.json["max_sessions"], 1);
    assert_eq!(refused(&base, Some(&tok), &format!("tunnel=spare&host=127.0.0.1&port={shout}")).await, (StatusCode::TOO_MANY_REQUESTS, "proxy_busy".into()));
    assert_eq!(say(&mut third, "still").await, "STILL");
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_max_sessions": 8})).await;
    assert_eq!(r.json["values"]["proxy_max_sessions"], 8, "{}", r.text);

    // 6) 別人不能結束它；擁有者從網頁結束 → 連線全部被切，事件寫下去了哪裡。/ A stranger can't end it; the owner can → every connection is cut and the event says where it went.
    assert_eq!(app.delete(&format!("/api/proxy/sessions/{sid}"), Some(&mallory.token)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.delete(&format!("/api/proxy/sessions/{sid}"), Some(&alice.token)).await.status, StatusCode::OK);
    assert!(ends(&mut ws).await && ends(&mut third).await, "ending the session cuts its connections");
    assert_eq!(app.get("/api/proxy/sessions", Some(&tok)).await.json, json!([]));
    let closes = events(app, id, "proxy_close").await;
    assert_eq!(closes.len(), 1, "{closes:?}");
    assert!(closes[0].contains("ended by its owner") && closes[0].contains("3 connection(s)") && closes[0].contains(&format!("127.0.0.1:{shout}")), "{}", closes[0]);

    // 7) 撤銷 token：下一輪檢查就切斷，之後也連不上。/ Revoking the token: the next check cuts it, and nothing connects afterwards.
    let mut ws = dial(&base, Some(&tok), &q(shout)).await.expect("a new session");
    assert_eq!(say(&mut ws, "before").await, "BEFORE");
    assert!(app.delete(&format!("/api/auth/tokens/{tok_id}"), Some(&alice.token)).await.status.is_success());
    assert_eq!(telepy_server::proxy::reap_once(&app.state).await, 1);
    assert!(ends(&mut ws).await);
    assert_eq!(refused(&base, Some(&tok), &q(shout)).await.0, StatusCode::UNAUTHORIZED);
    assert!(events(app, id, "proxy_close").await.last().unwrap().contains("revoked"));

    // 8) `telepy login` 的登入也可以，那兩行說得出是哪一個；管理員關掉總開關 → 開著的全部切斷。
    // A `telepy login` sign-in may as well, and the two lines say which one; turning the switch off cuts what is open.
    let cli = crate::cli_admin::oauth_sign_in_with(app, &alice.token, "telepy CLI (mbp)", "http://127.0.0.1:33418/callback", &["proxy:use"]).await;
    let mut ws = dial(&base, Some(&cli), &format!("tunnel=spare&host=127.0.0.1&port={shout}")).await.expect("the spare tunnel");
    assert_eq!(say(&mut ws, "spare").await, "SPARE");
    let who = "alice via telepy CLI (mbp, sign-in 1): proxy through the device as ubuntu";
    assert_eq!(events(app, spare.tunnel_id, "proxy_open").await, [format!("{who} opened")]);
    assert_eq!(common::log::about(app, &["proxy_open", "proxy_close"]).await, ["proxy_close alice", "proxy_open alice"]);
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_enabled": false})).await;
    assert_eq!(r.json["values"]["proxy_enabled"], false, "{}", r.text);
    assert_eq!(telepy_server::proxy::reap_once(&app.state).await, 1);
    assert!(ends(&mut ws).await);
    let close = events(app, spare.tunnel_id, "proxy_close").await.remove(0);
    assert!(close.starts_with(&format!("{who} closed (the device proxy was turned off) — 1 connection(s), ")), "{close}");
}

/// 一個回「收到的請求第一行」的 HTTP 服務。/ An HTTP service answering with the request line it received.
async fn echo_line_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body = format!("got [{}] proxy-header={}", text.lines().next().unwrap_or_default(), text.to_ascii_lowercase().contains("proxy-authorization"));
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}

/// 對代理入口送一段、讀到對方關閉。/ Send to the proxy endpoint and read until it closes.
async fn through(proxy: u16, request: String) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(15), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

/// 標準的 HTTP 代理入口：通道寫在帳號、token 寫在密碼；之後跟 `/ws/proxy/` 是同一套檢查與同一個 session。
/// The standard HTTP proxy endpoint: the tunnel as the user, the token as the password; from there the same checks and
/// the same session as `/ws/proxy/`.
#[tokio::test]
async fn a_standard_proxy_client_gets_through_with_the_tunnel_as_user_and_a_token_as_password() {
    use base64::Engine;
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let web = echo_line_server().await;
    let closed = free_port();
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_enabled": true})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let (tok, _) = token(app, &alice.token, json!({"name": "curl", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let (no_scope, _) = token(app, &alice.token, json!({"name": "reader", "scopes": ["tunnels:read"], "expires_at": in_days(3)})).await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = listener.local_addr().unwrap().port();
    tokio::spawn(telepy_server::proxy::listener::accept_loop(app.state.clone(), listener, None));
    let basic = |user: &str, pass: &str| format!("Proxy-Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}")));
    let get = |auth: String, port: u16| format!("GET http://127.0.0.1:{port}/status?x=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Proxy-Connection: keep-alive\r\n\r\n");

    // 連上來不說話的連線有上限：同一個來源第 33 條直接被關掉；說話的那些一走，又有位子。
    // Connections that connect and say nothing are limited: the 33rd from one source is closed at once; once those go, there is room again.
    let mut idle = Vec::new();
    for _ in 0..telepy_server::proxy::listener::WAITING_PER_SOURCE {
        idle.push(tokio::net::TcpStream::connect(("127.0.0.1", proxy)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut extra = tokio::net::TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    let _ = extra.write_all(get(String::new(), web).as_bytes()).await;
    let mut answer = Vec::new();
    let got = tokio::time::timeout(Duration::from_secs(5), extra.read_to_end(&mut answer)).await;
    assert!(matches!(got, Ok(Ok(0)) | Ok(Err(_))), "the 33rd silent connection got an answer: {:?}", String::from_utf8_lossy(&answer));
    drop(idle);
    tokio::time::sleep(Duration::from_millis(300)).await;

    // 沒帶帳密 / token 不對 = 407，請客戶端帶帳密。/ No credentials or a wrong token = 407 asking for them.
    let r = through(proxy, get(String::new(), web)).await;
    assert!(r.starts_with("HTTP/1.1 407 ") && r.contains("Proxy-Authenticate: Basic realm=") && r.contains("token_required"), "{r}");
    let r = through(proxy, get(basic("box", "tpt_nonsense"), web)).await;
    assert!(r.starts_with("HTTP/1.1 407 ") && r.contains("token_invalid"), "{r}");
    // 其他的拒絕跟 /ws/proxy/ 一樣。/ Other refusals are the same as /ws/proxy/.
    assert!(through(proxy, get(basic("box", &no_scope), web)).await.starts_with("HTTP/1.1 403 "));
    let r = through(proxy, get(basic("nope", &tok), web)).await;
    assert!(r.starts_with("HTTP/1.1 404 ") && r.contains("tunnel_not_found"), "{r}");
    let r = through(proxy, get(basic("box", &tok), closed)).await;
    assert!(r.starts_with("HTTP/1.1 502 ") && r.contains("connect_failed"), "{r}");
    assert!(through(proxy, "GET /not-a-proxy-request HTTP/1.1\r\n\r\n".to_string()).await.starts_with("HTTP/1.1 400 "));

    // 一般 HTTP：改成 origin-form，我們的 Proxy-Authorization 不會流到目標。/ Plain HTTP: origin-form, and our Proxy-Authorization never reaches the target.
    let r = through(proxy, get(basic("box", &tok), web)).await;
    assert!(r.starts_with("HTTP/1.1 200 OK") && r.ends_with("got [GET /status?x=1 HTTP/1.1] proxy-header=false"), "{r}");
    // 通道@裝置帳號、用 id、Bearer + Telepy-Tunnel 都行。/ tunnel@account, an id, and Bearer + Telepy-Tunnel all work.
    assert!(through(proxy, get(basic("box@ubuntu", &tok), web)).await.starts_with("HTTP/1.1 200 OK"));
    assert!(through(proxy, get(basic(&dev.tunnel_id.to_string(), &tok), web)).await.starts_with("HTTP/1.1 200 OK"));
    assert!(through(proxy, get(format!("Proxy-Authorization: Bearer {tok}\r\nTelepy-Tunnel: box\r\n"), web)).await.starts_with("HTTP/1.1 200 OK"));
    let r = through(proxy, get(basic("box@root", &tok), web)).await;
    assert!(r.starts_with("HTTP/1.1 400 ") && r.contains("username"), "{r}");

    // CONNECT：先回 200，之後原樣轉接。/ CONNECT: a 200 first, then bytes as they are.
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    s.write_all(format!("CONNECT 127.0.0.1:{web} HTTP/1.1\r\nHost: 127.0.0.1:{web}\r\n{}\r\n", basic("box", &tok)).as_bytes()).await.unwrap();
    let mut head = [0u8; 39];
    tokio::time::timeout(Duration::from_secs(15), s.read_exact(&mut head)).await.expect("the CONNECT answer").unwrap();
    assert_eq!(&head[..], b"HTTP/1.1 200 Connection established\r\n\r\n");
    s.write_all(b"GET /through-connect HTTP/1.1\r\nconnection: close\r\n\r\n").await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(15), s.read_to_end(&mut out)).await;
    assert!(String::from_utf8_lossy(&out).ends_with("got [GET /through-connect HTTP/1.1] proxy-header=false"), "{}", String::from_utf8_lossy(&out));

    // 同一把 token、同一條通道：跟 WebSocket 那條路是同一個 session。/ Same token, same tunnel: one session with the WebSocket way.
    let base = lab.ws_base().await;
    let mut ws = dial(&base, Some(&tok), &format!("tunnel=box&host=127.0.0.1&port={}", shout_server().await)).await.expect("the websocket way");
    assert_eq!(say(&mut ws, "both ways").await, "BOTH WAYS");
    let list = app.get("/api/proxy/sessions", Some(&tok)).await.json;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert!(list[0]["connections_total"].as_u64().unwrap() >= 6, "{list}");
    assert!(boxm.logged_in("ubuntu", &lab.service));
}

/// 裝置的 sshd 不准轉發（`PermitOpen` / `AllowTcpForwarding`）時，說是裝置不准，不是籠統的「連不上」。
/// When the device's sshd refuses forwarding (`PermitOpen` / `AllowTcpForwarding`), the answer says the device does
/// not allow it rather than the generic "could not connect".
#[tokio::test]
async fn a_device_that_forbids_the_destination_says_so() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let base = lab.ws_base().await;
    let alice = lab.user("alice").await;
    let locked = lab.machine("locked", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "locked", &locked).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let shout = shout_server().await;
    let (tok, _) = token(app, &alice.token, json!({"name": "ci", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let q = format!("tunnel=locked&host=127.0.0.1&port={shout}");
    let (status, body) = match dial(&base, Some(&tok), &q).await {
        Ok(_) => panic!("the device does not forward"),
        Err(e) => e,
    };
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("device_refused_destination")), "{body}");
    assert!(body["error"].as_str().unwrap().contains(&format!("127.0.0.1:{shout}")), "{body}");
}

/// token 的目的地清單：只准清單上的（比對程式要求的名稱），其餘在碰到裝置之前就 403；建立時檢查欄位；關閉的那一行寫下擋了什麼。
/// A token's destination list: only listed destinations pass (matched on the name the program asks for), the rest are
/// refused with 403 before the device is touched; the field is checked on create; the close line says what was refused.
#[tokio::test]
async fn a_token_with_a_destination_list_reaches_only_those() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let base = lab.ws_base().await;
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let shout = shout_server().await;
    let other = shout_server().await;

    // 1) 欄位檢查。/ Field checks.
    let r = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "x", "scopes": ["ssh:exec"], "proxy_destinations": ["db:5432"], "expires_at": in_days(3)})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "a list needs proxy:use: {}", r.text);
    assert!(r.json["proxy_destinations"].is_array(), "{}", r.text);
    for list in [json!([]), json!(["db"]), json!(["fd00::5:22"]), json!([5432]), json!("db:5432")] {
        let r = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "x", "scopes": ["proxy:use"], "proxy_destinations": list, "expires_at": in_days(3)})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{list}: {}", r.text);
    }

    // 2) 個人 token：只准 127.0.0.1:<shout>。/ A personal token allowed 127.0.0.1:<shout> only.
    let r = app.post("/api/auth/tokens", Some(&alice.token), json!({"name": "db only", "scopes": ["proxy:use"], "proxy_destinations": [format!("127.0.0.1:{shout}"), format!("127.0.0.1:{shout}")], "expires_at": in_days(3)})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["token"]["proxy_destinations"], json!([format!("127.0.0.1:{shout}")]), "duplicates dropped");
    let tok = r.json["secret"].as_str().unwrap().to_string();
    let mut ws = dial(&base, Some(&tok), &format!("tunnel=box&host=127.0.0.1&port={shout}")).await.expect("listed");
    assert_eq!(say(&mut ws, "listed").await, "LISTED");
    let (status, body) = match dial(&base, Some(&tok), &format!("tunnel=box&host=127.0.0.1&port={other}")).await {
        Ok(_) => panic!("another port is not on the list"),
        Err(e) => e,
    };
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("destination_not_allowed")), "{body}");
    assert!(body["error"].as_str().unwrap().contains(&format!("127.0.0.1:{shout}")), "the refusal names what is allowed: {body}");
    assert_eq!(refused(&base, Some(&tok), &format!("tunnel=box&host=localhost&port={shout}")).await, (StatusCode::FORBIDDEN, "destination_not_allowed".into()), "the name asked for counts, not what it resolves to");
    assert_eq!(refused(&base, Some(&tok), "tunnel=box&host=www.google.com&port=443").await, (StatusCode::FORBIDDEN, "destination_not_allowed".into()));
    assert_eq!(app.get("/api/proxy/tunnels", Some(&tok)).await.json["destinations"], json!([format!("127.0.0.1:{shout}")]));
    assert_eq!(app.get("/api/auth/user/profile", Some(&tok)).await.json["credential"]["proxy_destinations"], json!([format!("127.0.0.1:{shout}")]));
    let s = &app.get("/api/proxy/sessions", Some(&tok)).await.json[0];
    assert_eq!((s["refused"].as_u64(), s["destinations"].clone()), (Some(3), json!([format!("127.0.0.1:{shout}")])), "{s}");
    let sid = s["id"].as_str().unwrap().to_string();
    assert_eq!(app.delete(&format!("/api/proxy/sessions/{sid}"), Some(&alice.token)).await.status, StatusCode::OK);
    let close = events(app, dev.tunnel_id, "proxy_close").await.pop().unwrap();
    assert!(close.contains("3 refused") && close.contains(&format!("127.0.0.1:{other}")) && close.contains("www.google.com:443"), "{close}");
    let created = sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'api_token' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert!(created.contains(&format!("proxy only to 127.0.0.1:{shout}")), "{created}");

    // 3) 通道 token，`host:*`：那台主機的任何埠。/ A tunnel token with `host:*`: any port on that host.
    let r = app.post(&format!("/api/reverse/server/{}/machine-tokens", dev.tunnel_id), Some(&alice.token), json!({"name": "lan", "scopes": ["proxy:use"], "account": "ubuntu", "proxy_destinations": ["LOCALHOST:*"], "expires_at": in_days(3)})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["token"]["proxy_destinations"], json!(["localhost:*"]));
    let machine = r.json["secret"].as_str().unwrap().to_string();
    for port in [shout, other] {
        let mut ws = dial(&base, Some(&machine), &format!("host=localhost&port={port}&tunnel=box")).await.expect("any port on localhost");
        assert_eq!(say(&mut ws, "any").await, "ANY");
    }
    assert_eq!(refused(&base, Some(&machine), &format!("tunnel=box&host=127.0.0.1&port={shout}")).await, (StatusCode::FORBIDDEN, "destination_not_allowed".into()));

    // 4) 沒給清單 = 不限（照舊）。/ No list = anywhere, as before.
    let (open_tok, _) = token(app, &alice.token, json!({"name": "open", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let mut ws = dial(&base, Some(&open_tok), &format!("tunnel=box&host=localhost&port={other}")).await.expect("no list");
    assert_eq!(say(&mut ws, "open").await, "OPEN");
    assert_eq!(app.get("/api/proxy/tunnels", Some(&open_tok)).await.json["destinations"], Value::Null);
}

/// 讀到結尾才回答的伺服器：`late:` 加上它收到的東西，然後關掉。/ A server that answers only once it read the end: `late:` plus what it got, then it closes.
async fn late_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut got = Vec::new();
                if s.read_to_end(&mut got).await.is_ok() {
                    let _ = s.write_all(&[b"late:", &got[..]].concat()).await;
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn a_half_close_through_the_proxy_gets_its_answer_and_a_client_that_went_silent_is_let_go() {
    let Some(lab) = Lab::start_with(|c| {
        c.ws_ping_interval = Duration::from_millis(400);
        c.ws_peer_timeout = Duration::from_millis(1500);
    })
    .await
    else {
        return;
    };
    let app = &lab.app;
    let base = lab.ws_base().await;
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let (tok, _) = token(app, &alice.token, json!({"name": "ci", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let (late, shout) = (late_server().await, shout_server().await);
    let open = |query: String| {
        let (base, tok) = (base.clone(), tok.clone());
        async move {
            let mut req = format!("{base}/ws/proxy/?{query}").into_client_request().unwrap();
            req.headers_mut().insert("authorization", format!("Bearer {tok}").parse().unwrap());
            connect_async(req).await.unwrap()
        }
    };

    // 1) 講好「只關一半」：送完、說「我講完了」（空的 frame），答案照樣回來，然後是伺服器的「講完了」。
    // Half-closes agreed: send, say "finished" (an empty frame), and the answer still comes, followed by the server's own "finished".
    let (mut ws, response) = open(format!("tunnel=box&host=127.0.0.1&port={late}&halfclose=1")).await;
    assert_eq!(response.headers().get("x-telepy-half-close").and_then(|v| v.to_str().ok()), Some("1"), "the server says it agreed");
    ws.send(Message::Binary(b"question".to_vec().into())).await.unwrap();
    ws.send(Message::Binary(Vec::new().into())).await.unwrap();
    let mut frames: Vec<Vec<u8>> = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("the answer to a half-close never came") {
            Some(Ok(Message::Binary(b))) => frames.push(b.to_vec()),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert_eq!(frames.concat(), b"late:question", "the answer arrived after the half-close");
    assert_eq!(frames.last().map(Vec::len), Some(0), "and the server's end came as the agreed empty frame: {frames:?}");

    // 2) 沒要求的客戶端：沒有那個標頭，行為跟以前一樣。/ A client that did not ask: no such header, and everything as before.
    let (mut ws, response) = open(format!("tunnel=box&host=127.0.0.1&port={shout}")).await;
    assert!(response.headers().get("x-telepy-half-close").is_none());
    assert_eq!(say(&mut ws, "hello").await, "HELLO");
    // 一直有在讀（收到 Ping 會自動回 Pong）的客戶端，安靜再久也不會被放掉。
    // A client that keeps reading (a Ping gets its Pong by itself) is never let go for being quiet.
    let quiet_until = std::time::Instant::now() + Duration::from_secs(4);
    while std::time::Instant::now() < quiet_until {
        match tokio::time::timeout(Duration::from_millis(100), ws.next()).await {
            Err(_) | Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            other => panic!("the quiet connection was ended: {other:?}"),
        }
    }
    assert_eq!(say(&mut ws, "still here").await, "STILL HERE");

    // 3) 不再讀也不再回的客戶端（筆電睡著了）：過了期限伺服器就把它放掉。
    // A client that reads and answers no more (a laptop that fell asleep): past the time limit the server lets it go.
    let (mut gone, _) = open(format!("tunnel=box&host=127.0.0.1&port={shout}")).await;
    assert_eq!(say(&mut gone, "hi").await, "HI");
    tokio::time::sleep(Duration::from_secs(4)).await;
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match gone.next().await {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                other => panic!("unexpected frame: {other:?}"),
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the server kept a connection whose client had gone silent");
}


/// 裝置重連了、reaper 還沒輪到：同一把 token 的下一條連線拿到新的 session，不會被還沒收掉的舊 session 卡成「太多」，舊的
/// 正式關掉、留下一筆關閉事件。/ The device reconnected before the reaper came round: the same token's next connection
/// gets a fresh session instead of being refused as one too many because of the old one, and the old one is closed
/// properly, with its close event.
#[tokio::test]
async fn a_device_that_reconnected_gets_a_fresh_proxy_session_and_the_old_one_is_closed() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let base = lab.ws_base().await;
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let shout = shout_server().await;
    let (tok, _) = token(app, &alice.token, json!({"name": "ci", "scopes": ["proxy:use"], "expires_at": in_days(3)})).await;
    let r = app.post("/api/site/settings", Some(&lab.admin_token), json!({"proxy_max_sessions": 1})).await;
    assert_eq!(r.json["values"]["proxy_max_sessions"], 1, "{}", r.text);
    let q = format!("tunnel=box&host=127.0.0.1&port={shout}");

    let mut first = dial(&base, Some(&tok), &q).await.expect("the proxy connection");
    assert_eq!(say(&mut first, "before").await, "BEFORE");
    lab.reconnect_device(&dev).await;
    let mut again = dial(&base, Some(&tok), &q).await.expect("a fresh session after the device reconnected, not proxy_busy");
    assert_eq!(say(&mut again, "after").await, "AFTER");
    let closes = events(app, dev.tunnel_id, "proxy_close").await;
    assert_eq!(closes.len(), 1, "the old session is closed once: {closes:?}");
    assert_eq!(events(app, dev.tunnel_id, "proxy_open").await.len(), 2);
    assert_eq!(app.get("/api/proxy/sessions", Some(&tok)).await.json.as_array().unwrap().len(), 1, "one session, the new one");
}
