//! 自己註冊、等管理員核准的帳號：列出、核准（同時選角色與群組）、拒絕。設計在 `.claude/rules/accounts.md`。
//! Self-registered accounts waiting for an administrator: list, approve (choosing roles and groups), decline. The design
//! notes are in `.claude/rules/accounts.md`.

use crate::util::JsonAt;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{admin_cli, body_object, AppJson};
use crate::access_change::{self, Acting, Ask, Change, Doer, Stopped};
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, users::User};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::{db_to_iso_utc_z, json_str, opt_db_to_iso_utc_z};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list)).routes(routes!(approve)).routes(routes!(decline))
}

/// 拒絕時附的理由最長幾個字。/ The longest reason a decline may carry.
pub const REASON_MAX_CHARS: usize = 300;

fn admin_only(me: &User) -> ApiResult<()> {
    if me.is_superuser {
        Ok(())
    } else {
        Err(ApiError::forbidden("Permission denied. Only administrators can manage users."))
    }
}

fn not_waiting() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, json!({ "error": "This sign-up is not waiting any more.", "code": "not_pending" }))
}

/// 管理員看的申請清單（新的在前）與等待中的數量。/ The requests for administrators (newest first) and how many wait.
#[utoipa::path(get, path = "/api/user/registrations", tag = "User Management", security(("bearer" = [])), responses(
    (status = 200, description = "`registrations [{user_id, username, email, method, note, ip, requested_at, status, decided_by, decided_at, reason}]` and `pending`", body = Object),
    (status = 403, description = "Not an administrator; code = cli_sign_in_required for a token other than a `telepy login` sign-in", body = super::schemas::ErrorBody),
))]
async fn list(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated) -> ApiResult<Json<Value>> {
    admin_cli::guard(&delegated)?;
    admin_only(&me)?;
    let rows = db::registrations::all(&state.db).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let Some(u) = db::users::by_id(&state.db, r.user_id).await? else { continue };
        let by = match r.decided_by {
            Some(id) => db::users::by_id(&state.db, id).await?.map(|u| u.username),
            None => None,
        };
        out.push(json!({
            "user_id": r.user_id,
            "username": u.username,
            "email": r.email,
            "method": r.method,
            "note": r.note,
            "ip": r.ip,
            "requested_at": db_to_iso_utc_z(&r.requested_at),
            "status": r.status,
            "decided_by": by,
            "decided_at": opt_db_to_iso_utc_z(&r.decided_at),
            "reason": r.reason,
        }));
    }
    let pending = rows.iter().filter(|r| r.pending()).count();
    Ok(Json(json!({ "registrations": out, "pending": pending })))
}

/**
 * 核准：帳號啟用、申請列刪掉，同時可以放進角色與群組、設成管理員。管理員本人有第二因素時要再驗一次（等於讓一個人進來）。
 * Approve: the account is enabled and the request goes; roles, groups and administrator can be chosen at the same
 * time. An administrator with a second factor confirms it's them (it lets a person in).
 */
#[utoipa::path(post, path = "/api/user/registrations/{id}/approve", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), request_body = Object, responses(
    (status = 200, description = "The account as the user list shows it", body = super::schemas::ManagedUser),
    (status = 400, description = "Field errors on roles / groups (ids, or names matched whole and in any case)", body = Object),
    (status = 403, description = "Not an administrator, or code = reauth_required; from the CLI also cli_sign_in_required (not a `telepy login` sign-in) or second_factor_required", body = super::schemas::MfaError),
    (status = 404, body = super::schemas::ErrorBody),
    (status = 409, description = "code = not_pending: already approved or declined", body = Object),
))]
async fn approve(State(state): State<AppState>, Acting(me, actor, asked): Acting, delegated: Delegated, Path(id): Path<i64>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let caller = admin_cli::guard(&delegated)?;
    admin_only(&me)?;
    asked.not_here()?;
    let body = body_object(&body);
    // 已經核准過（申請列沒了，帳號還在）也是「不在等了」。/ Already approved (the row is gone, the account isn't): not waiting.
    let Some(r) = db::registrations::get(&state.db, id).await? else {
        return match db::users::person_by_id(&state.db, id).await? {
            Some(_) => Err(not_waiting()),
            None => Err(ApiError::not_found("No such sign-up.")),
        };
    };
    if !r.pending() {
        return Err(not_waiting());
    }
    let user = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("No such sign-up."))?;
    let joins = super::users::Memberships::parse(&state, &body).await?;
    let admin = match body.get("is_superuser") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ApiError::field("is_superuser", "Must be true or false.")),
    };
    let actor = if caller.confirm(&state, &headers, &me, &body, true).await? { actor.confirmed() } else { actor };
    let changes = [Change::Active { person: id, on: true }].into_iter().chain(joins.changes(id)).collect();
    // 收下申請、管理員身分、角色、啟用、加入群組和日誌的每一行是一個寫入：群組給不出去的話，什麼都沒做，對方還在等。
    // Accepting the request, the administrator role, the roles, the account switched on, the groups and every line of the log are one write: when a group may not give what
    // it gives, nothing was done and they still wait.
    access_change::run_with(&state, Ask::new(actor.clone(), changes), async |change, _| {
        // 兩位管理員同時按，只有一個算。/ Of two administrators at once only one counts.
        if !db::registrations::approve(change.conn(), id).await? {
            return Err(Stopped::Refused(not_waiting()));
        }
        if admin {
            db::users::set_superuser_on(change.conn(), id, true).await?;
        }
        let joined = joins.join_roles(change.conn(), id).await?;
        let who = if admin { "the administrator " } else { "" };
        Ok(change.tell("registration", None, &format!("{actor} approved {who}{}'s sign-up{}", user.username, joins.describe(&joined))).await?)
    })
    .await?;
    joins.follow_up(&state, &me).await;
    state.webhooks.emit(
        crate::webhooks::Event::new(crate::webhooks::Kind::UserCreated).data(json!({ "user": user.username, "via": "registration", "by": me.username })).link("/tunnels/admin/users"),
    );
    let user = db::users::by_id(&state.db, id).await?.ok_or_else(|| ApiError::internal("user vanished"))?;
    let mut u = super::users::managed_user_json(&user, None, false, state.config.tz_offset_minutes);
    u.put("registration", Value::Null);
    Ok(Json(u))
}

/// 拒絕：帳號維持停用，7 天後跟申請一起刪掉；這段時間同一個名稱不能再申請，本人輸入正確密碼會看到「已拒絕」。
/// Decline: the account stays disabled and is deleted with the request 7 days later; meanwhile the name can't be asked
/// for again, and the person sees "declined" after the right password.
#[utoipa::path(post, path = "/api/user/registrations/{id}/decline", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), request_body = Object, responses(
    (status = 204, description = "Declined"),
    (status = 403, description = "Not an administrator; from the CLI also cli_sign_in_required, second_factor_required or reauth_required (`reauth` in the body)", body = super::schemas::MfaError),
    (status = 404, body = super::schemas::ErrorBody),
    (status = 409, description = "code = not_pending", body = Object),
))]
async fn decline(State(state): State<AppState>, Doer(me, actor): Doer, delegated: Delegated, Path(id): Path<i64>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<StatusCode> {
    let caller = admin_cli::guard(&delegated)?;
    admin_only(&me)?;
    let body = body_object(&body);
    let reason: String = json_str(&body, "reason").unwrap_or_default().trim().chars().take(REASON_MAX_CHARS).collect();
    let user = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("No such sign-up."))?;
    // 還在等才問碼（已經決定過的不必白用一個）；網頁照舊不問。/ A code only while it still waits; the web asks nothing, as before.
    match db::registrations::get(&state.db, id).await? {
        Some(r) if r.pending() => {
            caller.confirm(&state, &headers, &me, &body, false).await?;
        }
        Some(_) => return Err(not_waiting()),
        None => {}
    }
    let mut change = state.gateway.event_log().change().await?;
    if !db::registrations::decline(change.conn(), id, me.id, &reason).await? {
        return match db::registrations::get(&state.db, id).await? {
            Some(_) => Err(not_waiting()),
            None => Err(ApiError::not_found("No such sign-up.")),
        };
    }
    let why = if reason.is_empty() { String::new() } else { format!(": {reason}") };
    change.tell("registration", None, &format!("{actor} declined {}'s sign-up{why}", user.username)).await?;
    change.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
