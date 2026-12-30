//! 網段：第一個字是通道還是網段、讀網段、預設的網段、重疊與自己咬自己、`--dns-domain`，以及 `--all` 的網段與
//! 兩邊同一個網段時逐台導的主機。
//! Networks: tunnel or network as the first word, reading networks, the defaults, overlaps and routing into itself,
//! `--dns-domain`, plus the `--all` networks and the hosts routed one by one when both sides share a network.

use super::*;
use std::net::Ipv6Addr;

use serde_json::Value;

/// `10.0.0.5/24` → `10.0.0.0/24`；只有位址 = /32。/ `10.0.0.5/24` → `10.0.0.0/24`; a bare address is a /32.
/// `telepy vpn [<通道>] [網段…]` 的第一個字是通道還是網段：它是某條通道的名稱或 id 就是通道；不是、而且讀得成網段，
/// 它就是第一個網段、通道留空（交給 `resolve` 挑唯一的那條）。回傳 (通道, 網段)。純函式。
/// Is the first word of `telepy vpn [<tunnel>] [networks…]` a tunnel or a network: a tunnel's name or id is a tunnel;
/// otherwise, when it reads as a network, it is the first network and the tunnel is left empty (for `resolve` to pick
/// the only one). Returns (tunnel, networks). Pure.
pub fn split_target(first: Option<&str>, rest: &[String], tunnels: &[String]) -> (String, Vec<String>) {
    match first {
        Some(w) if !tunnels.iter().any(|t| t == w) && parse_net(w).is_ok() => (String::new(), std::iter::once(w.to_string()).chain(rest.iter().cloned()).collect()),
        Some(w) => (w.to_string(), rest.to_vec()),
        None => (String::new(), rest.to_vec()),
    }
}

pub fn parse_net(raw: &str) -> Result<Net, String> {
    let raw = raw.trim();
    let (ip, prefix) = match raw.split_once('/') {
        Some((ip, p)) => (ip, p.parse::<u8>().ok().filter(|p| *p <= 32).ok_or_else(|| tr!("'{raw}': the part after / must be 0–32."))?),
        None => (raw, 32),
    };
    let ip: Ipv4Addr = ip.parse().map_err(|_| tr!("'{raw}' is not an IPv4 network like 192.168.1.0/24."))?;
    Ok(Net::new(ip, prefix))
}

/// `--lan-only`：Telepy 記得的裝置內網（通道清單 `endpoint.lan` = `[{iface, ip, prefix}]`），不含回送、
/// link-local 與比 /16 還大的網段。/ `--lan-only`: the device's own LANs Telepy knows, without loopback,
/// link-local or anything larger than a /16.
pub fn default_nets(endpoint_lan: &Value) -> Vec<Net> {
    let mut out: Vec<Net> = endpoint_lan
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let ip: Ipv4Addr = n["ip"].as_str()?.parse().ok()?;
            let prefix = u8::try_from(n["prefix"].as_u64()?).ok()?;
            ((16..=32).contains(&prefix) && !ip.is_loopback() && !ip.is_link_local()).then(|| Net::new(ip, prefix))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// 兩個網段有沒有重疊。/ Whether two networks overlap.
pub fn overlaps(a: &Net, b: &Net) -> bool {
    let p = a.prefix.min(b.prefix);
    Net::new(a.addr, p) == Net::new(b.addr, p)
}

/// 跟這台電腦自己的網段重疊的挑出來（預設的網段就略過、自己指定的只警告）。/ Split off networks overlapping this computer's own.
pub fn split_own(nets: &[Net], own: &[Net]) -> (Vec<Net>, Vec<Net>) {
    nets.iter().copied().partition(|n| !own.iter().any(|o| overlaps(n, o)))
}

/// 會把連到 Telepy 的那條連線也導進 VPN 的網段（自己咬自己）。/ Networks that would route the connection to Telepy into the VPN itself.
pub fn swallows(nets: &[Net], server: &[Ipv4Addr]) -> Option<(Net, Ipv4Addr)> {
    nets.iter().find_map(|n| server.iter().find(|ip| n.contains(**ip)).map(|ip| (*n, *ip)))
}

/// 只能經 IPv6 連到的那一台 Telepy 主機（查得到 IPv6 的位址，一個 IPv4 的都沒有）。伺服器的例外路由只有 IPv4 的：把 IPv6 全部收進 VPN 拒絕掉的時候，
/// VPN 自己到這台主機的連線也會被拒絕，而全部流量這時都在一條死掉的通道裡。只有本機位址的（`::1`）不算，查不到位址的也不算。
/// The Telepy host that can be reached over IPv6 only (it has IPv6 addresses and not one IPv4). The exception routes for the server are IPv4 ones:
/// with all of IPv6 taken into the VPN and refused, the VPN's own connection to that host is refused too, with everything routed into a tunnel that
/// is dead by then. A host with only a local address (`::1`) doesn't count, nor one that has no address at all.
pub fn only_over_v6(resolved: &[(String, Vec<std::net::IpAddr>)]) -> Option<&str> {
    use std::net::IpAddr;
    let leaves = |ip: &IpAddr| matches!(ip, IpAddr::V6(six) if !six.is_loopback());
    resolved.iter().find(|(_, ips)| ips.iter().any(leaves) && !ips.iter().any(IpAddr::is_ipv4)).map(|(host, _)| host.as_str())
}

/// 裝置是不是 Mac（Telepy 記得的裝置資訊）：Apple 的 sshd 收到「用名稱轉送」會整條斷線，所以 Mac 上名稱不轉。
/// Whether the device is a Mac (from the facts Telepy keeps): Apple's sshd drops the whole connection on a forward to a
/// name, so names are not carried to a Mac.
pub fn device_is_mac(facts: &Value) -> bool {
    let has = |k: &str, needle: &str| facts[k].as_str().is_some_and(|s| s.to_ascii_lowercase().contains(needle));
    has("kernel", "darwin") || has("os", "macos") || has("os", "mac os")
}

/// 裝置是不是 Windows（從 Telepy 記錄的裝置資訊；WSL 是 Linux，不算）：找 carrier 用 cmd 的指令。
/// Whether the device is Windows (from the facts Telepy keeps; WSL is Linux and does not count): the carrier is then
/// looked for with a cmd command (`agent::remote_command_windows`).
pub fn device_is_windows(facts: &Value) -> bool {
    let low = |k: &str| facts[k].as_str().map(str::to_ascii_lowercase).unwrap_or_default();
    low("kernel").starts_with("windows") || low("os").contains("windows")
}

/// 裝置資訊說得出它是不是 Windows：說得出 = `Some`；什麼作業系統都沒記（伺服器沒讀過裝置資訊，例如
/// `DEVICE_PROBE=false`，或剛加入）= `None`，要問裝置（[`uname_says_windows`]）。
/// Whether the device facts tell if it is Windows: `Some` when they do; `None` when they name no system at all (the
/// server never read the device, `DEVICE_PROBE=false` or a fresh join): then the device is asked ([`uname_says_windows`]).
pub fn device_windows_known(facts: &Value) -> Option<bool> {
    if device_is_windows(facts) {
        return Some(true);
    }
    let named = |k: &str| facts.get(k).and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
    (named("kernel") || named("os")).then_some(false)
}

/// 裝置對 `uname` 的回答說它是 Windows 嗎（唯讀的一個指令，跟檔案管理員分辨系統的方式一樣）。cmd 與 PowerShell 沒有
/// `uname`：什麼都沒印；Git for Windows / MSYS2 / Cygwin 的 uname 答 `MSYS_NT-…` / `MINGW64_NT-…` / `CYGWIN_NT-…`，
/// 也是 Windows。ssh 自己失敗（255）或沒結束 = 不知道，下次再問。
/// Whether the device's answer to `uname` says Windows (one read-only command, the way the file manager tells systems
/// apart). cmd and PowerShell have no `uname`: nothing printed; Git for Windows / MSYS2 / Cygwin's uname answers
/// `MSYS_NT-…` / `MINGW64_NT-…` / `CYGWIN_NT-…`, Windows too. ssh failing itself (255) or not ending = unknown, asked
/// again next time.
pub fn uname_says_windows(exit: Option<i32>, stdout: &str) -> Option<bool> {
    match exit {
        // 255 = ssh 自己失敗；負數 = Windows 的 ssh 斷線時沒拿到結束碼（-1）。/ 255 = ssh failed itself; negative =
        // Windows' ssh lost the connection without an exit status (-1).
        None | Some(255) => None,
        Some(c) if c < 0 => None,
        Some(_) => {
            let s = stdout.trim().to_ascii_uppercase();
            Some(s.is_empty() || ["MSYS", "MINGW", "CYGWIN", "WINDOWS"].iter().any(|w| s.starts_with(w)))
        }
    }
}

/// `--dns-domain` 的網域：字母、數字、`-`、`.`，不以 `.` 開頭結尾。/ A `--dns-domain`: letters, digits, `-`, `.`.
pub fn check_domain(raw: &str) -> Result<String, String> {
    let d = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    let ok = !d.is_empty() && d.len() <= 253 && !d.starts_with('.') && !d.contains("..") && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    if ok {
        Ok(d)
    } else {
        Err(tr!("'{raw}' is not a domain like corp.lan."))
    }
}

/// 名稱在不在這些網域底下（網域本身也算）。/ Whether a name is under one of the domains (the domain itself counts).
pub fn in_domains(name: &str, domains: &[String]) -> bool {
    domains.iter().any(|d| name == d || name.ends_with(&format!(".{d}")))
}

// ---------------------------------------------------------------- everything through the device (the default, --all)

/// 全部的 IPv4（`--all`）。/ All of IPv4 (`--all`).
pub const EVERYTHING: Net = Net { addr: Ipv4Addr::UNSPECIFIED, prefix: 0 };
/// 是不是全部流量都走裝置（自己打 `0.0.0.0/0` 也算）：這時 IPv6 也要擋。/ Whether everything goes through the device (a typed `0.0.0.0/0` counts too): then IPv6 has to be refused as well.
pub fn everything(nets: &[Net]) -> bool {
    nets.iter().any(|n| n.prefix == 0)
}
/// VPN 起來之後這個位址是不是真的走裝置：這台電腦自己接著的網段（`own`）比較精確時留在自己這邊。
/// Whether this address really goes through the device once the VPN is up: one on a network this computer is
/// on (`own`) stays there when that network is the more specific one.
pub fn goes_through(nets: &[Net], own: &[Net], ip: Ipv4Addr) -> bool {
    nets.iter().any(|n| n.contains(ip) && !own.iter().any(|o| o.contains(ip) && o.prefix > n.prefix))
}
/// 虛擬網卡的 IPv6 位址（只用來把 IPv6 收進來拒絕掉，見 [`reject_v6`]）。/ The TUN device's IPv6 address (only there to take IPv6 in and refuse it, see [`reject_v6`]).
pub const TUN_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x7e1e, 0, 0, 0, 0, 0, 1);
/// 回 IPv6 拒絕訊息時用的來源位址。/ The source of the IPv6 refusals.
pub const TUN_V6_PEER: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x7e1e, 0, 0, 0, 0, 0, 2);

/// 網際網路上的一個 IPv6 位址，只拿來查路由，不連它。/ An IPv6 address on the internet, only to look the route up; nothing is sent to it.
pub const V6_OUTSIDE: Ipv6Addr = Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888);

/// 全部流量都走裝置時，IPv6 實際上怎麼了。/ What really became of IPv6 when everything goes through the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V6 {
    /// 收進來拒絕掉。/ Taken in and refused.
    Refused,
    /// 收不進來，但這台電腦本來就沒有 IPv6 可以出去。/ Not taken in, and this computer has no way out over IPv6 anyway.
    Absent,
    /// 收不進來，會繞過 VPN。/ Not taken in: it goes around the VPN.
    Around,
}

/// 這個位址出得了它自己那條線嗎。link-local（`fe80::/10`）出不去：路由器不轉送它，所以只有它的電腦等於沒有 IPv6 可以出去，就算
/// 路由表裡有一條預設路由。
/// Whether an address can leave its own link. A link-local one (`fe80::/10`) can't: no router forwards it, so a computer with
/// nothing else has no way out over IPv6, whatever default route its table holds.
pub fn v6_leaves(ip: Ipv6Addr) -> bool {
    !(ip.is_unspecified() || ip.is_loopback() || ip.segments()[0] & 0xffc0 == 0xfe80)
}

/// 網卡 IPv6 的 MTU 設好了沒有（Windows）。IPv6 整個關掉的 Windows 上，這張網卡沒有 IPv6 的那一半：系統說沒有那一列（`ERROR_NOT_FOUND`，1168），
/// 沒有東西要設，不算失敗。其他的錯誤是真的，跟以前一樣讓網卡開不起來，並說出原因；不是什麼都當作沒事。
/// Whether the device's IPv6 MTU is set (Windows). With IPv6 turned off for the whole computer the device has no IPv6 half: the system says
/// there is no such row (`ERROR_NOT_FOUND`, 1168), there is nothing to set, and that is no failure. Any other error is real and keeps the device
/// from coming up, as it always did, with its reason; not everything counts as fine.
#[cfg(any(windows, test))]
pub fn v6_mtu_set(set: std::io::Result<()>) -> std::io::Result<()> {
    /// `windows_sys::Win32::Foundation::ERROR_NOT_FOUND`，寫在這裡，測試在每個系統上都跑。/ Written out here, so that the test runs on every system.
    const NO_SUCH_ROW: i32 = 1168;
    match set {
        Err(e) if e.raw_os_error() == Some(NO_SUCH_ROW) => Ok(()),
        other => other,
    }
}

/// `routed` = 兩條路由都加上了；`source` = 之後連 IPv6 網際網路會用的位址。/ `routed` = both routes are in; `source` = the address the IPv6 internet would be reached from afterwards.
pub fn v6_outcome(routed: bool, source: Option<Ipv6Addr>) -> V6 {
    match source {
        _ if routed => V6::Refused,
        Some(TUN_V6) => V6::Refused,
        Some(_) => V6::Around,
        None => V6::Absent,
    }
}

/// 真的寫進路由表的網段：`0.0.0.0/0` 拆成兩個 /1。它們比預設路由精確所以贏過它，預設路由本身不用動；虛擬網卡一消失
/// 它們就跟著消失，當機也不會留下一台沒有預設路由的電腦。這台電腦自己接著的網段更精確，照舊走原本的網卡。
/// The networks really put in the routing table: `0.0.0.0/0` becomes two /1 routes. They are more specific than the
/// default route, so they win without touching it, and they vanish with the TUN device — a crash never leaves a
/// computer without a default route. This computer's own connected networks are more specific still and stay local.
pub fn routed_nets(nets: &[Net]) -> Vec<Net> {
    let mut out = Vec::with_capacity(nets.len().saturating_add(1));
    for n in nets {
        if n.prefix == 0 {
            out.push(Net::new(Ipv4Addr::UNSPECIFIED, 1));
            out.push(Net::new(Ipv4Addr::new(128, 0, 0, 0), 1));
        } else {
            out.push(*n);
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 一次最多逐台路由幾台主機。/ How many hosts are routed one by one at most.
pub const MAX_HOST_ROUTES: usize = 64;

/// 裝置的網段跟這台電腦的一樣（兩邊都是 192.168.1.0/24）時，整段導過去會切斷自己的網路——改成把 Telepy 知道的那幾台
/// 主機一台一台導過去（/32 比接著的網段精確）。這台電腦自己的位址、它的閘道與 DNS（`avoid`）不導：那些位址在這邊
/// 另有其人。回傳（要導的主機、因為 `avoid` 跳過的）。
/// When the device's network is the same as this computer's (192.168.1.0/24 on both sides), routing all of it away would
/// cut this computer's own network — so the hosts Telepy knows there are routed one by one instead (a /32 beats the
/// connected network). This computer's own addresses, its gateway and its DNS servers (`avoid`) are left alone: here
/// those addresses belong to something else. Returns (the hosts to route, the ones skipped because of `avoid`).
pub fn host_routes(hosts: &[Ipv4Addr], left_out: &[Net], avoid: &[Ipv4Addr]) -> (Vec<Net>, Vec<Ipv4Addr>) {
    let mut seen: Vec<Ipv4Addr> = Vec::new();
    let (mut keep, mut skipped) = (Vec::new(), Vec::new());
    for ip in hosts {
        if seen.contains(ip) || !left_out.iter().any(|n| n.contains(*ip)) {
            continue;
        }
        seen.push(*ip);
        if avoid.contains(ip) {
            skipped.push(*ip);
        } else if keep.len() < MAX_HOST_ROUTES {
            keep.push(Net::new(*ip, 32));
        }
    }
    (keep, skipped)
}
