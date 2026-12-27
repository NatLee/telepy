//! 帳號還沒有第二因素時，加第一個「以後證明是你」的東西（驗證器 App、passkey、連結單一登入）之前，先證明是本人。
//! 不問的話，拿到一份登入的人（複製走的 token、開著沒鎖的瀏覽器）就能綁自己的驗證器，從此通過每一個「確認是你」。
//! 已經有第二因素的，照舊用它確認。規則與理由：`.claude/rules/auth-two-factor.md`。
//! Before an account without a second factor gets the first thing that proves it's them from then on (an authenticator
//! app, a passkey, a single sign-on link), its owner proves it's them. Unasked, whoever holds a sign-in (a copied token,
//! a browser left open) could add an authenticator of their own and pass every "confirm it's you" from then on. With a
//! second factor it is that one, as before. The rule and its reasons: `.claude/rules/auth-two-factor.md`.

use axum::extract::FromRequestParts;
use axum::http::{request::Parts, HeaderMap, StatusCode};
use serde_json::{json, Value};

use super::{mfa, passwords};
use crate::auth::extractor::{CurrentSession, Delegated};
use crate::auth::AuthUser;
use crate::client_ip::ClientMeta;
use crate::db::{self, users::User};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::parse_db_datetime;

/// 提供者（Google、單一登入）說了是本人之後，多久內算數。/ For how long it counts that a provider (Google, single sign-on) said it's them.
pub const FRESH_SECS: i64 = 15 * 60;

/// 時鐘往回調過（負的）：不知道多久了，不算。純函式。/ Negative = the clock was set back: nobody knows how long ago, so it doesn't count. Pure.
pub fn still_counts(age_secs: i64) -> bool {
    (0..=FRESH_SECS).contains(&age_secs)
}

/// 提供者剛說過這個網頁登入的是本人嗎：經由它登入時說的，或在原地請它確認時說的（登入那一列的 `confirmed_at`）。續期不會讓它
/// 變新；用密碼登入不算，開著沒鎖的瀏覽器正是要擋的。
/// Whether a provider has just said that this web sign-in is them: when they signed in through it, or when it was asked
/// again on the spot (`confirmed_at` on the sign-in's row). Renewing doesn't make it newer, and signing in with the
/// password doesn't count: a browser left open is the very case this is for.
pub async fn provider_just_confirmed(state: &AppState, sid: Option<i64>) -> ApiResult<bool> {
    let Some(sid) = sid else { return Ok(false) };
    let session = db::web_sessions::by_id(&state.db, sid).await?;
    let Some(said) = session.and_then(|s| parse_db_datetime(s.confirmed_at.as_deref()?)) else { return Ok(false) };
    Ok(still_counts(chrono::Utc::now().naive_utc().signed_duration_since(said).num_seconds()))
}

/// 請提供者在原地確認的，得是一個有紀錄的網頁登入：確認就記在那一列上。/ Asking a provider to confirm it on the spot takes a web sign-in with a record: that row is where it goes.
pub fn web_sign_in(CurrentSession(sid): CurrentSession) -> ApiResult<i64> {
    let msg = "This sign-in can't be confirmed. Sign out, sign in again and try once more.";
    sid.ok_or_else(|| ApiError::new(StatusCode::FORBIDDEN, json!({ "error": msg, "code": "sign_in_again" })))
}

/// 拒絕，並說此刻能請誰確認是本人（`providers`，空 = 沒有）：頁面照這份問，不照它自己記得的——開著的時候提供者可能被關掉、
/// 連結可能被解除。
/// The refusal, with who can confirm it's them at this moment (`providers`, empty = nobody). The page goes by this list,
/// not by what it remembers: while it was open a provider may have been switched off or unlinked.
async fn refusal(state: &AppState, user: &User, code: &str, msg: &str) -> ApiResult<ApiError> {
    let ways = crate::ways_in::of(state, user).await?;
    let google = ways.google.then(|| json!({ "kind": "google", "name": "Google", "client_id": state.config.google_client() }));
    let sso = ways.sso.iter().filter(|s| s.enabled).map(|s| json!({ "kind": "sso", "id": s.provider_id, "name": s.name }));
    let providers: Vec<Value> = google.into_iter().chain(sso).collect();
    Ok(ApiError::new(StatusCode::FORBIDDEN, json!({ "error": msg, "code": code, "providers": providers })))
}

/// 沒有密碼可以問的帳號：要提供者先確認是本人。/ An account without a password to ask for: a provider has to confirm it's them first.
pub async fn ask_provider(state: &AppState, user: &User) -> ApiResult<ApiError> {
    // 升級前開著的頁面會照字面顯示這句，它還不知道要問什麼。/ A page from before the upgrade shows this as it stands: it doesn't know yet what to ask.
    refusal(state, user, "recent_sign_in_required", "Your sign-in provider has to confirm it's you first. Reload this page if it doesn't offer that.").await
}

/// 用什麼證明，或還缺什麼。/ What proves it, or what is still missing.
#[derive(Debug, PartialEq, Eq)]
enum Proof<'a> {
    /// 提供者剛說過是本人，就夠了。/ A provider has just said it's them; that will do.
    Provider,
    /// 送來的密碼，要比對。/ The password that was sent, to be checked.
    Password(&'a str),
    AskPassword,
    /// 沒有密碼，提供者也不是剛說過：請它確認一次。/ No password, and no provider has just said it: one has to.
    AskProvider,
    /// 用 token，帳號又沒有密碼：到網頁做。/ A token, and the account has no password: on the web.
    AskWeb,
}

/// `token` = 不是網頁登入；`fresh` = [`provider_just_confirmed`]。純函式。/ `token` = not a web sign-in; `fresh` = [`provider_just_confirmed`]. Pure.
fn proof(token: bool, has_password: bool, sent: Option<&str>, fresh: bool) -> Proof<'_> {
    match sent.filter(|_| has_password) {
        Some(password) => Proof::Password(password),
        None if fresh && !token => Proof::Provider,
        None if has_password => Proof::AskPassword,
        None if token => Proof::AskWeb,
        None => Proof::AskProvider,
    }
}

/// 誰在問，和這個請求拿得出什麼來證明是本人。/ Who asks, and what this request has to prove it's them.
pub struct Asking {
    pub user: User,
    token: bool,
    session: Option<i64>,
    meta: ClientMeta,
    pub headers: HeaderMap,
}

impl FromRequestParts<AppState> for Asking {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        // 先認出人：是不是 token 由它填。/ The person first: that is what fills in whether it is a token.
        let AuthUser(user) = AuthUser::from_request_parts(parts, state).await?;
        let Delegated(by) = Delegated::from_request_parts(parts, state).await?;
        let CurrentSession(session) = CurrentSession::from_request_parts(parts, state).await?;
        let meta = ClientMeta::from_parts(parts, &state.config);
        Ok(Asking { user, token: by.is_some(), session, meta, headers: parts.headers.clone() })
    }
}

impl Asking {
    /// 證明是本人才往下做：先確認事情本身做得到，再叫這個，免得人白打一次密碼。
    /// Goes on only once it's proven to be them. Ask this after what can't be done has been said, so nobody types a password for nothing.
    pub async fn prove(&self, state: &AppState, body: &Value) -> ApiResult<()> {
        if mfa::require_reauth(state, &self.headers, &self.user, body.get("reauth")).await? {
            return Ok(());
        }
        let sent = body.get("password").and_then(Value::as_str).filter(|p| !p.is_empty());
        let fresh = provider_just_confirmed(state, self.session).await?;
        let (code, msg) = match proof(self.token, passwords::has_password(&self.user), sent, fresh) {
            Proof::Provider => return Ok(()),
            Proof::Password(password) => return passwords::check_current(state, &self.user, &self.meta, password.to_string()).await,
            Proof::AskPassword if self.token => ("password_required", "Type your Telepy password to set up the first second factor from here."),
            // 升級前開著的頁面照字面顯示。/ Shown as it stands by a page from before the upgrade.
            Proof::AskPassword => ("password_required", "Enter your Telepy password to continue. Reload this page if it doesn't ask for it."),
            Proof::AskProvider => return Err(ask_provider(state, &self.user).await?),
            Proof::AskWeb => ("use_browser", "This account has no password to confirm with. Set up two-step sign-in in the web app."),
        };
        Err(refusal(state, &self.user, code, msg).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_a_providers_word_counts() {
        for (age, yes) in [(0, true), (FRESH_SECS, true), (FRESH_SECS + 1, false), (-1, false)] {
            assert_eq!(still_counts(age), yes, "{age} s");
        }
    }

    #[test]
    fn what_proves_it() {
        const WEB: bool = false;
        const TOKEN: bool = true;
        for (token, has_password, sent, fresh, want) in [
            // 送來的密碼一定比對，錯的不會因為剛登入就放過。/ A password that was sent is always checked; a wrong one isn't let through for a fresh sign-in.
            (WEB, true, Some("pw"), false, Proof::Password("pw")),
            (WEB, true, Some("pw"), true, Proof::Password("pw")),
            (TOKEN, true, Some("pw"), false, Proof::Password("pw")),
            (WEB, true, None, true, Proof::Provider),
            (WEB, true, None, false, Proof::AskPassword),
            // token 不是網頁登入。/ A token is no web sign-in.
            (TOKEN, true, None, true, Proof::AskPassword),
            // 帳號沒有密碼：送來什麼都一樣。/ The account has no password: whatever is sent makes no difference.
            (WEB, false, Some("pw"), true, Proof::Provider),
            (WEB, false, Some("pw"), false, Proof::AskProvider),
            (WEB, false, None, false, Proof::AskProvider),
            (TOKEN, false, Some("pw"), false, Proof::AskWeb),
            (TOKEN, false, None, true, Proof::AskWeb),
        ] {
            assert_eq!(proof(token, has_password, sent, fresh), want, "token {token}, password {has_password}, sent {sent:?}, fresh {fresh}");
        }
    }
}
