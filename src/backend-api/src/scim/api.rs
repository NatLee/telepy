//! SCIM 2.0 的端點，在 `/api/scim/v2`（Traefik 本來就把 `/api/*` 送到後端）。用身分提供者自己的 SCIM 權杖
//! （`Authorization: Bearer tps_…`）；只看得到、只改得到這個提供者自己建的帳號與群組。不放進 OpenAPI 文件——
//! 那是給人與 API token 看的，SCIM 權杖用不了其他端點。
//!
//! The SCIM 2.0 endpoints at `/api/scim/v2`, authenticated with the provider's own SCIM token; a provider only sees
//! and changes the accounts and groups it created. Not in the OpenAPI document (that is for people and API tokens;
//! a SCIM token opens nothing else).

use crate::util::{from_to, quoted, JsonAt};
use std::collections::BTreeSet;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::MutexGuard;

use super::{Filter, ScimError, ScimGroup, ScimUser, GROUP_SCHEMA, USER_SCHEMA};
use crate::access_change::{self, Actor, Ask, Change, MemberEdit, Stopped, Unfit};
use crate::api::access::{membership, usernames};
use crate::db::oidc::Provider;
use crate::db::scim::{ScimGroupRow, ScimUserRow};
use crate::db::{self, users::NewUser};
use crate::oidc::directory::{rules_ended, Wish};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/scim/v2/ServiceProviderConfig", get(service_provider_config))
        .route("/api/scim/v2/ResourceTypes", get(resource_types))
        .route("/api/scim/v2/Schemas", get(schemas))
        .route("/api/scim/v2/Users", get(list_users).post(create_user))
        .route("/api/scim/v2/Users/{id}", get(get_user).put(replace_user).patch(patch_user).delete(delete_user))
        .route("/api/scim/v2/Groups", get(list_groups).post(create_group))
        .route("/api/scim/v2/Groups/{id}", get(get_group).put(replace_group).patch(patch_group).delete(delete_group))
}

type Res = Result<Response, ScimError>;

impl IntoResponse for ScimError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::BAD_REQUEST);
        scim_response(status, self.json())
    }
}

fn scim_response(status: StatusCode, body: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/scim+json")], body.to_string()).into_response()
}

fn internal(e: impl std::fmt::Display) -> ScimError {
    tracing::error!(error = %e, "[SCIM] request failed");
    ScimError::new(500, None, "Telepy could not finish this request.")
}

/// 同 [`internal`]，給沒有句子可印的錯誤。/ As [`internal`], for errors with no sentence of their own.
fn broken(e: impl std::fmt::Debug) -> ScimError {
    internal(format!("{e:?}"))
}

/// 用 SCIM 權杖找出是哪個身分提供者。/ Which provider this SCIM token belongs to.
async fn provider(state: &AppState, headers: &HeaderMap) -> Result<Provider, ScimError> {
    let unauthorized = || ScimError::new(401, None, "A valid SCIM token is required.");
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(str::trim)
        .filter(|t| t.starts_with("tps_"))
        .ok_or_else(unauthorized)?;
    let p = db::oidc::by_scim_token(&state.db, &crate::oidc::flow::hash(token)).await.map_err(internal)?.ok_or_else(unauthorized)?;
    let _ = db::oidc::touch_scim(&state.db, p.id).await;
    Ok(p)
}

/// 要改東西的請求：認出是誰，再等到輪到它，之後才去看現在是什麼樣子（輪到的這一次要拿到做完）。兩個重疊的話，後一個看得到前一個做了什麼。
/// A request that changes something: who it is from, then its turn, and only then is it looked at how things are (the turn is kept until it is
/// done). When two overlap, the later one sees what the earlier one did.
async fn changing<'a>(state: &'a AppState, headers: &HeaderMap) -> Result<(Provider, MutexGuard<'a, ()>), ScimError> {
    let p = provider(state, headers).await?;
    Ok((p, state.directory.take().await))
}

fn body_json(body: &Bytes) -> Result<Value, ScimError> {
    serde_json::from_slice(body).map_err(|e| ScimError::new(400, Some("invalidSyntax"), format!("The body is not JSON: {e}")))
}

fn base(state: &AppState, headers: &HeaderMap) -> String {
    format!("{}/api/scim/v2", crate::oauth::issuer(state.config.public_base().as_deref(), headers))
}

fn id_of(raw: &str) -> Result<i64, ScimError> {
    raw.parse().map_err(|_| ScimError::new(404, None, "No such resource."))
}

/// SCIM 的 userName → Telepy 的使用者名稱：像 email 就取 @ 前面（跟單一登入建帳號一樣）。
/// A SCIM userName → a Telepy username: the part before @ when it looks like an email (as SSO sign-in does).
pub fn telepy_username(user_name: &str) -> Option<String> {
    let local = user_name.split_once('@').map(|(l, _)| l).unwrap_or(user_name);
    crate::oidc::clean_username(local)
}

fn user_json(base: &str, r: &ScimUserRow) -> Value {
    let mut v = json!({
        "schemas": [USER_SCHEMA],
        "id": r.user_id.to_string(),
        "userName": r.user_name,
        "name": { "givenName": r.first_name, "familyName": r.last_name, "formatted": format!("{} {}", r.first_name, r.last_name).trim() },
        "active": r.is_active,
        "meta": {
            "resourceType": "User",
            "created": crate::util::db_to_iso_utc_z(&r.created_at),
            "lastModified": crate::util::db_to_iso_utc_z(&r.updated_at),
            "location": format!("{base}/Users/{}", r.user_id),
        },
    });
    if let Some(x) = &r.external_id {
        v.put("externalId", json!(x));
    }
    if let Some(x) = &r.display_name {
        v.put("displayName", json!(x));
    }
    if !r.email.is_empty() {
        v.put("emails", json!([{ "value": r.email, "type": "work", "primary": true }]));
    }
    v
}

/// PATCH 從這裡改起。啟用與否不帶過去：請求說了才算。/ What a PATCH starts from. Whether the account is on is left out: that counts only when the request says it.
fn as_scim(r: &ScimUserRow) -> ScimUser {
    ScimUser {
        user_name: r.user_name.clone(),
        external_id: r.external_id.clone(),
        given_name: r.first_name.clone(),
        family_name: r.last_name.clone(),
        display_name: r.display_name.clone(),
        email: (!r.email.is_empty()).then(|| r.email.clone()),
        active: None,
    }
}

/// 稽核日誌的一行：是哪個目錄、做了什麼。/ A line in the audit log: which directory, and what it did.
async fn note(state: &AppState, p: &Provider, kind: &str, what: String) {
    state.gateway.event(kind, None, None, None, format!("{} {what}", Actor::directory(&p.name))).await;
}

/// 寫進 Telepy：先是資料（`back` = 連同把帳號接回來；`to` 見 [`db::scim::set_details`]），再來是啟用或停用，請求說到了才動。資料的那幾行
/// 緊跟著寫入：後面那一步可能不照做。`false` = 帳號不歸它管（`back` 的話：不是它放掉過的），什麼都沒做。
/// Writes it into Telepy: the details first (`back` = taking the account back along with them; `to`: see [`db::scim::set_details`]), then
/// whether the account is on, only if the request says so. The lines about the details come right after they are written, for the next
/// step may be refused. `false` = it doesn't manage the account (with `back`: it is not one it let go of), and nothing was done.
async fn store(state: &AppState, p: &Provider, user_id: i64, back: bool, to: impl FnOnce(&ScimUserRow) -> Result<ScimUser, ScimError> + Send) -> Result<bool, ScimError> {
    let Some(stored) = db::scim::set_details(&state.db, p.id, user_id, back, to).await.map_err(internal)? else { return Ok(false) };
    let (was, is) = stored?;
    if back {
        note(state, p, "scim_user", format!("manages the account {} again", was.username)).await;
    }
    let changed = changes(&was, &is);
    if !changed.is_empty() {
        note(state, p, "scim_user", format!("changed the account {}: {}", was.username, changed.join("; "))).await;
    }
    if let Some(on) = is.active {
        switch(state, p, &was, on, false).await?;
    }
    Ok(true)
}

/// PUT 和 PATCH：改完，回帳號現在的樣子。/ PUT and PATCH: changes the account and answers with how it is now.
async fn stored(state: &AppState, headers: &HeaderMap, p: &Provider, user_id: i64, to: impl FnOnce(&ScimUserRow) -> Result<ScimUser, ScimError> + Send) -> Res {
    if !store(state, p, user_id, false, to).await? {
        return Err(no_such_user());
    }
    let r = managed(state, p, user_id).await?;
    Ok(scim_response(StatusCode::OK, user_json(&base(state, headers), &r)))
}

/// 帳號的資料改了哪幾樣。`displayName` 和 `externalId` 只是替目錄記著，Telepy 自己不看，所以不說。
/// What changed of an account's details. `displayName` and `externalId` are only kept for the directory and nothing in Telepy reads
/// them, so they aren't told.
fn changes(was: &ScimUserRow, is: &ScimUser) -> Vec<String> {
    let shown = |text: &str| if text.is_empty() { "none".to_string() } else { quoted(text) };
    let email = is.email.as_deref().unwrap_or_default();
    [("email", was.email.as_str(), email), ("first name", &was.first_name, &is.given_name), ("last name", &was.last_name, &is.family_name), ("userName", &was.user_name, &is.user_name)]
        .into_iter()
        .filter_map(|(what, was, is)| from_to(what, was, is, shown))
        .collect()
}

/// 啟用或停用，跟管理員在網頁上做的同一條路。最後一位管理員不停用：目錄每隔幾分鐘會再要求一次，所以只說第一次。
/// Switches the account on or off, the way an administrator does it on the web. The last administrator is never switched off: the
/// directory asks again every few minutes, so only the first time is told.
///
/// `who` 是先前讀的，管理員可能剛在網頁上改過。提供者同樣的話每隔幾分鐘就再說一次，所以平常照 `who` 說的省掉不必要的那一次（那一次要過存取的
/// 閘門、掃一遍通道 token），錯過了下一次同步就補上。`last_word` = 它不會再說了（DELETE）：這時由寫入的那一句決定，本來就那樣的話寫入自己什麼也不做。
/// `who` was read earlier, and an administrator may just have changed it on the web. A provider says the same thing again every few
/// minutes, so as a rule what `who` says saves the call that is not needed (it goes through the access gate and sweeps the tunnel
/// tokens), and one that was missed is made up for at the next sync. `last_word` = it won't say it again (DELETE): then the write
/// itself decides, and does nothing by itself when the account is so already.
async fn switch(state: &AppState, p: &Provider, who: &ScimUserRow, on: bool, last_word: bool) -> Result<(), ScimError> {
    let by = Actor::directory(&p.name);
    let mut refused = false;
    if on && (last_word || !who.is_active) {
        crate::access_recheck::enable(state, by, who.user_id).await.map_err(broken)?;
    } else if !on && (last_word || who.is_active) {
        match crate::access_recheck::disable(state, by, who.user_id).await {
            Err(Stopped::Unfit(Unfit::LastAdministrator)) => refused = true,
            done => drop(done.map_err(broken)?),
        }
    }
    if state.refusals.first(Wish::SwitchOff, p.id, who.user_id, refused) {
        note(state, p, "scim_user", format!("asked to disable {}, the last administrator: the account stays on", who.username)).await;
    }
    Ok(())
}

fn no_such_user() -> ScimError {
    ScimError::new(404, None, "No such user.")
}

async fn managed(state: &AppState, p: &Provider, user_id: i64) -> Result<ScimUserRow, ScimError> {
    db::scim::user(&state.db, p.id, user_id).await.map_err(internal)?.ok_or_else(no_such_user)
}

// ---------------------------------------------------------------- discovery

async fn service_provider_config(State(state): State<AppState>, headers: HeaderMap) -> Res {
    provider(&state, &headers).await?;
    Ok(scim_response(
        StatusCode::OK,
        json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig"],
            "documentationUri": "https://github.com/NatLee/telepy/blob/main/docs/sso.md",
            "patch": { "supported": true },
            "bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
            "filter": { "supported": true, "maxResults": super::MAX_COUNT },
            "changePassword": { "supported": false },
            "sort": { "supported": false },
            "etag": { "supported": false },
            "authenticationSchemes": [{ "type": "oauthbearertoken", "name": "OAuth Bearer Token", "description": "The SCIM token from the sign-in provider's settings in Telepy", "primary": true }],
        }),
    ))
}

async fn resource_types(State(state): State<AppState>, headers: HeaderMap) -> Res {
    provider(&state, &headers).await?;
    let base = base(&state, &headers);
    let rt = |name: &str, endpoint: &str, schema: &str| json!({ "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"], "id": name, "name": name, "endpoint": endpoint, "schema": schema, "meta": { "resourceType": "ResourceType", "location": format!("{base}/ResourceTypes/{name}") } });
    Ok(scim_response(StatusCode::OK, super::list_json(2, 0, vec![rt("User", "/Users", USER_SCHEMA), rt("Group", "/Groups", GROUP_SCHEMA)])))
}

async fn schemas(State(state): State<AppState>, headers: HeaderMap) -> Res {
    provider(&state, &headers).await?;
    let s = |id: &str, name: &str| json!({ "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Schema"], "id": id, "name": name });
    Ok(scim_response(StatusCode::OK, super::list_json(2, 0, vec![s(USER_SCHEMA, "User"), s(GROUP_SCHEMA, "Group")])))
}

// ---------------------------------------------------------------- users

#[derive(Deserialize, Default)]
struct ListQuery {
    #[serde(default)]
    filter: Option<String>,
    #[serde(default, rename = "startIndex")]
    start_index: Option<i64>,
    #[serde(default)]
    count: Option<i64>,
    #[serde(default, rename = "excludedAttributes")]
    excluded_attributes: Option<String>,
}

async fn list_users(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<ListQuery>) -> Res {
    let p = provider(&state, &headers).await?;
    let filter = q.filter.as_deref().map(super::parse_filter).transpose()?;
    let rows: Vec<ScimUserRow> = db::scim::users(&state.db, p.id)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|r| match &filter {
            None => true,
            Some(Filter::Eq { attr, value }) => match attr.as_str() {
                "username" => r.user_name.eq_ignore_ascii_case(value),
                "externalid" => r.external_id.as_deref() == Some(value.as_str()),
                "id" => r.user_id.to_string() == *value,
                "emails.value" | "emails" => r.email.eq_ignore_ascii_case(value),
                _ => false,
            },
        })
        .collect();
    let (skip, take) = super::page(q.start_index, q.count);
    let base = base(&state, &headers);
    let page: Vec<Value> = rows.iter().skip(skip).take(take).map(|r| user_json(&base, r)).collect();
    Ok(scim_response(StatusCode::OK, super::list_json(rows.len(), skip, page)))
}

async fn get_user(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Res {
    let p = provider(&state, &headers).await?;
    let r = managed(&state, &p, id_of(&id)?).await?;
    Ok(scim_response(StatusCode::OK, user_json(&base(&state, &headers), &r)))
}

async fn create_user(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let u = super::user_from_resource(&body_json(&body)?)?;
    let username = telepy_username(&u.user_name).ok_or_else(|| ScimError::bad("userName gives no usable Telepy username."))?;
    let user_id = match db::users::by_username(&state.db, &username).await.map_err(internal)? {
        // 這個提供者以前建過、後來刪掉的：接回來。/ Provisioned here before and deleted since: bring it back.
        Some(existing) if store(&state, &p, existing.id, true, |_| Ok(u.clone())).await? => existing.id,
        Some(existing) if db::scim::user(&state.db, p.id, existing.id).await.map_err(internal)?.is_some() => {
            return Err(ScimError::new(409, Some("uniqueness"), format!("{} is already provisioned.", u.user_name)));
        }
        Some(_) => {
            // 不接管既有的帳號（可能是管理員自己的）。/ Existing accounts are never taken over (it may be an admin's own).
            return Err(ScimError::new(409, Some("uniqueness"), format!("Telepy already has an account named {username} that this provider doesn't manage.")));
        }
        None => {
            let hash = crate::auth::password::unusable_password();
            let email = u.email.clone().unwrap_or_default();
            let on = u.active != Some(false);
            let created = db::scim::create_user(&state.db, p.id, NewUser { username: &username, password_hash: &hash, email: &email, first_name: &u.given_name, last_name: &u.family_name }, on, &u)
                .await
                .map_err(|e| if crate::error::is_unique_violation(&e) { ScimError::new(409, Some("uniqueness"), "That username was just taken.") } else { internal(e) })?;
            note(&state, &p, "scim_user", format!("created the account {username}{}", if on { "" } else { ", disabled" })).await;
            state.webhooks.emit(
                crate::webhooks::Event::new(crate::webhooks::Kind::UserCreated).data(json!({ "user": username, "via": "scim", "provider": p.name })).link("/tunnels/admin/users"),
            );
            created.id
        }
    };
    let r = managed(&state, &p, user_id).await?;
    Ok(scim_response(StatusCode::CREATED, user_json(&base(&state, &headers), &r)))
}

async fn replace_user(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, body: Bytes) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let (id, u) = (id_of(&id)?, super::user_from_resource(&body_json(&body)?)?);
    stored(&state, &headers, &p, id, |_| Ok(u)).await
}

async fn patch_user(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, body: Bytes) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let (id, body) = (id_of(&id)?, body_json(&body)?);
    stored(&state, &headers, &p, id, |now| super::apply_user_patch(&as_scim(now), &body)).await
}

/// DELETE = 停用並不再由這個提供者管理（之後 GET 是 404）；帳號本身留著，紀錄與歸屬都在。
/// DELETE = deactivate and stop managing (GET answers 404 afterwards); the account itself stays.
async fn delete_user(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let r = managed(&state, &p, id_of(&id)?).await?;
    switch(&state, &p, &r, false, true).await?;
    if db::scim::stop_managing(&state.db, p.id, r.user_id).await.map_err(internal)? {
        note(&state, &p, "scim_user", format!("stopped managing the account {} (it stays)", r.username)).await;
        // 之後它再接回來、又要求停用，是新的一次。/ Should it take the account back and ask again, that is a new time.
        state.refusals.first(Wish::SwitchOff, p.id, r.user_id, false);
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---------------------------------------------------------------- groups

fn group_json(base: &str, g: &ScimGroupRow, members: Option<&[(i64, String)]>) -> Value {
    let mut v = json!({
        "schemas": [GROUP_SCHEMA],
        "id": g.group_id.to_string(),
        "displayName": g.name,
        "meta": {
            "resourceType": "Group",
            "created": crate::util::db_to_iso_utc_z(&g.created_at),
            "lastModified": crate::util::db_to_iso_utc_z(&g.updated_at),
            "location": format!("{base}/Groups/{}", g.group_id),
        },
    });
    if let Some(x) = &g.external_id {
        v.put("externalId", json!(x));
    }
    if let Some(m) = members {
        v.put("members", json!(m.iter().map(|(id, name)| json!({ "value": id.to_string(), "display": name, "$ref": format!("{base}/Users/{id}") })).collect::<Vec<_>>()));
    }
    v
}

/// 這個提供者管理的帳號。/ The accounts this provider manages.
async fn its_accounts(state: &AppState, p: &Provider) -> Result<BTreeSet<i64>, ScimError> {
    Ok(db::scim::users(&state.db, p.id).await.map_err(internal)?.iter().map(|r| r.user_id).collect())
}

/// 群組裡這個提供者管理的成員（回給身分提供者的只有這些）。/ The group's members this provider manages (all it is shown).
async fn managed_members(state: &AppState, p: &Provider, group_id: i64) -> Result<Vec<(i64, String)>, ScimError> {
    let mine = its_accounts(state, p).await?;
    Ok(db::scim::members(&state.db, group_id).await.map_err(internal)?.into_iter().filter(|(id, _)| mine.contains(id)).collect())
}

/// 這個提供者看到的這個群組（成員只有它管理的帳號）。/ The group as this provider sees it (of its members, only the accounts it manages).
async fn as_seen(state: &AppState, p: &Provider, g: &ScimGroupRow) -> Result<ScimGroup, ScimError> {
    let members = managed_members(state, p, g.group_id).await?.into_iter().map(|(id, _)| id).collect();
    Ok(ScimGroup { display_name: g.name.clone(), external_id: g.external_id.clone(), members })
}

/// 群組的成員變了、或群組沒了：分享給它的通道跟著走。沒有人可以問，所以不會因為要確認是本人而停下來。
/// A group's members change, or the group goes: the tunnels shared with it follow. There is nobody to ask, so it never stops for a
/// confirmation.
async fn change(state: &AppState, p: &Provider, change: Change) -> Result<(), ScimError> {
    match access_change::run(state, Ask::new(Actor::directory(&p.name), vec![change])).await {
        Ok(_) => Ok(()),
        // 輪到它的時候，群組已經被刪掉了。/ By its turn the group had been deleted.
        Err(Stopped::Unfit(Unfit::NoGroup)) => Err(no_such_group()),
        Err(e) => Err(broken(e)),
    }
}

/// 角色或群組寫過了，說一聲（`what` = 改到了什麼）；角色的話，大家能用的功能跟著變（[`crate::features::written`]）。
/// A role or a group was written: it is told (`what` = what was changed), and with a role people's features follow ([`crate::features::written`]).
async fn written(state: &AppState, p: &Provider, role: bool, what: Option<String>) {
    let by = Actor::directory(&p.name).to_string();
    match what.map(|what| (kind(role), format!("{by} {what}"))) {
        told if role => crate::features::written(state, &by, told).await,
        Some((kind, what)) => state.gateway.event(kind, None, None, None, what).await,
        None => {}
    }
}

fn noun(role: bool) -> &'static str {
    if role { "role" } else { "group" }
}

fn no_such_group() -> ScimError {
    ScimError::new(404, None, "No such group.")
}

/// 這個提供者推來的群組要變成角色還是群組。/ Whether this provider's pushed groups become roles or groups.
fn pushes_roles(p: &Provider) -> bool {
    p.scim_groups_as != "group"
}

async fn managed_group(state: &AppState, p: &Provider, id: i64) -> Result<ScimGroupRow, ScimError> {
    db::scim::group(&state.db, p.id, id).await.map_err(internal)?.ok_or_else(no_such_group)
}

async fn list_groups(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<ListQuery>) -> Res {
    let p = provider(&state, &headers).await?;
    let filter = q.filter.as_deref().map(super::parse_filter).transpose()?;
    let rows: Vec<ScimGroupRow> = db::scim::groups(&state.db, p.id)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|g| match &filter {
            None => true,
            Some(Filter::Eq { attr, value }) => match attr.as_str() {
                "displayname" => g.name.eq_ignore_ascii_case(value),
                "externalid" => g.external_id.as_deref() == Some(value.as_str()),
                "id" => g.group_id.to_string() == *value,
                _ => false,
            },
        })
        .collect();
    let without_members = q.excluded_attributes.as_deref().is_some_and(|x| x.split(',').any(|a| a.trim().eq_ignore_ascii_case("members")));
    let (skip, take) = super::page(q.start_index, q.count);
    let base = base(&state, &headers);
    let mut page = Vec::new();
    for g in rows.iter().skip(skip).take(take) {
        let members = if without_members { None } else { Some(managed_members(&state, &p, g.group_id).await?) };
        page.push(group_json(&base, g, members.as_deref()));
    }
    Ok(scim_response(StatusCode::OK, super::list_json(rows.len(), skip, page)))
}

async fn get_group(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, Query(q): Query<ListQuery>) -> Res {
    let p = provider(&state, &headers).await?;
    let g = managed_group(&state, &p, id_of(&id)?).await?;
    let without_members = q.excluded_attributes.as_deref().is_some_and(|x| x.split(',').any(|a| a.trim().eq_ignore_ascii_case("members")));
    let members = if without_members { None } else { Some(managed_members(&state, &p, g.group_id).await?) };
    Ok(scim_response(StatusCode::OK, group_json(&base(&state, &headers), &g, members.as_deref())))
}

/// 這個名稱能不能用：長度，以及還沒有別的角色（或群組）叫這個。/ Whether the name can be used: its length, and no other role (or group) having it.
async fn check_free(state: &AppState, role: bool, name: &str, but: Option<i64>) -> Result<(), ScimError> {
    if name.chars().count() > 64 {
        return Err(ScimError::bad("displayName is at most 64 characters in Telepy."));
    }
    let taken = if role { db::features::name_taken(&state.db, name, but).await } else { db::features::share_group_name_taken(&state.db, name, but).await };
    if taken.map_err(internal)? {
        return Err(ScimError::new(409, Some("uniqueness"), format!("Telepy already has a {} named {name}.", noun(role))));
    }
    Ok(())
}

async fn create_group(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let g = super::group_from_resource(&body_json(&body)?)?;
    // 角色跟角色比名稱，群組跟管理員維護的群組比。/ Roles are named among roles, groups among admin-kept groups.
    let role = pushes_roles(&p);
    check_free(&state, role, &g.display_name, None).await?;
    // 同一個身分提供者不會有兩個同名的對應（中途改了「推送成角色 / 群組」也一樣），不然 displayName 篩選會找到兩個。
    // One provider never maps two groups of the same name (also after switching roles / groups), or a displayName filter
    // would find two.
    let wanted = g.display_name.to_lowercase();
    if db::scim::groups(&state.db, p.id).await.map_err(internal)?.iter().any(|r| r.name.to_lowercase() == wanted) {
        return Err(ScimError::new(409, Some("uniqueness"), format!("This provider already pushed a group named {}.", g.display_name)));
    }
    let description = format!("Managed by {} (SCIM)", p.name);
    let members: Vec<i64> = its_accounts(&state, &p).await?.intersection(&g.members).copied().collect();
    let id = db::scim::create_group(&state.db, p.id, role, &g.display_name, &description, &members, g.external_id.as_deref()).await.map_err(internal)?;
    let with = if members.is_empty() { String::new() } else { format!(" with {}", usernames(&state, &members).await) };
    written(&state, &p, role, Some(format!("created the {} {}{with}", noun(role), quoted(&g.display_name)))).await;
    let row = managed_group(&state, &p, id).await?;
    let members = managed_members(&state, &p, id).await?;
    Ok(scim_response(StatusCode::CREATED, group_json(&base(&state, &headers), &row, Some(&members))))
}

/// 日誌裡的種類：群組跟管理員在網頁上改的一樣；角色是同步自己的。/ The kind of line: a group's is that of a change made on the web, a role's is the sync's own.
fn kind(role: bool) -> &'static str {
    if role { "scim_group" } else { "share_group" }
}

/// PUT / PATCH 之後，從 `was`（改之前它看到的）變成 `g`：改名、externalId、成員。角色的改名和進出是同一行；群組的進出走 [`change`]，自己
/// 有一行。
/// After PUT / PATCH, from `was` (as it saw the group before) to `g`: the name, externalId and members. A role's new name and its comings
/// and goings are one line; a group's members go through [`change`], which writes a line of its own.
async fn store_group(state: &AppState, p: &Provider, row: &ScimGroupRow, was: &ScimGroup, g: &ScimGroup) -> Result<(), ScimError> {
    let (id, role) = (row.group_id, row.is_role());
    let renamed = g.display_name != was.display_name;
    if renamed {
        check_free(state, role, &g.display_name, Some(id)).await?;
    }
    // 進來的只收它管理的帳號；它沒管的成員不在 `was` 裡，所以管理員手動加的人留著。/ Only accounts it manages come in; members it doesn't manage aren't in `was`, so whoever was added by hand stays.
    let mine = its_accounts(state, p).await?;
    let add: BTreeSet<i64> = g.members.difference(&was.members).filter(|id| mine.contains(id)).copied().collect();
    let remove: BTreeSet<i64> = was.members.difference(&g.members).copied().collect();
    let moved = !(add.is_empty() && remove.is_empty());
    let mut changed = Vec::new();
    let done: sqlx::Result<()> = async {
        if renamed {
            let (name, db) = (Some(g.display_name.as_str()), &state.db);
            let there = if role { db::features::update_group(db, id, name, None).await? } else { db::features::update_share_group(db, id, name, None).await? };
            if there {
                changed.push(format!("renamed it to {}", quoted(&g.display_name)));
            }
        }
        db::scim::touch_group(&state.db, p.id, id, g.external_id.as_deref()).await?;
        if role && moved {
            let (added, removed) = db::features::apply_role_delta(&state.db, id, &Vec::from_iter(add.clone()), &Vec::from_iter(remove.clone())).await?.unwrap_or_default();
            changed.extend(membership(state, &added, &removed).await);
        }
        Ok(())
    }
    .await;
    // 後面有一步沒做成，前面改了的也要說。/ What was changed is told even when a later step failed.
    if renamed || moved {
        let what = (!changed.is_empty()).then(|| format!("changed the {} {}: {}", noun(role), quoted(&row.name), changed.join("; ")));
        written(state, p, role, what).await;
    }
    done.map_err(internal)?;
    if moved && !role {
        change(state, p, Change::Members { group: id, edit: MemberEdit::Delta { add, remove } }).await?;
    }
    Ok(())
}

async fn replace_group(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, body: Bytes) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let row = managed_group(&state, &p, id_of(&id)?).await?;
    let g = super::group_from_resource(&body_json(&body)?)?;
    store_group(&state, &p, &row, &as_seen(&state, &p, &row).await?, &g).await?;
    let row = managed_group(&state, &p, row.group_id).await?;
    let members = managed_members(&state, &p, row.group_id).await?;
    Ok(scim_response(StatusCode::OK, group_json(&base(&state, &headers), &row, Some(&members))))
}

async fn patch_group(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, body: Bytes) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let row = managed_group(&state, &p, id_of(&id)?).await?;
    let was = as_seen(&state, &p, &row).await?;
    let g = super::apply_group_patch(&was, &body_json(&body)?)?;
    store_group(&state, &p, &row, &was, &g).await?;
    let row = managed_group(&state, &p, row.group_id).await?;
    let members = managed_members(&state, &p, row.group_id).await?;
    Ok(scim_response(StatusCode::OK, group_json(&base(&state, &headers), &row, Some(&members))))
}

async fn delete_group(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Res {
    let (p, _turn) = changing(&state, &headers).await?;
    let row = managed_group(&state, &p, id_of(&id)?).await?;
    let role = row.is_role();
    if role {
        let gone = db::features::delete_role(&state.db, row.group_id).await.map_err(internal)?;
        written(&state, &p, role, gone.then(|| format!("deleted the role {}", quoted(&row.name)))).await;
        // 別人搶先刪掉的：跟著走的那些也是那個人的事。/ Somebody else was faster: what goes with it is theirs to tell as well.
        if !gone {
            return Err(no_such_group());
        }
        // 指向它的登入規則跟著它走，要說一聲；群組的在 `access_change` 裡，跟刪掉它是一個寫入。
        // The sign-in rules that point at it go with it, and that is told; a group's are taken care of in `access_change`, in the write that deletes it.
        let rules = db::oidc::forget_group(&state.db, row.group_id).await.map_err(internal)?;
        if let Some(line) = rules_ended(rules, Actor::directory(&p.name), noun(role), &row.name) {
            state.gateway.event(kind(role), None, None, None, line).await;
        }
    } else {
        change(&state, &p, Change::DeleteGroup { group: row.group_id }).await?;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scim_user_names_become_telepy_usernames() {
        assert_eq!(telepy_username("alice@corp.example").as_deref(), Some("alice"));
        assert_eq!(telepy_username("CORP\\bob").as_deref(), Some("CORP-bob"));
        assert_eq!(telepy_username("@corp.example"), None);
    }
}
