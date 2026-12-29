//! OIDC 單一登入：一個真的在 127.0.0.1 上聽的假身分提供者（discovery、JWKS、token 端點；授權頁由測試自己「按同意」），
//! 從 start → 身分提供者 → callback → 兌換票券走一遍：第一次登入建帳號、網域限制、同名帳號、依 email 連結、
//! 綁定 cookie、單次使用、mix-up、nonce、連結 / 解除連結、最後一個登入方式、管理員試登入。
//!
//! OIDC sign-in against a fake provider listening on 127.0.0.1 (discovery, JWKS, token endpoint; the test "approves"
//! the authorization itself): start → provider → callback → redeem, and every refusal along the way.
use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::Engine;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::{line, lines_of, scim, wait, Resp, TestApp};
use telepy_server::db;
use telepy_server::presence::{Entry, Kind};

const TEST_EC_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgoOS0b1VN1vPoF+hx
6a2O0kY/iM9BA4hhi4I0XC/9WIuhRANCAARtrvl4kHvci1sPgu/3SF6jp84zZZG6
4yQ1Oh1oLTPd54lw2rE/iCdhzEIJ4UdlLqlNHFpfOt39XfoxaBFatAoT
-----END PRIVATE KEY-----";

struct Code {
    claims: Value,
    nonce: String,
    challenge: String,
    redirect_uri: String,
    client_id: String,
}

#[derive(Default)]
struct Idp {
    issuer: String,
    /// 預期的 client secret（None = public client，client_id 在表單裡）。/ The expected secret (None = public client).
    secret: Option<String>,
    codes: HashMap<String, Code>,
    /// 下一個 id_token 用別的 nonce（測 nonce 檢查）。/ Sign the next id_token with another nonce.
    wrong_nonce: bool,
}

type Shared = Arc<Mutex<Idp>>;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

async fn discovery(State(idp): State<Shared>) -> Json<Value> {
    let i = idp.lock().unwrap().issuer.clone();
    Json(json!({
        "issuer": i,
        "authorization_endpoint": format!("{i}/authorize?tenant=t1"),
        "token_endpoint": format!("{i}/token"),
        "jwks_uri": format!("{i}/jwks"),
        "end_session_endpoint": format!("{i}/logout?tenant=t1"),
        "code_challenge_methods_supported": ["S256"],
    }))
}

async fn jwks() -> Json<Value> {
    Json(json!({"keys": [{
        "kty": "EC", "crv": "P-256", "kid": "k1", "alg": "ES256", "use": "sig",
        "x": "ba75eJB73ItbD4Lv90heo6fOM2WRuuMkNTodaC0z3ec",
        "y": "iXDasT-IJ2HMQgnhR2UuqU0cWl863f1d-jFoEVq0ChM"
    }]}))
}

async fn token(State(idp): State<Shared>, headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> (StatusCode, Json<Value>) {
    let mut i = idp.lock().unwrap();
    let bad = |e: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": e})));
    let Some(code) = form.get("code").and_then(|c| i.codes.remove(c)) else { return bad("invalid_grant") };
    // client 認證：有 secret 用 Basic，沒有就是表單裡的 client_id。/ Basic auth with a secret, else client_id in the form.
    let basic = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
        .and_then(|b| String::from_utf8(b).ok());
    match &i.secret {
        Some(s) if basic.as_deref() != Some(format!("{}:{s}", code.client_id).as_str()) => return bad("invalid_client"),
        None if form.get("client_id") != Some(&code.client_id) => return bad("invalid_client"),
        _ => {}
    }
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    if challenge != code.challenge || form.get("redirect_uri") != Some(&code.redirect_uri) || form.get("grant_type").map(String::as_str) != Some("authorization_code") {
        return bad("invalid_grant");
    }
    let nonce = if std::mem::take(&mut i.wrong_nonce) { "someone-else".to_string() } else { code.nonce };
    let mut claims = json!({"iss": i.issuer, "aud": code.client_id, "exp": now() + 300, "iat": now(), "nonce": nonce});
    for (k, v) in code.claims.as_object().unwrap() {
        claims[k] = v.clone();
    }
    let mut h = Header::new(Algorithm::ES256);
    h.kid = Some("k1".into());
    let id_token = encode(&h, &claims, &EncodingKey::from_ec_pem(TEST_EC_PEM.as_bytes()).unwrap()).unwrap();
    (StatusCode::OK, Json(json!({"access_token": "at", "token_type": "Bearer", "id_token": id_token})))
}

async fn start_idp(secret: Option<&str>) -> Shared {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let idp: Shared = Arc::new(Mutex::new(Idp { issuer: format!("http://{addr}"), secret: secret.map(str::to_string), ..Default::default() }));
    let router = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(jwks))
        .route("/token", post(token))
        .with_state(idp.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    idp
}

/// 授權頁上「按同意」：記下 code 會拿到哪些 claim，回 (code, state)。/ "Approve" at the provider; returns (code, state).
fn approve(idp: &Shared, authorize_url: &str, claims: Value) -> (String, String) {
    let url = url::Url::parse(authorize_url).unwrap();
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q.get("tenant").map(String::as_str), Some("t1"), "the endpoint's own query is kept");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(q["scope"].split(' ').any(|s| s == "openid"));
    let code = format!("code-{}", q["state"].chars().take(8).collect::<String>());
    idp.lock().unwrap().codes.insert(
        code.clone(),
        Code { claims, nonce: q["nonce"].clone(), challenge: q["code_challenge"].clone(), redirect_uri: q["redirect_uri"].clone(), client_id: q["client_id"].clone() },
    );
    (code, q["state"].clone())
}

/// Set-Cookie 裡有值的那些（`name=value`）。/ The non-empty cookies a response sets.
fn set_cookies(r: &Resp) -> Vec<String> {
    r.headers.get_all(header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok()).map(|v| v.split(';').next().unwrap().to_string()).filter(|c| !c.ends_with('=')).collect()
}

fn location(r: &Resp) -> String {
    assert_eq!(r.status, StatusCode::FOUND, "{} {:?}", r.text, r.headers);
    r.headers[header::LOCATION].to_str().unwrap().to_string()
}

async fn get_with(app: &TestApp, path: &str, cookies: &[String], token: Option<&str>) -> Resp {
    let mut req = Request::builder().method(Method::GET).uri(path);
    if !cookies.is_empty() {
        req = req.header(header::COOKIE, cookies.join("; "));
    }
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    app.send(req.body(Body::empty()).unwrap()).await
}

async fn post_with(app: &TestApp, method: Method, path: &str, cookies: &[String], token: Option<&str>, body: Value) -> Resp {
    let mut req = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/json");
    if !cookies.is_empty() {
        req = req.header(header::COOKIE, cookies.join("; "));
    }
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    app.send(req.body(Body::from(body.to_string())).unwrap()).await
}

/// start → 同意 → callback；回 callback 的回應與這個瀏覽器的 cookie。/ start → approve → callback.
async fn through(app: &TestApp, idp: &Shared, start_path: &str, cookies: &[String], claims: Value) -> (Resp, Vec<String>) {
    let r = get_with(app, start_path, cookies, None).await;
    let to = location(&r);
    assert!(to.starts_with(&idp.lock().unwrap().issuer), "to the provider: {to}");
    let jar = set_cookies(&r);
    assert_eq!(jar.len(), 1, "one binding cookie: {jar:?}");
    let (code, state) = approve(idp, &to, claims);
    let slug = start_path.trim_start_matches("/api/auth/oidc/").split('/').next().unwrap();
    let r = get_with(app, &format!("/api/auth/oidc/{slug}/callback?code={code}&state={state}"), &jar, None).await;
    (r, jar)
}

/// 整個登入：回兌換出來的 JSON（token 或錯誤 code）。/ A whole sign-in; returns the redeemed JSON, or the error code.
async fn sign_in(app: &TestApp, idp: &Shared, slug: &str, claims: Value) -> Result<Value, String> {
    let (r, _) = through(app, idp, &format!("/api/auth/oidc/{slug}/start"), &[], claims).await;
    let to = location(&r);
    if let Some(code) = to.split("sso_error=").nth(1) {
        return Err(code.split('&').next().unwrap().to_string());
    }
    let ticket = to.strip_prefix("/login?sso=").unwrap_or_else(|| panic!("{to}")).split('&').next().unwrap().to_string();
    let r = post_with(app, Method::POST, "/api/auth/oidc/redeem", &set_cookies(&r), None, json!({"ticket": ticket})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    Ok(r.json)
}

async fn whoami(app: &TestApp, token: &Value) -> String {
    let r = app.get("/api/auth/user/profile", token["access_token"].as_str()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json["username"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn sso_sign_in_creates_finds_and_refuses() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;

    // 管理員：檢查 discovery、新增（secret 只存不回）。/ Admin: discovery check, then add (the secret is never returned).
    let r = app.post("/api/site/oidc/discover", Some(&admin), json!({"issuer": format!("{issuer}/")})).await;
    assert_eq!((r.status, r.json["ok"].as_bool(), r.json["keys"].as_i64(), r.json["pkce"].as_str()), (StatusCode::OK, Some(true), Some(1), Some("S256")), "{}", r.text);
    let r = app.post("/api/site/oidc/discover", Some(&admin), json!({"issuer": "http://idp.example"})).await;
    assert!(r.json["issuer"].is_array(), "http only for loopback: {}", r.text);
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp IdP", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "allowed_domains": ["corp.example"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let p = &r.json["providers"][0];
    assert_eq!((p["slug"].as_str(), p["has_secret"].as_bool(), p["create_users"].as_bool(), p["link_by_email"].as_bool()), (Some("corp-idp"), Some(true), Some(true), Some(false)));
    assert_eq!(p["callback_url"], "http://localhost/api/auth/oidc/corp-idp/callback");
    assert!(!r.text.contains("s3cret"), "the secret never comes back");
    let id = r.json["created_id"].as_i64().unwrap();
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "x", "slug": "links", "issuer": issuer, "client_id": "c"})).await;
    assert!(r.json["slug"].is_array(), "reserved slug: {}", r.text);
    assert_eq!(app.get("/api/auth/sign-in-page", None).await.json["sso"], json!([{"slug": "corp-idp", "name": "Corp IdP"}]));

    // 第一次登入建帳號，第二次回到同一個。/ The first sign-in creates the account; the second finds it.
    let alice = json!({"sub": "u-1", "email": "alice@corp.example", "email_verified": true, "given_name": "Alice"});
    let t = sign_in(&app, &idp, "corp-idp", alice.clone()).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "alice");
    let user = telepy_server::db::users::by_username(&app.state.db, "alice").await.unwrap().unwrap();
    assert_eq!((user.email.as_str(), user.first_name.as_str(), user.password.starts_with('!')), ("alice@corp.example", "Alice", true));
    let t = sign_in(&app, &idp, "corp-idp", json!({"sub": "u-1", "email": "alice.renamed@corp.example", "email_verified": true})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "alice", "found by sub, not by email");
    let r = app.get("/api/auth/sign-ins", t["access_token"].as_str()).await;
    assert!(r.text.contains("\"sso\""), "recorded as an sso sign-in: {}", r.text);

    // 拒絕：網域、同名、沒有 email。/ Refusals: domain, a taken username, no email.
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "u-2", "email": "bob@other.example"})).await.unwrap_err(), "sso_domain_not_allowed");
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "u-3"})).await.unwrap_err(), "sso_no_email");
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "u-4", "email": "admin@corp.example", "email_verified": true})).await.unwrap_err(), "sso_username_taken");

    // 不建帳號：沒連結過就拒絕；依已驗證的 email 連結（沒驗證的不算）。/ No creation; link by a verified email only.
    let r = app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"create_users": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["providers"][0]["has_secret"], true, "an omitted secret is kept");
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "u-5", "email": "carol@corp.example", "email_verified": true})).await.unwrap_err(), "sso_not_linked");
    app.post("/api/site/settings", Some(&admin), json!({"allow_registration": true, "registration_approval": false})).await;
    let r = app.post("/api/auth/register", None, json!({"username": "dave", "password": "dave-password"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    sqlx::query("UPDATE auth_user SET email = 'Dave@Corp.example' WHERE username = 'dave'").execute(&app.state.db.write).await.unwrap();
    let dave = json!({"sub": "u-6", "email": "dave@corp.example", "email_verified": false});
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"link_by_email": true})).await;
    assert_eq!(sign_in(&app, &idp, "corp-idp", dave.clone()).await.unwrap_err(), "sso_email_unverified", "the domain list refuses an unverified email first");
    // 沒有網域清單時也一樣連不上：沒驗證的 email 不拿來認人。/ Without a domain list it still links nothing.
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"allowed_domains": []})).await;
    assert_eq!(sign_in(&app, &idp, "corp-idp", dave).await.unwrap_err(), "sso_not_linked", "an unverified email links nothing");
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"allowed_domains": ["corp.example"]})).await;
    let t = sign_in(&app, &idp, "corp-idp", json!({"sub": "u-6", "email": "dave@corp.example", "email_verified": "true"})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "dave");
    let t = sign_in(&app, &idp, "corp-idp", json!({"sub": "u-6", "email": "dave.new@corp.example", "email_verified": true})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "dave", "linked for good");

    // `next`：只收站內路徑。/ `next`: same-site paths only.
    let (r, jar) = through(&app, &idp, "/api/auth/oidc/corp-idp/start?next=%2Ftunnels%2Fkeys", &[], alice.clone()).await;
    let to = location(&r);
    assert!(to.starts_with("/login?sso=") && to.ends_with("&next=%2Ftunnels%2Fkeys"), "{to}");
    let ticket = to.trim_start_matches("/login?sso=").split('&').next().unwrap().to_string();
    // 票券：別的瀏覽器兌換不到（也不會作廢），同一個只能一次。/ Another browser can't redeem it (nor burn it); once only.
    let r = post_with(&app, Method::POST, "/api/auth/oidc/redeem", &jar, None, json!({"ticket": ticket})).await;
    assert_eq!(r.json["code"], "sso_browser", "the state cookie is not the ticket's: {}", r.text);
    let r = post_with(&app, Method::POST, "/api/auth/oidc/redeem", &[format!("telepy_oidc_t_{}=forged", ticket.chars().take(14).collect::<String>())], None, json!({"ticket": ticket})).await;
    assert_eq!(r.json["code"], "sso_expired", "a forged cookie gets nothing: {}", r.text);
    let r = get_with(&app, "/api/auth/oidc/corp-idp/start?next=%2F%2Fevil.example", &[], None).await;
    let (code, state) = approve(&idp, &location(&r), alice.clone());
    let r = get_with(&app, &format!("/api/auth/oidc/corp-idp/callback?code={code}&state={state}"), &set_cookies(&r), None).await;
    let to = location(&r);
    assert!(!to.contains("next="), "{to}");
    let ticket = to.trim_start_matches("/login?sso=").to_string();
    let jar = set_cookies(&r);
    assert_eq!(post_with(&app, Method::POST, "/api/auth/oidc/redeem", &jar, None, json!({"ticket": ticket})).await.status, StatusCode::OK);
    let r = post_with(&app, Method::POST, "/api/auth/oidc/redeem", &jar, None, json!({"ticket": ticket})).await;
    assert_eq!(r.json["code"], "sso_expired", "once only");

    // callback：沒有綁定 cookie、重播、別家的路徑、nonce 不對、身分提供者拒絕。
    // Callback: no binding cookie, a replay, another provider's path, a wrong nonce, the provider refusing.
    let r = get_with(&app, "/api/auth/oidc/corp-idp/start", &[], None).await;
    let (code, state) = approve(&idp, &location(&r), alice.clone());
    let jar = set_cookies(&r);
    let cb = format!("/api/auth/oidc/corp-idp/callback?code={code}&state={state}");
    assert_eq!(location(&get_with(&app, &cb, &[], None).await), "/login?sso_error=sso_browser&sso_provider=corp-idp");
    assert_eq!(location(&get_with(&app, &cb, &jar, None).await), "/login?sso_error=sso_expired&sso_provider=corp-idp", "the state is single use");
    app.post("/api/site/oidc", Some(&admin), json!({"name": "Other", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret"})).await;
    let r = get_with(&app, "/api/auth/oidc/corp-idp/start", &[], None).await;
    let (code, state) = approve(&idp, &location(&r), alice.clone());
    let r = get_with(&app, &format!("/api/auth/oidc/other/callback?code={code}&state={state}"), &set_cookies(&r), None).await;
    assert_eq!(location(&r), "/login?sso_error=sso_failed&sso_provider=other", "mix-up");
    idp.lock().unwrap().wrong_nonce = true;
    assert_eq!(sign_in(&app, &idp, "corp-idp", alice.clone()).await.unwrap_err(), "sso_failed", "nonce");
    let r = get_with(&app, "/api/auth/oidc/corp-idp/start", &[], None).await;
    let state = url::Url::parse(&location(&r)).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.to_string();
    let r = get_with(&app, &format!("/api/auth/oidc/corp-idp/callback?error=access_denied&state={state}"), &set_cookies(&r), None).await;
    assert_eq!(location(&r), "/login?sso_error=sso_denied&sso_provider=corp-idp");
    // 錯的 secret：換 code 失敗。/ A wrong secret: the exchange fails.
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"client_secret": "nope"})).await;
    assert_eq!(sign_in(&app, &idp, "corp-idp", alice.clone()).await.unwrap_err(), "sso_failed");
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"client_secret": "s3cret"})).await;

    // 停用的帳號、關掉的提供者。/ A disabled account; a turned-off provider.
    sqlx::query("UPDATE auth_user SET is_active = 0 WHERE username = 'alice'").execute(&app.state.db.write).await.unwrap();
    assert_eq!(sign_in(&app, &idp, "corp-idp", alice.clone()).await.unwrap_err(), "account_disabled");
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"enabled": false})).await;
    let r = get_with(&app, "/api/auth/oidc/corp-idp/start", &[], None).await;
    assert_eq!(location(&r), "/login?sso_error=sso_unknown&sso_provider=corp-idp");
    assert_eq!(app.get("/api/auth/sign-in-page", None).await.json["sso"], json!([{"slug": "other", "name": "Other"}]));
}

/// 沒登入成功也記得本來要去哪裡：在登入頁再試一次，就回得去。外面的網址照樣不收。
/// A sign-in that didn't work still knows where it was going, so trying again from the sign-in page gets there. An
/// address elsewhere is refused as ever.
#[tokio::test]
async fn a_failed_sign_in_keeps_where_it_was_going() {
    let app = common::spawn().await;
    let idp = start_idp(None).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy"})).await;
    let id = r.json["created_id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let start = |next: &str| format!("/api/auth/oidc/corp/start?next={}", urlencoding::encode(next));
    let mut wrong = Vec::new();
    for (next, kept) in [("/oauth/authorize?client_id=a&scope=x", "&next=%2Foauth%2Fauthorize%3Fclient_id%3Da%26scope%3Dx"), ("//evil.example", ""), ("", "")] {
        let mut check = |what: &str, r: &Resp, code: &str| {
            let want = format!("/login?sso_error={code}&sso_provider=corp{kept}");
            if location(r) != want {
                wrong.push(format!("{what}, {next:?}: {}, not {want}", location(r)));
            }
        };
        for (what, answer, same_browser, code) in [
            ("cancelled there", "error=access_denied", true, "sso_denied"),
            ("an error there", "error=server_error", true, "sso_provider_error"),
            ("no account for them", "", true, "sso_not_linked"),
            ("another browser", "code=x", false, "sso_browser"),
        ] {
            app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"create_users": false})).await;
            let r = get_with(&app, &start(next), &[], None).await;
            let (granted, state) = approve(&idp, &location(&r), json!({"sub": "kc-nobody"}));
            let jar = if same_browser { set_cookies(&r) } else { vec![] };
            let answer = if answer.is_empty() { format!("code={granted}") } else { answer.to_string() };
            check(what, &get_with(&app, &format!("/api/auth/oidc/corp/callback?{answer}&state={state}"), &jar, None).await, code);
        }
        app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"enabled": false})).await;
        check("switched off", &get_with(&app, &start(next), &[], None).await, "sso_unknown");
        app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"enabled": true})).await;
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// 允許網域看的是 email，而 email 只有身分提供者說「驗證過」才算數：否則能在那邊自己改 email 的人，填一個允許網域的
/// 地址就進得來。/ The domain list reads the email, and an email counts only when the provider says it is verified;
/// otherwise anyone who can edit their own email there gets in by typing an address in an allowed domain.
#[tokio::test]
async fn the_domain_list_counts_only_a_verified_email() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp IdP", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "allowed_domains": ["corp.example"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "x-1", "email": "mallory@corp.example"})).await.unwrap_err(), "sso_email_unverified", "no email_verified claim");
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "x-1", "email": "mallory@corp.example", "email_verified": false})).await.unwrap_err(), "sso_email_unverified");
    assert!(telepy_server::db::users::by_username(&app.state.db, "mallory").await.unwrap().is_none(), "no account was created");
    // 驗證過的照常；之後每次登入也一樣要驗證過。/ A verified one signs in; later sign-ins need it just the same.
    let t = sign_in(&app, &idp, "corp-idp", json!({"sub": "x-2", "email": "nina@corp.example", "email_verified": true})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "nina");
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "x-2", "email": "nina@corp.example"})).await.unwrap_err(), "sso_email_unverified");
    // 網域不對的訊息不變。/ A wrong domain is still reported as such.
    assert_eq!(sign_in(&app, &idp, "corp-idp", json!({"sub": "x-3", "email": "o@other.example", "email_verified": true})).await.unwrap_err(), "sso_domain_not_allowed");
}

#[tokio::test]
async fn linking_unlinking_and_test_sign_ins() {
    let app = common::spawn().await;
    // public client：沒有 secret，client_id 在表單裡。/ A public client: no secret.
    let idp = start_idp(None).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let (admin, erin) = app.admin_and_user("admin", "erin").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Keycloak", "issuer": issuer, "client_id": "telepy-web", "username_from": "preferred_username"})).await;
    assert_eq!((r.status, r.json["providers"][0]["has_secret"].as_bool()), (StatusCode::OK, Some(false)), "{}", r.text);
    let id = r.json["created_id"].as_i64().unwrap();
    assert_eq!(app.get("/api/site/oidc", Some(&erin)).await.json["code"], "admin_only");

    // erin 連結自己的身分：意圖綁這個瀏覽器。/ erin links her identity; the intent is bound to this browser.
    let r = app.get("/api/auth/oidc/links", Some(&erin)).await;
    assert_eq!((r.json["providers"][0]["linked"].as_bool(), r.json["has_password"].as_bool()), (Some(false), Some(true)), "{}", r.text);
    let r = app.post(&format!("/api/auth/oidc/links/{id}"), Some(&erin), json!({"password": "pw"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let url = r.json["url"].as_str().unwrap().to_string();
    // 別的瀏覽器打開同一個網址：什麼都不連。/ The same URL in another browser links nothing.
    assert_eq!(location(&get_with(&app, &url, &[], None).await), "/tunnels/sso?error=sso_expired&provider=keycloak");
    let r = app.post(&format!("/api/auth/oidc/links/{id}"), Some(&erin), json!({"password": "pw"})).await;
    let (url, intent_jar) = (r.json["url"].as_str().unwrap().to_string(), set_cookies(&r));
    let told = async || sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event = 'sso_link' ORDER BY id").fetch_all(&app.state.db.read).await.unwrap();
    let (r, _) = through(&app, &idp, &url, &intent_jar, json!({"sub": "kc-erin", "preferred_username": "erin.w@corp.example"})).await;
    assert_eq!(location(&r), "/tunnels/sso?linked=keycloak");
    assert_eq!(told().await, ["erin linked their \"Keycloak\" sign-in"]);
    assert_eq!(app.get("/api/auth/oidc/links", Some(&erin)).await.json["providers"][0]["linked"], true);
    let r = app.post(&format!("/api/auth/oidc/links/{id}"), Some(&erin), json!({})).await;
    assert_eq!(r.json["code"], "already_linked");
    let t = sign_in(&app, &idp, "keycloak", json!({"sub": "kc-erin"})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "erin");

    // 第一次登入建的帳號（preferred_username 的 @ 前面）；它不能連到 erin 已經連的身分。
    // An account from a first sign-in (preferred_username's local part); it can't take erin's identity.
    let t = sign_in(&app, &idp, "keycloak", json!({"sub": "kc-frank", "preferred_username": "frank@corp.example", "email": "f@corp.example"})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "frank");
    let frank = t["access_token"].as_str().unwrap().to_string();
    let admin_link = app.post(&format!("/api/auth/oidc/links/{id}"), Some(&admin), json!({"password": "pw"})).await;
    let (r, _) = through(&app, &idp, admin_link.json["url"].as_str().unwrap(), &set_cookies(&admin_link), json!({"sub": "kc-frank"})).await;
    assert_eq!(location(&r), "/tunnels/sso?error=sso_linked_elsewhere&provider=keycloak");

    // 解除：erin 有密碼可以；frank 只有這個登入方式不行。/ Unlink: erin has a password; frank has no other way in.
    let r = post_with(&app, Method::DELETE, &format!("/api/auth/oidc/links/{id}"), &[], Some(&frank), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::BAD_REQUEST, Some("last_sign_in_method")), "{}", r.text);
    let lines = told().await.len();
    let r = post_with(&app, Method::DELETE, &format!("/api/auth/oidc/links/{id}"), &[], Some(&erin), json!({})).await;
    assert_eq!((r.status, r.json["providers"][0]["linked"].as_bool()), (StatusCode::OK, Some(false)), "{}", r.text);
    assert_eq!(told().await[lines..], ["erin unlinked their \"Keycloak\" sign-in"]);

    // 管理員試登入（提供者還沒啟用也可以）：看 claim 與 Telepy 會怎麼做，誰都沒登入、沒建帳號。
    // An admin's test (works before enabling): the claims and what Telepy would do; nobody signed in or created.
    let r = app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"enabled": false, "confirm_lock_out": true})).await;
    assert_eq!((r.status, r.json["providers"][0]["enabled"].as_bool()), (StatusCode::OK, Some(false)), "{}", r.text);
    let r = app.post(&format!("/api/site/oidc/{id}/test"), Some(&admin), json!({})).await;
    let (r, _) = through(&app, &idp, r.json["url"].as_str().unwrap(), &set_cookies(&r), json!({"sub": "kc-new", "preferred_username": "grace", "groups": ["ops"]})).await;
    let to = location(&r);
    assert!(to.starts_with("/tunnels/sso?test="), "{to}");
    let ticket = to.trim_start_matches("/tunnels/sso?test=").split('&').next().unwrap().to_string();
    let jar = set_cookies(&r);
    let r = post_with(&app, Method::POST, "/api/auth/oidc/test-result", &jar, Some(&erin), json!({"ticket": ticket})).await;
    assert_eq!(r.json["code"], "admin_only");
    let r = post_with(&app, Method::POST, "/api/auth/oidc/test-result", &jar, Some(&admin), json!({"ticket": ticket})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["claims"]["groups"].clone(), r.json["would"].clone()), (json!(["ops"]), json!({"action": "create", "username": "grace"})));
    assert!(telepy_server::db::users::by_username(&app.state.db, "grace").await.unwrap().is_none(), "a test creates nobody");
    let r = post_with(&app, Method::POST, "/api/auth/oidc/redeem", &jar, None, json!({"ticket": ticket})).await;
    assert_eq!(r.json["code"], "sso_expired", "a test ticket never signs in");

    // 刪掉提供者：連結一起走。只靠它登入、還在用的帳號（frank）先擋下來；停用 frank 之後才可以。
    // Deleting a provider removes its links. An active account that signs in only through it (frank) stops it
    // first; once frank is disabled it goes through.
    let r = app.delete(&format!("/api/site/oidc/{id}"), Some(&admin)).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["users"].clone()), (StatusCode::CONFLICT, Some("would_lock_out"), json!(["frank"])), "{}", r.text);
    let frank = telepy_server::db::users::by_username(&app.state.db, "frank").await.unwrap().unwrap().id;
    let r = app.post(&format!("/api/user/users/{frank}"), Some(&admin), json!({"is_active": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app.delete(&format!("/api/site/oidc/{id}"), Some(&admin)).await;
    assert_eq!((r.status, r.json["providers"].as_array().map(Vec::len)), (StatusCode::OK, Some(0)), "{}", r.text);
    assert_eq!(telepy_server::db::oidc::user_for(&app.state.db, id, "kc-frank").await.unwrap(), None);
}

/// 不能經由它登入的人，也不能把它連到自己的帳號：不然偏好設定說「已連結」，用的時候卻進不來。每一種都跟登入的回答比對。
/// Whoever may not sign in through it can't link it either: Preferences would say "Linked", and it would let them in
/// nowhere. Every case is compared with what a sign-in answers.
#[tokio::test]
async fn linking_takes_who_a_sign_in_takes() {
    let app = common::spawn().await;
    let idp = start_idp(None).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let (admin, erin) = app.admin_and_user("admin", "erin").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "required_groups": ["staff"], "allowed_domains": ["corp.example"]})).await;
    let id = r.json["created_id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let link = |claims: Value| {
        let (app, idp, erin) = (&app, &idp, &erin);
        async move {
            let r = app.post(&format!("/api/auth/oidc/links/{id}"), Some(erin), json!({"password": "pw"})).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.text);
            location(&through(app, idp, r.json["url"].as_str().unwrap(), &set_cookies(&r), claims).await.0)
        }
    };
    let mut wrong = Vec::new();
    for (claims, code) in [
        (json!({"sub": "e", "email": "erin@corp.example", "email_verified": true}), "sso_no_groups"),
        (json!({"sub": "e", "email": "erin@corp.example", "email_verified": true, "groups": ["guests"]}), "sso_group_not_allowed"),
        (json!({"sub": "e", "email": "erin@other.example", "email_verified": true, "groups": ["staff"]}), "sso_domain_not_allowed"),
        (json!({"sub": "e", "email": "erin@corp.example", "groups": ["staff"]}), "sso_email_unverified"),
        (json!({"sub": "e", "groups": ["staff"]}), "sso_no_email"),
    ] {
        let signing_in = sign_in(&app, &idp, "corp", claims.clone()).await.unwrap_err();
        let linking = link(claims).await;
        if (signing_in.as_str(), linking.as_str()) != (code, format!("/tunnels/sso?error={code}&provider=corp").as_str()) {
            wrong.push(format!("{code}: a sign-in {signing_in}, linking {linking}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(app.get("/api/auth/oidc/links", Some(&erin)).await.json["providers"][0]["linked"], false);
    let in_the_group = json!({"sub": "e", "email": "erin@corp.example", "email_verified": true, "groups": ["guests", "staff"]});
    assert_eq!(link(in_the_group.clone()).await, "/tunnels/sso?linked=corp");
    assert_eq!(whoami(&app, &sign_in(&app, &idp, "corp", in_the_group).await.unwrap()).await, "erin");
}

/// 人在提供者那邊的時候，管理員把它關掉了：回來也進不來、連不上，跟再按一次按鈕一樣。
/// Switched off by an administrator while somebody was there: coming back signs nobody in and links nothing, the same as
/// pressing the button again would.
#[tokio::test]
async fn a_provider_switched_off_on_the_way_lets_nobody_in() {
    let app = common::spawn().await;
    let idp = start_idp(None).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let (admin, erin) = app.admin_and_user("admin", "erin").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy"})).await;
    let id = r.json["created_id"].as_i64().unwrap_or_else(|| panic!("{}", r.text));
    let linking = app.post(&format!("/api/auth/oidc/links/{id}"), Some(&erin), json!({"password": "pw"})).await;
    let mut wrong = Vec::new();
    for (what, path, jar, want) in [
        ("a sign-in", "/api/auth/oidc/corp/start", vec![], "/login?sso_error=sso_unknown&sso_provider=corp"),
        ("linking", linking.json["url"].as_str().unwrap(), set_cookies(&linking), "/tunnels/sso?error=sso_unknown&provider=corp"),
    ] {
        let there = get_with(&app, path, &jar, None).await;
        // 兩種各是一個沒見過的身分，前一個的結果不會變成後一個的。/ Somebody unknown each time, so one's outcome isn't the other's.
        let (code, state) = approve(&idp, &location(&there), json!({"sub": what, "email": "new@corp.example"}));
        app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"enabled": false})).await;
        let back = get_with(&app, &format!("/api/auth/oidc/corp/callback?code={code}&state={state}"), &set_cookies(&there), None).await;
        app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"enabled": true})).await;
        if location(&back) != want {
            wrong.push(format!("{what}: {}, not {want}", location(&back)));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert!(telepy_server::db::users::by_username(&app.state.db, "new").await.unwrap().is_none(), "no account was made");
    assert_eq!(app.get("/api/auth/oidc/links", Some(&erin)).await.json["providers"][0]["linked"], false);
}

/// 提供者在原地確認是本人用的一套：一個提供者、一個經由它進來的人（沒有密碼），登入是一小時前。
/// What confirming on the spot is tested with: a provider and somebody who came in through it (no password), an hour ago.
struct Confirming {
    app: TestApp,
    idp: Shared,
    provider: i64,
    kim: i64,
    token: String,
}

const KIM: &str = "kc-kim";

impl Confirming {
    async fn start() -> Self {
        let app = common::spawn().await;
        let idp = start_idp(Some("s3cret")).await;
        let issuer = idp.lock().unwrap().issuer.clone();
        let admin = app.login("admin", "pw").await;
        let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret"})).await;
        let provider = r.json["created_id"].as_i64().unwrap();
        let t = sign_in(&app, &idp, "corp", json!({"sub": KIM, "email": "kim@corp.example", "email_verified": true})).await.unwrap();
        let kim = telepy_server::db::users::by_username(&app.state.db, "kim").await.unwrap().unwrap().id;
        app.sign_in_aged(kim, 60).await;
        Self { app, idp, provider, kim, token: t["access_token"].as_str().unwrap().to_string() }
    }

    fn route(&self) -> String {
        format!("/api/auth/oidc/links/{}/confirm", self.provider)
    }

    /// 出發：回要打開的網址與這個瀏覽器的 cookie。/ Sets off: the address to open and this browser's cookies.
    async fn set_off(&self, next: &str) -> (String, Vec<String>) {
        let r = self.app.post(&self.route(), Some(&self.token), json!({ "next": next })).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        (r.json["url"].as_str().unwrap().to_string(), set_cookies(&r))
    }

    /// 走完一趟，回最後被送到哪裡。/ The whole way; where it ends up.
    async fn round(&self, next: &str, claims: Value) -> String {
        let (url, jar) = self.set_off(next).await;
        location(&through(&self.app, &self.idp, &url, &jar, claims).await.0)
    }

    /// 現在加第一個第二因素，伺服器怎麼說。/ What the server says to adding a first second factor now.
    async fn setup(&self) -> (u16, Option<String>) {
        let r = self.app.post("/api/auth/mfa/totp/setup", Some(&self.token), json!({})).await;
        (r.status.as_u16(), r.json["code"].as_str().map(str::to_string))
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sql).execute(&self.app.state.db.write).await.unwrap();
    }
}

const PREFS: &str = "/tunnels?prefs=security";

fn still_asked() -> (u16, Option<String>) {
    (403, Some("recent_sign_in_required".to_string()))
}

/// 提供者在原地確認是本人：同一個登入繼續用，沒有第二個登入，也不經過登入頁；之後加第二因素就不再問。
/// A provider confirms it on the spot: the same sign-in goes on, no second one is made and the sign-in page isn't
/// involved; adding a second factor is no longer asked about after that.
#[tokio::test]
async fn a_provider_confirms_it_is_them_without_a_new_sign_in() {
    let t = Confirming::start().await;
    let r = t.app.post("/api/auth/mfa/totp/setup", Some(&t.token), json!({})).await;
    assert_eq!(r.json["providers"], json!([{"kind": "sso", "id": t.provider, "name": "Corp"}]), "{}", r.text);

    let sign_ins = "SELECT COUNT(*) FROM telepy_web_session";
    let before: i64 = sqlx::query_scalar(sign_ins).fetch_one(&t.app.state.db.read).await.unwrap();
    let (url, jar) = t.set_off(PREFS).await;
    let (r, _) = through(&t.app, &t.idp, &url, &jar, json!({"sub": KIM})).await;
    assert_eq!(location(&r), "/tunnels?prefs=security&confirmed=corp");
    assert_eq!(set_cookies(&r), Vec::<String>::new(), "no ticket: nobody is signed in");
    let after: i64 = sqlx::query_scalar(sign_ins).fetch_one(&t.app.state.db.read).await.unwrap();
    assert_eq!(after, before, "no second sign-in");
    assert_eq!(t.setup().await, (200, None));

    // 回去的地方：保留原本的參數與 # 後面，只收站內路徑。/ Where it goes back to: keeps the page's own parameters and its fragment; same-site paths only.
    for (next, back) in [
        ("/oauth/authorize?client_id=a&scope=x%20y#top", "/oauth/authorize?client_id=a&scope=x%20y&confirmed=corp#top"),
        ("/tunnels/keys", "/tunnels/keys?confirmed=corp"),
        ("//evil.example/x", "/tunnels?prefs=security&confirmed=corp"),
        ("https://evil.example/", "/tunnels?prefs=security&confirmed=corp"),
        ("", "/tunnels?prefs=security&confirmed=corp"),
    ] {
        assert_eq!(t.round(next, json!({"sub": KIM})).await, back, "{next:?}");
    }
}

/// 沒確認成的每一種：回到出發的地方、說是哪一種，登入照舊有效，還是要證明。
/// Every way it can come to nothing: back where it set off, with which one it was; the sign-in still works, and proof is still asked for.
#[tokio::test]
async fn a_confirmation_that_fails_changes_nothing() {
    let t = Confirming::start().await;
    let failed = |code: &str| format!("/tunnels?prefs=security&confirm_error={code}&confirm_by=corp");
    let mut wrong = Vec::new();
    let mut check = |what: &str, got: String, want: String, setup: (u16, Option<String>)| {
        if (&got, &setup) != (&want, &still_asked()) {
            wrong.push(format!("{what}: {got}, not {want}; then {setup:?}"));
        }
    };

    // 在那邊登入的是別人：沒連過的，或連到別的帳號的。/ Somebody else signed in there: one nobody linked, or one linked to another account.
    check("an identity nobody linked", t.round(PREFS, json!({"sub": "kc-else"})).await, failed("sso_other_account"), t.setup().await);
    sign_in(&t.app, &t.idp, "corp", json!({"sub": "kc-lee", "email": "lee@corp.example", "email_verified": true})).await.unwrap();
    check("another account's identity", t.round(PREFS, json!({"sub": "kc-lee"})).await, failed("sso_other_account"), t.setup().await);

    // 那邊按了取消、出了錯、簽錯。/ Cancelled there, an error there, a token that isn't ours.
    for (answer, code) in [("access_denied", "sso_denied"), ("server_error", "sso_provider_error")] {
        let (url, jar) = t.set_off(PREFS).await;
        let r = get_with(&t.app, &url, &jar, None).await;
        let state = url::Url::parse(&location(&r)).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.to_string();
        let r = get_with(&t.app, &format!("/api/auth/oidc/corp/callback?error={answer}&state={state}"), &set_cookies(&r), None).await;
        check(answer, location(&r), failed(code), t.setup().await);
    }
    t.idp.lock().unwrap().wrong_nonce = true;
    check("a wrong nonce", t.round(PREFS, json!({"sub": KIM})).await, failed("sso_failed"), t.setup().await);

    // 別的瀏覽器拿著網址回來。/ Another browser comes back with the address.
    let (url, jar) = t.set_off(PREFS).await;
    let (code, state) = approve(&t.idp, &location(&get_with(&t.app, &url, &jar, None).await), json!({"sub": KIM}));
    let r = get_with(&t.app, &format!("/api/auth/oidc/corp/callback?code={code}&state={state}"), &[], None).await;
    check("another browser", location(&r), failed("sso_browser"), t.setup().await);

    // 在那邊的時候：提供者被關掉、連結被解除、這個人不再能經由它登入。
    // While they were there: the provider was switched off, the link removed, or they may no longer sign in through it.
    for (what, sql, undo, code) in [
        ("switched off", "UPDATE telepy_oidc_provider SET enabled = 0", "UPDATE telepy_oidc_provider SET enabled = 1", "sso_unknown"),
        ("groups", "UPDATE telepy_oidc_provider SET required_groups = '[\"staff\"]'", "UPDATE telepy_oidc_provider SET required_groups = '[]'", "sso_no_groups"),
        ("domains", "UPDATE telepy_oidc_provider SET allowed_domains = 'corp.example'", "UPDATE telepy_oidc_provider SET allowed_domains = ''", "sso_no_email"),
        ("unlinked", "UPDATE social_account SET unique_id = 'gone' WHERE unique_id = 'kc-kim'", "UPDATE social_account SET unique_id = 'kc-kim' WHERE unique_id = 'gone'", "sso_other_account"),
    ] {
        let (url, jar) = t.set_off(PREFS).await;
        let started = get_with(&t.app, &url, &jar, None).await;
        let (code_there, state) = approve(&t.idp, &location(&started), json!({"sub": KIM}));
        t.sql(sql).await;
        let r = get_with(&t.app, &format!("/api/auth/oidc/corp/callback?code={code_there}&state={state}"), &set_cookies(&started), None).await;
        t.sql(undo).await;
        check(what, location(&r), failed(code), t.setup().await);
    }
    assert_eq!(wrong, Vec::<String>::new());

    // 這個登入在途中結束了：不會確認到別的登入上。/ This sign-in ended on the way: no other one is confirmed instead.
    let other = t.app.signed_in(t.kim, "password").await;
    let (url, jar) = t.set_off(PREFS).await;
    t.sql(&format!("UPDATE telepy_web_session SET revoked_at = created_at, revoked_reason = 'user' WHERE id = (SELECT MIN(id) FROM telepy_web_session WHERE user_id = {})", t.kim)).await;
    let (r, _) = through(&t.app, &t.idp, &url, &jar, json!({"sub": KIM})).await;
    assert_eq!(location(&r), failed("sso_expired"));
    let r = t.app.post("/api/auth/mfa/totp/setup", other["access_token"].as_str(), json!({})).await;
    assert_eq!(r.json["code"], "recent_sign_in_required", "{}", r.text);
}

/// 在提供者那邊待太久（十分鐘）：一樣回到出發的地方說清楚，不是丟到登入頁——人還登入著。連結帳號的也一樣。
/// Too long at the provider (ten minutes): it goes back where it set off all the same and says so, not to the sign-in page
/// of somebody who is signed in. The same for linking an account.
#[tokio::test]
async fn coming_back_too_late_goes_back_where_it_set_off() {
    use telepy_server::oidc::flow::{Pending, Purpose, PENDING_TTL};
    let t = Confirming::start().await;
    for (state, purpose, back) in [
        ("late-confirm", Purpose::Confirm { user_id: t.kim, sid: 1, next: "/oauth/device".into() }, "/oauth/device?confirm_error=sso_expired&confirm_by=corp"),
        ("late-link", Purpose::Link { user_id: t.kim }, "/tunnels/sso?error=sso_expired&provider=corp"),
        ("late-login", Purpose::Login { next: Some("/oauth/device".into()) }, "/login?sso_error=sso_expired&sso_provider=corp&next=%2Foauth%2Fdevice"),
    ] {
        let created = std::time::Instant::now() - PENDING_TTL - std::time::Duration::from_secs(1);
        let pending = Pending { provider_id: t.provider, slug: "corp".into(), nonce: "n".into(), verifier: "v".into(), purpose, redirect_uri: String::new(), binding: String::new(), created };
        t.app.state.oidc_flows.put_pending(state.into(), pending);
        let r = get_with(&t.app, &format!("/api/auth/oidc/corp/callback?code=c&state={state}"), &[], None).await;
        assert_eq!(location(&r), back, "{state}");
    }
}

/// 誰能請它確認：網頁登入、連著的、開著的。被要求先設第二因素的帳號也要走得到（它可能沒有別的路），但不能順便連結別家。
/// Who may ask for it: a web sign-in, for a provider that is linked and on. An account that has to set up a second factor
/// first gets there too (it may have no other way), but that doesn't open linking another one.
#[tokio::test]
async fn who_may_ask_a_provider_to_confirm() {
    let t = Confirming::start().await;
    let app = &t.app;
    let post = |token: String, path: String| async move { app.post(&path, Some(&token), json!({"next": PREFS})).await };
    let admin = t.app.login("admin", "pw").await;
    let gone = (StatusCode::NOT_FOUND, Some("sso_unknown"));
    let r = post(admin, t.route()).await;
    assert_eq!((r.status, r.json["code"].as_str()), gone, "not linked: {}", r.text);
    let legacy = t.app.state.jwt.access(t.kim, std::time::Duration::from_secs(600));
    let r = post(legacy, t.route()).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("sign_in_again")), "{}", r.text);

    t.sql("UPDATE site_settings_sitesettings SET mfa_require_totp = 1").await;
    app.state.mfa.requirement.invalidate_all();
    let link = format!("/api/auth/oidc/links/{}", t.provider);
    assert_eq!(post(t.token.clone(), link).await.json["code"], "mfa_enrollment_required");
    assert_eq!(t.round("/tunnels", json!({"sub": KIM})).await, "/tunnels?confirmed=corp");
    assert_eq!(t.setup().await, (200, None));
    t.sql("UPDATE telepy_oidc_provider SET enabled = 0").await;
    let r = post(t.token.clone(), t.route()).await;
    assert_eq!((r.status, r.json["code"].as_str()), gone, "switched off: {}", r.text);
}

/// 確認時請提供者只認 15 分鐘內在它那邊登入過的人，太久了就由它再問一次；平常登入不這樣要求。
/// A confirmation asks the provider for somebody who signed in there at most 15 minutes ago, so that it asks again when it
/// has been longer; an ordinary sign-in doesn't.
#[tokio::test]
async fn the_provider_is_asked_to_check_them_again() {
    let t = Confirming::start().await;
    let max_age = |to: String| url::Url::parse(&to).unwrap().query_pairs().find(|(k, _)| k == "max_age").map(|(_, v)| v.to_string());
    let (url, jar) = t.set_off(PREFS).await;
    assert_eq!(max_age(location(&get_with(&t.app, &url, &jar, None).await)).as_deref(), Some("900"));
    assert_eq!(max_age(location(&get_with(&t.app, "/api/auth/oidc/corp/start", &[], None).await)), None);
}

#[tokio::test]
async fn provider_groups_become_admin_rights_and_user_groups() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let group = |name: &'static str| {
        let (app, admin) = (&app, admin.clone());
        async move {
            let r = app.post("/api/access/groups", Some(&admin), json!({"name": name})).await;
            assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
            r.json["created_id"].as_i64().unwrap()
        }
    };
    let (ops, dev) = (group("Ops").await, group("Dev").await);

    // 規則要指向存在的群組；claim 路徑要合規。/ Rules must point at existing groups; the claim path must be valid.
    let base = json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret"});
    let with = |extra: Value| {
        let mut b = base.clone();
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b
    };
    let r = app.post("/api/site/oidc", Some(&admin), with(json!({"group_rules": [{"idp_group": "x", "target": "group", "group_id": 9999}]}))).await;
    assert!(r.json["group_rules"].is_array(), "{}", r.text);
    let r = app.post("/api/site/oidc", Some(&admin), with(json!({"groups_claim": "a..b"}))).await;
    assert!(r.json["groups_claim"].is_array(), "{}", r.text);
    let r = app
        .post(
            "/api/site/oidc",
            Some(&admin),
            with(json!({"required_groups": ["staff", " staff "], "group_rules": [{"idp_group": "ops", "target": "group", "group_id": ops}, {"idp_group": "telepy-admins", "target": "admin"}]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let p = &r.json["providers"][0];
    assert_eq!(p["required_groups"], json!(["staff"]));
    assert_eq!(p["group_rules"][0], json!({"idp_group": "ops", "target": "group", "group_id": ops, "group_name": "Ops"}));
    assert_eq!(p["groups_claim"], "groups");
    assert_eq!(r.json["user_groups"].as_array().map(Vec::len), Some(2));
    let id = r.json["created_id"].as_i64().unwrap();

    // 只有 staff 能登入；沒有群組 claim 也不行。/ Only staff may sign in; no groups claim = no.
    assert_eq!(sign_in(&app, &idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "groups": ["contractors"]})).await.unwrap_err(), "sso_group_not_allowed");
    assert_eq!(sign_in(&app, &idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example"})).await.unwrap_err(), "sso_no_groups");

    let db = &app.state.db;
    let grace = || async { telepy_server::db::users::by_username(db, "grace").await.unwrap().unwrap() };
    let groups_of = |uid: i64| async move { telepy_server::db::features::groups_of(db, uid).await.unwrap() };

    // 第一次登入：建帳號，進 Ops。/ First sign-in: the account is created and joins Ops.
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "groups": ["staff", "ops"]})).await.unwrap();
    let g = grace().await;
    assert_eq!((groups_of(g.id).await, g.is_superuser), (std::collections::BTreeSet::from([ops]), false));

    // 管理員手動把她加進 Dev；下次登入 ops → telepy-admins：離開 Ops、成為管理員、Dev 不動。
    // An admin adds her to Dev by hand; the next sign-in moves her from ops to telepy-admins.
    let r = app.patch(&format!("/api/access/groups/{dev}"), Some(&admin), json!({"members": [g.id]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["staff", "telepy-admins"]})).await.unwrap();
    let g = grace().await;
    assert_eq!((groups_of(g.id).await, g.is_superuser), (std::collections::BTreeSet::from([dev]), true));
    let policy = app.get("/api/access", Some(&admin)).await;
    let me = policy.json["users"].as_array().unwrap().iter().find(|u| u["id"] == g.id).unwrap().clone();
    assert_eq!(me["sso_admin"], "Corp", "the access page knows where the admin right came from");

    // 不在 telepy-admins 了：管理員拿掉（還有別的管理員），手動給的 Dev 留著。
    // Out of telepy-admins: the admin right goes (another admin remains), the hand-given Dev stays.
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["staff"]})).await.unwrap();
    let g = grace().await;
    assert_eq!((groups_of(g.id).await, g.is_superuser), (std::collections::BTreeSet::from([dev]), false));

    // 手動加進 Ops：提供者沒給的，它就不拿走。/ Ops added by hand: the provider never takes away what it didn't give.
    app.patch(&format!("/api/access/groups/{ops}"), Some(&admin), json!({"members": [g.id]})).await;
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["staff"]})).await.unwrap();
    assert!(groups_of(g.id).await.contains(&ops));
    let policy = app.get("/api/access", Some(&admin)).await;
    let ops_json = policy.json["groups"].as_array().unwrap().iter().find(|x| x["id"] == ops).unwrap().clone();
    assert_eq!(ops_json["sso_members"], json!([]), "a hand-given membership is not marked as the provider's");

    // 沒有群組 claim（不再限定群組時）：這家給過她東西，表示 claim 有設好——沒送就是她一個群組都沒有（Keycloak、
    // Entra ID 這時整個省略 claim），給過的收回。/ No groups claim after the provider gave her something: the claim is
    // set up, so she is in no groups now (Keycloak and Entra ID leave it out then); what it gave goes.
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"required_groups": []})).await;
    app.patch(&format!("/api/access/groups/{ops}"), Some(&admin), json!({"members": []})).await;
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["ops"]})).await.unwrap();
    assert!(groups_of(g.id).await.contains(&ops));
    sign_in(&app, &idp, "corp", json!({"sub": "g-1"})).await.unwrap();
    assert!(!groups_of(g.id).await.contains(&ops), "no claim after a grant = no groups");
    // 從沒給過東西的人：沒有 claim = 角色不動。/ Someone the provider never gave anything: no claim = roles untouched.
    sign_in(&app, &idp, "corp", json!({"sub": "h-1", "email": "henry@corp.example"})).await.unwrap();
    let henry = telepy_server::db::users::by_username(db, "henry").await.unwrap().unwrap();
    app.patch(&format!("/api/access/groups/{dev}"), Some(&admin), json!({"members": [g.id, henry.id]})).await;
    sign_in(&app, &idp, "corp", json!({"sub": "h-1"})).await.unwrap();
    assert!(groups_of(henry.id).await.contains(&dev));
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["ops"]})).await.unwrap();
    let policy = app.get("/api/access", Some(&admin)).await;
    let ops_json = policy.json["groups"].as_array().unwrap().iter().find(|x| x["id"] == ops).unwrap().clone();
    assert_eq!(ops_json["sso_members"], json!([{"user_id": g.id, "provider": "Corp"}]));

    // 試登入：列出讀到的群組與會怎麼改。/ A test sign-in lists the groups and what would change.
    let r = app.post(&format!("/api/site/oidc/{id}/test"), Some(&admin), json!({})).await;
    let (r, _) = through(&app, &idp, r.json["url"].as_str().unwrap(), &set_cookies(&r), json!({"sub": "g-1", "groups": ["telepy-admins"]})).await;
    let to = location(&r);
    let ticket = to.trim_start_matches("/tunnels/sso?test=").split('&').next().unwrap().to_string();
    let r = post_with(&app, Method::POST, "/api/auth/oidc/test-result", &set_cookies(&r), Some(&admin), json!({"ticket": ticket})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["groups"].clone(), r.json["groups_claim"].clone()), (json!(["telepy-admins"]), json!("groups")));
    assert_eq!(r.json["would"]["roles"], json!({"join": [], "leave": ["Ops"], "admin": "grant"}));
    assert!(!grace().await.is_superuser, "a test changes nothing");

    // 刪掉 Ops：指向它的規則一起走。/ Deleting Ops removes the rules pointing at it.
    app.delete(&format!("/api/access/groups/{ops}"), Some(&admin)).await;
    let r = app.get("/api/site/oidc", Some(&admin)).await;
    assert_eq!(r.json["providers"][0]["group_rules"], json!([{"idp_group": "telepy-admins", "target": "admin", "group_id": null, "group_name": null}]));
    let r = app.get("/api/log/ssh/events?scope=all&limit=100", Some(&admin)).await;
    assert!(r.json.as_array().unwrap().iter().any(|e| e["event"] == "sso_role" && e["message"].as_str().unwrap_or("").contains("became an administrator")), "{}", r.text);
}

/// 一次登入帶來的群組改了什麼，稽核日誌就有一行：進了、離開了哪些角色，是不是管理員。分享用的群組是它自己的那一行。同樣的登入
/// 再來一次沒有改變什麼，就沒有。
/// What the groups of a sign-in change leaves a line in the audit log: which roles they joined and left, and whether they are an
/// administrator. The groups tunnels are shared with have their own line. The same sign-in again changes nothing, and leaves none.
#[tokio::test]
async fn what_the_groups_of_a_sign_in_change_is_told() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let made = async |path: &str, name: &str| app.post(path, Some(&admin), json!({"name": name})).await.json["created_id"].as_i64().unwrap();
    let (ops, dev, crew) = (made("/api/access/groups", "Ops").await, made("/api/access/groups", "Dev").await, made("/api/access/share-groups", "Crew").await);
    let to = |from: &str, id: i64| json!({"idp_group": from, "target": "group", "group_id": id});
    let rules = json!([to("ops", ops), to("dev", dev), to("crew", crew), {"idp_group": "admins", "target": "admin"}]);
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "group_rules": rules})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let come = async |groups: &[&str]| sign_in(&app, &idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "groups": groups})).await.unwrap();
    let role = |what: &str| ("sso_role", format!("grace {what} (groups from \"Corp\")"));
    let stays = || ("sso_role", "grace stays an administrator although the groups from \"Corp\" no longer say so: they are the last one".to_string());
    let steps = async |steps: Vec<(&[&str], Vec<(&str, String)>)>| {
        for (n, (groups, want)) in steps.into_iter().enumerate() {
            let want: Vec<(String, String)> = want.into_iter().map(|(kind, text)| (kind.to_string(), text)).collect();
            assert_eq!(lines_of(&app, come(groups)).await.1, want, "step {}: {groups:?}", n + 1);
        }
    };
    let others = async |on: bool| sqlx::query("UPDATE auth_user SET is_superuser = ? WHERE username = 'admin'").bind(on).execute(&app.state.db.write).await.unwrap();
    let crew_line = |what: &str| ("share_group", format!("company directory sync (\"Corp\") changed the group \"Crew\": {what} grace"));
    steps(vec![
        (&[], vec![("user_created", "grace signed up with \"Corp\"".to_string())]),
        (&["ops", "dev", "crew"], vec![crew_line("added"), role("joined the roles \"Ops\", \"Dev\"")]),
        (&["ops", "dev", "crew"], vec![]),
        (&["dev", "crew"], vec![role("left the role \"Ops\"")]),
        (&["admins", "crew"], vec![role("left the role \"Dev\", became an administrator")]),
        (&["admins"], vec![crew_line("removed")]),
    ])
    .await;
    // 最後一位管理員拿不掉：每次登入都會再問一次，所以只說第一次；有過別的結果，下一次又是第一次。
    // The last administrator keeps it. Every sign-in asks again, so only the first time is told; once it went another way, the next time is a first one again.
    others(false).await;
    steps(vec![(&[], vec![stays()]), (&[], vec![]), (&["ops"], vec![role("joined the role \"Ops\"")]), (&["ops", "admins"], vec![]), (&["ops"], vec![stays()])]).await;
    others(true).await;
    steps(vec![(&["ops"], vec![role("is no longer an administrator")]), (&["ops"], vec![]), (&[], vec![role("left the role \"Ops\"")])]).await;
    // 同時登入兩次：進去了一次、離開了一次，也各只說一次。/ Signed in twice at once: joined once and left once, and told once each.
    for round in 1..=5 {
        for (groups, what) in [(&["ops", "admins"][..], "joined the role \"Ops\", became an administrator"), (&[], "left the role \"Ops\", is no longer an administrator")] {
            let (_, lines) = lines_of(&app, async { tokio::join!(come(groups), come(groups)) }).await;
            let told: Vec<String> = lines.iter().map(|(_, text)| text.trim_start_matches("grace ").trim_end_matches(" (groups from \"Corp\")").to_string()).collect();
            // 兩次各做了一半的話是兩行，合起來還是那些事，一件也沒有說兩次。/ Where each did a part there are two lines; together they tell those very things, none of them twice.
            let mut parts: Vec<&str> = told.iter().flat_map(|t| t.split(", ")).collect();
            parts.sort();
            let mut want: Vec<&str> = what.split(", ").collect();
            want.sort();
            assert_eq!(parts, want, "round {round}: {lines:?}");
        }
    }
}

/// 提供者「Corp」和它的規則：ops → 角色 Ops、crew → 群組 Crew、admins → 管理員；grace 登入過一次。
/// A provider, "Corp", with its rules: ops → the role Ops, crew → the group Crew, admins → administrator; grace has signed in once.
struct Rules {
    app: TestApp,
    idp: Shared,
    /// 管理員 admin 的登入。/ The sign-in of admin, the administrator.
    admin: String,
    ops: i64,
    crew: i64,
    grace: i64,
}

impl Rules {
    async fn start() -> Rules {
        let app = common::spawn().await;
        let idp = start_idp(None).await;
        let issuer = idp.lock().unwrap().issuer.clone();
        let admin = app.login("admin", "pw").await;
        let made = async |path: &str, name: &str| app.post(path, Some(&admin), json!({"name": name})).await.json["created_id"].as_i64().unwrap();
        let (ops, crew) = (made("/api/access/groups", "Ops").await, made("/api/access/share-groups", "Crew").await);
        let rules = json!([{"idp_group": "ops", "target": "group", "group_id": ops}, {"idp_group": "crew", "target": "group", "group_id": crew}, {"idp_group": "admins", "target": "admin"}]);
        let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "group_rules": rules})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let mut rules = Rules { app, idp, admin, ops, crew, grace: 0 };
        rules.come(&[]).await;
        rules.grace = db::users::by_username(&rules.app.state.db, "grace").await.unwrap().unwrap().id;
        rules
    }

    /// grace 帶著這些群組登入。/ grace signs in with these groups.
    async fn come(&self, groups: &[&str]) {
        sign_in(&self.app, &self.idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "groups": groups})).await.unwrap();
    }

    /// grace 現在在哪些角色和群組。/ The roles and groups grace is in now.
    async fn is_in(&self) -> Vec<i64> {
        sqlx::query_scalar("SELECT group_id FROM telepy_user_group_member WHERE user_id = ? ORDER BY group_id").bind(self.grace).fetch_all(&self.app.state.db.read).await.unwrap()
    }

    /// 記著是 Corp 給她的。/ What is on record as given to her by Corp.
    async fn given(&self) -> Vec<i64> {
        sqlx::query_scalar("SELECT group_id FROM telepy_oidc_grant WHERE user_id = ? AND target = 'group' ORDER BY group_id").bind(self.grace).fetch_all(&self.app.state.db.read).await.unwrap()
    }

    /// 給或拿掉 grace 的管理員身分，像管理員在網頁上親手做的。/ Gives or takes grace's administrator role, as an administrator does by hand on the web.
    async fn by_hand(&self, admin: bool) {
        let r = self.app.post(&format!("/api/user/users/{}", self.grace), Some(&self.admin), json!({"is_superuser": admin})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }

    async fn grace_is_admin(&self) -> bool {
        db::users::by_id(&self.app.state.db, self.grace).await.unwrap().unwrap().is_superuser
    }
}

/// 同一個人帶著不同的群組同時登入兩次：一次對完才輪到下一次，記著的「是它給的」跟她實際在哪裡永遠對得上，之後都收得回來。擠在一起的話，
/// 一次剛把她移出角色，另一次又把她加回去，前一次再把「是它給的」擦掉：那個角色從此沒有哪一次登入收得走。
/// The same person signs in twice at once, with different groups: one is carried out before the other is looked at, so what is on record as
/// given always is where she really is, and can be taken back later. Mixed up, one has just taken her out of a role when the other puts her
/// back in, and then the first wipes the record of it: no later sign-in would ever take that role away.
#[tokio::test]
async fn two_sign_ins_at_once_keep_track_of_what_they_gave() {
    let s = Rules::start().await;
    s.come(&["ops"]).await;
    assert_eq!((s.is_in().await, s.given().await), (vec![s.ops], vec![s.ops]));
    // 第一次離開了角色，要進群組，在那裡排隊。/ The first one has left the role and waits its turn to join the group.
    let turn = s.app.state.access.hold().await;
    let second = async {
        wait::until_async("the first sign-in to leave the role", wait::LIMIT, async || s.is_in().await.is_empty()).await;
        let once_it_waits = async {
            wait::until("the second sign-in to wait for its turn", wait::LIMIT, || s.app.state.directory.waiting() == 1).await;
            drop(turn);
        };
        tokio::join!(s.come(&["ops"]), once_it_waits);
    };
    tokio::join!(s.come(&["crew"]), second);
    assert_eq!((s.is_in().await, s.given().await), (vec![s.ops], vec![s.ops]), "the last sign-in is how it stays (Crew is {})", s.crew);
    s.come(&[]).await;
    assert_eq!((s.is_in().await, s.given().await), (vec![], vec![]));
}

/// 登入給的角色和管理員身分，跟「這是它給的」那筆紀錄一起成立：紀錄寫不成，就沒有給。給了卻沒記下來的話，之後沒有哪一次登入收得回來。
/// A role or the administrator role a sign-in gives holds together with the record that the provider gave it: when the record can't be
/// written, it was not given. Given and not on record, no later sign-in would ever take it back.
#[tokio::test]
async fn what_a_sign_in_gives_is_on_record_or_is_not_given() {
    let s = Rules::start().await;
    let come = async |groups: &[&str]| sign_in(&s.app, &s.idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "groups": groups})).await;
    let sql = async |sql: &str| sqlx::query(sql).execute(&s.app.state.db.write).await.unwrap();
    sql("CREATE TRIGGER broken BEFORE INSERT ON telepy_oidc_grant BEGIN SELECT RAISE(ABORT, 'broken'); END").await;
    for groups in [&["ops"][..], &["admins"]] {
        // 沒給成的，日誌裡也沒有那一行。/ What was not given is not in the log either.
        let (r, lines) = lines_of(&s.app, come(groups)).await;
        assert_eq!((r.err().as_deref(), s.is_in().await, s.grace_is_admin().await, lines), (Some("sso_failed"), vec![], false, vec![]), "{groups:?}");
    }
    sql("DROP TRIGGER broken").await;
    come(&["ops", "admins"]).await.unwrap();
    assert_eq!((s.is_in().await, s.given().await, s.grace_is_admin().await), (vec![s.ops], vec![s.ops], true));
}

/// 等著輪到她的時候，帳號被停用了：這次登入不算，也沒有留下一個等帳號再啟用就能用的登入。
/// The account is switched off while the sign-in waits its turn: it isn't let in, and leaves no browser signed in that would work once the
/// account is on again.
#[tokio::test]
async fn a_sign_in_that_waited_is_not_let_into_an_account_switched_off_meanwhile() {
    let s = Rules::start().await;
    let turn = s.app.state.directory.take().await;
    let meanwhile = async {
        wait::until("the sign-in to wait for its turn", wait::LIMIT, || s.app.state.directory.waiting() == 1).await;
        let r = s.app.post(&format!("/api/user/users/{}", s.grace), Some(&s.admin), json!({"is_active": false})).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        drop(turn);
    };
    let grace = json!({"sub": "g-1", "email": "grace@corp.example", "groups": ["ops"]});
    let (r, ()) = tokio::join!(sign_in(&s.app, &s.idp, "corp", grace), meanwhile);
    let live = db::web_sessions::active_for_user(&s.app.state.db, s.grace).await.unwrap().len();
    assert_eq!((r.err().as_deref(), live, s.is_in().await), (Some("account_disabled"), 0, vec![]));
}

/// 停用著的帳號不會被接上誰的單一登入：接上了的話，等帳號再啟用，那個身分就進得來。依 email 找到的、同步建好的都一樣；啟用著的照常接上。
/// An account that is off isn't linked to anybody's sign-in: were it, that identity would get in once the account is on again. The same whether
/// it was found by its email or provisioned; one that is on is linked as ever.
#[tokio::test]
async fn an_account_that_is_off_is_not_linked() {
    let app = common::spawn().await;
    let idp = start_idp(None).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let corp = json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "create_users": false, "link_by_email": true});
    let id = app.post("/api/site/oidc", Some(&admin), corp).await.json["created_id"].as_i64().unwrap();
    let token = app.post(&format!("/api/site/oidc/{id}/scim-token"), Some(&admin), json!({})).await.json["token"].as_str().unwrap().to_string();
    let sql = async |sql: String| sqlx::query(&sql).execute(&app.state.db.write).await.unwrap();
    app.create_user("bob", "pw").await;
    sql("UPDATE auth_user SET email = 'bob@corp.example' WHERE username = 'bob'".into()).await;
    assert_eq!(scim(&app, Method::POST, "/Users", &token, Some(json!({"userName": "ann@corp.example"}))).await.status, StatusCode::CREATED);
    for (name, how) in [("bob", " by their verified email"), ("ann", ": the account it provisioned over SCIM")] {
        let come = || sign_in(&app, &idp, "corp", json!({"sub": format!("u-{name}"), "email": format!("{name}@corp.example"), "email_verified": true}));
        sql(format!("UPDATE auth_user SET is_active = 0 WHERE username = '{name}'")).await;
        let (r, lines) = lines_of(&app, come()).await;
        assert_eq!((r.err().as_deref(), lines), (Some("account_disabled"), vec![]), "{name} is off");
        sql(format!("UPDATE auth_user SET is_active = 1 WHERE username = '{name}'")).await;
        let (r, lines) = lines_of(&app, come()).await;
        assert_eq!((r.err(), lines), (None, line("sso_link", format!("{name} was linked to \"Corp\" sign-in{how}"))), "{name} is on");
    }
}

/// 提供者給過的管理員身分早就被人手動拿掉了，只剩紀錄。登入做到一半，管理員又親手給了她：那不是提供者給的，這次登入不能把它拿走。
/// The administrator role the provider once gave was taken by hand long ago; only the record is left. Halfway through a sign-in an
/// administrator gives it back by hand: that one isn't the provider's, and the sign-in must not take it.
#[tokio::test]
async fn a_sign_in_never_takes_what_was_given_by_hand_meanwhile() {
    let s = Rules::start().await;
    s.come(&["admins"]).await;
    s.by_hand(false).await;
    let turn = s.app.state.access.hold().await;
    let meanwhile = async {
        // 進了角色 = 已經看過她是誰，正在群組那裡排隊。/ In the role = the sign-in has looked at who she is, and waits its turn for the group.
        wait::until_async("the sign-in to join the role", wait::LIMIT, async || s.is_in().await == [s.ops]).await;
        s.by_hand(true).await;
        drop(turn);
    };
    tokio::join!(s.come(&["ops", "crew"]), meanwhile);
    assert!(s.grace_is_admin().await, "given by hand, so it stays");
    s.come(&["ops", "crew"]).await;
    assert!(s.grace_is_admin().await, "and the next sign-in leaves it alone too");
}

/// 登入帶來的角色不准用終端機：她開著的那一個馬上結束，不是等到下一輪檢查。拿掉管理員身分也一樣（管理員什麼都能用）。
/// A sign-in brings a role that may not use the terminal: the one she has open ends at once, not at the next round of checks. The same when
/// the administrator role goes (administrators may use everything).
#[tokio::test]
async fn what_a_role_forbids_ends_at_once() {
    let s = Rules::start().await;
    let db = &s.app.state.db;
    let denied = json!({"subject": "group", "id": s.ops, "feature": "terminal", "value": "deny"});
    assert_eq!(s.app.put("/api/access/grants", Some(&s.admin), denied).await.status, StatusCode::OK);
    let hers = db::tunnels::create(db, db::tunnels::NewTunnel { user_id: s.grace, host_friendly_name: "hers", key: "ssh-ed25519 AAAA hers", reverse_port: 31078, description: None }).await.unwrap().id;
    let terminal = || s.app.state.presence.join(Entry::new(hers, s.grace, "grace", Kind::Terminal, None));
    let ended = async |what: &str, open: &telepy_server::presence::PresenceGuard| {
        wait::until(what, Duration::from_secs(5), || open.why().is_some()).await;
        open.why().unwrap()
    };
    let open = terminal();
    s.come(&["ops"]).await;
    let why = ended("the terminal to end once the role is hers", &open).await;
    assert!(why.contains("turned off"), "{why}");
    // 管理員不受角色限制；一不是管理員，角色又算數了：網頁上拿掉的，和登入拿掉的。/ The role doesn't bind an administrator; it does the moment she is none: taken on the web, or by a sign-in.
    for by_sign_in in [false, true] {
        s.come(&["ops", "admins"]).await;
        assert!(s.grace_is_admin().await);
        let open = terminal();
        if by_sign_in { s.come(&["ops"]).await } else { s.by_hand(false).await }
        ended(&format!("the terminal to end with the administrator role, by a sign-in: {by_sign_in}"), &open).await;
    }
}

fn code_at(secret_b32: &str, unix: i64) -> String {
    let secret = telepy_server::mfa::base32_decode(secret_b32).unwrap();
    format!("{:06}", telepy_server::mfa::hotp(&secret, telepy_server::mfa::totp_step(unix as u64)))
}

async fn logout_url(app: &TestApp, tokens: &Value) -> Value {
    let r = app.post("/api/auth/logout", None, json!({"refresh": tokens["refresh_token"]})).await;
    assert_eq!((r.status, r.json["revoked"].as_bool()), (StatusCode::OK, Some(true)), "{}", r.text);
    r.json["end_session_url"].clone()
}

#[tokio::test]
async fn signing_out_also_signs_out_at_the_provider_when_asked() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "end_session": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((r.json["providers"][0]["end_session"].as_bool(), r.json["providers"][0]["post_logout_url"].as_str()), (Some(true), Some("http://localhost/login")));
    let id = r.json["created_id"].as_i64().unwrap();
    let kim = json!({"sub": "k-1", "email": "kim@corp.example"});

    // 單一登入的登出：回身分提供者的登出網址，帶 id_token、回來的網址與 client_id；只回一次。
    // An SSO sign-in's logout answers the provider's sign-out URL (id_token, way back, client id), once.
    let tokens = sign_in(&app, &idp, "corp", kim.clone()).await.unwrap();
    let url = logout_url(&app, &tokens).await;
    let url = url::Url::parse(url.as_str().unwrap_or_else(|| panic!("no url: {url}"))).unwrap();
    assert_eq!(format!("{}://{}{}", url.scheme(), url.host_str().unwrap(), url.path()), format!("{}/logout", issuer.replace(&format!(":{}", url.port().unwrap()), "")));
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!((q["tenant"].as_str(), q["post_logout_redirect_uri"].as_str(), q["client_id"].as_str()), ("t1", "http://localhost/login", "telepy"));
    let payload = q["id_token_hint"].split('.').nth(1).unwrap();
    let payload: Value = serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();
    assert_eq!(payload["sub"], "k-1", "the hint is this sign-in's own id_token");
    let r = app.post("/api/auth/logout", None, json!({"refresh": tokens["refresh_token"]})).await;
    assert_eq!(r.json["end_session_url"], Value::Null, "the record goes with the first logout");

    // 密碼登入、或身分提供者沒開這個選項：只登出 Telepy。/ A password sign-in, or the option off: Telepy only.
    let r = app.post("/api/auth/token", None, json!({"username": "admin", "password": "pw"})).await;
    assert_eq!(logout_url(&app, &r.json).await, Value::Null);
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"end_session": false})).await;
    let tokens = sign_in(&app, &idp, "corp", kim.clone()).await.unwrap();
    assert_eq!(logout_url(&app, &tokens).await, Value::Null);
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"end_session": true})).await;

    // 有兩步驟驗證：通過第二步之後的登入一樣會登出身分提供者。/ With two-step sign-in, the sign-in after the second step too.
    let tokens = sign_in(&app, &idp, "corp", kim.clone()).await.unwrap();
    let web = tokens["access_token"].as_str().unwrap().to_string();
    let r = app.post("/api/auth/mfa/totp/setup", Some(&web), json!({})).await;
    let secret = r.json["secret"].as_str().unwrap().to_string();
    let now = chrono::Utc::now().timestamp();
    let r = app.post("/api/auth/mfa/totp/enable", Some(&web), json!({"code": code_at(&secret, now)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    sqlx::query("UPDATE telepy_user_mfa SET totp_last_step = NULL").execute(&app.state.db.write).await.unwrap();
    let ch = sign_in(&app, &idp, "corp", kim.clone()).await.unwrap();
    assert_eq!(ch["mfa_required"], true, "{ch}");
    let r = app.post("/api/auth/mfa/verify", None, json!({"mfa_token": ch["mfa_token"], "method": "totp", "code": code_at(&secret, now)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(logout_url(&app, &r.json).await.as_str().is_some_and(|u| u.contains("id_token_hint=")));
}

#[tokio::test]
async fn scim_provisions_accounts_and_groups_that_sso_then_signs_in_to() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "create_users": false})).await;
    let id = r.json["created_id"].as_i64().unwrap();
    assert_eq!(r.json["scim_base"], "http://localhost/api/scim/v2");
    assert_eq!(r.json["providers"][0]["scim"]["active"], false);

    // 權杖：只顯示一次；沒有或錯的權杖 = 401（SCIM 的錯誤格式）。/ The token is shown once; none or wrong = 401.
    let r = app.post(&format!("/api/site/oidc/{id}/scim-token"), Some(&admin), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let token = r.json["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("tps_") && r.json["base_url"] == "http://localhost/api/scim/v2");
    let r = scim(&app, Method::GET, "/Users", "tps_wrong", None).await;
    assert_eq!((r.status, r.json["status"].as_str(), r.json["schemas"][0].as_str()), (StatusCode::UNAUTHORIZED, Some("401"), Some("urn:ietf:params:scim:api:messages:2.0:Error")));
    assert_eq!(app.get("/api/scim/v2/Users", Some(&admin)).await.status, StatusCode::UNAUTHORIZED, "a web sign-in is not a SCIM token");
    let r = scim(&app, Method::GET, "/ServiceProviderConfig", &token, None).await;
    assert_eq!((r.status, r.json["patch"]["supported"].as_bool()), (StatusCode::OK, Some(true)));
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/scim+json");

    // 建帳號（Okta 的樣子）。/ Create an account, Okta style.
    let alice = json!({"schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"], "userName": "alice@corp.example", "externalId": "00u1",
        "name": {"givenName": "Alice", "familyName": "W"}, "emails": [{"value": "alice@corp.example", "primary": true, "type": "work"}], "active": true});
    let r = scim(&app, Method::POST, "/Users", &token, Some(alice.clone())).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let uid: i64 = r.json["id"].as_str().unwrap().parse().unwrap();
    assert_eq!((r.json["userName"].as_str(), r.json["active"].as_bool()), (Some("alice@corp.example"), Some(true)), "userName echoed as sent");
    assert_eq!(r.json["meta"]["location"], format!("http://localhost/api/scim/v2/Users/{uid}"));
    let u = telepy_server::db::users::by_id(&app.state.db, uid).await.unwrap().unwrap();
    assert_eq!((u.username.as_str(), u.first_name.as_str(), u.email.as_str(), u.is_active), ("alice", "Alice", "alice@corp.example", true));
    assert_eq!(scim(&app, Method::POST, "/Users", &token, Some(alice.clone())).await.json["scimType"], "uniqueness");
    let r = scim(&app, Method::POST, "/Users", &token, Some(json!({"userName": "admin@corp.example"}))).await;
    assert_eq!((r.status, r.json["scimType"].as_str()), (StatusCode::CONFLICT, Some("uniqueness")), "an existing account is never taken over: {}", r.text);
    let r = scim(&app, Method::GET, "/Users?filter=userName%20eq%20%22ALICE@corp.example%22", &token, None).await;
    assert_eq!((r.json["totalResults"].as_u64(), r.json["Resources"][0]["id"].as_str()), (Some(1), Some(uid.to_string().as_str())));
    assert_eq!(scim(&app, Method::GET, "/Users?filter=externalId%20eq%20%2200u1%22", &token, None).await.json["totalResults"], 1);
    let admin_id = app.get("/api/auth/user/profile", Some(&admin)).await.json["id"].as_i64().unwrap();
    assert_eq!(scim(&app, Method::GET, &format!("/Users/{admin_id}"), &token, None).await.status, StatusCode::NOT_FOUND, "only its own accounts");

    // 沒驗證過的 email（沒給或 false）不能拿來接上預建帳號：同一個身分提供者裡的別人改了自己的 email 就會變成 alice。
    // An unverified email (absent or false) can't claim the provisioned account: anyone at the same provider who set
    // their email to hers would become alice.
    for claims in [json!({"sub": "u-mallory", "email": "alice@corp.example"}), json!({"sub": "u-mallory", "email": "alice@corp.example", "email_verified": false})] {
        let err = sign_in(&app, &idp, "corp", claims.clone()).await.unwrap_err();
        assert_eq!(err, "sso_not_linked", "{claims}");
    }
    // 第一次單一登入：接上預先建好的帳號（沒開建帳號也可以）。/ The first SSO sign-in takes the provisioned account.
    let t = sign_in(&app, &idp, "corp", json!({"sub": "u-alice", "email": "alice@corp.example", "email_verified": true})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "alice");

    // Entra 的停用：op 大寫、字串布林。帳號停用、登入撤銷。/ Entra's deactivation: the account is disabled, sign-ins revoked.
    let r = scim(&app, Method::PATCH, &format!("/Users/{uid}"), &token, Some(json!({"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"], "Operations": [{"op": "Replace", "path": "active", "value": "False"}]}))).await;
    assert_eq!((r.status, r.json["active"].as_bool()), (StatusCode::OK, Some(false)), "{}", r.text);
    assert!(!telepy_server::db::users::by_id(&app.state.db, uid).await.unwrap().unwrap().is_active);
    assert_eq!(app.get("/api/auth/user/profile", t["access_token"].as_str()).await.status, StatusCode::UNAUTHORIZED, "her open sign-in ended");
    assert_eq!(sign_in(&app, &idp, "corp", json!({"sub": "u-alice", "email": "alice@corp.example"})).await.unwrap_err(), "account_disabled");
    // Okta 的重新啟用 + 改名字：沒有 path 的物件。/ Okta's reactivation and rename: a path-less object.
    let r = scim(&app, Method::PATCH, &format!("/Users/{uid}"), &token, Some(json!({"Operations": [{"op": "replace", "value": {"active": true, "name.givenName": "Ali"}}]}))).await;
    assert_eq!((r.json["active"].as_bool(), r.json["name"]["givenName"].as_str()), (Some(true), Some("Ali")), "{}", r.text);
    let r = scim(&app, Method::PUT, &format!("/Users/{uid}"), &token, Some(json!({"userName": "alice@corp.example", "name": {"givenName": "Alice", "familyName": "Wong"}, "emails": [{"value": "a.wong@corp.example"}], "active": true}))).await;
    assert_eq!((r.json["name"]["familyName"].as_str(), r.json["emails"][0]["value"].as_str()), (Some("Wong"), Some("a.wong@corp.example")));
    let bob = scim(&app, Method::POST, "/Users", &token, Some(json!({"userName": "bob@corp.example", "active": true}))).await;
    let bob: i64 = bob.json["id"].as_str().unwrap().parse().unwrap();

    // 群組 → 功能權限的使用者群組；管理員手動加的成員留著。/ Groups → user groups; members added by hand stay.
    let r = scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "Ops", "members": [{"value": uid.to_string()}, {"value": admin_id.to_string()}]}))).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let gid: i64 = r.json["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(r.json["members"], json!([{"value": uid.to_string(), "display": "alice", "$ref": format!("http://localhost/api/scim/v2/Users/{uid}")}]), "only its own accounts become members");
    let members = || async { telepy_server::db::features::groups_of(&app.state.db, uid).await.unwrap().contains(&gid) };
    assert!(members().await);
    app.patch(&format!("/api/access/groups/{gid}"), Some(&admin), json!({"members": [uid, admin_id]})).await;
    let r = scim(&app, Method::PATCH, &format!("/Groups/{gid}"), &token, Some(json!({"Operations": [
        {"op": "Add", "path": "members", "value": [{"value": bob.to_string()}]},
        {"op": "remove", "path": format!("members[value eq \"{uid}\"]")}
    ]}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(!members().await);
    let all: Vec<i64> = telepy_server::db::scim::members(&app.state.db, gid).await.unwrap().into_iter().map(|(id, _)| id).collect();
    assert_eq!(all, vec![admin_id, bob], "the admin added by hand stays");
    assert_eq!(scim(&app, Method::GET, "/Groups?filter=displayName%20eq%20%22ops%22&excludedAttributes=members", &token, None).await.json["Resources"][0].get("members"), None);
    let r = scim(&app, Method::PATCH, &format!("/Groups/{gid}"), &token, Some(json!({"Operations": [{"op": "replace", "value": {"id": gid.to_string(), "displayName": "Operations"}}]}))).await;
    assert_eq!(r.json["displayName"], "Operations");
    assert_eq!(scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "Operations"}))).await.json["scimType"], "uniqueness");

    // 管理頁看得到它管多少；使用者清單標出來。/ The admin page counts them; the user list marks them.
    let r = app.get("/api/site/oidc", Some(&admin)).await;
    assert_eq!((r.json["providers"][0]["scim"]["users"].as_i64(), r.json["providers"][0]["scim"]["groups"].as_i64()), (Some(2), Some(1)));
    assert!(r.json["providers"][0]["scim"]["last_used_at"].is_string());
    let users = app.get("/api/user/users", Some(&admin)).await;
    let row = users.json["users"].as_array().unwrap().iter().find(|u| u["id"] == uid).unwrap().clone();
    assert_eq!(row["provisioned_by"], "Corp");

    // DELETE：帳號留著但停用，之後 GET 是 404；再建一次就接回來。/ DELETE keeps the account, deactivated; a new POST brings it back.
    assert_eq!(scim(&app, Method::DELETE, &format!("/Users/{uid}"), &token, None).await.status, StatusCode::NO_CONTENT);
    assert!(!telepy_server::db::users::by_id(&app.state.db, uid).await.unwrap().unwrap().is_active);
    assert_eq!(scim(&app, Method::GET, &format!("/Users/{uid}"), &token, None).await.status, StatusCode::NOT_FOUND);
    let r = scim(&app, Method::POST, "/Users", &token, Some(alice)).await;
    assert_eq!((r.status, r.json["id"].as_str()), (StatusCode::CREATED, Some(uid.to_string().as_str())), "{}", r.text);
    assert_eq!(scim(&app, Method::DELETE, &format!("/Groups/{gid}"), &token, None).await.status, StatusCode::NO_CONTENT);
    assert!(telepy_server::db::features::group(&app.state.db, gid).await.unwrap().is_none());

    // 拿掉權杖：馬上不能用。/ Removing the token stops it at once.
    app.delete(&format!("/api/site/oidc/{id}/scim-token"), Some(&admin)).await;
    assert_eq!(scim(&app, Method::GET, "/Users", &token, None).await.status, StatusCode::UNAUTHORIZED);
    let r = app.get("/api/log/ssh/events?scope=all&limit=200", Some(&admin)).await;
    for kind in ["scim_token", "scim_user", "scim_group"] {
        assert!(r.json.as_array().unwrap().iter().any(|e| e["event"] == kind), "{kind}");
    }
}

/// SCIM 預建的帳號要用完整的名字對：同一個身分提供者裡另一個網域的同名帳號（`alice@other.example`）不是同一個人，
/// 不能在她第一次登入前把帳號接走。/ A provisioned account is matched by the full name: the same local part at
/// another domain of the same provider is someone else and must not take the account before its owner signs in.
#[tokio::test]
async fn a_provisioned_account_is_matched_by_the_full_name_not_the_part_before_the_at() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "create_users": false, "username_from": "preferred_username"})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let id = r.json["created_id"].as_i64().unwrap();
    let token = app.post(&format!("/api/site/oidc/{id}/scim-token"), Some(&admin), json!({})).await.json["token"].as_str().unwrap().to_string();
    for name in ["alice@corp.example", "bob@corp.example"] {
        let r = scim(&app, Method::POST, "/Users", &token, Some(json!({"userName": name, "emails": [{"value": name}], "active": true}))).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    }

    // 另一個網域的 alice（UPN，Entra 的樣子：沒有 email_verified）。/ alice at another domain, by UPN as Entra sends it.
    let err = sign_in(&app, &idp, "corp", json!({"sub": "x-1", "preferred_username": "alice@other.example"})).await.unwrap_err();
    assert_eq!(err, "sso_not_linked", "another domain's alice is not the provisioned alice");
    // 驗證過的 email 也一樣：對的是整個地址，不是 @ 前面。/ A verified email matches as a whole address too.
    let err = sign_in(&app, &idp, "corp", json!({"sub": "x-2", "email": "bob@other.example", "email_verified": true})).await.unwrap_err();
    assert_eq!(err, "sso_not_linked");

    // 真正的那兩位照常接上：UPN 完全相同（不分大小寫），或驗證過的 email 相同。/ The real ones still link.
    let t = sign_in(&app, &idp, "corp", json!({"sub": "u-alice", "preferred_username": "Alice@Corp.example"})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "alice");
    let t = sign_in(&app, &idp, "corp", json!({"sub": "u-bob", "email": "bob@corp.example", "email_verified": true})).await.unwrap();
    assert_eq!(whoami(&app, &t).await, "bob");
}

/// 這個人現在有沒有這條通道：回答回來就成立，不必等。/ Whether this person has the tunnel now: it holds as soon as the answer comes back, nothing to wait for.
async fn holds(app: &TestApp, tunnel: i64, user: i64, want: bool) -> bool {
    telepy_server::db::sharing::get(&app.state.db, tunnel, user).await.unwrap().is_some() == want
}

async fn admin_tunnel(app: &TestApp) -> i64 {
    let db = &app.state.db;
    let admin = telepy_server::db::users::by_username(db, "admin").await.unwrap().unwrap();
    telepy_server::db::tunnels::create(db, telepy_server::db::tunnels::NewTunnel { user_id: admin.id, host_friendly_name: "box", key: "ssh-ed25519 AAAA box", reverse_port: 31077, description: None })
        .await
        .unwrap()
        .id
}

/// 不變式 4：單一登入規則能指向角色或管理員維護的群組，永遠不能指向個人群組；動到管理員維護的群組，分享給它的通道
/// 立刻跟著走；收回時只拿掉提供者給過的成員資格（兩種都一樣）。
/// Invariant 4: sign-in rules may target roles or admin-kept groups, never personal groups; touching an admin-kept group
/// moves the tunnels shared with it at once; taking away only removes memberships the provider gave (both kinds).
#[tokio::test]
async fn sso_rules_target_roles_and_groups_and_shares_follow() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let db = &app.state.db;
    let tunnel = admin_tunnel(&app).await;
    let ops = app.post("/api/access/groups", Some(&admin), json!({"name": "Ops"})).await.json["created_id"].as_i64().unwrap();
    let oncall = app.post("/api/access/share-groups", Some(&admin), json!({"name": "Oncall"})).await.json["created_id"].as_i64().unwrap();
    let mine = app.post("/api/user/groups", Some(&admin), json!({"name": "mine"})).await.json["created_id"].as_i64().unwrap();
    let base = json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret"});
    let with = |extra: Value| {
        let mut b = base.clone();
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b
    };
    // 個人群組不能當目標；`scim_groups_as` 只收 role / group。/ A personal group is no target; `scim_groups_as` is role | group.
    let r = app.post("/api/site/oidc", Some(&admin), with(json!({"group_rules": [{"idp_group": "x", "target": "group", "group_id": mine}]}))).await;
    assert_eq!((r.status, r.json["group_rules"].is_array()), (StatusCode::BAD_REQUEST, true), "{}", r.text);
    let r = app.post("/api/site/oidc", Some(&admin), with(json!({"scim_groups_as": "personal"}))).await;
    assert_eq!((r.status, r.json["scim_groups_as"].is_array()), (StatusCode::BAD_REQUEST, true), "{}", r.text);
    let r = app
        .post("/api/site/oidc", Some(&admin), with(json!({"group_rules": [{"idp_group": "ops", "target": "group", "group_id": ops}, {"idp_group": "oncall", "target": "group", "group_id": oncall}]})))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["user_groups"], json!([{"id": ops, "name": "Ops"}]), "{}", r.text);
    assert_eq!(r.json["share_groups"], json!([{"id": oncall, "name": "Oncall"}]), "{}", r.text);
    let p = &r.json["providers"][0];
    assert_eq!((p["group_rules"][1]["group_name"].as_str(), p["scim_groups_as"].as_str()), (Some("Oncall"), Some("role")), "{p}");

    // 通道分享給 Oncall；grace 第一次登入就進兩邊：角色給功能、群組給通道（背景比對，不必手動）。
    // The tunnel is shared with Oncall; grace's first sign-in puts her in both: the role for features, the group for the tunnel.
    let r = app.post(&format!("/api/reverse/server/{tunnel}/group-shares"), Some(&admin), json!({"group_id": oncall})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "groups": ["ops", "oncall"]})).await.unwrap();
    let grace = telepy_server::db::users::by_username(db, "grace").await.unwrap().unwrap();
    assert_eq!(telepy_server::db::features::groups_of(db, grace.id).await.unwrap(), std::collections::BTreeSet::from([ops]), "only the role decides features");
    assert!(telepy_server::db::features::members_of(db, oncall).await.unwrap().contains(&grace.id));
    assert!(holds(&app, tunnel, grace.id, true).await, "the sign-in reconciled the group share");
    let r = app.get("/api/access", Some(&admin)).await;
    let k = r.json["share_groups"].as_array().unwrap().iter().find(|g| g["id"] == oncall).unwrap().clone();
    assert_eq!((k["sso_members"].clone(), k["synced"].as_bool()), (json!([{"user_id": grace.id, "provider": "Corp"}]), Some(true)), "{k}");

    // 不在 oncall 了：提供者給的成員資格收回，通道跟著走。/ Out of oncall: the given membership goes, the tunnel with it.
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["ops"]})).await.unwrap();
    assert!(!telepy_server::db::features::members_of(db, oncall).await.unwrap().contains(&grace.id));
    assert!(holds(&app, tunnel, grace.id, false).await, "losing the group took the tunnel away");
    // 管理員手動加進 Oncall：提供者沒給的，它就不拿走。/ Added by hand: the provider never takes away what it didn't give.
    app.patch(&format!("/api/access/share-groups/{oncall}"), Some(&admin), json!({"members": [grace.id]})).await;
    assert!(holds(&app, tunnel, grace.id, true).await);
    sign_in(&app, &idp, "corp", json!({"sub": "g-1", "groups": ["ops"]})).await.unwrap();
    assert!(telepy_server::db::features::members_of(db, oncall).await.unwrap().contains(&grace.id), "a hand-given membership stays");

    // 刪掉 Oncall：指向它的規則一起走。/ Deleting Oncall drops the rule pointing at it.
    assert_eq!(app.delete(&format!("/api/access/share-groups/{oncall}"), Some(&admin)).await.status, StatusCode::OK);
    let r = app.get("/api/site/oidc", Some(&admin)).await;
    assert_eq!(r.json["providers"][0]["group_rules"], json!([{"idp_group": "ops", "target": "group", "group_id": ops, "group_name": "Ops"}]));
    assert!(holds(&app, tunnel, grace.id, false).await);
}

/// 不變式 5：SCIM 推來的群組照提供者的設定變成角色或群組；只碰自己對應到的；群組的成員變動讓分享跟著走，角色的讓
/// 功能重新檢查；名稱各算各的。/ Invariant 5: SCIM-pushed groups become roles or groups per the provider; SCIM touches only
/// its own mapped rows; a group's member changes move shares, a role's re-check features; names are per kind.
#[tokio::test]
async fn scim_pushes_groups_or_roles_as_the_provider_says() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let db = &app.state.db;
    let tunnel = admin_tunnel(&app).await;
    let r = app.post("/api/site/oidc", Some(&admin), json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "scim_groups_as": "group"})).await;
    let id = r.json["created_id"].as_i64().unwrap();
    assert_eq!(r.json["providers"][0]["scim_groups_as"], "group");
    let token = app.post(&format!("/api/site/oidc/{id}/scim-token"), Some(&admin), json!({})).await.json["token"].as_str().unwrap().to_string();
    let alice: i64 = scim(&app, Method::POST, "/Users", &token, Some(json!({"userName": "alice@corp.example", "active": true}))).await.json["id"].as_str().unwrap().parse().unwrap();
    let team = app.post("/api/access/groups", Some(&admin), json!({"name": "Team"})).await.json["created_id"].as_i64().unwrap();
    let by_hand = app.post("/api/access/share-groups", Some(&admin), json!({"name": "Hand"})).await.json["created_id"].as_i64().unwrap();

    // 推來的 Ops 是管理員維護的群組（不是角色）；跟角色同名可以，跟群組同名不行。/ Ops becomes an admin-kept group.
    let r = scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "Ops", "members": [{"value": alice.to_string()}]}))).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let gid: i64 = r.json["id"].as_str().unwrap().parse().unwrap();
    assert!(telepy_server::db::features::share_group(db, gid).await.unwrap().is_some() && telepy_server::db::features::group(db, gid).await.unwrap().is_none());
    assert!(telepy_server::db::features::groups_of(db, alice).await.unwrap().is_empty(), "a group never decides features");
    assert_eq!(scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "Team"}))).await.status, StatusCode::CREATED, "roles are another namespace");
    assert_eq!(scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "hand"}))).await.json["scimType"], "uniqueness");
    let r = app.get("/api/access", Some(&admin)).await;
    let k = r.json["share_groups"].as_array().unwrap().iter().find(|g| g["id"] == gid).unwrap().clone();
    assert_eq!((k["name"].as_str(), k["scim"].as_bool(), k["synced"].as_bool()), (Some("Ops"), Some(true), Some(true)), "{k}");
    assert!(r.json["groups"].as_array().unwrap().iter().any(|g| g["id"] == team && g["scim"] == false));

    // 分享給它：alice 拿到；SCIM 拿掉她 = 背景比對收回。/ Shared: alice gets it; SCIM removing her takes it back.
    assert_eq!(app.post(&format!("/api/reverse/server/{tunnel}/group-shares"), Some(&admin), json!({"group_id": gid})).await.status, StatusCode::CREATED);
    assert!(holds(&app, tunnel, alice, true).await);
    let r = scim(&app, Method::PATCH, &format!("/Groups/{gid}"), &token, Some(json!({"Operations": [{"op": "remove", "path": format!("members[value eq \"{alice}\"]")}]}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(holds(&app, tunnel, alice, false).await, "SCIM's member change reconciled the share");
    scim(&app, Method::PATCH, &format!("/Groups/{gid}"), &token, Some(json!({"Operations": [{"op": "add", "path": "members", "value": [{"value": alice.to_string()}]}]}))).await;
    assert!(holds(&app, tunnel, alice, true).await);
    // 改名只動群組的顯示名稱。/ A rename changes the group's shown name only.
    let r = scim(&app, Method::PATCH, &format!("/Groups/{gid}"), &token, Some(json!({"Operations": [{"op": "replace", "value": {"displayName": "Operations"}}]}))).await;
    assert_eq!(r.json["displayName"], "Operations", "{}", r.text);
    assert_eq!(telepy_server::db::features::share_group(db, gid).await.unwrap().unwrap().label(), "Operations");

    // 只碰自己對應到的：管理員手建的群組、角色都是 404。/ Only its own rows: the admin's group and role are 404.
    for other in [by_hand, team] {
        assert_eq!(scim(&app, Method::GET, &format!("/Groups/{other}"), &token, None).await.status, StatusCode::NOT_FOUND);
        assert_eq!(scim(&app, Method::DELETE, &format!("/Groups/{other}"), &token, None).await.status, StatusCode::NOT_FOUND);
    }

    // 改成推角色：新的是角色（功能跟著），舊的對應不變。/ Switched to roles: new ones are roles, the old mapping keeps its group.
    app.patch(&format!("/api/site/oidc/{id}"), Some(&admin), json!({"scim_groups_as": "role"})).await;
    let r = scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "Leads", "members": [{"value": alice.to_string()}]}))).await;
    let leads: i64 = r.json["id"].as_str().unwrap().parse().unwrap();
    assert!(telepy_server::db::features::group(db, leads).await.unwrap().is_some());
    assert!(telepy_server::db::features::groups_of(db, alice).await.unwrap().contains(&leads), "the role decides features");
    assert!(telepy_server::db::features::share_group(db, gid).await.unwrap().is_some(), "the earlier group stays a group");
    let r = app.get(&format!("/api/reverse/server/{tunnel}/group-shares"), Some(&admin)).await;
    assert!(r.json["groups"].as_array().unwrap().iter().all(|g| g["id"] != leads), "a role pushed by SCIM is never offered for sharing");
    // 同一個身分提供者不會有兩個同名的對應：改設定之後再推一次 "Operations"（它已經是群組）會被擋。/ No second mapping of the same name.
    let r = scim(&app, Method::POST, "/Groups", &token, Some(json!({"displayName": "operations"}))).await;
    assert_eq!((r.status, r.json["scimType"].as_str()), (StatusCode::CONFLICT, Some("uniqueness")), "{}", r.text);

    // SCIM 刪掉群組：分享結束、alice 失去。/ SCIM deleting the group ends its share; alice loses the tunnel.
    assert_eq!(scim(&app, Method::DELETE, &format!("/Groups/{gid}"), &token, None).await.status, StatusCode::NO_CONTENT);
    assert!(telepy_server::db::features::share_group(db, gid).await.unwrap().is_none());
    assert!(holds(&app, tunnel, alice, false).await);
    assert!(telepy_server::db::group_shares::for_tunnel(db, tunnel).await.unwrap().is_empty());
}

/// 公司目錄（SCIM、單一登入）的改動也走 `access_change::run`：回答回來就生效，每一行都說是目錄做的；「先確認是你」的通道
/// 不擋它，因為沒有人可以問。
/// What the company directory (SCIM, single sign-on) changes goes through `access_change::run` too: it holds as soon as
/// the answer comes back, and every line says the directory did it. A tunnel that asks people to confirm doesn't stop it:
/// there is nobody to ask.
#[tokio::test]
async fn the_company_directory_is_logged_and_never_stopped() {
    let app = common::spawn().await;
    let idp = start_idp(Some("s3cret")).await;
    let issuer = idp.lock().unwrap().issuer.clone();
    let admin = app.login("admin", "pw").await;
    let db = &app.state.db;
    let tunnel = admin_tunnel(&app).await;
    let oncall = app.post("/api/access/share-groups", Some(&admin), json!({"name": "Oncall"})).await.json["created_id"].as_i64().unwrap();
    let corp = json!({"name": "Corp", "issuer": issuer, "client_id": "telepy", "client_secret": "s3cret", "scim_groups_as": "group", "group_rules": [{"idp_group": "oncall", "target": "group", "group_id": oncall}]});
    let id = app.post("/api/site/oidc", Some(&admin), corp).await.json["created_id"].as_i64().unwrap();
    let token = app.post(&format!("/api/site/oidc/{id}/scim-token"), Some(&admin), json!({})).await.json["token"].as_str().unwrap().to_string();
    let made = async |path: &str, body: Value| -> i64 {
        let r = scim(&app, Method::POST, path, &token, Some(body)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.json["id"].as_str().unwrap().parse().unwrap()
    };
    let person = |name: &str| json!({"userName": format!("{name}@corp.example"), "emails": [{"value": format!("{name}@corp.example")}], "active": true});
    let (carol, dave, erin) = (made("/Users", person("carol")).await, made("/Users", person("dave")).await, made("/Users", person("erin")).await);
    let ops = made("/Groups", json!({"displayName": "Ops"})).await;

    // box 分享給 Ops 和 Oncall；carol 是「管理」，再用自己的群組分享給 dave。之後 box 要先確認是本人。
    // box goes to Ops and Oncall; carol, an ADMIN, shares it on with dave through a group of their own. Then box asks people to confirm it's them.
    let web = sign_in(&app, &idp, "corp", json!({"sub": "c-1", "email": "carol@corp.example", "email_verified": true})).await.unwrap()["access_token"].as_str().unwrap().to_string();
    let r = app.post(&format!("/tunnels/share/{tunnel}"), Some(&admin), json!({"shared_with_user_id": carol, "permission_type": "admin"})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let night = app.post("/api/user/groups", Some(&web), json!({"name": "night-shift", "members": [dave]})).await.json["created_id"].as_i64().unwrap();
    for (who, group) in [(&admin, ops), (&admin, oncall), (&web, night)] {
        let r = app.post(&format!("/api/reverse/server/{tunnel}/group-shares"), Some(who), json!({"group_id": group})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    }
    telepy_server::db::tunnels::set_require_step_up(db, tunnel, true).await.unwrap();
    let messages = async |of: &str| sqlx::query_scalar::<_, String>(&format!("SELECT message FROM telepy_gateway_event WHERE {of} ORDER BY id")).fetch_all(&db.read).await.unwrap();
    let on_box = "event IN ('share', 'group_share')";
    let skip = messages(on_box).await.len();

    let members = |op: &str| json!({"Operations": [{"op": op, "path": "members", "value": [{"value": erin.to_string()}]}]});
    for (op, has) in [("add", true), ("remove", false)] {
        let r = scim(&app, Method::PATCH, &format!("/Groups/{ops}"), &token, Some(members(op))).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert!(holds(&app, tunnel, erin, has).await, "SCIM: {op}");
    }
    for groups in [json!(["oncall"]), json!([])] {
        sign_in(&app, &idp, "corp", json!({"sub": "g-1", "email": "grace@corp.example", "email_verified": true, "groups": groups})).await.unwrap();
        let grace = telepy_server::db::users::by_username(db, "grace").await.unwrap().unwrap().id;
        assert!(holds(&app, tunnel, grace, groups != json!([])).await, "a sign-in with the groups {groups}");
    }
    for on in [false, true] {
        let r = scim(&app, Method::PATCH, &format!("/Users/{carol}"), &token, Some(json!({"Operations": [{"op": "replace", "path": "active", "value": on}]}))).await;
        assert_eq!((r.status, r.json["active"].as_bool()), (StatusCode::OK, Some(on)), "{}", r.text);
        assert!(holds(&app, tunnel, dave, on).await, "carol, who made dave's group, is active: {on}");
    }
    assert_eq!(scim(&app, Method::DELETE, &format!("/Groups/{ops}"), &token, None).await.status, StatusCode::NO_CONTENT);

    assert_eq!(
        messages(on_box).await.split_off(skip),
        [
            "erin can use \"box\" through the group \"Ops\" (view, no accounts): company directory sync (\"Corp\") added them to the group",
            "erin can no longer use \"box\" through the group \"Ops\": company directory sync (\"Corp\") took them out of the group",
            "grace can use \"box\" through the group \"Oncall\" (view, no accounts): company directory sync (\"Corp\") added them to the group",
            "grace can no longer use \"box\" through the group \"Oncall\": company directory sync (\"Corp\") took them out of the group",
            "dave can no longer use \"box\" through the group \"night-shift\": company directory sync (\"Corp\") disabled the account of carol, who made the group",
            "dave can use \"box\" through the group \"night-shift\" (view, no accounts): company directory sync (\"Corp\") enabled the account of carol, who made the group",
            "The share of \"box\" with the group \"Ops\" ended: company directory sync (\"Corp\") deleted the group",
        ]
    );
    assert_eq!(
        messages("event = 'share_group' AND message LIKE 'company directory sync%'").await,
        [
            "company directory sync (\"Corp\") created the group \"Ops\"",
            "company directory sync (\"Corp\") changed the group \"Ops\": added erin",
            "company directory sync (\"Corp\") changed the group \"Ops\": removed erin",
            "company directory sync (\"Corp\") changed the group \"Oncall\": added grace",
            "company directory sync (\"Corp\") changed the group \"Oncall\": removed grace",
            "company directory sync (\"Corp\") deleted the group \"Ops\" (1 tunnel shares ended)",
        ]
    );
    assert_eq!(
        messages("event IN ('user_created', 'user_disabled', 'user_enabled')").await,
        ["grace signed up with \"Corp\"", "company directory sync (\"Corp\") disabled carol: 1 browser signed out", "company directory sync (\"Corp\") enabled carol"]
    );
}
