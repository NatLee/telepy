//! 舊 DB 補欄位的清單：一份清單、依加入的順序，新欄位加在最後；既有欄位不改不刪。
//! The columns an older DB may lack: one list in the order they were added, a new one appended last; existing
//! columns are never altered or dropped.

/// 舊 DB 可能缺的欄位（Django 後來的 migration 加的）。(table, column, ADD COLUMN 子句)
pub(super) const COLUMNS: &[(&str, &str, &str)] = &[
    // 裝置金鑰同步：這個帳號的檔案與「已裝」紀錄還沒對過（紀錄已經動了、寫檔的結果還不確定，或同步在中途被打斷）。
    // 在動紀錄之前設上、整個同步成功才清掉，所以不管中間怎麼失敗，下一輪都會再核對一次（`device_keys::due_accounts`）。
    // Device key sync: this account's file and its "installed" records are not settled (records were touched and the
    // outcome of the write is not known, or the sync was cut half way). Set before any record is touched and cleared
    // only once the whole sync succeeded, so whatever fails in between, the next round reconciles again.
    ("telepy_device_key_sync", "unsettled", "bool NOT NULL DEFAULT 0"),
    // 裝置金鑰紀錄：寫在哪個檔（SFTP / exec 開到的路徑；NULL = 這一欄之前寫的）。帳號不再是 Windows 管理員時，寫在共用
    // 管理員檔的那幾行就靠它找出來（`device_keys::strand`）。/ Device key records: the file they were written to (the path
    // the sync opened; NULL = written before this column). When an account stops being a Windows administrator, the
    // lines it had in the shared administrators file are found by it.
    ("telepy_device_key_installed", "file", "text NULL"),
    // 手動移除時開的是哪個檔：還原只寫回那個檔（#734）。NULL = 記這一欄之前移除的。/ The file a manual removal opened: a
    // restore writes back to that file only (#734). NULL = removed before this column.
    ("telepy_device_key_removal", "file", "text NULL"),
    // 手動移除時是哪台機器（`device_keys::machine_key`）：換了機器就不還原（#734）。/ The machine a manual removal was
    // made on (`device_keys::machine_key`): no restore once the machine changed (#734).
    ("telepy_device_key_removal", "machine", "text NULL"),
    // 單一登入：群組 claim 的路徑、「只有這些群組能登入」（JSON 陣列）。/ SSO: the groups claim path and required groups (JSON).
    ("telepy_oidc_provider", "groups_claim", "varchar(128) NOT NULL DEFAULT 'groups'"),
    ("telepy_oidc_provider", "required_groups", "text NOT NULL DEFAULT '[]'"),
    // 登出 Telepy 時一併登出身分提供者（RP-Initiated Logout）。/ Also sign out at the provider when signing out of Telepy.
    ("telepy_oidc_provider", "end_session", "bool NOT NULL DEFAULT 0"),
    // SCIM 權杖（只存 SHA-256；前幾碼給人認）與最後一次使用。/ The SCIM token (SHA-256 only; a prefix to recognise it) and last use.
    ("telepy_oidc_provider", "scim_token", "varchar(64) NOT NULL DEFAULT ''"),
    ("telepy_oidc_provider", "scim_token_prefix", "varchar(16) NOT NULL DEFAULT ''"),
    ("telepy_oidc_provider", "scim_token_created", "datetime NULL"),
    ("telepy_oidc_provider", "scim_last_used", "datetime NULL"),
    // 掃描認出來的服務（JSON：每個 port 的協定、網頁標題、Server、憑證、banner）。/ What a scan recognised per port (JSON).
    ("telepy_lan_host", "services", "text NOT NULL DEFAULT '[]'"),
    // 群組分兩種：組織群組（`owner_id` NULL，管理員 / 單一登入 / SCIM 管）與個人群組（某人自己建、只用來分享）。
    // `name` 整張表 UNIQUE，所以個人群組的名稱放 `display_name`，`name` 放一個不會撞到的佔位。`shareable` = 組織群組
    // 能不能出現在分享對話框。/ Groups come in two kinds: organization groups (`owner_id` NULL; admins / SSO / SCIM) and
    // personal groups (made by someone, only for sharing). `name` is UNIQUE across the table, so a personal group's
    // name lives in `display_name` and `name` holds a placeholder that never collides. `shareable` = an organization
    // group may be picked in share dialogs.
    ("telepy_user_group", "owner_id", "integer NULL"),
    ("telepy_user_group", "display_name", "varchar(64) NULL"),
    ("telepy_user_group", "shareable", "bool NOT NULL DEFAULT 0"),
    // 角色與群組分開：`role` = 角色（只決定功能權限，永遠不能分享）、`group` = 群組（管理員維護的或個人的，只用來分享）。
    // `shareable` 從此沒有意義（欄位照規則留著，沒有人讀）。/ Roles and groups split by job: `role` = feature permissions
    // only, never shared with; `group` = an admin-kept or personal group, sharing only. `shareable` means nothing from
    // now on (the column stays, as always; nothing reads it).
    ("telepy_user_group", "purpose", "varchar(8) NOT NULL DEFAULT 'role'"),
    // SCIM 推來的群組變成什麼：`role` | `group`。/ What SCIM-pushed groups become: `role` | `group`.
    ("telepy_oidc_provider", "scim_groups_as", "varchar(8) NOT NULL DEFAULT 'role'"),
    // 最後一次有掃描（整網段或「檢查這台」）探過它的時間；`last_seen` 比它早 = 這次沒看到。/ When a scan last covered it.
    ("telepy_lan_host", "checked_at", "datetime NULL"),
    // 使用者寫的備註與標籤（JSON 陣列，跟通道標籤同規則）。/ The person's notes and labels (JSON array, tunnel label rules).
    ("telepy_lan_host", "notes", "text NULL"),
    ("telepy_lan_host", "labels", "text NOT NULL DEFAULT '[]'"),
    // 「這台跑什麼系統」的結果（JSON `lan::os::OsCheck`；使用者按了才有）。/ The OS check's result (JSON), only when someone asked.
    ("telepy_lan_host", "os_check", "text NULL"),
    // 一鍵加入腳本偵測到的環境（JSON：shell、SSH client / server、init、keepalive 模式）。/ What the join script found (JSON).
    ("telepy_device_install", "join_facts", "text NULL"),
    ("telepy_device_install", "join_facts_at", "datetime NULL"),
    // 裝置上的載體：最近一次檢查 / 更新的結果（JSON：哪個檔、什麼版本、換了沒、為什麼沒換）。/ The device's carrier: the
    // latest check / update (JSON: which file, which version, whether it was replaced, why not).
    ("telepy_device_install", "carrier", "text NULL"),
    ("telepy_device_install", "carrier_checked_at", "datetime NULL"),
    ("telepy_tunnel_endpoint", "previous_ip", "varchar(64) NULL"),
    ("telepy_tunnel_endpoint", "changed_at", "datetime NULL"),
    ("telepy_tunnel_endpoint", "public_ip", "varchar(64) NULL"),
    ("telepy_tunnel_endpoint", "public_source", "varchar(16) NULL"),
    ("telepy_tunnel_endpoint", "lan", "text NULL"),
    ("telepy_tunnel_endpoint", "hostname", "varchar(255) NULL"),
    ("telepy_tunnel_endpoint", "probed_at", "datetime NULL"),
    ("telepy_tunnel_endpoint", "probe_error", "text NULL"),
    // 裝置的基本狀況（`device_facts`，JSON）與時間。/ Device facts (JSON) and when they were read.
    ("telepy_tunnel_endpoint", "facts", "text NULL"),
    ("telepy_tunnel_endpoint", "facts_at", "datetime NULL"),
    // 最後一次怎麼連上 gateway（tcp / websocket）。/ How the device last reached the gateway.
    ("telepy_tunnel_endpoint", "transport", "varchar(16) NULL"),
    // websocket 那次外面有沒有 TLS（wss）；SSH port 與升級前的列為 NULL。/ Whether that WebSocket had TLS (wss); NULL for the SSH port.
    ("telepy_tunnel_endpoint", "transport_tls", "bool NULL"),
    ("telepy_ai_audit_event", "ip", "varchar(64) NULL"),
    // 稽核雜湊鏈（升級前的列為 NULL）。/ Audit hash chain (NULL on rows written before the upgrade).
    ("telepy_gateway_event", "prev_hash", "varchar(64) NULL"),
    ("telepy_gateway_event", "hash", "varchar(64) NULL"),
    ("telepy_sign_in_event", "prev_hash", "varchar(64) NULL"),
    ("telepy_sign_in_event", "hash", "varchar(64) NULL"),
    ("telepy_ai_audit_event", "prev_hash", "varchar(64) NULL"),
    ("telepy_ai_audit_event", "hash", "varchar(64) NULL"),
    ("authorized_keys_reverseserverauthorizedkeys", "default_username_id", "INTEGER NULL"),
    // 登入 session 用什麼方式登入（「你的裝置」清單）。/ How a web session signed in (the "Your devices" list).
    ("telepy_web_session", "method", "varchar(16) NULL"),
    ("telepy_web_session", "second_factor", "varchar(16) NULL"),
    // Google 或單一登入最後一次說是本人的時間：經由它登入時、和在原地請它確認時（`first_proof`）。NULL = 沒說過，或升級前的列。
    // When Google or single sign-on last said it's them: at a sign-in through it, and when asked again on the spot
    // (`first_proof`). NULL = never, or a row from before the upgrade.
    ("telepy_web_session", "confirmed_at", "datetime NULL"),
    ("authorized_keys_userauthorizedkeys", "last_used_at", "datetime NULL"),
    ("authorized_keys_userauthorizedkeys", "last_used_ip", "varchar(64) NULL"),
    // 個人金鑰的到期時間（NULL = 不到期）。/ Personal key expiry (NULL = never).
    ("authorized_keys_userauthorizedkeys", "expires_at", "datetime NULL"),
    // 錄影的來源：terminal（網頁終端機）/ agent（MCP agent 的 shell）。/ What was recorded: the web terminal or an agent's shell.
    ("telepy_terminal_recording", "kind", "varchar(16) NOT NULL DEFAULT 'terminal'"),
    // 限時分享：到期時間（NULL = 一直有效）。/ Timed sharing: when the share ends (NULL = never).
    ("tunnels_tunnelsharing", "expires_at", "datetime NULL"),
    // 核准的存取申請：暫時的帳號（到期就移除）與暫時提升的權限（到期回到 base_permission）。
    // Approved access requests: temporary accounts (removed at expiry) and a temporary permission (back to base_permission).
    ("tunnels_tunnelsharingallowedusername", "expires_at", "datetime NULL"),
    // 裝置金鑰清單：這把金鑰只裝到這些帳號（username id 的 JSON 陣列；NULL = 擁有者能用的每個帳號）。
    // Device key list: install this key only into these accounts (JSON array of username ids; NULL = every allowed account).
    ("telepy_device_key", "accounts", "text NULL"),
    ("tunnels_tunnelsharing", "base_permission", "varchar(10) NULL"),
    ("tunnels_tunnelsharing", "permission_until", "datetime NULL"),
    // 敏感隧道：開 session 前要再確認一次是你（step-up）。/ Sensitive tunnel: step-up before opening a session.
    ("authorized_keys_reverseserverauthorizedkeys", "require_step_up", "bool NOT NULL DEFAULT 0"),
    // 裝置設定成怎麼連 Telepy：ssh（SSH port）/ websocket（網頁 port）；加入時記下，第一次連上時補上。
    // How the device is set up to reach Telepy: ssh (SSH port) / websocket (web port); set when it is added.
    ("authorized_keys_reverseserverauthorizedkeys", "way_in", "varchar(16) NULL"),
    ("site_settings_sitesettings", "valid_register_domains", "varchar(512) NOT NULL DEFAULT 'gmail.com'"),
    ("site_settings_sitesettings", "remote_browser_session_idle_timeout", "integer NOT NULL DEFAULT 60"),
    ("site_settings_sitesettings", "remote_browser_max_sessions", "integer NOT NULL DEFAULT 10"),
    ("site_settings_sitesettings", "remote_browser_geometry", "varchar(32) NOT NULL DEFAULT '1280x720'"),
    ("site_settings_sitesettings", "remote_browser_ssh_timeout", "integer NOT NULL DEFAULT 30"),
    ("site_settings_sitesettings", "remote_browser_ssh_attempts", "integer NOT NULL DEFAULT 2"),
    ("site_settings_sitesettings", "remote_browser_kasm_create_timeout", "integer NOT NULL DEFAULT 30"),
    ("site_settings_sitesettings", "remote_browser_homepage", "varchar(512) NOT NULL DEFAULT 'https://www.google.com'"),
    ("site_settings_sitesettings", "remote_browser_language", "varchar(16) NOT NULL DEFAULT 'zh-TW'"),
    ("site_settings_sitesettings", "ai_session_idle_timeout", "integer NOT NULL DEFAULT 600"),
    ("site_settings_sitesettings", "ai_session_max_lifetime", "integer NOT NULL DEFAULT 7200"),
    ("site_settings_sitesettings", "ai_max_sessions_per_user", "integer NOT NULL DEFAULT 3"),
    ("site_settings_sitesettings", "lan_scan_enabled", "bool NOT NULL DEFAULT 1"),
    // Telepy 自己看不到裝置的公網來源時，裝置去問的公網 IP 查詢網址（空 = 不問）。/ Where a device asks for its public IP when Telepy cannot tell (empty = never).
    ("site_settings_sitesettings", "device_ip_lookup_url", "varchar(512) NOT NULL DEFAULT 'https://api.ipify.org'"),
    // 不給通道用的名稱（`tunnel_names_refused`：逗號分開、可以有 `*`；空白 = 什麼都不擋）。既有的伺服器升級上來也拿到這個
    // 預設（= `tunnel_names_refused::DEFAULT`，單元測試比對）。/ Names no tunnel is given (comma-separated, `*` allowed;
    // blank = none). A server that upgrades gets this default too (= `tunnel_names_refused::DEFAULT`, held by a test).
    ("site_settings_sitesettings", "tunnel_names_refused", "varchar(2000) NOT NULL DEFAULT 'github.com,gitlab.com,bitbucket.org'"),
    // 區網掃描辨識網頁時帶的 User-Agent（空白 = 一般瀏覽器的）。/ The LAN scan's identify User-Agent (blank = an ordinary browser's).
    ("site_settings_sitesettings", "lan_scan_user_agent", "varchar(256) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "carrier_auto_update", "bool NOT NULL DEFAULT 1"),
    ("site_settings_sitesettings", "carrier_device_update", "bool NOT NULL DEFAULT 1"),
    // 裝置載體走網頁 port 時帶的 User-Agent（空白 = 載體自己的預設，一般的桌面 Chrome）。/ The device carriers' User-Agent (blank = theirs).
    ("site_settings_sitesettings", "carrier_user_agent", "varchar(256) NOT NULL DEFAULT ''"),
    // 裝置代理（OAuth app / API token 經裝置連出去）：預設開（使用者的決定）；scope、功能權限與通道檢查照樣把關。
    // v2.20.0 這一欄預設是 0，已經有這一欄的資料庫由一次性的 `PROXY_ON_BY_DEFAULT` 改成開。
    // The device proxy (apps and tokens connecting out through a device): on by default (the owner's decision); the
    // scope, the feature and the tunnel checks still decide. v2.20.0 created this column with 0, so databases that
    // already have it are switched on once by `PROXY_ON_BY_DEFAULT`.
    ("site_settings_sitesettings", "proxy_enabled", "bool NOT NULL DEFAULT 1"),
    // 每個憑證經每條通道同時的代理連線數：預設 128（v2.20.0 起原本是 64，一個瀏覽器或 VPN 很快就用滿）；還停在 64 的資料庫由一次性的
    // `PROXY_CONNECTIONS_128` 調成 128。/ Proxy connections per credential and tunnel: 128 by default (64 before, which a
    // browser or a VPN filled quickly); databases still at 64 are raised once by `PROXY_CONNECTIONS_128`.
    ("site_settings_sitesettings", "proxy_max_connections", "integer NOT NULL DEFAULT 128"),
    // 一個憑證同時最多經幾條通道代理（每個「憑證、通道、裝置帳號」是一個代理 session）；以前是寫死的 8。
    // How many tunnels one credential may proxy through at once (one proxy session per credential, tunnel and device
    // account); it used to be a fixed 8.
    ("site_settings_sitesettings", "proxy_max_sessions", "integer NOT NULL DEFAULT 8"),
    ("site_settings_sitesettings", "datasets_auto_update", "bool NOT NULL DEFAULT 1"),
    // 連線紀錄裡裝置自己回報的公網 IP（gateway 看到的是代理 / Docker 的內部位址時）。/ The public IP the device reported for that connection.
    ("telepy_tunnel_session", "public_ip", "varchar(64) NULL"),
    ("telepy_tunnel_session", "public_source", "varchar(16) NULL"),
    // 隧道狀態告警的 webhook（空 = 關閉）與「斷線多久才通知」（秒）。/ Status alert webhook (empty = off) and its delay.
    ("site_settings_sitesettings", "notify_webhook_url", "varchar(512) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "notify_down_delay", "integer NOT NULL DEFAULT 60"),
    ("site_settings_sitesettings", "notify_user_webhooks", "bool NOT NULL DEFAULT 1"),
    ("site_settings_sitesettings", "notify_private_targets", "bool NOT NULL DEFAULT 0"),
    ("site_settings_sitesettings", "notify_max_webhooks", "integer NOT NULL DEFAULT 10"),
    ("telepy_webhook", "headers", "text NOT NULL DEFAULT ''"),
    // 全站 webhook 的模式：enforced = 沒人能退出；default = 隧道的 owner / ADMIN 可以退出（升級前的都是 default）。
    // A site webhook's mode: enforced = nobody opts out; default = tunnel owners / ADMINs may (existing ones become default).
    ("telepy_webhook", "mode", "varchar(8) NOT NULL DEFAULT 'default'"),
    ("telepy_webhook_delivery", "event_json", "text NOT NULL DEFAULT ''"),
    ("telepy_webhook_delivery", "redelivered_from", "integer NULL"),
    // 指令規則：這條「要核准」規則指定的核准人（JSON 陣列；NULL / 空 = owner + ADMIN）。紀錄上留一份快照。
    // Command rules: the approvers an "approve" rule names (JSON array; NULL / empty = owner + ADMIN). Events keep a snapshot.
    ("telepy_command_rule", "approver_ids", "text NULL"),
    ("telepy_command_event", "approver_ids", "text NULL"),
    // 指令規則：全站（site）或某人的個人規則（user + user_id），套用所有隧道或 `telepy_command_rule_target` 那幾條。
    // NULL scope = 舊的（`tunnel_id` NULL = 全站，否則一條隧道的），由 data migration 轉成新的。
    // Command rules: site-wide or someone's personal rule, for every tunnel or the listed ones. A NULL scope is a
    // pre-upgrade row (NULL `tunnel_id` = site-wide, else one tunnel's), converted by a data migration.
    ("telepy_command_rule", "scope", "varchar(8) NULL"),
    ("telepy_command_rule", "user_id", "integer NULL"),
    ("telepy_command_rule", "all_tunnels", "bool NOT NULL DEFAULT 1"),
    // 全站規則能不能覆寫：default = 隧道的 owner / ADMIN 可以在自己的隧道上關掉（提醒規則每個人可以靜音）；enforced = 誰都不行。
    // 升級前的全站規則照使用者的決定一律算 default。/ Whether a site rule can be overridden: default = owners / ADMINs may
    // turn it off on their tunnels (anyone may mute a reminder); enforced = nobody. Pre-upgrade rules become default.
    ("telepy_command_rule", "mode", "varchar(8) NOT NULL DEFAULT 'default'"),
    // 「要核准」等多久（秒）；NULL = 網站設定，比網站設定長的照網站設定。/ How long an approval waits; NULL = the site setting (a ceiling).
    ("telepy_command_rule", "approval_timeout", "integer NULL"),
    // 指令申請來自哪把個人 API token（agent 的核准沿用要對同一把）。/ The API token an agent request came from.
    ("telepy_command_event", "token_id", "integer NULL"),
    // 個人金鑰最長效期（天，0 = 不限）。/ Longest a personal key may be valid, in days (0 = no limit).
    ("site_settings_sitesettings", "user_key_max_days", "integer NOT NULL DEFAULT 0"),
    // API token 最長效期（天，0 = 不限、可以不到期）。/ Longest an API token may be valid, in days (0 = no limit; tokens may never expire).
    ("site_settings_sitesettings", "api_token_max_days", "integer NOT NULL DEFAULT 0"),
    // 個人 API token 可以不到期嗎（預設可以）。/ Whether a personal API token may never expire (allowed by default).
    ("site_settings_sitesettings", "api_token_allow_never", "bool NOT NULL DEFAULT 1"),
    ("site_settings_sitesettings", "desktop_enabled", "bool NOT NULL DEFAULT 1"),
    ("site_settings_sitesettings", "desktop_max_sessions", "integer NOT NULL DEFAULT 4"),
    ("site_settings_sitesettings", "desktop_session_idle_timeout", "integer NOT NULL DEFAULT 900"),
    ("site_settings_sitesettings", "desktop_clipboard", "varchar(16) NOT NULL DEFAULT 'both'"),
    ("site_settings_sitesettings", "desktop_max_resolution", "integer NOT NULL DEFAULT 2560"),
    // 遠端瀏覽器桌面大小的上限（長邊）。預設 3840：升級前沒有上限，4K 螢幕上的人不會因為升級而變小。
    // The remote browser's desktop size limit (longer side). 3840 by default: there was no limit before, and
    // nobody on a 4K screen gets a smaller browser by upgrading.
    ("site_settings_sitesettings", "remote_browser_max_resolution", "integer NOT NULL DEFAULT 3840"),
    // 網頁內 RustDesk 的檔案傳輸（上傳 / 下載）。/ File transfer in in-browser RustDesk sessions.
    ("site_settings_sitesettings", "desktop_file_transfer", "bool NOT NULL DEFAULT 1"),
    // 管理員要求每個帳號都要有 TOTP / passkey（各自獨立）。/ Admin-required second factors, one switch each.
    ("site_settings_sitesettings", "mfa_require_totp", "bool NOT NULL DEFAULT 0"),
    ("site_settings_sitesettings", "mfa_require_passkey", "bool NOT NULL DEFAULT 0"),
    // 終端機錄影留幾天（0 = 一直留）。/ How long terminal recordings are kept (0 = forever).
    ("site_settings_sitesettings", "recording_retention_days", "integer NOT NULL DEFAULT 30"),
    // 這條隧道的網頁終端機要錄影。/ Record this tunnel's web terminal sessions.
    ("authorized_keys_reverseserverauthorizedkeys", "record_sessions", "bool NOT NULL DEFAULT 0"),
    // 密文裡有什麼（`password` / `key` / `password,key`；空 = 舊列，只有密碼）。/ What the sealed secret holds.
    ("telepy_credential", "secret_kinds", "varchar(32) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "command_approval_timeout", "integer NOT NULL DEFAULT 300"),
    // 網頁登入效期（秒）：沒有任何造訪多久後要重新登入（每次續期往後推，預設 30 天）、access token 多久換一次（預設 1 小時）。
    // Web sign-in lifetimes (seconds): how long a sign-in lasts without a visit (sliding, 30 days) and how often the access token is renewed (1 hour).
    ("site_settings_sitesettings", "signin_lifetime", "integer NOT NULL DEFAULT 2592000"),
    ("site_settings_sitesettings", "signin_access_lifetime", "integer NOT NULL DEFAULT 3600"),
    // 密碼登入：同一個帳號名稱從同一個 IP 打錯幾次就鎖、鎖幾分鐘。/ Password sign-in: failures per (name, IP) before a lockout, and its minutes.
    ("site_settings_sitesettings", "signin_max_failures", "integer NOT NULL DEFAULT 5"),
    ("site_settings_sitesettings", "signin_lockout_minutes", "integer NOT NULL DEFAULT 15"),
    ("user_management_usersettings", "theme", "varchar(8) NOT NULL DEFAULT 'system'"),
    ("user_management_usersettings", "terminal_font_size", "smallint unsigned NOT NULL DEFAULT 14"),
    // 介面顯示大小（百分比，85–130；前端把它設成 <html> 的 font-size）。/ UI display scale in percent.
    ("user_management_usersettings", "ui_scale", "smallint unsigned NOT NULL DEFAULT 100"),
    // 終端機字型 / 配色 id（清單在前端 lib/terminalAppearance.ts）。/ Terminal font / colour-scheme ids.
    ("user_management_usersettings", "terminal_font", "varchar(32) NOT NULL DEFAULT 'hack'"),
    ("user_management_usersettings", "terminal_scheme", "varchar(32) NOT NULL DEFAULT 'telepy'"),
    // 終端機粗體的畫法（face = 真正的粗體字 / bright = 只換亮色 / both）與連字。/ Terminal bold style and ligatures.
    ("user_management_usersettings", "terminal_bold", "varchar(8) NOT NULL DEFAULT 'face'"),
    ("user_management_usersettings", "terminal_ligatures", "bool NOT NULL DEFAULT 0"),
    // 每條隧道的覆寫也多這兩項（NULL = 跟隨預設）。/ The per-tunnel override gets the same two (NULL = inherit).
    ("telepy_terminal_profile", "bold", "varchar(8) NULL"),
    ("telepy_terminal_profile", "ligatures", "bool NULL"),
    // 遠端桌面剪貼簿方向（個人選擇；站台的 desktop_clipboard 是上限）。/ Desktop clipboard direction (the site setting caps it).
    ("user_management_usersettings", "desktop_clipboard", "varchar(16) NOT NULL DEFAULT 'both'"),
    // 網頁終端機斷線後 shell 留多久（秒，0 = 斷線就結束）；站台上限（0 = 功能關閉）；隧道政策（user / never）。
    // How long a web terminal's shell outlives a dropped socket (0 = end at once); the site ceiling (0 = off); the tunnel's policy.
    ("user_management_usersettings", "terminal_detach_secs", "integer NOT NULL DEFAULT 0"),
    ("site_settings_sitesettings", "terminal_detach_max_secs", "integer NOT NULL DEFAULT 1800"),
    ("authorized_keys_reverseserverauthorizedkeys", "terminal_detach_policy", "varchar(8) NOT NULL DEFAULT 'user'"),
    // 各頁的卡片 / 清單顯示（JSON：{"tunnels":"list","key_groups":"card"}；跟著帳號走）。/ Card / list view per page (JSON; follows the account).
    ("user_management_usersettings", "view_modes", "text NOT NULL DEFAULT '{}'"),
    ("user_management_usersettings", "desktop_display", "text NOT NULL DEFAULT ''"),
    // ~/.ssh/config 裡裝置別名的前綴（空 = 不加）：同一台筆電有兩台 Telepy、裝置同名時用。/ The device alias prefix in ~/.ssh/config.
    ("user_management_usersettings", "ssh_alias_prefix", "varchar(24) NOT NULL DEFAULT ''"),
    // Tapi（彩蛋吉祥物）十字髮夾的顏色；空 = 還沒找到 Tapi（彩蛋沒解鎖）。/ Tapi's clip colour; empty = not found yet.
    ("user_management_usersettings", "tapi_color", "varchar(16) NOT NULL DEFAULT ''"),
    // 「每天換一個」解鎖了沒（看完片尾名單）。/ Whether "a new colour every day" is unlocked (watched the credits).
    ("user_management_usersettings", "tapi_daily", "bool NOT NULL DEFAULT 0"),
    // Tapi 偶爾自己來串門子（探頭、節日）；預設開。/ Whether Tapi drops by now and then (peeks, festivals); on by default.
    ("user_management_usersettings", "tapi_visits", "bool NOT NULL DEFAULT 1"),
    // 網頁終端機 / agent shell 打的指令要不要寫進裝置的 shell 歷史檔（keep = 照常，skip = 不寫；每條隧道可個別覆寫）。
    // Whether web terminal / agent shell commands go into the device's shell history (keep / skip; per-tunnel override).
    ("user_management_usersettings", "shell_history", "varchar(8) NOT NULL DEFAULT 'keep'"),
    // 通道群組 / 金鑰群組的說明與標籤（標籤 = JSON 字串陣列，規則同通道標籤）。/ Group description and labels (JSON array).
    ("telepy_tunnel_group", "description", "text NOT NULL DEFAULT ''"),
    ("telepy_tunnel_group", "labels", "text NOT NULL DEFAULT '[]'"),
    ("telepy_key_group", "description", "text NOT NULL DEFAULT ''"),
    ("telepy_key_group", "labels", "text NOT NULL DEFAULT '[]'"),
    // 個人 API token 被呼叫了幾次（呼叫紀錄只留 90 天，這個一直累加）。/ Calls made with a token (the log keeps 90 days; this keeps counting).
    ("telepy_api_token", "call_count", "integer NOT NULL DEFAULT 0"),
    // 不到期的 token 太久沒用的提醒，上次是什麼時候發的。/ When the "unused for a long time" notice of a never-expiring token last went out.
    ("telepy_api_token", "unused_notice_at", "datetime NULL"),
    // 通道 token：屬於哪條隧道（NULL = 個人 token）、誰建立的。/ A tunnel token's tunnel (NULL = a personal token) and its creator.
    ("telepy_api_token", "machine_tunnel_id", "integer NULL"),
    ("telepy_api_token", "created_by", "integer NULL"),
    // 裝置代理只准連到哪些目的地（JSON 字串陣列 `host:port` / `host:*`；NULL = 不限）。`proxy::destinations`。
    // Where the device proxy may connect for this token (JSON array of `host:port` / `host:*`; NULL = anywhere).
    ("telepy_api_token", "proxy_destinations", "text NULL"),
    // 通道 token 可以不到期嗎（預設可以）。/ Whether a tunnel token may never expire (allowed by default).
    ("site_settings_sitesettings", "machine_token_allow_never", "bool NOT NULL DEFAULT 1"),
    // API 呼叫紀錄留多少：每個憑證的明細列數、全站明細列數（最後防線）、每小時統計的天數。
    // How much of the API call log is kept: detail rows per credential, detail rows site-wide (the backstop), days of hourly counts.
    ("site_settings_sitesettings", "api_call_rows_per_credential", "integer NOT NULL DEFAULT 20000"),
    ("site_settings_sitesettings", "api_call_rows_total", "integer NOT NULL DEFAULT 500000"),
    ("site_settings_sitesettings", "api_call_hourly_days", "integer NOT NULL DEFAULT 400"),
    // 登入頁的樣子（standard = 產品介紹；discreet = 只寫 Telepy 的低調畫面）與低調畫面上的一句話（空白 = 內建的句子）。
    // How the sign-in pages look (standard = product highlights; discreet = a plain "Telepy" page) and the discreet page's line (blank = built-in).
    ("site_settings_sitesettings", "signin_page_style", "varchar(16) NOT NULL DEFAULT 'standard'"),
    ("site_settings_sitesettings", "signin_oauth_style", "varchar(16) NOT NULL DEFAULT 'standard'"),
    ("site_settings_sitesettings", "signin_page_message", "varchar(200) NOT NULL DEFAULT ''"),
    // `telepy login`（CLI 的瀏覽器登入）沒登入時那一頁的樣子；以前跟著 OAuth 登入頁，所以升級時先抄一份（見 CLI_SIGNIN_STYLE）。
    // The look of the page `telepy login` shows a signed-out browser; it used to follow the OAuth page, so upgrades copy that (CLI_SIGNIN_STYLE).
    ("site_settings_sitesettings", "signin_cli_style", "varchar(16) NOT NULL DEFAULT 'standard'"),
    // 登入後的授權（同意）頁 /oauth/authorize 的樣子（`telepy login` 的完成頁也跟著它）；以前一律是一般樣子。
    // The approval (consent) page's look, /oauth/authorize (telepy login's done page follows it); always standard before.
    ("site_settings_sitesettings", "signin_consent_style", "varchar(16) NOT NULL DEFAULT 'standard'"),
    // 自己註冊的帳號要不要先經管理員核准（開放註冊時才有意義；新裝的預設要）。/ Whether self-registered accounts wait for approval.
    ("site_settings_sitesettings", "registration_approval", "bool NOT NULL DEFAULT 1"),
    // 以前只能放在 .env 的伺服器設定；環境變數有設時仍然以它為準（`server_settings`）。
    // Server settings that used to live only in .env; a set environment variable still wins (`server_settings`).
    ("site_settings_sitesettings", "client_ip_hops", "varchar(8) NOT NULL DEFAULT 'auto'"),
    ("site_settings_sitesettings", "client_ip_header", "varchar(64) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "client_ip_cloudflare", "varchar(16) NOT NULL DEFAULT 'auto'"),
    ("site_settings_sitesettings", "server_device_probe", "bool NOT NULL DEFAULT 1"),
    // 設定已經拿掉（共用金鑰不再用來登入，沒有保留的理由）；欄位照規矩留著不刪。/ The setting is gone; the column stays, unread.
    ("site_settings_sitesettings", "server_keep_shared_service_key", "bool NOT NULL DEFAULT 0"),
    ("site_settings_sitesettings", "server_gateway_proxy_protocol_from", "varchar(512) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "server_log_level", "varchar(256) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "server_openapi_enabled", "bool NOT NULL DEFAULT 1"),
    ("site_settings_sitesettings", "server_google_client_id", "varchar(256) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "server_public_url", "varchar(512) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "server_ssh_host", "varchar(253) NOT NULL DEFAULT ''"),
    ("site_settings_sitesettings", "server_proxy_url", "varchar(512) NOT NULL DEFAULT ''"),
    // 裝成 app（PWA）時的名稱：telepy / domain / custom，custom 時用 app_name。/ The installed app's name: telepy / domain / custom (app_name).
    ("site_settings_sitesettings", "app_name_mode", "varchar(16) NOT NULL DEFAULT 'telepy'"),
    ("site_settings_sitesettings", "app_name", "varchar(64) NOT NULL DEFAULT ''"),
    // 推播通知（Web Push）整站開關。/ Push notifications (Web Push), site-wide on / off.
    ("site_settings_sitesettings", "notify_push", "bool NOT NULL DEFAULT 1"),
    // 上線 / 離線推播：每個人能設的等待上限（秒）與每人每小時最多幾則。/ Status pushes: the longest wait anyone may pick, and per-person per-hour cap.
    ("site_settings_sitesettings", "notify_push_max_delay", "integer NOT NULL DEFAULT 3600"),
    ("site_settings_sitesettings", "notify_push_per_hour", "integer NOT NULL DEFAULT 20"),
    // 這個人要等多久才推「離線」（秒，`push::STATUS_DELAYS` 之一；站台上限會再收窄）。/ How long this person waits before an offline push.
    ("user_management_usersettings", "push_status_delay", "integer NOT NULL DEFAULT 60"),
    // 這筆分享是群組分享替成員建的（NULL = 直接分享給這個人）。/ This share comes from a group share (NULL = shared with the person).
    ("tunnels_tunnelsharing", "group_share_id", "integer NULL"),
    // `telepy login` 用代碼登入（RFC 8628）：整站開關，預設關。/ Signing in to the CLI with a code (RFC 8628), site-wide; off by default.
    ("site_settings_sitesettings", "signin_device_code", "bool NOT NULL DEFAULT 0"),
    // 只做 device flow 的 client（`telepy login` 用代碼登入時註冊的；沒有 redirect URI）。/ A device-flow-only client (no redirect URIs).
    ("telepy_oauth_client", "device", "bool NOT NULL DEFAULT 0"),
    // 裝置自己說通道的服務在那邊被移除了（gateway 的 `telepy-leave`）：什麼時候、從哪個位址說的。只是個記號，通道還在；
    // 轉發再登記上來（`db::periods::open`）就清掉。/ The device said its tunnel service was removed there (the gateway's
    // `telepy-leave`): when, and from which address. A mark only, the tunnel stays; it goes when a forward registers again.
    ("authorized_keys_reverseserverauthorizedkeys", "left_at", "datetime NULL"),
    ("authorized_keys_reverseserverauthorizedkeys", "left_from", "varchar(64) NULL"),
    // 這一行說的是誰：他做的，或對他的東西做的。那個人讀得到這一行，通道不歸他管也一樣（`gateway/readers.rs`）。沒說到誰的 = NULL：裝置自己
    // 的事、只有管理的人做得了的事，和有這一欄之前寫的每一行。
    // Whom a line is about: what they did, or what was done to what is theirs. They may read it, on a tunnel they don't manage too
    // (`gateway/readers.rs`). NULL when it is about nobody: the device's own doing, what only somebody who manages the tunnel can do, and every
    // line from before there was this column.
    ("telepy_gateway_event", "about_user_id", "INTEGER NULL"),
    // 上傳的人說過要取代同名的檔案：停在最後一步的上傳接著做時不必再問。/ The person uploading said to replace the file of that name: an upload that stopped at
    // its last step is carried on without asking again.
    ("telepy_upload_part", "overwrite", "bool NOT NULL DEFAULT 0"),
    // 目前這把 refresh token 換掉的那一把（雜湊），還看不出目前這一把到了客戶端沒有的時候；看得出來了 = NULL。`void` = 換給了它、可是回應當作丟了的那一把：
    // 不能再用，有人拿出來就是外流（`oauth/renewal.rs`）。
    // The refresh token (its hash) that the current one replaced, while nothing shows that the current one reached the client; NULL once something does. `void`: one that was
    // given in an answer that counts as lost, good for nothing any more, and a leak when somebody brings it out (`oauth/renewal.rs`).
    ("telepy_oauth_grant", "refresh_prev_hash", "varchar(64) NULL"),
    ("telepy_oauth_refresh_used", "void", "bool NOT NULL DEFAULT 0"),
];

#[cfg(test)]
mod tests {
    use super::COLUMNS;

    /// 名單欄位的預設值 = `tunnel_names_refused::DEFAULT`（既有的伺服器升級時拿到的就是它），長度 = `MAX`。
    /// The list column's default is `tunnel_names_refused::DEFAULT` (what a server gets when it upgrades), its
    /// length `MAX`.
    #[test]
    fn the_refused_names_column_starts_with_the_built_in_list() {
        use crate::tunnel_names_refused::{DEFAULT, MAX};
        let ddl = COLUMNS.iter().find(|(_, name, _)| *name == "tunnel_names_refused").map(|(_, _, ddl)| *ddl);
        assert_eq!(ddl, Some(format!("varchar({MAX}) NOT NULL DEFAULT '{DEFAULT}'").as_str()));
    }
}
