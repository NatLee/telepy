//! `/api/auth/*`：custom_jwt、custom_auth（Google）、login（register）三個 Django app 的端點。

use crate::util::JsonAt;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use super::first_proof;
use super::sign_ins::{self, Attempt};
use super::{body_object, AppJson};
use crate::auth::extractor::CurrentSession;
use crate::auth::password::{check_password, make_password, unusable_password};
use crate::auth::google::{GoogleClaims, GoogleError};
use crate::auth::AuthUser;
use crate::client_ip::ClientMeta;
use crate::db::{self, users::NewUser};
use crate::error::{is_unique_violation, ApiError, ApiResult};
use crate::state::AppState;
use utoipa_axum::{router::OpenApiRouter, routes};
use crate::util::{json_str, opt_db_to_iso_utc_z, db_to_iso_utc_z};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(setup_status))
        .routes(routes!(sign_in_page))
        .routes(routes!(obtain_token))
        .routes(routes!(refresh_token))
        .routes(routes!(logout))
        .routes(routes!(verify_token))
        .routes(routes!(profile))
        .routes(routes!(register))
        .routes(routes!(google_login))
        .routes(routes!(google_confirms))
}

/// 公開健康/首次設定端點（compose healthcheck 與 Traefik healthCheck 都打這支）。
#[utoipa::path(get, path = "/api/auth/setup-status", tag = "Login", responses((status = 200, description = "Whether no user exists yet (first-time setup)", body = super::schemas::SetupStatus)))]
async fn setup_status(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let n = db::users::count(&state.db).await?;
    Ok(Json(json!({ "first_time_setup": n == 0 })))
}

/**
 * 公開：登入頁要畫成哪個樣子（管理員在網站設定 → 登入切換）。登入頁在知道答案之前只畫一個空的外框，
 * 所以靜態 HTML 裡不會出現產品介紹。
 * Public: which look the sign-in pages use (Site settings → Sign-in). The pages paint an empty frame until they
 * know, so the static HTML never carries the product description.
 */
#[utoipa::path(get, path = "/api/auth/sign-in-page", tag = "Login", responses((status = 200, description = "How the sign-in pages look", body = super::schemas::SignInPage)))]
async fn sign_in_page(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let s = db::settings::get_solo(&state.db).await?;
    Ok(Json(json!({
        "style": s.signin_page_style,
        "oauth_style": s.signin_oauth_style,
        "cli_style": s.signin_cli_style,
        "consent_style": s.signin_consent_style,
        "message": s.signin_page_message,
        // Google 登入按鈕要用的 client ID（SOCIAL_GOOGLE_CLIENT_ID → 網站設定 → 空字串）；不是祕密，每個登入頁本來就有。
        // The client ID for the Google button (env → site setting → empty); not a secret, every sign-in page carries it.
        "google_client_id": state.config.google_client().unwrap_or_default(),
        // 網頁與 SSH 各用哪個名稱（PUBLIC_URL 的主機；SSH 主機只在另外設了時）：用 SSH 的名稱開網頁時前端會指回正確的網址。
        // Which name the web and SSH use (PUBLIC_URL's host; the SSH host only when set separately): the frontend sends
        // people who opened the web through the SSH name to the right address.
        "web_host": crate::ssh_host::web_host(state.config.public_base().as_deref()),
        "ssh_host": state.config.ssh_host(),
        "public_url": state.config.public_base(),
        // 單一登入按鈕（只有代號與名字）。/ Single sign-on buttons (slug and name only).
        "sso": super::oidc::buttons(&state).await,
        // 註冊開不開、要不要核准：登入頁決定要不要放「建立帳號」。/ Registration: whether the sign-in page offers "Create an account".
        "registration": registration_mode(&state).await?.as_str(),
    })))
}

/// 登入完成 → 開一個 session、發 `{refresh_token, access_token}`（`auth::sessions`）。
/// Login done → start a session and issue the pair (`auth::sessions`).
/// `method` / `second_factor` 記在 session 上（「你的裝置」）。/ The sign-in method is stored on the session.
pub(crate) async fn token_pair(state: &AppState, user_id: i64, meta: &ClientMeta, method: &str, second_factor: Option<&str>) -> ApiResult<Value> {
    crate::auth::sessions::issue(state, user_id, meta, method, second_factor).await
}

fn required_fields_error(body: &Value, fields: &[&str]) -> Option<ApiError> {
    let mut errors = serde_json::Map::new();
    for f in fields {
        let missing = match body.get(*f) {
            Some(Value::String(s)) => s.is_empty(),
            Some(Value::Null) | None => true,
            _ => false,
        };
        if missing {
            let msg = match body.get(*f) {
                Some(Value::String(_)) => "This field may not be blank.",
                Some(Value::Null) => "This field may not be null.",
                _ => "This field is required.",
            };
            errors.insert(f.to_string(), json!([msg]));
        }
    }
    (!errors.is_empty()).then(|| ApiError::new(StatusCode::BAD_REQUEST, Value::Object(errors)))
}

/// simplejwt TokenObtainPairView（MyTokenObtainPairSerializer 改名為 access_token/refresh_token）。
#[utoipa::path(post, path = "/api/auth/token", tag = "Login", request_body = super::schemas::LoginRequest, responses((status = 200, body = super::schemas::LoginResponse), (status = 400, description = "Missing fields: {field: [message]}", body = Object), (status = 401, description = "Bad credentials or inactive account", body = super::schemas::ErrorBody), (status = 403, description = "The password was right, but: code = registration_pending | registration_declined (+ reason) | temporary_password_expired (a temporary password not replaced within 7 days)", body = Object), (status = 429, description = "code = too_many_attempts: too many wrong passwords for this account name from this address (site settings signin_max_failures / signin_lockout_minutes); `retry_after` = seconds", body = Object)))]
async fn obtain_token(State(state): State<AppState>, meta: ClientMeta, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    if let Some(e) = required_fields_error(&body, &["username", "password"]) {
        return Err(e);
    }
    let username = json_str(&body, "username").unwrap_or_default();
    let password = json_str(&body, "password").unwrap_or_default();
    let denied = || ApiError::detail(StatusCode::UNAUTHORIZED, "No active account found with the given credentials");
    // 同一個帳號名稱從同一個 IP 打錯太多次：先擋，連密碼都不比對（`crate::signin_limit`）。這次嘗試在這裡就先記上
    // （查鎖 + 記數是同一步），同時進來的請求才不會全部擠過去；成功再歸零。
    // Too many wrong passwords for this name from this address: refused before the password is even checked. The
    // attempt is charged here, in the same step as the lock check, so parallel requests cannot all slip through.
    let settings = db::settings::get_solo(&state.db).await?;
    let rule = Rule::from_settings(settings.signin_max_failures, settings.signin_lockout_minutes);
    let ip = meta.ip.as_deref();
    if rule.max_failures > 0 {
        if let Err(left) = state.signin_limits.begin(&username, ip, rule) {
            return Err(too_many_attempts(left));
        }
    }
    let user = db::users::by_username(&state.db, &username).await?;
    // 帳號不存在、或沒有密碼（只用 Google / 單一登入）：照樣花一次雜湊的時間，回應時間看不出差別。
    // No such account, or one without a password: spend one hash anyway so the timing tells nothing.
    let encoded = user.as_ref().map(|u| u.password.clone()).filter(|p| !p.starts_with('!'));
    let ok = tokio::task::spawn_blocking(move || match encoded {
        Some(encoded) => check_password(&password, &encoded),
        None => {
            crate::auth::password::burn(&password);
            false
        }
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;
    // 密碼對了、帳號還在等核准或被拒絕：說清楚（只有知道密碼的人聽得到）。
    // The right password on a waiting or declined sign-up: say so (only someone with the password hears it).
    if let Some(u) = user.as_ref().filter(|u| ok && !u.is_active) {
        if let Some(r) = db::registrations::get(&state.db, u.id).await? {
            state.signin_limits.clear(&username, ip);
            sign_ins::record(&state, u.id, &meta, Attempt::failed("password", None, if r.pending() { "registration_pending" } else { "registration_declined" })).await;
            return Err(registration_refusal(&r));
        }
    }
    let user = match user {
        Some(u) if ok && u.is_active => u,
        other => {
            if let Some(u) = &other {
                let reason = if ok { "inactive" } else { "bad_password" };
                sign_ins::record(&state, u.id, &meta, Attempt::failed("password", None, reason)).await;
            }
            if rule.max_failures > 0 {
                if let Some(left) = state.signin_limits.locked(&username, ip) {
                    // 剛好鎖住：記在本人的登入紀錄上，並說清楚要等多久。/ Just locked: on the account's history, with how long.
                    if let Some(u) = &other {
                        sign_ins::record(&state, u.id, &meta, Attempt::failed("password", None, "locked")).await;
                    }
                    tracing::warn!(username, ip = ip.unwrap_or("unknown"), "[AUTH] password sign-in locked after too many failures");
                    return Err(too_many_attempts(left));
                }
            }
            return Err(denied());
        }
    };
    // 臨時密碼過期了：密碼對也不讓登入，說清楚要找管理員（只有知道這組密碼的人聽得到）。
    // An expired temporary password: the right password doesn't sign in any more, and says to ask an administrator
    // (only someone who knows it hears this).
    if super::passwords::temporary_expired(&state, user.id).await? {
        state.signin_limits.clear(&username, ip);
        sign_ins::record(&state, user.id, &meta, Attempt::failed("password", None, "temporary_password_expired")).await;
        let msg = "This temporary password has expired. Ask an administrator for a new one or a reset link.";
        return Err(ApiError::new(StatusCode::FORBIDDEN, json!({ "detail": msg, "error": msg, "code": "temporary_password_expired" })));
    }
    state.signin_limits.clear(&username, ip);
    // 有第二因素 → 回登入挑戰（mfa_required），否則直接發 token。/ Second factor → challenge, else tokens.
    Ok(Json(super::mfa::complete_login(&state, &user, "password", &meta).await?))
}

use crate::auth::sessions::token_not_valid;
use crate::signin_limit::Rule;

/// 429 `too_many_attempts`：還要等幾秒（也放在 Retry-After 的意思裡，前端用 `retry_after`）。
/// 429 `too_many_attempts` with the seconds left.
pub(crate) fn too_many_attempts(left: std::time::Duration) -> ApiError {
    let secs = left.as_secs().max(1);
    let minutes = secs.div_ceil(60);
    ApiError::new(
        StatusCode::TOO_MANY_REQUESTS,
        json!({
            "detail": format!("Too many failed sign-ins for this account from your address. Try again in {minutes} minute(s)."),
            "code": "too_many_attempts",
            "retry_after": secs,
        }),
    )
}

/// simplejwt TokenRefreshView，但 ROTATE_REFRESH_TOKENS：回新的 access **和** 新的 refresh（舊的只在寬限內還能用），
/// 登入效期每次續期都往後推（網站設定 `signin_lifetime`）。/ Like simplejwt's refresh view with rotation: a new
/// access **and** refresh token (the old one works only within the grace); the sign-in's expiry slides.
#[utoipa::path(post, path = "/api/auth/token/refresh", tag = "Login", request_body = super::schemas::RefreshRequest, responses((status = 200, body = super::schemas::RefreshResponse), (status = 401, description = "Token is invalid, expired, revoked or already replaced", body = super::schemas::ErrorBody)))]
async fn refresh_token(State(state): State<AppState>, meta: ClientMeta, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    if let Some(e) = required_fields_error(&body, &["refresh"]) {
        return Err(e);
    }
    let token = json_str(&body, "refresh").unwrap_or_default();
    Ok(Json(crate::auth::sessions::refresh(&state, &token, &meta).await?))
}

/// 登出：撤銷這顆 refresh token 的登入 session（之後不能再續期）。不需要 access token（它可能已經過期）；
/// 無效的 token 也回 200（沒東西可撤）。/ Logout: revoke the refresh token's sign-in session. No access
/// token needed (it may have expired); an invalid token is still a 200 (nothing to revoke).
#[utoipa::path(post, path = "/api/auth/logout", tag = "Login", request_body = super::schemas::LogoutRequest, responses((status = 200, description = "`revoked`, and `end_session_url` when this sign-in came from a single sign-on provider set to sign out there too (the browser opens it)", body = super::schemas::LogoutResponse)))]
async fn logout(State(state): State<AppState>, headers: axum::http::HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    if let Some(e) = required_fields_error(&body, &["refresh"]) {
        return Err(e);
    }
    let token = json_str(&body, "refresh").unwrap_or_default();
    // 先看這個登入是不是單一登入開的（撤銷前還找得到），再撤銷。/ Look up the SSO sign-out first (before the revoke), then revoke.
    let end_session_url = super::oidc::end_session_url(&state, &headers, &token).await;
    let revoked = crate::auth::sessions::revoke(&state, &token).await?;
    Ok(Json(json!({ "revoked": revoked, "end_session_url": end_session_url })))
}

/// simplejwt TokenVerifyView：任何型別的有效 token 都回 200 `{}`。
#[utoipa::path(post, path = "/api/auth/token/verify", tag = "Login", request_body = super::schemas::VerifyRequest, responses((status = 200, description = "Valid token (empty object)", body = Object), (status = 401, body = super::schemas::ErrorBody)))]
async fn verify_token(State(state): State<AppState>, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let body = body_object(&body);
    if let Some(e) = required_fields_error(&body, &["token"]) {
        return Err(e);
    }
    let token = json_str(&body, "token").unwrap_or_default();
    state.jwt.verify_any(&token).map_err(|_| token_not_valid())?;
    Ok(Json(json!({})))
}

/// UserProfileView：基本資料 + 個人設定（language / theme / terminal_* / ui_scale）。
#[utoipa::path(get, path = "/api/auth/user/profile", tag = "Authentication", security(("bearer" = [])), responses((status = 200, body = super::schemas::UserProfile), (status = 401, body = super::schemas::ErrorBody)))]
async fn profile(State(state): State<AppState>, AuthUser(user): AuthUser, d: crate::auth::extractor::Delegated) -> ApiResult<Json<Value>> {
    // 用 API token / OAuth app 的 token 打的：說明是哪一把、哪些 scope 與隧道（`telepy whoami` / `doctor`）。
    // Called with an API token or an OAuth app token: which one, its scopes and tunnels (`telepy whoami` / `doctor`).
    let credential = match d.0.as_deref() {
        None => Value::Null,
        Some(p) => {
            // API token：到期時間，或「不會到期」。/ An API token's expiry, or that it never expires.
            let token = match p.credential {
                crate::auth::mcp::Credential::Token(id) => db::api_tokens::by_id(&state.db, id).await?,
                crate::auth::mcp::Credential::Grant(_) | crate::auth::mcp::Credential::Web(_) => None,
            };
            let (expires_at, never_expires) = token.as_ref().map(|t| (t.expires_iso(), t.never_expires())).unwrap_or((None, false));
            // 通道 token：哪條隧道、哪個帳號（`telepy whoami` 用這個說「我是通道 X 的機器」）。
            // A tunnel token: its tunnel and account (how `telepy whoami` says "the machine of tunnel X").
            let machine = match token.as_ref().and_then(|t| t.machine_tunnel_id) {
                Some(tunnel_id) => {
                    let name = db::tunnels::by_id(&state.db, tunnel_id).await?.map(|t| t.host_friendly_name);
                    let account = db::machines::by_user(&state.db, user.id).await?.map(|m| m.account);
                    json!({ "tunnel_id": tunnel_id, "tunnel_name": name, "account": account })
                }
                None => Value::Null,
            };
            json!({
                "kind": if !machine.is_null() { "machine_token" } else if p.credential.token_id().is_some() { "api_token" } else { "oauth_app" },
                "machine": machine,
                "id": p.credential.token_id().or(p.credential.grant_id()),
                "name": p.client_name,
                "scopes": p.scopes,
                "tunnel_ids": p.tunnel_ids,
                "proxy_destinations": p.proxy_destinations.as_deref().map(crate::proxy::destinations::shown_list),
                "expires_at": expires_at,
                "never_expires": never_expires,
            })
        }
    };
    let has_password = crate::api::passwords::has_password(&user);
    let managed = if has_password { None } else { crate::api::passwords::managed_by(&state, &user).await? };
    let settings = db::users::settings_for(&state.db, user.id).await?;
    // 這個人能用的功能（前端用來藏導覽 / 選單；真正的門在 API）。/ Features this person may use (the UI hides the rest).
    let features = state.features.policy().await?.allowed_ids(&user);
    Ok(Json(json!({
        "id": user.id,
        "username": user.username,
        "email": user.email,
        "first_name": user.first_name,
        "last_name": user.last_name,
        "is_staff": user.is_staff,
        "is_superuser": user.is_superuser,
        "is_active": user.is_active,
        "date_joined": db_to_iso_utc_z(&user.date_joined),
        "last_login": opt_db_to_iso_utc_z(&user.last_login),
        "language": settings.as_ref().and_then(|s| s.language.clone()),
        "theme": settings.as_ref().map(|s| s.theme.clone()).unwrap_or_else(|| "system".into()),
        "terminal_font_size": settings.as_ref().map(|s| s.terminal_font_size).unwrap_or(14),
        "ui_scale": settings.as_ref().map(|s| s.ui_scale).unwrap_or(100),
        "terminal_font": settings.as_ref().map(|s| s.terminal_font.clone()).unwrap_or_else(|| "hack".into()),
        "terminal_scheme": settings.as_ref().map(|s| s.terminal_scheme.clone()).unwrap_or_else(|| "telepy".into()),
        "terminal_bold": settings.as_ref().map(|s| s.terminal_bold.clone()).unwrap_or_else(|| "face".into()),
        "terminal_ligatures": settings.as_ref().map(|s| s.terminal_ligatures).unwrap_or(false),
        "view_modes": settings.as_ref().map(|s| super::users::view_modes_json(&s.view_modes)).unwrap_or_else(|| json!({})),
        "desktop_display": settings.as_ref().map(|s| crate::desktop::display::json(&s.desktop_display)).unwrap_or(Value::Null),
        // Tapi（彩蛋吉祥物）：十字髮夾顏色（空 = 還沒找到）與「每天換一個」解鎖了沒。/ Tapi's clip colour and the daily unlock.
        "tapi_color": settings.as_ref().map(|s| s.tapi_color.clone()).unwrap_or_default(),
        "tapi_daily": settings.as_ref().is_some_and(|s| s.tapi_daily),
        "tapi_visits": settings.as_ref().is_none_or(|s| s.tapi_visits),
        "mfa_enabled": super::mfa::factors(&state, user.id).await?.any(),
        "mfa_missing": super::mfa::enrollment_missing(&state, user.id).await?,
        // 有沒有可用的密碼（Google / 單一登入 / 只靠 passkey 的帳號沒有）：Security 分頁決定要不要給「改密碼」。
        // Whether the account has a usable password (Google / SSO / passkey-only ones don't): the Security tab's form.
        "has_password": has_password,
        // 沒有密碼、也不能自己設一個：誰在管（Security 分頁就說明，不給按鈕）。/ No password, and none can be set here: who
        // manages it (the Security tab says so instead of offering one).
        "password_managed_by": crate::api::passwords::managed_json(managed),
        // 現在能用哪些方式登入（Security 分頁：最後一個方式不給拿掉）。/ The ways in (the Security tab won't offer to remove the last one).
        "ways_in": crate::ways_in::of(&state, &user).await?.json(),
        "features": features,
        "credential": credential,
    })))
}

/// 註冊的三種狀態（網站設定 `allow_registration` + `registration_approval`）。第一位使用者永遠直接開通。
/// The three registration modes (site settings `allow_registration` + `registration_approval`). The first user always
/// gets in directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    Closed,
    Approval,
    Open,
}

impl Registration {
    pub fn as_str(self) -> &'static str {
        match self {
            Registration::Closed => "closed",
            Registration::Approval => "approval",
            Registration::Open => "open",
        }
    }
}

pub async fn registration_mode(state: &AppState) -> ApiResult<Registration> {
    if db::users::count(&state.db).await? == 0 {
        return Ok(Registration::Open);
    }
    let s = db::settings::get_solo(&state.db).await?;
    Ok(if !s.allow_registration {
        Registration::Closed
    } else if s.registration_approval {
        Registration::Approval
    } else {
        Registration::Open
    })
}

/// 自己註冊的頻率：同一個來源一小時最多 5 次（借用登入的計數器，鍵是一個不可能的帳號名稱）。
/// Sign-ups per source: at most 5 an hour (the sign-in counter, keyed by a name no account can have).
const SIGNUP_KEY: &str = "\u{0}sign-up";
const SIGNUP_RULE: Rule = Rule { max_failures: 5, lockout: std::time::Duration::from_secs(3600) };
/// 問「這個名稱能不能用」的頻率：同一個來源一小時最多 30 次（真的註冊成功的那幾次也算）。
/// Asking whether a name is free: at most 30 an hour per source (the sign-ups that go through count too).
const SIGNUP_NAME_KEY: &str = "\u{0}sign-up-name";
const SIGNUP_NAME_RULE: Rule = Rule { max_failures: 30, lockout: std::time::Duration::from_secs(3600) };
/// 申請附的說明最長幾個字。/ The longest note a sign-up may carry.
pub const NOTE_MAX_CHARS: usize = 300;

fn code_error(status: StatusCode, code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(status, json!({ "error": msg.into(), "code": code }))
}

/// 等待核准或被拒絕的帳號登入時的回應（密碼對了或 Google 驗過之後才說）。/ What a waiting or declined account
/// hears at sign-in (only after the password or Google check passed).
pub(crate) fn registration_refusal(r: &db::registrations::Registration) -> ApiError {
    if r.pending() {
        ApiError::new(StatusCode::FORBIDDEN, json!({ "detail": "Your account is waiting for an administrator to approve it.", "error": "Your account is waiting for an administrator to approve it.", "code": "registration_pending" }))
    } else {
        ApiError::new(StatusCode::FORBIDDEN, json!({ "detail": "An administrator declined this sign-up.", "error": "An administrator declined this sign-up.", "code": "registration_declined", "reason": r.reason }))
    }
}

/// 有人申請帳號：稽核事件 + 通知每位管理員（站內與推播走同一條通知）。/ A sign-up request: an audit event and a
/// notification to every administrator.
pub(crate) async fn announce_request(state: &AppState, user: &db::users::User, method: &str) {
    let how = if method == "google" { "with Google" } else { "with a password" };
    state.gateway.event("registration", None, None, None, format!("{} asked for an account ({how})", user.username)).await;
    state.webhooks.emit(
        crate::webhooks::Event::new(crate::webhooks::Kind::UserRegistrationRequested).data(json!({ "user": user.username, "via": method })).link("/tunnels/admin/users"),
    );
    if let Ok(admins) = db::users::superuser_ids(&state.db).await {
        state.hub.notify_users(admins, &json!({ "action": "REGISTRATION-REQUESTED", "username": user.username, "method": method, "details": format!("{} asked for an account", user.username) }));
    }
}

/// 有人自己開好了帳號：稽核日誌的一行，和 webhook。`with` = 用什麼登入；第一個帳號自動就是管理員，那一行也說。
/// Somebody made an account for themselves: its line in the audit log, and the webhook. `with` = what they sign in with; the first
/// account is an administrator by itself, and its line says so.
pub(crate) async fn announce_account(state: &AppState, user: &db::users::User, with: &str, mut data: Value) {
    let first = if user.is_superuser { ": the first account, so an administrator" } else { "" };
    state.gateway.event("user_created", None, None, None, format!("{} signed up with {with}{first}", user.username)).await;
    data.put("user", json!(user.username));
    state.webhooks.emit(crate::webhooks::Event::new(crate::webhooks::Kind::UserCreated).data(data).link("/tunnels/admin/users"));
}

/// login.views.Register：自己註冊（帳密）。第一位使用者成為 superuser、直接開通；之後看註冊模式：關閉 = 拒絕，
/// 要核准 = 停用的帳號 + 申請（202），開放 = 直接開通。名稱、密碼照規則，同一個來源一小時最多 5 次。
/// Self-registration with a password. The first user becomes the superuser and gets in directly; after that the mode
/// decides: closed = refused, approval = a disabled account plus a request (202), open = active at once. The name and
/// password follow the rules; at most 5 sign-ups an hour from one source.
#[utoipa::path(post, path = "/api/auth/register", tag = "Login", request_body = super::schemas::RegisterRequest, responses(
    (status = 201, description = "Created and active (the first account, or registration is open)", body = super::schemas::RegisterResponse),
    (status = 202, description = "`status: pending`: waiting for an administrator", body = Object),
    (status = 400, description = "Registration closed, a taken name ({username: [...]}), code = password_rule (+ rule, min, max)", body = super::schemas::ErrorBody),
    (status = 429, description = "code = too_many_signups (5 an hour from one address) or too_many_pending (100 requests already waiting)", body = Object),
))]
async fn register(State(state): State<AppState>, meta: ClientMeta, AppJson(body): AppJson<Value>) -> ApiResult<(StatusCode, Json<Value>)> {
    let body = body_object(&body);
    let username = json_str(&body, "username").unwrap_or_default().trim().to_string();
    if username.is_empty() {
        return Err(ApiError::bad_request("The given username must be set"));
    }
    let first = db::users::count(&state.db).await? == 0;
    let mode = registration_mode(&state).await?;
    if mode == Registration::Closed {
        return Err(ApiError::bad_request("Registration is currently disabled."));
    }
    if crate::oidc::clean_username(&username).as_deref() != Some(username.as_str()) {
        return Err(ApiError::field("username", "Use letters, digits and . @ + - _ only, at most 150."));
    }
    let password = json_str(&body, "password").unwrap_or_default();
    if let Some(p) = crate::password_rules::problem(&password, &username, None) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            json!({ "error": p.message(), "detail": p.message(), "code": "password_rule", "rule": p.code(), "min": crate::password_rules::MIN_CHARS, "max": crate::password_rules::MAX_CHARS }),
        ));
    }
    let email = match json_str(&body, "email").map(|e| e.trim().to_string()).filter(|e| !e.is_empty()) {
        None => String::new(),
        Some(e) => super::users::clean_email(&e).ok_or_else(|| ApiError::field("email", "Enter a valid email address."))?,
    };
    let note: String = json_str(&body, "note").unwrap_or_default().trim().chars().take(NOTE_MAX_CHARS).collect();
    let too_many = |left: std::time::Duration| {
        let mut e = code_error(StatusCode::TOO_MANY_REQUESTS, "too_many_signups", "Too many sign-ups from your address. Try again later.");
        e.body.put("retry_after", json!(left.as_secs().max(1)));
        e
    };
    // 「這個名稱有人用了」會告訴陌生人哪些帳號存在，所以問的次數也有上限（比註冊本身寬，打錯幾次名稱不會被擋）。
    // "This name is taken" tells a stranger which accounts exist, so asking is capped too (looser than signing up
    // itself, so a few taken names don't lock anyone out).
    if !first {
        if let Err(left) = state.signin_limits.begin(SIGNUP_NAME_KEY, meta.ip.as_deref(), SIGNUP_NAME_RULE) {
            return Err(too_many(left));
        }
    }
    if db::users::by_username(&state.db, &username).await?.is_some() {
        return Err(ApiError::field("username", "This name is taken."));
    }
    if !first {
        if let Err(left) = state.signin_limits.begin(SIGNUP_KEY, meta.ip.as_deref(), SIGNUP_RULE) {
            return Err(too_many(left));
        }
        if mode == Registration::Approval && db::registrations::pending_count(&state.db).await? >= db::registrations::MAX_PENDING {
            return Err(code_error(StatusCode::TOO_MANY_REQUESTS, "too_many_pending", "Too many sign-ups are waiting for an administrator. Try again later."));
        }
    }
    let hash = tokio::task::spawn_blocking(move || make_password(&password)).await.map_err(|e| ApiError::internal(e.to_string()))?;
    let new = NewUser { username: &username, password_hash: &hash, email: &email, first_name: "", last_name: "" };
    // 要核准：停用的帳號與申請在同一個交易裡建立（`create_account`），沒有「先啟用再停用」的空檔。
    // Approval: the disabled account and its request are made in one transaction, with no enabled moment in between.
    let created = match mode {
        Registration::Approval => db::registrations::create_account(&state.db, new, "password", None, &note, meta.ip.as_deref()).await,
        _ => db::users::create(&state.db, new).await,
    };
    let user = created.map_err(|e| if is_unique_violation(&e) { ApiError::field("username", "This name is taken.") } else { ApiError::from(e) })?;
    if !user.is_active {
        announce_request(&state, &user, "password").await;
        return Ok((
            StatusCode::ACCEPTED,
            Json(json!({ "status": "pending", "data": { "user": { "id": user.id, "username": user.username } }, "details": "Your account is waiting for an administrator to approve it." })),
        ));
    }
    announce_account(&state, &user, "a password", json!({ "via": "registration" })).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "status": "success",
            "data": { "user": { "id": user.id, "username": user.username } },
            "details": "User created successfully"
        })),
    ))
}

/// 這個 email 有沒有管理員建好、還沒連過 Google 的帳號；有就連上、刪邀請。/ Link an account an admin made for this
/// email, if it has no Google link yet, and drop the invite.
async fn invited_account(state: &AppState, email: &str, sub: &str) -> ApiResult<Option<db::users::User>> {
    let Some(invite) = db::passwords::google_invite_by_email(&state.db, email).await? else { return Ok(None) };
    let Some(user) = db::users::person_by_id(&state.db, invite.user_id).await? else { return Ok(None) };
    if db::users::social_for(&state.db, user.id, "google").await?.is_some() {
        return Ok(None);
    }
    db::users::social_create(&state.db, user.id, "google", sub).await?;
    db::passwords::delete_google_invite(&state.db, user.id).await?;
    state.gateway.event("google_link", None, None, None, format!("{} was linked to Google sign-in by their verified email ({email})", user.username)).await;
    Ok(Some(user))
}

/// Google 登入的錯誤：`{status: "error", detail, code, …}`。前端依 code 轉成在地化訊息，detail 是英文退路。
/// Google-login errors carry a machine-readable `code` (mapped to dictionary text by the frontend).
fn google_error(status: StatusCode, code: &str, detail: impl Into<String>, extra: Value) -> ApiError {
    let mut body = json!({ "status": "error", "detail": detail.into(), "code": code });
    if let (Some(b), Value::Object(extra)) = (body.as_object_mut(), extra) {
        b.extend(extra);
    }
    ApiError::new(status, body)
}

fn google_verify_error(e: &GoogleError) -> ApiError {
    match e {
        GoogleError::NotConfigured => google_error(StatusCode::INTERNAL_SERVER_ERROR, "google_not_configured", "Google sign-in is not configured on this server (SOCIAL_GOOGLE_CLIENT_ID).", json!({})),
        GoogleError::Fetch(_) => google_error(StatusCode::BAD_GATEWAY, "google_unreachable", "Could not reach Google to verify the sign-in. Try again in a moment.", json!({})),
        GoogleError::Expired => google_error(StatusCode::BAD_REQUEST, "google_expired", "The Google sign-in expired. Please try again.", json!({})),
        GoogleError::WrongAudience => google_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "google_client_mismatch",
            "This server's Google client ID does not match the sign-in button. Check SOCIAL_GOOGLE_CLIENT_ID.",
            json!({}),
        ),
        GoogleError::Invalid(_) => google_error(StatusCode::BAD_REQUEST, "google_invalid", "The Google sign-in could not be verified. Please try again.", json!({})),
    }
}

/// custom_auth GoogleLogin + third_party_login：驗 id_token、網域白名單、建立/取得使用者、發 JWT。
/// 錯誤不再一律是 "Something went wrong :("（#23）：每種情況有自己的 code 與訊息。
#[utoipa::path(post, path = "/api/auth/google/token", tag = "Login", request_body = super::schemas::GoogleLoginRequest, responses(
    (status = 200, body = super::schemas::LoginResponse),
    (status = 400, description = "google_invalid / google_expired / google_no_email, or a missing credential", body = super::schemas::GoogleLoginError),
    (status = 403, description = "google_email_unverified / google_domain_not_allowed / registration_closed / account_disabled", body = super::schemas::GoogleLoginError),
    (status = 409, description = "google_account_conflict: the username belongs to a password account; google_account_taken: it is linked to a different Google account", body = super::schemas::GoogleLoginError),
    (status = 500, description = "google_not_configured / google_client_mismatch (server configuration)", body = super::schemas::GoogleLoginError),
    (status = 502, description = "google_unreachable", body = super::schemas::GoogleLoginError),
))]
async fn google_login(State(state): State<AppState>, meta: ClientMeta, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let claims = google_credential(&state, &body).await?;
    Ok(Json(google_sign_in(&state, claims, &meta).await?))
}

#[utoipa::path(post, path = "/api/auth/google/confirm", tag = "Two-Factor", security(("bearer" = [])), request_body = super::schemas::GoogleLoginRequest, responses(
    (status = 200, description = "Google confirmed it's you, on this web sign-in: for 15 minutes from when it issued the credential, what was refused with password_required or recent_sign_in_required goes through", body = super::schemas::Status),
    (status = 400, description = "google_invalid / google_expired (also a credential issued more than 15 minutes ago) / google_no_email, or a missing credential", body = super::schemas::GoogleLoginError),
    (status = 403, description = "google_other_account: not the Google account linked to yours; google_email_unverified / google_domain_not_allowed; sign_in_again: this sign-in has no record to confirm", body = super::schemas::GoogleLoginError),
    (status = 500, description = "google_not_configured / google_client_mismatch (server configuration)", body = super::schemas::GoogleLoginError),
    (status = 502, description = "google_unreachable", body = super::schemas::GoogleLoginError),
))]
async fn google_confirms(State(state): State<AppState>, AuthUser(me): AuthUser, current: CurrentSession, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let sid = first_proof::web_sign_in(current)?;
    let claims = google_credential(&state, &body).await?;
    google_confirm(&state, &me, sid, claims).await?;
    Ok(Json(json!({ "status": "ok" })))
}

/// 憑證驗過之後，在原地確認是本人：要是連到這個帳號的那個 Google 帳號，記在這次登入上；不登入、不發 token。
/// After the credential is verified, confirming on the spot: it has to be the Google account linked to this one, and goes
/// on this sign-in; nobody is signed in and no tokens are made.
pub async fn google_confirm(state: &AppState, me: &db::users::User, sid: i64, claims: GoogleClaims) -> ApiResult<()> {
    google_admitted(state, &claims).await?;
    if db::users::social_for(&state.db, me.id, "google").await?.is_none_or(|link| link.unique_id != claims.sub) {
        tracing::warn!(username = me.username, "[AUTH][GOOGLE] confirmed as another Google account");
        return Err(google_error(StatusCode::FORBIDDEN, "google_other_account", "That is another Google account, not the one linked to your Telepy account.", json!({})));
    }
    // 算數的是 Google 說的時間（憑證的開立時間）：一小時內都還有效的舊憑證，不能讓 15 分鐘從現在起再算一次。
    // What counts is when Google said it (when the credential was issued): an older one, valid for an hour, doesn't start
    // the 15 minutes anew.
    let now = chrono::Utc::now();
    let said = claims.iat.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.min(now));
    let said = said.filter(|t| first_proof::still_counts(now.signed_duration_since(*t).num_seconds())).ok_or_else(|| google_verify_error(&GoogleError::Expired))?;
    if db::web_sessions::confirm(&state.db, sid, me.id, said).await? {
        Ok(())
    } else {
        Err(token_not_valid())
    }
}

/// 頁面送來的 Google 憑證（id_token），驗過才回。/ The Google credential (an id_token) the page sends, verified.
async fn google_credential(state: &AppState, body: &Value) -> ApiResult<GoogleClaims> {
    let body = body_object(body);
    if let Some(e) = required_fields_error(&body, &["credential"]) {
        return Err(e);
    }
    let credential = json_str(&body, "credential").unwrap_or_default();
    state.google.verify(&credential, state.config.google_client().as_deref()).await.map_err(|e| {
        tracing::error!(error = %e, "[AUTH][GOOGLE] id_token verification failed");
        google_verify_error(&e)
    })
}

/// 這個 Google 帳號能用在這台伺服器上：有 email、驗證過、網域允許。登入與在原地確認都要過；回 email。
/// This Google account may be used on this server: it has an email, a verified one, of an allowed domain. Signing in and
/// confirming on the spot both go through it; returns the email.
async fn google_admitted(state: &AppState, claims: &GoogleClaims) -> ApiResult<String> {
    let no_email = || {
        tracing::error!("[AUTH][GOOGLE] Token has no `email` claim");
        google_error(StatusCode::BAD_REQUEST, "google_no_email", "Your Google account did not share an email address.", json!({}))
    };
    let Some(email) = claims.email.clone() else { return Err(no_email()) };
    let Some((_, domain)) = email.split_once('@') else { return Err(no_email()) };
    // 沒驗證過的 email 不能拿來認人（名字、網域白名單都看它）。/ An unverified email can't identify anyone.
    if claims.email_verified != Some(true) {
        tracing::warn!(email, "[AUTH][GOOGLE] email not verified");
        return Err(google_error(
            StatusCode::FORBIDDEN,
            "google_email_unverified",
            "Your Google account's email address is not verified. Verify it with Google, then try again.",
            json!({}),
        ));
    }
    let settings = db::settings::get_solo(&state.db).await?;
    let allowed = settings.register_domains(&state.config.default_register_domains);
    if !allowed.contains(&domain.to_ascii_lowercase()) {
        tracing::warn!(email, domain, "[AUTH][GOOGLE] attempts to register with disallowed domain");
        return Err(google_error(
            StatusCode::FORBIDDEN,
            "google_domain_not_allowed",
            format!("Accounts from {domain} cannot sign in to this server."),
            json!({ "domain": domain }),
        ));
    }
    Ok(email)
}

/// Google 帳號在 Telepy 的帳號名稱：email 的 @ 前面，照帳號名稱唯一的那條規則（`clean_username`）。@ 前面可以有 `'`、`` ` ``、`|`
/// 這些，照抄的話就進了名稱。一個字都留不下來的（幾乎不會有），拿整個 email 來做。
/// A Google account's Telepy user name: the part of its email before the @, by the one rule user names have
/// (`clean_username`). That part may hold `'`, `` ` ``, `|` and the like, which would otherwise end up in the name. One that
/// leaves nothing (hardly ever) is made from the whole address.
pub(crate) fn google_account_name(email: &str) -> String {
    let local = email.split('@').next().unwrap_or_default();
    crate::oidc::clean_username(local).or_else(|| crate::oidc::clean_username(email)).unwrap_or_default()
}

/// id_token 驗過之後：網域白名單 → 找 / 建帳號 → 檢查 → 發 token 或 2FA 挑戰。拆出來以便直接測試各種錯誤。
/// After the id_token is verified: domain allow-list, find or create the account, checks, tokens or a 2FA challenge.
pub async fn google_sign_in(state: &AppState, claims: GoogleClaims, meta: &ClientMeta) -> ApiResult<Value> {
    let email = google_admitted(state, &claims).await?;
    let account = google_account_name(&email);
    let account = account.as_str();
    let first_name = claims.given_name.clone().unwrap_or_default();
    let last_name = claims.family_name.clone().unwrap_or_default();

    // 先認 Google 帳號本身（`sub` 不會變，email 會）：連過的就是那個帳號，不管現在的 email 長怎樣。
    // 沒連過才看 email 的 @ 前面：同名帳號已經連了另一個 Google 帳號（例如另一個允許網域的同名信箱）就拒絕，
    // 以前這裡只比對名字，別人的 Google 帳號就能登入進來。
    // The Google account itself decides (`sub` never changes, the email may): a linked one gets its account whatever
    // the email is now. Only an unlinked one falls back to the email's local part, and a same-named account linked
    // to another Google account (say the same name at another allowed domain) is refused; matching the name alone
    // used to let that other Google account in.
    let linked = match db::users::social_by_uid(&state.db, "google", &claims.sub).await? {
        Some(link) => db::users::by_id(&state.db, link.user_id).await?,
        None => None,
    };
    // 管理員替這個 Google 地址建好的帳號：第一次登入時連上（驗證過的完整 email，不只 `@` 前面）。
    // An account an admin created for this Google address is linked on its first sign-in (the whole verified email).
    let linked = match linked {
        Some(u) => Some(u),
        None => invited_account(state, &email, &claims.sub).await?,
    };
    let by_name = if linked.is_some() { None } else { db::users::by_username(&state.db, account).await? };
    let user = match (linked, by_name) {
        (Some(u), _) => u,
        (None, Some(u)) => {
            if db::users::social_for(&state.db, u.id, "google").await?.is_some() {
                tracing::warn!(username = u.username, email, "[AUTH][GOOGLE] username is linked to another Google account");
                sign_ins::record(state, u.id, meta, Attempt::failed("google", None, "google_account_taken")).await;
                return Err(google_error(
                    StatusCode::CONFLICT,
                    "google_account_taken",
                    format!("The account \"{}\" belongs to a different Google account. Sign in with that one, or ask an administrator.", u.username),
                    json!({ "username": u.username }),
                ));
            }
            u
        }
        (None, None) => {
            let mode = registration_mode(state).await?;
            if mode == Registration::Closed {
                tracing::warn!(email, "[AUTH][GOOGLE] registration disabled");
                return Err(google_error(
                    StatusCode::FORBIDDEN,
                    "registration_closed",
                    "This server does not accept new accounts. Ask an administrator to create one for you.",
                    json!({}),
                ));
            }
            let hash = unusable_password();
            let new = NewUser { username: account, password_hash: &hash, email: &email, first_name: &first_name, last_name: &last_name };
            // 要核准：停用的帳號、Google 連結與申請在同一個交易裡建立；之後用同一個 Google 帳號登入都說「等待核准」。
            // Approval: the disabled account, its Google link and the request are made in one transaction; later
            // Google sign-ins hear "waiting".
            let u = if mode == Registration::Approval {
                db::registrations::create_account(&state.db, new, "google", Some(&claims.sub), "", meta.ip.as_deref()).await?
            } else {
                let u = db::users::create(&state.db, new).await?;
                db::users::social_create(&state.db, u.id, "google", &claims.sub).await?;
                u
            };
            if !u.is_active {
                announce_request(state, &u, "google").await;
                tracing::info!(username = account, email, "[AUTH][GOOGLE] sign-up waiting for approval");
                let r = db::registrations::get(&state.db, u.id).await?.ok_or_else(|| ApiError::internal("request vanished"))?;
                return Err(registration_refusal(&r));
            }
            tracing::info!(username = account, email, "[AUTH][GOOGLE] Created user");
            announce_account(state, &u, "Google", json!({ "via": "google" })).await;
            u
        }
    };
    // 同名帳號是用帳密建立的（沒有 Google 連結）：說清楚該怎麼登入，而不是 500。
    // The username belongs to a password account without a Google link: say how to sign in instead of a 500.
    if db::users::social_for(&state.db, user.id, "google").await?.is_none() {
        tracing::warn!(username = user.username, "[AUTH][GOOGLE] username belongs to an account without a Google link");
        sign_ins::record(state, user.id, meta, Attempt::failed("google", None, "google_account_conflict")).await;
        return Err(google_error(
            StatusCode::CONFLICT,
            "google_account_conflict",
            format!("An account named \"{}\" already exists and signs in with a password. Sign in with your password instead.", user.username),
            json!({ "username": user.username }),
        ));
    }
    if !user.is_active {
        sign_ins::record(state, user.id, meta, Attempt::failed("google", None, "inactive")).await;
        if let Some(r) = db::registrations::get(&state.db, user.id).await? {
            return Err(registration_refusal(&r));
        }
        return Err(google_error(StatusCode::FORBIDDEN, "account_disabled", "This account is disabled. Contact an administrator.", json!({})));
    }
    // last_login 由 complete_login（無第二步）或 mfa_verify（有第二步）更新。/ last_login is touched by complete_login / mfa_verify.
    let result = super::mfa::complete_login(state, &user, "google", meta).await?;
    if result.get("mfa_required").is_none() {
        tracing::info!(username = user.username, "[AUTH][3RD] Login success");
    }
    Ok(result)
}
