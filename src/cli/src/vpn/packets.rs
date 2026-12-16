//! 虛擬網卡上的封包：讀 IPv4 / TCP、分類、校驗和，以及組 RST、ICMP 禁止、ping 回覆、UDP 封包、IPv6 拒絕。
//! Packets on the TUN device: reading IPv4 / TCP, classifying, the checksum, and building RSTs, ICMP refusals, ping
//! replies, UDP datagrams and IPv6 refusals.

use super::*;
use std::net::SocketAddrV4;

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
pub(super) fn be16(b: &[u8], at: usize) -> Option<u16> {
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

pub(super) fn ipv4_header(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, payload_len: usize) -> [u8; 20] {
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
