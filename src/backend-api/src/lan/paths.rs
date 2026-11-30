//! 同一台區網主機，還能經由哪台裝置到達。
//! 兩台裝置的公網 IP 相同（在同一個 NAT 後面），而且各自的主機清單裡有同一台機器（MAC 相同；其中一邊沒有 MAC 時
//! 比位址），那台機器就有兩條路：一台跳板離線時，另一台還到得了。公網 IP 不同的裝置從不互相比對——
//! 兩個不相干的家裡都會有 192.168.1.1。純函式，資料由 `api::lan::load_paths` 準備。
//! Which other devices also reach the same LAN host. Two devices with the same public IP (behind one NAT) that
//! both list the same machine (same MAC; by address when either side has no MAC) give that machine two paths: when
//! one jump device is offline the other still gets there. Devices with different public IPs are never compared:
//! two unrelated homes both have a 192.168.1.1. Pure; `api::lan::load_paths` prepares the data.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::db::lan::LanHost;

/// 一台裝置與它的主機清單；`public_ip` = None（不明，或看的人看不到）就不參與比對。
/// One device and its hosts; without a `public_ip` (unknown, or not visible to the viewer) it is never compared.
pub struct Device<'a> {
    pub id: i64,
    pub name: &'a str,
    pub public_ip: Option<&'a str>,
    pub hosts: &'a [LanHost],
}

/// 另一條路：經由哪台裝置、它那邊的主機列。/ Another path: through which device, and its own row for the host.
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    pub tunnel_id: i64,
    pub tunnel_name: String,
    pub host_id: i64,
    pub address: String,
}

impl Via {
    pub fn json(&self) -> Value {
        json!({ "tunnel_id": self.tunnel_id, "tunnel_name": self.tunnel_name, "host_id": self.host_id, "address": self.address })
    }
}

/// 算好的結果：每台主機的其他路、每台裝置同公網 IP 的夥伴。/ The result: other paths per host, same-address peers per device.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Paths {
    pub hosts: HashMap<i64, Vec<Via>>,
    pub peers: HashMap<i64, Vec<(i64, String)>>,
}

impl Paths {
    /// 主機 JSON 的 `also_via`（沒有 = 空陣列）。/ A host's `also_via` (an empty list when there is none).
    pub fn also_via(&self, host_id: i64) -> Value {
        Value::Array(self.hosts.get(&host_id).map(|v| v.iter().map(Via::json).collect()).unwrap_or_default())
    }

    /// 裝置 JSON 的 `same_public_ip`。/ A device's `same_public_ip`.
    pub fn same_public_ip(&self, tunnel_id: i64) -> Value {
        Value::Array(self.peers.get(&tunnel_id).map(|v| v.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect()).unwrap_or_default())
    }

    /// 把 `also_via` 加到一串主機 JSON 上。/ Add `also_via` to a list of host JSON objects.
    pub fn attach(&self, hosts: &mut [Value]) {
        for h in hosts {
            let id = h.get("id").and_then(Value::as_i64).unwrap_or(0);
            h["also_via"] = self.also_via(id);
        }
    }
}

fn mac_of(h: &LanHost) -> Option<String> {
    h.mac.as_deref().map(|m| m.trim().to_ascii_lowercase().replace('-', ":")).filter(|m| !m.is_empty())
}

/// 同一台機器嗎：兩邊都有 MAC 就只看 MAC（位址相同但 MAC 不同 = 不同的機器）；否則比位址。裝置自己的那一列不算。
/// The same machine? With a MAC on both sides only the MAC counts (same address, different MAC = different
/// machines); otherwise the address. A device's own row never counts.
pub fn same_host(a: &LanHost, b: &LanHost) -> bool {
    if a.source == "self" || b.source == "self" {
        return false;
    }
    match (mac_of(a), mac_of(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.address.eq_ignore_ascii_case(&b.address),
    }
}

/// 每台裝置最多列幾個夥伴、每台主機最多幾條別的路。/ Caps per device and per host.
const MAX_PEERS: usize = 8;
const MAX_VIA: usize = 4;

pub fn compute(devices: &[Device<'_>]) -> Paths {
    let mut out = Paths::default();
    for a in devices {
        let Some(ip) = a.public_ip else { continue };
        let mut others: Vec<&Device<'_>> = devices.iter().filter(|b| b.id != a.id && b.public_ip == Some(ip)).collect();
        if others.is_empty() {
            continue;
        }
        others.sort_by(|x, y| x.name.to_lowercase().cmp(&y.name.to_lowercase()).then(x.id.cmp(&y.id)));
        out.peers.insert(a.id, others.iter().take(MAX_PEERS).map(|b| (b.id, b.name.to_string())).collect());
        for h in a.hosts {
            let via: Vec<Via> = others
                .iter()
                .filter_map(|b| b.hosts.iter().find(|x| same_host(h, x)).map(|x| Via { tunnel_id: b.id, tunnel_name: b.name.to_string(), host_id: x.id, address: x.address.clone() }))
                .take(MAX_VIA)
                .collect();
            if !via.is_empty() {
                out.hosts.insert(h.id, via);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: i64, tunnel_id: i64, address: &str, mac: Option<&str>, source: &str) -> LanHost {
        LanHost {
            id,
            tunnel_id,
            address: address.into(),
            hostname: None,
            mac: mac.map(str::to_string),
            open_ports: "[]".into(),
            ssh_banner: None,
            services: "[]".into(),
            label: None,
            username: None,
            ssh_port: 22,
            source: source.into(),
            first_seen: None,
            last_seen: None,
            checked_at: None,
            notes: None,
            labels: "[]".into(),
            os_check: None,
            created_at: "2026-11-01 00:00:00".into(),
            updated_at: "2026-11-01 00:00:00".into(),
        }
    }

    #[test]
    fn a_host_gets_the_other_devices_that_also_reach_it() {
        let office = [host(1, 10, "192.168.1.20", Some("AA:BB:CC:00:00:01"), "scan"), host(2, 10, "192.168.1.30", None, "manual"), host(3, 10, "192.168.1.5", None, "self")];
        let nas = [host(4, 11, "192.168.1.20", Some("aa-bb-cc-00-00-01"), "scan"), host(5, 11, "192.168.1.30", Some("AA:BB:CC:00:00:02"), "scan"), host(6, 11, "192.168.1.5", None, "scan")];
        // 另一個家：同樣的 192.168.1.20，公網 IP 不同。/ Another home with the same private address and a different public IP.
        let cabin = [host(7, 12, "192.168.1.20", None, "scan")];
        let hidden = [host(8, 13, "192.168.1.20", None, "scan")];
        let devices = [
            Device { id: 10, name: "office-pi", public_ip: Some("203.0.113.9"), hosts: &office },
            Device { id: 11, name: "Garage-NAS", public_ip: Some("203.0.113.9"), hosts: &nas },
            Device { id: 12, name: "cabin", public_ip: Some("198.51.100.1"), hosts: &cabin },
            Device { id: 13, name: "unknown", public_ip: None, hosts: &hidden },
        ];
        let p = compute(&devices);
        assert_eq!(p.peers.get(&10), Some(&vec![(11, "Garage-NAS".to_string())]));
        assert_eq!(p.peers.get(&11), Some(&vec![(10, "office-pi".to_string())]));
        assert!(!p.peers.contains_key(&12) && !p.peers.contains_key(&13), "a different or unknown public IP is never a peer");
        let via = |tunnel_id, name: &str, host_id, address: &str| Via { tunnel_id, tunnel_name: name.into(), host_id, address: address.into() };
        assert_eq!(p.hosts.get(&1), Some(&vec![via(11, "Garage-NAS", 4, "192.168.1.20")]), "same MAC, written differently");
        assert_eq!(p.hosts.get(&2), Some(&vec![via(11, "Garage-NAS", 5, "192.168.1.30")]), "one side has no MAC: the address decides");
        assert_eq!(p.hosts.get(&3), None, "the device's own row has no other path");
        assert_eq!(p.hosts.get(&6), None, "nor does the row another device has for it");
        assert_eq!(p.hosts.get(&4), Some(&vec![via(10, "office-pi", 1, "192.168.1.20")]));
        assert!(!p.hosts.contains_key(&7) && !p.hosts.contains_key(&8));
        assert_eq!(p.also_via(1), json!([{"tunnel_id": 11, "tunnel_name": "Garage-NAS", "host_id": 4, "address": "192.168.1.20"}]));
        assert_eq!(p.also_via(99), json!([]));
        assert_eq!(p.same_public_ip(10), json!([{"id": 11, "name": "Garage-NAS"}]));
        let mut rows = vec![json!({"id": 1}), json!({"id": 3})];
        p.attach(&mut rows);
        assert_eq!((rows[0]["also_via"].as_array().unwrap().len(), rows[1]["also_via"].clone()), (1, json!([])));
    }

    #[test]
    fn the_same_address_with_two_macs_is_two_machines() {
        let a = host(1, 10, "192.168.1.20", Some("aa:bb:cc:00:00:01"), "scan");
        let b = host(2, 11, "192.168.1.20", Some("aa:bb:cc:00:00:09"), "scan");
        assert!(!same_host(&a, &b));
        assert!(same_host(&a, &host(3, 11, "192.168.9.9", Some("AA:BB:CC:00:00:01"), "scan")), "the MAC wins over a different address (two interfaces, DHCP)");
        assert!(same_host(&host(4, 10, "NAS.lan", None, "manual"), &host(5, 11, "nas.lan", None, "manual")));
    }
}
