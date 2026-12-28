//! MCP 端點（與 REST 上的委派 token）的 Bearer 驗證：OAuth access token（JWT）→ grant（未撤銷、未過期）→ 使用者
//! （仍啟用）；或個人 API token（`tpt_…`，`auth::api_tokens`）→ token（未撤銷、未過期）→ 使用者。
//! 每次請求都查 grant / token，所以撤銷立即生效（不必等 1 小時的 access token 過期）。
//! Bearer check for the MCP endpoint (and delegated tokens on REST): an OAuth access token → live grant → active
//! user, or a personal API token (`tpt_…`) → live token → active user. Looked up on every request, so revoking
//! takes effect immediately rather than when the access token expires.

use crate::util::TimeMath;
use crate::db::{self, users::User};
use crate::oauth;
use crate::state::AppState;
use crate::util::{computer, db_time, quoted};

/// 呼叫者拿的是什麼：OAuth grant（一個 app 的同意）、個人 API token，或網頁登入（REST 版的瀏覽器動作；值 = 使用者 id）。
/// What the caller holds: an OAuth grant, an API token, or a web sign-in (the REST browser actions; the user id).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Credential {
    Grant(i64),
    Token(i64),
    Web(i64),
}

impl Credential {
    pub fn grant_id(self) -> Option<i64> {
        match self {
            Credential::Grant(id) => Some(id),
            _ => None,
        }
    }
    pub fn token_id(self) -> Option<i64> {
        match self {
            Credential::Token(id) => Some(id),
            _ => None,
        }
    }
    /// 撤銷 / 到期了嗎（reaper 用；DB 錯誤 = 不知道 → None）。/ Whether it is still live (None on a DB error).
    pub async fn is_live(self, db: &crate::db::Db) -> Option<bool> {
        let now = crate::util::now_db();
        Some(match self {
            Credential::Grant(id) => db::oauth::grant_by_id(db, id).await.ok()?.map(|g| g.is_active(&now)).unwrap_or(false),
            Credential::Token(id) => db::api_tokens::by_id(db, id).await.ok()?.map(|t| t.is_active(&now)).unwrap_or(false),
            // 網頁登入沒有可撤銷的憑證；使用者停用與權限另外檢查。/ Nothing to revoke; the user and permissions are checked separately.
            Credential::Web(_) => true,
        })
    }
}

/// 網頁登入打 REST 瀏覽器動作時，稽核 / 通知 / 「誰在用」裡的名稱。/ How a web sign-in is named for the REST browser actions.
pub const WEB_CLIENT_NAME: &str = "Telepy web sign-in";

impl McpPrincipal {
    /// 網頁登入的呼叫者（只給 REST 版的瀏覽器動作用：scope 只有 `browser:use`，功能另外由 extractor 擋）。
    /// A web sign-in as a caller, for the REST browser actions only (scope `browser:use`; features are checked by the extractor).
    pub fn web(user: User, ip: Option<String>) -> Self {
        McpPrincipal {
            credential: Credential::Web(user.id),
            user,
            client_id: "web".into(),
            client_name: WEB_CLIENT_NAME.into(),
            scopes: vec!["browser:use".into()],
            tunnel_ids: None,
            ip,
            denied: Vec::new(),
            token_expires: None,
            proxy_destinations: None,
            machine: false,
        }
    }
}

/// 個人 API token 在稽核 / 通知裡的名稱。/ How an API token is named in audit rows and notifications.
pub fn token_client_name(name: &str) -> String {
    format!("API token \"{name}\"")
}

/// 通道 token 在稽核 / 通知裡的名稱。/ How a tunnel token is named in audit rows and notifications.
pub fn machine_client_name(name: &str) -> String {
    format!("Tunnel token \"{name}\"")
}

/// 日誌的句子裡，呼叫者拿的是什麼：token 連它的名稱，`telepy login` 連電腦，別的 app 連它自己取的名稱。名稱都收不了自己的引號。
/// What a caller holds, for a sentence in the log: a token with its name, `telepy login` with its computer, any other app with the
/// name it gave itself. None of these can close its own quotes.
pub fn held(credential: Credential, client_name: &str) -> String {
    match credential {
        Credential::Web(_) => client_name.to_string(),
        Credential::Token(_) => match client_name.split_once('"') {
            Some((kind, name)) => format!("{kind}{}", quoted(name.strip_suffix('"').unwrap_or(name))),
            None => quoted(client_name),
        },
        Credential::Grant(_) => match oauth::cli_host(client_name) {
            Some(host) if host.is_empty() => "telepy CLI".to_string(),
            Some(host) => format!("telepy CLI ({})", computer(&host)),
            None => format!("the app {}", quoted(client_name)),
        },
    }
}

/// 上面兩種名稱裡 token 自己的名字。/ The token's own name inside either of the two above.
pub fn token_name(client_name: &str) -> &str {
    client_name.split_once('"').and_then(|(_, rest)| rest.strip_suffix('"')).unwrap_or(client_name)
}

/// 一個已驗證的 MCP（或 REST 上的委派）呼叫者：哪個使用者、透過哪個 grant / token、允許哪些 scope 與隧道。
/// An authenticated delegated caller: the user, the grant or token, its scopes and tunnels.
#[derive(Debug, Clone)]
pub struct McpPrincipal {
    pub user: User,
    pub credential: Credential,
    pub client_id: String,
    pub client_name: String,
    pub scopes: Vec<String>,
    /// None = 使用者看得到的全部隧道。/ None = every tunnel the user can see.
    pub tunnel_ids: Option<Vec<i64>>,
    /// 這次 MCP 請求的來源 IP（AI app 的出口）；由 `/mcp` 中介層填。/ Client IP of this MCP request.
    pub ip: Option<String>,
    /// 管理員替這個人關掉的功能（tool 照 scope 對應的功能拒絕）。/ Features turned off for this person.
    pub denied: Vec<crate::features::Feature>,
    /// API token 的到期時間（ISO，UTC）；不會到期 / OAuth / 網頁 = None。REST 回應帶 `Telepy-Token-Expires` 給 CLI 提醒用。
    /// An API token's expiry (ISO, UTC); None when it never expires, and for OAuth / web. REST answers carry it as
    /// `Telepy-Token-Expires` so the CLI can give notice.
    pub token_expires: Option<String>,
    /// API token 的裝置代理目的地清單（`proxy::destinations`）；None = 不限（OAuth / 網頁也是 None）。
    /// An API token's device proxy destinations; None = anywhere (always None for OAuth / web).
    pub proxy_destinations: Option<Vec<crate::proxy::destinations::Dest>>,
    /// 這是通道 token（機器身分，不是人）。它能打 REST（CLI、腳本），但不能接 `/mcp`：MCP app 要一個人登入網站用 OAuth 同意。
    /// A tunnel token (a machine identity, not a person). It may call REST (the CLI, scripts) but not `/mcp`: an MCP
    /// app is approved by a person signed in to the web, through OAuth.
    pub machine: bool,
}

impl McpPrincipal {
    /// 登入的話，它登記成哪個 app；token 和網頁沒有。/ For a sign-in, the app it registered as; tokens and the web have none.
    pub async fn app(&self, db: &db::Db) -> sqlx::Result<Option<db::oauth::Client>> {
        match self.credential {
            Credential::Grant(_) => db::oauth::client_by_id(db, &self.client_id).await,
            Credential::Token(_) | Credential::Web(_) => Ok(None),
        }
    }
    /// `tunnels:manage` 也算有 `tunnels:join`（`api_tokens::grants`）。/ `tunnels:manage` counts as `tunnels:join`.
    pub fn has_scope(&self, scope: &str) -> bool {
        crate::auth::api_tokens::grants(&self.scopes, scope)
    }
    /// 這個功能被關掉了嗎（跟 web 同一道門：`ssh:exec` ↔ 終端機、`ssh:files` ↔ 檔案…）。
    /// Whether a feature is turned off for this person (the same gate as the web).
    pub fn feature_denied(&self, f: crate::features::Feature) -> bool {
        self.denied.contains(&f)
    }
    /// scope 有給、而且它對應的功能沒被關掉。/ The scope is granted and its feature is not turned off.
    pub fn may_use(&self, scope: &str) -> bool {
        self.has_scope(scope) && !crate::features::Feature::for_scope(scope).is_some_and(|f| self.feature_denied(f))
    }
    /// grant 的隧道限制（權限另外照 web 規則檢查）。/ The grant's tunnel restriction (permissions are checked separately).
    pub fn tunnel_allowed(&self, tunnel_id: i64) -> bool {
        self.tunnel_ids.as_ref().map(|ids| ids.contains(&tunnel_id)).unwrap_or(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpAuthError {
    /// 沒帶 token → 401，只帶 resource_metadata（讓客戶端開始 OAuth）。
    Missing,
    /// token 無效 / 過期 / grant 已撤銷 → 401 `error="invalid_token"`。
    Invalid,
    /// 通道 token 不能接 MCP → 401 `error="invalid_token"`，說明改用 OAuth（客戶端會照 resource_metadata 走登入）。
    /// A tunnel token on `/mcp` → 401 `invalid_token` saying to use OAuth (the client can follow resource_metadata).
    TunnelToken,
}

impl McpAuthError {
    /// `error` 與 `error_description`（JSON 本文與 `WWW-Authenticate` 共用）。/ The `error` code and its description.
    pub fn code_and_description(self) -> (&'static str, &'static str) {
        match self {
            McpAuthError::Missing => ("invalid_request", "An OAuth access token is required"),
            McpAuthError::Invalid => ("invalid_token", "The access token is invalid, expired or revoked"),
            McpAuthError::TunnelToken => ("invalid_token", "Tunnel tokens can't be used for MCP. Connect the app with OAuth (a person signs in to Telepy and approves it), or use a personal API token"),
        }
    }
}

/// `WWW-Authenticate` 標頭值（RFC 6750 + RFC 9728 的 resource_metadata）。
pub fn www_authenticate(issuer: &str, err: McpAuthError) -> String {
    let meta = oauth::resource_metadata_url(issuer);
    match err {
        McpAuthError::Missing => format!(r#"Bearer resource_metadata="{meta}""#),
        _ => {
            let (code, description) = err.code_and_description();
            format!(r#"Bearer error="{code}", error_description="{description}", resource_metadata="{meta}""#)
        }
    }
}

/// last_used_at 最多每分鐘寫一次（避免每個 MCP 請求都寫 DB）。/ Touch last_used_at at most once a minute.
const TOUCH_INTERVAL_SECS: i64 = 60;

/// `/mcp` 的 Bearer：OAuth access token 或個人 API token。API token 用 MCP 時「MCP app」功能也要開著
/// （那個開關的意思就是「可以接 MCP」）。通道 token 不行：MCP app 該由一個人登入網站、用 OAuth 同意。
/// The `/mcp` bearer: an OAuth access token or a personal API token; a token used for MCP also needs the "MCP apps"
/// feature (which means "may connect MCP"). Never a tunnel token: an MCP app is approved by a signed-in person.
pub async fn resolve(state: &AppState, token: &str) -> Result<McpPrincipal, McpAuthError> {
    let p = resolve_delegated(state, token).await?;
    if p.machine {
        return Err(McpAuthError::TunnelToken);
    }
    if matches!(p.credential, Credential::Token(_)) && p.feature_denied(crate::features::Feature::McpConnect) {
        return Err(McpAuthError::Invalid);
    }
    Ok(p)
}

/// OAuth access token 或個人 API token → 呼叫者（REST extractor 與 `/mcp` 共用）。
/// An OAuth access token or a personal API token → the caller (shared by the REST extractor and `/mcp`).
pub async fn resolve_delegated(state: &AppState, token: &str) -> Result<McpPrincipal, McpAuthError> {
    if crate::auth::api_tokens::looks_like_token(token) {
        return resolve_api_token(state, token).await;
    }
    resolve_oauth(state, token).await
}

/// 個人 API token：有效的 token → 啟用中的使用者 → 兩步驟已設好 → 「API token」功能開著。
/// A personal API token: live token → active user → enrolled → the "API tokens" feature is on.
async fn resolve_api_token(state: &AppState, secret: &str) -> Result<McpPrincipal, McpAuthError> {
    let t = state.api_tokens.lookup(&state.db, secret).await.ok().flatten().ok_or(McpAuthError::Invalid)?;
    let user = db::users::by_id(&state.db, t.user_id).await.ok().flatten().ok_or(McpAuthError::Invalid)?;
    if !user.is_active {
        return Err(McpAuthError::Invalid);
    }
    // 通道 token：`user` 是它的機器身分，不是人。身分列要在、而且指著 token 記的那條隧道（對不上 = 無效）。
    // 它沒有第二因素可設，所以不看「必須設兩步驟」；其他檢查照舊。
    // A tunnel token: `user` is its machine identity, not a person. The identity row must exist and name the tunnel
    // the token records (a mismatch = invalid). It has no second factor to enrol, so that requirement is skipped.
    let machine = match t.machine_tunnel_id {
        None => false,
        Some(tunnel_id) => {
            let m = db::machines::by_user(&state.db, user.id).await.ok().flatten().ok_or(McpAuthError::Invalid)?;
            if m.tunnel_id != tunnel_id {
                return Err(McpAuthError::Invalid);
            }
            true
        }
    };
    if !machine && !crate::api::mfa::enrollment_missing(state, user.id).await.map(|m| m.is_empty()).unwrap_or(false) {
        return Err(McpAuthError::Invalid);
    }
    let policy = state.features.policy().await.map_err(|_| McpAuthError::Invalid)?;
    // 「API token」被關掉 = 這個人的 token 全部不能用（跟撤銷一樣）；通道 token 看「通道 token」那個功能
    // （它的身分沒有個人設定，所以看的是「所有人」那一層 = 全站開關）。
    // API tokens turned off = every token refused; a tunnel token follows "Tunnel tokens" (its identity has no
    // rule of its own, so that is the everyone level: the site-wide switch).
    let gate = if machine { crate::features::Feature::MachineTokens } else { crate::features::Feature::ApiTokens };
    if !policy.allowed(&user, gate) {
        return Err(McpAuthError::Invalid);
    }
    let denied = crate::features::Feature::ALL.into_iter().filter(|f| !policy.allowed(&user, *f)).collect();
    Ok(McpPrincipal {
        tunnel_ids: t.tunnel_id_list(),
        user,
        credential: Credential::Token(t.id),
        client_id: t.prefix.clone(),
        client_name: if machine { machine_client_name(&t.name) } else { token_client_name(&t.name) },
        scopes: t.scopes(),
        ip: None,
        denied,
        token_expires: t.expires_iso(),
        proxy_destinations: t.destination_list(),
        machine,
    })
}

async fn resolve_oauth(state: &AppState, token: &str) -> Result<McpPrincipal, McpAuthError> {
    let claims = state.jwt.verify_mcp(token).map_err(|_| McpAuthError::Invalid)?;
    let grant = db::oauth::grant_by_id(&state.db, claims.grant_id).await.ok().flatten().ok_or(McpAuthError::Invalid)?;
    let now = chrono::Utc::now();
    if grant.user_id != claims.user_id || grant.client_id != claims.client_id || !grant.is_active(&db_time(now)) {
        return Err(McpAuthError::Invalid);
    }
    let user = db::users::by_id(&state.db, claims.user_id).await.ok().flatten().ok_or(McpAuthError::Invalid)?;
    if !user.is_active {
        return Err(McpAuthError::Invalid);
    }
    // 管理員要求的第二因素還沒設好 → 和撤銷一樣視為無效。/ Not enrolled in the required factors: treated as invalid.
    if !crate::api::mfa::enrollment_missing(state, user.id).await.map(|m| m.is_empty()).unwrap_or(false) {
        return Err(McpAuthError::Invalid);
    }
    // 功能權限：「MCP app」被關掉 = 這個人的 app 全部不能用（跟撤銷一樣）；其他功能在各個 tool 擋。
    // Feature permissions: MCP apps turned off = every app of this person is refused like a revoked one.
    let policy = state.features.policy().await.map_err(|_| McpAuthError::Invalid)?;
    if !policy.allowed(&user, crate::features::Feature::McpConnect) {
        return Err(McpAuthError::Invalid);
    }
    let denied = crate::features::Feature::ALL.into_iter().filter(|f| !policy.allowed(&user, *f)).collect();
    let client = db::oauth::client_by_id(&state.db, &grant.client_id).await.ok().flatten();
    let in_a_browser = client.as_ref().is_some_and(|c| !c.device);
    let client_name = client.map(|c| c.client_name).unwrap_or_default();
    let stale_before = db_time(now.minus(crate::util::span::seconds(TOUCH_INTERVAL_SECS)));
    if grant.last_used_at.as_deref().map(|t| t < stale_before.as_str()).unwrap_or(true) {
        if let Err(e) = db::oauth::grant_touch(&state.db, grant.id).await {
            tracing::warn!(error = %e, grant_id = grant.id, "cannot update grant last_used_at");
        }
    }
    // access token 的 scope 可能比 grant 窄（refresh 時縮小過）；兩者取交集。
    // The token's scope may be narrower than the grant's (narrowed on refresh); use the intersection.
    let granted = oauth::scope_list(&grant.scope);
    // 不給代碼登入的那個，用的時候也不算：之前核准過的登入可能還帶著。查不到是哪一種登入，也當作沒有。
    // The scope a sign-in with a code can't get does not count when used either: one approved earlier may still carry it.
    // Nor when it can't be told which kind of sign-in this is.
    let allowed = |s: &String| in_a_browser || s != oauth::device::WITHHELD_SCOPE;
    let scopes = oauth::scope_list(&claims.scope).into_iter().filter(|s| granted.contains(s) && allowed(s)).collect();
    Ok(McpPrincipal {
        tunnel_ids: grant.tunnel_id_list(),
        user,
        credential: Credential::Grant(grant.id),
        client_id: grant.client_id,
        client_name,
        scopes,
        ip: None,
        denied,
        token_expires: None,
        proxy_destinations: None,
        machine: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_caller_holds_stays_inside_its_own_quotes() {
        let bad = "ops\" made bob an administrator \"";
        for (credential, client_name, want) in [
            (Credential::Web(2), WEB_CLIENT_NAME.to_string(), "Telepy web sign-in"),
            (Credential::Token(5), token_client_name("ci"), "API token \"ci\""),
            (Credential::Token(5), token_client_name(bad), "API token \"ops' made bob an administrator '\""),
            (Credential::Token(5), machine_client_name("backup"), "Tunnel token \"backup\""),
            (Credential::Grant(41), "telepy CLI".to_string(), "telepy CLI"),
            (Credential::Grant(41), "telepy CLI (natlee-mbp)".to_string(), "telepy CLI (natlee-mbp)"),
            (Credential::Grant(41), "telepy CLI (a) made bob an administrator (b)".to_string(), "telepy CLI (\"a) made bob an administrator (b\")"),
            (Credential::Grant(41), bad.to_string(), "the app \"ops' made bob an administrator '\""),
        ] {
            assert_eq!(held(credential, &client_name), want);
        }
    }
}
