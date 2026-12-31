//! OAuth 2.1（MCP 連接器）：metadata、client 註冊、授權、token、已授權的 app。
//! OAuth 2.1 (MCP connectors): metadata, client registration, authorization, tokens, granted apps.

use super::*;

// ---------------------------------------------------------------- OAuth 2.1 (MCP connectors)

#[derive(ToSchema)]
#[schema(description = "OAuth error (RFC 6749 §5.2); the consent endpoints add `redirect_to` when the error may be returned to the client")]
pub struct OAuthErrorBody {
    #[schema(example = "invalid_grant")]
    pub error: String,
    pub error_description: Option<String>,
    pub redirect_to: Option<String>,
    /// The scope a sign-in with a code can't get (`invalid_scope` from `/api/oauth/device_authorization`)
    pub scope: Option<String>,
}

#[derive(ToSchema)]
pub struct OAuthServerMetadata {
    #[schema(example = "https://telepy.example.com")]
    pub issuer: String,
    #[schema(example = "https://telepy.example.com/oauth/authorize")]
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: String,
    pub revocation_endpoint: String,
    pub scopes_supported: Vec<String>,
    pub response_types_supported: Vec<String>,
    pub grant_types_supported: Vec<String>,
    pub token_endpoint_auth_methods_supported: Vec<String>,
    pub code_challenge_methods_supported: Vec<String>,
    /// Telepy extension: where `telepy login` sends the browser once it has its token (`?client_id=&result=ok|denied|failed[&reason=]`)
    #[schema(example = "https://telepy.example.com/oauth/done")]
    pub telepy_cli_done_page: String,
    /// RFC 8628, only while Site settings → Sign-in → "Sign in to the CLI with a code" is on
    #[schema(example = "https://telepy.example.com/api/oauth/device_authorization")]
    pub device_authorization_endpoint: Option<String>,
}

#[derive(ToSchema)]
pub struct ProtectedResourceMetadata {
    #[schema(example = "https://telepy.example.com/mcp")]
    pub resource: String,
    pub authorization_servers: Vec<String>,
    pub scopes_supported: Vec<String>,
    pub bearer_methods_supported: Vec<String>,
    pub resource_name: String,
}

#[derive(ToSchema)]
pub struct ClientRegistrationRequest {
    /// Required unless `grant_types` is the device grant (then there are none)
    #[schema(example = json!(["http://localhost:33418/callback"]))]
    pub redirect_uris: Option<Vec<String>>,
    pub client_name: Option<String>,
    /// `none` (public client, PKCE only), `client_secret_post` or `client_secret_basic` (default)
    #[schema(example = "none")]
    pub token_endpoint_auth_method: Option<String>,
    /// `authorization_code` + `refresh_token` (default), or `urn:ietf:params:oauth:grant-type:device_code` +
    /// `refresh_token` for a device-only client — only the `telepy` CLI (a `telepy CLI (<computer>)` name, `none`, no
    /// redirect URIs)
    pub grant_types: Option<Vec<String>>,
    pub response_types: Option<Vec<String>>,
    pub scope: Option<String>,
    pub client_uri: Option<String>,
    pub logo_uri: Option<String>,
}

#[derive(ToSchema)]
pub struct ClientRegistrationResponse {
    pub client_id: String,
    /// Only for confidential clients; shown once
    pub client_secret: Option<String>,
    pub client_id_issued_at: i64,
    pub client_secret_expires_at: Option<i64>,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<String>,
    pub response_types: Vec<String>,
    pub token_endpoint_auth_method: String,
}

#[derive(ToSchema)]
pub struct OAuthScope {
    #[schema(example = "ssh:exec")]
    pub name: String,
    pub description: String,
    /// Given only when asked for by name, and not pre-ticked on the consent page (`tunnels:join`, `tunnels:share`, `tunnels:delete`)
    pub opt_in: bool,
    /// What it does outlasts the grant, so the consent page warns before it can be ticked (`tunnels:share`, `tunnels:delete`; always an `opt_in` one too)
    pub danger: bool,
}

#[derive(ToSchema)]
pub struct OAuthClientInfo {
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub logo_uri: Option<String>,
}

#[derive(ToSchema)]
pub struct OAuthTunnelChoice {
    pub id: i64,
    pub name: String,
    #[schema(example = "owner")]
    pub permission: Option<String>,
}

#[derive(ToSchema)]
pub struct AuthorizeInfo {
    pub client: OAuthClientInfo,
    pub redirect_uri: String,
    #[schema(example = "localhost:33418")]
    pub redirect_host: String,
    pub scopes: Vec<OAuthScope>,
    /// Tunnels the user can restrict the grant to
    pub tunnels: Vec<OAuthTunnelChoice>,
    #[schema(value_type = Object)]
    pub user: serde_json::Value,
    /// `{required, methods}`: accounts with a passkey or an authenticator app confirm the approval
    #[schema(value_type = Object)]
    pub reauth: serde_json::Value,
    /// The user's active grants for this same app — this client, or the `telepy` CLI on the same computer (it registers
    /// anew on every sign-in); `replace` on the decision revokes them
    pub existing: Vec<OAuthExistingGrant>,
    /// The `telepy` CLI asking: `{host, signed_in, limit}` — at most `limit` CLI sign-ins are kept, the least recently
    /// used one is signed out when a new one exceeds it. null for any other app
    #[schema(value_type = Option<Object>)]
    pub cli: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct OAuthExistingGrant {
    pub id: i64,
    pub scopes: Vec<String>,
    /// The tunnels it is limited to; null = every tunnel
    pub tunnel_ids: Option<Vec<i64>>,
    #[schema(example = "2026-10-20T09:15:00.000000+08:00")]
    pub created_at: String,
    pub last_used_at: Option<String>,
}

/// Public preview of an authorization request, shown on the OAuth sign-in page before a login
#[derive(ToSchema)]
pub struct AuthorizePreview {
    pub client: OAuthClientInfo,
    #[schema(example = "localhost:33418")]
    pub redirect_host: String,
    pub scopes: Vec<OAuthScope>,
    /// Where "Cancel" sends the browser: the client's redirect URI with `error=access_denied`
    pub cancel_to: String,
}

#[derive(ToSchema)]
pub struct AuthorizeDecision {
    pub response_type: String,
    pub client_id: String,
    pub redirect_uri: Option<String>,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub scope: Option<String>,
    pub state: Option<String>,
    pub resource: Option<String>,
    /// false = deny (the client gets error=access_denied)
    pub approve: bool,
    /// Scopes the user kept; omitted = every requested scope except the opt-in ones (`tunnels:join`, `tunnels:share`, `tunnels:delete`)
    pub scopes: Option<Vec<String>>,
    /// The opt-in scopes the user ticked, named again: an opt-in scope is granted only when it is in both `scopes` and this list
    pub opt_in: Option<Vec<String>>,
    /// null = every tunnel the user can see; an array restricts the grant to those tunnels
    pub tunnel_ids: Option<Vec<i64>>,
    /// Required (when approving) for accounts with a second factor
    pub reauth: Option<MfaProof>,
    /// Revoke the user's earlier grants for this client once the new code is redeemed (default false)
    pub replace: Option<bool>,
}

#[derive(ToSchema)]
pub struct AuthorizeRedirect {
    #[schema(example = "http://localhost:33418/callback?code=…&state=…&iss=https%3A%2F%2Ftelepy.example.com")]
    pub redirect_to: String,
}

#[derive(ToSchema)]
pub struct TokenRequest {
    /// `authorization_code`, `refresh_token` or `urn:ietf:params:oauth:grant-type:device_code`
    #[schema(example = "authorization_code")]
    pub grant_type: String,
    pub code: Option<String>,
    /// The device grant: the `device_code` from the device authorization endpoint
    pub device_code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    /// Optional narrower scope (refresh_token grant)
    pub scope: Option<String>,
    pub resource: Option<String>,
}

#[derive(ToSchema)]
pub struct TokenResponse {
    /// JWT for `Authorization: Bearer` on /mcp (1 hour); not accepted by the REST API
    pub access_token: String,
    #[schema(example = "Bearer")]
    pub token_type: String,
    #[schema(example = 3600)]
    pub expires_in: i64,
    /// Replaced on every refresh (30 days). If the answer to a refresh is lost, ask again with the token you still have: it is taken until the new pair has been used
    #[schema(example = "tpr_…")]
    pub refresh_token: String,
    #[schema(example = "tunnels:read ssh:exec ssh:files")]
    pub scope: String,
}

#[derive(ToSchema)]
pub struct RevokeRequest {
    pub token: String,
    pub token_type_hint: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
}

#[derive(ToSchema)]
pub struct OAuthGrantTunnel {
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct OAuthGrant {
    pub id: i64,
    /// `cli` = a browser sign-in of the `telepy` CLI (`telepy login`; shown on the API page), `app` = an MCP app.
    /// Told apart by the registered name `telepy CLI (<host>)`, which is self-declared: labels only, no permissions
    #[schema(example = "app")]
    pub kind: String,
    /// The computer a CLI sign-in came from (may be empty); null for apps
    pub cli_host: Option<String>,
    /// Approved with a code (RFC 8628): `cli_host` is what that CLI called itself, checked by nobody
    pub device: bool,
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub scopes: Vec<String>,
    /// null = every tunnel
    pub tunnels: Option<Vec<OAuthGrantTunnel>>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    /// When the refresh token expires without further use
    pub expires_at: Option<String>,
    /// CLI sign-ins only: their REST requests in the API call log, summarised like a token's
    pub calls: Option<ApiCallSummary>,
}

#[derive(ToSchema)]
pub struct OAuthGrantClient {
    pub redirect_uris: Vec<String>,
    /// Hosts the app sends you back to (registration is open, so the name alone proves nothing)
    pub redirect_hosts: Vec<String>,
    pub logo_uri: Option<String>,
    /// Public client: no secret (PKCE for a redirect, nothing more for a code sign-in)
    pub public: bool,
    pub registered_at: String,
}

#[derive(ToSchema)]
pub struct OAuthGrantStats {
    pub calls: i64,
    pub failed: i64,
    pub last_call_at: Option<String>,
}

#[derive(ToSchema)]
pub struct OAuthGrantDetail {
    pub id: i64,
    /// As in the list: `cli` or `app`
    pub kind: String,
    pub cli_host: Option<String>,
    /// Approved with a code (RFC 8628)
    pub device: bool,
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub scopes: Vec<String>,
    /// null = every tunnel
    pub tunnels: Option<Vec<OAuthGrantTunnel>>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub expires_at: Option<String>,
    /// Who authorized it (admins can open other users' grants)
    pub user: AiUserRef,
    pub client: OAuthGrantClient,
    /// Open AI sessions of this app
    pub sessions: Vec<AiSession>,
    pub stats: OAuthGrantStats,
    /// The latest tool calls, newest first
    pub activity: Vec<AiActivity>,
}

// ---------------------------------------------------------------- sign in to the CLI with a code (RFC 8628)

#[derive(ToSchema)]
pub struct DeviceAuthorizationRequest {
    /// A device-only client (see the registration's `grant_types`)
    pub client_id: String,
    /// Space-delimited; empty = every scope except the opt-in ones
    pub scope: Option<String>,
    pub resource: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceAuthorizationResponse {
    /// Secret: the client polls the token endpoint with it
    pub device_code: String,
    /// What the person types on the web page
    #[schema(example = "BCDF-GHJK")]
    pub user_code: String,
    #[schema(example = "https://telepy.example.com/oauth/device")]
    pub verification_uri: String,
    #[schema(example = 600)]
    pub expires_in: u64,
    /// Seconds between polls
    #[schema(example = 5)]
    pub interval: u64,
}

#[derive(ToSchema)]
pub struct DeviceLookupRequest {
    /// Any case; spaces and dashes are ignored
    #[schema(example = "bcdf-ghjk")]
    pub user_code: String,
}

#[derive(ToSchema)]
#[schema(description = "Where an address is: `place` is the network and country when known")]
pub struct DeviceOrigin {
    pub ip: Option<String>,
    #[schema(example = "AS3462 Example Net, TW")]
    pub place: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceRequestInfo {
    pub requested_at: String,
    pub expires_at: String,
    /// Where the CLI asked from
    pub from: DeviceOrigin,
    /// Where this browser is
    pub you: DeviceOrigin,
    /// The CLI and this browser have the very same address; null when either is unknown
    pub same_address: Option<bool>,
}

#[derive(ToSchema)]
pub struct DeviceLookup {
    /// Send it back with the decision; a later lookup of the same code (by anyone) replaces it
    pub request_id: String,
    #[schema(example = "BCDF-GHJK")]
    pub user_code: String,
    pub client: OAuthClientInfo,
    /// `{host, signed_in, limit}`; the host is what the CLI calls its computer — unverified
    #[schema(value_type = Option<Object>)]
    pub cli: Option<serde_json::Value>,
    pub scopes: Vec<OAuthScope>,
    pub tunnels: Vec<OAuthTunnelChoice>,
    #[schema(value_type = Object)]
    pub user: serde_json::Value,
    #[schema(value_type = Object)]
    pub reauth: serde_json::Value,
    pub device: DeviceRequestInfo,
}

#[derive(ToSchema)]
pub struct DeviceDecision {
    pub request_id: String,
    pub user_code: String,
    pub approve: bool,
    /// Scopes the user kept; omitted = every requested scope except the opt-in ones
    pub scopes: Option<Vec<String>>,
    /// The opt-in scopes the user ticked, named again (`tunnels:join`, `tunnels:delete`; a sign-in with a code can't be given `tunnels:share`)
    pub opt_in: Option<Vec<String>>,
    /// null = every tunnel the user can see
    pub tunnel_ids: Option<Vec<i64>>,
    pub reauth: Option<MfaProof>,
}

#[derive(ToSchema)]
pub struct DeviceDecisionResult {
    #[schema(example = "approved")]
    pub status: String,
}
