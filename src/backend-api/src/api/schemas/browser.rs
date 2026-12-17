//! 遠端瀏覽器面板（`api::remote_browser`）與瀏覽器自動化的 REST 形式（`api::browser`）。
//! The remote browser panel (`api::remote_browser`) and the REST form of browser automation (`api::browser`).

use super::*;

#[derive(ToSchema)]
pub struct RemoteBrowserStartRequest {
    /// Target username; omitted = the tunnel's default (or first allowed) username
    pub username: Option<String>,
    /// Optional id chosen by the caller (letters, digits, `-`, ≤ 64). With it, each start step is pushed to the caller as a `REMOTE-BROWSER-PROGRESS` notification `{tunnel_id, progress_id, step: proxy|browser, state: active|done|failed, attempt?, attempts?, secs?, reason?}`
    pub progress_id: Option<String>,
    /// Optional page to open first (http / https only; e.g. a LAN host's web page `http://192.168.1.10:8080/`). Chromium starts on a blank page and is sent there; 400 `bad_url` otherwise
    pub url: Option<String>,
}

#[derive(ToSchema)]
pub struct RemoteBrowserOpenRequest {
    /// http / https URL to open in a new tab of the session
    pub url: String,
}

#[derive(ToSchema)]
pub struct RemoteBrowserPort {
    pub port: u16,
    /// `seen` (the last scan saw a page) | `usual` (a port that usually serves one) | `maybe` (unknown) | `no` (not a web page)
    pub web: String,
    pub scheme: Option<String>,
    /// What the remote browser opens: always `localhost`, as the device sees it
    pub url: Option<String>,
    /// Page title or Server header from the last scan
    pub title: Option<String>,
    pub proto: Option<String>,
    pub loopback_only: bool,
    /// `scheme` is guessed from the port number (`usual` / `maybe`): nothing has connected to it yet
    pub guess: bool,
    /// Only with `?check=true`: `page` = a page answered (now `seen`, its real scheme), `silent` = none did (still a guess)
    pub check: Option<String>,
}

#[derive(ToSchema)]
pub struct RemoteBrowserPortCheck {
    pub port: u16,
    /// http | https; null = no page answered
    pub scheme: Option<String>,
    /// What the remote browser opens (`localhost`); null when no page answered
    pub url: Option<String>,
    /// The page's title, else its Server header
    pub title: Option<String>,
}

#[derive(ToSchema)]
pub struct RemoteBrowserPorts {
    pub tunnel_id: i64,
    pub username: String,
    /// false = no tool on the device could list its ports
    pub listed: bool,
    /// Whether a LAN scan has looked at the device itself (titles come from it)
    pub scanned: bool,
    pub ports: Vec<RemoteBrowserPort>,
}

#[derive(ToSchema)]
pub struct RemoteBrowserTab {
    pub url: String,
    /// DevTools target id of the new tab
    pub id: Option<String>,
}

#[derive(ToSchema)]
pub struct RemoteBrowserSession {
    pub session_id: String,
    #[schema(example = "/ws/remote-browser/<session_id>/")]
    pub ws_path: String,
    /// Clipboard direction in effect (the user's setting, capped by the site): both | to_remote | off
    pub clipboard: String,
    /// The site's limit (`remote_browser_max_resolution`) for the desktop's longer side; a larger resize request is
    /// scaled down keeping its shape, by the page and again by the relay
    pub max_resolution: i64,
}

#[derive(ToSchema)]
pub struct RemoteBrowserError {
    pub error: String,
    #[schema(example = "device_offline")]
    pub code: Option<String>,
}

// ---------------------------------------------------------------- browser automation (REST form of the MCP browser tools)

#[derive(ToSchema)]
pub struct ApiBrowserTunnel {
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct ApiBrowser {
    #[schema(example = "aib_3f2a…")]
    pub id: String,
    /// Same as `id` (the MCP tools' name for it)
    pub browser_id: String,
    pub tunnel: ApiBrowserTunnel,
    /// Device account the browser's SOCKS proxy logs in as
    pub username: String,
    pub created_at: String,
    pub last_used_at: String,
    /// End of the maximum lifetime (it closes earlier when idle)
    pub expires_at: String,
    pub idle_timeout_s: i64,
    pub max_lifetime_s: i64,
    pub actions: i64,
    /// Only on open with a url: the page that loaded
    pub page: Option<ApiBrowserPage>,
    /// Only on open with a url that did not load
    pub navigate_error: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiBrowserOpen {
    pub tunnel_id: i64,
    /// Device account; omit for the tunnel's default
    pub username: Option<String>,
    /// http / https (https:// is added when no scheme is given)
    #[schema(example = "http://192.168.1.1/")]
    pub url: Option<String>,
    pub idle_timeout_s: Option<i64>,
    pub max_lifetime_s: Option<i64>,
}

#[derive(ToSchema)]
pub struct ApiBrowserNavigate {
    #[schema(example = "http://192.168.1.1/status")]
    pub url: String,
}

#[derive(ToSchema)]
pub struct ApiBrowserPage {
    pub id: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    /// click: what was clicked
    pub clicked: Option<String>,
    /// type: how many characters were typed
    pub typed: Option<i64>,
}

#[derive(ToSchema)]
pub struct ApiBrowserLink {
    pub text: String,
    pub href: String,
}

#[derive(ToSchema)]
pub struct ApiBrowserText {
    pub id: String,
    pub title: String,
    pub url: String,
    pub text: String,
    /// The text was cut at 100,000 characters
    pub truncated: bool,
    pub links: Vec<ApiBrowserLink>,
}

#[derive(ToSchema)]
pub struct ApiBrowserClick {
    /// CSS selector
    pub selector: Option<String>,
    /// Or the visible text of a link, button or label
    pub text: Option<String>,
}

#[derive(ToSchema)]
pub struct ApiBrowserType {
    pub selector: String,
    pub text: String,
    pub press_enter: Option<bool>,
    /// Default true: the audit row only records the length
    pub sensitive: Option<bool>,
}
