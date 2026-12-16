//! 使用者設定、終端機偏好與配色、殼層紀錄偏好，以及管理員的使用者管理。
//! User settings, terminal profile and schemes, shell history preference, and admin user management.

use super::*;

// ---------------------------------------------------------------- users / settings

#[derive(ToSchema)]
pub struct UserSettings {
    pub language: Option<String>,
    pub theme: String,
    pub terminal_font_size: i64,
    /// UI display scale in percent (85–130).
    pub ui_scale: i64,
    #[schema(example = "hack")]
    pub terminal_font: String,
    #[schema(example = "telepy")]
    pub terminal_scheme: String,
    /// face | bright | both
    #[schema(example = "face")]
    pub terminal_bold: String,
    pub terminal_ligatures: bool,
    /// Remote desktop clipboard direction this user picked: both | to_remote | off
    #[schema(example = "both")]
    pub desktop_clipboard: String,
    /// The site's ceiling for it (read-only; the narrower of the two applies)
    #[schema(example = "both")]
    pub desktop_clipboard_limit: String,
    /// Seconds a web terminal's shell is kept after its browser drops: 0 | 60 | 300 | 900 | 1800 | 3600 (0 = end at once)
    #[schema(example = 300)]
    pub terminal_detach_secs: i64,
    /// The site's ceiling for it (read-only; 0 = the feature is off)
    #[schema(example = 1800)]
    pub terminal_detach_max_secs: i64,
    /// Card or list view per page; pages missing here use their default
    #[schema(value_type = Object, example = json!({"tunnels": "list", "key_groups": "card"}))]
    pub view_modes: serde_json::Value,
    /// Remote desktop display preferences (scale, percent, resolution, width, height, hidpi, vnc_resize, quality,
    /// audio); null = never chosen on this account
    #[schema(value_type = Option<Object>, example = json!({"scale": "fit", "percent": 100, "resolution": "window", "width": 1920, "height": 1080, "hidpi": false, "vnc_resize": false, "quality": "auto", "audio": false}))]
    pub desktop_display: Option<serde_json::Value>,
    /// ~/.ssh/config 裡裝置別名的前綴（空 = 不加）。/ The device alias prefix in ~/.ssh/config (empty = none).
    #[schema(example = "work-")]
    pub ssh_alias_prefix: String,
    /// Tapi 的十字髮夾顏色（teal / sakura / lemon / grape / sky / cream / daily；空 = 還沒找到 Tapi）。
    /// Tapi's clip colour (teal / sakura / lemon / grape / sky / cream / daily; empty = Tapi not found yet).
    pub tapi_color: String,
    /// 「每天換一個」解鎖了沒。/ Whether "daily" is unlocked.
    pub tapi_daily: bool,
    /// Tapi 偶爾自己來串門子（網頁的探頭與節日；預設 true）。/ Tapi drops by now and then (the web's peeks and festivals; default true).
    pub tapi_visits: bool,
    /// keep = commands typed in Telepy's shells (web terminal, your agents' shells) go into the device's shell
    /// history as usual; skip = Telepy turns the history file off in each new shell (per-tunnel override:
    /// `/api/reverse/server/{id}/shell-history`)
    #[schema(example = "keep")]
    pub shell_history: String,
    /// Seconds a tunnel must stay offline before a push tells you (0 / 60 / 120 / 300 / 600 / 900 / 1800 / 3600; default 60)
    pub push_status_delay: i64,
    /// The site's longest wait (`notify_push_max_delay`); a longer choice is shortened to it
    pub push_status_delay_max: i64,
}

#[derive(ToSchema)]
pub struct UserSettingsPatch {
    #[schema(example = "auto")]
    pub language: Option<String>,
    #[schema(example = "dark")]
    pub theme: Option<String>,
    pub terminal_font_size: Option<i64>,
    #[schema(example = 100)]
    pub ui_scale: Option<i64>,
    /// 1-32 lowercase letters, digits or '-' (ids are defined by the frontend)
    #[schema(example = "jetbrains-mono")]
    pub terminal_font: Option<String>,
    #[schema(example = "solarized-dark")]
    pub terminal_scheme: Option<String>,
    /// face | bright | both
    #[schema(example = "bright")]
    pub terminal_bold: Option<String>,
    pub terminal_ligatures: Option<bool>,
    /// both | to_remote | off (capped by the site setting at connect time)
    #[schema(example = "to_remote")]
    pub desktop_clipboard: Option<String>,
    /// 0 | 60 | 300 | 900 | 1800 | 3600 (capped by the site setting and the tunnel's policy)
    #[schema(example = 300)]
    pub terminal_detach_secs: Option<i64>,
    /// Replaces the whole map: page id (lowercase letters, digits, `_`; up to 32) → `card` | `list`, at most 20
    #[schema(value_type = Option<Object>, example = json!({"tunnels": "list", "key_groups": "card"}))]
    pub view_modes: Option<serde_json::Value>,
    /// Replaces the whole object (missing fields = defaults; percent clamped to 25–400; anything else out of range is a
    /// field error); null clears it
    #[schema(value_type = Option<Object>)]
    pub desktop_display: Option<serde_json::Value>,
    /// 裝置別名前綴：英數字、`.`、`_`、`-`，最多 24 個，不以 `-` 開頭；空字串 = 不加。/ Device alias prefix; empty = none.
    pub ssh_alias_prefix: Option<String>,
    /// Tapi 的十字髮夾顏色；`daily` 要先解鎖（`tapi_daily`）；null / 空 = 回到沒解鎖。/ Tapi's clip colour; `daily` needs `tapi_daily`.
    pub tapi_color: Option<String>,
    /// 解鎖「每天換一個」（只能是 true）。/ Unlock "daily" (true only).
    pub tapi_daily: Option<bool>,
    /// 讓 Tapi 偶爾自己來串門子。/ Let Tapi drop by now and then.
    pub tapi_visits: Option<bool>,
    /// keep | skip
    #[schema(example = "skip")]
    pub shell_history: Option<String>,
    /// One of 0 / 60 / 120 / 300 / 600 / 900 / 1800 / 3600
    pub push_status_delay: Option<i64>,
}

/// The caller's shell history choice for one tunnel
#[derive(ToSchema)]
pub struct ShellHistoryPref {
    pub tunnel_id: i64,
    /// keep | skip; null = follow the personal default
    #[schema(example = "skip")]
    pub mode: Option<String>,
    /// The personal default (`shell_history` in /api/user/settings): keep | skip
    #[schema(example = "keep")]
    pub default: String,
    /// What new shells on this tunnel get: keep | skip
    #[schema(example = "skip")]
    pub effective: String,
    /// Which one decided: default | tunnel
    #[schema(example = "tunnel")]
    pub source: String,
}

/// PUT body
#[derive(ToSchema)]
pub struct ShellHistoryPrefPatch {
    /// keep | skip; null = follow my default
    #[schema(example = "skip")]
    pub mode: Option<String>,
}

/// The caller's terminal appearance override for one tunnel; a null field follows the personal default
#[derive(ToSchema)]
pub struct TerminalProfile {
    pub tunnel_id: i64,
    #[schema(example = "fira-code")]
    pub font: Option<String>,
    /// 10-24
    pub font_size: Option<i64>,
    #[schema(example = "nord")]
    pub scheme: Option<String>,
    /// face | bright | both
    pub bold: Option<String>,
    pub ligatures: Option<bool>,
}

/// PUT body: a missing or null field means "follow my default"; every field null removes the override
#[derive(ToSchema)]
pub struct TerminalProfilePatch {
    pub font: Option<String>,
    pub font_size: Option<i64>,
    pub scheme: Option<String>,
    /// face | bright | both
    pub bold: Option<String>,
    pub ligatures: Option<bool>,
}

/// The colours of a custom terminal scheme: every value is `#rrggbb`; `cursorAccent` and `selectionForeground` are optional
#[derive(ToSchema)]
pub struct TerminalSchemeColors {
    #[schema(example = "#f0f0f0")]
    pub foreground: String,
    #[schema(example = "#000000")]
    pub background: String,
    pub cursor: String,
    /// The glyph under the cursor (defaults to the background in the frontend)
    pub cursor_accent: Option<String>,
    pub selection_background: String,
    pub selection_foreground: Option<String>,
    pub black: String,
    pub red: String,
    pub green: String,
    pub yellow: String,
    pub blue: String,
    pub magenta: String,
    pub cyan: String,
    pub white: String,
    pub bright_black: String,
    pub bright_red: String,
    pub bright_green: String,
    pub bright_yellow: String,
    pub bright_blue: String,
    pub bright_magenta: String,
    pub bright_cyan: String,
    pub bright_white: String,
}

/// A custom terminal colour scheme (the caller's own; `id` is what `terminal_scheme` and per-tunnel overrides store)
#[derive(ToSchema)]
pub struct TerminalScheme {
    #[schema(example = "custom-1a2b3c4d")]
    pub id: String,
    #[schema(example = "Office dark")]
    pub name: String,
    pub colors: TerminalSchemeColors,
    pub created_at: String,
    pub updated_at: String,
}

/// POST body (keys of `colors` are camelCase: `selectionBackground`, `brightBlack`, …)
#[derive(ToSchema)]
pub struct TerminalSchemeBody {
    /// 1–40 characters
    pub name: String,
    pub colors: TerminalSchemeColors,
}

/// PATCH body: only the given fields change; `colors` replaces the whole set
#[derive(ToSchema)]
pub struct TerminalSchemePatch {
    pub name: Option<String>,
    pub colors: Option<TerminalSchemeColors>,
}

#[derive(ToSchema)]
pub struct ManagedUser {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub is_active: bool,
    pub is_superuser: bool,
    pub date_joined: String,
    pub last_login: Option<String>,
    pub language: Option<String>,
    pub mfa_enabled: bool,
    /// 這次更新停用了帳號時：切掉了什麼。/ Present when this update disabled the account: what was cut.
    pub disabled: Option<DisableImpact>,
}

/// 停用一個帳號切掉的東西（`GET …/disable-preview` = 預估；`POST /api/user/users/{id}` 停用時 = 實際）。
/// What disabling an account cuts (the preview's estimate, or what the update did).
#[derive(ToSchema)]
pub struct DisableImpact {
    /// 撤銷的網頁登入（瀏覽器）。/ Web sign-ins revoked.
    pub web_sessions: u64,
    /// 結束的進行中 session（含斷線保留中的終端機）。/ Live sessions ended, detached terminals included.
    pub live_sessions: u64,
    /// 關掉的 MCP agent session / 瀏覽器。/ MCP agent sessions / browsers closed.
    pub agent_sessions: u64,
    /// 暫停的個人 API token（重新啟用就恢復）。/ API tokens suspended (back on re-enable).
    pub api_tokens: u64,
    /// 暫停的已連接 app。/ Connected apps suspended.
    pub connected_apps: u64,
    /// Telepy 替他裝在裝置上的金鑰（移除；離線的裝置上線後才移除；手動加的不動）。/ Keys Telepy installed for them.
    pub device_keys: DisableDeviceKeys,
    /// 他在別人通道上建的通道 token（撤銷，重新啟用也不會回來）。/ Tunnel tokens they made on others' tunnels (revoked for good).
    pub machine_tokens: u64,
}

/// 停用帳號時從裝置移除的金鑰。/ The keys disabling an account removes from devices.
#[derive(ToSchema)]
pub struct DisableDeviceKeys {
    /// 有 Telepy 替他裝過金鑰的裝置數。/ Devices holding keys Telepy installed for them.
    pub devices: u64,
    /// （裝置, 帳號）組數。/ (device, login account) pairs.
    pub accounts: u64,
    /// 其中離線、上線後才移除的裝置數。/ Of those, devices offline now (cleaned when they reconnect).
    pub offline_devices: u64,
}

#[derive(ToSchema)]
pub struct ManagedUsers {
    pub users: Vec<ManagedUser>,
}

#[derive(ToSchema)]
pub struct ManagedUserUpdate {
    pub is_active: Option<bool>,
    pub is_superuser: Option<bool>,
    pub language: Option<String>,
}

#[derive(ToSchema)]
pub struct CreateUserRequest {
    #[schema(example = "alice")]
    pub username: String,
    /// Required with `sign_in: "google"` (their Google address)
    pub email: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    /// Make it an administrator (default false)
    pub is_superuser: Option<bool>,
    /// Role ids (feature permissions); a role's name works too (a string, matched whole and in any case — what
    /// `telepy admin users` sends)
    pub roles: Option<Vec<i64>>,
    /// Admin-kept group ids (tunnel sharing); a group's name works too, as with `roles`
    pub groups: Option<Vec<i64>>,
    /// link (default): a one-time setup link; google: linked on the first Google sign-in with `email`; temporary:
    /// `password`, replaced at the first sign-in
    #[schema(example = "link")]
    pub sign_in: Option<String>,
    /// With `sign_in: "temporary"`
    pub password: Option<String>,
    /// With `sign_in: "link"`: seconds, 3600–604800 (default 259200)
    pub expires_in: Option<i64>,
    pub reauth: Option<MfaProof>,
}

#[derive(ToSchema)]
pub struct CreatedUser {
    #[schema(value_type = Object)]
    pub user: ManagedUser,
    /// With `sign_in: "link"` (shown once)
    pub link: Option<PasswordLinkCreated>,
    /// With `sign_in: "google"`: `{email}`
    #[schema(value_type = Option<Object>)]
    pub google: Option<serde_json::Value>,
    /// With `sign_in: "temporary"`
    pub temporary: Option<bool>,
    /// With `sign_in: "temporary"`: until when that password signs in (7 days)
    pub temporary_expires_at: Option<String>,
}
