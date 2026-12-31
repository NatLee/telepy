//! OAuth 2.1 授權伺服器端點（MCP 連接器用；邏輯見 `oauth/mod.rs`）：
//! - `GET /.well-known/oauth-authorization-server`（RFC 8414）、`GET /.well-known/oauth-protected-resource[/mcp]`（RFC 9728）
//! - `POST /api/oauth/register`（RFC 7591 動態註冊，公開）
//! - `GET|POST /api/oauth/authorize`（前端同意頁用；要網頁登入）：GET 驗證請求並回顯示資料，POST 核可/拒絕 → `{redirect_to}`
//! - `GET /api/oauth/authorize/preview`（公開）：登入前的 OAuth 登入頁要顯示「誰在要求、要什麼、取消回哪裡」，不含帳號資料
//! - `POST /api/oauth/token`（authorization_code + PKCE S256、refresh_token 輪替）、`POST /api/oauth/revoke`（RFC 7009）
//! - `GET /api/oauth/grants`、`GET|DELETE /api/oauth/grants/{id}`：Connected apps（列出 / 詳細 / 撤銷）
//!
//! 錯誤形狀依 OAuth 規格：`{"error": "<code>", "error_description": "..."}`。
//! OAuth 2.1 authorization-server endpoints; errors use the OAuth `{error, error_description}` shape.

use crate::util::TimeMath;
use crate::util::JsonAt;
use std::collections::{BTreeSet, HashMap};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use super::AppJson;
use crate::access_change::{Actor, Doer, Via};
use crate::auth::jwt::McpAccess;
use crate::auth::AuthUser;
use crate::db::{self, oauth::Client};
use crate::error::{ApiError, ApiResult};
use crate::gateway::event_log::Lines;
use crate::oauth::{self, SCOPES};
use crate::permissions;
use crate::state::AppState;
use crate::tokens::OAuthCode;
use crate::util::{db_time, db_to_iso, listed, opt_db_to_iso, uuid_hex};
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(authorization_server_metadata))
        .routes(routes!(protected_resource_metadata))
        .routes(routes!(protected_resource_metadata_mcp))
        .routes(routes!(register))
        .routes(routes!(authorize_info, authorize_decide))
        .routes(routes!(authorize_preview))
        .routes(routes!(token))
        .routes(routes!(device_authorization))
        .routes(routes!(device_lookup))
        .routes(routes!(device_decide))
        .routes(routes!(revoke))
        .routes(routes!(list_grants))
        .routes(routes!(list_grants_for_user))
        .routes(routes!(grant_details, revoke_grant))
}

fn oauth_error(status: StatusCode, error: &str, description: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": error, "error_description": description.into() }))
}

fn issuer(state: &AppState, headers: &HeaderMap) -> String {
    oauth::issuer(state.config.public_base().as_deref(), headers)
}

// ---------------------------------------------------------------- discovery

#[utoipa::path(get, path = "/.well-known/oauth-authorization-server", tag = "OAuth", responses((status = 200, description = "RFC 8414 authorization server metadata", body = super::schemas::OAuthServerMetadata)))]
async fn authorization_server_metadata(State(state): State<AppState>, headers: HeaderMap) -> Json<Value> {
    Json(oauth::authorization_server_metadata(&issuer(&state, &headers), device_enabled(&state).await))
}

/// 站台設定「用代碼登入 CLI」開著嗎。讀不到設定是暫時的：呼叫的地方回可以重試的錯誤，不能說成「關了」（CLI 聽到
/// 關了就不再輪詢）。/ Whether code sign-in is on. An unreadable setting is temporary: callers answer with a retryable
/// error, never "turned off" (the CLI stops polling on that).
async fn device_setting(state: &AppState) -> sqlx::Result<bool> {
    db::settings::get_solo(&state.db).await.map(|s| s.signin_device_code)
}

/// metadata 用：讀不到就不公告。/ For the metadata: unreadable = not advertised.
async fn device_enabled(state: &AppState) -> bool {
    device_setting(state).await.unwrap_or(false)
}

/// 端點用：關著 = `unauthorized_client`，讀不到 = 503 `temporarily_unavailable`。/ For the endpoints: off =
/// `unauthorized_client`, unreadable = 503 `temporarily_unavailable`.
async fn device_refusal(state: &AppState) -> Option<(StatusCode, &'static str, &'static str)> {
    match device_setting(state).await {
        Ok(true) => None,
        Ok(false) => Some((StatusCode::BAD_REQUEST, "unauthorized_client", DEVICE_OFF)),
        Err(e) => {
            tracing::warn!(error = %e, "could not read the code sign-in setting");
            Some((StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "The server could not check its settings; try again shortly"))
        }
    }
}

const DEVICE_OFF: &str = "Signing in with a code is turned off on this server (an admin can turn it on in Site settings → Sign-in)";

#[utoipa::path(get, path = "/.well-known/oauth-protected-resource", tag = "OAuth", responses((status = 200, description = "RFC 9728 metadata of the MCP endpoint", body = super::schemas::ProtectedResourceMetadata)))]
async fn protected_resource_metadata(State(state): State<AppState>, headers: HeaderMap) -> Json<Value> {
    Json(oauth::protected_resource_metadata(&issuer(&state, &headers)))
}

/// RFC 9728 §3.1：resource 有路徑時，metadata 位於 `/.well-known/oauth-protected-resource<path>`。
#[utoipa::path(get, path = "/.well-known/oauth-protected-resource/mcp", tag = "OAuth", responses((status = 200, description = "RFC 9728 metadata of the MCP endpoint (path-specific form)", body = super::schemas::ProtectedResourceMetadata)))]
async fn protected_resource_metadata_mcp(State(state): State<AppState>, headers: HeaderMap) -> Json<Value> {
    Json(oauth::protected_resource_metadata(&issuer(&state, &headers)))
}

// ---------------------------------------------------------------- dynamic client registration

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RegistrationRequest {
    redirect_uris: Option<Vec<String>>,
    client_name: Option<String>,
    token_endpoint_auth_method: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
    scope: Option<String>,
    client_uri: Option<String>,
    logo_uri: Option<String>,
}

fn optional_https_uri(v: Option<String>, field: &str) -> Result<Option<String>, ApiError> {
    let Some(v) = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else { return Ok(None) };
    let ok = v.len() <= oauth::MAX_URI_LEN && url::Url::parse(&v).map(|u| matches!(u.scheme(), "https" | "http")).unwrap_or(false);
    if !ok {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", format!("{field} must be an http(s) URL")));
    }
    Ok(Some(v))
}

#[utoipa::path(post, path = "/api/oauth/register", tag = "OAuth", request_body = super::schemas::ClientRegistrationRequest, responses((status = 201, body = super::schemas::ClientRegistrationResponse), (status = 400, description = "invalid_redirect_uri / invalid_client_metadata", body = super::schemas::OAuthErrorBody)))]
async fn register(State(state): State<AppState>, meta: crate::client_ip::ClientMeta, AppJson(req): AppJson<RegistrationRequest>) -> ApiResult<(StatusCode, Json<Value>)> {
    // 註冊不必登入，所以按來源位址限量（查不到位址的算同一個來源，不能因此不受限）。
    // Registration needs no sign-in, so it is limited per source address (callers without a known address share one).
    let source = meta.ip.clone().unwrap_or_else(|| "unknown".to_string());
    if state.tokens.count_oauth_registration(&source) > oauth::REGISTRATIONS_PER_HOUR {
        tracing::warn!(%source, "OAuth client registration refused: too many from this address in the last hour");
        return Err(oauth_error(StatusCode::TOO_MANY_REQUESTS, "invalid_client_metadata", "too many client registrations from this address; try again in an hour"));
    }
    let redirect_uris = req.redirect_uris.unwrap_or_default();
    // 只做 device flow 的 client（`telepy login` 用代碼登入）：沒有 redirect URI、公開、名稱是 CLI 的（下面的名稱檢查）。
    // A device-only client (`telepy login` with a code): no redirect URIs, public, the CLI's name (the name check below).
    let grant_types = req.grant_types.unwrap_or_else(|| vec!["authorization_code".into(), "refresh_token".into()]);
    let device = grant_types.iter().any(|g| g == oauth::device::GRANT_TYPE);
    if grant_types.is_empty() || grant_types.iter().any(|g| !matches!(g.as_str(), "authorization_code" | "refresh_token" | oauth::device::GRANT_TYPE)) {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "grant_types may only contain authorization_code, refresh_token and urn:ietf:params:oauth:grant-type:device_code"));
    }
    if device && grant_types.iter().any(|g| g == "authorization_code") {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "a client signs in either with a redirect (authorization_code) or with a code (device_code), not both"));
    }
    if device && !redirect_uris.is_empty() {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "a device client has no redirect URIs"));
    }
    if !device && redirect_uris.is_empty() {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "redirect_uris is required"));
    }
    if redirect_uris.len() > oauth::MAX_REDIRECT_URIS {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", format!("at most {} redirect URIs", oauth::MAX_REDIRECT_URIS)));
    }
    if redirect_uris.iter().map(String::len).sum::<usize>() > oauth::MAX_REDIRECT_BYTES {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", format!("redirect URIs are limited to {} bytes in total", oauth::MAX_REDIRECT_BYTES)));
    }
    for uri in &redirect_uris {
        oauth::validate_redirect_uri(uri).map_err(|e| oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", e))?;
    }
    // RFC 7591 §2：沒指定時預設 client_secret_basic；MCP 的原生客戶端會明確送 "none"。
    let method = req.token_endpoint_auth_method.unwrap_or_else(|| "client_secret_basic".to_string());
    if !matches!(method.as_str(), "none" | "client_secret_post" | "client_secret_basic") {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", format!("unsupported token_endpoint_auth_method: {method}")));
    }
    if device && method != "none" {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "a device client is public (token_endpoint_auth_method none)"));
    }
    let response_types = req.response_types.unwrap_or_else(|| if device { Vec::new() } else { vec!["code".into()] });
    if response_types.iter().any(|r| r != "code") {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "response_types may only contain code"));
    }
    if let Some(scope) = req.scope.as_deref() {
        oauth::parse_scope(Some(scope)).map_err(|s| oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", format!("unsupported scope: {s}")))?;
    }
    let client_uri = optional_https_uri(req.client_uri, "client_uri")?;
    let logo_uri = optional_https_uri(req.logo_uri, "logo_uri")?;
    let name: String = req.client_name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "MCP client".to_string());
    let name: String = name.chars().take(oauth::MAX_CLIENT_NAME_LEN).collect();
    // 同意頁會把 CLI 的名稱換成第一方的說法：這個名稱只給回呼到本機的 client。
    // The consent page uses first-party wording for the CLI's name: it is only for clients that return to this computer.
    if let Some(problem) = oauth::client_name_problem(&name, &redirect_uris, device) {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", problem));
    }
    // 滿了：先刪最舊的、從沒換到 token 的 client 騰位置，而不是誰都不能再註冊——不然塞滿一次，所有人的 `telepy login`
    // 與新的 MCP 連線就要等到清理（一天）才恢復。全部都有 grant 才拒絕。
    // Full: make room by dropping the oldest clients that never got a token instead of refusing everyone — otherwise
    // one flood would stop every `telepy login` and new MCP connection until the daily cleanup. Refuse only when
    // every client holds a grant.
    let count = db::oauth::client_count(&state.db).await?;
    if count >= oauth::MAX_CLIENTS {
        let freed = db::oauth::evict_unused_clients(&state.db, count.saturating_sub(oauth::MAX_CLIENTS).saturating_add(1)).await?;
        tracing::warn!(count, freed, "OAuth client table is full; dropped the oldest never-used registrations");
        if freed == 0 {
            return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "too many registered clients; try again later"));
        }
    }

    let client_id = uuid_hex();
    let secret = (method != "none").then(|| oauth::random_token("tpcs_"));
    let secret_hash = secret.as_deref().map(oauth::hash_token);
    let client = db::oauth::client_create(
        &state.db,
        db::oauth::NewClient {
            client_id: &client_id,
            client_secret_hash: secret_hash.as_deref(),
            client_name: &name,
            redirect_uris: &redirect_uris,
            token_endpoint_auth_method: &method,
            client_uri: client_uri.as_deref(),
            logo_uri: logo_uri.as_deref(),
            device,
        },
    )
    .await?;
    tracing::info!(client_id = %client.client_id, client_name = %client.client_name, method = %method, "OAuth client registered");
    let mut body = json!({
        "client_id": client.client_id,
        "client_id_issued_at": chrono::Utc::now().timestamp(),
        "client_name": client.client_name,
        "redirect_uris": redirect_uris,
        "grant_types": grant_types,
        "response_types": response_types,
        "token_endpoint_auth_method": method,
    });
    if let Some(secret) = secret {
        body.put("client_secret", json!(secret));
        body.put("client_secret_expires_at", json!(0));
    }
    if let Some(u) = client.client_uri {
        body.put("client_uri", json!(u));
    }
    if let Some(u) = client.logo_uri {
        body.put("logo_uri", json!(u));
    }
    Ok((StatusCode::CREATED, Json(body)))
}

// ---------------------------------------------------------------- authorization (consent page)

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AuthorizeParams {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    scope: Option<String>,
    state: Option<String>,
    resource: Option<String>,
}

struct ValidAuthorize {
    client: Client,
    redirect_uri: String,
    code_challenge: String,
    scopes: Vec<String>,
    state: Option<String>,
    resource: String,
}

fn redirect_with(uri: &str, params: &[(&str, &str)], state: Option<&str>, issuer: &str) -> String {
    let mut all: Vec<(&str, &str)> = params.to_vec();
    if let Some(s) = state {
        all.push(("state", s));
    }
    all.push(("iss", issuer));
    oauth::append_query(uri, &all)
}

/// client / redirect_uri 有問題時不能導回去（RFC 6749 §4.1.2.1），其餘錯誤附上 `redirect_to`，前端顯示後讓使用者回 app。
/// Client and redirect URI errors are shown without redirecting; other errors carry a `redirect_to`.
async fn validate_authorize(state: &AppState, issuer: &str, p: &AuthorizeParams) -> Result<ValidAuthorize, ApiError> {
    let client_id = p.client_id.as_deref().filter(|c| !c.is_empty()).ok_or_else(|| oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "client_id is required"))?;
    let client = db::oauth::client_by_id(&state.db, client_id)
        .await?
        .ok_or_else(|| oauth_error(StatusCode::BAD_REQUEST, "invalid_client", "Unknown client_id. Remove the connector and add it again."))?;
    let registered = client.redirect_uri_list();
    let redirect_uri = match p.redirect_uri.as_deref().filter(|u| !u.is_empty()) {
        Some(u) if oauth::redirect_matches(&registered, u) => u.to_string(),
        Some(_) => return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "redirect_uri is not registered for this client")),
        None => match registered.as_slice() {
            [only] => only.clone(),
            _ => return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "redirect_uri is required")),
        },
    };
    let st = p.state.as_deref();
    let fail = |error: &str, description: &str| {
        let to = redirect_with(&redirect_uri, &[("error", error), ("error_description", description)], st, issuer);
        ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": error, "error_description": description, "redirect_to": to }))
    };
    if p.response_type.as_deref() != Some("code") {
        return Err(fail("unsupported_response_type", "response_type must be code"));
    }
    let challenge = p.code_challenge.as_deref().unwrap_or("");
    if challenge.is_empty() {
        return Err(fail("invalid_request", "code_challenge is required (PKCE)"));
    }
    if p.code_challenge_method.as_deref() != Some("S256") {
        return Err(fail("invalid_request", "code_challenge_method must be S256"));
    }
    if !oauth::valid_code_verifier(challenge) {
        return Err(fail("invalid_request", "code_challenge is malformed"));
    }
    let scopes = oauth::parse_scope(p.scope.as_deref()).map_err(|s| fail("invalid_scope", &format!("unsupported scope: {s}")))?;
    let resource = match p.resource.as_deref().filter(|r| !r.is_empty()) {
        Some(r) if oauth::resource_is_ours(r) => r.to_string(),
        Some(_) => return Err(fail("invalid_target", "resource must be this server's MCP endpoint")),
        None => oauth::resource_url(issuer),
    };
    Ok(ValidAuthorize { client, redirect_uri, code_challenge: challenge.to_string(), scopes, state: p.state.clone(), resource })
}

fn scope_json(scopes: &[String]) -> Vec<Value> {
    SCOPES
        .iter()
        .filter(|(n, _)| scopes.iter().any(|s| s == n))
        .map(|(n, d)| json!({ "name": n, "description": d, "opt_in": oauth::is_opt_in_scope(n), "danger": oauth::is_danger_scope(n) }))
        .collect()
}

fn redirect_host(uri: &str) -> String {
    url::Url::parse(uri)
        .map(|u| match u.host_str() {
            Some(h) => match u.port() {
                Some(p) => format!("{h}:{p}"),
                None => h.to_string(),
            },
            None => format!("{}:", u.scheme()),
        })
        .unwrap_or_default()
}

fn client_json(c: &Client) -> Value {
    json!({ "client_id": c.client_id, "client_name": c.client_name, "client_uri": c.client_uri, "logo_uri": c.logo_uri })
}

/// 拒絕 / 取消時導回客戶端的網址（error=access_denied）。/ Where a denial or a cancel sends the browser.
fn denied_redirect(v: &ValidAuthorize, issuer: &str) -> String {
    redirect_with(&v.redirect_uri, &[("error", "access_denied"), ("error_description", "The user denied the request")], v.state.as_deref(), issuer)
}

/// 比對「同一個 app」用的名稱：真的 CLI（[`Client::cli_host`]）= 它的名稱；名稱像 CLI 但回呼不在本機的（規則之前註冊的）
/// = 空字串，永遠不會跟任何 CLI 登入算成同一個。/ The name used when matching "the same app": the real CLI keeps its
/// name; a client named like the CLI whose callback is not local (registered before the rule) gets an empty one, so
/// it never matches a CLI sign-in.
fn client_label(client: &Client) -> String {
    if oauth::cli_host(&client.client_name).is_some() && client.cli_host().is_none() {
        String::new()
    } else {
        client.client_name.clone()
    }
}

/// 這個使用者對「同一個 app」還有效的 grant（重新連接時可以取代）：同一個 client，或同一台電腦上的 `telepy` CLI
/// （CLI 每次登入都重新註冊，client_id 不會一樣）。/ The user's active grants for the same app: this client, or the
/// `telepy` CLI on the same computer (it registers anew on every sign-in, so its client_id always differs).
async fn earlier_grants(state: &AppState, user_id: i64, client: &Client) -> sqlx::Result<Vec<db::oauth::GrantWithClient>> {
    Ok(db::oauth::active_grants_for_user(&state.db, user_id)
        .await?
        .into_iter()
        // 用代碼登入的不算：它的電腦名稱誰都能填，不能因為名稱相同就被換掉。/ Code sign-ins never count: anyone can
        // type their computer name, so a matching name must not replace them.
        .filter(|g| !g.device && oauth::same_app(&g.client_id, &g.client_name, &client.client_id, &client_label(client)))
        .collect())
}

/// 登入前的預覽：OAuth 登入頁顯示是哪個 app、導回哪裡、要哪些權限，並提供「取消」導回客戶端。只有客戶端自己送來
/// 或註冊時公開的資料，不碰帳號；請求有問題時跟同意頁一樣回錯誤，讓使用者不必先登入才發現連結壞了。
/// Pre-login preview for the OAuth sign-in page: the app, where it returns, the requested scopes and a cancel
/// URL. Only what the client itself sent or registered; invalid requests fail here the same way as on consent.
#[utoipa::path(get, path = "/api/oauth/authorize/preview", tag = "OAuth", params(
    ("response_type" = String, Query, description = "Must be `code`"),
    ("client_id" = String, Query),
    ("redirect_uri" = Option<String>, Query),
    ("code_challenge" = String, Query, description = "PKCE S256 challenge"),
    ("code_challenge_method" = String, Query, description = "Must be `S256`"),
    ("scope" = Option<String>, Query, description = "Space-delimited; empty = every scope"),
    ("state" = Option<String>, Query),
    ("resource" = Option<String>, Query, description = "RFC 8707 resource (the MCP endpoint)"),
), responses((status = 200, description = "Who is asking (no account data; public)", body = super::schemas::AuthorizePreview), (status = 400, description = "OAuth error; `redirect_to` is present when the error may be sent back to the client", body = super::schemas::OAuthErrorBody)))]
async fn authorize_preview(State(state): State<AppState>, headers: HeaderMap, Query(p): Query<AuthorizeParams>) -> ApiResult<Json<Value>> {
    let iss = issuer(&state, &headers);
    let v = validate_authorize(&state, &iss, &p).await?;
    Ok(Json(json!({
        "client": client_json(&v.client),
        "redirect_host": redirect_host(&v.redirect_uri),
        "scopes": scope_json(&v.scopes),
        "cancel_to": denied_redirect(&v, &iss),
    })))
}

#[utoipa::path(get, path = "/api/oauth/authorize", tag = "OAuth", security(("bearer" = [])), params(
    ("response_type" = String, Query, description = "Must be `code`"),
    ("client_id" = String, Query),
    ("redirect_uri" = Option<String>, Query),
    ("code_challenge" = String, Query, description = "PKCE S256 challenge"),
    ("code_challenge_method" = String, Query, description = "Must be `S256`"),
    ("scope" = Option<String>, Query, description = "Space-delimited; empty = every scope"),
    ("state" = Option<String>, Query),
    ("resource" = Option<String>, Query, description = "RFC 8707 resource (the MCP endpoint)"),
), responses((status = 200, description = "What the consent page shows", body = super::schemas::AuthorizeInfo), (status = 400, description = "OAuth error; `redirect_to` is present when the error may be sent back to the client", body = super::schemas::OAuthErrorBody)))]
async fn authorize_info(State(state): State<AppState>, AuthUser(user): AuthUser, headers: HeaderMap, Query(p): Query<AuthorizeParams>) -> ApiResult<Json<Value>> {
    let iss = issuer(&state, &headers);
    let v = validate_authorize(&state, &iss, &p).await?;
    let tunnels = consent_tunnels(&state, user.id).await?;
    let factors = super::mfa::factors(&state, user.id).await?;
    let tz = state.config.tz_offset_minutes;
    let existing: Vec<Value> = earlier_grants(&state, user.id, &v.client)
        .await?
        .iter()
        .map(|g| json!({ "id": g.id, "scopes": oauth::scope_list(&g.scope), "tunnel_ids": g.tunnel_id_list(), "created_at": db_to_iso(&g.created_at, tz), "last_used_at": opt_db_to_iso(&g.last_used_at, tz) }))
        .collect();
    Ok(Json(json!({
        "client": client_json(&v.client),
        "redirect_uri": v.redirect_uri,
        "redirect_host": redirect_host(&v.redirect_uri),
        "scopes": scope_json(&v.scopes),
        "tunnels": tunnels,
        "user": { "id": user.id, "username": user.username },
        "reauth": { "required": factors.any(), "methods": factors.methods() },
        "existing": existing,
        // `telepy` CLI：電腦名稱、目前有幾個 CLI 登入與上限（同意頁說明超過時哪個會登出）。其他 app = null。
        // The CLI: its computer, how many CLI sign-ins exist and the limit (the consent page explains the overflow).
        "cli": cli_consent_json(&state, user.id, &v.client).await?,
    })))
}

/// 同意頁與代碼登入頁的通道清單：這個人看得到的，與他在每條上的權限。/ The tunnels both approval pages list, with the person's permission.
async fn consent_tunnels(state: &AppState, user_id: i64) -> sqlx::Result<Vec<Value>> {
    let tunnels = db::tunnels::visible_to(&state.db, user_id).await?;
    let (mine, _) = db::sharing::permission_context(&state.db, user_id).await?;
    Ok(tunnels
        .iter()
        .map(|t| {
            let eff = permissions::effective(user_id, t.user_id, mine.get(&t.id).map(String::as_str));
            json!({ "id": t.id, "name": t.host_friendly_name, "permission": eff.map(|e| e.label()) })
        })
        .collect())
}

/// 人勾了哪些 scope（同意頁與代碼登入頁共用）：要的 ∩ 勾的；要明說的（`tunnels:join`）還要在 `opt_in` 裡點名。沒送勾選清單 =
/// 要的全部，要明說的除外。一個都沒有 = 錯誤。純函式。
/// The scopes the person kept (both approval pages): requested ∩ ticked; an opt-in one (`tunnels:join`) must also be
/// named in `opt_in`. No list sent = everything requested but the opt-in ones. None left = an error. Pure.
fn chosen_scopes(requested: &[String], kept: Option<&[String]>, opt_in: Option<&[String]>) -> Result<Vec<String>, ApiError> {
    let confirmed = |s: &String| !oauth::is_opt_in_scope(s) || opt_in.is_some_and(|o| o.contains(s));
    let scopes: Vec<String> = match kept {
        Some(kept) => requested.iter().filter(|s| kept.contains(s) && confirmed(s)).cloned().collect(),
        // 沒送勾選清單：要明說的一律不給（點名也要配上勾選）。/ No selection sent: no opt-in scope, named or not.
        None => requested.iter().filter(|s| !oauth::is_opt_in_scope(s)).cloned().collect(),
    };
    if scopes.is_empty() {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_scope", "Select at least one permission"));
    }
    Ok(scopes)
}

/// 限定的通道（兩個核可頁共用）：null = 全部；陣列要非空、每條都看得到，排序去重。
/// The tunnel restriction (both approval pages): null = every tunnel; an array must be non-empty and all visible.
async fn chosen_tunnels(state: &AppState, user_id: i64, ids: Option<Vec<i64>>) -> Result<Option<Vec<i64>>, ApiError> {
    let Some(mut ids) = ids else { return Ok(None) };
    if ids.is_empty() {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "Select at least one tunnel"));
    }
    let visible: Vec<i64> = db::tunnels::visible_to(&state.db, user_id).await?.iter().map(|t| t.id).collect();
    if let Some(bad) = ids.iter().find(|id| !visible.contains(id)) {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", format!("Unknown tunnel: {bad}")));
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(Some(ids))
}

async fn cli_consent_json(state: &AppState, user_id: i64, client: &Client) -> sqlx::Result<Value> {
    let Some(host) = client.cli_host() else { return Ok(Value::Null) };
    let signed_in = db::oauth::active_grants_for_user(&state.db, user_id).await?.iter().filter(|g| oauth::cli_host(&g.client_name).is_some()).count();
    Ok(json!({ "host": host, "signed_in": signed_in, "limit": oauth::MAX_CLI_SIGNINS }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AuthorizeDecision {
    #[serde(flatten)]
    params: AuthorizeParams,
    approve: bool,
    /// 使用者勾選的 scope（⊆ 請求的）；缺 = 全部請求的（要明說的除外）。/ Scopes the user kept (subset of the
    /// request); missing = every requested one but the opt-in ones.
    scopes: Option<Vec<String>>,
    /// 要明說的 scope（`tunnels:join`）在這裡再點名一次才給：知道它們的同意頁會送，舊的頁面（還開著的分頁、舊版前端）
    /// 會把請求的全部預先勾起來，所以只看 `scopes` 不夠。/ Opt-in scopes (`tunnels:join`) are given only when named
    /// here too: a consent page that knows them sends this, while an older page (a tab left open, an older frontend)
    /// pre-ticks everything requested, so `scopes` alone can't tell.
    opt_in: Option<Vec<String>>,
    /// null = 全部隧道；陣列 = 只限這些。/ null = every tunnel; an array restricts the grant.
    tunnel_ids: Option<Vec<i64>>,
    /// 有第二因素的帳號核可時要再驗證（TOTP / passkey / 復原碼）。/ Step-up proof for accounts with a second factor.
    reauth: Option<Value>,
    /// 重新連接同一個 app：客戶端換到新 token 時撤銷這個使用者對它的舊 grant。
    /// Reconnecting the same app: revoke the user's earlier grants for it once the client redeems the new code.
    replace: bool,
}

#[utoipa::path(post, path = "/api/oauth/authorize", tag = "OAuth", security(("bearer" = [])), request_body = super::schemas::AuthorizeDecision, responses((status = 200, description = "Where the browser goes next (the client's redirect URI with a code, or with error=access_denied)", body = super::schemas::AuthorizeRedirect), (status = 400, body = super::schemas::OAuthErrorBody)))]
async fn authorize_decide(State(state): State<AppState>, AuthUser(user): AuthUser, headers: HeaderMap, AppJson(body): AppJson<AuthorizeDecision>) -> ApiResult<Json<Value>> {
    let iss = issuer(&state, &headers);
    let v = validate_authorize(&state, &iss, &body.params).await?;
    if !body.approve {
        tracing::info!(user = %user.username, client = %v.client.client_name, "OAuth authorization denied");
        return Ok(Json(json!({ "redirect_to": denied_redirect(&v, &iss) })));
    }
    let scopes = chosen_scopes(&v.scopes, body.scopes.as_deref(), body.opt_in.as_deref())?;
    // 核可 = 讓 AI 拿到 SSH 權限：有 passkey / TOTP 的帳號要再驗證一次。/ Approving grants SSH access: step up.
    super::mfa::require_reauth(&state, &headers, &user, body.reauth.as_ref()).await?;
    let tunnel_ids = chosen_tunnels(&state, user.id, body.tunnel_ids).await?;
    // 舊的在兌換成功後才撤銷：客戶端沒完成這次連接的話，原本的連線照常可用。
    // Revoked only after a successful redemption, so an abandoned reconnect leaves the old one working.
    let replaces = if body.replace { earlier_grants(&state, user.id, &v.client).await?.iter().map(|g| g.id).collect() } else { Vec::new() };
    let code = state.tokens.issue_oauth_code(OAuthCode {
        client_id: v.client.client_id.clone(),
        redirect_uri: v.redirect_uri.clone(),
        code_challenge: v.code_challenge,
        user_id: user.id,
        scope: oauth::scope_string(&scopes),
        tunnel_ids,
        resource: v.resource,
        replaces,
    });
    tracing::info!(user = %user.username, client = %v.client.client_name, scope = %oauth::scope_string(&scopes), "OAuth authorization approved");
    let to = redirect_with(&v.redirect_uri, &[("code", &code)], v.state.as_deref(), &iss);
    Ok(Json(json!({ "redirect_to": to })))
}

// ---------------------------------------------------------------- token / revoke

/// token / revoke 的參數：規格是 form-urlencoded；也接受 JSON（方便測試與部分客戶端）。
/// Token-endpoint parameters: form-urlencoded per spec, JSON accepted too.
fn parse_params(headers: &HeaderMap, body: &Bytes) -> HashMap<String, String> {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().starts_with("application/json"))
        .unwrap_or(false);
    if is_json {
        let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        return v
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| match v {
                        Value::String(s) => Some((k.clone(), s.clone())),
                        Value::Number(n) => Some((k.clone(), n.to_string())),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    url::form_urlencoded::parse(body).into_owned().collect()
}

/// `Authorization: Basic base64(urlencode(id):urlencode(secret))`（RFC 6749 §2.3.1）。
fn basic_credentials(headers: &HeaderMap) -> Option<(String, String)> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, encoded) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    Some((urlencoding::decode(id).ok()?.into_owned(), urlencoding::decode(secret).ok()?.into_owned()))
}

fn token_error(status: StatusCode, error: &str, description: &str) -> Response {
    let mut resp = (status, Json(json!({ "error": error, "error_description": description }))).into_response();
    no_store(&mut resp);
    if status == StatusCode::UNAUTHORIZED {
        resp.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Basic realm="telepy""#));
    }
    resp
}

fn no_store(resp: &mut Response) {
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut().insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
}

/// 客戶端認證：confidential client 要 secret（Basic 或 POST 皆可）；public client 只要 client_id。
/// Client authentication: confidential clients need their secret (Basic or POST); public ones only the id.
async fn authenticate_client(state: &AppState, headers: &HeaderMap, params: &HashMap<String, String>) -> Result<Client, Box<Response>> {
    let (client_id, secret) = match basic_credentials(headers) {
        Some((id, secret)) => (id, Some(secret)),
        None => (params.get("client_id").cloned().unwrap_or_default(), params.get("client_secret").cloned()),
    };
    let invalid = || Box::new(token_error(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed"));
    if client_id.is_empty() {
        return Err(invalid());
    }
    let client = match db::oauth::client_by_id(&state.db, &client_id).await {
        Ok(Some(c)) => c,
        Ok(None) => return Err(invalid()),
        Err(e) => return Err(Box::new(ApiError::from(e).into_response())),
    };
    if let Some(expected) = client.client_secret_hash.as_deref() {
        match secret.as_deref() {
            Some(s) if crate::util::secrets_equal(&oauth::hash_token(s), expected) => {}
            _ => return Err(invalid()),
        }
    }
    Ok(client)
}

fn token_response(state: &AppState, grant: &db::oauth::Grant, scope: &str, refresh: &str) -> Response {
    let says = McpAccess { user_id: grant.user_id, grant_id: grant.id, client_id: &grant.client_id, scope, aud: &grant.resource, refresh: &oauth::hash_token(refresh) };
    let access = state.jwt.mcp_access(says, oauth::ACCESS_TOKEN_TTL);
    let mut resp = Json(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": oauth::ACCESS_TOKEN_TTL.as_secs(),
        "refresh_token": refresh,
        "scope": scope,
    }))
    .into_response();
    no_store(&mut resp);
    resp
}

fn refresh_expiry() -> String {
    db_time(chrono::Utc::now().plus(chrono::Duration::from_std(oauth::REFRESH_TOKEN_TTL).unwrap_or_default()))
}

async fn user_is_active(state: &AppState, user_id: i64) -> bool {
    matches!(db::users::by_id(&state.db, user_id).await, Ok(Some(u)) if u.is_active)
}

/// 拿 refresh token 換下一組（規則：[`oauth::renewal`]）。/ A refresh token exchanged for the next pair (the rules: [`oauth::renewal`]).
async fn renew(state: &AppState, client: &Client, presented: &str, scope: Option<&str>) -> Response {
    let invalid_grant = || token_error(StatusCode::BAD_REQUEST, "invalid_grant", "The refresh token is invalid, expired or revoked");
    let grant = match db::oauth::grant_by_refresh_hash(&state.db, &oauth::hash_token(presented)).await {
        Ok(Some(g)) => g,
        Ok(None) => {
            end_if_leaked(state, client, presented).await;
            return invalid_grant();
        }
        Err(e) => return ApiError::from(e).into_response(),
    };
    if grant.client_id != client.client_id || !grant.is_active(&crate::util::now_db()) || !user_is_active(state, grant.user_id).await {
        return invalid_grant();
    }
    // 可以縮小 scope（不能擴大）。/ The scope may be narrowed, never widened.
    let scope = match scope {
        None => grant.scope.clone(),
        Some(s) => {
            let granted = oauth::scope_list(&grant.scope);
            let asked = oauth::scope_list(s);
            if asked.is_empty() || asked.iter().any(|a| !granted.contains(a)) {
                return token_error(StatusCode::BAD_REQUEST, "invalid_scope", "The requested scope exceeds the grant");
            }
            oauth::scope_string(&oauth::parse_scope(Some(s)).unwrap_or_default())
        }
    };
    use oauth::renewal::How;
    match db::oauth::grant_renew(&state.db, &state.config.secret_key, grant.id, presented, &refresh_expiry()).await {
        Ok(Some((refresh, how))) => {
            match how {
                How::First => {}
                How::Again => tracing::debug!(grant_id = grant.id, client = %client.client_name, "a renewal was asked for again at once and given the same answer"),
                How::AfterLoss => tracing::info!(grant_id = grant.id, client = %client.client_name, "a renewal was asked for again: its answer counts as lost, and what was in it is void"),
            }
            token_response(state, &grant, &scope, &refresh)
        }
        // 查到之後、輪到它之前，另一個請求先換走了。它問的時候那一把還收，所以只是拒絕，不當作外流。
        // Another request got there first, after this one looked and before its turn. The token was good when it was asked with, so this is a refusal and no leak.
        Ok(None) => invalid_grant(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// 不收的 refresh token 又出現了：作廢的，或換掉之後過了寬限的，就是外流的 token。拿著目前那把的不一定是本人，所以整個 grant 撤銷（它開著的 session 也關掉），app 要重新連接。
/// A refresh token that isn't taken has turned up: when it is void, or was replaced longer ago than the grace, it is a leaked one. Whoever holds the current token may not be
/// the owner, so the whole grant ends (its sessions too) and the app has to connect again.
async fn end_if_leaked(state: &AppState, client: &Client, presented: &str) {
    let Ok(Some(used)) = db::oauth::refresh_used(&state.db, &oauth::hash_token(presented)).await else { return };
    if !used.void && !oauth::past_the_grace(&used.rotated_at, &crate::util::now_db()) {
        return;
    }
    let grant_id = used.grant_id;
    match take_back_grant(state, grant_id, "a refresh token it had already replaced was used again, so someone else may hold it").await {
        // 可能外洩了：後端紀錄裡也要是一個警告（`error.log` 只收這些）。/ A likely leak: a warning in the backend's log as well (`error.log` keeps only those).
        Ok(true) => tracing::warn!(grant_id, client = %client.client_name, "a rotated OAuth refresh token was used again; the grant is revoked"),
        Ok(false) => {}
        Err(e) => tracing::warn!(grant_id, error = %e, "could not revoke the grant after refresh token reuse"),
    }
}

#[utoipa::path(post, path = "/api/oauth/token", tag = "OAuth", request_body(content = super::schemas::TokenRequest, content_type = "application/x-www-form-urlencoded"), responses((status = 200, body = super::schemas::TokenResponse), (status = 400, description = "invalid_request / invalid_grant / unsupported_grant_type / invalid_scope; the device grant also: authorization_pending (keep polling), slow_down (keep polling, 5 s longer from now on), access_denied, expired_token, unauthorized_client (stop)", body = super::schemas::OAuthErrorBody), (status = 503, description = "temporarily_unavailable (device grant): retry after the interval", body = super::schemas::OAuthErrorBody), (status = 401, description = "invalid_client", body = super::schemas::OAuthErrorBody)))]
async fn token(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let params = parse_params(&headers, &body);
    let client = match authenticate_client(&state, &headers, &params).await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let get = |k: &str| params.get(k).map(String::as_str).filter(|v| !v.is_empty());
    match get("grant_type") {
        Some("authorization_code") => {
            let (Some(code), Some(verifier)) = (get("code"), get("code_verifier")) else {
                return token_error(StatusCode::BAD_REQUEST, "invalid_request", "code and code_verifier are required");
            };
            let invalid_grant = |d: &str| token_error(StatusCode::BAD_REQUEST, "invalid_grant", d);
            let Some(c) = state.tokens.pop_oauth_code(code) else {
                return invalid_grant("The authorization code is invalid, expired or already used");
            };
            if c.client_id != client.client_id {
                return invalid_grant("The authorization code was issued to another client");
            }
            if get("redirect_uri").is_some_and(|u| u != c.redirect_uri) {
                return invalid_grant("redirect_uri does not match the authorization request");
            }
            if !oauth::valid_code_verifier(verifier) || !oauth::pkce_s256_matches(verifier, &c.code_challenge) {
                return invalid_grant("PKCE verification failed");
            }
            if get("resource").is_some_and(|r| !oauth::resource_is_ours(r)) {
                return token_error(StatusCode::BAD_REQUEST, "invalid_target", "resource must be this server's MCP endpoint");
            }
            issue_grant(&state, &client, NewApproval { user_id: c.user_id, scope: &c.scope, tunnel_ids: c.tunnel_ids.as_deref(), resource: &c.resource, replaces: &c.replaces }).await
        }
        // 用代碼登入（RFC 8628 §3.4）：CLI 輪詢，核可的在這裡一次拿走。/ Code sign-in: the CLI polls; an approval is taken here once.
        Some(oauth::device::GRANT_TYPE) => {
            if !client.device {
                return token_error(StatusCode::BAD_REQUEST, "unauthorized_client", "This client does not sign in with a code");
            }
            if let Some((status, error, text)) = device_refusal(&state).await {
                return token_error(status, error, text);
            }
            let Some(device_code) = get("device_code") else {
                return token_error(StatusCode::BAD_REQUEST, "invalid_request", "device_code is required");
            };
            use oauth::device::Poll;
            match state.tokens.device.poll(state.tokens.device.now(), device_code, &client.client_id) {
                Poll::Pending => token_error(StatusCode::BAD_REQUEST, "authorization_pending", "The sign-in has not been approved yet"),
                Poll::SlowDown => token_error(StatusCode::BAD_REQUEST, "slow_down", "Asking too often; wait longer between requests"),
                Poll::Denied => token_error(StatusCode::BAD_REQUEST, "access_denied", "The sign-in was denied"),
                Poll::Expired => token_error(StatusCode::BAD_REQUEST, "expired_token", "The code expired or was already used; start again"),
                Poll::WrongClient => token_error(StatusCode::BAD_REQUEST, "invalid_grant", "The device code was issued to another client"),
                Poll::Approved { approval, resource } => {
                    // 代碼登入不取代任何舊的登入（電腦名稱沒人驗證過）。/ A code sign-in replaces nothing (its computer name is unverified).
                    issue_grant(&state, &client, NewApproval { user_id: approval.user_id, scope: &approval.scope, tunnel_ids: approval.tunnel_ids.as_deref(), resource: &resource, replaces: &[] }).await
                }
            }
        }
        Some("refresh_token") => {
            let Some(presented) = get("refresh_token") else {
                return token_error(StatusCode::BAD_REQUEST, "invalid_request", "refresh_token is required");
            };
            renew(&state, &client, presented, get("scope")).await
        }
        Some(_) => token_error(StatusCode::BAD_REQUEST, "unsupported_grant_type", "grant_type must be authorization_code, refresh_token or urn:ietf:params:oauth:grant-type:device_code"),
        None => token_error(StatusCode::BAD_REQUEST, "invalid_request", "grant_type is required"),
    }
}

// ---------------------------------------------------------------- sign in to the CLI with a code (RFC 8628)

/// 一個位址在哪裡：`{ip, place}`（place = 網路與國家，查得到才有）。/ Where an address is: `{ip, place}`.
fn origin_json(state: &AppState, ip: Option<&str>) -> Value {
    let place = ip.and_then(|i| i.parse().ok()).and_then(|a| state.geoip.lookup(a));
    json!({ "ip": ip, "place": crate::geoip::place(place.as_ref()) })
}

/// CLI 開始用代碼登入（RFC 8628 §3.1-3.2）：回 `device_code`（輪詢用）與給人打的 `user_code`。只給只做 device flow 的
/// client（也就是 CLI），站台設定要開著。沒有 `verification_uri_complete`：代碼一定要人自己打（帶著代碼的連結太好拿來騙人）。
/// The CLI starts a code sign-in: `device_code` to poll with and `user_code` for the person. Only device-only clients
/// (the CLI), and only while the site setting is on. No `verification_uri_complete`: the person types the code (a link
/// carrying it is too easy to phish with).
#[utoipa::path(post, path = "/api/oauth/device_authorization", tag = "OAuth", request_body(content = super::schemas::DeviceAuthorizationRequest, content_type = "application/x-www-form-urlencoded", description = "Form-encoded per RFC 8628; a JSON object with the same fields is accepted too"), responses((status = 200, body = super::schemas::DeviceAuthorizationResponse), (status = 400, description = "unauthorized_client (turned off / not a device client) / invalid_scope (with `scope` when a sign-in with a code can't get that one) / invalid_target", body = super::schemas::OAuthErrorBody), (status = 401, description = "invalid_client", body = super::schemas::OAuthErrorBody), (status = 429, description = "slow_down: too many from this address", body = super::schemas::OAuthErrorBody), (status = 503, description = "temporarily_unavailable: settings could not be read; retry", body = super::schemas::OAuthErrorBody)))]
async fn device_authorization(State(state): State<AppState>, headers: HeaderMap, meta: crate::client_ip::ClientMeta, body: Bytes) -> Response {
    let params = parse_params(&headers, &body);
    let client_id = params.get("client_id").map(String::as_str).unwrap_or("");
    let client = match db::oauth::client_by_id(&state.db, client_id).await {
        Ok(Some(c)) if !client_id.is_empty() => c,
        Ok(_) => return token_error(StatusCode::UNAUTHORIZED, "invalid_client", "Unknown client_id"),
        Err(e) => return ApiError::from(e).into_response(),
    };
    if !client.device || !client.is_public() {
        return token_error(StatusCode::BAD_REQUEST, "unauthorized_client", "This client does not sign in with a code");
    }
    if let Some((status, error, text)) = device_refusal(&state).await {
        return token_error(status, error, text);
    }
    let scopes = match oauth::parse_scope(params.get("scope").map(String::as_str)) {
        Ok(s) => s,
        Err(bad) => return token_error(StatusCode::BAD_REQUEST, "invalid_scope", &format!("unsupported scope: {bad}")),
    };
    // 核准時不用再擋：那裡只能從要求的裡面拿掉，不能加。`scope` 是給程式認的。
    // No second check at approval: it can only take away from what was asked, never add. `scope` is for programs to read.
    let withheld = oauth::device::WITHHELD_SCOPE;
    if scopes.iter().any(|s| s == withheld) {
        let description = format!("A sign-in with a code can't get {withheld}. Sign in with a browser on this computer (telepy login --no-device), or make an API token with {withheld} on the web.");
        let mut resp = (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_scope", "error_description": description, "scope": withheld }))).into_response();
        no_store(&mut resp);
        return resp;
    }
    let iss = issuer(&state, &headers);
    let resource = match params.get("resource").map(String::as_str).filter(|r| !r.is_empty()) {
        Some(r) if oauth::resource_is_ours(r) => r.to_string(),
        Some(_) => return token_error(StatusCode::BAD_REQUEST, "invalid_target", "resource must be this server's MCP endpoint"),
        None => oauth::resource_url(&iss),
    };
    let place = meta.ip.as_deref().and_then(|i| i.parse().ok()).and_then(|a| state.geoip.lookup(a));
    let from = oauth::device::Origin { ip: meta.ip.clone(), place: crate::geoip::place(place.as_ref()) };
    let new = oauth::device::NewRequest { client_id: client.client_id.clone(), scopes, resource, from, source: crate::signin_limit::source_key(meta.ip.as_deref()) };
    match state.tokens.device.start(state.tokens.device.now(), chrono::Utc::now(), new) {
        Ok((device_code, user_code)) => {
            tracing::info!(client = %client.client_name, ip = ?meta.ip, "OAuth device sign-in started");
            let mut resp = Json(json!({
                "device_code": device_code,
                "user_code": user_code,
                "verification_uri": format!("{iss}{}", oauth::device::PAGE),
                "expires_in": oauth::device::LIFETIME.as_secs(),
                "interval": oauth::device::INTERVAL.as_secs(),
            }))
            .into_response();
            no_store(&mut resp);
            resp
        }
        Err(oauth::device::StartRefused::TooMany) => token_error(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many sign-ins started from this address; wait a few minutes"),
        Err(oauth::device::StartRefused::Full) => token_error(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many sign-ins in progress; try again in a few minutes"),
    }
}

/// 網頁那一端的失敗 → 回應。/ A web-side failure → the response.
fn device_miss(m: oauth::device::Miss) -> ApiError {
    match m {
        oauth::device::Miss::Invalid => oauth_error(StatusCode::NOT_FOUND, "invalid_code", "That code is not valid. Check it against your terminal, or run telepy login again."),
        oauth::device::Miss::TooMany => oauth_error(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "Too many wrong codes. Wait a few minutes and try again."),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DeviceLookupBody {
    user_code: String,
}

/// 核可頁：這個帳號打了代碼 → 要顯示的（跟同意頁一樣的 app、權限、通道，加上請求從哪裡來、你在哪裡）。
/// The approval page: this account typed a code → what to show (the consent page's app, scopes and tunnels, plus where
/// the request came from and where you are).
#[utoipa::path(post, path = "/api/oauth/device/lookup", tag = "OAuth", security(("bearer" = [])), request_body = super::schemas::DeviceLookupRequest, responses((status = 200, body = super::schemas::DeviceLookup), (status = 400, description = "unauthorized_client: code sign-in is turned off", body = super::schemas::OAuthErrorBody), (status = 403, description = "mfa_enrollment_required (`{code, missing}`): the account must set up a required second factor first", body = super::schemas::MfaError), (status = 404, description = "invalid_code: unknown, expired or already decided", body = super::schemas::OAuthErrorBody), (status = 429, description = "too_many_attempts", body = super::schemas::OAuthErrorBody), (status = 503, description = "temporarily_unavailable: settings could not be read; retry", body = super::schemas::OAuthErrorBody)))]
async fn device_lookup(State(state): State<AppState>, AuthUser(user): AuthUser, meta: crate::client_ip::ClientMeta, AppJson(body): AppJson<DeviceLookupBody>) -> ApiResult<Json<Value>> {
    if let Some((status, error, text)) = device_refusal(&state).await {
        return Err(oauth_error(status, error, text));
    }
    let source = crate::signin_limit::source_key(meta.ip.as_deref());
    let view = state.tokens.device.lookup(state.tokens.device.now(), user.id, &source, &body.user_code).map_err(device_miss)?;
    let client = db::oauth::client_by_id(&state.db, &view.client_id).await?.ok_or_else(|| device_miss(oauth::device::Miss::Invalid))?;
    let factors = super::mfa::factors(&state, user.id).await?;
    let tz = state.config.tz_offset_minutes;
    // 同一個位址嗎：兩邊都知道才比，不知道 = null（不說同、也不說不同）。/ The same address? Only when both are known;
    // otherwise null (neither the same nor different).
    let same = match (view.from.ip.as_deref(), meta.ip.as_deref()) {
        (Some(a), Some(b)) => Some(a == b),
        _ => None,
    };
    Ok(Json(json!({
        "request_id": view.request_id,
        "user_code": view.user_code,
        "client": client_json(&client),
        "cli": cli_consent_json(&state, user.id, &client).await?,
        "scopes": scope_json(&view.scopes),
        "tunnels": consent_tunnels(&state, user.id).await?,
        "user": { "id": user.id, "username": user.username },
        "reauth": { "required": factors.any(), "methods": factors.methods() },
        "device": {
            "requested_at": db_to_iso(&db_time(view.requested_at), tz),
            "expires_at": db_to_iso(&db_time(view.expires_at), tz),
            "from": { "ip": view.from.ip, "place": view.from.place },
            "you": origin_json(&state, meta.ip.as_deref()),
            "same_address": same,
        },
    })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DeviceDecisionBody {
    request_id: String,
    user_code: String,
    /// 必填：漏了不能當成拒絕（那會把別人的請求永遠拒掉）。/ Required: a missing one must not count as a denial.
    approve: Option<bool>,
    scopes: Option<Vec<String>>,
    opt_in: Option<Vec<String>>,
    tunnel_ids: Option<Vec<i64>>,
    reauth: Option<Value>,
}

/// 核可頁的決定：跟同意頁一樣的 scope / 通道規則與第二因素；`request_id` 要是這個帳號最後一次查到的那個。
/// The approval page's decision: the consent page's scope / tunnel rules and step-up; `request_id` must be the one
/// this account got from its last lookup.
#[utoipa::path(post, path = "/api/oauth/device/decide", tag = "OAuth", security(("bearer" = [])), request_body = super::schemas::DeviceDecision, responses((status = 200, body = super::schemas::DeviceDecisionResult), (status = 400, description = "invalid_scope / invalid_request (`{error, error_description}`), unauthorized_client; or a second-factor problem such as mfa_invalid (`{error, code}`, see MfaError)", body = super::schemas::OAuthErrorBody), (status = 403, description = "reauth_required (`{error, code, methods}`): send the decision again with `reauth`; or mfa_enrollment_required", body = super::schemas::MfaError), (status = 404, description = "invalid_code: expired, decided, or another lookup replaced this request_id", body = super::schemas::OAuthErrorBody), (status = 429, description = "too_many_attempts, or mfa_locked (`{error, code}`)", body = super::schemas::OAuthErrorBody), (status = 503, description = "temporarily_unavailable: settings could not be read; retry", body = super::schemas::OAuthErrorBody)))]
async fn device_decide(State(state): State<AppState>, AuthUser(user): AuthUser, headers: HeaderMap, meta: crate::client_ip::ClientMeta, AppJson(body): AppJson<DeviceDecisionBody>) -> ApiResult<Json<Value>> {
    if let Some((status, error, text)) = device_refusal(&state).await {
        return Err(oauth_error(status, error, text));
    }
    let Some(approve) = body.approve else {
        return Err(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "approve is required"));
    };
    let source = crate::signin_limit::source_key(meta.ip.as_deref());
    let store = &state.tokens.device;
    let (client_id, requested) = store.check(store.now(), user.id, &source, &body.user_code, &body.request_id).map_err(device_miss)?;
    if !approve {
        store.decide(store.now(), user.id, &source, &body.user_code, &body.request_id, None).map_err(device_miss)?;
        tracing::info!(user = %user.username, client_id = %client_id, "OAuth device sign-in denied");
        return Ok(Json(json!({ "status": "denied" })));
    }
    let scopes = chosen_scopes(&requested, body.scopes.as_deref(), body.opt_in.as_deref())?;
    // 核可 = 讓一個終端機拿到 SSH 權限：有第二因素的帳號再驗證一次。/ Approving gives a terminal SSH access: step up.
    super::mfa::require_reauth(&state, &headers, &user, body.reauth.as_ref()).await?;
    let tunnel_ids = chosen_tunnels(&state, user.id, body.tunnel_ids).await?;
    let scope = oauth::scope_string(&scopes);
    let approval = oauth::device::Approval { user_id: user.id, scope: scope.clone(), tunnel_ids };
    store.decide(store.now(), user.id, &source, &body.user_code, &body.request_id, Some(approval)).map_err(device_miss)?;
    tracing::info!(user = %user.username, client_id = %client_id, scope = %scope, "OAuth device sign-in approved");
    Ok(Json(json!({ "status": "approved" })))
}

/// 一次核可的內容，換成 grant 時用（授權碼與代碼登入共用）。/ One approval, as turned into a grant (codes and code sign-ins alike).
struct NewApproval<'a> {
    user_id: i64,
    scope: &'a str,
    tunnel_ids: Option<&'a [i64]>,
    resource: &'a str,
    replaces: &'a [i64],
}

/// 核可 → grant + token 回應：帳號要還有效；CLI 超過上限的，之後登出最久沒用的。
/// An approval → a grant and the token response: the account must still be active; for the CLI the least recently used sign-ins over the cap go afterwards.
async fn issue_grant(state: &AppState, client: &Client, a: NewApproval<'_>) -> Response {
    let user = match db::users::by_id(&state.db, a.user_id).await {
        Ok(Some(u)) if u.is_active => u,
        _ => return token_error(StatusCode::BAD_REQUEST, "invalid_grant", "The user account is not active"),
    };
    let refresh = oauth::random_token(oauth::REFRESH_TOKEN_PREFIX);
    let (g, replaced) = match sign_in(state, client, &user.username, &a, &refresh).await {
        Ok(signed_in) => signed_in,
        Err(e) => return ApiError::from(e).into_response(),
    };
    for id in replaced {
        crate::ai::close_for_grant(state, id, crate::ai::CloseReason::Revoked).await;
    }
    if client.cli_host().is_some() {
        if let Err(e) = trim_cli_signins(state, &g).await {
            tracing::warn!(grant_id = g.id, error = %e, "could not sign out the oldest CLI sign-ins");
        }
    }
    token_response(state, &g, &g.scope, &refresh)
}

/// 新的登入、同意頁上要它取代的那些，和說這些的每一行，一起成立或一起沒發生：說好要取代的還留著的話，人看到的就跟他選的不一樣。回傳新的，和因此結束的（它們的 session 由
/// 呼叫的人關）。
/// The new sign-in, those the consent asked it to replace and every line about them hold together, or none of it happened: with one of them left, what the person sees
/// would not be what they chose. Returns the new one and those that ended by it (whose sessions the caller closes).
async fn sign_in(state: &AppState, client: &Client, who: &str, a: &NewApproval<'_>, refresh: &str) -> sqlx::Result<(db::oauth::Grant, Vec<i64>)> {
    let earlier = to_replace(state, client, a).await?;
    let (hash, expires) = (oauth::hash_token(refresh), refresh_expiry());
    let mut change = state.gateway.event_log().change().await?;
    let (conn, lines) = change.parts();
    let new = db::oauth::NewGrant { user_id: a.user_id, client_id: &client.client_id, scope: a.scope, tunnel_ids: a.tunnel_ids, resource: a.resource, refresh_token_hash: &hash, refresh_expires_at: &expires };
    let g = db::oauth::grant_create(&mut *conn, new).await?;
    let it = Via::sign_in(Some(client), &client.client_name, g.id);
    let did = match &it {
        Via::Cli { verified: true, .. } => "signed in with",
        Via::Cli { .. } => "approved a sign-in with a code for",
        _ => "connected",
    };
    let scopes = oauth::scope_list(&g.scope).join(", ");
    lines.tell(&mut *conn, sign_in_kind(&it), None, &format!("{who} {did} {it}: {scopes}; {}", within(state, &g).await)).await?;
    let why = format!("replaced by sign-in {}", g.id);
    let mut ended = Vec::new();
    for id in earlier {
        if end_on(state, &mut *conn, &mut *lines, id, Ended::For(&why)).await? {
            ended.push(id);
        }
    }
    change.commit().await?;
    Ok((g, ended))
}

/// 同意頁上勾了要取代的裡面，可以結束的：同一個人、同一個 app（同一個 client，或同一台電腦的 CLI）。用代碼登入的不算：它的電腦名稱沒人驗證過。還有沒有效，寫的那一刻才算數
/// （[`end_on`]）：現在過期的，可能正要續約。
/// Of those the consent asked to replace, the ones that may be ended: the same person's, for the same app (this client, or the CLI on the same computer). Not one signed
/// in with a code: its computer's name is unverified. Whether it still holds is for the write itself to say ([`end_on`]): one that has expired by now may be about to renew.
async fn to_replace(state: &AppState, client: &Client, a: &NewApproval<'_>) -> sqlx::Result<Vec<i64>> {
    let mut ids = Vec::with_capacity(a.replaces.len());
    for &id in a.replaces {
        let Some(old) = db::oauth::grant_by_id(&state.db, id).await?.filter(|g| g.user_id == a.user_id) else { continue };
        let app = db::oauth::client_by_id(&state.db, &old.client_id).await?;
        if app.as_ref().is_some_and(|c| c.device) {
            continue;
        }
        let name = app.map(|c| client_label(&c)).unwrap_or_default();
        if oauth::same_app(&old.client_id, &name, &client.client_id, &client_label(client)) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// 一個人最多 `MAX_CLI_SIGNINS` 個 CLI 登入：新的一個進來後，最久沒用的那些登出。
/// At most `MAX_CLI_SIGNINS` CLI sign-ins per person: once a new one exists, the least recently used ones go.
async fn trim_cli_signins(state: &AppState, new: &db::oauth::Grant) -> sqlx::Result<()> {
    let signins: Vec<(i64, String)> = db::oauth::active_grants_for_user(&state.db, new.user_id)
        .await?
        .into_iter()
        .filter(|g| oauth::cli_host(&g.client_name).is_some())
        .map(|g| (g.id, g.last_used_at.unwrap_or(g.created_at)))
        .collect();
    for id in oauth::cli_overflow(&signins, new.id, oauth::MAX_CLI_SIGNINS) {
        take_back_grant(state, id, &format!("more than {} CLI sign-ins, and this one was unused the longest", oauth::MAX_CLI_SIGNINS)).await?;
    }
    Ok(())
}

/// 一次登入在稽核日誌裡算哪一種：`telepy login` 的，還是別的 app。/ Which kind of line a sign-in gets in the audit log: one of `telepy login`, or another app.
fn sign_in_kind(it: &Via) -> &'static str {
    if matches!(it, Via::Cli { .. }) { "cli_sign_in" } else { "connected_app" }
}

/// 這次登入碰得到哪些通道。/ Which tunnels this sign-in may reach.
async fn within(state: &AppState, g: &db::oauth::Grant) -> String {
    let Some(ids) = g.tunnel_id_list() else { return "every tunnel".to_string() };
    let mut names = Vec::with_capacity(ids.len());
    for id in ids {
        let found = db::tunnels::by_id(&state.db, id).await.ok().flatten();
        names.push(found.map_or_else(|| format!("tunnel {id}"), |t| t.host_friendly_name));
    }
    format!("only {}", listed(&names, 10))
}

/// 一次登入為什麼結束。/ Why a sign-in ends.
enum Ended<'a> {
    /// 有人把它中斷、登出；帶著名字的話，是在刪那條通道的時候順便。/ Somebody ended it; with a name, along with deleting that tunnel.
    By(&'a Actor, Option<&'a str>),
    /// 它自己登出（RFC 7009）。/ It signed itself out (RFC 7009).
    Itself,
    /// 不是誰去結束它的，理由寫在這裡。/ Nobody went and ended it; the reason is this.
    For(&'a str),
}

/// 有人結束一次登入，或它自己登出：它的 token 馬上不能用、開著的 session 關掉，稽核日誌留一行。記不下來就沒有結束，他會聽到。
/// Somebody ends a sign-in, or it signs itself out: its tokens stop working at once, its open sessions are closed, and the audit log keeps a line. When that can't be
/// written it hasn't ended, and they hear so.
async fn end_grant(state: &AppState, id: i64, why: Ended<'_>) -> sqlx::Result<()> {
    let mut change = state.gateway.event_log().change().await?;
    let (conn, lines) = change.parts();
    end_on(state, conn, lines, id, why).await?;
    // 早就過期的也標成撤銷了，所以沒有東西可以結束也要提交。/ One that expired long ago is marked as revoked as well, so this commits even with nothing to end.
    change.commit().await?;
    // 不等 reaper。/ Without waiting for the reaper.
    crate::ai::close_for_grant(state, id, crate::ai::CloseReason::Revoked).await;
    Ok(())
}

/// Telepy 自己收回一次登入（[`crate::gateway::event_log::EventLog::take_back`]）。回傳有沒有東西可以結束（[`end_on`]）。
/// Telepy takes a sign-in back by itself ([`crate::gateway::event_log::EventLog::take_back`]). Returns whether there was anything to end ([`end_on`]).
async fn take_back_grant(state: &AppState, id: i64, why: &str) -> sqlx::Result<bool> {
    let ended = state.gateway.event_log().take_back(async |change| {
        let (conn, lines) = change.parts();
        end_on(state, conn, lines, id, Ended::For(why)).await
    });
    let ended = ended.await?;
    crate::ai::close_for_grant(state, id, crate::ai::CloseReason::Revoked).await;
    Ok(ended)
}

/// 結束一次登入，連同那一行，都在呼叫的人的交易裡；它的 session 提交之後才關（`ai::close_for_grant`）。先前結束過的、早就過期的，沒有東西可以結束，也就沒有那一行
/// （= false）。
/// Ends one sign-in, with its line, all in the caller's transaction; its sessions are closed once that is committed (`ai::close_for_grant`). One that ended
/// before, or expired long ago, had nothing to end and leaves no line (= false).
async fn end_on(state: &AppState, conn: &mut SqliteConnection, lines: &mut Lines, id: i64, why: Ended<'_>) -> sqlx::Result<bool> {
    let Some(g) = db::oauth::grant_revoke(&mut *conn, id).await? else { return Ok(false) };
    let app = db::oauth::client_by_id(&state.db, &g.client_id).await.ok().flatten();
    let it = Via::sign_in(app.as_ref(), app.as_ref().map_or("", |c| c.client_name.as_str()), g.id);
    let kind = sign_in_kind(&it);
    let of = db::users::by_id(&state.db, g.user_id).await.ok().flatten().map_or_else(|| format!("user {}", g.user_id), |u| u.username);
    let said = match why {
        Ended::By(who, tunnel) => {
            let did = if matches!(it, Via::Cli { .. }) { "signed out" } else { "disconnected" };
            let of = if who.is(g.user_id) { String::new() } else { format!(" of {of}") };
            let along = tunnel.map(|name| format!(" while deleting the tunnel {name}")).unwrap_or_default();
            format!("{who} {did} {it}{of}{along}")
        }
        Ended::Itself => format!("{it} of {of} signed itself out"),
        Ended::For(why) => format!("{it} of {of} ended: {why}"),
    };
    lines.tell(conn, kind, None, &said).await?;
    Ok(true)
}

/// 隧道刪除，在刪它的那個交易裡：先撤銷使用者選的整個 grant（`revoke`，呼叫端已檢查過可以撤銷），再把隧道從每個 grant 的限制清單拿掉
/// （隧道 id 不會被別的隧道重用，但清單不留死 id）；`revoke_orphans` 時，清單因此變空的有效 grant 也撤銷。
/// 回傳（撤銷的，提交之後要關掉它們的 session；拿掉隧道但仍保留的數）。
/// Tunnel deleted, in the transaction that does it: revoke the grants the user picked (`revoke`, already checked by the caller), drop the
/// tunnel from every restriction list and, with `revoke_orphans`, revoke the active grants left with no
/// tunnel. Returns (those revoked, whose sessions are to be closed once it is committed; how many were detached).
pub async fn detach_tunnel(
    state: &AppState,
    conn: &mut SqliteConnection,
    lines: &mut Lines,
    tunnel: &db::tunnels::Tunnel,
    by: &Actor,
    revoke_orphans: bool,
    revoke: &BTreeSet<i64>,
) -> sqlx::Result<(Vec<i64>, usize)> {
    let name = tunnel.host_friendly_name.as_str();
    let last = format!("the last tunnel it was for, {name}, was deleted");
    let (mut revoked, mut detached) = (Vec::new(), 0usize);
    for &id in revoke {
        if end_on(state, &mut *conn, &mut *lines, id, Ended::By(by, Some(name))).await? {
            revoked.push(id);
        }
    }
    let now = crate::util::now_db();
    for g in db::oauth::grants_naming_tunnel(&mut *conn, tunnel.id).await? {
        let rest = oauth::without_tunnel(&g.tunnel_id_list().unwrap_or_default(), tunnel.id);
        db::oauth::grant_set_tunnels(&mut *conn, g.id, &rest).await?;
        if !g.is_active(&now) {
            continue;
        }
        if rest.is_empty() && revoke_orphans {
            if end_on(state, &mut *conn, &mut *lines, g.id, Ended::For(&last)).await? {
                revoked.push(g.id);
            }
        } else {
            detached = detached.saturating_add(1);
        }
    }
    Ok((revoked, detached))
}

#[utoipa::path(post, path = "/api/oauth/revoke", tag = "OAuth", request_body(content = super::schemas::RevokeRequest, content_type = "application/x-www-form-urlencoded"), responses((status = 200, description = "Always 200 for a known client (RFC 7009 §2.2), whether or not the token was valid"), (status = 401, body = super::schemas::OAuthErrorBody)))]
async fn revoke(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let params = parse_params(&headers, &body);
    let client = match authenticate_client(&state, &headers, &params).await {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let Some(token) = params.get("token").filter(|t| !t.is_empty()) else {
        return token_error(StatusCode::BAD_REQUEST, "invalid_request", "token is required");
    };
    // refresh token（存雜湊）或 access token（JWT 帶 grant_id）都能撤銷整個 grant。
    let grant = match db::oauth::grant_by_refresh_hash(&state.db, &oauth::hash_token(token)).await {
        Ok(Some(g)) => Some(g),
        _ => match state.jwt.verify_mcp(token) {
            Ok(claims) => db::oauth::grant_by_id(&state.db, claims.grant_id).await.ok().flatten(),
            Err(_) => None,
        },
    };
    if let Some(g) = grant.filter(|g| g.client_id == client.client_id) {
        if let Err(e) = end_grant(&state, g.id, Ended::Itself).await {
            return ApiError::from(e).into_response();
        }
    }
    let mut resp = Json(json!({})).into_response();
    no_store(&mut resp);
    resp
}

// ---------------------------------------------------------------- connected apps

/// 一個 grant 的列表欄位（Connected apps）。/ The list fields of one grant.
async fn grant_json(state: &AppState, g: &db::oauth::GrantWithClient) -> sqlx::Result<Value> {
    let tz = state.config.tz_offset_minutes;
    let tunnels = match g.tunnel_id_list() {
        None => Value::Null,
        Some(ids) => {
            let mut list = Vec::new();
            for id in ids {
                if let Some(t) = db::tunnels::by_id(&state.db, id).await? {
                    list.push(json!({ "id": t.id, "name": t.host_friendly_name }));
                }
            }
            Value::Array(list)
        }
    };
    let cli_host = oauth::cli_host(&g.client_name);
    Ok(json!({
        "id": g.id,
        // `cli` = `telepy login` 的瀏覽器登入（列在 API 頁），`app` = MCP app。/ `cli` = a `telepy login` sign-in (API page), `app` = an MCP app.
        "kind": if cli_host.is_some() { "cli" } else { "app" },
        "cli_host": cli_host,
        // 用代碼核可的：電腦名稱沒人查證過，清單要標出來。/ Approved with a code: nobody checked the computer's name, so the list marks it.
        "device": g.device,
        "client_id": g.client_id,
        "client_name": g.client_name,
        "client_uri": g.client_uri,
        "scopes": oauth::scope_list(&g.scope),
        "tunnels": tunnels,
        "created_at": db_to_iso(&g.created_at, tz),
        "last_used_at": opt_db_to_iso(&g.last_used_at, tz),
        "expires_at": opt_db_to_iso(&g.refresh_expires_at, tz),
    }))
}

#[utoipa::path(get, path = "/api/oauth/grants", tag = "OAuth", security(("bearer" = [])), responses((status = 200, description = "Apps the current user has authorized (active grants, newest first)", body = Vec<super::schemas::OAuthGrant>)))]
async fn list_grants(State(state): State<AppState>, AuthUser(user): AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(grants_json(&state, user.id).await?))
}

/// 一個人的有效 grant；CLI 登入多帶呼叫摘要（呼叫紀錄裡它的 REST 請求，跟 API token 一樣）。
/// A person's active grants; CLI sign-ins also carry a call summary (their REST requests in the call log, like tokens).
async fn grants_json(state: &AppState, user_id: i64) -> sqlx::Result<Value> {
    let grants = db::oauth::active_grants_for_user(&state.db, user_id).await?;
    let cli_ids: Vec<i64> = grants.iter().filter(|g| oauth::cli_host(&g.client_name).is_some()).map(|g| g.id).collect();
    let sums = db::api_calls::grant_summaries(&state.db, &cli_ids).await?;
    let mut out = Vec::with_capacity(grants.len());
    for g in &grants {
        let mut v = grant_json(state, g).await?;
        if cli_ids.contains(&g.id) {
            v.put("calls", super::api_tokens::summary_json(sums.get(&g.id)));
        }
        out.push(v);
    }
    Ok(Value::Array(out))
}

#[utoipa::path(get, path = "/api/user/users/{id}/grants", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), responses((status = 200, description = "Apps that user has authorized (active grants, newest first; admins only)", body = Vec<super::schemas::OAuthGrant>), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn list_grants_for_user(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    // 管理使用者對話框的「已連接的應用程式」；詳細資料與撤銷沿用 /api/oauth/grants/{id}（管理員本來就能用）。
    // The Manage-user dialog's connected apps; details and revoke reuse /api/oauth/grants/{id} (admins already may).
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can see other people's connected apps."));
    }
    db::users::by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    Ok(Json(grants_json(&state, id).await?))
}

/// 詳細資料裡的最近紀錄筆數。/ Recent tool calls shown in the details.
const GRANT_RECENT_ACTIVITY: i64 = 20;

#[utoipa::path(get, path = "/api/oauth/grants/{id}", tag = "OAuth", security(("bearer" = [])), params(("id" = i64, Path, description = "Grant id")), responses((status = 200, description = "One connected app: the list fields plus the registered client, open AI sessions, call totals and recent tool calls", body = super::schemas::OAuthGrantDetail), (status = 404, body = super::schemas::ErrorBody)))]
async fn grant_details(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let tz = state.config.tz_offset_minutes;
    let grant = db::oauth::grant_by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    if (grant.user_id != user.id && !user.is_superuser) || !grant.is_active(&crate::util::now_db()) {
        return Err(ApiError::drf_not_found());
    }
    let client = db::oauth::client_by_id(&state.db, &grant.client_id).await?.ok_or_else(ApiError::drf_not_found)?;
    let row = db::oauth::GrantWithClient {
        id: grant.id,
        user_id: grant.user_id,
        client_id: grant.client_id.clone(),
        scope: grant.scope.clone(),
        tunnel_ids: grant.tunnel_ids.clone(),
        refresh_expires_at: grant.refresh_expires_at.clone(),
        created_at: grant.created_at.clone(),
        last_used_at: grant.last_used_at.clone(),
        client_name: client.client_name.clone(),
        client_uri: client.client_uri.clone(),
        device: client.device,
    };
    let mut out = grant_json(&state, &row).await?;
    let owner = db::users::by_id(&state.db, grant.user_id).await?;
    let uris = client.redirect_uri_list();
    let mut hosts: Vec<String> = uris.iter().map(|u| redirect_host(u)).collect();
    hosts.sort();
    hosts.dedup();
    let (calls, failed, last_call) = db::ai_audit::grant_stats(&state.db, grant.id).await?;
    let filter = db::ai_audit::Filter { grant_id: Some(grant.id), limit: GRANT_RECENT_ACTIVITY, ..Default::default() };
    let recent = db::ai_audit::list(&state.db, &filter).await?;
    out.put("user", json!({ "id": grant.user_id, "username": owner.map(|u| u.username) }));
    out.put("client", json!({
        "redirect_uris": uris,
        "redirect_hosts": hosts,
        "logo_uri": client.logo_uri,
        "public": client.is_public(),
        "registered_at": db_to_iso(&client.created_at, tz),
    }));
    out.put("sessions", Value::Array(state.ai.list().iter().filter(|s| s.credential == crate::auth::mcp::Credential::Grant(grant.id)).map(|s| super::ai::session_json(s, tz)).collect()));
    out.put("stats", json!({ "calls": calls, "failed": failed, "last_call_at": last_call.as_deref().map(|t| db_to_iso(t, tz)) }));
    if client.cli_host().is_some() {
        let sums = db::api_calls::grant_summaries(&state.db, &[grant.id]).await?;
        out.put("calls", super::api_tokens::summary_json(sums.get(&grant.id)));
    }
    out.put("activity", Value::Array(recent.iter().map(|e| super::ai::activity_json(e, tz)).collect()));
    Ok(Json(out))
}

#[utoipa::path(delete, path = "/api/oauth/grants/{id}", tag = "OAuth", security(("bearer" = [])), params(("id" = i64, Path, description = "Grant id")), responses((status = 204, description = "Revoked: its refresh token and access tokens stop working immediately"), (status = 404, body = super::schemas::ErrorBody)))]
async fn revoke_grant(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    let grant = db::oauth::grant_by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    if grant.user_id != user.id && !user.is_superuser {
        return Err(ApiError::drf_not_found());
    }
    end_grant(&state, grant.id, Ended::By(&by, None)).await?;
    Ok(StatusCode::NO_CONTENT)
}
