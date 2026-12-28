//! 「你的裝置」：列出自己（管理員：任何人）還有效的網頁登入，並登出其中一個或全部。
//! 撤銷 = refresh token 立刻不能續期、這個 session 的 access token 在 5 秒內（同一個 process 立刻）被拒、
//! 那個瀏覽器開著的 WebSocket 以 4010 關閉（`auth::sessions::revoked`）。
//! "Your devices": list the live web sign-ins of yourself (admins: anyone) and sign one or all of them out.
//! Revoking stops the refresh token at once, rejects the session's access tokens (immediately in this process,
//! ≤ 5 s elsewhere) and closes that browser's open WebSockets with 4010.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::access_change::{Actor, Doer};
use crate::auth::devices::ua_family;
use crate::auth::extractor::CurrentSession;
use crate::auth::sessions;
use crate::auth::AuthUser;
use crate::db::{self, users::User, web_sessions::WebSession};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::{db_to_iso_utc_z, now_db, plural};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(mine, revoke_mine_all))
        .routes(routes!(revoke_mine))
        .routes(routes!(for_user, revoke_user_all))
        .routes(routes!(revoke_user))
}

fn session_json(state: &AppState, s: &WebSession, current: Option<i64>) -> Value {
    json!({
        "id": s.id,
        "ip": s.ip,
        "geo": state.geoip.json(s.ip.as_deref()),
        "user_agent": s.user_agent,
        "device": ua_family(s.user_agent.as_deref()),
        "created_at": db_to_iso_utc_z(&s.created_at),
        "last_seen_at": db_to_iso_utc_z(&s.last_used_at),
        "expires_at": db_to_iso_utc_z(&s.expires_at),
        "current": current == Some(s.id),
        "sign_in_method": s.method,
        "mfa_method": s.second_factor,
    })
}

async fn list(state: &AppState, user_id: i64, current: Option<i64>) -> ApiResult<Json<Value>> {
    let rows = db::web_sessions::active_for_user(&state.db, user_id).await?;
    let lt = sessions::lifetimes(state).await?;
    Ok(Json(json!({
        "sessions": rows.iter().map(|s| session_json(state, s, current)).collect::<Vec<_>>(),
        "signin_lifetime": lt.signin.as_secs(),
        "access_lifetime": lt.access.as_secs(),
    })))
}

/// 撤銷一個屬於 `user_id` 的 session，回傳是哪一個；不是他的、已經撤銷的 = 404。
/// Revoke one of the user's sessions and return which it was; 404 when it isn't theirs or was revoked already.
async fn revoke_one(state: &AppState, user_id: i64, sid: i64, reason: &str) -> ApiResult<WebSession> {
    let not_found = || ApiError::not_found("Session not found.");
    let session = db::web_sessions::by_id(&state.db, sid).await?.filter(|s| s.user_id == user_id).ok_or_else(not_found)?;
    if !sessions::revoke_sid(state, sid, reason).await? {
        return Err(not_found());
    }
    Ok(session)
}

/// 管理員把別人登出了：稽核日誌一行。只登出一個的話說得出是哪個瀏覽器。登出自己的不記。
/// An administrator signed somebody else out: a line in the audit log, telling which browser when it was a single one. One's own are
/// not recorded.
async fn note(state: &AppState, by: &Actor, target: &User, browsers: usize, only: Option<&WebSession>) {
    if browsers == 0 || by.is(target.id) {
        return;
    }
    let known: Vec<String> = only.into_iter().flat_map(|s| [ua_family(s.user_agent.as_deref()), s.ip.as_ref().map(|ip| format!("last seen from {ip}"))]).flatten().collect();
    let which = if known.is_empty() { String::new() } else { format!(" ({})", known.join(", ")) };
    let what = format!("{by} signed {} out of {}{which}", target.username, plural(browsers, "browser", "browsers"));
    state.gateway.event("user_signed_out", None, None, None, what).await;
}

fn others(q: &HashMap<String, String>) -> bool {
    matches!(q.get("others").map(String::as_str), Some("1" | "true" | "yes"))
}

fn require_admin(me: &User) -> ApiResult<()> {
    if me.is_superuser {
        Ok(())
    } else {
        Err(ApiError::forbidden("Permission denied. Only administrators can manage other users' sign-ins."))
    }
}

#[utoipa::path(get, path = "/api/auth/sessions", tag = "Login", security(("bearer" = [])), responses((status = 200, description = "Your live web sign-ins (one per browser), most recently used first; `current` = this browser", body = super::schemas::WebSessionList)))]
async fn mine(State(state): State<AppState>, AuthUser(user): AuthUser, CurrentSession(current): CurrentSession) -> ApiResult<Json<Value>> {
    list(&state, user.id, current).await
}

#[utoipa::path(delete, path = "/api/auth/sessions", tag = "Login", security(("bearer" = [])), params(("others" = Option<String>, Query, description = "1 = every session except this browser's; otherwise every session, this one included")), responses((status = 200, description = "{\"revoked\": n}", body = Object)))]
async fn revoke_mine_all(State(state): State<AppState>, AuthUser(user): AuthUser, CurrentSession(current): CurrentSession, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let except = if others(&q) { current } else { None };
    let n = sessions::revoke_all(&state, user.id, except, "user").await?;
    tracing::info!(user = %user.username, revoked = n, keep_current = except.is_some(), "signed out other sessions");
    Ok(Json(json!({ "revoked": n })))
}

#[utoipa::path(delete, path = "/api/auth/sessions/{id}", tag = "Login", security(("bearer" = [])), params(("id" = i64, Path, description = "Session id")), responses((status = 200, description = "{\"revoked\": 1}", body = Object), (status = 404, body = super::schemas::ErrorBody)))]
async fn revoke_mine(State(state): State<AppState>, AuthUser(user): AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    revoke_one(&state, user.id, id, "user").await?;
    Ok(Json(json!({ "revoked": 1 })))
}

#[utoipa::path(get, path = "/api/user/users/{id}/sessions", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path)), responses((status = 200, description = "That user's live web sign-ins (admins only)", body = super::schemas::WebSessionList), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn for_user(State(state): State<AppState>, AuthUser(me): AuthUser, CurrentSession(current): CurrentSession, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    require_admin(&me)?;
    db::users::by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    list(&state, id, current).await
}

#[utoipa::path(delete, path = "/api/user/users/{id}/sessions", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path)), responses((status = 200, description = "Every live sign-in of that user ended (reason admin): {\"revoked\": n}", body = Object), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn revoke_user_all(State(state): State<AppState>, Doer(me, actor): Doer, CurrentSession(current): CurrentSession, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    require_admin(&me)?;
    let target = db::users::by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    // 管理員登出自己的全部時保留眼前這個瀏覽器。/ An admin signing themselves out everywhere keeps this browser.
    let except = if id == me.id { current } else { None };
    let n = sessions::revoke_all(&state, id, except, "admin").await?;
    note(&state, &actor, &target, n, None).await;
    Ok(Json(json!({ "revoked": n })))
}

#[utoipa::path(delete, path = "/api/user/users/{id}/sessions/{sid}", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path), ("sid" = i64, Path, description = "Session id")), responses((status = 200, description = "{\"revoked\": 1}", body = Object), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn revoke_user(State(state): State<AppState>, Doer(me, actor): Doer, Path((id, sid)): Path<(i64, i64)>) -> ApiResult<Json<Value>> {
    require_admin(&me)?;
    let target = db::users::by_id(&state.db, id).await?;
    let session = revoke_one(&state, id, sid, "admin").await?;
    // 早就過期的：沒有人因此被登出。/ One that had run out: nobody was signed out by this.
    if let Some(target) = target.filter(|_| session.expires_at > now_db()) {
        note(&state, &actor, &target, 1, Some(&session)).await;
    }
    Ok(Json(json!({ "revoked": 1 })))
}
