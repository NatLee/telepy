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
use telepy_server::gateway::Stored;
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
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "dev", key: &key.public, reverse_port: port as i64, description: None },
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
    wait::until_async("forward", LIMIT, async || status.listen_ports().contains(&port)).await;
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
    let gateway = &lab.app.state.gateway;
    let period = gateway.period(telepy_server::ports::Device::of(&t)).expect("connected");
    let probed = db::periods::Probed { public_ip: Some(("203.0.113.7".into(), "device")), ..Default::default() };
    assert_eq!(gateway.store_probe(&period, probed).await, Stored::Yes);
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

/// 一段連線期間的紀錄只由它自己的寫入動到（`db::periods`）：晚到的收尾、探測結果落不到之後的一段；那一段的列不在時探測說
/// 沒寫到，什麼都不留。/ A connection period's records are touched by its own writes only (`db::periods`): a late end or a
/// late probe never lands on a later period, and a probe whose period has no row says so and leaves nothing behind.
#[tokio::test]
async fn a_late_write_touches_only_its_own_period() {
    use db::periods::{self, Opening, Probed};
    let app = common::spawn().await;
    app.login("alice", "pw").await;
    let db = &app.state.db;
    let alice: i64 = sqlx::query_scalar("SELECT id FROM auth_user WHERE username = 'alice'").fetch_one(&db.read).await.unwrap();
    let key = format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{:0>40} periods", 2401);
    let t = db::tunnels::create(db, db::tunnels::NewTunnel { user_id: alice, host_friendly_name: "periods", key: &key, reverse_port: 2401, description: None }).await.unwrap();
    let at = |secs: i64| telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::seconds(secs));
    let (first, second) = (at(60), at(10));
    for period in [&first, &second] {
        periods::open(db, &Opening { tunnel_id: t.id, at: period, ip: "10.0.0.1", public: false, transport: "tcp", tls: None }).await.unwrap();
    }
    let answer = |host: &str, ip: &str| Probed { hostname: Some(host.into()), public_ip: Some((ip.into(), "device")), ..Default::default() };
    let late = periods::probed(db, t.id, &first, &answer("old-box", "198.51.100.1"), &at(0)).await;
    assert!(matches!(late, Err(sqlx::Error::RowNotFound)), "{late:?}");
    periods::close(db, t.id, &first, &at(0)).await.unwrap();
    let endpoint = async || -> (Option<String>, Option<String>, String) {
        sqlx::query_as("SELECT public_ip, hostname, last_seen_at FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(t.id).fetch_one(&db.read).await.unwrap()
    };
    let sessions = async || db::tunnel_sessions::recent(db, t.id, 10).await.unwrap().into_iter().map(|r| (r.connected_at, r.disconnected_at.is_none(), r.public_ip)).collect::<Vec<_>>();
    assert_eq!(endpoint().await, (None, None, second.clone()), "the endpoint row is the second period's, untouched");
    assert_eq!(sessions().await, vec![(second.clone(), true, None), (first.clone(), false, None)]);
    // 第二段自己的照常。/ The second period's own go through.
    // 有回答 = 那時看到過它（行程被砍掉後，這一段收在這個時間）；沒回答不算。/ An answer means it was seen then (a period left open by
    // a killed process is closed at that time); no answer does not.
    let seen = at(5);
    assert_eq!(periods::probed(db, t.id, &second, &answer("new-box", "198.51.100.2"), &seen).await.unwrap(), None, "the first address is no change");
    periods::probed(db, t.id, &second, &Probed { error: Some("timed out".into()), ..Default::default() }, &at(3)).await.unwrap();
    assert_eq!(endpoint().await.2, seen);
    periods::close(db, t.id, &second, &at(0)).await.unwrap();
    let (ip, host, _) = endpoint().await;
    assert_eq!((ip.as_deref(), host.as_deref()), (Some("198.51.100.2"), Some("new-box")));
    assert_eq!(sessions().await, vec![(second, false, Some("198.51.100.2".into())), (first, false, None)]);
}

/// 探測的結果照佇列的順序算：它開始時的那一段已經結束就丟掉，就算沒有下一段（裝置取消了轉發、還沒回來）；資料庫寫不進去時
/// 照實說。/ A probe's result counts in queue order: once the period it started in is over it is dropped, even when no other
/// followed (the device let go and is not back yet); when the database cannot take it, that is what is said.
#[tokio::test]
async fn a_probe_is_stored_only_while_its_period_is_open() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (db, gateway) = (&lab.app.state.db, &lab.app.state.gateway);
    let answer = |host: &str| db::periods::Probed { hostname: Some(host.into()), ..Default::default() };
    let hostname = async || -> Option<String> { sqlx::query_scalar("SELECT hostname FROM telepy_tunnel_endpoint WHERE tunnel_id = ?").bind(dev.tunnel_id).fetch_one(&db.read).await.unwrap() };
    let period = gateway.period(dev.at()).expect("connected");
    assert_eq!(gateway.store_probe(&period, answer("during")).await, Stored::Yes);
    assert_eq!(hostname().await.as_deref(), Some("during"));

    sqlx::query("CREATE TRIGGER no_writes BEFORE UPDATE ON telepy_tunnel_endpoint BEGIN SELECT RAISE(ABORT, 'disk full'); END").execute(&db.write).await.unwrap();
    assert_eq!(gateway.store_probe(&period, answer("lost")).await, Stored::Failed);
    let path = format!("/api/reverse/server/{}/probe", dev.tunnel_id);
    let r = lab.app.post(&path, Some(&alice.token), serde_json::json!({})).await;
    assert_eq!((r.status.as_u16(), r.json["code"].as_str()), (500, Some("not_stored")), "{}", r.text);
    sqlx::query("DROP TRIGGER no_writes").execute(&db.write).await.unwrap();

    lab.disconnect_device(&dev).await;
    assert!(gateway.period(dev.at()).is_none());
    assert_eq!(gateway.store_probe(&period, answer("after")).await, Stored::PeriodEnded);
    assert_eq!(hostname().await.as_deref(), Some("during"), "nothing of a period that is over");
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
