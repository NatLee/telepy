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
    let opts = app.post("/api/auth/passkeys/register/options", Some(token), json!({ "reauth": reauth, "password": "pw" })).await;
    assert_eq!(opts.status, StatusCode::OK, "{}", opts.text);
    let credential = browser.create(&opts.json);
    let r = app.post("/api/auth/passkeys/register", Some(token), json!({"challenge_id": opts.json["challenge_id"], "name": name, "credential": credential})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["passkey"]["id"].as_i64().unwrap()
}

/// 沒有密碼的帳號，剛經由單一登入登入。/ An account without a password that has just signed in through single sign-on.
async fn passwordless(app: &TestApp, username: &str) -> (i64, String) {
    let hash = telepy_server::auth::password::unusable_password();
    let id = db::users::create(&app.state.db, db::users::NewUser { username, password_hash: &hash, email: "", first_name: "", last_name: "" }).await.unwrap().id;
    (id, app.signed_in(id, "sso").await["access_token"].as_str().unwrap().to_string())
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
    assert_eq!(ev, "root turned off the sign-in provider \"corp SSO\"; left without a way to sign in: sam");
    let r = app.patch(&format!("/api/site/oidc/{corp}"), Some(&admin), json!({"enabled": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // sam 有了別的方式（一把 passkey）之後，刪除就可以。/ Once sam has another way in, the delete goes through.
    add_passkey(&app, &web, &mut Browser::new(), "laptop", None).await;
    let r = app.delete(&format!("/api/site/oidc/{corp}"), Some(&admin)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

/// 收掉一個提供者，照畫面說的走得完：開著的時候，只靠它登入的人密碼歸它管；關掉之後它誰都放不進來，密碼就歸 Telepy，
/// 管理員給得了重設連結或臨時密碼，本人也能自己設，每個人都有別的方式之後就刪得掉。沒用過的連結還不算一個方式；提供者
/// 又打開，連結就先不能用（連結頁一打開就說），還沒換掉的臨時密碼則仍然是 Telepy 的事。
/// Retiring a provider goes the way the dialogs say. While it is on, the passwords of those who sign in only through it
/// are its business. Switched off it lets nobody in, so they are Telepy's: an administrator can hand out a reset link or
/// a temporary password, people can set one themselves, and once everybody has another way in it can be deleted. A link
/// nobody has used is no way in yet, and while the provider is on again it can't be used (the link's page says so as it
/// opens); a temporary password nobody has replaced yet stays Telepy's business.
#[tokio::test]
async fn a_provider_can_be_retired_without_leaving_anybody_outside() {
    let app = app_with_public_url().await;
    let admin = app.login("root", "pw").await;
    let corp = provider(&app, "corp", true).await;
    let (sam, _) = passwordless(&app, "sam").await;
    let (una, _) = passwordless(&app, "una").await;
    let (vic, vic_web) = passwordless(&app, "vic").await;
    for user in [sam, una, vic] {
        link(&app, user, corp).await;
    }
    let now = telepy_server::util::now_db();
    let row = "INSERT INTO telepy_scim_user (provider_id, user_id, user_name, created_at, updated_at) VALUES (?, ?, 'una@corp.test', ?, ?)";
    sqlx::query(row).bind(corp).bind(una).bind(&now).bind(&now).execute(&app.state.db.write).await.unwrap();
    let (app, admin) = (&app, admin.as_str());
    let switch = |on: bool| async move {
        let r = app.patch(&format!("/api/site/oidc/{corp}"), Some(admin), json!({"enabled": on, "confirm_lock_out": true})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    };
    let managed = |user: i64| async move { app.get(&format!("/api/user/users/{user}/password"), Some(admin)).await.json["managed_by"].clone() };
    let delete = || async move {
        let r = app.delete(&format!("/api/site/oidc/{corp}"), Some(admin)).await;
        (r.status, r.json["users"].clone())
    };
    let own_password = |body: Value| app.post("/api/auth/password", Some(&vic_web), body);
    let first_password = || own_password(json!({"new_password": "vic's own password"}));
    let temporary = |password: &'static str| async move {
        let r = app.post(&format!("/api/user/users/{una}/temporary-password"), Some(admin), json!({"password": password})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    };
    // 網頁先知道設不了，就不會讓人打完兩次新密碼才說不行。/ The page knows beforehand, not after the password was typed twice.
    let told = || async { app.get("/api/auth/user/profile", Some(&vic_web)).await.json.get("password_managed_by").cloned() };

    assert_eq!(managed(sam).await, json!({"kind": "sso", "provider": "corp SSO"}));
    assert_eq!(managed(una).await, json!({"kind": "scim", "provider": "corp SSO"}));
    assert_eq!(told().await, Some(json!({"kind": "sso", "provider": "corp SSO"})));
    assert_eq!(first_password().await.json["code"], "password_managed_elsewhere");
    assert_eq!(delete().await, (StatusCode::CONFLICT, json!(["sam", "una", "vic"])));

    switch(false).await;
    let ev: String = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'sso_provider' ORDER BY id DESC LIMIT 1").fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(ev, "root turned off the sign-in provider \"corp SSO\"; left without a way to sign in: sam, una, vic");
    for user in [sam, una, vic] {
        assert_eq!(managed(user).await, Value::Null, "user {user}");
    }
    // 有這一欄、是 null：`telepy password` 靠它分辨是沒有人管，還是舊伺服器沒說。/ The field is there and null: `telepy
    // password` tells by it whether nobody is in charge or an older server didn't say.
    assert_eq!(told().await, Some(Value::Null));
    let r = app.post(&format!("/api/user/users/{sam}/password-link"), Some(admin), json!({})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let sams = json!({"token": r.json["token"], "password": "sam's own password"});
    temporary("Temp-4821-pass").await;
    let r = first_password().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(delete().await, (StatusCode::CONFLICT, json!(["sam"])), "a link that hasn't been used is no way in yet");

    switch(true).await;
    assert_eq!(told().await, Some(Value::Null), "vic has a password now, and changes it like anybody");
    let r = own_password(json!({"current_password": "vic's own password", "new_password": "vic's second password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    // 臨時密碼忘了或過期了，還能再給一組；una 換成自己的之後，才又歸提供者管。/ Forgotten or run out, a temporary password
    // can be given again; once una has replaced it, the provider is in charge again.
    assert_eq!(managed(una).await, Value::Null);
    temporary("Temp-9317-pass").await;
    let r = app.post("/api/auth/token", None, json!({"username": "una", "password": "Temp-9317-pass"})).await;
    let web = r.json["access_token"].as_str().unwrap_or_else(|| panic!("{}", r.text)).to_string();
    let r = app.post("/api/auth/password", Some(&web), json!({"current_password": "Temp-9317-pass", "new_password": "una's own password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(managed(una).await, json!({"kind": "scim", "provider": "corp SSO"}));
    // sam 的連結：頁面一打開就說現在不能用，不是等人打完兩次密碼。/ sam's link: its page says so as it opens, not after a
    // password was typed twice.
    for step in ["check", "redeem"] {
        let r = app.post(&format!("/api/auth/password-link/{step}"), None, sams.clone()).await;
        let said = [&r.json["code"], &r.json["kind"], &r.json["provider"]];
        assert_eq!((r.status, said.map(|s| s.as_str())), (StatusCode::BAD_REQUEST, ["password_managed_elsewhere", "sso", "corp SSO"].map(Some)), "{step}: {}", r.text);
    }
    switch(false).await;
    let r = app.post("/api/auth/password-link/check", None, sams.clone()).await;
    assert_eq!((r.status, r.json["username"].as_str()), (StatusCode::OK, Some("sam")), "{}", r.text);
    let r = app.post("/api/auth/password-link/redeem", None, sams).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app.post("/api/auth/token", None, json!({"username": "sam", "password": "sam's own password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(delete().await.0, StatusCode::OK);
}
