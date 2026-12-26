//! 執行期設定：來自環境變數（其中幾個也能在網站設定裡改，見 `server_settings`），變數名與 Django 版一致（compose 不用改）。
//! Runtime configuration from environment variables; names match the Django backend so the
//! existing compose/.env keep working unchanged.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Django settings.py 裡硬編碼的 SECRET_KEY。沿用它是為了讓切換當下既有 JWT 不失效；
/// 正式環境請用 `SECRET_KEY` 環境變數覆蓋（啟動時會對預設值發出警告）。
/// The hard-coded Django SECRET_KEY, kept as the default so existing JWTs stay valid across the
/// cutover. Override with the SECRET_KEY env var in production (a warning is logged otherwise).
pub const DJANGO_DEFAULT_SECRET_KEY: &str =
    "django-insecure-uye!=@*gjois#e#8u*3law8=d4^&5s0sh-w*+r3_%+x5tn$lru";

#[derive(Clone, Debug)]
pub struct Config {
    pub debug: bool,
    pub bind: String,
    pub secret_key: String,
    pub secret_key_is_default: bool,
    /// 金鑰從哪裡來（環境變數 / 檔案 / 剛產生 / 還是舊預設值）。/ Where the key came from.
    pub secret_key_source: crate::secret_key::Source,
    /// settings.REVERSE_SERVER_SSH_PORT 在 Django 是「字串」(env 原文)，create-key 回應裡的 `port`
    /// 也是字串；這裡保留原文以維持回應形狀。/ Kept as the raw string: the create-key response
    /// echoes it verbatim (Django returned the env string, not an int).
    pub reverse_server_ssh_port: String,
    pub web_server_port: Option<String>,
    pub server_domain: Option<String>,
    /// 對外的 base URL（例 `https://telepy.example.com`）：OAuth issuer 與 MCP resource 由它決定；沒設就依
    /// X-Forwarded-* / Host 推導。這裡只是 `PUBLIC_URL` 環境變數；用的地方讀 [`Config::public_base`]（環境變數 →
    /// 網站設定 → 沒有）。/ Only the PUBLIC_URL variable; consumers read [`Config::public_base`] (env → site setting).
    pub public_url: Option<String>,
    /// SSH_SERVER_DOMAIN：裝置與筆電的 SSH 連到這個名稱（空 = 跟網頁同一個）。/ The host devices' and laptops' SSH dial (blank = the web host).
    pub ssh_server_domain: Option<String>,
    /// `PROXY_URL`：裝置代理對外的標準代理位址（可在網站設定改）。/ The device proxy's public proxy address (also a site setting).
    pub proxy_url: Option<String>,
    /// `PROXY_BIND`：標準 HTTP 代理入口聽在哪裡（例 `0.0.0.0:8444`）；沒設 = 不開，代理只走 `/ws/proxy/`。只能在環境變數設。
    /// Where the standard HTTP proxy endpoint listens (e.g. `0.0.0.0:8444`); unset = none, the proxy only rides
    /// `/ws/proxy/`. Environment only.
    pub proxy_bind: Option<String>,
    /// `PROXY_TLS_CERT` / `PROXY_TLS_KEY`：PEM 檔；兩個都給 = 代理入口自己做 TLS，否則是明文（前面要有東西做 TLS）。
    /// PEM files; with both the endpoint terminates TLS itself, otherwise it is plain (something in front must do TLS).
    pub proxy_tls_cert: Option<String>,
    pub proxy_tls_key: Option<String>,
    /// `SOCIAL_GOOGLE_CLIENT_ID`；用的地方讀 [`Config::google_client`]。/ The variable; consumers read `google_client`.
    pub google_client_id: Option<String>,
    pub internal_api_token: String,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub log_root: PathBuf,
    /// `LOG_LEVEL`（有設才有）；生效的等級看 [`Config::log_level_effective`]。/ The variable; see `log_level_effective`.
    pub log_level: Option<String>,
    pub ssh_logs_path: PathBuf,
    /// settings.VALID_REGISTER_DOMAINS fallback when the site setting is blank.
    pub default_register_domains: Vec<String>,
    /// Asia/Taipei (+08:00, no DST) — DRF serialised datetimes in TIME_ZONE.
    pub tz_offset_minutes: i32,
    pub project_name: String,
    /// 自己的 hostname（kasm-browser 經 telepy-network 連回 SOCKS 代理用）。
    pub hostname: String,
    // --- remote browser / kasm ---
    pub kasm_api: String,
    pub kasm_host: String,
    pub kasm_ws_user: String,
    pub kasm_ws_password: String,
    pub kasm_ws_scheme: String,
    pub kasm_ws_path: String,
    pub kasm_ws_subprotocol: String,
    pub remote_browser_gc: bool,
    // --- remote desktop / guacd ---
    /// guacd 的 `host:port`。/ guacd address.
    pub guacd_addr: String,
    /// guacd 連回後端的主機名稱（預設 = 自己的 hostname）。/ Host name guacd dials back to (default: our hostname).
    pub desktop_callback_host: String,
    /// OpenSSH 客戶端執行檔（測試可換成假程式）。/ The ssh client binary (swappable in tests).
    pub ssh_binary: String,
    /// Swagger UI + /api/openapi.json，登入後可見（OPENAPI_ENABLED=false 可關）；None = 環境變數沒設，看網站設定。
    /// Login-gated API docs; None = the variable is unset, the site setting decides ([`Config::openapi_on`]).
    pub openapi_enabled: Option<bool>,
    // --- in-process SSH gateway ---
    pub gateway_bind: String,
    /// 有 host key 就有 gateway；沒有 = 沒有裝置連得進來，也連不到任何裝置（只有這一條路）。/ With host keys there is a
    /// gateway; without, no device can connect and none can be reached (there is no other way).
    pub gateway_host_keys_dir: Option<PathBuf>,
    pub gateway_user: String,
    pub gateway_max_connections: usize,
    pub gateway_login_grace: Duration,
    /// 連上來之後最多多久要送出 SSH 版本那一行（真的 ssh 一連上就送）；之後的金鑰交換與認證看 `gateway_login_grace`。
    /// How long a connection may take to send its SSH version line (a real ssh sends it at once); the key exchange
    /// and the authentication after it are bounded by `gateway_login_grace`.
    pub gateway_banner_timeout: Duration,
    /// Telepy 要關一條連線時（例如登入時限到了、通道換了主人、交接取消、金鑰不在了、帳號不能再用個人金鑰），說了為什麼之後，給對方多久自己走；
    /// 還在就由這一邊關掉（`Gateway::close`）。`GATEWAY_CLOSE_LEAVE_SECS`，見 [`close_leave`]。
    /// When Telepy closes a connection (for example the time to sign in is over, a tunnel changed hands, a handover was
    /// cancelled, its key is gone, its account may no longer use personal keys): how long the other end has to leave by itself once it was told why; still there, this side
    /// closes it (`Gateway::close`). `GATEWAY_CLOSE_LEAVE_SECS`, see [`close_leave`].
    pub gateway_close_leave: Duration,
    /// 一個來源位址（IPv6 = /64）同時最多幾條還沒認證的連線。/ Unauthenticated connections at once from one
    /// source address (an IPv6 /64).
    pub gateway_preauth_per_source: usize,
    /// 所有來源加起來同時最多幾條還沒認證的連線（過半開始隨機提早丟）。/ Unauthenticated connections at once over
    /// all sources (random early drop starts at half).
    pub gateway_preauth_max: usize,
    pub gateway_probe_interval: Duration,
    /// gateway 前面送 PROXY protocol header 的 L4 代理（IP / CIDR，逗號分隔）；空 = 不啟用。
    /// L4 proxies in front of the gateway that send a PROXY protocol header (IPs / CIDRs); empty = off.
    /// None = 環境變數沒設（看網站設定，[`Config::proxy_protocol_from`]）。/ None = unset; see `proxy_protocol_from`.
    pub gateway_proxy_protocol_from: Option<String>,
    /// 每次裝置連上時登入問一次它的 hostname / 內網 / 公網 IP（`DEVICE_PROBE=false` 關閉）。
    /// Ask each device for its hostname / LAN / public IP once per connection (DEVICE_PROBE=false turns it off).
    /// None = 環境變數沒設（[`Config::device_probe_on`]）。/ None = unset; see `device_probe_on`.
    pub device_probe: Option<bool>,
    // --- client IP (sign-in history, presence) ---
    /// 後端前面的可信反向代理：`auto`（預設）= X-Forwarded-For 右邊的每一段內部位址都是代理，取第一個公網位址
    /// （Traefik、前面的 Nginx Proxy Manager 都在內網，不必數）；數字 = 從右邊跳過固定這麼多段（含 Traefik；
    /// 只有 Traefik = 1，前面再一層 TLS 代理 = 2）。數字設太大會讓客戶端能偽造 IP。
    /// Trusted reverse proxies in front of the backend: `auto` (default) = every internal address at the right of
    /// X-Forwarded-For is a proxy, the first public one is the visitor (Traefik and an upstream Nginx Proxy
    /// Manager sit on internal addresses, so nothing to count); a number = skip exactly that many entries
    /// (Traefik included: 1 = Traefik only, 2 = plus an upstream TLS proxy). Too high lets clients spoof it.
    /// None = 環境變數沒設（看網站設定，[`Config::client_ip_hops`]）。/ None = unset; see `client_ip_hops`.
    pub trusted_proxy_hops: Option<crate::client_ip::Hops>,
    /// 直接採用這個標頭當來源 IP（例 `CF-Connecting-IP`）；只在上游一定會覆寫它時設定。這裡只是環境變數，生效的值看
    /// [`Config::client_ip_header_name`]。/ Trusted client-IP header (the variable only; see `client_ip_header_name`).
    pub client_ip_header: Option<String>,
    /// 離線 GeoIP 資料庫所在目錄（DB-IP Lite / GeoLite2 mmdb）；沒有檔案就不顯示國家 / ISP。/ GeoIP database directory.
    pub geoip_dir: PathBuf,
    /// 裝置端載體（`telepy-carrier` 各平台的 binary）的快取目錄（`CARRIER_DIR`，預設 `<DATA_DIR>/carriers`）。/ Device carrier cache.
    pub carrier_dir: PathBuf,
    /// 載體從哪個 release 頁抓（`TELEPY_RELEASES_URL`，鏡像用）。/ Where carriers are fetched from (a mirror for offline sites).
    pub releases_url: String,
    /// 換掉內建的發行公鑰（`TELEPY_RELEASE_KEYS`，自己重簽的鏡像用）；None = 內建的。/ Replaces the built-in release keys.
    pub release_keys: Option<String>,
    /// IEEE OUI 廠商表的目錄（`oui.csv`）。/ Directory with IEEE's oui.csv.
    pub oui_dir: PathBuf,
    // --- WebSocket liveness (terminal / file manager / remote browser) ---
    /// 每隔多久送一次 WebSocket Ping（瀏覽器自動回 Pong，背景分頁也一樣）。/ How often the server pings.
    pub ws_ping_interval: Duration,
    /// Ping 送出後這麼久什麼都沒收到、或一個 frame 這麼久送不出去 = 對方已經不在（睡眠、換網路、代理斷線），
    /// 結束連線並移出「使用中」。/ No answer to a ping (or a send stuck) this long = the client is gone.
    pub ws_peer_timeout: Duration,
    /// 轉送的一頭結束後，另一頭最多能安靜多久（`relay::HALF_CLOSED`）。不讀環境變數；測試把它縮短，只影響自己那個 app。
    /// How long the other side of a relay may stay silent once one side has ended (`relay::HALF_CLOSED`). Not read
    /// from the environment; a test shortens it for its own app only.
    pub relay_half_closed: Duration,
    /// 改名／重裝時，新服務連上來當備援最多等多久（`device_install::STANDBY_WAIT`）。不讀環境變數，同上。
    /// How long a rename / reinstall waits for the new service to connect as the standby (`device_install::STANDBY_WAIT`).
    /// Not read from the environment, as above.
    pub standby_wait: Duration,
    /// 向裝置開 session / direct-tcpip channel 最多等多久（`ssh::open::SESSION_OPEN` / `DIRECT_OPEN`）。不讀環境變數，同上。
    /// How long a session / direct-tcpip open to a device may wait (`ssh::open`). Not read from the environment, as above.
    pub device_session_open: Duration,
    pub device_direct_open: Duration,
    /// 網站設定裡存的伺服器設定（記憶體快照，所有 clone 共用）。/ The saved server settings, shared by every clone.
    pub live: crate::server_settings::Live,
}

/// `GATEWAY_CLOSE_LEAVE_SECS` 怎麼讀（純函式）：沒設、或不是整數 = 3 秒；0 = 說完就關（對方多半來不及看到原因）；
/// 最多 60 秒，再大的數字（大到讀不進來的也算）都是 60。
/// 這段時間裡那條連線已經什麼都做不了，但還沒登入的仍佔著「未登入」的名額，所以不讓它無限長。
/// How `GATEWAY_CLOSE_LEAVE_SECS` is read (pure): unset, or not a whole number = 3 s; 0 = closed as soon as it was
/// told (the other end will mostly not get to see why); 60 s at most, whatever larger number is given (one too large
/// to be read included). The connection can do nothing during that time, but one that has not signed in still holds
/// its unauthenticated slot, so the time is not left without an upper end.
pub fn close_leave(value: Option<&str>) -> Duration {
    let secs = match value.map(str::trim) {
        Some(v) => match v.parse::<u64>() {
            Ok(secs) => secs.min(CLOSE_LEAVE_MAX),
            // 全是數字卻讀不進來 = 太大。/ All digits and still unreadable = too large.
            Err(_) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => CLOSE_LEAVE_MAX,
            Err(_) => CLOSE_LEAVE_DEFAULT,
        },
        None => CLOSE_LEAVE_DEFAULT,
    };
    Duration::from_secs(secs)
}

const CLOSE_LEAVE_DEFAULT: u64 = 3;
const CLOSE_LEAVE_MAX: u64 = 60;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn env_bool(name: &str, default: bool) -> bool {
    env_opt_bool(name).unwrap_or(default)
}

/// 有設才有值的布林環境變數。/ A boolean variable, None when unset.
fn env_opt_bool(name: &str) -> Option<bool> {
    env(name).map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

fn first_existing(candidates: &[&str], fallback: PathBuf) -> PathBuf {
    for c in candidates {
        if Path::new(c).exists() {
            return PathBuf::from(c);
        }
    }
    fallback
}

impl Config {
    pub fn from_env() -> Self {
        let debug = env_bool("DEBUG", false);
        let data_dir = env("DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| first_existing(&["/data"], PathBuf::from("./data")));
        let log_root = env("LOG_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| first_existing(&["/logs"], PathBuf::from("./logs")));
        // 環境變數 → `<DATA_DIR>/secret_key` → 舊的公開預設值（`serve` / `migrate` 會在這時產生一把，見 `secret_key`）。
        // The variable, then `<DATA_DIR>/secret_key`, then the public legacy default (`serve` / `migrate` then generate one).
        let (secret_key, secret_key_source) = crate::secret_key::resolve(env("SECRET_KEY"), crate::secret_key::read_file(&data_dir));
        let secret_key_is_default = secret_key_source == crate::secret_key::Source::Legacy;
        // 容器掛 /config/ssh_host_keys。/ The container mounts /config/ssh_host_keys.
        let gateway_host_keys_dir = env("GATEWAY_HOST_KEYS_DIR")
            .map(PathBuf::from)
            .or_else(|| ["/config/ssh_host_keys"].iter().find(|p| Path::new(p).is_dir()).map(PathBuf::from));
        let ssh_logs_path = env("SSH_LOGS_PATH").map(PathBuf::from);
        let ssh_logs_path = ssh_logs_path.unwrap_or_else(|| log_root.join("ssh-gateway.log"));
        let geoip_dir = env("GEOIP_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("geoip"));
        let oui_dir = env("OUI_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("oui"));
        let carrier_dir = env("CARRIER_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("carriers"));
        Self {
            debug,
            bind: env("BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8000".to_string()),
            secret_key,
            secret_key_is_default,
            secret_key_source,
            reverse_server_ssh_port: env("REVERSE_SERVER_SSH_PORT").unwrap_or_default(),
            web_server_port: env("WEB_SERVER_PORT"),
            server_domain: env("SERVER_DOMAIN"),
            public_url: env("PUBLIC_URL").map(|u| u.trim().trim_end_matches('/').to_string()),
            google_client_id: env("SOCIAL_GOOGLE_CLIENT_ID"),
            ssh_server_domain: env("SSH_SERVER_DOMAIN"),
            proxy_url: env("PROXY_URL").map(|u| u.trim().trim_end_matches('/').to_string()),
            proxy_bind: env("PROXY_BIND").map(|b| b.trim().to_string()).filter(|b| !b.is_empty()),
            proxy_tls_cert: env("PROXY_TLS_CERT").filter(|v| !v.trim().is_empty()),
            proxy_tls_key: env("PROXY_TLS_KEY").filter(|v| !v.trim().is_empty()),
            internal_api_token: env("INTERNAL_API_TOKEN").unwrap_or_default(),
            db_path: env("DB_PATH").map(PathBuf::from).unwrap_or_else(|| data_dir.join("db.sqlite3")),
            data_dir,
            log_level: env("LOG_LEVEL"),
            log_root,
            ssh_logs_path,
            default_register_domains: vec!["gmail.com".to_string()],
            tz_offset_minutes: env("TIME_ZONE_OFFSET_MINUTES")
                .and_then(|v| v.parse().ok())
                .unwrap_or(8 * 60),
            project_name: env("PROJECT_NAME").unwrap_or_else(|| "main".to_string()),
            hostname: env("HOSTNAME").unwrap_or_else(|| "backend".to_string()),
            guacd_addr: env("GUACD_ADDR").unwrap_or_else(|| "guacd:4822".to_string()),
            desktop_callback_host: env("DESKTOP_CALLBACK_HOST").or_else(|| env("HOSTNAME")).unwrap_or_else(|| "backend".to_string()),
            kasm_api: env("KASM_BROWSER_API").unwrap_or_else(|| "http://kasm-browser:7000".to_string()),
            kasm_host: env("KASM_BROWSER_HOST").unwrap_or_else(|| "kasm-browser".to_string()),
            kasm_ws_user: std::env::var("KASM_WS_USER").unwrap_or_else(|_| "telepy".to_string()),
            // 沒設就從 INTERNAL_API_TOKEN 導出（kasm-browser 那邊同一條式子）；以前的預設是公開的字串。
            // Unset: derived from INTERNAL_API_TOKEN (the same formula on the kasm-browser side); the old default was a public string.
            kasm_ws_password: crate::remote_browser::kasm_password(env("KASM_WS_PASSWORD").as_deref(), &env("INTERNAL_API_TOKEN").unwrap_or_default()),
            kasm_ws_scheme: env("KASM_WS_SCHEME").unwrap_or_else(|| "ws".to_string()),
            kasm_ws_path: env("KASM_WS_PATH").unwrap_or_else(|| "/websockify".to_string()),
            kasm_ws_subprotocol: std::env::var("KASM_WS_SUBPROTOCOL").unwrap_or_else(|_| "binary".to_string()),
            remote_browser_gc: env("REMOTE_BROWSER_GC").map(|v| v != "0").unwrap_or(true),
            ssh_binary: env("SSH_BINARY").unwrap_or_else(|| "ssh".to_string()),
            openapi_enabled: env_opt_bool("OPENAPI_ENABLED"),
            gateway_bind: env("GATEWAY_BIND").unwrap_or_else(|| "0.0.0.0:2222".to_string()),
            gateway_host_keys_dir,
            gateway_user: env("GATEWAY_USER").unwrap_or_else(|| "telepy".to_string()),
            gateway_max_connections: env("GATEWAY_MAX_CONNECTIONS").and_then(|v| v.parse().ok()).unwrap_or(4096),
            gateway_login_grace: Duration::from_secs(env("GATEWAY_LOGIN_GRACE_SECS").and_then(|v| v.parse().ok()).unwrap_or(60)),
            gateway_banner_timeout: Duration::from_secs(env("GATEWAY_BANNER_SECS").and_then(|v| v.parse().ok()).filter(|s| *s > 0).unwrap_or(20)),
            gateway_close_leave: close_leave(env("GATEWAY_CLOSE_LEAVE_SECS").as_deref()),
            gateway_preauth_per_source: env("GATEWAY_PREAUTH_PER_SOURCE").and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(64),
            gateway_preauth_max: env("GATEWAY_PREAUTH_MAX").and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(1024),
            gateway_probe_interval: Duration::from_secs(env("GATEWAY_PROBE_INTERVAL_SECS").and_then(|v| v.parse().ok()).unwrap_or(15)),
            gateway_proxy_protocol_from: env("GATEWAY_PROXY_PROTOCOL_FROM"),
            device_probe: env_opt_bool("DEVICE_PROBE"),
            trusted_proxy_hops: env("TRUSTED_PROXY_HOPS").map(|v| crate::client_ip::Hops::parse(Some(&v))),
            client_ip_header: env("CLIENT_IP_HEADER"),
            geoip_dir,
            oui_dir,
            carrier_dir,
            release_keys: env("TELEPY_RELEASE_KEYS"),
            releases_url: env("TELEPY_RELEASES_URL").map(|s| s.trim().trim_end_matches('/').to_string()).unwrap_or_else(|| crate::carriers::RELEASES.to_string()),
            ws_ping_interval: Duration::from_secs(env("WS_PING_INTERVAL_SECS").and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(20)),
            ws_peer_timeout: Duration::from_secs(env("WS_PEER_TIMEOUT_SECS").and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(40)),
            relay_half_closed: crate::relay::HALF_CLOSED,
            standby_wait: crate::device_install::STANDBY_WAIT,
            device_session_open: crate::ssh::open::SESSION_OPEN,
            device_direct_open: crate::ssh::open::DIRECT_OPEN,
            live: Default::default(),
        }
    }

    /// SERVER_DOMAIN 去掉 scheme 與尾斜線（容錯：env 可能填成 http://host:port）。
    pub fn server_host(&self) -> Option<String> {
        self.server_domain.as_ref().map(|d| {
            d.split("://").last().unwrap_or(d).trim_end_matches('/').to_string()
        })
    }
}

impl Config {
    /// 沒設 `SECRET_KEY`、`<DATA_DIR>` 也還沒有：產生一把存進去，從此用它（`serve` / `migrate` 在開 DB 前呼叫）。
    /// No `SECRET_KEY` and none in `<DATA_DIR>` yet: generate one there and use it from now on (`serve` / `migrate`
    /// call this before opening the database).
    pub fn ensure_secret_key(&mut self) -> std::io::Result<bool> {
        if self.secret_key_source != crate::secret_key::Source::Legacy {
            return Ok(false);
        }
        self.secret_key = crate::secret_key::generate(&self.data_dir)?;
        self.secret_key_source = crate::secret_key::Source::Generated;
        self.secret_key_is_default = false;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_to_leave_is_three_seconds_unless_said_and_never_over_a_minute() {
        // (環境變數的值, 幾秒) / (the variable's value, seconds)
        let cases = [(None, 3), (Some("3"), 3), (Some("0"), 0), (Some("10"), 10), (Some(" 7 "), 7), (Some("60"), 60), (Some("61"), 60), (Some("86400"), 60), (Some("99999999999999999999999"), 60), (Some("3\n"), 3), (Some("3s"), 3), (Some(""), 3), (Some("soon"), 3), (Some("-1"), 3), (Some("2.5"), 3)];
        for (value, secs) in cases {
            assert_eq!(close_leave(value), Duration::from_secs(secs), "{value:?}");
        }
    }
}
