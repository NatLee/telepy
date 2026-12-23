//! 名稱的「假 IP」DNS：讀查詢、組回覆、發位址，以及一台 DNS 伺服器經裝置問不到時怎麼辦。
//! The fake-IP DNS for names: reading queries, building answers, handing out addresses, and what happens when a DNS
//! server can't be asked through the device.

use super::*;
use std::collections::HashMap;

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
    pub(super) next: u32,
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
        DnsFail::Unreachable(why) => wire!("DNS server {server} can't be asked through the device: {why}."),
        DnsFail::Silent => wire!("DNS server {server} took the device's connection but gave no answer over TCP."),
        DnsFail::NotItsFault => wire!("DNS server {server} could not be asked."),
    };
    let then = match way {
        DnsWay::Own => wire_str!("It belongs to this computer's own network, so it stays there: lookups sent to it no longer go through the VPN.").to_string(),
        DnsWay::ByDevice => wire!("Names are found by the device instead; programs see stand-in addresses from {FAKE_NET}."),
        DnsWay::Nothing if device_is_mac => wire_str!("Names asked of it won't resolve: the device is a Mac, whose sshd can't look names up, and it has no Telepy carrier. Set a DNS server the device can reach.").to_string(),
        DnsWay::Nothing => wire_str!("Names asked of it won't resolve. Set a DNS server the device can reach.").to_string(),
    };
    format!("{what} {then}")
}
