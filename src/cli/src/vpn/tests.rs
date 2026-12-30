//! `telepy vpn` 純邏輯的單元測試。/ Unit tests for the pure parts of `telepy vpn`.

use super::*;
use std::collections::HashSet;
use std::net::{Ipv6Addr, SocketAddrV4};

use serde_json::Value;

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
    assert_eq!((EXIT_ENDED, EXIT_NOT_ALLOWED), (5, 4), "documented in docs/cli-reference.md: scripts and systemd units depend on them");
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
fn windows_devices_are_recognised_from_the_facts() {
    // Windows 測試機上 Telepy 記下的樣子。/ What Telepy recorded on the Windows lab.
    assert!(device_is_windows(&json!({"kernel": "Windows 10.0.26100", "os": "Microsoft Windows Server 2025 Datacenter 10.0.26100"})));
    assert!(device_is_windows(&json!({"os": "Windows 11 Pro"})));
    assert!(!device_is_windows(&json!({"kernel": "Linux 5.15.167.4-microsoft-standard-WSL2", "os": "Ubuntu 24.04.1 LTS"})), "WSL is Linux");
    assert!(!device_is_windows(&json!({"kernel": "Darwin 24.1.0", "os": "macOS 15.1"})));
    assert!(!device_is_windows(&json!(null)));
}

#[test]
fn an_unknown_system_is_asked_and_unames_are_read() {
    for (facts, want) in [
        (json!({"kernel": "Windows 10.0.26100", "os": "Microsoft Windows Server 2025"}), Some(true)),
        (json!({"kernel": "Linux 6.1", "os": "Debian GNU/Linux 12"}), Some(false)),
        (json!({"os": "OpenWrt 23.05"}), Some(false)),
        (json!({"transport": "auto", "os": ""}), None),
        (json!({}), None),
        (json!(null), None),
    ] {
        assert_eq!(device_windows_known(&facts), want, "{facts}");
    }
    for (exit, out, want) in [
        (Some(0), "Linux\n", Some(false)),
        (Some(0), "Darwin\n", Some(false)),
        (Some(0), "MSYS_NT-10.0-26100\n", Some(true)),
        (Some(0), "MINGW64_NT-10.0-19045\n", Some(true)),
        (Some(0), "CYGWIN_NT-10.0\n", Some(true)),
        (Some(1), "", Some(true)),
        (Some(9009), "", Some(true)),
        (Some(255), "", None),
        (Some(-1), "", None),
        (None, "", None),
    ] {
        assert_eq!(uname_says_windows(exit, out), want, "{exit:?} {out:?}");
    }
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
    assert_eq!(tones(&up_line("IPv6", "could not be taken into the VPN (x)")), [(Tone::Dim, "  IPv6     "), (Tone::Warn, "could not be taken into the VPN (x)")]);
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
    assert!(everything(&nets) && everything(&[parse_net("0.0.0.0/0").unwrap()]) && !everything(&nets[1..]) && !everything(&[]));
    // 自己網段裡的位址留在自己這邊，單獨導過去的那一台除外。/ An address on this computer's own network stays here, but for the one host routed by itself.
    let own = [parse_net("192.168.1.0/24").unwrap()];
    let with_host = [EVERYTHING, parse_net("192.168.1.20").unwrap()];
    for (ip, through) in [("8.8.8.8", true), ("10.77.0.9", true), ("192.168.1.1", false), ("192.168.1.20", true)] {
        assert_eq!(goes_through(&with_host, &own, ip.parse().unwrap()), through, "{ip}");
    }
    // 指名的網段：一樣大的整段走裝置，比較大的讓給自己的。/ Named networks: one as large as this computer's goes to the device whole, a larger one gives way to it.
    for (net, through) in [("192.168.1.0/24", true), ("192.168.0.0/16", false)] {
        assert_eq!(goes_through(&[parse_net(net).unwrap()], &own, Ipv4Addr::new(192, 168, 1, 20)), through, "{net}");
    }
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

/// 說「IPv6 已拒絕」只有真的收進來了才說；收不進來時，有沒有路出去決定漏不漏。
/// "IPv6 is refused" is only said when it was taken in; when it wasn't, whether there is a way out decides if it leaks.
#[test]
fn ipv6_is_told_as_it_turned_out() {
    let own = Some("2001:db8::5".parse().unwrap());
    for (routed, source, want) in [(true, Some(TUN_V6), V6::Refused), (true, own, V6::Refused), (true, None, V6::Refused), (false, Some(TUN_V6), V6::Refused), (false, None, V6::Absent), (false, own, V6::Around)] {
        assert_eq!(v6_outcome(routed, source), want, "{routed} {source:?}");
    }
    // 出不了自己那條線的位址不算有路出去。/ An address that can't leave its own link is no way out.
    for (ip, leaves) in [("2001:db8::5", true), ("fd77:7465:6c65::2", true), ("fe80::1", false), ("febf::1", false), ("::1", false), ("::", false)] {
        assert_eq!(v6_leaves(ip.parse().unwrap()), leaves, "{ip}");
    }
    // 只能經 IPv6 連到的伺服器：VPN 把 IPv6 全收進來的話會切斷自己。兩種位址都有的、只有本機位址的、查不到的都不是。
    // A server reached over IPv6 only: a VPN that takes all of IPv6 in would cut itself off. One with both kinds of address, one with a local address alone and one that isn't found are not that.
    let at = |host: &str, ips: &[&str]| (host.to_string(), ips.iter().map(|ip| ip.parse().unwrap()).collect::<Vec<std::net::IpAddr>>());
    for (hosts, want) in [
        (vec![at("telepy.example", &["203.0.113.9", "2001:db8::9"])], None),
        (vec![at("telepy.example", &["2001:db8::9"])], Some("telepy.example")),
        (vec![at("telepy.example", &["203.0.113.9"]), at("ssh.example", &["2001:db8::9", "2001:db8::a"])], Some("ssh.example")),
        (vec![at("localhost", &["::1"])], None),
        (vec![at("localhost", &["::1", "127.0.0.1"])], None),
        (vec![at("gone.example", &[])], None),
    ] {
        assert_eq!(only_over_v6(&hosts), want, "{hosts:?}");
    }
    // 網卡的 IPv6 MTU 設不上：只有「這張網卡沒有 IPv6 的那一半」（1168）不算錯，別的照樣是錯。
    // The device's IPv6 MTU can't be set: only "this device has no IPv6 half" (1168) is no error, anything else still is.
    let os = std::io::Error::from_raw_os_error;
    for (set, fine) in [(Ok(()), true), (Err(os(1168)), true), (Err(os(5)), false), (Err(os(87)), false), (Err(std::io::Error::other("no such row")), false)] {
        let said = format!("{set:?}");
        assert_eq!(v6_mtu_set(set).is_ok(), fine, "{said}");
    }
    // 舊版服務在收不進來時照樣起來，只說這一句：這一邊認得它，把 VPN 停下來（`vpn_link::drive`）。
    // An older service comes up all the same when it can't take IPv6 in, and says only this: this side knows the line and stops the VPN (`vpn_link::drive`).
    for (line, older) in [(up_line("IPv6", "could not be taken into the VPN (x): sites that support IPv6 may still see this computer's own address"), true), (up_line("IPv6", "refused while it runs, so nothing leaves around the VPN"), false), (up_line("kept", "could not be taken into the VPN"), false)] {
        assert_eq!(v6_went_around(&line), older, "{line}");
    }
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
