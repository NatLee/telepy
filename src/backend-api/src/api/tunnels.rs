//! `/api/reverse/server/*`：隧道（ReverseServerAuthorizedKeys）ViewSet、dashboard、狀態、
//! 目標使用者名稱查詢、預設使用者名稱、服務金鑰。對應 authorized_keys/views.py。

use crate::util::{JsonAt, Locked};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use super::detached::Told;
use super::notify;
use super::serialize::{endpoint_json, presence_json, tunnel_json, way_in_json};
use super::{tunnel_log, AppJson};
use crate::access_change::{Actor, Doer, Via};
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, tunnels::{Creation, Seen, Tunnel, TunnelPatch, Updated}, users::User};
use crate::device_keys::authorized_keys::parse_public_key;
use crate::gateway::Stored;
use crate::error::{is_unique_violation, ApiError, ApiResult};
use crate::operation::{self, Kind, Refused};
use crate::permissions::{self, Permission};
use crate::ports::Device;
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};
use crate::util::{json_i64, json_str};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(status_ports))
        .routes(routes!(status_latency))
        .routes(routes!(dashboard))
        .routes(routes!(list, create))
        .routes(routes!(retrieve, update, partial_update, destroy))
        .routes(routes!(delete_check))
        .routes(routes!(delete_skip_device))
        .routes(routes!(usernames_for_server))
        .routes(routes!(set_default_username))
        .routes(routes!(pin, unpin))
        .routes(routes!(set_labels))
        .routes(routes!(connections))
        .routes(routes!(probe_now))
}

/// `{port: 連著嗎}`。/ `{port: connected}`.
pub async fn ports_json(state: &AppState) -> ApiResult<Value> {
    let map = state.status.ports_status(&state.db).await?;
    Ok(Value::Object(map.into_iter().map(|(p, v)| (p.to_string(), Value::Bool(v))).collect()))
}

pub fn latency_json(state: &AppState) -> Value {
    let map: BTreeMap<u16, f64> = state.status.latency().into_iter().collect();
    Value::Object(map.into_iter().map(|(p, v)| (p.to_string(), json!(v))).collect())
}

#[utoipa::path(get, path = "/api/reverse/server/status/ports", tag = "Reverse Server Keys", security(("bearer" = [])), responses((status = 200, description = "{\"<reverse_port>\": listening} for every tunnel", body = Object)))]
async fn status_ports(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(ports_json(&state).await?))
}

#[utoipa::path(get, path = "/api/reverse/server/status/latency", tag = "Reverse Server Keys", security(("bearer" = [])), responses((status = 200, description = "{\"<reverse_port>\": rtt_ms}", body = Object)))]
async fn status_latency(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(latency_json(&state)))
}

/// 列表序列化：以預先算好的表避免每列查詢（`tunnel_permission_context`）。
/// 列表多一個 `endpoint`（裝置的公網 IP）：只給 [`permissions::can_see_endpoint`] 允許的人，其他人是 null；
/// 和 `presence`（誰在用：人數給大家，細節給 [`permissions::can_see_presence_details`]）；`shared_with`（分享給誰）只給 owner / ADMIN。
/// `health`（online / degraded / offline / never，見 [`crate::monitor::Health`]）與 `last_seen_at`（離線時最後
/// 一次有連線的時間，連著時 null）不含 IP，所以給所有看得到隧道的人。
async fn list_json(state: &AppState, user_id: i64, is_superuser: bool) -> ApiResult<Vec<Value>> {
    let tunnels = db::tunnels::visible_to(&state.db, user_id).await?;
    let (my_shares, counts) = db::sharing::permission_context(&state.db, user_id).await?;
    let sharees = db::sharing::sharees_of_visible(&state.db, user_id).await?;
    let with_accounts = db::sharing::tunnels_with_allowed_usernames(&state.db, user_id).await?;
    let last = db::tunnel_endpoints::visible_to(&state.db, user_id).await?;
    let live = state.status.endpoints();
    let using = state.presence.by_tunnel();
    let seen = db::tunnel_endpoints::last_seen_visible_to(&state.db, user_id).await?;
    let pins = db::tunnel_tags::pinned_by(&state.db, user_id).await?;
    let my_groups = db::groups::tunnel_group_of(&state.db, user_id).await?;
    let my_expiries = db::sharing::my_expiries(&state.db, user_id).await?;
    let my_share_groups = db::group_shares::my_groups(&state.db, user_id).await?;
    let requests = db::access_requests::pending_counts(&state.db).await?;
    let to_groups = db::group_shares::counts(&state.db).await?;
    let labels = db::tunnel_tags::labels_visible_to(&state.db, user_id).await?;
    let listen = state.status.listen_ports();
    let key_alerts = db::host_keys::tunnels_with_rejected(&state.db).await?;
    let claimed = state.host_keys.claimed_tunnels();
    let installs = db::device_install::all(&state.db).await?;
    let tz = state.config.tz_offset_minutes;
    Ok(tunnels
        .iter()
        .map(|t| {
            let eff = permissions::effective(user_id, t.user_id, my_shares.get(&t.id).map(String::as_str));
            let mut v = tunnel_json(t, eff, counts.get(&t.id).copied().unwrap_or(0), tz);
            v.put("endpoint", if permissions::can_see_endpoint(eff, with_accounts.contains(&t.id), is_superuser) {
                let port = u16::try_from(t.reverse_port).ok();
                endpoint_json(port.and_then(|p| live.get(&p)), last.get(&t.id), &state.geoip)
            } else {
                Value::Null
            });
            // 怎麼連進來（SSH / SSH over WSS）：沒有位址，給每個看得到的人。/ The way in: no address, so for every viewer.
            v.put("way_in", way_in_json(t.way_in.as_deref(), u16::try_from(t.reverse_port).ok().and_then(|p| live.get(&p)), last.get(&t.id)));
            let entries = using.get(&t.id).map(Vec::as_slice).unwrap_or(&[]);
            v.put("presence", presence_json(entries, permissions::can_see_presence_details(eff, is_superuser), &state.geoip));
            let port = u16::try_from(t.reverse_port).ok();
            let listening = port.is_some_and(|p| listen.contains(&p));
            let failures = port.map(|p| state.status.probe_failures(p)).unwrap_or(0);
            let health = crate::monitor::health(listening, failures, listening || seen.contains_key(&t.id));
            v.put("health", json!(health.as_str()));
            v.put("pinned", json!(pins.contains(&t.id)));
            // 我把它放在哪個通道群組（每個人自己的）。/ My tunnel group for it (personal).
            v.put("group_id", json!(my_groups.get(&t.id)));
            // 被分享的人：我的存取到什麼時候（限時分享）。/ For sharees: when my access ends (timed shares).
            v.put("share_expires_at", json!(my_expiries.get(&t.id).map(|e| crate::util::db_to_iso_utc_z(e))));
            // 被分享的人：經由哪個群組拿到的（null = 直接分享給我）；個人群組另外給 id 與主人，讓他能退出。
            // For sharees: the group it comes through (null = shared with me directly); a personal group also gives its
            // id and owner so they can leave it.
            let via = my_share_groups.get(&t.id);
            v.put("share_group", json!(via.map(|g| &g.0)));
            v.put("share_group_id", json!(via.map(|g| g.1)));
            v.put("share_group_owner", json!(via.and_then(|g| g.2.as_ref())));
            // owner / ADMIN：還在等我決定的存取申請。/ Owner / ADMIN: access requests waiting for a decision.
            let decides = eff.is_some_and(|e| e.satisfies(permissions::Permission::Admin));
            v.put("access_requests", json!(if decides { requests.get(&t.id).copied().unwrap_or(0) } else { 0 }));
            // owner / ADMIN（能管分享的人）：分享給誰，給「已分享給 N 人」的 hover；其他人 null。
            // Owner / ADMIN (who manage sharing): who it is shared with, for the "Shared with N" hover; null for everyone else.
            v.put("shared_with", if decides {
                let list = sharees.get(&t.id).map(Vec::as_slice).unwrap_or(&[]);
                let via = |s: &db::sharing::Sharee| s.via_group.as_ref().map(|name| json!({ "name": name }));
                json!(list.iter().map(|s| json!({ "id": s.id, "username": s.username, "permission": s.permission, "is_active": s.is_active, "via_group": via(s) })).collect::<Vec<_>>())
            } else {
                Value::Null
            });
            // 同一群人：分享給幾個群組。裡面還沒有人的群組，上面的名單看不到。/ For the same people: how many groups it is shared with. A group nobody is in yet doesn't show in the list above.
            v.put("shared_group_count", if decides { json!(to_groups.get(&t.id).copied().unwrap_or(0)) } else { Value::Null });
            v.put("labels", json!(labels.get(&t.id).cloned().unwrap_or_default()));
            // 裝置出示了和釘選不同的 host key、正等擁有者確認。/ The device presented a different host key; waiting for review.
            v.put("host_key_changed", json!(key_alerts.contains(&t.id)));
            // 這條隧道指到的機器屬於別的帳號，連線被拒。/ The machine behind this tunnel belongs to another account; refused.
            v.put("device_claimed", json!(claimed.contains(&t.id)));
            // owner / ADMIN：裝置上的名稱（安裝代號）與上次盤點到的舊名稱服務。/ Managers: the install id and older-named services.
            v.put("device_install", if decides { crate::device_install::summary(installs.get(&t.id)) } else { Value::Null });
            v.put("last_seen_at", match (listening, seen.get(&t.id)) {
                (false, Some(at)) => json!(crate::util::db_to_iso_utc_z(at)),
                _ => Value::Null,
            });
            // 裝置說它那邊的通道服務被移除了（`gateway::leave`）；連著的時候不算。時間給每個看得到的人，從哪個位址說的只給
            // 管理通道的人。/ The device said its tunnel service was removed there (`gateway::leave`); not while it is
            // connected. The time is for every viewer, the address it came from only for those who manage the tunnel.
            let left = if listening { None } else { t.left_at.as_deref() };
            v.put("left_at", json!(left.map(crate::util::db_to_iso_utc_z)));
            v.put("left_from", json!(left.filter(|_| decides).and(t.left_from.as_deref())));
            v
        })
        .collect())
}

async fn single_json(state: &AppState, user_id: i64, t: &Tunnel) -> ApiResult<Value> {
    let eff = permissions::effective_for(&state.db, user_id, t).await?;
    let count = db::sharing::sharee_ids(&state.db, t.id).await?.len() as i64;
    let mut v = tunnel_json(t, eff, count, state.config.tz_offset_minutes);
    // 標籤與我的釘選也給單筆（詳細資訊視窗編輯標籤用）。/ Labels and my pin, for the details dialog.
    v.put("labels", json!(db::tunnel_tags::labels_of(&state.db.read, t.id).await?));
    v.put("pinned", json!(db::tunnel_tags::pinned_by(&state.db, user_id).await?.contains(&t.id)));
    v.put("group_id", json!(db::groups::tunnel_group_of(&state.db, user_id).await?.get(&t.id)));
    let live = u16::try_from(t.reverse_port).ok().and_then(|p| state.status.endpoints().get(&p).cloned());
    v.put("way_in", way_in_json(t.way_in.as_deref(), live.as_ref(), db::tunnel_endpoints::of_tunnel(&state.db, t.id).await?.as_ref()));
    // 這條隧道自己的服務金鑰（裝置要授權的那把）：裝置維運的材料，只給 owner / ADMIN。
    // The tunnel's own service key (the one the device authorizes): upkeep material, owner / ADMIN only.
    // 刪除中的通道不給。/ None for a tunnel being deleted.
    let handing = if eff.is_some_and(|e| e.satisfies(Permission::Admin)) { Some(operation::take(&state.db, t, Kind::HandKey).await) } else { None };
    v.put("service_key", match handing {
        Some(Ok(operation)) => json!(crate::ssh::tunnel_keys::for_device(state, &operation).await?),
        Some(Err(Refused::Db(e))) => return Err(e.into()),
        Some(Err(_)) | None => Value::Null,
    });
    Ok(v)
}

/// 清單的選項（query string）。/ Options of the list.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct DashboardOptions {
    accounts: Option<bool>,
}

/// `accounts=true`：每一條多一個 `accounts`（這個人能用的裝置帳號的名稱）——`telepy ls` 要整份清單的，一條一條問
/// `…/{id}/usernames` 會是幾十次請求。網頁不用，所以沒說就不查。
/// `accounts=true`: every tunnel also carries `accounts` (the names of the device accounts this person may use). `telepy ls`
/// wants them for the whole list, which took one `…/{id}/usernames` request per tunnel; the web page does not, so they
/// are only read when asked for.
#[utoipa::path(get, path = "/api/reverse/server/dashboard", tag = "Reverse Server Keys", security(("bearer" = [])), params(("accounts" = Option<bool>, Query, description = "Also give each tunnel's `accounts`: the names of the device accounts the caller may use on it (default false)")), responses((status = 200, description = "Tunnels visible to the user plus live port status and latency", body = super::schemas::Dashboard)))]
async fn dashboard(State(state): State<AppState>, AuthUser(user): AuthUser, d: Delegated, Query(opts): Query<DashboardOptions>) -> ApiResult<Json<Value>> {
    let mut tunnels = restrict(list_json(&state, user.id, user.is_superuser).await?, &d);
    if opts.accounts == Some(true) {
        let accounts = permissions::accounts_by_tunnel(&state.db, user.id).await?;
        for t in &mut tunnels {
            let names = t.get("id").and_then(Value::as_i64).and_then(|id| accounts.get(&id)).map(Vec::as_slice).unwrap_or(&[]);
            t.put("accounts", json!(names));
        }
    }
    Ok(Json(json!({
        "tunnels": tunnels,
        "ports": ports_json(&state).await?,
        "latency": latency_json(&state),
    })))
}

#[utoipa::path(get, path = "/api/reverse/server/keys", tag = "Reverse Server Keys", security(("bearer" = [])), responses((status = 200, body = Vec<super::schemas::Tunnel>)))]
async fn list(State(state): State<AppState>, AuthUser(user): AuthUser, d: Delegated) -> ApiResult<Json<Value>> {
    Ok(Json(Value::Array(restrict(list_json(&state, user.id, user.is_superuser).await?, &d))))
}

/// 有隧道限制的 token 只看得到它那幾條。/ A token limited to some tunnels sees only those.
fn restrict(items: Vec<Value>, d: &Delegated) -> Vec<Value> {
    items.into_iter().filter(|t| t.get("id").and_then(Value::as_i64).is_some_and(|id| d.allows(id))).collect()
}

/// ViewSet.get_object()：只在「我看得到」的集合內找，否則 404。
async fn visible_tunnel(state: &AppState, user_id: i64, id: i64) -> ApiResult<Tunnel> {
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    if permissions::effective_for(&state.db, user_id, &t).await?.is_none() {
        return Err(ApiError::drf_not_found());
    }
    Ok(t)
}

fn unique_error(e: sqlx::Error) -> ApiError {
    if is_unique_violation(&e) {
        let msg = crate::error::db_error_message(&e);
        let (field, label) = if msg.contains("host_friendly_name") {
            ("host_friendly_name", "Host Friendly Name")
        } else if msg.contains("reverse_port") {
            ("reverse_port", "Reverse Port")
        } else {
            ("key", "SSH Key (public)")
        };
        ApiError::field(field, format!("reverse server key with this {label} already exists."))
    } else {
        ApiError::from(e)
    }
}

/// 名稱已被用掉時的訊息（前端改名對話框看 "already exists" 標到欄位上）。/ The "taken" message (the rename dialog looks for "already exists").
pub(crate) const NAME_TAKEN: &str = "reverse server key with this Host Friendly Name already exists.";

/// 新名稱收不收（[`crate::tunnel_names_refused::refusal`]）：規則，再來是管理員的名單（網站設定，用只讀的查詢拿：建立
/// 通道時這裡是在拿著寫入連線的 `decide` 裡問的）。/ May a tunnel be given this name: the rule, then the
/// administrators' list (a site setting, read with a read-only query: creating a tunnel asks from its `decide`, which
/// holds the writer).
pub(crate) async fn name_refusal(state: &AppState, name: &str) -> ApiResult<Option<crate::tunnel_names_refused::Refusal>> {
    let list = db::settings::tunnel_names_refused(&state.db).await?;
    Ok(crate::tunnel_names_refused::refusal(&list, name))
}

/// 新名稱（建立或改名）：[`name_refusal`]，再加上不分大小寫唯一；`except` = 改名時的自己。回錯誤訊息。
/// A new name (create or rename): [`name_refusal`], then unique ignoring case; `except` = the tunnel being renamed.
/// Returns the error message.
pub(crate) async fn new_name_problem(state: &AppState, name: &str, except: Option<i64>) -> ApiResult<Option<&'static str>> {
    if let Some(refusal) = name_refusal(state, name).await? {
        return Ok(Some(refusal.message()));
    }
    if db::tunnels::name_taken_ignoring_case(&state.db, name, except).await? {
        return Ok(Some(NAME_TAKEN));
    }
    Ok(None)
}

/// DRF ModelSerializer 的必填/型別檢查（create 與 PUT 用）。
fn validate_full(body: &Value) -> Result<(String, String, i64), ApiError> {
    let mut errors = serde_json::Map::new();
    let name = json_str(body, "host_friendly_name").filter(|s| !s.is_empty());
    let key = json_str(body, "key").filter(|s| !s.is_empty());
    let port = json_i64(body, "reverse_port");
    if name.is_none() {
        errors.insert("host_friendly_name".into(), json!(["This field is required."]));
    }
    if key.is_none() {
        errors.insert("key".into(), json!(["This field is required."]));
    }
    match port {
        None if body.get("reverse_port").is_none() => {
            errors.insert("reverse_port".into(), json!(["This field is required."]));
        }
        None => {
            errors.insert("reverse_port".into(), json!(["A valid integer is required."]));
        }
        Some(p) if p < 0 => {
            errors.insert("reverse_port".into(), json!(["Ensure this value is greater than or equal to 0."]));
        }
        _ => {}
    }
    match (name, key, port) {
        (Some(name), Some(key), Some(port)) if errors.is_empty() => Ok((name, key, port)),
        _ => Err(ApiError::new(StatusCode::BAD_REQUEST, Value::Object(errors))),
    }
}

#[utoipa::path(post, path = "/api/reverse/server/keys", tag = "Reverse Server Keys", security(("bearer" = [])), request_body = super::schemas::TunnelWrite, responses((status = 201, body = super::schemas::Tunnel), (status = 400, description = "Validation error {field: [message]}; `key` also when the device key is malformed, weak, another tunnel's key, another user's personal key or a service key", body = Object)))]
async fn create(State(state): State<AppState>, Doer(user, by): Doer, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let (name, key, port) = validate_full(&body)?;
    let own_keys = super::device_keys::key_list_choice(&body)?;
    // 新隧道還沒有任何登入帳號，所以預設帳號只能是空的；收任意 id 的話就能指到別人隧道的帳號。
    // A new tunnel has no login accounts yet, so there is nothing a default could name; any id would be someone else's.
    if let Some(uid) = json_i64(&body, "default_username") {
        return Err(not_this_tunnels_account(uid));
    }
    let new = Creation { user_id: user.id, name, key, port, description: json_str(&body, "description"), own_keys, joined: None };
    let read = state.clone();
    let decide = async move {
        if let Some(msg) = new_name_problem(&read, &new.name, None).await? {
            return Err(ApiError::field("host_friendly_name", msg));
        }
        // 跟精靈、一行加入同一套裝置金鑰檢查：公鑰不是祕密，gateway 只認金鑰，別人裝置的金鑰登記在你名下就會被當成你的。
        // The same device-key checks as the wizard and the join: public keys aren't secret and the gateway knows a device
        // by its key alone, so another user's device key registered here would make their device yours.
        if let Some(problem) = super::reverse_keys::device_key_problem(&read, &new.key, new.user_id).await? {
            return Err(ApiError::field("key", problem.message()));
        }
        if db::tunnels::by_port(&read.db, new.port).await?.is_some() {
            return Err(ApiError::field("reverse_port", "reverse server key with this Reverse Port already exists."));
        }
        Ok(new)
    };
    let t = make(&state, by, decide, || ()).await?;
    Ok((StatusCode::CREATED, Json(single_json(&state, user.id, &t).await?)))
}

#[utoipa::path(get, path = "/api/reverse/server/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::Tunnel), (status = 404, body = super::schemas::ErrorBody)))]
async fn retrieve(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = visible_tunnel(&state, user.id, id).await?;
    let mut v = single_json(&state, user.id, &t).await?;
    // 裝置的位址與基本狀況（詳細資訊視窗的「裝置」段落）；看得到的人同列表。/ Addresses and facts, same viewers as the list.
    v.put("endpoint", endpoint_for(&state, user.id, user.is_superuser, &t).await?);
    Ok(Json(v))
}

/// 一條隧道的 `endpoint`（同列表，只給 [`permissions::can_see_endpoint`] 允許的人，否則 null）。
/// One tunnel's `endpoint`, as on the list; null for viewers `can_see_endpoint` refuses.
async fn endpoint_for(state: &AppState, user_id: i64, is_superuser: bool, t: &Tunnel) -> ApiResult<Value> {
    let eff = permissions::effective_for(&state.db, user_id, t).await?;
    let with_accounts = db::sharing::tunnels_with_allowed_usernames(&state.db, user_id).await?.contains(&t.id);
    if !permissions::can_see_endpoint(eff, with_accounts, is_superuser) {
        return Ok(Value::Null);
    }
    let last = db::tunnel_endpoints::of_tunnel(&state.db, t.id).await?;
    // 這個 port 還是它的才算（剛換了號碼的話，那上面是別條通道的連線）。/ Only while the port is still its own (after a change of
    // number another tunnel's connection may be on it).
    let live = u16::try_from(t.reverse_port).ok().filter(|_| state.gateway.ports.current(Device::of(t))).and_then(|p| state.status.endpoints().get(&p).cloned());
    Ok(endpoint_json(live.as_ref(), last.as_ref(), &state.geoip))
}

/// 只有 owner / ADMIN 能動的欄位被改了：裝置金鑰（認得是哪台機器的那把）或隧道號碼。
/// The fields only owner / ADMIN may change: the device key (what identifies the machine) or the tunnel's number.
const IDENTITY_FORBIDDEN: &str = "Only the tunnel owner or an ADMIN sharee can change the device key or the reverse port.";

async fn apply_update(state: &AppState, Doer(user, by): &Doer, headers: &HeaderMap, id: i64, body: Value, partial: bool) -> ApiResult<Json<Value>> {
    let mut t = visible_tunnel(state, user.id, id).await?;
    if !partial {
        validate_full(&body)?;
    }
    let eff = permissions::effective_for(&state.db, user.id, &t).await?;
    if !eff.is_some_and(|e| e.satisfies(Permission::Edit)) {
        return Err(ApiError::detail(StatusCode::FORBIDDEN, "You don't have permission to edit this tunnel."));
    }
    // 照原樣送回來的名稱不是改名：不檢查（可能不合現在的規則），也不寫（不把別人剛改的名字改回去）。/ A name sent back as it
    // was is no rename: not checked (it may break today's rule) and not written (it must not undo someone else's rename).
    let name = json_str(&body, "host_friendly_name").filter(|n| *n != t.host_friendly_name);
    if let Some(n) = name.as_deref() {
        if let Some(msg) = new_name_problem(state, n, Some(t.id)).await? {
            return Err(ApiError::field("host_friendly_name", msg));
        }
    }
    // 照原樣送回來的金鑰也一樣，不算改。/ Likewise a key sent back as it is stored is no change.
    let key = json_str(&body, "key").filter(|k| *k != t.key).map(|k| crate::device_keys::authorized_keys::stored_key(&k));
    let port = json_i64(&body, "reverse_port");
    // 換裝置金鑰 = 把這條隧道指到另一台機器；換號碼也是維運的事。都只給 owner / ADMIN（沿用原值不算改）。
    // A new device key points the tunnel at another machine; the number is upkeep too. Owner / ADMIN only
    // (sending the current value is not a change).
    // 跟存著的原文比（不是修剪過的）：存著的前後帶了空白時，送一把乾淨的就是修正它（gateway 用前綴找金鑰，帶空白的找不到）。
    // Compared with the stored text as it is (not trimmed): when the stored one carries whitespace, sending it clean
    // corrects it (the gateway finds keys by prefix, and one with leading whitespace is never found).
    let changes = |t: &Tunnel| (key.as_deref().is_some_and(|k| k != t.key), port.is_some_and(|p| p != t.reverse_port));
    let (mut key_text_changed, mut port_changed) = changes(&t);
    if (key_text_changed || port_changed) && !eff.is_some_and(|e| e.satisfies(Permission::Admin)) {
        return Err(ApiError::detail(StatusCode::FORBIDDEN, IDENTITY_FORBIDDEN));
    }
    // 換身分：先拿下這條通道，之後都照它那時的樣子決定。/ A change of identity takes the tunnel first; everything below is
    // decided on it as it is then.
    let bare = |k: &str| parse_public_key(k).map(|p| p.bare);
    let mut operation = None;
    if key_text_changed || port_changed {
        let taken = operation::take(&state.db, &t, Kind::Identity).await?;
        // 沒要改的那一樣，等的時候被別人換了也不算要改：照原樣送回來的舊值不能把它換回去；只改註解的，也不能把舊金鑰放回去。
        // What this request did not ask to change stays so when someone else changed it meanwhile: a value sent back as it
        // was must not undo that, and neither may an edit of the comment put the old key back.
        let only_comment = key.as_deref().map(bare) == Some(bare(&t.key)) && bare(&t.key) != bare(&taken.tunnel.key);
        let asked = (key_text_changed && !only_comment, port_changed);
        t = taken.tunnel.clone();
        let now = changes(&t);
        (key_text_changed, port_changed) = (asked.0 && now.0, asked.1 && now.1);
        operation = Some(taken);
    }
    // 只改註解不算換金鑰：不用再驗證、不斷線。/ A comment-only edit is not a new key: no reauth, no disconnect.
    let key_changed = key_text_changed && key.as_deref().and_then(bare) != bare(&t.key);
    if let Some(k) = key.as_deref().filter(|_| key_text_changed) {
        if let Some(problem) = super::reverse_keys::device_key_problem_except(state, k, t.user_id, Some(t.id)).await? {
            return Err(ApiError::field("key", problem.message()));
        }
    }
    if key_changed || port_changed {
        super::mfa::require_reauth(state, headers, user, body.get("reauth")).await?;
    }
    let description = body.get("description").map(|v| v.as_str().map(str::to_string));
    let default_username = body.get("default_username").map(|v| v.as_i64());
    // 金鑰與號碼只寫這個請求真的改了的；沒改的不送，就不會蓋掉別人剛換的。整段跑到完，請求中途斷了也一樣
    // （`detached::to_the_end`）。/ A key or number is written only when this request changed it: one it did not change is
    // left out, so it cannot undo someone else's change. It all runs to the end even if the request goes away
    // (`detached::to_the_end`).
    let change = Change {
        name,
        key: key.filter(|_| key_text_changed),
        port: port.filter(|_| port_changed),
        description,
        default_username,
    };
    let updated = {
        let (state, by) = (state.clone(), by.clone());
        super::detached::to_the_end(async move {
            let _operation = operation;
            // 預設帳號必須是這條隧道自己的帳號（別條的、不存在的回同一個錯，看不出差別），到寫完都是：拿掉帳號的改動排在這前面或後面（`Gate::hold`）。
            // The default account has to be one of this tunnel's own (another tunnel's and a missing one answer alike), and to be so until it is written: a change that
            // removes the account comes before this or after it (`Gate::hold`).
            let turn = if change.default_username.is_some() { Some(state.access.hold().await) } else { None };
            if let Some(Some(uid)) = change.default_username {
                if db::tunnels::username_by_id(&state.db, uid).await?.filter(|u| u.reverse_server_id == id).is_none() {
                    return Ok(Err(not_this_tunnels_account(uid)));
                }
            }
            let written = db::tunnels::update(
                &state.db,
                id,
                TunnelPatch {
                    host_friendly_name: change.name.as_deref(),
                    key: change.key.as_deref(),
                    reverse_port: change.port,
                    description: change.description.as_ref().map(|d| d.as_deref()),
                    default_username_id: change.default_username,
                },
                async |conn: &mut SqliteConnection, was: &Seen, is: &Seen| {
                    let mut lines = state.gateway.event_log().lines();
                    for (kind, line) in tunnel_log::changed(&by, was, is) {
                        lines.tell_about(&mut *conn, by.id(), kind, Some(id), &line).await?;
                    }
                    Ok(lines)
                },
                |before, after| state.publish_destination(Some(Device::of(before)), Some(Device::of(after))),
            )
            .await?;
            drop(turn);
            // 寫入的那一刻名稱被擋（先前問的時候還可以）：一樣回欄位錯誤，什麼都沒寫。/ The name was stopped at
            // the moment of writing (it was fine when asked before): the same field error, and nothing was written.
            let written = match written {
                Ok(written) => written,
                Err(db::tunnels::NameStopped::Taken) => return Ok(Err(ApiError::field("host_friendly_name", NAME_TAKEN))),
                Err(db::tunnels::NameStopped::Refused(refusal)) => return Ok(Err(ApiError::field("host_friendly_name", refusal.message()))),
            };
            let Some(Updated { before, after, told: lines, published: withdrawn }) = written else { return Ok(Err(ApiError::drf_not_found())) };
            // 金鑰或號碼換了：舊目的地的連線斷掉（舊金鑰的不該留著，新號碼要等裝置重連才生效）。/ The key or the number changed: the old destination's connections
            // are dropped (the old key's must not linger, and a new number takes effect when the device reconnects).
            if Device::of(&before) != Device::of(&after) {
                state.gateway.cut(withdrawn, if before.reverse_port != after.reverse_port { "reverse port changed" } else { "device key changed" }).await;
            }
            lines.committed().await;
            Ok(Ok(after))
        })
        .await
        .unwrap_or_else(stopped)
        .map_err(unique_error)??
    };
    notify::tunnel_updated(state, &updated).await?;
    Ok(Json(single_json(state, user.id, &updated).await?))
}

/// 一次更新要寫的欄位（帶得進背景 task 的版本）。/ The fields an update writes (owned, so a task can carry them).
struct Change {
    name: Option<String>,
    key: Option<String>,
    port: Option<i64>,
    description: Option<Option<String>>,
    default_username: Option<Option<i64>>,
}

/// 建一條通道，它的 port 換到它手上。`decide` 在輪到它寫的時候才決定要建什麼、能不能建（[`db::tunnels::create_and`]），
/// `committed` 跟提交同一步（用掉精靈的代碼），`by` 是要它的人。跑到完（`detached::to_the_end`）：請求中途斷了，不是什麼都沒建，就是整條建好。
/// Make a tunnel and hand its port to it. `decide` settles what to make, and whether it may be, once it is its turn to
/// write ([`db::tunnels::create_and`]); `committed` is part of the committing step (it spends the wizard's token); `by` is who
/// asked for it. Runs to the end (`detached::to_the_end`): a request that goes away leaves either no tunnel or a whole one.
pub(crate) async fn make(state: &AppState, by: Actor, decide: impl Future<Output = ApiResult<Creation>> + Send + 'static, committed: impl FnOnce() + Send + 'static) -> ApiResult<Tunnel> {
    let state = state.clone();
    let made = super::detached::to_the_end(async move {
        let tell = async |conn: &mut SqliteConnection, t: &Tunnel| {
            // 新的通道只有自己加進來的（[`Creation::joined`]）才已經有預設帳號。/ Of the new ones, only one that joined by itself has a default account already ([`Creation::joined`]).
            let joined = db::tunnels::seen(&mut *conn, t.id).await?.and_then(|seen| seen.account);
            let owner = tunnel_log::somebody_elses(&state.db, &by, t).await?;
            let mut lines = state.gateway.event_log().lines();
            lines.tell(&mut *conn, "tunnel_created", Some(t.id), &tunnel_log::created(&by, t, owner.as_deref(), joined.as_deref())).await?;
            crate::device_keys::change::came_with(&by, conn, &mut lines, t).await?;
            Ok(lines)
        };
        let (t, lines, withdrawn) = db::tunnels::create_and(&state.db, decide, tell, |t| {
            committed();
            state.publish_destination(None, Some(Device::of(t)))
        })
        .await?;
        state.gateway.cut(withdrawn, "a new tunnel took this reverse port").await;
        lines.committed().await;
        state.device_keys.kick(t.id);
        if let Err(e) = notify::tunnel_updated(&state, &t).await {
            tracing::warn!(tunnel_id = t.id, error = %e, "a new tunnel's pages could not be told");
        }
        Ok(t)
    });
    made.await.unwrap_or_else(|e| Err(ApiError::internal(format!("The work stopped unexpectedly: {e}"))))
}

/// [`super::detached::to_the_end`] 的 task 自己停了（panic、runtime 關了）。/ The task of `to_the_end` stopped by itself.
fn stopped<T>(e: tokio::task::JoinError) -> sqlx::Result<T> {
    Err(sqlx::Error::Protocol(format!("the change stopped before it finished: {e}")))
}

#[utoipa::path(put, path = "/api/reverse/server/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::TunnelWrite, responses((status = 200, body = super::schemas::Tunnel), (status = 403, description = "Needs EDIT permission; a new device key or reverse port needs owner / ADMIN and, with a second factor, `reauth` (reauth_required)", body = super::schemas::MfaError), (status = 404, body = super::schemas::ErrorBody)))]
async fn update(State(state): State<AppState>, who: Doer, headers: HeaderMap, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    apply_update(&state, &who, &headers, id, body, false).await
}

#[utoipa::path(patch, path = "/api/reverse/server/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::TunnelPatch, responses((status = 200, body = super::schemas::Tunnel), (status = 403, description = "Needs EDIT permission; a new device key or reverse port needs owner / ADMIN and, with a second factor, `reauth` (reauth_required)", body = super::schemas::MfaError), (status = 404, body = super::schemas::ErrorBody)))]
async fn partial_update(State(state): State<AppState>, who: Doer, headers: HeaderMap, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    apply_update(&state, &who, &headers, id, body, true).await
}

/// 碰得到這條隧道的有效 grant。不限隧道的只算看得到這條隧道的人的（其他人的授權本來就碰不到它）。
/// Active grants that reach the tunnel; unrestricted ones only for people who can see it.
async fn affected_grants(state: &AppState, t: &Tunnel, audience: &[i64]) -> ApiResult<Vec<(db::oauth::GrantOverview, crate::oauth::Coverage)>> {
    Ok(db::oauth::active_grant_overview(&state.db)
        .await?
        .into_iter()
        .filter_map(|g| {
            let coverage = crate::oauth::coverage(g.tunnel_id_list().as_deref(), t.id)?;
            (coverage != crate::oauth::Coverage::All || audience.contains(&g.user_id)).then_some((g, coverage))
        })
        .collect())
}

/// 刪除前的檢查與刪除本身都要 owner / ADMIN。/ Both the check and the delete need owner / ADMIN.
async fn deletable_tunnel(state: &AppState, user_id: i64, id: i64) -> ApiResult<Tunnel> {
    let t = visible_tunnel(state, user_id, id).await?;
    if !permissions::check_share_access(&state.db, user_id, &t).await? {
        return Err(ApiError::detail(StatusCode::FORBIDDEN, "You don't have permission to delete this tunnel."));
    }
    Ok(t)
}

/// 刪隧道前給使用者看的清單：誰會失去存取、裝置上 Telepy 裝過哪些金鑰、哪些 MCP 授權 / AI session 受影響。
/// 只讀 DB 與記憶體狀態（不連裝置），所以開對話框很快。
/// What deleting the tunnel touches: people, keys Telepy installed on the device, MCP grants and AI sessions.
/// DB and in-memory state only (no device round-trip), so the dialog opens fast.
#[utoipa::path(get, path = "/api/reverse/server/{id}/delete-check", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "What a delete would affect", body = super::schemas::TunnelDeleteCheck), (status = 403, description = "Needs ADMIN / owner", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn delete_check(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = deletable_tunnel(&state, user.id, id).await?;
    let accounts: Vec<String> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.username).collect();
    let sharees = db::sharing::for_tunnel(&state.db, t.id).await?;
    let audience = notify::tunnel_audience(&state, &t).await?;
    let using = state.presence.for_tunnel(t.id);
    let lan_hosts = db::lan::hosts_for_tunnel(&state.db, t.id).await?.len();
    let keys = crate::device_keys::installed_summary(&state.db, t.id).await?;
    let grants: Vec<Value> = affected_grants(&state, &t, &audience)
        .await?
        .into_iter()
        .map(|(g, coverage)| {
            let mine = g.user_id == user.id;
            // `telepy login` 的登入跟 MCP app 分開說，欄位同 `/api/oauth/grants`。/ A `telepy login` sign-in is told apart
            // from an MCP app, with the fields of `/api/oauth/grants`.
            let cli_host = crate::oauth::cli_host(&g.client_name);
            json!({
                "id": g.id,
                "client_name": g.client_name,
                "kind": if cli_host.is_some() { "cli" } else { "app" },
                "cli_host": cli_host,
                "device": g.device,
                "user": { "id": g.user_id, "username": g.username },
                "mine": mine,
                "coverage": coverage.as_str(),
                "other_tunnels": match coverage {
                    crate::oauth::Coverage::Shared(n) => n,
                    _ => 0,
                },
                "can_revoke": crate::oauth::may_revoke_whole(mine, user.is_superuser, coverage),
            })
        })
        .collect();
    let tz = state.config.tz_offset_minutes;
    let sessions: Vec<Value> = state.ai.list().iter().filter(|s| s.tunnel_id == t.id).map(|s| super::ai::session_json(s, tz)).collect();
    // 同一台機器上的其他隧道（釘選了同一把 host key）：是最後一條時，刪除對話框預設一併移除服務金鑰，
    // 否則機器留在 Telepy 裡卻沒有主人，誰指一條隧道過去都能用那把金鑰登入。
    // Other tunnels on the same machine (same pinned host key): when this is the last one, the dialog defaults to
    // removing the service key too — otherwise the machine stays reachable with Telepy's key and has no owner.
    let on_machine = db::host_keys::same_machine(&state.db, t.id).await?;
    let mut same_machine = Vec::new();
    for c in &on_machine {
        if let Some(other) = db::tunnels::by_id(&state.db, c.tunnel_id).await? {
            if permissions::effective_for(&state.db, user.id, &other).await?.is_some() {
                same_machine.push(json!({ "id": other.id, "name": other.host_friendly_name }));
            }
        }
    }
    // 一行指令安裝留在裝置上的移除腳本（有安裝代號用代號的名字，更早的用隧道編號）。
    // The uninstall script a one-command install leaves on the device (named after the install id, or the tunnel id before that).
    let uninstall = match db::device_install::get(&state.db, t.id).await? {
        // 新格式沒有另外的移除腳本：啟動腳本的 uninstall。盤點看得出是哪一種。/ The settings layout has no script
        // of its own for this: the launcher's `uninstall`. The survey says which layout it is.
        Some(r) => match crate::device_install::settings_launcher(r.survey.as_deref(), &r.install_id) {
            Some(launcher) => format!("sh {launcher} uninstall"),
            None => format!("~/.ssh/{}", crate::device_install::names::Names::new(&r.install_id).uninstall()),
        },
        None => format!("~/.ssh/telepy-uninstall-{}.sh", t.id),
    };
    let online = crate::device_keys::online(&state, t.reverse_port);
    Ok(Json(json!({
        "tunnel": { "id": t.id, "name": t.host_friendly_name, "reverse_port": t.reverse_port },
        "uninstall_script": uninstall,
        "online": online,
        // 裝置說過它那邊的服務已經移除（清單上的同一個記號）：那就不必再叫人去裝置上跑移除了。連著的時候不算。
        // The device said its service was removed there (the list's own mark), so nobody has to be sent to run the
        // uninstall on it. Not while it is connected.
        "left_at": t.left_at.as_deref().filter(|_| !online).map(crate::util::db_to_iso_utc_z),
        "last_on_machine": on_machine.is_empty(),
        "same_machine": same_machine,
        "accounts": accounts,
        "sharees": sharees.iter().map(|s| json!({ "id": s.shared_with_id, "username": s.username, "permission": s.permission_type, "is_active": s.is_active })).collect::<Vec<_>>(),
        "in_use": crate::presence::distinct_users(&using),
        "lan_hosts": lan_hosts,
        "device_keys": keys,
        "grants": grants,
        "ai_sessions": sessions,
    })))
}

/// 刪除選項（query string）；沒帶 = 移除 Telepy 裝過的金鑰、不撤銷授權。這條隧道自己的服務金鑰一律移掉。
/// Delete options; omitted = remove installed keys, keep grants. The tunnel's own service key always goes.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub(crate) struct DeleteOptions {
    pub(crate) remove_device_keys: Option<bool>,
    pub(crate) revoke_grants: Option<bool>,
    /// 逗號分隔的 grant id：整個撤銷（不只拿掉這條隧道）。/ Comma-separated grant ids to revoke entirely.
    pub(crate) revoke_grant_ids: Option<String>,
    /// 也把裝置上跑這條隧道的服務移除（每種安裝方式都試）。/ Also remove the tunnel's service from the device.
    pub(crate) remove_service: Option<bool>,
    /// 看裝置時斷了、也沒有找到可以停的服務：停下來，什麼都不從 Telepy 刪（409 `device_not_seen`）。沒帶 = 照刪（舊的
    /// client 不會問人）。/ When the look at the device broke off with no service found to stop: stop there, with nothing
    /// deleted from Telepy (409 `device_not_seen`). Omitted = delete all the same (older clients cannot ask).
    pub(crate) stop_when_unseen: Option<bool>,
}

#[utoipa::path(delete, path = "/api/reverse/server/keys/{id}", tag = "Reverse Server Keys", security(("bearer" = [])), params(
    ("id" = i64, Path, description = "Tunnel id"),
    ("remove_device_keys" = Option<bool>, Query, description = "Remove the keys Telepy installed on the device (default true; needs the device online)"),
    ("revoke_grants" = Option<bool>, Query, description = "Revoke the MCP authorizations restricted to this tunnel alone (default false; the tunnel is always dropped from restricted authorizations)"),
    ("revoke_grant_ids" = Option<String>, Query, description = "Comma-separated grant ids from the delete check to revoke entirely; only those with can_revoke (your own, admins, or limited to this tunnel) are honoured"),
    ("remove_service" = Option<bool>, Query, description = "Also remove what runs the tunnel on the device (one-command install, systemd, launchd, cron / background loop, Docker, ssh / autossh scripts, Windows tasks / services / loops) with its files and logs; every login account is tried, root first (default false; needs the device online)"),
    ("stop_when_unseen" = Option<bool>, Query, description = "When the look at the device breaks off (dropped, no answer, timed out) with no service found to stop, stop with 409 `device_not_seen` and nothing deleted from Telepy, instead of deleting all the same (default false)"),
), responses((status = 200, description = "Deleted (usernames, shares, LAN hosts cascade; AI sessions closed; the device is disconnected). Body = what was cleaned up. With `Accept: text/event-stream` the steps arrive while it runs: `event: step` (as in `steps`, plus `state: active` when one starts, with `secs` = its longest wait), then one `event: result` with `{status, body}`", body = super::schemas::TunnelDeleteReport), (status = 403, description = "Needs ADMIN / owner", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "`device_not_seen` (with `stop_when_unseen`): nothing was deleted from Telepy; `accounts` says where each look broke off", body = super::schemas::ErrorBody)))]
async fn destroy(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>, Query(opts): Query<DeleteOptions>, headers: HeaderMap) -> Response {
    // 一兩分鐘的事：在自己的 task 裡做完，前面的代理放棄這個請求也不會停在半路（見 `super::detached`）。
    // A minute or two of work: it runs to the end even when a proxy in front gives up on the request.
    let st = state.clone();
    let user_id = user.id;
    super::detached::run_with_steps(&state, user_id, &headers, ("tunnel.delete", StatusCode::OK), Some(id), |told| async move { destroy_now(&st, &user, id, opts, &by, told).await }).await
}

/// 要人確認身分的通道，委派的憑證連 session 都開不了，也刪不了：只有人在網頁上能刪（REST、`telepy rm`、MCP 都過這一關）。
/// A tunnel that asks people to confirm it's them: a handed-out credential opens no session on it and does not delete it
/// either. Only a person in the web app does (REST, `telepy rm` and MCP all pass through here).
fn step_up_refusal(t: &Tunnel, by: &Actor) -> ApiResult<()> {
    if t.require_step_up && by.via != Via::Web {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!({ "error": format!("\"{}\" asks people to confirm it's them, which a token or an app can't do: delete it in the Telepy web app.", t.host_friendly_name), "code": "step_up_required" }),
        ));
    }
    Ok(())
}

/// 看裝置時斷了：通道還在，說出是哪個帳號、斷在哪，由人決定再試還是照刪。/ The look at the device broke off: the tunnel
/// is still there; which account and where it broke off, for a person to decide between another try and deleting anyway.
fn not_seen(t: &Tunnel, why: &str, p: &crate::tunnel_service::Prepared) -> ApiError {
    let accounts: Vec<Value> = p.interrupted().iter().map(|a| json!({ "account": a.account, "error": a.error })).collect();
    ApiError::new(
        StatusCode::CONFLICT,
        json!({
            "error": format!("\"{}\" was not deleted: Telepy could not finish looking at the device ({why}), so what runs the tunnel may still be there.", t.host_friendly_name),
            "code": "device_not_seen",
            "accounts": accounts,
        }),
    )
}

/// Telepy 自己這邊沒刪成（存不進去）：通道還在，在裝置上做過什麼、接下來怎麼辦也說出來。/ Telepy's own part failed (it couldn't be saved): the tunnel is still there, and
/// what was done on the device by then is said, with what to do next.
fn not_deleted(t: &Tunnel, service: Option<&crate::tunnel_service::Removal>, keys: &crate::device_keys::Cleanup) -> ApiError {
    let done = done_by_then(service, keys);
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({ "error": format!("\"{}\" was not deleted: Telepy could not save it.{done}", t.host_friendly_name), "code": "not_deleted" }),
    )
}

/// 在裝置上做過的，看到什麼說什麼：裝置自己斷了線，跑通道的東西才算不在了；拿掉一部分、還連著的（要 root 的那些還在），只說可能。還連著才進得去放回金鑰。
/// What was done on the device, as far as it was seen: what ran the tunnel is gone only once the device dropped by itself; with some of it taken away and the device still
/// connected (what needs root is still there) it only may be. Keys can be put back only while it is connected.
fn done_by_then(service: Option<&crate::tunnel_service::Removal>, keys: &crate::device_keys::Cleanup) -> String {
    const NEXT: &str = "delete the tunnel again, or set it up on the device again.";
    let stopped = service.is_some_and(|s| s.stopped);
    let taken_apart = service.is_some_and(|s| s.launched || s.accounts.iter().flat_map(|a| &a.items).any(|i| i.kind == "removed"));
    let keys_off = keys.keys_removed > 0 || keys.accounts.iter().any(|a| a.service_key_removed);
    let mut said = String::new();
    if stopped {
        said.push_str(&format!(" What ran the tunnel on the device is gone already: {NEXT}"));
    } else if taken_apart {
        said.push_str(&format!(" Part of what runs the tunnel on the device may be gone already: {NEXT}"));
    }
    if keys_off && !stopped {
        said.push_str(" Telepy is trying to put back the keys it had taken off the device.");
    }
    said
}

/// 刪除本身（REST 與 MCP 的 `delete_tunnel` 共用；兩邊都讓它在自己的 task 裡跑到完）。裝置上的服務與金鑰同時清，服務一停就
/// 從 Telepy 刪掉，最後才看它會不會又來：看的那十幾秒只決定報告怎麼寫，不該擋著刪除。
/// The delete itself, shared by REST and MCP's `delete_tunnel`; both let it run to the end in a task of its own. The
/// service and the keys on the device are cleaned side by side, Telepy's own part follows as soon as the service is
/// down, and only then is the device watched for coming back: those seconds decide what the report says, nothing else,
/// so the delete does not wait for them.
pub(crate) async fn destroy_now(state: &AppState, user: &User, id: i64, opts: DeleteOptions, by: &Actor, told: Told) -> ApiResult<Json<Value>> {
    let state = state.clone();
    let t = deletable_tunnel(&state, user.id, id).await?;
    step_up_refusal(&t, by)?;
    let operation = operation::take(&state.db, &t, Kind::Delete).await?;
    let t = operation.tunnel.clone();
    let audience = notify::tunnel_audience(&state, &t).await?;
    let owner = tunnel_log::somebody_elses(&state.db, by, &t).await?;
    let accounts: Vec<String> = db::tunnels::usernames_for_tunnel(&state.db, t.id).await?.into_iter().map(|u| u.username).collect();
    // 要整個撤銷的 grant：只接受碰得到這條隧道、而且這個人可以撤銷的。/ Only grants that reach the tunnel and may be revoked.
    let requested: BTreeSet<i64> = opts.revoke_grant_ids.as_deref().unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let revoke: BTreeSet<i64> = affected_grants(&state, &t, &audience)
        .await?
        .into_iter()
        .filter(|(g, c)| requested.contains(&g.id) && crate::oauth::may_revoke_whole(g.user_id == user.id, user.is_superuser, *c))
        .map(|(g, _)| g.id)
        .collect();
    let steps = DeleteSteps { state: &state, user: user.id, tunnel: t.id, told, done: Default::default() };
    let device = DeviceSide { state: &state, tunnel: &t, accounts: &accounts, operation: &operation, steps: &steps };
    // 裝置的部分要趁通道還連著時做（之後裝置就被踢掉了）。/ The device's part goes while the tunnel is still up.
    let logins = device.log_in(opts.remove_service.unwrap_or(false)).await;
    // 金鑰等到確定會刪下去才動：停下來問人的話，通道要能再試一次，而服務金鑰一拿掉就再也登不進去。
    // The keys wait until it is certain that the delete goes on: when it stops to ask, the tunnel must be there for another
    // try, and without the service key nobody logs in again.
    let going_on = tokio::sync::Notify::new();
    let cleaned = tokio::try_join!(device.clean_service(logins, opts.stop_when_unseen.unwrap_or(false), &going_on), async {
        going_on.notified().await;
        Ok(device.clean_keys(opts.remove_device_keys.unwrap_or(true)).await)
    });
    let (service, cleanup) = match cleaned {
        Ok(both) => both,
        Err(refusal) => {
            // 先放掉這條通道，才叫頁面重新讀。/ Let the tunnel go, then have the pages read again.
            crate::device_install::finish(&state, operation).await;
            return Err(refusal);
        }
    };
    let mut service = device.stop(service).await;
    let stopped_at = tokio::time::Instant::now();
    let watched = service.as_ref().is_ok_and(|s| s.stopped);
    // 刪掉之前就開始聽，被拒的那一下才不會漏掉。/ Listened to from before the rows go, so no refused attempt is missed.
    let mut refused = state.gateway.refused_keys();
    steps.start("telepy", json!({}));
    let skipped = operation.skipped_by().filter(|_| steps.left_undone()).map(|who| who.to_string());
    // 通道、它的 token、只為它存在的登入，和說這些的每一行，一起成立或一起沒發生。/ The tunnel, its tokens, the sign-ins that were for it alone and every
    // line about them hold together, or none of it happened.
    let tell = async |conn: &mut SqliteConnection, gone: &Tunnel| {
        let mut lines = state.gateway.event_log().lines();
        lines.tell(&mut *conn, "tunnel_deleted", Some(id), &tunnel_log::deleted(by, gone, owner.as_deref(), cleanup.keys_left, skipped.as_deref())).await?;
        let tokens = super::machine_tokens::revoke_for_tunnel(&state, &mut *conn, &mut lines, id, by).await?;
        let sign_ins = super::oauth::detach_tunnel(&state, conn, &mut lines, gone, by, opts.revoke_grants.unwrap_or(false), &revoke).await?;
        Ok((lines, tokens, sign_ins))
    };
    let deleted = async {
        // 列會跟著通道刪掉，檔案等真的刪成了才刪：沒刪成的通道，錄影還在。/ Their rows go with the tunnel; the files only once it is really deleted, so that a tunnel that
        // stays keeps its recordings.
        let recordings = db::recordings::for_tunnel(&state.db, id).await?;
        let gone = crate::access_change::delete_tunnel(&state, id, tell, || state.publish_destination(Some(Device::of(&t)), None)).await?;
        Ok::<_, sqlx::Error>(gone.map(|gone| (gone, recordings)))
    };
    let deleted = match deleted.await {
        Ok(deleted) => deleted,
        Err(e) => {
            tracing::error!(tunnel = id, error = %e, "a tunnel was not deleted: its own part could not be saved");
            // 先放掉這條通道，同步才肯碰它；拿掉的金鑰放回去，不等下一輪。/ Let the tunnel go first, or the sync leaves it alone; the keys taken off are put back without waiting
            // for its next round.
            crate::device_install::finish(&state, operation).await;
            state.device_keys.kick(id);
            return Err(not_deleted(&t, service.as_ref().ok(), &cleanup));
        }
    };
    let (((lines, tokens, (signed_out, detached)), withdrawn), recordings) = deleted.ok_or_else(ApiError::drf_not_found)?;
    // 刪成了，之後的都是收尾，沒有一步停得下來。記憶體裡的先忘掉（token、金鑰、釘選的 host key、在裝置上看過的：這台機器從此沒有主人），再斷線：裝置的通道不等
    // agent 的 session 和瀏覽器，那些要等別人回答才關得掉。
    // It is deleted, and nothing after this can stop. What memory holds is forgotten first (tokens, keys, the pinned host keys, what was seen on the device: the machine
    // has no owner any more), then connections are cut: the device's tunnel doesn't wait for the agents' sessions and browsers, which close only once somebody else has
    // answered.
    state.api_tokens.invalidate();
    state.tunnel_keys.forget(id);
    state.host_keys.invalidate(id);
    state.device_keys.forget_tunnel(Device::of(&t));
    // 斷了幾條，算進報告的「原本連著」。/ What it cut counts in the report's "was connected".
    let (ai_closed, disconnected) = tokio::join!(crate::ai::close_for_tunnel(&state, id, crate::ai::CloseReason::TunnelDeleted), state.gateway.cut(withdrawn, "the tunnel was deleted"));
    super::machine_tokens::after_revoking(&state, &tokens).await;
    for grant in &signed_out {
        crate::ai::close_for_grant(&state, *grant, crate::ai::CloseReason::Revoked).await;
    }
    // 到這裡才忘：只看這條通道的 webhook，也該聽到上面那些 session 結束了。/ Only now: a webhook for this tunnel alone should still hear that those sessions ended.
    state.webhooks.invalidate();
    lines.committed().await;
    crate::recording::unlink_all(&state, id, &recordings).await;
    let revoked = signed_out.len();
    steps.end("telepy", "done", json!({ "ai_sessions": ai_closed, "revoked": revoked, "detached": detached }));
    steps.start("disconnect", json!({}));
    steps.end("disconnect", "done", json!({ "was_connected": disconnected > 0 }));
    tracing::info!(tunnel = t.id, name = %t.host_friendly_name, keys_left = cleanup.keys_left, revoked, detached, ai_closed, disconnected, "tunnel deleted");
    state.hub.notify_users(
        audience,
        &json!({
            "action": "UPDATED-TUNNELS",
            "details": format!("Tunnel '{}' has been updated", t.host_friendly_name),
            "tunnel_id": t.id,
        }),
    );
    // 報告說兩次：開始看之前一次（只差「它有沒有又來」），做完再一次。看的那段時間人可以先走，要自己動手的事（要 root 的
    // 指令、沒清成的帳號、還留著的金鑰）只寫在報告裡，通道刪掉之後也查不回來。/ The report is told twice: once before the
    // watch (all but whether the device comes back) and once at the end. A person may leave during the watch, and what is
    // left to do by hand (commands that need root, accounts that failed, keys still there) is only in the report, with
    // no tunnel left to look it up from afterwards.
    let report = |service: Option<&crate::tunnel_service::Removal>| {
        json!({
            "deleted": true,
            "online": cleanup.online,
            "accounts": cleanup.accounts,
            "keys_left": cleanup.keys_left,
            "grants_revoked": revoked,
            "grants_detached": detached,
            "ai_sessions_closed": ai_closed,
            "device_disconnected": disconnected > 0,
            "service": service,
            "steps": steps.report(),
        })
    };
    if let Some(service) = service.as_mut().ok().filter(|_| watched) {
        let until = crate::tunnel_service::watch_until(stopped_at);
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        // 停了之後還有連線可斷：停與刪之間它又連上了（這時就知道了，先說的那份報告也照實寫）。/ A connection to cut although
        // it had stopped: it got in again between the stop and the delete (known by now, so the report told first says so).
        service.came_back = disconnected > 0;
        steps.start("watch", json!({ "secs": left.as_secs_f64().ceil() as u64, "report": report(Some(service)) }));
        service.came_back = service.came_back || crate::tunnel_service::comes_back(&t, &mut refused, until).await;
        tracing::info!(tunnel = t.id, came_back = service.came_back, "deleted tunnel watched");
        if service.came_back {
            steps.end("watch", "failed", json!({ "reason": "came_back" }));
        } else {
            steps.end("watch", "done", json!({}));
        }
    }
    let service = match service {
        Ok(service) => {
            if !watched {
                steps.end("watch", "skipped", json!({ "reason": "not_stopped" }));
            }
            Some(service)
        }
        Err(reason) => {
            steps.end("watch", "skipped", json!({ "reason": reason }));
            None
        }
    };
    Ok(Json(report(service.as_ref())))
}

/// 為什麼沒有動裝置上的服務：`off`（沒要求）、`offline`、`forced`（被叫跳過）。/ Why the service on the device was left
/// alone: `off` (not asked for), `offline`, `forced` (told to skip the device).
type Untouched = &'static str;

/// 刪除在裝置上的那幾步。每一步都跟「跳過裝置」賽跑（`operation::skip_device`）：被叫跳過就不再等裝置，Telepy 自己的部分照做。
/// The steps of a delete that are on the device. Each races "skip the device" (`operation::skip_device`): once told,
/// Telepy stops waiting for the device and does its own part.
struct DeviceSide<'a> {
    state: &'a AppState,
    tunnel: &'a Tunnel,
    accounts: &'a [String],
    operation: &'a operation::Operation,
    steps: &'a DeleteSteps<'a>,
}

impl DeviceSide<'_> {
    /// 移除服務要用的登入，全部先登入好（金鑰同時在清，拿掉之後就進不去了）。/ The logins removing the service needs, all
    /// of them first (the keys are cleaned at the same time, and without them nobody gets in).
    async fn log_in(&self, wanted: bool) -> Result<crate::tunnel_service::Logins, Untouched> {
        let untouched = if !wanted {
            Some("off")
        } else if !crate::device_keys::online(self.state, self.tunnel.reverse_port) {
            Some("offline")
        } else if self.operation.skipped() {
            Some("forced")
        } else {
            None
        };
        if let Some(reason) = untouched {
            self.steps.end("service", "skipped", json!({ "reason": reason }));
            return Err(reason);
        }
        self.steps.start("service", json!({}));
        self.or_skipped("service", crate::tunnel_service::log_in(self.state, self.tunnel, self.accounts, None)).await
    }

    /// 做完 `work`，或被叫跳過（這一步記成跳過）。/ `work` done, or told to skip (the step then counts as skipped).
    async fn or_skipped<T>(&self, step: &str, work: impl Future<Output = T>) -> Result<T, Untouched> {
        tokio::select! {
            done = work => Ok(done),
            _ = self.operation.skip_requested() => {
                self.steps.end(step, "skipped", json!({ "reason": "forced" }));
                Err("forced")
            }
        }
    }

    /// 找出並刪掉跑這條通道的東西；連線留著，等一下才停它。`ask`：看裝置時斷了、又沒有東西可以停，就停下來讓人決定（Err）。
    /// `going_on`：確定會刪下去了（找到可以停的，或看完了），金鑰可以動了。
    /// Find and delete what runs the tunnel; the sessions stay, it is stopped later. `ask`: when the look at the device
    /// broke off with nothing to stop, stop there for a person to decide (Err). `going_on`: it is certain that the delete
    /// goes on (something to stop was found, or the look is over), so the keys may go.
    async fn clean_service(&self, logins: Result<crate::tunnel_service::Logins, Untouched>, ask: bool, going_on: &tokio::sync::Notify) -> ApiResult<Result<crate::tunnel_service::Prepared, Untouched>> {
        if !ask {
            going_on.notify_one();
        }
        let prepared = match logins {
            Ok(logins) => self.or_skipped("service", crate::tunnel_service::prepare(self.state, self.tunnel, logins, || going_on.notify_one())).await,
            Err(untouched) => Err(untouched),
        };
        if let Ok(p) = &prepared {
            let (found, errors, tried) = p.summary();
            let outcome = if errors > 0 && errors == tried { "failed" } else if errors > 0 || found == 0 { "warn" } else { "done" };
            let unseen = p.unseen();
            let mut said = json!({ "found": found, "errors": errors });
            if unseen.is_some() {
                said.put("reason", json!("look_failed"));
            }
            self.steps.end("service", outcome, said);
            // 已經叫它別等裝置了：不再問。/ Told not to wait for the device already: not asked again.
            if let (Some(why), true, false) = (unseen, ask, self.operation.skipped()) {
                return Err(not_seen(self.tunnel, &why, p));
            }
        }
        going_on.notify_one();
        Ok(prepared)
    }

    /// 把 Telepy 裝過的金鑰（`installed`）與通道自己的服務金鑰從各帳號移掉。/ Take the keys Telepy installed (`installed`)
    /// and the tunnel's own service key out of every account.
    async fn clean_keys(&self, installed: bool) -> crate::device_keys::Cleanup {
        use crate::device_keys::{forget_tunnel, CleanupOptions};
        let (state, t, steps) = (self.state, self.tunnel, self.steps);
        let keys_online = crate::device_keys::online(state, t.reverse_port);
        // 金鑰還沒動之前先記下 Telepy 裝過幾把：中途被叫跳過時，回報「可能還在裝置上」的數量。
        // How many keys Telepy installed, read first: when skipped halfway, that many may still be on the device.
        let keys_before = crate::device_keys::installed_summary(&state.db, t.id).await.map(|k| k.len()).unwrap_or(0);
        let mut forced = self.operation.skipped();
        let options = CleanupOptions { device_keys: installed, device: !forced };
        if keys_online && !forced {
            steps.start("keys", json!({}));
        }
        // 清理拿到裝置的鎖之後讀到幾把：鎖前面還在跑的同步可能又裝了幾把，比上面先讀的數多。/ How many keys the cleanup read
        // once it held the device's lock: a sync still running ahead of it may have installed more than counted above.
        let seen = std::sync::atomic::AtomicUsize::new(keys_before);
        let cleanup = tokio::select! {
            c = forget_tunnel(state, t, options, self.accounts, &seen) => Some(c),
            _ = self.operation.skip_requested(), if !forced => None,
        };
        let mut cleanup = match cleanup {
            Some(c) => c,
            None => {
                // 跳過：只把 Telepy 這邊的紀錄清掉（重跑一次不連裝置）。/ Skipped: only Telepy's rows (run again without the device).
                forced = true;
                forget_tunnel(state, t, CleanupOptions { device: false, ..options }, self.accounts, &seen).await
            }
        };
        // 跳過裝置（在這一步之前或之中）：Telepy 裝過的可能都還在。/ The device skipped (before or during this step): what
        // Telepy installed may all still be there.
        if forced {
            cleanup.keys_left = cleanup.keys_left.max(seen.load(std::sync::atomic::Ordering::Relaxed));
        }
        if forced && keys_online {
            steps.end("keys", "skipped", json!({ "reason": "forced", "keys_left": cleanup.keys_left }));
        } else if cleanup.online {
            // 不重複地算（共用檔裡一把就算一把）。/ Counted once each (one line in a shared file counts once).
            let removed = cleanup.keys_removed;
            let failed = cleanup.accounts.iter().filter(|a| a.error.is_some()).count();
            let service_key = cleanup.accounts.iter().any(|a| a.service_key_removed);
            // 金鑰還留在裝置上（例如沒有任何帳號開得了 Windows 的共用管理員檔）也不是「全部清好」。/ Keys still on the device
            // (say no account could open Windows' shared administrators file) is not "all cleaned" either.
            let outcome = if failed > 0 && failed == cleanup.accounts.len() { "failed" } else if failed > 0 || (installed && cleanup.keys_left > 0) { "warn" } else { "done" };
            steps.end("keys", outcome, json!({ "removed": removed, "failed": failed, "service_key": service_key, "keys_left": cleanup.keys_left }));
        } else {
            steps.end("keys", "skipped", json!({ "reason": "offline", "keys_left": cleanup.keys_left }));
        }
        cleanup
    }

    /// 停掉它，等裝置自己斷線。/ Stop it and wait for the device to drop by itself.
    async fn stop(&self, prepared: Result<crate::tunnel_service::Prepared, Untouched>) -> Result<crate::tunnel_service::Removal, Untouched> {
        let prepared = match prepared {
            Ok(p) if !self.operation.skipped() => p,
            left => {
                let reason = left.err().unwrap_or("forced");
                self.steps.end("stop", "skipped", json!({ "reason": reason }));
                return Err(reason);
            }
        };
        let stopping = crate::tunnel_service::stop(self.state, self.tunnel, prepared, |secs| self.steps.start("stop", json!({ "secs": secs })));
        let removal = self.or_skipped("stop", stopping).await?;
        if removal.stopped {
            self.steps.end("stop", "done", json!({}));
        } else {
            self.steps.end("stop", "warn", json!({ "reason": if removal.launched { "still_connected" } else { "not_found" } }));
        }
        Ok(removal)
    }
}

/// 正在跑的刪除不再等裝置（強制刪除）：還沒做完的裝置步驟立刻結束成「跳過」，Telepy 自己的部分照做。
/// 誰能刪就誰能叫；沒有在刪 → 409 `not_deleting`。
/// Tell a running delete to stop waiting for the device (force delete): the device steps not finished yet end as
/// skipped and Telepy's own part still runs. Whoever may delete may ask; nothing running → 409 `not_deleting`.
#[utoipa::path(post, path = "/api/reverse/server/{id}/delete/skip-device", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "The running delete was told to skip the device", body = super::schemas::DeleteSkipDevice), (status = 403, description = "Needs ADMIN / owner", body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = not_deleting", body = super::schemas::ErrorBody)))]
async fn delete_skip_device(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = deletable_tunnel(&state, user.id, id).await?;
    if !operation::skip_device(&t, &by) {
        return Err(ApiError::new(StatusCode::CONFLICT, json!({ "error": "This tunnel is not being deleted right now.", "code": "not_deleting" })));
    }
    tracing::info!(tunnel = t.id, by = %user.username, "tunnel delete told to skip the device");
    Ok(Json(json!({ "skipped": true })))
}

/// 刪除的六步，照順序：service（找出並刪掉裝置上跑隧道的東西）與 keys（authorized_keys；確定會刪下去就開始）同時做 → stop（停止腳本 + 等裝置
/// 自己斷線）→ telepy（AI session、錄影、資料列、授權）→ disconnect → watch（刪掉之後，看它還會不會來）。前端
/// `lib/deleteTunnel.ts` 的 `DELETE_STEPS` 是同一份。
/// The six steps of a delete, in order: service (find and delete what runs the tunnel) and keys (authorized_keys; begun
/// once it is certain that the delete goes on), side by side → stop (the stop script, then the device dropping by itself) → telepy (AI sessions, recordings, rows,
/// grants) → disconnect → watch (whether it tries again once deleted). The frontend's `DELETE_STEPS` is the same list.
const DELETE_STEPS: [&str; 6] = ["service", "keys", "stop", "telepy", "disconnect", "watch"];

/// 刪除的進度：每一步開始（`active`）與結束（`done` / `warn` / `failed` / `skipped`）即時送給按刪除的人（請求還在跑，
/// 停止服務那步最多等幾十秒）：網頁經通知，要聽的請求（`telepy rm`）經它自己的回應。結束的那些也放進回應的 `steps`。
/// Delete progress: each step's start (`active`) and end (`done` / `warn` / `failed` / `skipped`) goes to the person
/// deleting while the request is still running (stopping the service waits tens of seconds): the web app hears it as a
/// notification, a request that asked to hear (`telepy rm`) in its own answer. The ends are returned as `steps`.
struct DeleteSteps<'a> {
    state: &'a AppState,
    user: i64,
    tunnel: i64,
    told: Told,
    done: std::sync::Mutex<Vec<Value>>,
}

/// `base` 加上 `extra` 的每一欄。/ `base` with every field of `extra`.
fn with(mut base: Value, extra: &Value) -> Value {
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    base
}

impl DeleteSteps<'_> {
    fn say(&self, step: &str, phase: &str, extra: &Value) -> Value {
        let said = with(json!({ "step": step, "state": phase }), extra);
        self.told.say(&said);
        self.state.hub.notify_user(self.user, &with(json!({ "action": "TUNNEL-DELETE-PROGRESS", "tunnel_id": self.tunnel }), &said));
        said
    }

    fn start(&self, step: &str, extra: Value) {
        self.say(step, "active", &extra);
    }

    fn end(&self, step: &str, phase: &str, extra: Value) {
        let said = self.say(step, phase, &extra);
        self.done.locked().push(said);
    }

    /// 有哪一步因為被叫跳過裝置而沒做（完）。/ Whether a step was left undone because the delete was told to skip the device.
    fn left_undone(&self) -> bool {
        self.done.locked().iter().any(|said| said.at("reason") == "forced")
    }

    /// 結束的每一步，照 [`DELETE_STEPS`] 的順序（同時做的兩步誰先結束都一樣）。/ Every step that ended, in the order of
    /// [`DELETE_STEPS`] (whichever of the two side by side ended first).
    fn report(&self) -> Vec<Value> {
        let mut done = self.done.locked().clone();
        done.sort_by_key(|s| DELETE_STEPS.iter().position(|id| s.get("step").and_then(Value::as_str) == Some(id)));
        done
    }
}

/// `ReverseServerUsernamesMapServerId`：`{"usernames": [...], "default_username_id": ...}`
#[utoipa::path(get, path = "/api/reverse/server/{id}/usernames", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "Target usernames the caller may use on this tunnel", body = super::schemas::UsernamesForServer), (status = 404, body = super::schemas::ErrorBody)))]
async fn usernames_for_server(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let not_found = || ApiError::not_found("Server not found");
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(not_found)?;
    let Some(eff) = permissions::effective_for(&state.db, user.id, &t).await? else { return Err(not_found()) };
    let usernames = permissions::allowed_usernames(&state.db, user.id, &t).await?;
    let ids: Vec<i64> = usernames.iter().map(|u| u.id).collect();
    let default_id = t.default_username_id.filter(|d| ids.contains(d));
    // 管理的人（owner / ADMIN）才看得到每個帳號分給了幾位 sharee、有幾位 ADMIN（他們不用清單、每個帳號都能用）。
    // Only managers (owner / ADMIN) see how many sharees hold each account and how many ADMIN sharees there are.
    let manager = eff.satisfies(Permission::Admin);
    let counts = if manager { db::sharing::allowed_counts(&state.db, t.id).await? } else { Default::default() };
    let admins = if manager { Some(db::sharing::admin_sharee_ids(&state.db, t.id).await?.len()) } else { None };
    Ok(Json(json!({
        "usernames": usernames.iter().map(|u| json!({
            "id": u.id,
            "username": u.username,
            "created_by": u.created_by,
            "created_by_id": u.user_id,
            "shared_with": manager.then(|| counts.get(&u.id).copied().unwrap_or(0)),
        })).collect::<Vec<_>>(),
        "default_username_id": default_id,
        "admin_sharees": admins,
        "can_manage": manager,
    })))
}

/// `default_username` 指到不是這條隧道的帳號（DRF PrimaryKeyRelatedField 的寫法）。/ Not one of this tunnel's accounts.
fn not_this_tunnels_account(id: i64) -> ApiError {
    ApiError::field("default_username", format!("Invalid pk \"{id}\" - object does not exist."))
}

/// `SetDefaultUsernameView`
#[utoipa::path(patch, path = "/api/reverse/server/{id}/default-username", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::DefaultUsernameRequest, responses((status = 200, body = super::schemas::DefaultUsernameResponse), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn set_default_username(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    // 選好的帳號不會在寫進去之前被拿掉（`Gate::hold`）。/ The account chosen can't be removed before it is written (`Gate::hold`).
    let turn = state.access.hold().await;
    let mut change = state.gateway.event_log().change().await?;
    let t = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !permissions::check_access(&state.db, user.id, &t, Permission::Edit).await? {
        return Err(ApiError::forbidden("You do not have permission to update this tunnel"));
    }
    let account = match json_i64(&body, "default_username_id") {
        None => None,
        Some(uid) => {
            let own = db::tunnels::username_by_id(&state.db, uid).await?.filter(|u| u.reverse_server_id == id);
            Some(own.ok_or_else(|| ApiError::bad_request("Username not found for this tunnel"))?)
        }
    };
    let was = db::tunnels::seen(change.conn(), id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    db::tunnels::set_default_username(change.conn(), id, account.as_ref().map(|u| u.id)).await?;
    tunnel_log::tell_changed(&mut change, &by, id, &was).await?;
    change.commit().await?;
    drop(turn);
    let t = db::tunnels::by_id(&state.db, id).await?.unwrap_or(t);
    notify::tunnel_updated(&state, &t).await?;
    notify::tunnel_users(&state, &t, "TUNNEL-USERNAMES-UPDATED", &format!("Default username updated for tunnel '{}'", t.host_friendly_name)).await?;
    Ok(Json(match account {
        None => json!({ "message": "Default username cleared" }),
        Some(u) => json!({ "message": format!("Default username set to {}", u.username), "default_username_id": u.id }),
    }))
}

// ---------------------------------------------------------------- pins / labels

/// 釘選是每個人自己的：看得到這條隧道就能釘。/ Pins are per user: anyone who can see the tunnel may pin it.
#[utoipa::path(put, path = "/api/reverse/server/{id}/pin", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "{\"pinned\": true}", body = super::schemas::PinState), (status = 404, body = super::schemas::ErrorBody)))]
async fn pin(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = visible_tunnel(&state, user.id, id).await?;
    db::tunnel_tags::set_pin(&state.db, user.id, t.id, true).await?;
    Ok(Json(json!({ "pinned": true })))
}

#[utoipa::path(delete, path = "/api/reverse/server/{id}/pin", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "{\"pinned\": false}", body = super::schemas::PinState), (status = 404, body = super::schemas::ErrorBody)))]
async fn unpin(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = visible_tunnel(&state, user.id, id).await?;
    db::tunnel_tags::set_pin(&state.db, user.id, t.id, false).await?;
    Ok(Json(json!({ "pinned": false })))
}

/// 標籤整組換掉；所有看得到隧道的人共用，所以要 EDIT 以上（owner / EDIT / ADMIN），改完通知大家重抓。
/// Replace the labels. They are shared, so EDIT and up only; the tunnel audience is told to refetch.
#[utoipa::path(put, path = "/api/reverse/server/{id}/labels", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::LabelsRequest, responses((status = 200, body = super::schemas::LabelsRequest), (status = 400, description = "{\"labels\": [message]}", body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn set_labels(State(state): State<AppState>, Doer(user, by): Doer, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let mut change = state.gateway.event_log().change().await?;
    let t = visible_tunnel(&state, user.id, id).await?;
    if !permissions::check_access(&state.db, user.id, &t, Permission::Edit).await? {
        return Err(ApiError::detail(StatusCode::FORBIDDEN, "You don't have permission to edit this tunnel."));
    }
    let Some(raw) = body.get("labels").and_then(Value::as_array) else {
        return Err(ApiError::field("labels", "Expected a list of labels."));
    };
    let input: Vec<String> = raw.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if input.len() != raw.len() {
        return Err(ApiError::field("labels", "Labels must be strings."));
    }
    let labels = db::tunnel_tags::normalize_labels(&input).map_err(|m| ApiError::field("labels", m))?;
    let was = db::tunnels::seen(change.conn(), t.id).await?.ok_or_else(ApiError::drf_not_found)?;
    db::tunnel_tags::replace_labels(change.conn(), t.id, &labels).await?;
    tunnel_log::tell_changed(&mut change, &by, t.id, &was).await?;
    change.commit().await?;
    notify::tunnel_updated(&state, &t).await?;
    Ok(Json(json!({ "labels": labels })))
}

// ---------------------------------------------------------------- connection history

/// 連線紀錄與在線率（看得到隧道就能看）。IP 依 [`permissions::can_see_endpoint`]：能登入裝置的人才有，其他人是 null。
/// Connection history and uptime for anyone who can see the tunnel; IPs follow `can_see_endpoint`.
#[utoipa::path(get, path = "/api/reverse/server/{id}/connections", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::TunnelConnections), (status = 404, body = super::schemas::ErrorBody)))]
async fn connections(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let t = visible_tunnel(&state, user.id, id).await?;
    let eff = permissions::effective_for(&state.db, user.id, &t).await?;
    let with_accounts = db::sharing::tunnels_with_allowed_usernames(&state.db, user.id).await?.contains(&t.id);
    let show_ip = permissions::can_see_endpoint(eff, with_accounts, user.is_superuser);
    let summary = db::tunnel_sessions::summary(&state.db, t.id).await?;
    let now = chrono::Utc::now().timestamp();
    let sessions: Vec<Value> = db::tunnel_sessions::recent(&state.db, t.id, 20)
        .await?
        .into_iter()
        .map(|r| {
            let start = db::tunnel_sessions::unix(&r.connected_at);
            let end = r.disconnected_at.as_deref().and_then(db::tunnel_sessions::unix).unwrap_or(now);
            // gateway 看到的來源 + 它的範圍；看到的是內部位址時，裝置在那次連線回報的公網 IP。
            // The source the gateway saw and its scope; behind an internal one, the public IP the device reported then.
            let (ip, geo, public_ip, public_source, public_geo) = if show_ip {
                let geo = state.geoip.json(Some(&r.ip));
                let public = r.public_ip.filter(|p| p != &r.ip);
                let public_geo = public.as_deref().map(|p| state.geoip.json(Some(p))).unwrap_or(Value::Null);
                (Value::String(r.ip), geo, json!(public), json!(r.public_source.filter(|_| public_geo != Value::Null)), public_geo)
            } else {
                (Value::Null, Value::Null, Value::Null, Value::Null, Value::Null)
            };
            json!({
                "ip": ip,
                "geo": geo,
                "public_ip": public_ip,
                "public_source": public_source,
                "public_geo": public_geo,
                "connected_at": crate::util::db_to_iso_utc_z(&r.connected_at),
                "disconnected_at": r.disconnected_at.as_deref().map(crate::util::db_to_iso_utc_z),
                "seconds": start.map(|s| end.saturating_sub(s).max(0)),
            })
        })
        .collect();
    Ok(Json(json!({
        "tracked_since": summary.tracked_since.as_deref().map(crate::util::db_to_iso_utc_z),
        "uptime": { "h24": summary.h24, "d7": summary.d7 },
        "hourly": summary.hourly,
        "sessions": sessions,
    })))
}

// ---------------------------------------------------------------- device facts

fn probe_error(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// 「立即重新整理」裝置的位址與基本狀況：跟每天那次同一個唯讀腳本，owner / ADMIN；每條隧道每分鐘一次。
/// Refresh the device's addresses and facts now: the daily read-only script.
/// Owner / ADMIN; once a minute per tunnel.
#[utoipa::path(post, path = "/api/reverse/server/{id}/probe", tag = "Reverse Server Keys", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "The fresh endpoint (probe_error set when the device could not be asked)", body = super::schemas::TunnelEndpoint), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = device_offline; device_changed when the connection changed during the refresh and its result was dropped", body = super::schemas::ProbeError), (status = 429, description = "code = too_soon; retry_after = seconds", body = super::schemas::ProbeError), (status = 500, description = "code = not_stored: the answer could not be saved", body = super::schemas::ProbeError)))]
async fn probe_now(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let t = visible_tunnel(&state, user.id, id).await?;
    if !permissions::check_access(&state.db, user.id, &t, Permission::Admin).await? {
        return Err(ApiError::detail(StatusCode::FORBIDDEN, "Only the owner or an ADMIN sharee can refresh the device facts."));
    }
    if state.gateway.period(crate::ports::Device::of(&t)).is_none() {
        return Err(probe_error(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", t.host_friendly_name)));
    };
    if let Err(wait) = state.device_info.begin_refresh(t.id, std::time::Instant::now()) {
        let mut e = probe_error(StatusCode::TOO_MANY_REQUESTS, "too_soon", format!("Refreshed less than a minute ago; try again in {wait} s."));
        e.body.put("retry_after", json!(wait));
        return Err(e);
    }
    // 頁面關了也做完：存進去的結果有它的通知與警示。/ Finished even when the page goes away: a stored result has its notices and
    // warnings.
    let (st, viewer) = (state.clone(), (user.id, user.is_superuser));
    super::detached::run_telling(&state, user.id, &headers, "device_info.probe", Some(id), |told| async move { probe_and_show(&st, viewer, &t, &told).await }).await
}

async fn probe_and_show(state: &AppState, (viewer, superuser): (i64, bool), t: &Tunnel, told: &Told) -> ApiResult<Json<Value>> {
    match crate::device_info::ask_and_store(state, t, told).await.stored {
        Stored::Yes => {}
        Stored::PeriodEnded => return Err(probe_error(StatusCode::CONFLICT, "device_changed", "The device's connection changed during the refresh, so nothing was updated.")),
        Stored::Failed => return Err(probe_error(StatusCode::INTERNAL_SERVER_ERROR, "not_stored", "The result could not be saved, so nothing was updated. The server's log says why.")),
    }
    Ok(Json(endpoint_for(state, viewer, superuser, t).await?))
}

#[cfg(test)]
mod tests {
    use super::done_by_then;
    use crate::device_keys::{AccountCleanup, Cleanup};
    use crate::tunnel_service::{AccountResult, Item, Removal};

    /// 沒刪成的時候說在裝置上做過什麼：只說看到的。還連著的，跑通道的東西不算不在了；斷了的，不說會把金鑰放回去。
    /// When a delete fails, what was done on the device is said as far as it was seen: with the device still connected what runs the tunnel is not said to be gone, and
    /// with it gone nothing is said about putting keys back.
    #[test]
    fn a_failed_delete_says_what_was_done_on_the_device() {
        const GONE: &str = " What ran the tunnel on the device is gone already: delete the tunnel again, or set it up on the device again.";
        const PARTLY: &str = " Part of what runs the tunnel on the device may be gone already: delete the tunnel again, or set it up on the device again.";
        const KEYS: &str = " Telepy is trying to put back the keys it had taken off the device.";
        let removal = |items: &[&str], launched: bool, stopped: bool| {
            let items = items.iter().map(|kind| Item { kind: kind.to_string(), what: "systemd".into(), detail: String::new() }).collect();
            let pi = AccountResult { account: "pi".into(), platform: None, os: None, items, error: None, interrupted: false };
            Some(Removal { accounts: vec![pi], found: true, launched, stopped, came_back: false, handed_over: None, kept: None })
        };
        let on = Cleanup::default();
        let off = Cleanup { accounts: vec![AccountCleanup { account: "pi".into(), removed: 0, service_key_removed: true, error: None }], ..Default::default() };
        for (what, service, keys, want) in [
            ("nothing was touched", None, &on, vec![]),
            ("only its keys", None, &off, vec![KEYS]),
            ("something was found, and it needs root", removal(&["found", "needs_root"], false, false), &on, vec![]),
            ("some of it removed, the rest needs root, still connected", removal(&["found", "removed", "needs_root"], false, false), &off, vec![PARTLY, KEYS]),
            ("told to stop, still connected", removal(&["found"], true, false), &on, vec![PARTLY]),
            ("stopped", removal(&["found", "removed"], true, true), &off, vec![GONE]),
        ] {
            assert_eq!(done_by_then(service.as_ref(), keys), want.concat(), "{what}");
        }
    }
}
