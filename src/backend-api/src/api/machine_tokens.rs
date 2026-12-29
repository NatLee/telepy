//! 通道 token：屬於一條隧道、不屬於任何人的 API token，給無人值守的外部系統（CI、排程、agent）用 `telepy` 或 REST / MCP
//! 操作那一條隧道。只有那條隧道的 owner / ADMIN 能建立與撤銷（網頁登入；token 自己不能建 token）：
//! - `GET /api/reverse/server/{id}/machine-tokens`：清單 + 建立對話框要的規則（可選的帳號、scope、到期規則）
//! - `POST …/machine-tokens`：建立（帳號有第二因素時要 `reauth`）→ 祕密只回這一次
//! - `DELETE …/machine-tokens/{tid}`：撤銷，立即生效，它開的 session 一起關
//!
//! 一把通道 token = 一個機器身分（`db::machines`：不能登入的帳號）+ 一條隧道 + 一個釘死的 OS 帳號 + scope
//! （沒有 `tunnels:manage`）。權限由 `permissions::effective_for` 對機器身分的分支決定（自己那條隧道 VIEW），
//! 所以擁有者建的跟人脫鉤；ADMIN 分享對象建的在他失去 ADMIN 或被停用時撤銷（`sweep`，管理者可以留下＝交給擁有者）；
//! 隧道刪除時全部撤銷。要求確認身分（step-up）的隧道不能發。
//! Tunnel tokens: API tokens that belong to one tunnel instead of a person, for unattended systems. Only the tunnel's
//! owner / ADMIN may create and revoke them, from a web sign-in. One token = one machine identity (`db::machines`, an
//! account nobody can sign in to) + one tunnel + one pinned OS account + scopes (never `tunnels:manage`). Its access is
//! the machine branch of `permissions::effective_for` (VIEW on its own tunnel). The owner's are decoupled from a
//! person; an ADMIN sharee's end when they lose ADMIN or are disabled (`sweep`; a manager may keep them, handing them to
//! the owner); deleting the tunnel revokes them all. Step-up tunnels take none.

use crate::util::JsonAt;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::api_tokens::{call_json, check_expiry, token_json, web_only, CALLS_DEFAULT_LIMIT, CALLS_MAX_LIMIT};
use super::Body;
use crate::access_change::{Actor, Doer};
use crate::auth::api_tokens::{self, MAX_PER_TUNNEL, NEVER};
use crate::auth::extractor::Delegated;
use crate::auth::mcp::Credential;
use crate::auth::AuthUser;
use crate::db::{self, api_tokens::ApiToken, tunnels::Tunnel, users::User};
use crate::error::{ApiError, ApiResult};
use crate::gateway::event_log::Lines;
use crate::permissions;
use crate::state::AppState;
use crate::util::{bare_or_quoted, db_time, quoted};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list, create)).routes(routes!(revoke)).routes(routes!(calls)).routes(routes!(mine))
}

/// 這條隧道、而且這個人管得了它（owner / ADMIN）；看不到 = 404，看得到但管不了 = 403。
/// The tunnel, when this person manages it (owner / ADMIN); invisible = 404, visible but not theirs to manage = 403.
async fn managed_tunnel(state: &AppState, me: &User, id: i64) -> ApiResult<Tunnel> {
    let not_found = || ApiError::not_found("Reverse server keys not found");
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(not_found)?;
    match permissions::effective_for(&state.db, me.id, &t).await? {
        Some(e) if e.satisfies(permissions::Permission::Admin) => Ok(t),
        Some(_) => Err(ApiError::forbidden("Only the tunnel's owner or an admin of it can manage its tunnel tokens.")),
        None => Err(not_found()),
    }
}

/// 這個人管得了（owner / ADMIN）的隧道上的通道 token，依隧道分組（有效的 + 最近 30 天內撤銷 / 到期的）。API 頁的
/// 「通道 token」分頁與「活動」用它：通道 token 不屬於任何人，所以「我的」= 我管理的隧道上的。
/// The tunnel tokens on tunnels this person manages (owner / ADMIN), by tunnel (live plus revoked / expired in the
/// last 30 days). The API page's Tunnel tokens tab and its Activity use it: a tunnel token is nobody's, so "mine"
/// means "on the tunnels I manage".
pub async fn managed(state: &AppState, me: &User) -> ApiResult<Vec<(Tunnel, Vec<ApiToken>)>> {
    let mut out: Vec<(Tunnel, Vec<ApiToken>)> = Vec::new();
    let mut refused: Vec<i64> = Vec::new();
    for k in db::api_tokens::all_machine(&state.db).await? {
        let Some(tid) = k.machine_tunnel_id else { continue };
        if refused.contains(&tid) {
            continue;
        }
        if let Some(group) = out.iter_mut().find(|(t, _)| t.id == tid) {
            group.1.push(k);
            continue;
        }
        let tunnel = db::tunnels::by_id(&state.db, tid).await?;
        let manages = match &tunnel {
            Some(t) => permissions::effective_for(&state.db, me.id, t).await?.is_some_and(|e| e.satisfies(permissions::Permission::Admin)),
            None => false,
        };
        match tunnel {
            Some(t) if manages => out.push((t, vec![k])),
            _ => refused.push(tid),
        }
    }
    Ok(out)
}

/// 一把通道 token 的 JSON：個人 token 的欄位 + 釘住的帳號、建立者、帳號還在不在、通道現在收不收 token
/// （`step_up`：建好之後通道才開「先確認身分」，token 還在但每次使用都被拒絕，清單要說得出來）。
/// A tunnel token's JSON: the personal token's fields plus its pinned account, its creator, whether the account still
/// exists, and whether the tunnel takes tokens now (`step_up`: the tunnel turned "confirm first" on after the token was
/// made — the token is still there and refused at every use, and a list has to be able to say so).
async fn machine_json(state: &AppState, t: &ApiToken, tunnel: &Tunnel, accounts: &[String]) -> ApiResult<Value> {
    let mut v = token_json(state, t).await;
    let m = db::machines::by_user(&state.db, t.user_id).await?;
    let account = m.as_ref().map(|m| m.account.clone());
    let by = match t.created_by {
        Some(id) => db::users::by_id(&state.db, id).await?.map(|u| json!({ "id": u.id, "username": u.username })),
        None => None,
    };
    v.put("machine", json!(true));
    v.put("account_missing", json!(account.as_ref().is_some_and(|a| !accounts.contains(a))));
    v.put("step_up", json!(tunnel.require_step_up));
    v.put("account", json!(account));
    v.put("created_by", json!(by));
    Ok(v)
}

/// 撤銷一把、停用它的身分，連同它那條通道日誌裡的那一行，都在呼叫的人的交易裡；提交之後還有 [`after_revoking`]。`made_by` 同
/// [`db::api_tokens::revoke`]。沒有撤銷到 = false。
/// Revokes one and retires its identity, with the line on its tunnel's log, all in the caller's transaction; [`after_revoking`] follows its commit.
/// `made_by` as in [`db::api_tokens::revoke`]. False when it revoked nothing.
async fn revoke_on(state: &AppState, conn: &mut SqliteConnection, lines: &mut Lines, t: &ApiToken, made_by: Option<i64>, by: &Actor, why: &str) -> sqlx::Result<bool> {
    if !db::api_tokens::revoke(&mut *conn, t.id, made_by).await? {
        return Ok(false);
    }
    db::machines::retire(&mut *conn, t.user_id).await?;
    if let Some(which) = super::api_tokens::ended(t, crate::ai::held_by(state, Credential::Token(t.id))) {
        lines.tell(conn, "machine_token", t.machine_tunnel_id, &format!("{by} revoked the tunnel token {} ({which}){why}", quoted(&t.name))).await?;
    }
    Ok(true)
}

/// 撤銷成立了：清快取，關掉它們開的 session。/ The revocation stands: the cache is cleared and the sessions they opened are closed.
pub async fn after_revoking(state: &AppState, revoked: &[i64]) {
    state.api_tokens.invalidate();
    for id in revoked {
        crate::ai::close_for(state, Credential::Token(*id), crate::ai::CloseReason::Revoked).await;
    }
}

/// 一個人在這條隧道建的、還有效的通道 token（擁有者自己建的不算：那些本來就跟人脫鉤）。
/// The live tunnel tokens this person made on the tunnel (the owner's own never count: those are decoupled already).
pub async fn made_by(state: &AppState, t: &Tunnel, creator: i64) -> ApiResult<Vec<ApiToken>> {
    if creator == t.user_id {
        return Ok(vec![]);
    }
    Ok(db::api_tokens::live_machine_with_creator(&state.db, Some(t.id)).await?.into_iter().filter(|k| k.created_by == Some(creator)).collect())
}

/// 留下一把通道 token：**留下的人**（`keeper`）成為建立者、從此由他負責——擁有者留下的就跟人脫鉤；ADMIN 分享對象留下的跟著
/// 那位 ADMIN（他不再管這條隧道時一樣結束）。同時已經被撤銷的留不住，也就沒有那一行。留不留得住看 `access_change::ending`：接手的人之後得還管得了這條通道，
/// 所以沒有人能在自己被降級 / 取消分享時把 token 掛到擁有者名下。
/// Keep one tunnel token: **whoever keeps it** (`keeper`) becomes its creator and answers for it from then on. Kept by the
/// owner it is decoupled from people; kept by an ADMIN sharee it follows that ADMIN. One that was revoked in the same
/// moment can't be kept, and then there is no line. Whether it can be kept
/// is for `access_change::ending`: whoever takes it over has to manage the tunnel afterwards, so nobody can park a token
/// under the owner's name on their own way out.
pub async fn adopt(state: &AppState, t: &Tunnel, k: &ApiToken, made_by: &str, Doer(keeper, by): &Doer) -> ApiResult<()> {
    let mut change = state.gateway.event_log().change().await?;
    if db::api_tokens::set_created_by(change.conn(), k.id, keeper.id).await? {
        let name = &keeper.username;
        let now = if keeper.id == t.user_id { "the tunnel's owner looks after it now".to_string() } else { format!("{name} looks after it now, and it ends when {name} no longer manages the tunnel") };
        change.tell("machine_token", Some(t.id), &format!("{by} kept the tunnel token {} ({}…) made by {made_by}; {now}", quoted(&k.name), k.prefix)).await?;
        change.commit().await?;
    }
    Ok(())
}

/// 通道 token 只在建立者還管得了這條隧道時有效：建立者不是擁有者、而且（帳號停用，或不再是 ADMIN——取消分享、
/// 降級、分享到期、暫時提升結束、群組拿掉）就撤銷。自己的分享結束、群組還給「管理」的人那一列是原地換過去的，所以看
/// 他現在實際拿到的等級就好。`tunnel` = 只看那一條。回撤銷了幾把。
/// A tunnel token lives only while its creator may still manage the tunnel: revoked once the creator, not the owner,
/// is disabled or no longer ADMIN (unshared, downgraded, share expired, a raise ended, a group removed). When their own
/// share ends and a group still gives ADMIN, the row turns into the group's in place, so the level they hold now decides.
/// `tunnel` = that one only. Returns the count.
pub async fn sweep(state: &AppState, tunnel: Option<i64>) -> ApiResult<usize> {
    end_those_over(state, db::api_tokens::live_machine_with_creator(&state.db, tunnel).await?).await
}

/// 同上，看的是已經讀到的這幾把。讀到之後才有人接過去的不動：那把已經算接手的人的了。
/// The same for these, which have been read already. One that somebody took over since stays: it is theirs by now.
pub async fn end_those_over(state: &AppState, read: Vec<ApiToken>) -> ApiResult<usize> {
    let mut n: usize = 0;
    for k in read {
        let (Some(tid), Some(creator)) = (k.machine_tunnel_id, k.created_by) else { continue };
        let Some(t) = db::tunnels::by_id(&state.db, tid).await? else { continue };
        if creator == t.user_id {
            continue;
        }
        let user = db::users::by_id(&state.db, creator).await?;
        let why = match &user {
            None => " because the person who made it is gone",
            Some(u) if !u.is_active => " because the account that made it was disabled",
            Some(_) if permissions::effective_for(&state.db, creator, &t).await?.is_some_and(|e| e.satisfies(permissions::Permission::Admin)) => continue,
            Some(_) => " because the person who made it no longer manages the tunnel",
        };
        let ended = state.gateway.event_log().take_back(async |change| {
            let (conn, lines) = change.parts();
            revoke_on(state, conn, lines, &k, Some(creator), &Actor::time(), why).await
        });
        if ended.await? {
            after_revoking(state, &[k.id]).await;
            n = n.saturating_add(1);
        }
    }
    Ok(n)
}

/// 隧道刪除：它的通道 token 全部撤銷，在刪它的那個交易裡（它們只為這條隧道存在）。回撤銷了哪幾把，提交之後交給 [`after_revoking`]。
/// The tunnel is being deleted: every tunnel token of it is revoked, in the transaction that deletes it (they exist for this tunnel only). Returns which
/// ones, for [`after_revoking`] once it is committed.
pub async fn revoke_for_tunnel(state: &AppState, conn: &mut SqliteConnection, lines: &mut Lines, tunnel_id: i64, by: &Actor) -> sqlx::Result<Vec<i64>> {
    let mut revoked = Vec::new();
    for t in db::api_tokens::live_for_machine_tunnel(&state.db, tunnel_id).await? {
        if revoke_on(state, &mut *conn, &mut *lines, &t, None, by, " because the tunnel was deleted").await? {
            revoked.push(t.id);
        }
    }
    Ok(revoked)
}

#[utoipa::path(get, path = "/api/reverse/server/{id}/machine-tokens", tag = "Tunnel Tokens", security(("bearer" = [])), params(("id" = i64, Path)), responses(
    (status = 200, description = "This tunnel's tokens (live ones plus those revoked or expired in the last 30 days) and the rules for creating one", body = super::schemas::MachineTokenList),
    (status = 403, description = "Not the tunnel's owner / ADMIN, or called with a token", body = super::schemas::ErrorBody),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn list(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    web_only(&d)?;
    let t = managed_tunnel(&state, &me, id).await?;
    let accounts: Vec<String> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.username).collect();
    let default_account = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().find(|u| Some(u.id) == t.default_username_id).map(|u| u.username);
    let mut tokens = Vec::new();
    for tok in db::api_tokens::for_machine_tunnel(&state.db, t.id).await? {
        tokens.push(machine_json(&state, &tok, &t, &accounts).await?);
    }
    let site = db::settings::get_solo(&state.db).await?;
    let on = state.features.policy().await?.allowed(&me, crate::features::Feature::MachineTokens);
    Ok(Json(json!({
        "tokens": tokens,
        "accounts": accounts,
        "default_account": default_account,
        "scopes": api_tokens::machine_scopes(),
        "required_scopes": [api_tokens::READ],
        // 要求確認身分的隧道不發通道 token（機器沒有第二因素）。/ A step-up tunnel takes no tunnel tokens.
        "step_up": t.require_step_up,
        "can_create": on && !t.require_step_up,
        "limits": {
            "max_days": site.api_token_max_days,
            "allow_never": site.machine_token_allow_never && site.api_token_max_days == 0,
            "unused_days": api_tokens::UNUSED_DAYS,
            "max_tokens": MAX_PER_TUNNEL,
        },
    })))
}

#[utoipa::path(get, path = "/api/reverse/machine-tokens", tag = "Tunnel Tokens", security(("bearer" = [])), responses(
    (status = 200, description = "{tokens, scopes}: the tunnel tokens on every tunnel you own or administer (live ones plus those revoked or expired in the last 30 days), each with its `tunnel` {id, name}", body = Object),
    (status = 403, description = "Called with a token", body = super::schemas::ErrorBody),
))]
async fn mine(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated) -> ApiResult<Json<Value>> {
    web_only(&d)?;
    let mut tokens = Vec::new();
    for (t, toks) in managed(&state, &me).await? {
        let accounts: Vec<String> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.username).collect();
        for tok in &toks {
            let mut v = machine_json(&state, tok, &t, &accounts).await?;
            v.put("tunnel", json!({ "id": t.id, "name": t.host_friendly_name }));
            tokens.push(v);
        }
    }
    Ok(Json(json!({ "tokens": tokens, "scopes": api_tokens::machine_scopes(), "unused_days": api_tokens::UNUSED_DAYS })))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/machine-tokens", tag = "Tunnel Tokens", security(("bearer" = [])), params(("id" = i64, Path)), request_body = super::schemas::MachineTokenCreate, responses(
    (status = 201, description = "Created; `secret` is shown only now", body = super::schemas::MachineTokenCreated),
    (status = 400, description = "Field errors ({field: [msg]}), or the tunnel asks for step-up", body = super::schemas::ErrorBody),
    (status = 403, description = "reauth_required, not the owner / ADMIN, or the Tunnel tokens feature is off", body = super::schemas::ErrorBody),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn create(State(state): State<AppState>, headers: HeaderMap, Doer(me, by): Doer, d: Delegated, Path(id): Path<i64>, body: Body) -> ApiResult<(StatusCode, Json<Value>)> {
    web_only(&d)?;
    let t = managed_tunnel(&state, &me, id).await?;
    let body = body.0;
    if t.require_step_up {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": "This tunnel asks people to confirm it's them first, and a system nobody sits at has no second factor: it takes no tunnel tokens.", "code": "step_up_refused" })));
    }
    let name = api_tokens::validate_name(body.get("name").and_then(Value::as_str).unwrap_or_default()).map_err(|e| ApiError::field("name", e))?;
    let requested: Vec<String> = body.get("scopes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    // 「查看通道」一定有：看不到自己的通道，其他 scope 都用不了（不是錯誤，直接補上）。
    // "See the tunnel" is always granted: without its own tunnel in sight no other scope works (added, not an error).
    let requested: Vec<String> = requested.into_iter().chain(std::iter::once(api_tokens::READ.to_string())).collect();
    // 照要求的說為什麼不行（`parse_scopes` 會替 manage 補上 join，拒絕要講的是 manage）。/ Refuse by what was asked
    // (`parse_scopes` adds join to manage; the refusal is about manage).
    if let Some(msg) = requested.iter().find_map(|s| api_tokens::machine_scope_refusal(s)) {
        return Err(ApiError::field("scopes", msg));
    }
    let scopes = api_tokens::parse_scopes(&requested).map_err(|e| ApiError::field("scopes", e))?;
    if let Some(msg) = scopes.iter().find_map(|s| api_tokens::machine_scope_refusal(s)) {
        return Err(ApiError::field("scopes", msg));
    }
    let destinations = super::api_tokens::destinations_field(&body, &scopes)?;
    let accounts: Vec<String> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.username).collect();
    let account = body.get("account").and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();
    if account.is_empty() {
        return Err(ApiError::field("account", "Pick the account on the device this token logs in as."));
    }
    if !accounts.contains(&account) {
        return Err(ApiError::field("account", format!("'{account}' is not an account of this tunnel. Accounts: {}", accounts.join(", "))));
    }
    let site = db::settings::get_solo(&state.db).await?;
    let expires = check_expiry(body.get("expires_at").unwrap_or(&Value::Null), chrono::Utc::now(), site.api_token_max_days, site.machine_token_allow_never).map_err(|e| ApiError::field("expires_at", e))?;
    let expires_db = expires.map(db_time).unwrap_or_else(|| NEVER.to_string());
    if db::api_tokens::live_for_machine_tunnel(&state.db, t.id).await?.len() as i64 >= MAX_PER_TUNNEL {
        return Err(ApiError::field("name", format!("This tunnel already has {MAX_PER_TUNNEL} tunnel tokens. Revoke one first.")));
    }
    crate::api::mfa::require_reauth(&state, &headers, &me, body.get("reauth")).await?;
    let secret = api_tokens::new_secret();
    let hash = crate::oauth::hash_token(&secret);
    let prefix = api_tokens::shown_prefix(&secret);
    let scope = scopes.join(" ");
    let mut change = state.gateway.event_log().change().await?;
    // 檢查的時候通道還在，現在呢。/ The tunnel was there when it was checked; is it still?
    let t = db::tunnels::by_id(&state.db, t.id).await?.ok_or_else(|| ApiError::not_found("Reverse server keys not found"))?;
    let machine = db::machines::create(change.conn(), t.id, &account, me.id, &db::machines::base_name(&t.host_friendly_name, &name)).await?;
    let row = db::api_tokens::create(
        change.conn(),
        db::api_tokens::NewToken { user_id: machine.user_id, name: &name, prefix: &prefix, token_hash: &hash, scope: &scope, tunnel_ids: Some(&[t.id]), expires_at: &expires_db, machine: Some((t.id, me.id)), proxy_destinations: destinations.as_deref() },
    )
    .await?;
    let life = row.expires_iso().map(|at| format!("expires {at}")).unwrap_or_else(|| "never expires".into());
    let line = format!("{by} created the tunnel token {} ({prefix}…; {scope}{}; account {}; {life})", quoted(&name), super::api_tokens::destinations_note(destinations.as_deref()), bare_or_quoted(&account));
    change.tell("machine_token", Some(t.id), &line).await?;
    change.commit().await?;
    state.api_tokens.invalidate();
    Ok((StatusCode::CREATED, Json(json!({ "token": machine_json(&state, &row, &t, &accounts).await?, "secret": secret }))))
}

#[utoipa::path(delete, path = "/api/reverse/server/{id}/machine-tokens/{tid}", tag = "Tunnel Tokens", security(("bearer" = [])), params(("id" = i64, Path), ("tid" = i64, Path)), responses(
    (status = 204, description = "Revoked; requests with it fail at once and its sessions are closed"),
    (status = 403, body = super::schemas::ErrorBody),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn revoke(State(state): State<AppState>, Doer(me, by): Doer, d: Delegated, Path((id, tid)): Path<(i64, i64)>) -> ApiResult<StatusCode> {
    web_only(&d)?;
    let t = managed_tunnel(&state, &me, id).await?;
    let tok = db::api_tokens::by_id(&state.db, tid).await?.filter(|k| k.machine_tunnel_id == Some(t.id)).ok_or_else(ApiError::drf_not_found)?;
    let mut change = state.gateway.event_log().change().await?;
    let (conn, lines) = change.parts();
    if revoke_on(&state, conn, lines, &tok, None, &by, "").await? {
        change.commit().await?;
        after_revoking(&state, &[tok.id]).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, serde::Deserialize, Default)]
#[serde(default)]
struct CallsQuery {
    limit: Option<i64>,
    before: Option<i64>,
}

/// 一把通道 token 打過的每一個請求（讀取與被拒的也算），給這條隧道的 owner / ADMIN 看：個人的呼叫紀錄只列自己的，
/// 而通道 token 不屬於任何人。指令、檔案、瀏覽器動作另外在 AI 活動裡；建立 / 撤銷與寫入在隧道的日誌裡。
/// Every request one tunnel token made (reads and refusals included), for the tunnel's owner / ADMIN: the personal
/// call log only lists one's own, and a tunnel token belongs to nobody. Commands, files and browser actions are also
/// in the agent activity; creation, revocation and writes are on the tunnel's log.
#[utoipa::path(get, path = "/api/reverse/server/{id}/machine-tokens/{tid}/calls", tag = "Tunnel Tokens", security(("bearer" = [])), params(
    ("id" = i64, Path), ("tid" = i64, Path),
    ("limit" = Option<i64>, Query, description = "Rows, newest first (default 300, max 1000)"),
    ("before" = Option<i64>, Query, description = "Only rows with an id below this (page back)"),
), responses(
    (status = 200, description = "{calls, limit, has_more}: the token's calls, newest first", body = Object),
    (status = 403, body = super::schemas::ErrorBody),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn calls(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Path((id, tid)): Path<(i64, i64)>, Query(q): Query<CallsQuery>) -> ApiResult<Json<Value>> {
    web_only(&d)?;
    let t = managed_tunnel(&state, &me, id).await?;
    let tok = db::api_tokens::by_id(&state.db, tid).await?.filter(|k| k.machine_tunnel_id == Some(t.id)).ok_or_else(ApiError::drf_not_found)?;
    let limit = q.limit.unwrap_or(CALLS_DEFAULT_LIMIT).clamp(1, CALLS_MAX_LIMIT);
    let filter = db::api_calls::Filter { token_id: Some(tok.id), before: q.before, limit: limit.saturating_add(1), ..Default::default() };
    let mut rows = db::api_calls::list(&state.db, &filter).await?;
    let has_more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let visible: std::collections::HashSet<i64> = [t.id].into_iter().collect();
    Ok(Json(json!({ "calls": rows.iter().map(|c| call_json(c, Some(&visible))).collect::<Vec<_>>(), "limit": limit, "has_more": has_more })))
}
