//! `/tunnels/share|unshare|update-permission|shared-users|available-users`：分享 API
//! （tunnels/views.py + services/tunnel_permissions.py）。錯誤字串逐字相同。

use std::collections::BTreeSet;
use std::time::Duration;

use crate::util::JsonAt;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use super::AppJson;
use crate::access_change::{self, words::Still, Acting, Actor, Ask, Asked, Change, Done, Stopped};
use crate::auth::AuthUser;
use crate::db::{self, access_world::Scope, features::Group, tunnels::Tunnel, users::User};
use crate::error::{ApiError, ApiResult};
use crate::permissions::{self, Permission};
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};
use crate::util::{db_to_iso_utc_offset, json_i64, json_str};
use crate::webhooks::{Event, Kind};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(share))
        .routes(routes!(update_share))
        .routes(routes!(unshare))
        .routes(routes!(update_permission))
        .routes(routes!(shared_users))
        .routes(routes!(available_users))
        .routes(routes!(update_allowed_usernames))
        .routes(routes!(update_expiry))
        .routes(routes!(list_group_shares, create_group_share))
        .routes(routes!(update_group_share, delete_group_share))
}

/// 一個人自己的分享為什麼結束：被撤銷、自己離開、或到期。/ Why a share of someone's own ended.
pub enum EndReason<'a> {
    Revoked { by: &'a str },
    Left,
    Expired,
}

/// 告訴對方和擁有者分享結束了；還經由群組（`still`）能用的，說現在有什麼。
/// Tells the person and the owner that the share ended and, when a group still gives them the tunnel (`still`), what they have now.
pub fn tell_ended(state: &AppState, t: &Tunnel, (uid, target_name): (i64, &str), actor: Option<i64>, reason: &EndReason<'_>, still: Option<Still>) {
    let name = &t.host_friendly_name;
    let (to_sharee, to_owner) = match (reason, &still) {
        (EndReason::Revoked { by }, None) => (Some(format!("Access to tunnel \"{name}\" has been revoked by {by}")), format!("{by} revoked access from {target_name} for your tunnel \"{name}\"")),
        (EndReason::Revoked { by }, Some(now)) => (
            Some(format!("{by} ended your own share of \"{name}\". You now have {now}")),
            format!("{by} ended {target_name}'s own share of your tunnel \"{name}\". They now have {now}"),
        ),
        (EndReason::Left, None) => (None, format!("{target_name} left your tunnel \"{name}\"")),
        (EndReason::Left, Some(now)) => (None, format!("{target_name} ended their own share of your tunnel \"{name}\". They now have {now}")),
        (EndReason::Expired, None) => (Some(format!("Your access to tunnel \"{name}\" has ended: the share expired")), format!("{target_name}'s access to your tunnel \"{name}\" expired")),
        (EndReason::Expired, Some(now)) => (
            Some(format!("Your own share of \"{name}\" expired. You now have {now}")),
            format!("{target_name}'s own share of your tunnel \"{name}\" expired. They now have {now}"),
        ),
    };
    if let Some(details) = to_sharee {
        let mut msg = json!({ "action": "TUNNEL-UNSHARED", "details": details, "tunnel_id": t.id });
        if let EndReason::Revoked { by } = reason {
            msg.put("revoked_by", json!(by));
        }
        if matches!(reason, EndReason::Expired) {
            msg.put("expired", json!(true));
        }
        state.hub.notify_user(uid, &msg);
    }
    if Some(t.user_id) != actor {
        state.hub.notify_user(t.user_id, &json!({ "action": "TUNNEL-UNSHARED", "details": to_owner, "tunnel_id": t.id, "revoked_from": target_name }));
    }
    if let Some(actor) = actor {
        state.hub.notify_user(actor, &json!({ "action": "TUNNEL-UNSHARED", "tunnel_id": t.id }));
    }
    let (reason_name, by) = match reason {
        EndReason::Revoked { by } => ("revoked", Some(by.to_string())),
        EndReason::Left => ("left", Some(target_name.to_string())),
        EndReason::Expired => ("expired", None),
    };
    state.webhooks.emit(
        Event::new(Kind::ShareEnded)
            .tunnel(t)
            .to([uid, t.user_id], actor)
            .data(json!({ "user": target_name, "reason": reason_name, "by": by, "group": null, "now_group": still.map(|s| s.group) }))
            .link("/tunnels"),
    );
}

/// 最早的期限一到就收，沒有的話每 30 秒看一次。/ Ends what has run out the moment it does, looking every 30 seconds when nothing is due.
pub async fn run_expiry(state: AppState) {
    loop {
        let ended = access_change::settle_due(&state).await;
        // 建立者停用了、或哪一步沒做完的，通道 token 在這裡補收。/ Tunnel tokens of makers who are gone, or that an earlier step missed, end here.
        if let Err(e) = super::machine_tokens::sweep(&state, None).await {
            tracing::warn!(error = ?e, "tunnel token sweep failed");
        }
        // 沒做成的過一陣子再試，不要一直重來。/ What failed is tried again in a while, not over and over.
        let since = ended.map_or_else(
            |e| {
                tracing::warn!(error = ?e, "ending what has run out failed");
                crate::util::now_db()
            },
            |ended| ended.at,
        );
        access_change::wait_until_due(&state, &since, Duration::from_secs(30)).await;
    }
}

/// 請求裡的 `expires_at`：沒給 = None（不改 / 不到期），給了就要是未來的時間或 null。
/// The request's `expires_at`: absent = None; otherwise a future time or null.
fn requested_expiry(body: &Value) -> ApiResult<Option<Option<String>>> {
    let Some(v) = body.get("expires_at") else { return Ok(None) };
    let t = crate::expiry::parse_expiry(v)
        .and_then(|t| crate::expiry::check_expiry(t, chrono::Utc::now(), 0))
        .map_err(|m| ApiError::field("expires_at", m))?;
    Ok(Some(t.map(crate::util::db_time)))
}

/// 對方自己的分享；沒有（`missing`）或是群組給的，就不能改。/ Their own share; none (`missing`), or one a group gives, can't be changed.
async fn own_share(state: &AppState, t: &Tunnel, uid: i64, missing: &str, leaving: bool) -> ApiResult<()> {
    let sharing = db::sharing::get(&state.db, t.id, uid).await?.ok_or_else(|| ApiError::not_found(missing))?;
    refuse_via_group(state, &sharing, leaving).await
}

/// 請求裡的帳號編號；不是清單的當作沒有。/ The account ids in a request; anything but a list counts as none.
fn account_ids(list: Option<&Value>) -> BTreeSet<i64> {
    let ids = list.and_then(Value::as_array).into_iter().flatten();
    ids.filter_map(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).collect()
}

/// 這筆分享是群組給的：要改就改群組分享或群組成員。/ This share comes from a group: change the group share or its members.
async fn refuse_via_group(state: &AppState, sharing: &db::sharing::Sharing, own: bool) -> ApiResult<()> {
    let Some(gs) = sharing.group_share_id else { return Ok(()) };
    let group = match db::group_shares::get(&state.db, gs).await? {
        Some(g) => db::features::sharing_group(&state.db, g.group_id).await?,
        None => None,
    };
    let personal = group.as_ref().is_some_and(|g| g.is_personal());
    let group_id = group.as_ref().map(|g| g.id);
    let group = group.map(|g| g.label().to_string()).unwrap_or_default();
    let msg = if own && personal {
        format!("You have this tunnel through the personal group \"{group}\". Leave the group (DELETE /api/user/groups/{}/membership), or the tunnel's owner can stop sharing it with the group.", group_id.unwrap_or_default())
    } else if own {
        format!("You have this tunnel through the group \"{group}\". An admin can take you out of the group, or the tunnel's owner can stop sharing it with the group.")
    } else {
        format!("This access comes from the group \"{group}\". Change the group's share, or share with this person directly to set their access on its own.")
    };
    Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": msg, "code": "via_group", "group": group, "group_id": group_id, "personal": personal })))
}

fn invalid_permission(raw: &str) -> ApiError {
    ApiError::bad_request(format!("Invalid permission type: {raw}. Valid values are: view, edit, admin"))
}

/// 請求裡的 `permission_type`：沒給 = None（不改）。/ The request's `permission_type`: absent = None (stays).
fn requested_level(body: &Value) -> ApiResult<Option<Permission>> {
    json_str(body, "permission_type").map(|raw| Permission::parse(&raw).ok_or_else(|| invalid_permission(&raw))).transpose()
}

/// 自己的分享要改的；沒給的不動。/ What to change about someone's own share; what is left out stays.
#[derive(Default)]
struct Edits {
    level: Option<Permission>,
    accounts: Option<BTreeSet<i64>>,
    expires_at: Option<Option<String>>,
    /// 降到 ADMIN 以下時，對方建的通道 token 除了這幾把都撤銷。/ Below ADMIN, the tunnel tokens they made are revoked, except these.
    keep_tokens: Vec<i64>,
}

impl Edits {
    fn ask(self, (actor, asked): (Actor, Asked), (tunnel, person): (i64, i64)) -> Ask {
        let change = Change::Edit { tunnel, person, level: self.level, accounts: self.accounts, expires_at: self.expires_at };
        Ask { asked, keep_tokens: self.keep_tokens, told: [person].into(), ..Ask::new(actor, vec![change]) }
    }
}

async fn edit_share(state: &AppState, by: (Actor, Asked), of: (i64, i64), edits: Edits) -> ApiResult<Done> {
    Ok(access_change::run(state, edits.ask(by, of)).await?)
}

// ---------------------------------------------------------------- 做一個改動，並告訴相關的人（路由和 MCP 都用）/ one change, and telling those concerned (for the routes and MCP alike)

/// 給一個人自己的分享（`ask` 裡是 [`Change::Share`]），告訴對方、擁有者和動手的人。/ Gives somebody a share of their own ([`Change::Share`] in `ask`), and tells them, the owner and whoever did it.
pub(crate) async fn give(state: &AppState, me: &User, t: &Tunnel, person: i64, ask: Ask) -> Result<Done, Stopped> {
    let done = access_change::run(state, Ask { told: [person].into(), ..ask }).await?;
    // 本來經由群組拿到的：從此照這裡的設定，群組不再碰。/ They had it through a group: from now on these settings apply and groups leave them alone.
    if done.before.rows.contains_key(&(t.id, person)) {
        state.hub.notify_users([me.id, person], &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "tunnel_id": t.id }));
        return Ok(done);
    }
    let row = done.after.rows.get(&(t.id, person));
    let (level, expires) = (row.map(|r| r.level.as_str()), row.and_then(|r| r.expires_at.as_deref()));
    let shared = |to: i64, details: String, who: (&str, &str)| {
        let mut msg = json!({ "action": "TUNNEL-SHARED", "details": details, "tunnel_id": t.id, "permission_type": level });
        msg.put(who.0, json!(who.1));
        state.hub.notify_user(to, &msg);
    };
    shared(person, format!("Tunnel \"{}\" has been shared with you by {}", t.host_friendly_name, me.username), ("shared_by", &me.username));
    if t.user_id != me.id {
        let name = done.after.name(person);
        shared(t.user_id, format!("{} shared your tunnel \"{}\" with {name}", me.username, t.host_friendly_name), ("shared_with", &name));
    }
    state.hub.notify_user(me.id, &json!({ "action": "TUNNEL-SHARED", "tunnel_id": t.id }));
    state.webhooks.emit(
        Event::new(Kind::ShareReceived)
            .tunnel(t)
            .to([person], None)
            .data(json!({ "by": me.username, "permission": level, "expires_at": expires.map(crate::util::db_to_iso_utc_z) }))
            .link("/tunnels"),
    );
    Ok(done)
}

/// 改一個人自己的分享（[`Change::Edit`]），告訴對方和擁有者改了哪幾樣。/ Changes somebody's own share ([`Change::Edit`]), and tells them and the owner what changed.
pub(crate) async fn change(state: &AppState, me: &User, t: &Tunnel, person: i64, ask: Ask) -> Result<Done, Stopped> {
    let done = access_change::run(state, Ask { told: [person].into(), ..ask }).await?;
    let (what, name) = (done.settings(t.id, person), &t.host_friendly_name);
    let changed = |details: String| json!({ "action": "TUNNEL-PERMISSION-UPDATED", "details": details, "tunnel_id": t.id, "updated_by": me.username });
    if !what.is_empty() && person != me.id {
        state.hub.notify_user(person, &changed(format!("{} changed your share of \"{name}\": {what}", me.username)));
    }
    if !what.is_empty() && t.user_id != me.id {
        state.hub.notify_user(t.user_id, &changed(format!("{} changed {}'s share of your tunnel \"{name}\": {what}", me.username, done.after.name(person))));
    }
    state.hub.notify_user(me.id, &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "tunnel_id": t.id }));
    Ok(done)
}

/// 結束一個人自己的分享（[`Change::End`]），告訴對方和擁有者；另外回裝置上跟著拿掉了幾把金鑰。/ Ends somebody's own share ([`Change::End`]), and tells them and the owner; also returns how many keys went from the device with it.
pub(crate) async fn end(state: &AppState, me: &User, t: &Tunnel, person: i64, ask: Ask) -> Result<(Done, usize), Stopped> {
    let listed = db::device_keys::effective_entries_for_tunnel(&state.db, t.id).await?;
    let done = access_change::run(state, Ask { told: [person].into(), ..ask }).await?;
    let reason = if me.id == person { EndReason::Left } else { EndReason::Revoked { by: &me.username } };
    tell_ended(state, t, (person, &done.before.name(person)), Some(me.id), &reason, Still::of(&done.after, t.id, person));
    let keys = keys_gone(&listed, &done, t.id);
    Ok((done, keys))
}

/// 分享給一個群組（[`Change::GroupShare`]）；裡面的人各自由 [`access_change`] 通知。/ Shares with a group ([`Change::GroupShare`]); those in it are told by [`access_change`], each for themselves.
pub(crate) async fn give_group(state: &AppState, me: &User, t: &Tunnel, group: &Group, ask: Ask) -> Result<Done, Stopped> {
    let done = access_change::run(state, ask).await?;
    if t.user_id != me.id {
        let details = format!("{} shared your tunnel \"{}\" with the {} \"{}\"", me.username, t.host_friendly_name, group_noun(group), group.label());
        state.hub.notify_user(t.user_id, &json!({ "action": "TUNNEL-SHARED", "details": details, "tunnel_id": t.id }));
    }
    state.hub.notify_user(me.id, &json!({ "action": "TUNNEL-SHARED", "tunnel_id": t.id }));
    Ok(done)
}

/// 改群組的分享（[`Change::EditGroupShare`]）。/ Changes a group's share ([`Change::EditGroupShare`]).
pub(crate) async fn change_group(state: &AppState, me: &User, t: &Tunnel, ask: Ask) -> Result<Done, Stopped> {
    let done = access_change::run(state, ask).await?;
    state.hub.notify_user(me.id, &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "tunnel_id": t.id }));
    Ok(done)
}

/// 不再分享給群組（[`Change::EndGroupShare`]）；另外回裝置上跟著拿掉了幾把金鑰。/ Stops sharing with a group ([`Change::EndGroupShare`]); also returns how many keys went from the device with it.
pub(crate) async fn end_group(state: &AppState, me: &User, t: &Tunnel, ask: Ask) -> Result<(Done, usize), Stopped> {
    let listed = db::device_keys::effective_entries_for_tunnel(&state.db, t.id).await?;
    let done = access_change::run(state, ask).await?;
    state.hub.notify_user(me.id, &json!({ "action": "TUNNEL-UNSHARED", "tunnel_id": t.id }));
    let keys = keys_gone(&listed, &done, t.id);
    Ok((done, keys))
}

/// 請求裡說要留下的通道 token。/ The tunnel tokens a request says to keep.
fn kept_tokens(body: &Value) -> Vec<i64> {
    body.get("keep_machine_tokens").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_i64).collect()
}

async fn tunnel_or_404(state: &AppState, id: i64) -> ApiResult<Tunnel> {
    db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))
}

/// `ShareTunnelView` + `TunnelPermissionService.share_tunnel`
#[utoipa::path(post, path = "/tunnels/share/{id}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), Asked), request_body = super::schemas::ShareRequest, responses((status = 201, body = super::schemas::Message), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = "Needs ADMIN / owner, or a confirmation (step_up_required / step_up_refused)", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: what it would change is no longer the list that `seen` stands for; nothing was done", body = super::schemas::AccessChanges)))]
async fn share(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to share this tunnel"));
    }
    let Some(target_id) = json_i64(&body, "shared_with_user_id") else {
        return Err(ApiError::bad_request("shared_with_user_id is required"));
    };
    let target = db::users::person_by_id(&state.db, target_id).await?.ok_or_else(|| ApiError::not_found("User not found"))?;
    if db::sharing::get(&state.db, t.id, target.id).await?.is_some_and(|s| s.group_share_id.is_none()) {
        return Err(ApiError::bad_request("Tunnel already shared with this user"));
    }
    if target.id == t.user_id {
        return Err(ApiError::bad_request("Cannot share tunnel with its owner"));
    }
    if target.id == me.id {
        return Err(ApiError::bad_request("Cannot share tunnel with yourself"));
    }
    let raw_perm = json_str(&body, "permission_type").unwrap_or_else(|| "view".to_string());
    let perm = Permission::parse(&raw_perm).ok_or_else(|| invalid_permission(&raw_perm))?;
    let expires = requested_expiry(&body)?.flatten();
    let accounts = account_ids(body.get("allowed_target_username_ids"));
    let share = Change::Share { tunnel: t.id, person: target.id, by: me.id, level: perm, accounts, expires_at: expires };
    let done = give(&state, &me, &t, target.id, Ask { asked, ..Ask::new(actor, vec![share]) }).await?;
    let mut answer = json!({ "message": "Tunnel shared successfully" });
    if done.before.rows.contains_key(&(t.id, target.id)) {
        answer.put("converted", json!(true));
    }
    Ok((StatusCode::CREATED, Json(answer)))
}

/// 取消分享時可以說的。/ What can be said when ending a share.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EndShare {
    /// 跟著失效的通道 token 要留下哪幾把（逗號分開的編號），從此由你負責；其他的撤銷。你之後管不了這條通道就留不住：回 409 `cannot_keep`，什麼都不做。
    /// Which of the tunnel tokens that end with it to keep (comma-separated ids): you answer for them from then on. The rest are revoked. You can't keep any if you no longer manage the tunnel afterwards: the answer is 409 `cannot_keep` and nothing is done.
    #[serde(default)]
    keep_machine_tokens: Option<String>,
    /// 沒有自己的分享之後，群組給對方的反而更多：照做。/ Go ahead even though a group gives them more without a share of their own.
    #[serde(default)]
    back_to_group: bool,
}

impl EndShare {
    fn tokens(&self) -> Vec<i64> {
        self.keep_machine_tokens.as_deref().unwrap_or("").split(',').filter_map(|s| s.trim().parse().ok()).collect()
    }
}

/// `UnshareTunnelView` + `unshare_tunnel`：被分享者可自行「離開」。
#[utoipa::path(delete, path = "/tunnels/unshare/{id}/{uid}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("uid" = i64, Path, description = "User id; your own id leaves the share"), EndShare, Asked), responses((status = 200, body = super::schemas::Unshared), (status = 400, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed (with `seen`: the list is no longer that one, and nothing was done; the body is `AccessChanges`), or: Without the share a group would give them more: back_to_group (say `back_to_group=true` to do it anyway) or, when it is your own, leave_gives_more; cannot_keep: a tunnel token in `keep_machine_tokens` would end all the same", body = super::schemas::ErrorBody)))]
async fn unshare(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, uid)): Path<(i64, i64)>, Query(q): Query<EndShare>) -> ApiResult<Json<Value>> {
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found or access denied"))?;
    let is_self = me.id == uid;
    if !is_self && !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::bad_request("You do not have permission to manage sharing for this tunnel"));
    }
    own_share(&state, &t, uid, "Sharing not found", is_self).await?;
    let ask = Ask { asked, back_to_group: q.back_to_group, keep_tokens: q.tokens(), ..Ask::new(actor, vec![Change::End { tunnel: t.id, person: uid }]) };
    let (done, keys) = end(&state, &me, &t, uid, ask).await?;
    // 還在某個分享給這條通道的群組裡：說出來，免得以為已經拿掉了。/ Still in a group the tunnel is shared with: said, so it isn't mistaken for gone.
    let groups = db::group_shares::covering(&state.db, t.id, uid).await?;
    let now_through = access_change::fallback(&done.before, &done.after, t.id, uid);
    Ok(Json(json!({ "message": "Tunnel unshared successfully", "now_through": now_through, "still_via_groups": groups, "machine_tokens_revoked": done.tokens_revoked, "device_keys_removed": keys })))
}

/// 這次之後看不到這條通道的人，放上裝置的金鑰有幾把（`listed` 是改之前讀的清單）：跟著存取一起拿掉了，再分享一次不會回來。
/// How many of the keys listed for the device (`listed`, read before the change) belong to people who no longer see the tunnel: they went with the access, and sharing again doesn't bring them back.
fn keys_gone(listed: &[db::device_keys::Entry], done: &Done, tunnel: i64) -> usize {
    let gone = |person: i64| done.before.rows.contains_key(&(tunnel, person)) && !done.after.rows.contains_key(&(tunnel, person));
    listed.iter().filter(|e| gone(e.user_id)).map(|e| e.user_key_id).collect::<BTreeSet<_>>().len()
}

/// `UpdateSharingPermissionView` + `update_sharing_permission`
#[utoipa::path(patch, path = "/tunnels/update-permission/{id}/{uid}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("uid" = i64, Path, description = "User id"), Asked), request_body = super::schemas::PermissionUpdateRequest, responses((status = 200, body = super::schemas::PermissionUpdated), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = "step_up_required / step_up_refused: a higher level needs a confirmation", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed (with `seen`: the list is no longer that one, and nothing was done; the body is `AccessChanges`), or: cannot_keep: a tunnel token in `keep_machine_tokens` would end all the same", body = super::schemas::ErrorBody)))]
async fn update_permission(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, uid)): Path<(i64, i64)>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let raw = json_str(&body, "permission_type").filter(|s| !s.is_empty()).ok_or_else(|| ApiError::bad_request("permission_type is required"))?;
    let perm = Permission::parse(&raw).ok_or_else(|| invalid_permission(&raw))?;
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found or access denied"))?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::bad_request("You do not have permission to manage sharing for this tunnel"));
    }
    own_share(&state, &t, uid, "Sharing not found", false).await?;
    let done = edit_share(&state, (actor, asked), (t.id, uid), Edits { level: Some(perm), keep_tokens: kept_tokens(&body), ..Edits::default() }).await?;
    let old = done.before.rows.get(&(t.id, uid)).map(|row| row.level_now().as_str());
    let target_name = done.before.name(uid);
    let display = perm.display();
    state.hub.notify_user(
        uid,
        &json!({
            "action": "TUNNEL-PERMISSION-UPDATED",
            "details": format!("Your permission for tunnel \"{}\" has been updated to \"{}\" by {}", t.host_friendly_name, display, me.username),
            "tunnel_id": t.id,
            "updated_by": me.username,
            "old_permission": old,
            "new_permission": perm.as_str(),
        }),
    );
    if t.user_id != me.id {
        state.hub.notify_user(
            t.user_id,
            &json!({
                "action": "TUNNEL-PERMISSION-UPDATED",
                "details": format!("{} updated permission for your tunnel \"{}\" to \"{}\" for {}", me.username, t.host_friendly_name, display, target_name),
                "tunnel_id": t.id,
                "updated_for": target_name,
                "old_permission": old,
                "new_permission": perm.as_str(),
            }),
        );
    }
    state.hub.notify_user(me.id, &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "tunnel_id": t.id }));
    Ok(Json(json!({ "message": "Sharing permission updated successfully", "permission_type": perm.as_str(), "machine_tokens_revoked": done.tokens_revoked })))
}

/// 一次改完一個人的分享：權限、帳號、期限，只改有給的。/ Change someone's share in one go: level, accounts and end; what is left out stays.
#[utoipa::path(patch, path = "/tunnels/share/{id}/{uid}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("uid" = i64, Path, description = "User id"), Asked), request_body = super::schemas::ShareEdit, responses((status = 200, body = super::schemas::ShareEdited), (status = 400, description = "Nothing to change, a wrong value, or via_group: a group gives them this access", body = super::schemas::ErrorBody), (status = 403, description = "Needs ADMIN / owner, or a confirmation (step_up_required / step_up_refused)", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed (with `seen`: the list is no longer that one, and nothing was done; the body is `AccessChanges`), or: cannot_keep: a tunnel token in `keep_machine_tokens` would end all the same", body = super::schemas::ErrorBody)))]
async fn update_share(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, uid)): Path<(i64, i64)>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to manage sharing for this tunnel"));
    }
    own_share(&state, &t, uid, "Sharing not found", false).await?;
    let edits = Edits { level: requested_level(&body)?, accounts: id_list(&body)?, expires_at: requested_expiry(&body)?, keep_tokens: kept_tokens(&body) };
    if edits.level.is_none() && edits.accounts.is_none() && edits.expires_at.is_none() {
        return Err(ApiError::bad_request("Nothing to change."));
    }
    let done = change(&state, &me, &t, uid, edits.ask((actor, asked), (t.id, uid))).await?;
    // 改完之後的樣子，寫法跟名單（`shared-users`）一樣。/ What it is now, written the way the list (`shared-users`) does.
    let now = done.after.rows.get(&(t.id, uid)).zip(done.after.tunnels.get(&t.id));
    let raise = now.and_then(|(row, _)| Some((row, row.raise.as_ref()?)));
    let accounts = now.iter().flat_map(|(row, t)| {
        let named = row.accounts.iter().filter_map(|(id, until)| Some((id, &t.accounts.get(id)?.name, until)));
        named.map(|(id, name, until)| json!({ "id": id, "username": name, "until": until.as_deref().map(crate::util::db_to_iso_utc_z) }))
    });
    Ok(Json(json!({
        "message": "Share updated",
        "permission_type": now.map(|(row, _)| row.level_now().as_str()),
        "base_permission": raise.map(|(row, _)| row.level.as_str()),
        "permission_until": raise.map(|(_, raise)| crate::util::db_to_iso_utc_z(&raise.until)),
        "allowed_target_usernames": accounts.collect::<Vec<_>>(),
        "expires_at": now.and_then(|(row, _)| row.expires_at.as_deref()).map(crate::util::db_to_iso_utc_z),
        "machine_tokens_revoked": done.tokens_revoked,
    })))
}

/// `ListSharedUsersView`：有任何存取權的人都能看分享名單。
#[utoipa::path(get, path = "/tunnels/shared-users/{id}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::SharedUsers), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn shared_users(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if permissions::effective_for(&state.db, me.id, &t).await?.is_none() {
        return Err(ApiError::forbidden("You do not have permission to view sharing for this tunnel"));
    }
    let mut users = Vec::new();
    let via = db::group_shares::row_groups(&state.db, t.id).await?;
    // 管理者才看得到每個人建的通道 token（取消分享 / 降級時要決定留哪些）。/ Managers see each person's tunnel tokens.
    let manager = permissions::check_share_access(&state.db, me.id, &t).await?;
    // 取消分享之前、期限到之前就看得到：之後群組會給什麼。/ To be seen before a share is stopped or ends: what the groups give after it.
    let now = if manager { Some(access_change::what_if(&state, &Scope::tunnel(t.id), &[]).await?.0) } else { None };
    // 要在讀名單之前算：中間有人改了，名單比識別碼新，跟先問的回答就對不起來，不會被當成同一份。
    // Before the list is read: with a change in between, the list is newer than its mark, which then doesn't match the answer to asking first; it is never taken for the same.
    let mark = match &now {
        Some(now) => access_change::marks(&state, now, [t.id]).await?.remove(&t.id),
        None => None,
    };
    let mut ahead = now.as_ref().map(|now| access_change::outlook(now, t.id)).unwrap_or_default();
    for s in db::sharing::for_tunnel(&state.db, t.id).await? {
        let then = ahead.remove(&s.shared_with_id);
        let allowed = db::sharing::allowed_usernames(&state.db, s.id).await?;
        let ends = db::access_requests::username_ends(&state.db, s.id).await?;
        // 暫時提升（存取申請）：期滿還沒被收回的那幾秒就當作已經回去了。/ A raise past its end already counts as reverted.
        let raise = s.base_permission.as_deref().zip(s.permission_until.as_deref()).filter(|(_, until)| *until > crate::util::now_db().as_str());
        let tokens = if manager { super::machine_tokens::made_by(&state, &t, s.shared_with_id).await? } else { vec![] };
        users.push(json!({
            "machine_tokens": tokens.iter().map(|k| json!({ "id": k.id, "name": k.name, "prefix": k.prefix })).collect::<Vec<_>>(),
            "id": s.shared_with_id,
            "username": s.username,
            "email": s.email,
            // 帳號被停用了嗎：分享還在，但他登不進來——名單上要看得出來。/ Disabled account: the share stays but they cannot sign in — the list shows it.
            "is_active": s.is_active,
            "permission_type": if s.base_permission.is_some() && raise.is_none() { s.base_permission.clone().unwrap_or_default() } else { s.permission_type.clone() },
            "shared_at": db_to_iso_utc_offset(&s.shared_at),
            // 管理者看到的是算過的：經由群組的，建群組的人不再管這條通道時就沒有了，不是等群組的期限。/ What a manager sees is worked out: what comes through a group is over once whoever made the group no longer manages the tunnel, whatever end the group's share has.
            "expires_at": then.as_ref().map_or(s.expires_at.as_deref(), |then| then.ends.as_deref()).map(crate::util::db_to_iso_utc_z),
            "permission_until": raise.map(|(_, until)| crate::util::db_to_iso_utc_z(until)),
            "base_permission": raise.map(|(base, _)| base),
            "allowed_target_usernames": allowed.iter().map(|(id, u)| json!({ "id": id, "username": u, "until": ends.get(id).map(|e| crate::util::db_to_iso_utc_z(e)) })).collect::<Vec<_>>(),
            // 經由哪個群組（null = 直接分享給他）。/ Which group it comes through (null = shared with them directly).
            "via_group": via.get(&s.id).map(|(gs, g, name)| json!({ "group_share_id": gs, "group_id": g, "name": name })),
            "without_own": now.as_ref().and_then(|now| access_change::without_own(now, t.id, s.shared_with_id)),
            "after_end": then.and_then(|then| then.after),
            // 誰分享給對方的；經由群組的，看那個群組的分享。/ Who shared it with them; for one through a group, that group's share says it.
            "shared_by": s.shared_by.as_ref().filter(|_| manager && s.group_share_id.is_none()),
        }));
    }
    // 通道是誰的：名單上沒有擁有者，但管理者得知道哪個名字不能分享。/ Whose tunnel it is: the owner is not in the list, and whoever manages it has to know which name can't be shared with.
    let owner = db::users::person_by_id(&state.db, t.user_id).await?.map(|u| json!({ "id": u.id, "username": u.username }));
    Ok(Json(json!({ "owner": owner, "users": users, "state": mark })))
}

/// `ListAvailableUsersView`
#[utoipa::path(get, path = "/tunnels/available-users/{id}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "Users the tunnel is not shared with yet", body = super::schemas::AvailableUsers), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn available_users(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to manage sharing for this tunnel"));
    }
    let mut exclude = db::sharing::sharee_ids(&state.db, t.id).await?;
    exclude.push(me.id);
    exclude.push(t.user_id);
    let users = db::users::all_except(&state.db, &exclude).await?;
    Ok(Json(json!({
        "users": users.iter().map(|(id, u, e, active)| json!({ "id": id, "username": u, "email": e, "is_active": active })).collect::<Vec<_>>()
    })))
}

/// `UpdateAllowedUsernamesView`：整組取代。
#[utoipa::path(patch, path = "/tunnels/share/{id}/{uid}/allowed-usernames", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("uid" = i64, Path, description = "User id"), Asked), request_body = super::schemas::AllowedUsernamesRequest, responses((status = 200, body = super::schemas::Message), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: what it would change is no longer the list that `seen` stands for; nothing was done", body = super::schemas::AccessChanges)))]
async fn update_allowed_usernames(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, uid)): Path<(i64, i64)>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to manage this tunnel"));
    }
    own_share(&state, &t, uid, "Sharing record not found", false).await?;
    let accounts = match body.get("allowed_target_username_ids") {
        list @ (None | Some(Value::Array(_))) => account_ids(list),
        Some(_) => return Err(ApiError::bad_request("allowed_target_username_ids must be a list")),
    };
    edit_share(&state, (actor, asked), (t.id, uid), Edits { accounts: Some(accounts), ..Edits::default() }).await?;
    state.hub.notify_users(
        [me.id, uid],
        &json!({ "action": "TUNNEL-USERNAMES-UPDATED", "details": "Allowed target usernames updated", "tunnel_id": t.id }),
    );
    Ok(Json(json!({ "message": "Allowed usernames updated" })))
}

/// 改分享的期限（延長、改日期或改成一直有效）：ADMIN / owner。/ Change when a share ends (ADMIN / owner).
#[utoipa::path(patch, path = "/tunnels/share/{id}/{uid}/expiry", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("uid" = i64, Path, description = "User id"), Asked), request_body = super::schemas::ShareExpiryRequest, responses((status = 200, body = super::schemas::ShareExpiryRequest), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: what it would change is no longer the list that `seen` stands for; nothing was done", body = super::schemas::AccessChanges)))]
async fn update_expiry(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, uid)): Path<(i64, i64)>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to manage sharing for this tunnel"));
    }
    own_share(&state, &t, uid, "Sharing not found", false).await?;
    let Some(expires) = requested_expiry(&body)? else {
        return Err(ApiError::field("expires_at", "expires_at is required (null = no end)."));
    };
    edit_share(&state, (actor, asked), (t.id, uid), Edits { expires_at: Some(expires.clone()), ..Edits::default() }).await?;
    let iso = expires.as_deref().map(crate::util::db_to_iso_utc_z);
    let name = &t.host_friendly_name;
    let details = match expires.as_deref().and_then(crate::util::parse_db_datetime) {
        Some(at) => format!("Your access to tunnel \"{name}\" now ends {} UTC", at.format("%Y-%m-%d %H:%M")),
        None => format!("Your access to tunnel \"{name}\" no longer has an end date"),
    };
    state.hub.notify_user(uid, &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "details": details, "tunnel_id": t.id, "expires_at": iso }));
    Ok(Json(json!({ "expires_at": iso })))
}

// ---------------------------------------------------------------- shared with a user group

/// 有給才算；不是清單就擋下來。/ None when it is left out; anything but a list is refused.
fn id_list(body: &Value) -> ApiResult<Option<BTreeSet<i64>>> {
    match body.get("allowed_target_username_ids") {
        None | Some(Value::Null) => Ok(None),
        list @ Some(Value::Array(_)) => Ok(Some(account_ids(list))),
        Some(_) => Err(ApiError::bad_request("allowed_target_username_ids must be a list")),
    }
}

/// 這條通道分享給哪些群組；能管分享的人另外拿到成員名稱與自己能選的群組（自己的個人群組 + 每個管理員維護的群組）。
/// 角色永遠不出現（`sharing_group` 找不到它）。`kind`：`org` = 管理員維護的群組、`personal` = 個人群組。
/// The groups a tunnel is shared with; those who manage sharing also get member names and the groups they may pick
/// (their own personal groups + every admin-kept group). Roles never appear (`sharing_group` doesn't find them).
/// `kind`: `org` = an admin-kept group, `personal` = a personal group.
async fn group_shares_json(state: &AppState, t: &Tunnel, me: i64, can_manage: bool) -> ApiResult<Value> {
    let rows = db::sharing::for_tunnel(&state.db, t.id).await?;
    let now = access_change::what_if(state, &Scope::tunnel(t.id), &[]).await?.0;
    let active = now.active_shares();
    let synced = db::group_shares::synced_groups(&state.db).await?;
    // 停用的帳號：成員名單上標出來（分享還在，但他們登不進來）。/ Disabled accounts, marked in member lists.
    let inactive = db::users::inactive_ids(&state.db).await?;
    let mut shares = Vec::new();
    let mut shared = std::collections::HashSet::new();
    for g in db::group_shares::for_tunnel(&state.db, t.id).await? {
        shared.insert(g.group_id);
        let Some(group) = db::features::sharing_group(&state.db, g.group_id).await? else { continue };
        let members = db::group_shares::member_names(&state.db, g.group_id).await?;
        let through = rows.iter().filter(|r| r.group_share_id == Some(g.id)).count();
        let direct = members.iter().filter(|(uid, _)| rows.iter().any(|r| r.shared_with_id == *uid && r.group_share_id.is_none())).count();
        // 經由另一個群組分享拿到的成員（那一筆給的權限比較高或比較早）。/ Members holding it through another group share.
        let elsewhere = members.iter().filter(|(uid, _)| rows.iter().any(|r| r.shared_with_id == *uid && r.group_share_id.is_some_and(|x| x != g.id))).count();
        let by = match g.shared_by_id {
            Some(id) => db::users::by_id(&state.db, id).await?.map(|u| u.username),
            None => None,
        };
        let owner = match group.owner_id {
            Some(id) => db::users::by_id(&state.db, id).await?.map(|u| u.username),
            None => None,
        };
        shares.push(json!({
            "id": g.id,
            "group_id": g.group_id,
            "name": group.label(),
            "kind": group.kind(),
            "owner": owner,
            "mine": group.owner_id == Some(me),
            "active": active.contains(&g.id),
            "synced": synced.contains(&g.group_id),
            "members": members.len(),
            "member_names": if can_manage { json!(members.iter().map(|(_, n)| n).collect::<Vec<_>>()) } else { Value::Null },
            "member_disabled": if can_manage { json!(members.iter().filter(|(uid, _)| inactive.contains(uid)).map(|(_, n)| n).collect::<Vec<_>>()) } else { Value::Null },
            "through": through,
            "direct": direct,
            "elsewhere": elsewhere,
            "owner_in": members.iter().any(|(uid, _)| *uid == t.user_id),
            "permission_type": g.permission_type,
            "expires_at": g.expires_at.as_deref().map(crate::util::db_to_iso_utc_z),
            "shared_by": by,
            "created_at": crate::util::db_to_iso_utc_z(&g.created_at),
            "allowed_target_usernames": db::group_shares::usernames(&state.db, g.id).await?.into_iter().map(|(id, u)| json!({ "id": id, "username": u, "until": null })).collect::<Vec<_>>(),
        }));
    }
    let choices: Vec<Value> = if can_manage {
        let own = now.own_group_counts(t.id, me);
        db::group_shares::share_choices(&state.db, me, t.id)
            .await?
            .into_iter()
            .map(|(id, n, c, kind, direct)| json!({ "id": id, "name": n, "members": c, "kind": kind, "synced": synced.contains(&id), "shared": shared.contains(&id), "active": own || kind != "personal", "direct": direct }))
            .collect()
    } else {
        vec![]
    };
    Ok(json!({ "can_manage": can_manage, "shares": shares, "groups": choices }))
}

async fn group_share_of(state: &AppState, t: &Tunnel, gsid: i64) -> ApiResult<db::group_shares::GroupShare> {
    db::group_shares::get(&state.db, gsid).await?.filter(|g| g.tunnel_id == t.id).ok_or_else(|| ApiError::not_found("Group share not found"))
}

/// 分享給使用者群組的清單（看得到這條通道的人都能看）。/ The tunnel's group shares (anyone who can see the tunnel).
#[utoipa::path(get, path = "/api/reverse/server/{id}/group-shares", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::GroupShares), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn list_group_shares(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if permissions::effective_for(&state.db, me.id, &t).await?.is_none() {
        return Err(ApiError::forbidden("You do not have permission to view sharing for this tunnel"));
    }
    let can_manage = permissions::check_share_access(&state.db, me.id, &t).await?;
    Ok(Json(group_shares_json(&state, &t, me.id, can_manage).await?))
}

/// 分享給一個使用者群組：成員各自拿到一筆分享，之後跟著群組成員增減（owner / ADMIN）。
/// Share with a user group: each member gets a share, which follows the group's members from then on (owner / ADMIN).
#[utoipa::path(post, path = "/api/reverse/server/{id}/group-shares", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), Asked), request_body = super::schemas::GroupShareRequest, responses((status = 201, body = super::schemas::GroupShares), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: what it would change is no longer the list that `seen` stands for; nothing was done", body = super::schemas::AccessChanges)))]
async fn create_group_share(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to share this tunnel"));
    }
    let group_id = json_i64(&body, "group_id").ok_or_else(|| ApiError::field("group_id", "Pick a user group."))?;
    // 只能選自己的個人群組或管理員維護的群組；角色、別人的個人群組一律當作不存在。
    // Only your own personal groups or admin-kept groups; roles and others' personal groups don't exist here.
    let group = db::features::sharing_group(&state.db, group_id).await?.filter(|g| g.shareable_by(me.id)).ok_or_else(|| ApiError::not_found("Group not found"))?;
    if db::group_shares::by_tunnel_group(&state.db, t.id, group.id).await?.is_some() {
        return Err(ApiError::field("group_id", "This tunnel is already shared with that group."));
    }
    let raw = json_str(&body, "permission_type").unwrap_or_else(|| "view".to_string());
    let perm = Permission::parse(&raw).ok_or_else(|| invalid_permission(&raw))?;
    let expires_at = requested_expiry(&body)?.flatten();
    let accounts = id_list(&body)?.unwrap_or_default();
    let share = Change::GroupShare { tunnel: t.id, group: group.id, by: me.id, level: perm, accounts, expires_at };
    give_group(&state, &me, &t, &group, Ask { asked, ..Ask::new(actor, vec![share]) }).await?;
    Ok((StatusCode::CREATED, Json(group_shares_json(&state, &t, me.id, true).await?)))
}

/// 改群組分享的權限、帳號或期限；成員的分享跟著改（owner / ADMIN）。/ Change a group share; members' shares follow.
#[utoipa::path(patch, path = "/api/reverse/server/{id}/group-shares/{gsid}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("gsid" = i64, Path, description = "Group share id"), Asked), request_body = super::schemas::GroupShareRequest, responses((status = 200, body = super::schemas::GroupShares), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: what it would change is no longer the list that `seen` stands for; nothing was done", body = super::schemas::AccessChanges)))]
async fn update_group_share(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, gsid)): Path<(i64, i64)>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to manage sharing for this tunnel"));
    }
    let g = group_share_of(&state, &t, gsid).await?;
    let edit = Change::EditGroupShare { share: g.id, level: requested_level(&body)?, accounts: id_list(&body)?, expires_at: requested_expiry(&body)? };
    change_group(&state, &me, &t, Ask { asked, ..Ask::new(actor, vec![edit]) }).await?;
    // 改完之後重新看一次：經由這個群組拿到 ADMIN 的人可能剛把自己降下來（成員名單只給還能管分享的人）。
    // Look again after the change: someone holding ADMIN through this group may just have lowered it (member names are for managers only).
    let still = permissions::check_share_access(&state.db, me.id, &t).await?;
    Ok(Json(group_shares_json(&state, &t, me.id, still).await?))
}

/// 不再分享給這個群組：經由它拿到的人都結束（直接分享的人不受影響；owner / ADMIN）。
/// Stop sharing with the group: everyone holding access through it loses it (direct shares stay; owner / ADMIN).
#[utoipa::path(delete, path = "/api/reverse/server/{id}/group-shares/{gsid}", tag = "Tunnel Sharing", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id"), ("gsid" = i64, Path, description = "Group share id"), Asked), responses((status = 200, body = super::schemas::GroupUnshared), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: what it would change is no longer the list that `seen` stands for; nothing was done", body = super::schemas::AccessChanges)))]
async fn delete_group_share(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path((id, gsid)): Path<(i64, i64)>) -> ApiResult<Json<Value>> {
    let t = tunnel_or_404(&state, id).await?;
    if !permissions::check_share_access(&state.db, me.id, &t).await? {
        return Err(ApiError::forbidden("You do not have permission to manage sharing for this tunnel"));
    }
    let g = group_share_of(&state, &t, gsid).await?;
    let (_, keys) = end_group(&state, &me, &t, Ask { asked, ..Ask::new(actor, vec![Change::EndGroupShare { share: g.id }]) }).await?;
    // 刪的人自己可能也是經由這個群組拿到的（ADMIN）：那就看不到了。/ The deleter may have held it through this group.
    let can_manage = permissions::check_share_access(&state.db, me.id, &t).await?;
    let mut left = group_shares_json(&state, &t, me.id, can_manage).await?;
    left.put("device_keys_removed", json!(keys));
    Ok(Json(left))
}

/// 通知裡的群組種類。/ The group's kind in a notice.
fn group_noun(g: &Group) -> &'static str {
    if g.is_personal() {
        "personal group"
    } else {
        "group"
    }
}
