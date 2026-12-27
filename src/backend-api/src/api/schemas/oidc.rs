//! OIDC 單一登入：provider、連結、探索與測試、SCIM token。
//! OIDC single sign-on: providers, links, discovery and tests, SCIM tokens.

use super::*;

// ---------------------------------------------------------------- OIDC single sign-on

/// 一次性票券（`/login?sso=…` / `/tunnels/sso?test=…`）。/ A one-time ticket from the callback.
#[derive(ToSchema)]
pub struct OidcTicketRequest {
    pub ticket: String,
}

/// 解除連結：帳號有第二因素時要「確認是你」。/ Unlink: a confirmation once the account has a factor.
#[derive(ToSchema)]
pub struct OidcReauth {
    pub reauth: Option<MfaProof>,
}

/// 請提供者在原地確認是本人。/ Has a provider confirm it's you, without a new sign-in.
#[derive(ToSchema)]
pub struct OidcConfirm {
    /// The page of this site to come back to; left out or not a path of this site: Preferences → Security
    #[schema(example = "/tunnels?prefs=security")]
    pub next: Option<String>,
}

/// 在這個瀏覽器整頁打開的網址。/ The URL to open in this browser.
#[derive(ToSchema)]
pub struct OidcIntent {
    #[schema(example = "/api/auth/oidc/okta/start?intent=Xb3…")]
    pub url: String,
}

#[derive(ToSchema)]
pub struct OidcLinkRow {
    pub id: i64,
    #[schema(example = "okta")]
    pub slug: String,
    #[schema(example = "Okta")]
    pub name: String,
    pub enabled: bool,
    pub linked: bool,
}

/// 你的單一登入連結與其他登入方式。/ Your single sign-on links and other ways in.
#[derive(ToSchema)]
pub struct OidcLinks {
    pub providers: Vec<OidcLinkRow>,
    pub has_password: bool,
    pub google: bool,
    pub passkeys: i64,
}

/// 身分提供者（管理員看的）。/ A sign-in provider as admins see it.
#[derive(ToSchema)]
pub struct OidcProvider {
    pub id: i64,
    #[schema(example = "okta")]
    pub slug: String,
    #[schema(example = "Okta")]
    pub name: String,
    #[schema(example = "https://example.okta.com")]
    pub issuer: String,
    pub client_id: String,
    /// 有沒有存 client secret（內容永遠不回）。/ Whether a client secret is stored (never returned).
    pub has_secret: bool,
    #[schema(example = "openid email profile")]
    pub scopes: String,
    /// email | preferred_username
    pub username_from: String,
    /// 空 = 不限。/ Empty = any.
    pub allowed_domains: Vec<String>,
    pub create_users: bool,
    pub link_by_email: bool,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    /// 在身分提供者那邊登記的 redirect URI。/ The redirect URI to register at the provider.
    #[schema(example = "https://telepy.example.com/api/auth/oidc/okta/callback")]
    pub callback_url: String,
    /// 連了幾個帳號。/ How many accounts it links.
    pub links: i64,
    /// 群組 claim 的路徑（`groups`、`roles`、`realm_access.roles`…）。/ The groups claim path.
    #[schema(example = "groups")]
    pub groups_claim: String,
    /// 只有這些群組能登入（空 = 不限）。/ Only these groups may sign in (empty = anyone).
    pub required_groups: Vec<String>,
    pub group_rules: Vec<OidcGroupRule>,
    pub end_session: bool,
    /// 要在身分提供者那邊登記的登出後回來網址。/ The post-logout redirect URI to register at the provider.
    #[schema(example = "https://telepy.example.com/login")]
    pub post_logout_url: String,
    /// SCIM 推來的群組變成：role | group。/ What SCIM-pushed groups become: role | group.
    #[schema(example = "role")]
    pub scim_groups_as: String,
}

/// 身分提供者的群組 → Telepy 角色。/ A provider group → Telepy role rule.
#[derive(ToSchema)]
pub struct OidcGroupRule {
    /// 身分提供者那邊的群組（完全相同才算，含大小寫）。/ The provider's group, matched exactly.
    #[schema(example = "telepy-admins")]
    pub idp_group: String,
    /// admin | group
    pub target: String,
    /// target = group 時指向的角色或管理員維護的群組（永遠不是個人群組）。/ The role or admin-kept group when target = group (never a personal group).
    pub group_id: Option<i64>,
    /// 群組已刪掉 = null。/ Null when the group is gone.
    pub group_name: Option<String>,
}

#[derive(ToSchema)]
pub struct OidcProviderList {
    pub providers: Vec<OidcProvider>,
    #[schema(example = "https://telepy.example.com/api/auth/oidc/")]
    pub callback_base: String,
    /// PUBLIC_URL 有沒有設（沒設時回呼網址跟著請求的主機）。/ Whether PUBLIC_URL is set (else callbacks follow the request's host).
    pub public_url_set: bool,
    /// 只有新增時有。/ Only after a create.
    pub created_id: Option<i64>,
    /// 規則可以指向的角色 `[{id, name}]`。/ The roles rules may point at.
    pub user_groups: Vec<serde_json::Value>,
    /// 規則可以指向的管理員維護群組 `[{id, name}]`。/ The admin-kept groups rules may point at.
    pub share_groups: Vec<serde_json::Value>,
}

/// 新增 / 修改身分提供者；修改時沒給的欄位不變。/ Create / change a provider; missing fields keep their value on PATCH.
#[derive(ToSchema)]
pub struct OidcProviderRequest {
    pub name: Option<String>,
    /// `[a-z0-9-]{1,32}`；新增沒給 = 從名字產生。/ Generated from the name when omitted on create.
    pub slug: Option<String>,
    pub issuer: Option<String>,
    pub client_id: Option<String>,
    /// 沒給 = 不動；空字串 = 拿掉（public client）。/ Omitted = keep; empty = remove (a public client).
    pub client_secret: Option<String>,
    pub scopes: Option<String>,
    pub username_from: Option<String>,
    pub allowed_domains: Option<Vec<String>>,
    /// 第一次登入就建帳號（預設 true）。/ Create accounts on first sign-in (default true).
    pub create_users: Option<bool>,
    /// 依已驗證的 email 連到既有帳號（預設 false）。/ Link existing accounts by a verified email (default false).
    pub link_by_email: Option<bool>,
    pub enabled: Option<bool>,
    /// 預設 `groups`。/ Default `groups`.
    pub groups_claim: Option<String>,
    pub required_groups: Option<Vec<String>>,
    /// 沒給 = 不動；給了 = 換掉整組（`group_name` 不用給）。/ Omitted = keep; given = replace the set.
    pub group_rules: Option<Vec<OidcGroupRule>>,
    /// 登出 Telepy 時一併登出身分提供者（預設 false）。/ Also sign out at the provider (default false).
    pub end_session: Option<bool>,
    /// SCIM 推來的群組變成 role（預設）或 group；既有的對應不變。/ What SCIM-pushed groups become: role (default) | group; existing mappings keep their row.
    pub scim_groups_as: Option<String>,
}

#[derive(ToSchema)]
pub struct OidcDiscoverRequest {
    #[schema(example = "https://example.okta.com")]
    pub issuer: String,
}

#[derive(ToSchema)]
pub struct OidcDiscoverResult {
    pub ok: bool,
    pub issuer: String,
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: Option<String>,
    pub jwks_uri: Option<String>,
    pub end_session_endpoint: Option<String>,
    /// 公開的簽章金鑰數。/ Signing keys published.
    pub keys: Option<i64>,
    /// S256 | unlisted
    pub pkce: Option<String>,
    pub error: Option<String>,
}

/// 試登入的結果。/ A test sign-in's result.
#[derive(ToSchema)]
pub struct OidcTestResult {
    pub provider: serde_json::Value,
    /// id_token 的 claim。/ The id_token's claims.
    pub claims: serde_json::Value,
    pub groups_claim: String,
    /// 從群組 claim 讀到的；null = id_token 沒有這個 claim。/ The groups read from the claim; null = no such claim.
    pub groups: Option<Vec<String>>,
    /// `{action: sign_in | link_by_email | create | refuse, username?, code?, roles?: {join, leave, admin: grant|revoke|keep_last|null}}`
    pub would: serde_json::Value,
}

/// 新的 SCIM 權杖（只顯示這一次）。/ A new SCIM token, shown once.
#[derive(ToSchema)]
pub struct ScimTokenCreated {
    #[schema(example = "tps_…")]
    pub token: String,
    pub prefix: String,
    #[schema(example = "https://telepy.example.com/api/scim/v2")]
    pub base_url: String,
}
