//! 內建 SSH gateway 的端到端測試：用真正的 OpenSSH 客戶端建立 `-R` 反向隧道到本機 echo server，
//! 再從行程內通道（`open_stream`）與 russh direct-tcpip 兩條路穿過去。沒有 ssh/ssh-keygen 就跳過。
use crate::common;

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use common::wait::{self, LIMIT};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::process::Command;

use telepy_server::db;
use telepy_server::gateway;

fn have(bin: &str) -> bool {
    std::process::Command::new("which").arg(bin).output().map(|o| o.status.success()).unwrap_or(false)
}

fn keygen(dir: &std::path::Path, name: &str) -> (std::path::PathBuf, String) {
    let path = dir.join(name);
    let out = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&path).output().unwrap();
    assert!(out.status.success(), "ssh-keygen failed: {}", String::from_utf8_lossy(&out.stderr));
    let pubkey = std::fs::read_to_string(path.with_extension("pub")).unwrap().trim().to_string();
    (path, pubkey)
}

async fn echo_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            tokio::spawn(async move {
                // 先送一個 banner（模擬 sshd），再 echo。/ Banner first (like sshd), then echo.
                let _ = s.write_all(b"SSH-2.0-echo\r\n").await;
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

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

async fn gw_client(port: u16) -> russh::client::Handle<telepy_server::ssh::device::ClientHandler> {
    let cfg = Arc::new(russh::client::Config::default());
    wait::within("a connection to the gateway", LIMIT, russh::client::connect(cfg, ("127.0.0.1", port), telepy_server::ssh::device::ClientHandler::unchecked())).await.unwrap()
}

async fn gw_auth(h: &mut russh::client::Handle<telepy_server::ssh::device::ClientHandler>, key_path: &std::path::Path) -> bool {
    let key = Arc::new(russh::keys::load_secret_key(key_path, None).unwrap());
    wait::within("the gateway's answer to a key", LIMIT, h.authenticate_publickey("telepy", russh::keys::PrivateKeyWithHashAlg::new(key, None))).await.unwrap().success()
}

#[tokio::test]
async fn reverse_tunnel_through_real_openssh_client() {
    if !have("ssh") || !have("ssh-keygen") {
        eprintln!("skipping: ssh / ssh-keygen not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    keygen(dir.path(), "ssh_host_ed25519_key");
    let (device_key, device_pub) = keygen(dir.path(), "device_key");
    let (user_key, user_pub) = keygen(dir.path(), "user_key");
    let (_stranger_key, _) = keygen(dir.path(), "stranger_key");
    let (service_key, _) = keygen(dir.path(), "service_key");
    let (guest_key, guest_pub) = keygen(dir.path(), "guest_key");

    // gateway-enabled app
    let mut app = common::spawn().await;
    let mut config = app.state.config.clone();
    config.gateway_enabled = true;
    config.gateway_host_keys_dir = Some(dir.path().to_path_buf());
    config.gateway_login_grace = Duration::from_secs(30);
    config.ssh_target_host = "127.0.0.1".to_string();
    config.ssh_logs_path = dir.path().join("ssh-gateway.log");
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    let token = app.login("admin", "pw").await;
    let uid = app.get("/api/auth/user/profile", Some(&token)).await.json["id"].as_i64().unwrap();

    // tunnel owned by admin with the device key; user key for admin
    let reverse_port = free_port() as i64;
    let tunnel = db::tunnels::create(
        &app.state.db,
        db::tunnels::NewTunnel { user_id: uid, host_friendly_name: "box", key: &device_pub, reverse_port, description: None, default_username_id: None },
    )
    .await
    .unwrap();
    app.post("/api/reverse/user/keys", Some(&token), json!({"host_friendly_name": "laptop", "key": user_pub})).await;
    // a guest with a VIEW share + own user key
    let guest = db::users::create(&app.state.db, db::users::NewUser { username: "guest", password_hash: "!", email: "", first_name: "", last_name: "" }).await.unwrap();
    db::sharing::create(&app.state.db, tunnel.id, uid, guest.id, "view", None).await.unwrap();
    db::keys::user_key_create(&app.state.db, guest.id, "guest-laptop", &guest_pub, None, None).await.unwrap();

    let gw = app.state.gateway.clone();
    assert_eq!(gw.host_keys_loaded, 1);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = listener.local_addr().unwrap().port();
    let _accept = gateway::start(gw.clone(), listener).unwrap();
    assert!(app.state.status.listen_ports().is_some(), "gateway publishes an (empty) live port set immediately");
    // Logs 頁從第一天就有東西：還沒有任何裝置連線時，/api/log/ssh 也要 200 並含 listening 事件。
    // listening 是 accept loop 的 task 寫的：等它寫進 log 檔。/ The accept loop's task writes it: wait for the log file.
    let log_path = dir.path().join("ssh-gateway.log");
    let log_has = |pred: &dyn Fn(&str) -> bool| std::fs::read_to_string(&log_path).is_ok_and(|log| log.lines().any(pred));
    wait::until("the listening line in the gateway log", LIMIT, || log_has(&|l| l.contains("Server listening on"))).await;
    let r = app.get("/api/log/ssh?scope=all", Some(&token)).await;
    assert_eq!(r.status, axum::http::StatusCode::OK, "{}", r.text);
    assert!(r.json.as_str().unwrap().contains("Server listening on"), "{}", r.text);

    let echo_port = echo_server().await;

    // real OpenSSH client: ssh -NR *:<reverse_port>:127.0.0.1:<echo> telepy@gateway
    let mut ssh = Command::new("ssh")
        .args([
            "-N", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes",
            "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=5", "-o", "LogLevel=ERROR",
            "-i", device_key.to_str().unwrap(), "-p", &gw_port.to_string(),
            "-R", &format!("*:{reverse_port}:127.0.0.1:{echo_port}"), "telepy@127.0.0.1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    // ssh 先結束了就不必等到上限：帶著它的 stderr 失敗。/ If ssh exits first, fail at once with its stderr.
    let mut exited = None;
    wait::until("the forward to be registered", LIMIT, || {
        exited = ssh.try_wait().ok().flatten();
        exited.is_some() || app.state.status.listen_ports().is_some_and(|p| p.contains(&(reverse_port as u16)))
    })
    .await;
    if let Some(status) = exited {
        let mut err = String::new();
        if let Some(mut e) = ssh.stderr.take() {
            let _ = tokio::time::timeout(Duration::from_secs(1), e.read_to_string(&mut err)).await;
        }
        panic!("forward never registered; ssh exited ({status}); stderr: {err}");
    }
    assert_eq!(gw.active_ports(), vec![reverse_port as u16]);

    // 1) 行程內 forwarded-tcpip → ssh client → echo server；gateway 不在本機綁 reverse port。
    //    In-process forwarded-tcpip; the gateway binds nothing on 127.0.0.1:<reverse_port>.
    assert!(std::net::TcpListener::bind(("127.0.0.1", reverse_port as u16)).is_ok(), "the reverse port must stay free on the host");
    // open_stream 自己沒有期限：每個開通道、等確認的地方都加上限。/ open_stream has no deadline of its own: bound every channel open.
    let mut tcp = wait::within("a forwarded channel to the device", LIMIT, gw.open_stream(telepy_server::ports::Device::of(&tunnel))).await.unwrap();
    let mut banner = [0u8; 14];
    tokio::time::timeout(Duration::from_secs(5), tcp.read_exact(&mut banner)).await.unwrap().unwrap();
    assert_eq!(&banner, b"SSH-2.0-echo\r\n");
    tcp.write_all(b"ping-through-tunnel").await.unwrap();
    let mut back = [0u8; 19];
    tokio::time::timeout(Duration::from_secs(5), tcp.read_exact(&mut back)).await.unwrap().unwrap();
    assert_eq!(&back, b"ping-through-tunnel");
    drop(tcp);

    // 2) latency probe reads the banner through a fresh forwarded channel
    let lat = gw.probe_latency().await;
    assert!(lat.contains_key(&(reverse_port as u16)), "{lat:?}");
    assert!(app.state.status.latency().unwrap().get(&(reverse_port as u16)).unwrap() < &4000.0);

    // 3) monitor cycle sees the port online (two cycles for the debounce)
    let mut runner = telepy_server::monitor::runner::Runner::default();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    telepy_server::monitor::runner::cycle(&app.state, &mut runner).await.unwrap();
    assert_eq!(app.state.status.committed_ports().get(&reverse_port), Some(&true));
    let r = app.get("/api/reverse/server/dashboard", Some(&token)).await;
    assert_eq!(r.json["ports"][reverse_port.to_string()], true);

    // 4) direct-tcpip with the user's key (what the generated ssh config's ProxyCommand does)
    {
        let key = Arc::new(russh::keys::load_secret_key(&user_key, None).unwrap());
        let mut h = gw_client(gw_port).await;
        let ok = wait::within("the gateway's answer to the user key", LIMIT, h.authenticate_publickey("telepy", russh::keys::PrivateKeyWithHashAlg::new(key, None))).await.unwrap();
        assert!(ok.success(), "user key must authenticate");
        let ch = wait::within("a direct-tcpip channel", LIMIT, h.channel_open_direct_tcpip("localhost", reverse_port as u32, "127.0.0.1", 0)).await.unwrap();
        let mut s = ch.into_stream();
        let mut banner = [0u8; 14];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut banner)).await.unwrap().unwrap();
        assert_eq!(&banner, b"SSH-2.0-echo\r\n");
        s.write_all(b"direct").await.unwrap();
        let mut back = [0u8; 6];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut back)).await.unwrap().unwrap();
        assert_eq!(&back, b"direct");
        // a port nobody forwards is refused
        assert!(wait::within("the refusal of an unforwarded port", LIMIT, h.channel_open_direct_tcpip("localhost", 1, "127.0.0.1", 0)).await.is_err());
        // session channels only print a greeting (tests/gateway_greeting.rs); a user key may open one
        assert!(wait::within("a session channel", LIMIT, h.channel_open_session()).await.is_ok());
    }

    // 5) unknown key is rejected; so is the backend's service key (it only belongs on devices)
    for key_path in [dir.path().join("stranger_key"), service_key.clone()] {
        let mut h = gw_client(gw_port).await;
        assert!(!gw_auth(&mut h, &key_path).await, "{key_path:?} must not authenticate to the gateway");
    }

    // 6) killing the client releases the forward and the port goes offline
    ssh.kill().await.unwrap();
    wait::until("the forward to be released when the client disconnects", LIMIT, || app.state.status.listen_ports().is_some_and(|p| !p.contains(&(reverse_port as u16)))).await;
    assert!(!gw.has_forward(reverse_port as u16));
    assert!(wait::within("open_stream to an offline device", LIMIT, gw.open_stream(telepy_server::ports::Device::of(&tunnel))).await.is_err(), "no channel to an offline device");

    // 6b) with the device offline, a shared user's key cannot take over its port (no impersonating the
    //     device); the owner's own user key can.
    {
        let mut h = gw_client(gw_port).await;
        assert!(gw_auth(&mut h, &guest_key).await, "a shared user's key authenticates (for direct-tcpip)");
        assert!(wait::within("the guest's forward request", LIMIT, h.tcpip_forward("*", reverse_port as u32)).await.is_err(), "shared user must not forward the tunnel port");
        let mut h = gw_client(gw_port).await;
        assert!(gw_auth(&mut h, &user_key).await);
        assert!(wait::within("the owner's forward request", LIMIT, h.tcpip_forward("*", reverse_port as u32)).await.is_ok(), "owner's user key may forward its own tunnel port");
    }

    // 7) sshd-style log lines for the Logs page
    // 裝置的 disconnect 是 handler drop 時另起 task 寫的（先寫事件表、再寫 log 檔）：等 log 檔有這台的那一行。
    // The device's disconnect is written by a task spawned on drop (event table first, then the log file): wait for its line.
    let gone = format!("(tunnel {}", tunnel.id);
    wait::until("the device's disconnect in the gateway log", LIMIT, || log_has(&|l| l.contains("Disconnected from user telepy") && l.contains(&gone))).await;
    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("Accepted publickey for telepy from 127.0.0.1"), "{log}");
    assert!(log.contains(&format!("Remote forward registered on port {reverse_port}")), "{log}");
    assert!(log.contains("Disconnected from user telepy"), "{log}");
    let r = app.get("/api/log/ssh?scope=all", Some(&token)).await;
    assert!(r.json.as_str().unwrap().contains("Accepted publickey"));
    // structured events, filterable by tunnel
    let r = app.get(&format!("/api/log/ssh/events?tunnel_id={}", tunnel.id), Some(&token)).await;
    assert_eq!(r.status, axum::http::StatusCode::OK, "{}", r.text);
    let kinds: Vec<&str> = r.json.as_array().unwrap().iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"accepted") && kinds.contains(&"forward") && kinds.contains(&"disconnect"), "{kinds:?}");
    assert!(r.json[0]["at"].as_str().unwrap().contains("+08:00"));
    let _ = tunnel;
}
