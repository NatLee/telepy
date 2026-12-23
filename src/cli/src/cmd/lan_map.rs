//! `telepy lan map`：把網段切成 /24 的區塊，每個位址一格。
//! `telepy lan map`: the networks cut into /24 blocks, one cell per address.

use super::*;

fn ipv4(s: &str) -> Option<u32> {
    s.trim().parse::<std::net::Ipv4Addr>().ok().map(u32::from)
}

/// 一塊 /24：起點、屬於網段的那一段、網路 / 廣播位址、標題、是不是從主機推出來的。/ One /24 block of the map.
struct MapBlock {
    base: u32,
    from: u32,
    to: u32,
    edges: Vec<u32>,
    label: String,
}

/// 跟網頁 `lib/ipMap.ts` 一樣切：掃描的網段（大的切成 /24、小的只畫它那段），沒有就用主機位址的 /24；最多 8 塊。
/// Cut like the web's `lib/ipMap.ts`: the scanned networks, else the hosts' /24s; at most 8 blocks.
fn map_blocks(networks: &[String], host_ips: &[u32]) -> Vec<MapBlock> {
    let mut out: Vec<MapBlock> = Vec::new();
    for c in networks {
        let Some((ip, prefix)) = c.split_once('/').and_then(|(ip, p)| Some((ipv4(ip)?, p.parse::<u32>().ok().filter(|p| *p <= 32)?))) else { continue };
        let mask = if prefix == 0 { 0 } else { u32::MAX << 32u32.saturating_sub(prefix) };
        let net = ip & mask;
        let last = net | !mask;
        let edges: Vec<u32> = if prefix <= 30 { vec![net, last] } else { vec![] };
        let mut start = net;
        while start <= last && out.len() < 8 {
            let base = start & 0xffff_ff00;
            let end = last.min(base.saturating_add(255));
            let label = if prefix >= 24 { c.clone() } else { format!("{}/24", std::net::Ipv4Addr::from(base)) };
            match out.iter_mut().find(|b| b.base == base) {
                Some(b) => {
                    b.from = b.from.min(start.saturating_sub(base));
                    b.to = b.to.max(end.saturating_sub(base));
                    b.edges.extend(edges.iter().filter(|e| **e >= base && **e <= base.saturating_add(255)));
                }
                None => out.push(MapBlock { base, from: start.saturating_sub(base), to: end.saturating_sub(base), edges: edges.iter().copied().filter(|e| *e >= base && *e <= base.saturating_add(255)).collect(), label }),
            }
            match base.checked_add(256) {
                Some(n) => start = n,
                None => break,
            }
        }
    }
    if out.is_empty() {
        for ip in host_ips {
            let base = ip & 0xffff_ff00;
            if out.len() < 8 && !out.iter().any(|b| b.base == base) {
                out.push(MapBlock { base, from: 0, to: 255, edges: vec![], label: format!("{}/24", std::net::Ipv4Addr::from(base)) });
            }
        }
    }
    out.sort_by_key(|b| b.base);
    out
}

/// `lan map` 的文字地圖：每塊 /24 一個標題加 16 列，每列 16 格（`#` 主機、`G` 閘道、`D` 裝置自己、`x` 這次沒看到、
/// `-` 網路 / 廣播位址、`.` 空著），最後一行圖例。`paint` 給顏色（測試裡不上色）。
/// The text map of `lan map`: per /24 a heading and 16 rows of 16 cells, then a legend. `paint` colours the marks.
pub(crate) fn lan_map_lines(networks: &[String], hosts: &[Value], device_ips: &[String], paint: &dyn Fn(char) -> String) -> Vec<String> {
    let host_at: Vec<(u32, &Value)> = hosts.iter().filter(|h| h["own"] != true && s(h, "source") != "self").filter_map(|h| Some((ipv4(s(h, "address"))?, h))).collect();
    let device: Vec<u32> = device_ips.iter().filter_map(|ip| ipv4(ip)).collect();
    let blocks = map_blocks(networks, &host_at.iter().map(|(ip, _)| *ip).collect::<Vec<_>>());
    let mut out = Vec::new();
    if blocks.is_empty() {
        out.push(ts!("No scanned network or LAN hosts yet.").to_string());
        return out;
    }
    for b in &blocks {
        let mut rows = Vec::new();
        let (mut used, mut free) = (0i32, 0i32);
        for row in 0..16u32 {
            let mut line = format!("{:>5} ", format!(".{}", row.saturating_mul(16)));
            for col in 0..16u32 {
                let i = row.saturating_mul(16).saturating_add(col);
                let ip = b.base.saturating_add(i);
                let mark = if i < b.from || i > b.to {
                    ' '
                } else if device.contains(&ip) {
                    'D'
                } else if let Some((_, h)) = host_at.iter().find(|(a, _)| *a == ip) {
                    used = used.saturating_add(1);
                    if h["gateway"] == true {
                        'G'
                    } else if h["missing"] == true {
                        'x'
                    } else {
                        '#'
                    }
                } else if b.edges.contains(&ip) {
                    '-'
                } else {
                    free = free.saturating_add(1);
                    '.'
                };
                line.push_str(&paint(mark));
                line.push(' ');
            }
            rows.push(line.trim_end().to_string());
        }
        out.push(tr!("{}  {used} used, {free} free", b.label));
        out.extend(rows);
        out.push(String::new());
    }
    out.push(ts!("# host  G gateway  D this device  x not seen this time  - network / broadcast  . free").into());
    out
}
