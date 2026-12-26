//! 通道：列表與單一通道、連線紀錄、裝置資訊、建立／修改，以及刪除通道的檢查與報告。
//! Tunnels: the list and one tunnel, connection history, device facts, create / edit, and the delete check and report.

use super::*;

// ---------------------------------------------------------------- tunnels

#[derive(ToSchema)]
pub struct Tunnel {
    pub id: i64,
    pub can_edit: bool,
    pub can_share: bool,
    pub can_delete: bool,
    pub is_owner: bool,
    #[schema(example = "owner")]
    pub user_permission: Option<String>,
    pub shared_with_count: i64,
    pub host_friendly_name: String,
    /// 裝置的公鑰（認得是哪台機器）：只給 owner / ADMIN，其他人 null。
    /// The device's public key (identifies the machine): owner / ADMIN only, null for everyone else.
    #[schema(example = "ssh-ed25519 AAAA… device")]
    pub key: Option<String>,
    pub reverse_port: i64,
    pub description: Option<String>,
    #[schema(example = "2026-02-22T17:04:12.123456+08:00")]
    pub created_at: String,
    pub updated_at: String,
    pub user: i64,
    pub default_username: Option<i64>,
    /// 列表（`/keys`、`/dashboard`）與單筆 retrieve 帶：裝置的位址與基本狀況。看不到（只看狀態的 sharee）或從沒連過時是 null。
    /// List, dashboard and single retrieve: the device's addresses and facts; null when hidden (status-only sharee) or never connected.
    pub endpoint: Option<TunnelEndpoint>,
    /// 列表與單筆都帶：裝置怎麼連 Telepy（SSH port 或網頁 port 的 WebSocket）。沒有位址，所有看得到隧道的人都有。
    /// List and single retrieve: how the device reaches Telepy (SSH port or the web port's WebSocket); holds no address,
    /// so every viewer gets it.
    pub way_in: Option<TunnelWayIn>,
    /// 只有列表帶：誰正在用。/ List / dashboard only: who is using the tunnel right now.
    pub presence: Option<TunnelPresence>,
    /// 只有列表帶：`online`（經由隧道讀得到裝置 sshd）/ `degraded`（forward 在但 sshd 連續沒回應）/ `offline` / `never`（從沒連上過）。
    /// List / dashboard only: online, degraded (forward up, device sshd not answering), offline or never (never connected).
    #[schema(example = "online")]
    pub health: Option<String>,
    /// 只有列表帶：離線時最後一次有連線的時間（UTC，`…Z`）；連著或從沒連過時 null。不含 IP，所有人都看得到。
    /// List / dashboard only: when the tunnel was last connected (UTC); null while connected or if it never was.
    pub last_seen_at: Option<String>,
    /// 只有列表帶：裝置說通道的服務在它那邊被移除了（在裝置上跑了 uninstall）的時間（UTC，`…Z`）；沒有、或通道連著時 null。
    /// 通道本身還在，刪不刪由擁有者決定；裝置再連上來就清掉。
    /// List / dashboard only: when the device said its tunnel service was removed there (an uninstall run on the
    /// device), UTC; null when it did not, or while the tunnel is connected. The tunnel itself stays until its owner
    /// deletes it, and the mark goes when the device connects again.
    pub left_at: Option<String>,
    /// 只有列表帶，只給 owner / ADMIN：從哪個位址說的。/ List / dashboard only, for the owner / ADMIN: the address it was said from.
    pub left_from: Option<String>,
    /// 只有列表帶：我有沒有釘選（每個人自己的）。/ List / dashboard only: whether I pinned it (per user).
    pub pinned: Option<bool>,
    /// 我把它放在哪個通道群組（每個人自己的；`/api/reverse/tunnel-groups`）；null = 未分組。
    /// My tunnel group for it (personal; see `/api/reverse/tunnel-groups`); null = ungrouped.
    pub group_id: Option<i64>,
    /// 只有列表帶：被分享給我、而且有期限時，我的存取到什麼時候（UTC）；否則 null。
    /// List / dashboard only: when my access ends, for a timed share with me; otherwise null.
    pub share_expires_at: Option<String>,
    /// 經由哪個使用者群組分享給我（null = 直接分享）。/ The user group it is shared with me through (null = directly).
    pub share_group: Option<String>,
    /// 經由的群組 id。/ The id of the group it comes through.
    pub share_group_id: Option<i64>,
    /// 經由的是個人群組時，它的主人（可以退出）；組織群組 = null。/ A personal group's owner (you may leave it); null for organization groups.
    pub share_group_owner: Option<String>,
    /// 只有列表帶：owner / ADMIN 看得到還在等的存取申請數；其他人 0。/ List only: pending access requests (owner / ADMIN; else 0).
    pub access_requests: Option<i64>,
    /// 只有 `dashboard?accounts=true` 帶：我在這條上能用的裝置帳號（名稱）。
    /// `dashboard?accounts=true` only: the device accounts I may use on it (their names).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<String>>,
    /// 只有列表帶：分享給誰（分享的先後順序，權限是現在有效的那個）；只給 owner / ADMIN（能管分享的人），其他人 null。
    /// List / dashboard only: who the tunnel is shared with (in sharing order, the permission in force); owner / ADMIN only, null for everyone else.
    pub shared_with: Option<Vec<TunnelSharee>>,
    /// 只有列表帶：分享給幾個群組，暫停中的和裡面還沒有人的都算；只給 owner / ADMIN，其他人 null。
    /// List / dashboard only: how many groups the tunnel is shared with, paused shares and groups nobody is in yet included; owner / ADMIN only, null for everyone else.
    pub shared_group_count: Option<i64>,
    /// 開 session 前要 step-up（`POST /api/auth/step-up`，token 放 `X-Telepy-Step-Up` 或 WebSocket auth 的 `step_up`）。
    /// Sessions need a step-up first (token in `X-Telepy-Step-Up` or the WebSocket auth field `step_up`).
    pub require_step_up: bool,
    /// 網頁終端機會錄影（`PUT /api/reverse/server/{id}/recording`）。/ Web terminal sessions are recorded.
    pub record_sessions: bool,
    /// 網頁終端機斷線時：user = 照使用者的保留時間、never = 一律立刻結束（`PUT /api/reverse/server/{id}/terminal-detach`）。
    /// When a web terminal drops: user = keep the shell per the user's choice, never = always end it at once.
    #[schema(example = "user")]
    pub terminal_detach_policy: String,
    /// 只有列表帶：隧道標籤（大家共用）。/ List / dashboard only: the tunnel's labels (shared).
    #[schema(example = json!(["home", "env=prod"]))]
    pub labels: Option<Vec<String>>,
    /// Single retrieve only: this tunnel's own service key (`type base64 comment`), the one the device authorizes; owner / ADMIN only, null for everyone else
    pub service_key: Option<String>,
}

/// 連線紀錄與在線率。在線率是 0..1，從第一筆紀錄算起；沒有紀錄時是 null。
/// Connection history and uptime (0..1, counted from the first recorded session; null without data).
#[derive(ToSchema)]
pub struct TunnelConnections {
    /// 第一筆紀錄的時間（UTC）。/ When the history begins (UTC).
    pub tracked_since: Option<String>,
    pub uptime: UptimePair,
    /// 最近 24 小時每小時的在線率（舊到新）；紀錄開始前是 null。/ Last 24 hours, hour by hour, oldest first.
    pub hourly: Vec<Option<f64>>,
    /// 最近 20 次連線（新到舊）。/ The latest 20 sessions, newest first.
    pub sessions: Vec<ConnectionSession>,
}

#[derive(ToSchema)]
pub struct UptimePair {
    pub h24: Option<f64>,
    pub d7: Option<f64>,
}

#[derive(ToSchema)]
pub struct ConnectionSession {
    /// gateway 看到的來源；只給能登入裝置的人（同 `endpoint`）。代理 / Docker 的轉發後面會是內部位址。
    /// The source the gateway saw; only for people who can log in to the device (like `endpoint`). Behind a proxy /
    /// Docker port forward it is an internal address.
    pub ip: Option<String>,
    /// `ip` 的範圍與地點（同 `endpoint.geo`）。/ The scope and place of `ip`.
    pub geo: Option<serde_json::Value>,
    /// gateway 看到的不是公網位址時，裝置自己在這次連線時回報的公網 IP。/ When `ip` is not public: the public IP the
    /// device itself reported during this connection.
    pub public_ip: Option<String>,
    /// device（問 Telepy 的 /api/whoami）| lookup（問 device_ip_lookup_url）/ Where `public_ip` came from.
    pub public_source: Option<String>,
    pub public_geo: Option<serde_json::Value>,
    pub connected_at: String,
    /// 連著時是 null。/ null while connected.
    pub disconnected_at: Option<String>,
    pub seconds: Option<i64>,
}

#[derive(ToSchema)]
pub struct PinState {
    pub pinned: bool,
}

/// 小寫英數開頭，可含 `. _ - =`，最多 32 字元、12 個；送進來的會被整理（小寫、去重複、排序）。
/// Lowercase letters / digits first, then `. _ - =`; up to 32 characters and 12 labels; normalised on save.
#[derive(ToSchema)]
pub struct LabelsRequest {
    #[schema(example = json!(["home", "env=prod"]))]
    pub labels: Vec<String>,
}

#[derive(ToSchema)]
pub struct TunnelSharee {
    /// 使用者 id。/ The sharee's user id.
    pub id: i64,
    #[schema(example = "alice")]
    pub username: String,
    /// view / edit / admin（暫時提升過期了就是原本的）。/ view / edit / admin (a temporary raise that ran out counts as the original).
    #[schema(example = "view")]
    pub permission: String,
    /// 帳號還能用嗎（false = 被停用：分享還在，但登不進來）。/ Whether the account works (false = disabled: the share stays, they cannot sign in).
    pub is_active: bool,
    /// 經由哪個群組拿到的；自己的分享是 null。/ The group it comes through; null for a share of their own.
    pub via_group: Option<TunnelShareeGroup>,
}

#[derive(ToSchema)]
pub struct TunnelShareeGroup {
    #[schema(example = "ops")]
    pub name: String,
}

#[derive(ToSchema)]
pub struct TunnelPresence {
    /// 正在用的人數（同一人多個分頁算一次）。/ Distinct users with an open session.
    pub count: i64,
    /// owner / ADMIN / 管理員才有；其他人 null。/ Owner / ADMIN / superuser only; null for everyone else.
    pub sessions: Option<Vec<PresenceSession>>,
}

#[derive(ToSchema)]
pub struct PresenceSession {
    /// `DELETE /api/sessions/{id}` 用。/ For `DELETE /api/sessions/{id}`.
    pub id: u64,
    #[schema(example = "alice")]
    pub user: String,
    /// terminal / files / browser / ssh / ai
    #[schema(example = "terminal")]
    pub kind: String,
    #[schema(example = "198.51.100.7")]
    pub ip: Option<String>,
    pub geo: Option<IpGeo>,
    #[schema(example = "2026-10-23T01:02:03.123456Z")]
    pub since: String,
    /// AI session 的 app 名稱。/ The app behind an AI session.
    pub client: Option<String>,
    /// 斷線保留中的網頁終端機（否則 null）。/ A detached web terminal (null otherwise).
    pub detached: Option<DetachedShell>,
}

/// 裝置怎麼連 Telepy。`setup` 和 `last` 不一樣 = 實際走的方式跟設定的不同。
/// How the device reaches Telepy. `setup` differing from `last` = it came in another way than it was set up for.
#[derive(ToSchema)]
pub struct TunnelWayIn {
    /// 加進來時設定的方式（一鍵加入 / 裝置下載的一次性腳本；手動貼腳本的看第一次連線）：`ssh` = SSH port，
    /// `websocket` = 網頁 port（SSH over WebSocket）；不知道是 null。
    /// The way it was set up (one-command join / the one-time script the device downloaded; a pasted script = its first
    /// connection): `ssh` = SSH port, `websocket` = web port (SSH over WebSocket); null when unknown.
    #[schema(example = "ssh")]
    pub setup: Option<String>,
    /// 現在連著的方式，離線時是最後一次的（`ssh` / `websocket`）；從沒連過或升級前連的是 null。
    /// The way it is connected now, else the way it last connected (`ssh` / `websocket`); null if never (or before the upgrade).
    #[schema(example = "websocket")]
    pub last: Option<String>,
    /// 現在連著。/ Connected now.
    pub live: bool,
    /// `last` 是 websocket 時：外面有沒有 TLS（wss）；其他情況或不知道是 null。
    /// When `last` is websocket: whether it had TLS (wss); otherwise or unknown, null.
    pub tls: Option<bool>,
}

/// 裝置連上 gateway 的來源位址（gateway 看到的 TCP 來源；中間若有 L4 proxy 會是 proxy 的 IP）。
#[derive(ToSchema)]
pub struct TunnelEndpoint {
    #[schema(example = "203.0.113.7")]
    pub ip: String,
    /// true = 現在連著；false = 最後一次連線的紀錄。/ true while connected, false = last recorded connection.
    pub live: bool,
    #[schema(example = "2026-10-22T09:15:02.123456Z")]
    pub connected_at: String,
    /// 離線時：forward 釋放的時間；連著時 null。/ When the forward went away; null while live.
    pub last_seen_at: Option<String>,
    /// 裝置怎麼連上 gateway（離線時 = 最後一次）：`tcp` = SSH port，`websocket` = 網頁 port；升級前連的是 null。
    /// How the device reached the gateway (offline: the last time): `tcp` = SSH port, `websocket` = web port; null before the upgrade.
    #[schema(example = "tcp")]
    pub transport: Option<String>,
    pub geo: Option<IpGeo>,
    /// 最近一次換「公網 IP」之前的位址（從沒換過是 null）。/ The public address before the latest change; null if it never changed.
    #[schema(example = "198.51.100.20")]
    pub previous_ip: Option<String>,
    pub changed_at: Option<String>,
    /// 裝置真正的公網 IP：gateway 看到的（是公網位址時）、裝置經 `/api/whoami` 回報的，或裝置問站台設定的查詢網址得到的；不知道是 null。
    /// The device's real public IP: the gateway's peer when public, else reported by the device via `/api/whoami`,
    /// else what the device got from the site's `device_ip_lookup_url`.
    #[schema(example = "114.34.69.11")]
    pub public_ip: Option<String>,
    /// gateway / device / lookup
    pub public_source: Option<String>,
    pub public_geo: Option<IpGeo>,
    /// 裝置的內網網卡（每次連上問一次）。/ The device's LAN interfaces (asked once per connection).
    pub lan: Vec<LanAddress>,
    #[schema(example = "pi-garage")]
    pub hostname: Option<String>,
    /// 最後一次問裝置的時間與錯誤。/ When the device was last asked, and why it failed.
    pub probed_at: Option<String>,
    pub probe_error: Option<String>,
    /// 裝置的基本狀況（跟位址同一個每天一次的唯讀腳本；沒讀過是 null）。/ Device facts from the same daily script; null if never read.
    pub facts: Option<DeviceFacts>,
    pub facts_at: Option<String>,
}

/// 裝置的基本狀況；每一項都可能是 null（那台裝置沒有那個指令）。/ Device facts; any field may be null (command missing).
#[derive(ToSchema)]
pub struct DeviceFacts {
    #[schema(example = "Debian GNU/Linux 12 (bookworm)")]
    pub os: Option<String>,
    #[schema(example = "Linux 6.1.0-26-amd64")]
    pub kernel: Option<String>,
    #[schema(example = "x86_64")]
    pub arch: Option<String>,
    /// 問的當下開機幾秒。/ Seconds since boot when asked (`facts_at`).
    pub uptime_s: Option<u64>,
    pub cpu_model: Option<String>,
    pub cpus: Option<u32>,
    pub mem_total_kb: Option<u64>,
    pub mem_avail_kb: Option<u64>,
    /// 根目錄（Windows：C:）。/ Root file system (Windows: C:).
    pub disk_total_kb: Option<u64>,
    pub disk_avail_kb: Option<u64>,
    /// 1 / 5 / 15 分鐘負載（Windows 沒有）。/ 1 / 5 / 15-minute load (none on Windows).
    pub load: Option<Vec<f64>>,
    #[schema(example = "OpenSSH_9.2p1 Debian-2+deb12u3, OpenSSL 3.0.14 4 Jun 2024")]
    pub ssh: Option<String>,
    /// 只有 Debian 家族知道。/ Debian family only.
    pub reboot_required: Option<bool>,
    pub warnings: Vec<DeviceWarning>,
}

/// 磁碟剩不到 10 % 或 2 GB、可用記憶體不到 10 %、1 分鐘負載超過 CPU 數兩倍、等著重開機。
/// Disk < 10 % or < 2 GB free, memory < 10 % available, load1 > 2 × CPUs, reboot pending.
#[derive(ToSchema)]
pub struct DeviceWarning {
    #[schema(example = "disk")]
    pub kind: String,
    #[schema(example = "root disk: 1.2 GB free of 32 GB (3%)")]
    pub detail: String,
}

#[derive(ToSchema)]
pub struct ProbeError {
    pub error: String,
    #[schema(example = "device_offline")]
    pub code: String,
    /// 429：還要等幾秒。/ 429: seconds to wait.
    pub retry_after: Option<u64>,
}

#[derive(ToSchema)]
pub struct LanAddress {
    #[schema(example = "eth0")]
    pub iface: String,
    #[schema(example = "192.168.1.23")]
    pub ip: String,
    #[schema(example = 24)]
    pub prefix: i64,
}

#[derive(ToSchema)]
pub struct TunnelWrite {
    pub host_friendly_name: String,
    pub key: String,
    pub reverse_port: i64,
    pub description: Option<String>,
    pub default_username: Option<i64>,
    /// `mine` starts the device key list with all of your keys; `empty` (default) starts it empty
    pub key_list: Option<String>,
}

#[derive(ToSchema)]
pub struct TunnelPatch {
    pub description: Option<String>,
    pub host_friendly_name: Option<String>,
    pub default_username: Option<i64>,
    /// 新的裝置公鑰：只有 owner / ADMIN；換了會斷開現在的連線。/ A new device key: owner / ADMIN only; drops the live connection.
    pub key: Option<String>,
    /// 新的隧道號碼：只有 owner / ADMIN。/ A new reverse port: owner / ADMIN only.
    pub reverse_port: Option<i64>,
    /// 換金鑰或號碼、帳號有第二因素時要的再驗證。/ Re-authentication when changing the key or port and the account has a factor.
    #[schema(value_type = Option<Object>)]
    pub reauth: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct Dashboard {
    pub tunnels: Vec<Tunnel>,
    /// `{"<reverse_port>": true|false}`
    #[schema(value_type = Object)]
    pub ports: serde_json::Value,
    /// `{"<reverse_port>": rtt_ms}`
    #[schema(value_type = Object)]
    pub latency: serde_json::Value,
}

#[derive(ToSchema)]
pub struct UsernamesForServer {
    /// 每列另有 `shared_with`：幾位 sharee 的允許清單上有它（只給 owner / ADMIN，其餘 null）。/ Each row also carries
    /// `shared_with`: how many sharees' allow-lists hold it (owner / ADMIN only, else null).
    pub usernames: Vec<UsernameEntry>,
    pub default_username_id: Option<i64>,
    /// ADMIN sharee 人數（不用清單、每個帳號都能用；只給 owner / ADMIN）。/ ADMIN sharees (owner / ADMIN only).
    pub admin_sharees: Option<i64>,
    /// 你能不能新增 / 刪除帳號（owner / ADMIN）。/ Whether you may add / remove accounts.
    pub can_manage: bool,
}

#[derive(ToSchema)]
pub struct DefaultUsernameRequest {
    /// `null` clears the default
    pub default_username_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct DefaultUsernameResponse {
    pub message: String,
    pub default_username_id: Option<i64>,
}

// ---------------------------------------------------------------- tunnel delete

#[derive(ToSchema)]
pub struct TunnelDeleteTunnel {
    pub id: i64,
    pub name: String,
    pub reverse_port: i64,
}

#[derive(ToSchema)]
pub struct TunnelDeleteSharee {
    pub id: i64,
    pub username: String,
    #[schema(example = "view")]
    pub permission: String,
    /// 帳號還能用嗎。/ Whether the account works.
    pub is_active: bool,
}

/// A key Telepy installed on the device (from the device key list)
#[derive(ToSchema)]
pub struct TunnelDeleteKey {
    #[schema(example = "SHA256:…")]
    pub fingerprint: String,
    pub owner: Option<String>,
    /// Key name; null when the key already left the list (pending removal)
    pub name: Option<String>,
    pub in_list: bool,
    /// Login accounts it is installed in (that read it now)
    pub accounts: Vec<String>,
    /// Shared key files it was left in by an account that no longer reads them (a demoted Windows administrator); the delete cleans them too
    pub stranded_files: Vec<String>,
}

#[derive(ToSchema)]
pub struct TunnelDeleteGrant {
    pub id: i64,
    pub client_name: String,
    /// `cli` = a `telepy login` sign-in, `app` = an MCP app
    #[schema(example = "app")]
    pub kind: String,
    /// The computer a CLI sign-in names ("" = unnamed); null for an app
    pub cli_host: Option<String>,
    /// Approved with a code: nobody checked the computer's name
    pub device: bool,
    pub user: AiUserRef,
    pub mine: bool,
    /// `only` = restricted to this tunnel alone, `shared` = this and `other_tunnels` more, `all` = every tunnel
    #[schema(example = "only")]
    pub coverage: String,
    pub other_tunnels: i64,
    /// The caller may revoke the whole authorization here (own grant, admin, or limited to this tunnel);
    /// otherwise deleting only drops this tunnel from it
    pub can_revoke: bool,
}

/// `POST /api/reverse/server/{id}/delete/skip-device`：正在跑的刪除收到了。/ The running delete was told to skip the device.
#[derive(ToSchema)]
pub struct DeleteSkipDevice {
    pub skipped: bool,
}

#[derive(ToSchema)]
pub struct TunnelDeleteCheck {
    pub tunnel: TunnelDeleteTunnel,
    /// The uninstall script a one-command install left on the device (`~/.ssh/telepy-<install id>-uninstall.sh`)
    #[schema(example = "~/.ssh/telepy-k7m2q9xd-uninstall.sh")]
    pub uninstall_script: String,
    pub online: bool,
    /// When the device said its tunnel service was uninstalled there (the list's `left_at`); null when it never did, and while it is connected. With it there is no service left to remove on the device
    #[schema(example = "2026-12-23T05:12:58.303023Z")]
    pub left_at: Option<String>,
    /// No other tunnel pins this machine's host key: removing the service key is the default, or the machine stays reachable with it and has no owner
    pub last_on_machine: bool,
    /// Your other tunnels on the same machine (the ones you can see)
    pub same_machine: Vec<SameMachineTunnel>,
    /// Login accounts (target usernames) of the tunnel
    pub accounts: Vec<String>,
    pub sharees: Vec<TunnelDeleteSharee>,
    /// People using the tunnel right now (distinct users)
    pub in_use: i64,
    pub lan_hosts: i64,
    pub device_keys: Vec<TunnelDeleteKey>,
    pub grants: Vec<TunnelDeleteGrant>,
    pub ai_sessions: Vec<AiSession>,
}

#[derive(ToSchema)]
pub struct TunnelDeleteAccount {
    pub account: String,
    /// Telepy-managed keys removed from authorized_keys
    pub removed: i64,
    pub service_key_removed: bool,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct TunnelDeleteReport {
    pub deleted: bool,
    /// The device was online, so its accounts could be cleaned
    pub online: bool,
    pub accounts: Vec<TunnelDeleteAccount>,
    /// Keys Telepy installed that are still on the device (offline, failed or kept)
    pub keys_left: i64,
    pub grants_revoked: i64,
    /// Authorizations that keep other tunnels; this one was dropped from their list
    pub grants_detached: i64,
    pub ai_sessions_closed: i64,
    pub device_disconnected: bool,
    /// Removal of the tunnel's service from the device (null unless remove_service and the device was online)
    pub service: Option<TunnelServiceRemoval>,
    /// How each step ended, in order (service, keys, stop, watch, telepy, disconnect); the same objects were pushed live as `TUNNEL-DELETE-PROGRESS` notifications to the person deleting
    pub steps: Vec<TunnelDeleteStep>,
}

/// One step of a tunnel delete (also sent live as `TUNNEL-DELETE-PROGRESS` with `tunnel_id`, first with `state: active`)
#[derive(ToSchema)]
pub struct TunnelDeleteStep {
    /// service = find and delete what runs the tunnel on the device; keys = authorized_keys; stop = start the stop scripts and wait for the device to drop; watch = check it stays down; telepy = AI sessions, recordings, rows, authorizations; disconnect = the gateway
    #[schema(example = "keys")]
    pub step: String,
    /// active (only in the live notification) / done / warn / failed / skipped
    #[schema(example = "done")]
    pub state: String,
    /// skipped: off / offline / not_stopped; service: look_failed (the look at the device broke off with nothing found to stop); stop warn: not_found / still_connected; watch failed: came_back
    pub reason: Option<String>,
    /// stop / watch while active: the longest wait in seconds
    pub secs: Option<i64>,
    /// service: items found / accounts that failed
    pub found: Option<i64>,
    pub errors: Option<i64>,
    /// keys: user keys removed, accounts that failed, whether a service key went, keys still on the device
    pub removed: Option<i64>,
    pub failed: Option<i64>,
    pub service_key: Option<bool>,
    pub keys_left: Option<i64>,
    /// telepy: AI sessions closed, authorizations revoked / detached
    pub ai_sessions: Option<i64>,
    pub revoked: Option<i64>,
    pub detached: Option<i64>,
    /// disconnect: the device was still connected
    pub was_connected: Option<bool>,
    /// watch while active (only in the live notification): the report as it stands, all but whether the device comes back (`service.came_back` and the watch step are still to come), for a client that does not wait for the watch
    #[schema(value_type = Option<Object>)]
    pub report: Option<serde_json::Value>,
}

/// One result line of the device-side removal script
#[derive(ToSchema)]
pub struct TunnelServiceItem {
    /// platform / found / removed / scheduled / needs_root / kept / note / failed / stopscript / launched / done
    #[schema(example = "found")]
    pub kind: String,
    /// What it is about: systemd, systemd-user, launchd, cron, loop, docker, process, script, task, service, run-key, startup, file, unit, key, log, stop…
    #[schema(example = "systemd")]
    pub what: String,
    /// Path, unit name, command line, or the command to run by hand (needs_root)
    pub detail: String,
}

#[derive(ToSchema)]
pub struct TunnelServiceAccount {
    pub account: String,
    #[schema(example = "posix")]
    pub platform: Option<String>,
    #[schema(example = "Linux")]
    pub os: Option<String>,
    pub items: Vec<TunnelServiceItem>,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct TunnelServiceRemoval {
    pub accounts: Vec<TunnelServiceAccount>,
    /// At least one install method or running process was found
    pub found: bool,
    /// A stop script was started on the device
    pub launched: bool,
    /// The device dropped the tunnel by itself afterwards (the service really stopped)
    pub stopped: bool,
    /// …and it came back: something still restarts it
    pub came_back: bool,
}
