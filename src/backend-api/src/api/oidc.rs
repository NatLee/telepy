//! OIDC 單一登入的路由（協定本身在 `crate::oidc`）。
//!
//! 公開：`GET /api/auth/oidc/{slug}/start`（整頁導向身分提供者，設綁定 cookie）、`GET …/{slug}/callback`（換 code、
//! 驗 id_token、找 / 建帳號，然後帶一次性票券回 `/login?sso=…`）、`POST /api/auth/oidc/redeem`（同一個瀏覽器兌換票券，
//! 拿到跟密碼登入一樣的 JSON：token 或 2FA 挑戰）。
//! 已登入：`GET /api/auth/oidc/links`、`POST/DELETE /api/auth/oidc/links/{id}`（連結 / 解除；都要「確認是你」，最後一個
//! 登入方式不能拿掉）、`POST /api/auth/oidc/links/{id}/confirm`（請提供者在原地確認是本人，`api::first_proof`）。管理員：`/api/site/oidc*`（新增 / 修改 / 刪除、discovery 檢查、試登入看 claim）。
//!
//! 錯誤時整頁導回 `/login?sso_error=<code>`（登入）、`/tunnels/sso?error=<code>`（連結 / 試登入）或出發的那一頁
//! （`confirm_error=<code>`，確認是本人），code 由前端翻譯。
//!
//! OIDC sign-in routes (the protocol is in `crate::oidc`). Public: start (redirects to the provider, sets the binding
//! cookie), callback (exchange, verify, find / create the account, back to `/login?sso=<ticket>`) and redeem (the same
//! browser trades the ticket for the password sign-in's JSON). Signed in: links (link / unlink, both with a
//! confirmation; the last way in can't go; `…/confirm` has the provider confirm it's them, `api::first_proof`). Admins: `/api/site/oidc*`. Failures navigate back with a code the
//! frontend translates.

use crate::util::JsonAt;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::sign_ins::{self, Attempt};
use super::{body_object, AppJson};
use crate::access_change::{self, Actor, Ask, Change, MemberEdit, World};
use crate::auth::extractor::CurrentSession;
use crate::auth::password::unusable_password;
use crate::auth::AuthUser;
use crate::client_ip::ClientMeta;
use crate::db::oidc::{NewProvider, Provider};
use crate::db::users::{NewUser, RoleWrite, User};
use crate::db::{self};
use crate::error::{is_unique_violation, ApiError, ApiResult};
use crate::oidc::directory::Wish;
use crate::oidc::flow::{self, Outcome, Pending, Purpose};
use crate::oidc::roles::{self, Current, Rule, SyncPlan, Target};
use crate::oidc::{self as proto, AuthRequest, Claims, UsernameFrom};
use crate::state::AppState;
use crate::util::{and_so_on, came_and_went, from_to, json_str, listed_whole, on_off, origin_only, plural, quoted, switched};

/// 綁定 cookie 只送回這條路徑底下。/ Binding cookies only travel under this path.
const COOKIE_PATH: &str = "/api/auth/oidc";

/// 不能當代號的字（會跟其他路由撞）。/ Slugs that would collide with other routes.
const RESERVED_SLUGS: &[&str] = &["links", "redeem", "test-result"];

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(start))
        .routes(routes!(callback))
        .routes(routes!(redeem))
        .routes(routes!(test_result))
        .routes(routes!(links))
        .routes(routes!(link_start, unlink))
        .routes(routes!(confirm_start))
        .routes(routes!(admin_list, admin_create))
        .routes(routes!(admin_update, admin_delete))
        .routes(routes!(admin_discover))
        .routes(routes!(admin_test))
        .routes(routes!(scim_token_create, scim_token_delete))
}

// ---------------------------------------------------------------- helpers

fn base(state: &AppState, headers: &HeaderMap) -> String {
    crate::oauth::issuer(state.config.public_base().as_deref(), headers)
}

fn callback_url(base: &str, slug: &str) -> String {
    format!("{base}/api/auth/oidc/{slug}/callback")
}

fn cookie(name: &str, value: &str, secure: bool, max_age: u64) -> String {
    format!("{name}={value}; Path={COOKIE_PATH}; HttpOnly; SameSite=Lax; Max-Age={max_age}{}", if secure { "; Secure" } else { "" })
}

fn clear_cookie(name: &str, secure: bool) -> String {
    cookie(name, "", secure, 0)
}

fn cookie_header(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::COOKIE).and_then(|v| v.to_str().ok())
}

fn secret_aad(id: i64) -> String {
    format!("telepy-oidc-provider:{id}")
}

fn open_secret(state: &AppState, p: &Provider) -> Option<String> {
    if p.client_secret.is_empty() {
        return None;
    }
    let plain = state.vault.open(&secret_aad(p.id), &p.client_secret);
    if plain.is_none() {
        tracing::error!(provider = p.slug, "[OIDC] cannot open the client secret (was SECRET_KEY changed?)");
    }
    plain.and_then(|b| String::from_utf8(b).ok())
}

fn found(location: String, cookies: Vec<String>) -> Response {
    let mut headers = vec![(header::LOCATION, location), (header::CACHE_CONTROL, "no-store".to_string())];
    headers.extend(cookies.into_iter().map(|c| (header::SET_COOKIE, c)));
    (StatusCode::FOUND, AppendHeaders(headers)).into_response()
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

/// 失敗時要回哪一頁。/ Where a failure goes back to.
fn fail_url(purpose: Option<&Purpose>, code: &str, slug: &str) -> String {
    match purpose {
        Some(Purpose::Link { .. } | Purpose::Test { .. }) => format!("/tunnels/sso?error={code}&provider={}", enc(slug)),
        Some(Purpose::Confirm { next, .. }) => back_with(next, &[("confirm_error", code), ("confirm_by", slug)]),
        Some(Purpose::Login { next }) => format!("/login?sso_error={code}&sso_provider={}{}", enc(slug), and_next(next)),
        None => format!("/login?sso_error={code}&sso_provider={}", enc(slug)),
    }
}

/// 登入頁網址的尾巴：登入之後要去的地方。/ The end of a sign-in page address: where to go after signing in.
fn and_next(next: &Option<String>) -> String {
    next.as_deref().map(|n| format!("&next={}", enc(n))).unwrap_or_default()
}

/// 從哪裡開始都不知道時，確認完回到的地方：通道清單，偏好設定開在「安全性」。/ Where a confirmation goes back to when the page didn't say: the tunnels list with Security open in Preferences.
const SECURITY_PAGE: &str = "/tunnels?prefs=security";

/// 站內路徑加上參數，加在 `#` 前面；頁面自己的參數不動。/ A same-site path with parameters added, before its `#`; the page's own stay as they are.
fn back_with(path: &str, params: &[(&str, &str)]) -> String {
    let (page, fragment) = path.split_once('#').map_or((path, ""), |(p, f)| (p, f));
    let params = params.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&");
    let joint = if page.contains('?') { '&' } else { '?' };
    let hash = if fragment.is_empty() { "" } else { "#" };
    format!("{page}{joint}{params}{hash}{fragment}")
}

fn sso_error(status: StatusCode, code: &str, msg: &str) -> ApiError {
    ApiError::new(status, json!({ "error": msg, "code": code }))
}

fn admin_only(me: &User) -> ApiResult<()> {
    if me.is_superuser {
        Ok(())
    } else {
        Err(sso_error(StatusCode::FORBIDDEN, "admin_only", "Only administrators can manage single sign-on."))
    }
}

/// 這個身分提供者限定的網域：清單不空時一定要有 email、網域在清單裡，而且身分提供者說這個 email 驗證過
/// （`email_verified`）——沒驗證過的 email 是使用者自己填的，拿它比網域等於沒有限制。
/// The provider's domain allow-list: with a list, a sign-in needs an email in one of the domains that the provider
/// marks verified (`email_verified`). An unverified email is whatever the person typed, so matching its domain
/// would restrict nothing.
fn domain_problem(p: &Provider, claims: &Claims) -> Option<&'static str> {
    domain_verdict(&proto::parse_domains(&p.allowed_domains), claims.email.as_deref(), claims.email_verified)
}

fn domain_verdict(allowed: &[String], email: Option<&str>, verified: Option<bool>) -> Option<&'static str> {
    if allowed.is_empty() {
        return None;
    }
    match email.and_then(proto::email_domain) {
        None => Some("sso_no_email"),
        Some(d) if !allowed.contains(&d) => Some("sso_domain_not_allowed"),
        Some(_) if verified != Some(true) => Some("sso_email_unverified"),
        Some(_) => None,
    }
}

/// 這個人為什麼不能經由這個提供者登入（網域、群組）；`None` = 可以。登入、連結、確認是本人都照這一條。
/// Why this person may not sign in through this provider (the domain, the groups); `None` = they may. Signing in, linking
/// and confirming it's them all go by it.
fn turned_away(p: &Provider, claims: &Claims) -> Option<&'static str> {
    domain_problem(p, claims).or_else(|| roles::allowed(&p.required(), claim_groups(p, claims).as_deref()).err())
}

/// 關掉的提供者只有管理員試登入時能用。/ A provider that is switched off is only there for an administrator's test.
fn usable(p: &Provider, purpose: &Purpose) -> bool {
    p.enabled || matches!(purpose, Purpose::Test { .. })
}

/// 這次登入會落到哪個帳號。/ Which account a sign-in lands in.
enum Plan {
    /// 已經連結過。/ Linked before.
    Linked(User),
    /// 依已驗證的 email 連到既有帳號（管理員開了才會）。/ Linked by a verified email (when the admin allowed it).
    ByEmail(User),
    /// 這個提供者用 SCIM 預先建好的帳號（email 或使用者名稱相同）。/ An account this provider provisioned over SCIM.
    Provisioned(User),
    /// 第一次登入，建新帳號。/ A first sign-in creates an account.
    Create { username: String },
    Refuse(&'static str),
}

async fn plan(state: &AppState, p: &Provider, claims: &Claims) -> ApiResult<Plan> {
    if let Some(code) = turned_away(p, claims) {
        return Ok(Plan::Refuse(code));
    }
    if let Some(uid) = db::oidc::user_for(&state.db, p.id, &claims.sub).await? {
        return Ok(match db::users::by_id(&state.db, uid).await? {
            Some(u) => Plan::Linked(u),
            None => Plan::Refuse("sso_not_linked"),
        });
    }
    // SCIM 預先建好的帳號：同一個身分提供者建的，已驗證的 email 或登入名稱（整個字串）對得上就接上（`provisioned_keys`）。
    // An account this provider provisioned over SCIM: matched by a verified email or the login name, as whole strings.
    let from = UsernameFrom::parse(&p.username_from).unwrap_or(UsernameFrom::Email);
    let (email, login) = proto::provisioned_keys(claims, from);
    if let Some(uid) = db::scim::provisioned_for(&state.db, p.id, email.as_deref(), login.as_deref()).await? {
        if db::oidc::sub_for(&state.db, p.id, uid).await?.is_none() {
            if let Some(u) = db::users::by_id(&state.db, uid).await? {
                return Ok(Plan::Provisioned(u));
            }
        }
    }
    if p.link_by_email && claims.email_verified == Some(true) {
        if let Some(email) = claims.email.as_deref().filter(|e| e.contains('@')) {
            if let Some(uid) = db::oidc::user_by_email(&state.db, email).await? {
                // 這個帳號在這個提供者已經連了別的身分：不換。/ Already linked to another identity here: leave it.
                if db::oidc::sub_for(&state.db, p.id, uid).await?.is_none() {
                    if let Some(u) = db::users::by_id(&state.db, uid).await? {
                        return Ok(Plan::ByEmail(u));
                    }
                }
            }
        }
    }
    if !p.create_users {
        return Ok(Plan::Refuse("sso_not_linked"));
    }
    let from = UsernameFrom::parse(&p.username_from).unwrap_or(UsernameFrom::Email);
    let Some(username) = proto::username_for(claims, from) else { return Ok(Plan::Refuse("sso_no_username")) };
    if db::users::by_username(&state.db, &username).await?.is_some() {
        return Ok(Plan::Refuse("sso_username_taken"));
    }
    Ok(Plan::Create { username })
}

/// 登入：照計畫找 / 建帳號，然後跟密碼登入一樣（2FA 照舊）。錯誤是要帶回頁面的 code。
/// Sign in: find / create the account, then the same as a password sign-in (2FA included). Errors are page codes.
async fn sign_in(state: &AppState, p: &Provider, claims: &Claims, id_token: &str, meta: &ClientMeta) -> Result<Value, &'static str> {
    let fail = |e: ApiError| {
        tracing::error!(provider = p.slug, error = ?e, "[OIDC] sign-in failed");
        "sso_failed"
    };
    // 一次一個，從找出是誰開始。同一個人同時登入兩次的話，兩邊照著同一個「現在」各改各的角色，記著是它給的就跟實際的對不上，之後收不回來；
    // 排隊的時候帳號被停用了，看到的也是停用的。
    // One at a time, starting with who it is. Were the same person to sign in twice at once, both would work from the same "now", and what is on
    // record as given would no longer be what is so, and could not be taken back later. And an account switched off while this one waited is
    // seen as off.
    let _turn = state.directory.take().await;
    let user = match plan(state, p, claims).await.map_err(fail)? {
        Plan::Refuse(code) => {
            tracing::warn!(provider = p.slug, code, "[OIDC] sign-in refused");
            return Err(code);
        }
        Plan::Linked(u) => u,
        Plan::ByEmail(u) => link_found(state, p, u, claims, " by their verified email").await.map_err(fail)?,
        Plan::Provisioned(u) => link_found(state, p, u, claims, ": the account it provisioned over SCIM").await.map_err(fail)?,
        Plan::Create { username } => {
            let hash = unusable_password();
            let email = claims.email.clone().unwrap_or_default();
            let new = NewUser {
                username: &username,
                password_hash: &hash,
                email: &email,
                first_name: claims.given_name.as_deref().unwrap_or(""),
                last_name: claims.family_name.as_deref().unwrap_or(""),
            };
            let u = match db::users::create(&state.db, new).await {
                Ok(u) => u,
                Err(e) if is_unique_violation(&e) => return Err("sso_username_taken"),
                Err(e) => return Err(fail(e.into())),
            };
            db::oidc::link(&state.db, p.id, u.id, &claims.sub).await.map_err(|e| fail(e.into()))?;
            tracing::info!(username = u.username, provider = p.slug, "[OIDC] Created user");
            super::auth::announce_account(state, &u, &quoted(&p.name), json!({ "via": "sso", "provider": p.name })).await;
            u
        }
    };
    if !user.is_active {
        sign_ins::record(state, user.id, meta, Attempt::failed("sso", None, "inactive")).await;
        return Err("account_disabled");
    }
    // 群組 → 角色：每次用這個提供者登入都對一次。/ Groups → roles, on every sign-in through this provider.
    apply_roles(state, p, &user, claims).await.map_err(fail)?;
    let result = super::mfa::complete_login(state, &user, "sso", meta).await.map_err(fail)?;
    if result.get("mfa_required").is_none() {
        tracing::info!(username = user.username, provider = p.slug, "[OIDC] Login success");
    }
    // 記下 id_token，登出時給身分提供者當提示；要過第二步的話等通過才掛上。
    // Keep the id_token as the sign-out hint; with a second step, it is attached once that passes.
    match result.get("mfa_token").and_then(Value::as_str) {
        Some(mfa_token) => state.oidc_flows.put_awaiting_mfa(mfa_token.to_string(), p.id, id_token.to_string()),
        None => remember_session(state, p.id, &result, id_token).await,
    }
    Ok(result)
}

/// 第一次經由這個提供者登入，找到的是既有的帳號：接上，說一聲。停用著的不接，接下來就會被擋下。
/// A first sign-in through this provider that found an existing account: it is linked, and that is told. One that is off isn't, and is turned
/// away next.
async fn link_found(state: &AppState, p: &Provider, user: User, claims: &Claims, how: &str) -> ApiResult<User> {
    if db::oidc::link(&state.db, p.id, user.id, &claims.sub).await? {
        state.gateway.event("sso_link", None, None, None, format!("{} was linked to {} sign-in{how}", user.username, quoted(&p.name))).await;
    }
    Ok(user)
}

/// 登入成功的回應裡有 refresh token：從它找出這個網頁登入，記下身分提供者與封存的 id_token。
/// From the sign-in's refresh token, find the web session and remember its provider and sealed id_token.
async fn remember_session(state: &AppState, provider_id: i64, tokens: &Value, id_token: &str) {
    let Some(refresh) = tokens.get("refresh_token").and_then(Value::as_str) else { return };
    let Some(sid) = state.jwt.verify(refresh, crate::auth::jwt::TokenType::Refresh).ok().and_then(|c| c.sid) else { return };
    let sealed = state.vault.seal(&session_aad(sid), id_token.as_bytes());
    if let Err(e) = db::oidc::set_session(&state.db, sid, provider_id, &sealed).await {
        tracing::warn!(error = %e, "[OIDC] could not remember the sign-in for signing out at the provider");
    }
}

fn session_aad(sid: i64) -> String {
    format!("telepy-oidc-session:{sid}")
}

/// 第二步通過了：之前等著的單一登入掛到新的網頁登入上。/ The second step passed: attach the waiting SSO sign-in.
pub async fn after_mfa(state: &AppState, mfa_token: &str, tokens: &Value) {
    if let Some((provider_id, id_token)) = state.oidc_flows.take_awaiting_mfa(mfa_token) {
        remember_session(state, provider_id, tokens, &id_token).await;
    }
}

/// 登出時：這個網頁登入是用單一登入開的，而那個身分提供者設定成一併登出，就回它的登出網址（給瀏覽器整頁打開）。
/// 不管有沒有網址，記錄都刪掉。/ On logout: when this web sign-in came from a provider set to sign out too, its sign-out
/// URL for the browser to open. The record goes either way.
pub async fn end_session_url(state: &AppState, headers: &HeaderMap, refresh: &str) -> Option<String> {
    let claims = state.jwt.verify(refresh, crate::auth::jwt::TokenType::Refresh).ok()?;
    let sid = claims.sid?;
    let (provider_id, sealed) = db::oidc::session(&state.db, sid).await.ok()??;
    let _ = db::oidc::forget_session(&state.db, sid).await;
    let p = db::oidc::by_id(&state.db, provider_id).await.ok()??;
    if !p.end_session {
        return None;
    }
    let id_token = String::from_utf8(state.vault.open(&session_aad(sid), &sealed)?).ok()?;
    let d = match state.oidc.discover(&p.issuer, false).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(provider = p.slug, error = e, "[OIDC] cannot sign out at the provider: discovery failed");
            return None;
        }
    };
    let Some(endpoint) = d.end_session_endpoint.as_deref() else {
        tracing::warn!(provider = p.slug, "[OIDC] the provider publishes no end_session_endpoint; signed out of Telepy only");
        return None;
    };
    match proto::end_session_url(endpoint, &id_token, &post_logout_url(&base(state, headers)), &p.client_id) {
        Ok(u) => Some(u),
        Err(e) => {
            tracing::warn!(provider = p.slug, error = e, "[OIDC] cannot sign out at the provider");
            None
        }
    }
}

/// 從身分提供者登出後回到哪裡（要在身分提供者那邊登記）。/ Where the browser comes back after signing out at the provider.
fn post_logout_url(base: &str) -> String {
    format!("{base}/login")
}

/// 已登入的人把這個身分連到自己。/ A signed-in person links this identity.
async fn link(state: &AppState, p: &Provider, claims: &Claims, user_id: i64) -> Result<(), &'static str> {
    let fail = |e: sqlx::Error| {
        tracing::error!(provider = p.slug, error = %e, "[OIDC] linking failed");
        "sso_failed"
    };
    let user = db::users::by_id(&state.db, user_id).await.map_err(fail)?.filter(|u| u.is_active).ok_or("account_disabled")?;
    if let Some(code) = turned_away(p, claims) {
        return Err(code);
    }
    match db::oidc::user_for(&state.db, p.id, &claims.sub).await.map_err(fail)? {
        Some(other) if other != user.id => return Err("sso_linked_elsewhere"),
        Some(_) => return Ok(()),
        None => {}
    }
    if db::oidc::sub_for(&state.db, p.id, user.id).await.map_err(fail)?.is_some() {
        return Err("sso_already_linked");
    }
    if !db::oidc::link(&state.db, p.id, user.id, &claims.sub).await.map_err(fail)? {
        return Err("account_disabled");
    }
    state.gateway.event("sso_link", None, None, None, format!("{} linked their {} sign-in", user.username, quoted(&p.name))).await;
    Ok(())
}

/// 提供者說那邊登入的是誰：是連到這個帳號的那一個，就記在出發的那個登入上。不登入誰、不建帳號、不動角色；不能經由它登入的
/// （網域、群組），也不能拿來確認。
/// The provider says who signed in there: when it is the one linked to this account, that goes on the sign-in it set off
/// from. Nobody is signed in or created and no roles change; whoever may not sign in through it (domain, groups) can't
/// confirm with it either.
async fn confirm(state: &AppState, p: &Provider, claims: &Claims, user_id: i64, sid: i64) -> Result<(), &'static str> {
    let fail = |e: ApiError| {
        tracing::error!(provider = p.slug, error = ?e, "[OIDC] confirming failed");
        "sso_failed"
    };
    let linked = db::oidc::sub_for(&state.db, p.id, user_id).await.map_err(|e| fail(e.into()))?;
    if linked.as_deref() != Some(claims.sub.as_str()) {
        tracing::warn!(provider = p.slug, user_id, "[OIDC] confirmed as another identity");
        return Err("sso_other_account");
    }
    if let Plan::Refuse(code) = plan(state, p, claims).await.map_err(fail)? {
        return Err(code);
    }
    match db::web_sessions::confirm(&state.db, sid, user_id, chrono::Utc::now()).await {
        Ok(true) => Ok(()),
        // 這個登入在途中結束了。/ This sign-in ended on the way.
        Ok(false) => Err("sso_expired"),
        Err(e) => Err(fail(e.into())),
    }
}

/// 試登入給管理員看的：原始 claim + Telepy 會怎麼做。/ What a test shows: the claims and what Telepy would do.
async fn test_report(state: &AppState, p: &Provider, claims: &Claims) -> ApiResult<Value> {
    let raw = full_claims(claims);
    let groups = claim_groups(p, claims);
    let (mut would, user) = match plan(state, p, claims).await? {
        Plan::Linked(u) => (json!({ "action": "sign_in", "username": u.username }), Some(Some(u))),
        Plan::ByEmail(u) => (json!({ "action": "link_by_email", "username": u.username }), Some(Some(u))),
        Plan::Provisioned(u) => (json!({ "action": "link_provisioned", "username": u.username }), Some(Some(u))),
        Plan::Create { username } => (json!({ "action": "create", "username": username }), Some(None)),
        Plan::Refuse(code) => (json!({ "action": "refuse", "code": code }), None),
    };
    // 會怎麼改角色（沒有群組 claim 時照 `roles::groups_or_none`）。/ How roles would change (a missing claim as in a sign-in).
    if let Some(user) = user {
        let now = match &user {
            Some(u) => current(state, p, u.id).await?,
            None => Current { other_admins: true, ..Default::default() },
        };
        let rules = live_rules(state, p.id).await?;
        let effective = roles::groups_or_none(groups.clone(), !now.granted.is_empty());
        // 沒有規則也沒給過東西 = 不會碰角色，就不提。/ No rules and nothing granted = roles untouched; say nothing.
        if let Some(groups) = effective.as_ref().filter(|_| !rules.is_empty() || !now.granted.is_empty()) {
            let sync = roles::plan(&roles::desired(&rules, groups), &now);
            let names = group_names(state).await?;
            would.put("roles", roles_json(&sync, &names));
        }
    }
    Ok(json!({ "provider": { "id": p.id, "slug": p.slug, "name": p.name }, "claims": raw, "groups_claim": p.groups_claim, "groups": groups, "would": would }))
}

/// id_token 的所有 claim（具名欄位放回去）。/ Every claim of the id_token (named fields put back).
fn full_claims(claims: &Claims) -> serde_json::Map<String, Value> {
    let mut raw = claims.rest.clone();
    raw.insert("sub".into(), json!(claims.sub));
    for (k, v) in [("email", &claims.email), ("preferred_username", &claims.preferred_username), ("name", &claims.name), ("given_name", &claims.given_name), ("family_name", &claims.family_name)] {
        if let Some(v) = v {
            raw.insert(k.into(), json!(v));
        }
    }
    if let Some(v) = claims.email_verified {
        raw.insert("email_verified".into(), json!(v));
    }
    raw
}

fn claim_groups(p: &Provider, claims: &Claims) -> Option<Vec<String>> {
    roles::claim_groups(&full_claims(claims), &p.groups_claim)
}

/// 規則能指向的列 → 給人看的名稱：角色與管理員維護的群組（永遠不含個人群組）。
/// What rules may point at → shown names: roles and admin-kept groups (never personal groups).
async fn group_names(state: &AppState) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    Ok(db::features::sso_targets(&state.db).await?.into_iter().map(|g| (g.id, g.label().to_string())).collect())
}

/// 規則能指向的管理員維護群組的 id；其他的是角色。/ The admin-kept group ids rules may point at; the others are roles.
async fn share_group_ids(state: &AppState) -> sqlx::Result<std::collections::HashSet<i64>> {
    Ok(db::features::share_groups(&state.db).await?.into_iter().map(|g| g.id).collect())
}

/// 規則能指向的每一列在紀錄裡的寫法。角色和群組可以同名，所以說是哪一種。
/// What rules may point at, as the log writes them. A role and a group may have the same name, so it says which it is.
async fn targets_in_words(state: &AppState) -> sqlx::Result<std::collections::HashMap<i64, String>> {
    let shared = share_group_ids(state).await?;
    let said = |(id, name): (i64, String)| (id, format!("the {} {}", if shared.contains(&id) { "group" } else { "role" }, quoted(&name)));
    Ok(group_names(state).await?.into_iter().map(said).collect())
}

/// 這個提供者的規則，指向已經不存在的群組的那些不算。/ The provider's rules, minus ones whose group is gone.
async fn live_rules(state: &AppState, provider_id: i64) -> sqlx::Result<Vec<Rule>> {
    let names = group_names(state).await?;
    Ok(db::oidc::rules(&state.db, provider_id).await?.into_iter().filter(|r| r.target.group_id().is_none_or(|id| names.contains_key(&id))).collect())
}

/// 這個人現在的樣子，每一樣都現讀。/ How things are with this person now, all of it read anew.
async fn current(state: &AppState, p: &Provider, user: i64) -> sqlx::Result<Current> {
    Ok(Current {
        // 角色與管理員維護的群組（規則能指向的兩種）。/ Roles and admin-kept groups (the two kinds rules target).
        member_of: db::features::sso_groups_of(&state.db, user).await?,
        is_admin: db::users::by_id(&state.db, user).await?.is_some_and(|u| u.is_superuser),
        granted: db::oidc::granted(&state.db, p.id, user).await?,
        other_admins: db::oidc::other_admins(&state.db, user).await? > 0,
    })
}

fn roles_json(sync: &SyncPlan, names: &std::collections::HashMap<i64, String>) -> Value {
    let name = |id: &i64| names.get(id).cloned().unwrap_or_else(|| format!("#{id}"));
    let admin = if sync.make_admin {
        Some("grant")
    } else if sync.revoke_admin {
        Some("revoke")
    } else if sync.kept_last_admin {
        Some("keep_last")
    } else {
        None
    };
    json!({ "join": sync.join.iter().map(name).collect::<Vec<_>>(), "leave": sync.leave.iter().map(name).collect::<Vec<_>>(), "admin": admin })
}

/// 照群組 claim 對一次角色：加規則說要的、拿掉這個提供者以前給但現在不該有的。沒有 claim 就什麼都不動。輪到這次登入的時候才做（[`sign_in`]）。
/// Sync roles from the groups claim: add what the rules call for, take away what this provider gave before and the
/// groups no longer call for. Without the claim nothing changes. Done while it is this sign-in's turn ([`sign_in`]).
async fn apply_roles(state: &AppState, p: &Provider, user: &User, claims: &Claims) -> ApiResult<()> {
    let now = current(state, p, user.id).await?;
    // 沒有群組 claim：這家給過他東西 = 他現在沒有群組（要收回）；沒給過 = 不動。/ No claim: see `roles::groups_or_none`.
    let Some(groups) = roles::groups_or_none(claim_groups(p, claims), !now.granted.is_empty()) else {
        if !db::oidc::rules(&state.db, p.id).await?.is_empty() {
            tracing::info!(provider = p.slug, claim = p.groups_claim, "[OIDC] the id_token has no groups claim; roles left as they are");
        }
        return Ok(());
    };
    let rules = live_rules(state, p.id).await?;
    if rules.is_empty() && now.granted.is_empty() {
        return Ok(());
    }
    let sync = roles::plan(&roles::desired(&rules, &groups), &now);
    let mut did = Synced::default();
    let done = carry_out(state, p, user, &sync, &mut did).await;
    // 後面有一步沒做成，前面改了的也要說。/ What was changed is told even when a later step failed.
    let (who, from) = (&user.username, format!("groups from {}", quoted(&p.name)));
    let changed = did.in_words(&group_names(state).await.unwrap_or_default());
    if !changed.is_empty() {
        let what = format!("{who} {} ({from})", changed.join(", "));
        crate::features::written(state, &Actor::directory(&p.name).to_string(), Some(("sso_role", what))).await;
    }
    // 每次登入都會再試一次，所以只說第一次。/ Every sign-in tries again, so only the first time is told.
    if state.refusals.first(Wish::TakeAdminRole, p.id, user.id, did.last_admin) {
        state.gateway.event("sso_role", None, None, None, format!("{who} stays an administrator although the {from} no longer say so: they are the last one")).await;
    }
    done
}

/// 一次登入真的改到了什麼：是寫入說的，不是計畫說的。群組的進出另外有自己的一行（`access_change`）。
/// What a sign-in really changed: what the writes answered, not what was planned. Groups joined or left have a line of their own
/// (`access_change`).
#[derive(Debug, Default)]
struct Synced {
    joined: Vec<i64>,
    left: Vec<i64>,
    /// 成了管理員（true）、不再是（false）。/ Became an administrator (true), or is one no longer (false).
    admin: Option<bool>,
    /// 群組不再說他是管理員了，但他是最後一位。/ The groups no longer make them an administrator, but they are the last one.
    last_admin: bool,
}

impl Synced {
    fn in_words(&self, names: &std::collections::HashMap<i64, String>) -> Vec<String> {
        let roles = |did: &str, ids: &[i64]| {
            let names: Vec<String> = ids.iter().map(|id| names.get(id).map_or_else(|| format!("#{id}"), |name| quoted(name))).collect();
            (!ids.is_empty()).then(|| format!("{did} the {} {}", if ids.len() == 1 { "role" } else { "roles" }, listed_whole(&names)))
        };
        let admin = self.admin.map(|is| if is { "became an administrator" } else { "is no longer an administrator" }.to_string());
        [roles("joined", &self.joined), roles("left", &self.left), admin].into_iter().flatten().collect()
    }
}

/// 照計畫做，做到哪裡 `did` 就記到哪裡。只有這一次真的給的，才記成這個提供者給的：同時有人手動加了他，那就不是它給的，以後也不會被它拿掉。
/// Carries the plan out, noting in `did` as far as it got. Only what this very sign-in gave is recorded as given by the provider:
/// had somebody added the person by hand in the meantime, it isn't the provider's, which then never takes it away.
async fn carry_out(state: &AppState, p: &Provider, user: &User, sync: &SyncPlan, did: &mut Synced) -> ApiResult<()> {
    let shared = share_group_ids(state).await?;
    let me = [user.id];
    let mut changes = Vec::new();
    for (group, joins) in sync.join.iter().map(|id| (*id, true)).chain(sync.leave.iter().map(|id| (*id, false))) {
        if shared.contains(&group) {
            let (add, remove): (&[i64], &[i64]) = if joins { (&me, &[]) } else { (&[], &me) };
            changes.push(Change::Members { group, edit: MemberEdit::Delta { add: add.iter().copied().collect(), remove: remove.iter().copied().collect() } });
            continue;
        }
        // 進角色和「是它給的」那筆紀錄一起成立。/ Joining a role and the record that the provider gave it hold together.
        if db::oidc::move_in_role(&state.db, p.id, user.id, group, joins).await? {
            if joins { &mut did.joined } else { &mut did.left }.push(group);
        }
    }
    // 管理員維護的群組：分享給它的通道立刻跟著走。/ Admin-kept groups: the tunnels shared with them follow at once.
    if !changes.is_empty() {
        let done = access_change::run(state, Ask::new(Actor::directory(&p.name), changes)).await?;
        let is_in = |w: &World, group: i64| w.groups.get(&group).is_some_and(|g| g.members.contains(&user.id));
        for group in sync.join.iter().copied().filter(|group| !is_in(&done.before, *group) && is_in(&done.after, *group)) {
            db::oidc::record(&state.db, p.id, user.id, Target::Group(group)).await?;
        }
    }
    // 管理員身分要不要拿，看計畫；只是紀錄舊了的話就只擦掉紀錄：這中間有人親手給了他，那不是這個提供者給的。
    // Whether the administrator role is to be taken is up to the plan. When only the record is stale, only the record goes: had somebody given
    // the role by hand in the meantime, it isn't the provider's.
    let lose_admin = sync.revoke_admin || sync.kept_last_admin;
    for t in sync.forget.iter().filter(|t| !(lose_admin && **t == Target::Admin)) {
        db::oidc::forget(&state.db, p.id, user.id, *t).await?;
    }
    if sync.make_admin {
        if db::oidc::make_admin(&state.db, p.id, user.id).await? == RoleWrite::Changed {
            did.admin = Some(true);
        }
    } else if lose_admin {
        // 是不是最後一位，寫入的那一句說了算：計畫看過之後，別人可能也不再是管理員了。
        // Whether they are the last one is up to the write itself: since the plan looked, others may have stopped being one too.
        let write = db::users::set_superuser(&state.db, user.id, false).await?;
        did.last_admin = write == RoleWrite::LastAdministrator;
        did.admin = (write == RoleWrite::Changed).then_some(false);
        if !did.last_admin {
            db::oidc::forget(&state.db, p.id, user.id, Target::Admin).await?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- public flow

#[derive(Deserialize, Default)]
struct StartQuery {
    #[serde(default)]
    next: Option<String>,
    #[serde(default)]
    intent: Option<String>,
}

#[utoipa::path(get, path = "/api/auth/oidc/{slug}/start", tag = "Login", params(("slug" = String, Path, description = "The provider's slug"), ("next" = Option<String>, Query, description = "A same-site path to open after signing in"), ("intent" = Option<String>, Query, description = "A link / test intent from POST /api/auth/oidc/links/{id} or /api/site/oidc/{id}/test")), responses(
    (status = 302, description = "To the provider's authorization endpoint (sets an HttpOnly binding cookie), or back to /login?sso_error=<code> / /tunnels/sso?error=<code>")
))]
async fn start(State(state): State<AppState>, Path(slug): Path<String>, Query(q): Query<StartQuery>, headers: HeaderMap) -> Response {
    let base = base(&state, &headers);
    let secure = base.starts_with("https://");
    let mut cookies = Vec::new();
    // 連結 / 試登入：意圖要是同一個瀏覽器建立的。/ A link / test intent must come from this browser.
    let purpose = match q.intent.as_deref().filter(|i| !i.is_empty()) {
        None => Purpose::Login { next: proto::safe_next(q.next.as_deref()) },
        Some(intent) => {
            let name = flow::intent_cookie(intent);
            cookies.push(clear_cookie(&name, secure));
            let binding = flow::read_cookie(cookie_header(&headers), &name).map(|v| flow::hash(&v)).unwrap_or_default();
            let provider_id = match db::oidc::by_slug(&state.db, &slug).await {
                Ok(Some(p)) => p.id,
                _ => return found(fail_url(Some(&Purpose::Link { user_id: 0 }), "sso_unknown", &slug), cookies),
            };
            match state.oidc_flows.take_intent(intent, provider_id, &binding) {
                Some(p) => p,
                None => return found(fail_url(Some(&Purpose::Link { user_id: 0 }), "sso_expired", &slug), cookies),
            }
        }
    };
    let fail = |code: &str, cookies: Vec<String>| found(fail_url(Some(&purpose), code, &slug), cookies);
    let p = match db::oidc::by_slug(&state.db, &slug).await {
        Ok(Some(p)) if usable(&p, &purpose) => p,
        Ok(_) => return fail("sso_unknown", cookies),
        Err(e) => {
            tracing::error!(error = %e, "[OIDC] provider lookup failed");
            return fail("sso_failed", cookies);
        }
    };
    let d = match state.oidc.discover(&p.issuer, false).await {
        Ok(d) => d,
        Err(e) => {
            tracing::error!(provider = p.slug, error = e, "[OIDC] discovery failed");
            return fail("sso_unreachable", cookies);
        }
    };
    let redirect_uri = callback_url(&base, &p.slug);
    let (verifier, challenge) = proto::pkce_pair();
    let state_token = proto::random_token(32);
    let nonce = proto::random_token(32);
    let binding = proto::random_token(32);
    // 確認是本人：它那邊的登入比我們認的還久，就由它再問一次。/ To confirm it's them: when their sign-in there is older than what counts here, it asks again.
    let max_age = matches!(purpose, Purpose::Confirm { .. }).then_some(super::first_proof::FRESH_SECS);
    let url = match proto::authorize_url(&d.authorization_endpoint, &AuthRequest { client_id: &p.client_id, redirect_uri: &redirect_uri, scopes: &p.scopes, state: &state_token, nonce: &nonce, challenge: &challenge, max_age }) {
        Ok(u) => u,
        Err(e) => {
            tracing::error!(provider = p.slug, error = e, "[OIDC] bad authorization endpoint");
            return fail("sso_failed", cookies);
        }
    };
    cookies.push(cookie(&flow::cookie_name(&state_token), &binding, secure, flow::PENDING_TTL.as_secs()));
    state.oidc_flows.put_pending(
        state_token,
        Pending { provider_id: p.id, slug: p.slug.clone(), nonce, verifier, purpose, redirect_uri, binding: flow::hash(&binding), created: std::time::Instant::now() },
    );
    found(url, cookies)
}

#[derive(Deserialize, Default)]
struct CallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[utoipa::path(get, path = "/api/auth/oidc/{slug}/callback", tag = "Login", params(("slug" = String, Path, description = "The provider's slug")), responses(
    (status = 302, description = "To /login?sso=<ticket> (redeem it with POST /api/auth/oidc/redeem), /tunnels/sso?linked=<slug> / ?test=<ticket>, or the page that asked for a confirmation with ?confirmed=<slug>; when it fails, to the same page with ?sso_error=<code>, ?error=<code> or ?confirm_error=<code>&confirm_by=<slug>")
))]
async fn callback(State(state): State<AppState>, Path(slug): Path<String>, Query(q): Query<CallbackQuery>, meta: ClientMeta, headers: HeaderMap) -> Response {
    let secure = base(&state, &headers).starts_with("https://");
    let Some(state_token) = q.state.filter(|s| !s.is_empty()) else { return found(fail_url(None, "sso_expired", &slug), vec![]) };
    let state_cookie = flow::cookie_name(&state_token);
    let mut cookies = vec![clear_cookie(&state_cookie, secure)];
    let pending = match state.oidc_flows.take_pending(&state_token) {
        Ok(p) => p,
        Err(purpose) => return found(fail_url(purpose.as_ref(), "sso_expired", &slug), cookies),
    };
    let purpose = pending.purpose.clone();
    let fail = |code: &str, cookies: Vec<String>| found(fail_url(Some(&purpose), code, &slug), cookies);
    // 每個提供者自己的回呼路徑：別家的回應送不到這裡來（mix-up）。/ Each provider's own callback path (mix-up).
    if pending.slug != slug {
        tracing::warn!(expected = pending.slug, got = slug, "[OIDC] callback on another provider's path");
        return fail("sso_failed", cookies);
    }
    let binding = flow::read_cookie(cookie_header(&headers), &state_cookie).map(|v| flow::hash(&v));
    if binding.as_deref() != Some(pending.binding.as_str()) {
        tracing::warn!(provider = slug, "[OIDC] callback from a browser that didn't start this sign-in");
        return fail("sso_browser", cookies);
    }
    if let Some(err) = q.error.as_deref() {
        tracing::warn!(provider = slug, error = err, description = q.error_description.as_deref().unwrap_or(""), "[OIDC] the provider answered an error");
        return fail(if err == "access_denied" { "sso_denied" } else { "sso_provider_error" }, cookies);
    }
    let Some(code) = q.code.filter(|c| !c.is_empty()) else { return fail("sso_failed", cookies) };
    let p = match db::oidc::by_id(&state.db, pending.provider_id).await {
        Ok(Some(p)) if usable(&p, &purpose) => p,
        // 人在那邊的時候，它被刪了或關了。/ Deleted or switched off while they were there.
        _ => return fail("sso_unknown", cookies),
    };
    let (claims, id_token) = {
        let d = match state.oidc.discover(&p.issuer, false).await {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(provider = p.slug, error = e, "[OIDC] discovery failed");
                return fail("sso_unreachable", cookies);
            }
        };
        let secret = open_secret(&state, &p);
        let id_token = match state.oidc.exchange(&d, &p.client_id, secret.as_deref(), &code, &pending.redirect_uri, &pending.verifier).await {
            Ok(t) => t,
            Err(e) => {
                tracing::error!(provider = p.slug, error = e, "[OIDC] code exchange failed");
                return fail("sso_failed", cookies);
            }
        };
        match state.oidc.verify(&d, &id_token, &p.client_id, &pending.nonce).await {
            Ok(c) => (c, id_token),
            Err(e) => {
                tracing::error!(provider = p.slug, error = e, "[OIDC] id_token rejected");
                return fail("sso_failed", cookies);
            }
        }
    };
    let ticket_binding = proto::random_token(32);
    match &purpose {
        Purpose::Login { next } => match sign_in(&state, &p, &claims, &id_token, &meta).await {
            Ok(v) => {
                let ticket = state.oidc_flows.put_ticket(Outcome::Login(v), flow::hash(&ticket_binding));
                cookies.push(cookie(&flow::ticket_cookie(&ticket), &ticket_binding, secure, flow::TICKET_TTL.as_secs()));
                found(format!("/login?sso={ticket}{}", and_next(next)), cookies)
            }
            Err(code) => fail(code, cookies),
        },
        Purpose::Link { user_id } => match link(&state, &p, &claims, *user_id).await {
            Ok(()) => found(format!("/tunnels/sso?linked={}", enc(&p.slug)), cookies),
            Err(code) => fail(code, cookies),
        },
        Purpose::Confirm { user_id, sid, next } => match confirm(&state, &p, &claims, *user_id, *sid).await {
            Ok(()) => found(back_with(next, &[("confirmed", &p.slug)]), cookies),
            Err(code) => fail(code, cookies),
        },
        Purpose::Test { user_id } => match test_report(&state, &p, &claims).await {
            Ok(report) => {
                let ticket = state.oidc_flows.put_ticket(Outcome::Test { user_id: *user_id, claims: report }, flow::hash(&ticket_binding));
                cookies.push(cookie(&flow::ticket_cookie(&ticket), &ticket_binding, secure, flow::TICKET_TTL.as_secs()));
                found(format!("/tunnels/sso?test={ticket}&provider={}", enc(&p.slug)), cookies)
            }
            Err(e) => {
                tracing::error!(provider = p.slug, error = ?e, "[OIDC] test report failed");
                fail("sso_failed", cookies)
            }
        },
    }
}

/// 從 body 拿票券，配上這個瀏覽器的綁定 cookie。/ The ticket from the body, with this browser's binding cookie.
fn take_ticket(state: &AppState, headers: &HeaderMap, body: &Value) -> ApiResult<(Outcome, String)> {
    let ticket = json_str(body, "ticket").filter(|t| !t.is_empty()).ok_or_else(|| ApiError::field("ticket", "This field is required."))?;
    let name = flow::ticket_cookie(&ticket);
    let Some(value) = flow::read_cookie(cookie_header(headers), &name) else {
        return Err(sso_error(StatusCode::BAD_REQUEST, "sso_browser", "Finish signing in in the browser that started it."));
    };
    let outcome = state
        .oidc_flows
        .take_ticket(&ticket, &flow::hash(&value))
        .ok_or_else(|| sso_error(StatusCode::BAD_REQUEST, "sso_expired", "That sign-in has expired or was already used. Start again."))?;
    Ok((outcome, name))
}

#[utoipa::path(post, path = "/api/auth/oidc/redeem", tag = "Login", request_body = super::schemas::OidcTicketRequest, responses(
    (status = 200, description = "The same as a password sign-in: tokens, or a two-step challenge", body = super::schemas::LoginResponse),
    (status = 400, description = "code = sso_browser (another browser) / sso_expired", body = super::schemas::ErrorBody)
))]
async fn redeem(State(state): State<AppState>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Response> {
    let secure = base(&state, &headers).starts_with("https://");
    let (outcome, name) = take_ticket(&state, &headers, &body_object(&body))?;
    match outcome {
        Outcome::Login(v) => Ok((AppendHeaders([(header::SET_COOKIE, clear_cookie(&name, secure))]), Json(v)).into_response()),
        Outcome::Test { .. } => Err(sso_error(StatusCode::BAD_REQUEST, "sso_expired", "That sign-in has expired or was already used. Start again.")),
    }
}

#[utoipa::path(post, path = "/api/auth/oidc/test-result", tag = "Site Settings", security(("bearer" = [])), request_body = super::schemas::OidcTicketRequest, responses(
    (status = 200, description = "What a test sign-in got: the id_token's claims and what Telepy would do with them (the admin who started it only)", body = super::schemas::OidcTestResult),
    (status = 400, description = "code = sso_browser / sso_expired", body = super::schemas::ErrorBody),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody)
))]
async fn test_result(State(state): State<AppState>, AuthUser(me): AuthUser, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Response> {
    admin_only(&me)?;
    let secure = base(&state, &headers).starts_with("https://");
    let (outcome, name) = take_ticket(&state, &headers, &body_object(&body))?;
    match outcome {
        Outcome::Test { user_id, claims } if user_id == me.id => Ok((AppendHeaders([(header::SET_COOKIE, clear_cookie(&name, secure))]), Json(claims)).into_response()),
        _ => Err(sso_error(StatusCode::BAD_REQUEST, "sso_expired", "That sign-in has expired or was already used. Start again.")),
    }
}

// ---------------------------------------------------------------- your links

async fn links_json(state: &AppState, me: &User) -> ApiResult<Value> {
    let linked = db::oidc::linked_ids(&state.db, me.id).await?;
    let providers: Vec<Value> = db::oidc::list(&state.db)
        .await?
        .into_iter()
        .filter(|p| p.enabled || linked.contains(&p.id))
        .map(|p| json!({ "id": p.id, "slug": p.slug, "name": p.name, "enabled": p.enabled, "linked": linked.contains(&p.id) }))
        .collect();
    // 跟後端的規則（`crate::ways_in`）一樣：Google 只在這台伺服器有 Google 登入時才算。/ Same rule as `crate::ways_in`.
    let ways = crate::ways_in::of(state, me).await?;
    Ok(json!({ "providers": providers, "has_password": ways.password, "google": ways.google, "passkeys": ways.passkeys }))
}

#[utoipa::path(get, path = "/api/auth/oidc/links", tag = "Two-factor", security(("bearer" = [])), responses(
    (status = 200, description = "The single sign-on providers and which ones you linked, plus your other ways in", body = super::schemas::OidcLinks)
))]
async fn links(State(state): State<AppState>, AuthUser(me): AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(links_json(&state, &me).await?))
}

/// 意圖：存起來、綁這個瀏覽器，回要整頁導向的網址。/ Store an intent bound to this browser; answer the URL to open.
fn intent_response(state: &AppState, headers: &HeaderMap, p: &Provider, purpose: Purpose) -> Response {
    let secure = base(state, headers).starts_with("https://");
    let binding = proto::random_token(32);
    let id = state.oidc_flows.put_intent(p.id, purpose, flow::hash(&binding));
    let url = format!("/api/auth/oidc/{}/start?intent={id}", p.slug);
    (AppendHeaders([(header::SET_COOKIE, cookie(&flow::intent_cookie(&id), &binding, secure, flow::TICKET_TTL.as_secs()))]), Json(json!({ "url": url }))).into_response()
}

#[utoipa::path(post, path = "/api/auth/oidc/links/{id}", tag = "Two-factor", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), request_body = super::schemas::ProofRequest, responses(
    (status = 200, description = "Open `url` in this browser to sign in at the provider; it is linked to you when you come back", body = super::schemas::OidcIntent),
    (status = 400, description = "code = mfa_invalid / wrong_password", body = super::schemas::ErrorBody),
    (status = 403, description = "code = reauth_required; without a second factor: password_required (send `password`) or recent_sign_in_required (no password: a sign-in provider has to confirm it's you, `providers` = which can)", body = super::schemas::MfaError),
    (status = 404, description = "No such enabled provider", body = super::schemas::ErrorBody),
    (status = 409, description = "code = already_linked", body = super::schemas::ErrorBody),
    (status = 429, description = "code = mfa_locked, or too_many_attempts (wrong passwords; `retry_after` = seconds)", body = Object)
))]
async fn link_start(State(state): State<AppState>, asking: super::first_proof::Asking, Path(id): Path<i64>, AppJson(body): AppJson<Value>) -> ApiResult<Response> {
    let me = &asking.user;
    let p = db::oidc::by_id(&state.db, id).await?.filter(|p| p.enabled).ok_or_else(no_such_provider)?;
    if db::oidc::sub_for(&state.db, p.id, me.id).await?.is_some() {
        return Err(sso_error(StatusCode::CONFLICT, "already_linked", "This sign-in is already linked to your account."));
    }
    asking.prove(&state, &body).await?;
    Ok(intent_response(&state, &asking.headers, &p, Purpose::Link { user_id: me.id }))
}

#[utoipa::path(post, path = "/api/auth/oidc/links/{id}/confirm", tag = "Two-factor", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), request_body = super::schemas::OidcConfirm, responses(
    (status = 200, description = "Open `url` in this browser: the provider confirms it's you, on this web sign-in, and it comes back to `next` with `confirmed=<slug>`, or with `confirm_error=<code>&confirm_by=<slug>`", body = super::schemas::OidcIntent),
    (status = 403, description = "code = sign_in_again: this sign-in has no record to confirm", body = super::schemas::ErrorBody),
    (status = 404, description = "code = sso_unknown: not linked to your account, or switched off", body = super::schemas::ErrorBody)
))]
async fn confirm_start(State(state): State<AppState>, AuthUser(me): AuthUser, current: CurrentSession, Path(id): Path<i64>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Response> {
    let sid = super::first_proof::web_sign_in(current)?;
    let gone = || sso_error(StatusCode::NOT_FOUND, "sso_unknown", "That sign-in provider isn't linked to your account, or it is switched off.");
    let p = db::oidc::by_id(&state.db, id).await?.filter(|p| p.enabled).ok_or_else(gone)?;
    if db::oidc::sub_for(&state.db, p.id, me.id).await?.is_none() {
        return Err(gone());
    }
    let next = proto::safe_next(json_str(&body, "next").as_deref()).unwrap_or_else(|| SECURITY_PAGE.to_string());
    Ok(intent_response(&state, &headers, &p, Purpose::Confirm { user_id: me.id, sid, next }))
}

#[utoipa::path(delete, path = "/api/auth/oidc/links/{id}", tag = "Two-factor", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), request_body = super::schemas::OidcReauth, responses(
    (status = 200, description = "Unlinked; the links again", body = super::schemas::OidcLinks),
    (status = 400, description = "code = last_sign_in_method: without it you would have no way to sign in (it is your only one, or it is switched off and there is no other)", body = super::schemas::ErrorBody),
    (status = 403, description = "reauth_required", body = super::schemas::ErrorBody),
    (status = 404, description = "Not linked", body = super::schemas::ErrorBody)
))]
async fn unlink(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    let p = db::oidc::by_id(&state.db, id).await?.ok_or_else(no_such_provider)?;
    if db::oidc::sub_for(&state.db, p.id, me.id).await?.is_none() {
        return Err(ApiError::not_found("This sign-in is not linked to your account."));
    }
    if !crate::ways_in::of(&state, &me).await?.after_losing_provider(p.id) {
        // 開著的時候密碼歸它管（`passwords::managed_by`），設不了。/ While it is on, the password is up to it: none can be set.
        let msg = if p.enabled {
            "This is your only way to sign in. Add a passkey or link another provider first."
        } else {
            "It is turned off, and you have no other way to sign in. Set a password or add a passkey first; an administrator can also send you a reset link."
        };
        return Err(sso_error(StatusCode::BAD_REQUEST, "last_sign_in_method", msg));
    }
    super::mfa::require_reauth(&state, &headers, &me, body.get("reauth")).await?;
    if db::oidc::unlink(&state.db, p.id, me.id).await? > 0 {
        state.gateway.event("sso_link", None, None, None, format!("{} unlinked their {} sign-in", me.username, quoted(&p.name))).await;
    }
    Ok(Json(links_json(&state, &me).await?))
}

// ---------------------------------------------------------------- admin

/// 進不來的帳號，確認的視窗與日誌最多列幾個名字。/ How many of the accounts left outside the question and the log name.
const NAMES_SHOWN: usize = 20;

/// 409 `would_lock_out`：哪些帳號會一個登入方式都不剩（最多列 20 個名字，`count` 是全部）。
/// 409 `would_lock_out`: the accounts that would be left with no way in (up to 20 names; `count` is all of them).
fn would_lock_out(names: &[String], msg: String) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, json!({ "error": msg, "code": "would_lock_out", "users": names.iter().take(NAMES_SHOWN).collect::<Vec<_>>(), "count": names.len() }))
}

fn people(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        _ => format!("{} accounts", names.len()),
    }
}

fn provider_json(p: &Provider, base: &str, links: i64, rules: &[&db::oidc::RuleRow], names: &std::collections::HashMap<i64, String>, scim_counts: (i64, i64)) -> Value {
    json!({
        "id": p.id,
        "slug": p.slug,
        "name": p.name,
        "issuer": p.issuer,
        "client_id": p.client_id,
        "has_secret": !p.client_secret.is_empty(),
        "scopes": p.scopes,
        "username_from": p.username_from,
        "allowed_domains": proto::parse_domains(&p.allowed_domains),
        "create_users": p.create_users,
        "link_by_email": p.link_by_email,
        "enabled": p.enabled,
        "created_at": crate::util::db_to_iso_utc_z(&p.created_at),
        "updated_at": crate::util::db_to_iso_utc_z(&p.updated_at),
        "callback_url": callback_url(base, &p.slug),
        "links": links,
        "groups_claim": p.groups_claim,
        "required_groups": p.required(),
        "end_session": p.end_session,
        // SCIM 推來的群組變成角色或群組。/ Whether SCIM-pushed groups become roles or groups.
        "scim_groups_as": p.scim_groups_as,
        // SCIM 帳號同步：有沒有權杖、前幾碼、最後一次使用、管理幾個帳號與群組。/ SCIM provisioning state.
        "scim": {
            "active": !p.scim_token.is_empty(),
            "prefix": p.scim_token_prefix,
            "created_at": p.scim_token_created.as_deref().map(crate::util::db_to_iso_utc_z),
            "last_used_at": p.scim_last_used.as_deref().map(crate::util::db_to_iso_utc_z),
            "users": scim_counts.0,
            "groups": scim_counts.1,
        },
        // 要在身分提供者那邊登記的「登出後回來的網址」。/ The post-logout redirect URI to register at the provider.
        "post_logout_url": post_logout_url(base),
        // 規則；指向已刪掉的群組的 group_name = null。/ Rules; group_name null when the group is gone.
        "group_rules": rules.iter().map(|r| json!({
            "idp_group": r.idp_group,
            "target": r.target,
            "group_id": r.group_id,
            "group_name": r.group_id.and_then(|id| names.get(&id).cloned()),
        })).collect::<Vec<_>>(),
    })
}

async fn admin_json(state: &AppState, headers: &HeaderMap) -> ApiResult<Value> {
    let base = base(state, headers);
    let counts = db::oidc::link_counts(&state.db).await?;
    let rules = db::oidc::all_rules(&state.db).await?;
    let scim = db::scim::counts(&state.db).await?;
    let groups = db::features::groups(&state.db).await?;
    let share_groups = db::features::share_groups(&state.db).await?;
    let names: std::collections::HashMap<i64, String> = groups.iter().chain(share_groups.iter()).map(|g| (g.id, g.label().to_string())).collect();
    let providers: Vec<Value> = db::oidc::list(&state.db)
        .await?
        .iter()
        .map(|p| {
            let mine: Vec<&db::oidc::RuleRow> = rules.iter().filter(|r| r.provider_id == p.id).collect();
            provider_json(p, &base, counts.get(&p.id).copied().unwrap_or(0), &mine, &names, scim.get(&p.id).copied().unwrap_or((0, 0)))
        })
        .collect();
    Ok(json!({
        "providers": providers,
        "callback_base": format!("{base}/api/auth/oidc/"),
        "public_url_set": state.config.public_base().is_some(),
        // SCIM 的基底網址（填到身分提供者那邊）。/ The SCIM base URL to give the provider.
        "scim_base": format!("{base}/api/scim/v2"),
        // 規則可以指向的：角色（功能權限）與管理員維護的群組（分享）。個人群組永遠不在。
        // What rules may point at: roles (feature permissions) and admin-kept groups (sharing). Never personal groups.
        "user_groups": groups.iter().map(|g| json!({ "id": g.id, "name": g.name })).collect::<Vec<_>>(),
        "share_groups": share_groups.iter().map(|g| json!({ "id": g.id, "name": g.label() })).collect::<Vec<_>>(),
    }))
}

/// 一個網域：小寫、有點、只有網域字元。/ One domain: lowercase, dotted, hostname characters.
fn valid_domain(d: &str) -> bool {
    d.contains('.') && d.len() <= 253 && d.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !l.starts_with('-') && !l.ends_with('-'))
}

/// 表單驗完的樣子。/ A checked form.
struct Form {
    slug: String,
    name: String,
    issuer: String,
    client_id: String,
    /// None = 不動；Some("") = 清掉。/ None = keep; Some("") = clear.
    secret: Option<String>,
    scopes: String,
    username_from: String,
    allowed_domains: String,
    create_users: bool,
    link_by_email: bool,
    enabled: bool,
    groups_claim: String,
    /// JSON 陣列。/ A JSON array.
    required_groups: String,
    /// None = 不動（修改時沒給）。/ None = keep (omitted on update).
    rules: Option<Vec<Rule>>,
    end_session: bool,
    scim_groups_as: String,
}

/// 一串群組名稱：去頭尾空白、不空、不重複、不太長。/ A list of group names: trimmed, non-empty, unique, bounded.
fn parse_group_list(v: &Value, field: &str, max: usize) -> ApiResult<Vec<String>> {
    let items = match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        _ => return Err(ApiError::field(field, "A list of group names.")),
    };
    let mut out: Vec<String> = Vec::new();
    for it in items {
        let g = it.as_str().map(str::trim).unwrap_or("");
        if g.is_empty() || g.chars().count() > roles::MAX_GROUP_LEN {
            return Err(ApiError::field(field, format!("Group names are 1–{} characters.", roles::MAX_GROUP_LEN)));
        }
        if !out.iter().any(|x| x == g) {
            out.push(g.to_string());
        }
    }
    if out.len() > max {
        return Err(ApiError::field(field, format!("At most {max}.")));
    }
    Ok(out)
}

/// 規則：`[{idp_group, target: admin|group, group_id}]`，群組必須存在。/ Rules; the user group must exist.
fn parse_rules(v: &Value, known: &std::collections::HashMap<i64, String>) -> ApiResult<Vec<Rule>> {
    let items = match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        _ => return Err(ApiError::field("group_rules", "A list of rules.")),
    };
    let mut out: Vec<Rule> = Vec::new();
    for it in items {
        let idp_group = it.get("idp_group").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        if idp_group.is_empty() || idp_group.chars().count() > roles::MAX_GROUP_LEN {
            return Err(ApiError::field("group_rules", format!("Each rule needs the provider's group name (1–{} characters).", roles::MAX_GROUP_LEN)));
        }
        let target = match it.get("target").and_then(Value::as_str) {
            Some("admin") => Target::Admin,
            Some("group") => match it.get("group_id").and_then(Value::as_i64) {
                Some(id) if known.contains_key(&id) => Target::Group(id),
                _ => return Err(ApiError::field("group_rules", "Pick a Telepy role or group that exists.")),
            },
            _ => return Err(ApiError::field("group_rules", "target must be admin or group.")),
        };
        let rule = Rule { idp_group, target };
        if !out.contains(&rule) {
            out.push(rule);
        }
    }
    if out.len() > roles::MAX_RULES {
        return Err(ApiError::field("group_rules", format!("At most {} rules.", roles::MAX_RULES)));
    }
    Ok(out)
}

/// 新增時全部欄位，修改時沒給的沿用舊值。/ All fields on create; on update, missing ones keep their value.
fn parse_form(body: &Value, old: Option<&Provider>, known_groups: &std::collections::HashMap<i64, String>) -> ApiResult<Form> {
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::trim).map(str::to_string);
    let b = |k: &str, default: bool| body.get(k).and_then(Value::as_bool).unwrap_or(default);
    let name = s("name").or_else(|| old.map(|o| o.name.clone())).unwrap_or_default();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(ApiError::field("name", "Give it a name of 1–64 characters."));
    }
    let slug = s("slug").filter(|x| !x.is_empty()).or_else(|| old.map(|o| o.slug.clone())).unwrap_or_else(|| proto::slugify(&name));
    proto::check_slug(&slug).map_err(|e| ApiError::field("slug", e))?;
    if RESERVED_SLUGS.contains(&slug.as_str()) {
        return Err(ApiError::field("slug", format!("\"{slug}\" is used by Telepy itself; pick another.")));
    }
    let issuer = s("issuer").or_else(|| old.map(|o| o.issuer.clone())).unwrap_or_default();
    let issuer = proto::check_issuer(&issuer).map_err(|e| ApiError::field("issuer", e))?;
    let client_id = s("client_id").or_else(|| old.map(|o| o.client_id.clone())).unwrap_or_default();
    if client_id.is_empty() || client_id.len() > 256 {
        return Err(ApiError::field("client_id", "This field is required."));
    }
    let secret = body.get("client_secret").and_then(Value::as_str).map(|x| x.trim().to_string());
    if secret.as_ref().is_some_and(|x| x.len() > 1024) {
        return Err(ApiError::field("client_secret", "That is too long for a client secret."));
    }
    let scopes = proto::normalize_scopes(&s("scopes").or_else(|| old.map(|o| o.scopes.clone())).unwrap_or_else(|| "openid email profile".into()));
    if scopes.len() > 256 {
        return Err(ApiError::field("scopes", "Too many scopes."));
    }
    let username_from = s("username_from").or_else(|| old.map(|o| o.username_from.clone())).unwrap_or_else(|| "email".into());
    if UsernameFrom::parse(&username_from).is_none() {
        return Err(ApiError::field("username_from", "Must be email or preferred_username."));
    }
    let domains: Vec<String> = match body.get("allowed_domains") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).flat_map(proto::parse_domains).collect(),
        Some(Value::String(x)) => proto::parse_domains(x),
        Some(Value::Null) => vec![],
        Some(_) => return Err(ApiError::field("allowed_domains", "A list of domains.")),
        None => old.map(|o| proto::parse_domains(&o.allowed_domains)).unwrap_or_default(),
    };
    if let Some(bad) = domains.iter().find(|d| !valid_domain(d)) {
        return Err(ApiError::field("allowed_domains", format!("\"{bad}\" is not a domain.")));
    }
    let mut seen = Vec::new();
    for d in domains {
        if !seen.contains(&d) {
            seen.push(d);
        }
    }
    let allowed_domains = seen.join(",");
    if allowed_domains.len() > 1024 {
        return Err(ApiError::field("allowed_domains", "Too many domains."));
    }
    let groups_claim = s("groups_claim").filter(|x| !x.is_empty()).or_else(|| old.map(|o| o.groups_claim.clone())).unwrap_or_else(|| "groups".into());
    roles::check_claim_path(&groups_claim).map_err(|e| ApiError::field("groups_claim", e))?;
    let required = match body.get("required_groups") {
        Some(v) => parse_group_list(v, "required_groups", roles::MAX_REQUIRED)?,
        None => old.map(|o| o.required()).unwrap_or_default(),
    };
    let scim_groups_as = match body.get("scim_groups_as") {
        None => old.map(|o| o.scim_groups_as.clone()).unwrap_or_else(|| "role".into()),
        Some(Value::String(x)) if x == "role" || x == "group" => x.clone(),
        Some(_) => return Err(ApiError::field("scim_groups_as", "Must be role or group.")),
    };
    let rules = match body.get("group_rules") {
        Some(v) => Some(parse_rules(v, known_groups)?),
        None if old.is_none() => Some(vec![]),
        None => None,
    };
    Ok(Form {
        slug,
        name,
        issuer,
        client_id,
        secret,
        scopes,
        username_from,
        allowed_domains,
        create_users: b("create_users", old.map(|o| o.create_users).unwrap_or(true)),
        link_by_email: b("link_by_email", old.map(|o| o.link_by_email).unwrap_or(false)),
        enabled: b("enabled", old.map(|o| o.enabled).unwrap_or(true)),
        groups_claim,
        required_groups: serde_json::to_string(&required).unwrap_or_else(|_| "[]".into()),
        rules,
        end_session: b("end_session", old.map(|o| o.end_session).unwrap_or(false)),
        scim_groups_as,
    })
}

impl Form {
    fn row(&self) -> NewProvider<'_> {
        NewProvider {
            slug: &self.slug,
            name: &self.name,
            issuer: &self.issuer,
            client_id: &self.client_id,
            scopes: &self.scopes,
            username_from: &self.username_from,
            allowed_domains: &self.allowed_domains,
            create_users: self.create_users,
            link_by_email: self.link_by_email,
            enabled: self.enabled,
            groups_claim: &self.groups_claim,
            required_groups: &self.required_groups,
            end_session: self.end_session,
            scim_groups_as: &self.scim_groups_as,
        }
    }
}

fn slug_taken(e: sqlx::Error) -> ApiError {
    if is_unique_violation(&e) {
        ApiError::field("slug", "Another provider already uses this slug.")
    } else {
        e.into()
    }
}

/// 規則寫進紀錄的樣子；`targets` 是 [`targets_in_words`]。/ A rule as the log writes it; `targets` is [`targets_in_words`].
fn rule_words(rule: &Rule, targets: &std::collections::HashMap<i64, String>) -> String {
    let gives = match rule.target {
        Target::Admin => "administrator".to_string(),
        Target::Group(id) => targets.get(&id).cloned().unwrap_or_else(|| format!("#{id}, deleted since")),
    };
    format!("{} → {gives}", quoted(&rule.idp_group))
}

/// 這次存檔改了提供者的什麼。issuer 只寫到主機；密鑰只說換了還是拿掉了（`secret`）。
/// What a save changed about a provider. The issuer goes no further than its host; of the secret, only whether it was replaced or removed (`secret`).
fn changes(was: (&Provider, &[Rule]), is: (&Provider, &[Rule]), secret: Option<&str>, targets: &std::collections::HashMap<i64, String>) -> Vec<String> {
    let ((old, old_rules), (new, new_rules)) = (was, is);
    let list = |what: &str, differs: Option<String>| differs.map(|said| format!("{what}: {said}"));
    [
        from_to("name", old.name.as_str(), new.name.as_str(), quoted),
        from_to("slug", old.slug.as_str(), new.slug.as_str(), str::to_string),
        from_to("issuer", old.issuer.as_str(), new.issuer.as_str(), origin_only),
        from_to("client ID", old.client_id.as_str(), new.client_id.as_str(), quoted),
        secret.map(str::to_string),
        from_to("scopes", old.scopes.as_str(), new.scopes.as_str(), quoted),
        from_to("user names from", old.username_from.as_str(), new.username_from.as_str(), str::to_string),
        from_to("creating accounts", &old.create_users, &new.create_users, on_off),
        from_to("linking by email", &old.link_by_email, &new.link_by_email, on_off),
        list("allowed email domains", came_and_went(&proto::parse_domains(&old.allowed_domains), &proto::parse_domains(&new.allowed_domains), String::clone)),
        from_to("groups claim", old.groups_claim.as_str(), new.groups_claim.as_str(), quoted),
        list("required groups", came_and_went(&old.required(), &new.required(), |group| quoted(group))),
        list("group rules", came_and_went(old_rules, new_rules, |rule| rule_words(rule, targets))),
        from_to("signing out at the provider", &old.end_session, &new.end_session, on_off),
        from_to("SCIM groups as", old.scim_groups_as.as_str(), new.scim_groups_as.as_str(), str::to_string),
    ]
    .into_iter()
    .flatten()
    .collect()
}

async fn save_secret(state: &AppState, conn: &mut sqlx::SqliteConnection, id: i64, secret: &Option<String>) -> sqlx::Result<()> {
    match secret.as_deref() {
        None => Ok(()),
        Some("") => db::oidc::set_secret(conn, id, "").await,
        Some(s) => db::oidc::set_secret(conn, id, &state.vault.seal(&secret_aad(id), s.as_bytes())).await,
    }
}

fn no_such_provider() -> ApiError {
    ApiError::not_found("No such sign-in provider.")
}

#[utoipa::path(get, path = "/api/site/oidc", tag = "Site Settings", security(("bearer" = [])), responses(
    (status = 200, description = "Single sign-on providers with their callback URLs and how many accounts each links (superusers)", body = super::schemas::OidcProviderList),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody)
))]
async fn admin_list(State(state): State<AppState>, AuthUser(me): AuthUser, headers: HeaderMap) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    Ok(Json(admin_json(&state, &headers).await?))
}

#[utoipa::path(post, path = "/api/site/oidc", tag = "Site Settings", security(("bearer" = [])), request_body = super::schemas::OidcProviderRequest, responses(
    (status = 200, description = "Added; the list again with `created_id`", body = super::schemas::OidcProviderList),
    (status = 400, description = "Field errors", body = super::schemas::ErrorBody),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody)
))]
async fn admin_create(State(state): State<AppState>, AuthUser(me): AuthUser, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    // 提供者、它的密鑰、它的規則和那一行：一起成立，或都沒有。規則能指向哪些角色和群組，也在裡面問：同一刻被刪掉的指不到。
    // The provider, its secret, its rules and the line: all of it, or none. Which roles and groups a rule may point at is asked inside as well: one deleted in
    // the same moment can't be pointed at.
    let mut change = state.gateway.event_log().change().await?;
    let known = group_names(&state).await?;
    let form = parse_form(&body_object(&body), None, &known)?;
    let id = db::oidc::create(change.conn(), &form.row()).await.map_err(slug_taken)?;
    save_secret(&state, change.conn(), id, &form.secret).await?;
    if let Some(rules) = &form.rules {
        db::oidc::set_rules(change.conn(), id, rules).await?;
    }
    change.tell("sso_provider", None, &format!("{} added the sign-in provider {} ({})", me.username, quoted(&form.name), origin_only(&form.issuer))).await?;
    change.commit().await?;
    let mut v = admin_json(&state, &headers).await?;
    v.put("created_id", json!(id));
    Ok(Json(v))
}

#[utoipa::path(patch, path = "/api/site/oidc/{id}", tag = "Site Settings", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), request_body = super::schemas::OidcProviderRequest, responses(
    (status = 200, description = "Saved; the list again. `client_secret` omitted = kept, empty = removed", body = super::schemas::OidcProviderList),
    (status = 400, description = "Field errors", body = super::schemas::ErrorBody),
    (status = 409, description = "code = would_lock_out: switching it off leaves these active accounts with no way in (`users`, up to 20; `count`); send `confirm_lock_out: true` to do it anyway", body = Object),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody),
    (status = 404, description = "No such provider", body = super::schemas::ErrorBody)
))]
async fn admin_update(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    db::oidc::by_id(&state.db, id).await?.ok_or_else(no_such_provider)?;
    let body = body_object(&body);
    // 從這裡起是一個寫入，別人的要等它：改之前和改之後都在裡面讀，所以那一行說的是這次存檔真的改了什麼，沒送來的欄位照的是這一刻的值；規則能指向誰、
    // 關掉之後誰進不來，問的也是這一刻（兩個人同時各關一個，後面那個看得到前面那個關了）。
    // One write from here on, and everybody else's waits for it: before and after are both read inside, so the line tells what this save really changed and a field
    // that was not sent keeps the value of this moment; what a rule may point at, and who is left without a way in, are asked of this moment too (of two who each
    // switch one off at once, the second sees what the first did).
    let mut change = state.gateway.event_log().change().await?;
    let old = db::oidc::by_id_on(change.conn(), id).await?.ok_or_else(no_such_provider)?;
    let (known, targets) = (group_names(&state).await?, targets_in_words(&state).await?);
    let form = parse_form(&body, Some(&old), &known)?;
    // 關掉提供者：只靠它登入的人會進不來。可以（例如提供者出事時），但要明說 `confirm_lock_out: true`。
    // Switching a provider off locks out people who sign in only through it. Allowed (say the provider is
    // compromised), but only with an explicit `confirm_lock_out: true`.
    let stranded = if old.enabled && !form.enabled { crate::ways_in::stranded_by_provider(&state, id).await? } else { Vec::new() };
    if !stranded.is_empty() && body.get("confirm_lock_out") != Some(&Value::Bool(true)) {
        return Err(would_lock_out(&stranded, format!("Turning {} off leaves {} with no way to sign in until it is back on, or until they get a reset link or a temporary password.", old.name, people(&stranded))));
    }
    let old_rules = db::oidc::rules_on(change.conn(), id).await?;
    let secret = match form.secret.as_deref() {
        Some("") if !old.client_secret.is_empty() => Some("client secret removed"),
        Some(new) if !new.is_empty() && open_secret(&state, &old).as_deref() != Some(new) => Some("a new client secret"),
        _ => None,
    };
    db::oidc::update(change.conn(), id, &form.row()).await.map_err(slug_taken)?;
    save_secret(&state, change.conn(), id, &form.secret).await?;
    if let Some(rules) = &form.rules {
        db::oidc::set_rules(change.conn(), id, rules).await?;
    }
    let new = db::oidc::by_id_on(change.conn(), id).await?.ok_or_else(no_such_provider)?;
    let new_rules = db::oidc::rules_on(change.conn(), id).await?;
    let changed = changes((&old, &old_rules), (&new, &new_rules), secret, &targets);
    if let Some((did, what)) = switched((old.enabled != new.enabled).then_some(new.enabled), &changed) {
        let left = if stranded.is_empty() { String::new() } else { format!("; left without a way to sign in: {}", crate::util::listed(&stranded, NAMES_SHOWN)) };
        change.tell("sso_provider", None, &format!("{} {did} the sign-in provider {}{what}{left}", me.username, quoted(&new.name))).await?;
    }
    change.commit().await?;
    Ok(Json(admin_json(&state, &headers).await?))
}

/// 提供者的名字後面接的：跟著走的帳號連結，和它管過、留下來的。沒有的就不說。
/// What follows the provider's name: the account links that went with it, and what it managed, which stays. Nothing about what there was none of.
fn what_went(d: &db::oidc::Deleted) -> String {
    let some = |n: usize, one: &str, many: &str| (n > 0).then(|| plural(n, one, many));
    let links = some(d.links, "account link", "account links").map(|links| format!(" and {links}")).unwrap_or_default();
    let managed: Vec<String> = [some(d.accounts, "account", "accounts"), some(d.roles, "role", "roles"), some(d.groups, "group", "groups")].into_iter().flatten().collect();
    if managed.is_empty() {
        return links;
    }
    let one = [d.accounts, d.roles, d.groups].iter().sum::<usize>() == 1;
    format!("{links}; it managed {}, which {}", and_so_on(&managed, "and"), if one { "stays" } else { "stay" })
}

#[utoipa::path(delete, path = "/api/site/oidc/{id}", tag = "Site Settings", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), responses(
    (status = 200, description = "Deleted with every account link to it; the list again", body = super::schemas::OidcProviderList),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody),
    (status = 409, description = "code = would_lock_out: active accounts that sign in only through this provider (`users`, up to 20; `count`); give them another way in or disable them first", body = Object),
    (status = 404, description = "No such provider", body = super::schemas::ErrorBody)
))]
async fn admin_delete(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    db::oidc::by_id(&state.db, id).await?.ok_or_else(no_such_provider)?;
    let mut change = state.gateway.event_log().change().await?;
    let old = db::oidc::by_id_on(change.conn(), id).await?.ok_or_else(no_such_provider)?;
    // 刪掉提供者會一起刪掉連結：只靠它登入的人得先有別的方式，或先停用他們的帳號。重設連結和臨時密碼在它關掉之後才給得了
    // （開著的時候密碼歸它管）。
    // Deleting a provider deletes its links: people who sign in only through it need another way first, or their accounts
    // disabled. A reset link or a temporary password can be given once it is off (while it is on, passwords are up to it).
    let stranded = crate::ways_in::stranded_by_provider(&state, id).await?;
    if !stranded.is_empty() {
        return Err(would_lock_out(&stranded, format!("Deleting {} would leave {} with no way to sign in. Give them another way first (while it is turned off: a reset link or a temporary password under Users), or disable those accounts.", old.name, people(&stranded))));
    }
    let with_it = db::oidc::delete_on(change.conn(), id).await?.ok_or_else(no_such_provider)?;
    change.tell("sso_provider", None, &format!("{} removed the sign-in provider {}{}", me.username, quoted(&old.name), what_went(&with_it))).await?;
    change.commit().await?;
    Ok(Json(admin_json(&state, &headers).await?))
}

#[utoipa::path(post, path = "/api/site/oidc/discover", tag = "Site Settings", security(("bearer" = [])), request_body = super::schemas::OidcDiscoverRequest, responses(
    (status = 200, description = "`ok` with the endpoints and how many signing keys the provider publishes, or `ok: false` with why", body = super::schemas::OidcDiscoverResult),
    (status = 400, description = "Field error on issuer", body = super::schemas::ErrorBody),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody)
))]
async fn admin_discover(State(state): State<AppState>, AuthUser(me): AuthUser, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    let raw = json_str(&body_object(&body), "issuer").unwrap_or_default();
    let issuer = proto::check_issuer(&raw).map_err(|e| ApiError::field("issuer", e))?;
    let d = match state.oidc.discover(&issuer, true).await {
        Ok(d) => d,
        Err(e) => return Ok(Json(json!({ "ok": false, "issuer": issuer, "error": e }))),
    };
    let keys = match state.oidc.key_count(&d).await {
        Ok(n) => n,
        Err(e) => return Ok(Json(json!({ "ok": false, "issuer": issuer, "error": e }))),
    };
    let pkce = match &d.code_challenge_methods_supported {
        Some(_) => "S256",
        None => "unlisted",
    };
    Ok(Json(json!({
        "ok": keys > 0,
        "issuer": d.issuer,
        "authorization_endpoint": d.authorization_endpoint,
        "token_endpoint": d.token_endpoint,
        "jwks_uri": d.jwks_uri,
        "end_session_endpoint": d.end_session_endpoint,
        "keys": keys,
        "pkce": pkce,
        "error": if keys == 0 { Some("The provider publishes no signing keys.") } else { None },
    })))
}

#[utoipa::path(post, path = "/api/site/oidc/{id}/test", tag = "Site Settings", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), responses(
    (status = 200, description = "Open `url` in this browser: you sign in at the provider and come back to /tunnels/sso?test=<ticket>; nobody is signed in or created", body = super::schemas::OidcIntent),
    (status = 403, description = "code = admin_only", body = super::schemas::ErrorBody),
    (status = 404, description = "No such provider", body = super::schemas::ErrorBody)
))]
async fn admin_test(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Response> {
    admin_only(&me)?;
    let p = db::oidc::by_id(&state.db, id).await?.ok_or_else(no_such_provider)?;
    Ok(intent_response(&state, &headers, &p, Purpose::Test { user_id: me.id }))
}

/// 登入頁的按鈕。/ The sign-in page's buttons.
pub async fn buttons(state: &AppState) -> Vec<Value> {
    match db::oidc::enabled(&state.db).await {
        Ok(list) => list.iter().map(|p| json!({ "slug": p.slug, "name": p.name })).collect(),
        Err(e) => {
            tracing::error!(error = %e, "[OIDC] cannot list providers");
            vec![]
        }
    }
}

#[utoipa::path(post, path = "/api/site/oidc/{id}/scim-token", tag = "Site Settings", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), request_body = super::schemas::OidcReauth, responses(
    (status = 200, description = "A new SCIM token, shown this once (`tps_…`); any earlier one stops working", body = super::schemas::ScimTokenCreated),
    (status = 403, description = "admin_only / reauth_required", body = super::schemas::ErrorBody),
    (status = 404, description = "No such provider", body = super::schemas::ErrorBody)
))]
async fn scim_token_create(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    db::oidc::by_id(&state.db, id).await?.ok_or_else(no_such_provider)?;
    super::mfa::require_reauth(&state, &headers, &me, body.get("reauth")).await?;
    let token = format!("tps_{}", proto::random_token(30));
    let prefix: String = token.chars().take(10).collect();
    // 有沒有換掉舊的那一把，由寫入自己回答；提供者叫什麼也是那一刻的。/ Whether an earlier one was replaced is what the write itself answers, and what the provider is called is of that moment too.
    let mut change = state.gateway.event_log().change().await?;
    let p = db::oidc::by_id_on(change.conn(), id).await?.ok_or_else(no_such_provider)?;
    let replaced = db::oidc::set_scim_token(change.conn(), p.id, &flow::hash(&token), &prefix).await?.ok_or_else(no_such_provider)?;
    let replaced = if replaced { " (the earlier one stopped working)" } else { "" };
    change.tell("scim_token", None, &format!("{} made a SCIM token for {}{replaced}", me.username, quoted(&p.name))).await?;
    change.commit().await?;
    Ok(Json(json!({ "token": token, "prefix": prefix, "base_url": format!("{}/api/scim/v2", base(&state, &headers)) })))
}

#[utoipa::path(delete, path = "/api/site/oidc/{id}/scim-token", tag = "Site Settings", security(("bearer" = [])), params(("id" = i64, Path, description = "Provider id")), responses(
    (status = 200, description = "Provisioning off: the token stops working at once; the accounts it made stay", body = super::schemas::OidcProviderList),
    (status = 403, description = "admin_only", body = super::schemas::ErrorBody),
    (status = 404, description = "No such provider", body = super::schemas::ErrorBody)
))]
async fn scim_token_delete(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    admin_only(&me)?;
    db::oidc::by_id(&state.db, id).await?.ok_or_else(no_such_provider)?;
    let mut change = state.gateway.event_log().change().await?;
    let p = db::oidc::by_id_on(change.conn(), id).await?.ok_or_else(no_such_provider)?;
    if db::oidc::set_scim_token(change.conn(), p.id, "", "").await?.ok_or_else(no_such_provider)? {
        change.tell("scim_token", None, &format!("{} removed the SCIM token of {}", me.username, quoted(&p.name))).await?;
    }
    change.commit().await?;
    Ok(Json(admin_json(&state, &headers).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 群組對到很多角色的一次登入：最後那一句（成了管理員）不會被前面的名單擠掉。
    /// A sign-in whose groups stand for very many roles: the last words (they became an administrator) aren't pushed out by the runs of names before them.
    #[test]
    fn a_sign_in_that_brings_very_many_roles_is_told_to_its_end() {
        let ids: Vec<i64> = (1..=60).collect();
        let names = ids.iter().map(|id| (*id, format!("role-{id:02}-{}", "x".repeat(60)))).collect();
        let did = Synced { joined: ids.clone(), left: ids, admin: Some(true), last_admin: false };
        let said = did.in_words(&names).join(", ");
        assert!(said.contains(" more, left the roles \"role-01-") && said.ends_with(" more, became an administrator"), "{said}");
        assert!(said.chars().count() < 3500, "{}", said.chars().count());
    }
}
