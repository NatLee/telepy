//! SiteSettings 單一列（pk=1）。/ The SiteSettings singleton row.

use sqlx::FromRow;

use super::Db;

/// 以「天」計的站台設定最多幾天（十年，跟 `api_token_max_days` 一樣）。超過的日期會越過 9999 年，資料庫裡用字串比的時間就錯了。
/// The most days a day-count site setting takes (ten years, as `api_token_max_days`). Further dates pass the year
/// 9999, where the times the database compares as text go wrong.
pub const MAX_DAYS: i64 = 3650;

#[derive(Debug, Clone, FromRow)]
pub struct SiteSettings {
    pub id: i64,
    pub allow_registration: bool,
    /// 自己註冊的帳號先等管理員核准（開放註冊時）。/ Self-registered accounts wait for an administrator (when open).
    pub registration_approval: bool,
    pub valid_register_domains: String,
    pub remote_browser_session_idle_timeout: i64,
    pub remote_browser_max_sessions: i64,
    pub remote_browser_geometry: String,
    pub remote_browser_ssh_timeout: i64,
    pub remote_browser_ssh_attempts: i64,
    pub remote_browser_kasm_create_timeout: i64,
    pub remote_browser_homepage: String,
    pub remote_browser_max_resolution: i64,
    pub remote_browser_language: String,
    pub ai_session_idle_timeout: i64,
    pub ai_session_max_lifetime: i64,
    pub ai_max_sessions_per_user: i64,
    pub lan_scan_enabled: bool,
    pub device_ip_lookup_url: String,
    /// 不給通道用的名稱（`crate::tunnel_names_refused`）。/ Names no tunnel is given.
    pub tunnel_names_refused: String,
    /// 區網掃描辨識網頁時帶的 User-Agent；空白 = 一般瀏覽器的（`lan::fingerprint::DEFAULT_USER_AGENT`）。
    /// The User-Agent of the LAN scan's identify request; blank = an ordinary browser's.
    pub lan_scan_user_agent: String,
    /// 裝置載體（telepy-carrier）每天檢查新版、自動換掉舊的。/ Keep the cached device carriers current every day.
    pub carrier_auto_update: bool,
    /// 也把新的載體送到已經裝好的裝置上（伺服器能登入那台、它在線上時）。/ Also hand the new carrier to devices that
    /// already have one (when the server can log in and the device is online).
    pub carrier_device_update: bool,
    /// 裝置載體走網頁 port 時帶的 User-Agent；空白 = 載體自己的預設（一般的桌面 Chrome）。新裝或切換的裝置才會用到。
    /// The User-Agent device carriers send on the web port; blank = the carrier's own default (an ordinary desktop
    /// Chrome). Reaches devices set up or switched after the change.
    pub carrier_user_agent: String,
    /// 裝置代理的總開關（預設關）。/ The device proxy's switch (off by default).
    pub proxy_enabled: bool,
    /// 一個憑證經一條通道同時最多幾條代理連線。/ Proxy connections one credential may hold at once through one tunnel.
    pub proxy_max_connections: i64,
    /// 一個憑證同時最多經幾條通道代理（代理 session 數）。/ Tunnels one credential may proxy through at once (proxy sessions).
    pub proxy_max_sessions: i64,
    /// GeoIP（DB-IP Lite）與網卡廠商表（IEEE OUI）每月自動更新。/ Keep the GeoIP and NIC vendor data current every month.
    pub datasets_auto_update: bool,
    /// 一般使用者能不能設自己的 webhook。/ Whether everyone may set up personal webhooks.
    pub notify_user_webhooks: bool,
    /// 個人 webhook 能不能連到內網位址（全站 webhook 一律可以）。/ Personal webhooks may target private addresses.
    pub notify_private_targets: bool,
    /// 每個人最多幾個個人 webhook。/ Personal webhooks per user.
    pub notify_max_webhooks: i64,
    /// 0 = 不限；寫入時最多 [`MAX_DAYS`]。/ 0 = no limit; at most [`MAX_DAYS`] when written.
    pub user_key_max_days: i64,
    /// API token 最長效期（天，0 = 不限，也可以不到期）。/ Longest an API token may be valid, in days (0 = no limit, "never" allowed).
    pub api_token_max_days: i64,
    /// 個人 API token 可以選「不會到期」嗎（`api_token_max_days` > 0 時一律不行）。/ Whether a personal API token may never expire (never while `api_token_max_days` is above 0).
    pub api_token_allow_never: bool,
    /// 通道 token 可以選「不會到期」嗎（`api_token_max_days` > 0 時一律不行）。/ Whether a tunnel token may never expire.
    pub machine_token_allow_never: bool,
    /// API 呼叫紀錄：每個憑證（一把 token / 一個登入）留幾列明細。/ The API call log: detail rows kept per credential (a token or a sign-in).
    pub api_call_rows_per_credential: i64,
    /// API 呼叫紀錄：全站最多幾列明細（最後防線；實際用的不會低於每個憑證的上限，見 `api_call_caps`）。
    /// The API call log: detail rows site-wide at most (the backstop; never used below the per-credential cap, see `api_call_caps`).
    pub api_call_rows_total: i64,
    /// API 呼叫紀錄：每小時統計留幾天。/ The API call log: days the hourly counts are kept.
    pub api_call_hourly_days: i64,
    pub desktop_enabled: bool,
    pub desktop_max_sessions: i64,
    pub desktop_session_idle_timeout: i64,
    pub desktop_clipboard: String,
    pub desktop_max_resolution: i64,
    /// 網頁內 RustDesk 可以傳檔案。/ In-browser RustDesk may transfer files.
    pub desktop_file_transfer: bool,
    pub mfa_require_totp: bool,
    pub mfa_require_passkey: bool,
    /// 0 = 一直留；寫入時最多 [`MAX_DAYS`]。/ 0 = keep them; at most [`MAX_DAYS`] when written.
    pub recording_retention_days: i64,
    pub command_approval_timeout: i64,
    pub signin_lifetime: i64,
    pub signin_access_lifetime: i64,
    /// 同一個帳號名稱從同一個 IP 打錯幾次密碼就鎖住（0 = 不限）。/ Wrong passwords per (account name, IP) before a lockout (0 = no cap).
    pub signin_max_failures: i64,
    /// 鎖幾分鐘。/ How long the lockout lasts, in minutes.
    pub signin_lockout_minutes: i64,
    /// 網頁終端機斷線後 shell 最多留幾秒（0 = 功能關閉）。/ The longest a detached web terminal shell is kept (0 = off).
    pub terminal_detach_max_secs: i64,
    /// 一般登入頁：standard | discreet。/ The sign-in page: standard | discreet.
    pub signin_page_style: String,
    /// MCP 應用程式的 OAuth 登入頁：standard | discreet。/ The OAuth (app connection) sign-in page.
    pub signin_oauth_style: String,
    /// 低調登入頁上的一句話（空白 = 內建的句子）。/ The discreet page's line (blank = the built-in ones).
    pub signin_page_message: String,
    /// `telepy login` 的瀏覽器登入頁：standard | discreet。/ The page `telepy login` opens: standard | discreet.
    pub signin_cli_style: String,
    /// 授權（同意）頁與 `telepy login` 的完成頁：standard | discreet。/ The approval page and the CLI's done page.
    pub signin_consent_style: String,
    /// `telepy login` 可以用一組代碼在別的裝置核可（RFC 8628 device flow；預設關，代碼可以被拿去騙人）。
    /// `telepy login` may be approved on another device with a code (RFC 8628; off by default: a code can be phished).
    pub signin_device_code: bool,
    // --- 伺服器設定（環境變數有設時以環境變數為準，見 `server_settings`）/ Server settings (a set env var wins) ---
    /// `auto` 或 0–10（TRUSTED_PROXY_HOPS）。/ `auto` or 0–10.
    pub client_ip_hops: String,
    /// 指定的來源 IP 標頭（CLIENT_IP_HEADER），空白 = 不用。/ Trusted client-IP header; blank = none.
    pub client_ip_header: String,
    /// `auto` / `always` / `off`：怎麼看 Cloudflare 的 `CF-Connecting-IP`。/ How `CF-Connecting-IP` is used.
    pub client_ip_cloudflare: String,
    pub server_device_probe: bool,
    pub server_gateway_proxy_protocol_from: String,
    pub server_log_level: String,
    pub server_openapi_enabled: bool,
    pub server_google_client_id: String,
    pub server_public_url: String,
    /// 裝置與筆電的 SSH 連的名稱；空 = 跟網頁同一個。/ The SSH host; blank = the web host.
    pub server_ssh_host: String,
    /// 裝置代理的標準代理位址（空 = 沒有）。/ The device proxy's standard proxy address (empty = none).
    pub server_proxy_url: String,
    /// 裝成 app 時的名稱怎麼來：telepy / domain / custom（見 `app_manifest`）。/ Where the installed app's name comes from.
    pub app_name_mode: String,
    /// `app_name_mode = custom` 時的名稱。/ The name when `app_name_mode` is custom.
    pub app_name: String,
    /// 推播通知（Web Push）整站開關。/ Push notifications (Web Push), site-wide.
    pub notify_push: bool,
    /// 每個人「離線多久才推」最多能選多久（秒）。/ The longest offline wait anyone may pick (seconds).
    pub notify_push_max_delay: i64,
    /// 每人每小時最多幾則上線 / 離線推播。/ Status pushes per person per hour.
    pub notify_push_per_hour: i64,
}

/// 欄位順序 = serializer 的 fields 順序（決定 values/meta 的輸出順序）。
pub const FIELDS: &[&str] = &[
    "allow_registration",
    "registration_approval",
    "valid_register_domains",
    "remote_browser_session_idle_timeout",
    "remote_browser_max_sessions",
    "remote_browser_geometry",
    "remote_browser_max_resolution",
    "remote_browser_ssh_timeout",
    "remote_browser_ssh_attempts",
    "remote_browser_kasm_create_timeout",
    "remote_browser_homepage",
    "remote_browser_language",
    "ai_session_idle_timeout",
    "ai_session_max_lifetime",
    "ai_max_sessions_per_user",
    "lan_scan_enabled",
    "device_ip_lookup_url",
    "tunnel_names_refused",
    "lan_scan_user_agent",
    "carrier_auto_update",
    "carrier_device_update",
    "carrier_user_agent",
    "proxy_enabled",
    "proxy_max_connections",
    "proxy_max_sessions",
    "datasets_auto_update",
    "notify_user_webhooks",
    "notify_private_targets",
    "notify_max_webhooks",
    "user_key_max_days",
    "api_token_max_days",
    "api_token_allow_never",
    "machine_token_allow_never",
    "api_call_rows_per_credential",
    "api_call_rows_total",
    "api_call_hourly_days",
    "desktop_enabled",
    "desktop_max_sessions",
    "desktop_session_idle_timeout",
    "desktop_clipboard",
    "desktop_max_resolution",
    "desktop_file_transfer",
    "mfa_require_totp",
    "mfa_require_passkey",
    "recording_retention_days",
    "command_approval_timeout",
    "signin_lifetime",
    "signin_access_lifetime",
    "signin_max_failures",
    "signin_lockout_minutes",
    "terminal_detach_max_secs",
    "signin_page_style",
    "signin_oauth_style",
    "signin_cli_style",
    "signin_consent_style",
    "signin_page_message",
    "signin_device_code",
    "client_ip_hops",
    "client_ip_header",
    "client_ip_cloudflare",
    "server_device_probe",
    "server_gateway_proxy_protocol_from",
    "server_log_level",
    "server_openapi_enabled",
    "server_google_client_id",
    "server_public_url",
    "server_ssh_host",
    "server_proxy_url",
    "app_name_mode",
    "app_name",
    "notify_push",
    "notify_push_max_delay",
    "notify_push_per_hour",
];

const COLS: &str = "id, allow_registration, registration_approval, valid_register_domains, remote_browser_session_idle_timeout, \
    remote_browser_max_sessions, remote_browser_geometry, remote_browser_ssh_timeout, remote_browser_ssh_attempts, \
    remote_browser_kasm_create_timeout, remote_browser_homepage, remote_browser_language, remote_browser_max_resolution, ai_session_idle_timeout, \
    ai_session_max_lifetime, ai_max_sessions_per_user, lan_scan_enabled, device_ip_lookup_url, tunnel_names_refused, lan_scan_user_agent, carrier_auto_update, carrier_device_update, carrier_user_agent, proxy_enabled, proxy_max_connections, proxy_max_sessions, datasets_auto_update, notify_user_webhooks, notify_private_targets, notify_max_webhooks, user_key_max_days, api_token_max_days, api_token_allow_never, machine_token_allow_never, api_call_rows_per_credential, api_call_rows_total, api_call_hourly_days, \
    desktop_enabled, desktop_max_sessions, desktop_session_idle_timeout, desktop_clipboard, desktop_max_resolution, desktop_file_transfer, mfa_require_totp, mfa_require_passkey, recording_retention_days, command_approval_timeout, signin_lifetime, signin_access_lifetime, signin_max_failures, signin_lockout_minutes, terminal_detach_max_secs, \
    signin_page_style, signin_oauth_style, signin_page_message, signin_cli_style, signin_consent_style, signin_device_code, \
    client_ip_hops, client_ip_header, client_ip_cloudflare, server_device_probe, \
    server_gateway_proxy_protocol_from, server_log_level, server_openapi_enabled, server_google_client_id, server_public_url, server_ssh_host, server_proxy_url, \
    app_name_mode, app_name, notify_push, notify_push_max_delay, notify_push_per_hour";

pub async fn get_solo(db: &Db) -> sqlx::Result<SiteSettings> {
    if let Some(s) = sqlx::query_as::<_, SiteSettings>(&format!("SELECT {COLS} FROM site_settings_sitesettings WHERE id = 1"))
        .fetch_optional(&db.read)
        .await?
    {
        return Ok(s);
    }
    sqlx::query("INSERT OR IGNORE INTO site_settings_sitesettings (id, allow_registration) VALUES (1, 0)")
        .execute(&db.write)
        .await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM site_settings_sitesettings WHERE id = 1"))
        .fetch_one(&db.read)
        .await
}

/// 不給通道用的名稱的名單，只讀、不碰寫入連線：取新名稱的檢查有的在拿著唯一的寫入連線時問（建立通道的 `decide`），而
/// [`get_solo`] 在那一列不存在時會自己去拿寫入連線。那一列還沒有 = 內建的預設。
/// The list of names no tunnel is given, read only and never through the writer: some checks of a new name ask while
/// holding the single writer (the `decide` of creating a tunnel), and [`get_solo`] takes the writer itself when the
/// row is missing. No row yet = the built-in default.
pub async fn tunnel_names_refused(db: &Db) -> sqlx::Result<String> {
    let stored: Option<String> = sqlx::query_scalar("SELECT tunnel_names_refused FROM site_settings_sitesettings WHERE id = 1").fetch_optional(&db.read).await?;
    Ok(stored.unwrap_or_else(|| crate::tunnel_names_refused::DEFAULT.to_string()))
}

/// 個人金鑰最長能用幾天（0 = 不限），一樣只讀：新增和續期在拿著寫入連線時問，答案到寫完都算數（`device_keys::change::KeyChange`）。
/// How many days a personal key may live at most (0 = no limit), read only for the same reason: adding and renewing a key ask while they
/// hold the writer, so the answer holds until they are done (`device_keys::change::KeyChange`).
pub async fn user_key_max_days(db: &Db) -> sqlx::Result<i64> {
    let stored: Option<i64> = sqlx::query_scalar("SELECT user_key_max_days FROM site_settings_sitesettings WHERE id = 1").fetch_optional(&db.read).await?;
    Ok(stored.unwrap_or(0))
}

pub enum SettingValue {
    Bool(bool),
    Int(i64),
    Str(String),
}

/// 不給通道用的名稱：加這幾筆、拿掉這幾筆（[`crate::tunnel_names_refused::changed`]）。/ The names no tunnel is given: add these entries, take these away ([`crate::tunnel_names_refused::changed`]).
pub struct NamesChange {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

/// 存設定，全在寫入連線的一個交易裡，回傳存之前和存之後的樣子。名單的增減照資料庫現在的名單算：兩個管理員同時改，誰也不會把
/// 對方的改動蓋掉。加了不能用的一筆 = `Err(原因)`，什麼都沒寫。
/// Save settings inside one transaction on the writer, and return them as they were and as they are now. A change to the list of
/// names is worked out from the list the database holds now: two administrators changing it at once never overwrite each other.
/// An entry that cannot be added = `Err(why)`, with nothing written.
pub async fn save(db: &Db, mut values: Vec<(&'static str, SettingValue)>, names: Option<NamesChange>) -> sqlx::Result<Result<(SiteSettings, SiteSettings), String>> {
    // 先確定那一列在（不在的話這裡會建，用的是寫入連線，所以要在拿交易之前）。/ Make sure the row is there first (this
    // makes it when it is not, through the writer, hence before the transaction is taken).
    get_solo(db).await?;
    let row = format!("SELECT {COLS} FROM site_settings_sitesettings WHERE id = 1");
    let mut tx = db.begin_write().await?;
    let before: SiteSettings = sqlx::query_as(&row).fetch_one(&mut *tx).await?;
    if let Some(NamesChange { add, remove }) = names {
        match crate::tunnel_names_refused::changed(&before.tunnel_names_refused, &add, &remove) {
            Ok(list) => values.push(("tunnel_names_refused", SettingValue::Str(list))),
            Err(why) => return Ok(Err(why)),
        }
    }
    for (field, value) in values.into_iter().filter(|(field, _)| FIELDS.contains(field)) {
        let sql = format!("UPDATE site_settings_sitesettings SET \"{field}\" = ? WHERE id = 1");
        let q = sqlx::query(&sql);
        let q = match value {
            SettingValue::Bool(b) => q.bind(b),
            SettingValue::Int(i) => q.bind(i),
            SettingValue::Str(s) => q.bind(s),
        };
        q.execute(&mut *tx).await?;
    }
    let after = sqlx::query_as(&row).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Ok((before, after)))
}

impl SiteSettings {
    /// 呼叫紀錄實際用的上限：(每個憑證的列數, 全站的列數, 每小時統計的天數)。全站的不會低於每個憑證的——不然一個憑證
    /// 還沒到自己的上限就先被全站的砍掉。/ The call log's caps as used: (rows per credential, rows site-wide, days of hourly
    /// counts). The site-wide one is never below the per-credential one, or a single credential would be cut before
    /// reaching its own cap.
    pub fn api_call_caps(&self) -> crate::db::api_calls::Caps {
        let per_credential = self.api_call_rows_per_credential.max(1);
        crate::db::api_calls::Caps { per_credential, total: self.api_call_rows_total.max(per_credential), hourly_days: self.api_call_hourly_days.max(1) }
    }

    /// 註冊 email 網域白名單；空白時退回預設。/ Registration domain allowlist with fallback.
    pub fn register_domains(&self, fallback: &[String]) -> Vec<String> {
        let list: Vec<String> = self
            .valid_register_domains
            .split(',')
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        if list.is_empty() {
            fallback.iter().map(|d| d.to_ascii_lowercase()).collect()
        } else {
            list
        }
    }
}
