//! OpenWrt procd 服務、照舊的 ssh 設定與內建 client 的測試（正式環境的 GL-AR750S 盤點）。
//! Tests for OpenWrt procd services, the kept ssh settings and the built-in client (the real GL-AR750S survey).

use super::tests::launched_args;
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
        interrupted: false,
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
        launched_args(&plan(&r, &names).unwrap(), &names, "telepy-telepy.natlee.info-56767", true)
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
    let a = launched_args(&p, &names, "x", true);
    assert!(a.windows(2).any(|w| w[0] == "-J" && w[1] == "admin@bastion.lan:2222"), "{a:?}");
    p.route = Some(Route { dest: "telepy@telepy-ssh.natlee.info".into(), port: 56767, carrier: None });
    assert!(!launched_args(&p, &names, "x", true).contains(&"-J".to_string()));
    assert_eq!(parse_ssh("1 ssh -o ProxyJump=j@b -o Compression -R 0:localhost:22 telepy@h").map(|s| (s.proxy_jump, s.keep)), Some((Some("j@b".into()), vec![])));
    // `ssh://user@host:port`：port 在網址裡，新設定把主機與 port 分開記。/ `ssh://user@host:port`: the port is in the
    // URI, and the new settings hold host and port apart.
    let mut r = router();
    r[0].items[1] = item("found", "process", "12574 /usr/bin/ssh -NT -i /root/.ssh/telepy_tunnel_ed25519 -R 0:127.0.0.1:22 ssh://telepy@gw.example:24242");
    let p = plan(&r, &names).unwrap();
    let set = settings(&p, &names, "x", true);
    let get = |k: &str| set.iter().find(|x| x.key == k).map(|x| x.value.as_str());
    assert_eq!((get("GATEWAY_USER"), get("GATEWAY_HOST"), get("GATEWAY_PORT")), (Some("telepy"), Some("gw.example"), Some("24242")), "{set:?}");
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
    let alias = "telepy-telepy.natlee.info-56767";
    let args = launched_args(&p, &names, alias, true);
    // 經載體：ProxyCommand 是這個安裝自己的啟動腳本（沒有另外的包裝腳本）。/ Through the carrier: the ProxyCommand is
    // the install's own launcher (no wrapper file of its own).
    assert!(args.contains(&"telepy-q7h3m2ka@telepy-ssh.natlee.info".to_string()) && args.contains(&"ProxyCommand=/bin/sh".to_string()) && args.contains(&"carrier".to_string()), "{args:?}");
    // 這台在相容模式（ppoll 壞掉，30 秒會讓 ssh 在交換金鑰時逾時）：新服務照舊，不能換回 30。
    // This router runs in compat mode (broken ppoll: 30 s times ssh out during the key exchange); the new service keeps it.
    let compat = |a: &[String]| a.contains(&"ServerAliveInterval=0".to_string()) && a.contains(&"TCPKeepAlive=yes".to_string()) && a.iter().filter(|x| x.starts_with("ServerAlive")).count() == 2;
    assert!(compat(&args), "{args:?}");
    let set = settings(&p, &names, alias, true);
    assert!(set.iter().any(|x| x.key == "KEEPALIVE" && x.value == "0") && set.iter().any(|x| x.key == "TCP_KEEPALIVE" && x.value == "yes") && !set.iter().any(|x| x.key == "ARG" && x.value.contains("Alive")), "keepalive has keys of its own: {set:?}");
    // 載體：先下載這台機器的預編 telepy-carrier（核對 sha256），沒有再 python3；兩者都沒有（路由器常見）就裝不經載體的、
    // 回報 no_carrier。/ The prebuilt carrier first (sha256 checked), python3 second; neither = the carrier-less
    // service, reported as no_carrier.
    let mut q = p.clone();
    q.route.as_mut().unwrap().carrier = None;
    let plain = launched_args(&q, &names, alias, true);
    assert!(!plain.iter().any(|a| a.contains("ProxyCommand")), "{plain:?}");
    assert!(compat(&plain), "{plain:?}");
    // 改名也一樣。/ A rename too.
    let mut r = plan(&router(), &names).unwrap();
    r.route = None;
    assert!(compat(&launched_args(&r, &names, alias, true)));
    let script = install_script(&p, &names, &set, "telepy-telepy.natlee.info-56767 ssh-ed25519 AAAA\n", true, Some("47xzwr2e"));
    assert!(script.contains("WS_FROM='https://telepy.natlee.info/api/join/carrier'") && script.contains("fetch \"$WS_FROM/$WS_TARGET/sha256?soft=1\"") && script.contains("Linux/armv7l|Linux/armv7|Linux/armv8l) WS_TARGET=armv7-unknown-linux-musleabihf ;;"), "{script}");
    assert!(script.contains("$S mv -f \"$WS_TMP/bin\" '/root/.ssh/telepy-q7h3m2ka-ws.bin'") && script.contains("elif PY=$(command -v python3 2>/dev/null); then") && script.contains("put '/root/.ssh/telepy-q7h3m2ka-ws.py'"), "{script}");
    assert!(script.contains("if [ -n \"$C_PROG\" ]; then\n    ti_set WAY auto\n    ti_set WS_URL 'wss://telepy.natlee.info/ws/gateway/'\n    ti_set CARRIER \"$C_PROG\"") && script.contains("out note no_carrier"), "{script}");
    assert!(!script.contains("out failed carrier"), "with the SSH port to fall back on there is nothing to fail: {script}");
    // 網站設定的 User-Agent 進設定檔（啟動腳本把它交給載體；舊的載體忽略它，不會壞）。/ The site's User-Agent goes
    // into the settings (the launcher hands it to the carrier; an older carrier ignores it rather than failing).
    assert!(script.contains("    ti_set USER_AGENT 'Acme%2F1%20%28x%29'\n"), "{script}");
    // 服務檔由共用的安裝程式照 OpenWrt 的做法寫。/ The service file is written by the shared installer, the OpenWrt way.
    assert!(script.contains("TI_USER='root'\nTI_HOME='/root'\nTI_SERVICE=procd\nTI_SYSTEM=1\n"), "{script}");
    let lib = crate::device_install::conf::install_lib();
    assert!(lib.contains("#!/bin/sh /etc/rc.common") && lib.contains("USE_PROCD=1\\nSTART=99") && lib.contains("procd_set_param respawn 3600 10 0") && lib.contains("procd_set_param command /bin/sh %s"), "the installer writes a procd init script");
    assert!(lib.contains("if ti_sys \"$TI_FILE\" running >/dev/null 2>&1; then ti_sys \"$TI_FILE\" restart; else ti_sys \"$TI_FILE\" start; fi"), "a fresh service is started, a running one restarted");
    assert!(script.contains("put '/root/.ssh/telepy-q7h3m2ka.known_hosts'"), "{script}");
    // 被換掉的那個安裝的設定：這台機器的代理與紀錄帶到新檔。/ The replaced install's settings: the machine's proxy and
    // the record are carried into the new file.
    assert!(script.contains("OLD_CONF='/root/.ssh/telepy-47xzwr2e.install'\nti_carry \"$OLD_CONF\" HTTP_PROXY "), "{script}");
    let undo = undo_script(&p, &names);
    assert!(undo.contains("TI_SERVICE=procd\n") && undo.contains("\nti_remove\n") && lib.contains("\"$(ti_base)-ws.bin\""), "the undo removes the service and the carrier too: {undo}");
    // 不能退回只走 SSH 的 port：沒有載體就停。/ With no falling back to the SSH port, it stops without a carrier.
    let strict = install_script(&p, &names, &set, "", false, None);
    assert!(strict.contains("out failed carrier 'no prebuilt"), "{strict}");
    // 盤點的呈現：init 腳本是一個服務。/ In the view the init script is a service.
    assert!(parts(&router(), &names).iter().any(|x| x.kind == "service" && x.name == "telepy-47xzwr2e" && !x.private));
}

fn builtin_router() -> Vec<AccountResult> {
    vec![AccountResult {
        account: "root".into(),
        platform: Some(Platform::Posix),
        os: Some("Linux".into()),
        error: None,
        interrupted: false,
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
    let args = launched_args(&p, &names, "telepy-telepy.natlee.info-56767", true);
    assert_eq!(
        args.join(" "),
        "tunnel --identity /root/.ssh/telepy_tunnel_ed25519 --known-hosts /root/.ssh/telepy-q7h3m2ka.known_hosts --user telepy-q7h3m2ka --server telepy-ssh.natlee.info:56767 --no-proxy --forward 0:192.168.1.1:22 --keepalive 30"
    );
    let set = settings(&p, &names, "telepy-telepy.natlee.info-56767", true);
    let script = install_script(&p, &names, &set, "telepy-telepy.natlee.info-56767 ssh-ed25519 AAAA\n", false, None);
    assert!(script.contains("TI_SERVICE=procd\n") && script.contains("ti_set CLIENT 'builtin'\n") && script.contains("ti_set CLIENT_BIN '/root/.ssh/telepy-q7h3m2ka-ws.bin'\n"), "{script}");
    assert!(script.contains("$S cp -f '/root/.ssh/telepy-47xzwr2e-ws.bin' '/root/.ssh/telepy-q7h3m2ka-ws.bin'.telepy-new"), "{script}");
    assert!(!script.contains("WS_FROM=") && !script.contains("out failed carrier 'no prebuilt"), "nothing to download: {script}");
    assert!(undo_script(&p, &names).contains("\nti_remove\n"), "the undo removes the copy with the rest");
    // 換成自動 / 只走網頁 port / 只走 SSH 的 port。/ Switching to automatic, the web port only, the SSH port only.
    let carrier = |args: &str| Some(RouteCarrier { args: args.into(), carrier_url: "https://t/api/join/carrier".into(), program: String::new(), user_agent: None });
    let mut q = p.clone();
    q.route = Some(Route { dest: "telepy@ssh.example".into(), port: 2222, carrier: carrier("--tcp ssh.example:2222 wss://t.example/ws/gateway/") });
    let a = launched_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--ws wss://t.example/ws/gateway/") && a.contains("--server ssh.example:2222"), "{a}");
    q.route.as_mut().unwrap().carrier = carrier("wss://t.example/ws/gateway/");
    let a = launched_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--ws wss://t.example/ws/gateway/") && !a.contains("--server"), "{a}");
    q.route.as_mut().unwrap().carrier = None;
    let a = launched_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--server ssh.example:2222") && !a.contains("--ws"), "{a}");
    // 舊指令帶的 --user-agent 照舊（跑著的 binary 認得它）。/ A --user-agent on the old line is kept.
    q.spec.builtin.as_mut().unwrap().user_agent = Some("Acme%2F1".into());
    let a = launched_args(&q, &names, "x", true).join(" ");
    assert!(a.contains("--no-proxy --user-agent Acme%2F1 --forward"), "{a}");
    q.spec.builtin.as_mut().unwrap().user_agent = None;
    let auto_script = install_script(&q, &names, &settings(&q, &names, "x", true), "", true, None);
    assert!(!auto_script.contains("no_carrier"), "the built-in client always has its carrier: {auto_script}");
    // 盤點：它是這條隧道正在跑的程序，init 腳本是服務。/ In the view: the running process and the init script.
    let parts = parts(&builtin_router(), &Names::new("47xzwr2e"));
    assert!(parts.iter().any(|x| x.kind == "process" && x.private) && parts.iter().any(|x| x.kind == "service" && x.private));
    assert_eq!(plan(&builtin_router(), &Names::new("47xzwr2e")).unwrap_err(), Blocker::NothingToRename);
}

/// dbclient 跑的服務（沒有 OpenSSH、也沒有內建 client 可用的路由器）：讀得出它的指令，更新檔案時新安裝照 dbclient 的
/// 寫法組指令、路線照舊；換連線方式不行（它把主機釘在帳號自己的 known_hosts 裡）。
/// A service run by dbclient (a router with neither OpenSSH nor a usable built-in client): its command is read, an
/// update of the files builds the new install's command dbclient's way with the route kept; a switch is not possible
/// (it pins the host in the account's own known_hosts).
#[test]
fn a_dbclient_service_is_read_and_updated_with_its_route_kept() {
    let names = Names::new("q7h3m2ka");
    let line = "12574 /usr/bin/dbclient -N -T -K 30 -I 0 -o ExitOnForwardFailure=yes -J /root/.ssh/telepy-47xzwr2e-ws.sh -i /root/.ssh/telepy_tunnel_dropbear -p 56767 -R 0:192.168.1.1:22 telepy@telepy-ssh.natlee.info";
    let s = parse_ssh(line).unwrap();
    assert!(s.dbclient && s.builtin.is_none());
    assert_eq!((s.program.as_str(), s.key.as_deref(), s.port, s.target.as_str(), s.dest.as_str()), ("/usr/bin/dbclient", Some("/root/.ssh/telepy_tunnel_dropbear"), Some(56767), "192.168.1.1:22", "telepy@telepy-ssh.natlee.info"));
    assert_eq!((s.proxy_command.as_deref(), s.keep.clone()), (Some("/root/.ssh/telepy-47xzwr2e-ws.sh"), vec!["-K".to_string(), "30".to_string()]));
    // 選項疊在一起、-J 在最後、值黏在選項後面、自己的代理指令（有空白）。/ Clustered flags, -J last, a glued value,
    // an own proxy command with spaces.
    let s2 = parse_ssh("1 dbclient -NT -K60 -c aes128-ctr -i /k -p 22 -R 0:localhost:22 -J /usr/bin/corkscrew proxy 3128 h 22 telepy@h").unwrap();
    assert_eq!((s2.proxy_command.as_deref(), s2.dest.as_str(), s2.keep.clone()), (Some("/usr/bin/corkscrew proxy 3128 h 22"), "telepy@h", ["-K", "60", "-c", "aes128-ctr"].map(String::from).to_vec()));
    assert!(parse_ssh("1 dbclient -N -i /k -p 22 telepy@h").is_none(), "no forward: not a tunnel");
    // 代理指令自己帶選項：/proc 裡分不出它在哪裡結束，讀錯會把它的金鑰與 port 當成通道的，所以整行不讀。
    // A proxy command with options of its own: /proc has lost where it ends, and a wrong read would take its key and
    // port for the tunnel's, so the line is not read.
    for odd in [
        "1 dbclient -N -i /tunnel -p 24242 -R 0:127.0.0.1:22 -J dbclient -i /jump -p 2222 -B gw:24242 alice@bastion telepy@gw",
        "1 dbclient -N -R 0:127.0.0.1:22 -J dbclient -i /jump -B gw:24242 alice@bastion -i /tunnel -p 24242 telepy@gw",
        "1 dbclient -N -i /tunnel -p 24242 -R 0:127.0.0.1:22 telepy@gw other@word",
        "1 dbclient -N -i /tunnel -p 24242 -R 0:localhost:22 -J dbclient alice@jump -B gw:24242 telepy@gw",
    ] {
        assert!(parse_ssh(odd).is_none(), "{odd}");
    }

    let mut r = router();
    r[0].items[1] = item("found", "process", line);
    let p = plan(&r, &names).unwrap();
    assert_eq!((p.method, p.spec.dbclient), (Method::Procd, true));
    let set = settings(&p, &names, "telepy-telepy.natlee.info-56767", true);
    let get = |k: &str| set.iter().find(|x| x.key == k).map(|x| x.value.as_str());
    assert_eq!((get("CLIENT"), get("CLIENT_BIN"), get("KEEPALIVE"), get("GATEWAY_PORT"), get("KEY")), (Some("dbclient"), Some("/usr/bin/dbclient"), Some("30"), Some("56767"), Some("/root/.ssh/telepy_tunnel_dropbear")), "{set:?}");
    assert!(!set.iter().any(|x| ["HOST_KEY_ALIAS", "HOST_KEY_CHECK", "KNOWN_HOSTS", "ARG", "PROXY_COMMAND", "KEEPALIVE_COUNT"].contains(&x.key)), "dbclient has no known_hosts file of its own, and the join's wrapper is not the owner's proxy: {set:?}");
    assert_eq!(carrier_plan(&p), CarrierPlan::Reuse { wrapper: "/root/.ssh/telepy-47xzwr2e-ws.sh".into() });
    let shown = super::tests::launched(&set, &names, &[("WAY", "auto"), ("WS_URL", "wss://telepy.natlee.info/ws/gateway/"), ("CARRIER", "/root/.ssh/telepy-q7h3m2ka-ws.bin")]);
    assert_eq!(
        shown.lines().next().unwrap_or_default(),
        "/usr/bin/dbclient -N -T -K 30 -I 0 -o ExitOnForwardFailure=yes -J /bin/sh 'LAUNCHER_DIR/telepy-q7h3m2ka.sh' carrier -i /root/.ssh/telepy_tunnel_dropbear -p 56767 -R 0:192.168.1.1:22 telepy-q7h3m2ka@telepy-ssh.natlee.info"
    );
    // 它在共用 known_hosts 裡加過的那幾行（舊紀錄裡列著）帶到新設定檔，之後才刪得掉。
    // The lines it added to the shared known_hosts (listed in the old record) are carried into the new settings, so
    // they can still be removed later.
    let script = install_script(&p, &names, &set, "", false, Some("47xzwr2e"));
    assert!(script.contains("OLD_CONF='/root/.ssh/telepy-47xzwr2e.install'") && script.contains("DBCLIENT_KNOWN_HOSTS KNOWN_HOSTS_LINE"), "{script}");
    // 沒有載體的（只走 SSH 的 port）。/ Without a carrier (the SSH port only).
    let mut plain = router();
    plain[0].items[1] = item("found", "process", "12574 /usr/bin/dbclient -N -T -K 30 -I 0 -o ExitOnForwardFailure=yes -i /root/.ssh/telepy_tunnel_dropbear -p 56767 -R 0:192.168.1.1:22 telepy@telepy-ssh.natlee.info");
    let q = plan(&plain, &names).unwrap();
    let line = super::tests::launched(&settings(&q, &names, "x", true), &names, &[]);
    assert_eq!(line.trim(), "/usr/bin/dbclient -N -T -K 30 -I 0 -o ExitOnForwardFailure=yes -i /root/.ssh/telepy_tunnel_dropbear -p 56767 -R 0:192.168.1.1:22 telepy-q7h3m2ka@telepy-ssh.natlee.info");
    // 這一行只有登入名稱帶著代號；GATEWAY_USER 不叫 telepy 時也要認得出是新安裝的（不然拆舊的時候會連它一起停）。
    // Only the login carries the id on this line; with another GATEWAY_USER it must still be known as the new
    // install's (else removing the old one would stop it too).
    assert!(names.owns(line.trim()) && names.owns("/usr/bin/dbclient -N -i /k -p 1 -R 0:127.0.0.1:22 relay-q7h3m2ka@gw"));
    assert!(!names.owns("/usr/bin/dbclient -N -i /k -p 1 -R 0:127.0.0.1:22 relay@gw") && !Names::new("zzzzzzzz").owns(line.trim()));
}
