//! `/api/reverse/user/keys`：使用者金鑰 ViewSet（`UserAuthorizedKeysViewSet`）。

use crate::util::TimeMath;
use crate::util::JsonAt;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use std::collections::BTreeSet;

use super::serialize::user_key_json;
use super::AppJson;
use crate::access_change::{Actor, Doer};
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, keys::UserKey, tunnels::key_pattern, Db};
use crate::device_keys::authorized_keys::{parse_public_key, weak_key_reason};
use crate::device_keys::change::{KeyChange, Of};
use crate::error::{is_unique_violation, ApiError, ApiResult};
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};
use crate::util::{from_to, json_str, quoted, utc_minutes};
use crate::expiry::{check_expiry, parse_expiry};
use chrono::Utc;
use sqlx::SqliteConnection;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(limits))
        .routes(routes!(retrieve, update, replace, destroy))
}

pub fn unique_error(e: sqlx::Error) -> ApiError {
    if is_unique_violation(&e) {
        let msg = crate::error::db_error_message(&e);
        if msg.contains("host_friendly_name") {
            ApiError::field("host_friendly_name", "user keys with this Host Friendly Name already exists.")
        } else {
            ApiError::field("key", "user keys with this SSH Key (public) already exists.")
        }
    } else {
        ApiError::from(e)
    }
}

#[utoipa::path(get, path = "/api/reverse/user/keys", tag = "Reverse Server Keys", security(("bearer" = [])), responses((status = 200, body = Vec<super::schemas::UserKey>)))]
async fn list(State(state): State<AppState>, AuthUser(user): AuthUser, delegated: Delegated) -> ApiResult<Json<Value>> {
    let rows = db::keys::user_keys(&state.db, user.id).await?;
    let groups = db::groups::key_groups_of(&state.db, user.id).await?;
    let mut devices = OwnDevices::load(&state.db, user.id).await?;
    // 限定隧道的 token（`telepy keys`）：別的隧道的名稱不給。/ A tunnel-limited token doesn't learn other tunnels' names.
    devices.0.retain(|(id, _, _)| delegated.allows(*id));
    let tz = state.config.tz_offset_minutes;
    Ok(Json(Value::Array(
        rows.iter()
            .map(|k| {
                let mut v = user_key_json(k, tz);
                put_groups(&mut v, groups.get(&k.id).map(Vec::as_slice).unwrap_or_default());
                v.put("device_of", devices.of(&k.key));
                v
            })
            .collect(),
    )))
}

/// 新增 / 續期金鑰時這個站台的規則，給表單用（一般使用者讀不到網站設定）：`max_days` = 金鑰最長可以用幾天，0 = 不限、
/// 可以不到期；`soon_days` = 到期前幾天開始提醒（`key.expiring`）。
/// The site's rules for a new or renewed key, for the form (people who are not admins cannot read the site settings):
/// `max_days` = the longest a key may live, 0 = no limit and a key may never expire; `soon_days` = how many days
/// ahead the expiry notice (`key.expiring`) goes out.
#[utoipa::path(get, path = "/api/reverse/user/keys/limits", tag = "Reverse Server Keys", security(("bearer" = [])), responses((status = 200, body = super::schemas::UserKeyLimits)))]
async fn limits(State(state): State<AppState>, AuthUser(_user): AuthUser) -> ApiResult<Json<Value>> {
    let max_days = db::settings::user_key_max_days(&state.db).await?;
    Ok(Json(json!({ "max_days": max_days.max(0), "soon_days": crate::webhooks::keys::SOON_DAYS })))
}

/// 自己隧道的裝置金鑰（去掉註解）：標出「這把個人金鑰也是哪條隧道的裝置金鑰」。
/// The user's own tunnels' device keys (comment-free), to mark personal keys that are also a tunnel's key.
struct OwnDevices(Vec<(i64, String, String)>);

impl OwnDevices {
    async fn load(db: &Db, user_id: i64) -> ApiResult<Self> {
        let rows = db::tunnels::owned_device_keys(db, user_id).await?;
        Ok(Self(rows.into_iter().filter_map(|(id, name, key)| parse_public_key(&key).map(|p| (id, name, p.bare))).collect()))
    }

    /// `[{id, name}]`：用這把金鑰當裝置金鑰的隧道。/ The tunnels whose device key this is.
    fn of(&self, key: &str) -> Value {
        let Some(p) = parse_public_key(key) else { return json!([]) };
        Value::Array(self.0.iter().filter(|(_, _, bare)| *bare == p.bare).map(|(id, name, _)| json!({ "id": id, "name": name })).collect())
    }
}

/// 單筆金鑰的 JSON，加上它在哪個金鑰群組、也是哪條隧道的裝置金鑰。/ One key's JSON plus its key group and the tunnels it is the device key of.
async fn key_reply(state: &AppState, k: &UserKey) -> ApiResult<Value> {
    let mut v = user_key_json(k, state.config.tz_offset_minutes);
    put_groups(&mut v, &db::groups::key_groups_of_key(&state.db, k.id).await?);
    v.put("device_of", OwnDevices::load(&state.db, k.user_id).await?.of(&k.key));
    Ok(v)
}

/// 金鑰在哪些群組：`group_ids`（全部，由小到大）與舊的 `group_id`（第一個，沒有 = null；只為相容留著）。
/// The key's groups: `group_ids` (all, ascending) and the older `group_id` (the first, null without; kept for compatibility).
fn put_groups(v: &mut Value, groups: &[i64]) {
    v.put("group_ids", json!(groups));
    v.put("group_id", json!(groups.first()));
}

/// 要把金鑰放進哪些群組。`group_ids`（陣列，整組取代；[] = 都不在）優先；舊的 `group_id`（一個 id 或 null）只在金鑰最多在
/// 一個群組時接受——它在好幾組時，一個值說不清要留哪些，寧可拒絕也不默默拿掉。沒給 = 不動。每個都必須是自己的金鑰群組。
/// Which groups to put the key in. `group_ids` (an array, replacing the set; [] = none) wins; the older `group_id` (one id or
/// null) is taken only while the key is in at most one group — with several, one value cannot say which to keep, so it is
/// refused rather than quietly dropping some. Absent = unchanged. Each must be one of the caller's key groups.
async fn group_choice(state: &AppState, user_id: i64, key_id: Option<i64>, body: &Value) -> ApiResult<Option<Vec<i64>>> {
    let listed = body.get("group_ids").filter(|v| !v.is_null());
    let field = if listed.is_some() { "group_ids" } else { "group_id" };
    let wanted: Vec<i64> = if let Some(v) = listed {
        let list = v.as_array().ok_or_else(|| ApiError::field("group_ids", "Expected a list of key group ids."))?;
        // 去重複用集合：清單的長度只受請求大小限制，逐一比對會是平方。/ Deduplicated through a set: the list is only as
        // short as the request body allows, and comparing each id with all the others is quadratic.
        let mut seen = BTreeSet::new();
        let mut ids = Vec::new();
        for x in list {
            let id = x.as_i64().ok_or_else(|| ApiError::field("group_ids", "Expected a list of key group ids."))?;
            if seen.insert(id) {
                ids.push(id);
            }
        }
        ids
    } else {
        match body.get("group_id") {
            None => return Ok(None),
            Some(v) => {
                if let Some(k) = key_id {
                    if db::groups::key_groups_of_key(&state.db, k).await?.len() > 1 {
                        return Err(ApiError::field("group_id", "This key is in several key groups; send group_ids instead."));
                    }
                }
                match v {
                    Value::Null => vec![],
                    v => vec![v.as_i64().ok_or_else(|| ApiError::field("group_id", "Expected a key group id or null."))?],
                }
            }
        }
    };
    if !wanted.is_empty() {
        // 自己的群組讀一次（最多 `MAX_GROUPS` 個），不是每個 id 查一次。/ The caller's groups are read once (at most
        // `MAX_GROUPS`), not once per id.
        let mine: BTreeSet<i64> = db::groups::key_groups(&state.db, user_id).await?.into_iter().map(|g| g.id).collect();
        if wanted.iter().any(|id| !mine.contains(id)) {
            return Err(ApiError::field(field, "Key group not found."));
        }
    }
    Ok(Some(wanted))
}

/// 金鑰的群組換了：原本的與現在的群組授予的裝置都要同步。/ A key's groups changed: sync the devices of the old and the new ones.
async fn kick_groups(state: &AppState, old: &[i64], new: &[i64]) -> ApiResult<()> {
    for g in old.iter().chain(new).collect::<BTreeSet<_>>() {
        state.device_keys.kick_many(db::groups::key_group_reach(&state.db, *g).await?);
    }
    Ok(())
}

async fn own_key(state: &AppState, user_id: i64, id: i64) -> ApiResult<UserKey> {
    db::keys::user_key_by_id(&state.db, user_id, id).await?.ok_or_else(ApiError::drf_not_found)
}

/// 個人金鑰進得了這個人連得到的每台裝置：加了、換了、改名、改期限、刪了，稽核日誌各有一行。
/// A personal key opens every device its owner reaches: adding, replacing, renaming it, another end and removing it each have a
/// line in the audit log.
async fn tell(change: &mut KeyChange, by: &Actor, did: &str, k: &UserKey, tail: String) -> sqlx::Result<()> {
    change.tell("user_key", &format!("{by} {did} the personal SSH key {}{tail}", quoted(&k.host_friendly_name))).await
}

fn fingerprint(k: &UserKey) -> String {
    parse_public_key(&k.key).map(|p| p.fingerprint).unwrap_or_default()
}

fn end(expires_at: &Option<String>) -> String {
    expires_at.as_deref().map_or_else(|| "no end".to_string(), utc_minutes)
}

/// 改了什麼；它開得了的東西沒有變 = `None`（說明、放在哪個金鑰群組、公鑰的註解不算）。
/// What changed; `None` when nothing about what it opens did (its note, its key groups and the public key's comment don't count).
fn changes(was: &UserKey, is: &UserKey) -> Option<String> {
    let changed: Vec<String> = [
        from_to("name", was.host_friendly_name.as_str(), is.host_friendly_name.as_str(), quoted),
        from_to("key", &fingerprint(was), &fingerprint(is), String::clone),
        from_to("end", &was.expires_at, &is.expires_at, end),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!changed.is_empty()).then(|| changed.join("; "))
}

/// 用 russh 解析公鑰：格式、強度（拒收 DSA / 短 RSA）、與既有金鑰重複（不看 comment）。回傳去掉前後空白的那一行。
/// `owner` 自己隧道的裝置金鑰可以：那台電腦已經是一條隧道，現在也要拿它連別的裝置（gateway 給這把金鑰兩個身分）。
/// 別人的隧道金鑰、任何隧道的服務金鑰、Telepy 的服務金鑰都不行。
/// Parse with russh: format, strength and duplicates (ignoring the comment). Returns the trimmed line. The `owner`'s
/// own tunnel key is fine — that computer is a tunnel already and now also reaches other devices (the gateway gives
/// the key both roles); someone else's tunnel key, a tunnel's service key or Telepy's service key is not.
/// `import-user-keys` 也用這個。/ Shared with `telepy-server import-user-keys`.
pub async fn checked_key(db: &Db, raw: &str, except_id: Option<i64>, owner: i64) -> ApiResult<String> {
    let key = raw.trim();
    let parsed = parse_public_key(key).ok_or_else(|| ApiError::field("key", "Invalid SSH public key. Paste a single line such as \"ssh-ed25519 AAAA… user@host\"."))?;
    if let Some(reason) = weak_key_reason(&parsed) {
        return Err(ApiError::field("key", reason));
    }
    let like = key_pattern(&parsed.bare);
    if db::keys::user_key_bare_taken(db, &like, except_id).await? {
        return Err(ApiError::field("key", "user keys with this SSH Key (public) already exists."));
    }
    if db::tunnels::by_key_prefix(db, &like).await?.is_some_and(|t| t.user_id != owner)
        || db::tunnel_keys::tunnel_by_key_prefix(db, &like).await?.is_some()
    {
        return Err(ApiError::field("key", "This key is already used by a tunnel or by Telepy itself; use a different key."));
    }
    Ok(key.to_string())
}

pub fn validate_full(body: &Value) -> Result<(String, String), ApiError> {
    let mut errors = serde_json::Map::new();
    let name = json_str(body, "host_friendly_name").filter(|s| !s.is_empty());
    let key = json_str(body, "key").filter(|s| !s.is_empty());
    if name.is_none() {
        errors.insert("host_friendly_name".into(), json!(["This field is required."]));
    }
    if key.is_none() {
        errors.insert("key".into(), json!(["This field is required."]));
    }
    match (name, key) {
        (Some(name), Some(key)) if errors.is_empty() => Ok((name, key)),
        _ => Err(ApiError::new(StatusCode::BAD_REQUEST, Value::Object(errors))),
    }
}

/// 驗證過、可以寫進 DB 的新金鑰。/ A new key that passed every check, ready to insert.
pub struct NewKey {
    pub name: String,
    pub key: String,
    pub description: Option<String>,
    /// DB 格式的到期時間。/ Expiry in the DB format.
    pub expires_at: Option<String>,
}

/// 新金鑰的到期時間：沒給 = 站台有上限就用上限，否則不到期。/ A new key's expiry: absent = the site limit when set, else never.
async fn new_key_expiry(db: &Db, given: Option<&Value>) -> ApiResult<Option<String>> {
    let max_days = db::settings::user_key_max_days(db).await?;
    let now = Utc::now();
    let expires = match given {
        Some(v) => check_expiry(parse_expiry(v).map_err(|m| ApiError::field("expires_at", m))?, now, max_days),
        None if max_days > 0 => Ok(Some(now.plus(crate::util::span::days(max_days)))),
        None => Ok(None),
    }
    .map_err(|m| ApiError::field("expires_at", m))?;
    Ok(expires.map(crate::util::db_time))
}

/// `POST /api/reverse/user/keys` 的全部檢查（名稱、公鑰、重複、到期），`import-user-keys` 共用。
/// Every check of `POST /api/reverse/user/keys` (name, key, duplicates, expiry); shared with `import-user-keys`.
pub async fn prepare_new(db: &Db, body: &Value, owner: i64) -> ApiResult<NewKey> {
    let (name, key) = validate_full(body)?;
    let key = checked_key(db, &key, None, owner).await?;
    let description = json_str(body, "description");
    let expires_at = new_key_expiry(db, body.get("expires_at")).await?;
    Ok(NewKey { name, key, description, expires_at })
}

/// 寫入（唯一鍵衝突轉成跟 API 一樣的欄位錯誤）。/ Insert; unique violations become the API's field errors.
pub async fn insert_new(conn: &mut SqliteConnection, user_id: i64, k: &NewKey) -> ApiResult<UserKey> {
    db::keys::user_key_create(conn, user_id, &k.name, &k.key, k.description.as_deref(), k.expires_at.as_deref()).await.map_err(unique_error)
}

#[utoipa::path(post, path = "/api/reverse/user/keys", tag = "Reverse Server Keys", security(("bearer" = [])), request_body = super::schemas::UserKeyWrite, responses((status = 201, body = super::schemas::UserKey), (status = 400, description = "Validation error {field: [message]}", body = Object)))]
async fn create(State(state): State<AppState>, Doer(user, by): Doer, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let mut change = KeyChange::begin(&state, Of::Person(user.id)).await?;
    let new = prepare_new(&state.db, &body, user.id).await?;
    let groups = group_choice(&state, user.id, None, &body).await?.unwrap_or_default();
    let k = insert_new(change.tx().conn(), user.id, &new).await?;
    // 放進金鑰群組：那些群組授予的裝置都會裝上它。/ Into key groups: every device those groups are granted to gets it.
    db::groups::set_key_groups(change.tx(), k.id, &groups).await?;
    let until = if k.expires_at.is_some() { "until " } else { "" };
    tell(&mut change, &by, "added", &k, format!(" ({}), {until}{}", fingerprint(&k), end(&k.expires_at))).await?;
    change.commit(&by).await?;
    kick_groups(&state, &[], &groups).await?;
    state.hub.notify_user(
        user.id,
        &json!({
            "action": "CREATED-USER-KEYS",
            "details": format!("A new user authorized key has been created by {}", user.username),
        }),
    );
    Ok((StatusCode::CREATED, Json(key_reply(&state, &k).await?)))
}

#[utoipa::path(get, path = "/api/reverse/user/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Key id")), responses((status = 200, body = super::schemas::UserKey), (status = 404, body = super::schemas::ErrorBody)))]
async fn retrieve(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let k = own_key(&state, user.id, id).await?;
    Ok(Json(key_reply(&state, &k).await?))
}

#[utoipa::path(patch, path = "/api/reverse/user/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Key id")), request_body = super::schemas::UserKeyPatch, responses((status = 200, body = super::schemas::UserKey), (status = 404, body = super::schemas::ErrorBody)))]
async fn update(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let mut change = KeyChange::begin(&state, Of::Key(id)).await?;
    let was = own_key(&state, user.id, id).await?;
    let groups = group_choice(&state, user.id, Some(id), &body).await?;
    let name = json_str(&body, "host_friendly_name");
    let key = match json_str(&body, "key") {
        Some(k) => Some(checked_key(&state.db, &k, Some(id), user.id).await?),
        None => None,
    };
    let description = body.get("description").map(|v| v.as_str().map(str::to_string));
    // 續期 / 改到期時間（null = 不到期，站台有上限時不行）。/ Renew or change the expiry.
    let expires: Option<Option<String>> = match body.get("expires_at") {
        Some(v) => {
            let max_days = db::settings::user_key_max_days(&state.db).await?;
            let t = check_expiry(parse_expiry(v).map_err(|m| ApiError::field("expires_at", m))?, Utc::now(), max_days).map_err(|m| ApiError::field("expires_at", m))?;
            Some(t.map(crate::util::db_time))
        }
        None => None,
    };
    let k = db::keys::user_key_update(
        change.tx(),
        id,
        name.as_deref(),
        key.as_deref(),
        description.as_ref().map(|d| d.as_deref()),
        expires.as_ref().map(|e| e.as_deref()),
    )
    .await
    .map_err(unique_error)?;
    let old_groups = match &groups {
        Some(groups) => db::groups::set_key_groups(change.tx(), id, groups).await?,
        None => Vec::new(),
    };
    if let Some(changed) = changes(&was, &k) {
        tell(&mut change, &by, "changed", &k, format!(": {changed}")).await?;
    }
    change.commit(&by).await?;
    if let Some(groups) = &groups {
        kick_groups(&state, &old_groups, groups).await?;
    }
    if key.is_some() || expires.is_some() {
        // 公鑰換了：裝置上的舊金鑰換成新的。/ New key material: replace it on every device.
        state.device_keys.kick_many(db::device_keys::tunnels_with_key(&state.db, id).await?);
        // 換了公鑰（舊的那把不在了）、或到期時間改到已經過了：用它登入的筆電 ssh 現在就結束。
        // Another public key (the old one is gone), or an end that has already come: the laptop ssh it signed in ends now.
        crate::access_recheck::kick(&state, None, Some(user.id));
    }
    Ok(Json(key_reply(&state, &k).await?))
}

#[utoipa::path(put, path = "/api/reverse/user/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Key id")), request_body = super::schemas::UserKeyWrite, responses((status = 200, body = super::schemas::UserKey), (status = 404, body = super::schemas::ErrorBody)))]
async fn replace(state: State<AppState>, who: Doer, id: Path<i64>, body: AppJson<Value>) -> ApiResult<Json<Value>> {
    update(state, who, id, body).await
}

#[utoipa::path(delete, path = "/api/reverse/user/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Key id")), responses((status = 204, description = "Deleted"), (status = 404, body = super::schemas::ErrorBody)))]
async fn destroy(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    let mut change = KeyChange::begin(&state, Of::Key(id)).await?;
    let k = own_key(&state, user.id, id).await?;
    // 先記下用到它的裝置：刪掉之後由同步把它從那些裝置移除。/ Devices that must drop this key.
    let tunnels = db::device_keys::tunnels_with_key(&state.db, id).await?;
    db::device_keys::delete_entries_for_key(change.tx(), id).await?;
    db::groups::forget_key(change.tx(), id).await?;
    db::keys::user_key_delete(change.tx(), id).await?;
    tell(&mut change, &by, "removed", &k, format!(" ({})", fingerprint(&k))).await?;
    change.commit(&by).await?;
    state.device_keys.kick_many(tunnels);
    // 用這把金鑰登入的筆電 ssh 現在就結束（不等 10 秒一輪的檢查）。/ The laptop ssh this key signed in ends now (not at the 10 s pass).
    crate::access_recheck::kick(&state, None, Some(user.id));
    state.hub.notify_user(
        user.id,
        &json!({
            "action": "DELETED-USER-KEYS",
            "details": format!("An user authorized key has been deleted by {}", user.username),
        }),
    );
    Ok(StatusCode::NO_CONTENT)
}
