//! 個人群組（`/api/user/groups*`）：任何人都能自己建一群人，一次把通道分享給他們。只有建立的人看得到、改得到；
//! 只用在分享 —— 功能權限永遠不看它（那是管理員的角色，見 `api::access`）。每個處理函式只碰 `owner_id = 我` 的列，
//! 角色與管理員維護的群組一律 404。
//! - `GET /api/user/groups` → `{groups, member_of, can_share, users, limit, max_members}`（`users` = 能加進來的人：
//!   其他還在用的帳號；`member_of` = 我所在的群組：別人的個人群組與管理員維護的群組，角色永遠不列。誰都能讀，沒有「分享通道」功能的人也要能看到、退出自己所在的群組）
//! - `POST /api/user/groups`、`PATCH/DELETE /api/user/groups/{id}` → 同上（建立多一個 `created_id`）
//! - `POST /api/user/groups/{id}/preview` `{members}` | `{delete: true}` → 誰會多了 / 少了哪些通道
//! - `DELETE /api/user/groups/{id}/membership` → 退出別人的個人群組（任何人都能把你加進去，所以你一定能自己退出）
//!
//! 能加誰：至少管得到一條通道分享的人（擁有者或 ADMIN），而且管理員沒關掉他的「分享通道」，才拿得到帳號清單、放得了成員 —— 跟「可分享的人」名單
//! 同一道門檻（[`cannot_add`]）；不然誰都能用成員 id 試出有哪些帳號。改名、把人拿掉、刪掉永遠可以。
//! Who may add people: whoever manages sharing on at least one tunnel and has "Share tunnels" on, which is the available-users bar ([`cannot_add`]), and only they get the
//! account list; otherwise anyone could probe member ids to list accounts. Renaming, taking people out and deleting always work.
//!
//! 分享給個人群組的通道跟著它的成員走，但只在群組主人還管得到那條通道時算（見 `crate::group_shares`）。
//! 別人的群組一律 404。
//!
//! Personal groups: anyone may make a group of people to share tunnels with at once. Only its maker sees and edits it;
//! it is used only for sharing — feature permissions never read it (those are the admins' roles, see `api::access`).
//! Every handler touches only rows with `owner_id = me`; roles and admin-kept groups are a 404. Tunnels shared with one follow its members while its owner still manages the tunnel (see
//! `crate::group_shares`). Someone else's group is a 404.

use crate::util::JsonAt;
use std::collections::{BTreeSet, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::AppJson;
use crate::access_change::{self, Acting, Ask, Asked, Change, MemberEdit};
use crate::auth::AuthUser;
use crate::db::{self, access_world::Scope, users::User};
use crate::error::{ApiError, ApiResult};
use crate::features::Feature;
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(update, remove))
        .routes(routes!(preview))
        .routes(routes!(members))
        .routes(routes!(leave))
}

/// 一個人最多幾個個人群組。/ Personal groups per person.
pub const MAX_GROUPS: usize = 50;
/// 一個個人群組最多幾個人。/ Members per personal group.
pub const MAX_MEMBERS: usize = 200;

async fn list_json(state: &AppState, me: &User) -> ApiResult<Value> {
    let can_share = cannot_add(state, me).await?.is_none();
    let groups = db::features::personal_groups(&state.db, me.id).await?;
    let ids: Vec<i64> = groups.iter().map(|g| g.id).collect();
    let active = access_change::active_shares(state, &Scope { groups: ids.iter().copied().collect(), ..Scope::default() }).await?;
    let mut shares: HashMap<i64, Vec<Value>> = HashMap::new();
    let mut sees: HashMap<i64, bool> = HashMap::new();
    for (id, g, tunnel_id, tunnel_name, _owner, perm, _expires, _through) in db::group_shares::shares_of_groups(&state.db, &ids).await? {
        // 已經看不到的通道（分享暫停中）不說名字。/ No name for a tunnel I can no longer see (the share is paused).
        let visible = match sees.get(&tunnel_id) {
            Some(v) => *v,
            None => {
                let v = match db::tunnels::by_id(&state.db, tunnel_id).await? {
                    Some(t) => crate::permissions::effective_for(&state.db, me.id, &t).await?.is_some(),
                    None => false,
                };
                sees.insert(tunnel_id, v);
                v
            }
        };
        shares.entry(g).or_default().push(json!({
            "id": id,
            "tunnel_id": tunnel_id,
            "tunnel_name": if visible { Some(tunnel_name) } else { None },
            "permission_type": perm,
            "active": active.contains(&id),
        }));
    }
    let users = db::users::all_ordered(&state.db).await?;
    let by_id: HashMap<i64, &User> = users.iter().map(|u| (u.id, u)).collect();
    let mut out = Vec::new();
    for g in &groups {
        let members = db::features::members_of(&state.db, g.id).await?;
        let mut member_names: Vec<&str> = members.iter().filter_map(|u| by_id.get(u).map(|u| u.username.as_str())).collect();
        member_names.sort_by_key(|n| n.to_lowercase());
        // 成員本人（含停用的）：`users` 只列還能加的人，編輯時停用的成員要靠這裡才有名字。
        // The members themselves (disabled ones too): `users` lists only who can be added, so the editor names
        // disabled members from this.
        let member_people: Vec<Value> = members
            .iter()
            .filter_map(|u| by_id.get(u))
            .map(|u| json!({ "id": u.id, "username": u.username, "email": u.email, "is_active": u.is_active }))
            .collect();
        out.push(json!({
            "id": g.id,
            "name": g.label(),
            "description": g.description,
            "members": members,
            "member_names": member_names,
            "member_people": member_people,
            "shares": shares.remove(&g.id).unwrap_or_default(),
            "created_at": crate::util::db_to_iso_utc_z(&g.created_at),
        }));
    }
    let member_of = member_of_json(state, me).await?;
    let pickable: Vec<Value> = if can_share {
        users.iter().filter(|u| u.is_active && u.id != me.id).map(|u| json!({ "id": u.id, "username": u.username, "email": u.email, "is_active": u.is_active })).collect()
    } else {
        vec![]
    };
    Ok(json!({
        "groups": out,
        "member_of": member_of,
        "can_share": can_share,
        "users": pickable,
        "limit": MAX_GROUPS,
        "max_members": MAX_MEMBERS,
    }))
}

/// 我所在的群組，每個附上分享給它、我看得到的通道（`through` = 我是經由它拿到的）。
/// The groups I'm in, each with the tunnels shared with it that I can see (`through` = I hold it through this group).
async fn member_of_json(state: &AppState, me: &User) -> ApiResult<Vec<Value>> {
    let groups = db::group_shares::member_of(&state.db, me.id).await?;
    let synced = db::group_shares::synced_groups(&state.db).await?;
    let ids: Vec<i64> = groups.iter().map(|g| g.id).collect();
    let mut tunnels: HashMap<i64, Vec<Value>> = HashMap::new();
    for (share_id, g, tunnel_id, tunnel_name, _owner, perm, _expires, _through) in db::group_shares::shares_of_groups(&state.db, &ids).await? {
        let Some(t) = db::tunnels::by_id(&state.db, tunnel_id).await? else { continue };
        if crate::permissions::effective_for(&state.db, me.id, &t).await?.is_none() {
            continue;
        }
        tunnels.entry(g).or_default().push(json!({
            "id": tunnel_id,
            "name": tunnel_name,
            "permission_type": perm,
            "through": db::sharing::get(&state.db, tunnel_id, me.id).await?.and_then(|s| s.group_share_id) == Some(share_id),
        }));
    }
    let mut out = Vec::new();
    for g in &groups {
        let owner = match g.owner_id {
            Some(o) => db::users::by_id(&state.db, o).await?.map(|u| u.username),
            None => None,
        };
        out.push(json!({
            "id": g.id,
            "name": g.label(),
            "description": g.description,
            "kind": g.kind(),
            "owner": owner,
            "synced": synced.contains(&g.id),
            "tunnels": tunnels.remove(&g.id).unwrap_or_default(),
        }));
    }
    Ok(out)
}

/// `members`：其他還在用的帳號（不能放自己：自己分享出去的不會回到自己身上）。`current` = 群組現在的成員：
/// 已經在裡面的停用帳號可以留著（不然群組裡有人被停用，整份名單就送不出去）。
/// `members`: other active accounts (not yourself: what you share never comes back to you). `current` = the group's
/// members now: a disabled account already in it may stay (else one disabled member blocks every full list).
async fn parse_members(state: &AppState, me: &User, body: &Value, current: &[i64]) -> ApiResult<Option<Vec<i64>>> {
    let Some(v) = body.get("members") else { return Ok(None) };
    let Some(arr) = v.as_array() else { return Err(ApiError::field("members", "Must be a list of user ids.")) };
    let mut ids: Vec<i64> = Vec::new();
    for x in arr {
        let Some(id) = x.as_i64() else { return Err(ApiError::field("members", "Must be a list of user ids.")) };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.len() > MAX_MEMBERS {
        return Err(ApiError::field("members", format!("At most {MAX_MEMBERS} people in a group.")));
    }
    if ids.contains(&me.id) {
        return Err(ApiError::field("members", "You don't need to be in your own group."));
    }
    may_come(state, me, &ids, current, "members").await?;
    ids.sort_unstable();
    Ok(Some(ids))
}

/// 為什麼不能把人放進群組。/ Why somebody can't put people into a group.
pub(crate) enum CannotAdd {
    /// 管理員關掉了「分享通道」。/ An administrator turned "Share tunnels" off for them.
    SharingOff,
    /// 沒有管得到的通道可以分享。/ They manage no tunnel to share.
    NoTunnel,
}

impl From<CannotAdd> for ApiError {
    fn from(why: CannotAdd) -> Self {
        match why {
            CannotAdd::SharingOff => crate::features::disabled_error(Feature::TunnelsShare),
            CannotAdd::NoTunnel => ApiError::new(StatusCode::FORBIDDEN, json!({ "error": "Add people once you own or administer a tunnel to share.", "code": "no_tunnels" })),
        }
    }
}

/// 這個人現在能不能把人放進自己的群組；None = 能。清單、存檔和 MCP 問的都是這一個。/ Whether this person can put people into their groups now; None = they can. The list, a save and MCP all ask this.
pub(crate) async fn cannot_add(state: &AppState, me: &User) -> sqlx::Result<Option<CannotAdd>> {
    if !state.features.allowed(me, Feature::TunnelsShare).await? {
        return Ok(Some(CannotAdd::SharingOff));
    }
    Ok((!db::group_shares::manages_any(&state.db, me.id).await?).then_some(CannotAdd::NoTunnel))
}

/// `wanted` 裡還不在群組的人進得來嗎；`field` = 錯誤記在哪一欄。先問這個人能不能加人，才看有沒有這些帳號：不能加人的人，不管編號對不對都聽到一樣的話。
/// Whether those of `wanted` who aren't in the group yet may come in; `field` is where the error goes. Whether this person may add anybody is asked before whether those accounts
/// exist: somebody who may not hears the same whichever numbers they send.
async fn may_come(state: &AppState, me: &User, wanted: &[i64], current: &[i64], field: &str) -> ApiResult<()> {
    let new: Vec<i64> = wanted.iter().copied().filter(|id| !current.contains(id)).collect();
    if new.is_empty() {
        return Ok(());
    }
    if let Some(why) = cannot_add(state, me).await? {
        return Err(why.into());
    }
    let active: HashSet<i64> = db::users::all_ordered(&state.db).await?.iter().filter(|u| u.is_active).map(|u| u.id).collect();
    match new.iter().find(|id| !active.contains(id)) {
        Some(bad) => Err(ApiError::field(field, format!("User {bad} does not exist or is disabled."))),
        None => Ok(()),
    }
}

/// 改完之後放不放得下：先拿掉再加（跟 [`MemberEdit::Delta`] 一樣），一個人只算一次。/ Whether it holds everybody afterwards: taken out first, then added (as [`MemberEdit::Delta`] does), each of them counted once.
pub(crate) fn fits(current: &[i64], add: &[i64], remove: &[i64]) -> bool {
    let then: BTreeSet<&i64> = current.iter().filter(|m| !remove.contains(m)).chain(add).collect();
    then.len() <= MAX_MEMBERS
}

async fn mine(state: &AppState, me: &User, id: i64) -> ApiResult<db::features::Group> {
    db::features::personal_group(&state.db, me.id, id).await?.ok_or_else(|| ApiError::not_found("Group not found."))
}

#[utoipa::path(get, path = "/api/user/groups", tag = "Personal Groups", security(("bearer" = [])), responses((status = 200, body = super::schemas::PersonalGroups)))]
async fn list(State(state): State<AppState>, AuthUser(me): AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(list_json(&state, &me).await?))
}

#[utoipa::path(post, path = "/api/user/groups", tag = "Personal Groups", security(("bearer" = [])), params(Asked), request_body = super::schemas::PersonalGroupWrite, responses((status = 201, description = "The list, plus `created_id`", body = super::schemas::PersonalGroups), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = super::schemas::NOBODY_ADDED, body = super::schemas::ErrorBody), (status = 409, description = "share_changed: `seen` is not the mark of an empty list, and a new group changes nobody's access; nothing was done", body = super::schemas::AccessChanges)))]
async fn create(State(state): State<AppState>, Acting(me, _, asked): Acting, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let name = super::access::parse_name(&body)?.ok_or_else(|| ApiError::field("name", "This field is required."))?;
    let description = super::access::parse_description(&body)?.unwrap_or_default();
    let members = parse_members(&state, &me, &body, &[]).await?.unwrap_or_default();
    if db::features::personal_groups(&state.db, me.id).await?.len() >= MAX_GROUPS {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": format!("At most {MAX_GROUPS} personal groups."), "code": "limit" })));
    }
    if db::features::personal_name_taken(&state.db, me.id, &name, None).await? {
        return Err(ApiError::field("name", "A group with this name already exists."));
    }
    // 還沒分享到哪裡，所以沒有人會變。/ It is shared nowhere yet, so nobody's access changes.
    asked.nothing()?;
    let id = db::features::create_personal(&state.db, me.id, &name, &description, &members).await?;
    let mut out = list_json(&state, &me).await?;
    out.put("created_id", json!(id));
    Ok((StatusCode::CREATED, Json(out)))
}

#[utoipa::path(patch, path = "/api/user/groups/{id}", tag = "Personal Groups", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), request_body = super::schemas::PersonalGroupWrite, responses((status = 200, body = super::schemas::PersonalGroups), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = super::schemas::NOBODY_ADDED, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn update(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    mine(&state, &me, id).await?;
    let name = super::access::parse_name(&body)?;
    let description = super::access::parse_description(&body)?;
    let current = db::features::members_of(&state.db, id).await?;
    let members = parse_members(&state, &me, &body, &current).await?;
    if let Some(n) = &name {
        if db::features::personal_name_taken(&state.db, me.id, n, Some(id)).await? {
            return Err(ApiError::field("name", "A group with this name already exists."));
        }
    }
    // 先改成員：規矩不讓改的話，這個請求就什麼都沒動到。/ Members first: when the rules say no, nothing of the request was done.
    if let Some(m) = members {
        let edit = MemberEdit::Exactly(m.into_iter().collect());
        access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![Change::Members { group: id, edit }]) }).await?;
    } else {
        asked.nothing()?;
    }
    db::features::update_personal(&state.db, id, name.as_deref(), description.as_deref()).await?;
    Ok(Json(list_json(&state, &me).await?))
}

#[utoipa::path(delete, path = "/api/user/groups/{id}", tag = "Personal Groups", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), responses((status = 200, body = super::schemas::PersonalGroups), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn remove(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    mine(&state, &me, id).await?;
    access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![Change::DeleteGroup { group: id }]) }).await?;
    Ok(Json(list_json(&state, &me).await?))
}

/// 預告：換掉成員或刪掉群組，誰會多了 / 少了哪些通道（什麼都不寫）。/ Preview a member change or a delete (writes nothing).
#[utoipa::path(post, path = "/api/user/groups/{id}/preview", tag = "Personal Groups", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id")), request_body = super::schemas::GroupPreviewRequest, responses((status = 200, body = super::schemas::GroupPreview), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = super::schemas::NOBODY_ADDED, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn preview(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    mine(&state, &me, id).await?;
    let current = db::features::members_of(&state.db, id).await?;
    let change = super::access::previewed(id, parse_members(&state, &me, &body, &current).await?, &body)?;
    Ok(Json(access_change::preview(&state, change, Some(me.id)).await?))
}

/// 增減成員（不會蓋掉同時的修改）。body `{add?, remove?}`：加人照個人群組的規則（還在用的帳號、不能是自己、上限、[`cannot_add`]），拿掉永遠可以；本來就不在
/// 裡面的，沒有事要做。/ Add / remove members as a delta. Adding follows the personal rules (active accounts, not yourself, the limit, [`cannot_add`]); removing always works, and
/// for somebody who isn't in it there is nothing to do.
#[utoipa::path(post, path = "/api/user/groups/{id}/members", tag = "Personal Groups", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), request_body = super::schemas::MembersDelta, responses((status = 200, body = super::schemas::PersonalGroups), (status = 400, body = super::schemas::ErrorBody), (status = 403, description = super::schemas::NOBODY_ADDED, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn members(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    mine(&state, &me, id).await?;
    let (add, remove) = super::access::delta_ids(&body)?;
    if add.contains(&me.id) {
        return Err(ApiError::field("add", "You don't need to be in your own group."));
    }
    let current = db::features::members_of(&state.db, id).await?;
    may_come(&state, &me, &add, &current, "add").await?;
    // 加得了人的人看得到站上有誰，所以編號不是帳號就說：多半是寫錯了。加不了人的什麼都不說，不然試一試就知道站上有哪些帳號。
    // Whoever can add people sees who is on the site, so a number that is no account is told: it is most likely a slip. To somebody who can't, nothing is said: trying numbers would tell which accounts there are.
    let absent: Vec<i64> = remove.iter().copied().filter(|id| !current.contains(id)).collect();
    if !absent.is_empty() && cannot_add(&state, &me).await?.is_none() {
        super::access::all_exist(&state, "remove", &absent).await?;
    }
    if !fits(&current, &add, &remove) {
        return Err(ApiError::field("add", format!("At most {MAX_MEMBERS} people in a group.")));
    }
    let edit = MemberEdit::Delta { add: add.into_iter().collect(), remove: remove.into_iter().collect() };
    access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![Change::Members { group: id, edit }]) }).await?;
    Ok(Json(list_json(&state, &me).await?))
}

/// 退出別人的個人群組：經由它拿到的通道收回（自己另有的分享不受影響）。只限個人群組：管理員維護的群組由管理員 /
/// 身分提供者管（404），角色也是 404。/ Leave someone else's personal group: tunnels held through it go (shares of your own
/// stay). Personal groups only: admin-kept groups are kept by admins / the identity provider (404), and so is a role.
#[utoipa::path(delete, path = "/api/user/groups/{id}/membership", tag = "Personal Groups", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), responses((status = 200, body = super::schemas::GroupLeft), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn leave(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let group = db::features::sharing_group(&state.db, id)
        .await?
        .filter(|g| g.is_personal() && g.owner_id.is_some_and(|o| o != me.id))
        .ok_or_else(|| ApiError::not_found("Group not found."))?;
    if !db::features::members_of(&state.db, id).await?.contains(&me.id) {
        return Err(ApiError::not_found("Group not found."));
    }
    let edit = MemberEdit::Delta { add: BTreeSet::new(), remove: [me.id].into() };
    let done = access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![Change::Members { group: id, edit }]) }).await?;
    let shares = done.after.shares.values().filter(|s| s.group == id).count();
    if let Some(o) = group.owner_id {
        state.hub.notify_user(o, &json!({ "action": "PERSONAL-GROUP-LEFT", "group_id": id, "group": group.label(), "user": me.username }));
    }
    Ok(Json(json!({ "left": true, "group": group.label(), "tunnels": shares })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 算的是改完之後有幾個人。/ What counts is how many are in it afterwards.
    #[test]
    fn a_group_holds_whoever_is_in_it_afterwards() {
        let full: Vec<i64> = (1..=200).collect();
        for (what, current, add, remove, want) in [
            ("nobody", &full[..0], &[][..], &[][..], true),
            ("the last place", &full[..199], &[900], &[], true),
            ("one too many", &full, &[900], &[], false),
            ("one in for one out", &full, &[900], &[7], true),
            ("two in for one out", &full, &[900, 901], &[7], false),
            ("one in, and one out who isn't in it", &full, &[900], &[901], false),
            ("somebody who is in it already", &full, &[7], &[], true),
            ("out and in again at once", &full, &[7], &[7], true),
            ("the same one twice", &full[..199], &[900, 900], &[], true),
            ("only out", &full, &[], &[7, 8], true),
        ] {
            assert_eq!(fits(current, add, remove), want, "{what}");
        }
    }
}
