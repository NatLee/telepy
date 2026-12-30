//! 管理員的帳號路由（列出 / 建立帳號、重設密碼、核准註冊）從網頁以外打進來時的門：`telepy admin users`。
//!
//! 1. 只有 `telepy login` 的瀏覽器登入（OAuth grant，client 是 CLI：名稱保留給 CLI、每個 redirect URI 都是 loopback）可以；
//!    個人 API token（CI）、通道 token、其他 OAuth / MCP app 一律 403 `cli_sign_in_required`，讀取也一樣。
//! 2. CLI 的每個寫入都要在請求裡帶一個新的第二因素證明（`reauth`：驗證器的碼或復原碼），每一次都要；管理員帳號沒有任何
//!    第二因素 = 403 `second_factor_required`（網頁的 `require_reauth` 在沒有因素時是略過，這裡是拒絕）。
//!    所以偷到一個 CLI 登入，單靠它加不了帳號、發不了重設連結。
//! 3. 網頁登入照舊。
//!
//! 每個這類 handler 一開頭呼叫 [`guard`]（誰可以打），寫入在真的改東西之前呼叫 [`Caller::confirm`]（證明）——放在請求自己
//! 的檢查之後，打錯一個角色名稱不會白白用掉一個碼。不開放給 MCP tool。
//!
//! The door for an administrator's account routes (list / create accounts, reset passwords, approve sign-ups) when
//! they are called from outside the web app: `telepy admin users`.
//!
//! 1. Only a `telepy login` browser sign-in may (an OAuth grant whose client is the CLI: the name reserved for it, every
//!    redirect URI loopback). Personal API tokens (CI), tunnel tokens and every other OAuth / MCP app get 403
//!    `cli_sign_in_required`, for reads too.
//! 2. Every write from the CLI carries a fresh second-factor proof in the request (`reauth`: an authenticator code or a
//!    recovery code), every time; an administrator account with no second factor gets 403 `second_factor_required`
//!    (the web's `require_reauth` skips when there is no factor; this refuses). A stolen CLI sign-in alone can't add
//!    accounts or issue reset links.
//! 3. Web sign-ins are unchanged.
//!
//! Each such handler calls [`guard`] first (who may call) and, for a write, [`Caller::confirm`] right before the change
//! (the proof) — after the request's own checks, so a mistyped role name doesn't use up a code. No MCP tool.

use axum::http::{HeaderMap, StatusCode};
use serde_json::{json, Value};

use crate::auth::extractor::Delegated;
use crate::auth::mcp::Credential;
use crate::db::{self, users::User};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// 誰在打管理員的帳號路由。/ Who is calling an administrator's account route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// 網頁登入。/ A web sign-in.
    Web,
    /// `telepy login` 的瀏覽器登入。/ A `telepy login` browser sign-in.
    Cli,
}

pub const CLI_SIGN_IN_REQUIRED: &str = "cli_sign_in_required";
pub const SECOND_FACTOR_REQUIRED: &str = "second_factor_required";

fn refused(code: &str, msg: &str) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, json!({ "error": msg, "code": code }))
}

/// 這個委派的呼叫者是不是 `telepy login` 的瀏覽器登入（純函式）：OAuth grant、不是通道 token、client 是 CLI
/// （[`db::oauth::Client::cli_host`]：名稱 + loopback 的 redirect URI）。
/// Whether a delegated caller is a `telepy login` browser sign-in (pure): an OAuth grant, no tunnel token, and the CLI's
/// client ([`db::oauth::Client::cli_host`]: the name and loopback redirect URIs).
///
/// 用代碼登入的（`device`，RFC 8628）不算：token 給的是輸入代碼那一端，誰在跑那個 CLI、電腦名稱是不是真的，伺服器都不知道；
/// 別人傳來的代碼被核可，也不能因此拿到管理帳號的路。/ Code sign-ins (`device`, RFC 8628) don't count: the token goes to
/// whoever polls, so the server knows neither who runs that CLI nor whether its computer name is real, and a phished
/// code must not open account management.
pub fn is_cli_sign_in(credential: Credential, machine: bool, client: Option<&db::oauth::Client>) -> bool {
    matches!(credential, Credential::Grant(_)) && !machine && client.is_some_and(|c| c.cli_host().is_some() && !c.device)
}

/// 第一步，每個 handler 一開頭：這個登入可以打嗎。網頁登入 = [`Caller::Web`]；`telepy login` = [`Caller::Cli`]；
/// 其他委派的（API token、通道 token、別的 app）= 403 `cli_sign_in_required`。
/// Step one, first thing in each handler: may this sign-in call it at all. A web sign-in = [`Caller::Web`];
/// `telepy login` = [`Caller::Cli`]; anything else delegated (API tokens, tunnel tokens, other apps) = 403
/// `cli_sign_in_required`.
pub fn guard(delegated: &Delegated) -> ApiResult<Caller> {
    let Some(p) = delegated.0.as_deref() else { return Ok(Caller::Web) };
    if is_cli_sign_in(p.credential, p.machine, p.app.as_ref()) {
        return Ok(Caller::Cli);
    }
    Err(refused(
        CLI_SIGN_IN_REQUIRED,
        "Managing accounts from outside the web app needs a telepy login sign-in from your own computer, not an API token or another app. Run telepy login there, or use the web app.",
    ))
}

/// CLI 能用的證明方法（終端機做不了 passkey）；只有 passkey、復原碼又用光了的帳號一種都沒有。純函式。
/// The proofs the CLI can give (no passkey in a terminal); an account with a passkey only and no recovery code left has none. Pure.
pub fn code_methods(f: super::mfa::Factors) -> Vec<&'static str> {
    f.methods().into_iter().filter(|method| *method != "passkey").collect()
}

/// 帳號有第二因素，但沒有一種碼可以在終端機打。/ The account has a second factor, but no code to type in a terminal.
const NO_CODE: &str = "Changing accounts from the CLI asks for a code each time, and your account has none to give: it has no authenticator app, and its recovery codes are used up. Set up an authenticator app or make new recovery codes in the web app (Preferences → Security), or make this change there.";

fn asks_for(methods: &[&str]) -> String {
    if methods.is_empty() { NO_CODE.to_string() } else { super::mfa::asks_for(methods) }
}

impl Caller {
    /// 第二步，寫入真的改東西之前。CLI：每次都要一個新的證明（驗證器的碼或復原碼，伺服器記住用過的那一步、復原碼用一次就沒），
    /// 沒有任何第二因素 = 403 `second_factor_required`。網頁：`web_reauth` 時照舊 `require_reauth`（有因素才要），否則不問。
    /// 回傳這次是不是真的確認過是本人：是的話，「要先確認是你」的通道就不必再問一次。
    /// Step two, right before the change. The CLI: a fresh proof every time (an authenticator code — the server keeps
    /// the step it last took — or a recovery code, which works once); no second factor at all = 403
    /// `second_factor_required`. The web: `require_reauth` as before when `web_reauth` (only once there is a factor),
    /// else nothing. Returns whether they really confirmed it's them just now: then a tunnel that asks for that need not ask
    /// again.
    pub async fn confirm(self, state: &AppState, headers: &HeaderMap, me: &User, body: &Value, web_reauth: bool) -> ApiResult<bool> {
        match self {
            Caller::Web if web_reauth => super::mfa::require_reauth(state, headers, me, body.get("reauth")).await,
            Caller::Web => Ok(false),
            Caller::Cli => {
                let f = super::mfa::factors(state, me.id).await?;
                if !f.any() {
                    return Err(refused(
                        SECOND_FACTOR_REQUIRED,
                        "Changing accounts from the CLI asks for a code from your authenticator app each time, and your account has no second factor. Turn on an authenticator app first (telepy mfa totp add), or use the web app.",
                    ));
                }
                let Some(r) = body.get("reauth").filter(|v| v.is_object()) else {
                    let methods = code_methods(f);
                    return Err(ApiError::new(StatusCode::FORBIDDEN, json!({ "error": asks_for(&methods), "code": "reauth_required", "methods": methods })));
                };
                super::mfa::verify_code(state, headers, me.id, r).await?;
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::mfa::Factors;

    fn client(name: &str, uris: &[&str]) -> db::oauth::Client {
        db::oauth::Client {
            client_id: "c".into(),
            client_secret_hash: None,
            client_name: name.into(),
            redirect_uris: serde_json::to_string(uris).unwrap(),
            token_endpoint_auth_method: "none".into(),
            client_uri: None,
            logo_uri: None,
            created_at: String::new(),
            device: false,
        }
    }

    #[test]
    fn only_the_clis_browser_sign_in_is_let_through() {
        let cli = client("telepy CLI (mac-studio.local)", &["http://127.0.0.1/callback"]);
        assert!(is_cli_sign_in(Credential::Grant(1), false, Some(&cli)));
        // 個人 API token、通道 token、網頁、找不到 client。/ API tokens, tunnel tokens, the web, no client.
        assert!(!is_cli_sign_in(Credential::Token(1), false, Some(&cli)));
        assert!(!is_cli_sign_in(Credential::Token(1), true, Some(&cli)));
        assert!(!is_cli_sign_in(Credential::Web(1), false, Some(&cli)));
        assert!(!is_cli_sign_in(Credential::Grant(1), false, None));
        // 別的 app；自稱 CLI 但回呼到別人網站的（規則之前註冊的）。/ Other apps; a "CLI" that returns to a website.
        assert!(!is_cli_sign_in(Credential::Grant(1), false, Some(&client("Code Editor Agent", &["http://127.0.0.1/callback"]))));
        assert!(!is_cli_sign_in(Credential::Grant(1), false, Some(&client("telepy CLI (mac)", &["https://attacker.example/cb"]))));
        assert!(!is_cli_sign_in(Credential::Grant(1), false, Some(&client("telepy CLI (mac)", &["http://127.0.0.1/cb", "https://attacker.example/cb"]))));
        // 用代碼登入的 CLI（device flow）：電腦名稱沒驗證過，不能管理帳號。/ A code sign-in: unverified computer, no account management.
        let device = db::oauth::Client { device: true, ..client("telepy CLI (build-box)", &[]) };
        assert!(device.cli_host().is_some(), "still the CLI for labels and the sign-in cap");
        assert!(!is_cli_sign_in(Credential::Grant(1), false, Some(&device)));
    }

    /// 終端機只能打碼；帳號有的、還沒用光的才列。一種都沒有就說為什麼、要去哪裡。
    /// A terminal can only type codes, and only what the account has and hasn't used up is listed. With neither, it says why and where to go.
    #[test]
    fn the_cli_proves_it_with_codes_only() {
        let (app, code) = ("a code from your authenticator app", "a recovery code");
        let cases = [
            (true, 2, 10, vec!["totp", "recovery_code"], format!("Confirm it's you with {app} or {code}.")),
            (true, 0, 0, vec!["totp"], format!("Confirm it's you with {app}.")),
            (false, 1, 1, vec!["recovery_code"], format!("Confirm it's you with {code}.")),
            (false, 1, 0, vec![], NO_CODE.to_string()),
        ];
        for (totp, passkeys, recovery_codes, methods, said) in cases {
            let what = format!("{totp} {passkeys} {recovery_codes}");
            let listed = code_methods(Factors { totp, passkeys, recovery_codes });
            assert_eq!((asks_for(&listed), listed), (said, methods), "{what}");
        }
    }
}
