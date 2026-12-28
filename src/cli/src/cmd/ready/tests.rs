use super::*;

fn nets(list: &[&str]) -> Vec<vpn::Net> {
    list.iter().map(|n| vpn::parse_net(n).unwrap()).collect()
}

fn strings(line: &[&str]) -> Vec<String> {
    line.iter().map(|w| w.to_string()).collect()
}

fn read(line: &[&str]) -> Cmd {
    crate::cli_def::again(&strings(line)).unwrap_or_else(|e| panic!("{line:?}: {e:#}"))
}

/// 每一種選法（所有組合）加上去之後：跑的那一份參數就是它說的那樣，印出來的那一行照打也是同一份；都選預設就是一個字都
/// 不加。走的是真的那條路（[`choose::line_in`]），打的那一行怎麼寫都一樣（選項在前、`--` 後面）。
/// With every way to choose (all combinations): the arguments it runs with are what the page said, and the printed line
/// typed again gives the same; all defaults add no word. By the real path ([`choose::line_in`]), however the line was
/// typed (options first, words after a `--`).
#[test]
fn every_combination_reads_back() {
    let two = nets(&["10.0.5.0/24", "192.168.1.0/24"]);
    let Cmd::Vpn(v) = read(&["vpn"]) else { panic!() };
    let Cmd::Forward(f) = read(&["forward", "nas", "localhost:80"]) else { panic!() };
    let Cmd::Proxy(p) = read(&["proxy"]) else { panic!() };
    let tunnels = [json!({ "id": 7, "host_friendly_name": "nas" })];
    let nas = Device::typed(&tunnels, "nas").unwrap();
    let to = || choose::Said::Word("localhost:80".to_string());
    // (打的那一行、子指令、打的通道、選的、這一頁、幾種選法) / (the typed line, the subcommand, the tunnel typed, what was picked, the page, how many ways)
    type Case<'a> = (&'a [&'a str], &'a [&'a str], Option<&'a str>, Vec<choose::Said<'a>>, Vec<Setting>, usize);
    let device = || choose::Said::Device(&nas, None);
    let cases: Vec<Case> = vec![
        (&["vpn"], &["vpn"], None, vec![device()], vpn(&v, false, false, &two, &[]), 4 * 2 * 2),
        (&["vpn", "--"], &["vpn"], None, vec![device()], vpn(&v, false, false, &two, &[]), 4 * 2 * 2),
        (&["forward"], &["forward"], None, vec![device(), to()], forward(&f, 80), 2),
        (&["forward", "nas"], &["forward"], Some("nas"), vec![choose::Said::Device(&nas, Some("nas")), to()], forward(&f, 80), 2),
        (&["forward", "--", "nas"], &["forward"], Some("nas"), vec![choose::Said::Device(&nas, Some("nas")), to()], forward(&f, 80), 2),
        (&["proxy"], &["proxy"], None, vec![choose::Said::Word("nas".into())], proxy(&p, false), 2 * 2),
        (&["lan", "scan"], &["lan", "scan"], None, vec![device()], scan(&[], &[], false, &two), 3 * 2),
        (&["recordings", "play"], &["recordings", "play"], None, vec![choose::Said::Word("5".into())], play(false, false), 4 * 2),
    ];
    for (typed, path, target, first, settings, ways) in cases {
        let mut all: Vec<Vec<String>> = vec![Vec::new()];
        for s in &settings {
            assert!(s.choices.first().is_some_and(|c| c.words.is_empty()), "{typed:?}: the first choice of {:?} is the default", s.name);
            assert!(s.choices.iter().skip(1).all(|c| !c.words.is_empty()), "{typed:?}: {:?}", s.name);
            all = all.iter().flat_map(|had| s.choices.iter().map(|c| had.iter().chain(&c.words).cloned().collect())).collect();
        }
        assert_eq!(all.len(), ways, "{typed:?}");
        for more in all {
            let words: Vec<choose::Said> = first.iter().cloned().chain(more.iter().cloned().map(choose::Said::Word)).collect();
            let line = choose::line_in(&strings(typed), &tunnels, path, target, &words);
            let shown = line.shown.clone().unwrap();
            let run = line.parse().unwrap_or_else(|e| panic!("{shown}: {e:#}"));
            let again = read(&shown.split(' ').skip(1).collect::<Vec<_>>());
            assert_eq!(format!("{run:?}").replace("\"device\"", "\"nas\""), format!("{again:?}"), "{shown}");
            let has = |w: &str| more.iter().any(|m| m == w);
            let after = |flag: &str| more.iter().position(|m| m == flag).and_then(|i| more.get(i + 1)).cloned();
            match again {
                Cmd::Vpn(a) => {
                    let named: Vec<String> = more.iter().filter(|m| m.contains('/')).cloned().collect();
                    assert_eq!((a.target.as_deref(), a.all, a.lan_only, a.no_carrier, a.check, a.nets), (Some("nas"), false, has("--lan-only"), has("--no-carrier"), has("--check"), named), "{shown}");
                }
                Cmd::Forward(a) => assert_eq!((a.target.as_deref(), a.local, a.open, a.to.as_deref()), (Some("nas"), None, has("--open"), Some("localhost:80")), "{shown}"),
                Cmd::Proxy(a) => assert_eq!((a.port, a.browser.is_some(), a.target.as_deref()), (if has("0") { 0 } else { proxy::PORT }, has("--browser"), Some("nas")), "{shown}"),
                Cmd::Lan(LanArgs { action: LanAction::Scan { subnets, no_identify, ports, .. } }) => assert_eq!((subnets, no_identify, ports), (after("--subnet").into_iter().collect(), has("--no-identify"), Vec::new()), "{shown}"),
                Cmd::Recordings(RecordingsArgs { action: RecordingsAction::Play { speed, idle_limit, id } }) => {
                    let or = |flag: &str, default: f64| after(flag).map_or(default, |v| v.parse().unwrap());
                    assert_eq!((speed, idle_limit, id), (or("--speed", cast::SPEED), or("--idle-limit", cast::IDLE_LIMIT), Some(5)), "{shown}");
                }
                other => panic!("{other:?}"),
            }
        }
    }
}

/// 名稱寫不成一個字的照樣選得了：跑得起來，只是沒有可以照打的那一行。/ One whose name can't be written can still be picked: it runs, with no line to type again.
#[test]
fn one_that_cannot_be_written_still_runs() {
    let line = choose::line_in(&strings(&["proxy"]), &[], &["proxy"], None, &[choose::Said::Unwritable("why".into()), choose::Said::Word("--browser".into())]);
    assert_eq!(line.shown.clone().unwrap_err(), "why");
    assert!(matches!(line.parse().unwrap(), Cmd::Proxy(a) if a.browser.is_some() && a.target.is_some()));
}

/// 旗標的每一種寫法都認得，別的旗標與值不算。/ Every way to write a flag is known; other flags and values don't count.
#[test]
fn a_flag_already_typed_is_known() {
    let port = ["--port", "-p"];
    for (line, want) in [(&["proxy", "--port", "8118"][..], true), (&["proxy", "--port=8118"], true), (&["proxy", "-p", "8118"], true), (&["proxy", "-p8118"], true), (&["proxy", "-p=8118"], true), (&["proxy"], false), (&["proxy", "--ports", "1"], false), (&["proxy", "--plain"], false)] {
        assert_eq!(said_in(&strings(line), &port), want, "{line:?}");
    }
    assert!(said_in(&strings(&["recordings", "play", "--idle-limit=2"]), &["--idle-limit"]));
}

/// 已經說了的不再列；開始不了的沒有這一頁。/ What was said is not listed again; one that can't start has no page.
#[test]
fn what_was_said_is_not_asked_again() {
    let one = nets(&["192.168.1.0/24"]);
    let of = |line: &[&str], over_proxy: bool, nets: &[vpn::Net]| {
        let Cmd::Vpn(a) = read(line) else { panic!() };
        let named = !a.nets.is_empty();
        vpn(&a, named, over_proxy, nets, &[]).iter().map(|s| (s.name, s.choices.len())).collect::<Vec<_>>()
    };
    let (what, carrier, check) = (("What goes through", 2), ("Telepy's carrier", 2), ("Only try it", 2));
    assert_eq!(of(&["vpn", "nas"], false, &one), [what, carrier, check], "one network: no choice of single ones");
    assert_eq!(of(&["vpn", "nas", "--all"], false, &[]), [carrier, check]);
    assert_eq!(of(&["vpn", "nas", "10.9.0.0/24", "--check"], false, &[]), [carrier]);
    assert_eq!(of(&["vpn", "nas", "--no-carrier"], false, &one), [what, check]);
    // 經代理沒有載體。/ Over the proxy there is no carrier.
    assert_eq!(of(&["vpn", "nas"], true, &one), [what, check]);
    assert_eq!(of(&["vpn", "nas", "--lan-only"], false, &one), [carrier, check]);
    // 不知道裝置的網段：還是可以全部流量；只要裝置網段的開始不了。/ The device's networks not known: everything still works; only its networks can't start.
    assert_eq!(of(&["vpn", "nas"], false, &[]), [("What goes through", 1), carrier, check]);
    assert!(of(&["vpn", "nas", "--lan-only"], false, &[]).is_empty(), "nothing known to start with");
    // 這台電腦也在的網段不單獨列（指名就是整段導走）；說明裡寫得出它。/ A network this computer is on as well is not offered alone (named, it is routed whole); the notes say so.
    let Cmd::Vpn(a) = read(&["vpn", "nas"]) else { panic!() };
    let page = vpn(&a, false, false, &nets(&["10.0.5.0/24", "192.168.1.0/24"]), &one);
    let choices = &page.first().unwrap().choices;
    assert_eq!(choices.iter().map(|c| c.words.join(" ")).collect::<Vec<_>>(), ["", "--lan-only", "10.0.5.0/24"]);
    // 第一個就是預設：全部流量，旗標看得到。/ The first is the default: everything, with its flag in sight.
    assert_eq!(choices.first().map(|c| c.text.as_str()), Some("everything --all"));
    assert!(choices.iter().take(2).all(|c| c.note.contains("This computer is on 192.168.1.0/24 too")), "{:?}", choices.iter().map(|c| &c.note).collect::<Vec<_>>());
    // 不是網頁的 port 沒有瀏覽器可以開。/ A port that serves no page has no browser to open.
    let Cmd::Forward(f) = read(&["forward", "nas", "localhost:5432"]) else { panic!() };
    assert_eq!(forward(&f, 5432).iter().map(|s| s.name).collect::<Vec<_>>(), ["Port on this computer"]);
}

/// 說出來的預設就是真的會用的。/ The defaults it tells are the ones that are used.
#[test]
fn the_defaults_told_are_the_ones_used() {
    let Cmd::Forward(f) = read(&["forward", "nas", "localhost:80"]) else { panic!() };
    for port in [80u16, 443, 1023, 1024, 5000, 65535] {
        let told = forward(&f, port).first().and_then(|s| s.choices.first()).map(|c| c.text.clone());
        assert_eq!(told, forward::local_candidates(port).into_iter().next().map(|p| p.to_string()), "{port}");
    }
    // 掃描：伺服器把比 /22 大的縮成裝置那個 /24、不掃公開位址。/ The scan: the server narrows what is larger than a /22 to the device's /24 and leaves public addresses alone.
    let lan = json!([{ "ip": "10.1.2.3", "prefix": 8 }, { "ip": "192.168.4.9", "prefix": 22 }, { "ip": "203.0.113.5", "prefix": 24 }, { "ip": "100.64.1.2", "prefix": 10 }, { "ip": "nonsense", "prefix": 24 }]);
    assert_eq!(scan_nets(&lan), nets(&["10.1.2.0/24", "100.64.1.0/24", "192.168.4.0/22"]));
}
