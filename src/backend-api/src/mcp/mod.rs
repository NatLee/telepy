//! MCP server（`POST /mcp`，rmcp 的 stateless Streamable HTTP + JSON 回應）：讓 AI 工具看隧道、開會自己關掉的
//! SSH session、跑指令、讀寫檔案。認證是 OAuth 2.1 access token（`auth::mcp::resolve`）；沒帶或無效 → 401 +
//! `WWW-Authenticate: Bearer resource_metadata=…`，客戶端據此走 OAuth（見 `oauth/mod.rs`）。
//! 權限完全照 web 規則（VIEW + 允許的 username），再加上 grant 的 scope 與隧道限制；每次 tool call 都寫稽核。
//! The MCP endpoint: tools over the user's tunnels, auto-expiring SSH sessions, exec and SFTP, all under the
//! web permission rules plus the OAuth grant's scopes and tunnel restriction; every call is audited.
//!
//! 檔案分工：`mod.rs` = `/mcp` 路由、Bearer 驗證中介層、個人 token 的呼叫紀錄（`tool_call` / `tool_error`）與 `TelepyMcp`；
//! `args.rs` = 每個 tool 的參數型別（JSON schema 由此產生）；`server.rs` = tool 共用的拒絕 / 稽核 / 查 session 等小工具，
//! 以及跟 REST 共用的 `open_session` / `exec_in_session`；`tools.rs` = 唯一的 tool 清單（`#[tool_router]`；客戶端看到的清單由 rmcp 照名稱排序，跟寫的順序無關）
//! 與 `INSTRUCTIONS`。加一個 tool：參數型別放 `args.rs`，handler 加進 `tools.rs` 的 `#[tool_router] impl`（跟同一類的放一起），需要時更新 `INSTRUCTIONS`。
//! Which file holds what: `mod.rs` = the route, the bearer middleware, the call log and `TelepyMcp`; `args.rs` = the
//! tools' parameter types; `server.rs` = helpers shared by the tools plus `open_session` / `exec_in_session` (also used
//! by the REST routes); `tools.rs` = the one tool list (rmcp sorts what clients see by name, whatever the order here), and `INSTRUCTIONS`. A new tool: its arguments
//! go in `args.rs`, its handler in `tools.rs`'s `#[tool_router] impl`, and a line in `INSTRUCTIONS` when it changes the flow.

use crate::util::JsonAt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ai::{self, shell, AiBrowser, AiSession, AiShell, CloseReason, OpenRequest};
use crate::client_ip::ClientMeta;
use crate::command_rules::{self, Action, AgentApproval, Requester, Source};
use crate::auth::mcp::{self as mcp_auth, McpAuthError, McpPrincipal};
use crate::db;
use crate::oauth;
use crate::permissions;
use crate::state::AppState;

mod args;
mod server;
mod share;
mod tools;

pub use args::*;
pub(crate) use server::{exec_in_session, open_session, Audit};
use server::{fail, feature_off, hold_message, principal, refused};

// ---------------------------------------------------------------- HTTP wiring

/// `/mcp` 路由：Bearer 驗證中介層 + rmcp 的 stateless Streamable HTTP service。
/// The /mcp route: bearer check, then rmcp's stateless Streamable HTTP service.
pub fn router(state: AppState) -> Router<AppState> {
    let mut config = StreamableHttpServerConfig::default().disable_allowed_hosts();
    // 2026-07-28 起沒有 transport session；舊版客戶端也能在不帶 Mcp-Session-Id 的模式下運作。
    // No transport sessions (removed in 2026-07-28); older clients work without Mcp-Session-Id as well.
    config.legacy_session_mode = false;
    config.json_response = true;
    // Host 檢查是防本機 server 的 DNS rebinding；這裡每個請求都要 Bearer，而且部署在反向代理後面。
    // Host validation guards local servers against DNS rebinding; every request here needs a bearer token.
    let factory_state = state.clone();
    let service: StreamableHttpService<TelepyMcp, NeverSessionManager> =
        StreamableHttpService::new(move || Ok(TelepyMcp::new(factory_state.clone())), Arc::new(NeverSessionManager::default()), config);
    // route_layer：只套在 /mcp；用 layer 的話 merge 後連 fallback（任何不存在的路徑）都會變成 401。
    // route_layer, not layer: a layer would also wrap the merged fallback and turn every 404 into a 401.
    Router::new().nest_service(oauth::MCP_PATH, service).route_layer(middleware::from_fn_with_state(state, require_token))
}

fn unauthorized(issuer: &str, err: McpAuthError) -> Response {
    let (code, description) = err.code_and_description();
    let mut resp = (StatusCode::UNAUTHORIZED, axum::Json(json!({ "error": code, "error_description": description }))).into_response();
    if let Ok(v) = HeaderValue::from_str(&mcp_auth::www_authenticate(issuer, err)) {
        resp.headers_mut().insert(header::WWW_AUTHENTICATE, v);
    }
    resp
}

async fn require_token(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let issuer = oauth::issuer(state.config.public_base().as_deref(), req.headers());
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let Some(token) = token else { return unauthorized(&issuer, McpAuthError::Missing) };
    match mcp_auth::resolve(&state, &token).await {
        Ok(mut p) => {
            let peer = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip());
            p.ip = ClientMeta::from_headers(req.headers(), peer, &state.config).ip;
            let token_id = p.credential.token_id();
            if let Some(id) = token_id {
                state.api_tokens.note_use(&state.db, id, p.ip.as_deref()).await;
            }
            let Some(token_id) = token_id else {
                req.extensions_mut().insert(p);
                return next.run(req).await;
            };
            // 個人 API token 的 tool call 進呼叫紀錄（OAuth app 的已經在 AI 稽核裡）：讀 body 認出 tools/call，回應出來後看 isError。
            // A personal token's tool calls go into the call log (OAuth apps' are in the AI audit already).
            let (parts, body) = req.into_parts();
            let Ok(bytes) = axum::body::to_bytes(body, MAX_LOGGED_BODY).await else {
                return (StatusCode::PAYLOAD_TOO_LARGE, "request body too large").into_response();
            };
            let call = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| tool_call(&v));
            let mut req = Request::from_parts(parts, axum::body::Body::from(bytes));
            req.extensions_mut().insert(p.clone());
            let started = Instant::now();
            let resp = next.run(req).await;
            let Some((tool, asked)) = call else { return resp };
            let (parts, body) = resp.into_parts();
            let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap_or_default();
            let answer = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
            let (error, tunnel_id) = (tool_error(&answer), asked.or_else(|| tool_about(&answer)).filter(|t| p.tunnel_allowed(*t)));
            let status = if !parts.status.is_success() { i64::from(parts.status.as_u16()) } else if error.is_some() { 400 } else { 200 };
            state.api_calls.record(crate::api_calls::NewCall {
                at: crate::util::now_db(),
                user_id: p.user.id,
                token_id: Some(token_id),
                grant_id: None,
                client_name: p.client_name,
                kind: "mcp",
                method: "MCP".into(),
                route: tool,
                tunnel_id,
                status,
                duration_ms: started.elapsed().as_millis() as i64,
                ip: p.ip,
                error,
            });
            Response::from_parts(parts, axum::body::Body::from(bytes))
        }
        Err(e) => unauthorized(&issuer, e),
    }
}

/// 為了記 tool call 而讀進記憶體的請求 body 上限（sftp_write 的內容也在 body 裡）。/ Request bodies read to log a tool call.
const MAX_LOGGED_BODY: usize = 64 * 1024 * 1024;

/// JSON-RPC `tools/call` → (tool 名稱, 參數裡的 tunnel_id)。其他方法（initialize、tools/list…）不記。
/// A JSON-RPC `tools/call` → (tool name, its tunnel_id argument). Other methods are not logged.
pub fn tool_call(v: &Value) -> Option<(String, Option<i64>)> {
    if v.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let params = v.get("params")?;
    let name = params.get("name").and_then(Value::as_str)?.chars().take(100).collect();
    Some((name, params.get("arguments").and_then(|a| a.get("tunnel_id")).and_then(Value::as_i64)))
}

/// 回答說的是哪一條通道：有些 tool 聽的是名稱，編號在回答裡。/ Which tunnel an answer is about: some tools are told a name, and its number is in the answer.
pub fn tool_about(v: &Value) -> Option<i64> {
    v.pointer("/result/structuredContent/tunnel_id").and_then(Value::as_i64)
}

/// 回應是錯誤嗎：JSON-RPC error 或 tool 的 `isError`；回錯誤開頭（≤ 200 字）。/ The error of a response, if any.
pub fn tool_error(v: &Value) -> Option<String> {
    let clip = |s: &str| s.chars().take(200).collect::<String>();
    if let Some(e) = v.get("error") {
        return Some(clip(e.get("message").and_then(Value::as_str).unwrap_or("JSON-RPC error")));
    }
    let r = v.get("result")?;
    if r.get("isError").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    Some(clip(r.pointer("/content/0/text").and_then(Value::as_str).unwrap_or("tool error")))
}

// ---------------------------------------------------------------- server

#[derive(Clone)]
pub struct TelepyMcp {
    state: AppState,
    tool_router: ToolRouter<Self>,
}

#[cfg(test)]
mod call_log_tests {
    use super::{tool_about, tool_call, tool_error};
    use serde_json::json;

    #[test]
    fn tool_calls_are_recognised_and_errors_read() {
        let c = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "browser_open", "arguments": {"tunnel_id": 4}}});
        assert_eq!(tool_call(&c), Some(("browser_open".to_string(), Some(4))));
        assert_eq!(tool_call(&json!({"method": "tools/call", "params": {"name": "list_tunnels"}})), Some(("list_tunnels".to_string(), None)));
        assert_eq!(tool_call(&json!({"method": "tools/list"})), None);
        assert_eq!(tool_call(&json!([c])), None, "batches are not logged");
        assert_eq!(tool_error(&json!({"result": {"content": [{"type": "text", "text": "fine"}]}})), None);
        assert_eq!(tool_error(&json!({"result": {"isError": true, "content": [{"type": "text", "text": "Tunnel 9 not found."}]}})).as_deref(), Some("Tunnel 9 not found."));
        assert_eq!(tool_error(&json!({"error": {"code": -32602, "message": "bad params"}})).as_deref(), Some("bad params"));
    }

    #[test]
    fn an_answer_says_which_tunnel_it_is_about() {
        for (answer, want) in [
            (json!({"result": {"structuredContent": {"tunnel": "nas", "tunnel_id": 4}}}), Some(4)),
            (json!({"result": {"structuredContent": {"tunnels": [{"tunnel_id": 4}]}}}), None),
            (json!({"result": {"isError": true, "content": [{"type": "text", "text": "tunnel_id 4"}]}}), None),
            (json!({"error": {"code": -32602, "message": "bad params"}}), None),
        ] {
            assert_eq!(tool_about(&answer), want, "{answer}");
        }
    }
}
