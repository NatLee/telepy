//! 站台設定，以及 SSH 名稱檢查（`api::ssh_host`）與 PROXY protocol 來源（`api::address_sources`）。
//! Site settings, plus the SSH name check (`api::ssh_host`) and PROXY protocol sources (`api::address_sources`).

use super::*;

#[derive(ToSchema)]
pub struct SiteSettingsResponse {
    /// Current values keyed by setting name (empty for non-admins)
    #[schema(value_type = Object)]
    pub values: serde_json::Value,
    /// `{field: {label, description, type}}`（`choice` 另有 `choices`）/ `choice` fields also carry `choices`
    #[schema(value_type = Object)]
    pub meta: serde_json::Value,
    /// 可被環境變數蓋過的鍵 → `{var, set, value}`；`set` = 環境變數有設（它說了算，欄位鎖住），`value` = 它的值（沒設 = null）。
    /// `values` 是存的值；生效的值 = `set` 時的 `value`，否則 `values`。
    /// Env-backed keys → `{var, set, value}`: `set` = the variable is present and non-blank (it wins; the field is
    /// locked), `value` = its value (null when unset). `values` holds the saved value; in effect = `value` when `set`.
    #[schema(value_type = Object, example = json!({"client_ip_hops": {"var": "TRUSTED_PROXY_HOPS", "set": true, "value": "auto"}, "server_public_url": {"var": "PUBLIC_URL", "set": false, "value": null}}))]
    pub env: serde_json::Value,
}

/// `GET /api/site/ssh-host`：網頁與 SSH 的名稱各解析到哪裡、有沒有走 Cloudflare 的代理（管理員）。
/// Where the web and SSH names resolve and whether either sits on Cloudflare's proxy (superusers).
#[derive(ToSchema)]
pub struct SshHostCheck {
    pub ssh: SshHostName,
    pub web: SshHostName,
    /// SSH 與網頁是同一個名稱。/ SSH and the web use the same name.
    pub same: bool,
    /// `local` / `unresolved` / `ssh_proxied`（裝置連不到）/ `split` / `same` / `separate`。
    #[schema(example = "split")]
    pub verdict: String,
}

#[derive(ToSchema)]
pub struct SshHostName {
    #[schema(example = "telepy-ssh.example.com")]
    pub host: String,
    #[schema(example = json!(["203.0.113.10"]))]
    pub addresses: Vec<String>,
    /// 有位址落在 Cloudflare 的範圍。/ An address is in Cloudflare's ranges.
    pub cloudflare: bool,
    /// 解析失敗的原因。/ Why the lookup failed.
    pub error: Option<String>,
    /// SSH：gateway 對外的 port。/ SSH only: the gateway's public port.
    #[schema(example = "56767")]
    pub port: Option<String>,
    /// SSH：`env` / `setting` / `web`（沒另外設，跟網頁同一個）。/ SSH only: where the name comes from.
    #[schema(example = "env")]
    pub source: Option<String>,
    /// 網頁：`public_url` / `request`。/ Web only: where the name comes from.
    pub from: Option<String>,
    /// 網頁：這次請求帶著 Cloudflare 的標頭。/ Web only: this request carried Cloudflare's headers.
    pub via_cloudflare: Option<bool>,
    /// 網頁：DNS 或標頭顯示走 Cloudflare 的代理。/ Web only: DNS or headers say it is proxied by Cloudflare.
    pub proxied: Option<bool>,
}

/// `GET /api/site/address-sources`：「PROXY protocol 來源」的選項（管理員）。/ Options for PROXY protocol sources (superusers).
#[derive(ToSchema)]
pub struct AddressSources {
    /// gateway 從何時開始記（後端啟動的時間）。/ When the gateway started counting (backend start).
    #[schema(example = "2026-10-30T01:02:03Z")]
    pub since: String,
    /// 送過 PROXY header、內網或已列出的位址，送過 header 的在前。/ Header senders, private and listed addresses; header senders first.
    pub peers: Vec<AddressSourcePeer>,
    /// 其他公網位址（裝置或掃描器）的數量，不列出。/ How many other public addresses (devices or scanners) were seen, not listed.
    pub other_public: u64,
    pub presets: Vec<AddressSourcePreset>,
}

#[derive(ToSchema)]
pub struct AddressSourcePeer {
    #[schema(example = "10.0.0.5")]
    pub ip: String,
    /// public / private / loopback / link_local / shared_nat / reserved
    #[schema(example = "private")]
    pub scope: String,
    /// 送了資料的連線數。/ Connections that sent data.
    pub connections: u64,
    /// 其中開頭是 PROXY protocol header 的。/ Of those, the ones that began with a PROXY protocol header.
    pub proxy_headers: u64,
    pub first_at: String,
    pub last_at: String,
    pub last_header_at: Option<String>,
    /// 現在是不是 PROXY protocol 來源（沒列出的 header 從不被讀）。/ Whether it is a source now (an unlisted one's header is never read).
    pub listed: bool,
}

#[derive(ToSchema)]
pub struct AddressSourcePreset {
    /// loopback / private / cloudflare
    #[schema(example = "private")]
    pub id: String,
    pub cidrs: Vec<String>,
}
