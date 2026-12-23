//! `lib.rs`、`cli_def/` 與 `cmd/` 的單元測試（指令列的解析、各指令的純函式與輸出）。
//! Unit tests of `lib.rs`, `cli_def/` and `cmd/` (command-line parsing, each command's pure functions and output).

use super::*;

#[test]
fn each_keeps_the_order_and_only_a_few_run_at_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let items: Vec<u64> = (0..40).collect();
    let out = cmd::each(&items, |n| {
        most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(40 - n));
        now.fetch_sub(1, Ordering::SeqCst);
        n * 2
    });
    assert_eq!(out, items.iter().map(|n| Some(n * 2)).collect::<Vec<_>>());
    assert!((2..=8).contains(&most.load(Ordering::SeqCst)), "{most:?}");
    assert!(cmd::each(&Vec::<u64>::new(), |n| *n).is_empty());
}

/// VPN 的說明行：給腳本的格式照舊；給人看時「標籤 內容」的內容在自己那一欄折行，其他的行留著自己的縮排。
/// VPN lines: the script format is untouched; for people the text of a "label text" line wraps inside its own
/// column and other lines keep their indent.
#[test]
fn vpn_lines_wrap_inside_their_column() {
    let rest = vpn::up_line("rest", vpn::REST_NOTE);
    assert_eq!(vpn_line_at(&rest, None, false), rest, "scripts get the line as it is");
    assert_eq!(
        vpn_line_at(&rest, Some(60), false),
        "  rest     everything else, the internet included, still\n           leaves from this computer (same public IP); add\n           --all to send it through the device too"
    );
    assert_eq!(vpn_line_at(&rest, Some(200), false), rest, "wide enough: one line");
    let up = "VPN up on utun8: 192.168.1.0/24, 10.0.0.0/8, 172.16.0.0/12, 192.168.50.0/24";
    assert_eq!(vpn_line_at(up, Some(40), false), "VPN up on utun8: 192.168.1.0/24,\n  10.0.0.0/8, 172.16.0.0/12,\n  192.168.50.0/24");
    let down = "  The SSH connection to the device is down; telepy is reconnecting.";
    assert_eq!(vpn_line_at(down, Some(40), false), "  The SSH connection to the device is\n  down; telepy is reconnecting.");
    for line in [rest.as_str(), up, down, "  Press Ctrl-C to stop.", "VPN down."] {
        for width in 24..140 {
            let shown = vpn_line_at(line, Some(width), false);
            assert!(shown.lines().all(|l| table::width(l) <= width), "{width}: {shown}");
            assert_eq!(shown.split_whitespace().collect::<Vec<_>>(), line.split_whitespace().collect::<Vec<_>>(), "no word is lost at {width}");
        }
    }
    // 顏色只包在字外面。/ Colour only wraps the text.
    assert_eq!(tapi::strip_ansi(&vpn_line_at(&rest, Some(60), true)), vpn_line_at(&rest, Some(60), false));
}

#[test]
fn exec_slots_learn_the_cap_from_a_refusal_and_wait_for_a_free_one() {
    use std::time::Duration;
    let s = std::sync::Arc::new(Slots::default());
    for _ in 0..4 {
        s.enter(); // 還沒被拒過：全部先試。/ No refusal yet: everyone tries.
    }
    assert!(s.refused(), "three of ours still run, so waiting helps");
    let (tx, rx) = std::sync::mpsc::channel();
    let waiter = {
        let s = s.clone();
        std::thread::spawn(move || {
            s.enter();
            tx.send(()).unwrap();
        })
    };
    assert!(rx.recv_timeout(Duration::from_millis(150)).is_err(), "the fourth waits while three run");
    s.leave();
    rx.recv_timeout(Duration::from_secs(5)).expect("a finished target frees a slot");
    waiter.join().unwrap();
    // 我們自己一個都沒在跑還被拒：名額是別人佔的，不等；之後的目標也不會卡住。
    // Refused with none of ours running: the slots are held elsewhere, so no waiting, and later targets don't hang.
    let s = Slots::default();
    s.enter();
    assert!(!s.refused());
    s.enter();
    assert!(!s.refused());
}

#[test]
fn a_device_flag_with_a_token_is_refused_naming_the_token() {
    let env = |set: &'static [(&'static str, &'static str)]| move |k: &str| set.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    // (--token 的值, 有 --token-file, 環境變數, 來源) / (--token value, --token-file given, variables, source)
    type Case = (Option<&'static str>, bool, &'static [(&'static str, &'static str)], Option<&'static str>);
    let cases: &[Case] = &[
        (None, false, &[], None),
        (Some("tpt_a"), false, &[], Some("--token")),
        (Some("tpt_a"), false, &[("TELEPY_TOKEN", "tpt_a")], Some("TELEPY_TOKEN")),
        (Some("tpt_b"), false, &[("TELEPY_TOKEN", "tpt_a")], Some("--token")),
        (None, true, &[], Some("--token-file")),
        (None, true, &[("TELEPY_TOKEN_FILE", "/t")], Some("TELEPY_TOKEN_FILE")),
    ];
    for (token, file, vars, want) in cases {
        assert_eq!(token_source(*token, *file, env(vars)), *want, "{token:?} {file} {vars:?}");
    }
    assert_eq!(device_flag_refusal(false, true, Some("TELEPY_TOKEN")), None, "no device flag: the token sign-in as before");
    assert_eq!(device_flag_refusal(true, false, None), None, "no token: the flag applies");
    assert!(device_flag_refusal(true, false, Some("TELEPY_TOKEN")).is_some_and(|m| m.contains("(TELEPY_TOKEN)") && m.contains("Drop TELEPY_TOKEN")));
    assert!(device_flag_refusal(true, true, Some("TELEPY_TOKEN")).is_some_and(|m| m.contains("Drop --with-token")), "--with-token is the one on this command line");
}

#[test]
fn tokens_from_files_and_the_exit_codes_of_refusals() {
    assert_eq!(token_from_text("tpt_abc\n"), Ok("tpt_abc".to_string()));
    assert_eq!(token_from_text("  tpt_abc  \r\n"), Ok("tpt_abc".to_string()));
    assert!(token_from_text("\n").unwrap_err().contains("empty"));
    assert!(token_from_text("hunter2").is_err());
    assert!(token_from_text("tpt_a tpt_b").is_err(), "one token per file");
    let http = |status: u16| anyhow::Error::from(api::HttpError { status, body: Value::Null });
    assert_eq!(exit_code(&http(401)), 3);
    assert_eq!(exit_code(&http(403)), 4);
    assert_eq!(exit_code(&http(502)), 1);
    assert_eq!(exit_code(&http(401).context("listing tunnels")), 3, "context keeps the code");
    assert_eq!(exit_code(&anyhow!("no such tunnel")), 1);
}

#[test]
fn a_machine_token_is_named_by_its_tunnel_and_refuses_the_ssh_commands() {
    let me = json!({"username": "machine:4:abcd1234", "credential": {"kind": "machine_token", "machine": {"tunnel_id": 4, "tunnel_name": "build box", "account": "deploy"}}});
    assert_eq!(machine_of(&me), Some(("build box".to_string(), "deploy".to_string())));
    assert_eq!(machine_of(&json!({"username": "alice", "credential": {"kind": "api_token", "machine": null}})), None);
    assert_eq!(machine_of(&json!({"username": "alice", "credential": null})), None);
    let gone = json!({"credential": {"machine": {"tunnel_id": 9, "tunnel_name": null, "account": null}}});
    assert_eq!(machine_of(&gone), Some(("#9".to_string(), "-".to_string())));
    let msg = machine_refusal("ssh", "build box");
    assert!(msg.contains("telepy ssh needs a personal SSH key") && msg.contains("telepy exec build box -- <command>") && msg.contains("telepy proxy build box"), "{msg}");
}

#[test]
fn status_lists_the_public_and_lan_addresses_and_since_when() {
    let e = json!({
        "ip": "172.19.0.1", "live": true, "connected_at": "2026-11-25T01:02:03Z", "last_seen_at": null,
        "public_ip": "203.0.113.7", "public_geo": {"country": "TW", "org": "Example Net"}, "geo": {"country": null, "org": null},
        "lan": [{"iface": "eth0", "ip": "192.168.1.20", "prefix": 24}, {"iface": "", "ip": "10.0.0.5"}],
    });
    let lines = address_lines(&e);
    assert_eq!(
        lines,
        [
            ("address", "203.0.113.7 (TW, Example Net)".to_string()),
            ("seen from", "172.19.0.1".to_string()),
            ("lan", "192.168.1.20/24 (eth0)".to_string()),
            ("lan", "10.0.0.5".to_string()),
            ("connected", "since 2026-11-25T01:02:03Z".to_string()),
        ]
    );
    // 離線、裝置沒回報過：只有 Telepy 最後看到的來源與時間。/ Offline and never probed: only the source Telepy last saw, and when.
    let off = json!({"ip": "198.51.100.9", "live": false, "connected_at": "2026-11-24T00:00:00Z", "last_seen_at": "2026-11-24T08:00:00Z", "public_ip": null, "geo": {"country": "JP", "org": null}, "lan": []});
    assert_eq!(address_lines(&off), [("address", "198.51.100.9 (JP)".to_string()), ("last seen", "2026-11-24T08:00:00Z".to_string())]);
    // 看不到這台的位址（只能看狀態的分享對象）：什麼都不印。/ Not allowed to see the endpoint: nothing.
    assert!(address_lines(&Value::Null).is_empty());
}

#[test]
fn rsync_keeps_its_options_and_points_the_remote_side_at_the_generated_alias() {
    let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
    let args = words("-avz --progress --exclude node_modules:x -f - *.log ./site box@pi:~/site");
    let (tgt, remotes) = rsync_remotes(&args).unwrap();
    assert_eq!(tgt, "box@pi");
    assert_eq!(remotes, [(8, "~/site".to_string())], "values of --exclude and -f are not paths");
    let argv = rsync_argv(&args, &remotes, std::path::Path::new("/h/.ssh/telepy/box.conf"), "box", &words("-o BatchMode=yes"));
    assert_eq!(argv[..2], ["-e".to_string(), "ssh -F /h/.ssh/telepy/box.conf -o BatchMode=yes".to_string()]);
    assert_eq!(argv[2..], words("-avz --progress --exclude node_modules:x -f - *.log ./site box:~/site")[..]);
    // 下載、好幾個來源、`--` 之後的路徑。/ A download, several sources, paths after `--`.
    let (_, r) = rsync_remotes(&words("-a box:/var/log/a box:/var/log/b ./logs")).unwrap();
    assert_eq!(r.len(), 2);
    let (_, r) = rsync_remotes(&words("-a -- -odd-name box:dst/")).unwrap();
    assert_eq!(r, [(3, "dst/".to_string())]);
    // 空白的路徑照 rsync 的 -e 規則加單引號。/ A path with a space, quoted the way rsync's -e reads it.
    let argv = rsync_argv(&words("a box:b"), &[(1, "b".into())], std::path::Path::new("/Users/J Doe/c'f.conf"), "box", &[]);
    assert_eq!(argv[1], "ssh -F '/Users/J Doe/c''f.conf'");
}

#[test]
fn rsync_refuses_what_would_bypass_telepy() {
    let refused = |s: &str| rsync_remotes(&s.split(' ').map(String::from).collect::<Vec<_>>()).unwrap_err().to_string();
    assert!(refused("-a -e ssh ./x box:y").contains("sets rsync's -e itself"));
    assert!(refused("-ave ssh ./x box:y").contains("sets rsync's -e itself"));
    assert!(refused("--rsh=ssh ./x box:y").contains("sets rsync's -e itself"));
    assert!(refused("./x box::module").contains("daemon module"));
    assert!(refused("./x rsync://box/m").contains("daemon address"));
    assert!(refused("-a ./x ./y").contains("remote side"));
    assert!(refused("box:a nas:b").contains("same tunnel"));
}

#[test]
fn ssh_passes_every_kind_of_forward_on() {
    let c = Cli::try_parse_from(["telepy", "ssh", "box@pi", "-N", "-L", "8080:localhost:80", "-L", "15432:localhost:5432", "-R", "9000:localhost:3000", "-D", "1080"]).unwrap();
    let Cmd::Ssh(a) = c.command else { panic!("not ssh") };
    assert_eq!(forward_args(&a), ["-N", "-L", "8080:localhost:80", "-L", "15432:localhost:5432", "-R", "9000:localhost:3000", "-D", "1080"]);
    let c = Cli::try_parse_from(["telepy", "ssh", "box", "--", "uptime"]).unwrap();
    let Cmd::Ssh(a) = c.command else { panic!("not ssh") };
    assert!(forward_args(&a).is_empty(), "a plain shell or command forwards nothing");
}

/// `doctor` 的「現在」：記錄在 30 分鐘內 = 網頁 port，過了或沒有 = SSH 的 port。
/// `doctor`'s "right now": a stamp within 30 minutes = the web port; older or none = the SSH port.
#[test]
fn right_now_reads_the_memory() {
    let now = 1_800_000_000;
    assert!(right_now_text("t:24242", None, now).starts_with("the SSH port t:24242"));
    assert!(right_now_text("t:24242", Some(now - 1800), now).starts_with("the SSH port"), "30 minutes on, the SSH port is first again");
    let web = right_now_text("t:24242", Some(now - 60), now);
    assert!(web.starts_with("the web port: the SSH port t:24242 didn't answer at ") && web.contains("tried first again after"), "{web}");
}

/// 每個指令預設都是 auto；`--fallback` 還收（舊腳本），但不再影響寫出來的那一行；`--via web` 只帶網址。
/// Every command defaults to auto; `--fallback` is still accepted (older scripts) but changes nothing written;
/// `--via web` carries only the URL.
#[test]
fn a_config_file_that_cannot_be_read_is_not_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_or_empty(&dir.path().join("missing")).unwrap(), "", "missing = empty");
    let bad = dir.path().join("latin1");
    std::fs::write(&bad, b"Host caf\xe9\n").unwrap();
    let e = read_or_empty(&bad).unwrap_err().to_string();
    assert!(e.contains("nothing was changed"), "{e}");
    assert!(read_or_empty(dir.path()).is_err(), "a directory is not an empty file");
}

#[test]
fn config_files_are_replaced_whole_and_links_stay_links() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("config");
    write_owner_only(&plain, "one\n").unwrap();
    write_owner_only(&plain, "two\n").unwrap();
    assert_eq!(std::fs::read_to_string(&plain).unwrap(), "two\n");
    let left: Vec<String> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["config"], "no temp file is left behind");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&plain).unwrap().permissions().mode() & 0o777, 0o600);
        // dotfiles 的連結：寫的是它指到的檔，連結還在。/ A dotfiles link: its target is written, the link stays.
        let real = dir.path().join("dotfiles-ssh-config");
        std::fs::write(&real, "old\n").unwrap();
        let link = dir.path().join("linked");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_owner_only(&link, "new\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new\n");
        // 寫不進去：原檔不動，暫存檔不留。/ A write that fails leaves the file and no temp file.
        let ro = dir.path().join("ro");
        std::fs::create_dir(&ro).unwrap();
        std::fs::write(ro.join("config"), "keep\n").unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(write_owner_only(&ro.join("config"), "lost\n").is_err());
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(std::fs::read_to_string(ro.join("config")).unwrap(), "keep\n");
        assert_eq!(std::fs::read_dir(&ro).unwrap().count(), 1);
    }
}

#[test]
#[cfg(unix)]
fn links_are_never_written_through_by_accident() {
    let dir = tempfile::tempdir().unwrap();
    // .bak 是連結：先拿掉，指到的檔不動。/ A .bak that is a link: removed first, its target untouched.
    let other = dir.path().join("dotfiles-config");
    std::fs::write(&other, "mine\n").unwrap();
    let cfg = dir.path().join("config");
    std::os::unix::fs::symlink(&other, dir.path().join("config.bak")).unwrap();
    write_backup(&cfg, "old\n").unwrap();
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine\n");
    assert_eq!(std::fs::read_to_string(dir.path().join("config.bak")).unwrap(), "old\n");
    // 指向不存在的檔的連結：不是空檔，也不會被一般的檔蓋掉。/ A link to a missing file: not empty, never replaced.
    let dangling = dir.path().join("dangling");
    std::os::unix::fs::symlink(dir.path().join("nowhere"), &dangling).unwrap();
    assert!(read_or_empty(&dangling).is_err());
    assert!(write_owner_only(&dangling, "x").is_err());
    assert!(std::fs::symlink_metadata(&dangling).unwrap().file_type().is_symlink());
}

#[test]
fn config_install_via_and_the_carrier_fallback() {
    let via = |argv: &[&str]| match Cli::try_parse_from(argv).unwrap().command {
        Cmd::Config(ConfigArgs { action: ConfigAction::Install { via, fallback, .. } }) => (via, fallback),
        _ => panic!("not config install"),
    };
    // 沒給 --via：新裝的用 auto，裝過的照檔頭記的（`config_cmd`）。/ No --via: auto for a new install, the header's for an existing one.
    assert_eq!(via(&["telepy", "config", "install", "--all"]), (None, None));
    for argv in [&["telepy", "ssh", "box"][..], &["telepy", "scp", "a", "box:b"], &["telepy", "sftp", "box"], &["telepy", "forward", "box", "nas:80"], &["telepy", "rsync", "a", "box:b"]] {
        let c = Cli::try_parse_from(argv).unwrap_or_else(|e| panic!("{argv:?}: {e}"));
        let v = match c.command {
            Cmd::Ssh(a) => a.opts.via,
            Cmd::Scp(a) => a.opts.via,
            Cmd::Sftp(a) => a.opts.via,
            Cmd::Forward(a) => a.opts.via,
            Cmd::Rsync(a) => a.via,
            _ => unreachable!(),
        };
        assert_eq!(v, "auto", "{argv:?}");
    }
    let auto = proxy_for("telepy", "wss://t/ws/gateway/", Some("t:24242"), "auto", "https://t");
    assert_eq!(auto, "telepy _carrier --url wss://t/ws/gateway/ --tcp t:24242 --prefer ssh --server https://t");
    assert_eq!(proxy_for("telepy", "wss://t/ws/gateway/", Some("t:24242"), "web", "https://t"), "telepy _carrier --url wss://t/ws/gateway/ --server https://t", "web only: no SSH port to fall back to");
    assert!(Cli::try_parse_from(["telepy", "config", "fallback", "always"]).is_ok(), "the hidden subcommand still parses, to say it is gone");
    assert_eq!(via(&["telepy", "config", "install", "box", "--via", "web"]), (Some("web".to_string()), None));
    assert_eq!(via(&["telepy", "config", "install", "--all", "--via", "web", "--fallback", "always"]), (Some("web".to_string()), Some("always".to_string())));
    assert_eq!(via(&["telepy", "config", "install", "--all", "--via", "auto"]), (Some("auto".to_string()), None));
    let Cmd::Config(ConfigArgs { action: ConfigAction::Update { check, json, take_over } }) = Cli::try_parse_from(["telepy", "config", "update", "--check"]).unwrap().command else { panic!("not config update") };
    assert_eq!((check, json, take_over), (true, false, false));
    let Cmd::Config(ConfigArgs { action: ConfigAction::Remove { tunnels, all } }) = Cli::try_parse_from(["telepy", "config", "remove", "nas", "pi"]).unwrap().command else { panic!("not config remove") };
    assert_eq!((tunnels, all), (vec!["nas".to_string(), "pi".to_string()], false));
    let Cmd::Config(ConfigArgs { action: ConfigAction::Install { take_over, .. } }) = Cli::try_parse_from(["telepy", "config", "install", "--all", "--take-over"]).unwrap().command else { panic!("not config install") };
    assert!(take_over);
    assert!(Cli::try_parse_from(["telepy", "config", "install", "--all", "--via", "carrier-pigeon"]).is_err());
    let Cmd::Carrier(a) = Cli::try_parse_from(["telepy", "_carrier", "--url", "wss://t/ws/gateway/", "--server", "https://t"]).unwrap().command else { panic!("not _carrier") };
    assert_eq!((a.fallback, a.prefer.as_str()), (None, "web"));
    let Cmd::Carrier(a) = Cli::try_parse_from(["telepy", "_carrier", "--url", "wss://t/ws/gateway/", "--tcp", "t:22", "--prefer", "ssh", "--server", "https://t"]).unwrap().command else { panic!("not _carrier") };
    assert_eq!(a.prefer, "ssh");
}

#[test]
fn os_lines_put_the_guess_first_and_the_heaviest_clues_next() {
    let os = serde_json::json!({
        "family": "windows", "name": "Windows 11 23H2 (build 22631)", "confidence": "high", "nmap": "absent",
        "evidence": [
            {"source": "ttl", "text": "ping TTL 128: starts at 128 (Windows), 0 hop(s) away", "weight": 1},
            {"source": "smb", "text": "SMB on port 445: Windows 10.0 build 22631", "weight": 5},
            {"source": "ssh", "text": "SSH greeting: OpenSSH_9.8 (no distribution tag)", "weight": 0}
        ],
        "conflict": ["linux"]
    });
    let lines: Vec<String> = os_lines(&os).iter().map(|l| l.replace(|c: char| c == '\x1b', "")).collect();
    assert!(lines[0].contains("Windows 11 23H2 (build 22631) (high confidence)"), "{lines:?}");
    assert!(lines[1].contains("• SMB on port 445") && lines[2].contains("• ping TTL") && lines[3].contains("· SSH greeting"), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("point to linux instead")));
    assert!(lines.last().unwrap().contains("no nmap on the device"));
    let none = os_lines(&serde_json::json!({"confidence": "none", "evidence": [], "nmap": "unprivileged"}));
    assert!(none[0].contains("Nothing conclusive."));
}

#[test]
fn lan_map_draws_the_addresses() {
    let hosts = vec![
        json!({"address": "192.168.1.1", "gateway": true}),
        json!({"address": "192.168.1.20"}),
        json!({"address": "192.168.1.30", "missing": true}),
        json!({"address": "localhost", "own": true, "source": "self"}),
    ];
    let plain = |c: char| c.to_string();
    let lines = lan_map_lines(&["192.168.1.0/24".to_string()], &hosts, &["192.168.1.10".to_string()], &plain);
    assert_eq!(lines[0], "192.168.1.0/24  3 used, 250 free");
    assert_eq!(lines[1], "   .0 - G . . . . . . . . D . . . . .");
    assert_eq!(lines[2], "  .16 . . . . # . . . . . . . . . x .", "20 is a host, 30 was not seen this time");
    assert_eq!(lines[16], " .240 . . . . . . . . . . . . . . . -");
    assert!(lines.last().unwrap().starts_with("# host  G gateway"));
    // 比 /24 小的網段只畫它那一段。/ A network smaller than a /24 draws only its part.
    let part = lan_map_lines(&["192.168.1.64/27".to_string()], &[], &[], &plain);
    assert_eq!(part[0], "192.168.1.64/27  0 used, 30 free");
    assert_eq!(part[1], "   .0");
    assert_eq!(part[5], "  .64 - . . . . . . . . . . . . . . .");
    // 沒有掃描紀錄：主機所在的 /24。/ No scan record: the hosts' /24.
    let derived = lan_map_lines(&[], &hosts, &[], &plain);
    assert!(derived[0].starts_with("192.168.1.0/24  3 used"), "{derived:?}");
    assert_eq!(lan_map_lines(&[], &[], &[], &plain), vec!["No scanned network or LAN hosts yet.".to_string()]);
}

#[test]
fn lan_labels_and_notes() {
    assert_eq!(lan_note(&json!({"labels": ["prod", "rack-2"], "since_last": null})), "#prod, #rack-2");
    let lines = lan_show_lines(&json!({"address": "10.0.0.5", "labels": ["prod"], "notes": "rack 2\nUPS left", "services": [], "web": []}));
    let via = lan_show_lines(&json!({"address": "10.0.0.5", "also_via": [{"tunnel_id": 4, "tunnel_name": "garage-nas", "host_id": 9, "address": "10.0.0.5"}, {"tunnel_id": 5, "tunnel_name": "attic-pi", "host_id": 12, "address": "10.0.0.5"}]}));
    assert!(via.contains(&"  also reachable through: garage-nas, attic-pi".to_string()), "{via:?}");
    assert!(!lines.iter().any(|l| l.contains("also reachable")), "nothing without other paths");
    assert!(lines.contains(&"  labels: prod".to_string()), "{lines:?}");
    assert!(lines.contains(&"  note: rack 2".to_string()) && lines.contains(&"        UPS left".to_string()), "{lines:?}");
}

#[test]
fn lan_schedule_words() {
    assert_eq!(parse_every("6h").unwrap(), 21_600);
    assert_eq!(parse_every("1W").unwrap(), 604_800);
    assert_eq!(parse_every("off").unwrap(), 0);
    assert!(parse_every("90m").is_err());
    let off = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    let sched = json!({"every_secs": 21600, "next_at": "2026-11-03T10:00:00+00:00", "by": "alice", "last_error": null});
    assert_eq!(lan_schedule_line(&sched, off).unwrap(), "Rescans every 6 hours, next 2026-11-03 18:00 (set by alice).");
    assert_eq!(lan_schedule_line(&Value::Null, off), None);
    assert_eq!(lan_note(&json!({"watched": true, "since_last": null})), "watched");
}

#[test]
fn lan_notes_changes_and_the_scan_line() {
    let h = json!({"own": false, "gateway": true, "missing": false, "since_last": {"new": false, "opened": [443], "closed": [80]}});
    assert_eq!(lan_note(&h), "gateway, +443 -80");
    assert_eq!(lan_note(&json!({"own": true, "since_last": null})), "this device");
    assert_eq!(lan_note(&json!({"missing": true, "since_last": null})), "not seen");
    assert_eq!(lan_note(&json!({"since_last": {"new": true, "opened": [], "closed": []}})), "new");
    assert_eq!(lan_changes_line(&Value::Null), None);
    assert_eq!(lan_changes_line(&json!({"new": [], "gone": [], "changed": []})).unwrap(), "Nothing changed since the previous scan.");
    let c = json!({"new": ["10.0.0.9"], "gone": ["10.0.0.3"], "changed": [{"address": "10.0.0.2", "opened": [443], "closed": [80]}]});
    assert_eq!(lan_changes_line(&c).unwrap(), "Since the previous scan: 1 new (10.0.0.9); 1 not seen (10.0.0.3); ports changed on 1 (10.0.0.2 +443 -80).");
    let many: Vec<String> = (1..=10).map(|i| format!("10.0.0.{i}")).collect();
    assert!(lan_changes_line(&json!({"new": many, "gone": [], "changed": []})).unwrap().contains("10.0.0.8 +2 more"));
    let off = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    let lan = json!({"networks": ["192.168.1.0/24"], "gateway": "192.168.1.1", "scanned_at": "2026-11-03T06:05:00+00:00"});
    assert_eq!(lan_meta_line(&lan, off).unwrap(), "Last scan 2026-11-03 14:05 of 192.168.1.0/24, gateway 192.168.1.1.");
    assert_eq!(lan_meta_line(&Value::Null, off), None);
}

#[test]
fn resolves_names_ids_and_both_account_orders() {
    let tunnels = vec![json!({"id": 3, "host_friendly_name": "box"}), json!({"id": 9, "host_friendly_name": "nas"})];
    assert_eq!(resolve(&tunnels, "box").unwrap().0["id"], 3);
    assert_eq!(resolve(&tunnels, "9").unwrap().0["id"], 9);
    let (t, a) = resolve(&tunnels, "box@pi").unwrap();
    assert_eq!((t["id"].as_i64(), a.as_deref()), (Some(3), Some("pi")));
    let (t, a) = resolve(&tunnels, "pi@nas").unwrap();
    assert_eq!((t["id"].as_i64(), a.as_deref()), (Some(9), Some("pi")));
    assert!(resolve(&tunnels, "nope").unwrap_err().to_string().contains("box, nas"));
}

#[test]
fn command_lines_and_slugs() {
    assert_eq!(command_line(&["uname".into(), "-a".into()]), "uname -a");
    assert_eq!(server_slug("https://t.example:8443"), "t.example_8443");
}

#[test]
fn clap_definition_is_valid() {
    use clap::CommandFactory;
    Cli::command().debug_assert();
    let c = Cli::try_parse_from(["telepy", "exec", "box@pi", "--", "uname", "-a"]).unwrap();
    match c.command {
        Cmd::Exec(e) => assert_eq!((e.targets, e.command), (vec!["box@pi".to_string()], vec!["uname".to_string(), "-a".to_string()])),
        other => panic!("{other:?}"),
    }
    let c = Cli::try_parse_from(["telepy", "exec", "--label", "env=prod", "--", "uptime"]).unwrap();
    assert!(matches!(c.command, Cmd::Exec(ref e) if e.label == ["env=prod"]));
    // `browse <tunnel> [url]` 或子命令。/ `browse <tunnel> [url]` or a subcommand.
    let c = Cli::try_parse_from(["telepy", "browse", "ports", "box@pi"]).unwrap();
    assert!(matches!(c.command, Cmd::Browse(BrowseArgs { action: Some(BrowseAction::Ports { ref target }), .. }) if target == "box@pi"));
    let rows = port_rows(&[
        json!({"port": 3000, "web": "seen", "url": "http://localhost:3000/", "title": "Grafana", "proto": "http", "loopback_only": true}),
        json!({"port": 5173, "web": "maybe", "url": "http://localhost:5173/", "title": null, "proto": null, "loopback_only": false}),
        json!({"port": 22, "web": "no", "url": null, "title": null, "proto": "ssh", "loopback_only": false}),
        json!({"port": 5432, "web": "no", "url": null, "title": null, "proto": null, "loopback_only": true}),
        json!({"port": 8006, "web": "seen", "url": "http://localhost:8006/", "title": "noVNC", "proto": null, "loopback_only": false, "guess": false, "check": "page"}),
        json!({"port": 8443, "web": "usual", "url": "https://localhost:8443/", "title": null, "proto": null, "loopback_only": false, "guess": true, "check": "silent"}),
        json!({"port": 9443, "web": "usual", "url": "https://localhost:9443/", "title": null, "proto": null, "loopback_only": false, "guess": true}),
    ]);
    assert_eq!(rows[0], ["3000", "http://localhost:3000/", "Grafana, localhost only"]);
    assert_eq!(rows[1], ["5173", "http://localhost:5173/", "may be a web page"]);
    assert_eq!(rows[2], ["22", "-", "ssh"]);
    assert_eq!(rows[3], ["5432", "-", "not a web page, localhost only"]);
    // 確認過：8006 其實是 noVNC（http）；8443 沒回應、網址還是猜的；9443 來不及確認（10 秒用完）。
    // Checked: 8006 is really noVNC (http); 8443 answered nothing and its URL is a guess; 9443 ran out of time.
    assert_eq!(rows[4], ["8006", "http://localhost:8006/", "noVNC"]);
    assert_eq!(rows[5], ["8443", "https://localhost:8443/", "usually a web page, nothing answered, URL guessed"]);
    assert_eq!(rows[6], ["9443", "https://localhost:9443/", "usually a web page, URL guessed"]);
    let c = Cli::try_parse_from(["telepy", "browse", "box@pi", "http://192.168.1.1"]).unwrap();
    assert!(matches!(c.command, Cmd::Browse(ref b) if b.action.is_none() && b.target.as_deref() == Some("box@pi") && b.url.as_deref() == Some("http://192.168.1.1")));
    let c = Cli::try_parse_from(["telepy", "browse", "shot", "aib_1", "-o", "x.png"]).unwrap();
    assert!(matches!(c.command, Cmd::Browse(BrowseArgs { action: Some(BrowseAction::Shot { ref id, .. }), .. }) if id.as_deref() == Some("aib_1")));
    let c = Cli::try_parse_from(["telepy", "browse", "type", "aib_1", "#q", "weather", "--enter"]).unwrap();
    assert!(matches!(c.command, Cmd::Browse(BrowseArgs { action: Some(BrowseAction::Type { enter: true, show: false, .. }), .. })));
    let c = Cli::try_parse_from(["telepy", "lan", "add", "box", "192.168.1.9", "--label", "nas", "--port", "2222"]).unwrap();
    assert!(matches!(c.command, Cmd::Lan(LanArgs { action: LanAction::Add { port: Some(2222), .. } })));
}

#[test]
fn api_activity_arguments() {
    let parse = |args: &[&str]| Cli::try_parse_from([&["telepy", "api"], args].concat());
    let c = parse(&["activity", "--api-token", "ci", "--status", "4XX", "--method", "post", "--since", "2h", "-f", "--json"]).unwrap();
    match c.command {
        Cmd::Api(ApiArgs { action: ApiAction::Activity(a) }) => {
            assert_eq!((a.api_token.as_deref(), a.status.as_deref(), a.method.as_deref(), a.since.as_deref()), (Some("ci"), Some("4xx"), Some("POST"), Some("2h")));
            assert!(a.follow && a.json && !a.all);
            assert_eq!(a.limit, 50);
        }
        other => panic!("{other:?}"),
    }
    assert!(parse(&["activity", "--status", "teapot"]).is_err());
    assert!(parse(&["activity", "--method", "HEAD"]).is_err());
    assert!(parse(&["activity", "--limit", "1001"]).is_err());
    assert!(parse(&["activity", "--limit", "0"]).is_err());
    assert!(matches!(parse(&["activity", "--all", "--user", "bob", "--limit", "1000"]).unwrap().command, Cmd::Api(ApiArgs { action: ApiAction::Activity(ActivityArgs { all: true, limit: 1000, .. }) })));
    assert!(matches!(parse(&["tokens", "--json"]).unwrap().command, Cmd::Api(ApiArgs { action: ApiAction::Tokens { json: true } })));
    // 全域的 --token（登入用）照舊能跟 api 一起用。/ The global sign-in --token still works with it.
    let c = Cli::try_parse_from(["telepy", "--token", "tpt_x", "api", "activity"]).unwrap();
    assert_eq!(c.token.as_deref(), Some("tpt_x"));
}

#[test]
fn hosts_by_id_address_or_label_and_escaping() {
    let hosts = vec![json!({"id": 4, "address": "192.168.1.4", "label": "NAS"}), json!({"id": 7, "address": "192.168.1.7", "label": null})];
    assert_eq!(find_host(&hosts, "7").unwrap()["id"], 7);
    assert_eq!(find_host(&hosts, "192.168.1.4").unwrap()["id"], 4);
    assert_eq!(find_host(&hosts, "nas").unwrap()["id"], 4);
    assert!(find_host(&hosts, "printer").is_none());
    assert_eq!(url_escape("div.main > a"), "div.main%20%3E%20a");
}

/// 轉接的測試：一個接聽中的轉接，第 i 條連線跑 `make(i)` 給的指令（代替 ssh）；回傳位址、通行碼與開過幾個指令。
/// For the bridge tests: a listening bridge whose i-th connection runs the command `make(i)` gives (in place of ssh);
/// returns the address, the token and how many commands were started.
#[cfg(unix)]
fn test_bridge(make: impl Fn(usize) -> Command + Send + Sync + 'static) -> (std::net::SocketAddr, Vec<u8>, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    test_bridge_with(false, make)
}

/// 同上，可以指定 `no_tcp`（裝置的 sshd 限制了轉送）。/ The same, with `no_tcp` (the device's sshd limits forwarding) chosen.
#[cfg(unix)]
fn test_bridge_with(no_tcp: bool, make: impl Fn(usize) -> Command + Send + Sync + 'static) -> (std::net::SocketAddr, Vec<u8>, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let token = vec![7u8; 32];
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (expected, count) = (token.clone(), started.clone());
    std::thread::spawn(move || serve_agent_bridge(listener, expected, move || make(count.fetch_add(1, std::sync::atomic::Ordering::SeqCst)), no_tcp));
    (addr, token, started)
}

/// `sh -c <script>`。/ `sh -c <script>`.
#[cfg(unix)]
fn sh(script: &str) -> Command {
    let mut c = Command::new("sh");
    c.arg("-c").arg(script);
    c
}

/// 先把自己的 pid 寫進 `pid`（寫好再改名，讀的那頭不會讀到一半），再跑 `then`。/ Write its own pid to `pid`
/// first (written, then renamed, so the reader never sees half of it), then run `then`.
#[cfg(unix)]
fn sh_with_pid(pid: &std::path::Path, then: &str) -> Command {
    sh(&format!("echo $$ > '{0}.tmp' && mv '{0}.tmp' '{0}'; {then}", pid.display()))
}

#[cfg(unix)]
fn bridge_conn(addr: std::net::SocketAddr, token: &[u8]) -> std::net::TcpStream {
    use std::io::Write;
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.write_all(token).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// 等 `pid` 檔出現並讀出它。/ Wait for the `pid` file and read it.
#[cfg(unix)]
fn read_pid(pid: &std::path::Path) -> i32 {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(n) = std::fs::read_to_string(pid).ok().and_then(|t| t.trim().parse().ok()) {
            return n;
        }
        assert!(std::time::Instant::now() < until, "the command never wrote its pid");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 這個程序還在不在（`kill(pid, 0)`；已經被回收的才算不在，殭屍還算在）。
/// Whether the process is still there (`kill(pid, 0)`; only a reaped one is gone, a zombie still counts).
#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(unix)]
fn gone_within(pid: i32, wait: Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    while std::time::Instant::now() < until {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// 「ssh」不理 stdin、永遠不走（像網路卡住的 ssh）：引擎放掉連線時它被結束並回收，下一條連線照樣有人服務。
/// 以前接聽迴圈一次只處理一條，卡在等這個 ssh，後面每一條都沒人理。
/// An "ssh" that ignores stdin and never leaves (like ssh on a stuck network) is ended and reaped when the engine
/// lets the connection go, and the next connection is still served. The accept loop used to serve one at a time and
/// sat waiting on that ssh, so nothing after it was answered.
#[cfg(unix)]
#[test]
fn a_stuck_ssh_is_ended_and_the_next_connection_is_served() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let pf = pid_file.clone();
    let (addr, token, _) = test_bridge(move |i| if i == 0 { sh_with_pid(&pf, "exec sleep 600") } else { sh("echo second") });
    let first = bridge_conn(addr, &token);
    let pid = read_pid(&pid_file);
    assert!(alive(pid), "the stuck ssh runs while its connection is open");
    drop(first);
    assert!(gone_within(pid, Duration::from_secs(5)), "the stuck ssh is ended and reaped once the engine lets go");
    let mut second = bridge_conn(addr, &token);
    let mut got = String::new();
    second.read_to_string(&mut got).unwrap();
    assert_eq!(got, format!("second\n\n{}\n", telepy_carrier::agent::NONE_LINE), "the second one ran (and, ending with no agent, was answered for)");
}

/// 引擎一次只用一條：新的一條起來，上一條就被關掉、它的 ssh 結束並回收。
/// The engine uses one at a time: when a new connection is up the previous one is closed and its ssh ended and reaped.
#[cfg(unix)]
#[test]
fn a_new_connection_replaces_the_previous_one() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let pf = pid_file.clone();
    let (addr, token, _) = test_bridge(move |i| if i == 0 { sh_with_pid(&pf, "exec sleep 600") } else { sh("echo second") });
    let mut first = bridge_conn(addr, &token);
    let pid = read_pid(&pid_file);
    let mut second = bridge_conn(addr, &token);
    let mut rest = Vec::new();
    assert!(first.read_to_end(&mut rest).is_ok(), "the first connection ends instead of timing out");
    assert!(gone_within(pid, Duration::from_secs(5)), "and its ssh is ended and reaped");
    let mut got = String::new();
    second.read_to_string(&mut got).unwrap();
    assert_eq!(got, format!("second\n\n{}\n", telepy_carrier::agent::NONE_LINE), "the second one ran (and, ending with no agent, was answered for)");
}

/// 「ssh」不讀 stdin、管子也塞滿了：往它寫的那一邊卡在寫入，看不到引擎已經走了。下一條連線照樣把它整個收掉。
/// An "ssh" that reads no stdin, with its pipe full: the side writing to it is stuck in the write and cannot see that
/// the engine left. The next connection still ends the whole of it.
#[cfg(unix)]
#[test]
fn an_ssh_with_a_full_stdin_is_still_replaced() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let pf = pid_file.clone();
    let (addr, token, _) = test_bridge(move |i| if i == 0 { sh_with_pid(&pf, "exec sleep 600") } else { sh("echo second") });
    let first = bridge_conn(addr, &token);
    let pid = read_pid(&pid_file);
    // 寫到塞住為止（管子 + socket 的緩衝都滿了）；寫入失敗就是這條被收掉了。
    // Write until it blocks (the pipe's and the sockets' buffers full); a failed write means this one was ended.
    let mut writer = first.try_clone().unwrap();
    let written = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let progress = written.clone();
    let filler = std::thread::spawn(move || {
        let chunk = vec![0u8; 16 * 1024];
        while writer.write_all(&chunk).is_ok() {
            progress.fetch_add(chunk.len(), std::sync::atomic::Ordering::SeqCst);
        }
    });
    // 等到寫不動為止（寫過一些、而且半秒沒有進展）：socket 塞滿表示轉接那頭沒在讀，也就是卡在寫 ssh 的 stdin。
    // Wait until writing stalls (something written, then no progress for half a second): full sockets mean the
    // bridge is not reading, i.e. it is stuck writing ssh's stdin.
    let until = std::time::Instant::now() + Duration::from_secs(10);
    let mut last = usize::MAX;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = written.load(std::sync::atomic::Ordering::SeqCst);
        if now == last && now > 0 {
            break;
        }
        assert!(std::time::Instant::now() < until, "writing never stalled ({now} bytes)");
        last = now;
    }
    let mut second = bridge_conn(addr, &token);
    assert!(gone_within(pid, Duration::from_secs(5)), "the ssh with a full stdin is ended and reaped");
    let mut got = String::new();
    second.read_to_string(&mut got).unwrap();
    assert_eq!(got, format!("second\n\n{}\n", telepy_carrier::agent::NONE_LINE), "the second one ran (and, ending with no agent, was answered for)");
    drop(first);
    filler.join().unwrap();
}

/// 裝置上的指令跑完了卻沒有 agent（Windows 的 cmd 跑不了找 carrier 的 `sh`）：轉接替它說 `NONE_LINE`，引擎就不再
/// 每 2 秒登入一次；ssh 自己失敗（255）還是當作斷線，照舊再連。登入時的雜訊照樣邊讀邊交出去。
/// A device-side command that ran to its end with no agent (Windows' cmd cannot run the `sh` that looks for the
/// carrier): the bridge says `NONE_LINE` for it, and the engine stops logging in every 2 s; ssh's own failure (255) is
/// still a dropped link, connected again as before. Login noise is still handed on as it comes.
#[cfg(unix)]
#[test]
fn a_device_command_that_ends_without_an_agent_is_answered_for() {
    use std::io::{BufRead, Read};
    use telepy_carrier::agent::NONE_LINE;
    let (addr, token, started) = test_bridge(|i| match i {
        0 => sh("echo \"'exec' is not recognized as an internal or external command\" >&2; echo motd; exit 1"),
        _ => sh("echo motd; exit 255"),
    });
    let mut windows = String::new();
    bridge_conn(addr, &token).read_to_string(&mut windows).unwrap();
    assert_eq!(windows, format!("motd\n\n{NONE_LINE}\n"));
    let mut dropped = String::new();
    bridge_conn(addr, &token).read_to_string(&mut dropped).unwrap();
    assert_eq!(dropped, "motd\n", "ssh's own failure: no answer, the engine connects again");
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 2);
    // 雜訊不被攔到結束：開場前的那行馬上就到。/ Noise is not held to the end: the line before the opening arrives at once.
    let (addr, token, _) = test_bridge(|_| sh("echo motd; exec sleep 600"));
    let mut first = String::new();
    std::io::BufReader::new(bridge_conn(addr, &token)).read_line(&mut first).unwrap();
    assert_eq!(first, "motd\n");
}

/// carrier 這次已經打過招呼：之後開場前就結束的（暫時起不來）當作斷線、照舊再試，不替裝置說「沒有」。
/// The carrier already greeted during this VPN: a later one ending before its opening (failing to start for a while) is
/// a dropped link, tried again, never answered for as "none".
#[cfg(unix)]
#[test]
fn after_a_greeting_an_early_end_is_only_a_dropped_link() {
    use std::io::Read;
    use telepy_carrier::agent::HELLO_LINE;
    let (addr, token, _) = test_bridge(move |i| if i == 0 { sh(&format!("echo '{HELLO_LINE}'; exit 0")) } else { sh("echo busy >&2; exit 1") });
    let mut first = String::new();
    bridge_conn(addr, &token).read_to_string(&mut first).unwrap();
    assert_eq!(first, format!("{HELLO_LINE}\n"));
    let mut later = String::new();
    bridge_conn(addr, &token).read_to_string(&mut later).unwrap();
    assert_eq!(later, "", "no answer: the engine connects again");
}

/// sshd 限制了轉送（`no_tcp`）時也一樣：受限 shell 把被擋的指令原樣印出（裡面有 `TELEPY-AGENT-NONE` 那幾個字，但不是
/// 獨立一行），結束碼 1 → 轉接替它說 `NONE_LINE`。
/// The same with sshd limiting forwarding (`no_tcp`): a restricted shell prints the refused command back (with the
/// words `TELEPY-AGENT-NONE` in it, but not as a line of its own) and exits 1 → the bridge says `NONE_LINE` for it.
#[cfg(unix)]
#[test]
fn a_restricted_shell_echoing_the_finder_is_answered_for() {
    use std::io::Read;
    use telepy_carrier::agent::NONE_LINE;
    let echoed = format!("rbash: exec: restricted: echo {NONE_LINE}");
    let line = echoed.clone();
    let (addr, token, _) = test_bridge_with(true, move |_| sh(&format!("echo '{line}'; exit 1")));
    let mut got = String::new();
    bridge_conn(addr, &token).read_to_string(&mut got).unwrap();
    assert_eq!(got, format!("{echoed}\n\n{NONE_LINE}\n"));
}

/// ssh 起不來：這條連線馬上被關掉（引擎會再連），而不是一直開著等一個不會來的開場。
/// An ssh that cannot start: this connection is closed at once (the engine connects again) instead of left open
/// waiting for an opening that never comes.
#[cfg(unix)]
#[test]
fn an_ssh_that_cannot_start_closes_the_connection() {
    use std::io::Read;
    let (addr, token, started) = test_bridge(|_| Command::new("/nonexistent/telepy-test-ssh"));
    let mut conn = bridge_conn(addr, &token);
    let mut rest = Vec::new();
    assert!(conn.read_to_end(&mut rest).is_ok() && rest.is_empty(), "closed at once, nothing sent");
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// 通行碼不對的連線不開 ssh，也不影響正在用的那條。/ A connection with the wrong token starts no ssh and leaves the one in use alone.
#[cfg(unix)]
#[test]
fn a_wrong_token_changes_nothing() {
    use std::io::{BufRead, Read, Write};
    let (addr, token, started) = test_bridge(|_| sh("echo ready; read x; echo \"first:$x\""));
    let first = bridge_conn(addr, &token);
    let mut lines = std::io::BufReader::new(first.try_clone().unwrap());
    let mut ready = String::new();
    lines.read_line(&mut ready).unwrap();
    assert_eq!(ready, "ready\n", "the first connection is up before the stranger comes");
    let mut stranger = bridge_conn(addr, &[0u8; 32]);
    let mut nothing = Vec::new();
    assert!(stranger.read_to_end(&mut nothing).is_ok() && nothing.is_empty());
    (&first).write_all(b"go\n").unwrap();
    let mut rest = String::new();
    lines.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, format!("first:go\n\n{}\n", telepy_carrier::agent::NONE_LINE));
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1, "only the right token started a command");
}

/// 通行碼的期限是整體的：一個位元組一個位元組慢慢送，也在期限到時被放掉。
/// The token's deadline is for the whole: trickling a byte at a time is still let go when it runs out.
#[test]
fn a_trickled_token_runs_out_of_time() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    let trickle = std::thread::spawn(move || {
        for _ in 0..32 {
            if client.write_all(&[7]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    let started = std::time::Instant::now();
    let mut got = [0u8; 32];
    assert!(!read_within(&mut server, &mut got, Duration::from_millis(400)));
    assert!(started.elapsed() < Duration::from_secs(2), "let go at the deadline, not after the last byte");
    drop(server);
    trickle.join().unwrap();
}

/// 較舊的連線（半路耽擱了，引擎早就放棄它）不能取代已經在用的較新那條：它收掉自己。
/// An older connection (delayed on the way, long given up by the engine) never replaces the newer one in use: it ends itself.
#[cfg(unix)]
#[test]
fn an_older_connection_never_replaces_a_newer_one() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let (newer_pid, older_pid) = (dir.path().join("newer"), dir.path().join("older"));
    // 已經在用的較新那條（第 5 條）。/ The newer one already in use (the 5th).
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let _newer_client = std::net::TcpStream::connect(addr).unwrap();
    let (newer_sock, _) = listener.accept().unwrap();
    let newer_child = sh_with_pid(&newer_pid, "exec sleep 600").spawn().unwrap();
    let (newer_done, newer_rang) = std::sync::mpsc::channel();
    let newer_child = std::sync::Arc::new(std::sync::Mutex::new(newer_child));
    let shared = std::sync::Arc::new(BridgeShared { current: std::sync::Mutex::new(Some(BridgeLink { seq: 5, sock: newer_sock, child: newer_child.clone(), done: newer_done })), pending: std::sync::atomic::AtomicUsize::new(1), ..Default::default() });
    // 較舊的第 3 條這時才來。/ The older 3rd arrives only now.
    let mut older_client = std::net::TcpStream::connect(addr).unwrap();
    let (older_sock, _) = listener.accept().unwrap();
    older_client.write_all(&[7u8; 32]).unwrap();
    older_client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let op = older_pid.clone();
    agent_bridge_conn(3, older_sock, &[7u8; 32], &shared, &move || sh_with_pid(&op, "exec sleep 600"), false);
    let mut rest = Vec::new();
    assert!(older_client.read_to_end(&mut rest).is_ok(), "the older connection is closed");
    // 它的 ssh 在函式返回前就被收掉並回收了（可能快到連 pid 都還沒寫）。/ Its ssh was ended and reaped before the
    // function returned (maybe before it even wrote its pid).
    if let Some(pid) = std::fs::read_to_string(&older_pid).ok().and_then(|t| t.trim().parse().ok()) {
        assert!(!alive(pid), "the older one's ssh is gone");
    }
    let newer = read_pid(&newer_pid);
    assert!(alive(newer), "the newer one's ssh keeps running");
    assert!(newer_rang.try_recv().is_err(), "the newer one was not told to end");
    assert_eq!(shared.current.locked().as_ref().map(|l| l.seq), Some(5));
    let _ = newer_child.locked().kill();
    let _ = newer_child.locked().wait();
}

/// 結束前要收尾的指令忽略 SIGPIPE（在這台電腦上的加入也是），列表類與只印指令的不忽略。/ Commands that clean up before they
/// end ignore SIGPIPE (a join on this computer too); the listing ones and the ones that only print a command do not.
#[cfg(unix)]
#[test]
fn commands_that_clean_up_keep_running_on_closed_pipes() {
    for (args, keeps) in [
        (&["telepy", "vpn", "dev"][..], true),
        (&["telepy", "proxy", "dev"], true),
        (&["telepy", "join"], true),
        (&["telepy", "join", "--yes", "--name", "box"], true),
        (&["telepy", "rejoin", "dev", "--here"], true),
        (&["telepy", "update"], true),
        (&["telepy", "_update"], true),
        (&["telepy", "join", "--print"], false),
        (&["telepy", "join", "wait", "abc"], false),
        (&["telepy", "rejoin", "dev", "--print"], false),
        (&["telepy", "rejoin", "dev", "--now"], false),
        (&["telepy", "ls"], false),
        (&["telepy", "examples"], false),
    ] {
        assert_eq!(keeps_running_on_closed_pipes(&Cli::try_parse_from(args.iter().copied()).unwrap().command), keeps, "{args:?}");
    }
}

/// 列表上的狀態：離線、而且裝置說它那邊的服務被移除了才寫 `removed`；連著的（那句話過時了）與一般離線的照 `health`。
/// The state a list shows: `removed` only for an offline tunnel whose device said its service was removed there; a
/// connected one (the word is out of date) and a plain offline one show their `health`.
#[test]
fn a_tunnel_removed_on_its_device_reads_removed_only_while_offline() {
    use serde_json::json;
    for (tunnel, word) in [
        (json!({"health": "offline", "left_at": "2026-12-22T10:00:00Z"}), "removed"),
        (json!({"health": "offline", "left_at": null}), "offline"),
        (json!({"health": "offline"}), "offline"),
        (json!({"health": "online", "left_at": "2026-12-22T10:00:00Z"}), "online"),
        (json!({"health": "degraded", "left_at": "2026-12-22T10:00:00Z"}), "degraded"),
        (json!({"health": "never", "left_at": "2026-12-22T10:00:00Z"}), "never"),
    ] {
        assert_eq!(cmd::health_word(&tunnel), word, "{tunnel}");
    }
    assert_eq!(color::health("removed"), color::WARN, "it waits for its owner, like a warning");
}
