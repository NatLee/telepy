//! 裝置自己的位址：hostname、內網 IP（網卡）、對外 IP。gateway 看到的來源常常只是代理或 Docker 的內部位址
//! （例如 OrbStack / Docker Desktop 的 port 轉發），所以直接問裝置：用服務金鑰登入裝置的預設帳號，跑一次唯讀腳本。
//! 對外 IP 先問 Telepy 自己的 `/api/whoami`（網頁那條路的代理會帶 X-Forwarded-For）；它看到的不是公網位址時
//! （Telepy 前面的代理 / Docker 把來源換掉了，或裝置跟 Telepy 在同一個 NAT 後面），再讓裝置問站台設定
//! `device_ip_lookup_url` 的查詢服務（留空 = 不問）。
//! 頻率：每次連上問一次（同一條隧道 10 分鐘內不重問），連著時每天最多再問一次；失敗也記時間，不會一直重試。
//! The device's own addresses: hostname, LAN interfaces and public IP. The gateway's peer is often just a proxy's
//! or Docker's internal address, so the device is asked directly — once per connection (10-minute cool-down) and
//! at most daily while connected — through a read-only script run with the service key. The public IP comes from
//! Telepy's own `/api/whoami` first; when that answer is not public (a proxy or Docker in front of Telepy hides
//! client addresses, or the device shares Telepy's NAT), the device asks the site's `device_ip_lookup_url`.
//! 同一個腳本也讀裝置的基本狀況（`device_facts`：OS、開機多久、記憶體、磁碟、負載…），不另外登入；
//! owner / ADMIN 的「立即重新整理」走連線池跑同一個腳本（每條隧道每分鐘一次）。
//! The same script also reads the device facts (`device_facts`); "Refresh now" (owner / ADMIN, once a minute per
//! tunnel) runs it over the pooled connection.

use crate::util::TimeMath;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::config::Config;
use crate::db;
use crate::device_facts::{self, Facts};
use crate::geoip::{scope, Scope};
use crate::lan::{parse_networks, Network};
use crate::ssh::device;
use crate::state::AppState;
use crate::util::{db_time, now_db};

const MARK: &str = "@@telepy@@";
const LOOP_INTERVAL: Duration = Duration::from_secs(30);
const COOL_DOWN: Duration = Duration::from_secs(600);
const REFRESH_AFTER_HOURS: i64 = 24;
const EXEC_TIMEOUT: Duration = Duration::from_secs(20);
const EXEC_OUTPUT: usize = 64 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);
/// 同一條隧道同一種警示，24 小時內只發一次。/ One alert per tunnel and warning kind per 24 h.
pub const WARN_EVERY: Duration = Duration::from_secs(24 * 3600);
/// 「立即重新整理」每條隧道每分鐘一次。/ "Refresh now": once a minute per tunnel.
pub const REFRESH_EVERY: Duration = Duration::from_secs(60);
/// 腳本多久跑一次（給畫面算「下次」）。/ How often the script runs (the UI shows when the next run is due).
pub const REFRESH_AFTER_SECS: i64 = REFRESH_AFTER_HOURS * 3600;

/// 記憶體裡的節流：警示去重複、「立即重新整理」的頻率限制。/ In-memory throttles: alert de-dup and the refresh rate limit.
#[derive(Default)]
pub struct DeviceInfoState {
    warned: Mutex<HashMap<(i64, String), Instant>>,
    refreshed: Mutex<HashMap<i64, Instant>>,
}

impl DeviceInfoState {
    /// 這條隧道的這種警示該發了嗎（發了就記下時間）。/ Is this alert due (and mark it sent)?
    pub fn should_warn(&self, tunnel_id: i64, kind: &str, now: Instant) -> bool {
        let mut warned = self.warned.lock().unwrap_or_else(|e| e.into_inner());
        let key = (tunnel_id, kind.to_string());
        if warned.get(&key).is_some_and(|t| now.saturating_duration_since(*t) < WARN_EVERY) {
            return false;
        }
        warned.insert(key, now);
        true
    }

    /// 開始一次「立即重新整理」；太頻繁時回還要等幾秒。/ Start a refresh, or how many seconds to wait.
    pub fn begin_refresh(&self, tunnel_id: i64, now: Instant) -> Result<(), u64> {
        let mut refreshed = self.refreshed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = refreshed.get(&tunnel_id) {
            let since = now.saturating_duration_since(*t);
            if since < REFRESH_EVERY {
                return Err(REFRESH_EVERY.saturating_sub(since).as_secs().max(1));
            }
        }
        refreshed.insert(tunnel_id, now);
        Ok(())
    }
}

/// 公網 IP 來源：裝置經 Telepy 的 `/api/whoami` 回報。/ Public IP reported by the device through Telepy's `/api/whoami`.
pub const SOURCE_DEVICE: &str = "device";
/// 公網 IP 來源：裝置問站台設定的查詢服務。/ Public IP the device got from the site's public-IP lookup.
pub const SOURCE_LOOKUP: &str = "lookup";

/// 裝置回報的東西。/ What the device reported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceInfo {
    pub hostname: Option<String>,
    pub lan: Vec<Network>,
    /// 只收公網位址（裝置跟 Telepy 在同一個區網時會拿到內網位址，不算）。/ Public addresses only.
    pub public_ip: Option<IpAddr>,
    /// [`SOURCE_DEVICE`] / [`SOURCE_LOOKUP`]（有 `public_ip` 時）。/ Where `public_ip` came from.
    pub public_source: Option<&'static str>,
    /// `/api/whoami` 回了一個非公網位址（只記 log，用來看出 Telepy 前面的代理把來源換掉了）。
    /// A non-public whoami answer, logged only: it shows that something in front of Telepy rewrites client addresses.
    pub whoami_saw: Option<IpAddr>,
    /// 裝置的基本狀況（OS、記憶體、磁碟…）。/ Device facts (OS, memory, disk…).
    pub facts: Facts,
}

impl DeviceInfo {
    fn is_empty(&self) -> bool {
        self.hostname.is_none() && self.lan.is_empty() && self.public_ip.is_none() && self.whoami_saw.is_none() && self.facts.is_empty()
    }

    /// POSIX 腳本的回答算數嗎：`uname` 那一行答了，而且不是 Windows 的。Git for Windows 的 `sh.exe` 在 PATH 上時，
    /// cmd.exe 也跑得動 `sh -c`，但它在第一個換行就停（只剩 hostname），或答出 `MSYS_NT-…`——兩種都要改問 PowerShell
    /// （Windows 實機測試抓到）。真的 POSIX 裝置一定答得出 `uname`。
    /// Whether the POSIX script's answer counts: its `uname` line came back and is not a Windows one. With Git for
    /// Windows' `sh.exe` on PATH, cmd.exe runs `sh -c` too, but stops at the first newline (a hostname and nothing
    /// else) or answers `MSYS_NT-…` — PowerShell has to be asked in both cases (caught by the Windows lab). A real
    /// POSIX device always answers `uname`.
    fn answered_as_posix(&self) -> bool {
        self.facts.kernel.as_deref().is_some_and(|k| !crate::util::uname_says_windows(k))
    }

    /// 存進 DB 的 `facts` 欄位（什麼都沒讀到是 None）。/ The `facts` column value.
    pub fn facts_json(&self) -> Option<String> {
        (!self.facts.is_empty()).then(|| serde_json::to_string(&self.facts).unwrap_or_default())
    }

    /// 存進 DB 的 `lan` 欄位。/ The `lan` column value.
    pub fn lan_json(&self) -> Option<String> {
        (!self.lan.is_empty()).then(|| json!(self.lan.iter().map(|n| json!({"iface": n.iface, "ip": n.addr.to_string(), "prefix": n.prefix})).collect::<Vec<_>>()).to_string())
    }
}

/// 裝置要連的 whoami 網址（`PUBLIC_URL`，否則 `https://SERVER_DOMAIN`）；只留安全字元的網址（會放進 shell 指令）。
/// The whoami URLs a device tries; only URLs made of safe characters (they go into a shell command).
pub fn whoami_urls(config: &Config) -> Vec<String> {
    let mut bases = Vec::new();
    if let Some(u) = config.public_base().as_deref() {
        bases.push(u.trim_end_matches('/').to_string());
    }
    if let Some(host) = config.server_host() {
        bases.push(format!("https://{host}"));
    }
    let mut out: Vec<String> = Vec::new();
    for b in bases {
        let url = format!("{b}/api/whoami");
        if safe_url(&url) && !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// 網址只能有這些字元（會放進裝置上的 shell / cmd.exe 指令，單引號裡）。站台設定存檔時也用它檢查。
/// Only these characters (the URL goes into a shell / cmd.exe command on the device); the site setting is checked with it too.
pub fn safe_url(u: &str) -> bool {
    (u.starts_with("https://") || u.starts_with("http://")) && u.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:/[]?=&".contains(c))
}

/// 依序抓網址、第一個成功的就停（curl，沒有就 wget）。/ Fetch the URLs in order and stop at the first that answers.
fn posix_fetch(urls: &[String]) -> String {
    let list = urls.iter().map(|u| format!("'{u}'")).collect::<Vec<_>>().join(" ");
    format!("for u in {list}; do curl -fsS -m 5 \"$u\" 2>/dev/null && break || wget -qO- -T 5 \"$u\" 2>/dev/null && break; done")
}

fn windows_fetch(urls: &[String]) -> String {
    let tries = urls
        .iter()
        .map(|u| format!("try {{ (Invoke-RestMethod -UseBasicParsing -TimeoutSec 5 -Uri '{u}'); break }} catch {{}}"))
        .collect::<Vec<_>>()
        .join("; ");
    format!("foreach ($i in 1) {{ {tries} }}")
}

/// POSIX 腳本（包在 `sh -c` 裡，不管登入 shell 是 bash / zsh / fish）：hostname / 網卡 / whoami / 基本狀況四段。
/// The POSIX script, wrapped in `sh -c`: hostname, interfaces, whoami and the device facts.
pub fn posix_command(urls: &[String]) -> String {
    let mut script = format!(
        "hostname 2>/dev/null; echo {MARK}; ip -o -4 addr show scope global 2>/dev/null || ifconfig 2>/dev/null || /sbin/ifconfig 2>/dev/null; echo {MARK};"
    );
    if !urls.is_empty() {
        script.push(' ');
        script.push_str(&posix_fetch(urls));
    }
    script.push_str(&format!("\necho {MARK}\n"));
    script.push_str(device_facts::POSIX_SCRIPT);
    format!("sh -c {}", crate::tunnel_service::sh_quote(&script))
}

/// Windows 的網卡與 IPv4（`別名|位址/前綴`）。不用 `Get-NetIPAddress`：它走 CIM，一般帳號經 SSH 登入時被拒；.NET 的
/// NetworkInterface 不必。/ Windows' interfaces and IPv4 (`alias|address/prefix`). Not `Get-NetIPAddress`: it goes
/// through CIM, which refuses a plain account logged in over SSH; .NET's NetworkInterface does not.
pub const WINDOWS_INTERFACES: &str = "[Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() | Where-Object { $_.OperationalStatus -eq 'Up' } | ForEach-Object { $a = $_.Name; $_.GetIPProperties().UnicastAddresses | Where-Object { $_.Address.AddressFamily -eq 'InterNetwork' } | ForEach-Object { $bits = 0; if ($_.IPv4Mask) { foreach ($x in $_.IPv4Mask.GetAddressBytes()) { $bits += ([Convert]::ToString($x, 2) -replace '0', '').Length } }; $a + '|' + $_.Address + '/' + $bits } }";

/// Windows：同樣四段，用 PowerShell。編碼送出：OpenSSH 的 DefaultShell 改成 PowerShell 時，外層會先展開雙引號裡的 `$`。
/// The same four sections in PowerShell. Sent encoded: with OpenSSH's DefaultShell set to PowerShell, the outer shell would expand `$` inside double quotes first.
pub fn windows_command(urls: &[String]) -> String {
    crate::tunnel_service::powershell_command(&windows_script(urls))
}

pub(crate) fn windows_script(urls: &[String]) -> String {
    let fetch = windows_fetch(urls);
    let facts = device_facts::WINDOWS_SCRIPT;
    format!("hostname; '{MARK}'; {WINDOWS_INTERFACES}; '{MARK}'; {fetch}; '{MARK}'; {facts}")
}

/// 只問查詢服務（`/api/whoami` 給不出公網位址時的第二次 exec）。/ Ask only the lookup service (the second exec).
pub fn posix_lookup_command(url: &str) -> String {
    format!("sh -c {}", crate::tunnel_service::sh_quote(&posix_fetch(&[url.to_string()])))
}

pub fn windows_lookup_command(url: &str) -> String {
    crate::tunnel_service::powershell_command(&windows_fetch(&[url.to_string()]))
}

/// 回答的第一個字是 IP 就收（查詢服務回純文字；`<html>…` 之類的錯誤頁不算）。/ The first word, when it is an IP.
fn first_ip(text: &str) -> Option<IpAddr> {
    text.split_whitespace().next().and_then(|s| s.parse::<IpAddr>().ok()).map(|ip| ip.to_canonical())
}

/// 查詢服務的回答：只收公網位址。/ A lookup answer: public addresses only.
pub fn parse_lookup(out: &str) -> Option<IpAddr> {
    first_ip(out).filter(|ip| scope(*ip) == Scope::Public)
}

fn valid_hostname(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
}

/// 解析腳本輸出：hostname / 網卡（與 LAN 掃描同一個 parser，排除虛擬網卡）/ whoami。
/// Parse the script output: hostname, interfaces (same parser as the LAN scan) and the whoami answer.
pub fn parse_output(out: &str) -> DeviceInfo {
    let mut parts = out.split(MARK);
    let host = parts.next().unwrap_or_default();
    let ifaces = parts.next().unwrap_or_default();
    let whoami = parts.next().unwrap_or_default();
    let facts = device_facts::parse_facts(parts.next().unwrap_or_default());
    let hostname = host.lines().map(str::trim).find(|l| !l.is_empty()).filter(|h| valid_hostname(h)).map(str::to_string);
    let answer = first_ip(whoami);
    let public_ip = answer.filter(|ip| scope(*ip) == Scope::Public);
    DeviceInfo {
        hostname,
        lan: physical_first(parse_networks(ifaces)),
        public_ip,
        public_source: public_ip.map(|_| SOURCE_DEVICE),
        whoami_saw: answer.filter(|_| public_ip.is_none()),
        facts,
    }
}

/// macOS 上 VM / OrbStack / Docker Desktop 的橋接網卡（`bridge100`…）不是裝置的區網。/ macOS VM bridges are not the LAN.
fn is_vm_bridge(iface: &str) -> bool {
    iface.strip_prefix("bridge").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// 實體網卡優先（有線 / 無線），去掉 VM 橋接；全被去掉就照原樣。/ Physical interfaces first; VM bridges dropped.
fn physical_first(lan: Vec<Network>) -> Vec<Network> {
    let rank = |iface: &str| {
        let n = iface.to_ascii_lowercase();
        let physical = ["en", "eth", "wl", "wlan", "eno", "ens", "enp", "ethernet", "wi-fi", "wifi"].iter().any(|p| n.starts_with(p));
        if physical { 0 } else { 1 }
    };
    let kept: Vec<Network> = lan.iter().filter(|n| !is_vm_bridge(&n.iface)).cloned().collect();
    let mut out = if kept.is_empty() { lan } else { kept };
    out.sort_by_key(|n| rank(&n.iface));
    out
}

/// 用哪條連線跑：自己登入一次（每天那次）或連線池（立即重新整理）。/ Own login (the daily probe) or the pool (refresh now).
enum Via<'a> {
    Own(&'a device::DeviceConn),
    /// 拿著的 lease：每個指令的 session 都跟它同一個世代（`DevicePool::session_channel_as`），port 中途換了主人就停。
    /// The lease held: every command's session is in its generation, so a port changing hands midway stops it.
    Pool { state: &'a AppState, lease: &'a crate::ssh::pool::Lease },
}

impl Via<'_> {
    async fn run(&self, cmd: &str) -> String {
        match self {
            Via::Own(conn) => run_cmd(conn, cmd).await,
            Via::Pool { state, lease } => match state.pool.session_channel_as(state, lease).await {
                Ok((lease, ch)) => {
                    let out = crate::ssh::exec::run_on(ch, cmd, EXEC_TIMEOUT, EXEC_OUTPUT).await.map(|r| r.stdout.text).unwrap_or_default();
                    drop(lease);
                    out
                }
                Err(_) => String::new(),
            },
        }
    }
}

/// 用哪個帳號登入：裝置的預設帳號，沒有就第一個。/ The login account: the tunnel's default, else the first.
async fn login_account(state: &AppState, tunnel: &db::tunnels::Tunnel) -> Result<String, String> {
    let username = match tunnel.default_username_id {
        Some(id) => db::tunnels::username_by_id(&state.db, id).await.ok().flatten().map(|u| u.username),
        None => None,
    };
    let username = match username {
        Some(u) => u,
        None => db::tunnels::usernames_for_tunnel(&state.db, tunnel.id)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .map(|u| u.username)
            .ok_or("the tunnel has no login account")?,
    };
    Ok(username)
}

/// 登入裝置問一次（裝置的預設帳號，沒有就第一個）。`ask_public` = gateway 看不到公網來源時才問 whoami。
/// Log in once and ask; `ask_public` only when the gateway's peer is not a public address.
pub async fn probe(state: &AppState, tunnel: &db::tunnels::Tunnel, ask_public: bool) -> Result<DeviceInfo, String> {
    let username = login_account(state, tunnel).await?;
    let conn = device::connect(state, &username, crate::ports::Device::of(tunnel)).await.map_err(|e| format!("cannot log in as {username}: {e:#}"))?;
    ask(state, tunnel, &Via::Own(&conn), ask_public).await
}

/// 同一個腳本，走連線池（終端機 / 檔案管理共用的那條登入）。/ The same script over the pooled connection.
pub async fn probe_pooled(state: &AppState, tunnel: &db::tunnels::Tunnel, ask_public: bool) -> Result<DeviceInfo, String> {
    let username = login_account(state, tunnel).await?;
    let lease = state.pool.acquire(state, crate::ports::Device::of(tunnel), &username).await.map_err(|e| format!("cannot log in as {username}: {e:#}"))?;
    let out = ask(state, tunnel, &Via::Pool { state, lease: &lease }, ask_public).await;
    drop(lease);
    out
}

async fn ask(state: &AppState, tunnel: &db::tunnels::Tunnel, via: &Via<'_>, ask_public: bool) -> Result<DeviceInfo, String> {
    let urls = if ask_public { whoami_urls(&state.config) } else { Vec::new() };
    let posix = parse_output(&via.run(&posix_command(&urls)).await);
    let (mut info, windows) = if posix.answered_as_posix() {
        (posix, false)
    } else {
        choose_answer(posix, parse_output(&via.run(&windows_command(&urls)).await))
    };
    if info.is_empty() {
        return Err("the device answered nothing usable (no sh / ip / ifconfig / PowerShell?)".into());
    }
    if let Some(saw) = info.whoami_saw {
        tracing::info!(
            tunnel_id = tunnel.id,
            whoami = %saw,
            "device info: Telepy's /api/whoami saw a non-public address: a proxy or Docker in front of Telepy rewrites client addresses, or the device shares Telepy's network"
        );
    }
    if ask_public && info.public_ip.is_none() {
        if let Some(url) = lookup_url(state).await {
            let cmd = if windows { windows_lookup_command(&url) } else { posix_lookup_command(&url) };
            info.public_ip = parse_lookup(&via.run(&cmd).await);
            info.public_source = info.public_ip.map(|_| SOURCE_LOOKUP);
        }
    }
    Ok(info)
}

/// POSIX 的回答不算數時：PowerShell 答了就用它（Windows）；也沒答，就留 POSIX 那份的主機名稱與位址，但它若來自
/// Windows 上的 Git / MSYS（`uname` 是 Windows 的），那些「基本狀況」是 MSYS 的，丟掉，而且這台算 Windows。
/// When the POSIX answer does not count: PowerShell's, when it answered (Windows); else the POSIX answer's hostname and
/// addresses, minus its facts when they came from Git / MSYS on Windows (a Windows `uname`) — and the device is Windows.
pub fn choose_answer(posix: DeviceInfo, win: DeviceInfo) -> (DeviceInfo, bool) {
    if !win.is_empty() {
        return (win, true);
    }
    let msys = posix.facts.kernel.as_deref().is_some_and(crate::util::uname_says_windows);
    let mut info = posix;
    if msys {
        info.facts = device_facts::Facts::default();
    }
    (info, msys)
}

/// 站台設定的公網 IP 查詢網址（留空 = 不問；不安全的字元也不問）。/ The site's public-IP lookup URL, if any.
async fn lookup_url(state: &AppState) -> Option<String> {
    let url = db::settings::get_solo(&state.db).await.ok()?.device_ip_lookup_url;
    let url = url.trim();
    (!url.is_empty() && safe_url(url)).then(|| url.to_string())
}

async fn run_cmd(conn: &device::DeviceConn, cmd: &str) -> String {
    crate::ssh::exec::run(&conn.device, cmd, EXEC_TIMEOUT, EXEC_OUTPUT).await.map(|r| r.stdout.text).unwrap_or_default()
}

/// 問完存起來；拿到公網 IP 且換了就警示。/ Probe, store, and alert when the public IP changed.
pub async fn probe_and_store(state: &AppState, tunnel_id: i64, port: u16, peer_public: bool) {
    let Ok(Some(tunnel)) = db::tunnels::by_id(&state.db, tunnel_id).await else { return };
    let period = state.gateway.period(crate::ports::Device::of(&tunnel));
    let result = tokio::time::timeout(PROBE_TIMEOUT, probe(state, &tunnel, !peer_public)).await.unwrap_or_else(|_| Err("timed out".into()));
    let reached = result.is_ok();
    store(state, &tunnel, port, peer_public, result, period).await;
    // 同一趟順便記下裝置上跑這條隧道的是什麼（沒記過或超過一週）。/ While here, record what runs the tunnel (when due).
    if reached {
        crate::device_install::survey_if_due(state, &tunnel).await;
        // 載體比伺服器的舊就換上新的（每天最多一次、網站設定開著時）。/ A carrier older than the server's is replaced
        // (at most daily, when the site setting is on).
        crate::device_install::carrier_if_due(state, &tunnel).await;
    }
}

/// 「立即重新整理」：同一個腳本走連線池，存起來；回傳存了沒有（[`Stored`]，#764）。/ "Refresh now" over the pool and
/// stored; returns whether it was ([`Stored`], #764).
pub async fn refresh(state: &AppState, tunnel: &db::tunnels::Tunnel, port: u16, peer_public: bool) -> Stored {
    let period = state.gateway.period(crate::ports::Device::of(tunnel));
    let result = tokio::time::timeout(PROBE_TIMEOUT, probe_pooled(state, tunnel, !peer_public)).await.unwrap_or_else(|_| Err("timed out".into()));
    store(state, tunnel, port, peer_public, result, period).await
}

/// 探測結果存了沒有（[`refresh`]）。/ Whether a probe result was stored ([`refresh`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    /// 存了（探測失敗也存：存的是那個錯誤）。/ Stored (a failed probe too, as its error).
    Yes,
    /// 這段期間連線換了（斷了、換了一段）：結果丟掉了。/ The connection changed meanwhile (dropped, or a new period):
    /// the result was dropped.
    PeriodChanged,
    /// 存不進去（連線紀錄等不到、資料庫錯誤）。/ Could not be stored (the records could not be waited for, a database error).
    Failed,
}

/// 等連線紀錄寫好最多多久（[`store`]）。/ How long [`store`] waits for the connection records.
const RECORDS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// 寫進探測開始時那一段連線期間（`period`，[`crate::gateway::Gateway::period`]）：先等連線紀錄寫好，再在 gateway 的鎖裡確認
/// 還在那一段、取時間（[`crate::gateway::Gateway::still_in`]），之後的一段開始時間一定比它晚，不會被當成「已經探測過」；SQL
/// 也只寫 `connected_at` 是那一段的列。已經不在那一段（斷了、換了一段）、或開著 gateway 時探測開始時沒連著（None），結果
/// 丟掉，警示、通知也不發，下一段自己會再探測（#764）。只有直連（gateway 關著，沒有期間）照舊寫。
/// Stored on the connection period the probe started in (`period`): the connection records are waited for, then the
/// gateway confirms under its lock that this is still that period and gives the time
/// ([`crate::gateway::Gateway::still_in`]), so a later period always begins after it and is never taken as probed
/// already; the SQL too writes only rows whose `connected_at` is that period. No longer in it (dropped, or a new
/// period), or — with the gateway on — not connected when the probe started (None): the result is dropped with its
/// warnings and notifications, and the next period probes for itself (#764). Only direct TCP (gateway off, no periods)
/// stores as before.
async fn store(state: &AppState, tunnel: &db::tunnels::Tunnel, port: u16, peer_public: bool, result: Result<DeviceInfo, String>, period: Option<String>) -> Stored {
    let tunnel_id = tunnel.id;
    let dropped = || {
        tracing::info!(tunnel_id, "device info: the tunnel's connection changed during the probe; its result is dropped");
        Stored::PeriodChanged
    };
    // 沒寫到任何一列：期間還是那一段的話是紀錄自己沒寫進去（資料庫錯誤），不是連線換了。/ Nothing written: if the period is
    // still the same, the records themselves were not written (a database error), not a change of connection.
    let missed = |period: Option<&str>| match period {
        Some(p) if state.gateway.still_in(crate::ports::Device::of(tunnel), p).is_some() => {
            tracing::warn!(tunnel_id, "device info: the connection's records are missing; the probe result is not stored");
            Stored::Failed
        }
        _ => dropped(),
    };
    let at = match &period {
        None if state.config.gateway_enabled => {
            tracing::info!(tunnel_id, "device info: the device was not connected when the probe started; nothing stored");
            return Stored::PeriodChanged;
        }
        None => now_db(),
        Some(p) => {
            if !state.gateway.flush_records(RECORDS_WAIT).await {
                tracing::warn!(tunnel_id, "device info: the connection records were not written in time; the probe result is dropped");
                return Stored::Failed;
            }
            match state.gateway.still_in(crate::ports::Device::of(tunnel), p) {
                Some(at) => at,
                None => return dropped(),
            }
        }
    };
    let period = period.as_deref();
    match result {
        Ok(info) => {
            let lan = info.lan_json();
            let facts = info.facts_json();
            match db::tunnel_endpoints::record_probe(&state.db, tunnel_id, db::tunnel_endpoints::Probed { hostname: info.hostname.as_deref(), lan: lan.as_deref(), facts: facts.as_deref(), error: None }, &at, period).await {
                Ok(true) => {}
                Ok(false) => return missed(period),
                Err(e) => {
                    tracing::warn!(tunnel_id, error = %e, "device info: cannot store");
                    return Stored::Failed;
                }
            }
            tracing::info!(tunnel_id, hostname = ?info.hostname, lan = info.lan.len(), public = ?info.public_ip, warnings = info.facts.warnings.len(), "device info refreshed");
            announce(state, tunnel, port, &info.facts).await;
            if let (Some(ip), false) = (info.public_ip, peer_public) {
                let ip = ip.to_string();
                let source = info.public_source.unwrap_or(SOURCE_DEVICE);
                // 連線紀錄的這一列也記下來：gateway 只看到內部位址時，這才是這次連線真正的來源。
                // The open connection-history row too: behind an internal peer this is where the connection really came from.
                if let Err(e) = db::tunnel_sessions::set_public_ip(&state.db, tunnel_id, &ip, source, period).await {
                    tracing::warn!(tunnel_id, error = %e, "device info: cannot store the public ip on the session");
                }
                if let Ok(Some(ch)) = db::tunnel_endpoints::update_public_ip(&state.db, tunnel_id, &ip, source, &at, period).await {
                    state.gateway.announce_ip_change(port, &ch, &ip, None).await;
                }
            }
            Stored::Yes
        }
        Err(e) => {
            tracing::info!(tunnel_id, error = %e, "device info: probe failed");
            match db::tunnel_endpoints::record_probe(&state.db, tunnel_id, db::tunnel_endpoints::Probed { error: Some(&e), ..Default::default() }, &at, period).await {
                Ok(true) => {
                    facts_updated(state, tunnel).await;
                    Stored::Yes
                }
                Ok(false) => missed(period),
                Err(_) => Stored::Failed,
            }
        }
    }
}

/// 開著的詳細資訊視窗重抓。/ Open details dialogs refetch.
async fn facts_updated(state: &AppState, tunnel: &db::tunnels::Tunnel) {
    if let Ok(audience) = crate::api::notify::tunnel_audience(state, tunnel).await {
        state.hub.notify_users(audience, &json!({ "action": "DEVICE-FACTS-UPDATED", "tunnel_id": tunnel.id }));
    }
}

/// 存好之後：通知重抓；新的警示（每條隧道每種 24 小時一次）寫進 Logs、通知 owner / ADMIN、發 webhook。
/// After storing: tell viewers to refetch; new warnings (once per tunnel and kind per 24 h) go to the Logs, the owner /
/// ADMIN sharees and their webhooks.
pub async fn announce(state: &AppState, tunnel: &db::tunnels::Tunnel, port: u16, facts: &Facts) {
    facts_updated(state, tunnel).await;
    let now = Instant::now();
    let fresh: Vec<&device_facts::Warning> = facts.warnings.iter().filter(|w| state.device_info.should_warn(tunnel.id, &w.kind, now)).collect();
    if fresh.is_empty() {
        return;
    }
    let mut managers = vec![tunnel.user_id];
    managers.extend(db::sharing::admin_sharee_ids(&state.db, tunnel.id).await.unwrap_or_default());
    for w in &fresh {
        let message = format!("Device of tunnel {} needs attention: {}", tunnel.host_friendly_name, w.detail);
        state.gateway.event("device_warning", None, Some(port), Some(tunnel.id), message).await;
        state.webhooks.emit(
            crate::webhooks::Event::new(crate::webhooks::Kind::DeviceWarning)
                .tunnel(tunnel)
                .to(managers.clone(), None)
                .data(warning_data(facts, w)),
        );
    }
    state.hub.notify_users(
        managers,
        &json!({
            "action": "DEVICE-WARNING",
            "tunnel_id": tunnel.id,
            "tunnel_name": tunnel.host_friendly_name,
            "warnings": fresh.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>(),
            "details": fresh.iter().map(|w| w.detail.as_str()).collect::<Vec<_>>().join("; "),
        }),
    );
}

/// webhook 句子要的數字（先排好版）。/ Pre-formatted numbers for the webhook sentence.
pub fn warning_data(f: &Facts, w: &device_facts::Warning) -> serde_json::Value {
    let (avail, total) = match w.kind.as_str() {
        "disk" => (f.disk_avail_kb, f.disk_total_kb),
        "memory" => (f.mem_avail_kb, f.mem_total_kb),
        _ => (None, None),
    };
    json!({
        "warning": w.kind,
        "detail": w.detail,
        "avail": avail.map(device_facts::fmt_kb),
        "total": total.map(device_facts::fmt_kb),
        "load1": f.load.map(|l| format!("{:.2}", l[0])),
        "cpus": f.cpus,
    })
}

/// 常駐：每 30 秒看哪些連著的隧道該問了（依序問，一次一台）。/ Resident loop: probe due, connected tunnels one at a time.
pub async fn run(state: AppState) {
    let mut last_try: HashMap<i64, Instant> = HashMap::new();
    tracing::info!("device info probe started");
    loop {
        tokio::time::sleep(LOOP_INTERVAL).await;
        // 每一輪看一次開關（DEVICE_PROBE / 網站設定），存檔不必重啟。/ The switch is read every round: no restart needed.
        if !state.config.device_probe_on() {
            continue;
        }
        let live = state.status.endpoints();
        if live.is_empty() {
            continue;
        }
        let stale = db_time(chrono::Utc::now().minus(crate::util::span::hours(REFRESH_AFTER_HOURS)));
        let due = match db::tunnel_endpoints::probe_due(&state.db, &stale).await {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e, "device info: cannot list due tunnels");
                continue;
            }
        };
        for (tunnel_id, port) in due {
            let Ok(port) = u16::try_from(port) else { continue };
            let Some(ep) = live.get(&port) else { continue };
            if last_try.get(&tunnel_id).is_some_and(|t| t.elapsed() < COOL_DOWN) {
                continue;
            }
            last_try.insert(tunnel_id, Instant::now());
            let peer_public = ep.ip.parse::<IpAddr>().is_ok_and(|ip| scope(ip) == Scope::Public);
            probe_and_store(&state, tunnel_id, port, peer_public).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_posix_answer_from_gits_sh_on_windows_does_not_count() {
        // Git for Windows 的 sh.exe 在 PATH 上：cmd.exe 跑得動 `sh -c`，只答得出 hostname 與 MSYS 的 uname。
        // Git for Windows' sh.exe on PATH: cmd.exe runs `sh -c`, which answers only a hostname and MSYS's uname.
        let msys = parse_output("WINBOX\n@@telepy@@\n@@telepy@@\n@@telepy@@\nkernel=MSYS_NT-10.0-26100 3.5.4-0bc1222b.x86_64\narch=x86_64\n");
        assert_eq!(msys.hostname.as_deref(), Some("WINBOX"));
        assert!(!msys.answered_as_posix(), "PowerShell has to be asked");
        let linux = parse_output("pi\n@@telepy@@\n@@telepy@@\n@@telepy@@\nkernel=Linux 6.1.0-26-amd64\n");
        assert!(linux.answered_as_posix());
        assert!(!parse_output("").answered_as_posix());
        // cmd.exe 在第一個換行停下：只有 hostname，沒有 uname。/ cmd.exe stopped at the first newline: no uname line.
        assert!(!parse_output("WINBOX\n@@telepy@@\n@@telepy@@\n").answered_as_posix());
        // PowerShell 也沒答：MSYS 的基本狀況不留，算 Windows；PowerShell 答了就用它。
        // PowerShell silent too: MSYS's facts are dropped and it counts as Windows; PowerShell's answer wins when there is one.
        let (kept, windows) = choose_answer(msys.clone(), parse_output(""));
        assert!(windows && kept.facts.is_empty() && kept.hostname.as_deref() == Some("WINBOX"));
        let win = parse_output("WINBOX\n@@telepy@@\nEthernet|10.0.0.5/24\n@@telepy@@\n@@telepy@@\nos=Microsoft Windows 11 Pro 10.0.26100\n");
        let (picked, windows) = choose_answer(msys, win);
        assert!(windows && picked.facts.os.as_deref() == Some("Microsoft Windows 11 Pro 10.0.26100"));
        let (kept, windows) = choose_answer(parse_output("pi\n@@telepy@@\n@@telepy@@\n"), parse_output(""));
        assert!(!windows && kept.hostname.as_deref() == Some("pi"), "a partial POSIX answer is kept as it is");
    }

    #[test]
    fn parses_a_linux_answer() {
        let out = "pi-garage\n@@telepy@@\n2: eth0    inet 192.168.1.23/24 brd 192.168.1.255 scope global dynamic eth0\\       valid_lft 85000sec\n3: docker0    inet 172.17.0.1/16 scope global docker0\n@@telepy@@\n114.34.69.11\n";
        let info = parse_output(out);
        assert_eq!(info.hostname.as_deref(), Some("pi-garage"));
        assert_eq!(info.lan.len(), 1, "docker0 is skipped: {:?}", info.lan);
        assert_eq!(info.lan[0].addr.to_string(), "192.168.1.23");
        assert_eq!(info.lan[0].prefix, 24);
        assert_eq!(info.public_ip, Some("114.34.69.11".parse().unwrap()));
        assert_eq!(info.public_source, Some(SOURCE_DEVICE));
        assert_eq!(info.whoami_saw, None);
        assert_eq!(info.lan_json().unwrap(), r#"[{"iface":"eth0","ip":"192.168.1.23","prefix":24}]"#);
    }

    #[test]
    fn parses_macos_ifconfig_and_windows() {
        let mac = "mini\n@@telepy@@\nen0: flags=8863<UP,BROADCAST> mtu 1500\n\tinet 192.168.0.205 netmask 0xffffff00 broadcast 192.168.0.255\n@@telepy@@\n";
        let info = parse_output(mac);
        assert_eq!(info.lan[0].addr.to_string(), "192.168.0.205");
        assert_eq!(info.public_ip, None, "no whoami answer");
        let win = "WIN-BOX\r\n@@telepy@@\r\nEthernet|10.0.0.8/24\r\nLoopback Pseudo-Interface 1|127.0.0.1/8\r\n@@telepy@@\r\n203.0.113.9\r\n";
        let info = parse_output(win);
        assert_eq!(info.hostname.as_deref(), Some("WIN-BOX"));
        assert_eq!(info.lan.iter().map(|n| n.addr.to_string()).collect::<Vec<_>>(), vec!["10.0.0.8"]);
        assert_eq!(info.public_ip, Some("203.0.113.9".parse().unwrap()));
    }

    #[test]
    fn real_interfaces_come_before_vm_bridges() {
        // 真實的 Mac mini（OrbStack）：一堆 bridge1xx，真正的區網在 en1。/ A real Mac with OrbStack bridges.
        let out = "mini\n@@telepy@@\n\
bridge100: flags=8863<UP> mtu 1500\n\tinet 192.168.139.1 netmask 0xfffffe00 broadcast 192.168.139.255\n\
bridge107: flags=8863<UP> mtu 1500\n\tinet 172.21.0.1 netmask 0xffff0000\n\
en1: flags=8863<UP> mtu 1500\n\tinet 192.168.0.205 netmask 0xffffff00 broadcast 192.168.0.255\n@@telepy@@\n";
        let lan = parse_output(out).lan;
        assert_eq!(lan.iter().map(|n| n.iface.as_str()).collect::<Vec<_>>(), vec!["en1"], "{lan:?}");
        // 只有橋接時照樣回報。/ Only bridges: keep them.
        let only = "h\n@@telepy@@\nbridge100: flags=8863<UP> mtu 1500\n\tinet 192.168.139.1 netmask 0xfffffe00\n@@telepy@@\n";
        assert_eq!(parse_output(only).lan.len(), 1);
        assert!(is_vm_bridge("bridge100") && !is_vm_bridge("bridge") && !is_vm_bridge("br-lan"));
    }

    #[test]
    fn rejects_non_public_whoami_answers_and_junk() {
        // 裝置跟 Telepy 在同一個區網：whoami 回的是內網位址，不算公網 IP，但記下來給 log。
        // Same LAN as Telepy: not a public IP, but kept for the log.
        let same_lan = parse_output("h\n@@telepy@@\n@@telepy@@\n192.168.0.205\n");
        assert_eq!((same_lan.public_ip, same_lan.public_source), (None, None));
        assert_eq!(same_lan.whoami_saw, Some("192.168.0.205".parse().unwrap()));
        // Telepy 前面的代理在 Docker 裡：每個人都是那個 bridge 位址。/ A proxy in Docker: everyone is the bridge address.
        assert_eq!(parse_output("@@telepy@@\n@@telepy@@\n172.19.0.1\n").whoami_saw, Some("172.19.0.1".parse().unwrap()));
        let junk = parse_output("h\n@@telepy@@\n@@telepy@@\n<html>error</html>\n");
        assert_eq!((junk.public_ip, junk.whoami_saw), (None, None));
        assert_eq!(parse_output("bad host name!\n@@telepy@@\n@@telepy@@\n").hostname, None);
        assert!(parse_output("").is_empty());
    }

    #[test]
    fn builds_safe_commands() {
        let urls = vec!["https://telepy.example.com/api/whoami".to_string()];
        let posix = posix_command(&urls);
        assert!(posix.starts_with("sh -c '"), "{posix}");
        assert!(posix.contains("curl -fsS -m 5"), "{posix}");
        assert!(posix.contains("https://telepy.example.com/api/whoami"));
        assert!(!posix_command(&[]).contains("curl"), "no whoami when the gateway already sees a public peer");
        assert!(windows_script(&urls).contains("Invoke-RestMethod"));
        // 編碼送出，最多兩個很長的網址也放得進 cmd 的一行。/ Sent encoded; even two long URLs fit cmd's line.
        let long: Vec<String> = (0..2).map(|i| format!("https://{}{i}.example.com/api/whoami", "t".repeat(60))).collect();
        let win = windows_command(&long);
        assert!(win.starts_with("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand "), "{win}");
        assert!(win.len() < crate::tunnel_service::CMD_LINE_MAX, "{}", win.len());
        assert!(!safe_url("https://evil.example/'; rm -rf / #"));
        assert!(!safe_url("https://x.example/$(id)"), "no command substitution");
        assert!(!safe_url("https://x.example/%PATH%"), "no cmd.exe variables");
        assert!(!safe_url("ftp://x.example/ip"));
        assert!(safe_url("http://127.0.0.1:8787/api/whoami"));
        assert!(safe_url("https://api.ipify.org/?format=text&x=1"));
        assert_eq!(posix_lookup_command("https://api.ipify.org"), "sh -c 'for u in '\\''https://api.ipify.org'\\''; do curl -fsS -m 5 \"$u\" 2>/dev/null && break || wget -qO- -T 5 \"$u\" 2>/dev/null && break; done'");
        let win = windows_fetch(&["https://api.ipify.org".to_string()]);
        assert!(win.starts_with("foreach ($i in 1) { try { (Invoke-RestMethod"), "{win}");
        assert!(win.contains("-Uri 'https://api.ipify.org'"), "{win}");
        assert!(windows_lookup_command("https://api.ipify.org").contains(" -EncodedCommand "));
    }

    #[test]
    fn the_fourth_section_holds_the_facts() {
        let out = "pi\n@@telepy@@\n@@telepy@@\n\n@@telepy@@\nnow=1\nkernel=Linux 6.6.51\narch=aarch64\ndisk_total_kb=30000000\ndisk_avail_kb=20000000\n";
        let info = parse_output(out);
        assert_eq!(info.hostname.as_deref(), Some("pi"));
        assert_eq!(info.public_ip, None, "the facts are not a whoami answer");
        assert_eq!(info.facts.kernel.as_deref(), Some("Linux 6.6.51"));
        assert!(info.facts_json().unwrap().contains("\"arch\":\"aarch64\""));
        // 只有基本狀況也算有回答。/ Facts alone count as an answer.
        assert!(!parse_output("@@telepy@@\n@@telepy@@\n@@telepy@@\nkernel=Linux 6.6\n").is_empty());
        assert_eq!(parse_output("pi\n@@telepy@@\n@@telepy@@\n").facts_json(), None);
        let posix = posix_command(&[]);
        assert!(posix.contains("df -Pk /") && posix.contains("/proc/meminfo"), "{posix}");
        assert!(windows_script(&[]).contains("CurrentBuildNumber") && windows_script(&[]).contains("GetAllNetworkInterfaces"));
        assert!(!WINDOWS_INTERFACES.contains('"') && !WINDOWS_INTERFACES.contains('%'), "goes inside cmd.exe's -Command \"…\"");
    }

    #[test]
    fn alerts_and_refreshes_are_throttled() {
        let s = DeviceInfoState::default();
        let t0 = Instant::now();
        assert!(s.should_warn(1, "disk", t0));
        assert!(!s.should_warn(1, "disk", t0 + Duration::from_secs(3600)), "once per 24 h");
        assert!(s.should_warn(1, "reboot", t0), "per kind");
        assert!(s.should_warn(2, "disk", t0), "per tunnel");
        assert!(s.should_warn(1, "disk", t0 + WARN_EVERY));
        assert_eq!(s.begin_refresh(1, t0), Ok(()));
        assert_eq!(s.begin_refresh(1, t0 + Duration::from_secs(15)), Err(45));
        assert_eq!(s.begin_refresh(2, t0), Ok(()));
        assert_eq!(s.begin_refresh(1, t0 + REFRESH_EVERY), Ok(()));
    }

    #[test]
    fn lookup_answers_must_be_public() {
        assert_eq!(parse_lookup("114.34.69.11\n"), Some("114.34.69.11".parse().unwrap()));
        assert_eq!(parse_lookup("  2001:4860:4860::8888 "), Some("2001:4860:4860::8888".parse().unwrap()));
        assert_eq!(parse_lookup("::ffff:114.34.69.11"), Some("114.34.69.11".parse().unwrap()), "IPv4-mapped is canonicalised");
        for bad in ["", "192.168.0.1", "100.64.0.1", "127.0.0.1", "<html>rate limited</html>", "error: 114.34.69.11"] {
            assert_eq!(parse_lookup(bad), None, "{bad:?}");
        }
    }
}
