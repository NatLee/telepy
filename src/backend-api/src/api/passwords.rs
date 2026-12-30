//! 密碼：自己改（或第一次設定）、管理員發重設連結、管理員設臨時密碼、連結頁（公開）。規則在 `password_rules`，
//! 設計與約定在 `.claude/rules/accounts.md`。
//! Passwords: change your own (or set a first one), an admin's reset link, an admin's temporary password, and the
//! public link page's two calls. The rules are in `password_rules`; the design notes in `.claude/rules/accounts.md`.

use crate::util::TimeMath;
use crate::util::JsonAt;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{body_object, AppJson};
use super::admin_cli;
use super::first_proof::{ask_provider, provider_just_confirmed};
use crate::access_change::{Actor, Doer};
use crate::auth::extractor::{CurrentSession, Delegated};
use crate::auth::sessions;
use crate::auth::password::{check_password, make_password};
use crate::auth::AuthUser;
use crate::client_ip::ClientMeta;
use crate::db::{self, passwords::Pending, users::User};
use crate::error::{ApiError, ApiResult};
use crate::gateway::event_log::LoggedChange;
use crate::password_rules;
use crate::state::AppState;
use crate::util::{db_time, db_to_iso_utc_z, human_duration, json_str, now_db, parse_db_datetime, plural, utc_minutes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(change_password))
        .routes(routes!(link_check))
        .routes(routes!(link_redeem))
        .routes(routes!(admin_status))
        .routes(routes!(admin_link_create, admin_link_revoke))
        .routes(routes!(admin_temporary))
}

/// 重設連結的有效時間（秒）：預設 3 天，1 小時到 7 天。/ A reset link's lifetime: default 3 days, 1 hour to 7 days.
pub const LINK_DEFAULT_SECS: i64 = 3 * 24 * 3600;
pub const LINK_SECS_RANGE: std::ops::RangeInclusive<i64> = 3600..=7 * 24 * 3600;
/// 臨時密碼能用幾天：設好之後這麼久還沒被換掉，就不能再拿來登入（管理員再設一組，或發重設連結）。重設連結最長也是 7 天。
/// 沒有期限的話，一組管理員知道、多半經聊天軟體傳過的密碼會永遠有效，而設定它的時候對方的兩步驟驗證已經被移除了。
/// How many days a temporary password works: not replaced within this long after it was set, it no longer signs in
/// (an administrator sets another, or sends a reset link). A reset link lives 7 days at most as well. Without an end, a
/// password the administrator knows — and probably sent over chat — worked for ever, on an account whose two-step
/// sign-in was removed when it was set.
pub const TEMPORARY_PASSWORD_DAYS: i64 = 7;
/// 連結頁的路徑（祕密放在 `#` 後面，不會進伺服器 log、代理或 Referer）。/ The link page; the secret goes after `#`.
pub const LINK_PAGE: &str = "/account-setup";

// ---------------------------------------------------------------- shared helpers

/// 有可用的密碼（`!` 開頭 = Django 的 unusable password）。/ Has a usable password (`!…` is Django's unusable one).
pub fn has_password(user: &User) -> bool {
    !user.password.is_empty() && !user.password.starts_with('!')
}

/// 這個帳號的臨時密碼待辦（快取整張表 ≤ 5 秒）。/ This account's temporary-password state (whole table cached ≤ 5 s).
pub async fn pending_for(state: &AppState, user_id: i64) -> sqlx::Result<Pending> {
    if let Some(map) = state.mfa.pending.get(&()) {
        return Ok(map.get(&user_id).copied().unwrap_or_default());
    }
    let map = Arc::new(db::passwords::pending_all(&state.db).await?);
    let p = map.get(&user_id).copied().unwrap_or_default();
    state.mfa.pending.insert((), map);
    Ok(p)
}

/// 臨時密碼的期限（純函式）：設定的時間 + [`TEMPORARY_PASSWORD_DAYS`]。/ When a temporary password ends (pure).
pub fn temporary_ends(set_at: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
    set_at.plus(crate::util::span::days(TEMPORARY_PASSWORD_DAYS))
}

/// 這個帳號還沒換掉的臨時密碼到什麼時候為止（DB 時間格式）；沒有臨時密碼 = None。平常只讀快取的待辦表，有臨時密碼
/// 才多讀一次設定時間。
/// Until when this account's temporary password works (DB time format); None without one. Normally only the cached
/// pending map is read; the set time is read only while a temporary password waits.
pub async fn temporary_until(state: &AppState, user_id: i64) -> sqlx::Result<Option<String>> {
    if !pending_for(state, user_id).await?.must_change_password {
        return Ok(None);
    }
    let set_at = db::passwords::temporary_set_at(&state.db, user_id).await?;
    Ok(set_at.as_deref().and_then(parse_db_datetime).map(|t| db_time(temporary_ends(t).and_utc())))
}

/// 臨時密碼過期了（有臨時密碼而且期限已過）。/ The temporary password has run out.
pub async fn temporary_expired(state: &AppState, user_id: i64) -> sqlx::Result<bool> {
    Ok(temporary_until(state, user_id).await?.is_some_and(|until| until.as_str() <= now_db().as_str()))
}

fn invalidate(state: &AppState) {
    state.mfa.pending.invalidate_all();
}

/// 密碼不歸 Telepy 管的帳號：提供者用 SCIM 管理的，或經由單一登入進來、本來就沒有密碼的。給它一個密碼 = 多一個身分
/// 提供者停用不了的入口。只算開著的提供者：關掉的誰都放不進來，再不給密碼，這個人就沒有路可以進來了。還沒換掉的臨時密碼
/// 是 Telepy 給的，提供者又打開也一樣：忘了或過期了，要能再給一組。回傳 (kind, 提供者名稱)。
/// Accounts whose password Telepy must not hand out: managed by a provider over SCIM, or coming in through single sign-on
/// without a password of their own. A password there is a way in that offboarding at the provider does not close. Only
/// providers that are on count: one that is off lets nobody in, and refusing a password as well would leave no way at all.
/// A temporary password nobody has replaced yet is Telepy's doing, also once the provider is back on: forgotten or run
/// out, another can be given.
pub async fn managed_by(state: &AppState, user: &User) -> sqlx::Result<Option<(&'static str, String)>> {
    if pending_for(state, user.id).await?.must_change_password {
        return Ok(None);
    }
    if let Some(p) = db::scim::manager_of(&state.db, user.id).await? {
        return Ok(Some(("scim", p)));
    }
    if has_password(user) {
        return Ok(None);
    }
    Ok(crate::ways_in::of(state, user).await?.sso_on().next().map(|p| ("sso", p.name.clone())))
}

/// 給網頁的樣子：`{kind, provider}`，或 null。/ As the web gets it: `{kind, provider}`, or null.
pub fn managed_json(by: Option<(&'static str, String)>) -> Value {
    json!(by.map(|(kind, provider)| json!({ "kind": kind, "provider": provider })))
}

fn code_error(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// 密碼不歸 Telepy 管（[`managed_by`]）就是錯誤，說出誰在管。/ An error naming who is in charge when the password isn't Telepy's to set ([`managed_by`]).
async fn ours_to_set(state: &AppState, user: &User) -> ApiResult<()> {
    let Some((kind, provider)) = managed_by(state, user).await? else { return Ok(()) };
    let msg = match kind {
        "scim" => format!("{provider} manages this account over SCIM, so its password can't be set in Telepy."),
        _ => format!("This account signs in through {provider}. A Telepy password would be a way in that {provider} can't close."),
    };
    Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": msg, "code": "password_managed_elsewhere", "kind": kind, "provider": provider })))
}

fn rule_error(p: password_rules::Problem) -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        json!({ "error": p.message(), "code": "password_rule", "rule": p.code(), "min": password_rules::MIN_CHARS, "max": password_rules::MAX_CHARS }),
    )
}

/// 必填的字串欄位（空字串也算沒填）。/ A required string field (empty counts as missing).
fn required_str(body: &Value, key: &str) -> ApiResult<String> {
    match body.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        Some(Value::String(_)) | Some(Value::Null) | None => Err(ApiError::field(key, "This field is required.")),
        Some(_) => Err(ApiError::field(key, "Must be a string.")),
    }
}

fn optional_bool(body: &Value, key: &str, default: bool) -> ApiResult<bool> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(ApiError::field(key, "Must be true or false.")),
    }
}

/// 一行紀錄的尾巴：幾個瀏覽器因此登出了。/ The tail of a line: how many browsers were signed out by it.
fn and_signed_out(browsers: usize) -> String {
    if browsers > 0 { format!("; {} signed out", plural(browsers, "browser", "browsers")) } else { String::new() }
}

async fn hash(password: String) -> ApiResult<String> {
    tokio::task::spawn_blocking(move || make_password(&password)).await.map_err(|e| ApiError::internal(e.to_string()))
}

// ---------------------------------------------------------------- your own password

/**
 * 改自己的密碼；沒有密碼的帳號（Google / passkey）可以設第一個。改完預設登出其他瀏覽器。
 * Change your password, or set a first one on an account without (Google / passkey). Other browsers are signed out
 * unless `sign_out_others` is false.
 */
#[utoipa::path(post, path = "/api/auth/password", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::PasswordChangeRequest, responses(
    (status = 200, body = super::schemas::PasswordChanged),
    (status = 400, description = "code = wrong_password | password_rule (+ rule, min, max) | password_managed_elsewhere (+ kind, provider)", body = super::schemas::PasswordError),
    (status = 403, description = "code = reauth_required (setting a first password on an account with a second factor) | recent_sign_in_required (without one: a sign-in provider has to confirm it's you first; `providers` = which can)", body = super::schemas::MfaError),
    (status = 429, description = "code = too_many_attempts: too many wrong current passwords; `retry_after` = seconds", body = Object),
))]
async fn change_password(
    State(state): State<AppState>,
    Doer(user, actor): Doer,
    CurrentSession(sid): CurrentSession,
    meta: ClientMeta,
    headers: HeaderMap,
    AppJson(body): AppJson<Value>,
) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    let new = required_str(&body, "new_password")?;
    let sign_out_others = optional_bool(&body, "sign_out_others", true)?;
    if has_password(&user) {
        let current = required_str(&body, "current_password")?;
        if let Some(p) = password_rules::problem(&new, &user.username, Some(&current)) {
            return Err(rule_error(p));
        }
        check_current(&state, &user, &meta, current).await?;
    } else {
        if let Some(p) = password_rules::problem(&new, &user.username, None) {
            return Err(rule_error(p));
        }
        ours_to_set(&state, &user).await?;
        // 沒有舊密碼可以證明是本人：有第二因素就再驗一次，沒有就要登入的提供者剛說過是本人（偷到一個舊的登入不能拿來加密碼）。
        // No old password to prove it: a second factor when there is one, else their sign-in provider has just said it's
        // them (a stolen old session must not be able to plant a password).
        if super::mfa::factors(&state, user.id).await?.any() {
            super::mfa::require_reauth(&state, &headers, &user, body.get("reauth")).await?;
        } else if !provider_just_confirmed(&state, sid).await? {
            return Err(ask_provider(&state, &user).await?);
        }
    }
    let first = !has_password(&user);
    // 舊的重設連結不再需要；臨時密碼的「先換密碼」完成（跟密碼同一個交易）。
    // Older reset links are moot; the temporary password is replaced (one transaction with the password).
    let hashed = hash(new).await?;
    let mut change = state.gateway.event_log().change().await?;
    let ended = db::passwords::change_password(change.conn(), user.id, &hashed).await?;
    let gone = if sign_out_others { db::web_sessions::revoke_for_user(change.conn(), user.id, sid, "user").await? } else { Vec::new() };
    let signed_out = gone.len();
    let what = if first { "set a password" } else { "changed their password" };
    // 用 token 改的自己不在瀏覽器裡，登出的就不是「其他」瀏覽器。/ With a token there is no browser of one's own, so the ones signed out are not the "other" ones.
    let (one, many) = if sid.is_some() { ("other browser", "other browsers") } else { ("browser", "browsers") };
    let out = if signed_out > 0 { format!(", signing out {}", plural(signed_out, one, many)) } else { String::new() };
    let link = if ended.link { "; a reset link for it stopped working" } else { "" };
    change.tell("password_changed", None, &format!("{actor} {what}{out}{link}")).await?;
    change.commit().await?;
    if ended.to_do {
        invalidate(&state);
    }
    sessions::revoked_all(&state, &gone, "user");
    Ok(Json(json!({ "changed": true, "signed_out": signed_out })))
}

/// 比對目前的密碼；打錯照登入的上限算（同一個帳號名稱 + 來源）。/ Check the current password, counted like sign-ins.
pub(crate) async fn check_current(state: &AppState, user: &User, meta: &ClientMeta, current: String) -> ApiResult<()> {
    let settings = db::settings::get_solo(&state.db).await?;
    let rule = crate::signin_limit::Rule::from_settings(settings.signin_max_failures, settings.signin_lockout_minutes);
    let ip = meta.ip.as_deref();
    if rule.max_failures > 0 {
        if let Err(left) = state.signin_limits.begin(&user.username, ip, rule) {
            return Err(super::auth::too_many_attempts(left));
        }
    }
    let encoded = user.password.clone();
    let ok = tokio::task::spawn_blocking(move || check_password(&current, &encoded)).await.map_err(|e| ApiError::internal(e.to_string()))?;
    if ok {
        state.signin_limits.clear(&user.username, ip);
        return Ok(());
    }
    if rule.max_failures > 0 {
        if let Some(left) = state.signin_limits.locked(&user.username, ip) {
            return Err(super::auth::too_many_attempts(left));
        }
    }
    Err(code_error(StatusCode::BAD_REQUEST, "wrong_password", "The current password is not right."))
}

// ---------------------------------------------------------------- the link page (public)

/// 連結的狀態：能用就回 (連結, 帳號)，否則是給連結頁的錯誤。/ A link's state: usable → (link, account), else the page's error.
async fn usable_link(state: &AppState, token: &str) -> ApiResult<(db::passwords::LinkRow, User)> {
    let invalid = || code_error(StatusCode::BAD_REQUEST, "link_invalid", "This link doesn't work. Ask your administrator for a new one.");
    let link = db::passwords::link_by_hash(&state.db, &crate::oauth::hash_token(token)).await?.ok_or_else(invalid)?;
    if link.used_at.is_some() {
        return Err(code_error(StatusCode::BAD_REQUEST, "link_used", "This link has been used already. Ask your administrator for a new one."));
    }
    if link.revoked_at.is_some() {
        return Err(invalid());
    }
    if !link.live(&now_db()) {
        return Err(code_error(StatusCode::BAD_REQUEST, "link_expired", "This link has expired. Ask your administrator for a new one."));
    }
    let user = db::users::person_by_id(&state.db, link.user_id).await?.filter(|u| u.is_active).ok_or_else(invalid)?;
    // 發連結之後，提供者才接手（SCIM）或又打開。/ A provider took over (SCIM), or was switched on again, after the link was sent.
    ours_to_set(state, &user).await?;
    Ok((link, user))
}

fn token_field(body: &Value) -> ApiResult<String> {
    let t = json_str(body, "token").unwrap_or_default();
    // 32 bytes 的 base64url = 43 個字元；離譜的長度直接當無效。/ 32 bytes base64url = 43 chars; anything odd is invalid.
    if t.is_empty() || t.len() > 128 {
        return Err(code_error(StatusCode::BAD_REQUEST, "link_invalid", "This link doesn't work. Ask your administrator for a new one."));
    }
    Ok(t)
}

/// 連結頁打開時：這條連結是給誰的、到什麼時候；密碼現在歸提供者管就馬上說，不等人打完兩次新密碼（提供者關掉之後，
/// 同一條連結又能用）。
/// When the link page opens: whose link it is and until when. A password a provider is in charge of now is refused here,
/// not after the new one was typed twice; the same link works again once that provider is switched off.
#[utoipa::path(post, path = "/api/auth/password-link/check", tag = "Login", request_body = super::schemas::PasswordLinkToken, responses(
    (status = 200, body = super::schemas::PasswordLinkInfo),
    (status = 400, description = "code = link_invalid | link_expired | link_used | password_managed_elsewhere (+ kind, provider)", body = super::schemas::PasswordError),
))]
async fn link_check(State(state): State<AppState>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    let (link, user) = usable_link(&state, &token_field(&body)?).await?;
    // 還沒有密碼的帳號（管理員剛建好的）是「設定帳號」，否則是「重設密碼」：只差在頁面的文字。
    // An account without a password yet (one an admin just created) is "set up", else "reset": only the page's wording.
    let purpose = if has_password(&user) { "reset" } else { "setup" };
    Ok(Json(json!({ "username": user.username, "expires_at": db_to_iso_utc_z(&link.expires_at), "purpose": purpose })))
}

/// 用連結設定新密碼：連結作廢、這個帳號的網頁登入全部登出、臨時密碼的「先換密碼」完成。第二因素不動。
/// Set the new password with the link: the link is used up, the account's web sign-ins end, a pending temporary
/// password is replaced. Second factors stay.
#[utoipa::path(post, path = "/api/auth/password-link/redeem", tag = "Login", request_body = super::schemas::PasswordLinkRedeem, responses(
    (status = 200, body = super::schemas::PasswordLinkDone),
    (status = 400, description = "code = link_invalid | link_expired | link_used | password_rule (+ rule, min, max) | password_managed_elsewhere (+ kind, provider)", body = super::schemas::PasswordError),
))]
async fn link_redeem(State(state): State<AppState>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    let token = token_field(&body)?;
    let password = required_str(&body, "password")?;
    let (link, user) = usable_link(&state, &token).await?;
    if let Some(p) = password_rules::problem(&password, &user.username, None) {
        return Err(rule_error(p));
    }
    let hashed = hash(password).await?;
    // 連結用掉與密碼寫入是同一個交易：不會有「連結沒了、密碼卻沒換」。
    // Using the link up and writing the password are one transaction: never a spent link with the old password.
    let mut change = state.gateway.event_log().change().await?;
    let Some(to_do_done) = db::passwords::redeem_link(change.conn(), link.id, user.id, &hashed).await? else {
        return Err(code_error(StatusCode::BAD_REQUEST, "link_used", "This link has been used already. Ask your administrator for a new one."));
    };
    let gone = db::web_sessions::revoke_for_user(change.conn(), user.id, None, "user").await?;
    let what = if has_password(&user) { "set a new password with a reset link" } else { "set a password with the setup link" };
    let out = if gone.is_empty() { String::new() } else { format!(", signing out {}", plural(gone.len(), "browser", "browsers")) };
    change.tell("password_link", None, &format!("{} {what}{out}", user.username)).await?;
    change.commit().await?;
    if to_do_done {
        invalidate(&state);
    }
    sessions::revoked_all(&state, &gone, "user");
    Ok(Json(json!({ "username": user.username })))
}

// ---------------------------------------------------------------- administrators

async fn admin_only(me: &User) -> ApiResult<()> {
    if me.is_superuser {
        Ok(())
    } else {
        Err(ApiError::forbidden("Permission denied. Only administrators can manage users."))
    }
}

/// 管理員要改別人的密碼之前：對象存在、不是自己、密碼歸 Telepy 管。管理員本人的確認（`Caller::confirm`）由呼叫端在
/// 請求自己的檢查都過了之後做：CLI 的每個碼只能用一次，一個不合規則的臨時密碼不該白白用掉一個。
/// Before an admin changes someone's password: the account exists, isn't yours, and its password is Telepy's to set.
/// The admin's own confirmation (`Caller::confirm`) is the caller's last step, after the request's own checks: a code
/// from the CLI works once, and a temporary password that breaks a rule shouldn't use one up.
async fn admin_target(state: &AppState, me: &User, id: i64) -> ApiResult<User> {
    admin_only(me).await?;
    let target = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    if target.id == me.id {
        return Err(code_error(StatusCode::BAD_REQUEST, "self", "Change your own password on the Security tab."));
    }
    ours_to_set(state, &target).await?;
    Ok(target)
}

/// 管理員的「管理使用者」視窗：這個帳號的密碼狀態。/ The Manage-user modal's view of an account's password.
#[utoipa::path(get, path = "/api/user/users/{id}/password", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), responses(
    (status = 200, body = super::schemas::UserPasswordState),
    (status = 403, description = "Not an administrator; code = cli_sign_in_required for a token other than a `telepy login` sign-in", body = super::schemas::ErrorBody),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn admin_status(State(state): State<AppState>, AuthUser(me): AuthUser, delegated: Delegated, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    admin_cli::guard(&delegated)?;
    admin_only(&me).await?;
    let target = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    let link = match db::passwords::live_link(&state.db, target.id).await? {
        Some(l) => {
            let by = match l.created_by {
                Some(uid) => db::users::by_id(&state.db, uid).await?.map(|u| u.username),
                None => None,
            };
            json!({ "created_at": db_to_iso_utc_z(&l.created_at), "expires_at": db_to_iso_utc_z(&l.expires_at), "created_by": by })
        }
        None => Value::Null,
    };
    let pending = pending_for(&state, target.id).await?;
    let until = temporary_until(&state, target.id).await?;
    let expired = until.as_deref().is_some_and(|u| u <= now_db().as_str());
    Ok(Json(json!({
        "has_password": has_password(&target),
        "second_factor": super::mfa::factors(&state, target.id).await?.any(),
        "managed_by": managed_json(managed_by(&state, &target).await?),
        "link": link,
        // `expires_at` / `expired`：臨時密碼的期限（沒有臨時密碼 = null / false）。/ The temporary password's end.
        "pending": { "password": pending.must_change_password, "factor": pending.reenroll_factor, "expires_at": until.as_deref().map(db_to_iso_utc_z), "expired": expired },
        // 「重設兩步驟驗證」在 passkey 是唯一方式時不能用（`ways_in`）。/ The two-step reset is refused when passkeys are the only way in.
        "ways_in": crate::ways_in::of(&state, &target).await?.json(),
    })))
}

/**
 * 發一條重設連結（之前的作廢）；預設同時登出對方所有網頁登入。第二因素保留：拿到連結的人登入時照樣要過。
 * Issue a reset link (earlier ones stop working); by default the person's web sign-ins end at once. Second factors
 * stay, so whoever opens the link still needs them to sign in.
 */
#[utoipa::path(post, path = "/api/user/users/{id}/password-link", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), request_body = super::schemas::PasswordLinkRequest, responses(
    (status = 201, body = super::schemas::PasswordLinkCreated),
    (status = 400, description = "code = self | password_managed_elsewhere | bad_expiry", body = super::schemas::PasswordError),
    (status = 403, description = "Not an administrator, or code = reauth_required; from the CLI also cli_sign_in_required (not a `telepy login` sign-in) or second_factor_required", body = super::schemas::MfaError),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn admin_link_create(
    State(state): State<AppState>,
    Doer(me, actor): Doer,
    delegated: Delegated,
    Path(id): Path<i64>,
    headers: HeaderMap,
    AppJson(body): AppJson<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let caller = admin_cli::guard(&delegated)?;
    let body = body_object(&body);
    let secs = match body.get("expires_in") {
        None | Some(Value::Null) => LINK_DEFAULT_SECS,
        Some(v) => match v.as_i64() {
            Some(n) if LINK_SECS_RANGE.contains(&n) => n,
            _ => return Err(code_error(StatusCode::BAD_REQUEST, "bad_expiry", "expires_in must be between 3600 (1 hour) and 604800 (7 days) seconds.")),
        },
    };
    let sign_out = optional_bool(&body, "sign_out", true)?;
    let target = admin_target(&state, &me, id).await?;
    caller.confirm(&state, &headers, &me, &body, true).await?;
    let issued = reset_link(&state, &target, &actor, secs, sign_out).await?;
    let base = crate::oauth::issuer(state.config.public_base().as_deref(), &headers);
    Ok((StatusCode::CREATED, Json(issued.json(Some(&base)))))
}

/// 剛發出的連結（祕密只在這裡出現一次）。/ A link just issued; the only time its secret is shown.
pub struct IssuedLink {
    pub token: String,
    pub expires_at: String,
    /// 能用多久，照人說的：「3 days」。/ How long it works, as people say it: "3 days".
    pub valid_for: String,
    /// 前一條還能用，現在不能了。/ The one before it still worked, and no longer does.
    pub replaced: bool,
    pub signed_out: usize,
}

impl IssuedLink {
    pub fn path(&self) -> String {
        format!("{LINK_PAGE}#{}", self.token)
    }
    pub fn json(&self, base: Option<&str>) -> Value {
        let path = self.path();
        let url = base.map(|b| format!("{}{path}", b.trim_end_matches('/')));
        json!({ "token": self.token, "path": path, "url": url, "expires_at": db_to_iso_utc_z(&self.expires_at), "signed_out": self.signed_out })
    }
}

/// 發連結，在呼叫端的寫入裡（重設密碼與建立帳號共用）。稽核日誌的那一行由呼叫端寫：建立帳號只有一行，連結說在裡面。
/// Issue a link inside the caller's write (a password reset or a new account). The audit log's line is the caller's: a new account has one line, and its
/// link is told there.
pub(crate) async fn new_link(conn: &mut SqliteConnection, user_id: i64, by: &Actor, secs: i64) -> sqlx::Result<IssuedLink> {
    let token = crate::oauth::random_token("");
    let expires_at = db_time(chrono::Utc::now().plus(crate::util::span::seconds(secs)));
    let replaced = db::passwords::create_link(conn, user_id, &crate::oauth::hash_token(&token), by.id(), &expires_at).await?;
    Ok(IssuedLink { token, expires_at, valid_for: human_duration(secs), replaced, signed_out: 0 })
}

/// 給已經有的帳號一條重設連結，要的話登出它的瀏覽器（網頁與伺服器指令共用）：連結、登出的瀏覽器和那一行是一個寫入。
/// A reset link for an account there already is, with its browsers signed out if asked for (the web and the server command): the link, the browsers
/// signed out and the line are one write.
async fn reset_link(state: &AppState, target: &User, by: &Actor, secs: i64, sign_out: bool) -> ApiResult<IssuedLink> {
    let mut change = state.gateway.event_log().change().await?;
    let issued = new_link(change.conn(), target.id, by, secs).await?;
    let gone = if sign_out { db::web_sessions::revoke_for_user(change.conn(), target.id, None, "admin").await? } else { Vec::new() };
    let issued = IssuedLink { signed_out: gone.len(), ..issued };
    let before = if issued.replaced { "; the one before it stopped working" } else { "" };
    let what = format!("{by} made a password reset link for {}, valid for {}{before}{}", target.username, issued.valid_for, and_signed_out(issued.signed_out));
    change.tell("password_link", None, &what).await?;
    change.commit().await?;
    sessions::revoked_all(state, &gone, "admin");
    Ok(issued)
}

/// 收回還沒用掉的重設連結。/ Cancel a reset link that hasn't been used.
#[utoipa::path(delete, path = "/api/user/users/{id}/password-link", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), responses(
    (status = 204, description = "No live link any more (also when there was none)"),
    (status = 403, description = "Not an administrator; from the CLI also cli_sign_in_required, second_factor_required or reauth_required (`reauth` in the body)", body = super::schemas::MfaError),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn admin_link_revoke(
    State(state): State<AppState>,
    Doer(me, actor): Doer,
    delegated: Delegated,
    Path(id): Path<i64>,
    headers: HeaderMap,
    AppJson(body): AppJson<Value>,
) -> ApiResult<StatusCode> {
    let caller = admin_cli::guard(&delegated)?;
    admin_only(&me).await?;
    let target = db::users::person_by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    // 網頁照舊不問；CLI 每個寫入都要一個碼。/ The web asks nothing, as before; the CLI needs a code for every write.
    caller.confirm(&state, &headers, &me, &body_object(&body), false).await?;
    let mut change = state.gateway.event_log().change().await?;
    if db::passwords::revoke_links(change.conn(), target.id).await? {
        change.tell("password_link", None, &format!("{actor} cancelled {}'s password reset link", target.username)).await?;
    }
    change.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/**
 * 設臨時密碼：第二因素（驗證器、passkey、復原碼）全部移除、網頁登入全部登出、重設連結作廢；對方下次登入要先換掉
 * 這個密碼，原本有兩步驟驗證的還要重新設定一個。API token 與 CLI 登入不動。
 * Set a temporary password: every second factor goes (authenticator app, passkeys, recovery codes), every web sign-in
 * ends, a reset link stops working; at the next sign-in the person has to choose their own password and, if they
 * had two-step sign-in, set it up again. API tokens and CLI sign-ins are left alone.
 */
#[utoipa::path(post, path = "/api/user/users/{id}/temporary-password", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), request_body = super::schemas::TemporaryPasswordRequest, responses(
    (status = 200, body = super::schemas::TemporaryPasswordSet),
    (status = 400, description = "code = self | password_managed_elsewhere | password_rule (+ rule, min, max)", body = super::schemas::PasswordError),
    (status = 403, description = "Not an administrator, or code = reauth_required; from the CLI also cli_sign_in_required (not a `telepy login` sign-in) or second_factor_required", body = super::schemas::MfaError),
    (status = 404, body = super::schemas::ErrorBody),
))]
async fn admin_temporary(
    State(state): State<AppState>,
    Doer(me, actor): Doer,
    delegated: Delegated,
    Path(id): Path<i64>,
    headers: HeaderMap,
    AppJson(body): AppJson<Value>,
) -> ApiResult<Json<Value>> {
    let caller = admin_cli::guard(&delegated)?;
    let body = body_object(&body);
    let password = required_str(&body, "password")?;
    let target = admin_target(&state, &me, id).await?;
    if let Some(p) = password_rules::problem(&password, &target.username, None) {
        return Err(rule_error(p));
    }
    caller.confirm(&state, &headers, &me, &body, true).await?;
    let r = set_temporary(&state, &target, &actor, password).await?;
    let until = temporary_until(&state, target.id).await?;
    Ok(Json(json!({ "signed_out": r.0, "factors_removed": r.1, "expires_at": until.as_deref().map(db_to_iso_utc_z) })))
}

/// 臨時密碼（網頁與伺服器指令共用），回傳 (登出幾個, 有沒有移除第二因素)。/ Shared with the server command.
pub async fn set_temporary(state: &AppState, target: &User, by: &Actor, password: String) -> ApiResult<(usize, bool)> {
    // 密碼、第二因素、連結與待辦一起寫：不會有一組沒有「一定要換」也沒有期限的臨時密碼。
    // The password, the factors, the links and the to-do are written together: never a temporary password without
    // "must be replaced" and an end date.
    let hashed = hash(password).await?;
    let mut change = state.gateway.event_log().change().await?;
    let ended = db::passwords::set_temporary_password(change.conn(), target.id, &hashed, by.id()).await?;
    let gone = db::web_sessions::revoke_for_user(change.conn(), target.id, None, "admin").await?;
    let signed_out = gone.len();
    let factors = if ended.factors { "; two-step sign-in removed" } else { "" };
    let link = if ended.link { "; their reset link stopped working" } else { "" };
    let what = format!("{by} set a temporary password for {}, valid for {TEMPORARY_PASSWORD_DAYS} days{factors}{link}{}", target.username, and_signed_out(signed_out));
    change.tell("password_temporary", None, &what).await?;
    change.commit().await?;
    state.mfa.clear_failures(target.id);
    invalidate(state);
    sessions::revoked_all(state, &gone, "admin");
    tracing::warn!(%by, user = %target.username, "[AUTH] temporary password set");
    Ok((signed_out, ended.factors))
}

// ---------------------------------------------------------------- the server command

/// `--expires` 的值：`<n>h` 或 `<n>d`，1 小時到 7 天。/ `--expires`: `<n>h` or `<n>d`, 1 hour to 7 days.
pub fn parse_link_lifetime(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    // 單位是最後一個字（以前用位元組切，`3天` 會切在「天」中間而 panic）。/ The unit is the last character (this used
    // to cut by bytes, and `3天` panicked inside the character).
    let (secs_per, n) = if let Some(n) = s.strip_suffix('h') { (3600, n) } else { (86_400, s.strip_suffix('d')?) };
    let n: i64 = n.parse().ok()?;
    let secs = n.checked_mul(secs_per)?;
    LINK_SECS_RANGE.contains(&secs).then_some(secs)
}

/// `telepy-server reset-password`：印出連結，或 `--temporary` 設臨時密碼。回傳結束碼。
/// `telepy-server reset-password`: print a link, or set a temporary password with `--temporary`. Returns the exit code.
pub async fn reset_command(state: &AppState, username: &str, expires: &str, sign_out: bool, temporary: bool) -> anyhow::Result<i32> {
    reset_command_with(state, username, expires, sign_out, temporary, temporary_password_from_shell).await
}

/// 臨時密碼：`TELEPY_TEMPORARY_PASSWORD`，沒有就從 stdin 讀一行。/ The temporary password: TELEPY_TEMPORARY_PASSWORD, else a
/// line from stdin.
fn temporary_password_from_shell() -> std::io::Result<String> {
    if let Ok(p) = std::env::var("TELEPY_TEMPORARY_PASSWORD") {
        if !p.is_empty() {
            return Ok(p);
        }
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// 同 `reset_command`，臨時密碼由呼叫端給（測試不必改行程的環境變數）。/ `reset_command` with the temporary password
/// supplied by the caller, so a test need not change the process environment.
pub async fn reset_command_with(
    state: &AppState,
    username: &str,
    expires: &str,
    sign_out: bool,
    temporary: bool,
    read_password: impl FnOnce() -> std::io::Result<String>,
) -> anyhow::Result<i32> {
    // 只認人的帳號：通道 token 背後那個看不見的身分不是拿來登入的。/ People only: the hidden identity behind a tunnel
    // token is not an account anyone signs in to.
    let user = match db::users::by_username(&state.db, username).await? {
        Some(u) => db::users::person_by_id(&state.db, u.id).await?,
        None => None,
    };
    let Some(user) = user else {
        eoutln!("No account named {username:?}.");
        return Ok(1);
    };
    if let Some((kind, provider)) = managed_by(state, &user).await? {
        let why = if kind == "scim" { "manages this account over SCIM" } else { "is how this account signs in, and it has no password" };
        eoutln!("{provider} {why}; Telepy won't give it a password.");
        return Ok(1);
    }
    if temporary {
        let password = read_password()?;
        if let Some(p) = password_rules::problem(&password, &user.username, None) {
            eoutln!("{}", p.message());
            return Ok(1);
        }
        let (signed_out, removed) = set_temporary(state, &user, &Actor::console(), password).await.map_err(|e| anyhow::anyhow!("{}", e.body))?;
        outln!("{} now has a temporary password. At the next sign-in they choose their own; it works for {TEMPORARY_PASSWORD_DAYS} days.", user.username);
        if removed {
            outln!("Their two-step sign-in was removed; they set it up again after the password.");
        }
        if signed_out > 0 {
            outln!("{} signed out.", plural(signed_out, "browser", "browsers"));
        }
        return Ok(0);
    }
    let Some(secs) = parse_link_lifetime(expires) else {
        eoutln!("--expires takes 1h to 7d, for example 24h or 3d.");
        return Ok(1);
    };
    let issued = reset_link(state, &user, &Actor::console(), secs, sign_out).await.map_err(|e| anyhow::anyhow!("{}", e.body))?;
    let until = utc_minutes(&issued.expires_at);
    outln!("Password reset link for {} (works once, until {until}):", user.username);
    match state.config.public_base() {
        Some(base) => outln!("{}", issued.json(Some(&base)).at("url").as_str().unwrap_or_default()),
        None => {
            outln!("{}", issued.path());
            outln!("PUBLIC_URL is not set: put Telepy's web address in front of it.");
        }
    }
    if !user.is_active {
        outln!("The account is disabled; the link works once an administrator enables it.");
    }
    outln!("Their two-step sign-in stays as it is.");
    if issued.signed_out > 0 {
        outln!("{} signed out.", plural(issued.signed_out, "browser", "browsers"));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temporary_password_ends_seven_days_after_it_was_set() {
        let set = parse_db_datetime("2026-12-08 10:00:00.000000").unwrap();
        assert_eq!(db_time(temporary_ends(set).and_utc()), "2026-12-15 10:00:00.000000");
    }

    #[test]
    fn link_lifetimes() {
        assert_eq!(parse_link_lifetime("3d"), Some(259_200));
        assert_eq!(parse_link_lifetime("24h"), Some(86_400));
        assert_eq!(parse_link_lifetime("1H"), Some(3600));
        assert_eq!(parse_link_lifetime("7d"), Some(604_800));
        for bad in ["", "d", "0h", "8d", "169h", "30m", "-1d", "1.5d", "99999999999999999999d", "3天", "天", "3d天"] {
            assert_eq!(parse_link_lifetime(bad), None, "{bad}");
        }
    }
}

/// 新帳號能不能叫這個名稱；不能就印出為什麼。/ Whether a new account can have this name; if not, prints why.
async fn name_is_free(state: &AppState, username: &str) -> anyhow::Result<bool> {
    if crate::oidc::clean_username(username).as_deref() != Some(username) {
        eoutln!("Use letters, digits and . @ + - _ only, at most 150.");
        return Ok(false);
    }
    if db::users::by_username(&state.db, username).await?.is_some() {
        eoutln!("An account named {username:?} already exists. To give it a way back in: telepy-server reset-password {username}");
        return Ok(false);
    }
    Ok(true)
}

/// 在伺服器上建一個帳號的那一行，寫在建它的那個寫入裡。第一個帳號不用說也是管理員。
/// The line of an account made on the server, in the write that makes it. The first account is an administrator without being told to.
async fn made_here(change: &mut LoggedChange, username: &str, admin: bool, signs_in_with: &str) -> sqlx::Result<()> {
    let what = if admin { "the administrator " } else { "" };
    change.tell("user_created", None, &format!("{} created {what}{username} (signs in with {signs_in_with})", Actor::console())).await
}

/// `telepy-server create-user`：建帳號，印出設定連結（或 `--google` 等第一次 Google 登入）。回傳結束碼。
/// `telepy-server create-user`: create an account and print its setup link (or, with `--google`, wait for its
/// first Google sign-in). Returns the exit code.
pub async fn create_command(state: &AppState, username: &str, email: Option<&str>, admin: bool, google: bool, expires: &str) -> anyhow::Result<i32> {
    let username = username.trim();
    if !name_is_free(state, username).await? {
        return Ok(1);
    }
    let email = match email.map(str::trim).filter(|e| !e.is_empty()) {
        None => None,
        Some(e) => match super::users::clean_email(e) {
            Some(e) => Some(e),
            None => {
                eoutln!("{e:?} is not an email address.");
                return Ok(1);
            }
        },
    };
    let secs = if google { 0 } else {
        match parse_link_lifetime(expires) {
            Some(s) => s,
            None => {
                eoutln!("--expires takes 1h to 7d, for example 24h or 3d.");
                return Ok(1);
            }
        }
    };
    if google {
        let Some(e) = &email else {
            eoutln!("--google needs --email: the person's Google address.");
            return Ok(1);
        };
        if state.config.google_client().is_none() {
            eoutln!("Google sign-in is not set up on this server (SOCIAL_GOOGLE_CLIENT_ID).");
            return Ok(1);
        }
        let domain = e.split_once('@').map(|(_, d)| d.to_ascii_lowercase()).unwrap_or_default();
        if !db::settings::get_solo(&state.db).await?.register_domains(&state.config.default_register_domains).contains(&domain) {
            eoutln!("Google accounts from {domain} can't sign in here. Add the domain under Site settings → Registration & keys first.");
            return Ok(1);
        }
        if db::passwords::google_invite_by_email(&state.db, e).await?.is_some() {
            eoutln!("Another account is already waiting for {e}.");
            return Ok(1);
        }
    }
    // 帳號、它的管理員身分、它怎麼進來（Google 的邀請或設定連結）和那一行是一個寫入：做不完的話，不會留下一個沒有路可以進來、日誌裡也沒有的帳號。
    // The account, its administrator role, its way in (the Google invitation or the setup link) and the line are one write: when it can't be finished,
    // no account is left that has no way in and no line in the log.
    let hash = crate::auth::password::unusable_password();
    let mut change = state.gateway.event_log().change().await?;
    let (id, first) = db::users::insert(change.conn(), &db::users::NewUser { username, password_hash: &hash, email: email.as_deref().unwrap_or(""), first_name: "", last_name: "" }, true).await?;
    if admin {
        db::users::set_superuser_on(change.conn(), id, true).await?;
    }
    if google {
        let e = email.unwrap_or_default();
        db::passwords::create_google_invite(change.conn(), id, &e, None).await?;
        made_here(&mut change, username, admin || first, "Google").await?;
        change.commit().await?;
        outln!("Created {username}. It is linked on the first Google sign-in as {e}.");
        return Ok(0);
    }
    let issued = new_link(change.conn(), id, &Actor::console(), secs).await?;
    made_here(&mut change, username, admin || first, &format!("a setup link, valid for {}", issued.valid_for)).await?;
    change.commit().await?;
    let until = utc_minutes(&issued.expires_at);
    outln!("Created {username}. Setup link (works once, until {until}):");
    match state.config.public_base() {
        Some(base) => outln!("{}", issued.json(Some(&base)).at("url").as_str().unwrap_or_default()),
        None => {
            outln!("{}", issued.path());
            outln!("PUBLIC_URL is not set: put Telepy's web address in front of it.");
        }
    }
    Ok(0)
}

/// `telepy-server create-superuser`：建一個用密碼登入的管理員。回傳結束碼。
/// `telepy-server create-superuser`: create an administrator who signs in with a password. Returns the exit code.
pub async fn create_superuser(state: &AppState, username: &str, email: &str, password: &str) -> anyhow::Result<i32> {
    if !name_is_free(state, username).await? {
        return Ok(1);
    }
    // 密碼先算好：算一次要一陣子，那段時間不能拿著寫入的連線（伺服器可能正開著）。/ The password is hashed first: that takes a while, and the write connection must not be held meanwhile (the server may be running).
    let hashed = make_password(password);
    let mut change = state.gateway.event_log().change().await?;
    let (id, _) = db::users::insert(change.conn(), &db::users::NewUser { username, password_hash: &hashed, email, first_name: "", last_name: "" }, true).await?;
    db::users::set_superuser_on(change.conn(), id, true).await?;
    made_here(&mut change, username, true, "a password").await?;
    change.commit().await?;
    outln!("superuser '{username}' created (id={id})");
    Ok(0)
}
