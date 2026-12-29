//! Router 組裝與中介層。/ Router assembly and middleware.

use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing::Instrument;

use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

use crate::access_change::Actor;
use crate::api;
use crate::api::doc::ApiDoc;
use crate::error::ApiError;
use crate::state::AppState;
use crate::ws;

/// 所有 REST 路由；`OpenApiRouter` 在收集路由的同時產生 OpenAPI path items。
/// Every REST route; the `OpenApiRouter` collects the OpenAPI path items as a side effect.
fn api_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .merge(api::auth::router())
        .merge(api::api_tokens::router())
        .merge(api::machine_tokens::router())
        .merge(api::tunnels::router())
        .merge(api::usernames::router())
        .merge(api::user_keys::router())
        .merge(api::device_keys::router())
        .merge(api::groups::router())
        .merge(api::reverse_keys::router())
        .merge(api::scripts::router())
        .merge(api::sharing::router())
        .merge(api::sessions::router())
        .merge(api::recordings::router())
        .merge(api::terminal_detach::router())
        .merge(api::step_up::router())
        .merge(api::access_requests::router())
        .merge(api::command_rules::router())
        .merge(api::snippets::router())
        .merge(api::webhooks::router())
        .merge(api::users::router())
        .merge(api::access::router())
        .merge(api::personal_groups::router())
        .merge(api::site_settings::router())
        .merge(api::logs::router())
        .merge(api::sftp::router())
        .merge(api::remote_browser::router())
        .merge(api::browser::router())
        .merge(api::proxy::router())
        .merge(api::desktop::router())
        .merge(api::rustdesk::router())
        .merge(api::credentials::router())
        .merge(api::host_keys::router())
        .merge(api::device_install::router())
        .merge(api::oauth::router())
        .merge(api::oidc::router())
        .merge(api::ai::router())
        .merge(api::mfa::router())
        .merge(api::passwords::router())
        .merge(api::registrations::router())
        .merge(api::sign_ins::router())
        .merge(api::web_sessions::router())
        .merge(api::whoami::router())
        .merge(api::app::router())
        .merge(api::health::router())
        .merge(api::health_stats::router())
        .merge(api::carriers::router())
        .merge(api::datasets::router())
        .merge(api::address_sources::router())
        .merge(api::ssh_host::router())
        .merge(api::lan::router())
        .merge(api::lan_files::router())
        .merge(api::join::router())
        .merge(api::rejoin_run::router())
        .merge(api::terminal_profile::router())
        .merge(api::shell_history::router())
        .merge(api::terminal_schemes::router())
        .merge(api::notify_prefs::router())
        .merge(api::push::router())
}

/// 完整的 OpenAPI 文件（不需要 AppState；`telepy-server openapi` 子命令與測試用）。
/// The full OpenAPI document; needs no state (used by the `openapi` subcommand and tests).
pub fn openapi() -> utoipa::openapi::OpenApi {
    api_router().split_for_parts().1
}

/// 這些範圍的請求改的是整個網站、別人的帳號、一種進得了帳號的方式，或哪把金鑰進得了哪台裝置。每一個改動在稽核日誌都有一行
/// （`tests/admin_log.rs` 照這張表一條一條路由地查），而且一旦開始就做完（[`finished`]）。寫的是路由在 API 文件裡的樣子，比的是開頭。
/// Requests in these areas change the whole site, somebody else's account, a way into an account, or which key gets into which
/// device. Each change has its line in the audit log (`tests/admin_log.rs` goes through the routes of this list one by one), and
/// what has begun is finished ([`finished`]). These are the beginnings of the routes as the API document writes them.
pub const ON_THE_RECORD: &[&str] = &[
    "/api/access/",
    "/api/auth/",
    "/api/command-rules",
    "/api/notifications/defaults",
    "/api/oauth/",
    "/api/reverse/server/{id}/authorized-keys/",
    "/api/reverse/server/{id}/device-keys",
    "/api/reverse/server/{id}/group",
    "/api/reverse/tunnel-groups",
    "/api/reverse/user/key-groups",
    "/api/reverse/user/keys",
    "/api/scim/",
    "/api/site/",
    "/api/snippets",
    "/api/user/",
    "/api/webhooks",
];

/// 這些區裡沒有人在聽就停下來的：同步自己會做完（`api::device_keys::sync_now`），後面再到裝置上讀一次檔案只是給開著的面板看。沒有哪一行會因此少掉。
/// What stops in those areas when nobody listens any more: the sync finishes by itself (`api::device_keys::sync_now`), and reading the files on
/// the device once more after it is only for the panel that is open. No line is lost by it.
pub const WHILE_SOMEBODY_LISTENS: &[&str] = &["/api/reverse/server/{id}/device-keys/sync"];

pub fn build(state: AppState) -> Router {
    // Django：CORS_ALLOW_ALL_ORIGINS + CORS_ALLOW_CREDENTIALS → 回應 echo Origin。
    // tower-http 不允許 `*` 搭配 credentials，所以用 mirror（語意相同）。
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::mirror_request())
        .allow_methods(AllowMethods::mirror_request())
        .allow_headers(AllowHeaders::mirror_request())
        .allow_credentials(true)
        .expose_headers([header::CONTENT_DISPOSITION, header::WWW_AUTHENTICATE, header::HeaderName::from_static("mcp-session-id")]);

    let (mut rest, openapi) = api_router().split_for_parts();
    rest = rest.route("/healthz", get(healthz));
    // Swagger UI 沿用 Django 時代的路徑；spec 在 /api/openapi.json。兩者都要登入（見 api/doc.rs）。開關
    // （OPENAPI_ENABLED / 網站設定）每個請求讀，關掉時整組回 404。
    // Login-gated Swagger UI + spec (see api/doc.rs); the switch (OPENAPI_ENABLED / the site setting) is read per
    // request and answers 404 for both while off.
    rest = rest.merge(api::doc::router(&openapi).route_layer(axum::middleware::from_fn_with_state(state.clone(), openapi_gate)));
    // 下載（檔案 / zip）不壓縮：資料過了隧道才到這裡，壓縮只是吃 CPU，還會拿掉 Content-Length（瀏覽器就沒有進度）。
    // Downloads (files / zips) are not compressed: it only costs CPU here and drops Content-Length (no progress bar).
    let compress = CompressionLayer::new().compress_when(
        DefaultPredicate::new().and(NotForContentType::const_new("application/octet-stream")).and(NotForContentType::const_new("application/zip")),
    );
    // `key_sources`：金鑰 / 群組 / 裝置清單的寫入成功後，通知同一個人的其他分頁重讀（`api::notify`）。
    // `key_sources`: after a successful write to keys, groups or a device's list, the person's other tabs are told to
    // read again (`api::notify`).
    let rest = rest
        .layer(compress)
        .layer(axum::middleware::from_fn_with_state(state.clone(), api::notify::key_sources))
        .layer(axum::middleware::from_fn_with_state(state.clone(), token_calls))
        .layer(axum::middleware::from_fn_with_state(state.clone(), ssh_host_guard));

    // WebSocket 與 MCP 路由不掛壓縮層（升級回應沒有 body；MCP 可能回 SSE 串流）。
    // No compression on WebSockets (no body) or MCP (may stream SSE).
    Router::new()
        .merge(rest)
        .merge(ws::router())
        .merge(crate::mcp::router(state.clone()))
        // SCIM 帳號同步（自己的權杖、不在 OpenAPI 裡）。/ SCIM provisioning (its own tokens; not in the OpenAPI document).
        .merge(crate::scim::api::router())
        .layer(axum::middleware::from_fn(finished))
        .layer(cors)
        // 後端的每個回應：瀏覽器不猜內容型別（JSON、下載、錄影檔都不會被當成網頁），也不能被放進任何 iframe
        // （後端自己唯一的網頁是 Swagger UI）。handler 自己設過的不蓋掉。
        // Every backend response: no MIME sniffing (JSON, downloads and recordings are never rendered as a page) and
        // no framing at all (the backend's only page is Swagger UI). A header a handler set itself is kept.
        .layer(SetResponseHeaderLayer::if_not_present(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::if_not_present(header::X_FRAME_OPTIONS, header::HeaderValue::from_static("DENY")))
        // 請求的 span 只記方法與路徑，路徑裡的加入 token 遮掉（舊腳本把它放在網址裡；debug 等級會寫進 log）。
        // The request span carries the method and the path only, with join tokens masked (older scripts put them in
        // the URL, and the debug level writes spans to the log).
        .layer(TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<axum::body::Body>| {
            tracing::debug_span!("request", method = %req.method(), path = %crate::join::redact_tokens(req.uri().path()))
        }))
        .with_state(state)
}

/// 委派 token（個人 API token / OAuth app）打的 REST 請求：每一個都進呼叫紀錄（`api_calls`，路由樣板、狀態、耗時；
/// 背景批次寫入）；通過檢查的寫入另外記一筆 `token_call` gateway 事件，Logs 頁上看得到「誰透過哪把 token 做了什麼」
/// （handler 自己的事件照常寫）。`/api/ai/` 有自己的稽核，不寫 gateway 事件。
/// Every REST request made with a delegated token goes into the call log (route template, status, duration; written
/// in the background); writes that passed the checks also get a `token_call` gateway event. `/api/ai/` has its own
/// audit trail, so no gateway event there.
/// 用 SSH 主機的名稱看網頁時擋住登入（`ssh_host::arrives_on_ssh_host`）：那個名稱只是給 SSH 用的，網頁在 `PUBLIC_URL`。
/// 只擋會建立登入的端點（登入、註冊、續期），回 421 + 正確的網址；其他請求不動，設定不全時完全不擋。
/// Refuse sign-ins through the SSH host's name: that name is for SSH, the web lives at PUBLIC_URL. Only the endpoints
/// that create or renew a sign-in get 421 + the right address; anything else passes, and nothing is blocked unless
/// both names are configured and differ.
async fn ssh_host_guard(axum::extract::State(state): axum::extract::State<AppState>, req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    const SIGN_IN: &[&str] = &["/api/auth/token", "/api/auth/token/refresh", "/api/auth/google/token", "/api/auth/passkey/login", "/api/auth/register", "/api/auth/oidc/redeem"];
    if req.method() == axum::http::Method::POST && SIGN_IN.contains(&req.uri().path()) {
        let public = state.config.public_base();
        let web = crate::ssh_host::web_host(public.as_deref());
        let ssh = state.config.ssh_host();
        let here = crate::ssh_host::request_host(req.headers());
        if crate::ssh_host::arrives_on_ssh_host(here.as_deref(), web.as_deref(), ssh.as_deref()) {
            let body = serde_json::json!({ "error": "This address is Telepy's SSH host; sign in at the web address.", "code": "ssh_host", "public_url": public });
            return (axum::http::StatusCode::MISDIRECTED_REQUEST, axum::Json(body)).into_response();
        }
    }
    next.run(req).await
}

async fn token_calls(axum::extract::State(state): axum::extract::State<AppState>, mut req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let slot = crate::auth::extractor::TokenCallSlot::default();
    req.extensions_mut().insert(slot.clone());
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let template = req.extensions().get::<axum::extract::MatchedPath>().map(|m| m.as_str().to_string());
    let started = std::time::Instant::now();
    let mut resp = next.run(req).await;
    if let Some(call) = slot.get() {
        let caller = &call.caller;
        // 這把 token 什麼時候到期：CLI 在快到期時提醒（不用多問一次）。/ When this token expires: the CLI warns when it is close (no extra request).
        if let Some(at) = caller.token_expires.as_deref().and_then(|v| axum::http::HeaderValue::from_str(v).ok()) {
            resp.headers_mut().insert(axum::http::HeaderName::from_static("telepy-token-expires"), at);
        }
        let status = resp.status().as_u16();
        // 只是問問的那一次什麼都沒做，被拒絕的也一樣：不寫事件，呼叫紀錄看得出來。/ A request that only asked did nothing, refused or not: no event, and the call log tells it apart.
        let route = format!("{}{}", template.unwrap_or_else(|| path.clone()), if call.only_asks { "?dry_run=true" } else { "" });
        state.api_calls.record(crate::api_calls::NewCall {
            at: crate::util::now_db(),
            user_id: caller.user.id,
            token_id: caller.credential.token_id(),
            grant_id: caller.credential.grant_id(),
            client_name: caller.client_name.clone(),
            kind: "rest",
            method: method.to_string(),
            route,
            tunnel_id: call.tunnel_id,
            status: i64::from(status),
            duration_ms: started.elapsed().as_millis() as i64,
            ip: caller.ip.clone(),
            error: None,
        });
        if call.passed && !call.only_asks && !matches!(method, axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS) && !path.starts_with("/api/ai/") {
            let msg = format!("{}: {method} {} → {status}", Actor::delegated(caller), crate::join::redact_tokens(&path));
            state.gateway.event("token_call", None, None, call.tunnel_id, msg).await;
        }
    }
    resp
}

/// 這條路由的請求一旦開始就做完嗎（[`finished`]）。/ Whether a request of this route is finished once it has begun ([`finished`]).
fn is_finished(route: &str) -> bool {
    ON_THE_RECORD.iter().any(|area| route.starts_with(area)) && !WHILE_SOMEBODY_LISTENS.contains(&route)
}

/// 連線一斷（關掉分頁、前面的代理不等了），axum 就丟掉處理到一半的請求：東西改了，那一行還沒寫。[`ON_THE_RECORD`] 的請求在自己的
/// task 裡跑，連最後那一行一起做完。其他的照舊：上傳、等待、掃描本來就該在沒有人聽的時候停下來。
/// When the connection goes (a closed tab, a proxy that gave up), axum drops the request half done: the change is made and its
/// line isn't written. What is [`ON_THE_RECORD`] runs in a task of its own, to the end, its line included. The rest stays as it
/// was: an upload, a wait or a scan ought to stop when nobody listens any more.
async fn finished(req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let route = req.extensions().get::<axum::extract::MatchedPath>().map_or("", |route| route.as_str());
    if !is_finished(route) {
        return next.run(req).await;
    }
    api::detached::to_the_end(next.run(req).in_current_span()).await.unwrap_or_else(|e| {
        tracing::error!(error = %e, "a request's task failed");
        ApiError::internal(format!("The work stopped unexpectedly: {e}")).into_response()
    })
}

/// API 文件關掉時回 404（跟沒有這條路由一樣）。/ 404 while the API docs are off, as if the route didn't exist.
async fn openapi_gate(axum::extract::State(state): axum::extract::State<AppState>, req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    if !state.config.openapi_on() {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    next.run(req).await
}

async fn healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

#[cfg(test)]
mod tests {
    use super::is_finished;

    #[test]
    fn what_changes_who_gets_in_is_finished_and_a_wait_is_not() {
        let cases = [
            ("/api/reverse/server/{id}/device-keys/{key_id}", true),
            ("/api/reverse/user/keys/{id}", true),
            ("/api/user/users/{id}", true),
            // 後面那一次讀裝置只給開著的面板看。/ The second look at the device is only for an open panel.
            ("/api/reverse/server/{id}/device-keys/sync", false),
            ("/api/reverse/server/{id}/lan/scan", false),
            ("/api/sftp/upload/{id}/{username}", false),
            // 沒有對到路由的。/ What matched no route.
            ("", false),
        ];
        for (route, finished) in cases {
            assert_eq!(is_finished(route), finished, "{route}");
        }
    }
}
