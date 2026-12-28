//! 密碼端到端：規則（前後端共用案例）、改自己的密碼、沒有密碼的帳號設第一個、管理員的重設連結與臨時密碼（閘門、
//! 第二因素、登出）、密碼不歸 Telepy 管的帳號、伺服器指令。
//! Passwords end to end: the shared rule cases, changing your own, a first password on an account without one, an
//! admin's reset link and temporary password (the gate, second factors, sign-outs), accounts whose password Telepy
//! must not set, and the server command.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::TestApp;
use telepy_server::{db, mfa, password_rules};

fn code_now(secret_b32: &str) -> String {
    let secret = mfa::base32_decode(secret_b32).unwrap();
    format!("{:06}", mfa::hotp(&secret, mfa::totp_step(chrono::Utc::now().timestamp() as u64)))
}

/// `password` = 這個帳號現在的密碼；沒有密碼的（剛用 Google 登入）是 `""`。/ `password` = the account's present one; `""` for one without (just signed in with Google).
async fn enable_totp(app: &TestApp, token: &str, password: &str) -> String {
    let r = app.post("/api/auth/mfa/totp/setup", Some(token), json!({ "password": password })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let r = app.post("/api/auth/mfa/totp/enable", Some(token), json!({"code": code_now(&secret)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    secret
}

async fn forget_totp_step(app: &TestApp, uid: i64) {
    sqlx::query("UPDATE telepy_user_mfa SET totp_last_step = NULL WHERE user_id = ?").bind(uid).execute(&app.state.db.write).await.unwrap();
}

async fn sign_in(app: &TestApp, username: &str, password: &str) -> common::Resp {
    app.post("/api/auth/token", None, json!({"username": username, "password": password})).await
}

async fn token_for(app: &TestApp, username: &str, password: &str) -> String {
    let r = sign_in(app, username, password).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["access_token"].as_str().expect("no second step expected").to_string()
}

async fn uid(app: &TestApp, username: &str) -> i64 {
    db::users::by_username(&app.state.db, username).await.unwrap().unwrap().id
}

async fn events(app: &TestApp, kind: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = ? ORDER BY id").bind(kind).fetch_all(&app.state.db.read).await.unwrap()
}

/// 一個網頁登入（有 sid），像 Google / passkey 登入那樣，沒有密碼也行。/ A web sign-in with a sid, as Google would make.
async fn session_token(app: &TestApp, user_id: i64) -> String {
    app.signed_in(user_id, "google").await["access_token"].as_str().unwrap().to_string()
}

async fn passwordless_user(app: &TestApp, username: &str) -> i64 {
    let hash = telepy_server::auth::password::unusable_password();
    db::users::create(&app.state.db, db::users::NewUser { username, password_hash: &hash, email: "", first_name: "", last_name: "" }).await.unwrap().id
}

fn link_token(created: &Value) -> String {
    let path = created["path"].as_str().unwrap();
    assert!(path.starts_with("/account-setup#"), "{path}");
    let token = path.split_once('#').unwrap().1.to_string();
    assert_eq!(token, created["token"].as_str().unwrap());
    token
}

#[test]
fn shared_rule_cases() {
    let file: Value = serde_json::from_str(include_str!("data/password_rules.json")).unwrap();
    assert_eq!(file["min"], password_rules::MIN_CHARS);
    assert_eq!(file["max"], password_rules::MAX_CHARS);
    for case in file["cases"].as_array().unwrap() {
        let password = match case.get("password") {
            Some(p) => p.as_str().unwrap().to_string(),
            None => case["repeat"].as_str().unwrap().repeat(case["count"].as_u64().unwrap() as usize),
        };
        let got = password_rules::problem(&password, case["username"].as_str().unwrap(), case["current"].as_str()).map(|p| p.code());
        assert_eq!(got, case["problem"].as_str(), "{case}");
    }
}

#[tokio::test]
async fn changing_your_own_password_checks_the_old_one_and_signs_out_other_browsers() {
    let app = common::spawn().await;
    let (_admin, _) = app.admin_and_user("root", "bob").await;
    let here = token_for(&app, "bob", "pw").await;
    let elsewhere = token_for(&app, "bob", "pw").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&here)).await.json["has_password"], true);

    let r = app.post("/api/auth/password", Some(&here), json!({"current_password": "nope", "new_password": "a better passphrase"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("wrong_password")), "{}", r.text);
    let r = app.post("/api/auth/password", Some(&here), json!({"current_password": "pw", "new_password": "short"})).await;
    assert_eq!((r.json["code"].as_str(), r.json["rule"].as_str(), r.json["min"].as_i64()), (Some("password_rule"), Some("too_short"), Some(8)), "{}", r.text);
    let r = app.post("/api/auth/password", Some(&here), json!({"current_password": "pw"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json["new_password"].is_array(), "{}", r.text);

    let r = app.post("/api/auth/password", Some(&here), json!({"current_password": "pw", "new_password": "a better passphrase"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["signed_out"], 2);
    assert_eq!(app.get("/api/auth/user/profile", Some(&here)).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/user/profile", Some(&elsewhere)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(sign_in(&app, "bob", "pw").await.status, StatusCode::UNAUTHORIZED);
    let again = token_for(&app, "bob", "a better passphrase").await;

    // 不登出其他瀏覽器。/ Keeping the other browsers.
    let r = app.post("/api/auth/password", Some(&again), json!({"current_password": "a better passphrase", "new_password": "a better passphrase"})).await;
    assert_eq!(r.json["rule"], "unchanged", "{}", r.text);
    let r = app.post("/api/auth/password", Some(&again), json!({"current_password": "a better passphrase", "new_password": "third one here", "sign_out_others": false})).await;
    assert_eq!((r.status, r.json["signed_out"].as_i64()), (StatusCode::OK, Some(0)), "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&here)).await.status, StatusCode::OK);
    let ev = events(&app, "password_changed").await;
    assert_eq!(ev, vec!["bob changed their password, signing out 2 other browsers".to_string(), "bob changed their password".to_string()]);
}

#[tokio::test]
async fn wrong_current_passwords_are_limited_like_sign_ins() {
    let app = common::spawn().await;
    let (_admin, bob) = app.admin_and_user("root", "bob").await;
    for _ in 0..4 {
        let r = app.post("/api/auth/password", Some(&bob), json!({"current_password": "nope", "new_password": "a better passphrase"})).await;
        assert_eq!(r.json["code"], "wrong_password", "{}", r.text);
    }
    let r = app.post("/api/auth/password", Some(&bob), json!({"current_password": "nope", "new_password": "a better passphrase"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many_attempts")), "{}", r.text);
    // 鎖住期間連對的也不比對。/ While locked even the right one isn't checked.
    let r = app.post("/api/auth/password", Some(&bob), json!({"current_password": "pw", "new_password": "a better passphrase"})).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text);
}

#[tokio::test]
async fn an_account_without_a_password_sets_its_first_one_only_right_after_signing_in_or_with_its_second_factor() {
    let app = common::spawn().await;
    let _root = app.login("root", "pw").await;
    // 剛用 Google 登入：那次就算數，直接能設。/ Right after signing in with Google: that counts, and it is set without another question.
    let kay = passwordless_user(&app, "kay").await;
    let web = session_token(&app, kay).await;
    let r = app.post("/api/auth/password", Some(&web), json!({"new_password": "kay's first password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    let ada = passwordless_user(&app, "ada").await;
    let web = session_token(&app, ada).await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["has_password"], false);

    // 舊的登入（超過 15 分鐘）不能拿來加密碼，別的瀏覽器剛登入也幫不了它。/ An old sign-in can't add a password, and another browser's new one doesn't help it.
    let sid: i64 = sqlx::query_scalar("SELECT MAX(id) FROM telepy_web_session WHERE user_id = ?").bind(ada).fetch_one(&app.state.db.read).await.unwrap();
    app.sign_in_aged(ada, 20).await;
    let _other = session_token(&app, ada).await;
    let r = app.post("/api/auth/password", Some(&web), json!({"new_password": "ada's first password"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("recent_sign_in_required")), "{}", r.text);
    // 沒有 sid 的 token 也一樣。/ A token without a sid neither.
    let bare = app.state.jwt.access(ada, std::time::Duration::from_secs(600));
    let r = app.post("/api/auth/password", Some(&bare), json!({"new_password": "ada's first password"})).await;
    assert_eq!(r.json["code"], "recent_sign_in_required", "{}", r.text);

    // 同一個登入，提供者剛再確認過：可以了。/ The same sign-in, once a provider confirmed it again: now it can.
    assert!(db::web_sessions::confirm(&app.state.db, sid, ada, chrono::Utc::now()).await.unwrap());
    let r = app.post("/api/auth/password", Some(&web), json!({"new_password": "ada's first password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(events(&app, "password_changed").await.last().unwrap(), "ada set a password, signing out 1 other browser");
    token_for(&app, "ada", "ada's first password").await;

    // 有第二因素的帳號：要再驗一次。/ With a second factor: re-authentication.
    let eve = passwordless_user(&app, "eve").await;
    let web = session_token(&app, eve).await;
    let secret = enable_totp(&app, &web, "").await;
    forget_totp_step(&app, eve).await;
    let r = app.post("/api/auth/password", Some(&web), json!({"new_password": "eve's first password"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("reauth_required")), "{}", r.text);
    let r = app.post("/api/auth/password", Some(&web), json!({"new_password": "eve's first password", "reauth": {"method": "totp", "code": code_now(&secret)}})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

#[tokio::test]
async fn a_reset_link_works_once_keeps_two_step_sign_in_and_signs_the_person_out() {
    let app = common::spawn().await;
    let (admin, bob_web) = app.admin_and_user("root", "bob").await;
    let bob = uid(&app, "bob").await;
    let secret = enable_totp(&app, &bob_web, "pw").await;

    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&bob_web), json!({})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    let root = uid(&app, "root").await;
    let r = app.post(&format!("/api/user/users/{root}/password-link"), Some(&admin), json!({})).await;
    assert_eq!(r.json["code"], "self", "{}", r.text);
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({"expires_in": 60})).await;
    assert_eq!(r.json["code"], "bad_expiry", "{}", r.text);

    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({"expires_in": 86400})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["signed_out"], 1);
    let first = link_token(&r.json);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob_web)).await.status, StatusCode::UNAUTHORIZED);
    let st = app.get(&format!("/api/user/users/{bob}/password"), Some(&admin)).await;
    assert_eq!(st.json["link"]["created_by"], "root", "{}", st.text);
    assert_eq!((st.json["has_password"].as_bool(), st.json["second_factor"].as_bool()), (Some(true), Some(true)));

    // 再發一條：前一條作廢。/ A new link voids the earlier one.
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({"sign_out": false})).await;
    assert_eq!(r.json["signed_out"], 0);
    let second = link_token(&r.json);
    let r = app.post("/api/auth/password-link/check", None, json!({"token": first})).await;
    assert_eq!(r.json["code"], "link_invalid", "{}", r.text);
    let r = app.post("/api/auth/password-link/check", None, json!({"token": second})).await;
    assert_eq!((r.status, r.json["username"].as_str()), (StatusCode::OK, Some("bob")), "{}", r.text);

    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": second, "password": "bob"})).await;
    assert_eq!(r.json["code"], "password_rule", "{}", r.text);
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": second, "password": "bob's new password"})).await;
    assert_eq!((r.status, r.json["username"].as_str()), (StatusCode::OK, Some("bob")), "{}", r.text);
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": second, "password": "another one again"})).await;
    assert_eq!(r.json["code"], "link_used", "{}", r.text);

    // 新密碼可以用，但第二因素還在。/ The new password works, and two-step sign-in is still asked.
    assert_eq!(sign_in(&app, "bob", "pw").await.status, StatusCode::UNAUTHORIZED);
    let r = sign_in(&app, "bob", "bob's new password").await;
    assert_eq!(r.json["mfa_required"], true, "{}", r.text);
    let _ = secret;
    assert!(events(&app, "password_link").await.iter().any(|m| m == "bob set a new password with a reset link"));

    // 過期、收回。/ Expired and cancelled links.
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({})).await;
    let third = link_token(&r.json);
    sqlx::query("UPDATE telepy_password_link SET expires_at = ? WHERE user_id = ? AND used_at IS NULL AND revoked_at IS NULL")
        .bind(telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::minutes(1)))
        .bind(bob)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    assert_eq!(app.post("/api/auth/password-link/check", None, json!({"token": third})).await.json["code"], "link_expired");
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({})).await;
    let fourth = link_token(&r.json);
    assert_eq!(app.delete(&format!("/api/user/users/{bob}/password-link"), Some(&admin)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.post("/api/auth/password-link/check", None, json!({"token": fourth})).await.json["code"], "link_invalid");
    assert!(app.get(&format!("/api/user/users/{bob}/password"), Some(&admin)).await.json["link"].is_null());
    assert_eq!(app.post("/api/auth/password-link/check", None, json!({"token": "x".repeat(500)})).await.json["code"], "link_invalid");
}

#[tokio::test]
async fn a_temporary_password_removes_two_step_sign_in_and_the_person_must_replace_it_then_set_it_up_again() {
    let app = common::spawn().await;
    let (admin, bob_web) = app.admin_and_user("root", "bob").await;
    let bob = uid(&app, "bob").await;
    enable_totp(&app, &bob_web, "pw").await;

    let r = app.post(&format!("/api/user/users/{bob}/temporary-password"), Some(&admin), json!({"password": "bob"})).await;
    assert_eq!(r.json["rule"], "too_short", "{}", r.text);
    let r = app.post(&format!("/api/user/users/{bob}/temporary-password"), Some(&admin), json!({"password": "Temp-1234-pass"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["signed_out"].as_i64(), r.json["factors_removed"].as_bool()), (Some(1), Some(true)));
    // 那一組弄丟了，再給一組：兩步驟還是要重新設定。/ That one got lost and another is given: two-step sign-in is still to be set up again.
    let r = app.post(&format!("/api/user/users/{bob}/temporary-password"), Some(&admin), json!({"password": "Temp-4821-pass"})).await;
    assert_eq!((r.status, r.json["factors_removed"].as_bool()), (StatusCode::OK, Some(false)), "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob_web)).await.status, StatusCode::UNAUTHORIZED);
    let st = app.get(&format!("/api/user/users/{bob}/password"), Some(&admin)).await.json;
    assert_eq!((st["pending"]["password"].as_bool(), st["pending"]["factor"].as_bool(), st["pending"]["expired"].as_bool()), (Some(true), Some(true), Some(false)), "{st}");
    assert!(st["pending"]["expires_at"].is_string(), "the temporary password has an end: {st}");
    assert_eq!(st["second_factor"], false);

    // 用臨時密碼登入：沒有第二步，但只能先換密碼。/ Signing in with it: no second step, but only the password change is open.
    let web = token_for(&app, "bob", "Temp-4821-pass").await;
    let profile = app.get("/api/auth/user/profile", Some(&web)).await.json;
    assert_eq!(profile["mfa_missing"], json!(["password", "factor"]));
    let r = app.get("/api/reverse/server/dashboard", Some(&web)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("mfa_enrollment_required")), "{}", r.text);
    assert!(r.json["error"].as_str().unwrap().contains("temporary password"), "{}", r.text);
    let r = app.post("/api/auth/password", Some(&web), json!({"current_password": "Temp-4821-pass", "new_password": "Temp-4821-pass"})).await;
    assert_eq!(r.json["rule"], "unchanged", "{}", r.text);
    let r = app.post("/api/auth/password", Some(&web), json!({"current_password": "Temp-4821-pass", "new_password": "bob chose this one"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!(["factor"]));
    let r = app.get("/api/reverse/server/dashboard", Some(&web)).await;
    assert!(r.json["error"].as_str().unwrap().contains("two-step"), "{}", r.text);

    // 重新設定任一個第二因素就放行；之後自己再拿掉也不會再被擋。/ Any factor lifts it, and removing it later doesn't bring it back.
    let secret = enable_totp(&app, &web, "bob chose this one").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!([]));
    assert_eq!(app.get("/api/reverse/server/dashboard", Some(&web)).await.status, StatusCode::OK);
    forget_totp_step(&app, bob).await;
    let r = app.request(axum::http::Method::DELETE, "/api/auth/mfa/totp", Some(&web), Some(json!({"reauth": {"method": "totp", "code": code_now(&secret)}}))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!([]));
    let ev = events(&app, "password_temporary").await;
    assert_eq!(ev, ["root set a temporary password for bob, valid for 7 days; two-step sign-in removed; 1 browser signed out", "root set a temporary password for bob, valid for 7 days"]);

    // 原本沒有第二因素的帳號：只要換密碼。/ An account that had no factor only has to replace the password.
    app.login("carol", "pw").await;
    let carol = uid(&app, "carol").await;
    let r = app.post(&format!("/api/user/users/{carol}/temporary-password"), Some(&admin), json!({"password": "Temp-0000-pass"})).await;
    assert_eq!(r.json["factors_removed"], false, "{}", r.text);
    let web = token_for(&app, "carol", "Temp-0000-pass").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!(["password"]));
    // 用重設連結換掉臨時密碼也算。/ A reset link replaces it too.
    let r = app.post(&format!("/api/user/users/{carol}/password-link"), Some(&admin), json!({})).await;
    let token = link_token(&r.json);
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": token, "password": "carol's own one"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let web = token_for(&app, "carol", "carol's own one").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!([]));
}

/// 稽核日誌：密碼的每一次改變一行。還能用的連結因此失效，那一行也說；早就過期的不算。
/// The audit log: a line for each change of a password. When a link that still worked stops working, that line says so too;
/// one that had run out does not count.
#[tokio::test]
async fn the_log_tells_what_happened_to_a_password() {
    let app = common::spawn().await;
    let (admin, _) = app.admin_and_user("root", "bob").await;
    let bob = uid(&app, "bob").await;
    let link = format!("/api/user/users/{bob}/password-link");
    let make = async |body: Value| {
        let r = app.post(&link, Some(&admin), body).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        link_token(&r.json)
    };
    let change = async |from: &str, to: &str| {
        let web = token_for(&app, "bob", from).await;
        let r = app.post("/api/auth/password", Some(&web), json!({"current_password": from, "new_password": to})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    };

    make(json!({"expires_in": 5 * 3600})).await;
    let latest = make(json!({"sign_out": false})).await;
    sqlx::query("UPDATE telepy_password_link SET expires_at = '2026-01-01 00:00:00.000000'").execute(&app.state.db.write).await.unwrap();
    // 收回一條過期的：沒有東西可以收回，連結頁也還是說它過期了。/ Cancelling one that ran out: nothing to cancel, and its page still says it expired.
    assert_eq!(app.delete(&link, Some(&admin)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.post("/api/auth/password-link/check", None, json!({"token": latest})).await.json["code"], "link_expired");
    make(json!({"sign_out": false})).await;
    for _ in 0..2 {
        assert_eq!(app.delete(&link, Some(&admin)).await.status, StatusCode::NO_CONTENT);
    }
    change("pw", "the second password").await;
    let _elsewhere = token_for(&app, "bob", "the second password").await;
    make(json!({"sign_out": false})).await;
    change("the second password", "the third password").await;
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": make(json!({"sign_out": false})).await, "password": "the fourth password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    make(json!({})).await;
    let r = app.post(&format!("/api/user/users/{bob}/temporary-password"), Some(&admin), json!({"password": "Temp-4821-pass"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    let said: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event IN ('password_link', 'password_changed', 'password_temporary') ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(
        said,
        [
            "root made a password reset link for bob, valid for 5 hours; 1 browser signed out",
            "root made a password reset link for bob, valid for 3 days; the one before it stopped working",
            "root made a password reset link for bob, valid for 3 days",
            "root cancelled bob's password reset link",
            "bob changed their password",
            "root made a password reset link for bob, valid for 3 days",
            "bob changed their password, signing out 2 other browsers; a reset link for it stopped working",
            "root made a password reset link for bob, valid for 3 days",
            "bob set a new password with a reset link, signing out 1 browser",
            "root made a password reset link for bob, valid for 3 days",
            "root set a temporary password for bob, valid for 7 days; their reset link stopped working",
        ]
    );
}

/// 臨時密碼設好 7 天還沒換掉就不能登入：密碼對了才說過期（錯的照舊 401），管理員的視窗看得到期限與「已過期」，
/// 過期的密碼不算登入方式；再設一組、或用重設連結，就又進得來。
/// A temporary password not replaced within 7 days stops signing in: "expired" is said only after the right password
/// (a wrong one is the usual 401), the administrator's window shows the end and that it ran out, and an expired one is
/// not a way in; another temporary password, or a reset link, lets them back in.
/// 換密碼是一個交易：寫到一半失敗，什麼都不變——連結還能用、原本的密碼與第二因素還在、沒有半個帳號。
/// A password change is one transaction: when it fails halfway nothing has changed. The link still works, the old
/// password and the second factor are still there, and no half-made account is left.
#[tokio::test]
async fn a_password_write_that_fails_halfway_changes_nothing() {
    let app = common::spawn().await;
    let (admin, bob_web) = app.admin_and_user("root", "bob").await;
    let bob = uid(&app, "bob").await;
    enable_totp(&app, &bob_web, "pw").await;
    let w = &app.state.db.write;

    // 連結：密碼寫不進去，連結沒有被用掉。/ A link: the password can't be written, so the link was not used up.
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({"sign_out": false})).await;
    let link = link_token(&r.json);
    sqlx::query("CREATE TRIGGER no_passwords BEFORE UPDATE OF password ON auth_user BEGIN SELECT RAISE(ABORT, 'no passwords today'); END").execute(w).await.unwrap();
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": link, "password": "bob's new password"})).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    let r = app.post("/api/auth/password-link/check", None, json!({"token": link})).await;
    assert_eq!((r.status, r.json["username"].as_str()), (StatusCode::OK, Some("bob")), "the link is still good: {}", r.text);
    // 本人換密碼也一樣：舊連結沒有被作廢。/ The same for the person's own change: the older link was not revoked.
    let r = app.post("/api/auth/password", Some(&bob_web), json!({"current_password": "pw", "new_password": "another new password"})).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    assert_eq!(app.post("/api/auth/password-link/check", None, json!({"token": link})).await.status, StatusCode::OK);
    sqlx::query("DROP TRIGGER no_passwords").execute(w).await.unwrap();
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": link, "password": "bob's new password"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // 臨時密碼：待辦寫不進去 → 密碼沒換、第二因素還在。
    // A temporary password: its to-do can't be written, so the password is unchanged and two-step sign-in is still on.
    sqlx::query("CREATE TRIGGER no_todo BEFORE INSERT ON telepy_account_pending BEGIN SELECT RAISE(ABORT, 'no to-dos today'); END").execute(w).await.unwrap();
    let r = app.post(&format!("/api/user/users/{bob}/temporary-password"), Some(&admin), json!({"password": "Temp-4821-pass"})).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    assert_eq!(sign_in(&app, "bob", "Temp-4821-pass").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(sign_in(&app, "bob", "bob's new password").await.json["mfa_required"], true, "the factor was not removed");
    let st = app.get(&format!("/api/user/users/{bob}/password"), Some(&admin)).await.json;
    assert_eq!((st["second_factor"].as_bool(), st["pending"]["password"].as_bool()), (Some(true), Some(false)), "{st}");

    // 新帳號配臨時密碼：待辦寫不進去 → 沒有帳號。/ A new account with a temporary password: no to-do, no account.
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "carl", "sign_in": "temporary", "password": "Temp-4821-pass"})).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.text);
    assert!(db::users::by_username(&app.state.db, "carl").await.unwrap().is_none(), "no account without its to-do");
    sqlx::query("DROP TRIGGER no_todo").execute(w).await.unwrap();
    let r = app.post("/api/user/users", Some(&admin), json!({"username": "carl", "sign_in": "temporary", "password": "Temp-4821-pass"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let web = token_for(&app, "carl", "Temp-4821-pass").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!(["password"]));
}

#[tokio::test]
async fn a_temporary_password_stops_working_after_seven_days() {
    let app = common::spawn().await;
    let admin = app.login("root", "pw").await;
    app.create_user("bob", "bobs-own-pass").await;
    let bob = uid(&app, "bob").await;
    let temp = format!("/api/user/users/{bob}/temporary-password");
    let state = format!("/api/user/users/{bob}/password");
    let age = |days: i64| {
        let at = telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::days(days));
        let db = app.state.db.clone();
        async move {
            sqlx::query("UPDATE telepy_account_pending SET set_at = ? WHERE user_id = ?").bind(at).bind(bob).execute(&db.write).await.unwrap();
        }
    };

    let r = app.post(&temp, Some(&admin), json!({"password": "Temp-4821-pass"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let until = chrono::DateTime::parse_from_rfc3339(r.json["expires_at"].as_str().unwrap()).unwrap();
    let days = (until.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_hours();
    assert!((7 * 24 - 1..=7 * 24).contains(&days), "seven days from now: {days} h");
    let s = app.get(&state, Some(&admin)).await.json;
    assert_eq!((s["pending"]["password"].as_bool(), s["pending"]["expired"].as_bool(), s["ways_in"]["password"].as_bool()), (Some(true), Some(false), Some(true)), "{s}");
    assert_eq!(s["pending"]["expires_at"], r.json["expires_at"]);

    // 六天：還能用。/ Six days in: still good.
    age(6).await;
    assert_eq!(sign_in(&app, "bob", "Temp-4821-pass").await.status, StatusCode::OK);

    // 八天：密碼對了才聽得到「過期」；錯的照舊。/ Eight days: "expired" only after the right password.
    age(8).await;
    assert_eq!(sign_in(&app, "bob", "nope-nope-nope").await.status, StatusCode::UNAUTHORIZED);
    let r = sign_in(&app, "bob", "Temp-4821-pass").await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("temporary_password_expired")), "{}", r.text);
    assert!(r.json["access_token"].is_null());
    let reason: String = sqlx::query_scalar("SELECT reason FROM telepy_sign_in_event WHERE user_id = ? ORDER BY id DESC LIMIT 1").bind(bob).fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(reason, "temporary_password_expired");
    let s = app.get(&state, Some(&admin)).await.json;
    assert_eq!((s["pending"]["expired"].as_bool(), s["ways_in"]["password"].as_bool()), (Some(true), Some(false)), "an expired one is no way in: {s}");

    // 再設一組：期限重新算。/ Another one: the seven days start again.
    assert_eq!(app.post(&temp, Some(&admin), json!({"password": "Temp-7777-pass"})).await.status, StatusCode::OK);
    assert_eq!(sign_in(&app, "bob", "Temp-7777-pass").await.status, StatusCode::OK);

    // 過期之後用重設連結：選了自己的密碼，就不再是臨時的。/ A reset link after it ran out: their own password is no temporary one.
    age(8).await;
    let created = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({})).await;
    let r = app.post("/api/auth/password-link/redeem", None, json!({"token": link_token(&created.json), "password": "bobs-new-own-pass"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(sign_in(&app, "bob", "bobs-new-own-pass").await.status, StatusCode::OK);
    let s = app.get(&state, Some(&admin)).await.json;
    assert_eq!((s["pending"]["password"].as_bool(), s["pending"]["expired"].as_bool(), s["pending"]["expires_at"].is_null()), (Some(false), Some(false), true), "{s}");
}

#[tokio::test]
async fn an_admin_with_a_second_factor_confirms_and_accounts_run_elsewhere_get_no_password() {
    let app = common::spawn().await;
    let (admin, _bob) = app.admin_and_user("root", "bob").await;
    let bob = uid(&app, "bob").await;
    let root = uid(&app, "root").await;
    let secret = enable_totp(&app, &admin, "pw").await;
    forget_totp_step(&app, root).await;
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("reauth_required")), "{}", r.text);
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({"reauth": {"method": "totp", "code": code_now(&secret)}})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    // 一個單一登入提供者：連到它、沒有密碼的帳號不給密碼；有自己密碼的照常。/ SSO-only accounts get no password.
    let now = telepy_server::util::now_db();
    let provider: i64 = sqlx::query("INSERT INTO telepy_oidc_provider (slug, name, issuer, client_id, created_at, updated_at) VALUES ('corp', 'Corp SSO', 'https://idp.test', 'telepy', ?, ?)")
        .bind(&now)
        .bind(&now)
        .execute(&app.state.db.write)
        .await
        .unwrap()
        .last_insert_rowid();
    let ann = passwordless_user(&app, "ann").await;
    sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES (?, 'sub-ann', ?)").bind(format!("oidc:{provider}")).bind(ann).execute(&app.state.db.write).await.unwrap();
    sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES (?, 'sub-bob', ?)").bind(format!("oidc:{provider}")).bind(bob).execute(&app.state.db.write).await.unwrap();
    forget_totp_step(&app, root).await;
    let reauth = json!({"method": "totp", "code": code_now(&secret)});
    let r = app.post(&format!("/api/user/users/{ann}/temporary-password"), Some(&admin), json!({"password": "Temp-4821-pass", "reauth": reauth})).await;
    assert_eq!((r.json["code"].as_str(), r.json["kind"].as_str(), r.json["provider"].as_str()), (Some("password_managed_elsewhere"), Some("sso"), Some("Corp SSO")), "{}", r.text);
    assert_eq!(app.get(&format!("/api/user/users/{ann}/password"), Some(&admin)).await.json["managed_by"], json!({"kind": "sso", "provider": "Corp SSO"}));
    assert!(app.get(&format!("/api/user/users/{bob}/password"), Some(&admin)).await.json["managed_by"].is_null());
    // 本人也不能自己加一個。/ Nor can the person add one.
    let web = session_token(&app, ann).await;
    let r = app.post("/api/auth/password", Some(&web), json!({"new_password": "ann's own password"})).await;
    assert_eq!(r.json["code"], "password_managed_elsewhere", "{}", r.text);

    // SCIM 管的帳號，有密碼也不行。/ A SCIM-managed account, even with a password.
    sqlx::query("INSERT INTO telepy_scim_user (provider_id, user_id, user_name, created_at, updated_at) VALUES (?, ?, 'bob@corp.test', ?, ?)")
        .bind(provider)
        .bind(bob)
        .bind(&now)
        .bind(&now)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let r = app.post(&format!("/api/user/users/{bob}/password-link"), Some(&admin), json!({"reauth": {"method": "recovery_code", "code": "nope"}})).await;
    assert_eq!((r.json["code"].as_str(), r.json["kind"].as_str()), (Some("password_managed_elsewhere"), Some("scim")), "{}", r.text);
}

#[tokio::test]
async fn the_server_command_prints_a_link_or_sets_a_temporary_password() {
    let app = common::spawn().await;
    let (_admin, bob_web) = app.admin_and_user("root", "bob").await;
    let bob = uid(&app, "bob").await;
    use telepy_server::api::passwords::reset_command;
    assert_eq!(reset_command(&app.state, "nobody", "3d", true, false).await.unwrap(), 1);
    assert_eq!(reset_command(&app.state, "bob", "9d", true, false).await.unwrap(), 1);
    assert_eq!(reset_command(&app.state, "bob", "24h", false, false).await.unwrap(), 0);
    assert!(db::passwords::live_link(&app.state.db, bob).await.unwrap().unwrap().created_by.is_none());
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob_web)).await.status, StatusCode::OK);
    assert_eq!(events(&app, "password_link").await, ["telepy-server (command line) made a password reset link for bob, valid for 1 day"]);

    // 密碼直接給，不經環境變數：所有整合測試在同一個行程裡同時跑。/ The password is passed in, not through the
    // environment: every integration test runs in one process at the same time.
    let typed = || Ok("Temp-from-shell".to_string());
    assert_eq!(telepy_server::api::passwords::reset_command_with(&app.state, "bob", "3d", true, true, typed).await.unwrap(), 0);
    assert_eq!(app.get("/api/auth/user/profile", Some(&bob_web)).await.status, StatusCode::UNAUTHORIZED);
    assert!(db::passwords::live_link(&app.state.db, bob).await.unwrap().is_none());
    assert_eq!(events(&app, "password_temporary").await, ["telepy-server (command line) set a temporary password for bob, valid for 7 days; their reset link stopped working; 1 browser signed out"]);
    let web = token_for(&app, "bob", "Temp-from-shell").await;
    assert_eq!(app.get("/api/auth/user/profile", Some(&web)).await.json["mfa_missing"], json!(["password"]));
}
