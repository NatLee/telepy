//! 限時分享：建立時帶 `expires_at`、改期限（只有 ADMIN / owner）、到期後 `settle_due` 收掉分享（看不到通道、
//! 帳號交還 owner、對方的金鑰離開裝置清單）；手動取消分享仍走同一條路。
//! Timed sharing: expires_at on create, changing it (ADMIN / owner only), and `settle_due` ending the share
//! (tunnel hidden, accounts handed back, keys off the device list); manual unsharing still uses the same path.
use crate::common;

use axum::http::StatusCode;
use common::lab::{free_port, Device, Lab};
use common::wait;
use serde_json::{json, Value};
use telepy_server::{access_change, access_recheck, api::sharing, db, util};

/// 收掉時間到了的，回傳其中幾筆是一個人自己的分享。/ Ends what has run out; returns how many were someone's own share.
async fn end_what_is_due(lab: &Lab) -> usize {
    access_change::settle_due(&lab.app.state).await.unwrap().shares
}

async fn sees(lab: &Lab, token: &str, id: i64) -> Option<Value> {
    let r = lab.app.get("/api/reverse/server/dashboard", Some(token)).await;
    r.json["tunnels"].as_array().unwrap().iter().find(|t| t["id"] == id).cloned()
}

#[tokio::test]
async fn shares_can_end_on_their_own() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let key = lab.keygen("dev-tunnel");
    let port = free_port();
    let t = db::tunnels::create(
        &lab.app.state.db,
        db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "dev", key: &key.public, reverse_port: port as i64, description: None },
    )
    .await
    .unwrap();
    let dev = Device { tunnel_id: t.id, name: "dev".into(), reverse_port: port, target: lab.machine("unused", &[], false).await, key };
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    let share = format!("/tunnels/share/{}", t.id);

    // 過去的時間不行。/ A past end is refused.
    let r = lab.app.post(&share, Some(&alice.token), json!({"shared_with_user_id": bob.id, "permission_type": "view", "expires_at": "2001-01-01"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    let r = lab.app.post(&share, Some(&alice.token), json!({"shared_with_user_id": bob.id, "permission_type": "view", "allowed_target_username_ids": [ubuntu], "expires_at": "2099-12-31"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    // owner 在分享名單看得到期限；bob 的列表也有。/ The owner sees the end; so does bob's list.
    let r = lab.app.get(&format!("/tunnels/shared-users/{}", t.id), Some(&alice.token)).await;
    assert!(r.json["users"][0]["expires_at"].as_str().unwrap().starts_with("2099-12-31"), "{}", r.text);
    let item = sees(&lab, &bob.token, t.id).await.expect("bob sees it");
    assert!(item["share_expires_at"].as_str().unwrap().starts_with("2099-12-31"), "{item}");
    assert!(sees(&lab, &alice.token, t.id).await.unwrap()["share_expires_at"].is_null(), "owners have no share end");

    // 改期限：bob 不行；alice 可以改成一直有效、再改回來。/ Only ADMIN / owner change it.
    let expiry = format!("/tunnels/share/{}/{}/expiry", t.id, bob.id);
    assert_eq!(lab.app.patch(&expiry, Some(&bob.token), json!({"expires_at": null})).await.status, StatusCode::FORBIDDEN);
    let r = lab.app.patch(&expiry, Some(&alice.token), json!({"expires_at": null})).await;
    assert!(r.json["expires_at"].is_null(), "{}", r.text);
    assert!(sees(&lab, &bob.token, t.id).await.unwrap()["share_expires_at"].is_null());
    assert_eq!(lab.app.patch(&expiry, Some(&alice.token), json!({})).await.status, StatusCode::BAD_REQUEST);
    lab.app.patch(&expiry, Some(&alice.token), json!({"expires_at": "2099-01-01"})).await;

    // 還沒到期：不動它。/ Not expired yet: untouched.
    assert_eq!(end_what_is_due(&lab).await, 0);

    // 到期（改 DB 模擬時間到了）：收掉。/ Expired: the share ends.
    sqlx::query("UPDATE tunnels_tunnelsharing SET expires_at = '2000-01-01 00:00:00.000000' WHERE tunnel_id = ?").bind(t.id).execute(&lab.app.state.db.write).await.unwrap();
    // 到期的那一刻就不算了，不必等收掉它：看不到通道、讀不到它的帳號、權限沒了、gateway 也不放行；
    // 擁有者的分享名單在收掉之前還看得到這一列。
    // It stops counting the moment it runs out, before anybody settles it: bob no longer sees the tunnel or
    // its accounts, holds no permission, and the gateway turns him away; the owner's share list still shows the row.
    let tunnel = db::tunnels::by_id(&lab.app.state.db, t.id).await.unwrap().unwrap();
    assert!(db::sharing::get(&lab.app.state.db, t.id, bob.id).await.unwrap().is_some(), "not reaped yet");
    assert!(sees(&lab, &bob.token, t.id).await.is_none(), "bob stops seeing the tunnel at once");
    assert_eq!(lab.app.get(&format!("/api/reverse/server/keys/{}", t.id), Some(&bob.token)).await.status, StatusCode::NOT_FOUND);
    assert!(telepy_server::permissions::effective_for(&lab.app.state.db, bob.id, &tunnel).await.unwrap().is_none());
    assert!(telepy_server::permissions::allowed_usernames(&lab.app.state.db, bob.id, &tunnel).await.unwrap().is_empty());
    assert!(db::tunnels::usernames_visible_to(&lab.app.state.db, bob.id).await.unwrap().is_empty());
    assert!(!db::sharing::user_has_any_share(&lab.app.state.db, bob.id).await.unwrap());
    let r = lab.app.get(&format!("/tunnels/shared-users/{}", t.id), Some(&alice.token)).await;
    assert_eq!(r.json["users"].as_array().unwrap().len(), 1, "{}", r.text);
    assert_eq!(end_what_is_due(&lab).await, 1);
    assert!(sees(&lab, &bob.token, t.id).await.is_none(), "bob no longer sees the tunnel");
    assert!(db::sharing::get(&lab.app.state.db, t.id, bob.id).await.unwrap().is_none());
    let r = lab.app.get(&format!("/tunnels/shared-users/{}", t.id), Some(&alice.token)).await;
    assert!(r.json["users"].as_array().unwrap().is_empty());
    assert_eq!(end_what_is_due(&lab).await, 0, "only once");

    // 一般的取消分享仍然正常（同一條路）。/ Manual unsharing still works through the same path.
    lab.app.post(&share, Some(&alice.token), json!({"shared_with_user_id": bob.id, "permission_type": "view"})).await;
    let r = lab.app.delete(&format!("/tunnels/unshare/{}/{}", t.id, bob.id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(sees(&lab, &bob.token, t.id).await.is_none());
}

/// 自己的分享到期、群組還給一樣的：到期的那一刻就換成群組的，開著的終端機和放上裝置的金鑰都不受影響，對方和擁有者都知道。
/// Someone's own share ends and a group still gives the same: it becomes the group's the moment it ends; an open terminal
/// and the keys listed for the device stay, and both the person and the owner are told.
#[tokio::test]
async fn a_share_that_ends_hands_over_to_the_group_and_nothing_drops() {
    let Some(lab) = Lab::start().await else { return };
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let boxm = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let pi = lab.username(&alice, &dev, "pi").await;
    let (id, state) = (dev.tunnel_id, &lab.app.state);
    let r = lab.app.post("/api/access/share-groups", Some(&lab.admin_token), json!({ "name": "ops", "members": [bob.id] })).await;
    let ops = r.json["created_id"].as_i64().unwrap();
    lab.share(&alice, &dev, &bob, "view", &[pi]).await;
    let r = lab.app.post(&format!("/api/reverse/server/{id}/group-shares"), Some(&alice.token), json!({ "group_id": ops, "allowed_target_username_ids": [pi] })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    let keys = format!("/api/reverse/server/{id}/device-keys");
    let mine = lab.app.get("/api/reverse/user/keys", Some(&bob.token)).await.json[0]["id"].clone();
    let r = lab.app.post(&keys, Some(&bob.token), json!({ "user_key_ids": [mine] })).await;
    assert_eq!(r.json["entries"].as_array().map(Vec::len), Some(1), "{}", r.text);
    let mut terminal = lab.terminal(&bob, &dev, "pi").await.expect("bob logs in as pi");
    terminal.expect("login:pi@box").await;
    let mut to_bob = state.hub.subscribe_user(bob.id);

    let expiry = tokio::spawn(sharing::run_expiry(state.clone()));
    let soon = util::db_to_iso_utc_z(&util::db_time(chrono::Utc::now() + chrono::Duration::try_seconds(2).unwrap()));
    let r = lab.app.patch(&format!("/tunnels/share/{id}/{}/expiry", bob.id), Some(&alice.token), json!({ "expires_at": soon })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 不必等 30 秒一輪的：那一刻就做。/ Not at the next 30-second round: at that very moment.
    let told = wait::within("bob to be told", wait::LIMIT, async {
        loop {
            let m: Value = serde_json::from_str(&to_bob.recv().await.unwrap()).unwrap();
            if m["message"]["action"] == "TUNNEL-UNSHARED" {
                return m["message"].clone();
            }
        }
    })
    .await;
    expiry.abort();
    assert_eq!((&told["details"], &told["expired"]), (&json!("Your own share of \"box\" expired. You now have what the group \"ops\" gives: view, accounts pi"), &json!(true)));
    let line = "SELECT message FROM telepy_gateway_event WHERE event = 'share' ORDER BY id DESC LIMIT 1";
    let line: String = sqlx::query_scalar(line).fetch_one(&state.db.read).await.unwrap();
    assert_eq!(line, "bob's own share of \"box\" expired; now through the group \"ops\": view, accounts pi");
    assert_eq!(db::sharing::get(&state.db, id, bob.id).await.unwrap().map(|s| s.group_share_id.is_some()), Some(true));

    // 再檢查一次開著的連線：這台終端機還開著，也還能用。/ Look over the open connections once more: this terminal stays, and works.
    access_recheck::recheck(state, Some(id), Some(bob.id), "test").await;
    terminal.input("echo still-here\r").await;
    terminal.expect("still-here").await;
    let r = lab.app.get(&keys, Some(&bob.token)).await;
    assert_eq!(r.json["entries"].as_array().map(Vec::len), Some(1), "the key bob listed stays: {}", r.text);

    // 又有自己的、又到期了，這次剛好在收掉之前檢查連線：群組還給，所以不切。
    // Their own again, and it ends again; this time the look comes before it is settled: the group still gives, so nothing is cut.
    lab.share(&alice, &dev, &bob, "edit", &[pi]).await;
    sqlx::query("UPDATE tunnels_tunnelsharing SET expires_at = '2020-01-01 00:00:00.000000' WHERE shared_with_id = ?").bind(bob.id).execute(&state.db.write).await.unwrap();
    assert_eq!(access_recheck::recheck(state, Some(id), Some(bob.id), "test").await.sessions, 0);
    terminal.input("echo here-too\r").await;
    terminal.expect("here-too").await;
}
