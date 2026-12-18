//! 遠端瀏覽器的 SOCKS 代理端到端（common::lab）：經 REST 開 session，對代理埠做真正的 SOCKS5 CONNECT，
//! 穿過裝置連到它區網裡的機器（裝置 sshd 的 direct-tcpip）。這是把 `ssh -D` 子程序換成行程內 SOCKS 之前的驗收測試。
//! Remote-browser SOCKS end to end: a real SOCKS5 CONNECT through the proxy to a machine behind the device.
use crate::common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use common::lab::Lab;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, Default)]
struct KasmLog(Arc<Mutex<Vec<String>>>);

/// 假的 kasm session-manager：只記下 proxy URL。/ Fake kasm: records the proxy URL it was given.
async fn mock_kasm(log: KasmLog) -> String {
    async fn create(State(log): State<KasmLog>, headers: HeaderMap, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        if headers.get("x-internal-token").and_then(|v| v.to_str().ok()) != Some("internal-secret") {
            return (StatusCode::FORBIDDEN, Json(json!({"error": "forbidden"})));
        }
        log.0.lock().unwrap().push(body["proxy"].as_str().unwrap_or("").to_string());
        (StatusCode::CREATED, Json(json!({"session_id": "kasm-1", "ws_port": 1})))
    }
    async fn delete(Path(_id): Path<String>) -> Json<Value> {
        Json(json!({"status": "stopped"}))
    }
    let app = Router::new().route("/sessions", post(create)).route("/sessions/{id}", axum::routing::delete(delete)).with_state(log);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// 一個會先送 banner 再 echo 的 TCP 服務（當作區網裡的網站）。/ A banner-then-echo TCP service on the LAN.
async fn lan_service(banner: &'static str) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let _ = s.write_all(banner.as_bytes()).await;
                let mut buf = [0u8; 1024];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

/// SOCKS5 無認證 CONNECT 到 `host:port`，回已連通的 stream。/ A SOCKS5 no-auth CONNECT; returns the tunnelled stream.
async fn socks_connect(proxy_port: u16, host: &str, port: u16) -> anyhow::Result<TcpStream> {
    let mut s = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(("127.0.0.1", proxy_port))).await??;
    s.write_all(&[5, 1, 0]).await?;
    let mut rep = [0u8; 2];
    s.read_exact(&mut rep).await?;
    anyhow::ensure!(rep == [5, 0], "method selection {rep:?}");
    let mut req = vec![5, 1, 0, 3, host.len() as u8];
    req.extend_from_slice(host.as_bytes());
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    anyhow::ensure!(head[1] == 0, "CONNECT failed with reply {}", head[1]);
    let addr_len = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await?;
            l[0] as usize
        }
        other => anyhow::bail!("address type {other}"),
    };
    let mut rest = vec![0u8; addr_len + 2];
    s.read_exact(&mut rest).await?;
    Ok(s)
}

async fn start_session(lab: &Lab, user: &common::lab::LabUser, device: &common::lab::Device, os_user: &str) -> (StatusCode, Value) {
    let r = lab.app.post(&format!("/api/reverse/server/{}/remote-browser/start", device.tunnel_id), Some(&user.token), json!({"username": os_user})).await;
    (r.status, r.json)
}

#[tokio::test]
async fn socks_proxy_reaches_a_lan_service_through_the_device() {
    let Some(mut lab) = Lab::start().await else { return };
    let kasm = KasmLog::default();
    let kasm_base = mock_kasm(kasm.clone()).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm_base;
        c.kasm_host = "127.0.0.1".into();
        c.hostname = "127.0.0.1".into();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let web = lan_service("HTTP/1.0 200 lan-web\r\n\r\n").await;
    // 裝置允許 direct-tcpip（= AllowTcpForwarding yes），不然 SOCKS 一個 CONNECT 都過不去。
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({"remote_browser_ssh_timeout": 10, "remote_browser_ssh_attempts": 1})).await;

    let (status, body) = start_session(&lab, &alice, &dev, "ubuntu").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sid = body["session_id"].as_str().unwrap().to_string();
    let proxy_url = kasm.0.lock().unwrap().last().cloned().unwrap();
    let proxy_port: u16 = proxy_url.rsplit(':').next().unwrap().parse().unwrap();
    assert!(proxy_url.starts_with("socks5://127.0.0.1:"), "{proxy_url}");

    // 真的 SOCKS5 CONNECT → 裝置 → 區網服務。/ Real CONNECT through the device to the LAN service.
    let mut s = socks_connect(proxy_port, "127.0.0.1", web).await.expect("CONNECT through the device");
    let mut banner = [0u8; 24];
    s.read_exact(&mut banner).await.unwrap();
    assert_eq!(&banner, b"HTTP/1.0 200 lan-web\r\n\r\n");
    s.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut back)).await.unwrap().unwrap();
    assert_eq!(&back, b"ping");
    assert!(edge.logged_in("ubuntu", &lab.service));

    // 幾個同時的 CONNECT（瀏覽器會平行開很多條）。/ Several concurrent CONNECTs, like a browser does.
    let all = futures::future::join_all((0..6).map(|_| socks_connect(proxy_port, "127.0.0.1", web))).await;
    assert!(all.iter().all(|r| r.is_ok()), "{:?}", all.iter().map(|r| r.as_ref().err().map(|e| e.to_string())).collect::<Vec<_>>());
    // 連不到的目標：CONNECT 失敗，代理本身還活著。/ An unreachable target fails the CONNECT; the proxy stays up.
    assert!(socks_connect(proxy_port, "127.0.0.1", 1).await.is_err());
    assert!(socks_connect(proxy_port, "127.0.0.1", web).await.is_ok());

    // ping 說還活著；stop 之後代理埠關閉。/ ping keeps it; stop closes the proxy.
    let r = lab.app.post(&format!("/api/reverse/server/remote-browser/{sid}/ping"), Some(&alice.token), json!({})).await;
    assert_eq!(r.json["status"], "ok", "{}", r.text);
    let r = lab.app.post(&format!("/api/reverse/server/remote-browser/{sid}/stop"), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(TcpStream::connect(("127.0.0.1", proxy_port)).await.is_err(), "proxy port must be closed after stop");
}

/// 裝置離線：start 回 device_offline（不是卡到逾時後的模糊錯誤）。
/// 代理只收瀏覽器容器的位址：別的來源一接上就被關掉，SOCKS 握手得不到任何回應，裝置那頭也沒有任何連線出去；
/// 清單上的來源照常。/ The proxy takes connections only from the browser container's address: any other source is
/// closed at once, gets no SOCKS answer, and nothing leaves through the device; a listed source works as usual.
#[tokio::test]
async fn socks_proxy_only_serves_the_browser_container() {
    use telepy_server::ssh::socks::{Listen, SocksProxy};
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    // 區網服務：數有幾條連線進來。/ A LAN service that counts the connections it gets.
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web = l.local_addr().unwrap().port();
    let counter = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = s.write_all(b"hello").await;
        }
    });
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let state = lab.app.state.clone();
    let lo: std::net::IpAddr = "127.0.0.1".parse().unwrap();

    // 允許的來源是別的位址（瀏覽器容器在別處）：從本機連 = 不在清單上。/ The allowed source is elsewhere: this machine is not on the list.
    let lease = state.pool.acquire(&state, dev.reverse_port as i64, "ubuntu").await.unwrap();
    let closed = SocksProxy::start(state.clone(), lease, &Listen { bind: lo, allow: vec!["192.0.2.10".parse().unwrap()] }).await.unwrap();
    assert!(socks_connect(closed.port, "127.0.0.1", web).await.is_err(), "no CONNECT for a source that is not the browser container");
    let mut raw = TcpStream::connect(("127.0.0.1", closed.port)).await.unwrap();
    let _ = raw.write_all(&[5, 1, 0]).await;
    let mut answer = [0u8; 2];
    let got = tokio::time::timeout(Duration::from_secs(5), raw.read(&mut answer)).await.expect("closed, not left hanging");
    assert!(matches!(got, Ok(0) | Err(_)), "closed without a SOCKS answer: {got:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing went out through the device");
    assert!(closed.alive(), "refusing a stranger does not stop the proxy");

    // 清單上的來源照常。/ A listed source works as before.
    let lease = state.pool.acquire(&state, dev.reverse_port as i64, "ubuntu").await.unwrap();
    let open = SocksProxy::start(state.clone(), lease, &Listen { bind: lo, allow: vec![lo] }).await.unwrap();
    let mut s = socks_connect(open.port, "127.0.0.1", web).await.expect("CONNECT from the listed source");
    let mut hello = [0u8; 5];
    s.read_exact(&mut hello).await.unwrap();
    assert_eq!(&hello, b"hello");
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);

    // session 停了（代理被丟掉）：已經在傳的連線一起結束，不等瀏覽器或目的地先關。
    // The session stopped (the proxy was dropped): connections already relaying end with it, without waiting for the browser or the destination to close.
    let quiet = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let quiet_port = quiet.local_addr().unwrap().port();
    let (ended_tx, mut ended) = tokio::sync::mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        let (mut held, _) = quiet.accept().await.unwrap();
        let mut b = [0u8; 64];
        // 自己從不關，也不說話：只等對方結束。/ Never closes or speaks itself: it only waits for the other end.
        while matches!(held.read(&mut b).await, Ok(n) if n > 0) {}
        let _ = ended_tx.send(());
    });
    let mut kept = socks_connect(open.port, "127.0.0.1", quiet_port).await.expect("CONNECT to the quiet service");
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(open);
    let mut b = [0u8; 8];
    let got = tokio::time::timeout(Duration::from_secs(5), kept.read(&mut b)).await;
    assert!(matches!(got, Ok(Ok(0) | Err(_))), "the browser's connection stayed after the session stopped: {got:?}");
    assert!(tokio::time::timeout(Duration::from_secs(5), ended.recv()).await.is_ok(), "the device's side of it stayed too");
}

/// 找不到瀏覽器容器（名稱解析不到）：開不了 session，錯誤說的是伺服器這邊的問題，沒有任何代理被開出來
/// （不會退回「誰都收」）。/ The browser container cannot be found: no session, the error names the server-side
/// problem, and no proxy is opened (never a fallback to accepting everyone).
#[tokio::test]
async fn socks_is_not_opened_when_the_browser_container_cannot_be_found() {
    let Some(mut lab) = Lab::start().await else { return };
    let kasm = KasmLog::default();
    let kasm_base = mock_kasm(kasm.clone()).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm_base;
        c.kasm_host = "no-such-host.invalid".into();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let (status, body) = start_session(&lab, &alice, &dev, "ubuntu").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.to_string().contains("remote browser service cannot be reached"), "{body}");
    assert!(kasm.0.lock().unwrap().is_empty(), "no session was asked for");
    assert_eq!(lab.app.state.remote_browser.count(), 0);
    assert!(!edge.logged_in("ubuntu", &lab.service), "the device was not even dialed");
}

#[tokio::test]
async fn socks_start_on_an_offline_device_reports_device_offline() {
    let Some(mut lab) = Lab::start().await else { return };
    let kasm_base = mock_kasm(KasmLog::default()).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm_base;
        c.kasm_host = "127.0.0.1".into();
        c.hostname = "127.0.0.1".into();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let edge = lab.machine("edge", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "edge", &edge).await;
    lab.username(&alice, &dev, "ubuntu").await;
    lab.app.post("/api/site/settings", Some(&lab.admin_token), json!({"remote_browser_ssh_timeout": 3, "remote_browser_ssh_attempts": 1})).await;
    lab.disconnect_device(&dev).await;
    let started = std::time::Instant::now();
    let (status, body) = start_session(&lab, &alice, &dev, "ubuntu").await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(body["code"], "device_offline", "{body}");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
}

/// macOS 裝置：Apple 的 sshd-session 對**名稱**的 direct-tcpip 會 crash、整條連線斷掉（lab 的 pretend_darwin
/// 照做）。Chromium 一律送名稱，所以 SOCKS 先在裝置上解析成 IP；同一條共用連線上的終端機分頁必須活著。
/// macOS devices: hostname CONNECTs are resolved on the device first, so the shared connection (and the
/// terminal tab on it) survives what would otherwise crash Apple's sshd-session.
#[tokio::test]
async fn socks_on_a_macos_device_resolves_names_and_keeps_the_connection() {
    let Some(mut lab) = Lab::start().await else { return };
    let kasm = KasmLog::default();
    let kasm_base = mock_kasm(kasm.clone()).await;
    lab.reconfigure(|c| {
        c.kasm_api = kasm_base;
        c.kasm_host = "127.0.0.1".into();
        c.hostname = "127.0.0.1".into();
        c.remote_browser_gc = false;
    });
    let alice = lab.user("alice").await;
    let web = lan_service("HTTP/1.0 200 mac-web\r\n\r\n").await;
    let mac = lab.machine_with("mac", &[("ubuntu", &[&lab.service])], common::lab::MachineOpts { allow_jump: true, pretend_darwin: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "mac", &mac).await;
    lab.username(&alice, &dev, "ubuntu").await;

    // 終端機分頁開在同一條共用連線上。/ A terminal tab on the same shared connection.
    let mut tab = lab.terminal(&alice, &dev, "ubuntu").await.expect("terminal");
    tab.expect("login:ubuntu@mac").await;

    let (status, body) = start_session(&lab, &alice, &dev, "ubuntu").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let proxy_url = kasm.0.lock().unwrap().last().cloned().unwrap();
    let proxy_port: u16 = proxy_url.rsplit(':').next().unwrap().parse().unwrap();

    // 用名稱 CONNECT（瀏覽器的做法）。/ CONNECT by name, like a browser.
    for _ in 0..2 {
        let mut s = socks_connect(proxy_port, "localhost", web).await.expect("CONNECT by name through a macOS device");
        let mut banner = [0u8; 23];
        s.read_exact(&mut banner).await.unwrap();
        assert_eq!(&banner, b"HTTP/1.0 200 mac-web\r\n\r");
    }
    assert_eq!(mac.resolves(), vec!["localhost".to_string()], "resolved on the device once, then cached");
    // 名稱解析不到 → CONNECT 失敗，但連線還在。/ An unknown name fails the CONNECT only.
    assert!(socks_connect(proxy_port, "no-such-host.invalid", web).await.is_err());

    // 分頁還活著：同一條連線沒被帶走。/ The tab survived: the shared connection is intact.
    tab.input("still-here\r").await;
    tab.expect("still-here").await;
    assert_eq!(mac.login_count("ubuntu", &lab.service), 1, "one connection the whole time: {:?}", mac.logins());
}
