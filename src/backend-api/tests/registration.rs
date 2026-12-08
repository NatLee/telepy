//! 自己註冊的三種模式（關閉 / 要核准 / 開放）、名稱與密碼規則、頻率與等待上限、核准（角色與群組）與拒絕（7 天後刪）、
//! Google 註冊等核准、登入頁的提示，以及升級時已開放的站維持開放。
//! Self-registration's three modes (closed / approval / open), the name and password rules, the rate and waiting
//! caps, approving (roles and groups) and declining (deleted after 7 days), Google sign-ups waiting for approval, the
//! sign-in page's hint, and sites that were open staying open on upgrade.
mod common;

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
    let gone = db::registrations::purge_declined(&app.state.db, &telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::days(7))).await.unwrap();
    assert_eq!(gone, 1);
    assert!(db::users::by_username(&app.state.db, "bob").await.unwrap().is_none());

    // 開放：直接開通。/ Open: active at once.
    settings(&app, &admin, json!({"registration_approval": false})).await;
    assert_eq!(mode(&app).await, "open");
    let r = sign_up(&app, "carl", "carl-password").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(sign_in(&app, "carl", "carl-password").await.status, StatusCode::OK);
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
    let claims = || GoogleClaims { sub: "g-dora".into(), email: Some("dora@gmail.com".into()), given_name: None, family_name: None, email_verified: Some(true) };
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
