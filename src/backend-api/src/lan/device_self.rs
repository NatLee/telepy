//! 裝置自己（純函式）：它在聽哪些 port（`ss` / `netstat` / `lsof` / PowerShell 的輸出）、預設閘道是誰（`ip route` /
//! `route -n get default` / `netstat -rn` / PowerShell），以及兩次掃描之間變了什麼（新出現、不見了、port 開關）。執行在
//! `scan.rs`，這裡只解析與比較。
//! The device itself (pure): which ports it listens on (from `ss` / `netstat` / `lsof` / PowerShell), its default
//! gateway (from `ip route` / `route -n get default` / `netstat -rn` / PowerShell), and what changed between two scans
//! (new hosts, gone ones, ports opened / closed). `scan.rs` runs the commands; this file parses and compares.

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use serde::Serialize;

/// 裝置上列出正在聽的 TCP port：依序試 `ss`、Linux 的 `netstat -ltn`、macOS / BSD 的 `netstat -an -p tcp`、`lsof`，用第一個
/// 真的列出 LISTEN 的。不能用 `||` 串：macOS 的 `netstat -ltn` 成功結束卻只列連線、沒有 LISTEN。包在 `sh -c` 裡，登入 shell
/// 是 fish 也能跑。
/// Lists the device's listening TCP ports: tries `ss`, Linux `netstat -ltn`, macOS / BSD `netstat -an -p tcp` and
/// `lsof` in turn and keeps the first that really lists LISTEN. Not a `||` chain: macOS' `netstat -ltn` exits 0 with
/// connections only. Wrapped in `sh -c` so a fish login shell runs it too.
pub const LISTEN_POSIX: &str = "sh -c 'for c in \"ss -ltnH\" \"netstat -ltn\" \"netstat -an -p tcp\" \"lsof -nP -iTCP -sTCP:LISTEN\"; do o=$($c 2>/dev/null) || continue; case \"$o\" in *LISTEN*) printf \"%s\\n\" \"$o\"; exit 0;; esac; done'";
/// Windows：.NET 的 `GetActiveTcpListeners`。不用 `Get-NetTCPConnection`：它走 CIM，一般帳號經 SSH 登入時被拒。
/// Windows: .NET's `GetActiveTcpListeners`. Not `Get-NetTCPConnection`: it goes through CIM, which refuses a plain
/// account logged in over SSH.
pub const LISTEN_WINDOWS_SCRIPT: &str = "[Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners() | ForEach-Object { 'LISTEN|' + $_.Address + '|' + $_.Port }";
pub fn listen_windows() -> String {
    crate::tunnel_service::powershell_command(LISTEN_WINDOWS_SCRIPT)
}
/// 預設閘道：三個工具都問（沒有的就沒輸出），解析取第一個。`ip route` 沒有預設路由時是空的，不擋後面的。
/// The default gateway: all three tools are asked (missing ones print nothing) and the first answer parsed wins.
pub const GATEWAY_POSIX: &str = "ip -4 route show default 2>/dev/null; route -n get default 2>/dev/null; netstat -rn 2>/dev/null";
/// Windows：各張啟用中網卡的 IPv4 閘道（.NET，不經 CIM 的 `Get-NetRoute`）。/ Windows: the IPv4 gateways of the
/// interfaces that are up (.NET, not `Get-NetRoute`, which goes through CIM).
pub const GATEWAY_WINDOWS_SCRIPT: &str = "[Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() | Where-Object { $_.OperationalStatus -eq 'Up' } | ForEach-Object { $_.GetIPProperties().GatewayAddresses } | Where-Object { $_.Address.AddressFamily -eq 'InterNetwork' } | ForEach-Object { 'GATEWAY|' + $_.Address }";
pub fn gateway_windows() -> String {
    crate::tunnel_service::powershell_command(GATEWAY_WINDOWS_SCRIPT)
}
/// 裝置自己的服務最多記幾個 port。/ At most this many of the device's own ports are kept.
pub const MAX_OWN_PORTS: usize = 64;

/// `位址:port` 的最後一段 port（`*:22`、`[::]:22`、`0.0.0.0:22`、macOS 的 `*.22`、`127.0.0.1.631`）。
/// Splits `address:port` (also macOS' `address.port`) into (address, port).
fn split_endpoint(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    let cut = s.rfind([':', '.'])?;
    let port: u16 = s.get(cut.saturating_add(1)..).unwrap_or_default().parse().ok()?;
    let addr = s.get(..cut).unwrap_or_default().trim_start_matches('[').trim_end_matches(']').to_string();
    Some((if addr.is_empty() { "*".into() } else { addr }, port))
}

/// 正在聽的 (位址, port)。認得 `ss -ltnH`、`netstat -ltn`、`netstat -an -p tcp`（macOS）、`lsof`，以及 PowerShell 的
/// `LISTEN|位址|port`。看不懂的行略過。
/// Listening (address, port) pairs from `ss -ltnH`, `netstat -ltn`, macOS `netstat -an -p tcp`, `lsof` and the
/// PowerShell `LISTEN|address|port` lines; unknown lines are skipped.
pub fn parse_listening(text: &str) -> Vec<(String, u16)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("LISTEN|") {
            let mut parts = rest.split('|');
            if let (Some(a), Some(p)) = (parts.next(), parts.next().and_then(|p| p.trim().parse().ok())) {
                out.push((a.trim().to_string(), p));
            }
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(&first) = words.first() else { continue };
        // ss -ltnH：LISTEN 0 4096 0.0.0.0:22 0.0.0.0:*
        if first == "LISTEN" && words.len() >= 4 {
            if let Some(e) = words.get(3).and_then(|w| split_endpoint(w)) {
                out.push(e);
            }
            continue;
        }
        // netstat（Linux / macOS）：tcp[46] … 本機位址 遠端位址 LISTEN / netstat (Linux / macOS): local address is the 4th word.
        if first.starts_with("tcp") && words.last() == Some(&"LISTEN") && words.len() >= 6 {
            if let Some(e) = words.get(3).and_then(|w| split_endpoint(w)) {
                out.push(e);
            }
            continue;
        }
        // lsof：… TCP *:22 (LISTEN)
        if line.ends_with("(LISTEN)") {
            if let Some(i) = words.iter().position(|w| *w == "TCP") {
                if let Some(e) = words.get(i.saturating_add(1)).and_then(|w| split_endpoint(w)) {
                    out.push(e);
                }
            }
        }
    }
    out
}

/// 從裝置自己連得到的 port（聽在所有位址或 loopback 上的），排好、去重、最多 [`MAX_OWN_PORTS`] 個。
/// The ports reachable from the device itself (bound to every address or to loopback), sorted, unique, capped.
pub fn local_ports(listening: &[(String, u16)]) -> Vec<u16> {
    let reachable = |a: &str| matches!(a, "*" | "0.0.0.0" | "::" | "::1" | "localhost") || a.starts_with("127.") || a.starts_with("::ffff:127.");
    let set: BTreeSet<u16> = listening.iter().filter(|(a, p)| *p > 0 && reachable(a)).map(|(_, p)| *p).collect();
    set.into_iter().take(MAX_OWN_PORTS).collect()
}

/// 一定不是網頁的常見 port（SSH、資料庫、檔案分享…）：瀏覽器打不開，列在「其他」。
/// Well-known ports that never serve a web page (SSH, databases, file sharing…): listed under "other", not opened.
pub const NOT_WEB_PORTS: &[u16] = &[21, 22, 23, 25, 53, 88, 110, 111, 139, 143, 389, 445, 465, 548, 587, 636, 993, 995, 1433, 1521, 1883, 2049, 3306, 3389, 5432, 5672, 5900, 5901, 6379, 11211, 21118, 27017];

/// Chromium 拒絕連的 port（`net/base/port_util.cc` 的 `kRestrictedPorts`，2026-12 抄的）：遠端瀏覽器打不開，所以不算網頁、
/// 也不去確認。/ Ports Chromium refuses (`kRestrictedPorts` in `net/base/port_util.cc`, copied 2026-12): the remote browser
/// can't open them, so they are not web pages and are never checked.
pub const BROWSER_BLOCKED: &[u16] = &[
    1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6697, 10080,
];

/// 這個 port 有可能是瀏覽器打得開的網頁嗎：不是常見的非網頁服務、不是送不得的（[`super::fingerprint::NEVER_SEND`]，像 9100
/// 送什麼就印什麼的印表機）、Chromium 也不擋。確認（[`super::scan::check_own_web`]）只對這些送請求。
/// Could this port be a page the browser opens: not a well-known non-web service, not one nothing may be sent to
/// ([`super::fingerprint::NEVER_SEND`], e.g. a 9100 printer that prints whatever arrives), not blocked by Chromium. Checks
/// only ever send to these.
pub fn may_be_web(port: u16) -> bool {
    !NOT_WEB_PORTS.contains(&port) && !super::fingerprint::NEVER_SEND.contains(&port) && !BROWSER_BLOCKED.contains(&port)
}

/// 遠端瀏覽器能不能打開裝置自己的某個 port。`web`：`seen` = 上次掃描真的看到網頁、`usual` = 這個 port 通常是網頁、
/// `maybe` = 不知道（自己架的服務，點了才知道）、`no` = 不是網頁。
/// Whether the remote browser can open one of the device's own ports. `web`: `seen` = the last scan saw a page there,
/// `usual` = a port that usually serves one, `maybe` = unknown (a self-hosted service; try it), `no` = not a web page.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BrowsePort {
    pub port: u16,
    pub web: &'static str,
    pub scheme: Option<&'static str>,
    pub url: Option<String>,
    /// 上次掃描讀到的頁面標題 / Server。/ The page title or Server header the last scan read.
    pub title: Option<String>,
    /// 上次掃描認出的協定（`ssh`、`mysql`…）。/ The protocol the last scan recognised.
    pub proto: Option<String>,
    /// 只聽在 loopback：只有裝置自己（和經它的瀏覽器）連得到。/ Bound to loopback only: reachable from the device alone.
    pub loopback_only: bool,
    /// `scheme` 是照 port 猜的（`usual` / `maybe`），還沒有人真的連過。/ `scheme` is guessed from the port; nobody has connected yet.
    pub guess: bool,
    /// 剛才的確認（[`super::scan::check_own_web`]）：`page` = 有網頁回應、`silent` = 沒有；沒確認過 = None。
    /// The check just made: `page` = a page answered, `silent` = none did; None = not checked.
    pub check: Option<&'static str>,
}

/// 確認一個 port 的結果，給遠端瀏覽器面板（`GET …/remote-browser/ports/{port}/check`）。`scheme` = None：沒有網頁回應。
/// One port's check result for the remote browser panel. `scheme` None = no page answered.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PortCheck {
    pub port: u16,
    pub scheme: Option<&'static str>,
    pub url: Option<String>,
    pub title: Option<String>,
}

/// 把確認到的網頁（或沒有）變成 [`PortCheck`]。網址一律 `localhost`（瀏覽器從裝置連出去）。
/// What a check found (or didn't) as a [`PortCheck`]; the URL is always `localhost` (the browser connects from the device).
pub fn port_check(port: u16, found: Option<&super::fingerprint::Service>) -> PortCheck {
    // 要真的有 HTTP 回應才算網頁：只握得了 TLS（拿到憑證）的不一定是網頁。/ Only a real HTTP answer is a page; a TLS handshake alone is not.
    let found = found.filter(|s| s.status.is_some());
    let scheme = found.and_then(|s| match s.proto.as_str() {
        "https" => Some("https"),
        "http" => Some("http"),
        _ => None,
    });
    PortCheck {
        port,
        scheme,
        url: scheme.map(|s| super::web::web_url("localhost", port, s)),
        title: found.and_then(|s| s.title.clone().or_else(|| s.server.clone())).filter(|t| !t.trim().is_empty()),
    }
}

impl BrowsePort {
    /// 套上確認結果：有網頁 → 不再是猜的（`seen`、它的 scheme、網址與標題）；沒有 → 照舊是猜的，只記下沒回應。
    /// Apply a check: a page → no longer a guess (`seen`, its scheme, URL and title); none → still the guess, marked silent.
    pub fn apply(&mut self, c: &PortCheck) {
        match c.scheme {
            Some(s) => {
                self.web = "seen";
                self.scheme = Some(s);
                self.url = c.url.clone();
                self.title = c.title.clone().or(self.title.take());
                self.guess = false;
                self.check = Some("page");
            }
            None => self.check = Some("silent"),
        }
    }
}

/// 面板的順序：網頁排前面（看到的、通常是的、不知道的），不是網頁的排最後；同類照 port。
/// The panel's order: web first (seen, usual, unknown), non-web last; by port within a kind.
pub fn sort_ports(ports: &mut [BrowsePort]) {
    let rank = |w: &str| match w {
        "seen" => 0,
        "usual" => 1,
        "maybe" => 2,
        _ => 3,
    };
    ports.sort_by_key(|b| (rank(b.web), b.port));
}

/// 裝置在聽的 port 給瀏覽器面板看的樣子：網頁排前面（看到的、通常是的、不知道的），不是網頁的排最後；同類照 port。
/// `seen` = 上次掃描存下來的裝置自己的服務。網址一律是 `localhost`（瀏覽器是從裝置連出去的）。
/// The device's listening ports as the browser panel shows them: web first (seen, usual, unknown), non-web last, by port
/// within a kind. `seen` = the device's own services the last scan stored. URLs are always `localhost` (the browser
/// connects from the device).
pub fn browse_ports(listening: &[(String, u16)], seen: &[super::fingerprint::Service]) -> Vec<BrowsePort> {
    let loopback = |a: &str| matches!(a, "::1" | "localhost") || a.starts_with("127.") || a.starts_with("::ffff:127.");
    let mut out: Vec<BrowsePort> = local_ports(listening)
        .into_iter()
        .map(|port| {
            let svc = seen.iter().filter(|s| s.port == port).max_by_key(|s| matches!(s.proto.as_str(), "http" | "https"));
            // 掃描看到的只有真的回了 HTTP 才算（只握得了 TLS 的不算）。/ A scan's sighting counts only with a real HTTP answer.
            let seen_scheme = svc.filter(|s| s.status.is_some()).and_then(|s| match s.proto.as_str() {
                "https" => Some("https"),
                "http" => Some("http"),
                _ => None,
            });
            let other_proto = svc.is_some_and(|s| !matches!(s.proto.as_str(), "http" | "https" | "raw"));
            // 瀏覽器打不開 / 不能送的 port，掃描看過也一樣不是。/ Ports the browser can't open stay "no", whatever a scan saw.
            let (web, scheme) = match (seen_scheme, super::web::web_scheme(port)) {
                _ if !may_be_web(port) => ("no", None),
                (Some(s), _) => ("seen", Some(s)),
                _ if other_proto => ("no", None),
                (None, Some(s)) => ("usual", Some(s)),
                (None, None) => ("maybe", Some("http")),
            };
            BrowsePort {
                port,
                web,
                scheme,
                url: scheme.map(|s| super::web::web_url("localhost", port, s)),
                title: svc.and_then(|s| s.title.clone().or_else(|| s.server.clone())).filter(|t| !t.trim().is_empty()),
                proto: svc.map(|s| s.proto.clone()).filter(|p| p != "raw"),
                loopback_only: listening.iter().filter(|(_, p)| *p == port).all(|(a, _)| loopback(a)),
                guess: matches!(web, "usual" | "maybe"),
                check: None,
            }
        })
        .collect();
    sort_ports(&mut out);
    out
}

/// 預設閘道（IPv4）。認得 `ip route` 的 `default via X`、macOS 的 `gateway: X`、`netstat -rn` 的 `default X` /
/// `0.0.0.0 X`，以及 PowerShell 的 `GATEWAY|X`（0.0.0.0 = 沒有）。
/// The default IPv4 gateway from `ip route` (`default via X`), macOS (`gateway: X`), `netstat -rn` (`default X` /
/// `0.0.0.0 X`) or the PowerShell `GATEWAY|X` lines (0.0.0.0 = none).
pub fn parse_gateway(text: &str) -> Option<Ipv4Addr> {
    let ip = |s: &str| s.trim().parse::<Ipv4Addr>().ok().filter(|a| !a.is_unspecified());
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let found = if let Some(rest) = line.trim().strip_prefix("GATEWAY|") {
            ip(rest)
        } else if let Some(i) = words.iter().position(|w| *w == "via") {
            words.get(i.saturating_add(1)).and_then(|w| ip(w))
        } else if words.first() == Some(&"gateway:") {
            words.get(1).and_then(|w| ip(w))
        } else if matches!(words.first(), Some(&"default") | Some(&"0.0.0.0")) {
            words.get(1).and_then(|w| ip(w))
        } else {
            None
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// 兩次掃描之間變了什麼。/ What changed between two scans.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    /// 這次第一次看到的位址。/ Addresses seen for the first time.
    pub new: Vec<String>,
    /// 上次在、這次（同一批網段裡）沒看到的。/ Seen before, missing this time (within the scanned networks).
    pub gone: Vec<String>,
    /// port 有開有關的。/ Hosts whose open ports changed.
    pub changed: Vec<PortChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortChange {
    pub address: String,
    pub opened: Vec<u16>,
    pub closed: Vec<u16>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.new.is_empty() && self.gone.is_empty() && self.changed.is_empty()
    }
}

/// 比較掃描前（位址 → 上次的 port，只含掃描找到的、在這次網段裡的）與這次看到的（位址 → port）。只比這次也探過的
/// port：使用者這次少給幾個 port，不算「關了」。
/// Compare before (address → last ports; scan-found hosts within this scan's networks only) with what this scan saw.
/// Only ports probed this time are compared, so a shorter port list is not "closed".
pub fn changes(before: &BTreeMap<String, Vec<u16>>, after: &BTreeMap<String, Vec<u16>>, probed: &[u16]) -> Changes {
    let mut c = Changes::default();
    for (addr, ports) in after {
        match before.get(addr) {
            None => c.new.push(addr.clone()),
            Some(old) => {
                let old: BTreeSet<u16> = old.iter().copied().filter(|p| probed.contains(p)).collect();
                let now: BTreeSet<u16> = ports.iter().copied().filter(|p| probed.contains(p)).collect();
                let opened: Vec<u16> = now.difference(&old).copied().collect();
                let closed: Vec<u16> = old.difference(&now).copied().collect();
                if !opened.is_empty() || !closed.is_empty() {
                    c.changed.push(PortChange { address: addr.clone(), opened, closed });
                }
            }
        }
    }
    c.gone = before.keys().filter(|a| !after.contains_key(*a)).cloned().collect();
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse_ports_put_web_pages_first_and_never_offer_ssh() {
        use crate::lan::fingerprint::Service;
        let svc = |port: u16, proto: &str, title: Option<&str>| Service { port, proto: proto.into(), status: matches!(proto, "http" | "https").then_some(200), title: title.map(str::to_string), ..Default::default() };
        let listening = parse_listening("LISTEN 0 4096 0.0.0.0:22 0.0.0.0:*\nLISTEN 0 511 127.0.0.1:3000 0.0.0.0:*\nLISTEN 0 4096 [::]:22 [::]:*\nLISTEN 0 128 *:8443 *:*\nLISTEN 0 128 127.0.0.1:5432 0.0.0.0:*\nLISTEN 0 128 0.0.0.0:7681 0.0.0.0:*\nLISTEN 0 128 0.0.0.0:9999 0.0.0.0:*\nLISTEN 0 128 192.168.1.5:8080 0.0.0.0:*\n");
        // 上次掃描：8443 其實是 http、7681 有標題、9999 是 ssh。/ The last scan: 8443 is really http, 7681 has a title, 9999 speaks SSH.
        let seen = [svc(8443, "http", None), svc(7681, "http", Some("ttyd")), svc(9999, "ssh", None)];
        let v = browse_ports(&listening, &seen);
        let brief: Vec<(u16, &str, Option<&str>)> = v.iter().map(|b| (b.port, b.web, b.url.as_deref())).collect();
        assert_eq!(
            brief,
            [
                (7681, "seen", Some("http://localhost:7681/")),
                (8443, "seen", Some("http://localhost:8443/")),
                (3000, "usual", Some("http://localhost:3000/")),
                (22, "no", None),
                (5432, "no", None),
                (9999, "no", None),
            ],
            "a port bound to one LAN address only (8080) isn't reachable on localhost"
        );
        assert_eq!(v[0].title.as_deref(), Some("ttyd"));
        assert!(v.iter().find(|b| b.port == 3000).unwrap().loopback_only && !v.iter().find(|b| b.port == 22).unwrap().loopback_only);
        assert_eq!(v.iter().find(|b| b.port == 9999).unwrap().proto.as_deref(), Some("ssh"));
        // 沒掃過：不在任何表裡的 port 是「可能」，用 http 試。/ Never scanned: an unknown port is a "maybe", tried over http.
        let v = browse_ports(&[("0.0.0.0".into(), 5173), ("0.0.0.0".into(), 443)], &[]);
        assert_eq!(v.iter().map(|b| (b.port, b.web, b.url.as_deref())).collect::<Vec<_>>(), [(443, "usual", Some("https://localhost/")), (5173, "maybe", Some("http://localhost:5173/"))]);
    }

    #[test]
    fn a_check_turns_a_guess_into_what_answered() {
        use crate::lan::fingerprint::Service;
        // rpi 上的 noVNC 開在 8006（照表是 Proxmox 的 https）：猜成 https，確認後是 http、有標題、排到網頁那類。
        // noVNC on 8006 (the table says Proxmox, https): guessed https; the check says http, with its title, now a web page.
        let mut v = browse_ports(&[("0.0.0.0".into(), 22), ("0.0.0.0".into(), 8006), ("127.0.0.1".into(), 9999)], &[]);
        let guesses: Vec<(u16, bool, Option<&str>)> = v.iter().map(|b| (b.port, b.guess, b.scheme)).collect();
        assert_eq!(guesses, [(8006, true, Some("https")), (9999, true, Some("http")), (22, false, None)]);
        let novnc = Service { port: 8006, proto: "http".into(), status: Some(200), title: Some("noVNC".into()), ..Default::default() };
        let c = port_check(8006, Some(&novnc));
        assert_eq!(c, PortCheck { port: 8006, scheme: Some("http"), url: Some("http://localhost:8006/".into()), title: Some("noVNC".into()) });
        v[0].apply(&c);
        v[1].apply(&port_check(9999, None));
        sort_ports(&mut v);
        let after: Vec<(u16, &str, bool, Option<&str>, Option<&str>)> = v.iter().map(|b| (b.port, b.web, b.guess, b.url.as_deref(), b.check)).collect();
        assert_eq!(
            after,
            [(8006, "seen", false, Some("http://localhost:8006/"), Some("page")), (9999, "maybe", true, Some("http://localhost:9999/"), Some("silent")), (22, "no", false, None, None)],
            "nothing answering keeps the guess"
        );
        assert_eq!(v[0].title.as_deref(), Some("noVNC"));
        // 只有 Server 標頭也當名字；只握得了 TLS、沒有 HTTP 回應的不算網頁。/ A Server header names it; a TLS handshake alone isn't a page.
        let tls = Service { port: 9443, proto: "https".into(), status: Some(200), server: Some("nginx".into()), ..Default::default() };
        assert_eq!(port_check(9443, Some(&tls)).title.as_deref(), Some("nginx"));
        assert_eq!(port_check(9443, Some(&tls)).url.as_deref(), Some("https://localhost:9443/"));
        let cert_only = Service { port: 9443, proto: "https".into(), ..Default::default() };
        assert_eq!(port_check(9443, Some(&cert_only)).scheme, None);
        // 印表機的 9100、Chromium 擋的 6000：不是網頁，也不確認。/ A 9100 printer and Chromium's blocked 6000: not web, never checked.
        let v = browse_ports(&[("0.0.0.0".into(), 9100), ("0.0.0.0".into(), 6000), ("0.0.0.0".into(), 2222)], &[]);
        assert_eq!(v.iter().map(|b| (b.port, b.web, b.guess)).collect::<Vec<_>>(), [(2222, "maybe", true), (6000, "no", false), (9100, "no", false)]);
        assert!(!may_be_web(9100) && !may_be_web(6000) && !may_be_web(22) && may_be_web(8006));
        // 掃描看過也一樣：Chromium 擋的 6000 不是網頁；只握得了 TLS（沒有 HTTP 狀態）的 9443 還是猜的。
        // The same after a scan: Chromium's 6000 is no page; 9443 with a certificate but no HTTP status is still a guess.
        let scanned = [Service { port: 6000, proto: "http".into(), status: Some(200), ..Default::default() }, Service { port: 9443, proto: "https".into(), ..Default::default() }];
        let v = browse_ports(&[("0.0.0.0".into(), 6000), ("0.0.0.0".into(), 9443)], &scanned);
        assert_eq!(v.iter().map(|b| (b.port, b.web, b.guess)).collect::<Vec<_>>(), [(9443, "usual", true), (6000, "no", false)]);
    }

    #[test]
    fn listening_ports_from_every_tool() {
        let ss = "LISTEN 0 4096 0.0.0.0:22 0.0.0.0:*\nLISTEN 0 511 127.0.0.1:3000 0.0.0.0:*\nLISTEN 0 4096 [::]:22 [::]:*\nLISTEN 0 128 192.168.1.5:8080 0.0.0.0:*\n";
        let l = parse_listening(ss);
        assert_eq!(l.len(), 4);
        assert_eq!(local_ports(&l), [22, 3000], "a port bound to the LAN address only is not on localhost");
        let netstat = "Active Internet connections\nProto Recv-Q Send-Q Local Address Foreign Address State\ntcp        0      0 0.0.0.0:5000            0.0.0.0:*               LISTEN\ntcp6       0      0 :::80                   :::*                    LISTEN\n";
        assert_eq!(local_ports(&parse_listening(netstat)), [80, 5000]);
        let mac = "tcp4       0      0  127.0.0.1.631          *.*                    LISTEN     \ntcp46      0      0  *.5000                 *.*                    LISTEN     \ntcp4       0      0  10.0.0.2.52000         1.2.3.4.443            ESTABLISHED\n";
        assert_eq!(local_ports(&parse_listening(mac)), [631, 5000]);
        let lsof = "COMMAND  PID USER   FD   TYPE DEVICE SIZE/OFF NODE NAME\nsshd     812 root    3u  IPv4  1234      0t0  TCP *:22 (LISTEN)\nnode    1010 pi     21u  IPv6  5678      0t0  TCP [::1]:5173 (LISTEN)\n";
        assert_eq!(local_ports(&parse_listening(lsof)), [22, 5173]);
        let ps = "LISTEN|0.0.0.0|3389\nLISTEN|::|445\nLISTEN|127.0.0.1|5939\n";
        assert_eq!(local_ports(&parse_listening(ps)), [445, 3389, 5939]);
    }

    /// 在這台機器上真的跑一次（Linux 的 `ss`、macOS 的 `netstat -an -p tcp`）：剛開的 port 要列得出來。
    /// Run for real on this machine (Linux `ss`, macOS `netstat -an -p tcp`): a port just opened must be listed.
    #[cfg(unix)]
    #[test]
    fn the_listing_command_finds_a_real_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(LISTEN_POSIX).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(local_ports(&parse_listening(&text)).contains(&port) || parse_listening(&text).len() >= MAX_OWN_PORTS, "port {port} not in:\n{text}");
    }

    #[test]
    fn gateways_from_every_tool() {
        assert_eq!(parse_gateway("default via 192.168.1.1 dev eth0 proto dhcp metric 100\n"), Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(parse_gateway("   route to: default\ndestination: default\n       mask: default\n    gateway: 10.0.0.1\n  interface: en0\n"), Some(Ipv4Addr::new(10, 0, 0, 1)));
        assert_eq!(parse_gateway("Kernel IP routing table\nDestination Gateway Genmask\n0.0.0.0 172.16.0.254 0.0.0.0 UG 0 0 0 eth0\n"), Some(Ipv4Addr::new(172, 16, 0, 254)));
        assert_eq!(parse_gateway("Routing tables\ndefault            192.168.50.1       UGScg                 en0\n"), Some(Ipv4Addr::new(192, 168, 50, 1)));
        assert_eq!(parse_gateway("GATEWAY|0.0.0.0\nGATEWAY|192.168.0.1\n"), Some(Ipv4Addr::new(192, 168, 0, 1)));
        assert_eq!(parse_gateway("nothing here"), None);
    }

    #[test]
    fn what_changed_between_scans() {
        let before: BTreeMap<String, Vec<u16>> = [("10.0.0.2".to_string(), vec![22, 80]), ("10.0.0.3".to_string(), vec![445]), ("10.0.0.4".to_string(), vec![22, 9999])].into();
        let after: BTreeMap<String, Vec<u16>> = [("10.0.0.2".to_string(), vec![22, 443]), ("10.0.0.4".to_string(), vec![22]), ("10.0.0.9".to_string(), vec![80])].into();
        let c = changes(&before, &after, &[22, 80, 443, 445]);
        assert_eq!(c.new, ["10.0.0.9"]);
        assert_eq!(c.gone, ["10.0.0.3"]);
        assert_eq!(c.changed, [PortChange { address: "10.0.0.2".into(), opened: vec![443], closed: vec![80] }], "9999 was not probed this time, so it isn't 'closed'");
        assert!(changes(&after, &after, &[22]).is_empty());
    }
}
