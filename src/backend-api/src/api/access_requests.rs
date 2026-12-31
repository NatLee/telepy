//! 存取申請：被分享的人要求更多（帳號 / 更高權限）一段時間；owner 或 ADMIN 核准後變成暫時授權，時間到自動收回。
//! Access requests: a sharee asks for more (accounts and/or a higher permission) for a while; once the owner or an
//! ADMIN approves, it is a temporary grant that ends on its own.

use crate::util::TimeMath;
use crate::util::JsonAt;
use std::collections::{BTreeSet, HashMap};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::AppJson;
use crate::access_change::{self, words, Acting, Actor, Ask, Asked, Change, Doer, Stopped, Unfit, World};
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, access_requests::AccessRequest, access_world::Scope, tunnels::Tunnel, users::User};
use crate::error::{ApiError, ApiResult};
use crate::permissions::{self, Effective, Permission};
use crate::state::AppState;
use crate::util::{db_time, db_to_iso_utc_z, human_duration, now_db, utc_minutes};
use crate::webhooks::{Event, Kind};

/// 最短 15 分鐘、最長 7 天。/ Between 15 minutes and 7 days.
pub const MIN_SECS: i64 = 15 * 60;
pub const MAX_SECS: i64 = 7 * 86_400;
const REASON_MAX: usize = 500;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(approve))
        .routes(routes!(deny))
        .routes(routes!(cancel))
}

fn coded(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// [`validate`] 通過時真的要給的：(帳號 id, 權限)。/ What [`validate`] lets through: (account ids, permission).
pub type ToGive = (Vec<i64>, Option<Permission>);
/// [`validate`] 拒絕的原因：(code, 訊息)。/ Why [`validate`] refused: (code, message).
pub type Refused = (&'static str, String);

/// 申請內容的檢查（純函式）：時長在範圍內、權限比現在高、帳號屬於這條隧道；已經有的帳號略過。
/// 回傳真的要給的帳號與權限。
/// Validate a request (pure): duration in range, a higher permission, accounts of this tunnel; accounts already
/// allowed are dropped. Returns what is actually being asked for.
pub fn validate(
    current: Permission,
    permission: Option<Permission>,
    account_ids: &[i64],
    tunnel_account_ids: &[i64],
    allowed_ids: &[i64],
    duration_secs: i64,
) -> Result<ToGive, Refused> {
    if !(MIN_SECS..=MAX_SECS).contains(&duration_secs) {
        return Err(("bad_duration", "Ask for between 15 minutes and 7 days.".into()));
    }
    if permission.is_some_and(|p| p <= current) {
        return Err(("permission_not_higher", "You already have that permission or a higher one.".into()));
    }
    let mut ids = BTreeSet::new();
    for id in account_ids {
        if !tunnel_account_ids.contains(id) {
            return Err(("unknown_account", format!("Account {id} is not on this tunnel.")));
        }
        if !allowed_ids.contains(id) {
            ids.insert(*id);
        }
    }
    if ids.is_empty() && permission.is_none() {
        return Err(("nothing_requested", "Pick an account you can't use yet, or a higher permission.".into()));
    }
    Ok((ids.into_iter().collect(), permission))
}

/// 一個申請要的。申請之後被刪掉的登入帳號已經沒有名稱，只說有幾個。/ What a request asks for. Login accounts deleted since have no name any more: only how many there were is told.
fn asked_for(r: &AccessRequest, names: &HashMap<i64, String>) -> String {
    let ids = r.usernames();
    let there: Vec<String> = ids.iter().filter_map(|id| names.get(id).cloned()).collect();
    words::asked(&there, ids.len().saturating_sub(there.len()), r.permission.as_deref().and_then(Permission::parse))
}

/// 看得到這條隧道才行（否則 404）。/ 404 unless the caller can see the tunnel.
async fn access(state: &AppState, user_id: i64, id: i64) -> ApiResult<(Tunnel, Effective)> {
    let not_found = || ApiError::not_found("Tunnel not found");
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(not_found)?;
    let eff = permissions::effective_for(&state.db, user_id, &t).await?.ok_or_else(not_found)?;
    Ok((t, eff))
}

/// 會收到申請通知、能決定的人：owner 與 ADMIN sharee。/ Who decides: the owner and ADMIN sharees.
async fn deciders(state: &AppState, t: &Tunnel) -> ApiResult<Vec<i64>> {
    let mut ids = vec![t.user_id];
    ids.extend(db::sharing::admin_sharee_ids(&state.db, t.id).await?);
    Ok(ids)
}

async fn account_names(state: &AppState, tunnel_id: i64) -> ApiResult<HashMap<i64, String>> {
    Ok(db::tunnels::usernames_for_tunnel(&state.db, tunnel_id).await?.into_iter().map(|u| (u.id, u.username)).collect())
}

async fn username_of(state: &AppState, id: Option<i64>) -> ApiResult<Option<String>> {
    Ok(match id {
        Some(id) => db::users::by_id(&state.db, id).await?.map(|u| u.username),
        None => None,
    })
}

/// 申請人：名字與帳號還能不能用（停用了就標出來，核准也沒有用）。/ The requester: name and whether the account works.
async fn requester_json(state: &AppState, id: i64) -> ApiResult<Value> {
    let u = db::users::by_id(&state.db, id).await?;
    // 帳號已刪除：名字沒了，也不再是誰（`deleted`）；核准不會有任何作用。/ A deleted account: no name, nobody (`deleted`); approving does nothing.
    Ok(json!({ "id": id, "username": u.as_ref().map(|u| u.username.clone()), "is_active": u.as_ref().is_some_and(|u| u.is_active), "deleted": u.is_none() }))
}

/// 這條通道現在的樣子，要說核可的到什麼時候才讀：這幾個申請裡有還在算數的（[`ends`]），或是申請人自己的視窗（`own`），上面每個帳號和權限也有。
/// How the tunnel stands now, read when it is to be told until when an approval lasts: one of these is still in force ([`ends`]), or it is
/// the requester's own dialog (`own`), which tells it of every account and of the permission as well.
async fn standing(state: &AppState, tunnel: i64, rows: &[AccessRequest], own: bool) -> ApiResult<Option<World>> {
    let now = now_db();
    let any = own || rows.iter().any(|r| r.ends_at.as_deref().is_some_and(|end| end > now.as_str()));
    Ok(if any { Some(db::access_world::load(&state.db, &Scope::tunnel(tunnel)).await?) } else { None })
}

/// 核可的到什麼時候（[`World::approval_holds`]）；過了的照寫著的。/ Until when an approval lasts ([`World::approval_holds`]); one that is over, as it is written.
fn ends(r: &AccessRequest, now: Option<&World>) -> Option<String> {
    let end = r.ends_at.clone()?;
    match now {
        Some(w) if end > w.now => w.approval_holds(r.tunnel_id, r.requester_id, r.permission.as_deref().and_then(Permission::parse), &r.usernames().into_iter().collect(), &end),
        _ => Some(end),
    }
}

/// `now` = 這條通道現在的樣子（[`standing`]）；沒有還在算數的核可就不用。/ `now` = how the tunnel stands ([`standing`]); needed only for an approval still in force.
async fn request_json(state: &AppState, r: &AccessRequest, names: &HashMap<i64, String>, now: Option<&World>) -> ApiResult<Value> {
    let accounts: Vec<Value> = r.usernames().iter().map(|id| json!({ "id": id, "username": names.get(id) })).collect();
    Ok(json!({
        "id": r.id,
        "tunnel_id": r.tunnel_id,
        "requester": requester_json(state, r.requester_id).await?,
        "accounts": accounts,
        "permission": r.permission,
        "duration_secs": r.duration_secs,
        "reason": r.reason,
        "status": r.status,
        "created_at": db_to_iso_utc_z(&r.created_at),
        "decided_by": username_of(state, r.decided_by_id).await?,
        "decided_at": r.decided_at.as_deref().map(db_to_iso_utc_z),
        "ends_at": ends(r, now).as_deref().map(db_to_iso_utc_z),
    }))
}

/// owner / ADMIN：還在等的與最近決定的申請；其他 sharee：自己的申請，加上能要的帳號與現在的權限。
/// Owner / ADMIN: pending and recently decided requests. Other sharees: their own requests, the accounts they could
/// ask for and their current permission.
#[utoipa::path(get, path = "/api/reverse/server/{id}/access-requests", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::AccessRequestList), (status = 404, body = super::schemas::ErrorBody)))]
async fn list(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (t, eff) = access(&state, me.id, id).await?;
    let names = account_names(&state, t.id).await?;
    let can_decide = eff.satisfies(Permission::Admin);
    let rows = if can_decide {
        db::access_requests::for_tunnel(&state.db, t.id, 10).await?
    } else {
        db::access_requests::of_requester(&state.db, t.id, me.id, 5).await?
    };
    let now = standing(&state, t.id, &rows, !can_decide).await?;
    let mut requests = Vec::with_capacity(rows.len());
    for r in &rows {
        requests.push(request_json(&state, r, &names, now.as_ref()).await?);
    }
    let mut body = json!({ "can_decide": can_decide, "can_request": !can_decide, "permission": eff.label(), "requests": requests });
    if let (false, Some(sharing)) = (can_decide, db::sharing::get(&state.db, t.id, me.id).await?) {
        let allowed: Vec<i64> = permissions::allowed_usernames(&state.db, me.id, &t).await?.iter().map(|u| u.id).collect();
        let ends = db::access_requests::username_ends(&state.db, sharing.id).await?;
        // 和下面那一筆申請說的是同一個時候。/ The same moment as the request itself says below it.
        let until = |level, accounts: BTreeSet<i64>, end: &str| now.as_ref()?.approval_holds(t.id, me.id, level, &accounts, end).as_deref().map(db_to_iso_utc_z);
        let mut accounts: Vec<(&i64, &String)> = names.iter().collect();
        accounts.sort_by(|a, b| a.1.cmp(b.1));
        body.put("accounts", json!(accounts
            .into_iter()
            .map(|(id, name)| json!({ "id": id, "username": name, "allowed": allowed.contains(id), "until": ends.get(id).and_then(|end| until(None, [*id].into(), end)) }))
            .collect::<Vec<_>>()));
        body.put("permission_until", json!(db::access_requests::raise_of(&state.db, sharing.id).await?.and_then(|(_, end)| until(Permission::parse(sharing.permission()), [].into(), &end))));
    }
    Ok(Json(body))
}

/// 被分享的人提出申請（一次一筆等待中的）。/ A sharee asks for more (one pending request at a time).
#[utoipa::path(post, path = "/api/reverse/server/{id}/access-requests", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::AccessRequestCreate, responses((status = 201, body = super::schemas::AccessRequestItem), (status = 400, description = "{error, code}: bad_duration, permission_not_higher, unknown_account, nothing_requested, bad_permission, reason_too_long, not_sharee", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "request_pending", body = super::schemas::ErrorBody)))]
async fn create(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    // 寫入的鎖從頭拿著：檢查的就是寫下去那一刻的樣子，兩個同時送出的，後面那個看得到前一個。
    // The write lock is held from the start: what is checked is how things are when it is written, and of two sent at once the later sees the first.
    let mut change = state.gateway.event_log().change().await?;
    let (t, eff) = access(&state, me.id, id).await?;
    let current = match eff {
        Effective::Shared(p) if p < Permission::Admin => p,
        _ => return Err(coded(StatusCode::BAD_REQUEST, "not_sharee", "Only people this tunnel is shared with (below Admin) can ask for more access.")),
    };
    if db::access_requests::pending_of(&state.db, t.id, me.id).await?.is_some() {
        return Err(coded(StatusCode::CONFLICT, "request_pending", "You already have a request waiting on this tunnel. Cancel it to ask again."));
    }
    let permission = match body.get("permission") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => Some(Permission::parse(s.trim()).ok_or_else(|| coded(StatusCode::BAD_REQUEST, "bad_permission", "permission must be view, edit or admin"))?),
        Some(_) => return Err(coded(StatusCode::BAD_REQUEST, "bad_permission", "permission must be view, edit or admin")),
    };
    let wanted: Vec<i64> = match body.get("account_ids") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).collect(),
        Some(_) => return Err(coded(StatusCode::BAD_REQUEST, "unknown_account", "account_ids must be a list")),
    };
    let duration = body.get("duration_secs").and_then(Value::as_i64).unwrap_or(0);
    let reason = body.get("reason").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if reason.chars().count() > REASON_MAX {
        return Err(coded(StatusCode::BAD_REQUEST, "reason_too_long", format!("Keep the reason under {REASON_MAX} characters.")));
    }
    let names = account_names(&state, t.id).await?;
    let tunnel_ids: Vec<i64> = names.keys().copied().collect();
    let allowed: Vec<i64> = permissions::allowed_usernames(&state.db, me.id, &t).await?.iter().map(|u| u.id).collect();
    let (ids, permission) = validate(current, permission, &wanted, &tunnel_ids, &allowed, duration).map_err(|(c, m)| coded(StatusCode::BAD_REQUEST, c, m))?;

    let deciders = deciders(&state, &t).await?;
    let r = db::access_requests::create(change.conn(), t.id, me.id, &ids, permission.map(Permission::as_str), duration, &reason).await?;
    let asked = words::asked(&ids.iter().filter_map(|i| names.get(i).cloned()).collect::<Vec<_>>(), 0, permission);
    let how_long = human_duration(duration);
    change.tell_about(Some(me.id), "access_request", Some(t.id), &format!("access request #{}: {} asks for {asked} on {} for {how_long}", r.id, me.username, t.host_friendly_name)).await?;
    change.commit().await?;
    let details = format!("{} asks for {asked} on \"{}\" for {how_long}", me.username, t.host_friendly_name);
    state.hub.notify_users(
        deciders.clone(),
        &json!({ "action": "ACCESS-REQUEST-CREATED", "details": details, "tunnel_id": t.id, "request_id": r.id, "by": me.username }),
    );
    state.webhooks.emit(
        Event::new(Kind::AccessRequested)
            .tunnel(&t)
            .to(deciders, Some(me.id))
            .data(json!({
                "request_id": r.id,
                "by": me.username,
                "accounts": ids.iter().filter_map(|i| names.get(i).cloned()).collect::<Vec<_>>(),
                "permission": r.permission,
                "duration_secs": duration,
                "reason": reason,
            }))
            .link("/tunnels"),
    );
    Ok((StatusCode::CREATED, Json(request_json(&state, &r, &names, None).await?)))
}

/// 已經決定過的（或收回了的）申請：附上它現在的樣子，晚一步的人才看得到是誰、怎麼決定的。
/// A request that was decided (or withdrawn) already: with how it is now, so that whoever is late sees by whom, and how.
async fn decided(state: &AppState, r: &AccessRequest) -> ApiResult<ApiError> {
    let r = db::access_requests::get(&state.db, r.id).await?.unwrap_or_else(|| r.clone());
    let now = standing(state, r.tunnel_id, std::slice::from_ref(&r), false).await?;
    let request = request_json(state, &r, &account_names(state, r.tunnel_id).await?, now.as_ref()).await?;
    Ok(ApiError::new(StatusCode::CONFLICT, json!({ "error": format!("This request was already {}.", r.status), "code": "already_decided", "request": request })))
}

/// 歸我決定的申請，等不等都算：它存在、我看得到那條通道、我是擁有者或 ADMIN、不是我自己提的。`allows` = 這個登入碰得到哪幾條通道：只限某些通道的，別條上的申請對它來說不存在。
/// A request that is mine to decide, waiting or not: it exists, I can see the tunnel, I am its owner or an ADMIN, and I didn't ask for it myself. `allows` = which tunnels this sign-in reaches: for one limited to some, a request on another does not exist.
pub(crate) async fn asked_on(state: &AppState, me: i64, allows: impl Fn(i64) -> bool, rid: i64) -> ApiResult<(AccessRequest, Tunnel)> {
    let not_found = || ApiError::not_found("Request not found");
    let r = db::access_requests::get(&state.db, rid).await?.filter(|r| allows(r.tunnel_id)).ok_or_else(not_found)?;
    let (t, eff) = access(state, me, r.tunnel_id).await.map_err(|_| not_found())?;
    if !eff.satisfies(Permission::Admin) {
        return Err(coded(StatusCode::FORBIDDEN, "not_manager", "Only the tunnel owner or an ADMIN sharee can decide access requests."));
    }
    if r.requester_id == me {
        return Err(coded(StatusCode::FORBIDDEN, "own_request", "You can't decide your own request."));
    }
    Ok((r, t))
}

/// 同上，而且還在等。/ The same, and it is still waiting.
async fn decidable(state: &AppState, me: i64, caller: &Delegated, rid: i64) -> ApiResult<(AccessRequest, Tunnel)> {
    let (r, t) = asked_on(state, me, |tunnel| caller.allows(tunnel), rid).await?;
    if r.status != "pending" {
        return Err(decided(state, &r).await?);
    }
    Ok((r, t))
}

/// 核准：帳號與權限暫時給到 now + 時長（可改時長）。/ Approve: accounts and permission until now + duration (which may be changed).
#[utoipa::path(post, path = "/api/reverse/access-requests/{rid}/approve", tag = "Tunnel Sharing", security(("bearer" = [])), params(("rid" = i64, Path, description = "Request id"), Asked), request_body = super::schemas::AccessRequestDecision, responses((status = 200, body = super::schemas::AccessRequestItem), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = "not_manager / own_request / step_up_required", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed (with `seen` or `state`: it is no longer what was shown, and nothing was done; the body is `AccessChanges`), or: already_decided (with `request`: how it is now, by whom it was decided) / share_gone", body = super::schemas::ErrorBody)))]
async fn approve(State(state): State<AppState>, Acting(me, actor, asked): Acting, caller: Delegated, Path(rid): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let (r, t) = decidable(&state, me.id, &caller, rid).await?;
    let duration = match body.get("duration_secs") {
        None | Some(Value::Null) => r.duration_secs,
        Some(v) => v.as_i64().filter(|d| (MIN_SECS..=MAX_SECS).contains(d)).ok_or_else(|| coded(StatusCode::BAD_REQUEST, "bad_duration", "Grant between 15 minutes and 7 days."))?,
    };
    let until = db_time(Utc::now().plus(crate::util::span::seconds(duration)));
    let level = r.permission.as_deref().and_then(Permission::parse);
    let grant = Change::Grant { request: r.id, tunnel: t.id, person: r.requester_id, by: me.id, level, accounts: r.usernames().into_iter().collect(), until: until.clone() };
    let only_asked = asked.only();
    let done = match access_change::run(&state, Ask { asked, told: [r.requester_id].into(), ..Ask::new(actor, vec![grant]) }).await {
        // 等的時候分享沒了。/ The share went away while the request waited.
        Err(Stopped::Unfit(Unfit::NoShare)) => {
            if !only_asked {
                db::access_requests::decide(&mut *state.db.write.acquire().await?, r.id, "cancelled", None, None).await?;
            }
            return Err(coded(StatusCode::CONFLICT, "share_gone", "The tunnel is no longer shared with this person."));
        }
        // 同時有人先決定了。/ Somebody else was a moment earlier.
        Err(Stopped::Unfit(Unfit::NotWaiting)) => return Err(decided(&state, &r).await?),
        done => done?,
    };

    let names = account_names(&state, t.id).await?;
    // 只說給了什麼，跟紀錄那一行一樣：申請之後被刪掉的登入帳號，核可了也沒有。/ Only what was given is told, as in the log: a login account deleted since isn't given, approved or not.
    let accounts: Vec<String> = r.usernames().iter().filter_map(|id| names.get(id).cloned()).collect();
    let given = words::asked(&accounts, 0, level);
    let r = db::access_requests::get(&state.db, r.id).await?.unwrap_or(r);
    let until = ends(&r, Some(&done.after)).unwrap_or(until);
    let told_until = utc_minutes(&until);
    state.hub.notify_user(
        r.requester_id,
        &json!({ "action": "ACCESS-REQUEST-DECIDED", "status": "approved", "tunnel_id": t.id, "request_id": r.id, "ends_at": db_to_iso_utc_z(&until),
                 "details": format!("{} approved your request on \"{}\": {given} until {told_until}", me.username, t.host_friendly_name) }),
    );
    state.webhooks.emit(
        Event::new(Kind::AccessDecided)
            .tunnel(&t)
            .to([r.requester_id], Some(me.id))
            .data(json!({ "request_id": r.id, "status": "approved", "by": me.username, "ends_at": db_to_iso_utc_z(&until) }))
            .link("/tunnels"),
    );
    // 決定的人自己也要刷新（卡片上的待審數）。/ Deciders, the one who decided included (the badge on their cards).
    state.hub.notify_users(deciders(&state, &t).await?, &json!({ "action": "ACCESS-REQUEST-UPDATED", "tunnel_id": t.id, "request_id": r.id }));
    Ok(Json(request_json(&state, &r, &names, Some(&done.after)).await?))
}

/// 拒絕一個還在等的申請，連同它的那一行，再告訴該知道的人；false = 已經有人答過了。要說的先讀好，寫進去之後就只剩說出去：不會拒絕了卻沒有人知道。
/// Declines a request that waits, with its line, and tells those who should know; false = it was answered already. What is told is read first, so that once it is
/// written only the telling is left: it can't be declined without anybody knowing.
pub(crate) async fn decline(state: &AppState, me: &User, actor: &Actor, r: &AccessRequest, t: &Tunnel) -> ApiResult<bool> {
    let asked = asked_for(r, &account_names(state, t.id).await?);
    let requester = username_of(state, Some(r.requester_id)).await?.unwrap_or_default();
    let deciders = deciders(state, t).await?;
    let mut change = state.gateway.event_log().change().await?;
    if !db::access_requests::decide(change.conn(), r.id, "denied", Some(me.id), None).await? {
        return Ok(false);
    }
    change.tell_about(Some(r.requester_id), "access_request", Some(t.id), &format!("access request #{}: {actor} declined {requester}'s request for {asked}", r.id)).await?;
    change.commit().await?;
    state.hub.notify_user(
        r.requester_id,
        &json!({ "action": "ACCESS-REQUEST-DECIDED", "status": "denied", "tunnel_id": t.id, "request_id": r.id,
                 "details": format!("{} declined your request on \"{}\" ({asked})", me.username, t.host_friendly_name) }),
    );
    state.webhooks.emit(
        Event::new(Kind::AccessDecided)
            .tunnel(t)
            .to([r.requester_id], Some(me.id))
            .data(json!({ "request_id": r.id, "status": "denied", "by": me.username }))
            .link("/tunnels"),
    );
    // 決定的人自己也要刷新（卡片上的待審數）。/ Deciders, the one who decided included (the badge on their cards).
    state.hub.notify_users(deciders, &json!({ "action": "ACCESS-REQUEST-UPDATED", "tunnel_id": t.id, "request_id": r.id }));
    Ok(true)
}

/// 拒絕。/ Deny.
#[utoipa::path(post, path = "/api/reverse/access-requests/{rid}/deny", tag = "Tunnel Sharing", security(("bearer" = [])), params(("rid" = i64, Path, description = "Request id")), responses((status = 200, body = super::schemas::AccessRequestItem), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "already_decided, with `request`: how it is now, by whom it was decided", body = super::schemas::ErrorBody)))]
async fn deny(State(state): State<AppState>, Acting(me, actor, asked): Acting, caller: Delegated, Path(rid): Path<i64>) -> ApiResult<Json<Value>> {
    asked.not_here()?;
    let (r, t) = decidable(&state, me.id, &caller, rid).await?;
    if !decline(&state, &me, &actor, &r, &t).await? {
        return Err(decided(&state, &r).await?);
    }
    let r = db::access_requests::get(&state.db, r.id).await?.unwrap_or(r);
    Ok(Json(request_json(&state, &r, &account_names(&state, t.id).await?, None).await?))
}

/// 申請人收回還在等的申請。/ The requester withdraws a pending request.
#[utoipa::path(delete, path = "/api/reverse/access-requests/{rid}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("rid" = i64, Path, description = "Request id")), responses((status = 204, description = "Cancelled"), (status = 404, body = super::schemas::ErrorBody), (status = 409, body = super::schemas::ErrorBody)))]
async fn cancel(State(state): State<AppState>, Doer(me, by): Doer, Path(rid): Path<i64>) -> ApiResult<StatusCode> {
    let not_found = || ApiError::not_found("Request not found");
    // 讀到的就是寫下去那一刻的樣子，所以晚了一步的人看得到是怎麼決定的。/ What is read is how it is when it is written, so that whoever is late sees how it was decided.
    let mut change = state.gateway.event_log().change().await?;
    let r = db::access_requests::get(&state.db, rid).await?.filter(|r| r.requester_id == me.id).ok_or_else(not_found)?;
    let t = db::tunnels::by_id(&state.db, r.tunnel_id).await?.ok_or_else(not_found)?;
    let (asked, deciders) = (asked_for(&r, &account_names(&state, t.id).await?), deciders(&state, &t).await?);
    if !db::access_requests::decide(change.conn(), r.id, "cancelled", Some(me.id), None).await? {
        return Err(coded(StatusCode::CONFLICT, "already_decided", format!("This request was already {}.", r.status)));
    }
    change.tell_about(Some(me.id), "access_request", Some(t.id), &format!("access request #{}: {by} took back the request for {asked}", r.id)).await?;
    change.commit().await?;
    state.hub.notify_users(deciders, &json!({ "action": "ACCESS-REQUEST-UPDATED", "tunnel_id": t.id, "request_id": r.id }));
    Ok(StatusCode::NO_CONTENT)
}

/// 暫時的授權結束了：告訴本人，讓能決定申請的人的畫面重新整理。
/// Temporary access ended: tell the person, and have the pages of those who decide requests refresh.
pub(crate) async fn tell_ended(state: &AppState, t: &Tunnel, user_id: i64, asked: &str) -> ApiResult<()> {
    state.hub.notify_user(
        user_id,
        &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "tunnel_id": t.id, "temporary_ended": true,
                 "details": format!("Your temporary access on \"{}\" has ended: {asked}", t.host_friendly_name) }),
    );
    state.hub.notify_users(deciders(state, t).await?, &json!({ "action": "TUNNEL-USERNAMES-UPDATED", "tunnel_id": t.id }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const H8: i64 = 8 * 3600;

    #[test]
    fn validates_what_is_asked() {
        use Permission::*;
        // 已經有的帳號略過，重複的合併。/ Accounts already allowed are dropped, duplicates merged.
        assert_eq!(validate(View, None, &[2, 3, 3], &[1, 2, 3], &[2], H8), Ok((vec![3], None)));
        assert_eq!(validate(View, Some(Admin), &[], &[1], &[], H8), Ok((vec![], Some(Admin))));
        assert_eq!(validate(Edit, Some(Edit), &[], &[1], &[], H8).unwrap_err().0, "permission_not_higher");
        assert_eq!(validate(View, None, &[9], &[1], &[], H8).unwrap_err().0, "unknown_account");
        assert_eq!(validate(View, None, &[1], &[1], &[1], H8).unwrap_err().0, "nothing_requested");
        assert_eq!(validate(View, None, &[1], &[1], &[], 60).unwrap_err().0, "bad_duration");
        assert_eq!(validate(View, None, &[1], &[1], &[], MAX_SECS + 1).unwrap_err().0, "bad_duration");
    }

    /// 申請之後被刪掉的登入帳號沒有名稱了，但還是要說它要過。/ A login account deleted since has no name any more; that it was asked for is still told.
    #[test]
    fn what_a_request_wants_is_told_with_accounts_that_are_gone() {
        let names = HashMap::from([(21, "pi".to_string()), (22, "root".to_string())]);
        for (ids, permission, want) in [
            ("[22]", None, "root"),
            ("[22, 21]", Some("edit"), "root, pi and Edit permission"),
            ("[99]", None, "a deleted account"),
            ("[99, 98]", None, "2 deleted accounts"),
            ("[22, 99]", Some("admin"), "root, a deleted account and Admin permission"),
            ("[]", Some("edit"), "Edit permission"),
        ] {
            let r = AccessRequest {
                id: 12,
                tunnel_id: 10,
                requester_id: 3,
                username_ids: ids.into(),
                permission: permission.map(Into::into),
                duration_secs: H8,
                reason: String::new(),
                status: "pending".into(),
                created_at: "2026-12-24 09:00:00.000000".into(),
                decided_by_id: None,
                decided_at: None,
                ends_at: None,
            };
            assert_eq!(asked_for(&r, &names), want, "{ids} {permission:?}");
        }
    }
}
