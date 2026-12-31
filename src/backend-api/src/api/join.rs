//! 一行指令加入裝置（#14）。網頁（要登入）：`POST /api/reverse/join` 發票、`GET/DELETE /api/reverse/join/{id}`
//! 查進度 / 撤銷。裝置（公開，只靠 token）：`GET /api/join/install.sh`、`GET /api/join/gateway`（預檢用：gateway 位址
//! 與 host key，不用 token）、`POST /api/join/{token}` 註冊、`GET /api/join/{token}/config`（註冊回應丟了再拿一次）、
//! `GET /api/join/{token}/status` 查驗證結果。給裝置的回應是 `KEY=value` 純文字（腳本不需要 jq）；加 `?soft=1` 時一律
//! 200 並以第一行 `STATUS=` 帶原本的狀態碼（OpenWrt 的 uclient-fetch 看不到狀態碼、錯誤時不存 body）。
//! One-command device join: the web mints a ticket; the device registers with it and polls the result.
//! Device-facing answers are `KEY=value` text so the POSIX script needs no JSON parser; `?soft=1` moves the status
//! code into the body for HTTP clients that hide it (uclient-fetch, BusyBox wget).

use std::collections::HashMap;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::detached::Told;
use super::reverse_keys::KeyProblem;
use super::{notify, tunnel_log, AppJson};
use crate::access_change::{Actor, Doer};
use crate::auth::AuthUser;
use crate::auth::extractor::Delegated;
use crate::db::{self, users::User};
use crate::error::{ApiError, ApiResult};
use crate::join::{self, Phase, Registration, TakeError, Ticket};
use crate::monitor::find_free_port;
use crate::operation::{self, Kind, Operation, Refused};
use crate::ssh::host_keys;
use crate::state::AppState;
use crate::util::{bare_or_quoted, json_str};
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(create_ticket))
        .routes(routes!(create_rejoin))
        .routes(routes!(ticket_status, revoke_ticket))
        .routes(routes!(install_script))
        .routes(routes!(install_script_windows))
        .routes(routes!(ws_client))
        .routes(routes!(carrier_binary))
        .routes(routes!(carrier_sha))
        .routes(routes!(gateway_info))
        .routes(routes!(register))
        .routes(routes!(device_config))
        .routes(routes!(device_status))
        .routes(routes!(register_by_body))
        .routes(routes!(config_by_body))
        .routes(routes!(status_by_body))
}

type SoftQuery = Query<HashMap<String, String>>;

const INSTALL: &str = include_str!("../../templates/join_install.sh");
/// Windows 的一行加入（PowerShell；只有 ASCII，見檔頭）。/ The Windows one-command join (PowerShell; ASCII only, see its header).
const INSTALL_PS: &str = include_str!("../../templates/join_install.ps1");
/// Windows 的共用安裝程式（啟動腳本、工作排程、carrier）：一鍵加入與換連線方式都插入這一份。
/// The shared Windows installer (launcher, task, carrier): the one-command join and the switch both insert this one.
pub const INSTALL_LIB_PS: &str = include_str!("../../templates/telepy_install_lib.ps1");
/// 加入腳本裡放共用安裝程式的那一行。/ The line of the join script the shared installer replaces.
pub const INSTALL_LIB_PS_MARK: &str = "# @TELEPY_INSTALL_LIB_PS@";

/// Windows 的加入腳本：先填它自己的變數，再放進共用的安裝程式（照原樣，同 sh 版的順序）。
/// The Windows join script: its own variables first, then the shared installer as it is (the order of the sh one).
pub fn join_script_windows_text(m: &std::collections::HashMap<&str, String>) -> String {
    // 標記那一行的換行（LF 或 CRLF）留著，函式庫自己結尾的不要：多一行空行。/ The mark's own line end (LF or CRLF)
    // stays, the library's last one goes: no extra empty line.
    crate::scripts::safe_substitute(INSTALL_PS, m).replace(INSTALL_LIB_PS_MARK, INSTALL_LIB_PS.trim_end_matches(['\r', '\n']))
}
/// SSH over WebSocket 的裝置端小程式（純 python3 標準函式庫）。/ The device-side WebSocket carrier (python3 stdlib only).
pub const WS_CLIENT: &str = include_str!("../../templates/telepy_ws.py");

/// 容器版（`--service docker` / `compose`）跟其他服務不同的部分，放進加入腳本。/ What the container kinds of service
/// (`--service docker` / `compose`) do differently, placed in the join script.
const JOIN_DOCKER: &str = include_str!("../../templates/join_docker.sh");
const JOIN_DOCKER_MARK: &str = "# @@telepy_join_docker@@\n";

/// 加入腳本：先填它自己的變數，**再**把共用的安裝程式原封不動放進去。順序不能反：填變數的規則會把 `$$` 變成 `$`
/// （啟動腳本用 `$$` 記自己的 pid），裝置上的啟動腳本就不是每台機器都相同的那一份了。
/// The join script: its own variables are filled in first and **then** the shared installer goes in untouched. Not
/// the other way round: the substitution turns `$$` into `$` (the launcher writes its pid with `$$`), and the
/// launcher on the device would no longer be the one file every machine has.
fn join_script_text(m: &std::collections::HashMap<&str, String>) -> String {
    crate::scripts::safe_substitute(INSTALL, m)
        .replace(crate::device_install::conf::INSTALL_LIB_MARK, &crate::device_install::conf::install_lib())
        .replace(JOIN_DOCKER_MARK, JOIN_DOCKER)
        .replace(crate::device_install::conf::SSH_WORDS_MARK, crate::device_install::conf::SSH_WORDS)
}

/// `GET /api/join/install.sh` 送出的那份（含校驗行），伺服器位址 = `base`。Telepy 自己在裝置上代跑時用公開位址呼叫它，
/// 不從請求的 header 推。/ The script `GET /api/join/install.sh` serves (checksum line included) for the server URL
/// `base`. A run Telepy starts on a device passes the public base URL, never one derived from request headers.
pub fn install_script_text(base: &str) -> String {
    let mut m = HashMap::new();
    m.insert("server_url", base.to_string());
    join::with_checksum(&join_script_text(&m))
}

/// Windows 的加入腳本，跟 `GET /api/join/install.ps1` 給的一樣。/ The Windows join script, as `GET /api/join/install.ps1`
/// serves it.
pub fn install_script_windows_text(base: &str) -> String {
    let mut m = HashMap::new();
    m.insert("server_url", base.to_string());
    join::with_checksum(&join_script_windows_text(&m))
}

/// `/ws/gateway/` 的完整位址（`ws://` / `wss://`，依網站的 scheme）。/ The gateway WebSocket URL for this deployment.
pub fn ws_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    let ws = base.strip_prefix("https://").map(|h| format!("wss://{h}")).or_else(|| base.strip_prefix("http://").map(|h| format!("ws://{h}"))).unwrap_or_else(|| base.to_string());
    format!("{ws}/ws/gateway/")
}

/// 怎麼連：`ssh`（只走 SSH 的 port）、`websocket`（只走網頁的 port）或 `auto`（先試 SSH 的 port，連不上就走網頁的
/// port）。沒給時 = `default`：裝置一律 auto（[`parse_device_transport`]）；筆電的 ssh config 是 ssh，舊版 CLI 會原樣
/// 留著伺服器區塊（見 `scripts::server_part`）。
/// How to connect: `ssh` (the SSH port only), `websocket` (the web port only) or `auto` (the SSH port first, the web
/// port when that fails). Omitted = `default`: auto for devices ([`parse_device_transport`]); ssh for the laptop's ssh
/// config, whose server stanza older CLIs keep as is (see `scripts::server_part`).
pub fn parse_transport_or(v: Option<String>, default: &'static str) -> Result<&'static str, ApiError> {
    match v.as_deref().map(str::trim) {
        None | Some("") => Ok(default),
        Some("ssh") => Ok("ssh"),
        Some("websocket") => Ok("websocket"),
        Some("auto") => Ok("auto"),
        Some(_) => Err(ApiError::field("transport", "Use \"auto\", \"ssh\" or \"websocket\".")),
    }
}

/// 筆電的 ssh config：沒給 = 只走 SSH 的 port。/ The laptop's ssh config: omitted = the SSH port only.
pub fn parse_transport(v: Option<String>) -> Result<&'static str, ApiError> {
    parse_transport_or(v, "ssh")
}

/// 裝置（腳本、一次性腳本、一行指令加入、換方式）：沒給 = auto，每個入口都一樣（2026-12-10 起）。
/// Devices (scripts, one-time scripts, the one-command join, switching): omitted = auto, the same everywhere (since 2026-12-10).
pub fn parse_device_transport(v: Option<String>) -> Result<&'static str, ApiError> {
    parse_transport_or(v, "auto")
}
/// 伺服器透過隧道登入一次的時限。/ Time limit for the test login through the new tunnel.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(25);

fn text(status: StatusCode, body: String) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

/// 給裝置的回應；`soft` 時狀態碼進 body（見模組說明）。/ A device answer; with `soft` the status moves into the body.
fn answer(status: StatusCode, body: String, soft: bool) -> Response {
    if soft {
        text(StatusCode::OK, join::soft_body(status.as_u16(), &body))
    } else {
        text(status, body)
    }
}

fn device_error(status: StatusCode, msg: &str, soft: bool) -> Response {
    answer(status, join::kv_lines(&[("ERROR", msg.to_string())]), soft)
}

pub(super) fn join_error(status: StatusCode, code: &str, msg: &str) -> ApiError {
    ApiError::new(status, json!({ "error": msg, "code": code }))
}

/// 網頁看到的 Telepy 位址（PUBLIC_URL，否則 X-Forwarded-*）。/ The public base URL.
fn base_url(state: &AppState, headers: &HeaderMap) -> String {
    crate::oauth::issuer(state.config.public_base().as_deref(), headers)
}

/// `transport`：`websocket` → `--via-web`，`ssh` → `--via-ssh`，其他 = `--auto`（腳本的預設也是自動；寫出來是給
/// 舊版的 install.sh 看，它的預設還是 SSH 的 port）。
/// `transport`: `websocket` → `--via-web`, `ssh` → `--via-ssh`, anything else = `--auto` (the script's default too;
/// spelled out for an older install.sh, whose default was the SSH port).
pub fn install_command(base: &str, token: &str, sudo: bool, transport: &str) -> String {
    format!("curl -fsSL '{base}/api/join/install.sh' | {}sh -s -- --token {token}{}", if sudo { "sudo " } else { "" }, transport_flag(transport))
}

fn transport_flag(transport: &str) -> &'static str {
    match transport {
        "websocket" => " --via-web",
        "ssh" => " --via-ssh",
        _ => " --auto",
    }
}

/// OpenWrt 的一行指令：原廠映像沒有 curl 也沒有 sudo（19.07 到 25.12 都量過），登入進去就是 root；它的 wget 是 uclient-fetch，
/// `-O-` 寫到標準輸出。不加 `-q`：下載失敗時 sh 拿到空的內容、結束碼是 0，wget 自己印的錯誤是唯一的線索。
/// The OpenWrt command: a stock image has neither curl nor sudo (checked on 19.07 to 25.12), and its login is root; its
/// wget is uclient-fetch, where `-O-` writes to standard output. No `-q`: when the download fails, sh reads nothing and
/// exits 0, so what wget prints is the only clue.
pub fn install_command_openwrt(base: &str, token: &str, transport: &str) -> String {
    format!("wget -O- '{base}/api/join/install.sh' | sh -s -- --token {token}{}", transport_flag(transport))
}

/// Docker 版的一行指令：同一支腳本加 `--service docker` / `compose`。不帶 sudo：容器由 Docker 顧著，腳本只在這個帳號不能直接
/// 用 Docker 時才讓 docker 指令走 sudo。/ The Docker commands: the same script with `--service docker` / `compose`. No
/// sudo: Docker keeps the container running, and the script puts only the docker commands through sudo, when this
/// account may not use Docker itself.
///
/// `sudo` 只在一種情況：重新加入的通道現在是系統服務，只有 root 換得掉它。/ `sudo` in one case only: a rejoin of a tunnel
/// that runs as a system service now, which only root can replace.
pub fn install_command_container(base: &str, token: &str, sudo: bool, transport: &str, service: &str) -> String {
    format!("{} --service {service}", install_command(base, token, sudo, transport))
}

/// Windows 的一行指令：在 PowerShell 或 cmd 貼上都能跑（開一個自己的 PowerShell，所以腳本可以用結束碼結束）。視窗是否
/// 「以系統管理員身分執行」決定層級，就像 sudo：開機就啟動的工作排程，或登入時啟動。Windows 裝置目前只走 SSH 的 port。
/// The Windows command: works pasted into PowerShell or cmd (it starts a PowerShell of its own, so the script may end
/// with an exit code). Whether the window runs as administrator decides the level, like sudo: a task at boot, or at
/// sign-in. Windows devices use the SSH port only for now.
pub fn install_command_windows(base: &str, token: &str) -> String {
    format!(
        "powershell -NoProfile -ExecutionPolicy Bypass -Command \"[Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor 3072; & ([scriptblock]::Create((irm -UseBasicParsing '{base}/api/join/install.ps1'))) -Token {token}\""
    )
}

/// 加入指令的欄位（新加入與重新加入共用）。/ The command fields of a join answer (new join and rejoin alike).
fn insert_commands(o: &mut serde_json::Map<String, Value>, base: &str, token: &str, transport: &str, replaces_system: bool) {
    o.insert("install_url".into(), json!(format!("{base}/api/join/install.sh")));
    o.insert("command".into(), json!(install_command(base, token, true, transport)));
    o.insert("command_no_sudo".into(), json!(install_command(base, token, false, transport)));
    o.insert("command_openwrt".into(), json!(install_command_openwrt(base, token, transport)));
    o.insert("install_url_windows".into(), json!(format!("{base}/api/join/install.ps1")));
    o.insert("command_windows".into(), json!(install_command_windows(base, token)));
    o.insert("command_docker".into(), json!(install_command_container(base, token, replaces_system, transport, "docker")));
    o.insert("command_compose".into(), json!(install_command_container(base, token, replaces_system, transport, "compose")));
}

/// 重新加入的指令碰到別的金鑰：說清楚什麼都沒做、為什麼、該怎麼辦。/ A rejoin met another key: nothing was done, why,
/// and what to do instead.
pub fn rejoin_mismatch(tunnel: &str) -> String {
    format!(
        "This machine's tunnel key is not the key of '{tunnel}', so nothing was changed: this command only rejoins that tunnel. Run it on the machine '{tunnel}' runs on, as the account that holds its key (with sudo when it runs as a system service). To add another machine, use Add device."
    )
}

/// 只准加入新裝置的指令碰到已經是通道的機器。/ A new-devices-only command met a machine that already is a tunnel.
pub fn already_a_tunnel(tunnel: &str) -> String {
    format!(
        "This machine's tunnel key already is the tunnel '{tunnel}', so nothing was changed: this command only adds a new device. To set '{tunnel}' up again, use telepy rejoin {tunnel} --now, or telepy rejoin {tunnel} --here at the machine itself."
    )
}

pub(super) fn ticket_json(t: &Ticket) -> Value {
    json!(t)
}

pub(super) fn notify_owner(state: &AppState, t: &Ticket) {
    let details = match t.phase {
        Phase::Registered => format!("{} registered; waiting for its tunnel", t.tunnel_name.as_deref().unwrap_or("Device")),
        Phase::Connected => format!("{} connected; checking the login", t.tunnel_name.as_deref().unwrap_or("Device")),
        Phase::Verified => format!("{} joined and Telepy can log in", t.tunnel_name.as_deref().unwrap_or("Device")),
        Phase::Failed => t.detail.clone().unwrap_or_else(|| "Join failed".into()),
        Phase::Waiting => t.detail.clone().unwrap_or_else(|| "Waiting for the device".into()),
    };
    state.hub.notify_user(t.user_id, &json!({ "action": "JOIN-UPDATED", "join_id": t.id, "phase": t.phase, "tunnel_id": t.tunnel_id, "details": details }));
}

#[utoipa::path(post, path = "/api/reverse/join", tag = "Device join", security(("bearer" = [])), request_body = super::schemas::JoinRequest, responses((status = 201, body = super::schemas::JoinTicketCreated), (status = 400, body = Object), (status = 429, description = "Too many open join commands", body = super::schemas::JoinError)))]
async fn create_ticket(State(state): State<AppState>, Doer(user, by): Doer, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let name = json_str(&body, "name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(n) = &name {
        // 與建立通道同一個問題：規則，再來是管理員的名單。/ The same question as creating a tunnel: the rule, then
        // the administrators' list.
        if let Some(refusal) = super::tunnels::name_refusal(&state, n).await? {
            return Err(ApiError::field("name", refusal.message()));
        }
        if db::tunnels::name_taken_ignoring_case(&state.db, n, None).await? {
            return Err(ApiError::field("name", "A tunnel with this name already exists."));
        }
    }
    let mine = super::device_keys::key_list_choice(&body)?;
    let transport = parse_device_transport(json_str(&body, "transport"))?;
    let new_only = body.get("new_only").and_then(Value::as_bool).unwrap_or(false);
    let minted = if new_only { state.join.mint_new_only(user.id, by, name, mine, transport) } else { state.join.mint(user.id, by, name, mine, transport) };
    let (token, t) = minted
        .ok_or_else(|| join_error(StatusCode::TOO_MANY_REQUESTS, "too_many_join_tokens", "Too many open join commands; use or cancel one first."))?;
    let base = base_url(&state, &headers);
    let mut v = ticket_json(&t);
    if let Some(o) = v.as_object_mut() {
        o.insert("token".into(), json!(token));
        insert_commands(o, &base, &token, &t.transport, false);
    }
    // 票寫進資料庫之後才交出指令：剛發的指令不會因為馬上重開而失效。/ Hand out the command once the ticket is stored,
    // so a restart right away doesn't void it.
    state.join.flushed().await;
    Ok((StatusCode::CREATED, Json(v)))
}

/// 只有擁有者能重新加入：重新加入會在裝置上換掉服務、用通道的金鑰登入，是擁有者的機器上的事；ADMIN 分享對象能管通道在
/// Telepy 裡的設定，但不碰裝置的安裝（擁有者 2026-12-21 定的）。/ Only the owner may rejoin: a rejoin replaces the
/// service on the device and logs in with the tunnel's key, which is the owner's machine's business; an ADMIN sharee
/// manages the tunnel in Telepy but not the device's install (the owner's call, 2026-12-21).
pub fn may_rejoin(user_id: i64, tunnel: &db::tunnels::Tunnel) -> bool {
    tunnel.user_id == user_id
}

/// 在裝置上重新加入這條通道：發一張只認這條通道的加入指令（只有擁有者，[`may_rejoin`]）。`level` = 上次盤點看到的服務層級
/// （`system` 要用 sudo 跑，`user` 不必，null = 不知道），畫面照它給對的指令。
/// Rejoin this tunnel on its device: a join command that accepts this tunnel only (the owner only, [`may_rejoin`]).
/// `level` = the level of the service the last survey found (`system` needs sudo, `user` does not, null = unknown), so
/// the page shows the right command.
#[utoipa::path(post, path = "/api/reverse/server/{id}/rejoin", tag = "Device join", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 201, body = super::schemas::JoinCommand), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 429, body = super::schemas::ErrorBody)))]
async fn create_rejoin(State(state): State<AppState>, Doer(user, by): Doer, headers: HeaderMap, Path(id): Path<i64>) -> ApiResult<(StatusCode, Json<Value>)> {
    let tunnel = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    crate::permissions::effective_for(&state.db, user.id, &tunnel).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !may_rejoin(user.id, &tunnel) {
        return Err(ApiError::forbidden("Only the tunnel's owner can rejoin it."));
    }
    let transport = tunnel.way_in.as_deref().filter(|w| matches!(*w, "ssh" | "websocket" | "auto")).unwrap_or("auto");
    // 先讀完再開票：讀不到就沒有票，不會留一張拿不到號碼的。/ Read first, then mint: a failed read leaves no ticket behind.
    let row = db::device_install::get(&state.db, tunnel.id).await?;
    let level = crate::device_install::install_level(row.as_ref());
    let endpoint = db::tunnel_endpoints::of_tunnel(&state.db, tunnel.id).await?;
    let service = crate::device_install::rejoin_service(row.as_ref(), endpoint.as_ref().and_then(|e| e.facts.as_deref()));
    let (token, t) = state
        .join
        .mint_rejoin(user.id, by, tunnel.id, transport)
        .ok_or_else(|| join_error(StatusCode::TOO_MANY_REQUESTS, "too_many_join_tokens", "Too many open join commands; use or cancel one first."))?;
    let base = base_url(&state, &headers);
    let mut v = ticket_json(&t);
    if let Some(o) = v.as_object_mut() {
        o.insert("token".into(), json!(token));
        insert_commands(o, &base, &token, &t.transport, level == Some("system"));
        o.insert("tunnel_name".into(), json!(tunnel.host_friendly_name));
        o.insert("level".into(), json!(level));
        o.insert("service".into(), json!(service));
    }
    // 票寫進資料庫之後才交出指令：剛發的指令不會因為馬上重開而失效。/ Hand out the command once the ticket is stored,
    // so a restart right away doesn't void it.
    state.join.flushed().await;
    Ok((StatusCode::CREATED, Json(v)))
}

#[utoipa::path(get, path = "/api/reverse/join/{id}", tag = "Device join", security(("bearer" = [])), params(("id" = String, Path, description = "Join ticket id (not the token)")), responses((status = 200, body = super::schemas::JoinTicket), (status = 404, body = super::schemas::ErrorBody)))]
async fn ticket_status(State(state): State<AppState>, AuthUser(user): AuthUser, d: Delegated, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let t = state.join.by_id(user.id, &id).ok_or_else(ApiError::drf_not_found)?;
    token_may_follow(&d, &t)?;
    Ok(Json(ticket_json(&advance(&state, t).await)))
}

/// 有隧道限制的 token 只能看 / 取消「重新加入它限制內的通道」的票：它發得出那種票（路徑上的通道在限制內），就要能跟到
/// 底；新加入的票不屬於任何通道，它本來就發不出來，也不給看。/ A token limited to some tunnels may follow or cancel only
/// tickets that rejoin one of its tunnels: it can mint those (the tunnel in the path is within its limit), so it must
/// be able to see them through; a new join belongs to no tunnel, it could not mint one, and may not look at one.
fn token_may_follow(d: &Delegated, t: &crate::join::Ticket) -> ApiResult<()> {
    let limited = d.0.as_ref().is_some_and(|p| p.tunnel_ids.is_some());
    if limited && !t.rejoin.is_some_and(|tunnel| d.allows(tunnel)) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!({ "error": "This token is limited to some tunnels, so it can only follow rejoin commands of those tunnels. Use a token without a tunnel limit.", "code": "token_tunnels" }),
        ));
    }
    Ok(())
}

#[utoipa::path(delete, path = "/api/reverse/join/{id}", tag = "Device join", security(("bearer" = [])), params(("id" = String, Path, description = "Join ticket id")), responses((status = 204, description = "Cancelled (only unused commands can be cancelled)"), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = run_in_progress: Telepy runs this command on the device (`POST …/rejoin/run`)", body = super::schemas::ErrorBody)))]
async fn revoke_ticket(State(state): State<AppState>, AuthUser(user): AuthUser, d: Delegated, Path(id): Path<String>) -> ApiResult<StatusCode> {
    if let Some(t) = state.join.by_id(user.id, &id) {
        token_may_follow(&d, &t)?;
        // Telepy 代跑的那張：腳本已經在裝置上了，取消只會讓跟著它的工作提早放手。/ A ticket Telepy runs: the script is on
        // the device already, and cancelling would only make the task following it let go early.
        if t.run.is_some() {
            return Err(join_error(StatusCode::CONFLICT, "run_in_progress", "Telepy is running this command on the device, so it cannot be cancelled; follow it to the end."));
        }
    }
    if state.join.revoke(user.id, &id) {
        // 撤銷寫進資料庫之後才回答：重開機不會讓它復活。/ Answer once the revocation is stored: a restart can't bring it back.
        state.join.flushed().await;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::drf_not_found())
    }
}

#[utoipa::path(get, path = "/api/join/telepy-ws.py", tag = "Device join", responses((status = 200, description = "The python3 program that carries ssh inside a WebSocket to /ws/gateway/ (ProxyCommand)", content_type = "text/plain", body = String)))]
async fn ws_client() -> Response {
    text(StatusCode::OK, WS_CLIENT.to_string())
}

const DEVICE_ASKED: &str = "a device asked for it";

/// 裝置端載體的雜湊（裝置先問這個：知道有沒有這個平台的、拿到要比對的 sha256）。`?soft=1` 同其他裝置端點。
/// The carrier's checksum: the device asks this first (is there one for its platform, and what to verify against).
#[utoipa::path(get, path = "/api/join/carrier/{target}/sha256", tag = "Device join", params(("target" = String, Path, description = "Rust target triple, e.g. x86_64-unknown-linux-musl"), ("soft" = Option<String>, Query, description = "1 = always 200 with STATUS=<code> first")), responses((status = 200, description = "KEY=value lines: SHA256 (of the binary), SIZE (bytes), FILE (telepy-carrier | telepy-carrier.exe), VERSION (the release it came from, when known)", content_type = "text/plain", body = String), (status = 404, description = "ERROR=… (no carrier is built for this target)", content_type = "text/plain", body = String), (status = 503, description = "ERROR=… (the server could not fetch it from the release page)", content_type = "text/plain", body = String)))]
async fn carrier_sha(State(state): State<AppState>, Path(target): Path<String>, Query(q): SoftQuery) -> Response {
    let soft = join::wants_soft(&q);
    if !crate::carriers::is_target(&target) {
        return device_error(StatusCode::NOT_FOUND, &format!("no carrier is built for {target}"), soft);
    }
    match crate::carriers::for_a_device(&state, &target, DEVICE_ASKED).await {
        Ok(c) => {
            let mut lines = vec![("SHA256", c.sha256), ("SIZE", c.size.to_string()), ("FILE", crate::carriers::binary_name(&target).to_string())];
            if let Some(v) = c.version {
                lines.push(("VERSION", v));
            }
            answer(StatusCode::OK, join::kv_lines(&lines), soft)
        }
        Err(e) => device_error(StatusCode::SERVICE_UNAVAILABLE, &format!("{e:#}"), soft),
    }
}

/// 裝置端載體本體（靜態 binary）。/ The carrier binary itself.
#[utoipa::path(get, path = "/api/join/carrier/{target}", tag = "Device join", params(("target" = String, Path, description = "Rust target triple")), responses((status = 200, description = "The telepy-carrier binary for that platform (application/octet-stream, X-Telepy-Sha256 header)", content_type = "application/octet-stream", body = String), (status = 404, description = "ERROR=… (no carrier is built for this target)", content_type = "text/plain", body = String), (status = 503, description = "ERROR=… (the server could not fetch it)", content_type = "text/plain", body = String)))]
async fn carrier_binary(State(state): State<AppState>, Path(target): Path<String>) -> Response {
    if !crate::carriers::is_target(&target) {
        return device_error(StatusCode::NOT_FOUND, &format!("no carrier is built for {target}"), false);
    }
    let c = match crate::carriers::for_a_device(&state, &target, DEVICE_ASKED).await {
        Ok(c) => c,
        Err(e) => return device_error(StatusCode::SERVICE_UNAVAILABLE, &format!("{e:#}"), false),
    };
    let file = match tokio::fs::File::open(&c.path).await {
        Ok(f) => f,
        Err(e) => return device_error(StatusCode::SERVICE_UNAVAILABLE, &format!("cannot read the cached carrier: {e}"), false),
    };
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, c.size.to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", crate::carriers::binary_name(&target))),
            (header::HeaderName::from_static("x-telepy-sha256"), c.sha256),
        ],
        body,
    )
        .into_response()
}

#[utoipa::path(get, path = "/api/join/install.sh", tag = "Device join", responses((status = 200, description = "The POSIX install script (run with --token, or --check for a preflight without a token). Its last line is `# telepy-sha256: <hex>` over everything before it, which the script verifies when run from a file", content_type = "text/plain", body = String)))]
async fn install_script(State(state): State<AppState>, headers: HeaderMap) -> Response {
    text(StatusCode::OK, install_script_text(&base_url(&state, &headers)))
}

/// Windows 版：同樣的伺服器網址、同樣的校驗行（PowerShell 的註解）。/ The Windows one: the same server URL and checksum line
/// (a PowerShell comment).
#[utoipa::path(get, path = "/api/join/install.ps1", tag = "Device join", responses((status = 200, description = "The Windows PowerShell install script (run with -Token, or -Check for a preflight without a token). ASCII only; its last line is `# telepy-sha256: <hex>` over everything before it", content_type = "text/plain", body = String)))]
async fn install_script_windows(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let mut m = HashMap::new();
    m.insert("server_url", base_url(&state, &headers));
    text(StatusCode::OK, join::with_checksum(&join_script_windows_text(&m)))
}

/// 預檢用的 gateway 資料（公開：位址、port、帳號、host key、WebSocket 位址都不是祕密）。腳本在**消耗 token 之前**
/// 就能測連得到 gateway、釘住它的 host key，並比對開 / 不開 ServerAlive 的握手（OpenWrt 32 位元 musl 的 ppoll 問題）。
/// Public gateway facts for the preflight: reachability, host-key pinning and the keepalive probe happen before any token is used.
#[utoipa::path(get, path = "/api/join/gateway", tag = "Device join", params(("soft" = Option<String>, Query, description = "1 = always 200 with STATUS=<code> first")), responses((status = 200, description = "KEY=value lines: GATEWAY_HOST, GATEWAY_ALIAS, GATEWAY_PORT, GATEWAY_USER, HOST_KEY (one per gateway host key), WS_URL, SERVER_URL, CARRIER_UA (only when the site sets one; %XX-encoded)", content_type = "text/plain", body = String), (status = 503, description = "ERROR=… (SERVER_DOMAIN unknown)", content_type = "text/plain", body = String)))]
async fn gateway_info(State(state): State<AppState>, headers: HeaderMap, Query(q): SoftQuery) -> Response {
    let soft = join::wants_soft(&q);
    let gateway_host = crate::api::scripts::ssh_host(&headers, &state);
    let gateway_alias = crate::scripts::gateway_alias(&crate::api::scripts::server_domain(&headers, &state), &gateway_port(&state));
    if gateway_host.is_empty() {
        return device_error(StatusCode::SERVICE_UNAVAILABLE, "Telepy does not know its public host name; set SERVER_DOMAIN.", soft);
    }
    let mut lines = vec![("GATEWAY_HOST", gateway_host), ("GATEWAY_ALIAS", gateway_alias), ("GATEWAY_PORT", gateway_port(&state)), ("GATEWAY_USER", state.config.gateway_user.clone())];
    for k in state.gateway.host_public_keys() {
        lines.push(("HOST_KEY", k));
    }
    let base = base_url(&state, &headers);
    lines.push(("WS_URL", ws_url(&base)));
    lines.push(("SERVER_URL", base));
    // 網站設定的載體 User-Agent（編過，放哪都不必加引號）；沒設 = 不送，載體用自己的預設。
    // The site's carrier User-Agent (encoded, safe unquoted); unset = not sent, the carrier keeps its own default.
    if let Some(ua) = crate::db::settings::get_solo(&state.db).await.ok().and_then(|s| crate::carriers::device_user_agent(&s.carrier_user_agent)) {
        lines.push(("CARRIER_UA", ua));
    }
    answer(StatusCode::OK, join::kv_lines(&lines), soft)
}

fn gateway_port(state: &AppState) -> String {
    Some(state.config.reverse_server_ssh_port.trim()).filter(|p| !p.is_empty()).unwrap_or("22").to_string()
}

#[utoipa::path(post, path = "/api/join/{token}", tag = "Device join", params(("token" = String, Path, description = "Join token"), ("soft" = Option<String>, Query, description = "1 = always answer 200 with a first line STATUS=<code> (for HTTP clients that hide the status code)")), request_body = super::schemas::JoinRegistration, responses((status = 201, description = "KEY=value lines: TUNNEL_ID, INSTALL_ID, TUNNEL_NAME, REVERSE_PORT, GATEWAY_HOST, GATEWAY_ALIAS, GATEWAY_PORT, GATEWAY_USER, SERVICE_KEY, HOST_KEY (one per gateway host key), WEB_URL, WS_URL", content_type = "text/plain", body = String), (status = 400, description = "ERROR=… (invalid input)", content_type = "text/plain", body = String), (status = 404, description = "ERROR=… (unknown or expired token)", content_type = "text/plain", body = String), (status = 409, description = "ERROR=… (token used, or key owned by someone else)", content_type = "text/plain", body = String)))]
async fn register(State(state): State<AppState>, headers: HeaderMap, Path(token): Path<String>, Query(q): SoftQuery, raw: Bytes) -> Response {
    let soft = join::wants_soft(&q);
    match device_body(&raw) {
        Some(body) => register_with(&state, &headers, &token, soft, &body).await,
        None => device_error(StatusCode::BAD_REQUEST, "The registration body is not JSON.", soft),
    }
}

/// 裝置送來的 body：不看 Content-Type（uclient-fetch / BusyBox wget 送不了 header，`--post-data` 是
/// x-www-form-urlencoded），空的算 `{}`，不是 JSON 回 None。
/// The body a device sent, parsed as JSON whatever the Content-Type says (uclient-fetch / BusyBox wget cannot set
/// headers); empty = `{}`, None when it is not JSON.
fn device_body(raw: &[u8]) -> Option<Value> {
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Some(json!({}));
    }
    serde_json::from_slice(raw).ok()
}

/// token 在 body 裡的那三個端點（`/api/join/register|config|status`）：網址裡沒有 token，就不會留在反向代理、
/// 存取紀錄或 debug log 裡；送不了 header 的 wget 也能 POST。缺 token 回 None。
/// The three endpoints that take the token in the body (`/api/join/register|config|status`): no token in the URL, so
/// none in reverse-proxy, access or debug logs, and a wget that can't send headers can still POST. None without one.
fn body_token(body: &Value) -> Option<String> {
    json_str(body, "token").map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

const NO_TOKEN: &str = "The request has no join token (\"token\" in the JSON body).";

#[utoipa::path(post, path = "/api/join/register", tag = "Device join", params(("soft" = Option<String>, Query, description = "1 = always answer 200 with a first line STATUS=<code>")), request_body = super::schemas::JoinRegisterBody, responses((status = 201, description = "The same KEY=value lines as `POST /api/join/{token}`; the token is `token` in the body, never in the URL", content_type = "text/plain", body = String), (status = 400, description = "ERROR=… (invalid input, or no token)", content_type = "text/plain", body = String), (status = 404, description = "ERROR=… (unknown or expired token)", content_type = "text/plain", body = String), (status = 409, description = "ERROR=… (token used, or key owned by someone else)", content_type = "text/plain", body = String)))]
async fn register_by_body(State(state): State<AppState>, headers: HeaderMap, Query(q): SoftQuery, raw: Bytes) -> Response {
    let soft = join::wants_soft(&q);
    let Some(body) = device_body(&raw) else { return device_error(StatusCode::BAD_REQUEST, "The registration body is not JSON.", soft) };
    let Some(token) = body_token(&body) else { return device_error(StatusCode::BAD_REQUEST, NO_TOKEN, soft) };
    register_with(&state, &headers, &token, soft, &body).await
}

async fn register_with(state: &AppState, headers: &HeaderMap, token: &str, soft: bool, body: &Value) -> Response {
    let t = match state.join.claim(token) {
        Ok(t) => t,
        Err(TakeError::Invalid) => return device_error(StatusCode::NOT_FOUND, "This join command is invalid or has expired. Create a new one in Telepy.", soft),
        Err(TakeError::Used) => return device_error(StatusCode::CONFLICT, "This join command was already used. Create a new one in Telepy.", soft),
    };
    // 認領之後就跑到完：裝置那頭斷了線，這張票不是放回去了，就是登記好了（再拿一次設定即可），不會停在一半。
    // Once claimed it runs to the end: whatever happens to the device's connection, the ticket is either released or
    // fully registered (the configuration can be fetched again), never halfway.
    let (st, hd, bd, hash) = (state.clone(), headers.clone(), body.clone(), t.token_hash.clone());
    let registering = super::detached::to_the_end(async move {
        let result = do_register(&st, &hd, &t, &bd).await;
        if let Err((status, msg)) = &result {
            st.join.release(&t.token_hash);
            if let Some(u) = status.is_client_error().then(|| st.join.refused(&t.token_hash, msg)).flatten() {
                notify_owner(&st, &u);
            }
        }
        result
    });
    match registering.await {
        Ok(Ok(lines)) => answer(StatusCode::CREATED, lines, soft),
        // 登記本身拒絕的（4xx 都在建立通道之前）：明說什麼都沒登記，腳本才能放心收掉它這次建的金鑰。「已經用過」
        // 「過期」不在這裡：重送的 POST 可能碰到第一次已經成功的那張。
        // Refused by the registration itself (every 4xx comes before a tunnel is written): say outright that nothing was
        // registered, so the script may remove the key it just made. "Already used" / "expired" are not here: a retried
        // POST may meet a ticket the first attempt did register with.
        Ok(Err((status, msg))) if status.is_client_error() => answer(status, join::kv_lines(&[("ERROR", msg), ("REGISTERED", "0".to_string())]), soft),
        Ok(Err((status, msg))) => device_error(status, &msg, soft),
        Err(stopped) => {
            state.join.release(&hash);
            let (status, msg) = internal(stopped);
            device_error(status, &msg, soft)
        }
    }
}

/// 註冊回應在路上丟了（路由器斷線、curl 被殺）：同一張票再拿一次設定。沒註冊的票回 409（不能跳過註冊）。
/// The registration answer was lost: fetch the same configuration again with the same token.
#[utoipa::path(get, path = "/api/join/{token}/config", tag = "Device join", params(("token" = String, Path, description = "Join token"), ("soft" = Option<String>, Query, description = "1 = always 200 with STATUS=<code> first")), responses((status = 200, description = "The same KEY=value lines the registration answered", content_type = "text/plain", body = String), (status = 404, description = "ERROR=… (unknown or expired token, or the tunnel was deleted)", content_type = "text/plain", body = String), (status = 409, description = "ERROR=… (not registered yet)", content_type = "text/plain", body = String)))]
async fn device_config(State(state): State<AppState>, headers: HeaderMap, Path(token): Path<String>, Query(q): SoftQuery) -> Response {
    config_with(&state, &headers, &token, join::wants_soft(&q)).await
}

#[utoipa::path(post, path = "/api/join/config", tag = "Device join", params(("soft" = Option<String>, Query, description = "1 = always 200 with STATUS=<code> first")), request_body = super::schemas::JoinTokenBody, responses((status = 200, description = "The same KEY=value lines the registration answered", content_type = "text/plain", body = String), (status = 400, description = "ERROR=… (no token)", content_type = "text/plain", body = String), (status = 404, description = "ERROR=… (unknown or expired token, or the tunnel was deleted)", content_type = "text/plain", body = String), (status = 409, description = "ERROR=… (not registered yet)", content_type = "text/plain", body = String)))]
async fn config_by_body(State(state): State<AppState>, headers: HeaderMap, Query(q): SoftQuery, raw: Bytes) -> Response {
    let soft = join::wants_soft(&q);
    match device_body(&raw).as_ref().and_then(body_token) {
        Some(token) => config_with(&state, &headers, &token, soft).await,
        None => device_error(StatusCode::BAD_REQUEST, NO_TOKEN, soft),
    }
}

async fn config_with(state: &AppState, headers: &HeaderMap, token: &str, soft: bool) -> Response {
    let Some(t) = state.join.by_token(token) else {
        return device_error(StatusCode::NOT_FOUND, "This join command is invalid or has expired.", soft);
    };
    // 註冊的回答可能沒送到（那個請求被中斷了）：讀到的這個狀態先確定寫進資料庫，再把設定交出去。/ The registration's own
    // answer may never have gone out (its request was cut off): the state just read is stored before the settings go out.
    state.join.flushed().await;
    let (Some(tunnel_id), Some(username)) = (t.tunnel_id, t.username.clone()) else {
        return device_error(StatusCode::CONFLICT, "This join command has not registered a device yet.", soft);
    };
    let tunnel = match db::tunnels::by_id(&state.db, tunnel_id).await {
        Ok(Some(t)) => t,
        Ok(None) => return device_error(StatusCode::NOT_FOUND, "The tunnel was deleted in Telepy.", soft),
        Err(e) => {
            let (s, m) = internal(e);
            return device_error(s, &m, soft);
        }
    };
    // 重新加入的指令：發指令的人現在還是擁有者才給（通道可能已經轉給別人）。/ A rejoin command: only while whoever
    // minted it still owns the tunnel (it may have been handed over since).
    if t.rejoin.is_some() && !may_rejoin(t.user_id, &tunnel) {
        return device_error(StatusCode::FORBIDDEN, "The account that created this command no longer owns this tunnel.", soft);
    }
    let operation = match hand_key(state, &tunnel).await {
        Ok(o) => o,
        Err((s, m)) => return device_error(s, &m, soft),
    };
    // 登記之後通道換了 port 或裝置金鑰：設定是給別台機器的。/ The tunnel got another port or device key after the
    // registration: its settings are for another machine.
    if t.dev.is_some_and(|d| d != crate::ports::Device::of(&operation.tunnel)) {
        return device_error(StatusCode::CONFLICT, "The tunnel was changed in Telepy after this command registered; create a new command.", soft);
    }
    match config_lines(state, headers, &operation, &username, t.same_machine_as.as_ref(), t.login_tag.as_deref()).await {
        Ok(lines) => answer(StatusCode::OK, lines, soft),
        Err((s, m)) => device_error(s, &m, soft),
    }
}

type DeviceResult<T> = Result<T, (StatusCode, String)>;

/// 別的指令要註冊 Telepy 正在代跑重新加入的通道。/ Another command registers a tunnel Telepy is rejoining right now.
pub const RUN_ACTIVE: &str = "Telepy is rejoining this tunnel on its device right now; wait for it to finish, then run this command again if it is still needed.";

/// 拿下這條通道來交金鑰。/ Take the tunnel to hand its key to the device.
async fn hand_key(state: &AppState, tunnel: &db::tunnels::Tunnel) -> DeviceResult<Operation> {
    operation::take(&state.db, tunnel, Kind::HandKey).await.map_err(|e| match e {
        Refused::By(_) => (StatusCode::CONFLICT, "This tunnel is being deleted in Telepy.".into()),
        Refused::Gone => (StatusCode::NOT_FOUND, "The tunnel was deleted in Telepy.".into()),
        Refused::Db(e) => internal(e),
    })
}

fn no_gateway_host() -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, "Telepy does not know its public host name; set SERVER_DOMAIN.".into())
}

fn internal<E: std::fmt::Display>(e: E) -> (StatusCode, String) {
    tracing::error!(error = %e, "join: registration failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "Telepy could not register this machine; see the server logs.".into())
}

async fn do_register(state: &AppState, headers: &HeaderMap, t: &Ticket, body: &Value) -> DeviceResult<String> {
    let bad = |m: &str| (StatusCode::BAD_REQUEST, m.to_string());
    // 先確認 gateway 位址（沒有就別註冊）。/ The gateway host must be known before anything is recorded.
    if crate::api::scripts::ssh_host(headers, state).is_empty() {
        return Err(no_gateway_host());
    }
    // 腳本偵測到的環境（shell、client、server、init、keepalive 模式）：白名單欄位，記在票與隧道上。
    // What the script found on the device: allow-listed, kept on the ticket and the tunnel's install row.
    let facts = join::parse_facts(body.get("facts"));
    let user = db::users::by_id(&state.db, t.user_id).await.map_err(internal)?.filter(|u| u.is_active).ok_or((StatusCode::FORBIDDEN, "The Telepy account that created this command is disabled.".to_string()))?;

    let key_line = json_str(body, "public_key").unwrap_or_default();
    let mut parts = key_line.split_whitespace();
    let (Some(kind), Some(b64)) = (parts.next(), parts.next()) else { return Err(bad("public_key is missing")) };
    let key = match parts.collect::<Vec<_>>().join(" ") {
        c if c.is_empty() => format!("{kind} {b64}"),
        c => format!("{kind} {b64} {c}"),
    };
    if !super::serialize::is_valid_ssh_public_key(&key) {
        return Err(bad("public_key is not a valid SSH public key"));
    }
    // 腳本自己產的金鑰不會撞到，但 gateway 先認隧道金鑰：把某人的個人金鑰登記成裝置金鑰會讓那個人再也登不上 gateway。
    // The script's own key never collides, but a personal or service key registered here would shadow its real use.
    if let Some(p @ (KeyProblem::Personal | KeyProblem::Service | KeyProblem::Invalid(_))) = super::reverse_keys::device_key_problem(state, &key, user.id).await.map_err(|e| internal(e.body))? {
        return Err(bad(p.message()));
    }
    // 這台機器的 SSH host key（腳本用 ssh-keyscan 讀的）：辨認機器用。/ The machine's host keys (ssh-keyscan on the device).
    let host_keys: Vec<host_keys::KeyInfo> = body
        .get("host_keys")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).filter_map(host_keys::parse_line).take(8).collect())
        .unwrap_or_default();
    let username = json_str(body, "username").unwrap_or_default();
    if !crate::ssh::process::valid_login(&username) {
        return Err(bad("username must use letters, digits, '.', '_' or '-'"));
    }
    let ssh_port = crate::util::json_i64(body, "ssh_port").filter(|p| (1..=65535).contains(p)).unwrap_or(22);
    let hostname = join::clean_hostname(&json_str(body, "hostname").unwrap_or_default());
    let os: String = json_str(body, "os").unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ')).take(64).collect();
    let requested = json_str(body, "name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    // 同一把裝置金鑰再跑一次 = 重新加入同一條隧道（只限同一個使用者）。/ Same key again = rejoin the same tunnel.
    let prefix = db::tunnels::key_pattern(&format!("{kind} {b64}"));
    let existing = db::tunnels::by_key_prefix(&state.db, &prefix).await.map_err(internal)?;
    // 通道頁發的「重新加入」只認那條通道：金鑰對不上就拒絕（不另開通道、不換金鑰）。底下的「這台機器是誰的」「登入帳號
    // 記在誰名下」照通道的擁有者算（發票的人就是擁有者，[`may_rejoin`]）。
    // A rejoin minted on a tunnel's page accepts that tunnel only: another key is refused (never a new tunnel, never a
    // changed key). "Whose machine is this" and the login account below count for the tunnel's owner (who minted it,
    // [`may_rejoin`]).
    let owner_id = match t.rejoin {
        Some(want) => {
            let bound = db::tunnels::by_id(&state.db, want).await.map_err(internal)?.ok_or((StatusCode::NOT_FOUND, "The tunnel this command rejoins was deleted in Telepy.".to_string()))?;
            // 發指令的人現在還是擁有者嗎（通道可能已經轉給別人）。/ Does whoever minted it still own the tunnel?
            if !may_rejoin(user.id, &bound) {
                return Err((StatusCode::FORBIDDEN, "The account that created this command no longer owns this tunnel. Create a new one in Telepy.".into()));
            }
            if existing.as_ref().map(|e| e.id) != Some(want) {
                return Err((StatusCode::CONFLICT, rejoin_mismatch(&bound.host_friendly_name)));
            }
            bound.user_id
        }
        None => {
            if existing.as_ref().is_some_and(|e| e.user_id != user.id) {
                return Err((StatusCode::CONFLICT, "This machine's tunnel key is already registered by another Telepy user.".into()));
            }
            if let Some(e) = existing.as_ref().filter(|_| t.new_only) {
                return Err((StatusCode::CONFLICT, already_a_tunnel(&e.host_friendly_name)));
            }
            user.id
        }
    };
    // Telepy 正在裝置上代跑這條通道的重新加入：別的指令這時註冊，兩支腳本會同時改它的服務。拒絕，指令照樣能用。
    // Telepy is running a rejoin of this tunnel on its device: another command registering now would have two scripts
    // change its service at once. Refused; the command stays usable.
    if let Some(e) = &existing {
        if state.join.run_active_on(e.id, &t.token_hash) {
            return Err((StatusCode::CONFLICT, RUN_ACTIVE.to_string()));
        }
    }
    // 重新加入：從這裡到回答設定為止擁有這條通道，底下的每一步（host key、安裝方式、服務金鑰）都不會落在刪除的清理之後
    // （#734）。/ A rejoin owns the tunnel from here until the configuration is answered, so no step below (host keys,
    // the way in, the service key) lands after a delete's cleanup (#734).
    let existing = match &existing {
        Some(e) => {
            let operation = hand_key(state, e).await?;
            // 用金鑰找到它之後、拿到它之前，金鑰可能換了：這台機器拿的就不是它的金鑰了。/ Its key may have changed after it was
            // found by it and before it was taken: then this machine does not hold the tunnel's key.
            if crate::device_keys::authorized_keys::parse_public_key(&operation.tunnel.key).map(|p| p.bare) != Some(format!("{kind} {b64}")) {
                return Err((StatusCode::CONFLICT, format!("The device key of '{}' was just changed in Telepy, and this machine holds the earlier one; nothing was changed.", operation.tunnel.host_friendly_name)));
            }
            Some(operation)
        }
        None => None,
    };
    // 這台機器已經是誰的（host key 被哪些隧道釘選）？別的帳號的 → 拒絕並告訴那位擁有者；自己的 → 提醒。
    // Whose machine is this already (who pins its host key)? Another account's → refuse and tell its owner; mine → a note.
    // 已經有的通道就是它自己的名稱：不改名，裝置帶來的 `--name` 用不到，所以不檢查、也不拿去用（規則之前取的名稱，例如
    // 只有數字的，帶著自己的名稱再跑一次照樣可以；沒檢查過的字也就到不了別人的紀錄與通知裡）。新通道的名稱照現在的規則
    // 與名單再問一次（[`crate::tunnel_names_refused::refusal`]）：指定的名稱（裝置的 `--name`，或這張票在網頁上填的；
    // 票可以放很久，名單可能在那之後改過）不行就說原因、不替它改；沒指定就用主機名稱，整理成合規的名稱（例如
    // `Nat's MacBook` → `Nat-s-MacBook`），被名單擋下就照順序換一個（[`crate::tunnel_names_refused::from_hostname`]）。
    // A tunnel that exists goes by its own name: it is not renamed, so the `--name` the device sent is neither checked
    // nor used (a name from before a rule, digits alone for one, can be sent along again when its machine joins once
    // more; and text nobody checked never gets into other people's logs and notifications). A new tunnel's name is
    // asked about once more, by today's rule and list ([`crate::tunnel_names_refused::refusal`]): a name that was
    // chosen (the device's `--name`, or the one typed in the web for this ticket; a ticket may wait a long time and
    // the list may have changed since) is refused with the reason and never altered; with none, the hostname, made
    // valid, and when the list refuses that, the next try of [`crate::tunnel_names_refused::from_hostname`].
    let proposed_name = match &existing {
        Some(operation) => operation.tunnel.host_friendly_name.clone(),
        None => {
            let list = db::settings::tunnel_names_refused(&state.db).await.map_err(internal)?;
            let refused = |name: &str| crate::tunnel_names_refused::refusal(&list, name);
            match (requested.as_deref(), t.name.as_deref()) {
                (Some(name), _) => match refused(name) {
                    Some(refusal) => return Err(bad(&format!("--name: {}", refusal.message()))),
                    None => name.to_string(),
                },
                (None, Some(name)) => match refused(name) {
                    Some(refusal) => return Err(bad(&format!("The name chosen for this command, {name}, can no longer be given. {} Run it again with --name and another name.", refusal.message()))),
                    None => name.to_string(),
                },
                (None, None) => match crate::tunnel_names_refused::from_hostname(&list, &crate::tunnel_name::suggest(&hostname)) {
                    Some(name) => name,
                    None => return Err(bad(&format!("This machine's hostname gives a name this server does not give to tunnels ({}). Run it again with --name and another name.", crate::tunnel_names_refused::MESSAGE))),
                },
            }
        }
    };
    let mut same_machine_as = None;
    for hk in &host_keys {
        let others = db::host_keys::claimants(&state.db, &hk.line, existing.as_ref().map_or(0, |o| o.tunnel.id)).await.map_err(internal)?;
        if let Some(foreign) = host_keys::foreign_claimant(&others, owner_id) {
            host_keys::report_claim_attempt(state, foreign, &user.username, &proposed_name, hk).await;
            return Err((StatusCode::CONFLICT, format!("This machine is already managed by another Telepy account: {}.", host_keys::CLAIMED_HINT)));
        }
        // 重新加入時不提：它只認那一條通道，同一台機器上的其他通道跟這次無關。/ Not on a rejoin: it is about that one
        // tunnel; the owner's other tunnels on this machine have nothing to do with it.
        if same_machine_as.is_none() && t.rejoin.is_none() {
            same_machine_as = others.first().map(|c| join::SameMachine { id: c.tunnel_id, name: c.host_friendly_name.clone() });
        }
    }
    // 怎麼加進來的：腳本實際裝的方式（自動但沒有 python3 = 只走 SSH 的 port），舊腳本沒說就用這張票選的。
    // How it was added: what the script actually installed (automatic without python3 = the SSH port only), else
    // this ticket's way.
    let installed = facts.as_ref().and_then(|f| f.get("transport")).and_then(Value::as_str).filter(|w| matches!(*w, "ssh" | "websocket" | "auto"));
    let settings = join::Pending { username: username.clone(), way_in: installed.unwrap_or(&t.transport).to_string(), facts: facts.clone() };
    let (operation, is_new) = match existing {
        Some(operation) => (operation, false),
        None => {
            // 名稱已經問過、合規則：照原樣當起點，不再整理（整理過的字就不是問過的那個了）。/ The name was asked
            // about and is valid: the starting point as it is, not tidied again (a tidied text is not the one that
            // was asked about).
            let base = proposed_name.clone();
            let description = if hostname.is_empty() { format!("Joined with one command ({os})") } else { format!("Joined from {hostname} ({os})") };
            let created = create_tunnel(state, t, &user, base, key.clone(), description, db::tunnels::Joined { username: username.clone(), way_in: settings.way_in.clone() }).await?;
            if let Some(f) = &facts {
                let _ = db::device_install::record_join_facts(&state.db, created.id, &f.to_string()).await;
            }
            (hand_key(state, &created).await?, true)
        }
    };
    let tunnel = &operation.tunnel;
    // 腳本送來的 host key 先記成「未證實」：誰都能把別台機器的公開 host key 填進來，直接釘住就等於替那台機器宣告
    // 主人。第一次真的握手（後端自己的驗證登入，幾秒內）證實的那把才釘選。只在還沒有釘選時記（重新加入時已經
    // 釘選的機器照舊，全都不同就留給連線時的比對去拒絕）。
    // The host keys the script sent are recorded as unverified: anyone can paste another machine's public host key, so
    // pinning them outright would claim that machine. The first real handshake (the backend's own test login, seconds
    // later) pins the one it proves. Only while nothing is pinned (a rejoin keeps its pins; a complete change is left
    // to the mismatch path).
    let pinned = db::host_keys::pinned_lines(&state.db, tunnel.id).await.map_err(internal)?;
    if !host_keys.is_empty() && pinned.is_empty() {
        let mut added = Vec::new();
        for hk in &host_keys {
            if db::host_keys::add_unverified(&state.db, tunnel.id, &hk.key_type, &hk.fingerprint, &hk.line).await.map_err(internal)? {
                added.push(format!("{} {}", hk.key_type, hk.fingerprint));
            }
        }
        if !added.is_empty() {
            state
                .gateway
                .event("host_key_sent", None, u16::try_from(tunnel.reverse_port).ok(), Some(tunnel.id), format!("The install script sent the device host key {} of {}; the first connection confirms it", added.join(", "), tunnel.host_friendly_name))
                .await;
        }
    }
    // 新的通道連同它的登入帳號與連線方式一起建好了。已經有的通道：註冊只拿得出公鑰，等驗證通過（拿著私鑰連上來、Telepy 也
    // 登入成功）才改它的設定（[`join::Pending`]）。
    // A new tunnel was made with its login account and way in. An existing one: a registration only shows a public key, so
    // its settings change once the join is verified (connected with the private key, Telepy logged in).
    let pending = (!is_new).then_some(settings);

    // 重新加入（包括同一把金鑰的一般加入）：舊連線還在就記下它。/ A rejoin: note the connection still carrying it.
    let old_conn = if is_new { None } else { u16::try_from(tunnel.reverse_port).ok().and_then(|p| state.gateway.forward_conn(p)) };
    // 已經有的通道：舊服務可能還連著、或斷了又自己連回來，只有帶這次標記的連線才算換上的新服務。
    // An existing tunnel: its old service may still be connected, or drop and come back on its own; only a connection
    // with this join's tag counts as the replacement.
    // 只給說得出「會用標記」的腳本（`login_tags: true`）：先下載、晚點才跑的舊腳本不會寫它，要求了就永遠驗證不過。
    // Only for a script that says it uses tags (`login_tags: true`): an older script downloaded earlier and run later
    // would never write it, and requiring it would never verify.
    let uses_tags = body.get("login_tags").and_then(Value::as_bool) == Some(true);
    let login_tag = (!is_new && uses_tags).then(join::new_login_tag);
    let reg = Registration { dev: crate::ports::Device::of(tunnel), tunnel_name: tunnel.host_friendly_name.clone(), username: username.clone(), ssh_port, hostname: hostname.clone(), os: os.clone(), same_machine_as: same_machine_as.clone(), facts: facts.clone(), old_conn, pending, login_tag: login_tag.clone() };
    if let Some(updated) = state.join.registered(&t.token_hash, reg) {
        notify_owner(state, &updated);
    }
    // 用掉了這件事寫進資料庫之後才把設定交給裝置：重開機不會讓同一行指令再註冊一次。/ The used ticket is stored before
    // the device gets its configuration: a restart can't let the same command register again.
    state.join.flushed().await;
    let found = facts.as_ref().map(join::facts_summary).filter(|s| !s.is_empty()).map(|s| format!("; found: {}", bare_or_quoted(&s))).unwrap_or_default();
    state
        .gateway
        .event(
            "join",
            None,
            u16::try_from(tunnel.reverse_port).ok(),
            Some(tunnel.id),
            format!("Device {} joined as {} with a one-command install by {} (login {}{found})", if hostname.is_empty() { "?" } else { &hostname }, tunnel.host_friendly_name, made_by(t, &user), bare_or_quoted(&username)),
        )
        .await;
    config_lines(state, headers, &operation, &username, same_machine_as.as_ref(), login_tag.as_deref()).await
}

/// 加入為什麼沒成功。票上的整句照說，只有它的主人看得到；日誌看得到的人多，只說停在哪一步（裝置回了什麼不抄進去）。
/// Why a join did not work out. The ticket says it in full, to its owner only; more people read the log, which says at which step it
/// stopped (what the device answered isn't copied there).
struct Failed {
    detail: String,
    step: String,
}

impl Failed {
    fn gone() -> Failed {
        Failed { detail: TUNNEL_GONE.into(), step: "the tunnel was deleted, or its port or device key changed".into() }
    }

    fn unsaved(e: sqlx::Error) -> Failed {
        Failed { detail: internal(e).1, step: "its settings could not be saved".into() }
    }
}

/// 重新加入帶來的設定，驗證通過之後寫進通道（[`join::Pending`]）：登入帳號（沒有就加，通道沒有預設帳號就設成它）、連線方式、
/// 腳本偵測到的環境。`made_by`：誰下的指令（以前存的票沒記，就是通道的主人）。
/// The settings a rejoin brings, written to the tunnel once it is verified ([`join::Pending`]): the login account (added when missing;
/// the default when there is none), the way in, what the script found. `made_by`: who made the command (a ticket stored before that
/// was kept: the tunnel's owner).
async fn apply_settings(state: &AppState, dev: crate::ports::Device, made_by: Option<Actor>, p: &join::Pending) -> Result<(), Failed> {
    // 找到的帳號不會在設成預設之前被拿掉（`Gate::hold`）。/ The account found can't be removed before it is made the default (`Gate::hold`).
    let turn = state.access.hold().await;
    let mut change = state.gateway.event_log().change().await.map_err(Failed::unsaved)?;
    // 還是驗證過的那條通道、那台機器嗎。/ Still the tunnel and the machine that were checked?
    let tunnel = db::tunnels::by_id(&state.db, dev.tunnel_id).await.map_err(Failed::unsaved)?.filter(|t| crate::ports::Device::of(t) == dev).ok_or_else(Failed::gone)?;
    let was = db::tunnels::seen(change.conn(), tunnel.id).await.map_err(Failed::unsaved)?.ok_or_else(Failed::gone)?;
    let by = match made_by {
        Some(by) => by,
        None => {
            let owner = db::users::by_id(&state.db, tunnel.user_id).await.map_err(Failed::unsaved)?.ok_or_else(Failed::gone)?;
            Actor::web(owner.id, &owner.username)
        }
    };
    let known = db::tunnels::usernames_for_tunnel(&state.db, tunnel.id).await.map_err(Failed::unsaved)?.into_iter().find(|u| u.username == p.username).map(|u| u.id);
    let account = match known {
        Some(id) => id,
        None => {
            let u = db::tunnels::username_added(change.conn(), tunnel.user_id, tunnel.id, &p.username).await.map_err(Failed::unsaved)?;
            change.tell("login_account", Some(tunnel.id), &tunnel_log::account_added(&by, &tunnel.host_friendly_name, &u.username)).await.map_err(Failed::unsaved)?;
            u.id
        }
    };
    if was.account.is_none() {
        db::tunnels::set_default_username(change.conn(), tunnel.id, Some(account)).await.map_err(Failed::unsaved)?;
        tunnel_log::tell_changed(&mut change, &by, tunnel.id, &was).await.map_err(Failed::unsaved)?;
    }
    change.commit().await.map_err(Failed::unsaved)?;
    drop(turn);
    if known.is_none() {
        notify::tunnel_users(state, &tunnel, "TUNNEL-USERNAMES-UPDATED", &format!("Usernames updated for tunnel '{}'", tunnel.host_friendly_name)).await.map_err(Failed::unsaved)?;
    }
    if let Some(f) = &p.facts {
        let _ = db::device_install::record_join_facts(&state.db, tunnel.id, &f.to_string()).await;
    }
    db::tunnels::set_way_in(&state.db, tunnel.id, &p.way_in).await.map_err(Failed::unsaved)?;
    state.device_keys.kick(tunnel.id);
    notify::tunnel_updated(state, &tunnel).await.map_err(Failed::unsaved)
}

/// 註冊的回答（`GET …/config` 再拿一次也是這些）：隧道、安裝代號、gateway、服務金鑰、host key、網址。
/// The registration answer, also served again by `GET …/config`.
async fn config_lines(state: &AppState, headers: &HeaderMap, operation: &Operation, username: &str, same_machine_as: Option<&join::SameMachine>, login_tag: Option<&str>) -> DeviceResult<String> {
    // 裝置只授權這條隧道自己的服務金鑰。/ The device authorizes this tunnel's own service key only.
    let tunnel = &operation.tunnel;
    let service_key = crate::ssh::tunnel_keys::for_device(state, operation).await.map_err(internal)?;
    let gateway_host = crate::api::scripts::ssh_host(headers, state);
    let gateway_alias = crate::scripts::gateway_alias(&crate::api::scripts::server_domain(headers, state), &gateway_port(state));
    if gateway_host.is_empty() {
        return Err(no_gateway_host());
    }
    // 裝置上的名稱都用這個代號（不含使用者、伺服器或隧道名稱；重新加入沿用同一個）。
    // Everything on the device is named after this id (no user, server or tunnel name; a rejoin keeps it).
    let install_id = db::device_install::ensure(&state.db, tunnel.id).await.map_err(internal)?;
    let mut lines = vec![
        ("TUNNEL_ID", tunnel.id.to_string()),
        ("INSTALL_ID", install_id),
        ("TUNNEL_NAME", tunnel.host_friendly_name.clone()),
        ("REVERSE_PORT", tunnel.reverse_port.to_string()),
        ("USERNAME", username.to_string()),
        ("GATEWAY_HOST", gateway_host),
        ("GATEWAY_ALIAS", gateway_alias),
        ("GATEWAY_PORT", gateway_port(state)),
        ("GATEWAY_USER", state.config.gateway_user.clone()),
        ("SERVICE_KEY", service_key.trim().to_string()),
    ];
    for k in state.gateway.host_public_keys() {
        lines.push(("HOST_KEY", k));
    }
    // 已經有的通道：新服務用這個標記登入（`telepy-<代號>.<標記>`），驗證只認它。/ An existing tunnel: the new service logs
    // in with this tag (`telepy-<id>.<tag>`), and the check only counts that.
    if let Some(tag) = login_tag {
        lines.push(("LOGIN_TAG", tag.to_string()));
    }
    if let Some(same) = same_machine_as {
        lines.push(("SAME_MACHINE_AS", same.name.clone()));
        lines.push(("SAME_MACHINE_ID", same.id.to_string()));
    }
    lines.push(("WEB_URL", format!("{}/tunnels", base_url(state, headers))));
    lines.push(("WS_URL", ws_url(&base_url(state, headers))));
    Ok(join::kv_lines(&lines))
}

/// 下這行指令的人（[`Ticket::by`]；以前存的票沒記，就是它的主人）。/ Who made the command ([`Ticket::by`]; for a ticket stored before that was kept, its owner).
fn made_by(t: &Ticket, owner: &User) -> Actor {
    t.by.clone().unwrap_or_else(|| Actor::web(owner.id, &owner.username))
}

/// 建新隧道：名稱撞到就加 `-2`…，反向 port 挑沒人用的。做這件事的是下那行指令的人（[`made_by`]）。
/// Create with the first free name and a free port. Who does it is who made the command ([`made_by`]).
async fn create_tunnel(state: &AppState, t: &Ticket, user: &User, base: String, key: String, description: String, joined: db::tunnels::Joined) -> DeviceResult<db::tunnels::Tunnel> {
    let by = made_by(t, user);
    let (read, user_id, own_keys) = (state.clone(), user.id, t.key_list_mine);
    let decide = async move {
        // 撞名時加的 `-2`、`-3` 也是新名稱：規則或名單不收的跳過（`office` 被用掉、名單有 `office-2` 時用 `office-3`）。
        // The `-2`, `-3` put on a taken name are new names too: one the rule or the list refuses is passed over
        // (with `office` taken and `office-2` listed, it is `office-3`).
        // 名稱本身在這裡、拿著寫入連線時再問一次：先前問過之後名單可能改了，這時不能悄悄改用 `-2`（指定的名稱不替它改），
        // 照樣說原因，票還能用。/ The name itself is asked about once more here, while the writer is held: the list may
        // have changed since it was asked, and then it must not quietly become `-2` (a chosen name is never altered);
        // the reason is given as before and the ticket stays usable.
        let list = db::settings::tunnel_names_refused(&read.db).await?;
        if let Some(refusal) = crate::tunnel_names_refused::refusal(&list, &base) {
            return Err(ApiError::error(StatusCode::BAD_REQUEST, format!("The name {base} can no longer be given. {} Run it again with --name and another name.", refusal.message())));
        }
        let mut name = None;
        for candidate in join::name_candidates(&base) {
            if crate::tunnel_names_refused::refusal(&list, &candidate).is_none() && !db::tunnels::name_taken_ignoring_case(&read.db, &candidate, None).await? {
                name = Some(candidate);
                break;
            }
        }
        let name = name.ok_or_else(|| ApiError::error(StatusCode::CONFLICT, "Every variant of this tunnel name is taken or is one this server does not give to tunnels; pass --name."))?;
        if let Some(problem) = super::reverse_keys::device_key_problem(&read, &key, user_id).await? {
            return Err(ApiError::error(StatusCode::CONFLICT, problem.message()));
        }
        let port = find_free_port(&read.status.used_ports(&read.db).await?).map_err(|e| ApiError::error(StatusCode::SERVICE_UNAVAILABLE, e))?;
        Ok(db::tunnels::Creation { user_id, name, key, port, description: Some(description), own_keys, joined: Some(joined) })
    };
    super::tunnels::make(state, by, decide, || ()).await.map_err(|e| match e.body.get("error").and_then(Value::as_str) {
        Some(msg) if e.status != StatusCode::INTERNAL_SERVER_ERROR => (e.status, msg.to_string()),
        _ => internal(&e.body),
    })
}

/// 裝置資訊重新問一次（在線才問）。/ Ask the device facts again (when online).
async fn refresh_facts(state: &AppState, tunnel_id: i64) {
    if !state.config.device_probe_on() {
        return;
    }
    let Ok(Some(t)) = db::tunnels::by_id(&state.db, tunnel_id).await else { return };
    let state = state.clone();
    tokio::spawn(async move {
        crate::device_info::ask_and_store(&state, &t, &Told::default()).await;
    });
}

/// 票登記的通道不見了（或換了 port、裝置金鑰）。/ The ticket's tunnel is gone (or its port or device key changed).
const TUNNEL_GONE: &str = "The tunnel this command registered was deleted in Telepy (or its port or device key changed), so it was not checked.";

/// 推進進度：隧道連上 → 已連線，並在背景試登入一次（每張票同時只跑一個）。
/// Move the ticket forward: tunnel up → connected, then one background test login at a time.
pub(super) async fn advance(state: &AppState, t: Ticket) -> Ticket {
    let (Some(port), Some(username)) = (t.reverse_port, t.username.clone()) else { return t };
    if !matches!(t.phase, Phase::Registered | Phase::Connected) {
        return t;
    }
    // 票登記的那條通道還在、目的地也還是登記時的那個嗎（刪掉之後 port 可能給了別人的通道；換了
    // 金鑰就是別台機器）。/ Is the ticket's tunnel still there with the destination it was registered with (once deleted,
    // its port may belong to someone else's tunnel; another key is another machine)?
    let same = match t.tunnel_id {
        Some(id) => match db::tunnels::by_id(&state.db, id).await {
            Ok(row) => row.map(|tn| crate::ports::Device::of(&tn)).filter(|dev| dev.port == port && t.dev.is_none_or(|d| d == *dev)),
            // 查不到（資料庫忙）不算不見：下次再看。/ A failed read is not "gone": look again next time.
            Err(_) => return t,
        },
        None => None,
    };
    let Some(dev) = same else {
        return match state.join.set_phase(&t.token_hash, Phase::Failed, Some(TUNNEL_GONE.to_string())) {
            Some(u) => {
                notify_owner(state, &u);
                u
            }
            None => t,
        };
    };
    // 重新加入一條在線的通道：登記時那條舊連線不算，要等換上的新服務連上。/ A rejoin of an online tunnel: the old
    // connection does not count; wait for the replacement's.
    // 有加入標記的（已經有的通道）：只認登入名稱帶著它的連線。/ With a join tag (an existing tunnel): only a connection
    // whose login name carries it.
    let carrier = u16::try_from(port)
        .ok()
        .and_then(|p| state.gateway.forward_conn(p))
        .filter(|&c| Some(c) != t.old_conn && t.login_tag.as_ref().is_none_or(|tag| state.gateway.tag_of(c).as_ref() == Some(tag)));
    let Some(carrier) = carrier else { return t };
    let mut current = t.clone();
    // 重開機後才驗證的重新加入：那句說明留著。/ A rejoin checked after a restart keeps its note.
    let resumed = t.detail.clone().filter(|d| d == join::RESUMED_NOTE);
    if t.phase == Phase::Registered {
        if let Some(u) = state.join.set_phase(&t.token_hash, Phase::Connected, resumed.clone()) {
            notify_owner(state, &u);
            current = u;
        }
    }
    if state.join.begin_verify(&t.token_hash) {
        let state = state.clone();
        let (hash, made_by) = (t.token_hash.clone(), t.by.clone());
        let tunnel_id = t.tunnel_id;
        tokio::spawn(async move {
            let result = tokio::time::timeout(VERIFY_TIMEOUT, crate::ssh::device::connect_through(&state, &username, dev, Some(carrier))).await;
            let mut failed = match result {
                Ok(Ok(_conn)) => None,
                // 驗證途中通道刪了或換了號碼：跟上面同一句，不是登入失敗。/ The tunnel was deleted or renumbered during the
                // check: the same note as above, not a failed login.
                Ok(Err(e)) if crate::ports::superseded(&e) => Some(Failed::gone()),
                Ok(Err(e)) => Some(Failed { detail: join::explain_login_error(&format!("{e:#}"), &username), step: format!("Telepy could not log in to the device as {username}") }),
                Err(_) => Some(Failed { detail: join::explain_login_error("timed out", &username), step: "the device did not answer Telepy's login in time".into() }),
            };
            // 通過了：已經有的通道這時才改設定。/ Verified: only now does an existing tunnel take the new settings.
            if failed.is_none() {
                if let Some(p) = state.join.take_pending(&hash) {
                    match apply_settings(&state, dev, made_by, &p).await {
                        // 帳號可能是這時才有的：裝置資訊重新問一次，不等明天的例行檢查。/ The login account may exist
                        // only now: ask for the device facts again instead of waiting for tomorrow's pass.
                        Ok(()) => refresh_facts(&state, dev.tunnel_id).await,
                        Err(why) => failed = Some(why),
                    }
                }
            }
            let phase = if failed.is_some() { Phase::Failed } else { Phase::Verified };
            let detail = failed.as_ref().map(|f| f.detail.clone()).or(resumed);
            // 先記結果再解鎖：同時來的查詢不會再登入一次。/ Record the result before unlocking, so a lookup at the same
            // moment doesn't log in again.
            let updated = state.join.set_phase(&hash, phase, detail);
            state.join.end_verify(&hash);
            if let Some(u) = updated {
                let name = u.tunnel_name.as_deref().unwrap_or("?");
                let msg = match failed {
                    None => format!("One-command join of {name} verified: Telepy logged in as {}", bare_or_quoted(&username)),
                    Some(why) => format!("One-command join of {name} failed: {}", why.step),
                };
                state.gateway.event("join", None, u16::try_from(port).ok(), tunnel_id, msg).await;
                notify_owner(&state, &u);
                // 記下腳本裝了什麼（等腳本寫完 uninstall 等檔案再看）。/ Record what the script installed (once it finished).
                if phase == Phase::Verified {
                    if let Some(id) = tunnel_id {
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        if let Ok(Some(t)) = db::tunnels::by_id(&state.db, id).await {
                            let _ = crate::device_install::survey_and_record(&state, &t).await;
                        }
                    }
                }
            }
        });
    }
    current
}

#[utoipa::path(get, path = "/api/join/{token}/status", tag = "Device join", params(("token" = String, Path, description = "Join token"), ("soft" = Option<String>, Query, description = "1 = always 200 with STATUS=<code> first")), responses((status = 200, description = "KEY=value lines: PHASE (waiting | registered | connected | verified | failed), DETAIL, TUNNEL_ID, TRANSPORT (the way the command asks for: ssh | websocket | auto)", content_type = "text/plain", body = String), (status = 404, description = "ERROR=…", content_type = "text/plain", body = String)))]
async fn device_status(State(state): State<AppState>, Path(token): Path<String>, Query(q): SoftQuery) -> Response {
    status_with(&state, &token, join::wants_soft(&q)).await
}

#[utoipa::path(post, path = "/api/join/status", tag = "Device join", params(("soft" = Option<String>, Query, description = "1 = always 200 with STATUS=<code> first")), request_body = super::schemas::JoinTokenBody, responses((status = 200, description = "The same KEY=value lines as `GET /api/join/{token}/status`", content_type = "text/plain", body = String), (status = 400, description = "ERROR=… (no token)", content_type = "text/plain", body = String), (status = 404, description = "ERROR=…", content_type = "text/plain", body = String)))]
async fn status_by_body(State(state): State<AppState>, Query(q): SoftQuery, raw: Bytes) -> Response {
    let soft = join::wants_soft(&q);
    match device_body(&raw).as_ref().and_then(body_token) {
        Some(token) => status_with(&state, &token, soft).await,
        None => device_error(StatusCode::BAD_REQUEST, NO_TOKEN, soft),
    }
}

async fn status_with(state: &AppState, token: &str, soft: bool) -> Response {
    let Some(t) = state.join.by_token(token) else {
        return device_error(StatusCode::NOT_FOUND, "This join command is invalid or has expired.", soft);
    };
    let t = advance(state, t).await;
    let phase = serde_json::to_value(t.phase).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    answer(
        StatusCode::OK,
        // TRANSPORT：這張指令要的方式（ssh / websocket / auto），Windows 的腳本在用掉 token 前先看（它只走 SSH 的 port）。
        // TRANSPORT: the way this command asks for; the Windows script reads it before it uses the token (SSH port only).
        join::kv_lines(&[("PHASE", phase), ("DETAIL", t.detail.clone().unwrap_or_default()), ("TUNNEL_ID", t.tunnel_id.map(|i| i.to_string()).unwrap_or_default()), ("TRANSPORT", t.transport.clone())]),
        soft,
    )
}
