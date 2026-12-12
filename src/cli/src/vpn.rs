//! `telepy vpn` 的純邏輯：網段怎麼讀、預設走哪些網段、SOCKS5 請求、名稱的「假 IP」DNS（查詢怎麼讀、回覆怎麼組、
//! 位址怎麼發），以及加路由、設 DNS 的指令。真正開虛擬網卡、轉連線的在 `vpn_engine.rs`，接起來的在 `lib.rs`。
//!
//! 原則：**不打擾目標機器**——裝置上不開 shell、不跑指令、不放檔案。每條連線都是裝置 sshd 原生的 TCP 轉送
//! （direct-tcpip，`ssh -D` 開的）；名稱也交給 sshd 用裝置自己的解析方式找（SOCKS5 帶名稱），不在裝置上查。
//!
//! The pure parts of `telepy vpn`: reading networks, the defaults, SOCKS5 requests, the fake-IP DNS for names (reading
//! queries, building answers, handing out addresses), and the route / DNS commands. The TUN device and the relaying live
//! in `vpn_engine.rs`, the wiring in `lib.rs`.
//!
//! The rule: **leave the target machine alone** — no shell, no command, no file on the device. Every connection is a
//! TCP forward the device's sshd does natively (direct-tcpip via `ssh -D`); names are handed to sshd too (SOCKS5 with
//! a name), which resolves them the device's own way. Nothing is looked up by running something there.

use crate::json::JsonAt;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4};

use serde_json::Value;

/// 虛擬網卡位址與「DNS 伺服器」位址（RFC 2544 的測試網段，不會跟真的網路撞）。
/// The TUN address and its "DNS server" (RFC 2544 benchmark range: never a real network).
pub const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 1);
pub const DNS_ADDR: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 2);
/// 虛擬網卡那一小段（198.18.0.0/30）的廣播位址。/ The broadcast address of the TUN device's own little network (198.18.0.0/30).
pub const TUN_BROADCAST: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 3);
/// 那一小段的網路位址：有些程式（Steam 的區網探索）拿它當廣播位址用。/ That network's own address: some programs (Steam's LAN discovery) broadcast to it.
pub const TUN_NETWORK: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 0);
/// 發給名稱的假位址從這裡來（198.18.128.0/17，三萬多個）。/ Fake addresses for names come from here (198.18.128.0/17).
pub const FAKE_NET: Net = Net { addr: Ipv4Addr::new(198, 18, 128, 0), prefix: 17 };
/// 假位址的 TTL：短，換了機器很快就重問。/ A short TTL for fake answers.
pub const FAKE_TTL: u32 = 60;
pub const MTU: u16 = 1500;

/// 一個 IPv4 網段（位址已經對齊 prefix）。/ An IPv4 network (the address aligned to its prefix).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Net {
    pub addr: Ipv4Addr,
    pub prefix: u8,
}

impl Net {
    pub fn new(addr: Ipv4Addr, prefix: u8) -> Net {
        let mask = if prefix == 0 { 0 } else { u32::MAX << 32u32.saturating_sub(prefix as u32) };
        Net { addr: Ipv4Addr::from(u32::from(addr) & mask), prefix }
    }

    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        Net::new(ip, self.prefix).addr == self.addr
    }
}

impl fmt::Display for Net {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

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
        Some((ip, p)) => (ip, p.parse::<u8>().ok().filter(|p| *p <= 32).ok_or_else(|| format!("'{raw}': the part after / must be 0–32."))?),
        None => (raw, 32),
    };
    let ip: Ipv4Addr = ip.parse().map_err(|_| format!("'{raw}' is not an IPv4 network like 192.168.1.0/24."))?;
    Ok(Net::new(ip, prefix))
}

/// 沒指定網段時：Telepy 記得的裝置內網（通道清單 `endpoint.lan` = `[{iface, ip, prefix}]`），不含回送、
/// link-local 與比 /16 還大的網段。/ The default networks: the device's own LANs Telepy knows, without loopback,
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

/// 裝置是不是 Mac（Telepy 記得的裝置資訊）：Apple 的 sshd 收到「用名稱轉送」會整條斷線，所以 Mac 上名稱不轉。
/// Whether the device is a Mac (from the facts Telepy keeps): Apple's sshd drops the whole connection on a forward to a
/// name, so names are not carried to a Mac.
pub fn device_is_mac(facts: &Value) -> bool {
    let has = |k: &str, needle: &str| facts[k].as_str().is_some_and(|s| s.to_ascii_lowercase().contains(needle));
    has("kernel", "darwin") || has("os", "macos") || has("os", "mac os")
}

/// `--dns-domain` 的網域：字母、數字、`-`、`.`，不以 `.` 開頭結尾。/ A `--dns-domain`: letters, digits, `-`, `.`.
pub fn check_domain(raw: &str) -> Result<String, String> {
    let d = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    let ok = !d.is_empty() && d.len() <= 253 && !d.starts_with('.') && !d.contains("..") && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    if ok {
        Ok(d)
    } else {
        Err(format!("'{raw}' is not a domain like corp.lan."))
    }
}

/// 名稱在不在這些網域底下（網域本身也算）。/ Whether a name is under one of the domains (the domain itself counts).
pub fn in_domains(name: &str, domains: &[String]) -> bool {
    domains.iter().any(|d| name == d || name.ends_with(&format!(".{d}")))
}

/// SOCKS5 的 CONNECT 請求（沒有認證）：位址。/ A SOCKS5 CONNECT request (no auth) to an address.
pub fn socks5_connect(ip: Ipv4Addr, port: u16) -> Vec<u8> {
    let mut out = vec![5, 1, 0, 1];
    out.extend_from_slice(&ip.octets());
    out.extend_from_slice(&port.to_be_bytes());
    out
}

/// SOCKS5 的 CONNECT 請求：名稱（裝置的 sshd 用它自己的方式解析）。/ To a name (the device's sshd resolves it its own way).
pub fn socks5_connect_name(name: &str, port: u16) -> Option<Vec<u8>> {
    let len = u8::try_from(name.len()).ok().filter(|l| *l > 0)?;
    let mut out = vec![5, 1, 0, 3, len];
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&port.to_be_bytes());
    Some(out)
}

/// SOCKS5 回覆的第一段（4 個位元組）之後還要讀幾個位元組；連線被拒時回 Err。
/// After a SOCKS5 reply's first 4 bytes: how many more to read; Err when the connection was refused.
pub fn socks5_reply_rest(head: [u8; 4]) -> Result<usize, String> {
    if head[0] != 5 {
        return Err("not a SOCKS5 reply".into());
    }
    if head[1] != 0 {
        let why = match head[1] {
            // `ssh -D` 連不上時直接關掉、不回這個；回 2 的是裝置代理（沒權限、到了站台的上限、裝置的 sshd 不准）。
            // `ssh -D` just closes when it can't connect; 2 comes from the device proxy (no permission, the site's limit reached, or the device's sshd forbids it).
            2 => "not allowed (by Telepy, or by the device's sshd)",
            3 => "network unreachable",
            4 => "host unreachable (or the device couldn't find that name)",
            5 => "connection refused",
            6 => "timed out",
            _ => "the device couldn't open it",
        };
        return Err(why.into());
    }
    match head[3] {
        1 => Ok(4 + 2),
        4 => Ok(16 + 2),
        3 => Err("domain replies need one more byte".into()),
        _ => Err("odd SOCKS5 address type".into()),
    }
}

/// DNS 查詢裡我們要的部分。/ What we need from a DNS query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub id: u16,
    pub rd: bool,
    pub name: String,
    pub qtype: u16,
    /// 問題段結束的位置（回覆照抄問題段）。/ Where the question ends (the answer copies it).
    pub end: usize,
}

pub const TYPE_A: u16 = 1;

/// 讀一個只有一個問題的 DNS 查詢（不支援壓縮指標——查詢不會用）。/ Read a one-question DNS query (no compression pointers).
pub fn parse_query(msg: &[u8]) -> Option<Query> {
    let (id, flags) = (be16(msg, 0)?, *msg.get(2)?);
    if msg.len() < 12 || flags & 0x80 != 0 || be16(msg, 4)? != 1 {
        return None;
    }
    let mut i = 12;
    let mut labels = Vec::new();
    loop {
        let len = *msg.get(i)? as usize;
        i = i.saturating_add(1);
        if len == 0 {
            break;
        }
        if len > 63 {
            return None;
        }
        labels.push(std::str::from_utf8(msg.get(i..i.saturating_add(len))?).ok()?.to_ascii_lowercase());
        i = i.saturating_add(len);
    }
    let qtype = u16::from_be_bytes([*msg.get(i)?, *msg.get(i.saturating_add(1))?]);
    i = i.saturating_add(4);
    (i <= msg.len()).then(|| Query { id, rd: flags & 0x01 != 0, name: labels.join("."), qtype, end: i })
}

/// 組回覆：抄問題段，`ip` 有值就加一筆 A 記錄。`rcode` 0 = 成功、5 = 拒絕（不歸我們管的名稱）。
/// Build an answer: the question copied, plus one A record when `ip` is given. `rcode` 0 = ok, 5 = refused.
pub fn dns_answer(query: &[u8], q: &Query, ip: Option<Ipv4Addr>, rcode: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(q.end.saturating_add(16));
    out.extend_from_slice(&q.id.to_be_bytes());
    out.push(0x80 | u8::from(q.rd));
    out.push(0x80 | (rcode & 0x0f));
    out.extend_from_slice(&[0, 1, 0, u8::from(ip.is_some()), 0, 0, 0, 0]);
    out.extend_from_slice(query.get(12..q.end).unwrap_or_default());
    if let Some(ip) = ip {
        out.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1]);
        out.extend_from_slice(&FAKE_TTL.to_be_bytes());
        out.extend_from_slice(&[0, 4]);
        out.extend_from_slice(&ip.octets());
    }
    out
}

/// 名稱 ↔ 假位址。第一次問到就發一個，之後一樣的名稱拿到一樣的位址。位址發完了（三萬多個）就收回**最久沒用到**的那個
/// 給新的名稱——查過或連過都算用到，所以被收回的那個名稱至少已經三萬多個新名稱沒人碰了。
/// Names ↔ fake addresses: one is handed out the first time a name is asked, the same one afterwards. When all are
/// handed out (some thirty thousand) the one **unused the longest** goes to the new name — asked or connected to
/// both count as use, so the name that loses its address went untouched for thirty thousand new names.
#[derive(Debug, Default)]
pub struct FakeDns {
    by_name: HashMap<String, Ipv4Addr>,
    by_ip: HashMap<Ipv4Addr, String>,
    next: u32,
    /// 每個位址最後一次用到是第幾次（`tick`）。/ When each address was last used, counted in uses (`tick`).
    used: HashMap<Ipv4Addr, u64>,
    tick: u64,
}

impl FakeDns {
    pub fn ip_for(&mut self, name: &str) -> Option<Ipv4Addr> {
        if let Some(ip) = self.by_name.get(name).copied() {
            self.touch(ip);
            return Some(ip);
        }
        let size = 1u32.checked_shl(32u32.saturating_sub(u32::from(FAKE_NET.prefix))).unwrap_or(0);
        // 從 .1 開始，不發網段位址與廣播位址。/ From .1; never the network or broadcast address.
        let ip = if self.next.saturating_add(2) >= size {
            let oldest = self.used.iter().min_by_key(|(_, at)| **at).map(|(ip, _)| *ip)?;
            if let Some(gone) = self.by_ip.remove(&oldest) {
                self.by_name.remove(&gone);
            }
            oldest
        } else {
            self.next = self.next.saturating_add(1);
            Ipv4Addr::from(u32::from(FAKE_NET.addr).saturating_add(self.next))
        };
        self.by_name.insert(name.to_string(), ip);
        self.by_ip.insert(ip, name.to_string());
        self.touch(ip);
        Some(ip)
    }

    pub fn name_of(&self, ip: Ipv4Addr) -> Option<&str> {
        self.by_ip.get(&ip).map(String::as_str)
    }

    /// 這個位址剛被用到（有人連它）。/ This address was just used (something connected to it).
    pub fn touch(&mut self, ip: Ipv4Addr) {
        if self.by_ip.contains_key(&ip) {
            self.tick = self.tick.saturating_add(1);
            self.used.insert(ip, self.tick);
        }
    }
}

/// 一個查詢的回答：網域底下的 A 查詢 → 假位址；網域底下的其他類型 → 空的成功（客戶端改問 A）；其他名稱 → 拒絕。
/// The answer to one query: an A query under the domains → a fake address; other types there → an empty success (the
/// client then asks for A); other names → refused.
pub fn answer_query(msg: &[u8], domains: &[String], fake: &mut FakeDns) -> Option<Vec<u8>> {
    let q = parse_query(msg)?;
    if !in_domains(&q.name, domains) {
        return Some(dns_answer(msg, &q, None, 5));
    }
    let ip = if q.qtype == TYPE_A { fake.ip_for(&q.name) } else { None };
    Some(dns_answer(msg, &q, ip, 0))
}

/// 任何名稱都由裝置去找：A 查詢 → 假位址；其他類型 → 空的成功（客戶端改問 A）；假位址發不出來 → 伺服器失敗。
/// 用在「這台 DNS 伺服器經裝置問不到」之後（[`dns_way`]）。
/// Every name is found by the device: an A query → a fake address; other types → an empty success (the client then
/// asks for A); no fake address to give → a server failure. Used once a DNS server turned out not to answer through
/// the device ([`dns_way`]).
pub fn answer_any(msg: &[u8], fake: &mut FakeDns) -> Option<Vec<u8>> {
    let q = parse_query(msg)?;
    if q.qtype != TYPE_A {
        return Some(dns_answer(msg, &q, None, 0));
    }
    match fake.ip_for(&q.name) {
        Some(ip) => Some(dns_answer(msg, &q, Some(ip), 0)),
        None => Some(dns_answer(msg, &q, None, 2)),
    }
}

/// 一台 DNS 伺服器經裝置問不到，是哪一種。/ How asking a DNS server through the device failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsFail {
    /// 裝置連不到它（被拒、到不了、沒有回應）；裡面是原因。/ The device can't connect to it (refused, unreachable, no answer); why.
    Unreachable(String),
    /// 連上了，可是期限內沒有回答（那台伺服器不接 TCP 的查詢）。/ Connected, but no answer in time (that server takes no queries over TCP).
    Silent,
    /// 跟那台伺服器無關：SSH 斷了，或這台電腦這一頭帶滿了（那些各有自己的說明）。
    /// Nothing to do with that server: SSH is down, or this computer's own side is full (each has a note of its own).
    NotItsFault,
}

/// 問不到之後，問那台伺服器的查詢怎麼辦。/ What happens to queries for that server once it could not be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsWay {
    /// 那是這台電腦自己網路上的 DNS 伺服器：留在原本的路上（一條例外路由），不再經 VPN。
    /// It is a DNS server of this computer's own network: it keeps its original path (an exception route), outside the VPN.
    Own,
    /// 名稱改由裝置去找（假位址，連線時把名稱交給裝置）。/ Names are found by the device (fake addresses; the name goes to the device at connect time).
    ByDevice,
    /// 沒有別的辦法：說明原因。/ No other way: the reason is said.
    Nothing,
}

/// 只在自己那個網路裡有意義的位址（私有、電信業者 NAT、link-local）：裝置連不到的話，它就是這台電腦這邊的。
/// An address that only means something inside its own network (private, carrier-grade NAT, link-local): when the
/// device can't reach it, it belongs to this computer's side.
pub fn own_network_address(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
}

/// 決定怎麼辦。`named` = 那台伺服器在使用者自己點名要導的網段裡（那它就是裝置那邊的，不能留在這邊）；
/// `can_keep` = 這台電腦有原本的預設路由可以留；`device_names` = 名稱交得出去（假位址有導進來，而且裝置的 sshd 收名稱）。
/// The decision. `named` = the server is inside a network the user asked to route by name (then it is the device's
/// side and can't stay here); `can_keep` = this computer has a default route of its own to keep it on;
/// `device_names` = names can be handed over (the fake addresses are routed in and the device's sshd takes names).
pub fn dns_way(server: Ipv4Addr, fail: &DnsFail, named: bool, can_keep: bool, device_names: bool) -> Option<DnsWay> {
    match fail {
        DnsFail::NotItsFault => None,
        DnsFail::Unreachable(_) if !named && can_keep && own_network_address(server) => Some(DnsWay::Own),
        _ if device_names => Some(DnsWay::ByDevice),
        _ => Some(DnsWay::Nothing),
    }
}

/// 說給人看的那一句。`device_is_mac` 只影響「沒辦法」時的建議。/ The line for people. `device_is_mac` only changes the advice when nothing can be done.
pub fn dns_note(server: Ipv4Addr, fail: &DnsFail, way: DnsWay, device_is_mac: bool) -> String {
    let what = match fail {
        DnsFail::Unreachable(why) => format!("DNS server {server} can't be asked through the device: {why}."),
        DnsFail::Silent => format!("DNS server {server} took the device's connection but gave no answer over TCP."),
        DnsFail::NotItsFault => format!("DNS server {server} could not be asked."),
    };
    let then = match way {
        DnsWay::Own => "It belongs to this computer's own network, so it stays there: lookups sent to it no longer go through the VPN.".to_string(),
        DnsWay::ByDevice => format!("Names are found by the device instead; programs see stand-in addresses from {FAKE_NET}."),
        DnsWay::Nothing if device_is_mac => "Names asked of it won't resolve: the device is a Mac, whose sshd can't look names up. Add --carrier, or set a DNS server the device can reach.".to_string(),
        DnsWay::Nothing => "Names asked of it won't resolve. Set a DNS server the device can reach, or add --carrier.".to_string(),
    };
    format!("{what} {then}")
}

/// 一個 IPv4 封包裡我們要看的部分。/ What we read from an IPv4 packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ip4 {
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub proto: u8,
    /// IP 標頭長度（位元組）。/ The IP header length in bytes.
    pub ihl: usize,
}

pub const PROTO_ICMP: u8 = 1;
pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

/// 位元組串裡第 `at` 個位元組起的 big-endian 數字；不夠長 = None。/ A big-endian number at byte `at`; None when the bytes run out.
fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// 把 `bytes` 寫到第 `at` 個位元組起；放不下就不寫。/ Writes `bytes` at byte `at`; nothing is written when they do not fit.
fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
    if let Some(slot) = b.get_mut(at..at.saturating_add(bytes.len())) {
        slot.copy_from_slice(bytes);
    }
}

pub fn parse_ipv4(p: &[u8]) -> Option<Ip4> {
    let first = *p.first()?;
    if p.len() < 20 || first >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(first & 0x0f) * 4;
    if ihl < 20 || p.len() < ihl {
        return None;
    }
    let (proto, &[s0, s1, s2, s3, d0, d1, d2, d3]) = (*p.get(9)?, p.get(12..20)?) else { return None };
    Some(Ip4 { src: Ipv4Addr::new(s0, s1, s2, s3), dst: Ipv4Addr::new(d0, d1, d2, d3), proto, ihl })
}

/// 一個新連線的 SYN（沒有 ACK）。/ A new connection's SYN (no ACK).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Syn {
    pub src: SocketAddrV4,
    pub dst: SocketAddrV4,
    pub seq: u32,
}

pub fn tcp_syn(p: &[u8]) -> Option<Syn> {
    let ip = parse_ipv4(p).filter(|ip| ip.proto == PROTO_TCP)?;
    let t = p.get(ip.ihl..ip.ihl.saturating_add(20))?;
    let flags = *t.get(13)?;
    let (syn, ack) = (flags & 0x02 != 0, flags & 0x10 != 0);
    if !syn || ack {
        return None;
    }
    Some(Syn { src: SocketAddrV4::new(ip.src, be16(t, 0)?), dst: SocketAddrV4::new(ip.dst, be16(t, 2)?), seq: be32(t, 4)? })
}

/// 網際網路校驗和（RFC 1071）。/ The Internet checksum (RFC 1071).
pub fn checksum(chunks: &[&[u8]]) -> u16 {
    let mut sum: u32 = 0;
    let mut odd: Option<u8> = None;
    for c in chunks {
        for &b in c.iter() {
            match odd.take() {
                Some(hi) => sum = sum.saturating_add(u32::from(u16::from_be_bytes([hi, b]))),
                None => odd = Some(b),
            }
        }
    }
    if let Some(hi) = odd {
        sum = sum.saturating_add(u32::from(hi) << 8);
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff).saturating_add(sum >> 16);
    }
    !(sum as u16)
}

fn ipv4_header(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, payload_len: usize) -> [u8; 20] {
    let total = payload_len.saturating_add(20) as u16;
    let mut h = [0u8; 20];
    h[0] = 0x45;
    h[2..4].copy_from_slice(&total.to_be_bytes());
    h[8] = 64;
    h[9] = proto;
    h[12..16].copy_from_slice(&src.octets());
    h[16..20].copy_from_slice(&dst.octets());
    let c = checksum(&[&h]);
    h[10..12].copy_from_slice(&c.to_be_bytes());
    h
}

/// 回給 SYN 的 RST：程式馬上看到「連線被拒」，而不是先連上再斷。
/// The RST answering a SYN: the program sees "connection refused" at once instead of connected-then-closed.
pub fn rst_for(syn: &Syn) -> Vec<u8> {
    let mut t = [0u8; 20];
    t[0..2].copy_from_slice(&syn.dst.port().to_be_bytes());
    t[2..4].copy_from_slice(&syn.src.port().to_be_bytes());
    t[8..12].copy_from_slice(&syn.seq.wrapping_add(1).to_be_bytes());
    t[12] = 5 << 4;
    t[13] = 0x04 | 0x10;
    let (src, dst) = (*syn.dst.ip(), *syn.src.ip());
    let pseudo = [&src.octets()[..], &dst.octets()[..], &[0, PROTO_TCP, 0, 20][..]].concat();
    let c = checksum(&[&pseudo, &t]);
    t[16..18].copy_from_slice(&c.to_be_bytes());
    [&ipv4_header(src, dst, PROTO_TCP, 20)[..], &t[..]].concat()
}

/// ICMP「目的地無法到達：管理上禁止」（type 3 code 13），附原封包的標頭與前 8 個位元組：ping 與 UDP 程式
/// 馬上知道這條路不帶它，不用乾等。/ ICMP "destination unreachable: administratively prohibited" with the
/// original header and first 8 bytes: ping and UDP programs learn at once that this path doesn't carry them.
pub fn icmp_prohibited(original: &[u8], from: Ipv4Addr) -> Option<Vec<u8>> {
    let ip = parse_ipv4(original)?;
    // 別回 ICMP 錯誤給 ICMP 錯誤。/ Never answer an ICMP error with one.
    if ip.proto == PROTO_ICMP && original.get(ip.ihl).is_some_and(|t| ![0, 8].contains(t)) {
        return None;
    }
    let quoted = original.get(..original.len().min(ip.ihl.saturating_add(8))).unwrap_or_default();
    let mut m = vec![3u8, 13, 0, 0, 0, 0, 0, 0];
    m.extend_from_slice(quoted);
    let c = checksum(&[&m]);
    put(&mut m, 2, &c.to_be_bytes());
    Some([&ipv4_header(from, ip.src, PROTO_ICMP, m.len())[..], &m[..]].concat())
}

/// 一個 ping（ICMP echo request）。/ A ping (ICMP echo request).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echo {
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub ident: u16,
    pub seq: u16,
    pub data: Vec<u8>,
}

/// 一個 UDP 封包。/ A UDP datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datagram {
    pub src: SocketAddrV4,
    pub dst: SocketAddrV4,
    pub data: Vec<u8>,
}

/// 虛擬網卡收到的封包怎麼處理。/ What to do with a packet from the TUN device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inbound {
    /// 交給 TCP/IP 堆疊（已有的連線、問這裡的 DNS）。/ Hand to the TCP/IP stack (existing connections, DNS asked here).
    Pass,
    /// 新的 TCP 連線：先從裝置連，連上了才接。/ A new TCP connection: connect from the device first, accept only then.
    Connect(Syn),
    /// ping：有裝置上的 carrier 就請它 ping，否則回 ICMP 禁止。/ A ping: the device's carrier pings when there is one.
    Ping(Echo),
    /// UDP：有 carrier 就經它送；沒有時 DNS（53）改走 TCP，其他回 ICMP 禁止。
    /// UDP: through the carrier when there is one; without it DNS (53) goes as TCP, the rest gets ICMP prohibited.
    Udp(Datagram),
    /// 這條路不帶：回 ICMP 禁止並說一次為什麼。/ Not carried: answer ICMP prohibited and say why once.
    Refuse(Refused),
    Drop,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Refused {
    Ping(Ipv4Addr),
    Udp(SocketAddrV4),
    Other(u8),
}

/// 交給堆疊之前，把寫成 `0xFFFF` 的檢查碼改寫成 `0x0000`（IPv4 標頭的與 TCP 的）。兩個都是一補數的「零」，照
/// RFC 1071 把整段加起來驗都是對的；Linux 用增量方式算檢查碼時就會送出 `0xFFFF`（RFC 1624 講的就是這件事）。
/// ipstack 1.1 卻是「自己重算一次再比對」，重算只會得到 `0x0000`，於是把這種封包當成壞的丟掉——核心重送的是一模一樣
/// 的封包，每次都被丟，那條連線就永遠卡在那一段（大約每幾百萬個封包一次：上傳幾百 MB 就遇得到）。只改這一個值，
/// 所以不必先驗證：對的封包還是對的，壞的還是壞的。
/// Before a packet goes to the stack, a checksum written as `0xFFFF` is rewritten to `0x0000` (the IPv4 header's and
/// TCP's). Both are zero in ones' complement and both verify when the whole thing is summed the RFC 1071 way; Linux
/// sends `0xFFFF` when it computed the checksum incrementally (what RFC 1624 is about). ipstack 1.1 instead computes
/// the checksum again and compares, which can only give `0x0000`, so it dropped such packets as corrupt — and the
/// kernel resends the very same packet, dropped every time, so that connection stalled on that segment for good
/// (about one packet in a few million: a few hundred MB of upload meets one). Only this one value is rewritten, so no
/// verification is needed first: a good packet stays good and a bad one stays bad.
pub fn plain_zero_checksums(p: &mut [u8]) {
    let Some(ip) = parse_ipv4(p) else { return };
    let (ihl, tcp) = (ip.ihl, ip.proto == PROTO_TCP);
    if let Some(field) = p.get_mut(10..12) {
        if field == [0xff, 0xff] {
            field.fill(0);
        }
    }
    if tcp {
        if let Some(field) = p.get_mut(ihl.saturating_add(16)..ihl.saturating_add(18)) {
            if field == [0xff, 0xff] {
                field.fill(0);
            }
        }
    }
}

pub fn classify(p: &[u8]) -> Inbound {
    let Some(ip) = parse_ipv4(p) else { return Inbound::Drop };
    // 群播與廣播（mDNS、LLMNR、SSDP、NetBIOS、IGMP…）是系統對每張網卡都會喊的，不是誰要連去哪裡：安靜丟掉，
    // 不回「禁止」也不提醒。Windows 對新網卡喊得特別多。
    // Multicast and broadcast (mDNS, LLMNR, SSDP, NetBIOS, IGMP…) are what a system shouts on every interface, not
    // someone connecting somewhere: dropped quietly, with no refusal and no note. Windows shouts a lot on a new adapter.
    if ip.dst.is_multicast() || ip.dst.is_broadcast() || ip.dst == TUN_BROADCAST || ip.dst == TUN_NETWORK {
        return Inbound::Drop;
    }
    match ip.proto {
        PROTO_TCP => tcp_syn(p).map_or(Inbound::Pass, Inbound::Connect),
        PROTO_UDP => {
            let Some(&[s0, s1, d0, d1, l0, l1, _, _]) = p.get(ip.ihl..ip.ihl.saturating_add(8)) else { return Inbound::Drop };
            let src = SocketAddrV4::new(ip.src, u16::from_be_bytes([s0, s1]));
            let dst = SocketAddrV4::new(ip.dst, u16::from_be_bytes([d0, d1]));
            // 問這裡（198.18.0.2）的 DNS 由堆疊交給我們答。/ DNS asked here goes to the stack, which hands it to us.
            if dst == SocketAddrV4::new(DNS_ADDR, 53) {
                return Inbound::Pass;
            }
            let len = usize::from(u16::from_be_bytes([l0, l1])).clamp(8, p.len().saturating_sub(ip.ihl));
            Inbound::Udp(Datagram { src, dst, data: p.get(ip.ihl.saturating_add(8)..ip.ihl.saturating_add(len)).unwrap_or_default().to_vec() })
        }
        PROTO_ICMP => match p.get(ip.ihl..ip.ihl.saturating_add(8)) {
            Some(&[8, _, _, _, i0, i1, s0, s1]) => Inbound::Ping(Echo {
                src: ip.src,
                dst: ip.dst,
                ident: u16::from_be_bytes([i0, i1]),
                seq: u16::from_be_bytes([s0, s1]),
                data: p.get(ip.ihl.saturating_add(8)..).unwrap_or_default().to_vec(),
            }),
            _ => Inbound::Drop,
        },
        other => Inbound::Refuse(Refused::Other(other)),
    }
}

/// ping 的回覆（從被 ping 的位址回來）。/ The reply to a ping (coming back from the pinged address).
pub fn echo_reply(e: &Echo) -> Vec<u8> {
    let mut m = vec![0u8, 0, 0, 0];
    m.extend_from_slice(&e.ident.to_be_bytes());
    m.extend_from_slice(&e.seq.to_be_bytes());
    m.extend_from_slice(&e.data);
    let c = checksum(&[&m]);
    put(&mut m, 2, &c.to_be_bytes());
    [&ipv4_header(e.dst, e.src, PROTO_ICMP, m.len())[..], &m[..]].concat()
}

/// 一個 UDP 封包（含校驗和）。/ A UDP datagram (with its checksum).
pub fn udp_packet(src: SocketAddrV4, dst: SocketAddrV4, data: &[u8]) -> Vec<u8> {
    let len = data.len().saturating_add(8) as u16;
    let mut u = Vec::with_capacity(usize::from(len));
    u.extend_from_slice(&src.port().to_be_bytes());
    u.extend_from_slice(&dst.port().to_be_bytes());
    u.extend_from_slice(&len.to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(data);
    let pseudo = [&src.ip().octets()[..], &dst.ip().octets()[..], &[0, PROTO_UDP][..], &len.to_be_bytes()[..]].concat();
    let c = match checksum(&[&pseudo, &u]) {
        0 => 0xffff,
        c => c,
    };
    put(&mut u, 6, &c.to_be_bytes());
    [&ipv4_header(*src.ip(), *dst.ip(), PROTO_UDP, u.len())[..], &u[..]].concat()
}

/// DNS 查詢走 TCP 時的前綴長度。/ The length prefix of DNS over TCP.
pub fn dns_tcp_frame(query: &[u8]) -> Vec<u8> {
    let mut out = (query.len() as u16).to_be_bytes().to_vec();
    out.extend_from_slice(query);
    out
}

/// `ssh -D` 的 stderr 一行怎麼處理：每條連不上的轉送它都會印一行，我們已經回了 RST、也會自己說；
/// 裝置不准轉送則要說清楚，因為那樣什麼都過不去。
/// What to do with a line of `ssh -D`'s stderr: it prints one per refused forward, which the RST and our own line
/// already cover; a device that forbids forwarding is spelled out, because then nothing goes through.
#[derive(Debug, PartialEq, Eq)]
pub enum SshLine {
    Keep,
    Drop,
    NoForwarding,
    /// OpenSSH 10.1 起的三行警告的第一行：協商到的金鑰交換不是後量子的。/ The first of the three lines OpenSSH 10.1+
    /// prints when the negotiated key exchange is not a post-quantum one.
    NoPostQuantum,
    /// ssh 自己開不出更多連線了（Windows 的 ssh 最多 256 個）。/ ssh itself can't open another connection (ssh on Windows holds 256 at most).
    TooManyOpen,
    /// 裝置的 sshd 開不出更多連線了（它那邊的檔案上限）。/ The device's sshd can't open another connection (its own limit on open files).
    DeviceFull,
}

pub fn ssh_stderr_line(line: &str) -> SshLine {
    if line.contains("open failed: administratively prohibited") {
        SshLine::NoForwarding
    } else if line.contains("open failed:") && line.contains("Too many open files") {
        // 這句是裝置的 sshd 回的（`channel N: open failed: connect failed: …`），不是這台電腦的 ssh。
        // The device's sshd answered this (`channel N: open failed: connect failed: …`), not this computer's ssh.
        SshLine::DeviceFull
    } else if line.contains("open failed: connect failed:") || line.contains("open failed: unknown channel type") {
        SshLine::Drop
    } else if line.contains("not using a post-quantum key exchange") {
        SshLine::NoPostQuantum
    } else if line.starts_with("** ") && (line.contains("store now, decrypt later") || line.contains("openssh.com/pq.html")) {
        // 同一則警告的後兩行：第一行已經換成我們自己的說明。/ The same warning's other two lines: our own note replaced the first.
        SshLine::Drop
    } else if line.contains("Too many open files") {
        SshLine::TooManyOpen
    } else {
        SshLine::Keep
    }
}

/// ssh 警告「沒有後量子金鑰交換」時說的話。警告講的是**裝置自己的 sshd**：Telepy 的 SSH port 一直都提供
/// `mlkem768x25519-sha256`，會印這則警告的 ssh（10.1 起）也一定會選它；OpenSSH 原文只說「the server」，看起來像在說
/// Telepy 伺服器。
/// What to say when ssh warns about no post-quantum key exchange. The warning is about **the device's own sshd**:
/// Telepy's SSH port has always offered `mlkem768x25519-sha256`, and any ssh that prints this warning (10.1 on) picks
/// it; OpenSSH's own text only says "the server", which reads as if it meant the Telepy server.
pub const NO_POST_QUANTUM_NOTE: &str = "ssh warns that the device's own SSH server has no post-quantum key exchange (OpenSSH 9.0 and newer have one): traffic recorded today could be decrypted one day. Updating OpenSSH on the device ends the warning. Telepy's own port already uses one.";

/// 這台電腦的 ssh 帶滿了。/ This computer's ssh holds all it can.
pub const SSH_FULL_NOTE: &str = "ssh on this computer holds all the connections it can (too many open files); new ones wait until others close.";

/// 裝置的 sshd 帶滿了：ssh 對每條被拒的連線只說「連不上」，這一種值得另外說，因為換個目的地也一樣連不上。
/// The device's sshd holds all it can: ssh reports each refused connection alike, and this kind is worth its own line
/// because another destination would be refused just the same.
pub const DEVICE_FULL_NOTE: &str = "The device's SSH server holds all the connections it can (too many open files on the device); new ones are refused until others close.";

/// ssh 帶滿了一直沒好，重開它時說的話。/ Said when ssh stayed full and is started again.
pub const SSH_RESTART_NOTE: &str = "ssh has been full for 30 seconds: it still holds connections whose other end never closed. Starting it again; connections open through the VPN are cut, and programs reconnect.";

/// ssh 連續說了多久「帶滿了」。它滿的時候只要還有連線在等，就每秒印一行；中間停了 `FULL_GAP` 以上就是好了、重新算。
/// 連續滿 `FULL_FOR`：不會自己好了（它留著的是對方一直不關的連線，OpenSSH 要兩邊都結束才放），重開它是唯一放得掉的辦法。
/// For how long ssh has kept saying it is full. While full it prints a line a second as long as a connection is
/// waiting; a pause longer than `FULL_GAP` means it recovered and the count starts over. Full for `FULL_FOR` on end:
/// it won't recover by itself (what it holds are connections whose other end never closes, and OpenSSH lets a
/// channel go only when both sides are done), and starting it again is the only way to let them go.
#[derive(Debug, Default, Clone, Copy)]
pub struct FullSpell {
    since: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
}

pub const FULL_GAP: std::time::Duration = std::time::Duration::from_secs(5);
pub const FULL_FOR: std::time::Duration = std::time::Duration::from_secs(30);

impl FullSpell {
    pub const fn new() -> FullSpell {
        FullSpell { since: None, last: None }
    }

    /// ssh 剛又說了一次。/ ssh just said it again.
    pub fn said(&mut self, now: std::time::Instant) {
        if self.last.is_none_or(|last| now.duration_since(last) > FULL_GAP) {
            self.since = Some(now);
        }
        self.last = Some(now);
    }

    /// 該重開 ssh 了嗎。/ Whether ssh should be started again now.
    pub fn restart_due(&self, now: std::time::Instant) -> bool {
        matches!((self.since, self.last), (Some(since), Some(last)) if now.duration_since(last) <= FULL_GAP && now.duration_since(since) >= FULL_FOR)
    }

    pub fn clear(&mut self) {
        *self = FullSpell::new();
    }
}

/// Windows 的 OpenSSH 把檔案代號表寫死成 256 個（`MAX_FDS`，win32compat/inc/sys/select.h），每條轉送的連線用一個；
/// 留一些給它自己的連線、聽的埠、標準輸出入。
/// OpenSSH on Windows has a fixed table of 256 file descriptors (`MAX_FDS` in win32compat/inc/sys/select.h) and every
/// forwarded connection takes one; some are left for its own connection, its listening port and standard streams.
pub const WINDOWS_SSH_HOLDS: usize = 256 - 26;

/// 引擎自己最多帶幾條（沒有別的上限更低時）。/ The most the engine carries by itself (when nothing else sets a lower limit).
pub const MOST_CONNECTIONS: usize = 4096;

/// 同時能帶幾條，是誰定的。/ What sets how many connections are carried at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ceiling {
    /// Windows 上 ssh 的固定上限。/ ssh's fixed table on Windows.
    WindowsSsh,
    /// 這個程序能開幾個檔案。/ How many files this process may open.
    OpenFiles,
    /// 引擎自己的上限。/ The engine's own limit.
    BuiltIn,
}

/// 本機 SOCKS 是不是 `ssh -D`。`owner` = 在那個 port 上聽的程式名稱（查不到時當作是 ssh：寧可照比較低的上限走）。
/// 經裝置代理（`--over proxy`）時在聽的是 telepy 自己，沒有 ssh 的上限。
/// Whether the local SOCKS is `ssh -D`. `owner` = the name of the program listening on that port (unknown counts as
/// ssh: the lower limit is the careful one). Through the device proxy (`--over proxy`) telepy itself listens, and
/// ssh's limit does not apply.
pub fn socks_is_ssh(owner: Option<&str>) -> bool {
    owner.is_none_or(|name| name.trim_end_matches(".exe").eq_ignore_ascii_case("ssh"))
}

/// 這條 VPN 同時最多帶幾條 TCP 連線，以及是誰定的。每條連線在引擎裡是一個檔案代號，在 `ssh -D` 裡也是一個：Windows 上
/// 走 ssh 時是 ssh 的固定上限；其他情況跟著「這個程序能開幾個檔案」（`open_files`，調高之後的值；`telepy vpn` 啟動 ssh
/// 前也調成一樣），再留一些給引擎自己，最多 `MOST_CONNECTIONS`。到了上限由引擎自己乾淨地拒絕新連線，不讓 ssh 卡住、印錯誤。
/// How many TCP connections this VPN carries at once, and what sets that. Each is one file descriptor in the engine
/// and one in `ssh -D`: on Windows over ssh that is ssh's fixed table; otherwise it follows how many files this
/// process may open (`open_files`, after raising it; `telepy vpn` raises it the same way before starting ssh), less
/// some for the engine itself, `MOST_CONNECTIONS` at most. At the limit the engine refuses new connections cleanly
/// itself, instead of ssh stalling and printing errors.
pub fn max_connections(os: Os, open_files: Option<u64>, over_ssh: bool) -> (usize, Ceiling) {
    if os == Os::Windows && over_ssh {
        return (WINDOWS_SSH_HOLDS, Ceiling::WindowsSsh);
    }
    match open_files.map(|n| usize::try_from(n.saturating_sub(64)).unwrap_or(usize::MAX)) {
        Some(n) if n < MOST_CONNECTIONS => (n.max(64), Ceiling::OpenFiles),
        _ => (MOST_CONNECTIONS, Ceiling::BuiltIn),
    }
}

/// 滿了的時候先放掉哪一條：只在「有一頭已經講完」的連線裡挑最久沒動靜的（`(連線, 一頭講完了, 最後有動靜的時刻)`）。
/// 兩頭都還開著的不動——跟 Linux 的連線追蹤表滿了時一樣：先丟快結束的，不然拒絕新的。
/// Which connection goes first when the VPN is full: only among those with one side already finished, the one quiet
/// the longest (`(connection, one side finished, when it last moved)`). Connections open both ways are never touched
/// — what Linux's connection tracking does when its table is full: drop the ones that are ending, else refuse new ones.
pub fn quietest_closing<K>(conns: impl Iterator<Item = (K, bool, u64)>) -> Option<K> {
    conns.filter(|(_, closing, _)| *closing).min_by_key(|(_, _, seen)| *seen).map(|(k, _, _)| k)
}

/// 滿了、也沒有快結束的可以放：拒絕新連線時說的話。/ Full, and nothing that is ending to let go: said when a new connection is refused.
pub fn full_note(why: Ceiling, max: usize) -> String {
    let why = match why {
        Ceiling::WindowsSsh => "ssh on Windows holds no more",
        Ceiling::OpenFiles => "this computer's limit on open files",
        Ceiling::BuiltIn => "its own limit",
    };
    format!("{max} connections at once is the most this VPN carries here ({why}); new ones are refused until others close.")
}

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

/// 這台電腦是哪種系統（路由 / DNS 指令不同）。/ Which OS (route / DNS commands differ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Macos,
    Linux,
    /// 虛擬網卡是 Wintun；指令裡的「網卡」是介面編號（名稱可能有空白或被系統改掉）。
    /// The device is a Wintun adapter; "the interface" in commands is its index (a name may hold blanks or be changed by the system).
    Windows,
}

/// 這個 binary 跑在哪種系統。/ The OS this binary runs on.
pub fn this_os() -> Os {
    if cfg!(target_os = "macos") {
        Os::Macos
    } else if cfg!(windows) {
        Os::Windows
    } else {
        Os::Linux
    }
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

/// Windows：拿掉我們加的那些規則（只動註解是我們的、網域也對得上的）。/ Windows: remove those rules (only ones with our comment and one of these domains).
pub fn windows_nrpt_remove(domains: &[String]) -> Vec<String> {
    let names = domains.iter().map(|d| format!("'.{d}'")).collect::<Vec<_>>().join(",");
    powershell(&format!(
        "$n = @({names}); Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' -and ($_.Namespace | Where-Object {{ $n -contains $_ }}) }} | ForEach-Object {{ Remove-DnsClientNrptRule -Name $_.Name -Force }}"
    ))
}

/// Windows：拿掉所有我們加的名稱規則（服務啟動時用：上一次沒收乾淨的）。/ Windows: remove every name rule of ours (at service start: what an earlier run could not undo).
pub fn windows_nrpt_remove_all() -> Vec<String> {
    powershell(&format!("Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} | ForEach-Object {{ Remove-DnsClientNrptRule -Name $_.Name -Force }}"))
}

/// macOS：sudo 自己的設定檔（系統更新不會動它）。/ macOS: sudo's own local file (system updates leave it alone).
pub const PAM_SUDO_LOCAL: &str = "/etc/pam.d/sudo_local";
/// 我們加的那一行認這個。/ What marks the line we added.
pub const PAM_MARK: &str = "added by telepy vpn";

/// 讓 sudo 接受 Touch ID 的那一行。/ The line that lets sudo take Touch ID.
pub fn pam_tid_line() -> String {
    format!("auth       sufficient     pam_tid.so  # {PAM_MARK}")
}

/// 這份設定有沒有（沒被註解掉的）Touch ID。/ Whether this file has Touch ID on (not commented out).
pub fn pam_tid_on(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.split('#').next().unwrap_or("").trim();
        l.starts_with("auth") && l.contains("pam_tid.so")
    })
}

/// `bioutil -c` 說這個帳號登記了幾枚指紋（`User 501:\t2 biometric template(s)`）；沒有感應器的 Mac（Mac mini）是 0。
/// How many fingerprints `bioutil -c` says this account has enrolled; a Mac without a sensor (a Mac mini) has 0.
pub fn enrolled_fingerprints(bioutil: &str) -> u32 {
    bioutil
        .lines()
        .filter_map(|l| {
            let before = l.split("biometric template").next().filter(|_| l.contains("biometric template"))?;
            before.split_whitespace().last()?.parse::<u32>().ok()
        })
        .sum()
}

/// 一行 VPN 輸出裡的一段該用什麼語氣（上色用；沒有顏色時就是原字）。/ The tone of one piece of a VPN output line (for colour; without colour it is the text as is).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// 好消息：VPN 起來了、連線回來了。/ Good news: the VPN is up, the connection is back.
    Good,
    /// 次要的：標籤、提示、收工。/ Secondary: labels, hints, the end.
    Dim,
    /// 要注意：斷線重連中、有東西沒做成。/ Worth a look: reconnecting, something that could not be done.
    Warn,
}

/// 「VPN up」底下每一行開頭的標籤（對齊成一欄）。/ The labels that start the lines under "VPN up" (aligned as one column).
pub const UP_LABELS: [&str; 5] = ["carried", "rest", "names", "kept", "IPv6"];

/// 沒有 `--all` 時「VPN up」底下說的那句：其他流量照舊從這台電腦出去，所以網站看到的位址沒變。有人開了 VPN 去查
/// 自己的 IP、發現沒變，才想起來要加 `--all`。
/// What "VPN up" says without `--all`: everything else still leaves from this computer, so sites see the same address.
/// Someone brought the VPN up, looked up their IP, found it unchanged, and only then remembered `--all`.
pub const REST_NOTE: &str = "everything else, the internet included, still leaves from this computer (same public IP); add --all to send it through the device too";

/// 標籤欄寬。/ The label column's width.
pub fn up_line(label: &str, text: &str) -> String {
    format!("  {label:<9}{text}")
}

/// 把引擎的一行輸出拆成有語氣的幾段：「VPN up」綠色、標籤與提示淡色、斷線與做不成的事黃色，其他照原樣。
/// Split one line of the engine's output into toned pieces: "VPN up" green, labels and hints dim, drops and failures
/// yellow, everything else as it is.
pub fn tones(line: &str) -> Vec<(Tone, &str)> {
    if let Some(rest) = line.strip_prefix("VPN up") {
        return vec![(Tone::Good, "VPN up"), (Tone::Plain, rest)];
    }
    if line == "VPN down." || line.trim() == "Press Ctrl-C to stop." {
        return vec![(Tone::Dim, line)];
    }
    if let Some(body) = line.strip_prefix("  ") {
        if UP_LABELS.iter().any(|l| body.strip_prefix(l).is_some_and(|r| r.starts_with(' '))) && line.len() > 11 {
            return vec![(Tone::Dim, &line[..11]), (Tone::Plain, &line[11..])];
        }
        if body.contains("is back") {
            return vec![(Tone::Good, line)];
        }
        if body.contains("could not") || body.contains("is down") || body.contains("did not") || body.contains("No Telepy carrier") {
            return vec![(Tone::Warn, line)];
        }
        if body.contains("doesn't go through the VPN") {
            return vec![(Tone::Dim, line)];
        }
    }
    vec![(Tone::Plain, line)]
}

/// `/etc/pam.d/sudo` 會不會讀 `sudo_local`（macOS 14 起）。/ Whether `/etc/pam.d/sudo` reads `sudo_local` (macOS 14 on).
pub fn pam_reads_local(sudo: &str) -> bool {
    sudo.lines().any(|l| {
        let l = l.split('#').next().unwrap_or("");
        l.contains("include") && l.contains("sudo_local")
    })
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

// ---------------------------------------------------------------- everything through the device (--all)

/// 全部的 IPv4（`--all`）。/ All of IPv4 (`--all`).
pub const EVERYTHING: Net = Net { addr: Ipv4Addr::UNSPECIFIED, prefix: 0 };
/// 虛擬網卡的 IPv6 位址（只用來把 IPv6 收進來拒絕掉，見 [`reject_v6`]）。/ The TUN device's IPv6 address (only there to take IPv6 in and refuse it, see [`reject_v6`]).
pub const TUN_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x7e1e, 0, 0, 0, 0, 0, 1);
/// 回 IPv6 拒絕訊息時用的來源位址。/ The source of the IPv6 refusals.
pub const TUN_V6_PEER: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x7e1e, 0, 0, 0, 0, 0, 2);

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

// ---------------------------------------------------------------- what a run leaves behind when it is killed

/// 一次執行在這台電腦上改了什麼（例外路由、名稱設定），記在只有管理員寫得了的檔案裡（`<引擎 pid>.state`）。
/// 正常收工時照樣自己收回並刪掉檔案；引擎被硬砍（`kill -9`、當掉、斷電）時，網卡和它的路由會跟著消失，這些卻不會：
/// 下一次啟動先看哪些檔案的程序已經不在，照著收回。
/// What one run changed on this computer (exception routes, name settings), written to a file only administrators can
/// write (`<engine pid>.state`). A normal stop undoes them and deletes the file; when the engine is killed (`kill -9`, a
/// crash, a power cut) the TUN device and its routes go away by themselves but these don't: the next start undoes the
/// ones whose process is gone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// 例外路由走的預設路由（刪路由時 Windows 要知道網卡）。/ The default route the exceptions use (Windows needs its interface to delete them).
    pub via: Option<DefaultRoute>,
    /// 例外路由（/32）。/ The exception routes (/32).
    pub ips: Vec<Ipv4Addr>,
    /// macOS：寫過的 `/etc/resolver/<網域>`。/ macOS: the `/etc/resolver/<domain>` files written.
    pub files: Vec<String>,
    /// Windows：加過名稱規則的網域。/ Windows: the domains given a name rule.
    pub nrpt: Vec<String>,
}

/// 名稱只能是字母、數字、`.`、`-`、`_`（檔案來自磁碟，拿來組指令前先擋掉其他字）。
/// Only letters, digits, `.`, `-`, `_` (the file comes from disk: anything else is refused before it reaches a command).
fn plain_word(w: &str) -> bool {
    !w.is_empty() && w.len() <= 253 && !w.contains("..") && w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.ips.is_empty() && self.files.is_empty() && self.nrpt.is_empty()
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(v) = &self.via {
            out.push_str(&format!("via {} {}\n", v.gateway.map(|g| g.to_string()).unwrap_or_else(|| "-".into()), v.dev));
        }
        for ip in &self.ips {
            out.push_str(&format!("ip {ip}\n"));
        }
        for f in &self.files {
            out.push_str(&format!("file {f}\n"));
        }
        for d in &self.nrpt {
            out.push_str(&format!("nrpt {d}\n"));
        }
        out
    }

    /// 讀回來；看不懂或不像我們寫的那一行就跳過（檔案只收 `/etc/resolver/` 底下的，名稱與網卡只收 [`plain_word`]）。
    /// Read it back; a line that doesn't parse or doesn't look like ours is skipped (files only under `/etc/resolver/`,
    /// names and interfaces only [`plain_word`]).
    pub fn parse(text: &str) -> Leftovers {
        let mut l = Leftovers::default();
        for line in text.lines() {
            let mut w = line.split_whitespace();
            match (w.next(), w.next(), w.next(), w.next()) {
                (Some("via"), Some(gw), Some(dev), None) if plain_word(dev) => {
                    let gateway = if gw == "-" { None } else { gw.parse().ok() };
                    if gw == "-" || gateway.is_some() {
                        l.via = Some(DefaultRoute { gateway, dev: dev.to_string() });
                    }
                }
                (Some("ip"), Some(ip), None, None) => l.ips.extend(ip.parse::<Ipv4Addr>().ok()),
                (Some("file"), Some(f), None, None) => {
                    if let Some(name) = f.strip_prefix("/etc/resolver/") {
                        if plain_word(name) {
                            l.files.push(f.to_string());
                        }
                    }
                }
                (Some("nrpt"), Some(d), None, None) if plain_word(d) => l.nrpt.push(d.to_string()),
                _ => {}
            }
        }
        l
    }
}

/// 記錄檔放哪裡（只有 root / 系統管理員寫得了；macOS 與 Linux 的 `/var/run`、`/run` 開機時清空，路由也是）。
/// Where the records go (writable by root / administrators only; macOS's `/var/run` and Linux's `/run` are emptied at
/// boot, as the routes are).
pub fn leftovers_dir(os: Os) -> std::path::PathBuf {
    match os {
        Os::Macos => "/var/run/telepy-vpn".into(),
        Os::Linux => "/run/telepy-vpn".into(),
        Os::Windows => {
            let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).unwrap_or_else(|| "C:\\Program Files".into());
            std::path::PathBuf::from(base).join("Telepy").join("vpn-state")
        }
    }
}

/// 記錄檔名裡的 pid。/ The pid in a record's file name.
pub fn leftovers_pid(file_name: &str) -> Option<u32> {
    file_name.strip_suffix(".state")?.parse().ok()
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

const PROTO_ICMPV6: u8 = 58;

/// 對一個進到虛擬網卡的 IPv6 封包的回答：TCP 回 RST、其他回 ICMPv6「管理上禁止」（type 1 code 1），讓程式馬上改用
/// IPv4（而不是等逾時）；ICMPv6 本身與 RST 不回。
/// The answer to an IPv6 packet that reached the TUN device: a RST for TCP, ICMPv6 "administratively prohibited"
/// (type 1 code 1) for the rest, so programs fall back to IPv4 at once instead of waiting; ICMPv6 itself and RSTs get none.
pub fn reject_v6(p: &[u8]) -> Option<Vec<u8>> {
    if p.len() < 40 || *p.first()? >> 4 != 6 {
        return None;
    }
    let (src, dst, next) = (p.get(8..24)?, p.get(24..40)?, *p.get(6)?);
    // 多點傳送（鄰居探索、mDNS）不回。/ Never answer multicast (neighbour discovery, mDNS).
    if dst.first() == Some(&0xff) || next == PROTO_ICMPV6 {
        return None;
    }
    let header = |from: &[u8], to: &[u8], next: u8, len: usize| {
        let mut h = [0u8; 40];
        h[0] = 0x60;
        h[4..6].copy_from_slice(&(len as u16).to_be_bytes());
        h[6] = next;
        h[7] = 64;
        h[8..24].copy_from_slice(from);
        h[24..40].copy_from_slice(to);
        h
    };
    let pseudo = |from: &[u8], to: &[u8], next: u8, len: usize| [from, to, &(len as u32).to_be_bytes()[..], &[0, 0, 0, next][..]].concat();
    if next == PROTO_TCP {
        let t = p.get(40..60)?;
        let flags = *t.get(13)?;
        if flags & 0x04 != 0 {
            return None;
        }
        // 回去的封包：來源與目的 port 對調。/ The packet going back: the source and destination ports swapped.
        let mut r = [0u8; 20];
        put(&mut r, 0, t.get(2..4)?);
        put(&mut r, 2, t.get(0..2)?);
        r[12] = 5 << 4;
        if flags & 0x10 != 0 {
            put(&mut r, 4, t.get(8..12)?);
            r[13] = 0x04;
        } else {
            let data = p.len().saturating_sub(usize::from(*t.get(12)? >> 4).saturating_mul(4).saturating_add(40)) as u32;
            let seq = be32(t, 4)?;
            let ack = seq.wrapping_add(data).wrapping_add(u32::from(flags & 0x02 != 0)).wrapping_add(u32::from(flags & 0x01 != 0));
            r[8..12].copy_from_slice(&ack.to_be_bytes());
            r[13] = 0x04 | 0x10;
        }
        let c = checksum(&[&pseudo(dst, src, PROTO_TCP, 20), &r]);
        r[16..18].copy_from_slice(&c.to_be_bytes());
        return Some([&header(dst, src, PROTO_TCP, 20)[..], &r[..]].concat());
    }
    // ICMPv6 錯誤最多帶到整個封包 1280 位元組。/ An ICMPv6 error carries as much of the packet as fits in 1280 bytes.
    let quoted = p.get(..p.len().min(1280 - 40 - 8)).unwrap_or_default();
    let mut body = vec![1u8, 1, 0, 0, 0, 0, 0, 0];
    body.extend_from_slice(quoted);
    let from = TUN_V6_PEER.octets();
    let c = checksum(&[&pseudo(&from, src, PROTO_ICMPV6, body.len()), &body]);
    put(&mut body, 2, &c.to_be_bytes());
    Some([&header(&from, src, PROTO_ICMPV6, body.len())[..], &body[..]].concat())
}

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

/// 一個 TCP 封包的兩頭與旗標。/ A TCP segment's two ends and its flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub src: SocketAddrV4,
    pub dst: SocketAddrV4,
    pub syn: bool,
    pub ack: bool,
}

pub fn tcp_segment(p: &[u8]) -> Option<Segment> {
    let ip = parse_ipv4(p).filter(|ip| ip.proto == PROTO_TCP)?;
    let t = p.get(ip.ihl..ip.ihl.saturating_add(20))?;
    let flags = *t.get(13)?;
    Some(Segment { src: SocketAddrV4::new(ip.src, be16(t, 0)?), dst: SocketAddrV4::new(ip.dst, be16(t, 2)?), syn: flags & 0x02 != 0, ack: flags & 0x10 != 0 })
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

/// 斷線後隔多久重連：1、2、4…最多 30 秒。/ How long to wait before reconnecting: 1, 2, 4… at most 30 s.
pub fn reconnect_delay(attempt: u32) -> u64 {
    (1u64 << attempt.min(5)).min(30)
}

/// `telepy vpn` 的結束碼：有人在 Telepy 的即時連線頁按了「結束」（自己按的也算）。跟「其他錯誤」的 1 分開，顧著它的
/// 程式（systemd `RestartPreventExitStatus=5`、shell 迴圈）才認得出這是「請停下來」，不會又把它開回來。
/// `telepy vpn`'s exit code when someone pressed End on Telepy's Live sessions page (yourself included). Kept apart
/// from the 1 of "any other error" so whatever supervises it (systemd `RestartPreventExitStatus=5`, a shell loop) can
/// tell "asked to stop" and does not bring it straight back.
pub const EXIT_ENDED: i32 = 5;
/// 連線是因為失去權限、功能被關掉而被收掉的：跟 403 一樣是 4（Telepy 不准），重開也會被拒絕。
/// The connection was closed because access was lost or the feature turned off: 4, like a 403 (Telepy doesn't allow
/// it); starting again would be refused too.
pub const EXIT_NOT_ALLOWED: i32 = 4;

/// 「結束」之後多久內筆電的 ssh 一定已經斷了（毫秒）：gateway 丟掉連線到 ssh 自己結束，中間只隔網路。
/// How soon after End the laptop's ssh has certainly dropped (ms): only the network sits between the gateway dropping
/// the connection and ssh ending.
pub const ENDED_LAG_MS: u64 = 5_000;
/// 兩邊各自計時的誤差（毫秒）。/ Slack for the two sides timing separately (ms).
const ENDED_SLACK_MS: u64 = 500;

/// 伺服器給的字（使用者名稱、原因）放進一句話之前：一行、沒有控制字元與看不見的字元（`crate::clean`），並限制長度。
/// Text from the server (a username, a reason) before it goes into a sentence: one line, no control or invisible
/// characters (`crate::clean`), and a capped length.
pub fn printable(text: &str, max: usize) -> String {
    let kept = crate::clean::line(text);
    let kept = kept.trim();
    if kept.chars().count() <= max {
        return kept.to_string();
    }
    let mut cut: String = kept.chars().take(max).collect();
    cut.push('…');
    cut
}

/// 這條 VPN 的連線是被結束的：要說的那句與結束碼。/ This VPN's connection was ended: the sentence to say and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedBy {
    pub note: String,
    /// [`EXIT_ENDED`] 或 [`EXIT_NOT_ALLOWED`]。/ [`EXIT_ENDED`] or [`EXIT_NOT_ALLOWED`].
    pub code: i32,
}

/// 斷掉的那條 `ssh -D`，從這台電腦看到的時間（都是毫秒，都以「發現它斷了」為終點，除了最後兩個）。
/// The `ssh -D` that dropped, as timed on this computer (all in ms, all ending when the drop was noticed, except the last two).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    /// 從啟動 ssh 起。/ Since ssh was started.
    pub since_spawn_ms: u64,
    /// 從 ssh 連上（SOCKS 開始聽）起。/ Since ssh was connected (its SOCKS port listening).
    pub since_ready_ms: u64,
    /// 斷線到「開始問 Telepy」。/ From the drop to asking Telepy.
    pub asked_after_ms: u64,
    /// 斷線到「答案回來」。/ From the drop to the answer being back.
    pub answered_after_ms: u64,
}

/// `ssh -D` 斷了：是不是有人在 Telepy 把這個 session 結束了（`GET /api/sessions/ended` 的回應）？是的話 VPN 停下來、
/// 不重連；None = 一般斷線，照舊重連。
/// 同一個人在同一條通道上可以有好幾條筆電 ssh（另一個 `telepy ssh`、VS Code、`--carrier` 的第二條），清單裡它們長得
/// 一樣，所以**兩件事都要對得上這一條**才算：
/// 1. **什麼時候被結束**：`ms_ago` 落在「斷線到現在」（問之前、答案回來各量一次）往前最多 `ENDED_LAG_MS`——結束一
///    定在斷線之前一點點，不會在之後，也不會早很多。
/// 2. **活了多久**（伺服器有給 `lived_ms` 時）：伺服器在 ssh 啟動之後、連上之前記下這個 session，所以它活的時間不會
///    比「啟動到斷線」長，也不會比「連上到斷線」短超過 `ENDED_LAG_MS`。
///
/// 只看 1 不夠（審查時指出的）：有人把問 Telepy 的請求拖慢幾秒、或裝置看準另一條 ssh 被結束的那一刻把 VPN 這條也
/// 斷掉，另一條的紀錄就會被當成這一條的，VPN 誤停，還把責任算到按結束的人頭上。另一條要同時也「活得一樣久」才騙
/// 得過 2，那得在同一秒啟動。
///
/// `ssh -D` dropped: did someone end this session in Telepy (the answer of `GET /api/sessions/ended`)? Then the VPN
/// stops instead of reconnecting; None = an ordinary drop, reconnect as before.
/// One person may hold several laptop ssh sessions on one tunnel (another `telepy ssh`, VS Code, `--carrier`'s second
/// one) and they look alike in the list, so **two things must both fit this one**:
/// 1. **When it was ended**: `ms_ago` lies between "since the drop" (measured before asking and again when the answer
///    is back) and at most `ENDED_LAG_MS` earlier — an end comes just before its drop, never after and never long before.
/// 2. **How long it lived** (when the server sends `lived_ms`): the server records the session after ssh was started
///    and before it was connected, so its life is no longer than "start to drop" and no more than `ENDED_LAG_MS`
///    shorter than "connected to drop".
///
/// 1 alone is not enough (found in review): someone holding the request to Telepy back for a few seconds, or a device
/// dropping the VPN's connection at the moment another ssh is ended, makes that other record pass for this one — a
/// false stop, blamed on whoever pressed End. To get past 2 as well the other session must have lived equally long,
/// that is, been started in the same second.
pub fn ended_by(answer: &Value, tunnel_id: i64, d: Dropped) -> Option<EndedBy> {
    let when_fits = |ms: u64| ms < d.since_spawn_ms && ms.saturating_add(ENDED_SLACK_MS) >= d.asked_after_ms && ms <= d.answered_after_ms.saturating_add(ENDED_LAG_MS);
    let life_fits = |lived: u64| lived <= d.since_spawn_ms.saturating_add(ENDED_SLACK_MS) && lived.saturating_add(ENDED_LAG_MS + ENDED_SLACK_MS) >= d.since_ready_ms;
    let e = answer["ended"].as_array()?.iter().find(|e| {
        e["kind"] == "ssh"
            && e.at("tunnel").at("id").as_i64() == Some(tunnel_id)
            && e["ms_ago"].as_u64().is_some_and(when_fits)
            // 舊伺服器沒有這個欄位：只看 1。/ An older server has no such field: 1 alone.
            && (e["lived_ms"].is_null() || e["lived_ms"].as_u64().is_some_and(life_fits))
    })?;
    let who = match (e["by_me"].as_bool(), e["by"].as_str().map(|by| printable(by, 64))) {
        (Some(true), _) => "You".to_string(),
        (_, Some(by)) if !by.is_empty() => by,
        _ => "Someone".to_string(),
    };
    Some(match e["reason"].as_str().map(|why| printable(why, 200)).filter(|why| !why.is_empty()) {
        // 這時「誰」是伺服器自己（"Telepy (access changed)"）或改設定的管理員，原因才是重點。
        // Here "who" is the server itself ("Telepy (access changed)") or the admin who changed a setting; the reason is the point.
        Some(why) => EndedBy { note: format!("Telepy closed this VPN's connection: {why}."), code: EXIT_NOT_ALLOWED },
        None => EndedBy { note: format!("{who} ended this VPN's connection from Telepy's Live sessions page."), code: EXIT_ENDED },
    })
}

/// 被結束之後第二行說的話（依結束碼）。/ The second line after an end (by exit code).
pub fn ended_hint(code: i32) -> String {
    if code == EXIT_NOT_ALLOWED {
        format!("  So the VPN stops here instead of reconnecting (exit code {code}). Starting it again needs that access back.")
    } else {
        format!("  So the VPN stops here instead of reconnecting (exit code {code}). Nothing was revoked: the same command starts it again.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_is_an_end_only_when_telepy_says_so() {
        use serde_json::json;
        let rec = |kind: &str, tunnel: i64, ms: u64, lived: Option<u64>, by: &str, by_me: bool, reason: Option<&str>| json!({ "kind": kind, "tunnel": { "id": tunnel, "name": "box" }, "ms_ago": ms, "lived_ms": lived, "by": by, "by_me": by_me, "reason": reason });
        let list = |v: Vec<Value>| json!({ "ended": v });
        // 這條 ssh 啟動後 62 秒、連上後 60 秒斷的；斷線 1.3 秒後問、1.4 秒時答案回來。伺服器記的那筆活了 61 秒。
        // This ssh dropped 62 s after its start and 60 s after connecting; asked 1.3 s after the drop, answered at 1.4 s. The server's record lived 61 s.
        let d = Dropped { since_spawn_ms: 62_000, since_ready_ms: 60_000, asked_after_ms: 1300, answered_after_ms: 1400 };
        let at = |answer: &Value| ended_by(answer, 7, d);
        let one = |kind: &str, tunnel: i64, ms: u64, by: &str, by_me: bool, reason: Option<&str>| rec(kind, tunnel, ms, Some(61_000), by, by_me, reason);
        // 別人按的、自己按的 = 5；有原因（失去權限）= 4。/ Pressed by someone else or by oneself = 5; with a reason (access lost) = 4.
        let by_alice = at(&list(vec![one("ssh", 7, 1500, "alice", false, None)])).unwrap();
        assert_eq!((by_alice.note.as_str(), by_alice.code), ("alice ended this VPN's connection from Telepy's Live sessions page.", EXIT_ENDED));
        assert_eq!(at(&list(vec![one("ssh", 7, 1500, "bob", true, None)])).unwrap().note, "You ended this VPN's connection from Telepy's Live sessions page.");
        let lost = at(&list(vec![one("ssh", 7, 1500, "admin", false, Some("access to the tunnel was removed"))])).unwrap();
        assert_eq!((lost.note.as_str(), lost.code), ("Telepy closed this VPN's connection: access to the tunnel was removed.", EXIT_NOT_ALLOWED));
        assert_eq!((EXIT_ENDED, EXIT_NOT_ALLOWED), (5, 4), "documented in docs/cli.md: scripts and systemd units depend on them");
        assert!(ended_hint(EXIT_ENDED).contains("exit code 5") && ended_hint(EXIT_NOT_ALLOWED).contains("exit code 4"));
        // 不是這條通道、不是 ssh：一般斷線。/ Another tunnel, not an ssh: an ordinary drop.
        assert_eq!(at(&list(vec![one("ssh", 8, 1500, "alice", false, None)])), None);
        assert_eq!(at(&list(vec![one("terminal", 7, 1500, "alice", false, None)])), None);
        // 1. 時間對不上這次斷線：太早以前，或在斷線之後才被結束的別條。
        // 1. The time does not fit this drop: long before it, or another one ended only after the drop.
        assert_eq!(at(&list(vec![one("ssh", 7, 1400 + ENDED_LAG_MS + 1, "alice", false, None)])), None);
        assert_eq!(at(&list(vec![one("ssh", 7, 12_000, "alice", false, None)])), None);
        assert_eq!(at(&list(vec![one("ssh", 7, 700, "alice", false, None)])), None, "ended after this ssh had already dropped");
        assert!(at(&list(vec![one("ssh", 7, 1300 - ENDED_SLACK_MS, "alice", false, None)])).is_some());
        assert!(at(&list(vec![one("ssh", 7, 1400 + ENDED_LAG_MS, "alice", false, None)])).is_some());
        // 2. 時間對得上，但活的長度不是這一條：同一個人的另一條 ssh（開了 5 分鐘的 VS Code、10 秒前才開的 scp）剛好在
        //    這一刻被結束——裝置或網路上的人能安排這個巧合，不能讓那一條跟 VPN 活得一樣久。
        // 2. The time fits but the life is not this one's: another ssh of the same person (a VS Code open for 5 minutes,
        //    an scp started 10 s ago) ended at this very moment — a device or someone on the path can arrange that
        //    coincidence, but not make that session live as long as the VPN's.
        assert_eq!(at(&list(vec![rec("ssh", 7, 1500, Some(300_000), "alice", false, None)])), None);
        assert_eq!(at(&list(vec![rec("ssh", 7, 1500, Some(10_000), "alice", false, None)])), None);
        assert!(at(&list(vec![rec("ssh", 7, 1500, Some(62_000 + ENDED_SLACK_MS), "alice", false, None)])).is_some());
        assert_eq!(at(&list(vec![rec("ssh", 7, 1500, Some(62_000 + ENDED_SLACK_MS + 1), "alice", false, None)])), None);
        assert!(at(&list(vec![rec("ssh", 7, 1500, Some(60_000 - ENDED_LAG_MS - ENDED_SLACK_MS), "alice", false, None)])).is_some());
        assert_eq!(at(&list(vec![rec("ssh", 7, 1500, Some(60_000 - ENDED_LAG_MS - ENDED_SLACK_MS - 1), "alice", false, None)])), None);
        // 兩筆同時被結束：認活的長度對的那一筆（誰結束的不能報錯人）。/ Two ended at once: the one whose life fits (never name the wrong person).
        let both = list(vec![rec("ssh", 7, 1500, Some(300_000), "mallory", false, None), rec("ssh", 7, 1500, Some(61_000), "alice", false, None)]);
        assert!(at(&both).unwrap().note.starts_with("alice ended"));
        // 沒有 `lived_ms` 的伺服器（v2.31.1）：只看時間。/ A server without `lived_ms` (v2.31.1): the time alone.
        assert!(at(&list(vec![rec("ssh", 7, 1500, None, "alice", false, None)])).is_some());
        // 剛重開的 VPN：上一筆是在這條 ssh 啟動之前。/ A VPN just started again: the earlier end predates this ssh.
        let fresh = Dropped { since_spawn_ms: 2500, since_ready_ms: 1500, asked_after_ms: 1300, answered_after_ms: 1400 };
        assert_eq!(ended_by(&list(vec![rec("ssh", 7, 3000, None, "alice", false, None)]), 7, fresh), None);
        // 舊伺服器（沒有這個端點）= 沒有清單。/ An older server (no such endpoint) = no list.
        assert_eq!(at(&json!({ "detail": "Not found" })), None);
        assert_eq!(at(&list(vec![])), None);
    }

    #[test]
    fn server_text_cannot_draw_on_the_terminal() {
        use serde_json::json;
        // 名字裡的跳脫序列、換行、雙向控制碼都拿掉；太長的截短。/ Escape sequences, newlines and bidi controls in a name go; a long one is cut.
        assert_eq!(printable("al\u{1b}[2J\u{1b}]0;pwned\u{7}ice\r\n", 64), "al[2J]0;pwnedice");
        assert_eq!(printable("a\u{202e}b\u{2066}c", 64), "abc");
        assert_eq!(printable("ad\u{200b}min\u{2028}", 64), "admin");
        assert_eq!(printable(&"x".repeat(300), 64).chars().count(), 65);
        assert_eq!(printable("  \u{1b}  ", 64), "");
        let answer = json!({ "ended": [{ "kind": "ssh", "tunnel": { "id": 7 }, "ms_ago": 1500, "by": "\u{1b}[31mroot\u{1b}[0m\nVPN down.", "by_me": false, "reason": "\u{1b}[1A\u{9b}K" }] });
        let e = ended_by(&answer, 7, Dropped { since_spawn_ms: 62_000, since_ready_ms: 60_000, asked_after_ms: 1300, answered_after_ms: 1400 }).unwrap();
        assert!(!e.note.chars().any(char::is_control), "{:?}", e.note);
        assert_eq!(e.note, "Telepy closed this VPN's connection: [1AK.");
        let answer = json!({ "ended": [{ "kind": "ssh", "tunnel": { "id": 7 }, "ms_ago": 1500, "by": "\u{1b}[31mroot\u{1b}[0m\nVPN down.", "by_me": false, "reason": null }] });
        let e = ended_by(&answer, 7, Dropped { since_spawn_ms: 62_000, since_ready_ms: 60_000, asked_after_ms: 1300, answered_after_ms: 1400 }).unwrap();
        assert!(!e.note.chars().any(char::is_control), "{:?}", e.note);
        assert!(e.note.starts_with("[31mroot[0m VPN down. ended this VPN's connection"), "{:?}", e.note);
        // 只剩控制字元的名字 / 原因 = 沒有。/ A name or reason of control characters only = none.
        let answer = json!({ "ended": [{ "kind": "ssh", "tunnel": { "id": 7 }, "ms_ago": 1500, "by": "\u{1b}", "by_me": false, "reason": "\u{7}" }] });
        let e = ended_by(&answer, 7, Dropped { since_spawn_ms: 62_000, since_ready_ms: 60_000, asked_after_ms: 1300, answered_after_ms: 1400 }).unwrap();
        assert_eq!((e.note.as_str(), e.code), ("Someone ended this VPN's connection from Telepy's Live sessions page.", EXIT_ENDED));
    }

    #[test]
    fn the_tunnel_may_be_left_out() {
        let tunnels = ["box".to_string(), "7".to_string(), "10.0.0.0/8".to_string()];
        let nets = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(split_target(Some("box"), &nets(&["192.168.1.0/24"]), &tunnels), ("box".into(), nets(&["192.168.1.0/24"])));
        assert_eq!(split_target(Some("192.168.1.0/24"), &nets(&["10.1.0.0/16"]), &tunnels), (String::new(), nets(&["192.168.1.0/24", "10.1.0.0/16"])));
        assert_eq!(split_target(Some("192.168.1.50"), &[], &tunnels), (String::new(), nets(&["192.168.1.50"])), "a single host");
        assert_eq!(split_target(Some("10.0.0.0/8"), &[], &tunnels), ("10.0.0.0/8".into(), vec![]), "a tunnel named like a network stays a tunnel");
        assert_eq!(split_target(Some("7"), &[], &tunnels), ("7".into(), vec![]), "an id");
        assert_eq!(split_target(Some("nas"), &[], &tunnels), ("nas".into(), vec![]), "an unknown word is a tunnel name (resolve says it is not one)");
        assert_eq!(split_target(None, &[], &tunnels), (String::new(), vec![]));
    }
    use serde_json::json;

    #[test]
    fn networks_are_read_and_aligned() {
        assert_eq!(parse_net("10.77.0.5/24").unwrap().to_string(), "10.77.0.0/24");
        assert_eq!(parse_net("192.168.1.9").unwrap().to_string(), "192.168.1.9/32");
        assert!(parse_net("10.0.0.0/33").is_err());
        assert!(parse_net("box").is_err());
        assert!(parse_net("10.77.0.0/24").unwrap().contains(Ipv4Addr::new(10, 77, 0, 200)));
        let nets = [parse_net("192.168.1.0/24").unwrap(), parse_net("10.77.0.0/24").unwrap()];
        let (keep, own) = split_own(&nets, &[parse_net("192.168.1.40/24").unwrap()]);
        assert_eq!((keep, own), (vec![nets[1]], vec![nets[0]]), "the computer's own LAN is left out");
        assert_eq!(swallows(&[parse_net("0.0.0.0/0").unwrap()], &[Ipv4Addr::new(203, 0, 113, 9)]).map(|(n, _)| n.to_string()), Some("0.0.0.0/0".into()));
        assert_eq!(swallows(&nets, &[Ipv4Addr::new(203, 0, 113, 9)]), None);
    }

    #[test]
    fn the_default_is_the_devices_own_lans() {
        let lan = json!([
            {"iface": "eth0", "ip": "192.168.1.23", "prefix": 24},
            {"iface": "lo", "ip": "127.0.0.1", "prefix": 8},
            {"iface": "big", "ip": "10.0.0.1", "prefix": 8},
            {"iface": "eth1", "ip": "10.77.0.5", "prefix": 24}
        ]);
        assert_eq!(default_nets(&lan).iter().map(Net::to_string).collect::<Vec<_>>(), ["10.77.0.0/24", "192.168.1.0/24"]);
        assert!(default_nets(&json!(null)).is_empty());
    }

    #[test]
    fn macs_are_recognised_from_the_facts() {
        assert!(device_is_mac(&json!({"kernel": "Darwin 24.1.0", "os": "macOS 15.1"})));
        assert!(device_is_mac(&json!({"os": "macOS 14"})));
        assert!(!device_is_mac(&json!({"kernel": "Linux 6.1", "os": "Debian GNU/Linux 12"})));
        assert!(!device_is_mac(&json!(null)));
    }

    #[test]
    fn domains_and_socks_requests() {
        assert_eq!(check_domain("Corp.LAN.").unwrap(), "corp.lan");
        assert!(check_domain(".lan").is_err() && check_domain("a b").is_err() && check_domain("../etc").is_err());
        let d = ["corp.lan".to_string()];
        assert!(in_domains("nas.corp.lan", &d) && in_domains("corp.lan", &d));
        assert!(!in_domains("evilcorp.lan", &d) && !in_domains("example.com", &d));
        assert_eq!(socks5_connect(Ipv4Addr::new(10, 77, 0, 10), 8000), [5, 1, 0, 1, 10, 77, 0, 10, 0x1f, 0x40]);
        assert_eq!(socks5_connect_name("nas", 80).unwrap(), [5, 1, 0, 3, 3, b'n', b'a', b's', 0, 80]);
        assert!(socks5_connect_name("", 80).is_none());
        assert_eq!(socks5_reply_rest([5, 0, 0, 1]), Ok(6));
        assert!(socks5_reply_rest([5, 4, 0, 1]).unwrap_err().contains("name"));
    }

    /// `dig nas.corp.lan A` 的查詢（id 0x1234，要遞迴）。/ The query `dig nas.corp.lan A` sends.
    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut m = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.') {
            m.push(l.len() as u8);
            m.extend_from_slice(l.as_bytes());
        }
        m.push(0);
        m.extend_from_slice(&qtype.to_be_bytes());
        m.extend_from_slice(&[0, 1]);
        m
    }

    #[test]
    fn names_under_the_domains_get_a_fake_address_and_keep_it() {
        let d = ["corp.lan".to_string()];
        let mut fake = FakeDns::default();
        let q = query("NAS.corp.lan", TYPE_A);
        assert_eq!(parse_query(&q).unwrap().name, "nas.corp.lan");
        let a = answer_query(&q, &d, &mut fake).unwrap();
        assert_eq!(&a[..2], &[0x12, 0x34]);
        assert_eq!(a[3] & 0x0f, 0, "NOERROR");
        assert_eq!(u16::from_be_bytes([a[6], a[7]]), 1, "one answer");
        let ip = Ipv4Addr::new(a[a.len() - 4], a[a.len() - 3], a[a.len() - 2], a[a.len() - 1]);
        assert!(FAKE_NET.contains(ip) && ip != FAKE_NET.addr);
        assert_eq!(fake.name_of(ip), Some("nas.corp.lan"));
        let again = answer_query(&query("nas.corp.lan", TYPE_A), &d, &mut fake).unwrap();
        assert_eq!(&again[again.len() - 4..], &ip.octets(), "the same name keeps its address");
        // AAAA：空的成功（不發 IPv6），其他名稱：拒絕。/ AAAA: an empty success; other names: refused.
        let aaaa = answer_query(&query("nas.corp.lan", 28), &d, &mut fake).unwrap();
        assert_eq!((aaaa[3] & 0x0f, u16::from_be_bytes([aaaa[6], aaaa[7]])), (0, 0));
        let other = answer_query(&query("example.com", TYPE_A), &d, &mut fake).unwrap();
        assert_eq!(other[3] & 0x0f, 5);
        assert!(parse_query(&[0u8; 5]).is_none());
    }

    #[test]
    fn a_dns_server_the_device_cannot_ask_gets_another_way() {
        let office = Ipv4Addr::new(10, 1, 100, 10);
        let public = Ipv4Addr::new(8, 8, 8, 8);
        let gone = DnsFail::Unreachable("connection refused".into());
        // 經路由器才到得了的私有 DNS、裝置連不到：它是這台電腦這邊的，留在原本的路上。
        // A private DNS server behind this computer's router that the device can't reach: it is this computer's, and stays on its own path.
        assert_eq!(dns_way(office, &gone, false, true, true), Some(DnsWay::Own));
        assert_eq!(dns_way(Ipv4Addr::new(100, 64, 0, 1), &gone, false, true, true), Some(DnsWay::Own), "carrier-grade NAT space is nobody else's either");
        // 使用者自己點名要導的網段裡的：那是裝置那邊的，不能留在這邊。/ Inside a network the user named: the device's side, never kept here.
        assert_eq!(dns_way(office, &gone, true, true, true), Some(DnsWay::ByDevice));
        // 沒有預設路由可留。/ No default route to keep it on.
        assert_eq!(dns_way(office, &gone, false, false, true), Some(DnsWay::ByDevice));
        // 連得上卻不回答：它在裝置那邊，只是不接 TCP 的查詢。/ It connects but never answers: it is on the device's side and takes no queries over TCP.
        assert_eq!(dns_way(office, &DnsFail::Silent, false, true, true), Some(DnsWay::ByDevice));
        // 公開的 DNS：不會改從這台電腦自己出去（那就繞過 VPN 了）。/ A public one never leaves from this computer instead (that would go around the VPN).
        assert_eq!(dns_way(public, &gone, false, true, true), Some(DnsWay::ByDevice));
        assert_eq!(dns_way(public, &gone, false, true, false), Some(DnsWay::Nothing), "names can't be handed to the device");
        assert_eq!(dns_way(public, &DnsFail::NotItsFault, false, true, true), None, "SSH being down says nothing about the server");
        assert!(!own_network_address(public) && !own_network_address(Ipv4Addr::new(100, 128, 0, 1)) && own_network_address(Ipv4Addr::new(169, 254, 1, 1)));

        let said = dns_note(office, &gone, DnsWay::Own, false);
        assert!(said.starts_with("DNS server 10.1.100.10 can't be asked through the device: connection refused. It belongs to this computer's own network") && said.contains("no longer go through the VPN"), "{said}");
        assert!(dns_note(public, &DnsFail::Silent, DnsWay::ByDevice, false).contains("gave no answer over TCP") && dns_note(public, &gone, DnsWay::ByDevice, false).contains("198.18.128.0/17"));
        assert!(dns_note(public, &gone, DnsWay::Nothing, true).contains("Mac") && !dns_note(public, &gone, DnsWay::Nothing, false).contains("Mac"));
    }

    #[test]
    fn any_name_can_be_left_to_the_device() {
        let mut fake = FakeDns::default();
        let a = answer_any(&query("example.com", TYPE_A), &mut fake).unwrap();
        assert_eq!((a[3] & 0x0f, u16::from_be_bytes([a[6], a[7]])), (0, 1));
        let ip = Ipv4Addr::new(a[a.len() - 4], a[a.len() - 3], a[a.len() - 2], a[a.len() - 1]);
        assert!(FAKE_NET.contains(ip));
        assert_eq!(fake.name_of(ip), Some("example.com"));
        // 其他類型（AAAA、HTTPS）：空的成功，客戶端就改問 A。/ Other types (AAAA, HTTPS): an empty success, so the client asks for A.
        for qtype in [28, 65] {
            let other = answer_any(&query("example.com", qtype), &mut fake).unwrap();
            assert_eq!((other[3] & 0x0f, u16::from_be_bytes([other[6], other[7]])), (0, 0));
        }
        assert!(answer_any(&[0u8; 5], &mut fake).is_none());
    }

    #[test]
    fn when_the_fake_addresses_run_out_the_one_unused_longest_is_reused() {
        let mut fake = FakeDns::default();
        let first = fake.ip_for("first.example").unwrap();
        let second = fake.ip_for("second.example").unwrap();
        let mut n = 2u32;
        while fake.next + 2 < (1 << (32 - FAKE_NET.prefix as u32)) {
            fake.ip_for(&format!("n{n}.example")).unwrap();
            n += 1;
        }
        // 第一個剛被連過，所以輪到第二個讓出來。/ The first was just connected to, so the second is the one to go.
        fake.touch(first);
        let reused = fake.ip_for("new.example").unwrap();
        assert_eq!(reused, second);
        assert_eq!(fake.name_of(second), Some("new.example"));
        assert_eq!(fake.name_of(first), Some("first.example"));
        assert_ne!(fake.ip_for("second.example").unwrap(), second, "the name that lost its address gets another");
        assert_eq!(fake.ip_for("first.example"), Some(first), "a name still there keeps its address");
    }

    #[test]
    fn windows_commands_and_what_they_print() {
        let nets = [parse_net("10.77.0.0/24").unwrap()];
        // 網卡用介面編號指。/ The adapter is named by its interface index.
        assert_eq!(route_commands(Os::Windows, "23", &nets), [["netsh", "interface", "ipv4", "add", "route", "prefix=10.77.0.0/24", "interface=23", "store=active", "nexthop=0.0.0.0"]]);
        assert_eq!(v6_routes(Os::Windows, "23")[0], ["netsh", "interface", "ipv6", "add", "route", "prefix=::/1", "interface=23", "store=active"]);
        // 兩條預設路由（有線 25、另一個 VPN 5 且沒有閘道）：取 metric 小的。/ Two default routes: the lower metric wins.
        let via = parse_default_route(Os::Windows, "25 192.168.0.1 12\r\n").unwrap();
        assert_eq!(via, DefaultRoute { gateway: Some(Ipv4Addr::new(192, 168, 0, 1)), dev: "12".into() });
        let ip = Ipv4Addr::new(203, 0, 113, 9);
        assert_eq!(bypass_add(Os::Windows, &via, ip), ["netsh", "interface", "ipv4", "add", "route", "prefix=203.0.113.9/32", "interface=12", "store=active", "nexthop=192.168.0.1"]);
        assert_eq!(bypass_del(Os::Windows, &via, ip), ["netsh", "interface", "ipv4", "delete", "route", "prefix=203.0.113.9/32", "interface=12", "store=active"]);
        let p2p = parse_default_route(Os::Windows, "25 192.168.0.1 12\r\n5 0.0.0.0 31\r\n").unwrap();
        assert_eq!(p2p, DefaultRoute { gateway: None, dev: "31".into() });
        assert_eq!(bypass_add(Os::Windows, &p2p, ip).last().unwrap(), "nexthop=0.0.0.0");
        assert_eq!(parse_default_route(Os::Windows, ""), None);
        assert_eq!(parse_default_route(Os::Windows, "Get-NetRoute : No MSFT_NetRoute objects found\r\n"), None);
        assert_eq!(default_route_command(Os::Windows)[0], "powershell");

        // `netstat -an`：狀態欄是系統語言（這裡是中文），UDP 與 IPv6 的行也在。/ `netstat -an`: the state column is in
        // the system language, and UDP / IPv6 lines are there too.
        let text = "\r\n使用中連線\r\n\r\n  協定   本機位址               外部位址               狀態\r\n  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING\r\n  TCP    0.0.0.0:3389           0.0.0.0:0              接聽中\r\n  TCP    192.168.0.211:3389     203.0.113.7:50544      ESTABLISHED\r\n  TCP    192.168.0.211:50112    198.51.100.4:443       ESTABLISHED\r\n  TCP    [::]:8080              [::]:0                 LISTENING\r\n  TCP    [fe80::1%12]:8080      [fe80::2%12]:51000     ESTABLISHED\r\n  UDP    0.0.0.0:500            *:*\r\n";
        let s = parse_sockets(Os::Windows, text);
        assert_eq!(s.listening, HashSet::from([135, 3389, 8080]));
        assert_eq!(s.connected, [(3389, Ipv4Addr::new(203, 0, 113, 7)), (50112, Ipv4Addr::new(198, 51, 100, 4))]);
        assert_eq!(s.callers(), [Ipv4Addr::new(203, 0, 113, 7)]);
        assert_eq!(sockets_command(Os::Windows), ["netstat", "-an"]);

        // 名稱規則：先清舊的，再一個網域一條；收工只拿掉自己的。/ Name rules: clear old ones, then one per domain; only ours are removed.
        let rules = windows_nrpt_add(&["corp.lan".to_string()]);
        assert_eq!(rules.len(), 2);
        assert!(rules[0].last().unwrap().contains("Remove-DnsClientNrptRule") && rules[0].last().unwrap().contains("'telepy vpn'"));
        assert!(rules[1].last().unwrap().starts_with("Add-DnsClientNrptRule -Namespace '.corp.lan' -NameServers '198.18.0.2' -Comment 'telepy vpn'"));
        assert_eq!(address_lines("192.168.0.1\r\n8.8.8.8\r\n192.168.0.1\r\n\r\nfe80::1\r\n"), [Ipv4Addr::new(192, 168, 0, 1), Ipv4Addr::new(8, 8, 8, 8)]);
    }

    #[test]
    fn vpn_lines_get_their_tone_and_stay_the_same_text() {
        let up = "VPN up on utun8: everything";
        assert_eq!(tones(up), [(Tone::Good, "VPN up"), (Tone::Plain, " on utun8: everything")]);
        let kept = up_line("kept", "the Telepy server (203.0.113.9) stays on your own network");
        assert_eq!(kept, "  kept     the Telepy server (203.0.113.9) stays on your own network");
        assert_eq!(tones(&kept), [(Tone::Dim, "  kept     "), (Tone::Plain, "the Telepy server (203.0.113.9) stays on your own network")]);
        assert_eq!(tones(&up_line("IPv6", "refused while it runs"))[0], (Tone::Dim, "  IPv6     "));
        assert_eq!(tones(&up_line("rest", REST_NOTE)), vec![(Tone::Dim, "  rest     "), (Tone::Plain, REST_NOTE)]);
        assert!(REST_NOTE.contains("--all"));
        assert_eq!(tones("  Press Ctrl-C to stop."), [(Tone::Dim, "  Press Ctrl-C to stop.")]);
        assert_eq!(tones("VPN down."), [(Tone::Dim, "VPN down.")]);
        assert_eq!(tones("  The SSH connection to the device is down; telepy is reconnecting.")[0].0, Tone::Warn);
        assert_eq!(tones("  The SSH connection is back.")[0].0, Tone::Good);
        assert_eq!(tones("  ping 10.0.0.9: ping (ICMP) doesn't go through the VPN without the device's carrier (--carrier); TCP does.")[0].0, Tone::Dim);
        assert_eq!(tones("  203.0.113.7 connected to this computer (port 22).")[0].0, Tone::Plain);
        // 拆開再接回去一字不差（沒有顏色的終端機看到的就是原文）。/ The pieces join back into the very same text (what a terminal without colour shows).
        for line in [up, kept.as_str(), "VPN down.", "  kept", "  carried", "anything else"] {
            assert_eq!(tones(line).iter().map(|(_, t)| *t).collect::<String>(), line);
        }
    }

    #[test]
    fn fingerprints_enrolled_on_this_mac() {
        assert_eq!(enrolled_fingerprints("User 501:\t0 biometric template(s)\nOperation performed successfully.\n"), 0);
        assert_eq!(enrolled_fingerprints("User 501:\t2 biometric template(s)\nOperation performed successfully.\n"), 2);
        assert_eq!(enrolled_fingerprints("bioutil: command not found\n"), 0);
    }

    #[test]
    fn touch_id_for_sudo_is_read_from_its_files() {
        assert!(pam_reads_local("# sudo: auth account password session\nauth       include        sudo_local\nauth       sufficient     pam_smartcard.so\n"));
        assert!(!pam_reads_local("# sudo: auth account password session\nauth       sufficient     pam_smartcard.so\n"));
        assert!(!pam_tid_on("# sudo_local: local config file which survives system update\n#auth       sufficient     pam_tid.so\n"));
        assert!(pam_tid_on("auth       sufficient     pam_tid.so\n"));
        assert!(pam_tid_on(&format!("# comment\n{}\n", pam_tid_line())));
        assert!(pam_tid_line().contains(PAM_MARK));
        assert!(windows_nrpt_remove_all().last().unwrap().contains("'telepy vpn'"));
    }

    #[test]
    fn what_a_system_shouts_on_every_interface_is_dropped_quietly() {
        let udp = |dst: Ipv4Addr, port: u16| udp_packet(SocketAddrV4::new(TUN_ADDR, 5353), SocketAddrV4::new(dst, port), b"x");
        assert_eq!(classify(&udp(Ipv4Addr::new(224, 0, 0, 251), 5353)), Inbound::Drop);
        assert_eq!(classify(&udp(Ipv4Addr::new(239, 255, 255, 250), 1900)), Inbound::Drop);
        assert_eq!(classify(&udp(Ipv4Addr::BROADCAST, 67)), Inbound::Drop);
        assert_eq!(classify(&udp(TUN_BROADCAST, 137)), Inbound::Drop);
        // 實機（Windows）看到的：Steam 對 198.18.0.0:27036 喊。/ Seen on a real Windows PC: Steam shouting at 198.18.0.0:27036.
        assert_eq!(classify(&udp(TUN_NETWORK, 27036)), Inbound::Drop);
        // IGMP（協定 2）到群播位址。/ IGMP (protocol 2) to a multicast address.
        let igmp = [&ipv4_header(TUN_ADDR, Ipv4Addr::new(224, 0, 0, 22), 2, 8)[..], &[0u8; 8][..]].concat();
        assert_eq!(classify(&igmp), Inbound::Drop);
        assert!(matches!(classify(&udp(Ipv4Addr::new(10, 77, 0, 9), 9999)), Inbound::Udp(_)));
    }

    #[test]
    fn the_helper_and_the_commands() {
        let nets = [parse_net("10.77.0.0/24").unwrap()];
        let h = Helper { socks_port: 41234, nets: nets.to_vec(), dns_domains: vec!["corp.lan".into()], dns_server: Some(Ipv4Addr::new(10, 77, 0, 1)), agent: None, sshd_names: true, owner: 77, ..Default::default() };
        assert_eq!(helper_argv(&h), ["_vpn", "--socks", "127.0.0.1:41234", "--owner", "77", "--dns-server", "10.77.0.1", "--net", "10.77.0.0/24", "--dns-domain", "corp.lan"]);
        let h = Helper { agent: Some((41300, "/tmp/t".into())), sshd_names: false, dns_server: None, ..h };
        assert_eq!(helper_argv(&h)[5..9], ["--agent", "127.0.0.1:41300", "--agent-token", "/tmp/t"]);
        assert!(helper_argv(&h).contains(&"--no-sshd-names".to_string()));
        assert_eq!(route_commands(Os::Linux, "tun0", &nets), [["ip", "route", "replace", "10.77.0.0/24", "dev", "tun0"]]);
        assert_eq!(route_commands(Os::Macos, "utun7", &nets), [["route", "-q", "-n", "add", "-net", "10.77.0.0/24", "-interface", "utun7"]]);
        assert!(macos_resolver("corp.lan").1.contains("nameserver 198.18.0.2"));
    }

    #[test]
    fn leftovers_round_trip_and_refuse_what_is_not_ours() {
        let l = Leftovers {
            via: Some(DefaultRoute { gateway: Some(Ipv4Addr::new(192, 168, 1, 1)), dev: "en0".into() }),
            ips: vec![Ipv4Addr::new(203, 0, 113, 9), Ipv4Addr::new(198, 51, 100, 7)],
            files: vec!["/etc/resolver/corp.lan".into()],
            nrpt: vec!["corp.lan".into()],
        };
        assert_eq!(Leftovers::parse(&l.to_text()), l);
        let p2p = Leftovers { via: Some(DefaultRoute { gateway: None, dev: "utun4".into() }), ..Default::default() };
        assert_eq!(Leftovers::parse(&p2p.to_text()), p2p);
        assert!(Leftovers::default().is_empty());
        // 檔案只收 /etc/resolver/ 底下的；名稱與網卡不能帶別的字。/ Files only under /etc/resolver/; names and interfaces no other characters.
        let bad = Leftovers::parse("file /etc/passwd\nfile /etc/resolver/../passwd\nfile /etc/resolver/a b\nnrpt x';rm\nvia 1.2.3.4 en0;x\nip nope\nip 1.2.3.4 5\n");
        assert!(bad.is_empty() && bad.via.is_none(), "{bad:?}");
        assert_eq!(leftovers_pid("4242.state"), Some(4242));
        assert_eq!(leftovers_pid("4242.tmp"), None);
        assert_eq!(leftovers_pid("x.state"), None);
    }

    #[test]
    fn who_listens_on_the_socks_port() {
        assert_eq!(socks_owner_command(Os::Macos, 41234).unwrap(), ["/usr/sbin/lsof", "-nP", "-iTCP@127.0.0.1:41234", "-sTCP:LISTEN", "-Fpc"]);
        assert!(socks_owner_command(Os::Windows, 41234).unwrap().last().unwrap().contains("-LocalPort 41234 -State Listen"));
        assert_eq!(socks_owner_command(Os::Linux, 41234), None);
        assert_eq!(parse_socks_owner(Os::Macos, "p8812\ncssh\n"), Some((8812, "ssh".into())));
        assert_eq!(parse_socks_owner(Os::Macos, ""), None);
        assert_eq!(parse_socks_owner(Os::Windows, "8812 ssh\r\n"), Some((8812, "ssh".into())));
        assert_eq!(parse_socks_owner(Os::Windows, ""), None);
        assert_eq!(linux_resolved_commands("tun0", &["corp.lan".into()])[1], ["resolvectl", "domain", "tun0", "~corp.lan"]);
        assert_eq!((reconnect_delay(0), reconnect_delay(3), reconnect_delay(20)), (1, 8, 30));
    }

    /// 從筆電 10.0.0.2:40000 到 10.77.0.10:9999 的 SYN。/ A SYN from 10.0.0.2:40000 to 10.77.0.10:9999.
    #[test]
    fn everything_becomes_two_halves_and_the_server_keeps_its_own_path() {
        let nets = [EVERYTHING, parse_net("10.77.0.0/24").unwrap()];
        assert_eq!(routed_nets(&nets).iter().map(Net::to_string).collect::<Vec<_>>(), ["0.0.0.0/1", "10.77.0.0/24", "128.0.0.0/1"]);
        assert_eq!(routed_nets(&[parse_net("10.77.0.0/24").unwrap()]).len(), 1);
        // macOS：route -n get default
        let mac = "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.168.1.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING,GLOBAL>\n";
        let via = parse_default_route(Os::Macos, mac).unwrap();
        assert_eq!(via, DefaultRoute { gateway: Some(Ipv4Addr::new(192, 168, 1, 1)), dev: "en0".into() });
        let ip = Ipv4Addr::new(203, 0, 113, 9);
        assert_eq!(bypass_add(Os::Macos, &via, ip), ["route", "-q", "-n", "add", "-host", "203.0.113.9", "192.168.1.1"]);
        assert_eq!(bypass_del(Os::Macos, &via, ip), ["route", "-q", "-n", "delete", "-host", "203.0.113.9"]);
        // 另一個 VPN 當預設路由：沒有閘道位址，只有網卡。/ Another VPN as the default route: an interface, no gateway address.
        let p2p = parse_default_route(Os::Macos, "    gateway: link#24\n  interface: utun4\n").unwrap();
        assert_eq!(bypass_add(Os::Macos, &p2p, ip), ["route", "-q", "-n", "add", "-host", "203.0.113.9", "-interface", "utun4"]);
        assert_eq!(parse_default_route(Os::Macos, "route: writing to routing socket: not in table\n"), None);
        // Linux：第一條（metric 最小）。/ Linux: the first line (lowest metric).
        let linux = "default via 10.0.0.1 dev eth0 proto dhcp src 10.0.0.5 metric 100\ndefault via 10.9.0.1 dev wlan0 metric 600\n";
        let via = parse_default_route(Os::Linux, linux).unwrap();
        assert_eq!(bypass_add(Os::Linux, &via, ip), ["ip", "route", "replace", "203.0.113.9/32", "via", "10.0.0.1", "dev", "eth0"]);
        assert_eq!(bypass_add(Os::Linux, &parse_default_route(Os::Linux, "default dev ppp0 scope link\n").unwrap(), ip), ["ip", "route", "replace", "203.0.113.9/32", "dev", "ppp0"]);
        assert_eq!(bypass_del(Os::Linux, &via, ip), ["ip", "route", "del", "203.0.113.9/32"]);
        assert_eq!(v6_routes(Os::Macos, "utun7")[0], ["route", "-q", "-n", "add", "-inet6", "-net", "::/1", "-interface", "utun7"]);
        assert_eq!(v6_routes(Os::Linux, "tun0")[1], ["ip", "-6", "route", "replace", "8000::/1", "dev", "tun0"]);
        let h = Helper { bypass: vec!["telepy.example.com".into()], block_v6: true, sshd_names: true, ..Default::default() };
        let argv = helper_argv(&h);
        assert!(argv.windows(2).any(|w| w == ["--bypass", "telepy.example.com"]) && argv.contains(&"--block-v6".to_string()), "{argv:?}");
    }

    #[test]
    fn the_hosts_telepy_dials_and_this_computers_name_servers_are_read() {
        let config = "Host telepy-example-2222\n    HostName ssh.example.com\n    Port 2222\n    ProxyCommand telepy _carrier --url wss://telepy.example.com/ws/gateway/\nHost box\n    hostname localhost\n    Port 1024\nHost other\n  HostName ssh.example.com\n";
        assert_eq!(config_hostnames(config), ["ssh.example.com"]);
        // 裝置那一段的 HostName 是通道別名（經伺服器跳過去），不是要查 DNS 的名稱。/ A device stanza's HostName is the tunnel's alias (reached through the server), not a DNS name.
        let hop = "Host telepy-x\n    HostName ssh.example.com\nHost hd-dev\n    HostName hd-dev\n    ProxyCommand ssh -F /x/hd-dev.conf -W %h:%p telepy-x\nHost lan\n    HostName 10.0.0.9\n    ProxyJump hd-dev\n";
        assert_eq!(config_hostnames(hop), ["ssh.example.com"]);
        assert_eq!(resolv_nameservers("# made by the system\nnameserver 192.168.1.1\nnameserver fe80::1%en0\nsearch lan\nnameserver 1.1.1.1\n"), [Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(1, 1, 1, 1)]);
    }

    #[test]
    fn answers_to_someone_who_connected_to_this_computer_are_recognised() {
        fn seg(src: &str, dst: &str, flags: u8) -> Vec<u8> {
            let (src, dst): (SocketAddrV4, SocketAddrV4) = (src.parse().unwrap(), dst.parse().unwrap());
            let mut p = vec![0x45, 0, 0, 40, 0, 0, 0, 0, 64, PROTO_TCP, 0, 0];
            p.extend(src.ip().octets());
            p.extend(dst.ip().octets());
            p.extend(src.port().to_be_bytes());
            p.extend(dst.port().to_be_bytes());
            p.extend([0u8; 8]);
            p.extend([0x50, flags, 0, 0, 0, 0, 0, 0]);
            p
        }
        let listening: HashSet<u16> = [56767, 443].into();
        let caller = Ipv4Addr::new(52, 199, 214, 132);
        let check = |src: &str, dst: &str, flags: u8, known: bool| answers_a_caller(&tcp_segment(&seg(src, dst, flags)).unwrap(), known, &listening);
        // SYN+ACK：只有被連的一方會送，不必認得埠。/ A SYN+ACK is only sent by the called side; the port needn't be known.
        assert_eq!(check("192.168.0.205:9000", "52.199.214.132:21439", 0x12, false), Some(caller));
        // VPN 起來之前就連著的通道：來源是在聽的埠、堆疊不認得。/ A tunnel from before the VPN: from a listening port, unknown to the stack.
        assert_eq!(check("192.168.0.205:56767", "52.199.214.132:21439", 0x10, false), Some(caller));
        assert_eq!(check("192.168.0.205:56767", "52.199.214.132:21439", 0x18, false), Some(caller));
        // 這台電腦自己連出去的：新的 SYN、堆疊在轉的連線、剛結束的連線的尾巴，都照舊。
        // What this computer dials itself — a new SYN, a connection the stack relays, the tail of a finished one — is untouched.
        assert_eq!(check("192.168.0.205:50123", "1.1.1.1:443", 0x02, false), None);
        assert_eq!(check("192.168.0.205:50123", "1.1.1.1:443", 0x10, true), None);
        assert_eq!(check("192.168.0.205:50123", "1.1.1.1:443", 0x11, false), None);
        assert_eq!(check("192.168.0.205:443", "1.1.1.1:443", 0x10, true), None, "a flow the stack relays stays with the stack");
        // 假位址、loopback 不加路由。/ No exception for the fake range or loopback.
        assert_eq!(check("192.168.0.205:56767", "198.18.130.7:4000", 0x12, false), None);
        assert_eq!(check("192.168.0.205:56767", "127.0.0.1:4000", 0x12, false), None);
        assert_eq!(tcp_segment(&[0x45, 0, 0, 20]), None);
    }

    #[test]
    fn this_computers_listening_ports_and_callers_are_read_from_its_socket_table() {
        // 取自真的 `netstat -anp tcp`（macOS，Telepy 伺服器那台）。/ From a real `netstat -anp tcp` on the Mac that hosts Telepy.
        let mac = "Active Internet connections (including servers)\nProto Recv-Q Send-Q  Local Address          Foreign Address        (state)    \ntcp4       0      0  192.168.0.205.56767    52.199.214.132.21439   ESTABLISHED\ntcp4       0      0  192.168.0.205.56767    52.199.214.132.2575    ESTABLISHED\ntcp4       0      0  192.168.0.205.61022    17.57.145.5.5223       ESTABLISHED\ntcp4       0      0  127.0.0.1.56767        127.0.0.1.60211        ESTABLISHED\ntcp46      0      0  *.56767                *.*                    LISTEN     \ntcp4       0      0  127.0.0.1.51982        *.*                    LISTEN     \ntcp6       0      0  fe80::1%lo0.8021       *.*                    LISTEN     \ntcp6       0      0  2001:db8::5.56767      2001:db8::9.40000      ESTABLISHED\n";
        let s = parse_sockets(Os::Macos, mac);
        assert_eq!(s.listening, [56767, 51982, 8021].into());
        // 連進來的人只算一次；自己連出去的（5223）、loopback、IPv6 不算。/ A caller counts once; what this computer dialled (5223), loopback and IPv6 don't.
        assert_eq!(s.callers(), [Ipv4Addr::new(52, 199, 214, 132)]);
        assert!(s.peers().contains(&Ipv4Addr::new(17, 57, 145, 5)));
        let linux = "LISTEN 0      128          0.0.0.0:22         0.0.0.0:*          \nLISTEN 0      4096               *:8080             *:*          \nLISTEN 0      128             [::]:22            [::]:*          \nESTAB  0      0         172.30.0.2:22      172.31.0.9:51514       \nESTAB  0      0      [::ffff:172.30.0.2]:8080  [::ffff:203.0.113.7]:40112 \nESTAB  0      0         172.30.0.2:40022   172.30.0.3:24951       \nSYN-RECV 0    0         172.30.0.2:22      198.51.100.4:1234      \n";
        let s = parse_sockets(Os::Linux, linux);
        assert_eq!(s.listening, [22, 8080].into());
        assert_eq!(s.callers(), [Ipv4Addr::new(172, 31, 0, 9), Ipv4Addr::new(203, 0, 113, 7), Ipv4Addr::new(198, 51, 100, 4)]);
        assert_eq!(sockets_command(Os::Linux), ["ss", "-Htan"]);
        // 例外路由：還連著的留著；走了的留滿時間才收。/ An exception stays while its caller is connected, and for the keep time after it left.
        let (min, a, b, c) = (std::time::Duration::from_secs(60), Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(2, 2, 2, 2), Ipv4Addr::new(3, 3, 3, 3));
        assert_eq!(callers_gone(&[(a, min * 11), (b, min * 11), (c, min * 2)], &[a].into(), min * 10), [b]);
        assert_eq!(parse_sockets(Os::Linux, "garbage\n\n"), Sockets::default());
    }

    #[test]
    fn a_network_this_computer_is_on_too_is_reached_host_by_host() {
        let ip = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let left_out = [parse_net("192.168.1.0/24").unwrap()];
        let hosts = [ip("192.168.1.20"), ip("192.168.1.1"), ip("10.0.0.5"), ip("192.168.1.20"), ip("192.168.1.40"), ip("192.168.1.77")];
        // 這邊的閘道是 .1、自己是 .40：那兩個位址在這邊另有其人。/ Here .1 is the gateway and .40 is this computer.
        let (keep, skipped) = host_routes(&hosts, &left_out, &[ip("192.168.1.1"), ip("192.168.1.40")]);
        assert_eq!(keep.iter().map(Net::to_string).collect::<Vec<_>>(), ["192.168.1.20/32", "192.168.1.77/32"], "hosts outside the left-out network aren't touched");
        assert_eq!(skipped, [ip("192.168.1.1"), ip("192.168.1.40")]);
        let many: Vec<Ipv4Addr> = (1..=200u8).map(|n| Ipv4Addr::new(192, 168, 1, n)).collect();
        assert_eq!(host_routes(&many, &left_out, &[]).0.len(), MAX_HOST_ROUTES);
    }

    fn v6_packet(next: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x60, 0, 0, 0, 0, 0, next, 64];
        p[4..6].copy_from_slice(&(payload.len() as u16).to_be_bytes());
        p.extend_from_slice(&"2001:db8::10".parse::<Ipv6Addr>().unwrap().octets());
        p.extend_from_slice(&"2606:4700::6810:1".parse::<Ipv6Addr>().unwrap().octets());
        p.extend_from_slice(payload);
        p
    }

    /// 校驗和連同虛擬標頭算回來要是 0。/ The checksum over the pseudo header and the segment must come out as zero.
    fn v6_sum_ok(p: &[u8]) -> bool {
        let len = p.len() - 40;
        let pseudo = [&p[8..24], &p[24..40], &(len as u32).to_be_bytes()[..], &[0, 0, 0, p[6]][..]].concat();
        checksum(&[&pseudo, &p[40..]]) == 0
    }

    #[test]
    fn ipv6_is_refused_at_once_so_programs_fall_back_to_ipv4() {
        // TCP SYN（seq 1000）→ RST+ACK，ack = 1001，位址與 port 對調。/ A TCP SYN gets RST+ACK with ack = seq + 1, addresses and ports swapped.
        let mut syn = [0u8; 20];
        syn[0..2].copy_from_slice(&50000u16.to_be_bytes());
        syn[2..4].copy_from_slice(&443u16.to_be_bytes());
        syn[4..8].copy_from_slice(&1000u32.to_be_bytes());
        syn[12] = 5 << 4;
        syn[13] = 0x02;
        let q = v6_packet(PROTO_TCP, &syn);
        let r = reject_v6(&q).unwrap();
        assert_eq!((r.len(), r[6]), (60, PROTO_TCP));
        assert_eq!((&r[8..24], &r[24..40]), (&q[24..40], &q[8..24]));
        assert_eq!((u16::from_be_bytes([r[40], r[41]]), u16::from_be_bytes([r[42], r[43]])), (443, 50000));
        assert_eq!((r[53], u32::from_be_bytes([r[48], r[49], r[50], r[51]])), (0x14, 1001));
        assert!(v6_sum_ok(&r));
        // RST 不回 RST。/ A RST is never answered.
        syn[13] = 0x04;
        assert_eq!(reject_v6(&v6_packet(PROTO_TCP, &syn)), None);
        // UDP（QUIC）→ ICMPv6 type 1 code 1，帶著原封包。/ UDP (QUIC) gets ICMPv6 type 1 code 1 quoting the packet.
        let q = v6_packet(PROTO_UDP, &[0xc3, 0x50, 0x01, 0xbb, 0, 12, 0, 0, 1, 2, 3, 4]);
        let r = reject_v6(&q).unwrap();
        assert_eq!((r[6], r[40], r[41]), (58, 1, 1));
        assert_eq!(&r[24..40], &q[8..24], "back to the sender");
        assert_eq!(&r[48..], &q[..]);
        assert!(v6_sum_ok(&r));
        // ICMPv6、多點傳送、IPv4 都不回。/ ICMPv6, multicast and IPv4 get no answer.
        assert_eq!(reject_v6(&v6_packet(58, &[128, 0, 0, 0, 0, 0, 0, 0])), None);
        let mut mdns = v6_packet(PROTO_UDP, &[0; 8]);
        mdns[24] = 0xff;
        assert_eq!(reject_v6(&mdns), None);
        assert_eq!(reject_v6(&syn_packet(0x02)), None);
    }

    fn syn_packet(flags: u8) -> Vec<u8> {
        let mut t = [0u8; 20];
        t[0..2].copy_from_slice(&40000u16.to_be_bytes());
        t[2..4].copy_from_slice(&9999u16.to_be_bytes());
        t[4..8].copy_from_slice(&1000u32.to_be_bytes());
        t[12] = 5 << 4;
        t[13] = flags;
        [&ipv4_header(Ipv4Addr::new(10, 0, 0, 2), Ipv4Addr::new(10, 77, 0, 10), PROTO_TCP, 20)[..], &t[..]].concat()
    }

    #[test]
    fn new_connections_are_told_apart_and_refused_with_a_valid_rst() {
        let p = syn_packet(0x02);
        let Inbound::Connect(syn) = classify(&p) else { panic!("a SYN is a new connection") };
        assert_eq!((syn.src.to_string(), syn.dst.to_string(), syn.seq), ("10.0.0.2:40000".into(), "10.77.0.10:9999".into(), 1000));
        assert_eq!(classify(&syn_packet(0x12)), Inbound::Pass, "SYN+ACK isn't new");
        assert_eq!(classify(&syn_packet(0x10)), Inbound::Pass);
        let r = rst_for(&syn);
        let ip = parse_ipv4(&r).unwrap();
        assert_eq!((ip.src, ip.dst, ip.proto), (Ipv4Addr::new(10, 77, 0, 10), Ipv4Addr::new(10, 0, 0, 2), PROTO_TCP));
        assert_eq!(checksum(&[&r[..20]]), 0, "IP header checksum");
        let pseudo = [&r[12..20], &[0, PROTO_TCP, 0, 20][..]].concat();
        assert_eq!(checksum(&[&pseudo, &r[20..]]), 0, "TCP checksum");
        assert_eq!((u16::from_be_bytes([r[20], r[21]]), u16::from_be_bytes([r[22], r[23]])), (9999, 40000));
        assert_eq!(u32::from_be_bytes([r[28], r[29], r[30], r[31]]), 1001, "acknowledges the SYN");
        assert_eq!(r[33], 0x14, "RST + ACK");
    }

    #[test]
    fn pings_and_udp_are_read_and_answered() {
        let mut echo = vec![8u8, 0, 0, 0, 0x12, 0x34, 0, 1, b'h', b'i'];
        let c = checksum(&[&echo]);
        echo[2..4].copy_from_slice(&c.to_be_bytes());
        let ping = [&ipv4_header(Ipv4Addr::new(10, 0, 0, 2), Ipv4Addr::new(10, 77, 0, 10), PROTO_ICMP, echo.len())[..], &echo[..]].concat();
        let Inbound::Ping(e) = classify(&ping) else { panic!("an echo request is a ping") };
        assert_eq!((e.ident, e.seq, e.data.as_slice()), (0x1234, 1, &b"hi"[..]));
        let r = echo_reply(&e);
        let ip = parse_ipv4(&r).unwrap();
        assert_eq!((ip.src, ip.dst, r[20]), (Ipv4Addr::new(10, 77, 0, 10), Ipv4Addr::new(10, 0, 0, 2), 0), "a reply from the pinged host");
        assert_eq!((checksum(&[&r[..20]]), checksum(&[&r[20..]])), (0, 0));
        assert_eq!(&r[24..], &echo[4..], "same id, seq and data");
        // 不支援時：ICMP 禁止，附原封包。/ Without support: ICMP prohibited quoting the original.
        let m = icmp_prohibited(&ping, DNS_ADDR).unwrap();
        assert_eq!((m[20], m[21]), (3, 13));
        assert_eq!((checksum(&[&m[..20]]), checksum(&[&m[20..]])), (0, 0));
        assert_eq!(&m[28..], &ping[..28], "quotes the header and first 8 bytes");
        assert!(icmp_prohibited(&m, DNS_ADDR).is_none(), "no ICMP error for an ICMP error");

        let from = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 40000);
        let lan = |port: u16| SocketAddrV4::new(Ipv4Addr::new(10, 77, 0, 1), port);
        let ntp = udp_packet(from, lan(123), b"time?");
        assert_eq!(classify(&ntp), Inbound::Udp(Datagram { src: from, dst: lan(123), data: b"time?".to_vec() }));
        let pseudo = [&ntp[12..20], &[0, PROTO_UDP, 0, 13][..]].concat();
        assert_eq!(checksum(&[&pseudo, &ntp[20..]]), 0, "UDP checksum");
        assert!(matches!(classify(&udp_packet(from, lan(53), b"q")), Inbound::Udp(d) if d.dst.port() == 53));
        assert_eq!(classify(&udp_packet(from, SocketAddrV4::new(DNS_ADDR, 53), b"q")), Inbound::Pass, "DNS asked here");
        assert_eq!(classify(&[0x60, 0, 0, 0]), Inbound::Drop, "IPv6 isn't routed here");
        assert_eq!(dns_tcp_frame(&[1, 2, 3]), [0, 3, 1, 2, 3]);
    }

    #[test]
    fn ssh_lines_about_refused_forwards_are_folded() {
        assert_eq!(ssh_stderr_line("channel 2: open failed: connect failed: Connection refused"), SshLine::Drop);
        assert_eq!(ssh_stderr_line("channel 3: open failed: administratively prohibited: open failed"), SshLine::NoForwarding);
        assert_eq!(ssh_stderr_line("Permission denied (publickey)."), SshLine::Keep);
    }

    #[test]
    fn a_checksum_written_as_ffff_reaches_the_stack_as_zero() {
        // 一個 TCP 封包，資料湊到整段加起來讓檢查碼欄位剛好是「零」。/ A TCP packet whose payload makes the checksum field come out as zero.
        let (from, to) = (SocketAddrV4::new(Ipv4Addr::new(198, 18, 0, 1), 40000), SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 9), 443));
        let mut p = vec![0x45, 0, 0, 44, 0, 1, 0x40, 0, 64, PROTO_TCP, 0, 0];
        p.extend_from_slice(&from.ip().octets());
        p.extend_from_slice(&to.ip().octets());
        let ip_sum = checksum(&[&p[..20]]);
        p[10..12].copy_from_slice(&ip_sum.to_be_bytes());
        let mut tcp = vec![0u8; 24];
        tcp[0..2].copy_from_slice(&from.port().to_be_bytes());
        tcp[2..4].copy_from_slice(&to.port().to_be_bytes());
        tcp[12] = 0x50;
        tcp[13] = 0x18;
        let pseudo = |tcp: &[u8]| [&from.ip().octets()[..], &to.ip().octets()[..], &[0, PROTO_TCP][..], &(tcp.len() as u16).to_be_bytes()[..]].concat();
        // 最後兩個位元組補上「還差多少」，整段的和就是 0xFFFF，檢查碼欄位該填 0。/ The last two bytes take what is missing, so the sum is 0xFFFF and the field is 0.
        let missing = checksum(&[&pseudo(&tcp), &tcp]);
        tcp[22..24].copy_from_slice(&missing.to_be_bytes());
        assert_eq!(checksum(&[&pseudo(&tcp), &tcp]), 0, "the field is zero and the packet verifies");
        // Linux 的另一種寫法：同一個封包，欄位寫 0xFFFF——照樣驗得過。/ Linux's other spelling: the same packet with 0xFFFF in the field still verifies.
        tcp[16..18].copy_from_slice(&[0xff, 0xff]);
        assert_eq!(checksum(&[&pseudo(&tcp), &tcp]), 0, "0xFFFF verifies too");
        p.extend_from_slice(&tcp);
        let before = p.clone();
        plain_zero_checksums(&mut p);
        assert_eq!(p[36..38], [0, 0], "rewritten to the form a recomputation gives");
        assert_eq!(checksum(&[&pseudo(&p[20..]), &p[20..]]), 0, "and it still verifies");
        assert_eq!((&p[..36], &p[38..]), (&before[..36], &before[38..]), "nothing else changed");
        // 其他值不動；IPv4 標頭的 0xFFFF 也改；不是 TCP 的不看那個位置；太短的不碰。
        // Any other value is left alone; the IPv4 header's 0xFFFF is rewritten too; a non-TCP packet's bytes there are not looked at; a short one is untouched.
        let mut other = before.clone();
        other[36..38].copy_from_slice(&[0x12, 0x34]);
        plain_zero_checksums(&mut other);
        assert_eq!(other[36..38], [0x12, 0x34]);
        let mut header = before.clone();
        header[10..12].copy_from_slice(&[0xff, 0xff]);
        plain_zero_checksums(&mut header);
        assert_eq!(header[10..12], [0, 0]);
        let mut udp = before.clone();
        udp[9] = 17;
        plain_zero_checksums(&mut udp);
        assert_eq!(udp[36..38], [0xff, 0xff], "UDP: 0xFFFF there means something else");
        let mut short = before[..30].to_vec();
        plain_zero_checksums(&mut short);
        assert_eq!(short, before[..30]);
        plain_zero_checksums(&mut []);
    }

    #[test]
    fn the_post_quantum_warning_becomes_one_line_of_ours() {
        // OpenSSH 10.3 印的原文（三行）。/ What OpenSSH 10.3 prints (three lines).
        let said = [
            "** WARNING: connection is not using a post-quantum key exchange algorithm.",
            "** This session may be vulnerable to \"store now, decrypt later\" attacks.",
            "** The server may need to be upgraded. See https://openssh.com/pq.html",
        ];
        assert_eq!(said.map(ssh_stderr_line), [SshLine::NoPostQuantum, SshLine::Drop, SshLine::Drop]);
        assert_eq!(ssh_stderr_line("** WARNING: something else entirely"), SshLine::Keep, "other warnings stay");
        assert!(NO_POST_QUANTUM_NOTE.contains("the device's own SSH server") && NO_POST_QUANTUM_NOTE.contains("OpenSSH 9.0"));
    }

    #[test]
    fn ssh_out_of_file_descriptors_is_recognised() {
        assert_eq!(ssh_stderr_line("accept: Too many open files"), SshLine::TooManyOpen);
        assert_eq!(ssh_stderr_line("channel 5: open failed: connect failed: Too many open files"), SshLine::DeviceFull, "the device's sshd said it, not this computer's ssh");
        assert_eq!(ssh_stderr_line("channel 5: open failed: connect failed: Connection refused"), SshLine::Drop);
    }

    #[test]
    fn the_vpn_carries_as_many_connections_as_ssh_can_hold() {
        assert_eq!(max_connections(Os::Windows, None, true), (230, Ceiling::WindowsSsh));
        assert_eq!(max_connections(Os::Windows, Some(1 << 20), true), (230, Ceiling::WindowsSsh), "ssh on Windows has a fixed table");
        assert_eq!(max_connections(Os::Macos, Some(256), true), (192, Ceiling::OpenFiles), "an unraised Mac default");
        assert_eq!(max_connections(Os::Macos, Some(10240), true), (4096, Ceiling::BuiltIn));
        assert_eq!(max_connections(Os::Linux, Some(1024), true), (960, Ceiling::OpenFiles));
        assert_eq!(max_connections(Os::Linux, Some(20), true), (64, Ceiling::OpenFiles), "never so low that nothing works");
        assert_eq!(max_connections(Os::Linux, None, true), (4096, Ceiling::BuiltIn));
        assert!(full_note(Ceiling::WindowsSsh, 230).starts_with("230 connections at once") && full_note(Ceiling::WindowsSsh, 230).contains("ssh on Windows"));
        assert!(full_note(Ceiling::OpenFiles, 960).contains("limit on open files"));
        assert!(full_note(Ceiling::BuiltIn, 4096).contains("its own limit"));
    }

    #[test]
    fn ssh_s_limit_only_counts_when_ssh_is_what_carries_the_vpn() {
        // 經裝置代理（`--over proxy`）：在聽的是 telepy 自己。/ Through the device proxy (`--over proxy`) telepy itself listens.
        assert_eq!(max_connections(Os::Windows, None, false), (4096, Ceiling::BuiltIn));
        assert_eq!(max_connections(Os::Linux, Some(1024), false), (960, Ceiling::OpenFiles), "elsewhere the limit never was ssh's");
        assert!(socks_is_ssh(Some("ssh")) && socks_is_ssh(Some("SSH.exe")) && socks_is_ssh(Some("ssh.exe")));
        assert!(!socks_is_ssh(Some("telepy")) && !socks_is_ssh(Some("telepy.exe")));
        assert!(socks_is_ssh(None), "unknown: the lower limit is the careful one");
        assert_eq!(parse_socks_owner(Os::Windows, "4242 telepy\r\n").map(|(_, name)| socks_is_ssh(Some(&name))), Some(false));
    }

    #[test]
    fn ssh_is_started_again_only_after_it_stayed_full() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let mut spell = FullSpell::default();
        assert!(!spell.restart_due(at(0)), "it never said so");
        // 每秒一行，連續 30 秒。/ A line a second for 30 seconds on end.
        for s in 0..=29 {
            spell.said(at(s));
            assert!(!spell.restart_due(at(s)), "not yet at {s} s");
        }
        spell.said(at(30));
        assert!(spell.restart_due(at(30)));
        assert!(spell.restart_due(at(34)), "still within the gap");
        assert!(!spell.restart_due(at(36)), "it went quiet: it recovered by itself");
        // 中間好了一陣子：重新算。/ It recovered for a while: the count starts over.
        let mut spell = FullSpell::default();
        for s in 0..=20 {
            spell.said(at(s));
        }
        for s in 40..=60 {
            spell.said(at(s));
            assert!(!spell.restart_due(at(s)), "20 s, a pause, then {} s: never 30 on end", s - 40);
        }
        spell.said(at(70));
        assert!(!spell.restart_due(at(70)), "a 10 s pause starts over too");
        spell.clear();
        assert!(!spell.restart_due(at(70)));
    }

    #[test]
    fn a_full_vpn_lets_go_of_a_connection_that_is_ending_never_an_open_one() {
        // (連線, 一頭講完了, 最後有動靜) / (connection, one side finished, last moved)
        assert_eq!(quietest_closing([("open", false, 1), ("ending-new", true, 90), ("ending-old", true, 20)].into_iter()), Some("ending-old"));
        assert_eq!(quietest_closing([("a", false, 1), ("b", false, 2)].into_iter()), None, "all open both ways: the new one is refused instead");
        assert_eq!(quietest_closing(std::iter::empty::<(u8, bool, u64)>()), None);
    }
}
