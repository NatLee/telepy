//! 遠端桌面（RDP / VNC over guacd）與瀏覽器裡的 RustDesk。
//! Remote desktop (RDP / VNC over guacd) and RustDesk in the browser.

use super::*;

// ---------------------------------------------------------------- Remote desktop (RDP / VNC over guacd)

#[derive(ToSchema)]
pub struct DesktopStartRequest {
    /// `rdp` or `vnc`
    #[schema(example = "rdp")]
    pub protocol: String,
    /// Device account for the SSH hop; omitted = the tunnel's default (or only) allowed username
    pub username: Option<String>,
    /// A LAN host of this tunnel (see `/lan/hosts`); omitted = the device itself
    pub lan_host_id: Option<i64>,
    /// Desktop port on the target; default 3389 (RDP) / 5900 (VNC)
    pub port: Option<u16>,
    /// Desktop login (the RDP user, or the VNC username where the server uses one); memory only
    pub login: Option<String>,
    /// Desktop password; memory only, dropped after the guacd handshake
    pub password: Option<String>,
    /// Quality preset: auto (default) | speed (16-bit colour, more compression) | sharp (24-bit, lossless only)
    pub quality: Option<String>,
    /// RDP domain
    pub domain: Option<String>,
    /// Use a saved login from the credential vault instead of login / password / domain
    pub credential_id: Option<i64>,
    /// Clipboard direction: both | to_remote | off; omitted = the user's `desktop_clipboard` setting. Capped by the
    /// site setting `desktop_clipboard`
    #[schema(example = "to_remote")]
    pub clipboard: Option<String>,
    /// Play the remote's sound (RDP only; ignored for VNC). Default false: audio costs bandwidth
    pub audio: Option<bool>,
    /// Let the remote resolution follow the browser's frame (the browser sends `size`, clamped to
    /// `desktop_max_resolution`). Omitted = true for RDP (resize-method display-update), false for VNC (only
    /// servers with SetDesktopSize, e.g. TigerVNC / KasmVNC virtual desktops, follow; otherwise `disable-display-resize`)
    pub resize: Option<bool>,
}

#[derive(ToSchema)]
pub struct DesktopTarget {
    /// As seen from the device: `127.0.0.1` for the device itself
    pub host: String,
    pub port: u16,
    pub label: String,
    pub lan_host_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct DesktopSession {
    pub session_id: String,
    #[schema(example = "/ws/desktop/<session_id>/")]
    pub ws_path: String,
    /// One-time ticket, passed as `?ticket=` when opening ws_path (subprotocol `guacamole`)
    pub ticket: String,
    /// Seconds the ticket stays valid
    pub expires_in: u64,
    pub protocol: String,
    /// Clipboard direction in effect (the request or the user's setting, capped by the site): both | to_remote | off
    pub clipboard: String,
    /// The site's ceiling (`desktop_clipboard`), so the page can say when it narrowed the choice
    pub clipboard_limit: String,
    /// Quality preset in effect: auto | speed | sharp
    pub quality: String,
    /// Remote sound in effect (RDP only; offered to guacd as audio/L8 + audio/L16, otherwise `disable-audio`)
    pub audio: bool,
    /// Whether the remote resolution follows the browser's frame (see the request's `resize`)
    pub resize: bool,
    /// The site's ceiling (`desktop_max_resolution`) for the longer side; larger sizes are scaled down keeping the shape
    pub max_resolution: i64,
    pub target: DesktopTarget,
    /// The device account used for the hop
    pub username: String,
    /// RDP only: what the pre-flight saw — the server's security layer, or the negotiation failure it answered with
    pub rdp: Option<DesktopRdp>,
}

#[derive(ToSchema)]
pub struct DesktopRdp {
    /// The security layer the server picked: rdp | tls | nla | nla_ex | rdstls | other
    #[schema(example = "nla_ex")]
    pub security: String,
    /// The RDP_NEG_FAILURE the server answered, e.g. ssl_not_allowed_by_server; null when it picked a layer
    pub failure: Option<String>,
}

#[derive(ToSchema)]
pub struct DesktopScreen {
    /// Monitor name as the device reports it (`eDP-1`, `Color LCD`, `DISPLAY1`)
    pub name: String,
    /// Position in the device's combined framebuffer; null when the OS does not report it (macOS)
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(ToSchema)]
pub struct RustDeskStartRequest {
    /// Device account for the SSH hop; omitted = the tunnel's default (or only) allowed username
    pub username: Option<String>,
    /// A LAN host of this tunnel; omitted = the device itself
    pub lan_host_id: Option<i64>,
    /// RustDesk's Direct IP Access port on the target; default 21118
    pub port: Option<u16>,
    /// A saved login of yours (protocol `rustdesk`, same tunnel and LAN host): its password comes back in `password`
    pub credential_id: Option<i64>,
    /// Clipboard direction: both | to_remote | off; omitted = the user's setting; capped by the site
    pub clipboard: Option<String>,
}

/// An in-browser RustDesk session. The browser's RustDesk core connects to `ws_path` twice with `?ticket=`:
/// first as its ID server (it sends a punch-hole request and gets a relay response), then as its relay (it
/// sends a relay request and the socket becomes the peer stream, bridged to the device's Direct IP port).
/// The RustDesk password is handled by the core in the browser and never sent to Telepy.
#[derive(ToSchema)]
pub struct RustDeskSession {
    pub session_id: String,
    #[schema(example = "/ws/rustdesk/<session_id>/")]
    pub ws_path: String,
    /// One-time-per-role ticket, passed as `?ticket=`
    pub ticket: String,
    /// Seconds the ticket stays valid
    pub expires_in: u64,
    pub target: DesktopTarget,
    /// The device account used for the hop
    pub username: String,
    /// Only with `credential_id`: the saved RustDesk password, unsealed for this start and handed to the browser's core
    /// for the hash challenge (the backend cannot answer it itself). Never logged.
    pub password: Option<String>,
    /// Clipboard direction the browser's core applies (Telepy cannot read the RustDesk stream): both | to_remote | off
    pub clipboard: String,
    /// The site's ceiling (`desktop_clipboard`)
    pub clipboard_limit: String,
    /// The site allows file transfer (`desktop_file_transfer`): the page shows the Files panel
    pub file_transfer: bool,
}

/// A file-transfer child of a connected in-browser RustDesk session (RustDesk transfers files on a second
/// connection that logs in for file transfer). Same target and device account; the relay admits only a
/// file-transfer login on it. It ends with its screen session and takes no desktop slot.
#[derive(ToSchema)]
pub struct RustDeskFilesSession {
    pub session_id: String,
    /// The screen session it belongs to
    pub parent: String,
    #[schema(example = "/ws/rustdesk/<session_id>/")]
    pub ws_path: String,
    pub ticket: String,
    pub expires_in: u64,
    pub target: DesktopTarget,
    pub username: String,
}

/// A port on the target answered a TCP connection opened from the device (the same path a desktop session
/// takes). Used for desktops Telepy forwards instead of rendering, such as RustDesk's Direct IP port.
#[derive(ToSchema)]
pub struct DesktopProbe {
    pub reachable: bool,
    pub target: DesktopTarget,
    /// The device account the channel was opened as
    pub username: String,
}

/// The device's monitor layout, asked over SSH (`xrandr`, `system_profiler`, PowerShell). Used by the
/// VNC viewer to show one screen of a multi-monitor desktop.
#[derive(ToSchema)]
pub struct DesktopScreens {
    /// darwin | linux | windows | unknown
    pub os: String,
    /// xrandr | system_profiler | powershell; null when nothing answered
    pub source: Option<String>,
    pub screens: Vec<DesktopScreen>,
    /// The device account the commands ran as
    pub username: String,
}

#[derive(ToSchema)]
pub struct DesktopError {
    pub error: String,
    #[schema(example = "device_offline")]
    pub code: String,
    /// rdp_not_rdp: what answered instead — ssh | http | text | binary
    pub seen: Option<String>,
    /// rdp_*: the target is the device itself and the device is WSL inside Windows
    pub wsl: Option<bool>,
}
