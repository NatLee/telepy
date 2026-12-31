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

/// 這些範圍的請求改的是整個網站、別人的帳號、一種進得了帳號的方式，或一條通道：它本身、誰能用、哪把金鑰進得去、後面的區網、誰的連線
/// 結束了。每一個改動在稽核日誌都有一行，而且一旦開始就做完（[`finished`]）。寫的是路由在 API 文件裡的樣子，比的是開頭。
/// `tests/every_write.rs` 一條一條路由地查：會留一行的都要在這裡，或本來就在自己的 task 裡跑。
/// Requests in these areas change the whole site, somebody else's account, a way into an account, or a tunnel: itself, who may use
/// it, which key gets in, the LAN behind it, whose session ended. Each change has its line in the audit log, and what has begun is
/// finished ([`finished`]). These are the beginnings of the routes as the API document writes them. `tests/every_write.rs` goes
/// through the routes one by one: whatever leaves a line has to be in here, or run in a task of its own.
pub const ON_THE_RECORD: &[&str] = &[
    "/api/access/",
    "/api/ai/sessions/",
    "/api/auth/",
    "/api/command-requests/",
    "/api/command-rules",
    "/api/notifications/defaults",
    "/api/oauth/",
    "/api/recordings/",
    "/api/reverse/access-requests/",
    "/api/reverse/server/desktop/",
    "/api/reverse/server/keys",
    "/api/reverse/server/rustdesk/",
    "/api/reverse/server/usernames",
    "/api/reverse/server/{id}/access-requests",
    "/api/reverse/server/{id}/authorized-keys/",
    "/api/reverse/server/{id}/command-rules",
    "/api/reverse/server/{id}/default-username",
    "/api/reverse/server/{id}/device-keys",
    "/api/reverse/server/{id}/group",
    "/api/reverse/server/{id}/host-key",
    "/api/reverse/server/{id}/labels",
    "/api/reverse/server/{id}/lan/",
    "/api/reverse/server/{id}/machine-tokens",
    "/api/reverse/server/{id}/recording",
    "/api/reverse/server/{id}/step-up",
    "/api/reverse/server/{id}/terminal-detach",
    "/api/reverse/tunnel-groups",
    "/api/reverse/user/key-groups",
    "/api/reverse/user/keys",
    "/api/scim/",
    "/api/sessions/",
    "/api/sftp/delete/",
    "/api/sftp/text/",
    "/api/site/",
    "/api/snippets",
    "/api/user/",
    "/api/webhooks",
    "/tunnels/share/",
    "/tunnels/unshare/",
    "/tunnels/update-permission/",
];

/// 這些區裡沒有人在聽就停下來的；沒有哪一行會因此少掉。同步自己會做完（`api::device_keys::sync_now`），後面再到裝置上讀一次檔案只是給開著的面板看。區網主機的
/// 檔案還在登入時，要它的人走了就不開了；開好的那一刻起在自己的 task 裡（`api::lan_files::open_for`）。
/// What stops in those areas when nobody listens any more; no line is lost by it. The sync finishes by itself (`api::device_keys::sync_now`), and reading
/// the files on the device once more after it is only for the panel that is open. While a LAN host's files are still being logged in to, they are not
/// opened once whoever asked is gone; from the moment they are open the rest has a task of its own (`api::lan_files::open_for`).
pub const WHILE_SOMEBODY_LISTENS: &[&str] = &["/api/reverse/server/{id}/device-keys/sync", "/api/reverse/server/{id}/lan/hosts/{host_id}/files"];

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

/// 委派 token（個人 API token / OAuth app）打的 REST 請求：每一個都進呼叫紀錄（`api_calls`，路由樣板、狀態、耗時；
/// 背景批次寫入）；通過檢查的寫入另外記一筆 `token_call` gateway 事件，Logs 頁上看得到「誰透過哪把 token 做了什麼」
/// （handler 自己的事件照常寫）。`/api/ai/` 有自己的稽核，不寫 gateway 事件。沒有人等到回答的寫入一樣記，見 [`TokenRequest`]。
/// Every REST request made with a delegated token goes into the call log (route template, status, duration; written
/// in the background); writes that passed the checks also get a `token_call` gateway event. `/api/ai/` has its own
/// audit trail, so no gateway event there. A write nobody waited for is written down as well, see [`TokenRequest`].
async fn token_calls(axum::extract::State(state): axum::extract::State<AppState>, mut req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let slot = crate::auth::extractor::TokenCallSlot::default();
    req.extensions_mut().insert(slot.clone());
    let template = req.extensions().get::<axum::extract::MatchedPath>().map(|m| m.as_str().to_string());
    let mut request = TokenRequest { state, slot, method: req.method().clone(), path: req.uri().path().to_string(), template, started: std::time::Instant::now(), answered: false };
    let mut resp = next.run(req).await;
    request.answered = true;
    if let Some(call) = request.slot.get() {
        // 這把 token 什麼時候到期：CLI 在快到期時提醒（不用多問一次）。/ When this token expires: the CLI warns when it is close (no extra request).
        if let Some(at) = call.caller.token_expires.as_deref().and_then(|v| axum::http::HeaderValue::from_str(v).ok()) {
            resp.headers_mut().insert(axum::http::HeaderName::from_static("telepy-token-expires"), at);
        }
        let status = resp.status().as_u16();
        if let Some(line) = request.record(&call, status, None) {
            request.state.gateway.event_about(Some(call.caller.user.id), "token_call", None, None, call.tunnel_id, line).await;
        }
    }
    resp
}

/// 用委派 token 打的一個請求，要記下它的時候用得到的都在這裡。有回答的由 [`token_calls`] 記。沒有的（要它的人先走了，處理到一半被丟掉：上傳、[`WHILE_SOMEBODY_LISTENS`]）
/// 丟掉的那一刻由它自己記：做到哪裡說不準，但是問過、也通過了檢查。只有寫入，讀到一半沒有人要的什麼都沒動。
/// A request made with a delegated token, and all that writing it down takes. One with an answer is written down by [`token_calls`]. One without (whoever asked went first, and
/// it was dropped half done: an upload, [`WHILE_SOMEBODY_LISTENS`]) writes itself down the moment it is dropped: how far it got can't be said, but it was asked for, and it
/// had passed the checks. Writes only: a read nobody wanted any more has touched nothing.
struct TokenRequest {
    state: AppState,
    slot: crate::auth::extractor::TokenCallSlot,
    method: axum::http::Method,
    path: String,
    template: Option<String>,
    started: std::time::Instant,
    answered: bool,
}

impl TokenRequest {
    fn writes(&self) -> bool {
        !matches!(self.method, axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS)
    }

    /// 記進呼叫紀錄；稽核日誌也該有一行的，回那一行。`why`：沒有回答的話，為什麼。
    /// Puts it into the call log, and answers the line the audit log should have, if any. `why`: when there was no answer, the reason.
    fn record(&self, call: &crate::auth::extractor::TokenCall, status: u16, why: Option<&str>) -> Option<String> {
        let caller = &call.caller;
        // 只是問問的那一次什麼都沒做，被拒絕的也一樣：不寫事件，呼叫紀錄看得出來。/ A request that only asked did nothing, refused or not: no event, and the call log tells it apart.
        let route = format!("{}{}", self.template.as_deref().unwrap_or(&self.path), if call.only_asks { "?dry_run=true" } else { "" });
        self.state.api_calls.record(crate::api_calls::NewCall {
            at: crate::util::now_db(),
            user_id: caller.user.id,
            token_id: caller.credential.token_id(),
            grant_id: caller.credential.grant_id(),
            client_name: caller.client_name.clone(),
            kind: "rest",
            method: self.method.to_string(),
            route,
            tunnel_id: call.tunnel_id,
            status: i64::from(status),
            duration_ms: self.started.elapsed().as_millis() as i64,
            ip: caller.ip.clone(),
            error: why.map(str::to_string),
        });
        let told = call.passed && !call.only_asks && self.writes() && !self.path.starts_with("/api/ai/");
        let came_of_it = why.map_or_else(|| status.to_string(), str::to_string);
        told.then(|| format!("{}: {} {} → {came_of_it}", Actor::delegated(caller), self.method, crate::join::redact_tokens(&self.path)))
    }
}

impl Drop for TokenRequest {
    fn drop(&mut self) {
        if self.answered || !self.writes() {
            return;
        }
        let (Some(call), Ok(runtime)) = (self.slot.get(), tokio::runtime::Handle::try_current()) else { return };
        let (status, why) = if std::thread::panicking() { (500, "the work stopped unexpectedly") } else { (499, "nobody waited for the answer") };
        if let Some(line) = self.record(&call, status, Some(why)) {
            let gateway = self.state.gateway.clone();
            runtime.spawn(async move { gateway.event_about(Some(call.caller.user.id), "token_call", None, None, call.tunnel_id, line).await });
        }
    }
}

/// 這條路由的請求一旦開始就做完嗎（[`finished`]）。/ Whether a request of this route is finished once it has begun ([`finished`]).
pub fn is_finished(route: &str) -> bool {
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
            ("/api/reverse/server/keys/{id}", true),
            ("/api/reverse/server/{id}/lan/hosts/{host_id}/wake", true),
            ("/api/reverse/server/{id}/lan/hosts/{host_id}/check", true),
            ("/api/sessions/{id}", true),
            // 跑過什麼指令要記下來，不管要它的人有沒有等到最後。/ What ran is written down, whether or not the caller waited for it.
            ("/api/ai/sessions/{id}/exec", true),
            ("/tunnels/unshare/{id}/{uid}", true),
            // 後面那一次讀裝置只給開著的面板看。/ The second look at the device is only for an open panel.
            ("/api/reverse/server/{id}/device-keys/sync", false),
            // 還在登入區網主機時人走了，就不登入了；登進去以後的在自己的 task 裡。/ Whoever goes while a LAN host is being logged in to ends that; what follows the
            // login runs in a task of its own.
            ("/api/reverse/server/{id}/lan/hosts/{host_id}/files", false),
            // 開到一半沒有人要了，就不要留一個沒有人用的 session。/ A session nobody waits for any more isn't left open.
            ("/api/ai/sessions", false),
            ("/api/sftp/upload/{id}/{username}", false),
            // 沒有對到路由的。/ What matched no route.
            ("", false),
        ];
        for (route, finished) in cases {
            assert_eq!(is_finished(route), finished, "{route}");
        }
    }
}
