//! 存取申請：VIEW sharee 要 root 帳號 + EDIT 權限一段時間；ADMIN / owner 核准後真的登得進 root（網頁終端機經裝置
//! sshd），期滿（還沒回收前就已失效）後回收、回到原本的權限；拒絕、收回、分享結束時取消。
//! Access requests: a VIEW sharee asks for root + EDIT for a while; once approved the web terminal really logs in as
//! root on the device; at the end (already in force before the reaper runs) it is reverted. Deny, cancel, and
//! ending the share cancel pending requests.
use crate::common;

use axum::http::{Method, StatusCode};
use common::lab::{Lab, LabUser};
use common::log::said_of;
use serde_json::{json, Value};
use telepy_server::permissions::Permission::View;
use telepy_server::access_change::Change;
use telepy_server::{access_change, db, util};

async fn item(lab: &Lab, token: &str, id: i64) -> Option<Value> {
    let r = lab.app.get("/api/reverse/server/dashboard", Some(token)).await;
    r.json["tunnels"].as_array().unwrap().iter().find(|t| t["id"] == id).cloned()
}

#[tokio::test]
async fn sharees_ask_and_owners_grant_for_a_while() {
    let Some(lab) = Lab::start().await else { return };
    let alice = lab.user("alice").await;
    let bob = lab.user("bob").await;
    let carol = lab.user("carol").await;
    let dave = lab.user("dave").await;
    let boxm = lab.machine("box", &[("ubuntu", &[&lab.service]), ("root", &[&lab.service])], false).await;
    let dev = lab.device(&alice, "box", &boxm).await;
    let ubuntu = lab.username(&alice, &dev, "ubuntu").await;
    let root = lab.username(&alice, &dev, "root").await;
    lab.share(&alice, &dev, &bob, "view", &[ubuntu]).await;
    lab.share(&alice, &dev, &carol, "admin", &[]).await;
    let list = format!("/api/reverse/server/{}/access-requests", dev.tunnel_id);

    // bob 看得到可以要的帳號；root 現在不能用。/ bob sees what he could ask for; root is off limits for now.
    let r = lab.app.get(&list, Some(&bob.token)).await;
    assert_eq!((r.json["can_request"].as_bool(), r.json["can_decide"].as_bool()), (Some(true), Some(false)), "{}", r.text);
    let accounts = r.json["accounts"].as_array().unwrap();
    assert!(accounts.iter().any(|a| a["username"] == "root" && a["allowed"] == false), "{}", r.text);
    assert!(accounts.iter().any(|a| a["username"] == "ubuntu" && a["allowed"] == true), "{}", r.text);
    assert_eq!(lab.terminal(&bob, &dev, "root").await.err(), Some(4003));

    // 檢查：沒要新東西、權限沒更高、時長不對；看不到隧道的人 404。/ Validation; strangers get 404.
    let ask = |body: Value| {
        let (lab, list, token) = (&lab, list.clone(), bob.token.clone());
        async move { lab.app.post(&list, Some(&token), body).await }
    };
    let code = |r: &common::Resp| r.json["code"].as_str().unwrap_or_default().to_string();
    let r = ask(json!({"account_ids": [ubuntu], "duration_secs": 3600})).await;
    assert_eq!((r.status, code(&r).as_str()), (StatusCode::BAD_REQUEST, "nothing_requested"), "{}", r.text);
    let r = ask(json!({"permission": "view", "duration_secs": 3600})).await;
    assert_eq!(code(&r), "permission_not_higher", "{}", r.text);
    let r = ask(json!({"account_ids": [root], "duration_secs": 60})).await;
    assert_eq!(code(&r), "bad_duration", "{}", r.text);
    assert_eq!(lab.app.post(&list, Some(&dave.token), json!({"account_ids": [root], "duration_secs": 3600})).await.status, StatusCode::NOT_FOUND);
    let r = lab.app.post(&list, Some(&carol.token), json!({"permission": "admin", "duration_secs": 3600})).await;
    assert_eq!(code(&r), "not_sharee", "an ADMIN sharee already has everything: {}", r.text);

    // 申請：root + EDIT，一小時。一次只能一筆。/ The request: root + EDIT for an hour; one at a time.
    let r = ask(json!({"account_ids": [root], "permission": "edit", "duration_secs": 3600, "reason": "deploy the fix"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let rid = r.json["id"].as_i64().unwrap();
    assert_eq!(r.json["accounts"][0]["username"], "root");
    assert_eq!(ask(json!({"account_ids": [root], "duration_secs": 3600})).await.status, StatusCode::CONFLICT);
    assert_eq!(item(&lab, &alice.token, dev.tunnel_id).await.unwrap()["access_requests"], 1, "owner sees one waiting");
    assert_eq!(item(&lab, &carol.token, dev.tunnel_id).await.unwrap()["access_requests"], 1, "so does an ADMIN sharee");
    assert_eq!(item(&lab, &bob.token, dev.tunnel_id).await.unwrap()["access_requests"], 0);

    // bob 不能自己核准；carol（ADMIN）看得到並可以決定。/ bob can't approve; carol (ADMIN) can.
    let approve = format!("/api/reverse/access-requests/{rid}/approve");
    assert_eq!(lab.app.post(&approve, Some(&bob.token), json!({})).await.status, StatusCode::FORBIDDEN);
    let r = lab.app.get(&list, Some(&carol.token)).await;
    assert_eq!(r.json["requests"][0]["status"], "pending", "{}", r.text);
    assert_eq!(r.json["requests"][0]["reason"], "deploy the fix");
    assert_eq!(r.json["requests"][0]["requester"]["is_active"], true, "{}", r.text);

    // alice 核准、改成兩小時；第二個人再按就是 409。/ alice approves for two hours; a second decision is a 409.
    let r = lab.app.post(&approve, Some(&alice.token), json!({"duration_secs": 7200})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["status"], "approved");
    assert_eq!(r.json["decided_by"], "alice");
    assert!(r.json["ends_at"].is_string());
    let approved = r.json.clone();
    let r = lab.app.post(&approve, Some(&carol.token), json!({})).await;
    assert_eq!((r.status, code(&r).as_str(), &r.json["request"]), (StatusCode::CONFLICT, "already_decided", &approved), "with who decided it, and how: {}", r.text);

    // 真的登得進 root；權限是 EDIT（暫時），owner 看得到期限。/ root really works; EDIT for now; the owner sees the ends.
    let mut t = lab.terminal(&bob, &dev, "root").await.expect("root is allowed now");
    t.expect("login:root@box").await;
    t.close().await;
    assert_eq!(item(&lab, &bob.token, dev.tunnel_id).await.unwrap()["can_edit"], true);
    let shared = lab.app.get(&format!("/tunnels/shared-users/{}", dev.tunnel_id), Some(&alice.token)).await;
    let row = shared.json["users"].as_array().unwrap().iter().find(|u| u["username"] == "bob").unwrap().clone();
    assert_eq!((row["permission_type"].as_str(), row["base_permission"].as_str()), (Some("edit"), Some("view")), "{row}");
    assert!(row["permission_until"].is_string(), "{row}");
    let root_row = row["allowed_target_usernames"].as_array().unwrap().iter().find(|a| a["username"] == "root").unwrap().clone();
    assert!(root_row["until"].is_string(), "root is temporary: {root_row}");

    // owner 改允許清單時，暫時的帳號維持暫時。/ Editing the allow-list keeps a temporary account temporary.
    let r = lab.app.patch(&format!("/tunnels/share/{}/{}/allowed-usernames", dev.tunnel_id, bob.id), Some(&alice.token), json!({"allowed_target_username_ids": [ubuntu, root]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let sharing = db::sharing::get(&lab.app.state.db, dev.tunnel_id, bob.id).await.unwrap().unwrap();
    assert!(db::access_requests::username_ends(&lab.app.state.db, sharing.id).await.unwrap().contains_key(&root));

    // 時間到（改 DB 模擬）：回收前就已失效，回收後回到原本的。/ Past the end: in force before the reaper, reverted after.
    let db = &lab.app.state.db;
    sqlx::query("UPDATE tunnels_tunnelsharingallowedusername SET expires_at = '2000-01-01 00:00:00.000000' WHERE expires_at IS NOT NULL").execute(&db.write).await.unwrap();
    sqlx::query("UPDATE tunnels_tunnelsharing SET permission_until = '2000-01-01 00:00:00.000000' WHERE permission_until IS NOT NULL").execute(&db.write).await.unwrap();
    assert_eq!(lab.terminal(&bob, &dev, "root").await.err(), Some(4003), "root ends at its time, not when the reaper runs");
    assert_eq!(item(&lab, &bob.token, dev.tunnel_id).await.unwrap()["can_edit"], false);
    assert_eq!(access_change::settle_due(&lab.app.state).await.unwrap().temporary, 2);
    assert_eq!(access_change::settle_due(&lab.app.state).await.unwrap().temporary, 0, "only once");
    let shared = lab.app.get(&format!("/tunnels/shared-users/{}", dev.tunnel_id), Some(&alice.token)).await;
    let row = shared.json["users"].as_array().unwrap().iter().find(|u| u["username"] == "bob").unwrap().clone();
    assert_eq!(row["permission_type"], "view", "{row}");
    assert!(row["base_permission"].is_null() && row["permission_until"].is_null(), "{row}");
    let names: Vec<&str> = row["allowed_target_usernames"].as_array().unwrap().iter().filter_map(|a| a["username"].as_str()).collect();
    assert_eq!(names, ["ubuntu"], "{row}");
    let mut t = lab.terminal(&bob, &dev, "ubuntu").await.expect("the permanent account still works");
    t.expect("login:ubuntu@box").await;
    t.close().await;

    // 拒絕：什麼都沒給。/ Denied: nothing granted.
    let rid = ask(json!({"account_ids": [root], "duration_secs": 3600})).await.json["id"].as_i64().unwrap();
    let r = lab.app.post(&format!("/api/reverse/access-requests/{rid}/deny"), Some(&carol.token), json!({})).await;
    assert_eq!((r.status, r.json["status"].as_str()), (StatusCode::OK, Some("denied")), "{}", r.text);
    assert_eq!(lab.terminal(&bob, &dev, "root").await.err(), Some(4003));

    // 收回：只有申請人自己，而且只在還在等的時候。/ Withdraw: the requester only, while pending.
    let rid = ask(json!({"permission": "edit", "duration_secs": 3600})).await.json["id"].as_i64().unwrap();
    let cancel = format!("/api/reverse/access-requests/{rid}");
    assert_eq!(lab.app.delete(&cancel, Some(&alice.token)).await.status, StatusCode::NOT_FOUND);
    let told = said_of(&lab.app, &bob.token, "access_request", Method::DELETE, &cancel, json!({})).await;
    assert_eq!(told, [format!("access request #{rid}: bob took back the request for Edit permission")]);
    assert_eq!(lab.app.delete(&cancel, Some(&bob.token)).await.status, StatusCode::CONFLICT);
    let r = lab.app.post(&format!("{cancel}/deny"), Some(&alice.token), json!({})).await;
    assert_eq!((code(&r).as_str(), &r.json["request"]["status"], &r.json["request"]["decided_by"]), ("already_decided", &json!("cancelled"), &json!("bob")), "{}", r.text);

    // 分享結束時，還在等的申請一併取消。/ Ending the share cancels what is pending.
    let rid = ask(json!({"permission": "edit", "duration_secs": 3600})).await.json["id"].as_i64().unwrap();
    let r = lab.app.delete(&format!("/tunnels/unshare/{}/{}", dev.tunnel_id, bob.id), Some(&alice.token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(db::access_requests::get(db, rid).await.unwrap().unwrap().status, "cancelled");
    let r = lab.app.get(&list, Some(&alice.token)).await;
    assert!(r.json["requests"].as_array().unwrap().iter().all(|q| q["status"] != "pending"), "{}", r.text);
    // 問的、給的、拒絕的、收回的：說的都是申請的人，不是決定的人。/ Asked, granted, declined, taken back: all of it about whoever asked, not about who decided.
    assert_eq!(common::log::about(&lab.app, &["access_request", "share"]).await, ["access_request bob", "share bob", "share carol"]);
}

/// 要告訴誰、說什麼，讀好了才寫下去：讀不到就還沒拒絕，再按一次就好；不會拒絕了卻沒有人知道，也沒有記。
/// Whom to tell and what is read before anything is written: while it can't be, nothing is declined yet and trying again does it. No request is declined without anybody knowing or a line in the log.
#[tokio::test]
async fn a_request_is_declined_only_once_people_can_be_told() {
    let Some(scene) = crate::who_gets_what::Scene::start().await else { return };
    scene.change(&scene.alice, scene.share(&scene.alice, &scene.bob, View, &[scene.pi])).await.unwrap();
    let rid = scene.asks(&scene.bob, json!({ "account_ids": [scene.root], "duration_secs": 3600 })).await;
    let db = &scene.lab.app.state.db;
    let deny = async || scene.lab.app.post(&format!("/api/reverse/access-requests/{rid}/deny"), Some(&scene.alice.token), json!({})).await;
    // 誰還能決定申請要看分享的那張表，要的是哪個帳號要看帳號的那張。/ Who else decides requests is in the table of shares, which account is wanted in that of the accounts.
    for table in ["tunnels_tunnelsharing", "authorized_keys_reverseserverusernames"] {
        sqlx::query(&format!("ALTER TABLE {table} RENAME TO away")).execute(&db.write).await.unwrap();
        let r = deny().await;
        sqlx::query(&format!("ALTER TABLE away RENAME TO {table}")).execute(&db.write).await.unwrap();
        let request = db::access_requests::get(db, rid).await.unwrap().unwrap();
        assert_eq!((r.status, request.status.as_str()), (StatusCode::INTERNAL_SERVER_ERROR, "pending"), "{table}: {}", r.text);
    }
    // 要的那個登入帳號在這之間刪掉了：說不出名稱，但還是說它要的是帳號 / the login account that was asked for has been deleted meanwhile: it has no name any more, and that it was an account is still told
    let r = scene.lab.app.delete(&format!("/api/reverse/server/usernames/{}", scene.root), Some(&scene.alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    let mut inbox = scene.inbox(&scene.bob);
    let r = deny().await;
    assert_eq!((r.status, r.json["status"].as_str(), r.json["decided_by"].as_str()), (StatusCode::OK, Some("denied"), Some("alice")), "{}", r.text);
    let log = scene.log(&["access_request"]).await;
    assert!(log.last().is_some_and(|line| line.contains("alice declined bob's request for a deleted account")), "{log:?}");
    let told: Vec<Value> = inbox.all().into_iter().filter(|m| m["action"] == "ACCESS-REQUEST-DECIDED").collect();
    assert!(told.len() == 1 && told[0]["details"].as_str().unwrap().contains("a deleted account"), "{told:?}");
}

/// 核可了一個申請，對方真的用得到什麼時候，就說到什麼時候：自己的分享比核可的先到期，就是它到期的那一刻。通知、核可的回答、兩邊的
/// 清單和紀錄說的是同一個；之後有人改了分享，清單上的跟著變，拿回去了就沒有這個時刻。
/// Whoever asked is told until when they really have it: where their own share ends before the approval does, that is the end. The notice,
/// the approval's answer, both people's lists and the log say the same; when the share is changed later the lists follow, and once it is taken back there is no such moment.
#[tokio::test]
async fn an_approval_says_until_when_it_really_lasts() {
    let Some(s) = crate::who_gets_what::Scene::start().await else { return };
    let ends = util::db_time(chrono::Utc::now() + chrono::Duration::try_minutes(30).unwrap());
    let dave = s.lab.user("dave").await;
    let share = |who: &LabUser, expires_at: Option<String>| Change::Share { tunnel: s.nas, person: who.id, by: s.alice.id, level: View, accounts: [].into(), expires_at };
    s.change(&s.alice, share(&s.bob, Some(ends.clone()))).await.unwrap();
    s.change(&s.alice, share(&s.carol, None)).await.unwrap();
    s.change(&s.alice, share(&dave, Some(ends.clone()))).await.unwrap();
    for (who, share_ends, given_meanwhile) in [(&s.bob, Some(&ends), false), (&s.carol, None, false), (&dave, Some(&ends), true)] {
        let rid = s.asks(who, json!({ "account_ids": [s.root], "permission": "edit", "duration_secs": 7200 })).await;
        // 等的時候，有人直接給了同一個登入帳號：核可了也沒有多什麼，還是只到分享到期。
        // While it waits somebody gives the same login account outright: the approval adds nothing, and it still lasts only as long as the share.
        if given_meanwhile {
            s.change(&s.alice, Change::Edit { tunnel: s.nas, person: who.id, level: None, accounts: Some([s.root].into()), expires_at: None }).await.unwrap();
        }
        let mut inbox = s.inbox(who);
        let r = s.lab.app.post(&format!("/api/reverse/access-requests/{rid}/approve"), Some(&s.alice.token), json!({})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let told: Vec<Value> = inbox.all().into_iter().filter(|m| m["action"] == "ACCESS-REQUEST-DECIDED").collect();
        // 核可自己寫的時間：兩小時後。/ The approval's own end: two hours from now.
        let own_end = db::access_requests::get(&s.lab.app.state.db, rid).await.unwrap().unwrap().ends_at.unwrap();
        // 沒有比較早的，就是核可的那個時間。/ With nothing that ends earlier it is the approval's own.
        let end = share_ends.unwrap_or(&own_end);
        let (at, minutes) = (json!(util::db_to_iso_utc_z(end)), util::utc_minutes(end));
        assert!(told.len() == 1 && told[0]["ends_at"] == at && told[0]["details"].as_str().unwrap().ends_with(&format!("root and Edit permission until {minutes}")), "{}: {told:?}, not {at}", who.username);
        let log = s.log(&["access_request"]).await;
        assert!(log.last().is_some_and(|line| line.ends_with(&format!("request for root and Edit permission until {minutes}"))), "{}: {log:?}, not {minutes}", who.username);
        assert_eq!(r.json["ends_at"], at, "{}: the approval's answer", who.username);
        let list = async |reader: &LabUser| s.lab.app.get(&format!("/api/reverse/server/{}/access-requests", s.nas), Some(&reader.token)).await.json;
        let of = |list: &Value, id: i64| list.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap_or_else(|| panic!("{list}")).clone();
        let both = async |what: &str, at: Value, raised: &Value| {
            let (theirs, mine) = (list(&s.alice).await, list(who).await);
            assert_eq!((&of(&theirs["requests"], rid)["ends_at"], &of(&mine["requests"], rid)["ends_at"]), (&at, &at), "{}: {what}", who.username);
            // 申請的視窗上，提高的權限和那個帳號的標籤說的也是同一個時候；直接給的沒有期限。/ Where they ask, the raised permission and the account's own label say that moment too; given outright, it has none.
            assert_eq!(&mine["permission_until"], raised, "{}: {what}, the permission", who.username);
            assert_eq!(of(&mine["accounts"], s.root)["until"], if given_meanwhile { Value::Null } else { at }, "{}: {what}, the account's label", who.username);
        };
        both("in both lists", at.clone(), &at).await;
        // 之後分享改成沒有期限：核可的回到自己的時間。/ The share is given no end afterwards: the approval's own end counts again.
        let edit = |expires_at, accounts| Change::Edit { tunnel: s.nas, person: who.id, level: None, accounts, expires_at };
        s.change(&s.alice, edit(Some(None), None)).await.unwrap();
        let at = json!(util::db_to_iso_utc_z(&own_end));
        both("once the share has no end", at.clone(), &at).await;
        s.change(&s.alice, edit(None, Some([].into()))).await.unwrap();
        both("once the account is taken back", Value::Null, &at).await;
    }
}

/// 核可的時候，申請要的登入帳號有的已經刪掉了：給了什麼就說什麼，不說給不出去的；全都不在了，也不會說成有給。
/// A login account asked for has been deleted by the time the request is approved: what is told and logged is what was given, not what couldn't be; and with all of it gone, nothing is said to be given.
#[tokio::test]
async fn an_approval_tells_what_was_really_given() {
    let Some(scene) = crate::who_gets_what::Scene::start().await else { return };
    scene.change(&scene.alice, scene.share(&scene.alice, &scene.bob, View, &[])).await.unwrap();
    scene.change(&scene.alice, scene.share(&scene.alice, &scene.carol, View, &[])).await.unwrap();
    let both = scene.asks(&scene.bob, json!({ "account_ids": [scene.pi, scene.root], "duration_secs": 3600 })).await;
    let gone = scene.asks(&scene.carol, json!({ "account_ids": [scene.root], "duration_secs": 3600 })).await;
    let r = scene.lab.app.delete(&format!("/api/reverse/server/usernames/{}", scene.root), Some(&scene.alice.token)).await;
    assert!(r.status.is_success(), "{}", r.text);
    for (rid, who, given) in [(both, &scene.bob, "pi"), (gone, &scene.carol, "nothing that is still there")] {
        let mut inbox = scene.inbox(who);
        let r = scene.lab.app.post(&format!("/api/reverse/access-requests/{rid}/approve"), Some(&scene.alice.token), json!({})).await;
        assert_eq!((r.status, r.json["status"].as_str()), (StatusCode::OK, Some("approved")), "{}", r.text);
        let told: Vec<Value> = inbox.all().into_iter().filter(|m| m["action"] == "ACCESS-REQUEST-DECIDED").collect();
        assert!(told.len() == 1 && told[0]["details"].as_str().unwrap().starts_with(&format!("alice approved your request on \"nas\": {given} until ")), "{told:?}");
        let log = scene.log(&["access_request"]).await;
        assert!(log.last().is_some_and(|line| line.contains(&format!("alice approved {}'s request for {given} until ", who.username))), "{log:?}");
    }
}
