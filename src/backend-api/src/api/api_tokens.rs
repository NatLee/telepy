//! 個人 API token 的管理端點（只有網頁登入能用；token 自己不能建 token）：
//! - `POST /api/auth/tokens`：建立（帳號有第二因素時要 `reauth`）→ 祕密只回這一次
//! - `GET /api/auth/tokens`、`DELETE /api/auth/tokens/{id}`：自己的
//! - `GET /api/user/users/{id}/tokens`、`DELETE /api/user/users/{id}/tokens/{tid}`：管理員
//!
//! 撤銷立即生效（快取清掉、它開的 session 關掉）。驗證在 `auth::api_tokens` + `auth::mcp`。
//! Personal API token management (web sign-ins only — a token cannot mint tokens). Creating needs `reauth` once the
//! account has a second factor; the secret is returned once. Revocation is immediate (cache cleared, its sessions closed).

use crate::util::TimeMath;
use crate::util::JsonAt;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::Body;
use crate::auth::api_tokens::{self, MAX_PER_USER, NEVER, NEVER_WORD};
use crate::auth::extractor::Delegated;
use crate::auth::mcp::Credential;
use crate::auth::AuthUser;
use crate::db::{self, api_tokens::ApiToken, users::User};
use crate::error::{ApiError, ApiResult};
use crate::permissions;
use crate::state::AppState;
use crate::util::{db_time, db_to_iso_utc_z, opt_db_to_iso_utc_z, plural, quoted};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_mine, create))
        .routes(routes!(calls))
        .routes(routes!(call_stats))
        .routes(routes!(catalogue))
        .routes(routes!(revoke_mine))
        .routes(routes!(list_for_user))
        .routes(routes!(revoke_for_user))
}

/// 到期時間：一定要說（漏填不會變成不到期）；日期要在未來；`"never"` = 不會到期。站台設了 `api_token_max_days`
/// （> 0）時不能不到期，也不能超過那個天數（多給一天，網頁送「那天結束」）。回傳 None = 不會到期。
/// The expiry must be stated (leaving it out never means "no expiry"): a date in the future, or `"never"`. With the
/// site's `api_token_max_days` (> 0) a token must expire, within that many days (a day of slack: the web sends the
/// end of the chosen day). None = never expires. `allow_never` = 站台准不准這種 token 不到期（`api_token_allow_never`）。
/// `allow_never` = whether the site lets this kind of token go without an expiry (`api_token_allow_never`).
/// 站台不准不到期時的訊息。/ The message when the site does not allow tokens without an expiry.
pub const NEVER_OFF: &str = "Tokens on this server must have an expiry date.";

pub fn check_expiry(given: &Value, now: chrono::DateTime<chrono::Utc>, max_days: i64, allow_never: bool) -> Result<Option<chrono::DateTime<chrono::Utc>>, String> {
    let limit = || format!("Tokens on this server must expire within {max_days} days.");
    if given.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case(NEVER_WORD)) {
        return if max_days > 0 {
            Err(limit())
        } else if !allow_never {
            Err(NEVER_OFF.into())
        } else {
            Ok(None)
        };
    }
    match crate::expiry::parse_expiry(given)? {
        None if max_days > 0 => Err(format!("Pick when the token expires (within {max_days} days).")),
        None if !allow_never => Err("Pick when the token expires.".into()),
        None => Err("Pick when the token expires, or \"never\" for a token that does not expire.".into()),
        Some(t) if t <= now => Err(crate::expiry::NOT_AHEAD.into()),
        Some(t) if max_days > 0 && t > now.plus(crate::util::span::days(max_days)).plus(crate::util::span::days(1)) => Err(limit()),
        Some(t) => Ok(Some(t)),
    }
}

pub(crate) fn summary_json(s: Option<&db::api_calls::Summary>) -> Value {
    let s = s.cloned().unwrap_or_default();
    json!({
        "calls_24h": s.calls_24h,
        "calls_7d": s.calls_7d,
        "errors_7d": s.errors_7d,
        "last_call_at": opt_db_to_iso_utc_z(&s.last_call_at),
        "last_status": s.last_status,
    })
}

/// 建立 token 時的 `proxy_destinations`：沒給 / null = 代理可連任何地方；給了清單就只准那些，而且 token 必須有 `proxy:use`。
/// `proxy_destinations` on create: missing / null = the proxy may go anywhere; a list allows only those, and needs `proxy:use`.
pub(crate) fn destinations_field(body: &Value, scopes: &[String]) -> ApiResult<Option<Vec<crate::proxy::destinations::Dest>>> {
    const F: &str = "proxy_destinations";
    match body.get(F) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => {
            if !scopes.iter().any(|s| s == "proxy:use") {
                return Err(ApiError::field(F, "Only a token with proxy:use has proxy destinations."));
            }
            let items = a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<String>>>().ok_or_else(|| ApiError::field(F, "Expected a list of host:port strings."))?;
            crate::proxy::destinations::parse_list(&items).map(Some).map_err(|e| ApiError::field(F, e))
        }
        Some(_) => Err(ApiError::field(F, "Expected a list of host:port strings, or null for any destination.")),
    }
}

/// 事件文字裡的目的地：「; proxy only to a, b」或空字串。/ The destinations in an event line: "; proxy only to a, b", or nothing.
pub(crate) fn destinations_note(list: Option<&[crate::proxy::destinations::Dest]>) -> String {
    list.map(|l| format!("; proxy only to {}", crate::proxy::destinations::shown_list(l).join(", "))).unwrap_or_default()
}

pub(crate) async fn token_json(state: &AppState, t: &ApiToken) -> Value {
    let mut v = token_json_bare(state, t).await;
    let sums = db::api_calls::summaries(&state.db, &[t.id]).await.unwrap_or_default();
    v.put("calls", summary_json(sums.get(&t.id)));
    v
}

pub(crate) async fn token_json_bare(state: &AppState, t: &ApiToken) -> Value {
    let now = crate::util::now_db();
    let now_naive = chrono::Utc::now().naive_utc();
    let tunnels = match t.tunnel_id_list() {
        None => Value::Null,
        Some(ids) => {
            let mut out = Vec::new();
            for id in ids {
                let name = db::tunnels::by_id(&state.db, id).await.ok().flatten().map(|t| t.host_friendly_name);
                out.push(json!({ "id": id, "name": name }));
            }
            Value::Array(out)
        }
    };
    json!({
        "id": t.id,
        "name": t.name,
        "prefix": t.prefix,
        "scopes": t.scopes(),
        "tunnels": tunnels,
        // 裝置代理只准連到這些（null = 不限）。/ Where the device proxy may connect (null = anywhere).
        "proxy_destinations": t.destination_list().map(|l| crate::proxy::destinations::shown_list(&l)),
        // 不會到期 = null + `never_expires`。/ Never expires = null plus `never_expires`.
        "expires_at": t.expires_iso(),
        "never_expires": t.never_expires(),
        "idle_days": t.idle_days(now_naive),
        "unused_too_long": t.unused_too_long(now_naive),
        "created_at": db_to_iso_utc_z(&t.created_at),
        "last_used_at": opt_db_to_iso_utc_z(&t.last_used_at),
        "last_used_ip": t.last_used_ip,
        "revoked_at": opt_db_to_iso_utc_z(&t.revoked_at),
        "expired": t.revoked_at.is_none() && t.expires_at.as_str() <= now.as_str(),
        "active": t.is_active(&now),
        "sessions": state.ai.list().iter().filter(|s| s.credential == Credential::Token(t.id)).count(),
        "browsers": state.ai.browsers.list().iter().filter(|b| b.credential == Credential::Token(t.id)).count(),
        "call_count": t.call_count,
    })
}

async fn list_json(state: &AppState, user_id: i64) -> ApiResult<Value> {
    let tokens = db::api_tokens::for_user(&state.db, user_id).await?;
    let ids: Vec<i64> = tokens.iter().map(|t| t.id).collect();
    let sums = db::api_calls::summaries(&state.db, &ids).await?;
    // 帳號停用時 token 沒有被撤銷，只是每次使用都被拒絕（重新啟用就恢復）：清單要說得出來。
    // A disabled account's tokens are not revoked, only refused at every use (they work again once it is enabled): a list has to be able to say so.
    let owner_disabled = db::users::by_id(&state.db, user_id).await?.is_some_and(|u| !u.is_active);
    let mut out = Vec::new();
    for t in &tokens {
        let mut v = token_json_bare(state, t).await;
        v.put("calls", summary_json(sums.get(&t.id)));
        v.put("owner_disabled", json!(owner_disabled));
        out.push(v);
    }
    Ok(Value::Array(out))
}

/// 撤銷的那一行怎麼指出是哪一把，和一起結束了幾個 session：「tpt_96zbYI…; 2 sessions closed」。早就到期、也沒有開著的 session：
/// 沒有什麼因為撤銷而結束，不寫。
/// How the line about a revoked token tells which one it was, and how many sessions ended with it: "tpt_96zbYI…; 2 sessions closed".
/// One that had run out and held nothing open: revoking it ended nothing, so there is no line.
pub(super) fn ended(t: &ApiToken, sessions: usize) -> Option<String> {
    let closed = if sessions == 0 { String::new() } else { format!("; {} closed", plural(sessions, "session", "sessions")) };
    (t.is_active(&crate::util::now_db()) || sessions > 0).then(|| format!("{}…{closed}", t.prefix))
}

/// 撤銷 `owner` 的一把，連同它的那一行；然後清快取、關掉它開的 session。/ Revokes one of `owner`'s, with its line; then the cache is cleared and its sessions are closed.
async fn revoke(state: &AppState, t: &ApiToken, owner: &User, by: &User) -> ApiResult<()> {
    let it = Credential::Token(t.id);
    let mut change = state.gateway.event_log().change().await?;
    if !db::api_tokens::revoke(change.conn(), t.id, None).await? {
        return Ok(());
    }
    let of = if by.id == owner.id { String::new() } else { format!(" of {}", owner.username) };
    if let Some(which) = ended(t, crate::ai::held_by(state, it)) {
        change.tell("api_token", None, &format!("{} revoked the API token {}{of} ({which})", by.username, quoted(&t.name))).await?;
    }
    change.commit().await?;
    state.api_tokens.invalidate();
    crate::ai::close_for(state, it, crate::ai::CloseReason::Revoked).await;
    Ok(())
}

pub(crate) fn web_only(d: &Delegated) -> ApiResult<()> {
    if d.0.is_some() {
        return Err(ApiError::new(StatusCode::FORBIDDEN, json!({ "error": "Manage API tokens in the Telepy web app.", "code": "token_route" })));
    }
    Ok(())
}

#[utoipa::path(get, path = "/api/auth/tokens", tag = "API Tokens", security(("bearer" = [])), responses((status = 200, description = "Your API tokens: live ones plus those revoked or expired in the last 30 days, newest first", body = Vec<super::schemas::ApiToken>)))]
async fn list_mine(State(state): State<AppState>, AuthUser(me): AuthUser) -> ApiResult<Json<Value>> {
    // token 也能讀（唯讀、只有自己的）：`telepy api tokens`。/ Tokens may read it too (own, read-only).
    Ok(Json(list_json(&state, me.id).await?))
}

#[utoipa::path(post, path = "/api/auth/tokens", tag = "API Tokens", security(("bearer" = [])), request_body = super::schemas::ApiTokenCreate, responses(
    (status = 201, description = "Created; `secret` is shown only now", body = super::schemas::ApiTokenCreated),
    (status = 400, description = "Field errors ({field: [msg]})", body = super::schemas::ErrorBody),
    (status = 403, description = "reauth_required, or the API tokens feature is off", body = super::schemas::ErrorBody),
))]
async fn create(State(state): State<AppState>, headers: HeaderMap, AuthUser(me): AuthUser, d: Delegated, body: Body) -> ApiResult<(StatusCode, Json<Value>)> {
    web_only(&d)?;
    let body = body.0;
    let name = api_tokens::validate_name(body.get("name").and_then(Value::as_str).unwrap_or_default()).map_err(|e| ApiError::field("name", e))?;
    let requested: Vec<String> = body.get("scopes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let scopes = api_tokens::parse_scopes(&requested).map_err(|e| ApiError::field("scopes", e))?;
    // 撤銷也收不回來的 scope 要再點名一次（視窗上是那個警告）。/ A scope whose doing outlives the revoking is named once more
    // (the warning in the dialog).
    let confirmed: Vec<&str> = body.get("confirm").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let unsure = scopes.iter().filter(|s| !confirmed.contains(&s.as_str())).find_map(|s| Some((s, crate::oauth::danger(s)?)));
    if let Some((s, does)) = unsure {
        return Err(ApiError::field("scopes", format!("{s} lets this token {does}. Name it in `confirm` as well to say you mean it.")));
    }
    let site = db::settings::get_solo(&state.db).await?;
    let expires = check_expiry(body.get("expires_at").unwrap_or(&Value::Null), chrono::Utc::now(), site.api_token_max_days, site.api_token_allow_never).map_err(|e| ApiError::field("expires_at", e))?;
    let expires_db = expires.map(db_time).unwrap_or_else(|| NEVER.to_string());
    let tunnel_ids: Option<Vec<i64>> = match body.get("tunnel_ids") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => {
            let mut ids: Vec<i64> = a.iter().filter_map(Value::as_i64).collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                return Err(ApiError::field("tunnel_ids", "Pick at least one tunnel, or allow every tunnel."));
            }
            for id in &ids {
                let visible = match db::tunnels::by_id(&state.db, *id).await? {
                    Some(t) => permissions::effective_for(&state.db, me.id, &t).await?.is_some(),
                    None => false,
                };
                if !visible {
                    return Err(ApiError::field("tunnel_ids", format!("Tunnel {id} not found.")));
                }
            }
            Some(ids)
        }
        Some(_) => return Err(ApiError::field("tunnel_ids", "Expected a list of tunnel ids or null.")),
    };
    let destinations = destinations_field(&body, &scopes)?;
    if db::api_tokens::active_count(&state.db, me.id).await? >= MAX_PER_USER {
        return Err(ApiError::field("name", format!("You already have {MAX_PER_USER} tokens. Revoke one first.")));
    }
    // 跟新增 passkey 一樣：有第二因素就要再確認一次是你。/ Like adding a passkey: confirm it's you once you have a factor.
    crate::api::mfa::require_reauth(&state, &headers, &me, body.get("reauth")).await?;
    let secret = api_tokens::new_secret();
    let hash = crate::oauth::hash_token(&secret);
    let prefix = api_tokens::shown_prefix(&secret);
    let scope = scopes.join(" ");
    let mut change = state.gateway.event_log().change().await?;
    let row = db::api_tokens::create(
        change.conn(),
        db::api_tokens::NewToken { user_id: me.id, name: &name, prefix: &prefix, token_hash: &hash, scope: &scope, tunnel_ids: tunnel_ids.as_deref(), expires_at: &expires_db, machine: None, proxy_destinations: destinations.as_deref() },
    )
    .await?;
    let tunnels = tunnel_ids.as_ref().map(|ids| format!("{} tunnel(s)", ids.len())).unwrap_or_else(|| "every tunnel".into());
    let life = row.expires_iso().map(|at| format!("expires {at}")).unwrap_or_else(|| "never expires".into());
    let line = format!("{} created the API token {} ({prefix}…; {scope}{}; {tunnels}; {life})", me.username, quoted(&name), destinations_note(destinations.as_deref()));
    change.tell("api_token", None, &line).await?;
    change.commit().await?;
    state.api_tokens.invalidate();
    Ok((StatusCode::CREATED, Json(json!({ "token": token_json(&state, &row).await, "secret": secret }))))
}

#[utoipa::path(delete, path = "/api/auth/tokens/{id}", tag = "API Tokens", security(("bearer" = [])), params(("id" = i64, Path)), responses((status = 204, description = "Revoked; requests with it fail at once and its sessions are closed"), (status = 404, body = super::schemas::ErrorBody)))]
async fn revoke_mine(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    web_only(&d)?;
    let t = db::api_tokens::by_id(&state.db, id).await?.filter(|t| t.user_id == me.id).ok_or_else(ApiError::drf_not_found)?;
    revoke(&state, &t, &me, &me).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- call log

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct CallsQuery {
    scope: Option<String>,
    token_id: Option<i64>,
    grant_id: Option<i64>,
    user_id: Option<i64>,
    /// 用帳號名找人（給 `telepy api activity --user <name>`，token 打不到使用者清單）。/ A person by username.
    username: Option<String>,
    status: Option<String>,
    method: Option<String>,
    limit: Option<i64>,
    before: Option<i64>,
}

/// 每頁預設 / 最多幾列（網頁一次加 300）。/ Rows per page by default and at most (the web adds 300 at a time).
pub const CALLS_DEFAULT_LIMIT: i64 = 300;
pub const CALLS_MAX_LIMIT: i64 = 1000;

pub(crate) fn call_json(c: &db::api_calls::Call, visible: Option<&std::collections::HashSet<i64>>) -> Value {
    // 「我的」：隧道名稱只給看得到那條隧道的人（被拒絕的請求可能指向別人的隧道）。/ Tunnel names only for tunnels the viewer can see.
    let tunnel = c.tunnel_id.map(|id| {
        let name = if visible.map(|v| v.contains(&id)).unwrap_or(true) { c.tunnel_name.clone() } else { None };
        json!({ "id": id, "name": name })
    });
    json!({
        "id": c.id,
        "at": db_to_iso_utc_z(&c.at),
        "user": { "id": c.user_id, "username": c.username },
        "token": c.token_id.map(|id| json!({ "id": id, "name": c.token_name, "prefix": c.token_prefix, "machine": c.token_machine_tunnel_id.is_some() })),
        "grant_id": c.grant_id,
        "client_name": c.client_name,
        "kind": c.kind,
        "method": c.method,
        "route": c.route,
        "tunnel": tunnel,
        "status": c.status,
        "duration_ms": c.duration_ms,
        "ip": c.ip,
        "error": c.error,
    })
}

/// 呼叫紀錄與它的圖表看得到誰的：`mine` = 自己的，加上（網頁登入時）自己管理的隧道上的通道 token——它們不屬於任何人，
/// 紀錄記在機器身分名下；token 讀到的仍然只有它自己的。`all` = 全站，只給管理員，可以再指定一個人。
/// 回 (範圍, 限定的使用者, 另外也要的 token)。
/// Whose calls the log and its chart show: `mine` = your own plus, from a web sign-in, those of tunnel tokens on
/// tunnels you manage (they belong to nobody, so their rows sit under the machine identity); a token still reads just
/// its own. `all` = the whole site, admins only, optionally one person. Returns (scope, the user to limit to, tokens
/// to include as well).
async fn call_scope(state: &AppState, me: &User, d: &Delegated, scope: Option<&str>, user_id: Option<i64>, username: Option<&str>) -> ApiResult<(super::ViewScope, Option<i64>, Vec<i64>)> {
    let scope = super::ViewScope::parse(scope, me.is_superuser)?;
    let by_name = match username.map(str::trim).filter(|n| !n.is_empty()) {
        None => None,
        Some(name) => Some(db::users::by_username(&state.db, name).await?.ok_or_else(|| ApiError::bad_request(format!("no user called {name}")))?.id),
    };
    let wanted = by_name.or(user_id);
    Ok(match scope {
        super::ViewScope::Mine => {
            if wanted.is_some_and(|u| u != me.id) {
                return Err(ApiError::bad_request("user_id needs scope=all"));
            }
            let also = if d.0.is_none() { super::machine_tokens::managed(state, me).await?.into_iter().flat_map(|(_, toks)| toks).map(|k| k.id).collect() } else { vec![] };
            (scope, Some(me.id), also)
        }
        super::ViewScope::All => (scope, wanted, vec![]),
    })
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct StatsQuery {
    scope: Option<String>,
    token_id: Option<i64>,
    grant_id: Option<i64>,
    user_id: Option<i64>,
    username: Option<String>,
    days: Option<i64>,
}

/// 圖表預設看幾天、最多幾天（= 彙總留多久）。/ Days a chart covers by default and at most (= how long the roll-up is kept).
pub const STATS_DEFAULT_DAYS: i64 = 30;
/// 「最常呼叫」列幾個路由。/ How many routes "most called" lists.
pub const STATS_TOP_ROUTES: i64 = 8;

/// 呼叫量的圖表：每小時的次數與錯誤數、最常呼叫的路由、合計。讀每小時彙總，所以明細被修剪後數字仍然完整；範圍跟
/// 呼叫紀錄一樣。指定一個憑證時多回它的明細現在留到哪裡（`detail`）。
/// The call volume chart: calls and errors per hour, the most-called routes and totals. It reads the hourly roll-up,
/// so the numbers stay whole after detail rows are trimmed; the scope is the call log's. With one credential picked,
/// `detail` also says how far its detail rows go back.
#[utoipa::path(get, path = "/api/auth/tokens/calls/stats", tag = "API Tokens", security(("bearer" = [])), params(
    ("scope" = Option<String>, Query, description = "`mine` (default) or `all` (admins only), as for the call log"),
    ("token_id" = Option<i64>, Query, description = "Only one API token (a personal one, or from a web sign-in a tunnel token on a tunnel you manage)"),
    ("grant_id" = Option<i64>, Query, description = "Only one connected app (OAuth grant)"),
    ("user_id" = Option<i64>, Query, description = "Only one person (needs scope=all)"),
    ("username" = Option<String>, Query, description = "Only one person, by username (needs scope=all)"),
    ("days" = Option<i64>, Query, description = "How many days back (default 30; at most the days the hourly counts are kept, 400 by default)"),
), responses(
    (status = 200, description = "{days, hours: [{hour, calls, errors}] (UTC hours that had calls, oldest first), totals {calls, errors}, routes: [{method, route, calls, errors, avg_ms, max_ms}] (busiest first), limits {rows_per_credential, rows_total, detail_days, hourly_days} (the site settings in force), detail: {rows, oldest_at, full} | null, site: {rows, full} | null (admins)}", body = Object),
    (status = 400, body = super::schemas::ErrorBody),
    (status = 403, description = "admin_only (scope=all without being an admin)", body = super::schemas::ErrorBody),
))]
async fn call_stats(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Query(q): Query<StatsQuery>) -> ApiResult<Json<Value>> {
    use db::api_calls::{Cred, StatsFilter};
    let caps = db::settings::get_solo(&state.db).await?.api_call_caps();
    let (_, user_id, also_token_ids) = call_scope(&state, &me, &d, q.scope.as_deref(), q.user_id, q.username.as_deref()).await?;
    let days = q.days.unwrap_or(STATS_DEFAULT_DAYS).clamp(1, caps.hourly_days);
    let cred = q.token_id.map(Cred::Token).or(q.grant_id.map(Cred::Grant));
    let since = db_time(chrono::Utc::now().minus(crate::util::span::days(days)));
    let filter = StatsFilter { user_id, also_token_ids, cred, since_hour: db::api_calls::hour_of(&since).to_string() };
    let hours = db::api_calls::hourly(&state.db, &filter).await?;
    let routes = db::api_calls::top_routes(&state.db, &filter, STATS_TOP_ROUTES).await?;
    // 明細留到哪裡：只在看得到這個憑證的呼叫時才回（彙總裡有它的列 = 在範圍內）。
    // How far the detail goes back: only when this credential's calls are in scope (the roll-up returned rows for it).
    let detail = match cred {
        Some(c) if !hours.is_empty() => {
            let (rows, oldest) = db::api_calls::detail_span(&state.db, c).await?;
            // `full` = 已經到上限：更舊的成功讀取正在被清掉。/ `full` = at its cap: older successful reads are being dropped.
            json!({ "rows": rows, "oldest_at": opt_db_to_iso_utc_z(&oldest), "full": rows >= caps.per_credential })
        }
        _ => Value::Null,
    };
    let (calls, errors) = hours.iter().fold((0i64, 0i64), |a, h| (a.0.saturating_add(h.1), a.1.saturating_add(h.2)));
    Ok(Json(json!({
        "days": days,
        "hours": hours.iter().map(|(hour, calls, errors)| json!({ "hour": format!("{}:00:00Z", hour.replacen(' ', "T", 1)), "calls": calls, "errors": errors })).collect::<Vec<_>>(),
        "totals": { "calls": calls, "errors": errors },
        "routes": routes.iter().map(|r| json!({ "method": r.method, "route": r.route, "calls": r.calls, "errors": r.errors, "avg_ms": r.duration_ms.checked_div(r.calls).unwrap_or(0), "max_ms": r.max_ms })).collect::<Vec<_>>(),
        "limits": { "rows_per_credential": caps.per_credential, "rows_total": caps.total, "detail_days": crate::db::retention::IP_RETENTION_DAYS, "hourly_days": caps.hourly_days },
        "detail": detail,
        // 全站明細到上限了嗎（管理員才看得到）：到了的話最舊的明細不分是誰的都在被清，每個憑證自己的上限就不保證了。
        // Whether the site-wide cap is reached (admins only): once it is, the oldest rows go whoever they belong to, and the per-credential caps no longer hold.
        "site": if me.is_superuser { let rows = db::api_calls::total_rows(&state.db).await?; json!({ "rows": rows, "full": rows >= caps.total }) } else { Value::Null },
    })))
}

#[utoipa::path(get, path = "/api/auth/tokens/calls", tag = "API Tokens", security(("bearer" = [])), params(
    ("scope" = Option<String>, Query, description = "`mine` (default): your own calls; `all`: everyone's (admins only, else 403 admin_only)"),
    ("token_id" = Option<i64>, Query, description = "Only the calls of one API token: a personal one, or (from a web sign-in) a tunnel token on a tunnel you manage"),
    ("grant_id" = Option<i64>, Query, description = "Only the calls of one connected app (OAuth grant)"),
    ("user_id" = Option<i64>, Query, description = "Only one person's calls (needs scope=all)"),
    ("username" = Option<String>, Query, description = "Only one person's calls, by username (needs scope=all; 400 when there is no such user)"),
    ("status" = Option<String>, Query, description = "ok (< 400), 4xx, 5xx or error (≥ 400)"),
    ("method" = Option<String>, Query, description = "GET, POST, PUT, PATCH, DELETE, or MCP (tool calls)"),
    ("limit" = Option<i64>, Query, description = "Rows, newest first (default 300, max 1000)"),
    ("before" = Option<i64>, Query, description = "Only rows with an id below this (page back)"),
), responses(
    (status = 200, description = "Calls made with personal API tokens and connected apps' tokens (REST requests, reads included, and MCP tool calls of personal tokens), newest first; from a web sign-in also the calls of tunnel tokens on tunnels you own or administer (`token.machine`). Route templates, never query strings", body = super::schemas::ApiCallPage),
    (status = 400, body = super::schemas::ErrorBody),
    (status = 403, description = "admin_only (scope=all without being an admin)", body = super::schemas::ErrorBody),
))]
async fn calls(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Query(q): Query<CallsQuery>) -> ApiResult<Json<Value>> {
    let (scope, user_id, also_token_ids) = call_scope(&state, &me, &d, q.scope.as_deref(), q.user_id, q.username.as_deref()).await?;
    let status = match q.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(raw) => Some(db::api_calls::StatusFilter::parse(raw).ok_or_else(|| ApiError::bad_request("status must be ok, 4xx, 5xx or error"))?),
    };
    let filter = db::api_calls::Filter {
        user_id,
        token_id: q.token_id,
        also_token_ids,
        grant_id: q.grant_id,
        status,
        method: q.method.filter(|m| !m.trim().is_empty()),
        before: q.before,
        limit: q.limit.unwrap_or(CALLS_DEFAULT_LIMIT).clamp(1, CALLS_MAX_LIMIT),
    };
    let rows = db::api_calls::list(&state.db, &filter).await?;
    let visible: Option<std::collections::HashSet<i64>> = match scope {
        super::ViewScope::All => None,
        super::ViewScope::Mine => {
            // 限定隧道的 token：只給它那幾條的名稱。/ A tunnel-limited token only gets the names of its own tunnels.
            let limit = d.0.as_ref().and_then(|p| p.tunnel_ids.clone());
            Some(db::tunnels::visible_to(&state.db, me.id).await?.iter().map(|t| t.id).filter(|id| limit.as_ref().is_none_or(|l| l.contains(id))).collect())
        }
    };
    let has_more = rows.len() as i64 == filter.limit;
    Ok(Json(json!({
        "calls": rows.iter().map(|c| call_json(c, visible.as_ref())).collect::<Vec<_>>(),
        "limit": filter.limit,
        "has_more": has_more,
        // 寫入佇列滿了而丟掉的筆數（啟動以來，全站）：管理員才看得到。/ Calls dropped because the queue was full (admins).
        "dropped": if me.is_superuser { json!(state.api_calls.dropped()) } else { Value::Null },
    })))
}

// ---------------------------------------------------------------- reachable endpoints

/// OpenAPI 的每個操作：(方法, 路徑樣板, tag, 摘要)。從 `app::openapi()` 算一次。
/// Every OpenAPI operation as (method, path template, tag, summary), computed once from `app::openapi()`.
fn openapi_ops() -> &'static [(String, String, String, String)] {
    static OPS: std::sync::OnceLock<Vec<(String, String, String, String)>> = std::sync::OnceLock::new();
    OPS.get_or_init(|| {
        let doc = crate::app::openapi();
        let mut out = Vec::new();
        for (path, item) in &doc.paths.paths {
            let ops = [("GET", &item.get), ("POST", &item.post), ("PUT", &item.put), ("PATCH", &item.patch), ("DELETE", &item.delete)];
            for (m, op) in ops {
                let Some(op) = op else { continue };
                let tag = op.tags.as_ref().and_then(|t| t.first().cloned()).unwrap_or_default();
                let first_ok = op.responses.responses.iter().find(|(code, _)| code.starts_with('2')).and_then(|(_, r)| match r {
                    utoipa::openapi::RefOr::T(r) => Some(r.description.clone()),
                    _ => None,
                });
                // 回應說明是英文且具體；doc comment 是中英混寫，只取英文那半。/ Response descriptions are English and
                // specific; doc comments mix Chinese and English, so only their English half is used.
                let summary = [first_ok, op.summary.as_deref().and_then(english_part), op.description.as_deref().and_then(english_part)]
                    .into_iter()
                    .flatten()
                    .find(|s| !s.trim().is_empty())
                    .unwrap_or_default();
                out.push((m.to_string(), path.clone(), tag, summary));
            }
        }
        out
    })
}

/// 中英混寫的說明 → 英文的那一段（`中文。/ English.` 取斜線後；全是中文 = None）。
/// A bilingual doc line → its English part (after the slash in `中文。/ English.`; all-Chinese = None).
pub fn english_part(text: &str) -> Option<String> {
    let cjk = |s: &str| s.chars().any(|c| ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c));
    let line = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    if !cjk(&line) {
        return (!line.is_empty()).then_some(line);
    }
    let tail = line.rsplit_once(" / ").or_else(|| line.rsplit_once("/ ")).map(|(_, t)| t.trim().to_string())?;
    (!tail.is_empty() && !cjk(&tail)).then_some(tail)
}

/// (方法, 路徑樣板)：白名單漂移測試用。/ (method, path template) pairs, for the allow-list drift test.
pub fn operations() -> Vec<(String, String)> {
    openapi_ops().iter().map(|(m, p, _, _)| (m.clone(), p.clone())).collect()
}

/// 一個操作在目錄裡的樣子（純函式：白名單 + 功能表）。/ One operation as the catalogue shows it (pure).
pub fn catalogue_entry(method: &str, path: &str, tag: &str, summary: &str) -> Value {
    let sample = api_tokens::sample_path(path);
    let route = api_tokens::matching_rule(method, &sample).map(|(r, _)| r);
    // 只給 `telepy login` 的（管理員的帳號路由）：API token 打不到，另外標出來。/ `telepy login` only: no API token, marked.
    let cli = api_tokens::cli_only(method, &sample);
    json!({
        "method": method,
        "path": path,
        "tag": tag,
        "summary": summary,
        "token": route.is_some() && !cli,
        "cli": cli,
        "scope": route.and_then(|r| r.scope),
        "tunnel": route.map(|r| r.tunnel.as_str()),
        "feature": crate::features::for_route(method, &sample).map(|f| f.id()),
    })
}

#[utoipa::path(get, path = "/api/auth/tokens/routes", tag = "API Tokens", security(("bearer" = [])), responses(
    (status = 200, description = "Every documented endpoint with whether an API token may call it, the scope it needs, where its tunnel restriction is checked (path / handler / unrestricted / none) and its feature gate — built from the same allow-list the server enforces", body = super::schemas::ApiRouteCatalogue),
))]
async fn catalogue(State(state): State<AppState>, headers: HeaderMap, AuthUser(_me): AuthUser, d: Delegated) -> ApiResult<Json<Value>> {
    web_only(&d)?;
    let routes: Vec<Value> = openapi_ops().iter().map(|(m, p, t, s)| catalogue_entry(m, p, t, s)).collect();
    let site = db::settings::get_solo(&state.db).await?;
    Ok(Json(json!({
        "base_url": crate::oauth::issuer(state.config.public_base().as_deref(), &headers),
        "scopes": api_tokens::all_scopes(),
        // 建立對話框用：站台的最長效期（0 = 不限，可以不到期）、太久沒用的天數、每人上限。
        // For the create dialog: the site's longest lifetime (0 = no limit, "never" allowed), the unused threshold, the cap.
        "limits": { "max_days": site.api_token_max_days, "allow_never": site.api_token_allow_never && site.api_token_max_days == 0, "unused_days": api_tokens::UNUSED_DAYS, "max_tokens": MAX_PER_USER },
        "routes": routes,
    })))
}

fn admin_only(me: &User) -> ApiResult<()> {
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can manage other people's API tokens."));
    }
    Ok(())
}

#[utoipa::path(get, path = "/api/user/users/{id}/tokens", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path)), responses((status = 200, description = "That user's API tokens (admins only)", body = Vec<super::schemas::ApiToken>), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn list_for_user(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    web_only(&d)?;
    admin_only(&me)?;
    db::users::person_by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    Ok(Json(list_json(&state, id).await?))
}

#[utoipa::path(delete, path = "/api/user/users/{id}/tokens/{tid}", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path), ("tid" = i64, Path, description = "Token id")), responses((status = 204, description = "Revoked"), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn revoke_for_user(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Path((id, tid)): Path<(i64, i64)>) -> ApiResult<StatusCode> {
    web_only(&d)?;
    admin_only(&me)?;
    // 只有人的：通道 token 的機器身分不是誰的帳號，那種在它的通道上撤銷。/ A person's only: a tunnel token's machine identity is nobody's account, and such a token is revoked on its tunnel.
    let owner = db::users::person_by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    let t = db::api_tokens::by_id(&state.db, tid).await?.filter(|t| t.user_id == owner.id).ok_or_else(ApiError::drf_not_found)?;
    revoke(&state, &t, &owner, &me).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_is_required_and_bounded() {
        let now = chrono::Utc::now();
        let at = |d: chrono::Duration| json!((now + d).to_rfc3339());
        // 沒設上限：日期多遠都行，但「不會到期」一定要明說。/ No limit: any future date, and "never" only when said.
        assert!(check_expiry(&Value::Null, now, 0, true).is_err(), "leaving it out is not \"never\"");
        assert!(check_expiry(&json!(""), now, 0, true).is_err());
        assert!(check_expiry(&at(-chrono::Duration::minutes(1)), now, 0, true).is_err());
        assert_eq!(check_expiry(&json!("never"), now, 0, true), Ok(None));
        assert_eq!(check_expiry(&json!(" Never "), now, 0, true), Ok(None));
        assert!(check_expiry(&at(chrono::Duration::days(30)), now, 0, true).unwrap().is_some());
        assert!(check_expiry(&at(chrono::Duration::days(3000)), now, 0, true).unwrap().is_some(), "years away is fine without a limit");
        assert!(check_expiry(&json!("someday"), now, 0, true).is_err());
        // 站台設了上限：不能不到期，也不能超過。/ With a site limit: no "never", nothing beyond it.
        assert!(check_expiry(&json!("never"), now, 90, true).unwrap_err().contains("90 days"));
        assert!(check_expiry(&Value::Null, now, 90, true).unwrap_err().contains("90 days"));
        assert!(check_expiry(&at(chrono::Duration::days(90)), now, 90, true).is_ok());
        assert!(check_expiry(&at(chrono::Duration::days(91) + chrono::Duration::hours(1)), now, 90, true).is_err());
        // 站台關掉「可以不到期」：只有 never 被擋，日期照舊。/ The site turned "never" off: only "never" is refused.
        assert_eq!(check_expiry(&json!("never"), now, 0, false).unwrap_err(), NEVER_OFF);
        assert!(check_expiry(&Value::Null, now, 0, false).is_err());
        assert!(check_expiry(&at(chrono::Duration::days(3000)), now, 0, false).unwrap().is_some());
    }

    #[test]
    fn summaries_keep_the_english_half() {
        assert_eq!(english_part("List the tunnels").as_deref(), Some("List the tunnels"));
        assert_eq!(english_part("列出隧道。/ List the tunnels.").as_deref(), Some("List the tunnels."));
        assert_eq!(english_part("UserProfileView：基本資料 + 個人設定。"), None);
        assert_eq!(english_part(""), None);
    }

    #[test]
    fn the_catalogue_follows_the_allow_list_and_features() {
        let e = catalogue_entry("GET", "/api/reverse/server/{id}/lan/hosts", "LAN", "x");
        assert_eq!((e["token"].as_bool(), e["scope"].as_str(), e["tunnel"].as_str(), e["feature"].as_str()), (Some(true), Some("tunnels:read"), Some("path"), Some("network")));
        let e = catalogue_entry("POST", "/api/browser/sessions/{id}/click", "", "");
        assert_eq!((e["scope"].as_str(), e["tunnel"].as_str(), e["feature"].as_str()), (Some("browser:use"), Some("handler"), Some("remote_browser")));
        let e = catalogue_entry("POST", "/api/auth/tokens", "", "");
        assert_eq!((e["token"].as_bool(), e["scope"].is_null(), e["feature"].as_str()), (Some(false), true, Some("api.tokens")));
        let e = catalogue_entry("GET", "/api/auth/user/profile", "", "");
        assert_eq!((e["token"].as_bool(), e["scope"].is_null(), e["tunnel"].as_str()), (Some(true), true, Some("none")));
        // 管理員的帳號路由：API token 不行、`telepy login` 可以。/ An administrator's account routes: not tokens, `telepy login` yes.
        let e = catalogue_entry("POST", "/api/user/users/{id}/password-link", "", "");
        assert_eq!((e["token"].as_bool(), e["cli"].as_bool()), (Some(false), Some(true)));
        assert_eq!(catalogue_entry("GET", "/api/auth/user/profile", "", "")["cli"], false);
        // 目錄涵蓋每一個 OpenAPI 操作，而且至少一些是 token 能打的。/ It covers every operation, some reachable.
        let ops = openapi_ops();
        assert!(ops.len() > 100);
        assert!(ops.iter().filter(|(m, p, t, s)| catalogue_entry(m, p, t, s)["token"] == true).count() > 40);
    }
}
