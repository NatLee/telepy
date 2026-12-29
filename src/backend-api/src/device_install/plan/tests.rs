//! 盤點、讀 ssh 指令、改名計畫、新安裝的設定與腳本的測試。
//! Tests for the survey, reading ssh lines, the rename plan, the new install's settings and the scripts.

use std::collections::HashMap;

use super::*;

/// 這些設定實際會跑出什麼指令：照安裝程式的寫法寫成設定檔，問真的啟動腳本（`show`）。指令不在 Rust 這邊組，所以測試
/// 也不自己組一份來比。`extra` = 裝置上才決定的那幾行（載體）。
/// The command these settings really run: written as a settings file the way the installer writes it, and the real
/// launcher is asked (`show`). The command is not built on the Rust side, so a test does not build its own copy to
/// compare with. `extra` = the lines only the device decides (the carrier).
pub(super) fn launched(settings: &[Setting], names: &Names, extra: &[(&str, &str)]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join(format!("telepy-{}.sh", names.id));
    std::fs::write(&launcher, crate::device_install::conf::LAUNCHER).unwrap();
    let mut conf = format!("FORMAT=1\nINSTALL_ID={}\n", names.id);
    for (key, value) in settings.iter().map(|s| (s.key, s.value.as_str())).chain(extra.iter().copied()) {
        let repeat = crate::device_install::conf::def(key).is_some_and(|d| d.repeat);
        if !repeat && conf.lines().any(|l| l.starts_with(&format!("{key}="))) {
            conf = conf.lines().filter(|l| !l.starts_with(&format!("{key}="))).map(|l| format!("{l}\n")).collect();
        }
        conf.push_str(&format!("{key}={value}\n"));
    }
    assert_eq!(crate::device_install::conf::Conf::parse(&conf).check(), Ok(()), "{conf}");
    std::fs::write(dir.path().join(format!("telepy-{}.install", names.id)), &conf).unwrap();
    let out = std::process::Command::new("/bin/sh").arg(&launcher).arg("show").output().unwrap();
    assert!(out.status.success(), "{conf}\n{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.path().display()), "LAUNCHER_DIR/")
}

/// [`launched`] 的第一行切成字（程式本身不算），給「有沒有這個參數」的比對用。/ The first line of [`launched`] as
/// words (without the program), for "is this argument there" checks.
pub(super) fn launched_args(plan: &Plan, names: &Names, alias: &str, pinned: bool) -> Vec<String> {
    let set = settings(plan, names, alias, pinned);
    // 經載體的（換連線方式）：裝置上會補上這幾行。/ Through a carrier (a switch): the device adds these lines.
    let extra: Vec<(&str, String)> = match carrier_plan(plan) {
        CarrierPlan::Fetch { way, ws_url } => vec![("WAY", way.to_string()), ("WS_URL", ws_url), ("CARRIER", "/c/telepy-carrier".to_string())],
        _ => Vec::new(),
    };
    let extra: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
    launched(&set, names, &extra).lines().next().unwrap_or_default().split_whitespace().skip(1).map(String::from).collect()
}

fn item(kind: &str, what: &str, detail: &str) -> Item {
    Item { kind: kind.into(), what: what.into(), detail: detail.into() }
}

fn account(name: &str, root: bool, items: Vec<Item>) -> AccountResult {
    let mut all = vec![item("platform", "Linux", &format!("{name} root={}", root as u8))];
    all.extend(items);
    AccountResult { account: name.into(), platform: Some(Platform::Posix), os: Some("Linux".into()), items: all, error: None, interrupted: false }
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

/// 精靈一次性指令下載的腳本：現在帶通道 id，以前沒有。/ The wizard's one-time script: with the tunnel id now, without before.
#[test]
fn the_wizard_script_by_either_name() {
    for (text, want) in [
        (r"77 powershell.exe .\telepy-tunnel.ps1", true),
        (r#"77 powershell -ExecutionPolicy Bypass -Command "Invoke-WebRequest -UseBasicParsing 'https://h/x' -OutFile 'telepy-tunnel-12.ps1' -ErrorAction Stop; & '.\Telepy-Tunnel-12.ps1'""#, true),
        (r"C:\Users\u\telepy-tunnel-.ps1", false),
        (r"C:\Users\u\telepy-tunnel-k7m2q9xd.ps1", true),
        (r"C:\Users\u\telepy-tunnel-a_b.ps1", false),
        ("telepy-tunnel.service", false),
        ("telepy-tunnel-7.sh", false),
    ] {
        assert_eq!(names_wizard_script(text), want, "{text}");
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

/// 拆過一次之後再看，還在的就是還在，不管盤點把它歸到哪一類：只剩新的 ssh 在跑時，剩下的舊服務會被算成「多出來的」；一個程序都沒看到時，多出來的那份又不算了。
/// Looked at again after something was taken down, what is there is still there, whatever the survey calls it by then: with only the new ssh running, a leftover
/// older service counts as an extra copy, and with no process seen at all an extra copy no longer counts as one.
#[test]
fn what_is_left_does_not_hang_on_what_it_is_called() {
    use crate::device_install::Target;
    let left = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    // 改名之後：舊的 unit 還在，在跑的只有新的。/ After a rename: the old unit is still there and only the new one runs.
    let names = Names::new("k7m2q9xd");
    let before = survey_hdre();
    let p = plan(&before, &names).unwrap();
    let mut after = survey_hdre();
    for a in &mut after {
        a.items.retain(|i| i.what != "process" && i.what != "owner");
        a.items.push(item("found", "process", "99 /usr/bin/ssh -o UserKnownHostsFile=/home/pi/.ssh/telepy-k7m2q9xd.known_hosts -R 0:localhost:22 telepy@h"));
        a.items.push(item("found", "systemd", "/etc/systemd/system/telepy-k7m2q9xd.service"));
    }
    assert_eq!(Target::Posix { p: &p, names: &names }.still_old(&after), left(&["telepy-natlee.service"]));
    // 拿掉多出來的那份之後，一個 ssh 都沒看到。/ After an extra copy was removed, with no ssh seen.
    let names = Names::new("47xzwr2e");
    let mut after = survey_router();
    after[0].items.retain(|i| i.what != "process" && i.what != "owner");
    let p = parts(&after, &names);
    assert_eq!((extra_services(&p), other_services(&p)), (vec![], left(&["telepy-6m35fshq"])));
    // 只剩這條通道自己的。/ Only the tunnel's own is left.
    after[0].items.retain(|i| !i.detail.contains("6m35fshq"));
    assert_eq!(other_services(&parts(&after, &names)), Vec::<String>::new());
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
    let set = settings(&p, &names, "telepy-telepy.natlee.info-56767", true);
    let line = launched_args(&p, &names, "telepy-telepy.natlee.info-56767", true).join(" ");
    assert!(line.contains("-o UserKnownHostsFile=/home/pi/.ssh/telepy-k7m2q9xd.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767"), "{line}");
    assert!(line.ends_with("-o IdentitiesOnly=yes -i /home/pi/.ssh/id_ed25519 -p 56767 -R 0:localhost:22 telepy-k7m2q9xd@telepy.natlee.info"), "the login name carries the new id: {line}");
    assert!(!line.contains("natlee_known_hosts"), "the old known_hosts is not reused");
    // 設定檔裡的登入名稱不帶代號（啟動腳本接上去）；服務檔由共用的安裝程式寫，這裡只交代種類、帳號、家目錄。
    // The settings hold the login name without the id (the launcher appends it); the service file is written by the
    // shared installer, which is only told the kind, the account and the home.
    assert!(set.iter().any(|x| x.key == "GATEWAY_USER" && x.value == "telepy") && set.iter().any(|x| x.key == "CLIENT_BIN" && x.value == "/usr/bin/ssh"), "{set:?}");
    let script = install_script(&p, &names, &set, "telepy-x ssh-ed25519 AAAA\n", false, None);
    assert!(script.contains("put '/home/pi/.ssh/telepy-k7m2q9xd.known_hosts' 'telepy-x ssh-ed25519 AAAA\n' 644"), "{script}");
    assert!(script.contains("TI_ID=k7m2q9xd\nTI_DIR='/home/pi/.ssh'\nTI_USER='pi'\nTI_HOME='/home/pi'\nTI_SERVICE=systemd\nTI_SYSTEM=1\nTI_SUDO=$S\n"), "{script}");
    assert!(script.contains("ti_set GATEWAY_HOST 'telepy.natlee.info'\n") && script.contains("ti_set KEY '/home/pi/.ssh/id_ed25519'\n") && script.contains("\nif ti_install; then\n"), "{script}");
    assert!(script.contains(crate::device_install::conf::LAUNCHER), "the launcher travels in the script, byte for byte");
    assert!(!script.contains("natlee.service"), "the old unit is not touched by the install script");
    let undo = undo_script(&p, &names);
    assert!(undo.contains("TI_SERVICE=systemd\n") && undo.contains("\nti_remove\n") && undo.ends_with("printf 'TELEPY|done|undo|ok\\n'\n"), "{undo}");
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
    let script = install_script(&p, &names, &settings(&p, &names, "a", true), "", false, None);
    assert!(script.contains("TI_USER='gil'\nTI_HOME='/Users/gil'\nTI_SERVICE=launchd\nTI_SYSTEM=0\n"), "a LaunchAgent of its own account: {script}");
    assert!(!script.contains("<key>StandardErrorPath") && !script.contains(".log"), "launchd keeps no log on the device");
    // 迴圈：自己的帳號、crontab。/ A loop: its own account and crontab.
    let s = vec![account("pi", false, vec![item("found", "loop", "/home/pi/.ssh/telepy-natlee-loop.sh"), item("found", "process", HDRE), item("found", "owner", "4242 pi /home/pi")])];
    let p = plan(&s, &names).unwrap();
    assert_eq!((p.method, p.account.as_str()), (Method::Loop, "pi"));
    let set = settings(&p, &names, "a", true);
    let script = install_script(&p, &names, &set, "", false, None);
    assert!(script.contains("TI_SERVICE=loop\nTI_SYSTEM=0\n") && script.contains("S=''\n"), "{script}");
    // 裝置上不留 log：迴圈把 client 的輸出丟掉，crontab 那行也是。/ No log on the device: the loop throws the client's
    // output away, and so does its crontab line.
    let launcher = crate::device_install::conf::LAUNCHER;
    assert!(launcher.contains("\"$CLIENT_BIN\" \"$@\" </dev/null >/dev/null 2>&1 &") && !launcher.contains(".log"), "the loop writes nothing");
    assert!(script.contains("printf '@reboot /bin/sh %s >/dev/null 2>&1\\n'"), "{script}");
    let line = launched(&set, &names, &[]);
    assert!(line.starts_with("/usr/bin/ssh -NT ") && line.contains(" -R 0:localhost:22 "), "{line}");
    // 沒連上來時：啟動腳本把同一道指令在前景試跑一次（不帶 -R：這一次不可能變成通道或備援），有時限，輸出進暫存檔、
    // 讀完就刪。/ When it does not connect: the launcher runs the same command once in the foreground (without its
    // -R: this run can never become the tunnel or a standby), time-limited, its output in a temporary file that is
    // deleted after reading.
    let once = try_once_script(&p, &names).unwrap();
    assert!(once.starts_with("F='/home/pi/.ssh/telepy-k7m2q9xd.try'\n") && once.contains("/bin/sh '/home/pi/.ssh/telepy-k7m2q9xd.sh' try >> \"$F\" 2>&1 </dev/null &") && once.contains("sleep 12; kill \"$P\"") && once.ends_with("rm -f \"$F\"\n"), "{once}");
    assert!(launcher.contains("[ \"$NO_FORWARD\" = 1 ] || add -R \"0:$FORWARD\""), "a try leaves the forward out");
    assert!(undo_script(&p, &names).contains("'/home/pi/.ssh/telepy-k7m2q9xd.try'"));
}

#[test]
fn the_join_websocket_carrier_moves_to_the_new_name() {
    let names = Names::new("k7m2q9xd");
    let line = "9 ssh -NT -o ProxyCommand=/home/pi/.ssh/telepy-ws-12.sh -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 443 -R 0:localhost:22 telepy@h";
    let s = vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-tunnel-12.service"), item("found", "process", line), item("found", "owner", "9 pi /home/pi")])];
    let p = plan(&s, &names).unwrap();
    // 一鍵加入的包裝腳本是 Telepy 自己的：不當成擁有者的 ProxyCommand 帶過去，新安裝由啟動腳本呼叫載體；網址、代理、
    // User-Agent 在裝置上從舊包裝腳本讀（伺服器看不到它們）。
    // The join's wrapper is Telepy's own: it is not carried over as the owner's ProxyCommand; the new install's
    // launcher calls the carrier, and the URL, proxy and User-Agent are read from the old wrapper on the device (the
    // server never sees them).
    let set = settings(&p, &names, "a", true);
    assert_eq!(carrier_plan(&p), CarrierPlan::Reuse { wrapper: "/home/pi/.ssh/telepy-ws-12.sh".into() });
    assert!(!set.iter().any(|x| x.key == "PROXY_COMMAND"), "{set:?}");
    let script = install_script(&p, &names, &set, "", false, None);
    assert!(script.contains("OLD_WS='/home/pi/.ssh/telepy-ws-12.sh'\n") && script.contains("OLD_PY='/home/pi/.ssh/telepy-ws-12.py'\n") && script.contains("C_ARG='/home/pi/.ssh/telepy-k7m2q9xd-ws.py'"), "{script}");
    assert!(script.contains("ti_set WAY \"$WAY\"\nti_set WS_URL \"$W_URL\"\nti_set CARRIER \"$C_PROG\"") && script.contains("ti_set HTTP_PROXY \"$W_PROXY\""), "{script}");
    let line = launched(&set, &names, &[("WAY", "auto"), ("WS_URL", "wss://t/ws/gateway/"), ("CARRIER", "/usr/bin/python3"), ("CARRIER_ARG", "/home/pi/.ssh/telepy-k7m2q9xd-ws.py")]);
    assert!(line.contains("-o ProxyCommand=/bin/sh 'LAUNCHER_DIR/telepy-k7m2q9xd.sh' carrier") && line.contains("through: /usr/bin/python3 /home/pi/.ssh/telepy-k7m2q9xd-ws.py --tcp h:443 wss://t/ws/gateway/"), "{line}");
    // 用安裝代號取名的包裝腳本（後來的一鍵加入）也認得。/ The id-named wrapper of a later join is recognised too.
    let line2 = "9 ssh -NT -o ProxyCommand=/home/pi/.ssh/telepy-xa6r6xpj-ws.sh -i /home/pi/.ssh/telepy_tunnel_ed25519 -p 443 -R 0:localhost:22 telepy@h";
    let s2 = vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-xa6r6xpj.service"), item("found", "process", line2), item("found", "owner", "9 pi /home/pi")])];
    let p2 = plan(&s2, &names).unwrap();
    assert_eq!(carrier_plan(&p2), CarrierPlan::Reuse { wrapper: "/home/pi/.ssh/telepy-xa6r6xpj-ws.sh".into() });
    assert!(install_script(&p2, &names, &settings(&p2, &names, "a", true), "", false, None).contains("OLD_BIN='/home/pi/.ssh/telepy-xa6r6xpj-ws.bin'\n"));
    // 新格式的安裝：ProxyCommand 是它自己的啟動腳本，載體與怎麼連照它的設定檔。/ A new-layout install: its
    // ProxyCommand is its own launcher, and the carrier and the way in come from its settings.
    assert_eq!(launcher_carrier("/bin/sh '/home/pi/.ssh/telepy-xa6r6xpj.sh' carrier").as_deref(), Some("/home/pi/.ssh/telepy-xa6r6xpj"));
    for other in ["/bin/sh /home/pi/.ssh/telepy-xa6r6xpj.sh", "/bin/sh '/home/pi/x.sh' carrier", "ssh -W %h:%p jump", "/bin/sh 'telepy-xa6r6xpj.sh' carrier"] {
        assert_eq!(launcher_carrier(other), None, "{other}");
    }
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
    // Windows：加入用代號取名的（工作、Run 值、啟動腳本）= 沒有要改的；別人取名的工作 = 只列出來，也不整理。
    // Windows: a join's id-named task, Run value and launcher = nothing to rename; a task named by someone else =
    // listed only, and not tidied either.
    let windows = |items: Vec<Item>| {
        let mut a = account("u", false, items);
        a.platform = Some(Platform::Windows);
        vec![a]
    };
    let joined = windows(vec![
        item("found", "task", r"\Telepy\telepy-k7m2q9xd"),
        item("found", "run-key", r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\Telepy tunnel k7m2q9xd"),
        item("found", "script", r"C:\Users\u\.ssh\telepy-k7m2q9xd.ps1"),
    ]);
    assert_eq!(plan(&joined, &names), Err(Blocker::NothingToRename));
    assert_eq!(tidy_check(&joined, &names), Err(Blocker::NothingExtra));
    let hand = windows(vec![item("found", "task", r"\My tunnel")]);
    assert_eq!(plan(&windows(vec![]), &names), Err(Blocker::Windows), "nothing found is not nothing to rename");
    // 精靈在前景跑的迴圈（沒帶代號）與它的 ssh（帶著）不算兩份。/ The wizard's foreground loop (no id) and its ssh
    // (with it) are not two copies.
    let wizard = windows(vec![
        item("found", "loop", r"77 powershell.exe -Command Invoke-WebRequest -UseBasicParsing 'https://h/x' -OutFile 'telepy-tunnel-12.ps1' -ErrorAction Stop; & '.\telepy-tunnel-12.ps1'"),
        item("found", "process", r"78 ssh.exe -o UserKnownHostsFile=C:\Users\u\.ssh\telepy-k7m2q9xd.known_hosts -NR 0:localhost:22 telepy@h"),
    ]);
    assert!(extra_services(&parts(&wizard, &names)).is_empty());
    assert!(older_services(&parts(&wizard, &names)).is_empty(), "the wizard's script is an earlier standard name, not one to change");
    assert_eq!(plan(&wizard, &names), Err(Blocker::Windows));
    assert_eq!(plan(&hand, &names), Err(Blocker::Windows));
    // 換連線方式（用沒人用的代號排）在 Windows 一律不行。/ Switching (planned under an unused id) never on Windows.
    assert_eq!(plan(&joined, &Names::new("switchprobe")), Err(Blocker::Windows));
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
    assert!(install_script(&p, &names, &[], "", false, None).starts_with("# telepy-install-tunnel") && install_script(&p, &names, &[], "", false, None).contains("S='sudo -n'\n"));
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

/// 有帳號看到一半斷了：靠「沒看到」得出的原因一律變成 `LookFailed`；靠看到的東西得出的照舊。
/// With an account whose look broke off, every reason drawn from something not being seen becomes `LookFailed`; one drawn
/// from what was seen stays.
#[test]
fn what_was_not_seen_is_not_called_absent() {
    let names = Names::new("k7m2q9xd");
    let unit = |root: bool, more: Vec<Item>| {
        let mut items = vec![item("found", "systemd", "/etc/systemd/system/telepy-natlee.service")];
        items.extend(more);
        vec![account("pi", root, items)]
    };
    let ssh = || item("found", "process", HDRE);
    let owner = || item("found", "owner", "4242 pi /home/pi");
    let windows = |items: Vec<Item>| vec![AccountResult { platform: Some(Platform::Windows), ..account("u", false, items) }];
    let mut leftover = survey_router();
    leftover[0].items[0] = item("platform", "Linux", "pi root=0");
    leftover[0].items.insert(1, item("found", "process", "15185 /usr/bin/ssh -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -R 0:127.0.0.1:22 telepy@h"));
    let router = Names::new("47xzwr2e");
    let (rename, tidy) = (|s: &[AccountResult], n: &Names| plan(s, n).err(), |s: &[AccountResult], n: &Names| tidy_check(s, n).err());
    type Check = fn(&[AccountResult], &Names) -> Option<Blocker>;
    let cases: Vec<(&str, Check, &Names, Vec<AccountResult>, Blocker, bool)> = vec![
        ("no account seen", rename, &names, vec![], Blocker::NotSurveyed, true),
        ("no account seen, tidying", tidy, &names, vec![], Blocker::NotSurveyed, true),
        ("no service", rename, &names, vec![account("pi", false, vec![])], Blocker::NothingToRename, true),
        ("this install's own service", rename, &names, vec![account("pi", false, vec![item("found", "systemd-user", "/home/pi/.config/systemd/user/telepy-k7m2q9xd.service")])], Blocker::NothingToRename, false),
        ("a service whose ssh was not found", rename, &names, unit(true, vec![]), Blocker::NoProcess, true),
        ("an ssh whose owner was not found", rename, &names, unit(true, vec![ssh()]), Blocker::UnknownOwner, true),
        ("no account with root", rename, &names, unit(false, vec![ssh(), owner()]), Blocker::NeedsRoot, true),
        ("a command Telepy cannot read", rename, &names, unit(true, vec![item("found", "process", "5 autossh -M 0 telepy@h")]), Blocker::Unparsed, false),
        ("no extra copy", tidy, &names, vec![account("pi", false, vec![])], Blocker::NothingExtra, true),
        ("no extra copy on Windows", tidy, &names, windows(vec![]), Blocker::NothingExtra, true),
        ("an extra copy that needs root", tidy, &router, leftover, Blocker::NeedsRoot, true),
    ];
    for (name, check, names, mut seen, whole, absent) in cases {
        assert_eq!(check(&seen, names), Some(whole), "{name}");
        seen.push(AccountResult { platform: None, os: None, error: Some("the connection dropped".into()), interrupted: true, ..account("amy", false, vec![]) });
        assert_eq!(check(&seen, names), Some(if absent { Blocker::LookFailed } else { whole }), "{name}, with an account whose look broke off");
    }
}
