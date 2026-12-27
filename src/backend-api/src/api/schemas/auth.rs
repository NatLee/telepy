//! 登入、註冊、個人資料，以及 whoami 的用戶端 IP 檢查、登入紀錄、網頁登入 session。
//! Sign-in, registration, profile, plus whoami's client IP check, sign-in history and web sessions.

use super::*;

// ---------------------------------------------------------------- auth

#[derive(ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(ToSchema)]
pub struct RefreshRequest {
    pub refresh: String,
}

/// `/api/auth/token/refresh`：新的 access token 和換發的 refresh token（舊的只在 60 秒寬限內還能用）。
/// A fresh access token and the rotated refresh token (the old one works for a 60-second grace only).
#[derive(ToSchema)]
pub struct RefreshResponse {
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(ToSchema)]
pub struct LogoutRequest {
    pub refresh: String,
}

#[derive(ToSchema)]
pub struct VerifyRequest {
    pub token: String,
}

#[derive(ToSchema)]
pub struct RegisterRequest {
    /// Letters, digits and . @ + - _ (at most 150)
    pub username: String,
    /// The password rules: at least 8 characters, not the name
    pub password: String,
    /// Optional; shown to the administrator who approves it
    pub email: Option<String>,
    /// Optional, up to 300 characters: why you need an account
    pub note: Option<String>,
}

#[derive(ToSchema)]
pub struct RegisterData {
    pub user: UserRef,
}

#[derive(ToSchema)]
pub struct RegisterResponse {
    pub status: String,
    pub data: RegisterData,
    pub details: String,
}

#[derive(ToSchema)]
pub struct GoogleLoginRequest {
    #[schema(example = "eyJhbGciOi…")]
    pub credential: String,
}

#[derive(ToSchema)]
pub struct SetupStatus {
    pub first_time_setup: bool,
}

/// 登入頁的樣子（公開）。/ How the sign-in pages look (public).
#[derive(ToSchema)]
pub struct SignInPage {
    /// The sign-in page: standard | discreet | tapi
    #[schema(example = "discreet")]
    pub style: String,
    /// The OAuth (app connection) sign-in page: standard | discreet | tapi
    #[schema(example = "standard")]
    pub oauth_style: String,
    /// The page `telepy login` (the CLI's browser sign-in) shows a signed-out browser: standard | discreet | tapi
    #[schema(example = "discreet")]
    pub cli_style: String,
    /// The approval (consent) page `/oauth/authorize`, and the page `telepy login` shows once signed in: standard | discreet | tapi
    #[schema(example = "standard")]
    pub consent_style: String,
    /// The discreet page's lines, one per line, typed in turn; blank = the built-in ones
    #[schema(example = "")]
    pub message: String,
    /// Google sign-in 的 client ID（SOCIAL_GOOGLE_CLIENT_ID → 網站設定 → 空字串）。/ Google's client ID in effect (env → site setting → empty)
    #[schema(example = "376808175534-example.apps.googleusercontent.com")]
    pub google_client_id: String,
    /// The web's host from PUBLIC_URL (null when PUBLIC_URL is unset)
    #[schema(example = "telepy.example.com")]
    pub web_host: Option<String>,
    /// The SSH host when set separately (null = the same as the web)
    #[schema(example = "telepy-ssh.example.com")]
    pub ssh_host: Option<String>,
    /// PUBLIC_URL in effect (null when unset)
    #[schema(example = "https://telepy.example.com")]
    pub public_url: Option<String>,
    /// 單一登入按鈕（啟用的 OIDC 身分提供者）。/ Single sign-on buttons (enabled OIDC providers)
    pub sso: Vec<SsoButton>,
}

/// 呼叫用的委派 token。/ The delegated token the call came with.
#[derive(ToSchema)]
pub struct ProfileCredential {
    /// api_token / machine_token / oauth_app
    pub kind: String,
    /// A tunnel token's tunnel and account: {tunnel_id, tunnel_name, account}; null otherwise
    pub machine: Option<serde_json::Value>,
    pub id: i64,
    pub name: String,
    pub scopes: Vec<String>,
    /// null = every tunnel
    pub tunnel_ids: Option<Vec<i64>>,
    /// API tokens only; null for a token that never expires (`never_expires`)
    pub expires_at: Option<String>,
    /// An API token made without an expiry
    pub never_expires: bool,
}

#[derive(ToSchema)]
pub struct UserProfile {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub is_staff: bool,
    pub is_superuser: bool,
    pub is_active: bool,
    #[schema(example = "2026-02-22T09:04:12.123456Z")]
    pub date_joined: String,
    pub last_login: Option<String>,
    #[schema(example = "zh-TW")]
    pub language: Option<String>,
    #[schema(example = "system")]
    pub theme: String,
    pub terminal_font_size: i64,
    /// UI display scale in percent (85–130).
    pub ui_scale: i64,
    /// Terminal font id (the frontend's list; default `hack`)
    #[schema(example = "hack")]
    pub terminal_font: String,
    /// Terminal colour-scheme id (a built-in from the frontend's list or a custom `custom-…`; default `telepy`)
    #[schema(example = "telepy")]
    pub terminal_scheme: String,
    /// How bold text is drawn: face (real bold face) | bright (brighter colour only) | both
    #[schema(example = "face")]
    pub terminal_bold: String,
    /// Programming ligatures in the web terminal (fonts that have them)
    pub terminal_ligatures: bool,
    /// Card or list view per page (`tunnels`, `key_groups`, …); pages missing here use their default
    #[schema(value_type = Object, example = json!({"tunnels": "list", "key_groups": "card"}))]
    pub view_modes: serde_json::Value,
    /// Remote desktop display preferences (scale, percent, resolution, width, height, hidpi, vnc_resize, quality,
    /// audio); null = never chosen on this account
    #[schema(value_type = Option<Object>, example = json!({"scale": "fit", "percent": 100, "resolution": "window", "width": 1920, "height": 1080, "hidpi": false, "vnc_resize": false, "quality": "auto", "audio": false}))]
    pub desktop_display: Option<serde_json::Value>,
    /// Tapi 的十字髮夾顏色（空 = 還沒找到 Tapi）。/ Tapi's clip colour (empty = not found yet).
    pub tapi_color: String,
    /// 「每天換一個」解鎖了沒。/ Whether "daily" is unlocked.
    pub tapi_daily: bool,
    /// Tapi 偶爾自己來串門子（網頁的探頭與節日；預設 true）。/ Tapi drops by now and then (the web's peeks and festivals; default true).
    pub tapi_visits: bool,
    /// A passkey or an authenticator app is set up
    pub mfa_enabled: bool,
    /// Second factors the administrator requires that this account has not set up yet (`totp`, `passkey`).
    /// While non-empty, every other REST route answers 403 `mfa_enrollment_required`.
    #[schema(example = json!(["totp"]))]
    pub mfa_missing: Vec<String>,
    /// The account has a password (Google, passkey and single sign-on accounts may not)
    pub has_password: bool,
    /// The account has no password and can't set one here: the provider that manages it. null = it has one, or may set one
    pub password_managed_by: Option<super::PasswordManagedBy>,
    /// Feature ids this person may use (all of them for administrators); the rest answer 403 `feature_disabled`.
    #[schema(example = json!(["tunnels.create", "terminal", "files"]))]
    pub features: Vec<String>,
    /// Set when the call came with a personal API token or an OAuth app token
    pub credential: Option<ProfileCredential>,
}

/// 來源 IP 判定鏈上的一段。/ One entry of the client-address chain.
#[derive(ToSchema)]
pub struct ClientIpHop {
    #[schema(example = "172.19.0.1")]
    pub ip: String,
    /// public / private / loopback / link_local / shared_nat / reserved
    pub scope: String,
    /// forwarded_for（X-Forwarded-For 的一段）/ peer（連進後端的 socket 對端）
    pub source: String,
    /// ignored（選中那段左邊，客戶端能塞的）/ client（選中）/ proxy（跳過的可信代理）
    pub role: String,
}

/// 帶位址的標頭（X-Real-IP、Forwarded、CF-Connecting-IP…）。/ A header that carries addresses.
#[derive(ToSchema)]
pub struct ClientIpHeader {
    #[schema(example = "x-real-ip")]
    pub name: String,
    pub value: String,
    pub addresses: Vec<ClientIpAddress>,
}

#[derive(ToSchema)]
pub struct ClientIpAddress {
    pub ip: String,
    pub scope: String,
}

#[derive(ToSchema)]
pub struct ClientIpSuggest {
    pub trusted_proxy_hops: Option<i64>,
    pub client_ip_header: Option<String>,
}

/// `GET /api/auth/client-ip-check`：Telepy 怎麼判定這個請求的來源 IP。/ How Telepy resolved this request's address.
#[derive(ToSchema)]
pub struct ClientIpCheck {
    #[schema(example = "198.51.100.7")]
    pub ip: Option<String>,
    pub scope: Option<String>,
    /// chain（X-Forwarded-For + socket 對端）/ header（`CLIENT_IP_HEADER`）/ cloudflare（`CF-Connecting-IP`）
    pub from: Option<String>,
    pub geo: Option<IpGeo>,
    /// `auto`（內部位址都算代理）/ `fixed`（`TRUSTED_PROXY_HOPS` 是數字）。/ `auto` or `fixed`.
    #[schema(example = "auto")]
    pub hops_mode: String,
    /// 固定層數；自動模式是 null。/ The fixed count; null in auto mode.
    pub trusted_proxy_hops: Option<i64>,
    /// 這個請求實際被當成代理跳過的段數。/ Entries skipped as proxies on this request.
    pub skipped_hops: i64,
    pub client_ip_header: Option<String>,
    /// 左（離瀏覽器近）到右（離 Telepy 近），最後一段是 socket 對端。/ Left (browser side) to right; the last one is the socket peer.
    pub chain: Vec<ClientIpHop>,
    pub headers: Vec<ClientIpHeader>,
    /// ok / hops_too_low / hops_too_high / use_header / header_private / all_private / unknown
    #[schema(example = "all_private")]
    pub verdict: String,
    pub suggest: ClientIpSuggest,
    /// 這個請求經過的代理比 `TRUSTED_PROXY_HOPS` 少。/ Fewer proxies than configured.
    pub short_chain: bool,
    /// 設了 `CLIENT_IP_HEADER` 但請求沒有它。/ The configured header was missing.
    pub header_absent: bool,
    /// 每個值由誰決定。/ Which layer decides each value.
    pub sources: ClientIpSources,
    pub cloudflare: ClientIpCloudflare,
    /// 提示碼：`cloudflare_masked`（有 CF-Connecting-IP 但看不到 Cloudflare 的位址：前面的代理換掉了它）。
    /// Hint codes: `cloudflare_masked` (the header is there but no Cloudflare address: a proxy in front replaced it).
    pub hints: Vec<String>,
}

/// `env` / `setting` / `default` per key.
#[derive(ToSchema)]
pub struct ClientIpSources {
    #[schema(example = "env")]
    pub client_ip_hops: String,
    pub client_ip_header: String,
    pub client_ip_cloudflare: String,
}

/// Cloudflare 那一段。/ How `CF-Connecting-IP` was judged.
#[derive(ToSchema)]
pub struct ClientIpCloudflare {
    /// auto / always / off
    #[schema(example = "auto")]
    pub mode: String,
    /// `CF-Connecting-IP` 的原文。/ The header as sent.
    pub header: Option<String>,
    /// 鏈上有 Cloudflare 的位址。/ A Cloudflare address is on the chain.
    pub edge_seen: bool,
    /// 位址取自 `CF-Connecting-IP`。/ The address came from `CF-Connecting-IP`.
    pub used: bool,
}

/// 登入紀錄旁的一台裝置。/ A device named next to a sign-in.
#[derive(ToSchema)]
pub struct SignInDevice {
    /// Tunnel id
    pub id: i64,
    #[schema(example = "office-pi")]
    pub name: String,
}

/// 一次登入嘗試（成功或失敗）。/ One sign-in attempt.
#[derive(ToSchema)]
pub struct SignInEvent {
    pub id: i64,
    #[schema(example = "2026-10-23T01:02:03.123456Z")]
    pub at: String,
    pub ok: bool,
    /// password / google / passkey
    #[schema(example = "password")]
    pub method: String,
    /// totp / recovery_code / passkey; null without a second step
    pub second_factor: Option<String>,
    /// 依 X-Forwarded-For（`TRUSTED_PROXY_HOPS`）或 `CLIENT_IP_HEADER` 判定。/ Resolved from the proxy chain.
    #[schema(example = "198.51.100.7")]
    pub ip: Option<String>,
    pub geo: Option<IpGeo>,
    /// 當時從同一個公網位址連著的裝置（最多 3 台，只列你看得到位址的）。/ Devices connected from the same public address at that time (at most 3, only ones whose address you may see).
    pub devices: Vec<SignInDevice>,
    pub user_agent: Option<String>,
    /// bad_password / inactive / mfa_failed / google_account_conflict
    pub reason: Option<String>,
}

/// 一個還有效的網頁登入（一個瀏覽器）。/ One live web sign-in (one browser).
#[derive(ToSchema)]
pub struct WebSession {
    pub id: i64,
    /// 最後一次續期 / 使用時的 IP。/ The IP of the last renewal or use.
    #[schema(example = "198.51.100.7")]
    pub ip: Option<String>,
    pub geo: Option<IpGeo>,
    pub user_agent: Option<String>,
    /// 「瀏覽器 · 作業系統」，認不出來為 null。/ "browser · OS", null when unrecognised.
    #[schema(example = "Chrome · macOS")]
    pub device: Option<String>,
    #[schema(example = "2026-10-23T01:02:03.123456Z")]
    pub created_at: String,
    /// 最後一次續期，或最多每 5 分鐘記一次的 REST 使用。/ Last renewal, or REST use recorded at most every 5 minutes.
    pub last_seen_at: String,
    /// 沒有再用的話何時登出（每次續期往後推）。/ When it ends without further use (slides on every renewal).
    pub expires_at: String,
    /// 就是發出這個請求的瀏覽器。/ The browser making this request.
    pub current: bool,
    /// password / google / passkey；升級前的登入為 null。/ First factor; null for sign-ins from before the upgrade.
    pub sign_in_method: Option<String>,
    /// totp / recovery_code / passkey
    pub mfa_method: Option<String>,
}

/// `GET /api/auth/sessions` 與管理員版本。/ The sessions list and the admin version.
#[derive(ToSchema)]
pub struct WebSessionList {
    pub sessions: Vec<WebSession>,
    /// 網站設定 `signin_lifetime`（秒）：多久沒用就要重新登入。/ Seconds of no use before a sign-in ends.
    pub signin_lifetime: i64,
    /// 網站設定 `signin_access_lifetime`（秒）：access token 多久換一次。/ Seconds between access-token renewals.
    pub access_lifetime: i64,
}

#[derive(ToSchema)]
#[schema(description = "Google sign-in error; `code` is one of google_invalid, google_expired, google_no_email, google_domain_not_allowed (with `domain`), registration_closed, google_account_conflict (with `username`), account_disabled, google_not_configured, google_client_mismatch, google_unreachable")]
pub struct GoogleLoginError {
    #[schema(example = "error")]
    pub status: String,
    /// English fallback text
    pub detail: String,
    #[schema(example = "google_domain_not_allowed")]
    pub code: String,
    pub domain: Option<String>,
    pub username: Option<String>,
}

/// 登入頁上的單一登入按鈕。/ A single sign-on button on the sign-in page.
#[derive(ToSchema)]
pub struct SsoButton {
    #[schema(example = "okta")]
    pub slug: String,
    #[schema(example = "Okta")]
    pub name: String,
}

/// 登出的回應。/ The logout answer.
#[derive(ToSchema)]
pub struct LogoutResponse {
    pub revoked: bool,
    /// 單一登入開的登入、且那個身分提供者設定成一併登出：瀏覽器要打開的網址。/ The provider's sign-out URL to open, if any.
    pub end_session_url: Option<String>,
}
