//! 通道的身分只歸 owner / ADMIN：裝置金鑰、服務金鑰、連線腳本只給他們看；換裝置金鑰或號碼也只有他們能做，
//! 有第二因素時要再驗證，換了會寫進紀錄並斷開現在的連線。EDIT 照樣能改名稱 / 描述，送回原值不算改。
//! A tunnel's identity belongs to owner / ADMIN: only they see the device key, the service key and the connection
//! scripts, and only they may change the device key or the number — with a re-authentication when they have a
//! factor, an event on the tunnel and the live connection dropped. EDIT still edits name / description; sending
//! the current value back is not a change.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{Lab, LabUser};
use common::wait::{self, LIMIT};
use serde_json::{json, Value};
use telepy_server::db::tunnels::{self, TunnelPatch};
use telepy_server::mfa;
use telepy_server::operation::{self, Kind};

fn code_at(secret_b32: &str, unix: i64) -> String {
    let secret = mfa::base32_decode(secret_b32).unwrap();
    format!("{:06}", mfa::hotp(&secret, mfa::totp_step(unix as u64)))
}

/// 剛用 Google 登入（實驗室的人沒有密碼）就開 TOTP，回復原碼。/ Enable TOTP right after signing in with Google (the lab's people have no password); returns the recovery codes.
async fn enable_totp(lab: &Lab, user: &LabUser) -> Vec<String> {
    let signed_in = lab.app.signed_in(user.id, "google").await;
    let token = signed_in["access_token"].as_str();
    let r = lab.app.post("/api/auth/mfa/totp/setup", token, json!({})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let r = lab.app.post("/api/auth/mfa/totp/enable", token, json!({"code": code_at(&secret, chrono::Utc::now().timestamp())})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["recovery_codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect()
}

async fn item(lab: &Lab, user: &LabUser, tunnel_id: i64) -> Value {
    let r = lab.app.get("/api/reverse/server/dashboard", Some(&user.token)).await;
    assert!(r.status.is_success(), "dashboard: {}", r.text);
    r.json["tunnels"].as_array().unwrap().iter().find(|t| t["id"] == tunnel_id).cloned().expect("tunnel in my list")
}

async fn events(lab: &Lab, user: &LabUser, tunnel_id: i64) -> Vec<Value> {
    lab.app.get(&format!("/api/log/ssh/events?tunnel_id={tunnel_id}"), Some(&user.token)).await.json.as_array().cloned().unwrap_or_default()
}

fn listening(lab: &Lab, port: u16) -> bool {
    lab.app.state.status.listen_ports().contains(&port)
}

#[tokio::test]
async fn only_owner_and_admin_see_and_change_the_tunnel_identity() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await; // owner
    let adam = lab.user("adam").await; // ADMIN
    let ed = lab.user("ed").await; // EDIT, with an account
    let vic = lab.user("vic").await; // VIEW, status only
    let mallory = lab.user("mallory").await; // no access
    let machine = lab.machine("box", &[("ops", &[])], false).await;
    let dev = lab.device(&alice, "box", &machine).await;
    let ops = lab.username(&alice, &dev, "ops").await;
    lab.share(&alice, &dev, &adam, "admin", &[]).await;
    lab.share(&alice, &dev, &ed, "edit", &[ops]).await;
    lab.share(&alice, &dev, &vic, "view", &[]).await;
    let id = dev.tunnel_id;
    let one = format!("/api/reverse/server/keys/{id}");

    // 看：裝置金鑰與服務金鑰只給 owner / ADMIN。/ Seeing: device and service keys for owner / ADMIN only.
    for (who, sees) in [(&alice, true), (&adam, true), (&ed, false), (&vic, false)] {
        let listed = item(&lab, who, id).await;
        assert_eq!(listed["key"].as_str().map(str::trim), sees.then(|| dev.key.public.trim()), "{} list key", who.username);
        let single = lab.app.get(&one, Some(&who.token)).await;
        assert_eq!(single.status, StatusCode::OK, "{}", single.text);
        assert_eq!(single.json["key"].is_string(), sees, "{} retrieve key", who.username);
        assert_eq!(single.json["service_key"].is_string(), sees, "{} service key", who.username);
    }

    // 連線腳本：owner / ADMIN；其他分享者 403，看不到的人 404；ssh config 照樣給有帳號的人。
    // Connection scripts: owner / ADMIN; other sharees 403, outsiders 404; the ssh config still serves sharees.
    let script = format!("/tunnels/server/script/ssh/{id}/22");
    assert_eq!(lab.app.get(&script, Some(&adam.token)).await.status, StatusCode::OK);
    for who in [&ed, &vic] {
        let r = lab.app.get(&script, Some(&who.token)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}: {}", who.username, r.text);
        let r = lab.app.post("/tunnels/server/script/one-time/token", Some(&who.token), json!({"server_id": id, "ssh_port": 22, "script_type": "ssh"})).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}: {}", who.username, r.text);
    }
    assert_eq!(lab.app.get(&script, Some(&mallory.token)).await.status, StatusCode::NOT_FOUND);
    let r = lab.app.get(&format!("/tunnels/server/config/{id}"), Some(&ed.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // 一次性網址：取用時再看一次權限 —— 發出後降成 VIEW 就拿不到。/ One-time URL: checked again on use.
    let issue = json!({"server_id": id, "ssh_port": 22, "script_type": "ssh"});
    let r = lab.app.post("/tunnels/server/script/one-time/token", Some(&adam.token), issue.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.get(&format!("/tunnels/server/script/one-time/{}", r.json["token"].as_str().unwrap()), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = lab.app.post("/tunnels/server/script/one-time/token", Some(&adam.token), issue).await;
    let token = r.json["token"].as_str().unwrap().to_string();
    let demote = format!("/tunnels/update-permission/{id}/{}", adam.id);
    assert!(lab.app.patch(&demote, Some(&alice.token), json!({"permission_type": "view"})).await.status.is_success());
    assert_eq!(lab.app.get(&format!("/tunnels/server/script/one-time/{token}"), None).await.status, StatusCode::FORBIDDEN);
    assert!(lab.app.patch(&demote, Some(&alice.token), json!({"permission_type": "admin"})).await.status.is_success());

    // EDIT：改描述可以；換金鑰 / 號碼不行；送回原值不算改。/ EDIT: description yes; key / number no; same value is no change.
    let r = lab.app.patch(&one, Some(&ed.token), json!({"description": "rack 3"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["key"].is_null(), "the answer to EDIT carries no key either");
    let other = lab.keygen("other-device");
    let r = lab.app.patch(&one, Some(&ed.token), json!({"key": other.public})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    assert!(r.json["detail"].as_str().unwrap().contains("owner or an ADMIN"), "{}", r.text);
    let r = lab.app.patch(&one, Some(&ed.token), json!({"reverse_port": dev.reverse_port as i64 + 1})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let r = lab.app.patch(&one, Some(&ed.token), json!({"reverse_port": dev.reverse_port, "key": dev.key.public})).await;
    assert_eq!(r.status, StatusCode::OK, "the current values are not a change: {}", r.text);

    // 新金鑰照建立時的規則檢查：別人的個人金鑰不行。/ A new key follows the create rules: not someone's personal key.
    let r = lab.app.patch(&one, Some(&adam.token), json!({"key": mallory.key.public})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    assert!(r.json["key"][0].as_str().unwrap().contains("personal key"), "{}", r.text);

    // 只改註解：不算換金鑰，不要再驗證、不斷線、沒有紀錄。/ A comment-only edit: no reauth, no disconnect, no event.
    let codes = enable_totp(&lab, &alice).await;
    assert!(listening(&lab, dev.reverse_port));
    let renamed = format!("{} renamed-comment", dev.key.bare());
    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": renamed})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(listening(&lab, dev.reverse_port), "a comment change keeps the device connected");

    // 連線紀錄寫好了（gateway 先公布 forward、之後才寫）。/ The connection is recorded (written after the forward is published).
    let db = &lab.app.state.db;
    wait::until_async("the connection to be recorded", LIMIT, async || telepy_server::db::tunnel_sessions::recent(db, id, 10).await.unwrap().iter().any(|s| s.disconnected_at.is_none())).await;

    // owner 有第二因素：換金鑰要再驗證；換了寫紀錄（只有指紋）並斷開裝置。
    // The owner has a factor: a new key needs reauth; then an event (fingerprints only) and the device is dropped.
    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": other.public})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("reauth_required")), "{}", r.text);
    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": other.public, "reauth": {"method": "recovery_code", "code": codes[0]}})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while listening(&lab, dev.reverse_port) {
        assert!(tokio::time::Instant::now() < deadline, "the old key's connection was not dropped");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let evs = events(&lab, &alice, id).await;
    let changed = evs.iter().find(|e| e["event"] == "device_key_changed").expect("device_key_changed event");
    let msg = changed["message"].as_str().unwrap();
    assert!(msg.contains("alice changed the device key") && msg.contains("SHA256:"), "{msg}");
    assert!(!msg.contains(other.bare().split_whitespace().nth(1).unwrap()), "no key blob in the log: {msg}");
    // 換手拿走了它的轉發：連線紀錄照樣收尾（斷線本身已經找不到那個轉發）。/ The change of hands took its forward: the
    // connection history is closed all the same (the disconnect itself no longer finds that forward).
    wait::until_async("the connection to be closed in the history", LIMIT, async || telepy_server::db::tunnel_sessions::recent(db, id, 10).await.unwrap().iter().all(|s| s.disconnected_at.is_some())).await;
    assert!(events(&lab, &alice, id).await.iter().any(|e| e["event"] == "forward_released"), "the release is logged");

    // 號碼：ADMIN（沒有第二因素）直接可以；寫紀錄。/ The number: an ADMIN without a factor may; it is logged.
    let r = lab.app.patch(&one, Some(&adam.token), json!({"reverse_port": dev.reverse_port as i64 + 7})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(events(&lab, &alice, id).await.iter().any(|e| e["event"] == "reverse_port_changed"));
}

/// 刪除進行中不換身分：刪除會清掉舊 port 上的東西，那時它可能已經是別條通道的（#764）。改描述照常；刪除停了就能換。
/// No identity change while a delete runs: the delete cleans the old port, which by then could be another tunnel's
/// (#764). A description edit still goes through; once the delete is over, the number changes.
#[tokio::test]
async fn a_tunnel_being_deleted_keeps_its_identity() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let boxm = lab.machine("box", &[("pi", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let one = format!("/api/reverse/server/keys/{}", dev.tunnel_id);
    let row = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    let elsewhere = std::iter::repeat_with(common::lab::free_port).find(|p| *p != dev.reverse_port).unwrap();
    let other = lab.keygen("another-machine");

    let deleting = operation::take(&lab.app.state.db, &row, Kind::Delete).await.expect("a delete starts");
    let r = lab.app.patch(&one, Some(&alice.token), json!({"reverse_port": elsewhere})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    let r = lab.app.patch(&one, Some(&alice.token), json!({"key": other.public})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    let r = lab.app.patch(&one, Some(&alice.token), json!({"description": "going away"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let now = telepy_server::db::tunnels::by_id(&lab.app.state.db, dev.tunnel_id).await.unwrap().unwrap();
    assert_eq!((now.reverse_port, now.key.trim()), (i64::from(dev.reverse_port), dev.key.public.trim()), "the identity is untouched");

    drop(deleting);
    let r = lab.app.patch(&one, Some(&alice.token), json!({"reverse_port": elsewhere})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["reverse_port"], elsewhere);
}

/// 換身分照「拿到通道之後讀到的」決定，不照請求一開始讀的：送出時 port 還是舊的，等到拿到時別人已經換好，這個請求就沒有要改的
/// 東西，不會把它換回去。換服務進行中馬上拒絕，驗證碼還沒用掉。
/// A change of identity is decided on what is read once the tunnel is taken, not on what the request read first. While
/// the service is being changed it is refused at once, before a reauthentication code is spent.
#[tokio::test]
async fn an_identity_change_is_decided_once_it_owns_the_tunnel() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let db = &lab.app.state.db;
    let key = lab.keygen("box");
    let old = i64::from(common::lab::free_port());
    let new = std::iter::repeat_with(|| i64::from(common::lab::free_port())).find(|p| *p != old).unwrap();
    let t = tunnels::create(db, tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "box", key: key.public.trim(), reverse_port: old, description: None }).await.unwrap();
    let one = format!("/api/reverse/server/keys/{}", t.id);
    let codes = enable_totp(&lab, &alice).await;
    let with_code = |port: i64| json!({"reverse_port": port, "reauth": {"method": "recovery_code", "code": codes[0]}});

    let changing = operation::take(db, &t, Kind::Service).await.expect("nothing runs yet");
    let r = lab.app.patch(&one, Some(&alice.token), with_code(new)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("busy")), "{}", r.text);
    drop(changing);

    // 自動的工作擋著：請求等它；等的時候 port 換成了它要的那個。/ An automatic operation in the way is waited for;
    // meanwhile the port becomes the one asked for.
    let upkeep = operation::take(db, &t, Kind::Upkeep).await.expect("nothing runs yet");
    let mut asked = Box::pin(lab.app.patch(&one, Some(&alice.token), json!({"reverse_port": new, "description": "moved"})));
    assert!(tokio::time::timeout(Duration::from_millis(300), &mut asked).await.is_err(), "the request waits");
    let patch = TunnelPatch { host_friendly_name: None, key: None, reverse_port: Some(new), description: None, default_username_id: None };
    tunnels::update(db, t.id, patch, async |_, _, _| Ok(()), |_, _| ()).await.unwrap().unwrap();
    drop(upkeep);
    let r = asked.await;
    assert_eq!((r.status, r.json["reverse_port"].as_i64(), r.json["description"].as_str()), (StatusCode::OK, Some(new), Some("moved")), "nothing left to change, so no code is asked for: {}", r.text);

    // 剛才被拒絕的那個驗證碼沒有用掉。/ The code of the refused request was not spent.
    let r = lab.app.patch(&one, Some(&alice.token), with_code(old)).await;
    assert_eq!((r.status, r.json["reverse_port"].as_i64()), (StatusCode::OK, Some(old)), "{}", r.text);

    // 整份送回來的（PUT 的寫法）：只有跟請求讀到的不一樣的才算要改。等的時候別人換掉的那一樣，不會被照原樣送回來的舊值換回去；
    // 只改註解的也不會把舊金鑰放回去。/ A whole form sent back: only what differs from what the request read is a change. What
    // someone else changed meanwhile is not undone by an old value sent back as it was, nor by an edit of the comment.
    let (second, third) = (lab.keygen("second"), lab.keygen("third"));
    let key_of = |k: &common::lab::LabKey| k.public.trim().to_string();
    let cases = [
        // (sent, changed meanwhile) → port, key
        (json!({"key": key_of(&second), "reverse_port": old, "reauth": {"method": "recovery_code", "code": codes[1]}}), (None, Some(new)), (new, key_of(&second))),
        (json!({"key": format!("{} renamed", key_of(&second))}), (Some(key_of(&third)), None), (new, key_of(&third))),
    ];
    for (mut sent, (key, port), want) in cases {
        let before = tunnels::by_id(db, t.id).await.unwrap().unwrap().host_friendly_name;
        let renamed = format!("{before}-r");
        sent["host_friendly_name"] = json!(before);
        let upkeep = operation::take(db, &t, Kind::Upkeep).await.expect("nothing runs yet");
        let mut asked = Box::pin(lab.app.patch(&one, Some(&alice.token), sent));
        assert!(tokio::time::timeout(Duration::from_millis(300), &mut asked).await.is_err(), "the request waits");
        let patch = TunnelPatch { host_friendly_name: Some(&renamed), key: key.as_deref(), reverse_port: port, description: None, default_username_id: None };
        tunnels::update(db, t.id, patch, async |_, _, _| Ok(()), |_, _| ()).await.unwrap().unwrap();
        drop(upkeep);
        let r = asked.await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let now = tunnels::by_id(db, t.id).await.unwrap().unwrap();
        assert_eq!((now.reverse_port, now.key), want);
        assert_eq!(now.host_friendly_name, renamed, "a name sent back as it was does not undo a rename");
    }
}

/// 存著的裝置金鑰前面帶了空白（gateway 用前綴找金鑰，這樣找不到）：擁有者送一把乾淨的就修正它，不算換金鑰、不要再驗證
/// （#764）。/ A stored device key with leading whitespace (the gateway finds keys by prefix, so it is never found): the
/// owner sending it clean corrects it, which is no new key and needs no reauthentication (#764).
#[tokio::test]
async fn a_stored_key_with_whitespace_can_be_corrected() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let key = lab.keygen("spaced");
    let db = &lab.app.state.db;
    let port = i64::from(common::lab::free_port());
    let t = telepy_server::db::tunnels::create(db, telepy_server::db::tunnels::NewTunnel { user_id: alice.id, host_friendly_name: "spaced", key: key.public.trim(), reverse_port: port, description: None }).await.unwrap();
    // 現在存的時候就會整理，所以直接寫一筆以前的資料。/ Storing tidies it now, so an old row is written directly.
    sqlx::query("UPDATE authorized_keys_reverseserverauthorizedkeys SET key = '  ' || key WHERE id = ?").bind(t.id).execute(&db.write).await.unwrap();
    let r = lab.app.patch(&format!("/api/reverse/server/keys/{}", t.id), Some(&alice.token), json!({"key": key.public.trim()})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let now = telepy_server::db::tunnels::by_id(db, t.id).await.unwrap().unwrap();
    assert_eq!(now.key, key.public.trim(), "stored clean now");
    assert!(events(&lab, &alice, t.id).await.iter().all(|e| e["event"] != "device_key_changed"), "the same key, not a new one");
}
