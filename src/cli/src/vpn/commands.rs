//! 系統指令：特權那一半的參數、路由、Windows 的名稱規則與 DNS 伺服器、macOS / Linux 的名稱設定、本機 SOCKS 是誰的、
//! 預設路由與例外路由、IPv6 路由。
//! System commands: the privileged half's arguments, routes, Windows name rules and DNS servers, macOS / Linux name
//! settings, who owns the local SOCKS port, the default route and its exceptions, the IPv6 routes.

use super::*;

/// 特權那一半（`sudo telepy _vpn …`）要知道的事。/ What the privileged half (`sudo telepy _vpn …`) needs to know.
#[derive(Debug, Clone, Default)]
pub struct Helper {
    pub socks_port: u16,
    pub nets: Vec<Net>,
    pub dns_domains: Vec<String>,
    pub dns_server: Option<Ipv4Addr>,
    /// 裝置上 carrier 的 agent：本機轉接的 port 與通行碼檔。/ The device carrier's agent: the local bridge port and token file.
    pub agent: Option<(u16, String)>,
    /// 名稱能不能交給裝置的 sshd（Mac 不行）。/ Whether names may be handed to the device's sshd (not on a Mac).
    pub sshd_names: bool,
    /// 要照原本的路出去的主機（Telepy 伺服器）。/ Hosts that stay on their original path (the Telepy server).
    pub bypass: Vec<String>,
    /// IPv6 也收進來拒絕掉（`--all`）。/ Take IPv6 in and refuse it (`--all`).
    pub block_v6: bool,
    pub owner: u32,
}

pub fn helper_argv(h: &Helper) -> Vec<String> {
    let mut out = vec!["_vpn".to_string(), "--socks".to_string(), format!("127.0.0.1:{}", h.socks_port), "--owner".to_string(), h.owner.to_string()];
    if let Some(ip) = h.dns_server {
        out.push("--dns-server".into());
        out.push(ip.to_string());
    }
    if let Some((port, token)) = &h.agent {
        out.extend(["--agent".to_string(), format!("127.0.0.1:{port}"), "--agent-token".to_string(), token.clone()]);
    }
    if !h.sshd_names {
        out.push("--no-sshd-names".into());
    }
    if h.block_v6 {
        out.push("--block-v6".into());
    }
    for host in &h.bypass {
        out.push("--bypass".into());
        out.push(host.clone());
    }
    for n in &h.nets {
        out.push("--net".into());
        out.push(n.to_string());
    }
    for d in &h.dns_domains {
        out.push("--dns-domain".into());
        out.push(d.clone());
    }
    out
}

/// Windows：`netsh interface <ipv4|ipv6> <add|delete> route …` 的開頭。`store=active` = 不寫進開機設定，重開機就沒了。
/// Windows: the start of `netsh interface <ipv4|ipv6> <add|delete> route …`. `store=active` = never written to the boot
/// configuration, so a restart clears whatever a crash left.
fn netsh_route(family: &str, verb: &str, prefix: &str, dev: &str) -> Vec<String> {
    vec!["netsh".into(), "interface".into(), family.into(), verb.into(), "route".into(), format!("prefix={prefix}"), format!("interface={dev}"), "store=active".into()]
}

/// Windows PowerShell（每台 Windows 10 / 11 都有）跑一段指令：輸出是我們自己排的 ASCII，不受系統語言影響。
/// One script through Windows PowerShell (on every Windows 10 / 11): the output is ASCII we format ourselves, so the
/// system language doesn't matter.
pub fn powershell(script: &str) -> Vec<String> {
    vec!["powershell".into(), "-NoProfile".into(), "-NonInteractive".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-Command".into(), script.into()]
}

/// 把網段導進虛擬網卡的指令。/ The commands routing the networks into the TUN device.
pub fn route_commands(os: Os, dev: &str, nets: &[Net]) -> Vec<Vec<String>> {
    nets.iter()
        .map(|n| match os {
            Os::Macos => vec!["route".into(), "-q".into(), "-n".into(), "add".into(), "-net".into(), n.to_string(), "-interface".into(), dev.into()],
            Os::Linux => vec!["ip".into(), "route".into(), "replace".into(), n.to_string(), "dev".into(), dev.into()],
            // 0.0.0.0 = 直接在這張網卡上（Wintun 是第三層的網卡，沒有鄰居要找）。/ 0.0.0.0 = on-link (Wintun is a layer-3 adapter: no neighbour to find).
            Os::Windows => [netsh_route("ipv4", "add", &n.to_string(), dev), vec!["nexthop=0.0.0.0".into()]].concat(),
        })
        .collect()
}

/// Windows 的名稱規則（NRPT）註解：收工時靠它認出自己加的。/ The comment on Windows name rules (NRPT): how our own are found again.
pub const NRPT_COMMENT: &str = "telepy vpn";

/// Windows：這些網域底下的名字問 VPN（名稱解析原則表 NRPT，每個網域一條規則）。先清掉上次沒收乾淨的同名規則。
/// Windows: names under these domains are asked of the VPN (the Name Resolution Policy Table, one rule per domain).
/// Rules of ours left by a run that could not clean up are removed first.
pub fn windows_nrpt_add(domains: &[String]) -> Vec<Vec<String>> {
    let mut out = vec![windows_nrpt_remove(domains)];
    for d in domains {
        out.push(powershell(&format!("Add-DnsClientNrptRule -Namespace '.{d}' -NameServers '{DNS_ADDR}' -Comment '{NRPT_COMMENT}' -ErrorAction Stop")));
    }
    out
}

/// Windows：拿掉我們加的那些規則（只動註解是我們的、網域也對得上的）；每條都試，有一條拿不掉就以非零結束。
/// Windows: remove those rules (only ones with our comment and one of these domains); each is tried, and the exit code is
/// non-zero when any could not be removed.
pub fn windows_nrpt_remove(domains: &[String]) -> Vec<String> {
    let names = domains.iter().map(|d| format!("'.{d}'")).collect::<Vec<_>>().join(",");
    powershell(&format!(
        "$ErrorActionPreference = 'Stop'; $bad = 0; $n = @({names}); Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' -and ($_.Namespace | Where-Object {{ $n -contains $_ }}) }} | ForEach-Object {{ try {{ Remove-DnsClientNrptRule -Name $_.Name -Force }} catch {{ $bad++; [Console]::Error.WriteLine($_) }} }}; if ($bad) {{ exit 1 }}"
    ))
}

/// Windows：拿掉所有我們加的名稱規則（服務啟動時用：上一次沒收乾淨的）。/ Windows: remove every name rule of ours (at service start: what an earlier run could not undo).
pub fn windows_nrpt_remove_all() -> Vec<String> {
    powershell(&format!("$ErrorActionPreference = 'Stop'; $bad = 0; Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} | ForEach-Object {{ try {{ Remove-DnsClientNrptRule -Name $_.Name -Force }} catch {{ $bad++; [Console]::Error.WriteLine($_) }} }}; if ($bad) {{ exit 1 }}"))
}

/// Windows：這台電腦用的 IPv4 DNS 伺服器，一行一個。/ Windows: this computer's IPv4 DNS servers, one a line.
pub fn windows_nameservers_command() -> Vec<String> {
    powershell("(Get-DnsClientServerAddress -AddressFamily IPv4).ServerAddresses")
}

/// 一行一個位址的輸出裡的 IPv4。/ The IPv4 addresses in one-a-line output.
pub fn address_lines(text: &str) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for ip in text.lines().filter_map(|l| l.trim().parse().ok()) {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// macOS：每個網域一個 `/etc/resolver/<網域>`，只有這些名字問 VPN。/ macOS: one `/etc/resolver/<domain>` per domain.
pub fn macos_resolver(domain: &str) -> (String, String) {
    (format!("/etc/resolver/{domain}"), format!("# telepy vpn: names under {domain} go to the device\nnameserver {DNS_ADDR}\n"))
}

/// Linux（systemd-resolved）：這張網卡的 DNS 與只走它的網域。/ Linux (systemd-resolved): this link's DNS and routing-only domains.
pub fn linux_resolved_commands(dev: &str, domains: &[String]) -> Vec<Vec<String>> {
    let mut domain = vec!["resolvectl".to_string(), "domain".into(), dev.into()];
    domain.extend(domains.iter().map(|d| format!("~{d}")));
    vec![vec!["resolvectl".into(), "dns".into(), dev.into(), DNS_ADDR.to_string()], domain]
}

/// 誰在 127.0.0.1 的這個 port 上聽（`ssh -D`）：`telepy vpn` 被硬砍時它會留下來，佔著 port、裝置那邊也一直看到一個
/// SSH 連線。Linux 不用：那裡 ssh 跟著 telepy 一起結束（`PR_SET_PDEATHSIG`）。
/// Who listens on this 127.0.0.1 port (the `ssh -D`): when `telepy vpn` is killed it stays, holding the port and showing
/// the device an SSH session. Not on Linux, where ssh ends with telepy (`PR_SET_PDEATHSIG`).
pub fn socks_owner_command(os: Os, port: u16) -> Option<Vec<String>> {
    match os {
        Os::Macos => Some(vec!["/usr/sbin/lsof".into(), "-nP".into(), format!("-iTCP@127.0.0.1:{port}"), "-sTCP:LISTEN".into(), "-Fpc".into()]),
        Os::Windows => Some(powershell(&format!(
            "Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | ForEach-Object {{ \"$($_.OwningProcess) $((Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue).ProcessName)\" }}"
        ))),
        Os::Linux => None,
    }
}

/// 讀 [`socks_owner_command`] 的輸出：(pid, 程式名稱)。/ Reads [`socks_owner_command`]'s output: (pid, program name).
pub fn parse_socks_owner(os: Os, out: &str) -> Option<(u32, String)> {
    match os {
        // lsof -F：`p<pid>` 一行、`c<名稱>` 一行。/ lsof -F: a `p<pid>` line, then a `c<name>` line.
        Os::Macos => {
            let pid = out.lines().find_map(|l| l.strip_prefix('p')?.parse().ok())?;
            let name = out.lines().find_map(|l| l.strip_prefix('c'))?;
            Some((pid, name.to_string()))
        }
        Os::Windows => {
            let mut w = out.lines().next()?.split_whitespace();
            Some((w.next()?.parse().ok()?, w.next()?.to_string()))
        }
        Os::Linux => None,
    }
}

/// 這台電腦原本的預設路由：閘道（點對點連線沒有）與網卡。/ This computer's own default route: the gateway (none on a point-to-point link) and the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultRoute {
    pub gateway: Option<Ipv4Addr>,
    pub dev: String,
}

/// 讀預設路由的指令。/ The command that reads the default route.
pub fn default_route_command(os: Os) -> Vec<String> {
    match os {
        Os::Macos => ["route", "-n", "get", "default"].map(String::from).to_vec(),
        Os::Linux => ["ip", "-4", "route", "show", "default"].map(String::from).to_vec(),
        // 每條預設路由一行「總 metric 下一站 介面編號」，只看接著的介面。`route print` 的欄位會跟著系統語言變，不用它。
        // One line per default route, "total-metric next-hop interface-index", connected interfaces only. `route print`
        // changes with the system language, so it isn't used.
        Os::Windows => powershell(
            "Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | ForEach-Object { $i = Get-NetIPInterface -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue; if ($i -and $i.ConnectionState -eq 'Connected') { '{0} {1} {2}' -f ($_.RouteMetric + $i.InterfaceMetric), $_.NextHop, $_.ifIndex } }",
        ),
    }
}

/// 讀 `route -n get default`（macOS：`gateway: X`、`interface: en0`）或 `ip -4 route show default`
/// （Linux：`default via X dev eth0 …`，點對點是 `default dev ppp0`；有好幾條取第一條 = metric 最小）。
/// Reads `route -n get default` (macOS) or `ip -4 route show default` (Linux; the first line = the lowest metric).
pub fn parse_default_route(os: Os, text: &str) -> Option<DefaultRoute> {
    match os {
        Os::Macos => {
            let field = |name: &str| text.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_string()));
            let dev = field("interface:").filter(|d| !d.is_empty())?;
            Some(DefaultRoute { gateway: field("gateway:").and_then(|g| g.parse().ok()), dev })
        }
        Os::Linux => {
            let line = text.lines().find(|l| l.trim_start().starts_with("default"))?;
            let words: Vec<&str> = line.split_whitespace().collect();
            let after = |key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i.saturating_add(1))).copied();
            Some(DefaultRoute { gateway: after("via").and_then(|g| g.parse().ok()), dev: after("dev")?.to_string() })
        }
        // 「metric 下一站 介面編號」：取 metric 最小的；下一站 0.0.0.0 = 沒有閘道（直接在那張網卡上）。
        // "metric next-hop interface-index": the lowest metric wins; a next hop of 0.0.0.0 = no gateway (on-link).
        Os::Windows => text
            .lines()
            .filter_map(|l| {
                let w: Vec<&str> = l.split_whitespace().collect();
                let [metric, hop, dev] = w.as_slice() else { return None };
                let (metric, hop, _) = (metric.parse::<u64>().ok()?, hop.parse::<Ipv4Addr>().ok()?, dev.parse::<u32>().ok()?);
                Some((metric, DefaultRoute { gateway: (!hop.is_unspecified()).then_some(hop), dev: dev.to_string() }))
            })
            .min_by_key(|(metric, _)| *metric)
            .map(|(_, route)| route),
    }
}

/// 讓一個位址照原本的路出去（不進 VPN）：到 Telepy 伺服器的那條連線不能被自己吞掉。/32 比任何網段都精確。
/// Keeps one address on its original path (outside the VPN): the connection to the Telepy server must not be swallowed
/// by the VPN it carries. A /32 beats every network route.
pub fn bypass_add(os: Os, via: &DefaultRoute, ip: Ipv4Addr) -> Vec<String> {
    let mut out: Vec<String> = match os {
        Os::Macos => vec!["route".into(), "-q".into(), "-n".into(), "add".into(), "-host".into(), ip.to_string()],
        Os::Linux => vec!["ip".into(), "route".into(), "replace".into(), format!("{ip}/32")],
        Os::Windows => netsh_route("ipv4", "add", &format!("{ip}/32"), &via.dev),
    };
    match (os, via.gateway) {
        (Os::Macos, Some(gw)) => out.push(gw.to_string()),
        (Os::Macos, None) => out.extend(["-interface".to_string(), via.dev.clone()]),
        (Os::Linux, Some(gw)) => out.extend(["via".to_string(), gw.to_string(), "dev".to_string(), via.dev.clone()]),
        (Os::Linux, None) => out.extend(["dev".to_string(), via.dev.clone()]),
        (Os::Windows, gw) => out.push(format!("nexthop={}", gw.unwrap_or(Ipv4Addr::UNSPECIFIED))),
    }
    out
}

/// 收工時把那條例外路由拿掉。/ Removes that exception when the VPN stops.
pub fn bypass_del(os: Os, via: &DefaultRoute, ip: Ipv4Addr) -> Vec<String> {
    match os {
        Os::Macos => vec!["route".into(), "-q".into(), "-n".into(), "delete".into(), "-host".into(), ip.to_string()],
        Os::Linux => vec!["ip".into(), "route".into(), "del".into(), format!("{ip}/32")],
        // netsh 刪路由要說是哪張網卡上的。/ netsh wants to know which interface the route is on.
        Os::Windows => netsh_route("ipv4", "delete", &format!("{ip}/32"), &via.dev),
    }
}

/// 把所有 IPv6 也導進虛擬網卡（同樣拆成兩個 /1），好在那裡拒絕掉。不這樣做的話，有 IPv6 的電腦連雙協定的網站時
/// 會直接從自己的網路出去，「從裝置出去」就不成立了。
/// Routes all IPv6 into the TUN device too (two /1 routes again) so it can be refused there. Otherwise a computer with
/// IPv6 reaches dual-stack sites straight from its own network, and "leaves through the device" would not be true.
pub fn v6_routes(os: Os, dev: &str) -> Vec<Vec<String>> {
    ["::/1", "8000::/1"]
        .iter()
        .map(|n| match os {
            Os::Macos => vec!["route".into(), "-q".into(), "-n".into(), "add".into(), "-inet6".into(), "-net".into(), (*n).to_string(), "-interface".into(), dev.into()],
            Os::Linux => vec!["ip".into(), "-6".into(), "route".into(), "replace".into(), (*n).to_string(), "dev".into(), dev.into()],
            Os::Windows => netsh_route("ipv6", "add", n, dev),
        })
        .collect()
}
