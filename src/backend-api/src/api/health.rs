//! `GET /api/site/health`（管理員）：`telepy-server doctor` 的同一組檢查，從網頁看——用後端自己開著的資料庫，
//! 不必 shell 進容器。只讀；每次呼叫重跑（審計鏈驗證也在內，所以不要自動輪詢）。
//! The admin "Server health" page: the same checks as `telepy-server doctor`, run on the backend's own open
//! database so nobody has to shell into the container. Read-only; every call runs them again (the audit-chain
//! verification included, so the page does not poll).
//!
//! 確認：管理員可以把一個已知的 ⚠ / ✗ 標成「已確認」（附說明），頁面就不再當成警報；確認綁在那個結果的指紋上，
//! 問題一變（新的列被改、更多不符…）就失效，變回 ✓ 時自動刪掉。
//! Acknowledgements: an admin marks a known warning / failure as acknowledged (with a note) so the page stops
//! treating it as an alert. It is tied to the result's fingerprint, so a changed problem shows up again, and it is
//! removed once the check passes.
//!
//! 重新封存審計鏈：知道原因之後（例如資料庫從備份還原、從別台搬來），管理員可以把現在的列封成新的基準——鏈重算、
//! 舊的錨點行作廢，誰、什麼時候、為什麼記在資料庫、audit-anchors.log 與 Logs（`audit_reseal`）。
//! `GET /api/site/health/audit` 是試算（每張表的問題、要重算幾列、作廢幾行、之前的封存）。
//! Re-sealing the audit chain: once the cause is known (a database restored from a backup or moved over), an admin
//! makes the rows as they are the new baseline — the chain is re-hashed and old anchors lines are set aside, with
//! who / when / why kept in the database, audit-anchors.log and the Logs (`audit_reseal`).
//! `GET /api/site/health/audit` is the dry run (each table's problem, rows to re-hash, lines to set aside, earlier
//! re-seals).

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::detached::{self, Told};
use super::{mfa, AppJson};
use crate::auth::AuthUser;
use crate::db::{self, health_acks::AckRow, users::User};
use crate::doctor::{self, AuditLog, Check, Status};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::quoted;

/// 說明的長度上限（字元）。/ Longest note, in characters.
const NOTE_MAX: usize = 500;
/// 試算最多回幾筆封存紀錄（每張表一筆）。/ Re-seal records the dry run returns at most (one per table).
const RESEAL_HISTORY_MAX: usize = 1000;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(server_health))
        .routes(routes!(acknowledge))
        .routes(routes!(remove_ack))
        .routes(routes!(audit_plan))
        .routes(routes!(audit_reseal))
}

/// 說明必填（去頭尾空白後 1–500 字元）。/ A note is required: 1–500 characters once trimmed.
fn check_note(note: &str, empty: &str) -> ApiResult<()> {
    if note.is_empty() {
        return Err(ApiError::field("note", empty));
    }
    if note.chars().count() > NOTE_MAX {
        return Err(ApiError::field("note", format!("At most {NOTE_MAX} characters.")));
    }
    Ok(())
}

fn not_a_problem(msg: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": msg, "code": "not_a_problem" }))
}

/// 驗證自己就做不成：有沒有問題不知道，所以不能說沒有。/ Verifying didn't work at all: whether there is a problem isn't known, so it can't be said that there is none.
fn cannot_verify(check: &Check) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, json!({ "error": format!("The audit log can't be re-sealed now: {}", check.detail), "code": "cannot_verify" }))
}

fn changed() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, json!({ "error": "The result has changed since the page loaded. Look at it again first.", "code": "changed" }))
}

fn admin_only(me: &User) -> ApiResult<()> {
    if me.is_superuser {
        Ok(())
    } else {
        Err(ApiError::new(StatusCode::FORBIDDEN, json!({ "error": "Only administrators can see the server's health.", "code": "admin_only" })))
    }
}

/// GET / POST / DELETE 共用的回應：重新對確認（剛寫的也算），已經沒問題的確認順手刪掉。
/// The body shared by GET / POST / DELETE: match acknowledgements again (fresh writes included) and drop the
/// ones whose check passes now.
async fn respond(state: &AppState, checks: Vec<Check>) -> ApiResult<impl IntoResponse> {
    let body = health_body(state, checks).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)))
}

async fn health_body(state: &AppState, mut checks: Vec<Check>) -> ApiResult<Value> {
    let stored = db::health_acks::list(&state.db).await?;
    let resolved = doctor::apply_acks(&mut checks, &stored);
    if !resolved.is_empty() {
        db::health_acks::delete_many(&state.db, &resolved).await?;
    }
    let count = |st: Status| checks.iter().filter(|c| c.status == st).count();
    let acknowledged = checks.iter().filter(|c| c.ack.is_some()).count();
    let body = json!({
        "checks": checks,
        "ok": count(Status::Ok),
        "info": count(Status::Info),
        "warnings": count(Status::Warn),
        "failures": count(Status::Fail),
        "acknowledged": acknowledged,
        "ran_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    });
    Ok(body)
}

/// 跑檢查；審計鏈看哪一次驗證由呼叫的人說。/ Run the checks; the caller says which verification the audit chain goes by.
async fn run_checks(state: &AppState, audit: AuditLog) -> Vec<Check> {
    doctor::run_with(&state.config, Ok(state.db.clone()), audit).await
}

/// 審計鏈用背景最近一次的驗證（每 10 分鐘一次），太舊才現在驗：打開頁面看到的是它，確認 / 取消時重跑也用它（指紋才對得上）。
/// The audit chain by the background's latest verification (every 10 minutes), verified now only when that is too old: it is what the page shows on open, and
/// what a rerun for an acknowledgement goes by (or the fingerprints wouldn't match).
async fn run(state: &AppState) -> Vec<Check> {
    run_checks(state, AuditLog::Within(db::audit_chain::VERIFIED_FRESH)).await
}

#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HealthQuery {
    /// `1` / `true`: verify the audit chain now instead of reusing the background verification (at most 11 minutes old)
    pub fresh: Option<String>,
}

#[utoipa::path(get, path = "/api/site/health", tag = "Site Settings", security(("bearer" = [])), params(HealthQuery), responses(
    (status = 200, description = "The `telepy-server doctor` checks run now (superusers): configuration, database, service and host keys, companion services, GeoIP, recent client addresses, audit chain; each with its fingerprint and acknowledgement. Independent checks run at the same time. The audit chain reuses the background verification (every 10 minutes; `checked_at` says when) unless `fresh=1`", body = super::schemas::ServerHealth),
    (status = 403, body = super::schemas::ErrorBody)
))]
async fn server_health(State(state): State<AppState>, AuthUser(me): AuthUser, Query(q): Query<HealthQuery>) -> ApiResult<impl IntoResponse> {
    admin_only(&me)?;
    let fresh = matches!(q.fresh.as_deref().map(str::trim), Some("1" | "true" | "yes"));
    let checks = if fresh { run_checks(&state, AuditLog::Now).await } else { run(&state).await };
    respond(&state, checks).await
}

#[utoipa::path(post, path = "/api/site/health/ack", tag = "Site Settings", security(("bearer" = [])), request_body = super::schemas::HealthAckBody, responses(
    (status = 200, description = "Acknowledged; the whole health answer, as GET", body = super::schemas::ServerHealth),
    (status = 400, description = "{note: [msg]}, or code not_a_problem (the check is not a warning / failure now)", body = super::schemas::ErrorBody),
    (status = 403, description = "admin_only, or reauth_required", body = super::schemas::MfaError),
    (status = 409, description = "code changed: the result differs from the fingerprint sent", body = super::schemas::ErrorBody)
))]
async fn acknowledge(State(state): State<AppState>, AuthUser(me): AuthUser, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<impl IntoResponse> {
    admin_only(&me)?;
    let check_id = body.get("check_id").and_then(Value::as_str).unwrap_or_default().to_string();
    let sent_fp = body.get("fingerprint").and_then(Value::as_str).unwrap_or_default().to_string();
    let note = body.get("note").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    check_note(&note, "Say why this is known and fine for now.")?;
    mfa::require_reauth(&state, &headers, &me, body.get("reauth")).await?;
    let checks = run(&state).await;
    let Some(c) = checks.iter().find(|c| c.id == check_id && c.status.is_problem()) else {
        return Err(not_a_problem("Only a current warning or failure can be acknowledged."));
    };
    if c.fingerprint != sent_fp {
        return Err(changed());
    }
    let row = AckRow {
        check_id: c.id.to_string(),
        fingerprint: c.fingerprint.clone(),
        status: c.status.as_str().to_string(),
        note: note.clone(),
        user_id: Some(me.id),
        username: me.username.clone(),
        at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };
    // 同一個人對同一個結果再確認一次同樣的話：什麼都沒改，也就沒有那一行。/ The same person acknowledging the same result with the same words once more changes nothing, so there is no line.
    let mut change = state.gateway.event_log().change().await?;
    if db::health_acks::upsert(change.conn(), &row).await? {
        change.tell("health_ack", None, &format!("{} acknowledged {} ({}): {note}", me.username, quoted(c.name), c.status.as_str())).await?;
    }
    change.commit().await?;
    respond(&state, checks).await
}

#[utoipa::path(delete, path = "/api/site/health/ack/{check_id}", tag = "Site Settings", security(("bearer" = [])), params(("check_id" = String, Path, description = "The check's id, e.g. audit_log")), responses(
    (status = 200, description = "Removed; the whole health answer, as GET", body = super::schemas::ServerHealth),
    (status = 403, body = super::schemas::ErrorBody),
    (status = 404, description = "No acknowledgement for that check", body = super::schemas::ErrorBody)
))]
async fn remove_ack(State(state): State<AppState>, AuthUser(me): AuthUser, Path(check_id): Path<String>) -> ApiResult<impl IntoResponse> {
    admin_only(&me)?;
    // 那一行要用的名稱先問好（檢查不在寫入裡跑）。/ The name the line needs is asked first (the checks don't run inside the write).
    let checks = run(&state).await;
    let name = checks.iter().find(|c| c.id == check_id).map(|c| c.name.to_string()).unwrap_or_else(|| check_id.clone());
    let mut change = state.gateway.event_log().change().await?;
    if !db::health_acks::delete_on(change.conn(), &check_id).await? {
        return Err(ApiError::new(StatusCode::NOT_FOUND, json!({ "error": "That check has no acknowledgement.", "code": "not_found" })));
    }
    change.tell("health_ack", None, &format!("{} removed the acknowledgement of {}", me.username, quoted(&name))).await?;
    change.commit().await?;
    respond(&state, checks).await
}

/// 每張失敗的表與它的問題（`doctor` 的說法）。/ Each failing table with its problem, as the doctor says it.
fn failing_tables(report: &db::audit_chain::Report) -> Vec<(db::audit_chain::Table, String)> {
    report.tables.iter().filter(|t| !t.ok).filter_map(|t| db::audit_chain::Table::from_name(&t.table).map(|tb| (tb, doctor::audit_problem(t)))).collect()
}

#[utoipa::path(get, path = "/api/site/health/audit", tag = "Site Settings", security(("bearer" = [])), responses(
    (status = 200, description = "The audit-log check now and what re-sealing would do (superusers): per table the verification, its problem, rows to re-hash and anchors-file lines to set aside; earlier re-seals, newest first (at most 1000 records)", body = super::schemas::AuditResealPlan),
    (status = 403, body = super::schemas::ErrorBody)
))]
async fn audit_plan(State(state): State<AppState>, AuthUser(me): AuthUser, headers: HeaderMap) -> ApiResult<impl IntoResponse> {
    admin_only(&me)?;
    let st = state.clone();
    let body = detached::run_telling(&state, me.id, &headers, "audit.plan", None, |told| async move { plan(&st, &Arc::new(told)).await }).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], body))
}

/// 先整個驗一次（`verify`），再試算要重算哪些（`plan`）。/ Verifies it all first (`verify`), then works out what would be re-hashed (`plan`).
async fn plan(state: &AppState, told: &Arc<Told>) -> ApiResult<Json<Value>> {
    let (check, report) = doctor::audit_log_check(&state.db, detached::far(told, "verify")).await;
    let mut tables = Vec::new();
    if let Some(report) = &report {
        let failing = failing_tables(report);
        let broken: Vec<_> = failing.iter().map(|f| f.0).collect();
        let plans = db::audit_chain::reseal_plan(&state.db, &broken, detached::far(told, "plan")).await.map_err(|e| ApiError::internal(format!("{e:#}")))?;
        for t in &report.tables {
            let mut v = serde_json::to_value(t).map_err(|e| ApiError::internal(e.to_string()))?;
            let plan = plans.iter().find(|p| p.table == t.table);
            let problem = failing.iter().find(|f| f.0.name() == t.table).map(|f| f.1.clone());
            if let Value::Object(m) = &mut v {
                m.insert("problem".into(), json!(problem));
                m.insert("rehash".into(), json!(plan.map(|p| p.rehash).unwrap_or(0)));
                m.insert("from_row".into(), json!(plan.and_then(|p| p.from_row)));
                m.insert("retire".into(), json!(plan.map(|p| p.retire).unwrap_or(0)));
            }
            tables.push(v);
        }
    }
    let mut reseals = db::audit_chain::list_reseals(&state.db).await?;
    // 全部給（每次封存是管理員刻意做的事，不會多到哪去），頁面自己分頁；上限只是保險。
    // All of them (each is a deliberate admin act, so they stay few); the page pages them. The cap is a safeguard.
    reseals.reverse();
    reseals.truncate(RESEAL_HISTORY_MAX);
    Ok(Json(json!({
        "status": check.status.as_str(),
        "fingerprint": check.fingerprint,
        "detail": check.detail,
        "can_reseal": check.status == Status::Fail,
        "tables": tables,
        "reseals": reseals,
        "anchors_file": state.db.audit.anchors_file().is_some(),
    })))
}

#[utoipa::path(post, path = "/api/site/health/audit/reseal", tag = "Site Settings", security(("bearer" = [])), request_body = super::schemas::AuditResealBody, responses(
    (status = 200, description = "Re-sealed; the whole health answer, as GET, plus `resealed` (one record per table)", body = super::schemas::ServerHealth),
    (status = 400, description = "{note: [msg]}, or code not_a_problem (the audit log is not failing now)", body = super::schemas::ErrorBody),
    (status = 403, description = "admin_only, or reauth_required", body = super::schemas::MfaError),
    (status = 409, description = "code changed: the audit-log result differs from the fingerprint sent", body = super::schemas::ErrorBody),
    (status = 503, description = "code cannot_verify: the audit log couldn't be verified, so whether there is a problem isn't known", body = super::schemas::ErrorBody)
))]
async fn audit_reseal(State(state): State<AppState>, AuthUser(me): AuthUser, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<impl IntoResponse> {
    admin_only(&me)?;
    let sent_fp = body.get("fingerprint").and_then(Value::as_str).unwrap_or_default().to_string();
    let note = body.get("note").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    check_note(&note, "Say what happened, so whoever reads the audit log later knows why it was re-sealed.")?;
    mfa::require_reauth(&state, &headers, &me, body.get("reauth")).await?;
    let st = state.clone();
    let body = detached::run_telling(&state, me.id, &headers, "audit.reseal", None, |told| async move { reseal(&st, &me, &sent_fp, &note, &Arc::new(told)).await }).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], body))
}

/// 再驗一次還是同一個問題（`verify`）才封存（`seal`）；之後整個再驗一次（`again`），檢查就用那份結果，驗不了的話也是。一次一個人。
/// Re-sealed (`seal`) only while verifying once more still finds the same problem (`verify`); then all of it is verified again (`again`), and the checks use what that
/// came to, also when it couldn't be done. One at a time.
async fn reseal(state: &AppState, me: &User, sent_fp: &str, note: &str, told: &Arc<Told>) -> ApiResult<Json<Value>> {
    let _turn = state.db.audit.reseal_turn().await;
    let (check, report) = doctor::audit_log_check(&state.db, detached::far(told, "verify")).await;
    let report = report.ok_or_else(|| cannot_verify(&check))?;
    if report.ok {
        return Err(not_a_problem("Only a failing audit log can be re-sealed."));
    }
    if check.fingerprint != sent_fp {
        return Err(changed());
    }
    let targets = failing_tables(&report);
    let by = db::audit_chain::ResealBy { user_id: Some(me.id), username: &me.username, note };
    let done = db::audit_chain::reseal(&state.db, &targets, &by, detached::far(told, "seal")).await.map_err(|e| ApiError::internal(format!("cannot re-seal the audit log: {e:#}")))?;
    // 記進 Logs（寫在新的鏈頭後面）。/ Into the Logs, after the new head.
    let parts: Vec<String> = done.iter().map(reseal_summary).collect();
    let msg = format!("{} re-sealed the audit log: {}. Note: {note}", me.username, parts.join("; "));
    state.gateway.event("audit_reseal", None, None, None, msg).await;
    let (again, _) = doctor::audit_log_check(&state.db, detached::far(told, "again")).await;
    let checks = run_checks(state, AuditLog::Just(Box::new(again))).await;
    let mut out = health_body(state, checks).await?;
    if let Value::Object(m) = &mut out {
        m.insert("resealed".into(), serde_json::to_value(&done).map_err(|e| ApiError::internal(e.to_string()))?);
    }
    Ok(Json(out))
}

/// Logs 的一句：哪張表、原本的問題、重算幾列、作廢幾行。/ One clause for the Logs: table, problem, rows re-hashed, lines set aside.
fn reseal_summary(r: &db::audit_chain::ResealRecord) -> String {
    let rows = match r.from_row {
        Some(from) => format!("{} rows re-hashed from row {from}", r.rehashed),
        None => "no rows re-hashed".to_string(),
    };
    let problem = r.problem.strip_prefix(&format!("{}: ", r.table)).unwrap_or(&r.problem);
    format!("{} (was {problem}; {rows}, {} earlier checkpoints set aside)", r.table, r.retired)
}
