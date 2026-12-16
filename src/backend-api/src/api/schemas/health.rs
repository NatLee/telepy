//! 伺服器狀態：健康檢查、carrier 與 IP 資料集、gateway 事件、稽核鏈、統計數字。
//! Server health: checks, carriers and IP datasets, gateway events, the audit chain, stats.

use super::*;

/// `telepy-server doctor` 的一項檢查。/ One `telepy-server doctor` check.
#[derive(ToSchema)]
pub struct HealthCheck {
    /// 穩定的機器 id（前端分組、翻譯用）。/ Stable machine id the frontend groups and translates by.
    #[schema(example = "database")]
    pub id: String,
    #[schema(example = "database")]
    pub name: String,
    /// ok / info / warn / fail
    #[schema(example = "ok")]
    pub status: String,
    pub detail: String,
    /// 結果的指紋（16 hex）：問題一變就變。/ The result's fingerprint (16 hex): changes whenever the problem does.
    #[schema(example = "3f9a0c1e5b7d2a64")]
    pub fingerprint: String,
    /// 對現在這個結果（同一指紋、仍是 warn / fail）的確認。/ An acknowledgement of this exact result.
    pub ack: Option<HealthAck>,
    /// 之前的確認，但結果已經變了。/ An earlier acknowledgement of a result that has changed since.
    pub stale_ack: Option<HealthAck>,
    /// When the result was obtained, only on checks that may reuse an earlier one (audit_log: the background verification); absent = run just now
    #[schema(example = "2026-10-30T01:00:03Z")]
    pub checked_at: Option<String>,
}

/// 管理員對一項檢查的確認。/ An admin's acknowledgement of a check.
#[derive(ToSchema)]
pub struct HealthAck {
    /// 確認的管理員。/ The admin who acknowledged it.
    #[schema(example = "admin")]
    pub by: String,
    #[schema(example = "2026-10-30T01:02:03Z")]
    pub at: String,
    pub note: String,
}

/// `POST /api/site/health/ack`：確認一個 ⚠ / ✗。/ Acknowledge a warning or failure.
#[derive(ToSchema)]
pub struct HealthAckBody {
    #[schema(example = "audit_log")]
    pub check_id: String,
    /// 頁面載入時看到的指紋；結果變了 = 409 `changed`。/ The fingerprint the page showed; a changed result = 409 `changed`.
    pub fingerprint: String,
    /// 1–500 字元（去頭尾空白）。/ 1–500 characters, trimmed.
    pub note: String,
    /// 帳號有第二因素時必填的再驗證證明。/ Re-authentication proof, required once the account has a second factor.
    pub reauth: Option<serde_json::Value>,
}

/// `GET /api/site/health`：伺服器狀態（管理員）。/ The server's health (superusers).
#[derive(ToSchema)]
pub struct ServerHealth {
    pub checks: Vec<HealthCheck>,
    /// 各級的原始筆數（確認過的也算在 warnings / failures 裡）。/ Raw counts per level (acknowledged ones included).
    pub ok: i64,
    pub info: i64,
    pub warnings: i64,
    pub failures: i64,
    /// 已確認的 warn / fail 數。/ Acknowledged warnings and failures.
    pub acknowledged: i64,
    #[schema(example = "2026-10-30T01:02:03Z")]
    pub ran_at: String,
    /// Only in the answer to a re-seal: one record per table re-sealed
    pub resealed: Option<Vec<AuditReseal>>,
}

/// 裝置載體面板：`GET /api/site/carriers`。/ The device carriers panel.
#[derive(ToSchema)]
pub struct CarriersView {
    /// 網站設定 `carrier_auto_update`。/ The `carrier_auto_update` site setting.
    pub auto_update: bool,
    #[schema(example = "https://github.com/NatLee/telepy/releases")]
    pub releases_url: String,
    #[schema(example = "/data/carriers")]
    pub dir: String,
    /// 信任的發行公鑰（`SHA256SUMS.sig` 要是其中一把簽的）。/ The trusted release keys.
    pub keys: Vec<CarrierKey>,
    pub latest: CarrierLatest,
    /// 下一次自動檢查（自動更新開著時）。/ The next automatic check.
    pub next_check_at: Option<String>,
    /// 有一次更新正在跑。/ An update is running.
    pub updating: bool,
    pub targets: Vec<CarrierTarget>,
    /// 最近一次更新（自動或手動；重啟後是 null）。/ The latest run (null after a restart).
    pub last_run: Option<CarrierRun>,
}

#[derive(ToSchema)]
pub struct CarrierKey {
    #[schema(example = "SHA256:l7AJqw88pcWGVuHpiJt1M371JXoyOltlyoxZgBAS+Iw")]
    pub fingerprint: String,
    #[schema(example = "telepy-release")]
    pub comment: String,
}

#[derive(ToSchema)]
pub struct CarrierLatest {
    #[schema(example = "v2.12.0")]
    pub tag: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct CarrierTarget {
    #[schema(example = "aarch64-unknown-linux-musl")]
    pub target: String,
    /// linux | darwin | windows
    pub os: String,
    #[schema(example = "aarch64")]
    pub arch: String,
    /// 快取裡的（沒有 = null）。/ The cached binary (null = none).
    pub cached: Option<CarrierCached>,
    /// 最新版比快取的新。/ The latest release is newer than the cached one.
    pub update_available: bool,
    /// 最近一次抓不到（10 分鐘內）。/ The latest failed fetch (within 10 minutes).
    pub failure: Option<CarrierFailure>,
}

#[derive(ToSchema)]
pub struct CarrierCached {
    /// 從哪個 release 抓的（手動放的 = null）。/ The release it came from (null = placed by hand).
    pub version: Option<String>,
    pub sha256: String,
    pub size: i64,
    pub fetched_at: Option<String>,
}

#[derive(ToSchema)]
pub struct CarrierFailure {
    pub at: String,
    pub error: String,
}

#[derive(ToSchema)]
pub struct CarrierRun {
    pub at: String,
    /// auto | manual
    pub trigger: String,
    pub by: Option<String>,
    pub tag: Option<String>,
    pub updated: Vec<CarrierUpdated>,
    pub current: Vec<String>,
    /// `[target, error]` 的清單。/ `[target, error]` pairs.
    #[schema(value_type = Vec<Vec<String>>)]
    pub failed: Vec<serde_json::Value>,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct CarrierUpdated {
    pub target: String,
    pub from: Option<String>,
    /// missing | release | manual
    pub was: String,
}

/// `POST /api/site/carriers/update` 的 body。/ The update request.
#[derive(ToSchema)]
pub struct CarriersUpdateRequest {
    /// 只更新這些平台；沒給 = 全部。/ Only these platforms; omitted = every platform.
    pub targets: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct CarriersUpdateResponse {
    pub run: CarrierRun,
    pub carriers: CarriersView,
}

/// GeoIP（DB-IP Lite）與網卡廠商表（IEEE OUI）。/ The GeoIP and NIC vendor data.
#[derive(ToSchema)]
pub struct DatasetsView {
    /// 網站設定 `datasets_auto_update`。/ The `datasets_auto_update` site setting.
    pub auto_update: bool,
    /// country、asn、oui 三項。/ The three items: country, asn, oui.
    pub items: Vec<DatasetItem>,
    #[schema(example = "/data/geoip")]
    pub geoip_dir: String,
    #[schema(example = "/data/oui")]
    pub oui_dir: String,
    pub sources: DatasetSources,
    /// 上次看（自動或手動）。/ The latest check (automatic or manual).
    pub checked_at: Option<String>,
    pub next_check_at: Option<String>,
    pub updating: bool,
    /// 最近一次更新（重啟後是 null）。/ The latest run (null after a restart).
    pub last_run: Option<DatasetRun>,
    pub attribution: String,
    /// 廠商表幾天重抓一次。/ How many days before the vendor table is fetched again.
    #[schema(example = 30)]
    pub refresh_days: i64,
}

#[derive(ToSchema)]
pub struct DatasetItem {
    /// country | asn | oui
    #[schema(example = "country")]
    pub id: String,
    /// Telepy 管的那個檔。/ The file Telepy manages.
    #[schema(example = "/data/geoip/dbip-country-lite.mmdb")]
    pub path: String,
    pub present: bool,
    pub size: Option<i64>,
    pub modified: Option<String>,
    /// DB-IP：哪個月的。/ DB-IP: which month.
    #[schema(example = "2026-11")]
    pub release: Option<String>,
    /// 後端現在用的檔：`{file, source, built}`（可能是 MaxMind 的）；沒資料 = null。/ The file in use (may be MaxMind's).
    pub in_use: Option<serde_json::Value>,
    /// 廠商表：讀進來幾個廠商。/ Vendor table: how many vendors are loaded.
    pub vendors: Option<i64>,
    /// 自動更新現在會去抓它。/ The automatic update would fetch it now.
    pub due: bool,
    /// 最近一次失敗：`{at, error}`。/ The latest failure.
    pub failure: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct DatasetSources {
    #[schema(example = "https://download.db-ip.com/free")]
    pub dbip: String,
    #[schema(example = "https://standards-oui.ieee.org/oui/oui.csv")]
    pub oui: String,
}

#[derive(ToSchema)]
pub struct DatasetRun {
    pub at: String,
    /// auto | manual
    pub trigger: String,
    pub by: Option<String>,
    pub items: Vec<DatasetRunItem>,
}

#[derive(ToSchema)]
pub struct DatasetRunItem {
    /// country | asn | oui
    pub id: String,
    /// updated | current | failed
    pub outcome: String,
    /// 換掉的是哪個月 / 哪天的。/ The month / date it replaced.
    pub from: Option<String>,
    pub to: Option<String>,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct DatasetsUpdateRequest {
    /// 只更新這幾項（country / asn / oui）；沒給 = 全部。/ Only these items; omitted = all three.
    pub items: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct DatasetsUpdateResponse {
    pub run: DatasetRun,
    pub datasets: DatasetsView,
}

// ---------------------------------------------------------------- logs / audit

#[derive(ToSchema)]
pub struct GatewayEvent {
    pub id: i64,
    pub at: String,
    #[schema(example = "accepted")]
    pub event: String,
    pub peer: Option<String>,
    pub port: Option<i64>,
    pub tunnel_id: Option<i64>,
    /// 隧道還在時的名稱。/ The tunnel's name while it exists.
    pub tunnel_name: Option<String>,
    pub message: String,
}

#[derive(ToSchema)]
#[schema(description = "A tunnel and its owner, for the admin section's filters")]
pub struct AdminTunnel {
    pub id: i64,
    pub name: String,
    pub reverse_port: i64,
    pub owner: AdminTunnelOwner,
}

#[derive(ToSchema)]
pub struct AdminTunnelOwner {
    pub id: i64,
    pub username: Option<String>,
}

#[derive(ToSchema)]
#[schema(description = "Hash-chain verification of one audit table")]
pub struct AuditTableReport {
    #[schema(example = "telepy_gateway_event")]
    pub table: String,
    pub ok: bool,
    /// Hashed rows walked
    pub checked: i64,
    pub first_id: Option<i64>,
    pub last_id: Option<i64>,
    /// Rows written before the chain existed (NULL hash), not counted as breaks
    pub unhashed_before: i64,
    /// First row id where the chain or an outside checkpoint does not match
    pub broken_at: Option<i64>,
    /// hash_mismatch | link_mismatch | missing_hash | checkpoint_mismatch | checkpoint_missing
    #[schema(example = "hash_mismatch")]
    pub reason: Option<String>,
    /// Lines of audit-anchors.log for rows that are still present (or should be)
    pub checkpoints_checked: i64,
    pub checkpoints_mismatched: i64,
    /// The chain's own first issue (hash_mismatch | link_mismatch | missing_hash)
    pub chain_broken_at: Option<i64>,
    pub chain_reason: Option<String>,
    /// Rows that break the chain
    pub chain_issues: i64,
    /// First mismatch with audit-anchors.log (checkpoint_mismatch | checkpoint_missing)
    pub checkpoint_broken_at: Option<i64>,
    pub checkpoint_reason: Option<String>,
    /// Lines of audit-anchors.log written by another database (restored / replaced), not compared
    pub checkpoints_foreign: i64,
    /// Lines of audit-anchors.log set aside by a re-seal, not compared
    pub checkpoints_retired: i64,
    /// The table's latest re-seal
    pub last_reseal: Option<AuditReseal>,
}

/// 審計鏈的一次重新封存（一張表）。/ One table of one re-seal of the audit chain.
#[derive(ToSchema)]
pub struct AuditReseal {
    /// Shared by the tables re-sealed together; the matching line in audit-anchors.log carries it as `reseal`
    #[schema(example = "9c1f0a3b5e7d2468")]
    pub reseal_id: String,
    #[schema(example = "2026-10-30T01:02:03Z")]
    pub at: String,
    #[schema(example = "telepy_gateway_event")]
    pub table: String,
    /// The chain head afterwards (0 = no hashed rows)
    pub row_id: i64,
    /// Rows whose prev_hash / hash were rewritten, and the first one
    pub rehashed: i64,
    pub from_row: Option<i64>,
    /// audit-anchors.log lines set aside
    pub retired: i64,
    /// The problem it covered, in the doctor's words
    #[schema(example = "telepy_gateway_event: checkpoint at row 58 (checkpoint_mismatch)")]
    pub problem: String,
    pub user_id: Option<i64>,
    #[schema(example = "admin")]
    pub username: String,
    pub note: String,
}

/// 一張表的驗證結果加上重新封存的試算。/ One table's verification plus what re-sealing would do.
#[derive(ToSchema)]
pub struct AuditResealTable {
    #[schema(inline)]
    #[serde(flatten)]
    pub report: AuditTableReport,
    /// The doctor's words for a failing table, null when intact
    pub problem: Option<String>,
    /// Rows re-sealing would re-hash, and the first one
    pub rehash: i64,
    pub from_row: Option<i64>,
    /// audit-anchors.log lines re-sealing would set aside
    pub retire: i64,
}

/// `GET /api/site/health/audit`：審計鏈現況與重新封存的試算（管理員）。/ The audit log now and the re-seal dry run.
#[derive(ToSchema)]
pub struct AuditResealPlan {
    /// The audit-log check's status: ok / warn (cannot verify) / fail
    #[schema(example = "fail")]
    pub status: String,
    /// Send it back to re-seal; a different one now = 409 `changed`
    pub fingerprint: String,
    pub detail: String,
    /// Only a failing audit log can be re-sealed
    pub can_reseal: bool,
    /// Empty when verification itself failed
    pub tables: Vec<AuditResealTable>,
    /// Earlier re-seals, newest first (at most 1000 records, one per table)
    pub reseals: Vec<AuditReseal>,
    /// Whether this server writes audit-anchors.log
    pub anchors_file: bool,
}

/// `POST /api/site/health/audit/reseal`：重新封存審計鏈。/ Re-seal the audit chain.
#[derive(ToSchema)]
pub struct AuditResealBody {
    /// The audit-log fingerprint the page showed
    pub fingerprint: String,
    /// 1–500 characters, trimmed: what happened
    pub note: String,
    /// Re-authentication proof, required once the account has a second factor
    pub reauth: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct AuditVerifyReport {
    pub ok: bool,
    pub tables: Vec<AuditTableReport>,
}

/// `GET /api/site/health/stats`：伺服器狀態頁的數字（管理員）。/ The Server health page's numbers (superusers).
#[derive(ToSchema)]
pub struct ServerStats {
    pub server: ServerStatsServer,
    pub tunnels: ServerStatsTunnels,
    pub gateway: ServerStatsGateway,
    pub sessions: ServerStatsSessions,
    pub users: ServerStatsUsers,
    pub storage: ServerStatsStorage,
    pub activity: ServerStatsActivity,
    pub webhooks: ServerStatsWebhooks,
}

#[derive(ToSchema)]
pub struct ServerStatsServer {
    /// 發行版建置蓋上的版本；本機建的是 null。/ The release version stamped at build time; null for local builds.
    #[schema(example = "2.9.0")]
    pub version: Option<String>,
    /// When this backend process started
    #[schema(example = "2026-10-30T01:02:03Z")]
    pub started_at: String,
    pub uptime_secs: i64,
    #[schema(example = "2026-10-30T05:06:07Z")]
    pub now: String,
}

/// Tunnels per health, the same classification as list items' `health`
#[derive(ToSchema)]
pub struct ServerStatsTunnels {
    pub total: i64,
    pub online: i64,
    pub degraded: i64,
    pub offline: i64,
    pub never: i64,
}

#[derive(ToSchema)]
pub struct ServerStatsGateway {
    /// Authenticated SSH connections to the gateway now (devices and laptops)
    pub connections: i64,
    /// Registered reverse forwards now
    pub forwards: i64,
}

#[derive(ToSchema)]
pub struct ServerStatsSessions {
    pub total: i64,
    pub by_kind: ServerStatsSessionKinds,
}

/// Live sessions per presence kind (every kind is present, 0 when none)
#[derive(ToSchema)]
pub struct ServerStatsSessionKinds {
    pub terminal: i64,
    pub files: i64,
    pub browser: i64,
    pub desktop: i64,
    pub rustdesk: i64,
    /// A laptop's ssh through the gateway
    pub ssh: i64,
    /// Watching someone's web terminal
    pub watch: i64,
    /// MCP agent SSH sessions
    pub ai: i64,
}

#[derive(ToSchema)]
pub struct ServerStatsUsers {
    pub total: i64,
    pub active: i64,
    /// Active superusers
    pub admins: i64,
    /// Distinct accounts with a successful sign-in in the last 24 hours
    pub signed_in_24h: i64,
}

#[derive(ToSchema)]
pub struct ServerStatsStorage {
    pub db_bytes: i64,
    /// The SQLite write-ahead log (0 when absent)
    pub wal_bytes: i64,
    /// The data directory's filesystem; null when it can't be read
    pub data_dir: Option<ServerStatsDisk>,
    /// Sum of `DATA_DIR/recordings`; null when unreadable
    pub recordings_bytes: Option<i64>,
    /// The walk stopped after 20000 entries, so `recordings_bytes` is a lower bound
    pub recordings_truncated: bool,
    /// Sum of `LOG_ROOT`; null when unreadable
    pub logs_bytes: Option<i64>,
    pub logs_truncated: bool,
    /// Sum of `CARRIER_DIR` (the cached device carriers, every platform); null when unreadable
    pub carriers_bytes: Option<i64>,
    pub carriers_truncated: bool,
    /// Sum of `GEOIP_DIR` (the IP location / network databases); null when unreadable
    pub geoip_bytes: Option<i64>,
    pub geoip_truncated: bool,
    /// Sum of `OUI_DIR` (the NIC vendor list); null when unreadable
    pub oui_bytes: Option<i64>,
    pub oui_truncated: bool,
}

#[derive(ToSchema)]
pub struct ServerStatsDisk {
    #[schema(example = "/data")]
    pub path: String,
    pub free_bytes: i64,
    pub total_bytes: i64,
}

/// The last 24 hours in hourly buckets, oldest first; bucket i covers [hours[i], hours[i] + 1 h)
#[derive(ToSchema)]
pub struct ServerStatsActivity {
    /// Each bucket's start (24, RFC 3339 Z)
    pub hours: Vec<String>,
    pub gateway_events: Vec<i64>,
    /// Gateway events of the Logs page's "needs attention" kinds (refused, failed_publickey, invalid_user, expired_key, host_key_mismatch, claim_*, device_warning, degraded, step_up_required, command_blocked)
    pub gateway_problems: Vec<i64>,
    pub sign_ins: Vec<i64>,
    pub sign_ins_failed: Vec<i64>,
    /// Delegated (API token / CLI sign-in) calls from the call log
    pub api_calls: Vec<i64>,
    /// Calls with status >= 400 or an error
    pub api_errors: Vec<i64>,
}

#[derive(ToSchema)]
pub struct ServerStatsWebhooks {
    pub total: i64,
    pub enabled: i64,
    pub paused: i64,
    /// Webhooks with a failed (non-test) delivery in the last 24 hours
    pub failing_recent: i64,
}
