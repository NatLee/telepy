//! `telepy admin users` 走的 API：管理員的帳號路由（列出 / 建立帳號、重設密碼、核准註冊）只開給 `telepy login` 的瀏覽器
//! 登入——個人 API token、其他 OAuth app 一律 `cli_sign_in_required`；CLI 的每個寫入都要一個新的驗證碼或復原碼，管理員
//! 沒有第二因素就 `second_factor_required`；角色與群組可以用名稱。網頁登入照舊。
//! The API behind `telepy admin users`: an administrator's account routes (list / create accounts, reset passwords,
//! approve sign-ups) are open to `telepy login` browser sign-ins only — personal API tokens and other OAuth apps get
//! `cli_sign_in_required`; every write from the CLI needs a fresh authenticator or recovery code, and an administrator
//! without a second factor gets `second_factor_required`; roles and groups may be named. Web sign-ins are unchanged.
use crate::common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::{Resp, TestApp};
use telepy_server::mfa;

const REDIRECT: &str = "http://127.0.0.1:33418/callback";
const VERIFIER: &str = "verifier-verifier-verifier-verifier-verifier-0123";

/// 一次 OAuth 登入（註冊一個叫 `client_name` 的 public client、網頁核可、PKCE 換 token），回 access token。
/// `telepy CLI (<host>)` + loopback 的 redirect = `telepy login` 做的事。
/// One OAuth sign-in (register a public client named `client_name`, approve on the web, PKCE exchange); returns the
/// access token. `telepy CLI (<host>)` with a loopback redirect is what `telepy login` does.
async fn oauth_sign_in(app: &TestApp, web: &str, client_name: &str, redirect: &str) -> String {
    oauth_sign_in_with(app, web, client_name, redirect, &["tunnels:read"]).await
}

/// 同上，但拿到的是這些 scope（要明說才給的也點名了）。/ The same, holding these scopes (the opt-in ones named as well).
pub(crate) async fn oauth_sign_in_with(app: &TestApp, web: &str, client_name: &str, redirect: &str, scopes: &[&str]) -> String {
    let r = app.post("/api/oauth/register", None, json!({"client_name": client_name, "redirect_uris": [redirect], "token_endpoint_auth_method": "none"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let client_id = r.json["client_id"].as_str().unwrap().to_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let r = app
        .post(
            "/api/oauth/authorize",
            Some(web),
            json!({"response_type": "code", "client_id": client_id, "redirect_uri": redirect, "code_challenge": challenge, "code_challenge_method": "S256", "scope": scopes.join(" "), "scopes": scopes, "opt_in": scopes, "approve": true}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let to = url::Url::parse(r.json["redirect_to"].as_str().unwrap()).unwrap();
    let code = to.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned();
    let form = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([("grant_type", "authorization_code"), ("code", code.as_str()), ("client_id", client_id.as_str()), ("code_verifier", VERIFIER), ("redirect_uri", redirect)])
        .finish();
    let req = Request::post("/api/oauth/token").header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(form)).unwrap();
    let r = app.send(req).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["access_token"].as_str().unwrap().to_string()
}

async fn api_token(app: &TestApp, web: &str) -> String {
    let r = app.post("/api/auth/tokens", Some(web), json!({"name": "ci", "scopes": ["tunnels:read", "tunnels:manage"], "expires_at": (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339()})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["secret"].as_str().unwrap().to_string()
}

fn code_at(secret_b32: &str, offset: i64) -> String {
    let secret = mfa::base32_decode(secret_b32).unwrap();
    let step = mfa::totp_step(chrono::Utc::now().timestamp() as u64) as i64 + offset;
    format!("{:06}", mfa::hotp(&secret, step as u64))
}

fn totp(code: &str) -> Value {
    json!({"method": "totp", "code": code})
}

async fn user_id(app: &TestApp, name: &str) -> i64 {
    telepy_server::db::users::by_username(&app.state.db, name).await.unwrap().unwrap().id
}

/// 管理員在網頁上打開驗證器 App：回 (金鑰, 復原碼)。/ The admin turns on an authenticator app on the web: (secret, recovery codes).
async fn enable_totp(app: &TestApp, web: &str, admin: &str) -> (String, Vec<String>) {
    let r = app.post("/api/auth/mfa/totp/setup", Some(web), json!({"password": "pw"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let r = app.post("/api/auth/mfa/totp/enable", Some(web), json!({"code": code_at(&secret, 0)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let codes = serde_json::from_value(r.json["recovery_codes"].clone()).unwrap();
    // 下一個證明可以用現在這一步的碼（「下一個 30 秒」）。/ Let the next proof use the current step's code ("the next 30 seconds").
    let id = user_id(app, admin).await;
    sqlx::query("UPDATE telepy_user_mfa SET totp_last_step = NULL WHERE user_id = ?").bind(id).execute(&app.state.db.write).await.unwrap();
    (secret, codes)
}

/// 一筆等著核准的自己註冊。/ A self-registration waiting for approval.
async fn sign_up(app: &TestApp, username: &str) -> i64 {
    let r = app.post("/api/auth/register", None, json!({"username": username, "password": format!("{username}-password"), "note": "from ops"})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
    user_id(app, username).await
}

/// 九條路由（方法、路徑、body）。/ The nine routes.
fn routes(bob: i64, carol: i64) -> Vec<(Method, String, Value)> {
    vec![
        (Method::GET, "/api/user/users".into(), Value::Null),
        (Method::POST, "/api/user/users".into(), json!({"username": "dave"})),
        (Method::GET, format!("/api/user/users/{bob}/password"), Value::Null),
        (Method::POST, format!("/api/user/users/{bob}/password-link"), json!({})),
        (Method::DELETE, format!("/api/user/users/{bob}/password-link"), json!({})),
        (Method::POST, format!("/api/user/users/{bob}/temporary-password"), json!({"password": "a temporary one"})),
        (Method::GET, "/api/user/registrations".into(), Value::Null),
        (Method::POST, format!("/api/user/registrations/{carol}/approve"), json!({})),
        (Method::POST, format!("/api/user/registrations/{carol}/decline"), json!({})),
    ]
}

async fn call(app: &TestApp, token: &str, (m, path, body): &(Method, String, Value)) -> Resp {
    app.request(m.clone(), path, Some(token), (!body.is_null()).then(|| body.clone())).await
}

#[tokio::test]
async fn api_tokens_and_other_apps_are_refused_on_every_admin_account_route() {
    let app = common::spawn().await;
    let (web, bob_web) = app.admin_and_user("root", "bob").await;
    let (bob, carol) = (user_id(&app, "bob").await, sign_up(&app, "carol").await);

    let pat = api_token(&app, &web).await;
    let editor = oauth_sign_in(&app, &web, "Code Editor Agent", REDIRECT).await;
    let agent = oauth_sign_in(&app, &web, "Some Agent", "https://agent.example/callback").await;
    for (who, token) in [("API token", &pat), ("Code Editor Agent", &editor), ("Some Agent", &agent)] {
        for route in routes(bob, carol) {
            let r = call(&app, token, &route).await;
            assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("cli_sign_in_required")), "{who}: {} {}: {}", route.0, route.1, r.text);
            assert!(r.json["error"].as_str().unwrap().contains("telepy login"), "{}", r.text);
        }
    }
    // 什麼都沒變。/ Nothing changed.
    assert!(telepy_server::db::users::by_username(&app.state.db, "dave").await.unwrap().is_none());
    assert_eq!(app.get("/api/user/registrations", Some(&web)).await.json["pending"], 1);

    // 其餘的管理員路由對 CLI 登入也關著。/ The other admin routes stay closed to the CLI too.
    let cli = oauth_sign_in(&app, &web, "telepy CLI (mac-studio.local)", REDIRECT).await;
    for (m, path, body) in [
        (Method::POST, format!("/api/user/users/{bob}"), json!({"is_active": false})),
        (Method::POST, format!("/api/user/users/{bob}"), json!({"is_superuser": true})),
        (Method::DELETE, format!("/api/user/users/{bob}/mfa"), json!({})),
        (Method::POST, "/api/access/groups".to_string(), json!({"name": "x"})),
    ] {
        let r = app.request(m.clone(), &path, Some(&cli), Some(body)).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_route")), "{m} {path}: {}", r.text);
    }

    // CLI 登入的不是管理員：伺服器原本的 403。/ A CLI sign-in of someone who isn't an admin: the usual 403.
    let bob_cli = oauth_sign_in(&app, &bob_web, "telepy CLI (bobs-laptop)", REDIRECT).await;
    for route in routes(bob, carol) {
        let r = call(&app, &bob_cli, &route).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{} {}: {}", route.0, route.1, r.text);
        assert!(r.json["code"].is_null(), "not an administrator, no code: {}", r.text);
    }
}

#[tokio::test]
async fn a_cli_sign_in_reads_and_every_write_needs_a_fresh_code() {
    let app = common::spawn().await;
    let (web, _bob_web) = app.admin_and_user("root", "bob").await;
    let bob = user_id(&app, "bob").await;
    let carol = sign_up(&app, "carol").await;
    let cli = oauth_sign_in(&app, &web, "telepy CLI (mac-studio.local)", REDIRECT).await;

    // 讀取不必證明。/ Reads need no proof.
    let r = app.get("/api/user/users", Some(&cli)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["users"].as_array().unwrap().iter().any(|u| u["username"] == "carol" && u["registration"] == "pending"), "{}", r.text);
    assert_eq!(app.get(&format!("/api/user/users/{bob}/password"), Some(&cli)).await.json["has_password"], true);
    assert_eq!(app.get("/api/user/registrations", Some(&cli)).await.json["pending"], 1);

    // 管理員沒有第二因素：每個寫入都拒絕（網頁在這時是不問的）。/ No second factor: every write is refused (the web wouldn't ask).
    for route in routes(bob, carol).into_iter().filter(|r| r.0 != Method::GET) {
        let r = call(&app, &cli, &route).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{} {}: {}", route.0, route.1, r.text);
        assert!(r.json["error"].as_str().unwrap().contains("telepy mfa totp add"), "{}", r.text);
    }
    assert!(telepy_server::db::users::by_username(&app.state.db, "dave").await.unwrap().is_none());

    let (secret, recovery) = enable_totp(&app, &web, "root").await;
    let role = app.post("/api/access/groups", Some(&web), json!({"name": "Ops"})).await.json["created_id"].as_i64().unwrap();
    let group = app.post("/api/access/share-groups", Some(&web), json!({"name": "SRE team"})).await.json["created_id"].as_i64().unwrap();

    // 沒帶碼：reauth_required，方法只有碼（終端機做不了 passkey）。/ No code: reauth_required, code methods only.
    let r = app.post("/api/user/users", Some(&cli), json!({"username": "dave", "roles": ["ops"], "groups": ["sre team"]})).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["methods"].clone()), (StatusCode::FORBIDDEN, Some("reauth_required"), json!(["totp", "recovery_code"])), "{}", r.text);
    let r = app.post("/api/user/users", Some(&cli), json!({"username": "dave", "reauth": {"method": "passkey", "challenge_id": "x", "credential": {}}})).await;
    assert!(r.json["method"].is_array(), "a passkey proof is not for the CLI: {}", r.text);

    // 角色名稱打錯：欄位錯誤，碼沒被用掉——同一個碼接著就能用。/ A mistyped role: a field error, and the code isn't used up.
    let now = code_at(&secret, 0);
    let r = app.post("/api/user/users", Some(&cli), json!({"username": "dave", "roles": ["opz"], "reauth": totp(&now)})).await;
    assert_eq!(r.json["roles"][0], "No role is called \"opz\".", "{}", r.text);
    let r = app.post("/api/user/users", Some(&cli), json!({"username": "dave", "email": "dave@corp.example", "roles": ["ops"], "groups": ["sre team"], "reauth": totp(&now)})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert!(r.json["link"]["url"].as_str().is_some_and(|u| u.contains("/account-setup#")), "{}", r.text);
    let dave = r.json["user"]["id"].as_i64().unwrap();
    let members: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM telepy_user_group_member WHERE user_id = ? ORDER BY group_id").bind(dave).fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(members, vec![role, group], "roles and groups by name");

    // 同一個碼再用一次：拒絕（伺服器記住用過的那一步）；下一個碼才行。/ The same code again is refused; the next one works.
    let link = format!("/api/user/users/{bob}/password-link");
    let r = app.post(&link, Some(&cli), json!({"expires_in": 3600, "reauth": totp(&now)})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("mfa_invalid")), "{}", r.text);
    assert!(app.get(&format!("/api/user/users/{bob}/password"), Some(&cli)).await.json["link"].is_null(), "no link was issued");
    let next = code_at(&secret, 1);
    let r = app.post(&link, Some(&cli), json!({"expires_in": 3600, "reauth": totp(&next)})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert!(r.json["url"].as_str().unwrap().contains("/account-setup#"));
    // 剛用過的那一步也不能拿來收回連結。/ That step can't cancel the link either.
    let r = app.request(Method::DELETE, &link, Some(&cli), Some(json!({"reauth": totp(&next)}))).await;
    assert_eq!(r.json["code"], "mfa_invalid", "{}", r.text);
    let r = app.request(Method::DELETE, &link, Some(&cli), Some(json!({}))).await;
    assert_eq!(r.json["code"], "reauth_required", "{}", r.text);
    assert!(app.get(&format!("/api/user/users/{bob}/password"), Some(&cli)).await.json["link"].is_object(), "still there");

    // 復原碼：用一次就沒了。/ Recovery codes: each works once.
    let temp = format!("/api/user/users/{bob}/temporary-password");
    // 不合規則的臨時密碼先被擋下，碼還沒用掉（下面同一個復原碼照樣能用）。/ A temporary password that breaks a rule is
    // refused before the code is spent (the same recovery code still works below).
    let r = app.post(&temp, Some(&cli), json!({"password": "short", "reauth": {"method": "recovery_code", "code": recovery[0]}})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("password_rule")), "{}", r.text);
    let r = app.post(&temp, Some(&cli), json!({"password": "bobs temporary one", "reauth": {"method": "recovery_code", "code": recovery[0]}})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app.post(&temp, Some(&cli), json!({"password": "bobs temporary two", "reauth": {"method": "recovery_code", "code": recovery[0]}})).await;
    assert_eq!(r.json["code"], "mfa_invalid", "{}", r.text);
    let r = app.request(Method::DELETE, &link, Some(&cli), Some(json!({"reauth": {"method": "recovery_code", "code": recovery[1]}}))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);

    // 復原碼用光了：只列驗證器的碼。/ The recovery codes used up: only the authenticator's code is listed.
    sqlx::query("UPDATE telepy_recovery_code SET used_at = created_at").execute(&app.state.db.write).await.unwrap();
    let r = app.request(Method::DELETE, &link, Some(&cli), Some(json!({}))).await;
    assert_eq!((r.json["methods"].clone(), r.json["error"].as_str()), (json!(["totp"]), Some("Confirm it's you with a code from your authenticator app.")), "{}", r.text);

    // 網頁登入照舊：建立帳號要證明（有因素了），收回連結不問。/ The web as before.
    let r = app.post("/api/user/users", Some(&web), json!({"username": "erin"})).await;
    assert_eq!(r.json["code"], "reauth_required", "{}", r.text);
    assert_eq!(app.delete(&link, Some(&web)).await.status, StatusCode::NO_CONTENT);

    // 稽核日誌說得出是從哪個 CLI 登入做的。/ The audit log tells which CLI sign-in did it.
    let sign_in: i64 = sqlx::query_scalar("SELECT id FROM telepy_oauth_grant").fetch_one(&app.state.db.read).await.unwrap();
    let said: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event IN ('user_created', 'password_link', 'password_temporary') ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(
        said,
        [
            "created dave (signs in with a setup link, valid for 3 days; roles \"Ops\"; groups \"SRE team\")",
            "made a password reset link for bob, valid for 1 hour; 1 browser signed out",
            "set a temporary password for bob, valid for 7 days; their reset link stopped working",
        ]
        .map(|what| format!("root via telepy CLI (mac-studio.local, sign-in {sign_in}) {what}"))
    );
}

#[tokio::test]
async fn sign_ups_are_approved_with_named_roles_or_declined_from_the_cli() {
    let app = common::spawn().await;
    let (web, _) = app.admin_and_user("root", "bob").await;
    let cli = oauth_sign_in(&app, &web, "telepy CLI (mac-studio.local)", REDIRECT).await;
    let (secret, _) = enable_totp(&app, &web, "root").await;
    let carol = sign_up(&app, "carol").await;
    let frank = sign_up(&app, "frank").await;
    let role = app.post("/api/access/groups", Some(&web), json!({"name": "ops"})).await.json["created_id"].as_i64().unwrap();
    let group = app.post("/api/access/share-groups", Some(&web), json!({"name": "sre"})).await.json["created_id"].as_i64().unwrap();

    let approve = format!("/api/user/registrations/{carol}/approve");
    let r = app.post(&approve, Some(&cli), json!({"roles": ["OPS"]})).await;
    assert_eq!(r.json["code"], "reauth_required", "{}", r.text);
    let r = app.post(&approve, Some(&cli), json!({"roles": ["OPS"], "groups": ["sre"], "reauth": totp(&code_at(&secret, 0))})).await;
    assert_eq!((r.status, r.json["is_active"].as_bool()), (StatusCode::OK, Some(true)), "{}", r.text);
    let members: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM telepy_user_group_member WHERE user_id = ? ORDER BY group_id").bind(carol).fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(members, vec![role, group]);
    assert_eq!(app.post("/api/auth/token", None, json!({"username": "carol", "password": "carol-password"})).await.status, StatusCode::OK);
    // 已經決定過的：409，不問碼。/ Already decided: 409 without asking for a code.
    let r = app.post(&approve, Some(&cli), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("not_pending")), "{}", r.text);

    let decline = format!("/api/user/registrations/{frank}/decline");
    let r = app.post(&decline, Some(&cli), json!({"reason": "not on the team"})).await;
    assert_eq!(r.json["code"], "reauth_required", "{}", r.text);
    let r = app.post(&decline, Some(&cli), json!({"reason": "not on the team", "reauth": totp(&code_at(&secret, 1))})).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    let list = app.get("/api/user/registrations", Some(&cli)).await.json;
    let row = list["registrations"].as_array().unwrap().iter().find(|r| r["username"] == "frank").unwrap().clone();
    assert_eq!((row["status"].as_str(), row["reason"].as_str(), row["decided_by"].as_str()), (Some("declined"), Some("not on the team"), Some("root")), "{list}");
    let r = app.post(&decline, Some(&cli), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::CONFLICT, Some("not_pending")), "{}", r.text);

    let sign_in: i64 = sqlx::query_scalar("SELECT id FROM telepy_oauth_grant").fetch_one(&app.state.db.read).await.unwrap();
    let said: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'registration' AND message LIKE 'root %' ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(
        said,
        ["approved carol's sign-up; roles \"ops\"; groups \"sre\"", "declined frank's sign-up: not on the team"].map(|what| format!("root via telepy CLI (mac-studio.local, sign-in {sign_in}) {what}"))
    );
}

/// 建帳號、核准註冊時確認過是本人（驗證碼或復原碼）就算數：群組的通道要先確認也不再問一次，紀錄說得出是從哪裡做的。
/// Confirming it's you while creating an account or approving a sign-up (a code) counts: a group whose tunnels ask people
/// to confirm doesn't ask again, and the log says where it was done.
#[tokio::test]
async fn a_code_also_confirms_what_the_groups_give() {
    let app = common::spawn().await;
    let (web, _) = app.admin_and_user("root", "bob").await;
    let cli = oauth_sign_in(&app, &web, "telepy CLI (mac-studio.local)", REDIRECT).await;
    let (_, recovery) = enable_totp(&app, &web, "root").await;
    let carol = sign_up(&app, "carol").await;
    let db = &app.state.db;
    let new = telepy_server::db::tunnels::NewTunnel { user_id: user_id(&app, "root").await, host_friendly_name: "nas", key: "ssh-ed25519 AAAA nas", reverse_port: 31079, description: None };
    let nas = telepy_server::db::tunnels::create(db, new).await.unwrap().id;
    let sre = app.post("/api/access/share-groups", Some(&web), json!({"name": "sre"})).await.json["created_id"].as_i64().unwrap();
    let r = app.post(&format!("/api/reverse/server/{nas}/group-shares"), Some(&web), json!({"group_id": sre})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    telepy_server::db::tunnels::set_require_step_up(db, nas, true).await.unwrap();

    let sign_in: i64 = sqlx::query_scalar("SELECT id FROM telepy_oauth_grant").fetch_one(&db.read).await.unwrap();
    let from_cli = format!("root via telepy CLI (mac-studio.local, sign-in {sign_in})");
    let approve = format!("/api/user/registrations/{carol}/approve");
    for (n, (token, by, path, who, status)) in [
        (&web, "root", "/api/user/users", "dave", StatusCode::CREATED),
        (&cli, from_cli.as_str(), "/api/user/users", "erin", StatusCode::CREATED),
        (&cli, from_cli.as_str(), approve.as_str(), "carol", StatusCode::OK),
    ]
    .into_iter()
    .enumerate()
    {
        let r = app.post(path, Some(token), json!({"username": who, "groups": ["sre"], "reauth": {"method": "recovery_code", "code": recovery[n]}})).await;
        assert_eq!(r.status, status, "{who}: {}", r.text);
        let line: String = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'share' ORDER BY id DESC").fetch_one(&db.read).await.unwrap();
        assert_eq!(line, format!("{who} can use \"nas\" through the group \"sre\" (view, no accounts): {by} added them to the group"));
    }
}
