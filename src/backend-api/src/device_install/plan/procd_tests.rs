//! OpenWrt procd 服務、照舊的 ssh 設定與內建 client 的測試（正式環境的 GL-AR750S 盤點）。
//! Tests for OpenWrt procd services, the kept ssh settings and the built-in client (the real GL-AR750S survey).

use super::*;

fn item(kind: &str, what: &str, detail: &str) -> Item {
    Item { kind: kind.into(), what: what.into(), detail: detail.into() }
}

/// GL-AR750S 在正式環境的盤點（一鍵加入裝的 procd 服務、OpenSSH client、root）。/ The GL-AR750S's real survey.
fn router() -> Vec<AccountResult> {
    vec![AccountResult {
        account: "root".into(),
        platform: Some(Platform::Posix),
        os: Some("Linux".into()),
        error: None,
        items: vec![
            item("platform", "Linux", "root root=1"),
            item("found", "process", "12574 /usr/bin/ssh -NT -o ExitOnForwardFailure=yes -o ServerAliveInterval=0 -o ServerAliveCountMax=3 -o TCPKeepAlive=yes -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/root/.ssh/telepy-47xzwr2e.known_hosts -o HostKeyAlias=telepy-telepy.natlee.info-56767 -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info"),
            item("found", "owner", "12574 root /root"),
            item("found", "initd", "/etc/init.d/telepy-47xzwr2e"),
            item("found", "key", "/root/.ssh/telepy_tunnel_ed25519"),
            item("found", "known_hosts", "/root/.ssh/telepy-47xzwr2e.known_hosts"),
        ],
    }]
}

/// 新的 ssh = 舊指令裡這台機器自己的設定 + Telepy 自己管的部分（路線、金鑰、鎖定、轉發）；預設只補沒寫的。
/// The new ssh = the machine's own settings from the old command + what Telepy owns; defaults only fill gaps.
#[test]
fn the_new_ssh_keeps_the_machines_own_settings() {
    let names = Names::new("q7h3m2ka");
    let with = |cmd: &str| {
        let mut r = router();
        r[0].items[1] = item("found", "process", cmd);
        ssh_args(&plan(&r, &names).unwrap(), &names, "telepy-telepy.natlee.info-56767", true)
    };
    let has = |a: &[String], w: &str| a.iter().any(|x| x == w);
    let count = |a: &[String], p: &str| a.iter().filter(|x| x.starts_with(p)).count();
    // 什麼都沒寫：Telepy 的預設，各一次。/ Nothing set: Telepy's defaults, once each.
    let a = with("12574 /usr/bin/ssh -NT -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info");
    assert!(has(&a, "ServerAliveInterval=30") && has(&a, "ServerAliveCountMax=3") && count(&a, "ServerAlive") == 2, "{a:?}");
    // 舊機器要的演算法、位址家族、自己的 keepalive：照舊；不安全的鎖定方式：換成 Telepy 的。
    // An old peer's algorithms, the address family, its own keepalive: kept; loose pinning: replaced by Telepy's.
    let a = with("12574 /usr/bin/ssh -NT -4 -o ServerAliveInterval=15 -o HostKeyAlgorithms=+ssh-rsa -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info");
    assert!(has(&a, "ServerAliveInterval=15") && !has(&a, "ServerAliveInterval=30") && has(&a, "ServerAliveCountMax=3"), "{a:?}");
    assert!(has(&a, "-4") && has(&a, "HostKeyAlgorithms=+ssh-rsa"), "{a:?}");
    assert!(has(&a, "StrictHostKeyChecking=yes") && !has(&a, "StrictHostKeyChecking=no") && has(&a, "UserKnownHostsFile=/root/.ssh/telepy-q7h3m2ka.known_hosts") && !a.iter().any(|x| x.contains("/dev/null")), "{a:?}");
    // 跳板機：改名照舊（路線不變），換連線方式換成新路線。/ A jump host: kept by a rename, replaced by a switch.
    let mut r = router();
    r[0].items[1] = item("found", "process", "12574 /usr/bin/ssh -NT -J admin@bastion.lan:2222 -i /root/.ssh/telepy_tunnel_ed25519 -p 56767 -R 0:127.0.0.1:22 telepy@telepy.natlee.info");
    let mut p = plan(&r, &names).unwrap();
    let a = ssh_args(&p, &names, "x", true);
    assert!(a.windows(2).any(|w| w[0] == "-J" && w[1] == "admin@bastion.lan:2222"), "{a:?}");
    p.route = Some(Route { dest: "telepy@telepy-ssh.natlee.info".into(), port: 56767, carrier: None });
    assert!(!ssh_args(&p, &names, "x", true).contains(&"-J".to_string()));
    assert_eq!(parse_ssh("1 ssh -o ProxyJump=j@b -o Compression -R 0:localhost:22 telepy@h").map(|s| (s.proxy_jump, s.keep)), Some((Some("j@b".into()), vec![])));
}

/// 換連線方式：新代號看現在的 procd 服務是「舊的」，計畫出 procd 方法；init 腳本、安裝與復原腳本都照 OpenWrt 的做法。
/// A switch plans a procd service from the router's current one; the init script and the install / undo scripts follow OpenWrt.
#[test]
fn an_openwrt_router_gets_a_procd_service() {
    let names = Names::new("q7h3m2ka");
    let mut p = plan(&router(), &names).unwrap();
    assert_eq!((p.method, p.account.as_str(), p.sudo, p.run_user.as_str()), (Method::Procd, "root", false, "root"));
    assert_eq!(p.old, vec!["telepy-47xzwr2e".to_string()]);
    p.route = Some(Route { dest: "telepy@telepy-ssh.natlee.info".into(), port: 56767, carrier: Some(RouteCarrier { args: "--tcp telepy-ssh.natlee.info:56767 wss://telepy.natlee.info/ws/gateway/".into(), carrier_url: "https://telepy.natlee.info/api/join/carrier".into(), program: "#!/usr/bin/env python3\n".into(), user_agent: Some("Acme%2F1%20%28x%29".into()) }) });
    let args = ssh_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
    assert!(args.contains(&"telepy-q7h3m2ka@telepy-ssh.natlee.info".to_string()) && args.contains(&"ProxyCommand=/root/.ssh/telepy-q7h3m2ka-ws.sh".to_string()), "{args:?}");
    // 這台在相容模式（ppoll 壞掉，30 秒會讓 ssh 在交換金鑰時逾時）：新服務照舊，不能換回 30。
    // This router runs in compat mode (broken ppoll: 30 s times ssh out during the key exchange); the new service keeps it.
    let compat = |a: &[String]| a.contains(&"ServerAliveInterval=0".to_string()) && a.contains(&"TCPKeepAlive=yes".to_string()) && a.iter().filter(|x| x.starts_with("ServerAlive")).count() == 2;
    assert!(compat(&args), "{args:?}");
    let (path, init) = service_file(&p, &names, &args);
    assert_eq!(path, "/etc/init.d/telepy-q7h3m2ka");
    assert!(init.starts_with("#!/bin/sh /etc/rc.common\n") && init.contains("USE_PROCD=1\nSTART=99") && init.contains("procd_set_param respawn 3600 10 0") && init.contains("procd_set_param env HOME='/root'") && !init.contains("procd_set_param user"), "{init}");
    assert!(init.contains("procd_set_param command '/usr/bin/ssh' '-NT'") && init.contains("'-R' '0:127.0.0.1:22' 'telepy-q7h3m2ka@telepy-ssh.natlee.info'"), "{init}");
    // 載體：先下載這台機器的預編 telepy-carrier（核對 sha256），沒有再 python3；兩者都沒有（路由器常見）就裝沒有載體的
    // 版本、回報 no_carrier。/ The prebuilt carrier first (sha256 checked), python3 second; neither = the carrier-less
    // service, reported as no_carrier.
    let mut q = p.clone();
    q.route.as_mut().unwrap().carrier = None;
    let plain = ssh_args(&q, &names, "telepy-telepy.natlee.info-56767", true);
    assert!(!plain.iter().any(|a| a.contains("ProxyCommand")), "{plain:?}");
    assert!(compat(&plain), "{plain:?}");
    // 改名也一樣。/ A rename too.
    let mut r = plan(&router(), &names).unwrap();
    r.route = None;
    assert!(compat(&ssh_args(&r, &names, "telepy-telepy.natlee.info-56767", true)));
    let script = install_script(&p, &names, &args, "telepy-telepy.natlee.info-56767 ssh-ed25519 AAAA\n", Some(&plain));
    assert!(script.contains("WS_URL='https://telepy.natlee.info/api/join/carrier'") && script.contains("fetch \"$WS_URL/$WS_TARGET/sha256?soft=1\"") && script.contains("Linux/armv7l|Linux/armv7|Linux/armv8l) WS_TARGET=armv7-unknown-linux-musleabihf ;;"), "{script}");
    assert!(script.contains("$S mv -f \"$WS_TMP/bin\" '/root/.ssh/telepy-q7h3m2ka-ws.bin'") && script.contains("elif PY=$(command -v python3 2>/dev/null); then") && script.contains("put '/root/.ssh/telepy-q7h3m2ka-ws.py'"), "{script}");
    assert!(script.contains("if [ -n \"$WS_CMD\" ]; then") && script.contains("out note no_carrier") && script.contains("put '/etc/init.d/telepy-q7h3m2ka'"), "{script}");
    assert!(!script.contains("out failed carrier"), "with a plain version there is nothing to fail: {script}");
    // 網站設定的 User-Agent 進包裝腳本（環境變數：舊的載體忽略它，不會壞）。/ The site's User-Agent goes into the
    // wrapper as a variable (an older carrier ignores it rather than failing).
    assert!(script.contains("%sexec %s %s\\n' 'Telepy reverse tunnel q7h3m2ka' 'export TELEPY_USER_AGENT=Acme%2F1%20%28x%29\n' \"$WS_CMD\""), "{script}");
    assert!(script.contains("'/etc/init.d/telepy-q7h3m2ka' enable") && script.contains("running >/dev/null 2>&1; then $S '/etc/init.d/telepy-q7h3m2ka' restart; else $S '/etc/init.d/telepy-q7h3m2ka' start; fi"), "{script}");
    assert!(script.contains("put '/root/.ssh/telepy-q7h3m2ka.known_hosts'"), "{script}");
    let undo = undo_script(&p, &names);
    assert!(undo.contains("'/etc/init.d/telepy-q7h3m2ka' stop") && undo.contains("disable") && undo.contains("rm -f '/etc/init.d/telepy-q7h3m2ka'"), "{undo}");
    // 沒給純版本：沒有載體就停。/ Without a plain version it stops.
    let strict = install_script(&p, &names, &args, "", None);
    assert!(strict.contains("out failed carrier"), "{strict}");
    assert!(undo.contains("telepy-q7h3m2ka-ws.bin"), "the undo removes the binary too: {undo}");
    // 盤點的呈現：init 腳本是一個服務。/ In the view the init script is a service.
    assert!(parts(&router(), &names).iter().any(|x| x.kind == "service" && x.name == "telepy-47xzwr2e" && !x.private));
}

fn builtin_router() -> Vec<AccountResult> {
    vec![AccountResult {
        account: "root".into(),
        platform: Some(Platform::Posix),
        os: Some("Linux".into()),
        error: None,
        items: vec![
            item("platform", "Linux", "root root=1"),
            item("found", "process", "2210 /root/.ssh/telepy-47xzwr2e-ws.bin tunnel --identity /root/.ssh/telepy_tunnel_ed25519 --known-hosts /root/.ssh/telepy-47xzwr2e.known_hosts --user telepy --server telepy-ssh.natlee.info:56767 --no-proxy --forward 0:192.168.1.1:22 --keepalive 30"),
            item("found", "owner", "2210 root /root"),
            item("found", "initd", "/etc/init.d/telepy-47xzwr2e"),
            item("found", "key", "/root/.ssh/telepy_tunnel_ed25519"),
        ],
    }]
}

/// 內建 client 的指令列：跟 ssh 一樣讀出金鑰、gateway、目標；`--probe` 與沒有金鑰的不算。
/// The built-in client's command line is read like ssh's; a probe or a line without a key is not a tunnel.
#[test]
fn built_in_client_lines_are_read_like_ssh() {
    let s = parse_ssh("2210 /root/.ssh/telepy-ab-ws.bin tunnel --identity /root/.ssh/k --known-hosts=/root/.ssh/kh --server h.example:56767 --ws wss://w.example/ws/gateway/ --forward 0:192.168.1.1:2222").unwrap();
    assert_eq!((s.program.as_str(), s.key.as_deref(), s.port, s.target.as_str(), s.dest.as_str()), ("/root/.ssh/telepy-ab-ws.bin", Some("/root/.ssh/k"), Some(56767), "192.168.1.1:2222", "telepy@h.example"));
    let b = s.builtin.unwrap();
    assert_eq!((b.server.as_deref(), b.ws.as_deref(), b.known_hosts.as_deref()), (Some("h.example:56767"), Some("wss://w.example/ws/gateway/"), Some("/root/.ssh/kh")));
    // 只走網頁 port：主機從網址來、沒有 port；目標省略時是 127.0.0.1:22；`--host-key` 的兩個字不會被當成別的。
    let w = parse_ssh("7 /x/telepy-carrier tunnel --host-key ssh-ed25519 AAAA --identity /k --ws wss://w.example:8443/ws/gateway/ --user tp").unwrap();
    assert_eq!((w.dest.as_str(), w.port, w.target.as_str(), w.key.as_deref()), ("tp@w.example", None, "127.0.0.1:22", Some("/k")));
    assert_eq!(parse_ssh("7 /x/telepy-carrier tunnel --probe --server h:1"), None);
    let u = parse_ssh("7 /x/telepy-carrier tunnel --identity /k --server h:1 --user-agent Acme%2F1 --forward 0:127.0.0.1:22").unwrap();
    assert_eq!(u.builtin.unwrap().user_agent.as_deref(), Some("Acme%2F1"));
    assert_eq!(parse_ssh("7 /x/telepy-carrier tunnel --server h:1 --forward 0:127.0.0.1:22"), None, "no key");
    assert_eq!(parse_ssh("7 /x/telepy-carrier --tcp h:1 wss://h/ws/gateway/"), None, "the ProxyCommand mode is no tunnel");
}

/// 內建 client 的服務可以改名 / 換連線方式：新服務跑新名稱的 binary（從現在跑的那個複製過去），同一把金鑰與目標，
/// 換成自動時 `--server` 與 `--ws` 都給。/ A built-in client's service can be renamed / switched: the new service runs
/// the binary under the new name (copied from the running one), same key and target; automatic gives both ways.
#[test]
fn a_built_in_client_service_is_renamed_and_switched() {
    let names = Names::new("q7h3m2ka");
    let p = plan(&builtin_router(), &names).unwrap();
    assert_eq!((p.method, p.account.as_str(), p.old.clone()), (Method::Procd, "root", vec!["telepy-47xzwr2e".to_string()]));
    let args = ssh_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
    assert_eq!(
        args.join(" "),
        "tunnel --identity /root/.ssh/telepy_tunnel_ed25519 --known-hosts /root/.ssh/telepy-q7h3m2ka.known_hosts --user telepy-q7h3m2ka --server telepy-ssh.natlee.info:56767 --no-proxy --forward 0:192.168.1.1:22 --keepalive 30"
    );
    let (path, init) = service_file(&p, &names, &args);
    assert_eq!(path, "/etc/init.d/telepy-q7h3m2ka");
    assert!(init.contains("procd_set_param command '/root/.ssh/telepy-q7h3m2ka-ws.bin' 'tunnel' '--identity'"), "{init}");
    let script = install_script(&p, &names, &args, "telepy-telepy.natlee.info-56767 ssh-ed25519 AAAA\n", None);
    assert!(script.contains("$S cp -f '/root/.ssh/telepy-47xzwr2e-ws.bin' '/root/.ssh/telepy-q7h3m2ka-ws.bin'.telepy-new"), "{script}");
    assert!(!script.contains("WS_URL=") && !script.contains("out failed carrier 'no prebuilt"), "nothing to download: {script}");
    assert!(undo_script(&p, &names).contains("telepy-q7h3m2ka-ws.bin"), "the undo removes the copy");
    // 換成自動 / 只走網頁 port / 只走 SSH 的 port。/ Switching to automatic, the web port only, the SSH port only.
    let carrier = |args: &str| Some(RouteCarrier { args: args.into(), carrier_url: "https://t/api/join/carrier".into(), program: String::new(), user_agent: None });
    let mut q = p.clone();
    q.route = Some(Route { dest: "telepy@ssh.example".into(), port: 2222, carrier: carrier("--tcp ssh.example:2222 wss://t.example/ws/gateway/") });
    let a = ssh_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--ws wss://t.example/ws/gateway/") && a.contains("--server ssh.example:2222"), "{a}");
    q.route.as_mut().unwrap().carrier = carrier("wss://t.example/ws/gateway/");
    let a = ssh_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--ws wss://t.example/ws/gateway/") && !a.contains("--server"), "{a}");
    q.route.as_mut().unwrap().carrier = None;
    let a = ssh_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--server ssh.example:2222") && !a.contains("--ws"), "{a}");
    // 舊指令帶的 --user-agent 照舊（跑著的 binary 認得它）。/ A --user-agent on the old line is kept.
    q.spec.builtin.as_mut().unwrap().user_agent = Some("Acme%2F1".into());
    let a = ssh_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--no-proxy --user-agent Acme%2F1 --forward"), "{a}");
    q.spec.builtin.as_mut().unwrap().user_agent = None;
    let auto_script = install_script(&q, &names, &args, "", Some(&args));
    assert!(!auto_script.contains("no_carrier"), "the built-in client always has its carrier: {auto_script}");
    // 盤點：它是這條隧道正在跑的程序，init 腳本是服務。/ In the view: the running process and the init script.
    let parts = parts(&builtin_router(), &Names::new("47xzwr2e"));
    assert!(parts.iter().any(|x| x.kind == "process" && x.private) && parts.iter().any(|x| x.kind == "service" && x.private));
    assert_eq!(plan(&builtin_router(), &Names::new("47xzwr2e")).unwrap_err(), Blocker::NothingToRename);
}
