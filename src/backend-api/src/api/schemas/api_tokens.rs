//! 個人 API token、通道 token（`api::machine_tokens`）、API 呼叫紀錄與端點目錄。
//! Personal API tokens, tunnel tokens (`api::machine_tokens`), the API call log and endpoint catalogue.

use super::*;

// ---------------------------------------------------------------- personal API tokens

#[derive(ToSchema)]
pub struct ApiTokenTunnel {
    pub id: i64,
    /// null when the tunnel was deleted
    pub name: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiToken {
    pub id: i64,
    #[schema(example = "ci deploy")]
    pub name: String,
    /// The start of the secret, to recognise it
    #[schema(example = "tpt_Ab12Cd")]
    pub prefix: String,
    #[schema(example = json!(["tunnels:read", "ssh:exec"]))]
    pub scopes: Vec<String>,
    /// null = every tunnel the user can see
    pub tunnels: Option<Vec<ApiTokenTunnel>>,
    /// Where the device proxy may connect for this token; null = anywhere
    pub proxy_destinations: Option<Vec<String>>,
    /// null = it never expires (`never_expires`)
    pub expires_at: Option<String>,
    pub never_expires: bool,
    /// Whole days since it was last used (never used: since it was created)
    pub idle_days: Option<i64>,
    /// It never expires and has not been used for 90 days or more: worth revoking
    pub unused_too_long: bool,
    /// In the token lists: its owner's account is disabled, so the token is refused until the account is enabled again
    pub owner_disabled: Option<bool>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub last_used_ip: Option<String>,
    pub revoked_at: Option<String>,
    pub expired: bool,
    pub active: bool,
    /// Exec sessions it has open right now
    pub sessions: i64,
    /// Scripted browsers it has open right now
    pub browsers: i64,
    /// Calls made with it since it was created (the call log itself keeps 90 days)
    pub call_count: i64,
    pub calls: ApiCallSummary,
}

#[derive(ToSchema)]
pub struct ApiTokenCreate {
    pub name: String,
    /// Any of tunnels:read, ssh:exec, ssh:files, network:scan, browser:use, proxy:use, tunnels:join, tunnels:share, tunnels:delete, tunnels:manage
    pub scopes: Vec<String>,
    /// The scopes among them whose doing outlasts the token (`tunnels:share`, `tunnels:delete`), named once more to say you mean it; without it the answer is a 400 under `scopes`
    #[schema(example = json!(["tunnels:delete"]))]
    pub confirm: Option<Vec<String>>,
    /// Tunnel ids, or null for every tunnel the user can see
    pub tunnel_ids: Option<Vec<i64>>,
    /// Only with proxy:use: the `host:port` (or `host:*`) destinations the device proxy may open for this token,
    /// matched against the name the program asks for; others get 403 `destination_not_allowed`. null = any.
    /// The remote browser (browser:use) and LAN scans are not limited by it.
    #[schema(example = json!(["postgres:5432", "cache.lan:*"]))]
    pub proxy_destinations: Option<Vec<String>>,
    /// Required: RFC 3339 or YYYY-MM-DD (end of that day, UTC), or `"never"` for a token that does not expire.
    /// With the site setting `api_token_max_days` above 0 it must be a date within that many days.
    #[schema(example = "2027-01-31")]
    pub expires_at: String,
    /// Second-factor proof, required once the account has a factor (see /api/auth/mfa/reauth/options)
    pub reauth: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct MachineTokenCreator {
    pub id: i64,
    pub username: String,
}

/// An API token's fields plus what makes it a tunnel token
#[derive(ToSchema)]
pub struct MachineToken {
    #[serde(flatten)]
    pub token: ApiToken,
    /// Always true
    pub machine: bool,
    /// The one account on the device it logs in as
    pub account: Option<String>,
    /// That account was removed from the tunnel since: the token can no longer log in
    pub account_missing: bool,
    /// The tunnel asks people to confirm it's them since: the token can still see the tunnel but opens no shell, files, browser or proxy there
    pub step_up: bool,
    pub created_by: Option<MachineTokenCreator>,
}

#[derive(ToSchema)]
pub struct MachineTokenLimits {
    /// The site's longest token lifetime in days (`api_token_max_days`); 0 = no limit
    pub max_days: i64,
    /// Whether a tunnel token may be created without an expiry (`machine_token_allow_never`, and no `max_days`)
    pub allow_never: bool,
    pub unused_days: i64,
    /// Live tunnel tokens per tunnel at most
    pub max_tokens: i64,
}

#[derive(ToSchema)]
pub struct MachineTokenList {
    pub tokens: Vec<MachineToken>,
    /// The tunnel's accounts a token can be pinned to
    pub accounts: Vec<String>,
    pub default_account: Option<String>,
    /// Scopes a tunnel token may carry (never tunnels:manage)
    pub scopes: Vec<String>,
    /// Scopes every tunnel token gets whatever is asked for (tunnels:read)
    pub required_scopes: Vec<String>,
    /// The tunnel asks for step-up, so it takes no tunnel tokens
    pub step_up: bool,
    /// The Tunnel tokens feature is on for the caller and the tunnel takes tokens
    pub can_create: bool,
    pub limits: MachineTokenLimits,
}

#[derive(ToSchema)]
pub struct MachineTokenCreate {
    pub name: String,
    /// Any of ssh:exec, ssh:files, browser:use, proxy:use; tunnels:read is always added (never tunnels:manage or network:scan)
    pub scopes: Vec<String>,
    /// One of the tunnel's accounts
    pub account: String,
    /// Only with proxy:use: the `host:port` (or `host:*`) destinations the device proxy may open for this token,
    /// matched against the name the program asks for; others get 403 `destination_not_allowed`. null = any.
    /// The remote browser (browser:use) and LAN scans are not limited by it.
    #[schema(example = json!(["postgres:5432", "cache.lan:*"]))]
    pub proxy_destinations: Option<Vec<String>>,
    /// RFC 3339 or YYYY-MM-DD (end of that day, UTC), or `"never"` where the site allows it
    #[schema(example = "2027-01-31")]
    pub expires_at: String,
    /// Second-factor proof, required once the account has a factor
    pub reauth: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct MachineTokenCreated {
    pub token: MachineToken,
    /// The secret (`tpt_…`); shown only in this response
    pub secret: String,
}

#[derive(ToSchema)]
pub struct ApiTokenCreated {
    pub token: ApiToken,
    /// The secret (`tpt_…`); shown only in this response
    pub secret: String,
}

// ---------------------------------------------------------------- API token call log + endpoint catalogue

#[derive(ToSchema)]
pub struct ApiCallToken {
    pub id: i64,
    pub name: Option<String>,
    pub prefix: Option<String>,
    /// A tunnel token (it belongs to a tunnel, not to a person)
    pub machine: bool,
}

#[derive(ToSchema)]
pub struct ApiCallUser {
    pub id: i64,
    pub username: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiCallTunnel {
    pub id: i64,
    /// null when the tunnel is gone or you can't see it
    pub name: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiCall {
    pub id: i64,
    pub at: String,
    pub user: ApiCallUser,
    /// The personal API token; null for a connected app
    pub token: Option<ApiCallToken>,
    /// The connected app (OAuth grant); null for a personal token
    pub grant_id: Option<i64>,
    #[schema(example = "API token \"ci\"")]
    pub client_name: String,
    /// rest | mcp
    pub kind: String,
    /// HTTP method, or MCP for a tool call
    pub method: String,
    /// The route template (e.g. /api/reverse/server/{id}/lan/hosts) or the MCP tool name; never a query string
    pub route: String,
    pub tunnel: Option<ApiCallTunnel>,
    /// HTTP status; MCP tool calls: 200, or 400 when the tool returned an error
    pub status: i64,
    pub duration_ms: i64,
    pub ip: Option<String>,
    /// MCP tool calls: the start of the error the tool returned
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiCallPage {
    pub calls: Vec<ApiCall>,
    pub limit: i64,
    /// A full page came back: pass the last id as `before` (or a larger limit) for older rows
    pub has_more: bool,
    /// Admins: calls dropped since startup because the write queue was full; null for others
    pub dropped: Option<i64>,
}

#[derive(ToSchema)]
pub struct ApiRoute {
    pub method: String,
    #[schema(example = "/api/reverse/server/{id}/lan/hosts")]
    pub path: String,
    pub tag: String,
    pub summary: String,
    /// An API token may call it
    pub token: bool,
    /// Only a `telepy login` browser sign-in may call it (an administrator's account routes, `telepy admin users`);
    /// API tokens and other apps get 403 `cli_sign_in_required`, and every write needs a fresh code
    pub cli: bool,
    /// The scope it needs; null = any token (or not reachable)
    pub scope: Option<String>,
    /// path (the id in the path is checked against the token's tunnels), handler (the handler checks), unrestricted (only tokens without a tunnel limit), none; null when not reachable
    pub tunnel: Option<String>,
    /// The feature permission that gates it, if any
    pub feature: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiRouteCatalogue {
    /// PUBLIC_URL, else the origin this request came to
    pub base_url: String,
    pub scopes: Vec<String>,
    pub routes: Vec<ApiRoute>,
    pub limits: ApiTokenLimits,
}

#[derive(ToSchema)]
pub struct ApiTokenLimits {
    /// The site's longest token lifetime in days (`api_token_max_days`); 0 = no limit
    pub max_days: i64,
    /// Whether a personal token may be created without an expiry (`api_token_allow_never`, and no `max_days`)
    pub allow_never: bool,
    /// A never-expiring token unused for this many days is flagged and its owner told once
    pub unused_days: i64,
    /// Live tokens per person at most
    pub max_tokens: i64,
}
