//! 編好的 `telepy-carrier` 對真的伺服器（同一個 SSH lab）：只走網頁 port、自動（SSH 的 port 開著就直連、關著就改走網頁
//! port 並記下來）、經 HTTP CONNECT 代理（`--proxy`、`HTTPS_PROXY`、`NO_PROXY`）。裡面的 SSH 一模一樣：後端照樣登入裝置。
//! The built `telepy-carrier` against the real server on the SSH lab: web port only, automatic (the SSH port when it
//! answers, the web port when it is blocked — remembered), and through an HTTP CONNECT proxy (`--proxy`, `HTTPS_PROXY`,
//! `NO_PROXY`). The SSH inside is the same: the backend logs in to the device as usual.
#[path = "../../backend-api/tests/common/mod.rs"]
#[allow(unused_imports, clippy::all)]
mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::lab::Lab;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const BIN: &str = env!("CARGO_BIN_EXE_telepy-carrier");

async fn wait_forward(lab: &Lab, port: u16) -> bool {
    for _ in 0..200 {
        if lab.app.state.status.listen_ports().contains(&port) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// 代理看到的 User-Agent：CONNECT 的、以及隧道裡第一個 HTTP 請求（WebSocket 升級）的。
/// The User-Agents the proxy saw: on CONNECT, and on the first HTTP request inside the tunnel (the WebSocket upgrade).
#[derive(Default)]
struct Seen {
    connect: Vec<String>,
    upgrade: Vec<String>,
}

fn user_agent_of(head: &str) -> String {
    head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.trim().to_string())).unwrap_or_default()
}

/// 一個最小的 HTTP CONNECT 代理：數每一次 CONNECT、記下 User-Agent，再把兩邊接起來。
/// A minimal CONNECT proxy that counts requests and notes User-Agents.
async fn connect_proxy(count: Arc<AtomicUsize>, seen: Arc<Mutex<Seen>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut client, _)) = listener.accept().await else { break };
            let count = count.clone();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    let n = client.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let first = head.lines().next().unwrap_or("").to_string();
                let target = first.strip_prefix("CONNECT ").and_then(|r| r.split_whitespace().next()).unwrap_or("").to_string();
                count.fetch_add(1, Ordering::SeqCst);
                seen.lock().unwrap().connect.push(user_agent_of(&head));
                match TcpStream::connect(&target).await {
                    Ok(upstream) => {
                        client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.unwrap();
                        // 隧道裡 client 先說的話若是 HTTP 請求（WebSocket 升級），記下它的 User-Agent；SSH 的 port 是伺服器先說。
                        // When the client speaks first inside the tunnel with an HTTP request (the upgrade), note its User-Agent.
                        let (mut cr, mut cw) = client.into_split();
                        let (mut ur, mut uw) = upstream.into_split();
                        let up = tokio::spawn(async move {
                            let mut first = true;
                            let mut chunk = [0u8; 8192];
                            loop {
                                let n = cr.read(&mut chunk).await.unwrap_or(0);
                                if n == 0 {
                                    break;
                                }
                                if std::mem::take(&mut first) && chunk.starts_with(b"GET ") {
                                    seen.lock().unwrap().upgrade.push(user_agent_of(&String::from_utf8_lossy(&chunk[..n])));
                                }
                                if uw.write_all(&chunk[..n]).await.is_err() {
                                    break;
                                }
                            }
                            let _ = uw.shutdown().await;
                        });
                        let _ = tokio::io::copy(&mut ur, &mut cw).await;
                        let _ = cw.shutdown().await;
                        up.abort();
                    }
                    Err(_) => {
                        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
                    }
                }
            });
        }
    });
    port
}

fn transport_of(r: &common::Resp, id: i64) -> serde_json::Value {
    r.json["tunnels"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["endpoint"]["transport"].clone()
}

#[tokio::test]
async fn the_carrier_connects_devices_directly_through_the_web_port_and_through_a_proxy() {
    let Some(lab) = Lab::start().await else { return };
    let out = std::process::Command::new(BIN).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("telepy-carrier "), "{out:?}");
    assert!(std::process::Command::new(BIN).output().map(|o| o.status.code() == Some(2)).unwrap_or(false), "no URL = usage error");

    let alice = lab.user("alice").await;
    let url = format!("{}/ws/gateway/", lab.ws_base().await);
    let tmp = lab.dir.path().join("carrier-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let env_prefix = format!("env TMPDIR={} NO_PROXY= HTTPS_PROXY= https_proxy= ALL_PROXY=", tmp.display());

    // 只走網頁 port。/ The web port only.
    let a = lab.machine("car-a", &[("ubuntu", &[&lab.service])], false).await;
    let proxy = ["-o".to_string(), format!("ProxyCommand={env_prefix} {BIN} {url}")];
    let dev = lab.device_via_port(&alice, "car-a", &a, 1, &proxy).await;
    assert!(wait_forward(&lab, dev.reverse_port).await, "web port only");
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "{}", r.text);

    // 自動，SSH 的 port 開著：直連。/ Automatic with the SSH port answering: direct.
    let b = lab.machine("car-b", &[("ubuntu", &[&lab.service])], false).await;
    let proxy = ["-o".to_string(), format!("ProxyCommand={env_prefix} {BIN} --tcp 127.0.0.1:{} {url}", lab.gw_port)];
    let dev = lab.device_via_port(&alice, "car-b", &b, 1, &proxy).await;
    assert!(wait_forward(&lab, dev.reverse_port).await, "automatic, SSH port open");
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "tcp", "{}", r.text);

    // 自動，SSH 的 port 不通：改走網頁 port，並記下來。/ Automatic with the SSH port blocked: the web port, remembered.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let c = lab.machine("car-c", &[("ubuntu", &[&lab.service])], false).await;
    let proxy = ["-o".to_string(), format!("ProxyCommand={env_prefix} {BIN} --tcp 127.0.0.1:{closed} {url}")];
    let dev = lab.device_via_port(&alice, "car-c", &c, 1, &proxy).await;
    assert!(wait_forward(&lab, dev.reverse_port).await, "automatic, SSH port blocked");
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "{}", r.text);
    let remembered = std::fs::read_dir(&tmp).unwrap().filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().starts_with("telepy-ws-"));
    assert!(remembered, "a working web port is remembered in TMPDIR");

    // 經 HTTP CONNECT 代理：--proxy 旗標。/ Through a CONNECT proxy with --proxy.
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let pport = connect_proxy(count.clone(), seen.clone()).await;
    let d = lab.machine("car-d", &[("ubuntu", &[&lab.service])], false).await;
    let proxy = ["-o".to_string(), format!("ProxyCommand={env_prefix} {BIN} --proxy http://127.0.0.1:{pport} {url}")];
    let dev = lab.device_via_port(&alice, "car-d", &d, 1, &proxy).await;
    assert!(wait_forward(&lab, dev.reverse_port).await, "through the proxy");
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    assert!(count.load(Ordering::SeqCst) >= 1, "the connection went through the proxy");
    // 預設像一般的瀏覽器：CONNECT 與 WebSocket 升級都帶桌面 Chrome 的 User-Agent，跟伺服器區網掃描的預設同一串。
    // By default it looks like an ordinary browser: CONNECT and the upgrade carry the desktop Chrome User-Agent, the same
    // string as the server's LAN scan default.
    assert_eq!(telepy_carrier::DEFAULT_USER_AGENT, telepy_server::lan::fingerprint::DEFAULT_USER_AGENT, "one default User-Agent");
    {
        let s = seen.lock().unwrap();
        assert!(!s.connect.is_empty() && s.connect.iter().all(|ua| ua == telepy_carrier::DEFAULT_USER_AGENT), "{:?}", s.connect);
        assert!(!s.upgrade.is_empty() && s.upgrade.iter().all(|ua| ua == telepy_carrier::DEFAULT_USER_AGENT), "{:?}", s.upgrade);
    }

    // --user-agent（%XX 解開）蓋過 TELEPY_USER_AGENT；只有 TELEPY_USER_AGENT 時用它。ssh 會先展開 ProxyCommand 裡的 %，
    // 所以寫在那裡的 % 要成對（%%20）；Telepy 裝的包裝腳本把值放在檔案裡，不經過 ssh。
    // --user-agent (escapes decoded) beats TELEPY_USER_AGENT; the variable alone is used when there is no flag. ssh
    // expands % in a ProxyCommand first, so a % written there is doubled (%%20); Telepy's wrappers keep the value in
    // the file, out of ssh's way.
    for (name, flag, env, want) in [
        ("car-ua1", "--user-agent Acme-Inventory/2.0%%20%%28build%%3B%%2042%%29 ", "TELEPY_USER_AGENT=Other/1", "Acme-Inventory/2.0 (build; 42)"),
        ("car-ua2", "", "TELEPY_USER_AGENT=Corp-Allowed/3.1", "Corp-Allowed/3.1"),
    ] {
        seen.lock().unwrap().connect.clear();
        seen.lock().unwrap().upgrade.clear();
        let m = lab.machine(name, &[("ubuntu", &[&lab.service])], false).await;
        let proxy = ["-o".to_string(), format!("ProxyCommand={env_prefix} {env} {BIN} --proxy http://127.0.0.1:{pport} {flag}{url}")];
        let dev = lab.device_via_port(&alice, name, &m, 1, &proxy).await;
        assert!(wait_forward(&lab, dev.reverse_port).await, "{name}");
        let s = seen.lock().unwrap();
        assert!(!s.connect.is_empty() && s.connect.iter().all(|ua| ua == want), "{name}: {:?}", s.connect);
        assert!(!s.upgrade.is_empty() && s.upgrade.iter().all(|ua| ua == want), "{name}: {:?}", s.upgrade);
    }
    let bad = std::process::Command::new(BIN).args(["--user-agent", "a%0Ab", "ws://127.0.0.1:1/"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2), "a line break in --user-agent is a usage error: {bad:?}");

    // HTTPS_PROXY 環境變數，SSH 的 port 也經代理（CONNECT 到關掉的 port 失敗 → 網頁 port）。/ HTTPS_PROXY from the environment.
    let before = count.load(Ordering::SeqCst);
    let e = lab.machine("car-e", &[("ubuntu", &[&lab.service])], false).await;
    let proxy = ["-o".to_string(), format!("ProxyCommand=env TMPDIR={} NO_PROXY= HTTPS_PROXY=http://127.0.0.1:{pport} {BIN} --tcp 127.0.0.1:{closed} {url}", tmp.display())];
    let dev = lab.device_via_port(&alice, "car-e", &e, 1, &proxy).await;
    assert!(wait_forward(&lab, dev.reverse_port).await, "HTTPS_PROXY");
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    assert!(count.load(Ordering::SeqCst) > before, "HTTPS_PROXY was honoured");

    // NO_PROXY 列到的主機不走代理。/ NO_PROXY keeps the proxy out of it.
    let before = count.load(Ordering::SeqCst);
    let f = lab.machine("car-f", &[("ubuntu", &[&lab.service])], false).await;
    let proxy = ["-o".to_string(), format!("ProxyCommand=env TMPDIR={} HTTPS_PROXY=http://127.0.0.1:{pport} NO_PROXY=127.0.0.1 {BIN} {url}", tmp.display())];
    let dev = lab.device_via_port(&alice, "car-f", &f, 1, &proxy).await;
    assert!(wait_forward(&lab, dev.reverse_port).await, "NO_PROXY");
    assert_eq!(count.load(Ordering::SeqCst), before, "NO_PROXY: no CONNECT was made");
}

// ------------------------------------------------------------------ the built-in SSH client (`telepy-carrier tunnel`)

/// 只建隧道列（裝置那端由測試自己跑 `telepy-carrier tunnel`）。/ Only the tunnel row; the test runs the device side itself.
async fn tunnel_row(lab: &Lab, owner: &common::lab::LabUser, name: &str, target: &common::lab::Machine) -> common::lab::Device {
    let key = lab.keygen(&format!("{name}-tunnel"));
    let reverse_port = common::lab::free_port();
    let t = telepy_server::db::tunnels::create(
        &lab.app.state.db,
        telepy_server::db::tunnels::NewTunnel { user_id: owner.id, host_friendly_name: name, key: &key.public, reverse_port: reverse_port as i64, description: None },
    )
    .await
    .unwrap();
    // 裝置授權的是這條隧道自己的金鑰（跟 `lab.device` 一樣）。/ The device authorizes the tunnel's own key, as `lab.device` does.
    target.trust_telepy(&telepy_server::ssh::tunnel_keys::ensure(&lab.app.state, t.id).await.unwrap());
    common::lab::Device { tunnel_id: t.id, name: name.to_string(), reverse_port, target: target.clone(), key }
}

fn listening(lab: &Lab, port: u16) -> bool {
    lab.app.state.status.listen_ports().contains(&port)
}

async fn wait_released(lab: &Lab, port: u16) -> bool {
    for _ in 0..150 {
        if !listening(lab, port) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// `telepy-carrier tunnel …` 在背景跑（stderr 留著看）。/ Run `telepy-carrier tunnel …` in the background.
fn spawn_tunnel(tmp: &std::path::Path, args: &[String]) -> tokio::process::Child {
    tokio::process::Command::new(BIN)
        .arg("tunnel")
        .args(args)
        .env("TMPDIR", tmp)
        .env_remove("HTTPS_PROXY")
        .env_remove("https_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn stderr_of(child: &mut tokio::process::Child) -> String {
    let mut s = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = tokio::time::timeout(Duration::from_secs(2), e.read_to_string(&mut s)).await;
    }
    s
}

async fn probe(args: &[&str]) -> (Option<i32>, String) {
    let out = tokio::process::Command::new(BIN).args(["tunnel", "--probe", "--no-proxy"]).args(args).output().await.unwrap();
    (out.status.code(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[tokio::test]
async fn the_built_in_client_runs_the_tunnel_without_any_ssh_on_the_device() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let url = format!("{}/ws/gateway/", lab.ws_base().await);
    let tmp = lab.dir.path().join("builtin-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let host_keys = lab.app.state.gateway.host_public_keys();
    assert!(!host_keys.is_empty());
    let known = lab.dir.path().join("builtin.known_hosts");
    std::fs::write(&known, host_keys.iter().map(|k| format!("telepy-127.0.0.1-{} {k}\n", lab.gw_port)).collect::<String>()).unwrap();
    let known_s = known.display().to_string();
    let server = format!("127.0.0.1:{}", lab.gw_port);

    // (d) --probe：沒有金鑰也能看 gateway 的 host key，握手完成 = ok。/ A probe needs no key; a finished handshake = ok.
    let (code, text) = probe(&["--server", &server, "--known-hosts", &known_s]).await;
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("PROBE=ok") && text.contains("FINGERPRINT=SHA256:") && text.contains("WAY=ssh"), "{text}");
    let (code, text) = probe(&["--server", &server]).await;
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("HOST_KEY=ssh-"), "without host keys the probe reports what it saw: {text}");
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (code, text) = probe(&["--server", &format!("127.0.0.1:{closed}")]).await;
    assert_eq!(code, Some(4), "nothing reachable: {text}");
    assert!(text.contains("PROBE=unreachable"), "{text}");
    let (code, text) = probe(&["--ws", &url, "--known-hosts", &known_s]).await;
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("WAY=web"), "{text}");

    // (a) SSH 的 port：forward 記在隧道自己的號碼下，後端經它登入裝置。/ The SSH port: the tunnel's own number, the backend logs in.
    let a = lab.machine("bi-a", &[("ubuntu", &[&lab.service])], false).await;
    let dev = tunnel_row(&lab, &alice, "bi-a", &a).await;
    let mut child = spawn_tunnel(&tmp, &["--identity".into(), dev.key.path.display().to_string(), "--known-hosts".into(), known_s.clone(), "--server".into(), server.clone(), "--forward".into(), format!("0:127.0.0.1:{}", a.port)]);
    if !wait_forward(&lab, dev.reverse_port).await {
        let _ = child.start_kill();
        panic!("built-in client, SSH port: no forward; stderr: {}", stderr_of(&mut child).await);
    }
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "tcp", "{}", r.text);

    // (e) SIGTERM：乾淨地結束（0），gateway 看到 forward 釋放。/ SIGTERM: a clean exit (0), the forward is released.
    let pid = child.id().unwrap();
    assert!(std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status().unwrap().success());
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait()).await.expect("exits after SIGTERM").unwrap();
    assert_eq!(status.code(), Some(0), "SIGTERM = exit 0; stderr: {}", stderr_of(&mut child).await);
    assert!(wait_released(&lab, dev.reverse_port).await, "the gateway released the forward");

    // (b) SSH 的 port 不通：走網頁 port 的 WebSocket。/ The SSH port blocked: the web port's WebSocket.
    let b = lab.machine("bi-b", &[("ubuntu", &[&lab.service])], false).await;
    let dev = tunnel_row(&lab, &alice, "bi-b", &b).await;
    let mut child = spawn_tunnel(
        &tmp,
        &["--identity".into(), dev.key.path.display().to_string(), "--host-key".into(), host_keys[0].clone(), "--server".into(), format!("127.0.0.1:{closed}"), "--ws".into(), url.clone(), "--forward".into(), format!("127.0.0.1:{}", b.port), "--keepalive".into(), "5".into()],
    );
    if !wait_forward(&lab, dev.reverse_port).await {
        let _ = child.start_kill();
        panic!("built-in client, web port: no forward; stderr: {}", stderr_of(&mut child).await);
    }
    lab.username(&alice, &dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "{}", r.text);
    let _ = child.start_kill();
    let _ = child.wait().await;
    assert!(wait_released(&lab, dev.reverse_port).await, "killing the client releases the forward");

    // (c) 錯的 host key：拒絕連線（3），什麼都沒登記。/ A wrong host key: refused (3), nothing registered.
    let other = lab.keygen("not-the-gateway");
    let c = lab.machine("bi-c", &[("ubuntu", &[&lab.service])], false).await;
    let dev = tunnel_row(&lab, &alice, "bi-c", &c).await;
    let mut child = spawn_tunnel(&tmp, &["--identity".into(), dev.key.path.display().to_string(), "--host-key".into(), other.public.clone(), "--server".into(), server.clone(), "--forward".into(), format!("0:127.0.0.1:{}", c.port)]);
    let status = tokio::time::timeout(Duration::from_secs(20), child.wait()).await.expect("a wrong host key ends it").unwrap();
    let err = stderr_of(&mut child).await;
    assert_eq!(status.code(), Some(3), "{err}");
    assert!(err.contains("REFUSED") && err.contains("SHA256:"), "{err}");
    assert!(!listening(&lab, dev.reverse_port), "nothing was registered");
    let (code, text) = probe(&["--server", &server, "--host-key", &other.public]).await;
    assert_eq!(code, Some(3), "{text}");
    assert!(text.contains("PROBE=hostkey"), "{text}");

    // 沒登記的金鑰：登入被拒（1）。/ An unregistered key: the login is refused (1).
    let stranger = lab.keygen("stranger");
    let mut child = spawn_tunnel(&tmp, &["--identity".into(), stranger.path.display().to_string(), "--known-hosts".into(), known_s.clone(), "--server".into(), server.clone()]);
    let status = tokio::time::timeout(Duration::from_secs(20), child.wait()).await.expect("a refused key ends it").unwrap();
    let err = stderr_of(&mut child).await;
    assert_eq!(status.code(), Some(1), "{err}");
    assert!(err.contains("refused the key"), "{err}");

    // keygen 做的金鑰 OpenSSH 讀得懂。/ A key from `keygen` is one OpenSSH reads.
    let made = lab.dir.path().join("made_ed25519");
    let out = std::process::Command::new(BIN).args(["keygen", "-C", "telepy-tunnel@lab"]).arg(&made).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let public = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(public.starts_with("ssh-ed25519 ") && public.ends_with("telepy-tunnel@lab"), "{public}");
    let out = std::process::Command::new("ssh-keygen").args(["-y", "-f"]).arg(&made).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with(public.rsplit_once(' ').unwrap().0), "OpenSSH reads the key");
}

/// `tunnel --leave`（啟動腳本的 uninstall 對內建 client 跑的）：用通道的金鑰登入、不開通道，說一聲「這條通道的服務在這邊
/// 被移除了」，把 Telepy 的回答印出來。Telepy 只留一個記號；通道連著的時候不算數。
/// `tunnel --leave` (what the launcher's uninstall runs for the built-in client): log in with the tunnel's key, open
/// no tunnel, say that this tunnel's service was removed here, and print Telepy's answer. Telepy only leaves a mark,
/// and it does not count while the tunnel is connected.
#[tokio::test]
async fn the_built_in_client_tells_telepy_its_tunnel_was_removed_here() {
    let Some(lab) = Lab::start().await else { return };
    assert_eq!(telepy_carrier::tunnel::LEAVE_COMMAND, telepy_server::gateway::leave::COMMAND, "the client says the word the gateway takes");
    let alice = lab.user("alice").await;
    let pi = lab.machine("leave-pi", &[("ubuntu", &[&lab.service])], false).await;
    let dev = tunnel_row(&lab, &alice, "builtin-leave", &pi).await;
    let tmp = lab.dir.path().join("leave-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let known = lab.dir.path().join("leave.known_hosts");
    std::fs::write(&known, lab.app.state.gateway.host_public_keys().iter().map(|k| format!("telepy-127.0.0.1-{} {k}\n", lab.gw_port)).collect::<String>()).unwrap();
    let (key, known_s, server) = (dev.key.path.display().to_string(), known.display().to_string(), format!("127.0.0.1:{}", lab.gw_port));
    let common_args = ["--no-proxy".to_string(), "--identity".into(), key.clone(), "--known-hosts".into(), known_s.clone(), "--server".into(), server.clone()];
    let leave = async || {
        let out = tokio::process::Command::new(BIN).args(["tunnel", "--leave"]).args(&common_args).env("TMPDIR", &tmp).stdin(std::process::Stdio::null()).output().await.unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let left = async || telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().expect("the tunnel stays").left_at;

    // 通道連著（內建 client 自己跑著）：不算數，通道照樣在線。/ While the tunnel is up (the built-in client itself
    // runs it): it does not count, and the tunnel stays up.
    let mut tunnel = spawn_tunnel(&tmp, &[common_args.to_vec(), vec!["--forward".into(), format!("0:127.0.0.1:{}", pi.port)]].concat());
    assert!(wait_forward(&lab, dev.reverse_port).await, "{}", stderr_of(&mut tunnel).await);
    let (code, out, err) = leave().await;
    assert_eq!((code, out.as_str()), (Some(1), "TELEPY|left|connected\n"), "{err}");
    assert!(left().await.is_none() && listening(&lab, dev.reverse_port));

    // 停掉之後：記上了；再說一次，早就知道了。/ Once it is stopped: the mark is set; said again, it was known.
    tunnel.kill().await.unwrap();
    assert!(wait_released(&lab, dev.reverse_port).await);
    let (code, out, err) = leave().await;
    assert_eq!((code, out.as_str()), (Some(0), "TELEPY|left|noted\n"), "{err}");
    assert!(left().await.is_some());
    let (code, out, err) = leave().await;
    assert_eq!((code, out.as_str()), (Some(0), "TELEPY|left|known\n"), "{err}");

    // 沒登記的金鑰說不了這句話。/ A key Telepy does not know cannot say it.
    let stranger = lab.keygen("leave-stranger");
    let out = tokio::process::Command::new(BIN).args(["tunnel", "--leave", "--no-proxy", "--identity"]).arg(&stranger.path).args(["--known-hosts", &known_s, "--server", &server]).output().await.unwrap();
    assert!(out.status.code() == Some(1) && out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
}

// ------------------------------------------------------------------ back to the SSH port

/// 讓 `port` 變成 gateway 的 SSH port（一個轉到 gateway 的 TCP 轉發）：像重啟後晚幾秒才開的 port 轉發。
/// Make `port` Telepy's SSH port (a TCP relay to the gateway), like port publishing that opens a few seconds late.
async fn open_ssh_port(port: u16, gateway: u16) {
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            tokio::spawn(async move {
                if let Ok(mut up) = TcpStream::connect(("127.0.0.1", gateway)).await {
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut up).await;
                }
            });
        }
    });
}

fn remembers_web_port(tmp: &std::path::Path) -> bool {
    std::fs::read_dir(tmp).unwrap().filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().starts_with("telepy-ws-"))
}

/// 伺服器重啟的那幾秒，SSH 的 port 還沒開、網頁 port 已經通，裝置就走了網頁 port。SSH 的 port 一回來，ProxyCommand 與
/// 內建的 client 都會結束網頁 port 的連線、忘掉「網頁 port 走得通」，服務重啟後就走 SSH 的 port。
/// For a few seconds after a server restart the SSH port is still closed while the web port works, so a device takes
/// the web port. Once the SSH port answers, the ProxyCommand and the built-in client both end the web-port connection
/// and forget that the web port worked; the service's next start takes the SSH port.
#[tokio::test]
async fn the_carrier_returns_to_the_ssh_port_once_it_answers_again() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let url = format!("{}/ws/gateway/", lab.ws_base().await);
    let retry = "TELEPY_SSH_PORT_RETRY=1,1,1,1,1,1,1,1,1,1";

    // ProxyCommand（ssh 經 telepy-carrier）。/ As ssh's ProxyCommand.
    let tmp = lab.dir.path().join("back-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let port = common::lab::free_port();
    let a = lab.machine("back-a", &[("ubuntu", &[&lab.service])], false).await;
    let opts = ["-o".to_string(), format!("ProxyCommand=env TMPDIR={} {retry} NO_PROXY= HTTPS_PROXY= https_proxy= ALL_PROXY= {BIN} --tcp 127.0.0.1:{port} {url}", tmp.display())];
    let dev = lab.device_via_port(&alice, "back-a", &a, 1, &opts).await;
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "the SSH port was closed: {}", r.text);
    assert!(remembers_web_port(&tmp));
    open_ssh_port(port, lab.gw_port).await;
    assert!(wait_released(&lab, dev.reverse_port).await, "the carrier left the web port once the SSH port answered");
    assert!(!remembers_web_port(&tmp), "and forgot that the web port worked");
    let again: Vec<String> = ["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"].map(String::from).into_iter().chain(opts.iter().cloned()).collect();
    let _ssh = lab.spawn_tunnel_to(&dev.key, dev.reverse_port, a.port, "back-a", 1, &again).await;
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "tcp", "the next connection takes the SSH port: {}", r.text);

    // 內建的 client：好好斷線、結束碼 1（服務管理器重啟它）。/ The built-in client: a clean disconnect, exit 1.
    let tmp = lab.dir.path().join("back-tmp-builtin");
    std::fs::create_dir_all(&tmp).unwrap();
    let port = common::lab::free_port();
    let host_key = lab.app.state.gateway.host_public_keys()[0].clone();
    let b = lab.machine("back-b", &[("ubuntu", &[&lab.service])], false).await;
    let dev = tunnel_row(&lab, &alice, "back-b", &b).await;
    let args: Vec<String> = ["--identity", &dev.key.path.display().to_string(), "--host-key", &host_key, "--server", &format!("127.0.0.1:{port}"), "--ws", &url, "--forward", &format!("127.0.0.1:{}", b.port)].map(String::from).to_vec();
    let start = |tmp: &std::path::Path| {
        let mut c = tokio::process::Command::new(BIN);
        c.arg("tunnel").args(&args).env("TMPDIR", tmp).env("TELEPY_SSH_PORT_RETRY", "1,1,1,1,1,1,1,1,1,1").env_remove("HTTPS_PROXY").env_remove("https_proxy").env_remove("ALL_PROXY").env_remove("all_proxy");
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        c.spawn().unwrap()
    };
    let mut child = start(&tmp);
    if !wait_forward(&lab, dev.reverse_port).await {
        let _ = child.start_kill();
        panic!("built-in client, web port: no forward; stderr: {}", stderr_of(&mut child).await);
    }
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "{}", r.text);
    open_ssh_port(port, lab.gw_port).await;
    let status = tokio::time::timeout(Duration::from_secs(30), child.wait()).await.expect("the client ends once the SSH port answers").unwrap();
    let err = stderr_of(&mut child).await;
    assert_eq!(status.code(), Some(1), "exit 1 so the service manager restarts it: {err}");
    assert!(err.contains("answers again"), "{err}");
    assert!(wait_released(&lab, dev.reverse_port).await, "the forward was released");
    assert!(!remembers_web_port(&tmp), "the web port is forgotten");
    let mut child = start(&tmp);
    if !wait_forward(&lab, dev.reverse_port).await {
        let _ = child.start_kill();
        panic!("built-in client, back on the SSH port: no forward; stderr: {}", stderr_of(&mut child).await);
    }
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "tcp", "{}", r.text);
    let _ = child.start_kill();
}

/// 筆電那份（`.ssh/telepy-carrier`，網頁安裝指令放的）：走了網頁 port，SSH 的 port 回來也不切斷——編輯器的 session
/// 不會被打斷。同一個執行檔換個地方放就照裝置的規矩走（上面那個測試）。
/// The laptop copy (`.ssh/telepy-carrier`, where the web's install command puts it): on the web port it is not cut when
/// the SSH port comes back, so an editor's session isn't dropped. The same binary elsewhere follows the device's rule
/// (the test above).
#[tokio::test]
async fn a_laptop_copy_stays_on_the_web_port() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let url = format!("{}/ws/gateway/", lab.ws_base().await);
    let retry = "TELEPY_SSH_PORT_RETRY=1,1,1,1,1,1,1,1,1,1";
    let dot_ssh = lab.dir.path().join("laptop-home").join(".ssh");
    std::fs::create_dir_all(&dot_ssh).unwrap();
    let copy = dot_ssh.join("telepy-carrier");
    std::fs::copy(BIN, &copy).unwrap();
    let tmp = lab.dir.path().join("stay-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let port = common::lab::free_port();
    let m = lab.machine("stay-a", &[("ubuntu", &[&lab.service])], false).await;
    let opts = ["-o".to_string(), format!("ProxyCommand=env TMPDIR={} {retry} NO_PROXY= HTTPS_PROXY= https_proxy= ALL_PROXY= {} --tcp 127.0.0.1:{port} {url}", tmp.display(), copy.display())];
    let dev = lab.device_via_port(&alice, "stay-a", &m, 1, &opts).await;
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "the SSH port was closed: {}", r.text);
    open_ssh_port(port, lab.gw_port).await;
    // 裝置那份在這個重試間隔下幾秒內就會切掉；筆電那份 8 秒後還在網頁 port 上。/ A device's copy is cut within seconds here; the laptop's is still on after 8.
    tokio::time::sleep(Duration::from_secs(8)).await;
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&alice.token)).await;
    assert_eq!(transport_of(&r, dev.tunnel_id), "websocket", "still on the web port: {}", r.text);
    assert!(listening(&lab, dev.reverse_port), "the forward was never released");
}

/// 假的 SSH port：送出 banner，`after` 之後關掉（只有結尾，像後端重啟那樣），或一直開著（`None`）。
/// A fake SSH port: a banner, then it closes after `after` (an end and nothing else, like a restarted backend), or stays open (`None`).
async fn fake_ssh_port(after: Option<Duration>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(b"SSH-2.0-lab\r\n").await.unwrap();
        match after {
            Some(after) => tokio::time::sleep(after).await,
            None => {
                let mut rest = Vec::new();
                let _ = s.read_to_end(&mut rest).await;
            }
        }
    });
    port
}

fn on_the_ssh_port(tmp: &std::path::Path, port: u16) -> tokio::process::Child {
    let mut c = tokio::process::Command::new(BIN);
    c.args(["--no-proxy", "--tcp", &format!("127.0.0.1:{port}"), "ws://127.0.0.1:9/ws/gateway/"]).env("TMPDIR", tmp);
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    c.spawn().unwrap()
}

#[tokio::test]
async fn the_carrier_ends_as_soon_as_the_ssh_port_closes_the_connection() {
    let tmp = tempfile::tempdir().unwrap();
    // 伺服器那頭關了，ssh 這頭什麼都沒說（閒置的通道）：carrier 要自己結束，ssh 才知道連線沒了。
    // The server closed and ssh has nothing to say (an idle tunnel): the carrier must end by itself, or ssh never learns the connection is gone.
    let port = fake_ssh_port(Some(Duration::from_millis(300))).await;
    let mut child = on_the_ssh_port(tmp.path(), port);
    let stdin = child.stdin.take();
    let mut out = child.stdout.take().unwrap();
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await.expect("the carrier stayed although the server had closed the connection").unwrap();
    assert!(status.success());
    let mut banner = String::new();
    out.read_to_string(&mut banner).await.unwrap();
    assert_eq!(banner, "SSH-2.0-lab\r\n", "what the server said still reached ssh, then the end");
    drop(stdin);

    // 反過來，ssh 先走：也是很快就結束（伺服器不必先關）。/ The other way round, ssh leaves first: it ends soon as well (the server need not close first).
    let port = fake_ssh_port(None).await;
    let mut child = on_the_ssh_port(tmp.path(), port);
    drop(child.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await.expect("the carrier stayed although ssh had closed its side").unwrap();
    assert!(status.success());
}

