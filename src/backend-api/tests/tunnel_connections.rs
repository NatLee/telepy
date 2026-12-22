//! 連線紀錄與在線率：forward 開一列、斷線關掉、重連再開一列；IP 只給能登入裝置的人；重啟時關掉還開著的；
//! 刪隧道一起刪。
//! Connection history and uptime: a row per forward, closed on release; IPs only for people who can log in;
//! rows left open are closed at startup; deleting the tunnel removes them.
use crate::common;

use std::process::Stdio;
use std::time::Duration;

use common::lab::{free_port, Device, Lab, LabKey};
use common::wait::{self, LIMIT};
use serde_json::Value;
use telepy_server::db;
use tokio::process::{Child, Command};

fn tunnel_ssh(lab: &Lab, key: &LabKey, reverse_port: u16, target_port: u16) -> Child {
    Command::new("ssh")
        .args(["-F", "/dev/null", "-N", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes"])
        .args(["-o", "ExitOnForwardFailure=yes", "-o", "LogLevel=ERROR", "-i"])
        .arg(&key.path)
        .args(["-p", &lab.gw_port.to_string(), "-R", &format!("*:{reverse_port}:127.0.0.1:{target_port}"), "telepy@127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn history(lab: &Lab, token: &str, id: i64) -> Value {
    let r = lab.app.get(&format!("/api/reverse/server/{id}/connections"), Some(token)).await;
    assert!(r.status.is_success(), "connections: {}", r.text);
    r.json
}

#[tokio::test]
async fn connection_history_and_uptime() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await; // owner
    let carol = lab.user("carol").await; // status-only sharee
    let mallory = lab.user("mallory").await;
    let key = lab.keygen("dev-tunnel");
    let port = free_port();
    let t = db::tunnels::create(
        &lab.app.state.db,
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "dev", key: &key.public, reverse_port: port as i64, description: None, default_username_id: None },
    )
    .await
    .unwrap();
    let sshd = lab.machine("dev", &[], false).await;
    let dev = Device { tunnel_id: t.id, name: "dev".into(), reverse_port: port, target: sshd.clone(), key };
    lab.share(&alice, &dev, &carol, "edit", &[]).await;
    assert_eq!(lab.app.get(&format!("/api/reverse/server/{}/connections", t.id), Some(&mallory.token)).await.status.as_u16(), 404);

    // 沒有資料。/ No history yet.
    let h = history(&lab, &alice.token, t.id).await;
    assert!(h["tracked_since"].is_null() && h["uptime"]["h24"].is_null(), "{h}");
    assert_eq!(h["hourly"].as_array().unwrap().len(), 24);
    assert!(h["sessions"].as_array().unwrap().is_empty());

    // 連上：一列、還開著；IP 只給 owner。/ Connected: one open row; the IP only for the owner.
    let status = lab.app.state.status.clone();
    let mut ssh = tunnel_ssh(&lab, &dev.key, port, sshd.port);
    wait::until_async("forward", LIMIT, async || status.listen_ports().is_some_and(|p| p.contains(&port))).await;
    let mut h = Value::Null;
    wait::until_async("session recorded", LIMIT, async || {
        h = history(&lab, &alice.token, t.id).await;
        h["sessions"].as_array().unwrap().len() == 1
    })
    .await;
    let s = &h["sessions"][0];
    assert_eq!(s["ip"], "127.0.0.1", "{h}");
    assert!(s["disconnected_at"].is_null() && s["connected_at"].as_str().unwrap().ends_with('Z'));
    assert!(h["tracked_since"].is_string());
    // 在線率以秒計：等它累積超過一秒。/ Uptime is in whole seconds: let a couple accumulate.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let h = history(&lab, &alice.token, t.id).await;
    let up = h["uptime"]["h24"].as_f64().unwrap_or_else(|| panic!("{h}"));
    assert!(up > 0.9, "connected the whole time it has been tracked: {up}");
    assert!(history(&lab, &carol.token, t.id).await["sessions"][0]["ip"].is_null(), "status-only sharees get no IP");

    // 斷線：關掉；再連：第二列。/ Disconnect closes it; reconnecting opens a second row.
    ssh.kill().await.unwrap();
    wait::until_async("closed", LIMIT, async || history(&lab, &alice.token, t.id).await["sessions"][0]["disconnected_at"].is_string()).await;
    let _ssh = tunnel_ssh(&lab, &dev.key, port, sshd.port);
    wait::until_async("second session", LIMIT, async || history(&lab, &alice.token, t.id).await["sessions"].as_array().unwrap().len() == 2).await;
    let h = history(&lab, &alice.token, t.id).await;
    assert!(h["sessions"][0]["disconnected_at"].is_null(), "newest first, and it is open: {h}");
    assert!(h["sessions"][1]["seconds"].as_i64().unwrap() >= 0);
    // gateway 看到的是內部位址（這裡是 loopback）：裝置回報的公網 IP 記在開著的那一列，舊的那列不動；看不到 IP 的人也看不到它。
    // The peer is internal (loopback here): the device-reported public IP goes on the open row only, and people who
    // get no IP get none of it either.
    assert_eq!(h["sessions"][0]["geo"]["scope"], "loopback", "{h}");
    assert!(h["sessions"][0]["public_ip"].is_null());
    db::tunnel_sessions::set_public_ip(&lab.app.state.db, t.id, "203.0.113.7", "device", None).await.unwrap();
    let h = history(&lab, &alice.token, t.id).await;
    let (open, closed) = (&h["sessions"][0], &h["sessions"][1]);
    assert_eq!((open["ip"].as_str(), open["public_ip"].as_str(), open["public_source"].as_str()), (Some("127.0.0.1"), Some("203.0.113.7"), Some("device")), "{h}");
    assert_eq!(open["public_geo"]["scope"], "public");
    assert!(closed["public_ip"].is_null(), "an earlier connection keeps what it had: {h}");
    let c = history(&lab, &carol.token, t.id).await;
    assert!(c["sessions"][0]["public_ip"].is_null() && c["sessions"][0]["geo"].is_null(), "{c}");

    // 重啟：還開著的關掉。/ Startup closes rows left open.
    assert_eq!(db::tunnel_sessions::close_orphans(&lab.app.state.db).await.unwrap(), 1);
    assert!(history(&lab, &alice.token, t.id).await["sessions"][0]["disconnected_at"].is_string());

    // 刪隧道：紀錄一起刪。/ Deleting the tunnel removes its history.
    let r = lab.app.delete(&format!("/api/reverse/server/keys/{}", t.id), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert!(db::tunnel_sessions::recent(&lab.app.state.db, t.id, 10).await.unwrap().is_empty());
}

/// 一個轉發放掉時（斷線、取消、port 換手）只收它自己那一列（`tunnel_sessions::close` 對 `connected_at`）：同一條通道之後的
/// 重連開的那列不動，不管收尾晚了多少才跑。/ A forward letting go (a disconnect, a cancel, a change of hands) closes only
/// its own row (`tunnel_sessions::close` on `connected_at`): a later reconnect's row of the same tunnel stays open,
/// however late the release runs.
#[tokio::test]
async fn a_late_release_closes_only_its_own_connection() {
    let app = common::spawn().await;
    app.login("alice", "pw").await;
    let db = &app.state.db;
    let alice: i64 = sqlx::query_scalar("SELECT id FROM auth_user WHERE username = 'alice'").fetch_one(&db.read).await.unwrap();
    let key = format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{:0>40} reconnects", 2201);
    let t = db::tunnels::create(db, db::tunnels::NewTunnel { user_id: alice, host_friendly_name: "reconnects", key: &key, reverse_port: 2201, description: None, default_username_id: None }).await.unwrap();
    let at = |secs: i64| telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::seconds(secs));
    let (first, second) = (at(60), at(10));
    db::tunnel_sessions::open(db, t.id, "192.0.2.1", &first).await.unwrap();
    db::tunnel_endpoints::record_connected(db, t.id, "192.0.2.1", &first, "tcp", None).await.unwrap();
    // 裝置重連（`open` 先關掉舊的那列，再開一列），之後舊連線的收尾才跑。/ The device reconnects (`open` closes the old
    // row first), and only then does the old connection's release run.
    db::tunnel_sessions::open(db, t.id, "192.0.2.1", &second).await.unwrap();
    db::tunnel_endpoints::record_connected(db, t.id, "192.0.2.1", &second, "tcp", None).await.unwrap();
    db::tunnel_sessions::close(db, t.id, &first, &at(0)).await.unwrap();
    db::tunnel_endpoints::record_released(db, t.id, &first, &at(0)).await.unwrap();
    let rows = db::tunnel_sessions::recent(db, t.id, 10).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.connected_at == second && r.disconnected_at.is_none()), "the reconnect stays open: {:?}", rows.iter().map(|r| (&r.connected_at, &r.disconnected_at)).collect::<Vec<_>>());
    let last_seen: String = sqlx::query_scalar("SELECT last_seen_at FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(t.id).fetch_one(&db.read).await.unwrap();
    assert_eq!(last_seen, second, "the endpoint row is the reconnect's, untouched by the old release");
    // 重連自己的收尾：它那一列關掉。/ The reconnect's own release closes its row.
    db::tunnel_sessions::close(db, t.id, &second, &at(0)).await.unwrap();
    assert!(db::tunnel_sessions::recent(db, t.id, 10).await.unwrap().iter().all(|r| r.disconnected_at.is_some()));
}

/// 裝置探測的結果只寫在它開始時那一段連線期間（#764）：那一段已經結束、換成下一段，前一段的公網 IP、探測結果都不會落到
/// 下一段上（也不會因此誤報換了 IP）；寫給現在這一段的照常。/ A device probe's results land only on the connection period
/// it started in (#764): once that period ended and the next began, the earlier period's public IP and probe results
/// never land on the next one (nor raise a false IP change); writes for the current period go through.
#[tokio::test]
async fn a_probe_result_lands_only_on_the_period_it_was_made_in() {
    use db::tunnel_endpoints::{self as endpoints, Probed};
    let app = common::spawn().await;
    app.login("alice", "pw").await;
    let db = &app.state.db;
    let alice: i64 = sqlx::query_scalar("SELECT id FROM auth_user WHERE username = 'alice'").fetch_one(&db.read).await.unwrap();
    let key = format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{:0>40} periods", 2401);
    let t = db::tunnels::create(db, db::tunnels::NewTunnel { user_id: alice, host_friendly_name: "periods", key: &key, reverse_port: 2401, description: None, default_username_id: None }).await.unwrap();
    let at = |secs: i64| telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::seconds(secs));
    let (a, b) = (at(60), at(10));
    for period in [&a, &b] {
        db::tunnel_sessions::open(db, t.id, "10.0.0.1", period).await.unwrap();
        endpoints::record_connected(db, t.id, "10.0.0.1", period, "tcp", None).await.unwrap();
    }
    // A 的探測晚到：什麼都不寫。/ Period A's probe arrives late: nothing is written.
    assert_eq!(endpoints::update_public_ip(db, t.id, "198.51.100.1", "device", &at(0), Some(&a)).await.unwrap(), None);
    db::tunnel_sessions::set_public_ip(db, t.id, "198.51.100.1", "device", Some(&a)).await.unwrap();
    endpoints::record_probe(db, t.id, Probed { hostname: Some("old-box"), ..Default::default() }, &at(0), Some(&a)).await.unwrap();
    let (public, hostname): (Option<String>, Option<String>) = sqlx::query_as("SELECT public_ip, hostname FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(t.id).fetch_one(&db.read).await.unwrap();
    assert_eq!((public, hostname), (None, None), "period B's endpoint row took nothing of period A's probe");
    let open = db::tunnel_sessions::recent(db, t.id, 10).await.unwrap().into_iter().find(|r| r.disconnected_at.is_none()).unwrap();
    assert_eq!(open.public_ip, None, "nor did B's history row");
    // B 自己的照常。/ Period B's own go through.
    assert_eq!(endpoints::update_public_ip(db, t.id, "198.51.100.2", "device", &at(0), Some(&b)).await.unwrap(), None, "the first address is no change");
    db::tunnel_sessions::set_public_ip(db, t.id, "198.51.100.2", "device", Some(&b)).await.unwrap();
    endpoints::record_probe(db, t.id, Probed { hostname: Some("new-box"), ..Default::default() }, &at(0), Some(&b)).await.unwrap();
    let (public, hostname): (Option<String>, Option<String>) = sqlx::query_as("SELECT public_ip, hostname FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(t.id).fetch_one(&db.read).await.unwrap();
    assert_eq!((public.as_deref(), hostname.as_deref()), (Some("198.51.100.2"), Some("new-box")));
}

/// 關機時開著的連線期間在行程結束前就收掉、寫進資料庫（#764），重啟後不必猜它們什麼時候結束。/ At shutdown the open
/// connection periods are closed and written before the process ends (#764), so a restart need not guess when they
/// ended.
#[tokio::test]
async fn shutting_down_closes_the_open_periods() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let db = &lab.app.state.db;
    wait::until_async("the connection to be recorded", LIMIT, async || db::tunnel_sessions::recent(db, dev.tunnel_id, 10).await.unwrap().iter().any(|r| r.disconnected_at.is_none())).await;
    assert!(lab.app.state.gateway.close_periods(Duration::from_secs(5)).await, "the records were written");
    let rows = db::tunnel_sessions::recent(db, dev.tunnel_id, 10).await.unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|r| r.disconnected_at.is_some()), "every period is closed by the time it returns");
}
