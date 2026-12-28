//! `telepy password` / `telepy mfa` 走的 API：token 能改自己的密碼、設定與拿掉驗證器、換復原碼，每個寫入都要在請求裡
//! 證明是本人；第一個因素要帳號密碼；passkey 與管理員的動作仍然只限網頁。
//! The API behind `telepy password` / `telepy mfa`: a token may change its account's password, set up and remove an
//! authenticator app and replace recovery codes, each write proving it's you in the request; the first factor needs
//! the account password; passkeys and admin actions stay web-only.
use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::json;

use telepy_server::mfa;

fn code_now(secret_b32: &str) -> String {
    let secret = mfa::base32_decode(secret_b32).unwrap();
    format!("{:06}", mfa::hotp(&secret, mfa::totp_step(chrono::Utc::now().timestamp() as u64)))
}

#[tokio::test]
async fn a_token_changes_the_password_and_sets_up_an_authenticator_with_proofs() {
    let app = common::spawn().await;
    let (_admin, web) = app.admin_and_user("root", "bob").await;
    let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "laptop", "scopes": ["tunnels:read"], "expires_at": (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339()})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let tok = r.json["secret"].as_str().unwrap().to_string();

    // 密碼：要目前的密碼；所有網頁登入都登出（CLI 不是瀏覽器）。/ The password: the current one; every web sign-in ends.
    let r = app.post("/api/auth/password", Some(&tok), json!({"current_password": "nope", "new_password": "bob's new password"})).await;
    assert_eq!(r.json["code"], "wrong_password", "{}", r.text);
    let r = app.post("/api/auth/password", Some(&tok), json!({"current_password": "pw", "new_password": "bob's new password"})).await;
    assert_eq!((r.status, r.json["signed_out"].as_i64()), (StatusCode::OK, Some(1)), "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.status, StatusCode::UNAUTHORIZED);

    // 第一個因素：token 要帶帳號密碼。/ The first factor: the token must send the account password.
    let r = app.post("/api/auth/mfa/totp/setup", Some(&tok), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("password_required")), "{}", r.text);
    let r = app.post("/api/auth/mfa/totp/setup", Some(&tok), json!({"password": "pw"})).await;
    assert_eq!(r.json["code"], "wrong_password", "{}", r.text);
    let r = app.post("/api/auth/mfa/totp/setup", Some(&tok), json!({"password": "bob's new password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    assert!(r.json["otpauth_uri"].as_str().unwrap().starts_with("otpauth://totp/"));
    let r = app.post("/api/auth/mfa/totp/enable", Some(&tok), json!({"code": code_now(&secret)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["recovery_codes"].as_array().unwrap().len(), 10);
    let st = app.get("/api/auth/mfa", Some(&tok)).await;
    assert_eq!((st.status, st.json["totp_enabled"].as_bool()), (StatusCode::OK, Some(true)), "{}", st.text);

    // 之後的寫入都要驗證碼。/ Later writes need a code.
    let bob = telepy_server::db::users::by_username(&app.state.db, "bob").await.unwrap().unwrap().id;
    sqlx::query("UPDATE telepy_user_mfa SET totp_last_step = NULL WHERE user_id = ?").bind(bob).execute(&app.state.db.write).await.unwrap();
    let r = app.post("/api/auth/mfa/recovery-codes", Some(&tok), json!({})).await;
    assert_eq!(r.json["code"], "reauth_required", "{}", r.text);
    let r = app.post("/api/auth/mfa/recovery-codes", Some(&tok), json!({"reauth": {"method": "totp", "code": code_now(&secret)}})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let codes: Vec<String> = serde_json::from_value(r.json["recovery_codes"].clone()).unwrap();
    let r = app.request(Method::DELETE, "/api/auth/mfa/totp", Some(&tok), Some(json!({"reauth": {"method": "recovery_code", "code": codes[0]}}))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);

    // 稽核日誌說得出是哪一把 token 做的。/ The audit log tells which token did it.
    let said: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event IN ('password_changed', 'mfa_changed') ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(
        said,
        [
            "changed their password, signing out 1 browser",
            "turned on the authenticator app: two-step sign-in is on",
            "made new recovery codes; the old ones stopped working",
            "turned off the authenticator app: two-step sign-in is off",
        ]
        .map(|what| format!("bob via API token \"laptop\" {what}"))
    );

    // passkey 與管理員的動作仍然只限網頁（管理員的帳號路由只給 `telepy login`：`tests/cli_admin.rs`）。
    // Passkeys and admin actions stay web-only (an administrator's account routes take `telepy login` only: `tests/cli_admin.rs`).
    for (m, path) in [(Method::POST, "/api/auth/passkeys/register/options"), (Method::DELETE, "/api/user/users/1/mfa")] {
        let r = app.request(m, path, Some(&tok), Some(json!({}))).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_route")), "{path}: {}", r.text);
    }
    let r = app.post("/api/user/users/1/password-link", Some(&tok), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("cli_sign_in_required")), "{}", r.text);
}

#[tokio::test]
async fn an_account_without_a_password_sets_up_its_first_factor_in_the_web_app() {
    let app = common::spawn().await;
    let (_admin, web) = app.admin_and_user("root", "bob").await;
    let r = app.post("/api/auth/tokens", Some(&web), json!({"name": "laptop", "scopes": ["tunnels:read"], "expires_at": (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339()})).await;
    let tok = r.json["secret"].as_str().unwrap().to_string();
    sqlx::query("UPDATE auth_user SET password = '!' WHERE username = 'bob'").execute(&app.state.db.write).await.unwrap();
    let r = app.post("/api/auth/mfa/totp/setup", Some(&tok), json!({"password": "pw"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("use_browser")), "{}", r.text);
    // 在網頁：這次是用（已經沒有的）密碼登入的，要重新經由提供者登入。/ On the web: this sign-in used the password that is gone, so they sign in again through a provider.
    let r = app.post("/api/auth/mfa/totp/setup", Some(&web), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("recent_sign_in_required")), "{}", r.text);
    let bob = telepy_server::db::users::by_username(&app.state.db, "bob").await.unwrap().unwrap().id;
    let google = app.signed_in(bob, "google").await;
    assert_eq!(app.post("/api/auth/mfa/totp/setup", google["access_token"].as_str(), json!({})).await.status, StatusCode::OK);
}
