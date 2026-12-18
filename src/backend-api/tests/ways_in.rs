//! 一個帳號至少留一個登入方式：刪最後一把 passkey、管理員重設兩步驟、解除單一登入、刪除或關掉提供者都擋得住，
//! 關掉的提供者與沒設好的 Google 不算一個方式。
//! An account always keeps a way in: deleting its last passkey, an admin's two-step reset, unlinking single sign-on,
//! deleting or switching off a provider are all refused when nothing would be left; a switched-off provider and an
//! unconfigured Google don't count as a way in.
use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse, Url};

use common::TestApp;
use telepy_server::db;

const ORIGIN: &str = "https://telepy.test";

async fn app_with_public_url() -> TestApp {
    let mut app = common::spawn().await;
    let mut config = app.state.config.clone();
    config.public_url = Some(ORIGIN.into());
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    app
}

struct Browser(WebauthnAuthenticator<SoftPasskey>);

impl Browser {
    fn new() -> Self {
        Self(WebauthnAuthenticator::new(SoftPasskey::new(true)))
    }
    fn create(&mut self, options: &Value) -> Value {
        let ccr: CreationChallengeResponse = serde_json::from_value(json!({ "publicKey": options["publicKey"] })).unwrap();
        serde_json::to_value(self.0.do_registration(Url::parse(ORIGIN).unwrap(), ccr).unwrap()).unwrap()
    }
    fn get(&mut self, options: &Value) -> Value {
        let rcr: RequestChallengeResponse = serde_json::from_value(json!({ "publicKey": options["publicKey"] })).unwrap();
        serde_json::to_value(self.0.do_authentication(Url::parse(ORIGIN).unwrap(), rcr).unwrap()).unwrap()
    }
}

async fn reauth(app: &TestApp, token: &str, browser: &mut Browser) -> Value {
    let opts = app.post("/api/auth/mfa/reauth/options", Some(token), json!({})).await;
    assert_eq!(opts.status, StatusCode::OK, "{}", opts.text);
    json!({"method": "passkey", "challenge_id": opts.json["challenge_id"], "credential": browser.get(&opts.json)})
}

async fn add_passkey(app: &TestApp, token: &str, browser: &mut Browser, name: &str, reauth: Option<Value>) -> i64 {
    let opts = app.post("/api/auth/passkeys/register/options", Some(token), json!({ "reauth": reauth })).await;
    assert_eq!(opts.status, StatusCode::OK, "{}", opts.text);
    let credential = browser.create(&opts.json);
    let r = app.post("/api/auth/passkeys/register", Some(token), json!({"challenge_id": opts.json["challenge_id"], "name": name, "credential": credential})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["passkey"]["id"].as_i64().unwrap()
}

async fn passwordless(app: &TestApp, username: &str) -> (i64, String) {
    let hash = telepy_server::auth::password::unusable_password();
    let id = db::users::create(&app.state.db, db::users::NewUser { username, password_hash: &hash, email: "", first_name: "", last_name: "" }).await.unwrap().id;
    let meta = telepy_server::client_ip::ClientMeta { ip: Some("203.0.113.9".into()), user_agent: None };
    let pair = telepy_server::auth::sessions::issue(&app.state, id, &meta, "passkey", None).await.unwrap();
    (id, pair["access_token"].as_str().unwrap().to_string())
}

async fn provider(app: &TestApp, slug: &str, enabled: bool) -> i64 {
    let now = telepy_server::util::now_db();
    sqlx::query("INSERT INTO telepy_oidc_provider (slug, name, issuer, client_id, enabled, created_at, updated_at) VALUES (?, ?, 'https://idp.test', 'telepy', ?, ?, ?)")
        .bind(slug)
        .bind(format!("{slug} SSO"))
        .bind(enabled)
        .bind(&now)
        .bind(&now)
        .execute(&app.state.db.write)
        .await
        .unwrap()
        .last_insert_rowid()
}

async fn link(app: &TestApp, user_id: i64, provider_id: i64) {
    sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES (?, ?, ?)")
        .bind(format!("oidc:{provider_id}"))
        .bind(format!("sub-{user_id}-{provider_id}"))
        .bind(user_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_last_passkey_of_an_account_without_a_password_stays() {
    let app = app_with_public_url().await;
    let _root = app.login("root", "pw").await;
    let (_, web) = passwordless(&app, "pia").await;
    let mut browser = Browser::new();
    let first = add_passkey(&app, &web, &mut browser, "laptop", None).await;
    let ways = app.get("/api/auth/user/profile", Some(&web)).await.json["ways_in"].clone();
    assert_eq!(ways, json!({"password": false, "passkeys": 1, "google": false, "sso": []}));

    let r = app.request(Method::DELETE, &format!("/api/auth/passkeys/{first}"), Some(&web), Some(json!({}))).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("last_sign_in_method")), "{}", r.text);
    // 第二把之後，刪一把可以。/ With a second one, one can go.
    let proof = reauth(&app, &web, &mut browser).await;
    add_passkey(&app, &web, &mut browser, "phone", Some(proof)).await;
    let proof = reauth(&app, &web, &mut browser).await;
    let r = app.request(Method::DELETE, &format!("/api/auth/passkeys/{first}"), Some(&web), Some(json!({"reauth": proof}))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
}

#[tokio::test]
async fn an_admin_cannot_reset_two_step_sign_in_when_passkeys_are_the_only_way_in() {
    let app = app_with_public_url().await;
    let (admin, _bob) = app.admin_and_user("root", "bob").await;
    let (pia, web) = passwordless(&app, "pia").await;
    add_passkey(&app, &web, &mut Browser::new(), "laptop", None).await;
    let r = app.delete(&format!("/api/user/users/{pia}/mfa"), Some(&admin)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("last_sign_in_method")), "{}", r.text);
    let st = app.get(&format!("/api/user/users/{pia}/password"), Some(&admin)).await.json;
    assert_eq!(st["ways_in"]["passkeys"], 1);
    // 臨時密碼可以（它會一起清掉第二因素，又留下密碼）。/ A temporary password works and leaves a way in.
    let r = app.post(&format!("/api/user/users/{pia}/temporary-password"), Some(&admin), json!({"password": "Temp-4821-pass"})).await;
    assert_eq!((r.status, r.json["factors_removed"].as_bool()), (StatusCode::OK, Some(true)), "{}", r.text);
    assert_eq!(db::mfa::passkeys_for_user(&app.state.db, pia).await.unwrap().len(), 0);
    // 有密碼的帳號照常可以重設。/ With a password the reset works as before.
    let bob = db::users::by_username(&app.state.db, "bob").await.unwrap().unwrap().id;
    assert_eq!(app.delete(&format!("/api/user/users/{bob}/mfa"), Some(&admin)).await.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn single_sign_on_keeps_a_way_in_and_switched_off_providers_do_not_count() {
    let app = app_with_public_url().await;
    let admin = app.login("root", "pw").await;
    let corp = provider(&app, "corp", true).await;
    let old = provider(&app, "old", false).await;
    let (sam, web) = passwordless(&app, "sam").await;
    link(&app, sam, corp).await;
    link(&app, sam, old).await;
    let ways = app.get("/api/auth/user/profile", Some(&web)).await.json["ways_in"].clone();
    assert_eq!(ways["sso"], json!([{"id": corp, "name": "corp SSO"}]), "{ways}");

    // 自己解除：另一個提供者關著，不算。/ Unlinking: the other provider is off, so it doesn't count.
    let r = app.request(Method::DELETE, &format!("/api/auth/oidc/links/{corp}"), Some(&web), Some(json!({}))).await;
    assert_eq!(r.json["code"], "last_sign_in_method", "{}", r.text);

    // 刪除提供者：會讓 sam 進不來 → 409，列出名字；停用的帳號不算。/ Deleting it: 409 naming sam; disabled accounts don't count.
    let (zed, _) = passwordless(&app, "zed").await;
    link(&app, zed, corp).await;
    sqlx::query("UPDATE auth_user SET is_active = 0 WHERE id = ?").bind(zed).execute(&app.state.db.write).await.unwrap();
    let r = app.delete(&format!("/api/site/oidc/{corp}"), Some(&admin)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("would_lock_out")), "{}", r.text);
    assert_eq!((r.json["users"].clone(), r.json["count"].as_i64()), (json!(["sam"]), Some(1)));

    // 關掉：要明說。/ Switching it off needs an explicit confirmation.
    let r = app.patch(&format!("/api/site/oidc/{corp}"), Some(&admin), json!({"enabled": false})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("would_lock_out")), "{}", r.text);
    let r = app.patch(&format!("/api/site/oidc/{corp}"), Some(&admin), json!({"enabled": false, "confirm_lock_out": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let ev: String = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'sso_provider' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(ev, "root turned off the sign-in provider corp SSO; sam can't sign in until it is back on");
    let r = app.patch(&format!("/api/site/oidc/{corp}"), Some(&admin), json!({"enabled": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // sam 有了別的方式（一把 passkey）之後，刪除就可以。/ Once sam has another way in, the delete goes through.
    add_passkey(&app, &web, &mut Browser::new(), "laptop", None).await;
    let r = app.delete(&format!("/api/site/oidc/{corp}"), Some(&admin)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}
