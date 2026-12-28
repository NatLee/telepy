//! 管理員建立帳號：三種第一次登入（設定連結、Google、臨時密碼）、角色與群組、名稱與 email 的檢查、使用者清單的
//! 「等著第一次登入」，以及 Google 邀請只認驗證過的完整 email。
//! Administrators create accounts: the three first sign-ins (setup link, Google, temporary password), roles and
//! groups, the name and email checks, the user list's "waiting for the first sign-in", and Google invites matching
//! only the whole verified email.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::TestApp;
use telepy_server::api::auth::google_sign_in;
use telepy_server::auth::google::GoogleClaims;
use telepy_server::client_ip::ClientMeta;
use telepy_server::db;

fn claims(email: &str, sub: &str, verified: bool) -> GoogleClaims {
    GoogleClaims { sub: sub.into(), email: Some(email.into()), given_name: None, family_name: None, email_verified: Some(verified), iat: None }
}

async fn with_google() -> TestApp {
    common::spawn_with(|c| c.google_client_id = Some("test-client.apps.googleusercontent.com".into())).await
}

fn listed<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["users"].as_array().unwrap().iter().find(|u| u["username"] == name).unwrap_or_else(|| panic!("{name} not listed"))
}

#[tokio::test]
async fn an_admin_creates_an_account_with_a_setup_link_roles_and_groups() {
    let app = common::spawn().await;
    let (admin, bob) = app.admin_and_user("root", "bob").await;
    let r = app.post("/api/access/groups", Some(&admin), json!({"name": "ops"})).await;
    let role = r.json["created_id"].as_i64().unwrap();
    let r = app.post("/api/access/share-groups", Some(&admin), json!({"name": "sre"})).await;
    let group = r.json["created_id"].as_i64().unwrap();

    let r = app.post("/api/user/users", Some(&bob), json!({"username": "alice"})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    for (body, field) in [
        (json!({"username": ""}), "username"),
        (json!({"username": "al ice"}), "username"),
        (json!({"username": "bob"}), "username"),
        (json!({"username": "alice", "email": "not-an-email"}), "email"),
        (json!({"username": "alice", "roles": [9999]}), "roles"),
        (json!({"username": "alice", "groups": [role]}), "groups"),
        (json!({"username": "alice", "sign_in": "magic"}), "sign_in"),
    ] {
        let r = app.post("/api/user/users", Some(&admin), body.clone()).await;
        assert!(r.json[field].is_array(), "{body} → {}", r.text);
    }
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "alice", "expires_in": 10})).await;
    assert_eq!(r.json["code"], "bad_expiry", "{}", r.text);

    let before: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM telepy_gateway_event").fetch_one(&app.state.db.read).await.unwrap();
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "alice", "email": " alice@corp.example ", "roles": [role], "groups": [group], "expires_in": 5400})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!((r.json["user"]["username"].as_str(), r.json["user"]["email"].as_str(), r.json["user"]["is_superuser"].as_bool()), (Some("alice"), Some("alice@corp.example"), Some(false)));
    let token = r.json["link"]["token"].as_str().unwrap().to_string();
    assert!(r.json["link"]["path"].as_str().unwrap().ends_with(&token));
    let alice = r.json["user"]["id"].as_i64().unwrap();
    let members: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM telepy_user_group_member WHERE user_id = ? ORDER BY group_id").bind(alice).fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(members, vec![role, group]);
    // 帳號一行，連結說在裡面；群組多了誰，另外說在群組那一行。/ One line for the account, its link told in it; who joined the group is told in the group's own.
    let lines: Vec<(String, String)> = sqlx::query_as("SELECT event, message FROM telepy_gateway_event WHERE id > ? ORDER BY id").bind(before).fetch_all(&app.state.db.read).await.unwrap();
    let told: Vec<(&str, &str)> = lines.iter().map(|(kind, text)| (kind.as_str(), text.as_str())).collect();
    assert_eq!(told, [
        ("user_created", "root created alice (signs in with a setup link, valid for 90 minutes; roles \"ops\"; groups \"sre\")"),
        ("share_group", "root changed the group \"sre\": added alice"),
    ]);
    let links = async || sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'password_link' ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();

    // 清單：等著用連結第一次登入。/ The list: waiting for the first sign-in with the link.
    let list = app.get("/api/user/users", Some(&admin)).await.json;
    assert_eq!(listed(&list, "alice")["sign_in_pending"], json!({"kind": "link"}));
    assert!(listed(&list, "bob")["sign_in_pending"].is_null());

    // 連結頁：「設定帳號」，設好就能登入。/ The link page says "set up"; then the password works.
    let r = app.post("/api/auth/password-link/check", None, json!({"token": token})).await;
    assert_eq!((r.json["username"].as_str(), r.json["purpose"].as_str()), (Some("alice"), Some("setup")), "{}", r.text);
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": token, "password": "alice picks this"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(links().await, ["alice set a password with the setup link"]);
    let r = app.post("/api/auth/token", None, json!({"username": "alice", "password": "alice picks this"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let list = app.get("/api/user/users", Some(&admin)).await.json;
    assert!(listed(&list, "alice")["sign_in_pending"].is_null());
    // 之後再發的連結是「重設」。/ A later link is a reset.
    let r = app.post(&format!("/api/user/users/{alice}/password-link"), Some(&admin), json!({})).await;
    let token = r.json["token"].as_str().unwrap();
    assert_eq!(app.post("/api/auth/password-link/check", None, json!({"token": token})).await.json["purpose"], "reset");

    // 管理員帳號 + 臨時密碼：第一次登入先換密碼。/ An administrator with a temporary password replaces it first.
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "carl", "is_superuser": true, "sign_in": "temporary", "password": "carl"})).await;
    assert_eq!(r.json["rule"], "too_short", "{}", r.text);
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "carl", "is_superuser": true, "sign_in": "temporary", "password": "Temp-4821-pass"})).await;
    assert_eq!((r.status, r.json["temporary"].as_bool(), r.json["user"]["is_superuser"].as_bool()), (StatusCode::CREATED, Some(true), Some(true)), "{}", r.text);
    assert!(r.json["temporary_expires_at"].is_string(), "a new account's temporary password has an end too: {}", r.text);
    assert!(r.json["link"].is_null());
    let ev: String = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'user_created' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(ev, "root created the administrator carl (signs in with a temporary password, valid for 7 days)");
    let r = app.post("/api/auth/token", None, json!({"username": "carl", "password": "Temp-4821-pass"})).await;
    let web = r.json["access_token"].as_str().unwrap();
    assert_eq!(app.get("/api/auth/user/profile", Some(web)).await.json["mfa_missing"], json!(["password"]));
}

#[tokio::test]
async fn a_google_invite_links_the_first_sign_in_with_exactly_that_verified_email() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "gina", "sign_in": "google", "email": "gina@gmail.com"})).await;
    assert_eq!(r.json["code"], "google_not_configured", "{}", r.text);

    let app = with_google().await;
    let admin = app.login("root", "pw").await;
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "gina", "sign_in": "google"})).await;
    assert!(r.json["email"].is_array(), "{}", r.text);
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "gina", "sign_in": "google", "email": "gina@corp.example"})).await;
    assert!(r.json["email"][0].as_str().unwrap().contains("corp.example"), "{}", r.text);
    // 名字故意跟 email 不一樣：邀請看 email，不看名字。/ The name differs from the email on purpose.
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "gina", "sign_in": "google", "email": "Gina.Lu@gmail.com"})).await;
    assert_eq!((r.status, r.json["google"]["email"].as_str()), (StatusCode::CREATED, Some("Gina.Lu@gmail.com")), "{}", r.text);
    let gina = r.json["user"]["id"].as_i64().unwrap();
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "gina2", "sign_in": "google", "email": "gina.lu@GMAIL.com"})).await;
    assert!(r.json["email"].is_array(), "one invite per address: {}", r.text);
    let list = app.get("/api/user/users", Some(&admin)).await.json;
    assert_eq!(listed(&list, "gina")["sign_in_pending"], json!({"kind": "google", "email": "Gina.Lu@gmail.com"}));

    // 沒驗證的 email 不算；別的地址照舊（註冊關著）。/ An unverified email doesn't count; another address is refused as before.
    let e = google_sign_in(&app.state, claims("gina.lu@gmail.com", "g-gina", false), &ClientMeta::default()).await.unwrap_err();
    assert_eq!(e.body["code"], "google_email_unverified");
    let e = google_sign_in(&app.state, claims("gina.other@gmail.com", "g-other", true), &ClientMeta::default()).await.unwrap_err();
    assert_eq!(e.body["code"], "registration_closed");
    let ok = google_sign_in(&app.state, claims("gina.lu@gmail.com", "g-gina", true), &ClientMeta::default()).await.unwrap();
    assert!(ok["access_token"].is_string(), "{ok}");
    assert!(db::passwords::google_invite_for(&app.state.db, gina).await.unwrap().is_none());
    assert_eq!(db::users::social_for(&app.state.db, gina, "google").await.unwrap().map(|s| s.unique_id), Some("g-gina".into()));
    // 再登入一次：照 sub 找到同一個帳號。/ Signing in again finds the same account by sub.
    assert!(google_sign_in(&app.state, claims("gina.lu@gmail.com", "g-gina", true), &ClientMeta::default()).await.unwrap()["access_token"].is_string());
    let ev: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event IN ('user_created', 'google_link') ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(ev, ["root created gina (signs in with Google)", "gina was linked to Google sign-in by their verified email (gina.lu@gmail.com)"]);
}

#[tokio::test]
async fn the_server_command_creates_accounts() {
    let app = with_google().await;
    let _admin = app.login("root", "pw").await;
    use telepy_server::api::passwords::create_command;
    assert_eq!(create_command(&app.state, "root", None, false, false, "3d").await.unwrap(), 1);
    assert_eq!(create_command(&app.state, "bad name", None, false, false, "3d").await.unwrap(), 1);
    assert_eq!(create_command(&app.state, "ivy", None, false, false, "9d").await.unwrap(), 1);
    assert_eq!(create_command(&app.state, "ivy", None, true, false, "24h").await.unwrap(), 0);
    let ivy = db::users::by_username(&app.state.db, "ivy").await.unwrap().unwrap();
    assert!(ivy.is_superuser);
    assert!(db::passwords::live_link(&app.state.db, ivy.id).await.unwrap().is_some());
    assert_eq!(create_command(&app.state, "jo", None, false, true, "3d").await.unwrap(), 1, "--google needs --email");
    assert_eq!(create_command(&app.state, "jo", Some("jo@gmail.com"), false, true, "3d").await.unwrap(), 0);
    let jo = db::users::by_username(&app.state.db, "jo").await.unwrap().unwrap();
    assert_eq!(db::passwords::google_invite_for(&app.state.db, jo.id).await.unwrap().map(|i| i.email), Some("jo@gmail.com".into()));
    let ev: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event IN ('user_created', 'password_link') ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(ev, ["telepy-server (command line) created the administrator ivy (signs in with a setup link, valid for 1 day)", "telepy-server (command line) created jo (signs in with Google)"]);
}
