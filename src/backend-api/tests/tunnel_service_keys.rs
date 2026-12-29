//! 每條隧道自己的服務金鑰（SSH lab）：新裝置只授權隧道的金鑰；信的是別把金鑰的裝置後端登不進去，錯誤說明要重新
//! 授權；隧道的服務公鑰不能登記成裝置金鑰或個人金鑰；刪隧道時它的金鑰一定從裝置移掉。
//! Per-tunnel service keys on the SSH lab: fresh devices trust only the tunnel's key; a device that trusts some other
//! key is refused with an "authorize it again" error; the key cannot be registered as a device or personal key, and
//! deleting the tunnel removes it.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::lab::{sftp_server_bin, Lab, LabKey, MachineOpts};
use common::wait;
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

/// 裝置上的金鑰都拿掉了，Telepy 自己這邊卻沒刪成（資料庫寫不進去）：通道還在，回答說得出沒刪成。拿掉的金鑰沒有人開口就放回去，也不等下一輪，所以新的連線
/// 登得進去；之後照樣刪得掉。放回伺服器讀的那個檔：另一個檔裡也有同一把服務金鑰、可是伺服器不讀它的時候，清掉以後就看不出是哪個了，所以要記得。
/// The keys are off the device by then, and Telepy can't do its own part (its database takes nothing): the tunnel is still there, and the answer says it was not
/// deleted. The keys are put back with nobody asking and without waiting for the next round, so a new connection can log in; and it can be deleted afterwards. They go
/// back into the file the server reads: with the same service key in another file, one it doesn't read, nothing shows which it is once that one is cleaned, so it has to
/// be remembered.
#[tokio::test]
async fn a_delete_that_fails_at_telepy_puts_the_keys_back() {
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    // 背景同步：正式環境 main.rs 起的那個。/ The background sync main.rs starts in production.
    tokio::spawn(telepy_server::device_keys::run(app.state.clone()));
    let alice = lab.user("alice").await;
    let hers = app.get("/api/reverse/user/keys", Some(&alice.token)).await.json[0]["id"].clone();
    let sql = async |sql: &str| sqlx::query(sql).execute(&app.state.db.write).await.unwrap();
    for (name, second_file) in [("box", None), ("router", Some(".ssh/authorized_keys2"))] {
        let nobody: &[&LabKey] = &[];
        let boxm = lab.machine_with(name, &[("pi", nobody)], MachineOpts { shell: true, keys_file: second_file, ..Default::default() }).await;
        let dev = lab.device(&alice, name, &boxm).await;
        lab.trust_tunnel_key(&dev, "pi").await;
        let home = boxm.account_home("pi");
        let read_by_the_server = home.join(second_file.unwrap_or(".ssh/authorized_keys"));
        if second_file.is_some() {
            std::fs::copy(home.join(".ssh/authorized_keys"), &read_by_the_server).unwrap();
        }
        lab.username(&alice, &dev, "pi").await;
        let list = format!("/api/reverse/server/{}/device-keys", dev.tunnel_id);
        for (path, body) in [(list.clone(), json!({"user_key_ids": [hers]})), (format!("{list}/sync"), json!({}))] {
            let r = app.post(&path, Some(&alice.token), body).await;
            assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.text);
        }
        let both = [bare(&lab.tunnel_service_key(&dev).await), alice.key.bare()];
        let there = || {
            let file = std::fs::read_to_string(&read_by_the_server).unwrap();
            both.iter().filter(|key| file.contains(key.as_str())).count()
        };
        assert_eq!(there(), 2, "{name}");

        sql("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event BEGIN SELECT RAISE(ABORT, 'no room'); END").await;
        let delete = format!("/api/reverse/server/keys/{}", dev.tunnel_id);
        // 裝置清好了，Telepy 自己的那一步還在等。/ The device is cleaned while Telepy's own part still waits for its turn.
        let turn = app.state.access.hold().await;
        let cleaned = async {
            wait::until("both keys to be off the device", wait::LIMIT, || there() == 0).await;
            drop(turn);
        };
        let (r, ()) = tokio::join!(app.delete(&delete, Some(&alice.token)), cleaned);
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::INTERNAL_SERVER_ERROR, Some("not_deleted")), "{}", r.text);
        assert!(r.json["error"].as_str().unwrap().starts_with(&format!("\"{name}\" was not deleted: ")), "{}", r.text);
        wait::until(&format!("both keys to be back on {name}"), Duration::from_secs(10), || there() == 2).await;
        lab.reconnect_device(&dev).await;
        assert_eq!(lab.backend_exec(&dev, "pi", "echo in").await.unwrap().trim(), "in", "a new connection");

        sql("DROP TRIGGER no_lines").await;
        let r = app.delete(&delete, Some(&alice.token)).await;
        assert_eq!((r.status, there()), (StatusCode::OK, 0), "{}", r.text);
    }
}

/// 清裝置之前要先記一筆，記不下來就不碰裝置：通道刪了，它的金鑰還在裝置上，報告說的就是沒清成，不是清好了。
/// Something is noted before a device is cleaned, and when that can't be the device is left alone: the tunnel is deleted with its key still on the device, and the
/// report says it was not cleaned, not that all is well.
#[tokio::test]
async fn a_device_left_alone_for_a_fault_is_not_reported_as_cleaned() {
    let Some(lab) = Lab::start().await else { return };
    let app = &lab.app;
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("pi", &[])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    lab.trust_tunnel_key(&dev, "pi").await;
    lab.username(&alice, &dev, "pi").await;
    let own = bare(&lab.tunnel_service_key(&dev).await);
    let no_notes = "CREATE TRIGGER no_notes BEFORE INSERT ON telepy_device_key_sync BEGIN SELECT RAISE(ABORT, 'no room'); END";
    sqlx::query(no_notes).execute(&app.state.db.write).await.unwrap();

    let r = app.delete(&format!("/api/reverse/server/keys/{}", dev.tunnel_id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let step = r.json["steps"].as_array().unwrap().iter().find(|s| s["step"] == "keys").unwrap_or_else(|| panic!("{}", r.text));
    let [account] = &r.json["accounts"].as_array().unwrap()[..] else { panic!("{}", r.text) };
    assert_eq!((step["state"].as_str(), account["account"].as_str(), account["service_key_removed"].as_bool()), (Some("failed"), Some("pi"), Some(false)), "{}", r.text);
    assert!(account["error"].as_str().is_some_and(|why| !why.is_empty()), "{}", r.text);
    assert!(boxm.authorized_keys("pi").contains(&own), "it is still there");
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
