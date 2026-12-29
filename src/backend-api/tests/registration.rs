//! 自己註冊的三種模式（關閉 / 要核准 / 開放）、名稱與密碼規則、頻率與等待上限、核准（角色與群組）與拒絕（7 天後刪）、
//! Google 註冊等核准、登入頁的提示，以及升級時已開放的站維持開放。
//! Self-registration's three modes (closed / approval / open), the name and password rules, the rate and waiting
//! caps, approving (roles and groups) and declining (deleted after 7 days), Google sign-ups waiting for approval, the
//! sign-in page's hint, and sites that were open staying open on upgrade.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::TestApp;
use telepy_server::api::auth::google_sign_in;
use telepy_server::auth::google::GoogleClaims;
use telepy_server::client_ip::ClientMeta;
use telepy_server::db;

async fn sign_up(app: &TestApp, username: &str, password: &str) -> common::Resp {
    app.post("/api/auth/register", None, json!({"username": username, "password": password, "note": "From the ops team"})).await
}

async fn sign_in(app: &TestApp, username: &str, password: &str) -> common::Resp {
    app.post("/api/auth/token", None, json!({"username": username, "password": password})).await
}

async fn settings(app: &TestApp, admin: &str, body: Value) {
    let r = app.post("/api/site/settings", Some(admin), body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

async fn mode(app: &TestApp) -> String {
    app.get("/api/auth/sign-in-page", None).await.json["registration"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn sign_ups_wait_for_approval_by_default_and_admins_approve_or_decline() {
    let app = common::spawn().await;
    // 第一個帳號：不管模式，直接開通、成為管理員（密碼照規則）。/ The first account gets in directly and is the admin.
    let r = sign_up(&app, "root", "pw").await;
    assert_eq!(r.json["code"], "password_rule", "{}", r.text);
    let r = sign_up(&app, "root", "rootroot-pass").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let admin = sign_in(&app, "root", "rootroot-pass").await.json["access_token"].as_str().unwrap().to_string();
    assert_eq!(mode(&app).await, "closed");
    assert_eq!(sign_up(&app, "alice", "alice-password").await.status, StatusCode::BAD_REQUEST);

    // 打開註冊：預設要核准。/ Registration on: approval is the default.
    settings(&app, &admin, json!({"allow_registration": true})).await;
    assert_eq!(mode(&app).await, "approval");
    let r = sign_up(&app, "al ice", "alice-password").await;
    assert!(r.json["username"].is_array(), "{}", r.text);
    let r = sign_up(&app, "alice", "alice-password").await;
    assert_eq!((r.status, r.json["status"].as_str()), (StatusCode::ACCEPTED, Some("pending")), "{}", r.text);
    let r = sign_up(&app, "alice", "alice-password").await;
    assert!(r.json["username"].is_array(), "the name is taken while waiting: {}", r.text);
    // 密碼對了才說在等；錯的照舊。/ The waiting note only after the right password.
    assert_eq!(sign_in(&app, "alice", "nope-nope").await.status, StatusCode::UNAUTHORIZED);
    let r = sign_in(&app, "alice", "alice-password").await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("registration_pending")), "{}", r.text);
    let ev: String = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'registration'").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(ev, "alice asked for an account (with a password)");

    let list = app.get("/api/user/registrations", Some(&admin)).await.json;
    assert_eq!(list["pending"], 1);
    assert_eq!((list["registrations"][0]["username"].as_str(), list["registrations"][0]["note"].as_str()), (Some("alice"), Some("From the ops team")));
    let users = app.get("/api/user/users", Some(&admin)).await.json;
    let alice_row = users["users"].as_array().unwrap().iter().find(|u| u["username"] == "alice").unwrap().clone();
    assert_eq!((alice_row["registration"].as_str(), alice_row["is_active"].as_bool()), (Some("pending"), Some(false)));
    let alice = alice_row["id"].as_i64().unwrap();

    // 核准，順便放進角色與群組。/ Approve into a role and a group.
    let role = app.post("/api/access/groups", Some(&admin), json!({"name": "ops"})).await.json["created_id"].as_i64().unwrap();
    let group = app.post("/api/access/share-groups", Some(&admin), json!({"name": "sre"})).await.json["created_id"].as_i64().unwrap();
    let r = app.post(&format!("/api/user/registrations/{alice}/approve"), Some(&admin), json!({"roles": [role], "groups": [group]})).await;
    assert_eq!((r.status, r.json["is_active"].as_bool()), (StatusCode::OK, Some(true)), "{}", r.text);
    assert_eq!(sign_in(&app, "alice", "alice-password").await.status, StatusCode::OK);
    let members: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM telepy_user_group_member WHERE user_id = ? ORDER BY group_id").bind(alice).fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(members, vec![role, group]);
    let r = app.post(&format!("/api/user/registrations/{alice}/approve"), Some(&admin), json!({})).await;
    assert_eq!(r.json["code"], "not_pending", "{}", r.text);

    // 拒絕：保留 7 天（名稱占著、本人看得到），之後連帳號一起刪。/ Decline: kept 7 days, then deleted with the account.
    assert_eq!(sign_up(&app, "bob", "bob-password").await.status, StatusCode::ACCEPTED);
    let bob = db::users::by_username(&app.state.db, "bob").await.unwrap().unwrap().id;
    let r = app.post(&format!("/api/user/registrations/{bob}/decline"), Some(&admin), json!({"reason": "Not on the team"})).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    let r = sign_in(&app, "bob", "bob-password").await;
    assert_eq!((r.json["code"].as_str(), r.json["reason"].as_str()), (Some("registration_declined"), Some("Not on the team")), "{}", r.text);
    assert!(sign_up(&app, "bob", "bob-password").await.json["username"].is_array());
    sqlx::query("UPDATE telepy_registration SET decided_at = ? WHERE user_id = ?")
        .bind(telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::days(8)))
        .bind(bob)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    // 每小時的清理把帳號刪掉，並且說一聲；下一個小時沒有東西可刪，也就沒有那一行。
    // The hourly clean-up deletes the account and says so; the next hour there is nothing to delete, and no line.
    let hour = async || common::lines_of(&app, db::retention::round(&app.state.db, app.state.gateway.event_log())).await;
    let (done, lines) = hour().await;
    done.unwrap();
    assert_eq!(lines, common::line("registration", "Telepy itself deleted the account bob: its sign-up was declined over 7 days ago"));
    assert!(db::users::by_username(&app.state.db, "bob").await.unwrap().is_none());
    assert_eq!(hour().await.1, vec![]);

    // 開放：直接開通。/ Open: active at once.
    settings(&app, &admin, json!({"registration_approval": false})).await;
    assert_eq!(mode(&app).await, "open");
    let r = sign_up(&app, "carl", "carl-password").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(sign_in(&app, "carl", "carl-password").await.status, StatusCode::OK);
    // 稽核日誌：每個帳號怎麼來的；要核准的那兩個，問的和答的各一行。
    // The audit log: how each account came to be; for the two that needed approval, the question and the answer, a line each.
    let said: Vec<(String, String)> = sqlx::query_as("SELECT event, message FROM telepy_gateway_event WHERE event IN ('user_created', 'registration') ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    let said: Vec<(&str, &str)> = said.iter().map(|(kind, text)| (kind.as_str(), text.as_str())).collect();
    assert_eq!(
        said,
        [
            ("user_created", "root signed up with a password: the first account, so an administrator"),
            ("registration", "alice asked for an account (with a password)"),
            ("registration", "root approved alice's sign-up; roles \"ops\"; groups \"sre\""),
            ("registration", "bob asked for an account (with a password)"),
            ("registration", "root declined bob's sign-up: Not on the team"),
            ("registration", "Telepy itself deleted the account bob: its sign-up was declined over 7 days ago"),
            ("user_created", "carl signed up with a password"),
        ]
    );
}

#[tokio::test]
async fn sign_ups_are_capped_per_address_and_while_many_wait() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    settings(&app, &admin, json!({"allow_registration": true})).await;
    for i in 0..5 {
        assert_eq!(sign_up(&app, &format!("user{i}"), "a-long-password").await.status, StatusCode::ACCEPTED);
    }
    let r = sign_up(&app, "user5", "a-long-password").await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many_signups")), "{}", r.text);

    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    settings(&app, &admin, json!({"allow_registration": true})).await;
    let now = telepy_server::util::now_db();
    for i in 0..db::registrations::MAX_PENDING {
        sqlx::query("INSERT INTO telepy_registration (user_id, method, requested_at) VALUES (?, 'password', ?)").bind(10_000 + i).bind(&now).execute(&app.state.db.write).await.unwrap();
    }
    let r = sign_up(&app, "late", "a-long-password").await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many_pending")), "{}", r.text);
}

#[tokio::test]
async fn a_google_sign_up_waits_for_approval_too() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    settings(&app, &admin, json!({"allow_registration": true})).await;
    let claims = || GoogleClaims { sub: "g-dora".into(), email: Some("dora@gmail.com".into()), given_name: None, family_name: None, email_verified: Some(true), iat: None };
    let e = google_sign_in(&app.state, claims(), &ClientMeta::default()).await.unwrap_err();
    assert_eq!(e.body["code"], "registration_pending", "{}", e.body);
    let dora = db::users::by_username(&app.state.db, "dora").await.unwrap().unwrap();
    assert!(!dora.is_active);
    let e = google_sign_in(&app.state, claims(), &ClientMeta::default()).await.unwrap_err();
    assert_eq!(e.body["code"], "registration_pending", "the same Google account, still waiting");
    let r = app.post(&format!("/api/user/registrations/{}/approve", dora.id), Some(&admin), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(google_sign_in(&app.state, claims(), &ClientMeta::default()).await.unwrap()["access_token"].is_string());
}

/// 用 Google 註冊的帳號，稽核日誌也有一行；再登入一次沒有。
/// An account that signs up with Google has its line in the audit log as well; signing in again has none.
#[tokio::test]
async fn the_log_tells_of_an_account_made_with_google() {
    let app = common::spawn().await;
    let claims = |sub: &str, email: &str| GoogleClaims { sub: sub.into(), email: Some(email.into()), given_name: None, family_name: None, email_verified: Some(true), iat: None };
    google_sign_in(&app.state, claims("g-nat", "nat@gmail.com"), &ClientMeta::default()).await.unwrap();
    let open = [("allow_registration", true), ("registration_approval", false)].map(|(name, on)| (name, db::settings::SettingValue::Bool(on)));
    db::settings::save(&app.state.db, open.into(), None).await.unwrap().unwrap();
    for _ in 0..2 {
        google_sign_in(&app.state, claims("g-dora", "dora@gmail.com"), &ClientMeta::default()).await.unwrap();
    }
    let said: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'user_created' ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(said, ["nat signed up with Google: the first account, so an administrator", "dora signed up with Google"]);
}

#[tokio::test]
async fn a_site_that_was_open_stays_open_after_the_upgrade() {
    let app = common::spawn().await;
    let _ = app.login("root", "pw").await;
    sqlx::query("DELETE FROM telepy_data_migration WHERE name = ?").bind(db::schema::REGISTRATION_KEEPS_OPEN).execute(&app.state.db.write).await.unwrap();
    sqlx::query("UPDATE site_settings_sitesettings SET allow_registration = 1, registration_approval = 1").execute(&app.state.db.write).await.unwrap();
    db::schema::run_data_migrations(&app.state.db.write).await.unwrap();
    assert_eq!(mode(&app).await, "open");
    // 一次就好：之後管理員改成要核准，不會被改回去。/ Once only: an admin choosing approval later is kept.
    sqlx::query("UPDATE site_settings_sitesettings SET registration_approval = 1").execute(&app.state.db.write).await.unwrap();
    db::schema::run_data_migrations(&app.state.db.write).await.unwrap();
    assert_eq!(mode(&app).await, "approval");
}

/// 等核准的帳號從建立那一刻就是停用的，而且帳號、Google 連結、申請是同一個交易：申請寫不進去就什麼都不留
/// （以前是先建一個啟用的帳號再停用它）。
/// A waiting account is disabled from the moment it exists, and the account, its Google link and the request are one
/// transaction: when the request can't be written nothing is left behind (the account used to be created enabled and
/// then switched off).
#[tokio::test]
async fn a_waiting_account_is_never_usable_and_a_failed_request_leaves_nothing() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    settings(&app, &admin, json!({"allow_registration": true})).await;
    let new = db::users::NewUser { username: "gina", password_hash: "!none", email: "gina@gmail.com", first_name: "", last_name: "" };
    let gina = db::registrations::create_account(&app.state.db, new, "google", Some("g-gina"), "", None).await.unwrap();
    assert!(!gina.is_active);
    let r = db::registrations::get(&app.state.db, gina.id).await.unwrap().unwrap();
    assert_eq!((r.pending(), r.method.as_str(), r.email.as_str()), (true, "google", "gina@gmail.com"));
    assert!(db::users::social_for(&app.state.db, gina.id, "google").await.unwrap().is_some());

    // 申請寫不進去：帳號也不會留下。/ The request can't be written: no account either.
    sqlx::query("CREATE TRIGGER no_requests BEFORE INSERT ON telepy_registration BEGIN SELECT RAISE(ABORT, 'no requests today'); END").execute(&app.state.db.write).await.unwrap();
    let r = sign_up(&app, "eve", "eves-password").await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    assert!(db::users::by_username(&app.state.db, "eve").await.unwrap().is_none(), "no account without its request");
    let claims = GoogleClaims { sub: "g-henry".into(), email: Some("henry@gmail.com".into()), given_name: None, family_name: None, email_verified: Some(true), iat: None };
    assert!(google_sign_in(&app.state, claims, &ClientMeta::default()).await.is_err());
    assert!(db::users::by_username(&app.state.db, "henry").await.unwrap().is_none());
    assert!(db::users::social_by_uid(&app.state.db, "google", "g-henry").await.unwrap().is_none(), "no Google link without its account");
}

/// 管理員用使用者清單的開關直接啟用一個還在等（或被拒絕）的帳號：申請跟著結束。被拒絕的帳號用過之後再停用，
/// 7 天清理不會把它刪掉；清理也只刪從來沒登入過的。
/// An administrator enabling a waiting (or declined) account with the user list's switch ends its request. A declined
/// account that was used and disabled again is not deleted by the 7-day purge, which only takes accounts that never
/// signed in.
#[tokio::test]
async fn enabling_a_sign_up_from_the_user_list_ends_its_request() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    settings(&app, &admin, json!({"allow_registration": true})).await;
    let mut ids = std::collections::HashMap::new();
    for name in ["alice", "bob", "carl"] {
        assert_eq!(sign_up(&app, name, "a-long-password").await.status, StatusCode::ACCEPTED);
        ids.insert(name, db::users::by_username(&app.state.db, name).await.unwrap().unwrap().id);
    }
    for name in ["bob", "carl"] {
        assert_eq!(app.post(&format!("/api/user/registrations/{}/decline", ids[name]), Some(&admin), json!({})).await.status, StatusCode::NO_CONTENT);
    }
    let last_event = || async { sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'registration' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap() };

    // 還在等的：啟用 = 收下申請。/ A waiting one: enabling accepts it.
    let r = app.post(&format!("/api/user/users/{}", ids["alice"]), Some(&admin), json!({"is_active": true})).await;
    assert_eq!((r.status, r.json["is_active"].as_bool(), r.json["registration"].is_null()), (StatusCode::OK, Some(true), true), "{}", r.text);
    assert!(db::registrations::get(&app.state.db, ids["alice"]).await.unwrap().is_none());
    assert_eq!(app.get("/api/user/registrations", Some(&admin)).await.json["pending"], 0);
    assert_eq!(last_event().await, "root enabled alice, whose sign-up was waiting for approval");
    assert_eq!(sign_in(&app, "alice", "a-long-password").await.status, StatusCode::OK);
    let r = app.post(&format!("/api/user/registrations/{}/approve", ids["alice"]), Some(&admin), json!({})).await;
    assert_eq!(r.json["code"], "not_pending", "{}", r.text);

    // 被拒絕的：啟用、用過、再停用，過了 7 天也還在。/ A declined one: enabled, used, disabled again, and still there after 7 days.
    let r = app.post(&format!("/api/user/users/{}", ids["bob"]), Some(&admin), json!({"is_active": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(last_event().await, "root enabled bob, whose sign-up had been declined");
    assert_eq!(sign_in(&app, "bob", "a-long-password").await.status, StatusCode::OK);
    assert_eq!(app.post(&format!("/api/user/users/{}", ids["bob"]), Some(&admin), json!({"is_active": false})).await.status, StatusCode::OK);
    // 被拒絕、但帳號登入過（例如申請列是後來才出現的舊資料）：清理只收申請，不刪帳號。
    // Declined, but the account has signed in before: the purge takes the request and leaves the account.
    sqlx::query("UPDATE auth_user SET last_login = ? WHERE id = ?").bind(telepy_server::util::now_db()).bind(ids["carl"]).execute(&app.state.db.write).await.unwrap();
    let later = telepy_server::util::db_time(chrono::Utc::now() + chrono::Duration::days(1));
    assert_eq!(db::registrations::purge_declined(&app.state.db, &later).await.unwrap(), Vec::<String>::new());
    for name in ["bob", "carl"] {
        assert!(db::users::by_username(&app.state.db, name).await.unwrap().is_some(), "{name} is kept");
        assert!(db::registrations::get(&app.state.db, ids[name]).await.unwrap().is_none());
    }
}

/// 「這個名稱有人用了」也有上限：同一個來源一小時 30 次，之後跟註冊太多次一樣是 429。
/// "This name is taken" is capped as well: 30 an hour from one source, then the same 429 as too many sign-ups.
#[tokio::test]
async fn asking_which_names_are_taken_is_capped_too() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    settings(&app, &admin, json!({"allow_registration": true})).await;
    for i in 0..30 {
        let r = sign_up(&app, "root", "a-long-password").await;
        assert!(r.json["username"].is_array(), "#{i}: {}", r.text);
    }
    let r = sign_up(&app, "root", "a-long-password").await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many_signups")), "{}", r.text);
    assert!(r.json["retry_after"].as_u64().is_some_and(|s| s > 0), "{}", r.text);
}
