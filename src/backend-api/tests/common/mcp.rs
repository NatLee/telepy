//! 測試共用：在同意頁核可一個 app，拿它的 access token，呼叫 `/mcp`。
//! Shared by the tests: approve an app on the consent page, take its access token, call `/mcp`.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{Resp, TestApp};

const REDIRECT: &str = "http://localhost:33418/callback";
const VERIFIER: &str = "verifier-verifier-verifier-verifier-verifier-0123";

pub async fn oauth_token(app: &TestApp, web: &str, scope: &str, tunnel_ids: Value) -> (String, i64) {
    oauth_token_picking(app, web, scope, tunnel_ids, &[]).await
}

/// 同上，同意時把 `scope` 裡的每一個都勾上，並把 `opt_in` 裡要明說才給的那幾個再點名一次（同意頁上自己勾的那一下）。
/// The same, ticking every scope of `scope` when approving and naming the ask-by-name ones in `opt_in` once more (the
/// tick a person makes on the consent page).
pub async fn oauth_token_picking(app: &TestApp, web: &str, scope: &str, tunnel_ids: Value, opt_in: &[&str]) -> (String, i64) {
    let r = app.post("/api/oauth/register", None, json!({"client_name": "Test Agent", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none"})).await;
    let client_id = r.json["client_id"].as_str().unwrap().to_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let r = app
        .post(
            "/api/oauth/authorize",
            Some(web),
            if opt_in.is_empty() {
                json!({"response_type": "code", "client_id": client_id, "redirect_uri": REDIRECT, "code_challenge": challenge, "code_challenge_method": "S256", "scope": scope, "approve": true, "tunnel_ids": tunnel_ids})
            } else {
                json!({"response_type": "code", "client_id": client_id, "redirect_uri": REDIRECT, "code_challenge": challenge, "code_challenge_method": "S256", "scope": scope, "approve": true, "tunnel_ids": tunnel_ids, "scopes": scope.split_whitespace().collect::<Vec<_>>(), "opt_in": opt_in})
            },
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let to = url::Url::parse(r.json["redirect_to"].as_str().unwrap()).unwrap();
    let code = to.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned();
    let form = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([("grant_type", "authorization_code"), ("code", code.as_str()), ("client_id", client_id.as_str()), ("code_verifier", VERIFIER), ("redirect_uri", REDIRECT)])
        .finish();
    let req = Request::post("/api/oauth/token").header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(form)).unwrap();
    let r = app.send(req).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let access = r.json["access_token"].as_str().unwrap().to_string();
    let claims = app.state.jwt.verify_mcp(&access).unwrap();
    (access, claims.grant_id)
}

pub async fn mcp_raw(app: &TestApp, token: Option<&str>, body: Value) -> Resp {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "telepy.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18");
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    app.send(req.body(Body::from(body.to_string())).unwrap()).await
}

/// tools/call → (isError, structuredContent 或文字內容)。/ Call a tool; returns (is_error, structured or text).
pub async fn call(app: &TestApp, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let r = mcp_raw(app, Some(token), json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": tool, "arguments": args}})).await;
    assert_eq!(r.status, StatusCode::OK, "{tool}: {}", r.text);
    let result = &r.json["result"];
    assert!(result.is_object(), "{tool}: {}", r.text);
    let is_error = result["isError"].as_bool().unwrap_or(false);
    let value = if result["structuredContent"].is_object() { result["structuredContent"].clone() } else { result["content"][0]["text"].clone() };
    (is_error, value)
}
