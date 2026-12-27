//! SSH 設定檔與裝置端腳本、一次性 token。
//! SSH config files, device-side scripts and one-time tokens.

use super::*;

// ---------------------------------------------------------------- scripts

#[derive(ToSchema)]
pub struct ConfigResponse {
    pub config: String,
    pub usernames: Vec<UsernameEntry>,
    /// 伺服器區塊（`Host telepy-<網域>-<port>`）的連線資訊。/ Where the server stanza points.
    pub server: ConfigServer,
    /// config 裡每個裝置 Host 區塊（依 username_ids 篩選後）。/ One entry per device Host stanza in `config`.
    pub hosts: Vec<ConfigHost>,
    /// 隧道的預設帳號（你能用時），否則 null。/ The tunnel's default account when you may use it, else null.
    pub default_username_id: Option<i64>,
    /// 你的裝置別名前綴（個人設定 `ssh_alias_prefix`，空 = 不加）。/ Your device alias prefix (empty = none).
    pub alias_prefix: String,
    #[schema(example = 10022)]
    pub reverse_port: i64,
    /// Lines to save as `known_hosts_path` on your computer (`<alias> <type> <base64>`): one per gateway host key, then one per pinned host key of each device in the config (alias `<server alias>-device-<tunnel id>`, the device stanza's `HostKeyAlias`); empty when nothing is known
    pub known_hosts: String,
    #[schema(example = "~/.ssh/telepy_known_hosts")]
    pub known_hosts_path: String,
    /// ssh (the default) | auto | websocket, as requested with ?transport=
    pub transport: String,
    /// The gateway's WebSocket address (`wss://host/ws/gateway/`)
    pub ws_url: String,
    /// Where the prebuilt telepy-carrier the server stanza's ProxyCommand runs comes from: add `/<target>` (`aarch64-apple-darwin`, `x86_64-pc-windows-msvc`…)
    #[schema(example = "https://telepy.example.com/api/join/carrier")]
    pub carrier_url: String,
    #[schema(example = "~/.ssh/telepy-carrier")]
    pub carrier_path: String,
}

/// `GET /tunnels/server/config`：多台裝置一次。/ Several devices at once.
#[derive(ToSchema)]
pub struct BulkConfigResponse {
    /// 一個伺服器區塊 + 每台裝置的區塊。/ One server stanza plus every listed device's stanzas.
    pub config: String,
    pub server: ConfigServer,
    /// default = 每台一個 Host（隧道預設帳號）；all = 每個帳號一個。/ default = one Host per device; all = one per account.
    #[schema(example = "default")]
    pub accounts: String,
    /// 你的裝置別名前綴（個人設定 `ssh_alias_prefix`，空 = 不加）。/ Your device alias prefix (empty = none).
    pub alias_prefix: String,
    /// 寫進 config 的裝置，依名稱排序。/ The devices in `config`, sorted by name.
    pub tunnels: Vec<BulkConfigTunnel>,
    /// 看得到但沒有可用帳號的裝置。/ Devices you can see but have no login account on.
    pub skipped: Vec<BulkConfigSkipped>,
    /// As in the single config: the gateway's host keys, then every listed device's pinned host keys
    pub known_hosts: String,
    #[schema(example = "~/.ssh/telepy_known_hosts")]
    pub known_hosts_path: String,
    /// ssh (the default) | auto | websocket
    pub transport: String,
    pub ws_url: String,
    pub carrier_url: String,
    #[schema(example = "~/.ssh/telepy-carrier")]
    pub carrier_path: String,
}

#[derive(ToSchema)]
pub struct BulkConfigTunnel {
    pub id: i64,
    #[schema(example = "my-pi")]
    pub name: String,
    pub reverse_port: i64,
    /// 這台的 Host 區塊。/ This device's Host stanzas.
    pub hosts: Vec<ConfigHost>,
    /// 我在這台能用的帳號。/ The accounts I may use here.
    pub usernames: Vec<serde_json::Value>,
    /// 隧道的預設帳號（你能用時）。/ The tunnel's default account when you may use it.
    pub default_username_id: Option<i64>,
    /// 這台的帳號是 `pick` 指定的。/ This device's accounts came from `pick`.
    pub picked: bool,
}

#[derive(ToSchema)]
pub struct BulkConfigSkipped {
    pub id: i64,
    pub name: String,
    /// no_accounts
    #[schema(example = "no_accounts")]
    pub reason: String,
}

#[derive(ToSchema)]
pub struct ConfigServer {
    /// `telepy-<網域>-<port>`，與 HostKeyAlias 相同，每台 Telepy 各自一個。/ Same as the HostKeyAlias; one per Telepy server.
    #[schema(example = "telepy-telepy.example.com-24242")]
    pub alias: String,
    /// 舊版共用的別名；安裝指令只在它確定屬於這台、又沒有區塊再用時拿掉。/ The old shared alias, cleaned up when safe.
    #[schema(example = "telepy-ssh-server")]
    pub legacy_alias: String,
    #[schema(example = "telepy.example.com")]
    pub host: String,
    /// REVERSE_SERVER_SSH_PORT（未設定時是空字串）。/ REVERSE_SERVER_SSH_PORT (empty string when unset).
    #[schema(example = "24242")]
    pub port: String,
}

#[derive(ToSchema)]
pub struct ConfigHost {
    #[schema(example = "my-pi")]
    pub alias: String,
    #[schema(example = "root")]
    pub username: String,
    pub username_id: i64,
    /// 這個字在裝了這份設定的電腦上還有別的意思時才有：`address`（ssh 把它讀成位址）、`localhost`、`listed`（在管理員
    /// 「不給通道用的名稱」名單上）。問的是寫進去的別名（含你的前綴），不是通道的名稱。
    /// Present only when the word means something else on a computer this config is installed on: `address` (ssh
    /// reads it as an address), `localhost`, or `listed` (on the administrators' list of names no tunnel is given).
    /// Asked of the alias as written (your prefix included), not of the tunnel's name.
    #[schema(example = "listed")]
    pub also: Option<String>,
}

#[derive(ToSchema)]
pub struct ScriptResponse {
    pub script: String,
    #[schema(example = "bash")]
    pub language: String,
}

#[derive(ToSchema)]
pub struct OneTimeTokenRequest {
    pub server_id: i64,
    pub ssh_port: i64,
    #[schema(example = "autossh")]
    pub script_type: String,
    pub key_path: Option<String>,
    pub username_id: Option<i64>,
    /// `ssh` (default, port 24242) or `websocket` (the tunnel rides inside a WebSocket on the web port; ssh, autossh and systemd scripts only)
    pub transport: Option<String>,
}

#[derive(ToSchema)]
pub struct OneTimeToken {
    pub token: String,
    pub url: String,
    /// 通道在裝置上的安裝代號（下載的檔案與 compose 專案用它取名）。/ The tunnel's install id on the device (the
    /// downloaded file and the compose project are named after it).
    #[schema(example = "k7m2q9xd")]
    pub install_id: String,
}
