//! 隧道在裝置上的名稱與足跡（見 `crate::device_install`）：
//! - `GET  /api/reverse/server/{id}/device-install`：安裝代號、各種名稱、最近一次盤點到的東西、能不能自動改名
//! - `POST /api/reverse/server/{id}/device-install/survey`：現在重新盤點（裝置要在線）
//! - `POST /api/reverse/server/{id}/device-install/rename`：把舊名稱的服務換成用代號取名的新服務（先接上再拆舊的）
//! - `POST /api/reverse/server/{id}/device-install/tidy`：已經由用代號取名的服務在跑時，拿掉多出來的那份（連線不斷）
//! - `POST /api/reverse/server/{id}/device-install/carrier`：現在檢查裝置上的載體，比伺服器的舊就換上新的
//!
//! 都只給擁有者 / ADMIN 被分享者；看不到隧道 → 404。
//!
//! A tunnel's names and footprint on its device; owner and ADMIN sharees only.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::db;
use crate::device_install::{self, RenameError};
use crate::error::{ApiError, ApiResult};
use crate::permissions::{self, Permission};
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(show)).routes(routes!(survey)).routes(routes!(rename)).routes(routes!(tidy)).routes(routes!(update)).routes(routes!(switch)).routes(routes!(carrier))
}

fn coded(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// 擁有者 / ADMIN 才行；看不到 → 404。/ Owner or ADMIN only; invisible → 404.
async fn load(state: &AppState, user_id: i64, id: i64) -> ApiResult<db::tunnels::Tunnel> {
    let tunnel = db::tunnels::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    let eff = permissions::effective_for(&state.db, user_id, &tunnel).await?.ok_or_else(|| ApiError::not_found("Tunnel not found"))?;
    if !eff.satisfies(Permission::Admin) {
        return Err(ApiError::forbidden("Only the owner or an ADMIN sharee can see what runs this tunnel on the device."));
    }
    Ok(tunnel)
}

#[utoipa::path(get, path = "/api/reverse/server/{id}/device-install", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, body = super::schemas::DeviceInstall), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn show(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    Ok(Json(device_install::view(&state, &tunnel).await?))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/device-install/survey", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "Surveyed; the fresh view", body = super::schemas::DeviceInstall), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = device_offline | busy", body = super::schemas::ErrorBody), (status = 502, description = "code = survey_failed", body = super::schemas::ErrorBody)))]
async fn survey(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    let st = state.clone();
    // 腳本最多跑 90 s：在自己的 task 裡做完並記下，前面的代理先放棄也一樣（見 `super::detached`）。
    // The script may take up to 90 s: finished and recorded in its own task even when a proxy gives up first.
    super::detached::run(&state, user.id, &headers, "device_install.survey", Some(id), async move { survey_now(&st, tunnel).await }).await
}

async fn survey_now(state: &AppState, tunnel: db::tunnels::Tunnel) -> ApiResult<Json<Value>> {
    let state = state.clone();
    if device_install::busy(&tunnel) {
        return Err(coded(StatusCode::CONFLICT, "busy", "The device's service is being renamed right now."));
    }
    if !crate::device_keys::online(&state, tunnel.reverse_port) {
        return Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", tunnel.host_friendly_name)));
    }
    if let Err(e) = device_install::survey_and_record(&state, &tunnel).await {
        return Err(coded(StatusCode::BAD_GATEWAY, "survey_failed", e));
    }
    Ok(Json(device_install::view(&state, &tunnel).await?))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/device-install/carrier", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "The check ran (`carrier.state` = current | updated | failed | skipped); the view after it", body = super::schemas::DeviceInstall), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = device_offline | busy", body = super::schemas::ErrorBody)))]
async fn carrier(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    let st = state.clone();
    // 送幾 MB 過隧道可能要一陣子：在自己的 task 裡做完（見 `super::detached`）。/ Sending MBs may take a while: finished in its own task.
    super::detached::run(&state, user.id, &headers, "device_install.carrier", Some(id), async move { carrier_now(&st, tunnel, user.username).await }).await
}

async fn carrier_now(state: &AppState, tunnel: db::tunnels::Tunnel, by: String) -> ApiResult<Json<Value>> {
    match device_install::carrier_check(state, &tunnel, Some(&by)).await {
        Ok(_) => Ok(Json(device_install::view(state, &tunnel).await?)),
        Err(device_install::CarrierError::Busy) => Err(coded(StatusCode::CONFLICT, "busy", "Something else is changing the device's service right now.")),
        Err(device_install::CarrierError::Offline) => Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", tunnel.host_friendly_name))),
    }
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/device-install/rename", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "The rename ran (see ok / steps / code); the view after it", body = super::schemas::DeviceInstallRename), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = device_offline | busy | no_accounts", body = super::schemas::ErrorBody)))]
async fn rename(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    let st = state.clone();
    super::detached::run(&state, user.id, &headers, "device_install.rename", Some(id), async move { rename_now(&st, tunnel, user.username).await }).await
}

async fn rename_now(state: &AppState, tunnel: db::tunnels::Tunnel, by: String) -> ApiResult<Json<Value>> {
    let state = state.clone();
    let report = match device_install::rename(&state, &tunnel, &by).await {
        Ok(r) => r,
        Err(RenameError::Busy) => return Err(coded(StatusCode::CONFLICT, "busy", "The device's service is being renamed right now.")),
        Err(RenameError::Offline) => return Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", tunnel.host_friendly_name))),
        Err(RenameError::NoAccounts) => return Err(coded(StatusCode::CONFLICT, "no_accounts", "The tunnel has no login accounts, so Telepy cannot log in to the device.")),
    };
    let view = device_install::view(&state, &tunnel).await?;
    Ok(Json(json!({ "report": report, "view": view })))
}

#[utoipa::path(post, path = "/api/reverse/server/{id}/device-install/tidy", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "The removal of the extra copies ran (see ok / steps / code); the view after it", body = super::schemas::DeviceInstallRename), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = device_offline | busy | no_accounts", body = super::schemas::ErrorBody)))]
async fn tidy(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    let st = state.clone();
    super::detached::run(&state, user.id, &headers, "device_install.tidy", Some(id), async move { tidy_now(&st, tunnel, user.username).await }).await
}

async fn tidy_now(state: &AppState, tunnel: db::tunnels::Tunnel, by: String) -> ApiResult<Json<Value>> {
    let state = state.clone();
    let report = match device_install::tidy(&state, &tunnel, &by).await {
        Ok(r) => r,
        Err(RenameError::Busy) => return Err(coded(StatusCode::CONFLICT, "busy", "The device's service is being changed right now.")),
        Err(RenameError::Offline) => return Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", tunnel.host_friendly_name))),
        Err(RenameError::NoAccounts) => return Err(coded(StatusCode::CONFLICT, "no_accounts", "The tunnel has no login accounts, so Telepy cannot log in to the device.")),
    };
    let view = device_install::view(&state, &tunnel).await?;
    Ok(Json(json!({ "report": report, "view": view })))
}

/// 把較早格式的安裝換成設定檔格式，怎麼連完全照舊（新的安裝代號；同改名的先接上再拆舊的）。
/// Move an earlier-layout install to the settings layout with the way it connects left as it is (a fresh install id;
/// the rename's make-before-break).
#[utoipa::path(post, path = "/api/reverse/server/{id}/device-install/update", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), responses((status = 200, description = "The update of the files ran (see ok / steps / code); the view after it", body = super::schemas::DeviceInstallRename), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "busy | device_offline | no_accounts", body = super::schemas::ErrorBody)))]
async fn update(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    let st = state.clone();
    super::detached::run(&state, user.id, &headers, "device_install.update", Some(id), async move { update_now(&st, tunnel, user.username).await }).await
}

async fn update_now(state: &AppState, tunnel: db::tunnels::Tunnel, by: String) -> ApiResult<Json<Value>> {
    let state = state.clone();
    let report = match device_install::update_files(&state, &tunnel, &by).await {
        Ok(r) => r,
        Err(RenameError::Busy) => return Err(coded(StatusCode::CONFLICT, "busy", "The device's service is being changed right now.")),
        Err(RenameError::Offline) => return Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", tunnel.host_friendly_name))),
        Err(RenameError::NoAccounts) => return Err(coded(StatusCode::CONFLICT, "no_accounts", "The tunnel has no login accounts, so Telepy cannot log in to the device.")),
    };
    let view = device_install::view(&state, &tunnel).await?;
    Ok(Json(json!({ "report": report, "view": view })))
}

/// 換連線方式（`{transport: auto | websocket | ssh}`）：同改名的先接上再拆舊的，新服務用新的安裝代號、連現在的 SSH 主機。
/// Switch how the device connects: the rename's make-before-break with a fresh install id and the current SSH host.
#[utoipa::path(post, path = "/api/reverse/server/{id}/device-install/switch", tag = "Device install", security(("bearer" = [])), params(("id" = i64, Path, description = "Tunnel id")), request_body = super::schemas::DeviceInstallSwitchRequest, responses((status = 200, description = "The switch ran (see ok / steps / code — no_carrier when the device has neither a prebuilt telepy-carrier nor python3); the view after it", body = super::schemas::DeviceInstallRename), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody), (status = 409, description = "code = device_offline | busy | no_accounts", body = super::schemas::ErrorBody)))]
async fn switch(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>, headers: HeaderMap, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let tunnel = load(&state, user.id, id).await?;
    let transport = super::join::parse_device_transport(body.get("transport").and_then(Value::as_str).map(str::to_string))?;
    let base = crate::oauth::issuer(state.config.public_base().as_deref(), &headers);
    let sw = device_install::Switch { transport, ws_url: super::join::ws_url(&base), carrier_url: format!("{base}/api/join/carrier") };
    let st = state.clone();
    super::detached::run(&state, user.id, &headers, "device_install.switch", Some(id), async move { switch_now(&st, tunnel, user.username, sw).await }).await
}

async fn switch_now(state: &AppState, tunnel: db::tunnels::Tunnel, by: String, sw: device_install::Switch) -> ApiResult<Json<Value>> {
    let state = state.clone();
    let report = match device_install::switch_transport(&state, &tunnel, &by, sw).await {
        Ok(r) => r,
        Err(RenameError::Busy) => return Err(coded(StatusCode::CONFLICT, "busy", "The device's service is being changed right now.")),
        Err(RenameError::Offline) => return Err(coded(StatusCode::CONFLICT, "device_offline", format!("The device '{}' is offline.", tunnel.host_friendly_name))),
        Err(RenameError::NoAccounts) => return Err(coded(StatusCode::CONFLICT, "no_accounts", "The tunnel has no login accounts, so Telepy cannot log in to the device.")),
    };
    let tunnel = db::tunnels::by_id(&state.db, tunnel.id).await?.unwrap_or(tunnel);
    let view = device_install::view(&state, &tunnel).await?;
    Ok(Json(json!({ "report": report, "view": view })))
}
