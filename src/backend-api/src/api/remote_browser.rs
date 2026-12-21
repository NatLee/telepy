//! `/api/reverse/server/{id}/remote-browser/start`、`/remote-browser/{sid}/{stop,ping}`（browse_views.py）。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use super::AppJson;
use crate::auth::AuthUser;
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::permissions::{self, Permission};
use crate::remote_browser::StartError;
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};
use crate::util::json_str;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(start))
        .routes(routes!(ports))
        .routes(routes!(check))
        .routes(routes!(stop))
        .routes(routes!(open_tab))
        .routes(routes!(ping))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/remote-browser/start", tag = "Remote Browser", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::RemoteBrowserStartRequest, responses((status = 200, description = "Session started; connect the KasmVNC client to ws_path", body = super::schemas::RemoteBrowserSession), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 500, description = "code = device_offline when the SOCKS proxy never came up; device_changed when the tunnel's port or device changed while starting", body = super::schemas::RemoteBrowserError)))]
async fn start(State(state): State<AppState>, AuthUser(user): AuthUser, headers: axum::http::HeaderMap, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let tunnel = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !permissions::check_access(&state.db, user.id, &tunnel, Permission::View).await? {
        return Err(ApiError::forbidden("Permission denied"));
    }
    super::step_up::check(&state, user.id, &tunnel, &headers)?;
    let allowed = permissions::allowed_usernames(&state.db, user.id, &tunnel).await?;
    let username = match json_str(&body, "username").filter(|u| !u.is_empty()) {
        Some(u) => {
            if !allowed.iter().any(|a| a.username == u) {
                return Err(ApiError::forbidden("Username not authorized"));
            }
            u
        }
        None => {
            let default = tunnel.default_username_id.and_then(|d| allowed.iter().find(|a| a.id == d));
            match default.or_else(|| allowed.first()) {
                Some(a) => a.username.clone(),
                None => return Err(ApiError::forbidden("No authorized target user available")),
            }
        }
    };
    // 一開始要打開的網址（區網主機的網頁）：只收 http / https。/ The page to open first (a LAN host's web page): http / https only.
    let url = match json_str(&body, "url").filter(|u| !u.trim().is_empty()) {
        Some(u) => Some(crate::ai::browser::normalize_url(&u).map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": e, "code": "bad_url" })))?),
        None => None,
    };
    // 開始畫面的進度：每一步送給按下開始的人，帶著瀏覽器給的 `progress_id`（同一條隧道開兩個分頁也分得開）。
    // Start progress goes to the person starting it, tagged with the tab's `progress_id` (two tabs on one tunnel stay apart).
    let progress_id: Option<String> = json_str(&body, "progress_id").filter(|p| !p.is_empty() && p.len() <= 64 && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    let hub = state.hub.clone();
    let on = move |step: &'static str, phase: &'static str, extra: Value| {
        let Some(pid) = &progress_id else { return };
        let mut msg = json!({ "action": "REMOTE-BROWSER-PROGRESS", "tunnel_id": id, "progress_id": pid, "step": step, "state": phase });
        if let (Some(m), Some(e)) = (msg.as_object_mut(), extra.as_object()) {
            m.extend(e.clone());
        }
        hub.notify_user(user.id, &msg);
    };
    // 剪貼簿跟遠端桌面同一套：網站設定 `desktop_clipboard` 是上限，個人設定是選擇，取窄的那個。以前遠端瀏覽器不看
    // 這個上限，雙向一律開著。/ The clipboard follows the remote desktop's rule: the site setting is the ceiling, the
    // person's setting the choice, the narrower wins. The remote browser used to ignore the ceiling: both ways, always.
    let clipboard = crate::remote_browser::clipboard_for(&state.db, user.id).await?;
    match state.remote_browser.start_observed(&state, user.id, &username, crate::ports::Device::of(&tunnel), url, clipboard, on).await {
        Ok(v) => Ok(Json(v)),
        Err(StartError::Coded { message, code }) => Err(ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": message, "code": code }))),
        Err(StartError::Other(message)) => Err(ApiError::internal(message)),
    }
}

fn ports_error(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// 用哪個裝置帳號問：這個人能用的（沒有 = 403 `no_account`；指定了別的 = 400 `username`），裝置離線 = 400 `device_offline`。
/// The device account to ask as (none = 403 `no_account`; one not allowed = 400 `username`); offline = 400 `device_offline`.
async fn ports_account(state: &AppState, user: &crate::db::users::User, t: &crate::db::tunnels::Tunnel, username: Option<&str>) -> ApiResult<String> {
    let allowed = permissions::allowed_usernames(&state.db, user.id, t).await?;
    if allowed.is_empty() {
        return Err(ports_error(StatusCode::FORBIDDEN, "no_account", "You have no account you may use on this device."));
    }
    let username = permissions::choose_username(&allowed, t.default_username_id, username, &t.host_friendly_name).map_err(|e| ports_error(StatusCode::BAD_REQUEST, "username", e))?;
    if let Some(listen) = state.status.listen_ports() {
        if !u16::try_from(t.reverse_port).map(|p| listen.contains(&p)).unwrap_or(false) {
            return Err(ports_error(StatusCode::BAD_REQUEST, "device_offline", format!("The device '{}' is offline.", t.host_friendly_name)));
        }
    }
    Ok(username)
}

/// 確認時送的 User-Agent：跟區網掃描的辨識同一個（站台設定 `lan_scan_user_agent`）。/ The same User-Agent as the scan's identify.
async fn check_user_agent(state: &AppState) -> ApiResult<String> {
    Ok(crate::lan::fingerprint::user_agent(&db::settings::get_solo(&state.db).await?.lan_scan_user_agent))
}

/// 一次確認幾個 port、全部最多等多久（`?check=true`：CLI / MCP 一次要完整的答案）。
/// Ports checked at once and the whole wait (`?check=true`: the CLI and MCP want the full answer in one go).
const CHECK_CONCURRENCY: usize = 4;
const CHECK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
/// 一台裝置同時最多幾個確認（不管誰、從哪裡問：面板、CLI、MCP 加起來）；排不到位子等多久就放棄。
/// At most this many checks run against one device at once, whoever asks (panel, CLI and MCP together); how long a
/// check waits for a slot before giving up.
const CHECKS_PER_DEVICE: usize = 4;
const CHECK_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

static CHECK_SLOTS: std::sync::LazyLock<dashmap::DashMap<i64, std::sync::Arc<tokio::sync::Semaphore>>> = std::sync::LazyLock::new(dashmap::DashMap::new);

/// 排一個這台裝置的確認位子（等不到 = None）。/ A check slot on this device (None = none came free in time).
async fn check_slot(reverse_port: i64) -> Option<tokio::sync::OwnedSemaphorePermit> {
    let sem = CHECK_SLOTS.entry(reverse_port).or_insert_with(|| std::sync::Arc::new(tokio::sync::Semaphore::new(CHECKS_PER_DEVICE))).clone();
    tokio::time::timeout(CHECK_SLOT_WAIT, sem.acquire_owned()).await.ok()?.ok()
}

/// 裝置自己現在在聽哪些 port，給瀏覽器面板 / `telepy browse ports` / MCP `browser_ports` 看：用這個人的裝置帳號跑一次
/// 掃描用的那個唯讀指令（`ss` / `netstat` / `lsof`，再來 PowerShell），不存檔；上次掃描存下來的標題拿來標名字。
/// 照 port 猜 scheme 的（`guess`）在 `check` 時用同一個帳號從裝置連過去確認（[`crate::lan::scan::check_own_web`]），
/// 不 `check` 就什麼都不探測（面板自己一個一個確認，見 `check_port`）。呼叫的人已經看過 VIEW（與 step-up）。
/// The ports the device itself listens on right now, for the browser panel / `telepy browse ports` / MCP
/// `browser_ports`: one run of the scan's read-only command (`ss` / `netstat` / `lsof`, then PowerShell) as this
/// person's device account; nothing is stored, and the titles the last scan kept name the ports. With `check`, the ports
/// whose scheme is a guess are checked from the device as the same account; without it nothing is probed (the panel
/// checks them one by one, see `check_port`). The caller has checked VIEW (and step-up).
pub async fn device_ports(state: &AppState, user: &crate::db::users::User, t: &crate::db::tunnels::Tunnel, username: Option<&str>, check: bool) -> ApiResult<Value> {
    use crate::lan::device_self;
    let username = ports_account(state, user, t, username).await?;
    let run = |cmd: String| {
        let state = state.clone();
        let username = username.clone();
        async move {
            match state.pool.session_channel(&state, crate::ports::Device::of(t), &username).await {
                Ok((_lease, ch)) => crate::ssh::exec::run_on(ch, &cmd, std::time::Duration::from_secs(10), 256 * 1024).await.map(|r| r.stdout.text).map_err(|e| format!("{e:#}")),
                Err(e) => Err(format!("cannot log in to the device as {username}: {e:#}")),
            }
        }
    };
    let mut listening = device_self::parse_listening(&run(device_self::LISTEN_POSIX.into()).await.map_err(|e| ports_error(StatusCode::BAD_GATEWAY, "ports_failed", e))?);
    if listening.is_empty() {
        listening = device_self::parse_listening(&run(device_self::listen_windows()).await.unwrap_or_default());
    }
    // 上次掃描看到的裝置自己的服務（標題、協定）。/ What the last scan saw on the device itself (titles, protocols).
    let own = db::lan::hosts_for_tunnel(&state.db, t.id).await?.into_iter().find(|h| h.source == "self");
    let seen = own.as_ref().map(|h| h.service_list()).unwrap_or_default();
    let mut ports = device_self::browse_ports(&listening, &seen);
    if check && ports.iter().any(|p| p.guess) {
        check_guesses(state, crate::ports::Device::of(t), &username, &mut ports).await?;
    }
    Ok(json!({
        "tunnel_id": t.id,
        "username": username,
        // 裝置上沒有任何一個列得出 port 的工具。/ No tool on the device could list its ports.
        "listed": !listening.is_empty(),
        "scanned": own.is_some(),
        "ports": ports,
    }))
}

/// 把猜的那些一起確認（同時 [`CHECK_CONCURRENCY`] 個，全部最多 [`CHECK_DEADLINE`]；來不及的照舊是猜的）。連不上裝置
/// 就全部照舊，清單本身已經拿到了。
/// Check the guessed ones together ([`CHECK_CONCURRENCY`] at once, [`CHECK_DEADLINE`] in all; the late ones stay
/// guesses). If the device can't be reached they all stay guesses: the list itself is already in hand.
async fn check_guesses(state: &AppState, dev: crate::ports::Device, username: &str, ports: &mut [crate::lan::device_self::BrowsePort]) -> ApiResult<()> {
    use futures::stream::{self, StreamExt};
    let user_agent = check_user_agent(state).await?;
    let Ok(lease) = state.pool.acquire(state, dev, username).await else { return Ok(()) };
    let handle = lease.device();
    let user_agent = user_agent.as_str();
    let wanted: Vec<u16> = ports.iter().filter(|p| p.guess).map(|p| p.port).collect();
    let mut results = stream::iter(wanted)
        .map(|port| async move {
            let _slot = check_slot(dev.port).await?;
            Some(crate::lan::device_self::port_check(port, crate::lan::scan::check_own_web(handle, port, user_agent).await.as_ref()))
        })
        .buffer_unordered(CHECK_CONCURRENCY)
        .filter_map(std::future::ready);
    let _ = tokio::time::timeout(CHECK_DEADLINE, async {
        while let Some(c) = results.next().await {
            if let Some(p) = ports.iter_mut().find(|p| p.port == c.port) {
                p.apply(&c);
            }
        }
    })
    .await;
    crate::lan::device_self::sort_ports(ports);
    Ok(())
}

/// 確認裝置自己的一個 port 是 http 還是 https 的網頁（遠端瀏覽器面板對「猜測」的 port 一個一個問，答案回來就換上）。
/// 用這個人的裝置帳號從裝置連 localhost（跟瀏覽器會走的路一樣），送一個 `GET /`；什麼都不存。
/// Check whether one of the device's own ports is an http or an https page (the remote browser panel asks about its
/// guessed ports one by one and swaps each answer in). Connects to localhost from the device as this person's account
/// (the way the browser itself would go) and sends one `GET /`; nothing is stored.
pub async fn check_port(state: &AppState, user: &crate::db::users::User, t: &crate::db::tunnels::Tunnel, username: Option<&str>, port: u16) -> ApiResult<Value> {
    let username = ports_account(state, user, t, username).await?;
    // 瀏覽器打不開、或什麼都不能送的 port：不連，直接說沒有網頁。/ Ports the browser can't open or nothing may be sent to: no page, nothing sent.
    if !crate::lan::device_self::may_be_web(port) {
        return Ok(serde_json::to_value(crate::lan::device_self::port_check(port, None)).unwrap_or(Value::Null));
    }
    let user_agent = check_user_agent(state).await?;
    let _slot = check_slot(t.reverse_port).await.ok_or_else(|| ports_error(StatusCode::SERVICE_UNAVAILABLE, "busy", "Too many checks on this device right now; try again in a moment."))?;
    let lease = state.pool.acquire(state, crate::ports::Device::of(t), &username).await.map_err(|e| ports_error(StatusCode::BAD_GATEWAY, "check_failed", format!("cannot log in to the device as {username}: {e:#}")))?;
    let found = crate::lan::scan::check_own_web(lease.device(), port, &user_agent).await;
    Ok(serde_json::to_value(crate::lan::device_self::port_check(port, found.as_ref())).unwrap_or(Value::Null))
}

#[derive(serde::Deserialize)]
struct PortsQuery {
    username: Option<String>,
    /// 一起確認猜的 scheme（CLI / MCP）。/ Check the guessed schemes too (the CLI and MCP).
    #[serde(default)]
    check: bool,
}

#[utoipa::path(get, path = "/api/reverse/server/{id}/remote-browser/ports", tag = "Remote Browser", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("username" = Option<String>, Query, description = "Device account to ask as; omit for the tunnel's default"), ("check" = Option<bool>, Query, description = "Also connect to each port whose scheme is a guess (`guess: true`) and say what answered (up to 10 s); default false = nothing is probed")), responses((status = 200, description = "The ports the device listens on right now, web pages first; `url` is what the remote browser would open", body = super::schemas::RemoteBrowserPorts), (status = 400, description = "code = device_offline | username", body = super::schemas::ErrorBody), (status = 403, description = "code = no_account", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 502, description = "code = ports_failed", body = super::schemas::ErrorBody)))]
async fn ports(State(state): State<AppState>, AuthUser(user): AuthUser, headers: axum::http::HeaderMap, Path(id): Path<i64>, Query(q): Query<PortsQuery>) -> ApiResult<Json<Value>> {
    let tunnel = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !permissions::check_access(&state.db, user.id, &tunnel, Permission::View).await? {
        return Err(ApiError::forbidden("Permission denied"));
    }
    super::step_up::check(&state, user.id, &tunnel, &headers)?;
    Ok(Json(device_ports(&state, &user, &tunnel, q.username.as_deref().filter(|u| !u.is_empty()), q.check).await?))
}

#[derive(serde::Deserialize)]
struct CheckQuery {
    username: Option<String>,
}

#[utoipa::path(get, path = "/api/reverse/server/{id}/remote-browser/ports/{port}/check", tag = "Remote Browser", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("port" = u16, Path, description = "A port on the device itself"), ("username" = Option<String>, Query, description = "Device account to ask as; omit for the tunnel's default")), responses((status = 200, description = "What answered on localhost:port from the device: `scheme` http | https, or null when no page did", body = super::schemas::RemoteBrowserPortCheck), (status = 400, description = "code = device_offline | username | port", body = super::schemas::ErrorBody), (status = 403, description = "code = no_account", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 502, description = "code = check_failed", body = super::schemas::ErrorBody), (status = 503, description = "code = busy: too many checks on this device at once", body = super::schemas::ErrorBody)))]
async fn check(State(state): State<AppState>, AuthUser(user): AuthUser, headers: axum::http::HeaderMap, Path((id, port)): Path<(i64, u16)>, Query(q): Query<CheckQuery>) -> ApiResult<Json<Value>> {
    let tunnel = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !permissions::check_access(&state.db, user.id, &tunnel, Permission::View).await? {
        return Err(ApiError::forbidden("Permission denied"));
    }
    super::step_up::check(&state, user.id, &tunnel, &headers)?;
    if port == 0 {
        return Err(ports_error(StatusCode::BAD_REQUEST, "port", "The port must be 1–65535."));
    }
    Ok(Json(check_port(&state, &user, &tunnel, q.username.as_deref().filter(|u| !u.is_empty()), port).await?))
}

#[utoipa::path(post, path = "/api/reverse/server/remote-browser/{sid}/stop", tag = "Remote Browser", security(("bearer" = [])), params(("sid" = String, Path, description = "Session id")), responses((status = 200, body = super::schemas::Status), (status = 404, body = super::schemas::ErrorBody)))]
async fn stop(State(state): State<AppState>, AuthUser(user): AuthUser, Path(sid): Path<String>) -> ApiResult<Json<Value>> {
    // 只有開這個 session 的人；別人的回一樣的 404（管理員要關別人的走進行中的 session 清單）。
    // Only whoever started it; someone else's answers the same 404 (admins end other people's from the live sessions list).
    if state.remote_browser.get_own(&sid, user.id).is_some() && state.remote_browser.stop(&state.db, &sid).await {
        Ok(Json(json!({ "status": "success" })))
    } else {
        Err(ApiError::not_found("Session not found"))
    }
}

/// 在開著的遠端瀏覽器裡開一個新分頁（網路頁「在這裡開」同一台裝置的另一個網頁時）。只有還能用這個 session 的人：
/// 看得到那條隧道、而且它的裝置帳號還在你的允許清單裡（跟 WebSocket 同一條規則）。
/// Open a new tab in an open remote browser (the network page opening another page on the same device). Only for
/// someone who may still use the session: sees the tunnel and still has its device account (the WebSocket's rule).
#[utoipa::path(post, path = "/api/reverse/server/remote-browser/{sid}/open", tag = "Remote Browser", security(("bearer" = [])), params(("sid" = String, Path, description = "Session id")), request_body = super::schemas::RemoteBrowserOpenRequest, responses((status = 200, description = "The new tab", body = super::schemas::RemoteBrowserTab), (status = 400, description = "code = bad_url", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 502, description = "code = browser_action_failed", body = super::schemas::ErrorBody)))]
async fn open_tab(State(state): State<AppState>, AuthUser(user): AuthUser, Path(sid): Path<String>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let session = state.remote_browser.get_own(&sid, user.id).ok_or_else(|| ApiError::not_found("Session not found"))?;
    let tunnel = db::tunnels::by_id(&state.db, session.server_id).await?.ok_or_else(|| ApiError::not_found("Session not found"))?;
    if !permissions::check_access(&state.db, user.id, &tunnel, Permission::View).await? {
        return Err(ApiError::not_found("Session not found"));
    }
    if !permissions::allowed_usernames(&state.db, user.id, &tunnel).await?.iter().any(|a| a.username == session.username) {
        return Err(ApiError::not_found("Session not found"));
    }
    let raw = json_str(&body, "url").unwrap_or_default();
    let url = crate::ai::browser::normalize_url(&raw).map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": e, "code": "bad_url" })))?;
    match state.remote_browser.open_tab(&sid, &url).await {
        Ok(v) => Ok(Json(json!({ "url": v.get("url").cloned().unwrap_or(json!(url)), "id": v.get("id") }))),
        Err(e) => Err(ApiError::new(StatusCode::BAD_GATEWAY, json!({ "error": e, "code": "browser_action_failed" }))),
    }
}

#[utoipa::path(post, path = "/api/reverse/server/remote-browser/{sid}/ping", tag = "Remote Browser", security(("bearer" = [])), params(("sid" = String, Path, description = "Session id")), responses((status = 200, description = "Session alive (TTL refreshed)", body = super::schemas::Status), (status = 404, description = "Unknown or dead session (reaped)", body = super::schemas::ErrorBody)))]
async fn ping(State(state): State<AppState>, AuthUser(user): AuthUser, Path(sid): Path<String>) -> ApiResult<Json<Value>> {
    if state.remote_browser.get_own(&sid, user.id).is_some() && state.remote_browser.ping(&state.db, &sid).await {
        Ok(Json(json!({ "status": "ok" })))
    } else {
        Err(ApiError::not_found("Session not found"))
    }
}
