//! 每條隧道自己的服務金鑰（SSH lab）：新裝置只授權隧道的金鑰；信的是別把金鑰的裝置後端登不進去，錯誤說明要重新
//! 授權；隧道的服務公鑰不能登記成裝置金鑰或個人金鑰；刪隧道時它的金鑰一定從裝置移掉。
//! Per-tunnel service keys on the SSH lab: fresh devices trust only the tunnel's key; a device that trusts some other
//! key is refused with an "authorize it again" error; the key cannot be registered as a device or personal key, and
//! deleting the tunnel removes it.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::lab::Lab;
use telepy_server::db::tunnel_keys;
use telepy_server::ssh::tunnel_keys::bare;

/// 每一列 service 是否在檔案裡看到。/ Whether each service row was seen in the file.
fn service_rows(device: &Value, account: &str) -> Vec<bool> {
    let acct = device["view"]["accounts"].as_array().unwrap().iter().find(|a| a["username"] == account).unwrap_or_else(|| panic!("no {account} in {device}"));
    acct["rows"].as_array().unwrap().iter().filter(|r| r["state"] == "service").map(|r| r["verified"].as_bool().unwrap()).collect()
}

#[tokio::test]
async fn a_fresh_device_trusts_only_the_tunnels_own_key() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    // 這台機器只有這條隧道的金鑰（精靈 / 一鍵加入寫進去的）。/ Only the tunnel's key (what the wizard / join wrote).
    let fresh = lab.machine("fresh", &[("ubuntu", &[])], false).await;
    let dev = lab.device(&alice, "fresh", &fresh).await;
    lab.trust_tunnel_key(&dev, "ubuntu").await;
    lab.username(&alice, &dev, "ubuntu").await;
    let own = lab.tunnel_service_key(&dev).await;
    assert!(own.ends_with(&format!("telepy-tunnel-{}", dev.tunnel_id)), "{own}");

    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    assert!(fresh.logged_in_bare("ubuntu", &bare(&own)), "logged in with the tunnel's key");
    assert!(!fresh.any_login_with(&lab.service), "no other key logged in");
    let row = tunnel_keys::get(&app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    assert!(row.verified_at.is_some());
    assert!(tunnel_keys::account(&app.state.db, dev.tunnel_id, "ubuntu").await.unwrap().unwrap().verified_at.is_some());

    // 網頁拿得到這把（詳細資訊、腳本），金鑰面板把它列成 service。
    // The web sees it (details, scripts); the key panel lists it as service.
    let r = app.get(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.json["service_key"], own, "{}", r.text);
    let r = app.get(&format!("/tunnels/server/script/docker-run/{}/22", dev.tunnel_id), Some(&alice.token)).await;
    assert!(r.json["script"].as_str().unwrap().contains(&format!("TELEPY_KEY='{own}'")), "{}", r.text);
    let r = app.post(&format!("/api/reverse/server/{}/device-keys/sync", dev.tunnel_id), Some(&alice.token), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(service_rows(&r.json, "ubuntu"), vec![true], "{}", r.text);

    // 這把公鑰不能拿去當別人的裝置金鑰或個人金鑰。/ It is neither a device key nor a personal key for anyone.
    let t = app.get("/api/reverse/issue/token", Some(&bob.token)).await.json["token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/api/reverse/create/key/duplicate/{t}"), Some(&bob.token), json!({"host_friendly_name": "x", "key": own})).await;
    assert_eq!((r.status, r.json["key_reason"].as_str()), (StatusCode::BAD_REQUEST, Some("service")), "{}", r.text);
    let r = app.post("/api/reverse/user/keys", Some(&bob.token), json!({"host_friendly_name": "x", "key": own})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // 刪隧道：它的金鑰一定從裝置移掉。/ Deleting always removes the tunnel's key.
    let before = fresh.authorized_keys("ubuntu");
    assert!(before.contains(&bare(&own)));
    let r = app.delete(&format!("/api/reverse/server/keys/{}?remove_device_keys=false", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["accounts"][0]["service_key_removed"], true, "{}", r.text);
    assert!(!fresh.authorized_keys("ubuntu").contains(&bare(&own)), "{}", fresh.authorized_keys("ubuntu"));
    assert!(tunnel_keys::get(&app.state.db, dev.tunnel_id).await.unwrap().is_none());
}

/// 一台信別把金鑰的裝置：帳號的 authorized_keys 檔裡只有一把不是這條隧道的金鑰（舊版全站共用的那種）。
/// A device that trusts some other key: the account's authorized_keys holds one key that is not the tunnel's
/// (like the site-wide key of older versions).
async fn legacy_machine(lab: &Lab, name: &str) -> common::lab::Machine {
    let m = lab.machine(name, &[("ubuntu", &[])], false).await;
    let dir = m.account_home("ubuntu").join(".ssh");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("authorized_keys"), format!("{}\n", lab.service.public)).unwrap();
    m
}

#[tokio::test]
async fn a_device_that_trusts_some_other_key_is_not_logged_in_to() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let old = legacy_machine(&lab, "old").await;
    let dev = lab.device(&alice, "old", &old).await;
    lab.username(&alice, &dev, "ubuntu").await;
    let own = lab.tunnel_service_key(&dev).await;

    // 隧道金鑰不在裝置上：登不進去；錯誤說得出原因與下一步。
    // The tunnel's key is not on the device: no login, and the error says what to do.
    let err = format!("{:#}", lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap_err());
    assert!(err.contains("does not accept this tunnel's service key") && err.contains("authorize the device again"), "{err}");
    assert!(old.logins().is_empty(), "nobody logged in: {:?}", old.logins());
    assert!(tunnel_keys::get(&app.state.db, dev.tunnel_id).await.unwrap().unwrap().verified_at.is_none());
    // 同步也進不去，所以檔案原封不動。/ The sync cannot get in either; the file is untouched.
    let r = app.post(&format!("/api/reverse/server/{}/device-keys/sync", dev.tunnel_id), Some(&alice.token), json!({})).await;
    assert!(old.logins().is_empty(), "{}", r.text);
    assert_eq!(old.authorized_keys("ubuntu"), format!("{}\n", lab.service.public));

    // 重新授權（精靈第 3 步 / 一行加入寫進去的那一行）之後就通了。/ Authorized again → reachable.
    lab.trust_tunnel_key(&dev, "ubuntu").await;
    assert_eq!(lab.backend_exec(&dev, "ubuntu", "whoami").await.unwrap(), "ubuntu");
    assert!(old.logged_in_bare("ubuntu", &bare(&own)) && !old.logged_in_bare("ubuntu", &lab.service.bare()));
}
