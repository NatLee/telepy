//! 兩步驟驗證（TOTP、passkey、復原碼）的端點。邏輯見 `mfa/`，儲存見 `db/mfa.rs`。
//!
//! 登入（公開）：
//! - 帳密 / Google 通過後，若帳號有任一第二因素，`/api/auth/token`、`/api/auth/google/token` 回
//!   `{mfa_required: true, mfa_token, methods}`（不發 token）；`POST /api/auth/mfa/verify` 以 TOTP / 復原碼 / passkey
//!   完成後才回 token pair。passkey 的選項來自 `POST /api/auth/mfa/passkey/options`。
//! - 免密碼：`POST /api/auth/passkey/options` → 瀏覽器（含 autofill）→ `POST /api/auth/passkey/login`。
//!
//! 管理（要登入）：`GET /api/auth/mfa`、TOTP setup/enable/disable、復原碼重產、passkey 註冊/改名/刪除。新增 / 移除因素與
//! 重產復原碼都要「再驗證」（`reauth`；帳號還沒有任何因素時免）。`DELETE /api/user/users/{id}/mfa`：管理員重設。
//!
//! 錯誤：`{error, code}`，code ∈ mfa_expired / mfa_invalid / mfa_locked / reauth_required / passkey_failed / passkey_unavailable。
//! 驗證失敗刻意回 400 而不是 401：前端 `apiFetch` 收到任何 401 都會登出，再驗證時輸錯碼不該把人踢出去。
//! Failed verifications are 400, not 401: the frontend logs out on any 401, and a mistyped re-auth code must not.
//! Two-factor endpoints: login second step, passwordless passkey login, factor management, re-authentication.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use webauthn_rs::prelude::{DiscoverableKey, Passkey, PublicKeyCredential, RegisterPublicKeyCredential, Uuid, Webauthn};

use super::first_proof::Asking;
use super::sign_ins::{self, Attempt};
use super::AppJson;
use crate::access_change::{Actor, Doer};
use crate::api::auth::token_pair;
use crate::auth::AuthUser;
use crate::client_ip::ClientMeta;
use crate::db::{self, users::User};
use crate::error::{is_unique_violation, ApiError, ApiResult};
use crate::gateway::event_log::LoggedChange;
use crate::mfa::passkey::{credential_id_b64, relying_party, Ceremony, Purpose, MAX_NAME_CHARS};
use crate::mfa::{self, LoginChallenge};
use crate::state::AppState;
use crate::util::{and_so_on, db_to_iso, opt_db_to_iso, plural, quoted};
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(mfa_verify))
        .routes(routes!(mfa_passkey_options))
        .routes(routes!(passkey_login_options))
        .routes(routes!(passkey_login))
        .routes(routes!(status))
        .routes(routes!(reauth_options))
        .routes(routes!(totp_setup))
        .routes(routes!(totp_enable))
        .routes(routes!(totp_disable))
        .routes(routes!(recovery_regenerate))
        .routes(routes!(passkey_register_options))
        .routes(routes!(passkey_register))
        .routes(routes!(passkey_rename, passkey_delete))
        .routes(routes!(admin_reset))
}

fn mfa_error(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

fn rp(state: &AppState, headers: &HeaderMap) -> ApiResult<Webauthn> {
    let issuer = crate::oauth::issuer(state.config.public_base().as_deref(), headers);
    relying_party(&issuer).map_err(|e| mfa_error(StatusCode::BAD_REQUEST, "passkey_unavailable", e))
}

/// webauthn-rs 的選項物件 → `{challenge_id, publicKey, mediation?}`（前端把 publicKey 交給瀏覽器）。
fn options_json(challenge_id: String, options: &impl serde::Serialize) -> Value {
    let v = serde_json::to_value(options).unwrap_or(Value::Null);
    json!({ "challenge_id": challenge_id, "publicKey": v.get("publicKey").cloned().unwrap_or(Value::Null), "mediation": v.get("mediation").cloned().unwrap_or(Value::Null) })
}

// ---------------------------------------------------------------- factors

/// 使用者目前有哪些第二因素。/ The user's second factors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Factors {
    pub totp: bool,
    pub passkeys: usize,
    /// 還沒用過的復原碼有幾組。不是一種因素：有了因素才有它，用光了第二步還在。/ How many recovery codes are unused. Not a factor: they
    /// come with one, and once they are used up there is a second step all the same.
    pub recovery_codes: i64,
}

impl Factors {
    pub fn any(&self) -> bool {
        self.totp || self.passkeys > 0
    }
    /// 現在拿得出來的證明。/ The proofs that can be given right now.
    pub fn methods(&self) -> Vec<&'static str> {
        let mut m = Vec::new();
        if self.passkeys > 0 {
            m.push("passkey");
        }
        if self.totp {
            m.push("totp");
        }
        if self.any() && self.recovery_codes > 0 {
            m.push("recovery_code");
        }
        m
    }
}

/// 請人確認是本人的那句話，只提他現在拿得出來的。/ The sentence that asks somebody to confirm it's them names only what they can give.
pub(crate) fn asks_for(methods: &[&str]) -> String {
    let said: Vec<String> = methods
        .iter()
        .filter_map(|method| match *method {
            "passkey" => Some("your passkey"),
            "totp" => Some("a code from your authenticator app"),
            "recovery_code" => Some("a recovery code"),
            _ => None,
        })
        .map(String::from)
        .collect();
    format!("Confirm it's you with {}.", and_so_on(&said, "or"))
}

pub async fn factors(state: &AppState, user_id: i64) -> sqlx::Result<Factors> {
    let totp = db::mfa::get(&state.db, user_id).await?.map(|r| r.totp_enabled()).unwrap_or(false);
    let passkeys = db::mfa::passkeys_for_user(&state.db, user_id).await?.len();
    let recovery_codes = db::mfa::recovery_remaining(&state.db, user_id).await?;
    Ok(Factors { totp, passkeys, recovery_codes })
}

/// 站台要求的因素（快取 ≤ 5 秒）。/ The site's required factors, cached for at most 5 s.
pub async fn requirement(state: &AppState) -> sqlx::Result<mfa::Requirement> {
    if let Some(r) = state.mfa.requirement.get(&()) {
        return Ok(r);
    }
    let s = db::settings::get_solo(&state.db).await?;
    let r = mfa::Requirement { totp: s.mfa_require_totp, passkey: s.mfa_require_passkey };
    state.mfa.requirement.insert((), r);
    Ok(r)
}

/// 管理員要求、但這位使用者還沒設定的因素；兩個開關都關時不查使用者的因素。
/// Required factors the user still lacks; the user's factors are only read when a switch is on.
///
/// 臨時密碼留下的待辦也在這裡（`api::passwords`）：`"password"` 排第一（先換掉臨時密碼），`"factor"` = 原本有第二因素、被臨時
/// 密碼清掉了，要重新設定一個（任一種；站台已經要求某一種時就由那一項代表）。所以閘門、WebSocket、token 全部照舊。
/// What a temporary password left to do is reported here too (`api::passwords`): `"password"` first, then `"factor"`
/// (the account had a second factor that the temporary password removed; any kind will do, and a site requirement
/// already listed stands for it). So the gate, the sockets and the tokens need nothing new.
pub async fn enrollment_missing(state: &AppState, user_id: i64) -> sqlx::Result<Vec<&'static str>> {
    let req = requirement(state).await?;
    let pending = super::passwords::pending_for(state, user_id).await?;
    if !req.any() && !pending.must_change_password && !pending.reenroll_factor {
        return Ok(Vec::new());
    }
    let f = factors(state, user_id).await?;
    let site = mfa::missing_factors(req.totp, req.passkey, f.totp, f.passkeys);
    let mut out = Vec::new();
    if pending.must_change_password {
        out.push("password");
    }
    if pending.reenroll_factor && !f.any() && site.is_empty() {
        out.push("factor");
    }
    out.extend(site);
    Ok(out)
}

/// 登入的最後一步，三條路共用（沒有第二步的密碼或 Google、通過了的第二步、passkey）：先開 session，開成了才是一次成功的登入。帳號在驗證通過之後、
/// 這一刻之前被停用的話 session 開不成（`web_sessions::create` 只給啟用中的帳號）：那是一次被擋下的登入，跟別處一樣記成 `inactive`。先記再開的話，
/// 登入紀錄、「上次登入」和 webhook 會說這個人登入成功了，而他拿到的是 401。
/// The last step of a sign-in, shared by its three ways (a password or Google without a second step, a second step that passed, a passkey): the
/// session first, and only once there is one is it a sign-in that succeeded. An account disabled after it was checked and before this moment gets no
/// session (`web_sessions::create` gives one to an active account only): that is a sign-in that was refused, recorded as `inactive` like the others.
/// Recorded first, the history, "last sign-in" and the webhook said this person had signed in, while what they got was a 401.
async fn signed_in(state: &AppState, user_id: i64, meta: &ClientMeta, method: &'static str, second_factor: Option<&'static str>) -> ApiResult<Value> {
    match token_pair(state, user_id, meta, method, second_factor).await {
        Ok(tokens) => {
            // session 已經開好了，這個人是登入了：「上次登入」的時間寫不進去不能讓他拿到一個錯誤，卻留下一個沒有人拿到的 session。
            // The session exists, so this person is signed in: a "last sign-in" time that can't be written must not hand them an error and leave a
            // session nobody was given.
            if let Err(e) = db::users::touch_last_login(&state.db, user_id).await {
                tracing::warn!(user_id, error = %e, "cannot note the time of a sign-in");
            }
            sign_ins::record(state, user_id, meta, Attempt::ok(method, second_factor)).await;
            Ok(tokens)
        }
        Err(refused) => {
            if refused.body.get("signed_out").and_then(Value::as_str) == Some("disabled") {
                sign_ins::record(state, user_id, meta, Attempt::failed(method, second_factor, "inactive")).await;
            }
            Err(refused)
        }
    }
}

/// 帳密 / Google 第一關通過後：沒有 2FA → token pair；有 → 登入挑戰。`first_factor` = password / google。
/// After the first factor (password / google): tokens, or a challenge when the account has 2FA.
pub async fn complete_login(state: &AppState, user: &User, first_factor: &'static str, meta: &ClientMeta) -> ApiResult<Value> {
    let f = factors(state, user.id).await?;
    if !f.any() {
        // 沒有第二步，這裡就是登入完成（有第二步時由 mfa_verify 記）。/ No second step: the login completes here.
        return signed_in(state, user.id, meta, first_factor, None).await;
    }
    let token = crate::oauth::random_token("");
    state.mfa.challenges.insert(token.clone(), LoginChallenge::new(user.id, first_factor));
    Ok(json!({ "mfa_required": true, "mfa_token": token, "methods": f.methods() }))
}

// ---------------------------------------------------------------- proofs

enum Proof<'a> {
    Totp(&'a str),
    Recovery(&'a str),
    Passkey { challenge_id: &'a str, credential: &'a Value },
}

fn parse_proof(v: &Value) -> Result<Proof<'_>, ApiError> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|x| !x.trim().is_empty());
    // 不寫成欄位錯誤：錯誤裡的 `code` 是「哪一種錯誤」，不能又是這個欄位的說明。
    // Not a field error: `code` in an error says which one it is, and can't also be a list of texts about this field.
    let code = || s("code").ok_or_else(|| ApiError::bad_request("code is required for an authenticator app or a recovery code"));
    match s("method") {
        Some("totp") => code().map(Proof::Totp),
        Some("recovery_code") => code().map(Proof::Recovery),
        Some("passkey") => match (s("challenge_id"), v.get("credential").filter(|c| c.is_object())) {
            (Some(challenge_id), Some(credential)) => Ok(Proof::Passkey { challenge_id, credential }),
            _ => Err(ApiError::bad_request("challenge_id and credential are required for a passkey")),
        },
        _ => Err(ApiError::field("method", "Must be one of: totp, recovery_code, passkey.")),
    }
}

fn now_unix() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

async fn verify_totp(state: &AppState, user_id: i64, code: &str) -> ApiResult<bool> {
    let Some(row) = db::mfa::get(&state.db, user_id).await?.filter(|r| r.totp_enabled()) else { return Ok(false) };
    let Some(secret) = row.totp_secret.as_deref().and_then(|s| state.mfa.secrets.open(s)) else {
        tracing::error!(user_id, "cannot decrypt the TOTP secret (was SECRET_KEY changed?)");
        return Ok(false);
    };
    match mfa::totp_verify(&secret, code, now_unix(), row.totp_last_step) {
        Some(step) => Ok(db::mfa::claim_totp_step(&state.db, user_id, step).await?),
        None => Ok(false),
    }
}

/// 驗一個 passkey 斷言並更新計數器。/ Verify a passkey assertion and update the counter.
async fn verify_assertion(state: &AppState, headers: &HeaderMap, user_id: i64, purpose: Purpose, challenge_id: &str, credential: &Value) -> ApiResult<bool> {
    let Some(Ceremony::Assert { user_id: owner, purpose: p, state: st }) = state.mfa.ceremonies.take(challenge_id) else { return Ok(false) };
    if owner != user_id || p != purpose {
        return Ok(false);
    }
    let Ok(cred) = serde_json::from_value::<PublicKeyCredential>(credential.clone()) else { return Ok(false) };
    let Ok(result) = rp(state, headers)?.finish_passkey_authentication(&cred, &st) else { return Ok(false) };
    let used = credential_id_b64(result.cred_id().as_ref());
    for row in db::mfa::passkeys_for_user(&state.db, user_id).await? {
        if row.credential_id == used {
            let mut pk: Passkey = match serde_json::from_str(&row.passkey) {
                Ok(p) => p,
                Err(_) => return Ok(false),
            };
            let updated = (pk.update_credential(&result) == Some(true)).then(|| serde_json::to_string(&pk).unwrap_or_default());
            db::mfa::passkey_used(&state.db, row.id, updated.as_deref()).await?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// 驗證第二因素（含鎖定）：成功回方法名稱。/ Verify a second factor, honouring the per-user lockout.
async fn verify_proof(state: &AppState, headers: &HeaderMap, user_id: i64, proof: Proof<'_>, purpose: Purpose) -> ApiResult<&'static str> {
    if state.mfa.locked(user_id) {
        return Err(mfa_error(StatusCode::TOO_MANY_REQUESTS, "mfa_locked", "Too many failed attempts. Try again in 15 minutes."));
    }
    let (method, ok) = match proof {
        Proof::Totp(code) => ("totp", verify_totp(state, user_id, code).await?),
        Proof::Recovery(code) => ("recovery_code", db::mfa::recovery_consume(&state.db, user_id, &mfa::hash_recovery_code(code)).await?),
        Proof::Passkey { challenge_id, credential } => ("passkey", verify_assertion(state, headers, user_id, purpose, challenge_id, credential).await?),
    };
    if ok {
        state.mfa.clear_failures(user_id);
        Ok(method)
    } else {
        state.mfa.record_failure(user_id);
        Err(mfa_error(StatusCode::BAD_REQUEST, "mfa_invalid", "The code or passkey could not be verified."))
    }
}

/// 敏感操作前再驗證：帳號沒有任何第二因素時免；否則 `reauth` 必須是一個有效的證明。
/// 回傳是不是真的驗證了。
/// Re-authentication for sensitive actions; skipped when the account has no second factor yet. Returns whether a proof
/// was really checked.
pub async fn require_reauth(state: &AppState, headers: &HeaderMap, user: &User, reauth: Option<&Value>) -> ApiResult<bool> {
    let f = factors(state, user.id).await?;
    if !f.any() {
        return Ok(false);
    }
    let Some(r) = reauth.filter(|v| v.is_object()) else {
        let methods = f.methods();
        return Err(ApiError::new(StatusCode::FORBIDDEN, json!({ "error": asks_for(&methods), "code": "reauth_required", "methods": methods })));
    };
    verify_proof(state, headers, user.id, parse_proof(r)?, Purpose::Reauth).await.map(|_| true)
}

/// 只收碼的證明：驗證器的碼或復原碼（`api::admin_cli`：CLI 的管理員寫入；終端機做不了 passkey，也拿不到它的挑戰）。
/// 錯的碼 = 400 `mfa_invalid`，跟其他證明一樣算進鎖定。
/// A proof that is a code: an authenticator code or a recovery code (`api::admin_cli`, the CLI's administrator
/// writes; a terminal can't do a passkey or fetch its challenge). A wrong code is a 400 `mfa_invalid`, counted towards
/// the lockout like every proof.
pub(crate) async fn verify_code(state: &AppState, headers: &HeaderMap, user_id: i64, reauth: &Value) -> ApiResult<()> {
    let proof = parse_proof(reauth)?;
    if matches!(proof, Proof::Passkey { .. }) {
        return Err(ApiError::field("method", "Must be one of: totp, recovery_code."));
    }
    verify_proof(state, headers, user_id, proof, Purpose::Reauth).await.map(|_| ())
}

fn new_recovery_codes() -> (Vec<String>, Vec<String>) {
    let codes: Vec<String> = (0..mfa::RECOVERY_CODES).map(|_| mfa::new_recovery_code()).collect();
    let hashes = codes.iter().map(|c| mfa::hash_recovery_code(c)).collect();
    (codes, hashes)
}

/// 一個因素加了或拿掉了，跟著它走的，寫在同一個寫入裡：第一個因素建立時一併產生復原碼，最後一個移除時清掉；有了因素，臨時密碼要求的「重新設定
/// 第二因素」就算完成。`had_any` 也是在那個寫入裡問的。
/// What goes with a factor added or taken away, in the same write: recovery codes come with the first factor and go with the last one, and once there
/// is a factor the temporary password's "set a factor up again" is done. `had_any` was asked inside that write as well.
async fn recovery_after_change(change: &mut LoggedChange, user_id: i64, had_any: bool) -> sqlx::Result<Followed> {
    let now_any = db::mfa::has_factor_on(change.conn(), user_id).await?;
    let to_do_done = now_any && db::passwords::clear_pending_on(change.conn(), user_id, false, true).await?;
    let (codes, turned) = if now_any && !had_any {
        let (codes, hashes) = new_recovery_codes();
        db::mfa::recovery_replace(change.conn(), user_id, &hashes).await?;
        (Some(codes), ": two-step sign-in is on")
    } else if !now_any && had_any {
        db::mfa::recovery_replace(change.conn(), user_id, &[]).await?;
        (None, ": two-step sign-in is off")
    } else {
        (None, "")
    };
    Ok(Followed { codes, turned, to_do_done })
}

/// [`recovery_after_change`] 做了什麼。/ What [`recovery_after_change`] did.
struct Followed {
    /// 新的復原碼（第一個因素才有）。/ The new recovery codes (with the first factor only).
    codes: Option<Vec<String>>,
    /// 那一行紀錄的尾巴：兩步驟驗證因此開了，還是關了。/ The tail of the log's line: whether two-step sign-in came on, or went off, with it.
    turned: &'static str,
    /// 清掉了一項待辦：提交之後要讓待辦的快取作廢（[`Self::committed`]）。/ A to-do was cleared: after the commit its cache has to go ([`Self::committed`]).
    to_do_done: bool,
}

impl Followed {
    fn committed(&self, state: &AppState) {
        if self.to_do_done {
            state.mfa.pending.invalidate_all();
        }
    }
}

/// 自己的第二因素改了：稽核日誌一行，寫在改它的那個寫入裡。/ One's own second factors changed: a line in the audit log, in the write that changes them.
async fn note(change: &mut LoggedChange, who: &Actor, what: String) -> sqlx::Result<()> {
    change.tell("mfa_changed", None, &format!("{who} {what}")).await
}

// ---------------------------------------------------------------- login (public)

#[utoipa::path(post, path = "/api/auth/mfa/verify", tag = "Two-Factor", request_body = super::schemas::MfaVerifyRequest, responses((status = 200, body = super::schemas::TokenPair), (status = 400, description = "Missing fields, mfa_invalid or mfa_expired (never 401: the web client logs out on any 401)", body = super::schemas::MfaError), (status = 429, description = "mfa_locked", body = super::schemas::MfaError)))]
async fn mfa_verify(State(state): State<AppState>, headers: HeaderMap, meta: ClientMeta, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let expired = || mfa_error(StatusCode::BAD_REQUEST, "mfa_expired", "The sign-in attempt expired. Log in again.");
    let token = body.get("mfa_token").and_then(Value::as_str).unwrap_or_default().to_string();
    let Some(ch) = state.mfa.challenges.get(&token) else { return Err(expired()) };
    if ch.exhausted() {
        state.mfa.challenges.invalidate(&token);
        return Err(expired());
    }
    let proof = parse_proof(&body)?;
    match verify_proof(&state, &headers, ch.user_id, proof, Purpose::Mfa).await {
        Ok(method) => {
            state.mfa.challenges.invalidate(&token);
            let user = db::users::by_id(&state.db, ch.user_id).await?.filter(|u| u.is_active).ok_or_else(expired)?;
            let tokens = signed_in(&state, user.id, &meta, ch.first_factor, Some(method)).await?;
            tracing::info!(username = %user.username, method, "[AUTH][2FA] Login success");
            // 單一登入開的：id_token 掛到這個新登入上（登出時用）。/ An SSO sign-in: attach its id_token to this sign-in.
            super::oidc::after_mfa(&state, &token, &tokens).await;
            Ok(Json(tokens))
        }
        Err(e) => {
            let attempted = body.get("method").and_then(Value::as_str);
            sign_ins::record(&state, ch.user_id, &meta, Attempt::failed(ch.first_factor, attempted, "mfa_failed")).await;
            // 原地累加，不重新 insert（那會把挑戰的 5 分鐘重算）；用完次數就直接作廢。
            // Count in place (re-inserting would reset the TTL); drop the challenge once the attempts are used up.
            if ch.fail() >= mfa::CHALLENGE_ATTEMPTS {
                state.mfa.challenges.invalidate(&token);
            }
            Err(e)
        }
    }
}

#[utoipa::path(post, path = "/api/auth/mfa/passkey/options", tag = "Two-Factor", request_body = super::schemas::MfaTokenRequest, responses((status = 200, description = "WebAuthn request options for the user's passkeys", body = super::schemas::PasskeyOptions), (status = 400, description = "mfa_expired / passkey_unavailable", body = super::schemas::MfaError)))]
async fn mfa_passkey_options(State(state): State<AppState>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let token = body.get("mfa_token").and_then(Value::as_str).unwrap_or_default();
    let ch = state.mfa.challenges.get(token).ok_or_else(|| mfa_error(StatusCode::BAD_REQUEST, "mfa_expired", "The sign-in attempt expired. Log in again."))?;
    assertion_options(&state, &headers, ch.user_id, Purpose::Mfa).await.map(Json)
}

async fn assertion_options(state: &AppState, headers: &HeaderMap, user_id: i64, purpose: Purpose) -> ApiResult<Value> {
    let passkeys: Vec<Passkey> = db::mfa::passkeys_for_user(&state.db, user_id).await?.iter().filter_map(|r| serde_json::from_str(&r.passkey).ok()).collect();
    if passkeys.is_empty() {
        return Err(mfa_error(StatusCode::BAD_REQUEST, "passkey_unavailable", "No passkey is registered for this account."));
    }
    let (rcr, st) = rp(state, headers)?
        .start_passkey_authentication(&passkeys)
        .map_err(|e| mfa_error(StatusCode::BAD_REQUEST, "passkey_unavailable", e.to_string()))?;
    let id = state.mfa.ceremonies.start(Ceremony::Assert { user_id, purpose, state: st });
    Ok(options_json(id, &rcr))
}

#[utoipa::path(post, path = "/api/auth/passkey/options", tag = "Two-Factor", responses((status = 200, description = "WebAuthn options for a usernameless (discoverable) sign-in; mediation is `conditional` (autofill) but a modal prompt works too", body = super::schemas::PasskeyOptions), (status = 400, body = super::schemas::MfaError)))]
async fn passkey_login_options(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let (rcr, st) = rp(&state, &headers)?.start_discoverable_authentication().map_err(|e| mfa_error(StatusCode::BAD_REQUEST, "passkey_unavailable", e.to_string()))?;
    let id = state.mfa.ceremonies.start(Ceremony::Login(st));
    Ok(Json(options_json(id, &rcr)))
}

#[utoipa::path(post, path = "/api/auth/passkey/login", tag = "Two-Factor", request_body = super::schemas::PasskeyCredentialRequest, responses((status = 200, description = "Signed in (a passkey is two factors on its own)", body = super::schemas::TokenPair), (status = 400, description = "passkey_failed", body = super::schemas::MfaError)))]
async fn passkey_login(State(state): State<AppState>, headers: HeaderMap, meta: ClientMeta, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let failed = || mfa_error(StatusCode::BAD_REQUEST, "passkey_failed", "Passkey sign-in failed.");
    let challenge_id = body.get("challenge_id").and_then(Value::as_str).unwrap_or_default();
    let Some(Ceremony::Login(st)) = state.mfa.ceremonies.take(challenge_id) else { return Err(failed()) };
    let cred: PublicKeyCredential = serde_json::from_value(body.get("credential").cloned().unwrap_or(Value::Null)).map_err(|_| failed())?;
    let rp = rp(&state, &headers)?;
    let (handle, _) = rp.identify_discoverable_authentication(&cred).map_err(|_| failed())?;
    let row = db::mfa::by_webauthn_user_id(&state.db, &handle.to_string()).await?.ok_or_else(failed)?;
    let rows = db::mfa::passkeys_for_user(&state.db, row.user_id).await?;
    let keys: Vec<(i64, Passkey)> = rows.iter().filter_map(|r| serde_json::from_str(&r.passkey).ok().map(|p| (r.id, p))).collect();
    let discoverable: Vec<DiscoverableKey> = keys.iter().map(|(_, p)| DiscoverableKey::from(p)).collect();
    let result = rp.finish_discoverable_authentication(&cred, st, &discoverable).map_err(|_| failed())?;
    let used = credential_id_b64(result.cred_id().as_ref());
    if let Some((id, mut pk)) = keys.into_iter().find(|(_, p)| credential_id_b64(p.cred_id().as_ref()) == used) {
        let updated = (pk.update_credential(&result) == Some(true)).then(|| serde_json::to_string(&pk).unwrap_or_default());
        db::mfa::passkey_used(&state.db, id, updated.as_deref()).await?;
    }
    let user = db::users::by_id(&state.db, row.user_id).await?.filter(|u| u.is_active).ok_or_else(failed)?;
    let tokens = signed_in(&state, user.id, &meta, "passkey", None).await?;
    tracing::info!(username = %user.username, "[AUTH][PASSKEY] Login success");
    Ok(Json(tokens))
}

// ---------------------------------------------------------------- management (logged in)

#[utoipa::path(get, path = "/api/auth/mfa", tag = "Two-Factor", security(("bearer" = [])), responses((status = 200, body = super::schemas::MfaStatus)))]
async fn status(State(state): State<AppState>, AuthUser(user): AuthUser) -> ApiResult<Json<Value>> {
    let tz = state.config.tz_offset_minutes;
    let row = db::mfa::get(&state.db, user.id).await?;
    let passkeys = db::mfa::passkeys_for_user(&state.db, user.id).await?;
    let recovery_codes = db::mfa::recovery_remaining(&state.db, user.id).await?;
    let f = Factors { totp: row.as_ref().map(|r| r.totp_enabled()).unwrap_or(false), passkeys: passkeys.len(), recovery_codes };
    Ok(Json(json!({
        "mfa_enabled": f.any(),
        "methods": f.methods(),
        "totp_enabled": f.totp,
        "totp_enabled_at": row.as_ref().map(|r| opt_db_to_iso(&r.totp_enabled_at, tz)).unwrap_or(Value::Null),
        "passkeys": passkeys.iter().map(|p| passkey_json(p, tz)).collect::<Vec<_>>(),
        "recovery_codes_remaining": f.recovery_codes,
    })))
}

fn passkey_json(p: &db::mfa::PasskeyRow, tz: i32) -> Value {
    json!({ "id": p.id, "name": p.name, "created_at": db_to_iso(&p.created_at, tz), "last_used_at": opt_db_to_iso(&p.last_used_at, tz) })
}

#[utoipa::path(post, path = "/api/auth/mfa/reauth/options", tag = "Two-Factor", security(("bearer" = [])), responses((status = 200, description = "WebAuthn options to re-authenticate with one of your passkeys", body = super::schemas::PasskeyOptions), (status = 400, body = super::schemas::MfaError)))]
async fn reauth_options(State(state): State<AppState>, AuthUser(user): AuthUser, headers: HeaderMap) -> ApiResult<Json<Value>> {
    assertion_options(&state, &headers, user.id, Purpose::Reauth).await.map(Json)
}

#[utoipa::path(post, path = "/api/auth/mfa/totp/setup", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::ProofRequest, responses((status = 200, description = "A new secret to scan; confirm it with /api/auth/mfa/totp/enable", body = super::schemas::TotpSetup), (status = 400, description = "Already enabled, or code = mfa_invalid / wrong_password", body = super::schemas::ErrorBody), (status = 403, description = "code = reauth_required; without a second factor yet: password_required (send `password`), recent_sign_in_required (no password: a sign-in provider has to confirm it's you, `providers` = which can) or, with a token, use_browser", body = super::schemas::MfaError), (status = 429, description = "code = mfa_locked, or too_many_attempts (wrong passwords; `retry_after` = seconds)", body = Object)))]
async fn totp_setup(State(state): State<AppState>, asking: Asking, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let (user, headers) = (&asking.user, &asking.headers);
    if db::mfa::get(&state.db, user.id).await?.is_some_and(|r| r.totp_enabled()) {
        return Err(ApiError::bad_request("Authenticator app sign-in is already enabled. Turn it off first to set up a new one."));
    }
    asking.prove(&state, &body).await?;
    db::mfa::ensure(&state.db, user.id).await?;
    let secret = mfa::new_totp_secret();
    db::mfa::set_pending_totp(&state.db, user.id, &state.mfa.secrets.seal(&secret)).await?;
    let issuer = crate::oauth::issuer(state.config.public_base().as_deref(), headers);
    let host = url::Url::parse(&issuer).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let b32 = mfa::base32_encode(&secret);
    let uri = mfa::otpauth_uri("Telepy", &format!("{}@{host}", user.username), &b32);
    Ok(Json(json!({ "secret": b32, "otpauth_uri": uri, "qr_svg": mfa::qr_svg(&uri) })))
}

#[utoipa::path(post, path = "/api/auth/mfa/totp/enable", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::TotpEnableRequest, responses((status = 200, description = "Enabled; recovery_codes is set when this is the account's first second factor (shown once)", body = super::schemas::RecoveryCodes), (status = 400, body = super::schemas::MfaError)))]
async fn totp_enable(State(state): State<AppState>, Doer(user, actor): Doer, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let code = body.get("code").and_then(Value::as_str).unwrap_or_default();
    let not_begun = || ApiError::bad_request("Start the setup first.");
    let sealed = db::mfa::get(&state.db, user.id).await?.and_then(|r| r.totp_pending_secret).ok_or_else(not_begun)?;
    let pending = state.mfa.secrets.open(&sealed).ok_or_else(not_begun)?;
    if state.mfa.locked(user.id) {
        return Err(mfa_error(StatusCode::TOO_MANY_REQUESTS, "mfa_locked", "Too many failed attempts. Try again in 15 minutes."));
    }
    let Some(step) = mfa::totp_verify(&pending, code, now_unix(), None) else {
        state.mfa.record_failure(user.id);
        return Err(mfa_error(StatusCode::BAD_REQUEST, "mfa_invalid", "That code is not valid. Check the time on your phone and try the next code."));
    };
    state.mfa.clear_failures(user.id);
    let mut change = state.gateway.event_log().change().await?;
    let had_any = db::mfa::has_factor_on(change.conn(), user.id).await?;
    // 碼對的是這一份：另一個分頁剛才又重新開始設定的話，那一份還沒有人證明過。/ The code was for this one: should another tab have begun a new set-up since, nobody has proven that yet.
    if !db::mfa::enable_totp(change.conn(), user.id, &sealed, step).await? {
        return Err(not_begun());
    }
    let followed = recovery_after_change(&mut change, user.id, had_any).await?;
    note(&mut change, &actor, format!("turned on the authenticator app{}", followed.turned)).await?;
    change.commit().await?;
    followed.committed(&state);
    Ok(Json(json!({ "totp_enabled": true, "recovery_codes": followed.codes })))
}

#[utoipa::path(delete, path = "/api/auth/mfa/totp", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::ReauthRequest, responses((status = 204, description = "Disabled"), (status = 403, description = "reauth_required", body = super::schemas::MfaError)))]
async fn totp_disable(State(state): State<AppState>, Doer(user, actor): Doer, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<StatusCode> {
    if !db::mfa::get(&state.db, user.id).await?.is_some_and(|r| r.totp_enabled() || r.totp_pending_secret.is_some()) {
        return Err(ApiError::bad_request("Authenticator app sign-in is not enabled."));
    }
    require_reauth(&state, &headers, &user, body.get("reauth")).await?;
    let mut change = state.gateway.event_log().change().await?;
    let had_any = db::mfa::has_factor_on(change.conn(), user.id).await?;
    let was_on = db::mfa::disable_totp(change.conn(), user.id).await?;
    let followed = recovery_after_change(&mut change, user.id, had_any).await?;
    if was_on {
        note(&mut change, &actor, format!("turned off the authenticator app{}", followed.turned)).await?;
    }
    change.commit().await?;
    followed.committed(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/api/auth/mfa/recovery-codes", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::ReauthRequest, responses((status = 200, description = "A new set (the old codes stop working); shown once", body = super::schemas::RecoveryCodes), (status = 400, body = super::schemas::ErrorBody), (status = 403, body = super::schemas::MfaError)))]
async fn recovery_regenerate(State(state): State<AppState>, Doer(user, actor): Doer, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    if !factors(&state, user.id).await?.any() {
        return Err(ApiError::bad_request("Set up a passkey or an authenticator app first."));
    }
    require_reauth(&state, &headers, &user, body.get("reauth")).await?;
    let (codes, hashes) = new_recovery_codes();
    let mut change = state.gateway.event_log().change().await?;
    // 這一刻還有因素才換：同一刻最後一個被拿掉的話，復原碼已經跟著清掉了，不再生一組沒有因素可以配的。
    // Only while there is a factor at this moment: when the last one was taken away in the same moment the codes went with it, and no set is made that has no factor to go with.
    if !db::mfa::has_factor_on(change.conn(), user.id).await? {
        return Err(ApiError::bad_request("Set up a passkey or an authenticator app first."));
    }
    db::mfa::recovery_replace(change.conn(), user.id, &hashes).await?;
    note(&mut change, &actor, "made new recovery codes; the old ones stopped working".to_string()).await?;
    change.commit().await?;
    Ok(Json(json!({ "recovery_codes": codes })))
}

#[utoipa::path(post, path = "/api/auth/passkeys/register/options", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::ProofRequest, responses((status = 200, description = "WebAuthn creation options", body = super::schemas::PasskeyOptions), (status = 400, description = "code = passkey_unavailable / mfa_invalid / wrong_password", body = super::schemas::MfaError), (status = 403, description = "code = reauth_required; without a second factor yet: password_required (send `password`) or recent_sign_in_required (no password: a sign-in provider has to confirm it's you, `providers` = which can)", body = super::schemas::MfaError), (status = 429, description = "code = mfa_locked, or too_many_attempts (wrong passwords; `retry_after` = seconds)", body = Object)))]
async fn passkey_register_options(State(state): State<AppState>, asking: Asking, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let user = &asking.user;
    let rp = rp(&state, &asking.headers)?;
    asking.prove(&state, &body).await?;
    let row = db::mfa::ensure(&state.db, user.id).await?;
    let handle = Uuid::parse_str(&row.webauthn_user_id).map_err(|e| ApiError::internal(e.to_string()))?;
    let existing: Vec<_> = db::mfa::passkeys_for_user(&state.db, user.id)
        .await?
        .iter()
        .filter_map(|r| serde_json::from_str::<Passkey>(&r.passkey).ok())
        .map(|p| p.cred_id().clone())
        .collect();
    let display = format!("{} {}", user.first_name, user.last_name).trim().to_string();
    let display = if display.is_empty() { user.username.clone() } else { display };
    let (ccr, st) = rp
        .start_passkey_registration(handle, &user.username, &display, Some(existing))
        .map_err(|e| mfa_error(StatusCode::BAD_REQUEST, "passkey_unavailable", e.to_string()))?;
    let id = state.mfa.ceremonies.start(Ceremony::Register { user_id: user.id, state: st });
    Ok(Json(options_json(id, &ccr)))
}

#[utoipa::path(post, path = "/api/auth/passkeys/register", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::PasskeyRegisterRequest, responses((status = 201, description = "Registered; recovery_codes is set when this is the account's first second factor", body = super::schemas::PasskeyRegistered), (status = 400, body = super::schemas::MfaError)))]
async fn passkey_register(State(state): State<AppState>, Doer(user, actor): Doer, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let failed = |msg: &str| mfa_error(StatusCode::BAD_REQUEST, "passkey_failed", msg);
    let challenge_id = body.get("challenge_id").and_then(Value::as_str).unwrap_or_default();
    let st = match state.mfa.ceremonies.take(challenge_id) {
        Some(Ceremony::Register { user_id, state: st }) if user_id == user.id => st,
        _ => return Err(failed("The registration expired. Start again.")),
    };
    let cred: RegisterPublicKeyCredential = serde_json::from_value(body.get("credential").cloned().unwrap_or(Value::Null)).map_err(|_| failed("Malformed credential."))?;
    let pk = rp(&state, &headers)?.finish_passkey_registration(&cred, &st).map_err(|e| failed(&format!("The passkey could not be verified: {e}")))?;
    let count = db::mfa::passkeys_for_user(&state.db, user.id).await?.len();
    let name: String = body
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Passkey {}", count.saturating_add(1)))
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let json_pk = serde_json::to_string(&pk).map_err(|e| ApiError::internal(e.to_string()))?;
    let mut change = state.gateway.event_log().change().await?;
    let had_any = db::mfa::has_factor_on(change.conn(), user.id).await?;
    let row = db::mfa::passkey_create(change.conn(), user.id, &name, &credential_id_b64(pk.cred_id().as_ref()), &json_pk).await.map_err(|e| {
        if is_unique_violation(&e) {
            failed("This passkey is already registered.")
        } else {
            ApiError::from(e)
        }
    })?;
    let followed = recovery_after_change(&mut change, user.id, had_any).await?;
    note(&mut change, &actor, format!("added the passkey {}{}", quoted(&row.name), followed.turned)).await?;
    change.commit().await?;
    followed.committed(&state);
    Ok((StatusCode::CREATED, Json(json!({ "passkey": passkey_json(&row, state.config.tz_offset_minutes), "recovery_codes": followed.codes }))))
}

fn last_passkey() -> ApiError {
    mfa_error(StatusCode::BAD_REQUEST, "last_sign_in_method", "This passkey is your only way to sign in. Set a password or add another passkey first.")
}

async fn own_passkey(state: &AppState, user: &User, id: i64) -> ApiResult<db::mfa::PasskeyRow> {
    db::mfa::passkey_by_id(&state.db, id).await?.filter(|p| p.user_id == user.id).ok_or_else(ApiError::drf_not_found)
}

#[utoipa::path(patch, path = "/api/auth/passkeys/{id}", tag = "Two-Factor", security(("bearer" = [])), params(("id" = i64, Path)), request_body = super::schemas::PasskeyRename, responses((status = 200, body = super::schemas::PasskeyInfo), (status = 400, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn passkey_rename(State(state): State<AppState>, Doer(user, actor): Doer, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    own_passkey(&state, &user, id).await?;
    let name: String = body.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default().chars().take(MAX_NAME_CHARS).collect();
    if name.is_empty() {
        return Err(ApiError::field("name", "This field may not be blank."));
    }
    // 它這一刻叫什麼，在寫入裡讀：兩個分頁同時改名，後面那一行說的是前面改成的名字。
    // What it is called at this moment is read inside the write: of two tabs renaming it at once, the second line starts from the name the first gave it.
    let mut change = state.gateway.event_log().change().await?;
    let was = db::mfa::passkey_by_id_on(change.conn(), id).await?.filter(|p| p.user_id == user.id).ok_or_else(ApiError::drf_not_found)?;
    if db::mfa::passkey_rename(change.conn(), id, &name).await? {
        note(&mut change, &actor, format!("renamed the passkey {} to {}", quoted(&was.name), quoted(&name))).await?;
    }
    change.commit().await?;
    let row = own_passkey(&state, &user, id).await?;
    Ok(Json(passkey_json(&row, state.config.tz_offset_minutes)))
}

#[utoipa::path(delete, path = "/api/auth/passkeys/{id}", tag = "Two-Factor", security(("bearer" = [])), params(("id" = i64, Path)), request_body = super::schemas::ReauthRequest, responses((status = 204, description = "Removed"), (status = 403, description = "reauth_required", body = super::schemas::MfaError), (status = 404, body = super::schemas::ErrorBody)))]
async fn passkey_delete(State(state): State<AppState>, Doer(user, actor): Doer, headers: HeaderMap, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<StatusCode> {
    own_passkey(&state, &user, id).await?;
    // 只剩這把 passkey 能登入：先加別的方式。/ The last way in: add another one first.
    if !crate::ways_in::of(&state, &user).await?.after_removing_a_passkey() {
        return Err(last_passkey());
    }
    require_reauth(&state, &headers, &user, body.get("reauth")).await?;
    let mut change = state.gateway.event_log().change().await?;
    // 輪到它寫的這一刻它還在不在、叫什麼：另一個分頁剛刪掉的話，這裡沒有事要做，也沒有那一行。
    // Whether it is still there at the moment its turn to write has come, and what it is called: removed by another tab just now, there is nothing to do here and no line.
    let Some(row) = db::mfa::passkey_by_id_on(change.conn(), id).await?.filter(|p| p.user_id == user.id) else { return Ok(StatusCode::NO_CONTENT) };
    // 能不能刪也再問一次：兩個分頁同時各刪一把，後面那個看得到只剩這一把了。
    // Whether it may go is asked once more as well: of two tabs that each remove one at once, the second sees that this is the only one left.
    if !crate::ways_in::of(&state, &user).await?.after_removing_a_passkey() {
        return Err(last_passkey());
    }
    let had_any = db::mfa::has_factor_on(change.conn(), user.id).await?;
    db::mfa::passkey_delete(change.conn(), row.id).await?;
    let followed = recovery_after_change(&mut change, user.id, had_any).await?;
    note(&mut change, &actor, format!("removed the passkey {}{}", quoted(&row.name), followed.turned)).await?;
    change.commit().await?;
    followed.committed(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/api/user/users/{id}/mfa", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path, description = "User id")), responses((status = 204, description = "Every second factor of the user removed (passkeys, authenticator app, recovery codes)"), (status = 400, description = "code = last_sign_in_method: their passkeys are their only way in (use a temporary password)", body = super::schemas::MfaError), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn admin_reset(State(state): State<AppState>, Doer(me, actor): Doer, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can manage users."));
    }
    let target = db::users::by_id(&state.db, id).await?.ok_or_else(|| ApiError::not_found("User not found."))?;
    // passkey 是這個人唯一的登入方式：清掉就再也進不來。臨時密碼會一起清掉第二因素，又留一個方式。
    // Their passkeys are their only way in: clearing them would lock them out. A temporary password clears the
    // factors too and leaves a way in.
    // 能不能清，問的是輪到它寫的這一刻（這個人同一刻換掉密碼的話，看得到）。/ Whether they may go is asked at the moment its turn to write has come (a password the person removes in the same moment is seen).
    let mut change = state.gateway.event_log().change().await?;
    if !crate::ways_in::of(&state, &target).await?.after_removing_passkeys() {
        return Err(mfa_error(
            StatusCode::BAD_REQUEST,
            "last_sign_in_method",
            "Their passkeys are their only way to sign in. Set a temporary password instead: it removes two-step sign-in as well.",
        ));
    }
    let removed = db::mfa::reset_on(change.conn(), target.id).await?;
    if removed.any() {
        let whose = if target.id == me.id { "their own".to_string() } else { format!("{}'s", target.username) };
        let app = removed.totp.then(|| "the authenticator app".to_string());
        let passkeys = (removed.passkeys > 0).then(|| plural(removed.passkeys, "passkey", "passkeys"));
        let what: Vec<String> = [app, passkeys].into_iter().flatten().collect();
        change.tell("mfa_reset", None, &format!("{actor} reset {whose} two-step sign-in: {} removed", what.join(" and "))).await?;
    }
    change.commit().await?;
    state.mfa.clear_failures(target.id);
    if removed.any() {
        tracing::warn!(by = %actor, user = %target.username, "[AUTH][2FA] Second factors reset by an administrator");
    }
    Ok(StatusCode::NO_CONTENT)
}
