//! 盤點、讀 ssh 指令、改名計畫與產生的服務檔、腳本的測試。
//! Tests for the survey, reading ssh lines, the rename plan and the rendered service files and scripts.

use std::collections::HashMap;

use super::*;

fn item(kind: &str, what: &str, detail: &str) -> Item {
    Item { kind: kind.into(), what: what.into(), detail: detail.into() }
}

fn account(name: &str, root: bool, items: Vec<Item>) -> AccountResult {
    let mut all = vec![item("platform", "Linux", &format!("{name} root={}", root as u8))];
    all.extend(items);
    AccountResult { account: name.into(), platform: Some(Platform::Posix), os: Some("Linux".into()), items: all, error: None }
}

const HDRE: &str = "4242 /usr/bin/ssh -N -o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -o ExitOnForwardFailure=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/etc/ssh/telepy_natlee_known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767 -o IdentitiesOnly=yes -i /home/pi/.ssh/id_ed25519 -p 56767 -R *:0:localhost:22 telepy@telepy.natlee.info";

#[test]
fn ssh_commands_are_read_like_ssh_reads_them() {
    let s = parse_ssh(HDRE).unwrap();
    assert_eq!(s.program, "/usr/bin/ssh");
    assert_eq!(s.key.as_deref(), Some("/home/pi/.ssh/id_ed25519"));
    assert_eq!((s.port, s.target.as_str(), s.dest.as_str()), (Some(56767), "localhost:22", "telepy@telepy.natlee.info"));
    // 合在一起的旗標、黏著的值、-l、-oPort、IPv6 目標。/ Bundled flags, glued values, -l, -oPort, an IPv6 target.
    let s = parse_ssh("ssh -NTR 0:[::1]:2222 -p24242 -i~/.ssh/k -l telepy gw.example").unwrap();
    assert_eq!((s.key.as_deref(), s.port, s.target.as_str(), s.dest.as_str()), (Some("~/.ssh/k"), Some(24242), "[::1]:2222", "telepy@gw.example"));
    let s = parse_ssh("ssh -oPort=7 -oIdentityFile=/k -R 40001:127.0.0.1:22 telepy@h").unwrap();
    assert_eq!((s.key.as_deref(), s.port, s.target.as_str()), (Some("/k"), Some(7), "127.0.0.1:22"));
    // 一鍵加入走 WebSocket 時的 ProxyCommand。/ The join's WebSocket ProxyCommand.
    let s = parse_ssh("ssh -NT -o ProxyCommand=/home/pi/.ssh/telepy-ws-12.sh -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 443 -R 0:localhost:22 telepy@h").unwrap();
    assert_eq!(s.proxy_command.as_deref(), Some("/home/pi/.ssh/telepy-ws-12.sh"));
    // 不歸 Telepy 管的設定照舊（一個一個參數）；Telepy 自己的（路線、金鑰、鎖定、轉發、-E 記錄檔）不在裡面。
    // Settings Telepy does not own are kept (argument by argument); its own (route, key, pinning, forwarding, the -E
    // log) are not.
    let s = parse_ssh("1 /usr/bin/ssh -NT4C -c aes128-ctr -m hmac-sha2-256 -F /dev/null -E /tmp/old.log -o HostKeyAlgorithms=+ssh-rsa -o KexAlgorithms=+diffie-hellman-group14-sha1 -o ControlMaster=no -o UserKnownHostsFile=/k/kh -o ExitOnForwardFailure=yes -o BatchMode=yes -i /k/id -p 22 -R 0:localhost:22 telepy@h").unwrap();
    assert_eq!(s.keep, ["-4", "-C", "-c", "aes128-ctr", "-m", "hmac-sha2-256", "-F", "/dev/null", "-o", "HostKeyAlgorithms=+ssh-rsa", "-o", "KexAlgorithms=+diffie-hellman-group14-sha1"]);
    assert_eq!((s.key.as_deref(), s.port, s.dest.as_str()), (Some("/k/id"), Some(22), "telepy@h"));
    // `-o "Key value"`（autossh 範本的寫法）：/proc 裡沒有引號，值是下一個字，目的地還是最後一個字。
    // `-o "Key value"` (the autossh template's form): no quotes in /proc, the value is the next word, the
    // destination is still the last word.
    let s = parse_ssh("7 /usr/bin/ssh -N -o ServerAliveInterval 30 -o ServerAliveCountMax 3 -i /k/id -p 24242 -R 0:localhost:22 telepy@h").unwrap();
    assert_eq!((s.dest.as_str(), s.keep.as_slice()), ("telepy@h", ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=3"].map(String::from).as_slice()));
    assert_eq!(parse_ssh(HDRE).unwrap().keep, ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=3"]);
    // 不是 ssh、沒有 -R 目標、只有 SOCKS 的 -R。/ Not ssh, no -R target, a dynamic -R.
    assert!(parse_ssh("1 autossh -M 0 -NR 0:localhost:22 telepy@h").is_none());
    assert!(parse_ssh("1 ssh -N telepy@h").is_none());
    assert!(parse_ssh("1 ssh -R 1080 telepy@h").is_none());
}

fn survey_hdre() -> Vec<AccountResult> {
    vec![
        account(
            "root",
            true,
            vec![
                item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"),
                item("found", "process", HDRE),
                item("found", "owner", "4242 pi /home/pi"),
            ],
        ),
        account("pi", false, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")]),
    ]
}

#[test]
fn parts_are_listed_once_and_marked_private_or_not() {
    let names = Names::new("k7m2q9xd");
    let mut s = survey_hdre();
    s[1].items.push(item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-k7m2q9xd.service"));
    let p = parts(&s, &names);
    let services: Vec<(&str, bool)> = p.iter().filter(|p| p.kind == "service").map(|p| (p.name.as_str(), p.private)).collect();
    assert_eq!(services, vec![("telepy-natlee.service", false), ("telepy-k7m2q9xd.service", true)]);
    assert_eq!(older_services(&p), vec!["telepy-natlee.service".to_string()]);
    assert_eq!(p.iter().filter(|p| p.kind == "process").count(), 1, "the same process seen by two accounts is one");
    // Telepy 以前的標準名稱：可以留著，不算「要改名」。/ Earlier standard names may stay and are not "to rename".
    let s = vec![account(
        "natlee",
        false,
        vec![
            item("found", "launchd", "/Library/LaunchDaemons/com.telepy.tunnel.62.plist"),
            item("found", "systemd", "/etc/systemd/system/telepy-tunnel.service"),
            item("found", "loop", "/home/pi/.ssh/telepy-tunnel-7.sh"),
            item("found", "docker", "telepy-tunnel"),
            item("found", "launchd", "/Users/gil/Library/LaunchAgents/info.natlee.telepy.plist"),
        ],
    )];
    let p = parts(&s, &names);
    assert_eq!(earlier_services(&p), vec!["com.telepy.tunnel.62", "telepy-tunnel.service", "telepy-tunnel-7.sh", "telepy-tunnel"]);
    assert_eq!(older_services(&p), vec!["info.natlee.telepy".to_string()]);
    for name in ["telepy-tunnel-.service", "com.telepy.tunnel.", "com.telepy.tunnel.abc", "telepy-tunnel-7x.sh", "telepy-natlee.service"] {
        assert!(!earlier_name(name), "{name}");
    }
}

/// 真實的 GL-AR750S 路由器：重新加入後跑的是 `telepy-47xzwr2e`，刪掉的隧道留下的 `telepy-6m35fshq` 用同一把金鑰。
/// A real GL-AR750S router: after a rejoin `telepy-47xzwr2e` runs, and a deleted tunnel's `telepy-6m35fshq` uses the same key.
fn survey_router() -> Vec<AccountResult> {
    vec![account(
        "root",
        true,
        vec![
            item("found", "process", "15185 /usr/bin/ssh -NT -o ExitOnForwardFailure=yes -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767 -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info"),
            item("found", "owner", "15185 root /root"),
            item("found", "initd", "/etc/init.d/telepy-47xzwr2e"),
            item("found", "initd", "/etc/init.d/telepy-6m35fshq"),
            item("found", "key", "/root/.ssh/telepy_tunnel_ed25519"),
            item("found", "known_hosts", "/root/.ssh/telepy-6m35fshq.known_hosts"),
        ],
    )]
}

#[test]
fn a_leftover_copy_is_extra_not_a_name_to_change() {
    let names = Names::new("47xzwr2e");
    let s = survey_router();
    let mut p = parts(&s, &names);
    assert_eq!(extra_services(&p), vec!["telepy-6m35fshq".to_string()]);
    assert!(older_services(&p).is_empty(), "not 'to change': it is an extra copy");
    assert_eq!(plan(&s, &names).unwrap_err(), Blocker::Extra);
    assert_eq!(tidy_check(&s, &names).unwrap(), vec!["telepy-6m35fshq".to_string()]);
    // 帳本對得上就標出是哪條刪掉的隧道。/ The ledger names the deleted tunnel.
    assert_eq!(candidate_ids(&p), vec!["6m35fshq".to_string()]);
    let r = RetiredRef { install_id: "6m35fshq".into(), tunnel_id: Some(33), tunnel_name: Some("router-gl-ar750s".into()), retired_at: "2026-10-29T18:50:00Z".into() };
    mark_retired(&mut p, &HashMap::from([("6m35fshq".to_string(), r.clone())]));
    assert_eq!(p.iter().find(|x| x.name == "telepy-6m35fshq" && x.kind == "service").unwrap().retired, Some(r));
    // 沒有 root 的登入帳號就拿不掉 init.d。/ An init script needs a root login.
    let mut no_root = survey_router();
    no_root[0].items[0] = item("platform", "Linux", "pi root=0");
    no_root[0].items.insert(1, item("found", "process", "15185 /usr/bin/ssh -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -R 0:127.0.0.1:22 telepy@h"));
    assert_eq!(tidy_check(&no_root, &names).unwrap_err(), Blocker::NeedsRoot);
}

#[test]
fn nothing_is_extra_while_another_ssh_runs() {
    // 舊名稱的 ssh 還在跑（例如改名前）：那是改名，不是多一份。/ An older-named ssh still runs: a rename, not an extra.
    let names = Names::new("k7m2q9xd");
    let mut s = survey_hdre();
    s[0].items.push(item("found", "systemd", "/etc/systemd/system/telepy-k7m2q9xd.service"));
    let p = parts(&s, &names);
    assert!(extra_services(&p).is_empty());
    assert_eq!(older_services(&p), vec!["telepy-natlee.service".to_string()]);
    assert_eq!(tidy_check(&s, &names).unwrap_err(), Blocker::NothingExtra);
    // 只有代號那個在跑：舊名稱的就是多出來的。/ Only the id one runs: the older-named one is extra.
    let mut s = survey_hdre();
    for a in &mut s {
        a.items.retain(|i| i.what != "process" && i.what != "owner");
        a.items.push(item("found", "process", "99 /usr/bin/ssh -o UserKnownHostsFile=/home/pi/.ssh/telepy-k7m2q9xd.known_hosts -R 0:localhost:22 telepy@h"));
        a.items.push(item("found", "systemd", "/etc/systemd/system/telepy-k7m2q9xd.service"));
    }
    assert_eq!(extra_services(&parts(&s, &names)), vec!["telepy-natlee.service".to_string()]);
}

#[test]
fn ids_in_names_are_only_candidates() {
    assert_eq!(id_in_name("/etc/init.d/telepy-6m35fshq").as_deref(), Some("6m35fshq"));
    assert_eq!(id_in_name("com.telepy.tunnel.k7m2q9xd").as_deref(), Some("k7m2q9xd"));
    assert_eq!(id_in_name("/root/.ssh/telepy-k7m2q9xd.known_hosts").as_deref(), Some("k7m2q9xd"));
    for none in ["telepy-tunnel-7.service", "telepy-tunnel.service", "com.telepy.tunnel.62", "info.natlee.telepy", "telepy_known_hosts", "telepy-ab"] {
        assert_eq!(id_in_name(none), None, "{none}");
    }
    // 人名也可能長得像代號：要帳本對得上才算數。/ A person's name may look like one: only the ledger confirms it.
    assert_eq!(id_in_name("telepy-natlee.service").as_deref(), Some("natlee"));
}

#[test]
fn a_system_unit_is_replaced_by_root_with_the_same_key_target_and_server() {
    let names = Names::new("k7m2q9xd");
    let p = plan(&survey_hdre(), &names).unwrap();
    assert_eq!((p.method, p.account.as_str(), p.sudo, p.run_user.as_str(), p.home.as_str()), (Method::Systemd, "root", false, "pi", "/home/pi"));
    assert_eq!(p.old, vec!["telepy-natlee.service".to_string()]);
    let args = ssh_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
    let line = args.join(" ");
    assert!(line.contains("-o UserKnownHostsFile=/home/pi/.ssh/telepy-k7m2q9xd.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767"), "{line}");
    assert!(line.ends_with("-o IdentitiesOnly=yes -i /home/pi/.ssh/id_ed25519 -p 56767 -R 0:localhost:22 telepy-k7m2q9xd@telepy.natlee.info"), "the login name carries the new id: {line}");
    assert!(!line.contains("natlee_known_hosts"), "the old known_hosts is not reused");
    let (path, unit) = service_file(&p, &names, &args);
    assert_eq!(path, "/etc/systemd/system/telepy-k7m2q9xd.service");
    assert!(unit.contains("Description=Telepy reverse tunnel k7m2q9xd\n") && unit.contains("User=pi\nExecStart=/usr/bin/ssh -NT "), "{unit}");
    let script = install_script(&p, &names, &args, "telepy-x ssh-ed25519 AAAA\n", None);
    assert!(script.contains("put '/home/pi/.ssh/telepy-k7m2q9xd.known_hosts' 'telepy-x ssh-ed25519 AAAA\n' 644"), "{script}");
    assert!(script.contains("systemctl restart telepy-k7m2q9xd.service"), "{script}");
    assert!(script.contains("chown pi:$(id -gn 'pi'"), "root writes into pi's home and hands the files over: {script}");
    assert!(!script.contains("natlee.service"), "the old unit is not touched by the install script");
    let undo = undo_script(&p, &names);
    assert!(undo.contains("systemctl disable --now telepy-k7m2q9xd.service") && undo.contains("'/etc/systemd/system/telepy-k7m2q9xd.service'"), "{undo}");
}

#[test]
fn user_level_services_are_installed_by_their_own_account() {
    let names = Names::new("k7m2q9xd");
    let proc_line = "77 /usr/bin/ssh -NT -i /Users/gil/.ssh/k -p 56767 -R 0:localhost:22 telepy@telepy.natlee.info";
    let s = vec![account(
        "gil",
        false,
        vec![item("found", "launchd", "/Users/gil/Library/LaunchAgents/info.natlee.telepy.plist"), item("found", "process", proc_line), item("found", "owner", "77 gil /Users/gil")],
    )];
    let p = plan(&s, &names).unwrap();
    assert_eq!((p.method, p.account.as_str(), p.sudo), (Method::LaunchdAgent, "gil", false));
    assert_eq!(p.old, vec!["info.natlee.telepy".to_string()]);
    let (path, plist) = service_file(&p, &names, &ssh_args(&p, &names, "a", true));
    assert_eq!(path, "/Users/gil/Library/LaunchAgents/com.telepy.tunnel.k7m2q9xd.plist");
    assert!(plist.contains("<key>Label</key><string>com.telepy.tunnel.k7m2q9xd</string>") && !plist.contains("UserName"), "{plist}");
    assert!(!plist.contains("StandardErrorPath") && !plist.contains(".log"), "launchd keeps no log on the device: {plist}");
    // 迴圈：自己的帳號、crontab。/ A loop: its own account and crontab.
    let s = vec![account("pi", false, vec![item("found", "loop", "/home/pi/.ssh/telepy-natlee-loop.sh"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
    let p = plan(&s, &names).unwrap();
    assert_eq!((p.method, p.account.as_str()), (Method::Loop, "pi"));
    let args = ssh_args(&p, &names, "a", true);
    let (path, runner) = service_file(&p, &names, &args);
    assert_eq!(path, "/home/pi/.ssh/telepy-k7m2q9xd.sh");
    // 裝置上不留 log：迴圈的指令不往任何檔案寫，啟動它的地方把輸出丟掉。/ No log on the device: the loop's command
    // writes to no file, and where it is started its output is thrown away.
    let line = runner.lines().find(|l| l.contains("'/usr/bin/ssh' '-NT'")).unwrap_or_default();
    assert!(!line.is_empty() && !line.contains('>') && !runner.contains(".log"), "{runner}");
    assert_eq!(runner.lines().filter(|l| l.contains("/usr/bin/ssh")).count(), 1, "{runner}");
    let script = install_script(&p, &names, &args, "", None);
    assert!(script.contains("setsid sh \"$R\" </dev/null >/dev/null 2>&1 &") && script.contains("printf '@reboot sh %s >/dev/null 2>&1\\n'") && !script.contains(".log"), "{script}");
    // 沒連上來時：同一道指令前景試跑一次，有時限，輸出進暫存檔、讀完就刪。/ When it does not connect: the same command
    // once in the foreground, time-limited, its output in a temporary file that is deleted after reading.
    // 不帶 -R：這一次不可能變成通道或備援。/ Without its -R: this run can never become the tunnel or a standby.
    let once = try_once_script(&p, &names, &args).unwrap();
    let tried = once.lines().find(|l| l.contains("'/usr/bin/ssh' '-NT'")).unwrap_or_default();
    assert!(line.contains(" '-R' '0:localhost:22' ") && tried == format!("{} >> \"$F\" 2>&1 </dev/null &", line.trim().replace(" '-R' '0:localhost:22'", "")), "{once}");
    assert!(once.starts_with("F='/home/pi/.ssh/telepy-k7m2q9xd.try'\n") && once.contains("sleep 12; kill \"$P\"") && once.ends_with("rm -f \"$F\"\n"), "{once}");
    assert!(undo_script(&p, &names).contains("'/home/pi/.ssh/telepy-k7m2q9xd.try'"));
    let script = install_script(&p, &names, &args, "", None);
    assert!(script.contains("@reboot sh %s") && !script.contains("chown"), "{script}");
}

#[test]
fn the_join_websocket_carrier_moves_to_the_new_name() {
    let names = Names::new("k7m2q9xd");
    let line = "9 ssh -NT -o ProxyCommand=/home/pi/.ssh/telepy-ws-12.sh -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 443 -R 0:localhost:22 telepy@h";
    let s = vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-tunnel-12.service"), item("found", "process", line), item("found", "owner", "9 pi /home/pi")])];
    let p = plan(&s, &names).unwrap();
    let args = ssh_args(&p, &names, "a", true);
    assert!(args.contains(&"ProxyCommand=/home/pi/.ssh/telepy-k7m2q9xd-ws.sh".to_string()), "{args:?}");
    let script = install_script(&p, &names, &args, "", None);
    assert!(script.contains("sed 's#/home/pi/.ssh/telepy-ws-12.py#/home/pi/.ssh/telepy-k7m2q9xd-ws.py#g'"), "{script}");
    assert!(undo_script(&p, &names).contains("telepy-k7m2q9xd-ws.py"));
}

#[test]
fn other_servers_and_a_shared_key_are_read_from_the_survey() {
    let s = vec![
        account(
            "root",
            true,
            vec![
                item("kept", "other-server", "/etc/systemd/system/telepy-tunnel.service (port 57575)"),
                item("kept", "other-server", "812 /usr/bin/ssh -N -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 57575 -R *:0:localhost:22 telepy@hdre (port 57575)"),
                item("note", "key-shared", "/home/pi/.ssh/telepy_tunnel_ed25519"),
            ],
        ),
        account("pi", false, vec![item("kept", "other-server", "/etc/systemd/system/telepy-tunnel.service (port 57575)"), item("kept", "other-server", "/home/pi/old.sh")]),
    ];
    let o = others(&s);
    assert_eq!(o.len(), 3, "the unit both accounts saw is listed once: {o:?}");
    assert_eq!((o[0].name.as_str(), o[0].port, o[0].process), ("telepy-tunnel.service", Some(57575), false));
    assert!(o[1].process && o[1].name.starts_with("/usr/bin/ssh -N") && o[1].port == Some(57575), "{o:?}");
    assert_eq!((o[2].name.as_str(), o[2].port), ("old.sh", None));
    assert_eq!(shared_key(&s).as_deref(), Some("/home/pi/.ssh/telepy_tunnel_ed25519"));
}

#[test]
fn launchd_plists_and_openwrt_init_scripts_are_read() {
    let names = Names::new("k7m2q9xd");
    let s = vec![account(
        "root",
        true,
        vec![item("found", "initd", "/etc/init.d/telepy-natlee"), item("found", "rc.local", "ssh -N -p 56767 -R *:0:localhost:22 telepy@h &")],
    )];
    let p = parts(&s, &names);
    assert_eq!(p.iter().map(|p| (p.kind, p.name.as_str())).collect::<Vec<_>>(), vec![("service", "telepy-natlee"), ("cron", "ssh -N -p 56767 -R *:0:localhost:22 telepy@h &")]);
    assert_eq!(older_services(&p), vec!["telepy-natlee".to_string()]);
    // 沒有正在跑的 ssh 可以照抄：init 腳本本身現在換得了，但要有程序。/ The init script is replaceable now, but it needs the running ssh.
    assert_eq!(plan(&s, &names), Err(Blocker::NoProcess), "{:?}", plan(&s, &names));
    let ours = vec![account("root", true, vec![item("found", "initd", "/etc/init.d/telepy-k7m2q9xd")])];
    assert_eq!(plan(&ours, &names), Err(Blocker::NothingToRename));
}

#[test]
fn blockers_say_why() {
    let names = Names::new("k7m2q9xd");
    assert_eq!(plan(&[], &names), Err(Blocker::NotSurveyed));
    let mut win = account("u", false, vec![]);
    win.platform = Some(Platform::Windows);
    assert_eq!(plan(&[win], &names), Err(Blocker::Windows));
    // 已經是新名稱。/ Already private.
    let ours = vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-k7m2q9xd.service")])];
    assert_eq!(plan(&ours, &names), Err(Blocker::NothingToRename));
    // 系統 unit，沒有 root。/ A system unit without root.
    let s = vec![account("pi", false, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
    assert_eq!(plan(&s, &names), Err(Blocker::NeedsRoot));
    // sudo -n 可以：用那個帳號加 sudo。/ sudo -n works: that account with sudo.
    let s = vec![account("pi", true, vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
    let p = plan(&s, &names).unwrap();
    assert_eq!((p.account.as_str(), p.sudo), ("pi", true));
    assert!(install_script(&p, &names, &[], "", None).starts_with("# telepy-install-tunnel") && install_script(&p, &names, &[], "", None).contains("S='sudo -n '"));
    // 沒找到程序 / 讀不懂 / 不知道擁有者 / 怪路徑。/ No process, unreadable, unknown owner, odd path.
    let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/telepy-tunnel.service")])];
    assert_eq!(plan(&s, &names), Err(Blocker::NoProcess));
    let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", "5 autossh -M 0 telepy@h")])];
    assert_eq!(plan(&s, &names), Err(Blocker::Unparsed));
    let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", HDRE)])];
    assert_eq!(plan(&s, &names), Err(Blocker::UnknownOwner));
    let odd = HDRE.replace("/home/pi/.ssh/id_ed25519", "id_ed25519");
    let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", &odd), item("found", "owner", "4242 pi /home/pi")])];
    assert_eq!(plan(&s, &names), Err(Blocker::OddCommand), "a relative key path cannot be resolved");
    // 帶不過去的設定（寫不進服務檔的字元）：不換，也不默默丟掉。/ A setting that cannot be written into the service
    // file: no replacement, and never silently dropped.
    let odd = HDRE.replace("-o ServerAliveInterval=30", "-o SetEnv=A=$(id)");
    let s = vec![account("root", true, vec![item("found", "systemd", "/etc/systemd/system/x.service"), item("found", "process", &odd), item("found", "owner", "4242 pi /home/pi")])];
    assert_eq!(plan(&s, &names), Err(Blocker::OddCommand));
}
