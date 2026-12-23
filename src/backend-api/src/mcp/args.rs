//! MCP tool 的參數型別：每個 tool 收的 JSON 參數與欄位說明（客戶端看到的 input schema 由此產生），以及 `STEP_UP_REFUSAL`。
//! The MCP tools' parameter types (their doc comments become the input schemas clients see), and `STEP_UP_REFUSAL`.

use super::*;

// ---------------------------------------------------------------- tool parameters


/// 敏感隧道（要人確認身分）上 agent 不能開 session。/ Agents can't open sessions on step-up tunnels.
pub const STEP_UP_REFUSAL: &str = "This tunnel asks people to confirm it's them (step-up) before every session, which an AI agent can't do. Ask the user to run this in the Telepy web app, or to turn the setting off for this tunnel.";
/// 看裝置時斷了、沒有刪：接下來能做什麼。/ The tunnel was kept because the look at the device broke off: what can be done next.
pub const UNSEEN_NEXT: &str = " Try again. If it keeps failing, ask the person whether to delete the tunnel anyway, and only then set delete_when_unseen; the service would have to be removed on the device by hand.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TunnelArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LanScanArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// Device account used for the scan; omit for the tunnel's default
    pub username: Option<String>,
    /// Private CIDRs to scan (at most 1024 addresses), e.g. ["192.168.1.0/24"]; omit to scan the device's own networks
    pub subnets: Option<Vec<String>>,
    /// Ports to probe; omit for 22, 80, 443, 445, 3389, 5900, 8080, 8443, 21118, 53, 554, 631, 5000, 5001, 8006, 8123, 9000, 9090, 9100
    pub ports: Option<Vec<i64>>,
    /// Recognise web pages: one GET / per open web port (HTTPS ones also show their certificate), so lan_hosts can say what each machine is. Default true; the machines log it as a visit from the device
    pub identify: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteTunnelArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// The tunnel's exact name, given again as the confirmation. Ask the person first: a deleted tunnel does not come back
    pub confirm_name: String,
    /// Also remove what runs the tunnel on the device (default true; needs the device online)
    pub remove_service: Option<bool>,
    /// Also take the keys Telepy installed off the device (default true; needs the device online)
    pub remove_device_keys: Option<bool>,
    /// Delete the tunnel although the look at its device broke off, so its service may stay there (default false: the
    /// tunnel is kept and the answer says so; try again first, and ask the person before setting this)
    pub delete_when_unseen: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LanWakeArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// The host's id, address or label (from lan_hosts); it needs a known MAC address
    pub host: String,
    /// Device account to run the command as; omit for the tunnel's default
    pub username: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LanFilesArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// The host's id, address or label (from lan_hosts)
    pub host: String,
    /// "list" (a folder), "read" (part of a file) or "write" (replace or append to a file)
    pub action: String,
    /// Path on the LAN host; `~` (the default for list) is its home folder, `~/x` is relative to it
    pub path: Option<String>,
    /// write: the content, as text or base64 depending on `encoding`
    pub content: Option<String>,
    /// write: "utf-8" (default) or "base64"
    pub encoding: Option<String>,
    /// write: append instead of replacing the file (default false)
    pub append: Option<bool>,
    /// read: byte offset to start at (default 0)
    pub offset: Option<u64>,
    /// read: maximum bytes to return (default 65536, max 1048576)
    pub max_bytes: Option<usize>,
    /// The account on the LAN host; omit for the host's saved login
    pub login: Option<String>,
    /// The device account the hop goes through; omit for the tunnel's default
    pub username: Option<String>,
    /// A saved ssh login of the user's for this host (its id), instead of Telepy's key
    pub credential_id: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LanOsArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// The host's id, address or label (from lan_hosts); private IPv4 only
    pub host: String,
    /// Device account the ping / nmap run as; omit for the tunnel's default
    pub username: Option<String>,
    /// Ask this port's SMB server for its NTLM info; omit for 445 when the last scan saw it open
    pub smb_port: Option<u16>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LanCheckArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// The host's id, address or label (from lan_hosts)
    pub host: String,
    /// Ports to probe; omit for the ports it had open plus the default ones
    pub ports: Option<Vec<i64>>,
    /// Device account used for the check; omit for the tunnel's default
    pub username: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// Target username on the device; must be one of the tunnel's usernames. Omit to use the tunnel's default.
    pub username: Option<String>,
    /// Close after this many seconds without a command (can only be shorter than the site limit)
    pub idle_timeout_s: Option<u64>,
    /// Close after this many seconds in any case (can only be shorter than the site limit)
    pub max_lifetime_s: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionArgs {
    /// session_id returned by ssh_session_open
    pub session_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecArgs {
    /// session_id returned by ssh_session_open
    pub session_id: String,
    /// Shell command line to run (no TTY; runs in the user's login shell on the device)
    pub command: String,
    /// Seconds before the command is killed (default 60, max 600)
    pub timeout_s: Option<u64>,
    /// Bytes kept per output stream (default 65536, max 1048576); the start and the end are kept
    pub max_output_bytes: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListArgs {
    /// session_id returned by ssh_session_open
    pub session_id: String,
    /// Directory; `~` (default) is the home directory, `~/x` is relative to it
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadArgs {
    /// session_id returned by ssh_session_open
    pub session_id: String,
    /// File path (`~/x` is relative to the home directory)
    pub path: String,
    /// Byte offset to start reading at (default 0)
    pub offset: Option<u64>,
    /// Maximum bytes to return (default 65536, max 1048576)
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteArgs {
    /// session_id returned by ssh_session_open
    pub session_id: String,
    /// File path (`~/x` is relative to the home directory); parent directories must exist
    pub path: String,
    /// File content, as text or base64 depending on `encoding`
    pub content: String,
    /// "utf-8" (default) or "base64"
    pub encoding: Option<String>,
    /// Append instead of replacing the file (default false)
    pub append: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShellOpenArgs {
    /// session_id returned by ssh_session_open
    pub session_id: String,
    /// Terminal width in columns (default 120, 20–500)
    pub cols: Option<u32>,
    /// Terminal height in rows (default 40, 5–200)
    pub rows: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShellSendArgs {
    /// shell_id returned by shell_open
    pub shell_id: String,
    /// Keystrokes to send, as text; control characters are allowed (e.g. "\u0003" = Ctrl+C, "\u001b" = Esc, "\r" = Enter)
    pub input: String,
    /// Press Enter after the input (default false)
    pub press_enter: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShellReadArgs {
    /// shell_id returned by shell_open
    pub shell_id: String,
    /// Wait up to this many milliseconds for new output when there is none yet (default 1500, max 10000)
    pub timeout_ms: Option<u64>,
    /// Bytes of output returned at most (default 65536, max 1048576); `more` tells whether more is waiting
    pub max_bytes: Option<usize>,
    /// Include the current screen as text (default true)
    pub screen: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShellResizeArgs {
    /// shell_id returned by shell_open
    pub shell_id: String,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShellArgs {
    /// shell_id returned by shell_open
    pub shell_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserOpenArgs {
    /// Tunnel id from list_tunnels; the browser reaches the web (and the device's LAN / localhost) through this device
    pub tunnel_id: i64,
    /// Device account used for the connection; omit for the tunnel's default
    pub username: Option<String>,
    /// Page to open first (http or https)
    pub url: Option<String>,
    /// Close after this many seconds without an action (can only be shorter than the site limit)
    pub idle_timeout_s: Option<u64>,
    /// Close after this many seconds in any case (can only be shorter than the site limit)
    pub max_lifetime_s: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserPortsArgs {
    /// Tunnel id from list_tunnels
    pub tunnel_id: i64,
    /// Device account to ask as; omit for the tunnel's default
    pub username: Option<String>,
    /// Connect to each port whose http / https is only guessed from its number and report what answered (default true; false = nothing is probed)
    pub check: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserArgs {
    /// browser_id returned by browser_open
    pub browser_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserNavigateArgs {
    /// browser_id returned by browser_open
    pub browser_id: String,
    /// http or https URL (https:// is added when no scheme is given)
    pub url: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserReadArgs {
    /// browser_id returned by browser_open
    pub browser_id: String,
    /// CSS selector to read only part of the page; omit for the whole page
    pub selector: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserClickArgs {
    /// browser_id returned by browser_open
    pub browser_id: String,
    /// CSS selector of the element to click
    pub selector: Option<String>,
    /// Or: visible text of a link, button or label to click
    pub text: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BrowserTypeArgs {
    /// browser_id returned by browser_open
    pub browser_id: String,
    /// CSS selector of the field to type into
    pub selector: String,
    /// Text to type (appended to what the field already holds)
    pub text: String,
    /// Press Enter afterwards, e.g. to submit a form (default false)
    pub press_enter: Option<bool>,
    /// The text is sensitive (default true): only its length is kept in Telepy's audit log. Pass false to log it
    pub sensitive: Option<bool>,
}
