//! 這台電腦這一頭：ssh 設定直接撥的主機、連進來的人與它們的例外路由、TCP 連線表、`/etc/resolv.conf` 的名稱伺服器。
//! This computer's own side: the hosts the ssh config dials directly, callers and their exceptions, the TCP socket
//! table, the name servers in `/etc/resolv.conf`.

use super::*;
use std::collections::HashSet;

/// 產生的 ssh 設定裡「直接連出去」的 `HostName`：連 Telepy 時真的會撥的主機，路由範圍蓋到它們時要讓它們走原本的路。
/// 經別的 Host 跳過去的段落（有 `ProxyJump`，或 `ProxyCommand` 是 `ssh … -W`）不算：那個 HostName 是通道的別名，
/// 不是 DNS 名稱。
/// The `HostName`s the generated ssh config dials directly: the hosts a connection to Telepy really reaches, which keep
/// their original path when the routed networks cover them. Stanzas that hop through another Host (`ProxyJump`, or a
/// `ProxyCommand` that is `ssh … -W`) don't count: their HostName is the tunnel's alias, not a DNS name.
pub fn config_hostnames(config: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut block: (Option<String>, bool) = (None, false);
    let mut flush = |block: &mut (Option<String>, bool)| {
        if let (Some(host), false) = (block.0.take(), block.1) {
            if host != "localhost" && !host.starts_with("127.") && host != "::1" && !out.contains(&host) {
                out.push(host);
            }
        }
        *block = (None, false);
    };
    for line in config.lines() {
        let mut words = line.split_whitespace();
        let Some(key) = words.next() else { continue };
        match key.to_ascii_lowercase().as_str() {
            "host" | "match" => flush(&mut block),
            "hostname" => block.0 = words.next().map(str::to_string),
            "proxyjump" => block.1 = true,
            "proxycommand" => block.1 |= line.split_whitespace().any(|w| w == "-W"),
            _ => {}
        }
    }
    flush(&mut block);
    out
}

/// 這個從虛擬網卡讀到的 TCP 封包，是不是這台電腦在**回答連進來的人**：是的話回對方的位址，它要留在原本的路上。
/// 這台電腦同時在對外服務時（Telepy 伺服器本身就是：每台裝置的通道都是連進來的），那些回覆會跟著路由掉進 VPN，
/// 對方永遠收不到——VPN 自己走的那條通道也一樣。兩種認法：SYN+ACK（只有被連的一方會送；堆疊扮演的是遠端，
/// 這台電腦的程式對它只會送 SYN）；或者是堆疊不認得的連線、來源埠又是這台電腦在聽的埠（VPN 起來之前就連著的）。
/// Whether this TCP segment read from the TUN device is this computer **answering someone who connected to it**; if so,
/// the caller's address, which must keep its original path. On a computer that also serves (the Telepy server itself
/// does: every device's tunnel is an inbound connection) those answers follow the routes into the VPN and never arrive
/// — the tunnel the VPN rides included. Two tells: a SYN+ACK (only the called side sends one; the stack plays the
/// remote end, so this computer's programs only ever send it a SYN), or a segment of a connection the stack doesn't
/// know whose source port is one this computer listens on (connected before the VPN came up).
pub fn answers_a_caller(seg: &Segment, known_flow: bool, listening: &HashSet<u16>) -> Option<Ipv4Addr> {
    let to = *seg.dst.ip();
    if !routable_caller(to) {
        return None;
    }
    match (seg.syn, seg.ack) {
        (true, true) => Some(to),
        (true, false) => None,
        _ => (!known_flow && listening.contains(&seg.src.port())).then_some(to),
    }
}

/// 能替它加例外路由的對方位址（不是這裡的假位址、loopback、群播之類）。
/// A caller's address an exception can be added for (not our own fake range, loopback, multicast and the like).
pub fn routable_caller(ip: Ipv4Addr) -> bool {
    let fake = Net { addr: Ipv4Addr::new(198, 18, 0, 0), prefix: 15 };
    !(fake.contains(ip) || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast() || ip.is_unspecified() || ip.is_link_local())
}

/// 哪些「連進來的人」的例外路由可以收掉：留滿 `keep` 而且連線表裡已經沒有它。`callers` = (位址, 上次看到它連著到現在多久)。
/// Which callers' exceptions can go: kept for `keep` already and no longer in the socket table. `callers` = (address,
/// how long since it was last seen connected).
pub fn callers_gone(callers: &[(Ipv4Addr, std::time::Duration)], connected: &HashSet<Ipv4Addr>, keep: std::time::Duration) -> Vec<Ipv4Addr> {
    callers.iter().filter(|(ip, quiet)| *quiet >= keep && !connected.contains(ip)).map(|(ip, _)| *ip).collect()
}

/// 這台電腦的 TCP 連線表：在聽的埠，以及每條連著的連線（這邊的埠、對方）。
/// This computer's TCP sockets: the ports it listens on and every connected one (local port, the other end).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sockets {
    pub listening: HashSet<u16>,
    pub connected: Vec<(u16, Ipv4Addr)>,
}

impl Sockets {
    /// 連到「在聽的埠」的對方 = 連進來的人。/ The other ends of connections on a listening port = the callers.
    pub fn callers(&self) -> Vec<Ipv4Addr> {
        let mut out: Vec<Ipv4Addr> = Vec::new();
        for (port, peer) in &self.connected {
            if self.listening.contains(port) && routable_caller(*peer) && !out.contains(peer) {
                out.push(*peer);
            }
        }
        out
    }

    pub fn peers(&self) -> HashSet<Ipv4Addr> {
        self.connected.iter().map(|(_, ip)| *ip).collect()
    }
}

/// 列出 TCP 連線表的指令（不用 root）。/ The command that lists the TCP sockets (no root needed).
pub fn sockets_command(os: Os) -> Vec<String> {
    match os {
        Os::Macos => vec!["netstat".into(), "-anp".into(), "tcp".into()],
        Os::Linux => vec!["ss".into(), "-Htan".into()],
        // 不加 `-p TCP`：那樣只列 IPv4，聽在 `[::]` 上（兩種協定都收）的埠就看不到。/ Without `-p TCP`, which lists IPv4 only
        // and so misses ports listening on `[::]` (both protocols).
        Os::Windows => vec!["netstat".into(), "-an".into()],
    }
}

/// `位址:埠`（Linux，IPv6 用 `[…]`）或 `位址.埠`（macOS）拆成位址與埠。
/// Splits `address:port` (Linux, IPv6 in `[…]`) or `address.port` (macOS) into the address and the port.
fn split_endpoint(os: Os, raw: &str) -> Option<(&str, &str)> {
    let (addr, port) = raw.rsplit_once(match os {
        Os::Macos => '.',
        Os::Linux | Os::Windows => ':',
    })?;
    Some((addr.trim_start_matches('[').trim_end_matches(']'), port))
}

/// 位址欄裡的 IPv4（`::ffff:1.2.3.4` 也算；IPv6 與 `*` 沒有）。/ The IPv4 in an address column (`::ffff:1.2.3.4` counts; IPv6 and `*` have none).
fn endpoint_v4(addr: &str) -> Option<Ipv4Addr> {
    let addr = addr.split('%').next()?;
    addr.strip_prefix("::ffff:").unwrap_or(addr).parse().ok()
}

/// 讀 `netstat -anp tcp`（macOS）或 `ss -Htan`（Linux）的輸出。/ Reads `netstat -anp tcp` (macOS) or `ss -Htan` (Linux).
pub fn parse_sockets(os: Os, text: &str) -> Sockets {
    let mut out = Sockets::default();
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        // macOS：tcp4 0 0 本機 對方 狀態；Linux：狀態 0 0 本機 對方。/ macOS: proto recv send local peer state; Linux: state recv send local peer.
        let (local, peer, state) = match (os, w.as_slice()) {
            (Os::Macos, [proto, _, _, local, peer, state, ..]) if proto.starts_with("tcp") => (*local, *peer, *state),
            (Os::Linux, [state, _, _, local, peer, ..]) => (*local, *peer, *state),
            // Windows：TCP 本機 對方 狀態。狀態的字會跟著系統語言變，在聽的埠改用「對方是 …:0」認。
            // Windows: TCP local peer state. The state word follows the system language, so a listening port is told
            // by its peer being `…:0`.
            (Os::Windows, ["TCP", local, peer, ..]) => (*local, *peer, if peer.ends_with(":0") { "LISTEN" } else { "" }),
            _ => continue,
        };
        let Some((_, port)) = split_endpoint(os, local) else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        if state.eq_ignore_ascii_case("LISTEN") {
            out.listening.insert(port);
        } else if let Some(ip) = split_endpoint(os, peer).and_then(|(addr, _)| endpoint_v4(addr)) {
            out.connected.push((port, ip));
        }
    }
    out
}

/// `/etc/resolv.conf` 裡的 IPv4 名稱伺服器。/ The IPv4 name servers in `/etc/resolv.conf`.
pub fn resolv_nameservers(text: &str) -> Vec<Ipv4Addr> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("nameserver")).then(|| w.next()).flatten()?.parse().ok()
        })
        .collect()
}
