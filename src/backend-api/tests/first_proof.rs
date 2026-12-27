//! 帳號還沒有第二因素時，在網頁加第一個「以後證明是你」的東西（驗證器 App、passkey、連結單一登入）之前，先證明是你：
//! 帳號密碼，或 Google／單一登入 15 分鐘內說過是你——登入時說的，或在原地再請它確認一次。三條路由是同一個規則，所以是同一張表。
//! Before an account without a second factor adds the first thing that proves it's them from then on (an authenticator
//! app, a passkey, a single sign-on link), they prove it's them: with the account's password, or because Google or single
//! sign-on said so in the last 15 minutes, when they signed in or when asked again on the spot. One rule for three
//! routes: one table.
use crate::common;

use axum::http::StatusCode;
use serde_json::{json, Value};

use common::TestApp;
use telepy_server::{db, mfa};

const PASSWORD: &str = "secret";
/// `PASSWORD` 的雜湊，只算 1000 次（跟 `auth/password.rs` 測試的向量同一個）：這裡要比對很多次密碼，照正式的一百萬次要一分多鐘。
/// The hash of `PASSWORD` with 1000 iterations only (the vector of the tests in `auth/password.rs`): passwords are checked
/// many times here, and the million iterations of a real one made that more than a minute.
const PASSWORD_HASH: &str = "pbkdf2_sha256$1000$abcdefghijklmnopqrstuv$1nE4fvOmiD+ZePp39y6TYTXfkn5HEwJDyz8e6UkQE1w=";

async fn app_with_public_url() -> TestApp {
    let mut app = common::spawn().await;
    let mut config = app.state.config.clone();
    // passkey 要知道網址。/ Passkeys need to know the address.
    config.public_url = Some("https://telepy.test".into());
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    app
}

/// 三條「加一個以後證明是你的東西」的路由。/ The three routes that add something that proves it's you from then on.
async fn routes(app: &TestApp) -> [String; 3] {
    let now = telepy_server::util::now_db();
    let provider = sqlx::query("INSERT INTO telepy_oidc_provider (slug, name, issuer, client_id, enabled, created_at, updated_at) VALUES ('corp', 'Corp', 'https://idp.test', 'telepy', 1, ?, ?)")
        .bind(&now)
        .bind(&now)
        .execute(&app.state.db.write)
        .await
        .unwrap()
        .last_insert_rowid();
    ["/api/auth/mfa/totp/setup".into(), "/api/auth/passkeys/register/options".into(), format!("/api/auth/oidc/links/{provider}")]
}

async fn account(app: &TestApp, username: &str, password_hash: &str) -> i64 {
    db::users::create(&app.state.db, db::users::NewUser { username, password_hash, email: "", first_name: "", last_name: "" }).await.unwrap().id
}

/// 有密碼的帳號。/ An account with a password.
async fn pat(app: &TestApp) -> i64 {
    account(app, "pat", PASSWORD_HASH).await
}

/// 沒有密碼的帳號。/ An account without one.
async fn sso_only(app: &TestApp) -> i64 {
    account(app, "sso-only", &telepy_server::auth::password::unusable_password()).await
}

/// `minutes` 分鐘前用 `method` 開的網頁登入；`None` = 沒有登入紀錄的 token（升級前的）。回 token pair。
/// A web sign-in made `minutes` ago with `method`; `None` = a token without a record of one (from before those).
async fn signed_in(app: &TestApp, user: i64, method: Option<&str>, minutes: u64) -> Value {
    let Some(method) = method else {
        return json!({ "access_token": app.state.jwt.access(user, std::time::Duration::from_secs(600)) });
    };
    let pair = app.signed_in(user, method).await;
    app.sign_in_aged(user, minutes).await;
    pair
}

/// 這個人最近一次網頁登入的代號。/ The id of this person's latest web sign-in.
async fn latest(app: &TestApp, user: i64) -> i64 {
    sqlx::query_scalar("SELECT MAX(id) FROM telepy_web_session WHERE user_id = ?").bind(user).fetch_one(&app.state.db.read).await.unwrap()
}

fn access(pair: &Value) -> &str {
    pair["access_token"].as_str().unwrap()
}

const OK: (u16, Option<&str>) = (200, None);
const ASK_PASSWORD: (u16, Option<&str>) = (403, Some("password_required"));
const ASK_SIGN_IN: (u16, Option<&str>) = (403, Some("recent_sign_in_required"));
const WRONG: (u16, Option<&str>) = (400, Some("wrong_password"));

#[tokio::test]
async fn the_first_one_takes_the_password_or_a_provider_that_just_said_it_is_them() {
    let app = app_with_public_url().await;
    let routes = routes(&app).await;
    let (pat, sso_only) = (pat(&app).await, sso_only(&app).await);

    // (誰, 這次登入的方式, 幾分鐘前, 送來的密碼, 結果) / (who, how this sign-in was made, minutes ago, the password sent, the answer)
    let rows: [(i64, Option<&str>, u64, Option<&str>, (u16, Option<&str>)); 19] = [
        // 有密碼：剛用密碼登入也要再打一次。/ With a password: asked for again, also right after signing in with it.
        (pat, Some("password"), 0, None, ASK_PASSWORD),
        (pat, Some("password"), 0, Some(""), ASK_PASSWORD),
        (pat, Some("password"), 0, Some("not it"), WRONG),
        (pat, Some("password"), 0, Some(PASSWORD), OK),
        (pat, Some("password"), 600, Some(PASSWORD), OK),
        // 提供者剛確認過是本人：不必再打。/ A provider has just said it's them: nothing more.
        (pat, Some("google"), 0, None, OK),
        (pat, Some("sso"), 14, None, OK),
        (pat, Some("google"), 0, Some("not it"), WRONG),
        // 太久以前的不算。/ Too long ago doesn't count.
        (pat, Some("sso"), 16, None, ASK_PASSWORD),
        (pat, Some("google"), 16, Some(PASSWORD), OK),
        // passkey 已經不在這個帳號上了；沒有紀錄的登入不知道是誰開的。
        // The passkey is no longer on the account; and nobody knows who made a sign-in without a record.
        (pat, Some("passkey"), 0, None, ASK_PASSWORD),
        (pat, None, 0, None, ASK_PASSWORD),
        (pat, None, 0, Some(PASSWORD), OK),
        // 沒有密碼：只能重新登入。/ Without a password: signing in again is what's left.
        (sso_only, Some("sso"), 0, None, OK),
        (sso_only, Some("google"), 14, Some("it has none"), OK),
        (sso_only, Some("sso"), 16, None, ASK_SIGN_IN),
        (sso_only, Some("sso"), 16, Some("it has none"), ASK_SIGN_IN),
        (sso_only, Some("password"), 0, None, ASK_SIGN_IN),
        (sso_only, None, 0, None, ASK_SIGN_IN),
    ];
    let mut wrong = Vec::new();
    for (row, (who, method, minutes, password, want)) in rows.iter().enumerate() {
        let web = signed_in(&app, *who, *method, *minutes).await;
        for route in &routes {
            let body = password.map(|p| json!({ "password": p })).unwrap_or_else(|| json!({}));
            let r = app.post(route, Some(access(&web)), body).await;
            let got = (r.status.as_u16(), r.json["code"].as_str());
            if got != *want {
                wrong.push(format!("row {row} ({method:?}, {minutes} min, {password:?}) {route}: {got:?}, not {want:?}"));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// 提供者在原地確認過，跟剛經由它登入一樣算——不管這次登入當初是用什麼開的、多久以前。確認也會過期；只認這個人自己、還有效的登入。
/// A provider that confirms it on the spot counts like a sign-in made through it just now, whatever this sign-in was made
/// with and however long ago. That runs out too; and only a live sign-in of that very person can be confirmed.
#[tokio::test]
async fn a_provider_that_confirms_it_on_the_spot_counts_as_well() {
    let app = app_with_public_url().await;
    let [totp, ..] = routes(&app).await;
    let (pat, sso_only) = (pat(&app).await, sso_only(&app).await);
    let mut wrong = Vec::new();
    // (誰, 這次登入的方式, 確認是幾分鐘前, 結果) / (who, how this sign-in was made, how many minutes ago it was confirmed, the answer)
    for (who, method, minutes, want) in [
        (pat, "password", 0, OK),
        (pat, "password", 14, OK),
        (pat, "password", 16, ASK_PASSWORD),
        (sso_only, "sso", 14, OK),
        (sso_only, "sso", 16, ASK_SIGN_IN),
        (sso_only, "passkey", 0, OK),
    ] {
        let web = signed_in(&app, who, Some(method), 600).await;
        let sid = latest(&app, who).await;
        assert!(db::web_sessions::confirm(&app.state.db, sid, who, chrono::Utc::now() - chrono::Duration::minutes(minutes)).await.unwrap());
        let r = app.post(&totp, Some(access(&web)), json!({})).await;
        let got = (r.status.as_u16(), r.json["code"].as_str());
        if got != want {
            wrong.push(format!("{method}, confirmed {minutes} min ago: {got:?}, not {want:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());

    let web = signed_in(&app, sso_only, Some("sso"), 16).await;
    let sid = latest(&app, sso_only).await;
    let now = chrono::Utc::now();
    assert!(!db::web_sessions::confirm(&app.state.db, sid, pat, now).await.unwrap(), "somebody else's sign-in");
    db::web_sessions::revoke(&app.state.db, sid, "user").await.unwrap();
    assert!(!db::web_sessions::confirm(&app.state.db, sid, sso_only, now).await.unwrap(), "a sign-in that has ended");
    assert_eq!(app.post(&totp, Some(access(&web)), json!({})).await.status, StatusCode::UNAUTHORIZED);
}

/// 拒絕的同時說「現在」能請誰確認：頁面開著的時候，提供者可能被關掉、連結可能被解除。設第一組密碼的那條路也一樣。
/// The refusal says who can confirm it *right now*: while the page was open a provider may have been switched off or
/// unlinked. The same for setting a first password.
#[tokio::test]
async fn the_refusal_names_who_can_confirm_it_right_now() {
    let mut app = app_with_public_url().await;
    let [totp, passkey, link] = routes(&app).await;
    let provider = link.rsplit('/').next().unwrap().to_string();
    let (pat, sso_only) = (pat(&app).await, sso_only(&app).await);
    let google_only = account(&app, "google-only", &telepy_server::auth::password::unusable_password()).await;
    for (who, via) in [(pat, "google".to_string()), (pat, format!("oidc:{provider}")), (sso_only, format!("oidc:{provider}")), (google_only, "google".to_string())] {
        sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES (?, ?, ?)").bind(&via).bind(format!("{via} {who}")).bind(who).execute(&app.state.db.write).await.unwrap();
    }
    let pat_web = signed_in(&app, pat, Some("password"), 0).await;
    let sso_web = signed_in(&app, sso_only, Some("sso"), 16).await;
    let google_web = signed_in(&app, google_only, Some("google"), 16).await;
    let mut wrong = Vec::new();
    const CLIENT: &str = "test-client.apps.googleusercontent.com";
    let (g, c) = (json!({"kind": "google", "name": "Google", "client_id": CLIENT}), json!({"kind": "sso", "id": provider.parse::<i64>().unwrap(), "name": "Corp"}));
    // 這台伺服器有沒有 Google 登入、提供者開不開 → 每個人被拒絕時聽到誰。
    // Whether this server has Google sign-in and the provider is on → whom each person hears about when refused.
    for (google, on, pat_hears, sso_hears, google_hears) in [
        (true, true, json!([g, c]), json!([c]), json!([g])),
        (true, false, json!([g]), json!([]), json!([g])),
        (false, true, json!([c]), json!([c]), json!([])),
    ] {
        let mut config = app.state.config.clone();
        config.google_client_id = google.then(|| CLIENT.to_string());
        app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
        app.router = telepy_server::app::build(app.state.clone());
        sqlx::query("UPDATE telepy_oidc_provider SET enabled = ?").bind(on).execute(&app.state.db.write).await.unwrap();
        let first_password = json!({"new_password": "a-Long-enough-1!"});
        for (who, web, route, body, code, want) in [
            ("pat", &pat_web, totp.as_str(), json!({}), "password_required", &pat_hears),
            ("pat", &pat_web, &passkey, json!({}), "password_required", &pat_hears),
            ("sso-only", &sso_web, &totp, json!({}), "recent_sign_in_required", &sso_hears),
            ("google-only", &google_web, &passkey, json!({}), "recent_sign_in_required", &google_hears),
            ("google-only", &google_web, "/api/auth/password", first_password.clone(), "recent_sign_in_required", &google_hears),
        ] {
            let r = app.post(route, Some(access(web)), body).await;
            if (r.json["code"].as_str(), &r.json["providers"]) != (Some(code), want) {
                wrong.push(format!("google {google}, provider {on}, {who} {route}: {}, not {code} {want}", r.text));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// 續期的登入還是原來那一次：不會因為頁面一直開著就變新的。
/// A renewed sign-in is still the same one: a page left open doesn't make it recent again.
#[tokio::test]
async fn renewing_a_sign_in_does_not_make_it_recent() {
    let app = app_with_public_url().await;
    let [totp, ..] = routes(&app).await;
    let user = sso_only(&app).await;
    let pair = signed_in(&app, user, Some("sso"), 16).await;
    let r = app.post("/api/auth/token/refresh", None, json!({ "refresh": pair["refresh_token"] })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app.post(&totp, Some(access(&r.json)), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("recent_sign_in_required")), "{}", r.text);
}

/// 打錯跟登入時打錯一樣算，也一起鎖；沒送不算一次嘗試。/ A wrong password counts like one at sign-in, and pauses both; none sent is no attempt.
#[tokio::test]
async fn wrong_passwords_pause_it_and_signing_in_alike() {
    let app = app_with_public_url().await;
    let [totp, passkey, link] = routes(&app).await;
    pat(&app).await;
    let web = app.login("pat", PASSWORD).await;
    sqlx::query("UPDATE site_settings_sitesettings SET signin_max_failures = 3").execute(&app.state.db.write).await.unwrap();
    for route in [&totp, &passkey, &link, &totp, &passkey] {
        assert_eq!(app.post(route, Some(&web), json!({})).await.json["code"], "password_required", "asking is no attempt");
    }
    for route in [&totp, &passkey] {
        assert_eq!(app.post(route, Some(&web), json!({"password": "not it"})).await.json["code"], "wrong_password");
    }
    let r = app.post(&link, Some(&web), json!({"password": "not it"})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("too_many_attempts")), "{}", r.text);
    assert!(r.json["retry_after"].as_i64().is_some_and(|s| s > 0), "{}", r.text);
    // 現在連對的也不收，登入也是。/ Now the right one isn't taken either, nor at sign-in.
    let r = app.post(&totp, Some(&web), json!({"password": PASSWORD})).await;
    assert_eq!(r.json["code"], "too_many_attempts", "{}", r.text);
    let r = app.post("/api/auth/token", None, json!({"username": "pat", "password": PASSWORD})).await;
    assert_eq!(r.json["code"], "too_many_attempts", "{}", r.text);
}

/// 已經有第二因素：照舊用它確認，密碼代替不了。/ With a second factor it is that one, as before; the password doesn't stand in for it.
#[tokio::test]
async fn the_password_does_not_stand_in_for_a_second_factor() {
    let app = app_with_public_url().await;
    let [totp, passkey, link] = routes(&app).await;
    let pat = pat(&app).await;
    let web = app.login("pat", PASSWORD).await;
    let r = app.post(&totp, Some(&web), json!({"password": PASSWORD})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let secret = mfa::base32_decode(r.json["secret"].as_str().unwrap()).unwrap();
    let code = format!("{:06}", mfa::hotp(&secret, mfa::totp_step(chrono::Utc::now().timestamp() as u64)));
    let r = app.post("/api/auth/mfa/totp/enable", Some(&web), json!({ "code": code })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let google = signed_in(&app, pat, Some("google"), 0).await;
    for token in [web.as_str(), access(&google)] {
        for route in [&passkey, &link] {
            let r = app.post(route, Some(token), json!({"password": PASSWORD})).await;
            assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("reauth_required")), "{route}: {}", r.text);
        }
    }
    let codes = app.post(&passkey, Some(&web), json!({"reauth": {"method": "totp", "code": "000000"}, "password": PASSWORD})).await;
    assert_eq!(codes.json["code"], "mfa_invalid", "{}", codes.text);
}

/// 做不到的先說，不要人白打一次密碼。/ What can't be done is said first, so nobody types a password for nothing.
#[tokio::test]
async fn what_cannot_be_done_is_said_before_the_password_is_asked() {
    let app = common::spawn().await;
    let [_, _, link] = routes(&app).await;
    let pat = pat(&app).await;
    let web = app.login("pat", PASSWORD).await;
    let provider: i64 = link.rsplit('/').next().unwrap().parse().unwrap();
    sqlx::query("INSERT INTO social_account (provider, unique_id, user_id) VALUES (?, 'sub-pat', ?)").bind(format!("oidc:{provider}")).bind(pat).execute(&app.state.db.write).await.unwrap();
    assert_eq!(app.post(&link, Some(&web), json!({})).await.json["code"], "already_linked");
    sqlx::query("UPDATE telepy_oidc_provider SET enabled = 0").execute(&app.state.db.write).await.unwrap();
    assert_eq!(app.post(&link, Some(&web), json!({})).await.status, StatusCode::NOT_FOUND);
}
