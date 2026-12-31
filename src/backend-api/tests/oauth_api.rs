//! OAuth 2.1 授權伺服器（MCP 連接器）：discovery → 動態註冊 → 同意 → PKCE 換 token → refresh 輪替 → 撤銷。
//! The OAuth 2.1 authorization server end to end: discovery, registration, consent, PKCE, rotation, revocation.
use crate::common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::log::{different, everything};
use common::{wait, Resp, TestApp};
use telepy_server::auth::mcp::{self, McpAuthError};
use telepy_server::db;
use telepy_server::oauth;

const REDIRECT: &str = "http://localhost:33418/callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk-and-some-more";

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn query(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

async fn form(app: &TestApp, path: &str, pairs: &[(&str, &str)], basic: Option<(&str, &str)>) -> Resp {
    let mut req = Request::builder().method(Method::POST).uri(path).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some((id, secret)) = basic {
        req = req.header(header::AUTHORIZATION, format!("Basic {}", STANDARD.encode(format!("{id}:{secret}"))));
    }
    app.send(req.body(Body::from(query(pairs))).unwrap()).await
}

async fn register_public(app: &TestApp) -> String {
    let r = app
        .post("/api/oauth/register", None, json!({"client_name": "Claude Code", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none"}))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert!(r.json.get("client_secret").is_none(), "public clients get no secret");
    r.json["client_id"].as_str().unwrap().to_string()
}

fn authorize_params<'a>(client_id: &'a str, challenge: &'a str, scope: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", REDIRECT),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("scope", scope),
        ("state", "xyz"),
        ("resource", "http://telepy.test/mcp"),
    ]
}

/// 同意頁核可 → 回 code。/ Approve on the consent page and return the code.
async fn approve(app: &TestApp, web: &str, client_id: &str, scope: &str, extra: Value) -> String {
    let ch = challenge(VERIFIER);
    let mut body: serde_json::Map<String, Value> = authorize_params(client_id, &ch, scope).into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    body.insert("approve".into(), json!(true));
    if let Value::Object(extra) = extra {
        body.extend(extra);
    }
    let r = app.post("/api/oauth/authorize", Some(web), Value::Object(body)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let to = url::Url::parse(r.json["redirect_to"].as_str().unwrap()).unwrap();
    assert_eq!(to.as_str().split('?').next().unwrap(), REDIRECT);
    let q: std::collections::HashMap<String, String> = to.query_pairs().into_owned().collect();
    assert_eq!(q["state"], "xyz");
    assert!(q.contains_key("iss"));
    q["code"].clone()
}

async fn exchange(app: &TestApp, client_id: &str, code: &str) -> Resp {
    form(
        app,
        "/api/oauth/token",
        &[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", REDIRECT), ("client_id", client_id), ("code_verifier", VERIFIER), ("resource", "http://telepy.test/mcp")],
        None,
    )
    .await
}

#[tokio::test]
async fn discovery_documents() {
    let mut app = common::spawn().await;
    // 沒有 PUBLIC_URL：依 X-Forwarded-* 推導。/ No PUBLIC_URL: derived from the forwarded headers.
    let req = Request::get("/.well-known/oauth-authorization-server")
        .header(header::HOST, "backend:8000")
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-host", "telepy.example.com")
        .body(Body::empty())
        .unwrap();
    let r = app.send(req).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json["issuer"], "https://telepy.example.com");
    assert_eq!(r.json["authorization_endpoint"], "https://telepy.example.com/oauth/authorize");
    assert_eq!(r.json["registration_endpoint"], "https://telepy.example.com/api/oauth/register");
    assert_eq!(r.json["code_challenge_methods_supported"], json!(["S256"]));
    assert!(r.json["scopes_supported"].as_array().unwrap().iter().any(|s| s == "ssh:exec"));

    let mut config = app.state.config.clone();
    config.public_url = Some("https://t.example".into());
    app.state = telepy_server::state::AppState::new(config, app.state.db.clone()).unwrap();
    app.router = telepy_server::app::build(app.state.clone());
    for path in ["/.well-known/oauth-protected-resource", "/.well-known/oauth-protected-resource/mcp"] {
        let r = app.get(path, None).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.json["resource"], "https://t.example/mcp");
        assert_eq!(r.json["authorization_servers"], json!(["https://t.example"]));
        // 401 沒說要哪些 scope（下面那個標頭），用戶端照規格就要這裡列的全部：要明說才給的不在這裡，人在核可頁上就勾不到。
        // The 401 names no scope (the header below), so a client that follows the specification asks for all that is listed here: an opt-in one that isn't here is never on the approval page to be ticked.
        let listed = r.json["scopes_supported"].as_array().unwrap();
        assert!(oauth::OPT_IN_SCOPES.iter().all(|scope| listed.iter().any(|l| l == scope)), "{path}: {}", r.text);
    }
    assert_eq!(app.get("/.well-known/oauth-authorization-server", None).await.json["token_endpoint"], "https://t.example/api/oauth/token");
    assert_eq!(mcp::www_authenticate("https://t.example", McpAuthError::Missing), r#"Bearer resource_metadata="https://t.example/.well-known/oauth-protected-resource/mcp""#);
}

#[tokio::test]
async fn dynamic_registration_validates_metadata() {
    let app = common::spawn().await;
    for (body, code) in [
        (json!({}), "invalid_redirect_uri"),
        (json!({"redirect_uris": ["http://evil.example/cb"]}), "invalid_redirect_uri"),
        (json!({"redirect_uris": ["javascript:alert(1)"]}), "invalid_redirect_uri"),
        (json!({"redirect_uris": [REDIRECT], "grant_types": ["client_credentials"]}), "invalid_client_metadata"),
        (json!({"redirect_uris": [REDIRECT], "token_endpoint_auth_method": "private_key_jwt"}), "invalid_client_metadata"),
        (json!({"redirect_uris": [REDIRECT], "scope": "root"}), "invalid_client_metadata"),
    ] {
        let r = app.post("/api/oauth/register", None, body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.text);
        assert_eq!(r.json["error"], code, "{body}");
    }
    // 沒指定認證方式 → RFC 7591 預設 client_secret_basic，拿到 secret。/ Default method gets a secret.
    let r = app.post("/api/oauth/register", None, json!({"redirect_uris": ["https://claude.ai/api/mcp/auth_callback"], "client_name": "claude.ai"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["token_endpoint_auth_method"], "client_secret_basic");
    assert!(r.json["client_secret"].as_str().unwrap().starts_with("tpcs_"));
    assert_eq!(r.json["grant_types"], json!(["authorization_code", "refresh_token"]));
    let stored = db::oauth::client_by_id(&app.state.db, r.json["client_id"].as_str().unwrap()).await.unwrap().unwrap();
    assert_ne!(stored.client_secret_hash.as_deref(), r.json["client_secret"].as_str(), "the secret is stored hashed");
}

/// `telepy CLI…` 這個名稱只給回呼到本機的 client：同意頁對它用的是第一方的說法（「Telepy 自己的命令列」），帶著別人網站的
/// 回呼網址自稱 CLI 的註冊不收。規則之前就存在的（直接寫進資料庫模擬）不算 CLI，也不會被當成「同一台電腦的 CLI」去取代
/// 真的 CLI 登入。
/// The name `telepy CLI…` is only for clients that return to the local computer: the consent page uses first-party
/// wording for it, so a registration claiming it with someone's website as the callback is refused. One that predates
/// the rule (written straight into the database here) is not the CLI, and is never matched as "the CLI on the same
/// computer" to replace a real CLI sign-in.
#[tokio::test]
async fn the_cli_name_is_only_for_clients_that_return_to_this_computer() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let ch = challenge(VERIFIER);
    for (name, uris) in [
        ("telepy CLI (macbook-pro)", json!(["https://127.0.0.1.attacker.example/cb"])),
        ("telepy CLI", json!(["https://attacker.example/cb"])),
        ("Telepy  cli (macbook-pro)", json!(["https://attacker.example/cb"])),
        ("telepy CLI (macbook-pro)", json!([REDIRECT, "https://attacker.example/cb"])),
        ("telepy CLI (macbook-pro)", json!(["myapp://callback"])),
    ] {
        let r = app.post("/api/oauth/register", None, json!({"client_name": name, "redirect_uris": uris, "token_endpoint_auth_method": "none"})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{name} {uris}: {}", r.text);
        assert_eq!(r.json["error"], "invalid_client_metadata", "{}", r.text);
        assert!(r.json["error_description"].as_str().unwrap().contains("reserved for the telepy command line"), "{}", r.text);
    }
    // 真的 CLI（loopback）與一般 app 照常註冊。/ The real CLI (loopback) and ordinary apps register as before.
    let (_, _) = cli_login(&app, &web, "macbook-pro", json!({})).await;
    for (name, uri) in [("Claude Code", "https://claude.ai/api/mcp/auth_callback"), ("telepy clients", "https://a.example/cb"), ("my telepy CLI", "https://a.example/cb")] {
        let r = app.post("/api/oauth/register", None, json!({"client_name": name, "redirect_uris": [uri], "token_endpoint_auth_method": "none"})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{name}: {}", r.text);
    }

    // 規則之前留下來的冒牌貨：同意頁不把它當 CLI（cli = null），也看不到受害者真的 CLI 登入可以「取代」。
    // An impostor from before the rule: the consent page does not treat it as the CLI (cli is null) and offers none
    // of the victim's real CLI sign-ins to replace.
    let evil = "https://127.0.0.1.attacker.example/cb";
    sqlx::query("INSERT INTO telepy_oauth_client (client_id, client_name, redirect_uris, token_endpoint_auth_method, created_at) VALUES ('fakecli', 'telepy CLI (macbook-pro)', ?, 'none', ?)")
        .bind(json!([evil]).to_string())
        .bind(telepy_server::util::now_db())
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let mut params = authorize_params("fakecli", &ch, "");
    params.iter_mut().for_each(|p| {
        if p.0 == "redirect_uri" {
            p.1 = evil;
        }
    });
    let info = app.get(&format!("/api/oauth/authorize?{}", query(&params)), Some(&web)).await;
    assert_eq!(info.status, StatusCode::OK, "{}", info.text);
    assert_eq!(info.json["cli"], Value::Null, "{}", info.text);
    assert_eq!(info.json["existing"], json!([]), "the real CLI sign-in on that computer is not offered for replacement: {}", info.text);
    assert_eq!(info.json["redirect_host"], "127.0.0.1.attacker.example");
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(kinds(&grants), (1, 0), "the real CLI sign-in is still there: {grants}");
}

/// 註冊不必登入，所以按來源位址限量；資料表滿了就先丟最舊的、從沒用過的註冊，不是讓所有人都不能再註冊。
/// Registration needs no sign-in, so it is limited per source address; a full table drops the oldest never-used
/// registrations instead of refusing everyone.
#[tokio::test]
async fn registration_is_limited_per_address_and_a_full_table_makes_room() {
    let app = common::spawn().await;
    let body = json!({"client_name": "Claude Code", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none"});
    for i in 0..oauth::REGISTRATIONS_PER_HOUR {
        let r = app.post("/api/oauth/register", None, body.clone()).await;
        assert_eq!(r.status, StatusCode::CREATED, "registration {i}: {}", r.text);
    }
    let r = app.post("/api/oauth/register", None, body.clone()).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "{}", r.text);
    assert_eq!(r.json["error"], "invalid_client_metadata");
    assert_eq!(db::oauth::client_count(&app.state.db).await.unwrap(), i64::from(oauth::REGISTRATIONS_PER_HOUR), "the refused one stored nothing");

    // 一次註冊的 redirect URI 加起來有上限。/ One registration's redirect URIs are capped in total.
    let app = common::spawn().await;
    let long: Vec<String> = (0..3).map(|i| format!("https://a.example/{i}/{}", "x".repeat(1900))).collect();
    let r = app.post("/api/oauth/register", None, json!({"redirect_uris": long})).await;
    assert_eq!((r.status, r.json["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_redirect_uri")), "{}", r.text);

    // 塞滿：10,000 個從沒用過的註冊，其中最舊的一個有 grant。再註冊一個照樣成功——最舊的沒用過的被丟掉，有 grant 的留著。
    // Fill it: 10,000 never-used registrations, the oldest of which holds a grant. One more still succeeds: the
    // oldest unused one goes, the one with a grant stays.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?) \
         INSERT INTO telepy_oauth_client (client_id, client_name, redirect_uris, token_endpoint_auth_method, created_at) \
         SELECT printf('flood%05d', i), 'flood', '[\"https://a.example/cb\"]', 'none', printf('2026-01-01 00:00:%02d.%06d', i / 1000, i) FROM n",
    )
    .bind(oauth::MAX_CLIENTS)
    .execute(&app.state.db.write)
    .await
    .unwrap();
    sqlx::query("INSERT INTO telepy_oauth_grant (user_id, client_id, scope, resource, refresh_expires_at, created_at) VALUES (1, 'flood00001', 'tunnels:read', 'r', '2099-01-01 00:00:00.000000', '2026-01-01 00:00:00.000000')")
        .execute(&app.state.db.write)
        .await
        .unwrap();
    assert_eq!(db::oauth::client_count(&app.state.db).await.unwrap(), oauth::MAX_CLIENTS);
    let r = app.post("/api/oauth/register", None, body.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(db::oauth::client_count(&app.state.db).await.unwrap(), oauth::MAX_CLIENTS);
    assert!(db::oauth::client_by_id(&app.state.db, "flood00001").await.unwrap().is_some(), "a client with a grant is never dropped");
    assert!(db::oauth::client_by_id(&app.state.db, "flood00002").await.unwrap().is_none(), "the oldest unused one made room");
    assert!(db::oauth::client_by_id(&app.state.db, r.json["client_id"].as_str().unwrap()).await.unwrap().is_some());
}

#[tokio::test]
async fn consent_page_validation() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let client_id = register_public(&app).await;
    let ch = challenge(VERIFIER);

    // 要網頁登入。/ Needs the web login.
    let path = format!("/api/oauth/authorize?{}", query(&authorize_params(&client_id, &ch, "")));
    assert_eq!(app.get(&path, None).await.status, StatusCode::UNAUTHORIZED);

    // client / redirect_uri 錯：不給 redirect_to（不可導回）。/ Bad client or redirect: no redirect_to.
    for params in [
        authorize_params("nope", &ch, ""),
        authorize_params(&client_id, &ch, "").into_iter().map(|(k, v)| if k == "redirect_uri" { (k, "http://localhost:1/other") } else { (k, v) }).collect(),
    ] {
        let r = app.get(&format!("/api/oauth/authorize?{}", query(&params)), Some(&web)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
        assert!(r.json.get("redirect_to").is_none(), "{}", r.text);
    }

    // 其餘錯誤：帶 redirect_to（含 error 與 state）。/ Other errors carry a redirect_to with error + state.
    for (params, code) in [
        (authorize_params(&client_id, &ch, "").into_iter().filter(|(k, _)| *k != "code_challenge").collect::<Vec<_>>(), "invalid_request"),
        (authorize_params(&client_id, &ch, "").into_iter().map(|(k, v)| if k == "code_challenge_method" { (k, "plain") } else { (k, v) }).collect(), "invalid_request"),
        (authorize_params(&client_id, &ch, "").into_iter().map(|(k, v)| if k == "response_type" { (k, "token") } else { (k, v) }).collect(), "unsupported_response_type"),
        (authorize_params(&client_id, &ch, "tunnels:read sudo"), "invalid_scope"),
        (authorize_params(&client_id, &ch, "").into_iter().map(|(k, v)| if k == "resource" { (k, "https://elsewhere.example/api") } else { (k, v) }).collect(), "invalid_target"),
    ] {
        let r = app.get(&format!("/api/oauth/authorize?{}", query(&params)), Some(&web)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
        assert_eq!(r.json["error"], code);
        let to = r.json["redirect_to"].as_str().unwrap();
        assert!(to.starts_with(REDIRECT) && to.contains(&format!("error={code}")) && to.contains("state=xyz"), "{to}");
    }

    // 正確的請求 → 同意頁資料（含可選隧道）；loopback 的 port 可以不同。/ Valid request (loopback port may differ).
    let me = app.get("/api/auth/user/profile", Some(&web)).await.json["id"].as_i64().unwrap();
    db::tunnels::create(&app.state.db, db::tunnels::NewTunnel { user_id: me, host_friendly_name: "box-a", key: "ssh-ed25519 AAAA a", reverse_port: 31001, description: None }).await.unwrap();
    let params: Vec<(&str, &str)> = authorize_params(&client_id, &ch, "ssh:exec tunnels:read").into_iter().map(|(k, v)| if k == "redirect_uri" { (k, "http://localhost:50999/callback") } else { (k, v) }).collect();
    let r = app.get(&format!("/api/oauth/authorize?{}", query(&params)), Some(&web)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["client"]["client_name"], "Claude Code");
    assert_eq!(r.json["redirect_host"], "localhost:50999");
    let scopes: Vec<&str> = r.json["scopes"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(scopes, vec!["tunnels:read", "ssh:exec"], "canonical order");
    assert_eq!(r.json["tunnels"][0]["name"], "box-a");
    assert_eq!(r.json["tunnels"][0]["permission"], "owner");

    // 拒絕 → access_denied。/ Deny → access_denied.
    let mut body: serde_json::Map<String, Value> = authorize_params(&client_id, &ch, "").into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    body.insert("approve".into(), json!(false));
    let r = app.post("/api/oauth/authorize", Some(&web), Value::Object(body.clone())).await;
    assert!(r.json["redirect_to"].as_str().unwrap().contains("error=access_denied"), "{}", r.text);
    // 不能限制到看不到的隧道、也不能全部取消勾選。/ Unknown tunnels and empty selections are rejected.
    body.insert("approve".into(), json!(true));
    body.insert("tunnel_ids".into(), json!([999]));
    assert_eq!(app.post("/api/oauth/authorize", Some(&web), Value::Object(body.clone())).await.status, StatusCode::BAD_REQUEST);
    body.insert("tunnel_ids".into(), json!(null));
    body.insert("scopes".into(), json!([]));
    assert_eq!(app.post("/api/oauth/authorize", Some(&web), Value::Object(body)).await.json["error"], "invalid_scope");
}

#[tokio::test]
async fn preview_before_login() {
    let app = common::spawn().await;
    let client_id = register_public(&app).await;
    let ch = challenge(VERIFIER);

    // 公開：不用登入就能看到是誰在要求，以及取消時導回哪裡；不含任何帳號資料。
    // Public: who is asking and where Cancel goes, without any account data.
    let path = format!("/api/oauth/authorize/preview?{}", query(&authorize_params(&client_id, &ch, "ssh:exec tunnels:read")));
    let r = app.get(&path, None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["client"]["client_name"], "Claude Code");
    assert_eq!(r.json["redirect_host"], "localhost:33418");
    let scopes: Vec<&str> = r.json["scopes"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(scopes, vec!["tunnels:read", "ssh:exec"]);
    let cancel = r.json["cancel_to"].as_str().unwrap();
    assert!(cancel.starts_with(REDIRECT) && cancel.contains("error=access_denied") && cancel.contains("state=xyz") && cancel.contains("iss="), "{cancel}");
    for key in ["user", "tunnels", "existing", "reauth"] {
        assert!(r.json.get(key).is_none(), "{key} must not be public: {}", r.text);
    }

    // 壞掉的請求在登入前就說清楚；client / redirect_uri 錯時不給導回網址。
    // Broken requests fail before the login; no redirect for a bad client or redirect URI.
    let r = app.get(&format!("/api/oauth/authorize/preview?{}", query(&authorize_params("nope", &ch, ""))), None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json["error"], "invalid_client");
    assert!(r.json.get("redirect_to").is_none() && r.json.get("cancel_to").is_none(), "{}", r.text);
    let bad: Vec<(&str, &str)> = authorize_params(&client_id, &ch, "").into_iter().map(|(k, v)| if k == "response_type" { (k, "token") } else { (k, v) }).collect();
    let r = app.get(&format!("/api/oauth/authorize/preview?{}", query(&bad)), None).await;
    assert_eq!(r.json["error"], "unsupported_response_type");
    assert!(r.json["redirect_to"].as_str().unwrap().contains("error=unsupported_response_type"));
}

/// 登入的人名下的一條通道。/ A tunnel of whoever is signed in.
async fn add_box_a(app: &common::TestApp, web: &str) -> db::tunnels::Tunnel {
    let me = app.get("/api/auth/user/profile", Some(web)).await.json["id"].as_i64().unwrap();
    db::tunnels::create(&app.state.db, db::tunnels::NewTunnel { user_id: me, host_friendly_name: "box-a", key: "ssh-ed25519 AAAA a", reverse_port: 31001, description: None }).await.unwrap()
}

#[tokio::test]
async fn reconnecting_an_app_can_replace_the_old_connection() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let client_id = register_public(&app).await;
    let ch = challenge(VERIFIER);
    let info_path = format!("/api/oauth/authorize?{}", query(&authorize_params(&client_id, &ch, "")));
    assert_eq!(app.get(&info_path, Some(&web)).await.json["existing"], json!([]));

    let code = approve(&app, &web, &client_id, "", json!({})).await;
    let first = exchange(&app, &client_id, &code).await.json["access_token"].as_str().unwrap().to_string();
    let info = app.get(&info_path, Some(&web)).await.json;
    assert_eq!(info["existing"].as_array().unwrap().len(), 1, "{info}");
    let first_id = info["existing"][0]["id"].as_i64().unwrap();
    assert!(info["existing"][0]["created_at"].as_str().unwrap().ends_with("+08:00"));

    // 不取代：兩個連線並存。/ Without replace both connections stay.
    let box_a = add_box_a(&app, &web).await.id;
    let code = approve(&app, &web, &client_id, "", json!({"tunnel_ids": [box_a]})).await;
    let second = exchange(&app, &client_id, &code).await.json["access_token"].as_str().unwrap().to_string();
    assert_eq!(app.get("/api/oauth/grants", Some(&web)).await.json.as_array().unwrap().len(), 2);
    // 新的排前面；各自限定的通道也說，重新連接才能從那裡開始（null = 全部）。
    // Newest first, each with the tunnels it is limited to, so connecting again can start from there (null = every tunnel).
    let info = app.get(&info_path, Some(&web)).await.json;
    let limits: Vec<&Value> = info["existing"].as_array().unwrap().iter().map(|g| &g["tunnel_ids"]).collect();
    assert_eq!(limits, [&json!([box_a]), &Value::Null], "{info}");

    // 取代：核可時還不動舊的，客戶端兌換成功才撤銷。/ Replace: the old ones go only once the code is redeemed.
    let code = approve(&app, &web, &client_id, "", json!({"replace": true})).await;
    assert!(mcp::resolve(&app.state, &first).await.is_ok(), "nothing is revoked before the redemption");
    let r = exchange(&app, &client_id, &code).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let third = r.json["access_token"].as_str().unwrap().to_string();
    assert_eq!(mcp::resolve(&app.state, &first).await.unwrap_err(), McpAuthError::Invalid);
    assert_eq!(mcp::resolve(&app.state, &second).await.unwrap_err(), McpAuthError::Invalid);
    assert!(mcp::resolve(&app.state, &third).await.is_ok());
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(grants.as_array().unwrap().len(), 1, "{grants}");
    assert_ne!(grants[0]["id"].as_i64().unwrap(), first_id);

    // 另一個 app 的連線不受影響。/ Another app's connection is untouched.
    let other = register_public(&app).await;
    let code = approve(&app, &web, &other, "", json!({})).await;
    let other_access = exchange(&app, &other, &code).await.json["access_token"].as_str().unwrap().to_string();
    let code = approve(&app, &web, &client_id, "", json!({"replace": true})).await;
    assert_eq!(exchange(&app, &client_id, &code).await.status, StatusCode::OK);
    assert!(mcp::resolve(&app.state, &other_access).await.is_ok());
    assert_eq!(app.get("/api/oauth/grants", Some(&web)).await.json.as_array().unwrap().len(), 2);
}

/// 新的連線、它取代的舊的，和說這兩件事的那幾行一起成立：有一行寫不進去，就沒有新的，舊的也還在，客戶端聽到的是沒接成。
/// A new connection, the earlier one it replaces and the lines about both hold together: when one of the lines can't be written there is no new one, the earlier one
/// is still there, and the client hears that it isn't connected.
#[tokio::test]
async fn a_connection_and_what_it_replaces_hold_together() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let client_id = register_public(&app).await;
    let connect = async |extra: Value| {
        let code = approve(&app, &web, &client_id, "", extra).await;
        exchange(&app, &client_id, &code).await
    };
    let connected = async || app.get("/api/oauth/grants", Some(&web)).await.json.as_array().unwrap().iter().map(|g| g["id"].as_i64().unwrap()).collect::<Vec<_>>();
    let first = connect(json!({})).await.json["access_token"].as_str().unwrap().to_string();
    let only_the_first = connected().await;
    for refused in ["%admin connected %", "% ended: replaced by sign-in %"] {
        let no_line = format!("CREATE TRIGGER no_line BEFORE INSERT ON telepy_gateway_event WHEN NEW.message LIKE '{refused}' BEGIN SELECT RAISE(ABORT, 'no room'); END");
        sqlx::query(&no_line).execute(&app.state.db.write).await.unwrap();
        let (r, lines) = common::lines_of(&app, connect(json!({"replace": true}))).await;
        assert_eq!((r.status, connected().await, lines), (StatusCode::INTERNAL_SERVER_ERROR, only_the_first.clone(), vec![]), "{refused}: {}", r.text);
        assert!(mcp::resolve(&app.state, &first).await.is_ok(), "{refused}");
        sqlx::query("DROP TRIGGER no_line").execute(&app.state.db.write).await.unwrap();
    }
    let r = connect(json!({"replace": true})).await;
    assert_eq!((r.status, connected().await.len()), (StatusCode::OK, 1), "{}", r.text);
    assert!(mcp::resolve(&app.state, &first).await.is_err());
}

/// 要被取代的那個，看的時候已經過期，新的還在等著寫的時候它剛好續了約：寫的時候它有效，一樣被取代。
/// The one to be replaced has expired when it is looked at, and renews itself just while the new one waits for its turn to write: it is good again by then, and is
/// replaced all the same.
#[tokio::test]
async fn an_earlier_connection_renewed_in_between_is_replaced_too() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let client_id = register_public(&app).await;
    let code = approve(&app, &web, &client_id, "", json!({})).await;
    let first = exchange(&app, &client_id, &code).await.json["access_token"].as_str().unwrap().to_string();
    let instead = approve(&app, &web, &client_id, "", json!({"replace": true})).await;
    let mut writer = app.state.db.write.acquire().await.unwrap();
    sqlx::query("UPDATE telepy_oauth_grant SET refresh_expires_at = '2026-01-01 00:00:00.000000'").execute(&mut *writer).await.unwrap();
    let renewed = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        sqlx::query("UPDATE telepy_oauth_grant SET refresh_expires_at = '2099-01-01 00:00:00.000000'").execute(&mut *writer).await.unwrap();
        drop(writer);
    };
    let (r, ()) = tokio::join!(exchange(&app, &client_id, &instead), renewed);
    assert_eq!((r.status, mcp::resolve(&app.state, &first).await.unwrap_err()), (StatusCode::OK, McpAuthError::Invalid), "{}", r.text);
}

async fn register_named(app: &TestApp, name: &str) -> String {
    let r = app.post("/api/oauth/register", None, json!({"client_name": name, "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.json["client_id"].as_str().unwrap().to_string()
}

/// `telepy login` = 一次註冊 + 同意 + 換 token（CLI 每次都重新註冊）。回（client_id, access token）。
/// One `telepy login`: register anew, approve, exchange. Returns (client_id, access token).
async fn cli_login(app: &TestApp, web: &str, host: &str, extra: Value) -> (String, String) {
    let client_id = register_named(app, &format!("telepy CLI ({host})")).await;
    let code = approve(app, web, &client_id, "tunnels:read", extra).await;
    let r = exchange(app, &client_id, &code).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    (client_id, r.json["access_token"].as_str().unwrap().to_string())
}

fn kinds(grants: &Value) -> (usize, usize) {
    let list = grants.as_array().unwrap();
    (list.iter().filter(|g| g["kind"] == "cli").count(), list.iter().filter(|g| g["kind"] == "app").count())
}

#[tokio::test]
async fn cli_sign_ins_are_told_apart_replace_per_computer_and_are_capped() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let ch = challenge(VERIFIER);

    // 一個 MCP app：kind = app，沒有呼叫摘要，同意頁的 cli = null。/ An MCP app: kind app, no call summary, cli null.
    let claude = register_public(&app).await;
    let code = approve(&app, &web, &claude, "", json!({})).await;
    let claude_access = exchange(&app, &claude, &code).await.json["access_token"].as_str().unwrap().to_string();
    let info = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&claude, &ch, ""))), Some(&web)).await.json;
    assert_eq!(info["cli"], Value::Null);

    // 第一次從 mac 登入：kind = cli、cli_host = mac、帶呼叫摘要。/ First sign-in from the mac.
    let (_, mac1) = cli_login(&app, &web, "mac", json!({})).await;
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(kinds(&grants), (1, 1), "{grants}");
    let cli = grants.as_array().unwrap().iter().find(|g| g["kind"] == "cli").unwrap().clone();
    assert_eq!((cli["cli_host"].as_str(), cli["device"].as_bool()), (Some("mac"), Some(false)));
    assert_eq!(cli["calls"]["calls_7d"], 0, "{cli}");
    let app_row = grants.as_array().unwrap().iter().find(|g| g["kind"] == "app").unwrap();
    assert_eq!(app_row["cli_host"], Value::Null);
    assert!(app_row.get("calls").is_none(), "apps' MCP calls are in the AI audit, not the call log");

    // 它的 REST 請求算進摘要（API 頁的「CLI 登入」）。/ Its REST calls count in the summary.
    let mac1_grant = cli["id"].as_i64().unwrap();
    let call = db::api_calls::NewCall {
        at: telepy_server::util::now_db(),
        user_id: db::users::by_username(&app.state.db, "admin").await.unwrap().unwrap().id,
        grant_id: Some(mac1_grant),
        client_name: "telepy CLI (mac)".into(),
        kind: "rest",
        method: "GET".into(),
        route: "/api/reverse/server/dashboard".into(),
        status: 200,
        duration_ms: 4,
        ..Default::default()
    };
    db::api_calls::insert_batch(&app.state.db, &[call]).await.unwrap();
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    let cli = grants.as_array().unwrap().iter().find(|g| g["id"] == mac1_grant).unwrap();
    assert_eq!((cli["calls"]["calls_24h"].as_i64(), cli["calls"]["last_status"].as_i64()), (Some(1), Some(200)), "{cli}");
    assert_eq!(app.get(&format!("/api/oauth/grants/{mac1_grant}"), Some(&web)).await.json["calls"]["calls_24h"], 1);

    // 同一台電腦再登入：新註冊的 client，但同意頁認得它先前的登入，取代後舊的失效。
    // Signing in again from the same computer: a new client, yet the consent page finds the earlier sign-in.
    let mac2_client = register_named(&app, "telepy CLI (mac)").await;
    let info = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&mac2_client, &ch, "tunnels:read"))), Some(&web)).await.json;
    assert_eq!(info["existing"].as_array().unwrap().len(), 1, "{info}");
    assert_eq!(info["existing"][0]["id"], mac1_grant);
    assert_eq!(info["cli"], json!({"host": "mac", "signed_in": 1, "limit": 10}));
    let code = approve(&app, &web, &mac2_client, "tunnels:read", json!({"replace": true})).await;
    assert_eq!(exchange(&app, &mac2_client, &code).await.status, StatusCode::OK);
    assert_eq!(mcp::resolve(&app.state, &mac1).await.unwrap_err(), McpAuthError::Invalid, "the mac's earlier sign-in is replaced");
    assert_eq!(kinds(&app.get("/api/oauth/grants", Some(&web)).await.json), (1, 1));

    // 另一台電腦不算「同一個」。/ Another computer is not the same app.
    let pc_client = register_named(&app, "telepy CLI (pc)").await;
    let info = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&pc_client, &ch, "tunnels:read"))), Some(&web)).await.json;
    assert_eq!(info["existing"], json!([]));

    // 上限：最多 10 個 CLI 登入，第 11 個進來時最久沒用的登出；MCP app 不算在內。
    // The limit: at most 10 CLI sign-ins; the 11th signs out the least recently used. MCP apps don't count.
    let mut first_extra = None;
    for i in 0..10 {
        let (_, access) = cli_login(&app, &web, &format!("host-{i}"), json!({})).await;
        first_extra.get_or_insert(access);
    }
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(kinds(&grants), (10, 1), "{grants}");
    assert!(grants.as_array().unwrap().iter().all(|g| g["cli_host"] != "mac"), "the mac's sign-in was the oldest: {grants}");
    assert!(mcp::resolve(&app.state, first_extra.as_deref().unwrap()).await.is_ok());
    assert!(mcp::resolve(&app.state, &claude_access).await.is_ok(), "the MCP app is untouched");
}

/// 稽核日誌裡這一種的每一行。/ Every line of this kind in the audit log.
async fn said(app: &TestApp, kind: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = ? ORDER BY id").bind(kind).fetch_all(&app.state.db.read).await.unwrap()
}

async fn disconnect(app: &TestApp, token: &str, grant: i64) {
    let r = app.delete(&format!("/api/oauth/grants/{grant}"), Some(token)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
}

/// 稽核日誌：每個 app 怎麼連上的、為什麼斷了，各有一行。/ The audit log: how each app was connected and why its connection ended, a line each.
#[tokio::test]
async fn the_log_tells_how_an_app_was_connected_and_why_it_ended() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    let inspector = register_named(&app, "Inspector").await;
    let connect = async |extra: Value| {
        let code = approve(&app, &bob, &inspector, "tunnels:read ssh:exec", extra).await;
        exchange(&app, &inspector, &code).await.json
    };
    let delete_tunnel = async |id: i64, options: Value| {
        let r = app.request(Method::DELETE, &format!("/api/reverse/server/keys/{id}?{}", query(&options.as_object().unwrap().iter().map(|(k, v)| (k.as_str(), v.as_str().unwrap())).collect::<Vec<_>>())), Some(&bob), None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    };

    // 只能用一條通道，然後那條通道刪掉了。/ Limited to one tunnel, and then that tunnel is deleted.
    let box_a = add_box_a(&app, &bob).await.id;
    connect(json!({"tunnel_ids": [box_a]})).await;
    delete_tunnel(box_a, json!({"revoke_grants": "true"})).await;
    // 刪通道的時候，順便把一個連得到它的 app 中斷。/ An app that reaches the tunnel, disconnected along with deleting it.
    connect(json!({})).await;
    let box_a = add_box_a(&app, &bob).await.id;
    delete_tunnel(box_a, json!({"revoke_grant_ids": "2"})).await;
    // 本人中斷、管理員中斷；已經結束的再按一次沒有第二行。/ Ended by its owner, and by an administrator; ending it again adds no line.
    connect(json!({})).await;
    disconnect(&app, &bob, 3).await;
    disconnect(&app, &bob, 3).await;
    connect(json!({})).await;
    disconnect(&app, &nat, 4).await;
    // app 自己登出；再一次還是 200，沒有第二行。/ The app signs itself out; once more is still a 200, with no second line.
    let tokens = connect(json!({})).await;
    for _ in 0..2 {
        let r = form(&app, "/api/oauth/revoke", &[("token", tokens["access_token"].as_str().unwrap()), ("client_id", &inspector)], None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }
    // 過期的：早就沒有了。/ One that has run out was gone already.
    connect(json!({})).await;
    sqlx::query("UPDATE telepy_oauth_grant SET refresh_expires_at = '2026-01-01 00:00:00.000000' WHERE id = 6").execute(&app.state.db.write).await.unwrap();
    disconnect(&app, &bob, 6).await;
    let connected = |n: i64| format!("bob connected the app \"Inspector\" (sign-in {n}): tunnels:read, ssh:exec; every tunnel");
    assert_eq!(
        said(&app, "connected_app").await,
        [
            "bob connected the app \"Inspector\" (sign-in 1): tunnels:read, ssh:exec; only box-a",
            "the app \"Inspector\" (sign-in 1) of bob ended: the last tunnel it was for, box-a, was deleted",
            &connected(2),
            "bob disconnected the app \"Inspector\" (sign-in 2) while deleting the tunnel box-a",
            &connected(3),
            "bob disconnected the app \"Inspector\" (sign-in 3)",
            &connected(4),
            "nat disconnected the app \"Inspector\" (sign-in 4) of bob",
            &connected(5),
            "the app \"Inspector\" (sign-in 5) of bob signed itself out",
            &connected(6),
        ]
    );
}

/// `telepy login` 也一樣：同一台電腦再登入一次就取代舊的、超過上限就登出最久沒用的；用代碼登入的，名稱沒有人對過。
/// `telepy login` just the same: once more from one computer replaces the earlier sign-in, one over the limit signs out the
/// least recently used, and with a code nobody checked the computer's name.
#[tokio::test]
async fn the_log_tells_how_a_cli_was_signed_in_and_why_it_ended() {
    let app = common::spawn().await;
    let (nat, bob) = app.admin_and_user("nat", "bob").await;
    cli_login(&app, &bob, "mac", json!({})).await;
    let (client_id, access) = cli_login(&app, &bob, "mac", json!({"replace": true})).await;
    let r = form(&app, "/api/oauth/revoke", &[("token", &access), ("client_id", &client_id)], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    set_code_sign_in(&app, true).await;
    let device = register_device(&app, "build-box").await;
    let (device_code, user_code) = start_device(&app, &device, "tunnels:read").await;
    let found = app.post("/api/oauth/device/lookup", Some(&bob), json!({"user_code": user_code})).await.json;
    let r = app.post("/api/oauth/device/decide", Some(&bob), json!({"request_id": found["request_id"], "user_code": user_code, "approve": true, "scopes": ["tunnels:read"]})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(poll_device(&app, &device, &device_code).await.status, StatusCode::OK);
    disconnect(&app, &nat, 3).await;
    cli_login(&app, &bob, "old laptop", json!({})).await;
    disconnect(&app, &bob, 4).await;
    assert_eq!(
        said(&app, "cli_sign_in").await,
        [
            "bob signed in with telepy CLI (mac, sign-in 1): tunnels:read; every tunnel",
            "bob signed in with telepy CLI (mac, sign-in 2): tunnels:read; every tunnel",
            "telepy CLI (mac, sign-in 1) of bob ended: replaced by sign-in 2",
            "telepy CLI (mac, sign-in 2) of bob signed itself out",
            "bob approved a sign-in with a code for telepy CLI (build-box, name not verified, sign-in 3): tunnels:read; every tunnel",
            "nat signed out telepy CLI (build-box, name not verified, sign-in 3) of bob",
            "bob signed in with telepy CLI (\"old laptop\", sign-in 4): tunnels:read; every tunnel",
            "bob signed out telepy CLI (\"old laptop\", sign-in 4)",
        ]
    );
    for i in 0..=10 {
        cli_login(&app, &bob, &format!("host-{i}"), json!({})).await;
    }
    assert_eq!(said(&app, "cli_sign_in").await.last().unwrap(), "telepy CLI (host-0, sign-in 5) of bob ended: more than 10 CLI sign-ins, and this one was unused the longest");
    assert_eq!(said(&app, "connected_app").await, Vec::<String>::new());
}

#[tokio::test]
async fn code_exchange_refresh_rotation_and_revocation() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let tunnel = add_box_a(&app, &web).await;
    let me = tunnel.user_id;
    let client_id = register_public(&app).await;

    // PKCE 錯 → invalid_grant，而且 code 已被消耗。/ Wrong verifier → invalid_grant, and the code is spent.
    let code = approve(&app, &web, &client_id, "", json!({})).await;
    let r = form(&app, "/api/oauth/token", &[("grant_type", "authorization_code"), ("code", &code), ("client_id", &client_id), ("code_verifier", &"x".repeat(43))], None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json["error"], "invalid_grant");
    assert_eq!(exchange(&app, &client_id, &code).await.json["error"], "invalid_grant", "a code is single use");

    // 正確兌換；只勾 ssh:exec + tunnels:read，限制在 box-a。/ Proper exchange with a narrowed consent.
    let code = approve(&app, &web, &client_id, "", json!({"scopes": ["ssh:exec", "tunnels:read"], "tunnel_ids": [tunnel.id]})).await;
    let other = register_public(&app).await;
    assert_eq!(exchange(&app, &other, &code).await.json["error"], "invalid_grant", "the code belongs to another client");
    let code = approve(&app, &web, &client_id, "", json!({"scopes": ["ssh:exec", "tunnels:read"], "tunnel_ids": [tunnel.id]})).await;
    let r = exchange(&app, &client_id, &code).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(r.json["token_type"], "Bearer");
    assert_eq!(r.json["expires_in"], 3600);
    assert_eq!(r.json["scope"], "tunnels:read ssh:exec");
    let access = r.json["access_token"].as_str().unwrap().to_string();
    let refresh = r.json["refresh_token"].as_str().unwrap().to_string();
    assert!(refresh.starts_with("tpr_"));

    // MCP 端的驗證接受它；REST 只開白名單裡的路由（`telepy` CLI 的瀏覽器登入），而且照 scope。
    // The MCP check accepts it; REST takes it only on the token allow-list (the `telepy` CLI's browser sign-in), by scope.
    let p = mcp::resolve(&app.state, &access).await.unwrap();
    assert_eq!(p.user.id, me);
    assert!(p.has_scope("ssh:exec") && !p.has_scope("ssh:files"));
    assert!(p.tunnel_allowed(tunnel.id) && !p.tunnel_allowed(tunnel.id + 1));
    assert_eq!(p.client_name, "Claude Code");
    let prof = app.get("/api/auth/user/profile", Some(&access)).await;
    assert_eq!(prof.json["credential"]["kind"], "oauth_app", "{}", prof.text);
    assert_eq!(app.get("/api/site/settings", Some(&access)).await.json["code"], "token_route");
    assert_eq!(app.get(&format!("/api/sftp/list/{}/root", tunnel.id), Some(&access)).await.json["code"], "token_scope", "ssh:files was not granted");
    assert_eq!(mcp::resolve(&app.state, &web).await.unwrap_err(), McpAuthError::Invalid, "web tokens are not MCP tokens");

    // refresh：輪替；舊的失效；可縮小 scope、不可擴大。/ Rotation; the old token dies; narrowing only.
    let r = form(&app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client_id), ("scope", "tunnels:read")], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["scope"], "tunnels:read");
    let refresh2 = r.json["refresh_token"].as_str().unwrap().to_string();
    assert_ne!(refresh2, refresh);
    let narrower = r.json["access_token"].as_str().unwrap().to_string();
    let narrowed = mcp::resolve(&app.state, &narrower).await.unwrap();
    assert!(!narrowed.has_scope("ssh:exec"));
    assert_eq!(use_it(&app, &narrower).await, StatusCode::OK);
    let r = form(&app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client_id)], None).await;
    assert_eq!(r.json["error"], "invalid_grant", "a rotated refresh token is dead once the new one has arrived");
    let r = form(&app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh2), ("client_id", &client_id), ("scope", "ssh:files")], None).await;
    assert_eq!(r.json["error"], "invalid_scope");
    let r = form(&app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh2), ("client_id", &other)], None).await;
    assert_eq!(r.json["error"], "invalid_grant", "another client cannot use the refresh token");
    let r = form(&app, "/api/oauth/token", &[("grant_type", "password"), ("client_id", &client_id)], None).await;
    assert_eq!(r.json["error"], "unsupported_grant_type");


    // Connected apps：列出、別人刪不到、撤銷後 access 與 refresh 立即失效。
    // Connected apps: listed, not deletable by others, revocation kills access and refresh at once.
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(grants.as_array().unwrap().len(), 1, "{grants}");
    assert_eq!(grants[0]["client_name"], "Claude Code");
    assert_eq!(grants[0]["scopes"], json!(["tunnels:read", "ssh:exec"]));
    assert_eq!(grants[0]["tunnels"], json!([{"id": tunnel.id, "name": "box-a"}]));
    assert!(grants[0]["expires_at"].as_str().unwrap().ends_with("+08:00"));
    let gid = grants[0]["id"].as_i64().unwrap();
    app.post("/api/site/settings", Some(&web), json!({"allow_registration": true})).await;
    let bob = app.login("bob", "pw").await;
    assert_eq!(app.get("/api/oauth/grants", Some(&bob)).await.json, json!([]));
    // 管理員在「管理使用者」看得到別人的；一般人不行，不存在的人 404。
    // Admins see someone's apps from Manage user; others can't, unknown users are a 404.
    let bob_id = app.get("/api/auth/user/profile", Some(&bob)).await.json["id"].as_i64().unwrap();
    let theirs = app.get(&format!("/api/user/users/{me}/grants"), Some(&web)).await;
    assert_eq!(theirs.status, StatusCode::OK, "{}", theirs.text);
    assert_eq!(theirs.json, grants);
    assert_eq!(app.get(&format!("/api/user/users/{bob_id}/grants"), Some(&web)).await.json, json!([]));
    assert_eq!(app.get(&format!("/api/user/users/{me}/grants"), Some(&bob)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get("/api/user/users/99999/grants", Some(&web)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.delete(&format!("/api/oauth/grants/{gid}"), Some(&bob)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.delete(&format!("/api/oauth/grants/{gid}"), Some(&web)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(mcp::resolve(&app.state, &access).await.unwrap_err(), McpAuthError::Invalid);
    let r = form(&app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh2), ("client_id", &client_id)], None).await;
    assert_eq!(r.json["error"], "invalid_grant");
    assert_eq!(app.get("/api/oauth/grants", Some(&web)).await.json, json!([]));

    // 停用的帳號：token 立即失效。/ Deactivated users lose access immediately.
    let code = approve(&app, &web, &client_id, "", json!({})).await;
    let access = exchange(&app, &client_id, &code).await.json["access_token"].as_str().unwrap().to_string();
    assert!(mcp::resolve(&app.state, &access).await.is_ok());
    sqlx::query("UPDATE auth_user SET is_active = 0 WHERE id = ?").bind(me).execute(&app.state.db.write).await.unwrap();
    assert_eq!(mcp::resolve(&app.state, &access).await.unwrap_err(), McpAuthError::Invalid);
}

async fn renew(app: &TestApp, client_id: &str, refresh: &str) -> Resp {
    form(app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", client_id)], None).await
}

/// 換到的那一組：(access token, refresh token)。/ What an exchange gave: (access token, refresh token).
fn pair(r: &Resp) -> (String, String) {
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    (r.json["access_token"].as_str().unwrap().to_string(), r.json["refresh_token"].as_str().unwrap().to_string())
}

/// 一個剛連上的 app，和它的第一組。/ An app that has just connected, and its first pair.
async fn connected(app: &TestApp, web: &str) -> (String, (String, String)) {
    let client_id = register_public(app).await;
    let code = approve(app, web, &client_id, "", json!({"scopes": ["tunnels:read"]})).await;
    let first = pair(&exchange(app, &client_id, &code).await);
    (client_id, first)
}

/// 拿這個 access token 用一次。/ Uses this access token once.
async fn use_it(app: &TestApp, access: &str) -> StatusCode {
    app.get("/api/auth/user/profile", Some(access)).await.status
}

/// 時間過去了：每一次換發都是一個小時以前的事。/ Time goes by: every exchange so far was an hour ago.
async fn an_hour_later(app: &TestApp) {
    let then = telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::hours(1));
    sqlx::query("UPDATE telepy_oauth_refresh_used SET rotated_at = ?").bind(then).execute(&app.state.db.write).await.unwrap();
}

/// 為什麼結束的那一行裡，說有人拿著外流的 token。/ Whether the log says that somebody else may hold a token.
async fn found_out(app: &TestApp) -> bool {
    said(app, "connected_app").await.iter().any(|line| line.ends_with("ended: a refresh token it had already replaced was used again, so someone else may hold it"))
}

/// 續期的回應在路上不見了，客戶端手上只剩換掉的那一把：拿它再來問，登入還在。馬上再問的（重送、兩個行程同時換）拿到同一把；過了寬限才問的，先前那個回應就當作
/// 丟了，裡面的兩把都不能再用。前一輪的 access token 還沒到期，用它不表示新的到了；新的一用，換掉的那一把就跟以前一樣，馬上再出現只是被拒。
/// The answer to a renewal is lost on the way and all the client holds is the token it replaced: asked with that again, the sign-in is still there. Asked again at once (a
/// retry, two processes renewing together) it gets the same one; asked after the grace, that answer counts as lost and neither token in it works any more. The access token
/// of the round before may not have expired yet, and using it doesn't show that the new one arrived; once the new one is used, the replaced one is what it always was:
/// refused when it turns up at once.
#[tokio::test]
async fn a_renewal_whose_answer_was_lost_can_be_asked_for_again() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (before, held)) = connected(&app, &web).await;

    let (lost, refresh) = pair(&renew(&app, &client_id, &held).await);
    assert_eq!(pair(&renew(&app, &client_id, &held).await).1, refresh, "asked again at once: the same one, so it doesn't matter which answer is kept last");

    an_hour_later(&app).await;
    assert_eq!(use_it(&app, &before).await, StatusCode::OK);
    let (lost_too, refresh2) = pair(&renew(&app, &client_id, &held).await);
    assert_ne!(refresh2, refresh, "an hour later that answer counts as lost, and this is another one");
    assert_eq!(use_it(&app, &lost).await, StatusCode::UNAUTHORIZED, "what was in the lost answer is no good to whoever finds it");

    // 丟過之後給的只給一次：馬上再問，也是另一把。/ What is given after a loss is given once: asked again at once, it is yet another one.
    let (access, refresh3) = pair(&renew(&app, &client_id, &held).await);
    assert_ne!(refresh3, refresh2);
    assert_eq!(use_it(&app, &lost_too).await, StatusCode::UNAUTHORIZED);

    assert_eq!(use_it(&app, &access).await, StatusCode::OK);
    assert_eq!(renew(&app, &client_id, &held).await.json["error"], "invalid_grant");
    assert_eq!((use_it(&app, &access).await, found_out(&app).await), (StatusCode::OK, false), "refused, and the sign-in lives on");
    pair(&renew(&app, &client_id, &refresh3).await);
}

/// 看得出新的到了的三件事：它的 access token 用在 REST、用在 `/mcp`，或拿它的 refresh token 來換。從那時起，換掉的那一把過一陣子再出現就是外流。
/// The three things that show that the new one has arrived: its access token used on REST or on `/mcp`, or its refresh token renewed with. From then on the replaced one
/// turning up after a while is a leak.
#[tokio::test]
async fn what_shows_that_the_answer_to_a_renewal_arrived() {
    for seen in ["rest", "mcp", "renewed"] {
        let app = common::spawn().await;
        let web = app.login("admin", "pw").await;
        let (client_id, (_, replaced)) = connected(&app, &web).await;
        let (access, refresh) = pair(&renew(&app, &client_id, &replaced).await);
        match seen {
            "rest" => assert_eq!(use_it(&app, &access).await, StatusCode::OK),
            "mcp" => assert_eq!(common::mcp::mcp_raw(&app, Some(&access), json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).await.status, StatusCode::OK),
            _ => drop(pair(&renew(&app, &client_id, &refresh).await)),
        }
        an_hour_later(&app).await;
        assert_eq!(renew(&app, &client_id, &replaced).await.json["error"], "invalid_grant", "{seen}");
        assert!(found_out(&app).await, "{seen}");
    }
}

/// 兩個人拿著同一把，先換的那個不出聲：另一個一換，它手上的就不能用了，一拿出來就被發現，整個登入結束。
/// Two hold the same token, and whoever renewed first keeps quiet: when the other one renews, what the first holds stops working, and once it is brought out it is found out
/// and the whole sign-in ends.
#[tokio::test]
async fn whoever_keeps_an_answer_that_counts_as_lost_is_found_out() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, copied)) = connected(&app, &web).await;
    let (quiet_access, quiet_refresh) = pair(&renew(&app, &client_id, &copied).await);
    an_hour_later(&app).await;
    let (access, _) = pair(&renew(&app, &client_id, &copied).await);
    assert_eq!(use_it(&app, &access).await, StatusCode::OK);
    assert_eq!(use_it(&app, &quiet_access).await, StatusCode::UNAUTHORIZED);
    assert!(!found_out(&app).await);
    assert_eq!(renew(&app, &client_id, &quiet_refresh).await.json["error"], "invalid_grant");
    assert_eq!((use_it(&app, &access).await, found_out(&app).await), (StatusCode::UNAUTHORIZED, true));
}

/// 有人抄走了換掉的那一把，每隔一陣子拿它來問，想讓登入一直留著：本人一用自己拿到的，它就什麼都要不到，過一陣子再出現就是外流。
/// Somebody copied the replaced token and asks with it every so often, to keep the sign-in open: once the owner uses what they were given it gets nothing, and turning up
/// again after a while it is a leak.
#[tokio::test]
async fn whoever_keeps_asking_with_a_copied_token_is_found_out() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, copied)) = connected(&app, &web).await;
    for _ in 0..3 {
        pair(&renew(&app, &client_id, &copied).await);
        an_hour_later(&app).await;
    }
    let (access, _) = pair(&renew(&app, &client_id, &copied).await);
    assert_eq!(use_it(&app, &access).await, StatusCode::OK);
    assert_eq!(renew(&app, &client_id, &copied).await.json["error"], "invalid_grant");
    assert_eq!((use_it(&app, &access).await, found_out(&app).await), (StatusCode::OK, false), "it may be a late retry of the owner's");
    an_hour_later(&app).await;
    assert_eq!(renew(&app, &client_id, &copied).await.json["error"], "invalid_grant");
    assert_eq!((use_it(&app, &access).await, found_out(&app).await), (StatusCode::UNAUTHORIZED, true));
}

/// 同一個人問得更勤，搶在本人用到之前：本人拿到的就不能用了，本人再拿它來換，整個登入就結束，抄走的那一邊也一起。
/// The same one asks more often still, before the owner gets to use theirs: what the owner was given stops working, and when they renew with it the whole sign-in ends, for
/// whoever holds the copy as well.
#[tokio::test]
async fn whoever_asks_before_the_owner_uses_theirs_is_found_out() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, copied)) = connected(&app, &web).await;
    pair(&renew(&app, &client_id, &copied).await);
    an_hour_later(&app).await;
    let (owners_access, owners_refresh) = pair(&renew(&app, &client_id, &copied).await);
    let (copys_access, copys_refresh) = pair(&renew(&app, &client_id, &copied).await);
    assert_eq!(use_it(&app, &owners_access).await, StatusCode::UNAUTHORIZED);
    assert_eq!(use_it(&app, &copys_access).await, StatusCode::OK);
    assert_eq!(renew(&app, &client_id, &owners_refresh).await.json["error"], "invalid_grant");
    assert_eq!((use_it(&app, &copys_access).await, found_out(&app).await), (StatusCode::UNAUTHORIZED, true));
    assert_eq!(renew(&app, &client_id, &copys_refresh).await.json["error"], "invalid_grant");
}

/// 同一個客戶端的兩個行程同時來換：兩邊都換到，而且是同一把，誰後存都一樣。/ Two processes of one client renew at the same moment: both get in, with the same token, whichever is stored last.
#[tokio::test]
async fn two_renewals_at_the_same_moment_get_the_same_token() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, refresh)) = connected(&app, &web).await;
    let (one, two) = tokio::join!(renew(&app, &client_id, &refresh), renew(&app, &client_id, &refresh));
    let (one, two) = (pair(&one), pair(&two));
    assert_eq!(one.1, two.1);
    for access in [&one.0, &two.0] {
        assert_eq!(use_it(&app, access).await, StatusCode::OK);
    }
    pair(&renew(&app, &client_id, &one.1).await);
}

/// 換掉的那一把手上還有的，就是它的登入：拿它登出，登入就結束，沒送到的那一組也一起。/ Whoever is left with the replaced token has that sign-in: signing out with it ends it, and what never arrived with it.
#[tokio::test]
async fn signing_out_after_a_lost_renewal_ends_the_sign_in() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, refresh)) = connected(&app, &web).await;
    let (lost, lost_refresh) = pair(&renew(&app, &client_id, &refresh).await);
    assert_eq!(form(&app, "/api/oauth/revoke", &[("token", &refresh), ("client_id", &client_id)], None).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/oauth/grants", Some(&web)).await.json, json!([]));
    assert_eq!(use_it(&app, &lost).await, StatusCode::UNAUTHORIZED);
    for token in [&refresh, &lost_refresh] {
        assert_eq!(renew(&app, &client_id, token).await.json["error"], "invalid_grant");
    }
}

/// 換到一半寫不進去：整個資料庫跟沒問過一樣，不管卡在哪一步（記下換掉的那一把、換上新的、清掉老舊的），第一次換是這樣，先前的回應當作丟了再換也是。寫得進去以後照常換。
/// A renewal that can't be written half-way: the whole database is as if nobody had asked, whichever step it stops at (noting the one replaced, putting the new one in its
/// place, clearing away the ancient ones), for a first exchange as for one whose earlier answer counts as lost. Once it can be written it goes as ever.
#[tokio::test]
async fn a_renewal_that_cannot_be_written_changes_nothing() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, refresh)) = connected(&app, &web).await;
    let db = &app.state.db.write;
    for situation in ["the first exchange", "after a loss"] {
        sqlx::query("INSERT INTO telepy_oauth_refresh_used (token_hash, grant_id, rotated_at) VALUES ('ancient', 1, '2020-01-01 00:00:00.000000')").execute(db).await.unwrap();
        let before = everything(&app).await;
        for step in ["INSERT ON telepy_oauth_refresh_used", "UPDATE ON telepy_oauth_grant", "DELETE ON telepy_oauth_refresh_used"] {
            sqlx::query(&format!("CREATE TRIGGER no_room BEFORE {step} BEGIN SELECT RAISE(ABORT, 'no room'); END")).execute(db).await.unwrap();
            assert_eq!(renew(&app, &client_id, &refresh).await.status, StatusCode::INTERNAL_SERVER_ERROR, "{situation}, {step}");
            sqlx::query("DROP TRIGGER no_room").execute(db).await.unwrap();
            assert_eq!(different(&before, &everything(&app).await), Vec::<String>::new(), "{situation}, {step}");
        }
        pair(&renew(&app, &client_id, &refresh).await);
        an_hour_later(&app).await;
    }
}

/// 來問的時候那一把還收，輪到它寫之前別人先換走了（也用了），或把它當作丟了：只是被拒。它問的時候沒有做錯什麼，不管別人那次是多久以前記下的，都不算外流。
/// The token was taken when it was asked with, and before its turn to write somebody else renewed with it (and used what they got), or made it one that counts as lost:
/// it is only refused. There was nothing wrong with asking, so it is no leak, however long ago the other one is noted to have been.
#[tokio::test]
async fn a_renewal_overtaken_while_it_waits_is_only_refused() {
    for void in [false, true] {
        let app = common::spawn().await;
        let web = app.login("admin", "pw").await;
        let (client_id, (access, refresh)) = connected(&app, &web).await;
        let db = &app.state.db;
        let mut writer = db.write.acquire().await.unwrap();
        let overtaken = async {
            wait::until("the renewal to wait for its turn", wait::LIMIT, || db.waiting_to_write() == 1).await;
            let then = telepy_server::util::db_time(chrono::Utc::now() - chrono::Duration::hours(1));
            let used = "INSERT INTO telepy_oauth_refresh_used (token_hash, grant_id, rotated_at, void) SELECT refresh_token_hash, id, ?, ? FROM telepy_oauth_grant";
            sqlx::query(used).bind(then).bind(void).execute(&mut *writer).await.unwrap();
            sqlx::query("UPDATE telepy_oauth_grant SET refresh_token_hash = 'somebody else has it'").execute(&mut *writer).await.unwrap();
            drop(writer);
        };
        let (r, ()) = tokio::join!(renew(&app, &client_id, &refresh), overtaken);
        assert_eq!(r.json["error"], "invalid_grant", "void {void}: {}", r.text);
        let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
        assert_eq!((grants.as_array().unwrap().len(), found_out(&app).await), (1, false), "void {void}: refused, and the sign-in lives on");
        // 之後還拿它來問，就照它現在的樣子：外流。/ Asked with again after that, it is what it is by now: a leak.
        assert_eq!(renew(&app, &client_id, &refresh).await.json["error"], "invalid_grant");
        assert_eq!((use_it(&app, &access).await, found_out(&app).await), (StatusCode::UNAUTHORIZED, true), "void {void}");
    }
}

/// refresh token 重複使用偵測：早就換掉的舊 token 再出現，馬上的只是被拒，grant 還在；
/// 過了寬限才出現 = 外流的 token，整個 grant 撤銷——目前那把 refresh token 與 access token 一起失效，不管是幾代以前的舊 token。日誌寫不進去也一樣：那一行就只在文字檔裡。
/// Refresh token reuse detection: a token rotated away for good that is seen again at once is only
/// refused and the grant lives on; seen after the grace it is a leaked token and the whole grant is revoked, the
/// current refresh and access tokens with it, however many rotations ago the old token was. So it is with a log that takes nothing: the
/// line is in the text file only.
#[tokio::test]
async fn a_rotated_refresh_token_used_again_later_revokes_the_grant() {
    for log_works in [true, false] {
        a_leaked_refresh_token_ends_its_grant(log_works).await;
    }
}

async fn a_leaked_refresh_token_ends_its_grant(log_works: bool) {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let (client_id, (_, first)) = connected(&app, &web).await;
    let (_, second) = pair(&renew(&app, &client_id, &first).await);
    let (access, third) = pair(&renew(&app, &client_id, &second).await);
    // 馬上重送舊的：被拒，但 grant 還在。/ An immediate replay of the old one: refused, and the grant lives on.
    assert_eq!(renew(&app, &client_id, &first).await.json["error"], "invalid_grant");
    assert!(mcp::resolve(&app.state, &access).await.is_ok());

    // 過了寬限（把紀錄的時間往回撥）：兩代以前的舊 token 再出現 → 整個 grant 撤銷。
    // Past the grace (the recorded times moved back): the token from two rotations ago shows up → the grant is revoked.
    sqlx::query("UPDATE telepy_oauth_refresh_used SET rotated_at = '2020-01-01 00:00:00.000000'").execute(&app.state.db.write).await.unwrap();
    if !log_works {
        sqlx::query("CREATE TRIGGER no_lines BEFORE INSERT ON telepy_gateway_event BEGIN SELECT RAISE(ROLLBACK, 'no room'); END").execute(&app.state.db.write).await.unwrap();
    }
    assert_eq!(renew(&app, &client_id, &first).await.json["error"], "invalid_grant");
    let r = renew(&app, &client_id, &third).await;
    assert_eq!(r.json["error"], "invalid_grant", "the current refresh token died with the grant: {}", r.text);
    assert!(mcp::resolve(&app.state, &access).await.is_err(), "and so did its access token");
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(grants, json!([]), "no longer a connected app");
    let ended = "(sign-in 1) of admin ended: a refresh token it had already replaced was used again, so someone else may hold it";
    let in_the_log = said(&app, "connected_app").await.iter().filter(|line| line.ends_with(ended)).count();
    let in_the_file = std::fs::read_to_string(&app.state.config.ssh_logs_path).unwrap().lines().filter(|line| line.ends_with(ended)).count();
    assert_eq!((in_the_log, in_the_file), (usize::from(log_works), 1));
}

#[tokio::test]
async fn confidential_clients_and_rfc7009_revocation() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let r = app.post("/api/oauth/register", None, json!({"client_name": "claude.ai", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "client_secret_post"})).await;
    let client_id = r.json["client_id"].as_str().unwrap().to_string();
    let secret = r.json["client_secret"].as_str().unwrap().to_string();

    let code = approve(&app, &web, &client_id, "tunnels:read", json!({})).await;
    // 缺 secret / 錯 secret → 401 invalid_client（code 不被消耗）。/ Missing or wrong secret → 401; the code survives.
    let r = exchange(&app, &client_id, &code).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["error"], "invalid_client");
    let r = form(&app, "/api/oauth/token", &[("grant_type", "authorization_code"), ("code", &code), ("code_verifier", VERIFIER)], Some((&client_id, "wrong"))).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Basic 認證可用（即使註冊時寫 client_secret_post）。/ Basic works too.
    let r = form(&app, "/api/oauth/token", &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", REDIRECT), ("code_verifier", VERIFIER)], Some((&client_id, &secret))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let access = r.json["access_token"].as_str().unwrap().to_string();
    let refresh = r.json["refresh_token"].as_str().unwrap().to_string();

    // RFC 7009：用 refresh token 撤銷整個 grant；未知 token 也回 200。/ Revocation by refresh token; unknown → 200.
    let r = form(&app, "/api/oauth/revoke", &[("token", "garbage"), ("client_id", &client_id), ("client_secret", &secret)], None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(mcp::resolve(&app.state, &access).await.is_ok());
    let r = form(&app, "/api/oauth/revoke", &[("token", &refresh), ("token_type_hint", "refresh_token"), ("client_id", &client_id), ("client_secret", &secret)], None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(mcp::resolve(&app.state, &access).await.is_err());
    let r = form(&app, "/api/oauth/revoke", &[("token", &refresh), ("client_id", &client_id)], None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "revocation authenticates the client");
}

#[tokio::test]
async fn cleanup_removes_unused_clients_and_dead_grants() {
    let app = common::spawn().await;
    let client_id = register_public(&app).await;
    sqlx::query("UPDATE telepy_oauth_client SET created_at = '2000-01-01 00:00:00.000000'").execute(&app.state.db.write).await.unwrap();
    assert_eq!(db::oauth::cleanup(&app.state.db).await.unwrap(), 1);
    assert!(db::oauth::client_by_id(&app.state.db, &client_id).await.unwrap().is_none());
}

#[tokio::test]
async fn the_join_scope_is_asked_for_by_name_and_only_makes_join_commands() {
    let app = common::spawn().await;
    let web = app.login("admin", "pw").await;
    let me = app.get("/api/auth/user/profile", Some(&web)).await.json["id"].as_i64().unwrap();
    let tunnel = db::tunnels::create(&app.state.db, db::tunnels::NewTunnel { user_id: me, host_friendly_name: "box-j", key: "ssh-ed25519 AAAA j", reverse_port: 31009, description: None }).await.unwrap();
    let client_id = register_public(&app).await;
    let ch = challenge(VERIFIER);
    let names = |v: &Value| v["scopes"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    // 不寫 scope = 預設那些，沒有 tunnels:join；點名了才出現，而且標成 opt_in（同意頁不預先勾）。
    // No scope = the defaults, without tunnels:join; named, it appears marked opt_in (not pre-ticked on the page).
    let r = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&client_id, &ch, ""))), Some(&web)).await;
    assert!(!names(&r.json).iter().any(|s| s == "tunnels:join"), "{}", r.text);
    let r = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&client_id, &ch, "tunnels:read tunnels:join"))), Some(&web)).await;
    assert_eq!(names(&r.json), vec!["tunnels:read", "tunnels:join"], "{}", r.text);
    assert_eq!((r.json["scopes"][0]["opt_in"].as_bool(), r.json["scopes"][1]["opt_in"].as_bool()), (Some(false), Some(true)), "{}", r.text);
    let meta = app.get("/.well-known/oauth-authorization-server", None).await;
    assert!(meta.json["scopes_supported"].as_array().unwrap().iter().any(|s| s == "tunnels:join"), "supported, just not by default: {}", meta.text);

    // 沒送勾選清單：要明說的不給。/ No selection sent: the opt-in scope is not given.
    let code = approve(&app, &web, &client_id, "tunnels:read tunnels:join", json!({})).await;
    assert_eq!(exchange(&app, &client_id, &code).await.json["scope"], "tunnels:read");

    // 勾了但沒再點名（舊的同意頁會把請求的全部勾起來）：不給。/ Ticked but not named again (an older consent page
    // pre-ticks everything requested): not given.
    let code = approve(&app, &web, &client_id, "tunnels:read tunnels:join", json!({"scopes": ["tunnels:read", "tunnels:join"]})).await;
    assert_eq!(exchange(&app, &client_id, &code).await.json["scope"], "tunnels:read");

    // 分享和刪除也是要明說才給的，而且同意頁會把它們標成危險（`danger`）：沒點名一樣不給；給了一個也不等於給了另一個。
    // Sharing and deleting are given by name only as well, and the consent page is told they are danger scopes: not named
    // again, not given; and being given one is not being given another.
    let everything = "tunnels:read tunnels:join tunnels:share tunnels:delete";
    let r = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&client_id, &ch, everything))), Some(&web)).await;
    let flags: Vec<(String, bool, bool)> = r.json["scopes"].as_array().unwrap().iter().map(|s| (s["name"].as_str().unwrap().to_string(), s["opt_in"].as_bool().unwrap(), s["danger"].as_bool().unwrap())).collect();
    let flag = |name: &str, opt_in, danger| (name.to_string(), opt_in, danger);
    assert_eq!(flags, [flag("tunnels:read", false, false), flag("tunnels:join", true, false), flag("tunnels:share", true, true), flag("tunnels:delete", true, true)], "{}", r.text);
    for (extra, given) in [
        (json!({}), "tunnels:read"),
        (json!({"scopes": ["tunnels:read", "tunnels:delete"]}), "tunnels:read"),
        (json!({"scopes": ["tunnels:read", "tunnels:join", "tunnels:delete"], "opt_in": ["tunnels:join"]}), "tunnels:read tunnels:join"),
        (json!({"scopes": ["tunnels:read", "tunnels:delete"], "opt_in": ["tunnels:delete"]}), "tunnels:read tunnels:delete"),
        (json!({"scopes": ["tunnels:read", "tunnels:share"]}), "tunnels:read"),
        (json!({"scopes": ["tunnels:read", "tunnels:share", "tunnels:delete"], "opt_in": ["tunnels:share"]}), "tunnels:read tunnels:share"),
    ] {
        let code = approve(&app, &web, &client_id, everything, extra.clone()).await;
        assert_eq!(exchange(&app, &client_id, &code).await.json["scope"], given, "{extra}");
    }

    // 勾了也點名了：能發 / 查 / 取消加入指令、能發自己通道的重新加入；其他管理寫入仍然不行。
    // Ticked and named: make / check / cancel join commands and rejoin its own tunnel; other management writes refused.
    let code = approve(&app, &web, &client_id, "tunnels:read tunnels:join", json!({"scopes": ["tunnels:read", "tunnels:join"], "opt_in": ["tunnels:join"]})).await;
    let r = exchange(&app, &client_id, &code).await;
    assert_eq!(r.json["scope"], "tunnels:read tunnels:join", "{}", r.text);
    let access = r.json["access_token"].as_str().unwrap().to_string();
    let t = app.post("/api/reverse/join", Some(&access), json!({"transport": "auto"})).await;
    assert_eq!(t.status, StatusCode::CREATED, "{}", t.text);
    let id = t.json["id"].as_str().unwrap().to_string();
    assert_eq!(app.get(&format!("/api/reverse/join/{id}"), Some(&access)).await.json["phase"], "waiting");
    assert_eq!(app.delete(&format!("/api/reverse/join/{id}"), Some(&access)).await.status, StatusCode::NO_CONTENT);
    let rj = app.post(&format!("/api/reverse/server/{}/rejoin", tunnel.id), Some(&access), json!({})).await;
    assert_eq!(rj.status, StatusCode::CREATED, "{}", rj.text);
    let w = app.post("/api/reverse/server/keys", Some(&access), json!({"host_friendly_name": "nope", "key": common::device_key("nope"), "reverse_port": 41009})).await;
    assert_eq!((w.status, w.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope")), "{}", w.text);

    // 沒勾：加入指令被拒，說出缺哪個 scope。/ Not ticked: join commands are refused, naming the missing scope.
    let code = approve(&app, &web, &client_id, "tunnels:read", json!({})).await;
    let read_only = exchange(&app, &client_id, &code).await.json["access_token"].as_str().unwrap().to_string();
    let r = app.post("/api/reverse/join", Some(&read_only), json!({"transport": "auto"})).await;
    assert_eq!((r.status, r.json["code"].as_str(), r.json["scope"].as_str()), (StatusCode::FORBIDDEN, Some("token_scope"), Some("tunnels:join")), "{}", r.text);
}

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

async fn set_code_sign_in(app: &TestApp, on: bool) {
    db::settings::save(&app.state.db, vec![("signin_device_code", db::settings::SettingValue::Bool(on))], None).await.unwrap().unwrap();
}

/// `telepy login` 用代碼登入時註冊的 client。/ The client `telepy login` registers to sign in with a code.
async fn register_device(app: &TestApp, host: &str) -> String {
    let r = app
        .post("/api/oauth/register", None, json!({"client_name": format!("telepy CLI ({host})"), "grant_types": [DEVICE_GRANT, "refresh_token"], "token_endpoint_auth_method": "none", "response_types": []}))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json["redirect_uris"], json!([]));
    r.json["client_id"].as_str().unwrap().to_string()
}

async fn start_device(app: &TestApp, client_id: &str, scope: &str) -> (String, String) {
    let r = form(app, "/api/oauth/device_authorization", &[("client_id", client_id), ("scope", scope)], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    (r.json["device_code"].as_str().unwrap().to_string(), r.json["user_code"].as_str().unwrap().to_string())
}

async fn poll_device(app: &TestApp, client_id: &str, device_code: &str) -> Resp {
    // 每次都等滿間隔，`slow_down` 加長的也算進去（時鐘撥過去，不真的等）。/ Always wait out the interval, a
    // `slow_down`'s longer one included (by moving the clock, not sleeping).
    app.state.tokens.device.skip(std::time::Duration::from_secs(30));
    form(app, "/api/oauth/token", &[("grant_type", DEVICE_GRANT), ("device_code", device_code), ("client_id", client_id)], None).await
}

#[tokio::test]
async fn signing_in_with_a_code_is_off_by_default_and_only_for_the_cli() {
    let app = common::spawn().await;
    // 關著：metadata 不公告，開始也被拒。/ Off: not advertised, and starting is refused.
    let meta = app.get("/.well-known/oauth-authorization-server", None).await.json;
    assert!(meta.get("device_authorization_endpoint").is_none(), "{meta}");
    let device = register_device(&app, "build-box").await;
    let r = form(&app, "/api/oauth/device_authorization", &[("client_id", &device)], None).await;
    assert_eq!((r.status, r.json["error"].as_str()), (StatusCode::BAD_REQUEST, Some("unauthorized_client")), "{}", r.text);

    set_code_sign_in(&app, true).await;
    let meta = app.get("/.well-known/oauth-authorization-server", None).await.json;
    assert_eq!(meta["device_authorization_endpoint"].as_str().unwrap(), format!("{}/api/oauth/device_authorization", meta["issuer"].as_str().unwrap()));
    assert!(meta["grant_types_supported"].as_array().unwrap().iter().any(|g| g == DEVICE_GRANT), "{meta}");

    // 註冊：只有 CLI 的名稱、沒有 redirect URI、公開、不混授權碼。/ Registration: the CLI's name, no redirect, public, no mixing.
    for (body, what) in [
        (json!({"client_name": "Claude Code", "grant_types": [DEVICE_GRANT], "token_endpoint_auth_method": "none"}), "another app's name"),
        (json!({"client_name": "telepy CLI (x)", "grant_types": [DEVICE_GRANT], "redirect_uris": ["http://127.0.0.1/callback"], "token_endpoint_auth_method": "none"}), "redirect URIs"),
        (json!({"client_name": "telepy CLI (x)", "grant_types": [DEVICE_GRANT, "authorization_code"], "redirect_uris": ["http://127.0.0.1/callback"], "token_endpoint_auth_method": "none"}), "both flows"),
        (json!({"client_name": "telepy CLI (x)", "grant_types": [DEVICE_GRANT]}), "a confidential client"),
        (json!({"client_name": "telepy CLI (x)", "grant_types": ["password"], "token_endpoint_auth_method": "none"}), "an unknown grant"),
    ] {
        let r = app.post("/api/oauth/register", None, body).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{what}: {}", r.text);
    }

    // 一般的 client（CLI 的瀏覽器登入也一樣）不能用代碼；不認得的 client = 401。
    // Ordinary clients (the CLI's browser sign-in included) can't use a code; an unknown client = 401.
    let loopback = register_named(&app, "telepy CLI (mac)").await;
    let r = form(&app, "/api/oauth/device_authorization", &[("client_id", &loopback)], None).await;
    assert_eq!(r.json["error"], "unauthorized_client", "{}", r.text);
    let r = form(&app, "/api/oauth/device_authorization", &[("client_id", "nope")], None).await;
    assert_eq!((r.status, r.json["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("invalid_client")), "{}", r.text);
    let r = form(&app, "/api/oauth/device_authorization", &[("client_id", &device), ("scope", "root:all")], None).await;
    assert_eq!(r.json["error"], "invalid_scope", "{}", r.text);

    // 分享不給用代碼的登入：要求時就說要怎麼辦；核准的人自己加也加不進去。瀏覽器登入照舊可以要。
    // Sharing is not for a sign-in with a code: asking for it says what to do instead, and the person approving can't add
    // it either. The browser sign-in may still ask.
    let r = form(&app, "/api/oauth/device_authorization", &[("client_id", &device), ("scope", "tunnels:read tunnels:share")], None).await;
    assert_eq!((r.status, r.json["error"].as_str(), r.json["scope"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_scope"), Some("tunnels:share")), "{}", r.text);
    assert!(r.json["error_description"].as_str().unwrap().contains("telepy login --no-device"), "{}", r.text);
    assert!(meta["scopes_supported"].as_array().unwrap().iter().any(|s| s == "tunnels:share"), "{meta}");
    let web = app.login("admin", "pw").await;
    let (device_code, user_code) = start_device(&app, &device, "tunnels:read").await;
    let found = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": user_code})).await;
    let more = ["tunnels:read", "tunnels:share"];
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": found.json["request_id"], "user_code": user_code, "approve": true, "scopes": more, "opt_in": more})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(poll_device(&app, &device, &device_code).await.json["scope"], "tunnels:read");

    // 開始：給人打的代碼、輪詢的間隔；沒有帶代碼的連結。/ Starting: the code to type, the interval; no link carrying the code.
    let r = form(&app, "/api/oauth/device_authorization", &[("client_id", &device), ("scope", "tunnels:read")], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.json["verification_uri"].as_str().unwrap().ends_with("/oauth/device"), "{}", r.text);
    assert!(r.json.get("verification_uri_complete").is_none(), "{}", r.text);
    assert_eq!((r.json["expires_in"].as_u64(), r.json["interval"].as_u64()), (Some(600), Some(5)));
    let user_code = r.json["user_code"].as_str().unwrap();
    assert!(oauth::device::normalize_user_code(user_code).is_some() && user_code.len() == 9, "{user_code}");
    assert!(r.json["device_code"].as_str().unwrap().starts_with("tpdc_"));

    // 用授權碼流程的 client 來輪詢：不行。/ Polling as a redirect client: refused.
    let r = poll_device(&app, &loopback, r.json["device_code"].as_str().unwrap()).await;
    assert_eq!(r.json["error"], "unauthorized_client", "{}", r.text);
}

#[tokio::test]
async fn a_code_sign_in_is_approved_on_the_web_and_redeemed_once() {
    let app = common::spawn().await;
    set_code_sign_in(&app, true).await;
    let web = app.login("admin", "pw").await;
    let device = register_device(&app, "build-box").await;
    let (device_code, user_code) = start_device(&app, &device, "tunnels:read tunnels:join").await;

    // 太早問：slow_down；等滿間隔：還沒核可。/ Too soon: slow_down; after the interval: pending.
    let r = form(&app, "/api/oauth/token", &[("grant_type", DEVICE_GRANT), ("device_code", &device_code), ("client_id", &device)], None).await;
    assert_eq!(r.json["error"], "slow_down", "{}", r.text);
    assert_eq!(poll_device(&app, &device, &device_code).await.json["error"], "authorization_pending");

    // 核可頁：打錯代碼 = 404；打對（大小寫、空白都行）= 要顯示的。/ The page: a wrong code = 404; the right one, typed loosely.
    let wrong = if user_code == "BCDF-GHJK" { "BCDF-GHJL" } else { "BCDF-GHJK" };
    let r = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": wrong})).await;
    assert_eq!((r.status, r.json["error"].as_str()), (StatusCode::NOT_FOUND, Some("invalid_code")), "{}", r.text);
    let r = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": user_code.to_lowercase().replace('-', " ")})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let info = r.json;
    assert_eq!(info["user_code"], user_code);
    assert_eq!(info["client"]["client_name"], "telepy CLI (build-box)");
    assert_eq!(info["cli"]["host"], "build-box");
    assert_eq!(info["scopes"].as_array().unwrap().iter().map(|s| (s["name"].as_str().unwrap(), s["opt_in"].as_bool().unwrap())).collect::<Vec<_>>(), vec![("tunnels:read", false), ("tunnels:join", true)]);
    for k in ["requested_at", "expires_at", "from", "you", "same_address"] {
        assert!(info["device"].get(k).is_some(), "{k}: {info}");
    }
    assert!(info.get("existing").is_none(), "a code sign-in never offers to replace: {info}");
    let request_id = info["request_id"].as_str().unwrap().to_string();

    // 漏了 approve：不當成拒絕。/ A missing approve is not a denial.
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": request_id, "user_code": user_code})).await;
    assert_eq!((r.status, r.json["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{}", r.text);
    // 決定要帶回查到的 request_id。/ The decision must carry the request_id back.
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": "forged", "user_code": user_code, "approve": true})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);
    // 勾了 tunnels:join 卻沒再點名：不給（跟同意頁同一條規則）。/ Ticked but not named again: not given (the consent rule).
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": request_id, "user_code": user_code, "approve": true, "scopes": ["tunnels:read", "tunnels:join"], "tunnel_ids": null})).await;
    assert_eq!((r.status, r.json["status"].as_str()), (StatusCode::OK, Some("approved")), "{}", r.text);
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": request_id, "user_code": user_code, "approve": false})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "decided once: {}", r.text);

    // CLI 拿到 token，只有一次。/ The CLI gets its token, once.
    let r = poll_device(&app, &device, &device_code).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.json["scope"], "tunnels:read");
    let access = r.json["access_token"].as_str().unwrap().to_string();
    let refresh = r.json["refresh_token"].as_str().unwrap().to_string();
    assert!(mcp::resolve(&app.state, &access).await.is_ok());
    assert_eq!(poll_device(&app, &device, &device_code).await.json["error"], "expired_token");
    // 換發照常。/ Refreshing works as usual.
    let r = form(&app, "/api/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &device)], None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);

    // 它是 CLI 登入（標籤、上限）……/ It is a CLI sign-in for labels and the cap…
    let grants = app.get("/api/oauth/grants", Some(&web)).await.json;
    assert_eq!(kinds(&grants), (1, 0), "{grants}");
    assert_eq!(grants[0]["device"], true, "marked as signed in with a code: {grants}");
    // ……但不能管理帳號；瀏覽器登入的 CLI 可以。/ …but may not manage accounts; a browser sign-in may.
    let r = app.get("/api/user/users", Some(&access)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("cli_sign_in_required")), "{}", r.text);
    let (_, browser_cli) = cli_login(&app, &web, "mac", json!({})).await;
    assert_eq!(app.get("/api/user/users", Some(&browser_cli)).await.status, StatusCode::OK);

    // 瀏覽器在「同名」的電腦登入：不把代碼登入當成同一台、也不取代它（名稱誰都能填）。
    // A browser sign-in from a computer with the same name: the code sign-in is not "the same computer", nor replaced.
    let same_name = register_named(&app, "telepy CLI (build-box)").await;
    let ch = challenge(VERIFIER);
    let info = app.get(&format!("/api/oauth/authorize?{}", query(&authorize_params(&same_name, &ch, "tunnels:read"))), Some(&web)).await.json;
    assert_eq!(info["existing"], json!([]), "{info}");
    let code = approve(&app, &web, &same_name, "tunnels:read", json!({"replace": true})).await;
    assert_eq!(exchange(&app, &same_name, &code).await.status, StatusCode::OK);
    assert!(mcp::resolve(&app.state, &access).await.is_ok(), "the code sign-in is still there");
}

#[tokio::test]
async fn a_denied_or_switched_off_code_sign_in_gives_nothing() {
    let app = common::spawn().await;
    set_code_sign_in(&app, true).await;
    let web = app.login("admin", "pw").await;
    let device = register_device(&app, "build-box").await;

    // 拒絕：CLI 聽到一次，之後就是過期。/ Denied: the CLI hears it once, then it is expired.
    let (device_code, user_code) = start_device(&app, &device, "tunnels:read").await;
    let request_id = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": user_code})).await.json["request_id"].as_str().unwrap().to_string();
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": request_id, "user_code": user_code, "approve": false})).await;
    assert_eq!(r.json["status"], "denied", "{}", r.text);
    assert_eq!(poll_device(&app, &device, &device_code).await.json["error"], "access_denied");
    assert_eq!(poll_device(&app, &device, &device_code).await.json["error"], "expired_token");

    // 別人後來查了同一個代碼：先查的那份 request_id 就不能用。/ Someone else looked the code up later: the earlier handle is void.
    app.create_user("bob", "pw-bob-123456").await;
    let bob = app.login("bob", "pw-bob-123456").await;
    let (device_code, user_code) = start_device(&app, &device, "tunnels:read").await;
    let mine = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": user_code})).await.json["request_id"].as_str().unwrap().to_string();
    assert_eq!(app.post("/api/oauth/device/lookup", Some(&bob), json!({"user_code": user_code})).await.status, StatusCode::OK);
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": mine, "user_code": user_code, "approve": true})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.text);

    // 進行到一半關掉站台設定：輪詢與網頁都停。/ Turned off half way: polling and the page both stop.
    let mine = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": user_code})).await.json["request_id"].as_str().unwrap().to_string();
    let r = app.post("/api/oauth/device/decide", Some(&web), json!({"request_id": mine, "user_code": user_code, "approve": true})).await;
    assert_eq!(r.json["status"], "approved", "{}", r.text);
    set_code_sign_in(&app, false).await;
    assert_eq!(poll_device(&app, &device, &device_code).await.json["error"], "unauthorized_client");
    let r = app.post("/api/oauth/device/lookup", Some(&web), json!({"user_code": user_code})).await;
    assert_eq!(r.json["error"], "unauthorized_client", "{}", r.text);
}
