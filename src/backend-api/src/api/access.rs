//! `/api/access*`：角色、功能權限與管理員維護的群組（管理員專用）。
//! - 角色（`/api/access/groups*`）：成員 + 每個功能對「所有人 / 角色 / 使用者」的允許或拒絕。只決定功能，永遠不能拿來
//!   分享通道，所以改角色從不動到誰拿得到哪條通道。
//! - 管理員維護的群組（`/api/access/share-groups*`）：只用來分享通道（出現在每個人的分享對話框）；改成員、刪掉前可以先
//!   預告（`…/preview`）誰會多了 / 少了哪些通道。功能權限永遠不看它。
//!
//! 每個寫入都回整份設定（很小），改完立即生效。個人群組不在這裡（`api::personal_groups`），這裡的路徑碰不到它（404）。
//! Roles, feature permissions and admin-kept groups (admins only).
//! - Roles (`/api/access/groups*`): members and allow / deny per feature for everyone, a role or a user. They decide
//!   features only and can never be shared with, so a role change never touches who reaches which tunnel.
//! - Admin-kept groups (`/api/access/share-groups*`): sharing only (offered in everyone's share dialog); a member change
//!   or a delete can be previewed first (`…/preview`). Feature permissions never read them.
//!
//! Every write answers the whole policy (it is small) and applies at once. Personal groups live in
//! `api::personal_groups`; the routes here can't reach them (404).

use crate::util::{listed_whole, quoted, JsonAt};
use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Map, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::AppJson;
use crate::access_change::{self, Acting, Actor, Ask, Asked, Change, MemberEdit, Stopped};
use crate::auth::AuthUser;
use crate::db::{self, users::User};
use crate::error::{ApiError, ApiResult};
use crate::features::{self, Feature, Policy};
use crate::gateway::event_log::LoggedChange;
use crate::oidc::directory::rules_ended;
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_policy))
        .routes(routes!(create_group))
        .routes(routes!(update_group, delete_group))
        .routes(routes!(role_members))
        .routes(routes!(set_grant))
        .routes(routes!(create_share_group))
        .routes(routes!(update_share_group, delete_share_group))
        .routes(routes!(preview_share_group))
        .routes(routes!(share_group_members))
}

pub const MAX_GROUPS: usize = 100;
pub const MAX_NAME: usize = 64;
pub const MAX_DESCRIPTION: usize = 256;

fn admin(me: &User) -> ApiResult<()> {
    if me.is_superuser {
        Ok(())
    } else {
        Err(ApiError::forbidden("Permission denied. Only administrators can manage feature permissions."))
    }
}

fn grants_json(m: Option<&HashMap<Feature, bool>>) -> Value {
    let mut out = Map::new();
    if let Some(m) = m {
        let sorted: BTreeMap<_, _> = m.iter().collect();
        for (f, a) in sorted {
            out.insert(f.id().to_string(), Value::Bool(*a));
        }
    }
    Value::Object(out)
}

/// 整份設定：功能清單（含預設）、所有人、角色（`groups`，含成員）、使用者（含角色與各自的有效值），以及管理員維護的
/// 群組（`share_groups`，含成員與分享給它的通道）。/ The whole policy: features (with defaults), everyone, roles
/// (`groups`, with members), users (roles + effective values), and admin-kept groups (`share_groups`, with members and
/// the tunnels shared with them).
async fn policy_json(state: &AppState) -> ApiResult<Value> {
    state.features.invalidate();
    let policy: std::sync::Arc<Policy> = state.features.policy().await?;
    let groups = db::features::groups(&state.db).await?;
    let share_groups = db::features::share_groups(&state.db).await?;
    let memberships = db::features::all_memberships(&state.db).await?;
    let synced = db::group_shares::synced_groups(&state.db).await?;
    let scim_groups: HashSet<i64> = db::scim::mapped_groups(&state.db).await?;
    // 單一登入給的成員資格與管理員：頁面標出來（手動拿掉的話下次登入又會加回來）。
    // Memberships and admin rights a sign-in provider gave: marked on the page (removing one by hand lasts until the next sign-in).
    let mut sso_members: HashMap<i64, Vec<Value>> = HashMap::new();
    for (g, u, provider) in db::oidc::granted_memberships(&state.db).await? {
        sso_members.entry(g).or_default().push(json!({ "user_id": u, "provider": provider }));
    }
    let sso_admins: HashMap<i64, String> = db::oidc::granted_admins(&state.db).await?.into_iter().collect();
    let users = db::users::all_ordered(&state.db).await?;
    let mut members: HashMap<i64, Vec<i64>> = HashMap::new();
    for (g, u) in &memberships {
        members.entry(*g).or_default().push(*u);
    }
    let tz = state.config.tz_offset_minutes;
    let mut shares: HashMap<i64, Vec<Value>> = HashMap::new();
    for (id, g, tunnel_id, tunnel_name, owner, perm, expires, through) in db::group_shares::shares_of_groups(&state.db, &share_groups.iter().map(|g| g.id).collect::<Vec<_>>()).await? {
        shares.entry(g).or_default().push(json!({
            "id": id,
            "tunnel_id": tunnel_id,
            "tunnel_name": tunnel_name,
            "owner": owner,
            "permission_type": perm,
            "through": through,
            "expires_at": expires.as_deref().map(crate::util::db_to_iso_utc_z),
        }));
    }
    Ok(json!({
        "features": Feature::ALL.iter().map(|f| json!({ "id": f.id(), "default": f.default_allowed() })).collect::<Vec<_>>(),
        "everyone": grants_json(Some(&policy.everyone)),
        "groups": groups.iter().map(|g| json!({
            "id": g.id,
            "name": g.name,
            "description": g.description,
            "created_at": crate::util::db_to_iso(&g.created_at, tz),
            "members": members.get(&g.id).cloned().unwrap_or_default(),
            "sso_members": sso_members.get(&g.id).cloned().unwrap_or_default(),
            "grants": grants_json(policy.groups.get(&g.id)),
            "scim": scim_groups.contains(&g.id),
        })).collect::<Vec<_>>(),
        "share_groups": share_groups.iter().map(|g| json!({
            "id": g.id,
            "name": g.label(),
            "description": g.description,
            "created_at": crate::util::db_to_iso(&g.created_at, tz),
            "members": members.get(&g.id).cloned().unwrap_or_default(),
            "sso_members": sso_members.get(&g.id).cloned().unwrap_or_default(),
            "synced": synced.contains(&g.id),
            "scim": scim_groups.contains(&g.id),
            "shares": shares.remove(&g.id).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "users": users.iter().map(|u| {
            let effective: Map<String, Value> = Feature::ALL.iter().map(|f| (f.id().to_string(), policy.resolve(u.id, u.is_superuser, *f).json())).collect();
            json!({
                "id": u.id,
                "username": u.username,
                "email": u.email,
                "is_superuser": u.is_superuser,
                "sso_admin": sso_admins.get(&u.id),
                "is_active": u.is_active,
                "groups": policy.member_of.get(&u.id).cloned().unwrap_or_default(),
                "grants": grants_json(policy.users.get(&u.id)),
                "effective": effective,
            })
        }).collect::<Vec<_>>(),
    }))
}

pub fn parse_name(body: &Value) -> ApiResult<Option<String>> {
    match body.get("name") {
        None => Ok(None),
        Some(Value::String(s)) => {
            let n = s.trim();
            if n.is_empty() || n.chars().count() > MAX_NAME {
                return Err(ApiError::field("name", format!("Use 1-{MAX_NAME} characters.")));
            }
            Ok(Some(n.to_string()))
        }
        Some(_) => Err(ApiError::field("name", "Must be a string.")),
    }
}

pub fn parse_description(body: &Value) -> ApiResult<Option<String>> {
    match body.get("description") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().chars().count() <= MAX_DESCRIPTION => Ok(Some(s.trim().to_string())),
        Some(Value::String(_)) => Err(ApiError::field("description", format!("At most {MAX_DESCRIPTION} characters."))),
        Some(_) => Err(ApiError::field("description", "Must be a string.")),
    }
}

/// `members`：使用者 id 陣列（要存在）。/ `members`: an array of existing user ids.
pub async fn parse_members(state: &AppState, body: &Value) -> ApiResult<Option<Vec<i64>>> {
    let Some(v) = body.get("members") else { return Ok(None) };
    let Some(arr) = v.as_array() else { return Err(ApiError::field("members", "Must be a list of user ids.")) };
    let mut ids: Vec<i64> = Vec::new();
    for x in arr {
        let Some(id) = x.as_i64() else { return Err(ApiError::field("members", "Must be a list of user ids.")) };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let known: HashSet<i64> = db::users::all_ordered(&state.db).await?.iter().map(|u| u.id).collect();
    if let Some(bad) = ids.iter().find(|id| !known.contains(id)) {
        return Err(ApiError::field("members", format!("User {bad} does not exist.")));
    }
    ids.sort_unstable();
    Ok(Some(ids))
}

/// 增減成員的 body：`{add?, remove?}`，至少一個非空。只看寫得對不對，不問有沒有這些人。回傳去重排序後的 (add, remove)。
/// A member delta body `{add?, remove?}`: at least one non-empty. Only whether it is written right, not whether those people exist. Returns (add, remove) de-duplicated.
pub fn delta_ids(body: &Value) -> ApiResult<(Vec<i64>, Vec<i64>)> {
    let list = |key: &str| -> ApiResult<Vec<i64>> {
        let Some(v) = body.get(key) else { return Ok(vec![]) };
        let Some(arr) = v.as_array() else { return Err(ApiError::field(key, "Must be a list of user ids.")) };
        let mut ids: Vec<i64> = Vec::new();
        for x in arr {
            let Some(id) = x.as_i64() else { return Err(ApiError::field(key, "Must be a list of user ids.")) };
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    };
    let (add, remove) = (list("add")?, list("remove")?);
    if add.is_empty() && remove.is_empty() {
        return Err(ApiError::bad_request("Send add and / or remove with at least one user id."));
    }
    Ok((add, remove))
}

/// 每個編號都要是站上的人（停用的也算）；第一個不是的，說在 `field` 上。/ Every number has to be somebody on the site (disabled ones count); the first that isn't is told under `field`.
pub async fn all_exist(state: &AppState, field: &str, ids: &[i64]) -> ApiResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let everyone: HashSet<i64> = db::users::all_ordered(&state.db).await?.iter().map(|u| u.id).collect();
    ids.iter().find(|id| !everyone.contains(id)).map_or(Ok(()), |bad| Err(ApiError::field(field, format!("User {bad} does not exist."))))
}

/// 管理員改成員用的 [`delta_ids`]：人要存在（停用的也放得進、拿得出）。/ [`delta_ids`] for administrators: the people have to exist (disabled ones can come and go too).
async fn parse_delta(state: &AppState, body: &Value) -> ApiResult<(Vec<i64>, Vec<i64>)> {
    let (add, remove) = delta_ids(body)?;
    all_exist(state, "add", &add).await?;
    all_exist(state, "remove", &remove).await?;
    Ok((add, remove))
}

/// 角色不能被分享：舊的 `shareable` 欄位一律拒絕（別讓人以為它有作用）。/ Roles can't be shared with: the old
/// `shareable` field is refused (so nobody thinks it did something).
fn refuse_shareable(body: &Value) -> ApiResult<()> {
    if body.get("shareable").is_some() {
        return Err(ApiError::field("shareable", "Roles decide features only and can't be shared with. Make a group (POST /api/access/share-groups) to share tunnels."));
    }
    Ok(())
}

/// 日誌裡的一串人；查不到名字的寫編號，不會因為這樣就少一行。/ A run of people for the log; one whose name can't be read is told by number, so the line is never lost over it.
pub(crate) async fn usernames(state: &AppState, ids: &[i64]) -> String {
    let map = db::users::usernames_for(&state.db, ids).await.unwrap_or_default();
    listed_whole(&ids.iter().map(|id| map.get(id).cloned().unwrap_or_else(|| format!("#{id}"))).collect::<Vec<_>>())
}

/// 角色的進出，照日誌的寫法：「added ann」「removed bob」。/ Who came to a role and who went, as the log writes it: "added ann", "removed bob".
pub(crate) async fn membership(state: &AppState, added: &[i64], removed: &[i64]) -> Vec<String> {
    let mut said = Vec::new();
    for (did, who) in [("added", added), ("removed", removed)] {
        if !who.is_empty() {
            said.push(format!("{did} {}", usernames(state, who).await));
        }
    }
    said
}

#[utoipa::path(get, path = "/api/access", tag = "Access", security(("bearer" = [])), responses((status = 200, body = super::schemas::AccessPolicy), (status = 403, body = super::schemas::ErrorBody)))]
async fn get_policy(State(state): State<AppState>, AuthUser(me): AuthUser) -> ApiResult<Json<Value>> {
    admin(&me)?;
    Ok(Json(policy_json(&state).await?))
}

#[utoipa::path(post, path = "/api/access/groups", tag = "Access", security(("bearer" = [])), request_body = super::schemas::AccessGroupWrite, responses((status = 201, description = "The whole policy, plus `created_id`", body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody)))]
async fn create_group(State(state): State<AppState>, AuthUser(me): AuthUser, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    admin(&me)?;
    refuse_shareable(&body)?;
    let name = parse_name(&body)?.ok_or_else(|| ApiError::field("name", "This field is required."))?;
    let description = parse_description(&body)?.unwrap_or_default();
    let members = parse_members(&state, &body).await?.unwrap_or_default();
    let with = if members.is_empty() { String::new() } else { format!(" with {}", usernames(&state, &members).await) };
    // 數的、名字有沒有人用、加的和那一行是一個寫入：同一刻的兩個不會一起超過上限。/ Counting, whether the name is free, adding and the line are one write: two in the same moment never pass the limit together.
    let mut change = state.gateway.event_log().change().await?;
    if db::features::groups(&state.db).await?.len() >= MAX_GROUPS {
        return Err(ApiError::bad_request(format!("At most {MAX_GROUPS} roles.")));
    }
    if db::features::name_taken_on(change.conn(), &name, None).await? {
        return Err(ApiError::field("name", "A role with this name already exists."));
    }
    let id = db::features::create_group_on(change.conn(), &name, &description, &members).await?;
    change.tell("user_group", None, &format!("{} created the role {}{with}", me.username, quoted(&name))).await?;
    change.commit().await?;
    features::written(&state, &me.username, None).await;
    let mut out = policy_json(&state).await?;
    out.put("created_id", json!(id));
    Ok((StatusCode::CREATED, Json(out)))
}

fn no_such_role() -> ApiError {
    ApiError::not_found("Role not found.")
}

/// 改了一個角色的什麼，寫在改它的那個寫入裡（都沒有就沒有那一行）。/ What changed about a role, told inside the write that changes it (no line when nothing did).
async fn role_changed(change: &mut LoggedChange, me: &User, role: &db::features::Group, changes: &[String]) -> sqlx::Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    change.tell("user_group", None, &format!("{} changed the role {}: {}", me.username, quoted(&role.name), changes.join("; "))).await
}

#[utoipa::path(patch, path = "/api/access/groups/{id}", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Role id")), request_body = super::schemas::AccessGroupWrite, responses((status = 200, body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn update_group(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    // 只有角色：管理員維護的群組、個人群組在這裡都是 404。/ Roles only: admin-kept and personal groups are a 404 here.
    db::features::group(&state.db, id).await?.ok_or_else(no_such_role)?;
    refuse_shareable(&body)?;
    let name = parse_name(&body)?;
    let description = parse_description(&body)?;
    let members = parse_members(&state, &body).await?;
    // 名稱、說明、成員和那一行是一個寫入：角色原來的樣子在裡面讀，所以比的是輪到這次存檔的那一刻，名字也不會在同一刻被別人拿走。
    // The name, the description, the members and the line are one write: what the role was is read inside it, so the comparison is with the moment this save's
    // turn came, and nobody takes the name in the same moment.
    let mut change = state.gateway.event_log().change().await?;
    let was = db::features::role_on(change.conn(), id).await?.ok_or_else(no_such_role)?;
    if let Some(n) = &name {
        if db::features::name_taken_on(change.conn(), n, Some(id)).await? {
            return Err(ApiError::field("name", "A role with this name already exists."));
        }
    }
    db::features::update_group_on(change.conn(), id, name.as_deref(), description.as_deref()).await?;
    let mut changes: Vec<String> = Vec::new();
    if let Some(n) = name.as_deref().filter(|n| *n != was.name) {
        changes.push(format!("renamed it to {}", quoted(n)));
    }
    if description.as_deref().is_some_and(|d| d != was.description) {
        changes.push("changed its description".into());
    }
    if let Some(m) = &members {
        let (added, removed) = db::features::set_role_members_on(change.conn(), id, m).await?.unwrap_or_default();
        changes.extend(membership(&state, &added, &removed).await);
    }
    role_changed(&mut change, &me, &was, &changes).await?;
    change.commit().await?;
    features::written(&state, &me.username, None).await;
    Ok(Json(policy_json(&state).await?))
}

#[utoipa::path(delete, path = "/api/access/groups/{id}", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Role id")), responses((status = 200, body = super::schemas::AccessPolicy), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn delete_group(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    // 角色、指向它的登入規則和那兩行是一個寫入。別人搶先刪掉的：這裡找不到它，跟著走的那些也是那個人的事。
    // The role, the sign-in rules that point at it and the two lines are one write. Somebody else was faster: it isn't found here, and what goes with it is theirs to tell as well.
    let mut change = state.gateway.event_log().change().await?;
    let group = db::features::role_on(change.conn(), id).await?.ok_or_else(no_such_role)?;
    if !db::features::delete_role_on(change.conn(), id).await? {
        return Err(no_such_role());
    }
    change.tell("user_group", None, &format!("{} deleted the role {}", me.username, quoted(&group.name))).await?;
    if let Some(line) = rules_ended(db::oidc::forget_group_on(change.conn(), id).await?, &me.username, "role", &group.name) {
        change.tell("user_group", None, &line).await?;
    }
    change.commit().await?;
    features::written(&state, &me.username, None).await;
    Ok(Json(policy_json(&state).await?))
}

// ---------------------------------------------------------------- admin-kept groups (sharing only)

/// 一個管理員維護的群組最多幾個。/ Admin-kept groups at most.
pub const MAX_SHARE_GROUPS: usize = 100;

fn no_such_group() -> ApiError {
    ApiError::not_found("Group not found.")
}

async fn share_group_or_404(state: &AppState, id: i64) -> ApiResult<db::features::Group> {
    // 只有管理員維護的群組：角色、個人群組在這裡都是 404。/ Admin-kept groups only: roles and personal groups are a 404.
    db::features::share_group(&state.db, id).await?.ok_or_else(no_such_group)
}

fn group_name_taken() -> ApiError {
    ApiError::field("name", "A group with this name already exists.")
}

/// 群組的名稱和說明，連同日誌裡說它的那一行（都沒變就沒有）；誰進來、誰離開、刪掉，由 `access_change` 寫。比的是輪到這次存檔的那一刻，名字也在這裡再問一次：
/// 前面問過之後可能剛好被別人拿走。
/// A group's name and description, with the log's line about them (none when nothing changed); who joins or leaves, and deleting one, is written by `access_change`. What is
/// compared is the moment this save's turn came, and the name is asked for once more: somebody may have taken it since it was asked before.
async fn set_group(change: &mut LoggedChange, by: &Actor, id: i64, name: Option<&str>, description: Option<&str>) -> Result<(), Stopped> {
    let was = db::features::share_group_on(change.conn(), id).await?.ok_or_else(|| Stopped::Refused(no_such_group()))?;
    if let Some(n) = name {
        if db::features::share_group_name_taken_on(change.conn(), n, Some(id)).await? {
            return Err(Stopped::Refused(group_name_taken()));
        }
    }
    db::features::update_share_group_on(change.conn(), id, name, description).await?;
    let mut changes: Vec<String> = Vec::new();
    if let Some(n) = name.filter(|n| *n != was.label()) {
        changes.push(format!("renamed it to {}", quoted(n)));
    }
    if description.is_some_and(|d| d != was.description) {
        changes.push("changed its description".into());
    }
    if !changes.is_empty() {
        change.tell("share_group", None, &format!("{by} changed the group {}: {}", quoted(was.label()), changes.join("; "))).await?;
    }
    Ok(())
}

#[utoipa::path(post, path = "/api/access/share-groups", tag = "Access", security(("bearer" = [])), request_body = super::schemas::ShareGroupWrite, responses((status = 201, description = "The whole policy, plus `created_id`", body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody)))]
async fn create_share_group(State(state): State<AppState>, Acting(me, actor, asked): Acting, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    admin(&me)?;
    asked.not_here()?;
    let name = parse_name(&body)?.ok_or_else(|| ApiError::field("name", "This field is required."))?;
    let description = parse_description(&body)?.unwrap_or_default();
    let members = parse_members(&state, &body).await?.unwrap_or_default();
    let with = if members.is_empty() { String::new() } else { format!(" with {}", usernames(&state, &members).await) };
    // 跟角色一樣，一個寫入（`create_group`）。/ One write, as for a role (`create_group`).
    let mut change = state.gateway.event_log().change().await?;
    if db::features::share_groups(&state.db).await?.len() >= MAX_SHARE_GROUPS {
        return Err(ApiError::bad_request(format!("At most {MAX_SHARE_GROUPS} groups.")));
    }
    if db::features::share_group_name_taken_on(change.conn(), &name, None).await? {
        return Err(group_name_taken());
    }
    let id = db::features::create_share_group_on(change.conn(), &name, &description, &members).await?;
    change.tell("share_group", None, &format!("{actor} created the group {}{with}", quoted(&name))).await?;
    change.commit().await?;
    let mut out = policy_json(&state).await?;
    out.put("created_id", json!(id));
    Ok((StatusCode::CREATED, Json(out)))
}

#[utoipa::path(patch, path = "/api/access/share-groups/{id}", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), request_body = super::schemas::ShareGroupWrite, responses((status = 200, body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn update_share_group(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    share_group_or_404(&state, id).await?;
    let name = parse_name(&body)?;
    let description = parse_description(&body)?;
    let members = parse_members(&state, &body).await?;
    // 只是問問的時候不會走到 `set_group`，所以這裡先問。/ Asked here because `set_group` isn't reached when somebody only asks.
    if let Some(n) = &name {
        if db::features::share_group_name_taken(&state.db, n, Some(id)).await? {
            return Err(group_name_taken());
        }
    }
    let ask = match members {
        Some(m) => Ask { asked, ..Ask::new(actor.clone(), vec![Change::Members { group: id, edit: MemberEdit::Exactly(m.into_iter().collect()) }]) },
        None => {
            asked.nothing()?;
            Ask::new(actor.clone(), Vec::new())
        }
    };
    // 成員、名稱、說明和日誌的每一行是一個寫入：規矩不讓改成員、或名稱被拿走了，這個請求就什麼都沒動到。
    // The members, the name, the description and every line of the log are one write: when the rules say no to the members, or the name is gone, nothing of the request was done.
    access_change::run_then(&state, ask, async |change| set_group(change, &actor, id, name.as_deref(), description.as_deref()).await).await?;
    Ok(Json(policy_json(&state).await?))
}

/// 預告：改成員或刪群組，誰會多了 / 少了哪些通道（什麼都不寫）。body 二選一：`{members: [ids]}`、`{delete: true}`。
/// Preview what a member change or a delete would do to tunnel access (writes nothing). The body is one of
/// `{members: [ids]}`, `{delete: true}`.
#[utoipa::path(post, path = "/api/access/share-groups/{id}/preview", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id")), request_body = super::schemas::GroupPreviewRequest, responses((status = 200, body = super::schemas::GroupPreview), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn preview_share_group(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    share_group_or_404(&state, id).await?;
    let change = previewed(id, parse_members(&state, &body).await?, &body)?;
    Ok(Json(access_change::preview(&state, change, None).await?))
}

/// 要預告的改動：換成這些成員，或刪掉。/ The change to preview: these members instead, or the group deleted.
pub fn previewed(group: i64, members: Option<Vec<i64>>, body: &Value) -> ApiResult<Change> {
    match members {
        Some(m) => Ok(Change::Members { group, edit: MemberEdit::Exactly(m.into_iter().collect()) }),
        None if body.get("delete") == Some(&Value::Bool(true)) => Ok(Change::DeleteGroup { group }),
        None => Err(ApiError::bad_request("Send one of: members, delete: true.")),
    }
}

#[utoipa::path(delete, path = "/api/access/share-groups/{id}", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), responses((status = 200, body = super::schemas::AccessPolicy), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn delete_share_group(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    share_group_or_404(&state, id).await?;
    access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![Change::DeleteGroup { group: id }]) }).await?;
    Ok(Json(policy_json(&state).await?))
}

/// 角色成員的增減（不會蓋掉別人同時的修改）。body `{add?, remove?}`；效果同 PATCH `members`。
/// Add / remove role members as a delta (never overwrites a concurrent edit); same effects as a PATCH of `members`.
#[utoipa::path(post, path = "/api/access/groups/{id}/members", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Role id")), request_body = super::schemas::MembersDelta, responses((status = 200, body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn role_members(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    db::features::group(&state.db, id).await?.ok_or_else(no_such_role)?;
    let (add, remove) = parse_delta(&state, &body).await?;
    let mut change = state.gateway.event_log().change().await?;
    let group = db::features::role_on(change.conn(), id).await?.ok_or_else(no_such_role)?;
    let (added, removed) = db::features::role_delta_on(change.conn(), id, &add, &remove).await?.ok_or_else(no_such_role)?;
    role_changed(&mut change, &me, &group, &membership(&state, &added, &removed).await).await?;
    change.commit().await?;
    features::written(&state, &me.username, None).await;
    Ok(Json(policy_json(&state).await?))
}

/// 管理員維護群組成員的增減；通道分享立刻跟著走。/ Add / remove admin-kept group members as a delta; group shares follow at once.
#[utoipa::path(post, path = "/api/access/share-groups/{id}/members", tag = "Access", security(("bearer" = [])), params(("id" = i64, Path, description = "Group id"), Asked), request_body = super::schemas::MembersDelta, responses((status = 200, body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = super::schemas::SHARE_CHANGED, body = super::schemas::AccessChanges)))]
async fn share_group_members(State(state): State<AppState>, Acting(me, actor, asked): Acting, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    share_group_or_404(&state, id).await?;
    let (add, remove) = parse_delta(&state, &body).await?;
    let edit = MemberEdit::Delta { add: add.into_iter().collect(), remove: remove.into_iter().collect() };
    access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![Change::Members { group: id, edit }]) }).await?;
    Ok(Json(policy_json(&state).await?))
}

/// `value`：allow | deny | inherit（刪掉那一列）。/ `value`: allow | deny | inherit (removes the row).
pub fn parse_value(v: Option<&Value>) -> Result<Option<bool>, ApiError> {
    match v.and_then(Value::as_str) {
        Some("allow") => Ok(Some(true)),
        Some("deny") => Ok(Some(false)),
        Some("inherit") => Ok(None),
        _ => Err(ApiError::field("value", "Must be one of: allow, deny, inherit.")),
    }
}

#[utoipa::path(put, path = "/api/access/grants", tag = "Access", security(("bearer" = [])), request_body = super::schemas::AccessGrantWrite, responses((status = 200, body = super::schemas::AccessPolicy), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn set_grant(State(state): State<AppState>, AuthUser(me): AuthUser, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin(&me)?;
    let feature = body
        .get("feature")
        .and_then(Value::as_str)
        .and_then(Feature::from_id)
        .ok_or_else(|| ApiError::field("feature", "Unknown feature."))?;
    let value = parse_value(body.get("value"))?;
    let subject = body.get("subject").and_then(Value::as_str).unwrap_or_default();
    // 給誰的，在寫入裡問：同一刻被刪掉的角色不會留下一筆指著它的設定。/ For whom is asked inside the write: a role deleted in the same moment is left no setting that points at it.
    let mut change = state.gateway.event_log().change().await?;
    let (kind, sid, who) = match subject {
        // 帳號可以叫做 everyone，紀錄裡要分得出來。/ An account may be called everyone; the log has to tell the two apart.
        "everyone" => ("everyone", 0, "every account".to_string()),
        "group" => {
            let id = body.get("id").and_then(Value::as_i64).ok_or_else(|| ApiError::field("id", "This field is required."))?;
            // 只有角色；群組（管理員維護的、個人的）永遠不決定功能 → 404。/ Roles only; groups never decide features → 404.
            let g = db::features::group(&state.db, id).await?.ok_or_else(no_such_role)?;
            ("group", id, format!("the role {}", quoted(&g.name)))
        }
        "user" => {
            let id = body.get("id").and_then(Value::as_i64).ok_or_else(|| ApiError::field("id", "This field is required."))?;
            let u = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
            if u.is_superuser {
                return Err(ApiError::bad_request("Administrators always have every feature."));
            }
            ("user", id, u.username)
        }
        _ => return Err(ApiError::field("subject", "Must be one of: everyone, group, user.")),
    };
    let verb = match value {
        Some(true) => "allowed",
        Some(false) => "denied",
        None => "reset to inherit",
    };
    if db::features::set_grant_on(change.conn(), kind, sid, feature.id(), value).await? {
        change.tell("feature_grant", None, &format!("{} {verb} {} for {who}", me.username, feature.label())).await?;
    }
    change.commit().await?;
    features::written(&state, &me.username, None).await;
    Ok(Json(policy_json(&state).await?))
}

#[cfg(test)]
mod tests {
    use super::parse_value;
    use serde_json::json;

    #[test]
    fn grant_values() {
        assert_eq!(parse_value(Some(&json!("allow"))).unwrap(), Some(true));
        assert_eq!(parse_value(Some(&json!("deny"))).unwrap(), Some(false));
        assert_eq!(parse_value(Some(&json!("inherit"))).unwrap(), None);
        assert!(parse_value(Some(&json!(true))).is_err());
        assert!(parse_value(None).is_err());
    }
}
