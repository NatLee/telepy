//! 裝置連線池（`ssh::pool`）：同一台、同一個 OS 帳號共用一條 SSH 連線；額度只算 session channel；
//! SFTP 共用一條 channel。用 common::lab 的裝置 sshd 數「握手了幾次」「開過幾條 sftp」「現在開著幾個 session」。
//! Device connection pool: one SSH handshake per (tunnel, OS account), only session channels count, one shared
//! SFTP channel — counted on the device's login log, sftp starts and open sessions.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{Device, Lab, LabUser, MachineOpts};
use common::wait::{self, LIMIT};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use telepy_server::ssh::pool::{superseded, MAX_SESSIONS};
use tokio_tungstenite::{connect_async, tungstenite::Message};

/// 這個 port 給了別條通道：跟寫入資料庫的那幾個函式提交時做的是同一步（不等斷線）。/ The port goes to another tunnel: the very
/// step the functions that write to the DB take as they commit (the disconnects are not waited for).
fn given_away(state: &telepy_server::state::AppState, dev: telepy_server::ports::Device) {
    let next = telepy_server::ports::Device::new(dev.tunnel_id + 1000, dev.port, "ssh-ed25519 another");
    drop(state.publish_destination(Some(dev), Some(next)));
}

/// 又是原來的目的地了，裝置重新連上。/ The same destination again, and the device connects again.
async fn given_back(lab: &Lab, dev: &Device) {
    drop(lab.app.state.publish_destination(None, Some(dev.at())));
    lab.reconnect_device(dev).await;
}

async fn list(lab: &Lab, user: &LabUser, dev: &Device, os_user: &str) -> StatusCode {
    let r = lab.app.get(&format!("/api/sftp/list/{}/{os_user}", dev.tunnel_id), Some(&user.token)).await;
    assert!(r.status != StatusCode::OK || r.text.contains("marker.txt"), "{}", r.text);
    r.status
}

/// 裝置那端關 channel 是非同步的：等它，最多 5 秒（原本的上限）。
/// The device closes channels asynchronously: wait for it, at most 5 s (the limit this file always had).
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn sftp_requests_share_one_connection_and_one_channel_per_account() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("deploy", &[&lab.service])], false).await;
    std::fs::write(boxm.home.join("marker.txt"), b"hi").unwrap();
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    lab.username(&alice, &dev, "deploy").await;
    let pool = &lab.app.state.pool;
    let port = dev.reverse_port as i64;

    // 一個接一個：只握手一次，也只開一條 sftp
    for _ in 0..5 {
        assert_eq!(list(&lab, &alice, &dev, "ubuntu").await, StatusCode::OK);
    }
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 1);
    assert_eq!(pool.connections(port, "ubuntu"), 1);
    assert_eq!(boxm.sftp_starts(), 1);

    // 同時 12 個：還是同一條連線、同一條 sftp channel（以前每個請求一條 channel，超過 8 個就多一條連線）
    let all = futures::future::join_all((0..12).map(|_| list(&lab, &alice, &dev, "ubuntu"))).await;
    assert!(all.iter().all(|s| *s == StatusCode::OK), "{all:?}");
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 1, "{:?}", boxm.logins());
    assert_eq!(boxm.sftp_starts(), 1);
    assert_eq!(pool.sessions(port, "ubuntu"), 1, "the shared channel is one session");

    // 另一個 OS 帳號是另一條連線；第一次就同時來 6 個，也只開一條 sftp
    let all = futures::future::join_all((0..6).map(|_| list(&lab, &alice, &dev, "deploy"))).await;
    assert!(all.iter().all(|s| *s == StatusCode::OK), "{all:?}");
    assert_eq!(boxm.login_count("deploy", &lab.service), 1);
    assert_eq!(boxm.sftp_starts(), 2);

    // 下載用同一條連線（不再登入），但開自己的 sftp channel（列目錄不必排在下載後面），下載完就關。
    // A download reuses the connection (no new login) but opens its own SFTP channel, closed when it ends.
    let (logins, starts) = (boxm.logins().len(), boxm.sftp_starts());
    let r = lab.app.get(&format!("/api/sftp/download/{}/ubuntu?path=marker.txt", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.text, "hi");
    assert_eq!((boxm.logins().len(), boxm.sftp_starts()), (logins, starts + 1));
    wait::until("the download's own channel to close", CLOSE_LIMIT, || pool.sessions(port, "ubuntu") == 1).await;
}

/// 裝置的 MaxSessions 比池子預設的小：開不了 channel 時改開第二條連線，之後那條不再超量借出。
#[tokio::test]
async fn a_device_session_limit_opens_another_connection() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let tight = lab.machine_with("tight", &[("ubuntu", &[&lab.service])], MachineOpts { max_sessions: Some(2), ..Default::default() }).await;
    let dev = lab.device(&alice, "tight", &tight).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);
    let at = dev.at();

    let a = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    let b = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    let c = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    assert_eq!(tight.login_count("ubuntu", &lab.service), 2, "the third channel needed a second connection");
    assert_eq!(state.pool.connections(port, "ubuntu"), 2);
    // 第一條已學到上限 2：第四個走第二條（它還有空位），不再撞牆
    let d = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    assert_eq!(tight.login_count("ubuntu", &lab.service), 2);
    assert_eq!(tight.open_sessions(), 4);
    let r = telepy_server::ssh::exec::run_on(d.1, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ubuntu");
    drop((a, b, c));
}

/// 只開 direct-tcpip 的用途（遠端瀏覽器、遠端桌面、區網跳板）不占 session 額度：8 個分頁照樣塞得進同一條連線。
/// Transport leases (direct-tcpip users) take no session slot.
#[tokio::test]
async fn direct_tcpip_leases_take_no_session_slot() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);
    let at = dev.at();

    let mut transports = Vec::new();
    for _ in 0..10 {
        transports.push(state.pool.acquire(state, at, "ubuntu").await.unwrap());
    }
    let mut sessions = Vec::new();
    for _ in 0..MAX_SESSIONS {
        sessions.push(wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap());
    }
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 1, "{:?}", boxm.logins());
    assert_eq!(state.pool.connections(port, "ubuntu"), 1);
    assert_eq!(state.pool.sessions(port, "ubuntu"), MAX_SESSIONS);
    assert_eq!(boxm.open_sessions(), MAX_SESSIONS);

    // 第九條 session 才需要第二條連線；傳輸 lease 照用現成的
    sessions.push(wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap());
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 2);
    transports.push(state.pool.acquire(state, at, "ubuntu").await.unwrap());
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 2);
}

/// 共用的 sftp channel 關掉了：下一個借的人拿到新的一條；沒人用了就關掉（連線還有人用時也一樣）。
/// A closed shared SFTP channel is replaced on the next borrow; an unused one is closed by the reaper.
#[tokio::test]
async fn a_broken_shared_sftp_channel_is_replaced_and_an_idle_one_closed() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    std::fs::write(boxm.home.join("marker.txt"), b"hi").unwrap();
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);
    let at = dev.at();

    let first = lab.backend_sftp(&dev, "ubuntu").await.unwrap();
    let second = lab.backend_sftp(&dev, "ubuntu").await.unwrap();
    assert_eq!(boxm.sftp_starts(), 1);
    assert_eq!(second.read("marker.txt").await.unwrap(), b"hi");

    first.close().await.unwrap();
    wait::until("the closed channel to look broken", CLOSE_LIMIT, || !second.healthy()).await;
    let third = lab.backend_sftp(&dev, "ubuntu").await.unwrap();
    assert!(third.healthy());
    assert_eq!(third.read("marker.txt").await.unwrap(), b"hi");
    assert_eq!(boxm.sftp_starts(), 2);
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 1, "the connection itself was fine");
    assert_eq!(state.pool.sessions(port, "ubuntu"), 1);
    drop((first, second));

    // 連線還有人用（一個傳輸 lease），共用 sftp 卻沒人用了：reaper 只關 sftp，不關連線
    let hold = state.pool.acquire(state, at, "ubuntu").await.unwrap();
    drop(third);
    assert_eq!(state.pool.reap(Duration::ZERO), 0);
    assert_eq!(state.pool.sessions(port, "ubuntu"), 0);
    wait::until("the device to close every session", CLOSE_LIMIT, || boxm.open_sessions() == 0).await;
    drop(hold);
}

/// 檔案管理拿著的共用 sftp channel 壞了：下一次列目錄自己換一條，不用重開分頁。
/// The file manager renews a broken shared channel on its next listing.
#[tokio::test]
async fn the_file_manager_renews_a_broken_shared_channel() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    std::fs::write(boxm.home.join("marker.txt"), b"hi").unwrap();
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;

    let (mut fm, _) = wait::within("the file manager socket", LIMIT, connect_async(format!("{}/ws/filemanager/", lab.ws_base().await))).await.unwrap();
    let auth = json!({"type": "auth", "token": alice.token, "server_id": dev.tunnel_id.to_string(), "username": "ubuntu"});
    fm.send(Message::Text(auth.to_string().into())).await.unwrap();
    let mut listing = async || -> Value {
        fm.send(Message::Text(json!({"action": "list_files", "payload": {}}).to_string().into())).await.unwrap();
        // 整個回覆一個上限（中間的狀態框不會讓它重算）。/ One limit for the whole reply; status frames don't restart it.
        wait::within("the file manager's listing", LIMIT, async {
            loop {
                match fm.next().await {
                    Some(Ok(Message::Text(t))) => {
                        let v: Value = serde_json::from_str(&t).unwrap();
                        if v.get("type").is_none() {
                            return v;
                        }
                    }
                    Some(Ok(_)) => {}
                    other => panic!("file manager socket ended: {other:?}"),
                }
            }
        })
        .await
    };
    let r = listing().await;
    assert_eq!(r["data"]["status"], "success", "{r}");

    let shared = lab.backend_sftp(&dev, "ubuntu").await.unwrap();
    shared.close().await.unwrap();
    wait::until("the closed channel to look broken", CLOSE_LIMIT, || !shared.healthy()).await;
    let r = listing().await;
    assert_eq!(r["data"]["status"], "success", "{r}");
    assert!(r.to_string().contains("marker.txt"), "{r}");
    assert_eq!(boxm.sftp_starts(), 2);
}

/// 裝置沒有 sftp 子系統：那條 session channel 要關掉，不能留在裝置上占 MaxSessions。
/// A failed sftp start closes its session channel instead of leaving it open on the device.
#[tokio::test]
async fn a_failed_sftp_start_leaves_no_session_on_the_device() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let m = lab.machine_with("nosftp", &[("ubuntu", &[&lab.service])], MachineOpts { shell_without_sftp: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "nosftp", &m).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);

    for _ in 0..3 {
        assert!(lab.backend_sftp(&dev, "ubuntu").await.is_err());
    }
    assert_eq!(state.pool.sessions(port, "ubuntu"), 0);
    wait::until("the device to close the refused channels", CLOSE_LIMIT, || m.open_sessions() == 0).await;
}

/// 裝置斷線重連後池子自動換新連線；閒置的連線會被收掉。
#[tokio::test]
async fn reconnects_after_the_device_drops_and_reaps_idle_connections() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    std::fs::write(boxm.home.join("marker.txt"), b"hi").unwrap();
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let pool = &lab.app.state.pool;
    let port = dev.reverse_port as i64;

    assert_eq!(list(&lab, &alice, &dev, "ubuntu").await, StatusCode::OK);
    lab.reconnect_device(&dev).await;
    assert_eq!(list(&lab, &alice, &dev, "ubuntu").await, StatusCode::OK, "the pool replaces the dead connection");
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 2);

    // 閒置回收（測試用 0 秒門檻）
    assert!(pool.reap(Duration::ZERO) >= 1);
    assert_eq!(pool.connections(port, "ubuntu"), 0);
    assert_eq!(list(&lab, &alice, &dev, "ubuntu").await, StatusCode::OK);
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 3);

    // 正在用的連線不會被收
    let held = lab.backend_sftp(&dev, "ubuntu").await.unwrap();
    assert_eq!(pool.reap(Duration::ZERO), 0);
    assert_eq!(held.read("marker.txt").await.unwrap(), b"hi");
}

/// 測試用的開 channel 期限（正式是 10 / 15 秒）：短到測試不必等，長到忙的機器上正常的開啟也來得及。
/// The open deadlines for these tests (10 / 15 s in production): short enough not to wait, long enough for a busy machine.
const OPEN: Duration = Duration::from_secs(2);

async fn lab_with_short_opens() -> Option<Lab> {
    Lab::start_with(|c| {
        c.device_session_open = OPEN;
        c.device_direct_open = OPEN;
    })
    .await
}

/// 裝置的傳輸活著，卻不回答開 session 的請求：在期限內回「沒回答」（不是永遠等），額度還回去，那條連線退休；
/// 下一個請求換新的連線就能用；手上的 session 不受影響，最後一個人放手時退休的連線才斷。
/// A device that never answers a session open: the typed error comes within the deadline, the slot goes back, the
/// connection retires; the next request works on a new connection; the holder already on it keeps working, and the
/// retired connection is disconnected once that last holder lets go.
#[tokio::test]
async fn an_unanswered_session_open_fails_in_time_and_retires_the_connection() {
    let Some(lab) = lab_with_short_opens().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);
    let at = dev.at();

    let holder = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    boxm.hold_session_opens(1);
    let started = std::time::Instant::now();
    let err = wait::within("the unanswered open to fail", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.err().expect("an unanswered open fails");
    assert!(telepy_server::ssh::open::unanswered(&err), "{err:#}");
    assert!(started.elapsed() >= OPEN, "it waited for the deadline, {:?}", started.elapsed());
    assert_eq!(boxm.held_opens(), 1, "the request reached the device");
    assert_eq!(state.pool.sessions(port, "ubuntu"), 1, "only the holder's slot is taken");
    assert_eq!(state.pool.retired(port, "ubuntu"), 1);
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 1);

    // 下一個請求：新的連線（第二次登入），能用。/ The next request: a new connection (a second login) that works.
    let next = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 2, "a retired connection lends nothing");
    let r = telepy_server::ssh::exec::run_on(next.1, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ubuntu");
    // 傳輸 lease 也不借退休的那條。/ No transport lease on the retired one either.
    let _transport = state.pool.acquire(state, at, "ubuntu").await.unwrap();
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 2);

    // 退休的連線上原本的 session 照用。/ The holder on the retired connection still works.
    let r = telepy_server::ssh::exec::run_on(holder.1, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ubuntu");
    assert_eq!(boxm.dropped_connections(), 0, "kept while it has a holder");
    drop(holder.0);
    wait::until("the retired connection to be disconnected", LIMIT, || boxm.dropped_connections() == 1).await;
    wait::until("the pool to let the retired connection go", LIMIT, || state.pool.retired(port, "ubuntu") == 0).await;
    assert_eq!(state.pool.connections(port, "ubuntu"), 1);
}

/// 逾時之後裝置才確認：那條晚到的 channel 占著裝置一個名額，同一條連線上別人的 session 不受影響；連線退休，最後一個人
/// 放手時斷線，裝置上的名額跟著回來。
/// The device confirms after the deadline: the late channel holds a slot on the device and a sibling session on the
/// same connection keeps working; the retired connection goes when the sibling lets go, and the slot with it.
#[tokio::test]
async fn a_late_confirmation_breaks_no_sibling_and_is_cleaned_up() {
    let Some(lab) = lab_with_short_opens().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);
    let at = dev.at();

    let (sibling, channel) = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.unwrap();
    boxm.hold_session_opens(1);
    let err = wait::within("the unanswered open to fail", LIMIT, state.pool.session_channel(state, at, "ubuntu")).await.err().expect("an unanswered open fails");
    assert!(telepy_server::ssh::open::unanswered(&err), "{err:#}");

    boxm.release_held();
    wait::until("the late confirmation to count on the device", LIMIT, || boxm.open_sessions() == 2).await;
    let r = telepy_server::ssh::exec::run_on(channel, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ubuntu", "the sibling still works");
    assert_eq!(state.pool.retired(port, "ubuntu"), 1);

    drop(sibling);
    wait::until("the retired connection to be disconnected", LIMIT, || boxm.dropped_connections() == 1).await;
    wait::until("the device to free every session", LIMIT, || boxm.open_sessions() == 0).await;
}

/// 兩個檔案管理同時要共用 SFTP：第一個開 session 沒人回答（握著 `opening_sftp`），第二個排在後面；第一個在期限內失敗，
/// 第二個拿到一條新連線上的、能用的 SFTP。
/// Two callers want the shared SFTP at once: the first one's open goes unanswered while it holds `opening_sftp`; it
/// fails within the deadline and the queued second one gets a working channel on a new connection.
#[tokio::test]
async fn a_stalled_shared_sftp_open_does_not_block_the_next_caller() {
    let Some(lab) = lab_with_short_opens().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    std::fs::write(boxm.home.join("marker.txt"), b"hi").unwrap();
    let dev = lab.device(&alice, "box", &boxm).await;

    boxm.hold_session_opens(1);
    let (first, second) = wait::within("both SFTP callers", LIMIT, futures::future::join(lab.backend_sftp(&dev, "ubuntu"), lab.backend_sftp(&dev, "ubuntu"))).await;
    let err = first.err().expect("the stalled open fails");
    assert!(telepy_server::ssh::open::unanswered(&err), "{err:#}");
    let second = second.unwrap();
    assert_eq!(second.read("marker.txt").await.unwrap(), b"hi");
    assert_eq!(boxm.held_opens(), 1);
    assert_eq!(boxm.login_count("ubuntu", &lab.service), 2, "the replacement is on a new connection");
    assert_eq!(boxm.sftp_starts(), 1);
}

/// direct-tcpip 沒人回答：期限內回「沒回答」（direct-tcpip 的目標本來就可能慢，連線不退休）。
/// An unanswered direct-tcpip open fails within its deadline (a slow target is normal there: no retirement).
#[tokio::test]
async fn an_unanswered_direct_tcpip_open_fails_in_time() {
    let Some(lab) = lab_with_short_opens().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], true).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (&lab.app.state, dev.reverse_port as i64);
    let at = dev.at();

    let lease = state.pool.acquire(state, at, "ubuntu").await.unwrap();
    boxm.hold_direct_opens(1);
    let err = wait::within("the unanswered direct-tcpip open to fail", LIMIT, lease.direct_tcpip("127.0.0.1", 9, "127.0.0.1", 0)).await.err().expect("an unanswered open fails");
    assert!(matches!(err, telepy_server::ssh::open::OpenError::Unanswered(u) if u.kind == telepy_server::ssh::open::Kind::DirectTcpip && u.after == OPEN), "{err}");
    assert_eq!(boxm.held_direct_opens(), 1);
    assert_eq!(state.pool.retired(port, "ubuntu"), 0);
    boxm.release_held();
}

/// 終端機與檔案管理：裝置沒回答開 session 的請求 → 自己的關閉碼 4019（不是「裝置離線」的 4005）；再開一次就好了。
/// Terminal and file manager: an unanswered session open closes with its own 4019 (not the offline 4005); a retry works.
#[tokio::test]
async fn the_terminal_and_file_manager_say_the_device_did_not_answer() {
    let Some(lab) = lab_with_short_opens().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let code = telepy_server::ssh::open::CLOSE_CODE;

    boxm.hold_session_opens(1);
    assert_eq!(lab.terminal(&alice, &dev, "ubuntu").await.err(), Some(code));
    assert!(lab.terminal(&alice, &dev, "ubuntu").await.is_ok(), "a retry gets a new connection");

    boxm.hold_session_opens(1);
    let (mut fm, _) = wait::within("the file manager socket", LIMIT, connect_async(format!("{}/ws/filemanager/", lab.ws_base().await))).await.unwrap();
    let auth = json!({"type": "auth", "token": alice.token, "server_id": dev.tunnel_id.to_string(), "username": "ubuntu"});
    fm.send(Message::Text(auth.to_string().into())).await.unwrap();
    let closed = wait::within("the file manager to close", LIMIT, async {
        loop {
            match fm.next().await {
                Some(Ok(Message::Close(f))) => return f.map(|f| u16::from(f.code)),
                Some(Ok(_)) => {}
                other => panic!("file manager socket ended without a close frame: {other:?}"),
            }
        }
    })
    .await;
    assert_eq!(closed, Some(code));
}

/// 裝置剛斷（通道還沒被發現斷掉）時每次握手都要等很久才失敗：排在同一次握手後面的人拿同一個結果，不必各等一次；
/// 之後才來的人照常再握一次（失敗不會一直黏著）。帳號 `ops` 沒登記在 Telepy，背景的探測不會來湊熱鬧。
/// While a device has just dropped (before its tunnel is noticed) every handshake takes long to fail: callers queued
/// behind one handshake share its result instead of each waiting out another; a later caller tries again (the failure
/// is not sticky). The account `ops` is not registered in Telepy, so no background probe joins in.
#[tokio::test]
async fn callers_queued_behind_a_failing_handshake_share_its_failure() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let state = &lab.app.state;
    let at = dev.at();
    boxm.set_slow_login("ops", 2);

    let before = state.pool.connect_attempts();
    let calls = (0..3).map(|_| state.pool.session_channel(state, at, "ops"));
    let results = wait::within("three queued callers", LIMIT, futures::future::join_all(calls)).await;
    assert!(results.iter().all(|r| r.is_err()), "the device rejects ops after a stall");
    assert_eq!(state.pool.connect_attempts() - before, 1, "one handshake for all three");

    let again = wait::within("a later caller", LIMIT, state.pool.session_channel(state, at, "ops")).await;
    assert!(again.is_err());
    assert_eq!(state.pool.connect_attempts() - before, 2, "a later caller tries again");
}

/// 開 session 開到一半，外面把整個請求丟掉（例如它自己的期限到了）：那條連線一樣退休，因為裝置晚到的確認沒人收。
/// 手上已有的 session 照用，最後一個人放手才斷。
/// A session open dropped midway (an outer deadline, say) retires its connection just the same, since nobody takes
/// the device's late confirmation; the holder already on it keeps working until it lets go.
#[tokio::test]
async fn a_session_open_dropped_midway_retires_the_connection() {
    // 正常的 10 秒期限：取消一定比逾時先到，測到的是取消那條路。/ The normal 10 s deadline: the cancel surely comes first.
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (lab.app.state.clone(), dev.reverse_port as i64);
    let at = dev.at();

    let holder = wait::within("a pooled session channel", LIMIT, state.pool.session_channel(&state, at, "ubuntu")).await.unwrap();
    boxm.hold_session_opens(1);
    let pending = tokio::spawn({
        let state = state.clone();
        async move { state.pool.session_channel(&state, at, "ubuntu").await.map(|_| ()) }
    });
    wait::until("the open to reach the device", LIMIT, || boxm.held_opens() == 1).await;
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    assert_eq!(state.pool.retired(port, "ubuntu"), 1, "dropped midway = retired");
    assert_eq!(state.pool.sessions(port, "ubuntu"), 1, "only the holder's slot is taken");

    let r = telepy_server::ssh::exec::run_on(holder.1, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ubuntu", "the holder still works");
    drop(holder.0);
    wait::until("the retired connection to be disconnected", LIMIT, || boxm.dropped_connections() == 1).await;
}

/// 握手很慢才失敗（裝置多半斷了）：錯誤標成「很慢」（檔案管理、終端機的登入 shell 探測據此直接說離線，不必再等一次
/// 握手）；之後才來的人照常再握一次，裝置可能剛回來。
/// A handshake that failed slowly (the device most likely dropped) is marked slow (the file manager and the
/// terminal's login-shell probe then report offline without waiting out another handshake); a later caller still
/// tries again, since the device may just have come back.
#[tokio::test]
async fn a_slow_connect_failure_is_marked_and_a_later_caller_tries_again() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let state = &lab.app.state;
    let at = dev.at();
    boxm.set_slow_login("ops", 11);
    let slow = Duration::from_secs(40);

    let before = state.pool.connect_attempts();
    let probe = wait::within("a slow failing login-shell probe", slow, state.pool.probe_login_shell(state, at, "ops")).await.err().unwrap();
    assert!(telepy_server::ssh::pool::slow_connect_failure(&probe), "{probe:#}");
    assert_eq!(state.pool.connect_attempts() - before, 1);
    // 裝置回來了：慢登入只套用到一個不存在的帳號。/ The device is back: the slow login now names a nonexistent account.
    boxm.set_slow_login("nobody", 0);
    let r = wait::within("a later caller", LIMIT, state.pool.session_channel(state, at, "ops")).await;
    assert!(r.is_ok(), "a later caller handshakes again and gets in: {:?}", r.err());
    assert_eq!(state.pool.connect_attempts() - before, 2);
}

/// port 換了主人：舊主人留下的轉發（就算是擁有者用個人金鑰開的）與池裡的連線都不能留著（#734）。不然下一條拿到這個 port 的
/// 通道，它的連線會接到舊的機器上。/ A port that changes hands keeps no forward of its old owner (even one opened with the
/// owner's personal key) and no pooled connection (#734): otherwise the next tunnel given that port would have its
/// sessions connected to the old machine.
#[tokio::test]
async fn a_port_that_changes_hands_keeps_no_forward_or_connection_of_its_old_owner() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("old-owner", &[("root", &[&lab.service])], false).await;
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let key = lab.keygen("old-owner-tunnel");
    let r = lab.app.post("/api/reverse/server/keys", Some(&alice.token), json!({"host_friendly_name": "old-owner", "key": key.public, "reverse_port": port})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let id = r.json["id"].as_i64().unwrap();
    boxm.trust_telepy(&telepy_server::ssh::tunnel_keys::ensure(&lab.app.state, id).await.unwrap());
    let r = lab.app.post("/api/reverse/server/usernames", Some(&alice.token), json!({"reverse_server": id, "username": "root"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    // 擁有者用自己的個人金鑰開這個 port 的轉發（不是通道金鑰）。/ The owner opens this port's forward with a personal key
    // (not the tunnel key).
    let no_pin = ["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"].map(String::from);
    let _forward = lab.spawn_tunnel_to(&alice.key, port, boxm.port, "old-owner", lab.gw_port, &no_pin).await;
    let dev = Device { tunnel_id: id, name: "old-owner".into(), reverse_port: port, target: boxm.clone(), key };
    assert_eq!(lab.backend_exec(&dev, "root", "whoami").await.unwrap(), "root");
    let state = &lab.app.state;
    // 池裡借一條（像 SFTP、金鑰同步那樣）。/ A pooled connection, as SFTP and the key sync use.
    drop(state.pool.session_channel(state, dev.at(), "root").await.unwrap());
    assert_eq!(state.pool.connections(i64::from(port), "root"), 1);
    assert!(state.gateway.forward_conn(port).is_some());

    let r = lab.app.delete(&format!("/api/reverse/server/keys/{id}?remove_device_keys=false&remove_service=false"), Some(&alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    wait::until("the port to keep nothing of its old owner", LIMIT, || state.gateway.forward_conn(port).is_none() && state.pool.connections(i64::from(port), "root") == 0).await;
}

/// 握手進行到一半時 port 換了主人：握手完成的那條連線屬於舊主人，不進池（#734）。不然它會被下一個主人的請求借走。
/// The port changes hands half way through a handshake: the connection it yields belongs to the old owner and is not
/// pooled (#734); otherwise the next owner's requests would lease it.
#[tokio::test]
async fn a_handshake_finishing_after_its_port_changed_hands_is_not_pooled() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("midway", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "midway", &boxm).await;
    lab.username(&alice, &dev, "pi").await;
    let state = lab.app.state.clone();
    let port = i64::from(dev.reverse_port);
    let at = dev.at();
    boxm.set_slow_accept("pi", 2);
    let handshake = {
        let state = state.clone();
        tokio::spawn(async move { state.pool.session_channel(&state, at, "pi").await.map(|_| ()) })
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    given_away(&state, at);
    let r = handshake.await.unwrap();
    let err = r.expect_err("the old owner's connection must not be lent");
    assert!(superseded(&err), "{err:#}");
    assert_eq!(state.pool.connections(port, "pi"), 0, "nothing pooled");
    // 之後的請求重新握手，照常。/ A later request shakes hands afresh, as usual.
    std::fs::remove_file(boxm.home.join(".lab-slow-accepts")).unwrap();
    given_back(&lab, &dev).await;
    assert!(state.pool.session_channel(&state, at, "pi").await.is_ok());
}

/// 帶頭握手的人被自己的期限取消（區網檔案的 25 秒那種），而且已經握了超過 10 秒（以前「放棄 = 失敗」的界線）：握手是
/// 連線池自己的 task 在跑，照樣做完，排在後面的終端機與檔案管理拿到這條連線，不會被告知「失敗」，也不會再握一次。
/// The caller that started a handshake is cancelled by its own deadline (like LAN files' 25 s), after more than 10 s
/// (the old "given up = failed" boundary): the handshake runs in a pool task and finishes anyway, and the terminal and
/// file managers queued behind it get that connection — no false failure, no second handshake.
#[tokio::test]
async fn a_cancelled_leader_leaves_its_handshake_to_the_callers_queued_behind_it() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (lab.app.state.clone(), dev.reverse_port as i64);
    let at = dev.at();
    let before = state.pool.connect_attempts();
    boxm.hold_next_login("ops");

    let leader = tokio::spawn({
        let state = state.clone();
        async move { state.pool.acquire(&state, at, "ops").await.map(drop) }
    });
    wait::until("the leader's login to reach the device", LIMIT, || boxm.held_logins() == 1).await;
    // 從看到登入停住那一刻算（握手至少已經跑了這麼久）。/ Counted from the login seen held (the handshake ran at least this long).
    let held_at = tokio::time::Instant::now();
    // 一個 session（終端機）與兩個共用 SFTP（檔案管理）排進隊伍（各 poll 一次 = 已經在等）。
    // A session caller (terminal) and two shared-SFTP callers (file managers) join the queue (one poll each = waiting).
    let session = state.pool.session_channel(&state, at, "ops");
    let sftp_a = state.pool.sftp(&state, at, "ops");
    let sftp_b = state.pool.sftp(&state, at, "ops");
    tokio::pin!(session, sftp_a, sftp_b);
    assert!(futures::poll!(&mut session).is_pending());
    assert!(futures::poll!(&mut sftp_a).is_pending());
    assert!(futures::poll!(&mut sftp_b).is_pending());

    // 等的是時間本身：過了舊的 10 秒界線才取消。/ Time itself is the subject: cancel past the old 10 s boundary.
    tokio::time::sleep_until(held_at + Duration::from_secs(11)).await;
    leader.abort();
    assert!(leader.await.unwrap_err().is_cancelled());
    boxm.release_login();

    let (lease, channel) = wait::within("the queued session caller", LIMIT, session).await.expect("the follower gets the handshake its leader left");
    let r = telepy_server::ssh::exec::run_on(channel, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ops");
    let (a, b) = wait::within("the queued SFTP callers", LIMIT, futures::future::join(sftp_a, sftp_b)).await;
    let (_a, _b) = (a.unwrap(), b.unwrap());
    assert_eq!(state.pool.connect_attempts() - before, 1, "one handshake, not one per caller");
    assert_eq!(boxm.login_count("ops", &lab.service), 1);
    assert_eq!(state.pool.connections(port, "ops"), 1);
    assert_eq!(boxm.sftp_starts(), 1, "one shared SFTP channel");
    drop(lease);
}

/// 帶頭的人走了，握手真的失敗：排在後面的人拿同一個（有型別的）失敗；之後才來的人重新握手，成功。
/// The leader left and the handshake actually fails: the callers queued behind it share that typed failure; a later
/// caller handshakes afresh and gets in.
#[tokio::test]
async fn an_actual_failure_after_the_leader_left_is_shared_and_a_later_caller_starts_afresh() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let state = lab.app.state.clone();
    let at = dev.at();
    boxm.set_slow_login("ops", 3);
    let before = state.pool.connect_attempts();

    let leader = tokio::spawn({
        let state = state.clone();
        async move { state.pool.acquire(&state, at, "ops").await.map(drop) }
    });
    wait::until("the leader's handshake to start", LIMIT, || state.pool.connect_attempts() - before == 1).await;
    let first = state.pool.session_channel(&state, at, "ops");
    let second = state.pool.session_channel(&state, at, "ops");
    tokio::pin!(first, second);
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    leader.abort();
    assert!(leader.await.unwrap_err().is_cancelled());

    let (a, b) = wait::within("the queued callers", LIMIT, futures::future::join(first, second)).await;
    let (a, b) = (a.err().expect("the device refuses ops"), b.err().expect("the device refuses ops"));
    assert!(telepy_server::ssh::pool::connect_failed(&a) && telepy_server::ssh::pool::connect_failed(&b), "{a:#} / {b:#}");
    assert_eq!(format!("{a:#}"), format!("{b:#}"), "the same failure");
    assert_eq!(state.pool.connect_attempts() - before, 1, "the queued callers took the leader's failure");

    // 裝置回來了：慢登入只套用到一個不存在的帳號。/ The device is back: the slow login now names a nonexistent account.
    boxm.set_slow_login("nobody", 0);
    let r = wait::within("a later caller", LIMIT, state.pool.session_channel(&state, at, "ops")).await;
    assert!(r.is_ok(), "a later caller handshakes afresh: {:?}", r.err());
    assert_eq!(state.pool.connect_attempts() - before, 2);
}

/// 每個呼叫端都走了，握手還在跑：做完的連線沒人借地放進池裡（握手期間 reaper 不會把 slot 收掉），閒置照常被收。
/// Every caller left while the handshake ran: the connection lands in the pool unleased (the reaper does not remove the
/// slot meanwhile) and is reaped as an idle one.
#[tokio::test]
async fn a_handshake_nobody_waits_for_lands_in_the_pool_unleased_and_is_reaped() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (lab.app.state.clone(), dev.reverse_port as i64);
    let at = dev.at();
    let before = state.pool.connect_attempts();
    boxm.hold_next_login("ops");

    let leader = tokio::spawn({
        let state = state.clone();
        async move { state.pool.acquire(&state, at, "ops").await.map(drop) }
    });
    wait::until("the leader's login to reach the device", LIMIT, || boxm.held_logins() == 1).await;
    let follower = state.pool.session_channel(&state, at, "ops");
    {
        tokio::pin!(follower);
        assert!(futures::poll!(&mut follower).is_pending());
    }
    leader.abort();
    assert!(leader.await.unwrap_err().is_cancelled());
    assert_eq!(state.pool.reap(Duration::ZERO), 0, "nothing to reap during the handshake");

    boxm.release_login();
    wait::until("the handshake to land in the pool", LIMIT, || state.pool.connections(port, "ops") == 1).await;
    assert_eq!(state.pool.sessions(port, "ops"), 0);
    assert_eq!(state.pool.connect_attempts() - before, 1);
    assert_eq!(boxm.login_count("ops", &lab.service), 1);
    // 發布到把（送不出去的）lease 還回去之間很短；之後沒人拿著，閒置 0 秒就收。
    // Between publishing and returning the undelivered lease is brief; then nobody holds it and an idle limit of 0 reaps it.
    wait::until("the unleased connection to be reaped", LIMIT, || state.pool.reap(Duration::ZERO) == 1).await;
    assert_eq!(state.pool.connections(port, "ops"), 0);
    wait::until("the reaped connection to be disconnected", LIMIT, || boxm.dropped_connections() == 1).await;
}

/// 握手期間這個 port 換了主人（`crate::ports`）：握手的結果作廢，連好的那條斷掉、不放進池裡，帶頭的與排隊的人都拿錯誤
/// （不會拿到新主人的連線）；之後才來的人重新握手。/ The port changes hands during a handshake: its outcome is void,
/// the new connection is disconnected and never pooled, the leader and the queued caller get an error (never the new
/// owner's connection); a later caller handshakes afresh.
#[tokio::test]
async fn a_port_that_changes_hands_during_a_handshake_voids_it() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (lab.app.state.clone(), dev.reverse_port as i64);
    let at = dev.at();
    let before = state.pool.connect_attempts();
    boxm.hold_next_login("ops");

    let leader = tokio::spawn({
        let state = state.clone();
        async move { state.pool.acquire(&state, at, "ops").await.map(drop) }
    });
    wait::until("the leader's login to reach the device", LIMIT, || boxm.held_logins() == 1).await;
    let follower = state.pool.session_channel(&state, at, "ops");
    tokio::pin!(follower);
    assert!(futures::poll!(&mut follower).is_pending());

    // 登入一直卡著：拿到錯誤是因為握手被取消，不是等它跑完才發現。/ The login stays stalled: the error comes from cancelling the
    // handshake, not from finding out once it finished.
    given_away(&state, at);
    let leader = wait::within("the leader", LIMIT, leader).await.unwrap().err().expect("a void handshake is not handed out");
    assert!(superseded(&leader), "{leader:#}");
    let follower = wait::within("the queued caller", LIMIT, follower).await.err().expect("a caller queued before the change is not given a connection after it");
    assert!(superseded(&follower), "{follower:#}");
    boxm.release_login();
    wait::until("the void connection to be disconnected", LIMIT, || boxm.dropped_connections() == 1).await;
    assert_eq!(state.pool.connections(port, "ops"), 0, "never pooled");

    given_back(&lab, &dev).await;
    let (_lease, channel) = wait::within("a later caller", LIMIT, state.pool.session_channel(&state, at, "ops")).await.expect("a later caller handshakes afresh");
    let r = telepy_server::ssh::exec::run_on(channel, "whoami", Duration::from_secs(5), 1024).await.unwrap();
    assert_eq!(r.stdout.text.trim(), "ops");
    assert_eq!(state.pool.connect_attempts() - before, 2);
    assert_eq!(boxm.login_count("ops", &lab.service), 2);
}

/// 換主人的時候排在 `opening_sftp` 後面的 SFTP 呼叫端、排在握手後面的大量傳輸：世代是進入連線池時拿的，帶著它排隊，所以
/// 都拿到 Superseded，不會轉頭連到新主人（以前第二個人在第一個人的握手作廢之後，自己再握一次、連上新機器）；大量傳輸也不
/// 退回共用那條。/ An SFTP caller queued on `opening_sftp` and a bulk transfer queued on the handshake when the port
/// changes hands: the generation taken at entry travels with them, so both get Superseded, never a connection to the
/// new owner (the second caller used to handshake again once the first one's was void, onto the new machine); the bulk
/// transfer does not fall back to the shared channel either.
#[tokio::test]
async fn callers_queued_when_a_port_changes_hands_get_superseded_and_no_connection() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (lab.app.state.clone(), dev.reverse_port as i64);
    let at = dev.at();
    let before = state.pool.connect_attempts();
    boxm.hold_next_login("ops");

    // 第一個 SFTP 拿著 `opening_sftp`、帶頭握手；第二個排在 `opening_sftp` 後面；大量傳輸排在握手後面。
    // The first SFTP caller holds `opening_sftp` and leads the handshake; the second queues on `opening_sftp`; the bulk
    // transfer queues on the handshake.
    let first = state.pool.sftp(&state, at, "ops");
    tokio::pin!(first);
    assert!(futures::poll!(&mut first).is_pending());
    wait::until("the first caller's login to reach the device", LIMIT, || boxm.held_logins() == 1).await;
    let second = state.pool.sftp(&state, at, "ops");
    let bulk = state.pool.bulk_sftp(&state, at, "ops");
    tokio::pin!(second, bulk);
    assert!(futures::poll!(&mut second).is_pending());
    assert!(futures::poll!(&mut bulk).is_pending());

    given_away(&state, at);
    boxm.release_login();
    let (first, second, bulk) = wait::within("the queued callers", LIMIT, futures::future::join3(first, second, bulk)).await;
    for (who, r) in [("first", first.map(drop)), ("second", second.map(drop)), ("bulk", bulk.map(drop))] {
        let e = r.err().unwrap_or_else(|| panic!("{who}: no connection across the change"));
        assert!(superseded(&e), "{who}: {e:#}");
    }
    assert_eq!(state.pool.connect_attempts() - before, 1, "nobody handshook again for the new owner");
    assert_eq!(boxm.login_count("ops", &lab.service), 1, "only the voided login");
    assert_eq!((state.pool.connections(port, "ops"), state.pool.sessions(port, "ops")), (0, 0), "no lease taken");
}

/// 終端機的登入 shell 探測遇上換主人：回 Superseded（終端機據此關 4005），不會再握一次手。
/// The terminal's login-shell probe meeting a change of owner: Superseded (the terminal closes 4005 on it), no second
/// handshake.
#[tokio::test]
async fn a_superseded_terminal_probe_does_not_handshake_again() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let state = lab.app.state.clone();
    let at = dev.at();
    let before = state.pool.connect_attempts();
    boxm.hold_next_login("ops");

    let probe = state.pool.probe_login_shell(&state, at, "ops");
    tokio::pin!(probe);
    assert!(futures::poll!(&mut probe).is_pending());
    wait::until("the probe's login to reach the device", LIMIT, || boxm.held_logins() == 1).await;
    given_away(&state, at);
    boxm.release_login();
    let e = wait::within("the probe", LIMIT, probe).await.err().expect("Superseded reaches the terminal");
    assert!(superseded(&e), "{e:#}");
    assert_eq!(state.pool.connect_attempts() - before, 1, "no second handshake");
}

/// 帶頭的人在 lease 交付前後被丟掉（session lease 已經算進去、future 沒再被 poll）：額度還回去，連線沒人借、照常被收。
/// The leader dropped around delivery (its session lease already counted, its future never polled again): the slot
/// goes back, and the connection, unleased, is reaped.
#[tokio::test]
async fn a_lease_never_collected_goes_back_and_the_connection_is_reaped() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("ops", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let (state, port) = (lab.app.state.clone(), dev.reverse_port as i64);
    let at = dev.at();
    boxm.hold_next_login("ops");

    let leader = state.pool.session_channel(&state, at, "ops");
    {
        let mut leader = Box::pin(leader);
        assert!(futures::poll!(&mut leader).is_pending());
        wait::until("the leader's login to reach the device", LIMIT, || boxm.held_logins() == 1).await;
        boxm.release_login();
        wait::until("the session lease to be counted", LIMIT, || state.pool.sessions(port, "ops") == 1).await;
    }
    wait::until("the undelivered lease to go back", LIMIT, || state.pool.sessions(port, "ops") == 0).await;
    assert_eq!(state.pool.connections(port, "ops"), 1);
    wait::until("the unleased connection to be reaped", LIMIT, || state.pool.reap(Duration::ZERO) == 1).await;
    wait::until("the reaped connection to be disconnected", LIMIT, || boxm.dropped_connections() == 1).await;
}

/// 一個 port 換了主人之後，拿著舊通道（id + 舊的 port）的請求，不管從哪條路進來，都到不了新主人的機器：連線池、直接握手、
/// gateway 的通道一律是 `Superseded`；同一個帳號名稱在新主人那邊照常（#734）。這是用通道身分當 key 的意義：舊通道的工作
/// 重試、退回別的路，也只會找舊通道。
/// Once a port changes hands, a request holding the old tunnel (its id and the old port) cannot reach the new owner's
/// machine by any way in: the pool, a direct handshake and the gateway's channel are all `Superseded`, while the same
/// account name works on the new owner's side (#734). That is what keying by the tunnel buys: a retry or a fallback of
/// the old tunnel's work only ever looks for the old tunnel.
#[tokio::test]
async fn a_request_holding_the_old_tunnel_never_reaches_the_ports_next_owner() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let shell = || MachineOpts { shell: true, ..Default::default() };
    let old_box = lab.machine_with("old-box", &[("pi", &[&lab.service])], shell()).await;
    let new_box = lab.machine_with("new-box", &[("pi", &[&lab.service])], shell()).await;
    let a = lab.device(&alice, "old-box", &old_box).await;
    lab.username(&alice, &a, "pi").await;
    let state = &lab.app.state;
    let stale = a.at();
    let home = |dev: telepy_server::ports::Device| async move {
        let (_lease, ch) = state.pool.session_channel(state, dev, "pi").await?;
        let r = telepy_server::ssh::exec::run_on(ch, "echo $HOME", Duration::from_secs(10), 4096).await?;
        anyhow::Ok(r.stdout.text.trim().to_string())
    };
    let old_home = home(stale).await.unwrap();
    let held = state.pool.acquire(state, stale, "pi").await.unwrap();

    // A 換到別的號碼，B 拿到 A 原本的 port，同一個帳號名稱。/ A moves to another number; B takes A's old port, same account name.
    let elsewhere = std::iter::repeat_with(common::lab::free_port).find(|p| *p != a.reverse_port).unwrap();
    let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", a.tunnel_id), Some(&alice.token), json!({"reverse_port": elsewhere})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let b = lab.device_at(&alice, "new-box", &new_box, a.reverse_port).await;
    lab.username(&alice, &b, "pi").await;
    let new_home = wait::within("the new owner to answer", LIMIT, home(b.at())).await.unwrap();
    assert_ne!(new_home, old_home, "B is another machine");

    let superseded = |r: anyhow::Result<()>, what: &str| {
        let e = r.expect_err(what);
        assert!(telepy_server::ssh::pool::superseded(&e), "{what}: {e:#}");
    };
    superseded(state.pool.session_channel(state, stale, "pi").await.map(drop), "a pooled session for the old tunnel");
    superseded(state.pool.acquire(state, stale, "pi").await.map(drop), "a pooled transport for the old tunnel");
    superseded(state.pool.sftp(state, stale, "pi").await.map(drop), "the shared SFTP for the old tunnel");
    superseded(telepy_server::ssh::device::connect(state, "pi", stale).await.map(drop), "a direct login to the old tunnel");
    superseded(state.gateway.open_stream(stale, None).await.map(drop), "a gateway channel for the old tunnel");
    // 換手之前借到的那條：它的連線已經退休、斷了，再借也不會借到新主人。/ The lease taken before: its connection retired and
    // went down, and asking again from it cannot lend the new owner's either.
    assert!(state.pool.session_channel_as(state, &held).await.is_err(), "the old lease opens nothing more");
    assert_eq!(home(b.at()).await.unwrap(), new_home, "the new owner works as usual");
}


/// 一份工作認的是它的目的地（檔案管理的 exec 模式、桌面的螢幕偵測都拿著同一個 `Device`）：裝置只是重連了照常；只換了裝置金鑰
/// （通道與 port 都沒變）就是 `Superseded`，借著的連線也馬上斷，不等借用的人放手；換回同一把金鑰又是同一個目的地。
/// Work goes by its destination (the file manager's exec mode and the desktop's screen detection hold one `Device`): a
/// device that merely reconnected is fine; a new device key alone (same tunnel, same port) makes it `Superseded`, and a
/// connection held goes at once, not when its holder lets go; the same key again is the same destination again.
#[tokio::test]
async fn work_stops_at_a_new_device_key_but_not_at_a_reconnect() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine_with("box", &[("pi", &[&lab.service])], MachineOpts { shell: true, ..Default::default() }).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.username(&alice, &dev, "pi").await;
    let state = &lab.app.state;
    let work = dev.at();
    let session = || async { state.pool.session_channel(state, work, "pi").await.map(drop) };
    session().await.unwrap();
    lab.reconnect_device(&dev).await;
    wait::within("the same work after a reconnect", LIMIT, session()).await.expect("a reconnect changes no destination");

    let held = state.pool.acquire(state, work, "pi").await.unwrap();
    let one = format!("/api/reverse/server/keys/{}", dev.tunnel_id);
    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": lab.keygen("another-machine").public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let e = session().await.expect_err("the work was for the earlier key");
    assert!(superseded(&e), "{e:#}");
    wait::until("the held connection to go", LIMIT, || held.device().is_closed()).await;

    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": dev.key.public})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    lab.reconnect_device(&dev).await;
    wait::within("the same destination again", LIMIT, session()).await.expect("the same tunnel, port and key");
}
