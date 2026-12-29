//! `telepy vpn --check`、真正跑起 VPN（`vpn_run`）、VPN 輸出的折行上色，以及特權那一半：`_vpn`、`vpn-service`、
//! `_vpn-service`。
//! `telepy vpn --check`, running the VPN (`vpn_run`), wrapping and colouring its output, and the privileged half:
//! `_vpn`, `vpn-service`, `_vpn-service`.

use super::*;

/// `telepy vpn --check`：不開 VPN，先說它會做什麼（導哪些網段、哪些留在原本的路上），再真的開 `ssh -D`，經裝置去連
/// 幾台已知的主機（掃描看過有開 port 的，加上 `--probe`）。除了虛擬網卡以外整條路都走過一遍，而且不需要 root。
/// `telepy vpn --check`: without starting the VPN, say what it would do (what is routed, what keeps its own path), then
/// really open `ssh -D` and reach a few known hosts through the device (ones a scan saw with an open port, plus
/// `--probe`). That walks the whole path except the TUN device, and needs no root.
#[allow(clippy::too_many_arguments)]
pub(super) fn vpn_check(path: VpnPath, plan: &VpnPlan, tunnel: &str, target: &str, hosts: &[Value], probes: &[String]) -> Result<i32> {
    let everything = vpn::everything(&plan.nets);
    let list = |nets: &[vpn::Net]| nets.iter().map(|n| if n.prefix == 32 { n.addr.to_string() } else { n.to_string() }).collect::<Vec<_>>().join(ts!(", "));
    ui::tell_out(color::PLAIN, &if everything { tr!("Would route through {tunnel}: everything (sites see the device's address)") } else { tr!("Would route through {tunnel}: {}", list(&plan.nets)) });
    if everything {
        let extra_hosts: Vec<vpn::Net> = plan.nets.iter().copied().filter(|n| n.prefix != 0).collect();
        if !extra_hosts.is_empty() {
            ui::tell_out(color::PLAIN, &tr!("  and, host by host on a network this computer shares: {}", list(&extra_hosts)));
        }
    }
    if plan.block_v6 {
        ui::tell_out(color::PLAIN, ts!("  This computer's own networks stay local. IPv6 is refused while it runs."));
    } else if everything {
        ui::tell_out(color::PLAIN, ts!("  This computer's own networks stay local. IPv6 stays on your own network (--keep-ipv6): sites that support IPv6 see this computer's own address."));
    }
    if !plan.bypass.is_empty() {
        ui::tell_out(color::PLAIN, &tr!("  Kept on your own network: {} (the Telepy server; the VPN's own connection)", plan.bypass.join(ts!(", "))));
    }
    ui::tell_out(color::PLAIN, if plan.carrier { ts!("  Carried: TCP, and DNS as TCP. With the device's carrier (when it has one) also ping and UDP, and TCP goes through it.") } else { ts!("  Carried: TCP, and DNS as TCP. Not ping or other UDP: a ping that gets no answer is expected.") });
    if !plan.domains.is_empty() {
        let domains = plan.domains.join(ts!(", "));
        ui::tell_out(color::PLAIN, &match plan.dns_server {
            Some(s) => tr!("  Names under {domains}: asked of {s} through the device"),
            None => tr!("  Names under {domains}: found by the device"),
        });
    }
    // 要試的目標：--probe 的，再來是掃描看過、在路由範圍裡、有開 port 的主機（最多 5 個）。
    // What to try: the --probe ones, then scanned hosts inside the routed networks with an open port (5 at most).
    let mut tries: Vec<(std::net::Ipv4Addr, u16, String)> = Vec::new();
    for p in probes {
        let (h, port) = p.rsplit_once(':').ok_or_else(|| anyhow!(ts!("--probe takes host:port, e.g. 192.168.1.20:22")))?;
        let ip: std::net::Ipv4Addr = h.parse().map_err(|_| anyhow!(ts!("--probe takes an IPv4 address and a port, e.g. 192.168.1.20:22")))?;
        tries.push((ip, port.parse().map_err(|_| anyhow!(tr!("'{port}' is not a port")))?, String::new()));
    }
    for h in hosts {
        if tries.len() >= probes.len().saturating_add(5) {
            break;
        }
        let Some(ip) = h["address"].as_str().and_then(|a| a.parse::<std::net::Ipv4Addr>().ok()) else { continue };
        let Some(port) = h["open_ports"].as_array().and_then(|p| p.first()).and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()) else { continue };
        if plan.nets.iter().any(|n| n.contains(ip)) && !tries.iter().any(|(i, _, _)| *i == ip) {
            let label = h["label"].as_str().or(h["hostname"].as_str()).unwrap_or("").to_string();
            tries.push((ip, port, label));
        }
    }
    if tries.is_empty() {
        ui::tell_out(color::PLAIN, &tr!("Nothing to try: Telepy knows no host with an open port in these networks. Scan first (telepy lan scan {tunnel}) or name one: --probe 192.168.1.20:22"));
        return Ok(0);
    }
    let (port, source) = match path {
        VpnPath::Ssh { file, alias, extra, .. } => {
            ui::tell_out(color::PLAIN, ts!("Trying the device's network through its sshd (the same path the VPN uses)…"));
            let port = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
            let mut c = Command::new("ssh");
            c.arg("-F").arg(&file).args(["-N", "-o", "ExitOnForwardFailure=yes", "-D"]).arg(format!("127.0.0.1:{port}")).args(&extra).arg(&alias);
            dies_with_us(&mut c);
            (port, SocksSource::Ssh(start_socks(c, port).map_err(|e| anyhow!(tr!("The SSH connection to {tunnel} didn't come up: {e}. Run with --ssh-opt -v to see why.")))?))
        }
        VpnPath::Proxy { api, tunnel: id, account } => {
            ui::tell_out(color::PLAIN, ts!("Trying the device's network through Telepy's device proxy (the same path the VPN uses)…"));
            let b = proxy::spawn(api, id, account, "telepy vpn")?;
            (b.port, SocksSource::Proxy(b))
        }
    };
    let mut failed: usize = 0;
    for (ip, p, label) in &tries {
        let started = std::time::Instant::now();
        let what = if label.is_empty() { format!("{ip}:{p}") } else { format!("{ip}:{p} ({label})") };
        match socks_probe(port, *ip, *p) {
            Ok(()) => ui::tell_out(color::PLAIN, &format!("  {} {}", color::out(color::GOOD, ts!("ok")), tr!("{what}: reached in {} ms", started.elapsed().as_millis()))),
            Err(e) => {
                failed = failed.saturating_add(1);
                // SOCKS 的答覆是引擎那一半的英文（`wire_str!`）。/ A SOCKS reply is the engine half's English (`wire_str!`).
                ui::tell_out(color::PLAIN, &format!("  {} {what}: {}", color::out(color::BAD, ts!("failed")), lang::wire::said(&e)));
            }
        }
    }
    source.end();
    if failed == 0 {
        // 開始的指令跟這次檢查的範圍一樣（自己指定的網段要寫回去）。/ The start command covers what was just checked (named networks included).
        let scope = if everything {
            " --all".to_string()
        } else { plan.nets.iter().map(|n| format!(" {}", if n.prefix == 32 { n.addr.to_string() } else { n.to_string() })).collect::<String>() };
        // 不收 IPv6 是這個人說的，開始的指令也要帶著。/ Leaving IPv6 alone is what this person said, and the start command says it too.
        let scope = if everything && !plan.block_v6 { format!("{scope} --keep-ipv6") } else { scope };
        ui::tell_out(color::PLAIN, &tr!("The path works. Start it: telepy vpn {target}{scope}"));
    } else if failed == tries.len() {
        ui::tell_out(color::PLAIN, ts!("Nothing was reached. If the device's sshd forbids forwarding (AllowTcpForwarding) nothing can go through it; otherwise those hosts may be off or on another network."));
    }
    Ok(i32::from(failed > 0))
}

/// 經本機的 SOCKS（`ssh -D`）連一個位址：連上就算。/ Connects to an address through the local SOCKS (`ssh -D`); connected = fine.
fn socks_probe(socks_port: u16, ip: std::net::Ipv4Addr, port: u16) -> std::result::Result<(), String> {
    use std::io::{Read, Write};
    let limit = std::time::Duration::from_secs(8);
    let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], socks_port)), limit).map_err(|e| tr!("the SSH connection went away ({e})"))?;
    let _ = s.set_read_timeout(Some(limit));
    let _ = s.set_write_timeout(Some(limit));
    // ssh 對連不上的目標常常不回 SOCKS 錯誤、直接關掉這條連線。/ For a target it can't reach, ssh often closes the connection instead of answering with a SOCKS error.
    let io = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => ts!("no answer in 8 s").to_string(),
        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => ts!("the device could not connect to it (refused, or no such host)").to_string(),
        _ => tr!("the SSH connection went away ({e})"),
    };
    s.write_all(&[5, 1, 0]).map_err(io)?;
    let mut hello = [0u8; 2];
    s.read_exact(&mut hello).map_err(io)?;
    s.write_all(&vpn::socks5_connect(ip, port)).map_err(io)?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).map_err(io)?;
    let rest = vpn::socks5_reply_rest(head)?;
    let mut tail = vec![0u8; rest];
    s.read_exact(&mut tail).map_err(io)?;
    Ok(())
}

/// `ssh -D` 開 SOCKS（裝置的 sshd 開 direct-tcpip，斷了自己重連），再用 root 開虛擬網卡把網段導過去。
/// `ssh -D` for SOCKS (the device's sshd opens direct-tcpip; reconnected when it drops), then root brings up the TUN device.
/// Windows 沒有 sudo：已經是管理員的終端機就在這個程序裡做；不然特權那一半在另一個程序裡，用 Windows 的提示（UAC）
/// 啟動，或交給裝好的服務（第一次會問要哪一種），見 `vpn_link.rs`。
/// Windows has no sudo: in an administrator terminal the engine runs in this process; otherwise the privileged half is
/// another process, started through Windows' prompt (UAC) or handed to the installed service (asked the first time),
/// see `vpn_link.rs`.
pub(super) fn vpn_run(path: VpnPath, plan: &VpnPlan, tunnel: &str) -> Result<i32> {
    // 從這裡起每一句都帶時間：VPN 常常一跑好幾個鐘頭，事後要看得出斷線、重連是幾點的事。
    // From here every sentence carries the time: a VPN often runs for hours, and a drop or a reconnect must say when.
    ui::stamp_lines(true);
    #[cfg(windows)]
    let (wintun, far) = {
        let dll = wintun::ensure()?;
        (Some(dll), if wintun::elevated() { None } else { Some(admin::far_half()?) })
    };
    #[cfg(unix)]
    let (wintun, far): (Option<PathBuf>, Option<Far>) = (None, if unsafe { libc::geteuid() } == 0 { None } else { Some(admin::far_half()?) });
    // SOCKS 的來源：`ssh -D`（斷了由 keeper 重連），或背景的裝置代理（每條連線各自一條 WebSocket，不用重連）。
    // The SOCKS source: `ssh -D` (the keeper reconnects it), or the background device proxy (one WebSocket per
    // connection, nothing to reconnect).
    let mut asker: Option<(Api, i64)> = None;
    let (port, ssh_parts, mut proxy_source) = match path {
        VpnPath::Ssh { file, alias, extra, api, tunnel } => {
            let port = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
            asker = Some((api, tunnel));
            (port, Some((file, alias, extra)), None)
        }
        VpnPath::Proxy { api, tunnel: id, account } => {
            let b = proxy::spawn(api, id, account, "telepy vpn")?;
            ui::tell(color::PLAIN, ts!("Going through Telepy's device proxy (the web port; no SSH key)."));
            (b.port, None, Some(b))
        }
    };
    // macOS / Linux：`ssh -D` 當主連線，carrier 那一條走同一條 SSH 連線（OpenSSH 的連線共用），裝置那邊只看到一次登入、
    // 即時 session 也只有一列。Windows 的 OpenSSH 沒有這個功能，兩條各自連。
    // macOS / Linux: `ssh -D` is the master and the carrier's session rides the same SSH connection (OpenSSH's
    // connection sharing), so the device sees one login and Live sessions one row. OpenSSH on Windows has no such
    // thing; there the two connect separately.
    let control = (cfg!(unix) && plan.carrier).then(|| creds::config_dir().join(format!("vpn-{}.ssh", std::process::id())));
    if control.is_some() {
        std::fs::create_dir_all(creds::config_dir())?;
    }
    let make = ssh_parts.as_ref().map(|(file, alias, extra)| {
        let (file, alias, extra, control) = (file.clone(), alias.clone(), extra.clone(), control.clone());
        move || {
            let mut c = Command::new("ssh");
            c.arg("-F").arg(&file).args(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-D"]).arg(format!("127.0.0.1:{port}"));
            if let Some(path) = &control {
                c.arg("-o").arg("ControlMaster=yes").arg("-o").arg(format!("ControlPath={}", path.display()));
            }
            c.args(&extra).arg(&alias);
            dies_with_us(&mut c);
            c
        }
    });
    let spawned = std::time::Instant::now();
    let ssh = match &make {
        Some(make) => Some(start_socks(make(), port).map_err(|e| anyhow!(tr!("The SSH connection to {tunnel} didn't come up: {e}. Run with --ssh-opt -v to see why.")))?),
        None => None,
    };
    let life = (spawned, std::time::Instant::now());
    // 從這裡起 Ctrl-C 只是「收工」：等引擎收好再走。/ From here Ctrl-C means "stop": wait for the engine to clean up.
    // （Windows：引擎自己接 Ctrl-C，收工時設 VPN_STOP。/ Windows: the engine takes Ctrl-C itself and sets VPN_STOP when it stops.)
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, vpn_on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGTERM, vpn_on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    let keeper = match (ssh, make) {
        (Some(ssh), Some(make)) => {
            let tunnel = tunnel.to_string();
            // 斷線時先問 Telepy：這條連線是不是被結束的。5 秒內問不到（網路斷了、舊伺服器）就當一般斷線。
            // On a drop ask Telepy first whether this connection was ended. No answer in 5 s (the network is down, an
            // older server) = an ordinary drop.
            // 「斷線到現在」問之前、答案回來各量一次：伺服器說的「多久以前被結束」要落在這中間才是同一件事；這條 ssh
            // 從啟動、從連上到斷線各多久，拿去對伺服器說的「它活了多久」（`vpn::ended_by`）。
            // "Since the drop" is measured before asking and when the answer is back: the server's "ended how long
            // ago" must fall in between to be the same event; how long this ssh ran, from its start and from its
            // connection to the drop, is held against the server's "how long it lived" (`vpn::ended_by`).
            let ended: AskEnded = std::sync::Arc::new(move |spawned, ready, dropped: std::time::Instant| {
                let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
                let (api, id) = asker.as_ref()?;
                let asked_after_ms = ms(dropped.elapsed());
                let answer = api.json_timeout(Method::GET, "/api/sessions/ended", None, Some(std::time::Duration::from_secs(5))).ok()?;
                let d = vpn::Dropped { since_spawn_ms: ms(dropped.duration_since(spawned)), since_ready_ms: ms(dropped.duration_since(ready)), asked_after_ms, answered_after_ms: ms(dropped.elapsed()) };
                vpn::ended_by(&answer, *id, d)
            });
            Some(std::thread::spawn(move || keep_socks(ssh, life, make, port, &tunnel, ended)))
        }
        _ => None,
    };
    // `--carrier`：另一條 SSH 在裝置上啟動 carrier 的 agent（只讀、不寫、SSH 一斷就結束）。只有 SSH 那條路有（vpn_cmd 已擋）。
    // `--carrier`: another SSH session starts the carrier's agent on the device (reads only, writes nothing, ends with
    // SSH). Only on the SSH path (vpn_cmd refuses it otherwise).
    let limited = if plan.carrier && ssh_parts.is_some() { forwarding_limited(port, vpn_stopping) } else { None };
    let bridge = if let (Some(limited), Some((file, alias, extra))) = (limited, ssh_parts.as_ref()) {
        let (file, alias, extra, control) = (file.clone(), alias.clone(), extra.clone(), control.clone());
        // 裝置資訊沒說是什麼系統：第一次找 carrier 前用同一個設定檔問裝置一次（`uname`），答得出來就記住。
        // The facts name no system: before the first look for the carrier the device is asked once with the same config
        // (`uname`), and a clear answer is kept.
        let windows = std::sync::Arc::new(std::sync::Mutex::new(plan.windows_device));
        let ask = (file.clone(), alias.clone(), extra.clone(), control.clone());
        if limited {
            ui::tell(color::DIM, ts!("The device's sshd limits TCP forwarding (AllowTcpForwarding / PermitOpen), so TCP stays on its forwarding; the carrier helps with ping, UDP and names only."));
        }
        match agent_bridge(
            move || {
                let mut c = Command::new("ssh");
                c.arg("-F").arg(&file).args(["-T", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15"]);
                // 有主連線就搭它的便車，沒有（剛重連、還沒起來）就自己連。/ Ride the master when there is one, connect on its own when not (reconnecting, not up yet).
                if let Some(path) = &control {
                    c.arg("-o").arg("ControlMaster=no").arg("-o").arg(format!("ControlPath={}", path.display()));
                }
                let known = *windows.locked();
                let is_windows = known.or_else(|| {
                    let found = device_says_windows(&ask.0, &ask.1, &ask.2, ask.3.as_deref());
                    if found.is_some() {
                        *windows.locked() = found;
                    }
                    found
                });
                // 還問不出來（連不上、斷了）：這次就當斷線（`exit 255` 在 sh、cmd、PowerShell 都一樣，結束碼也跟 ssh 自己
                // 失敗一樣），引擎 2 秒後再接、再問。猜錯系統會被當成「裝置上沒有」，這次 VPN 就不再找了。
                // Still no answer (unreachable, dropped): this connection counts as dropped (`exit 255` reads the same in
                // sh, cmd and PowerShell, and its code is the one of ssh failing itself), and the engine connects and
                // asks again 2 s later. A wrong guess would read as "none on the device" for the rest of this VPN.
                let finder = match is_windows {
                    Some(true) => telepy_carrier::agent::remote_command_windows(),
                    Some(false) => telepy_carrier::agent::remote_command(),
                    None => "exit 255".to_string(),
                };
                c.args(&extra).arg(&alias).arg(&finder);
                dies_with_us(&mut c);
                c
            },
            limited,
        ) {
            Ok(bridge) => Some(bridge),
            // 轉接起不來（開不了 port、寫不了通行碼、開不出 thread）：VPN 照樣起來，只是不經 carrier。這裡不能用 `?`：
            // 顧 SSH 的那一邊已經在跑了，提早返回會把它留在背後。
            // The bridge cannot start (no port, no token file, no thread): the VPN still comes up, without the carrier.
            // No `?` here: the side keeping SSH up already runs, and an early return would leave it behind.
            Err(e) => {
                ui::tell(color::DIM, &tr!("The carrier's local bridge could not start ({e:#}), so the VPN goes without the carrier."));
                None
            }
        }
    } else {
        None
    };
    let socks = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    // 已經是 root / 管理員就自己做；不然特權那一半在另一個程序（sudo、Windows 的提示或服務）。
    // As root / an administrator do it here; otherwise the privileged half is another process (sudo, Windows' prompt or the service).
    let code = match far {
        // 還沒叫引擎就按了 Ctrl-C：什麼都還沒動，也不必再要一次密碼。/ Ctrl-C before the engine was started: nothing was touched, and nobody has to be asked for a password any more.
        _ if vpn_stopping() => {
            eoutln!("{}", vpn_line(vpn::DOWN));
            Ok(0)
        }
        None => {
            let agent = bridge.as_ref().map(|(p, _, token)| (std::net::SocketAddr::from(([127, 0, 0, 1], *p)), token.clone()));
            vpn_engine::run(vpn_engine::Options {
                socks,
                nets: plan.nets.clone(),
                dns_domains: plan.domains.clone(),
                dns_server: plan.dns_server,
                owner: None,
                agent,
                sshd_names: plan.sshd_names,
                bypass: plan.bypass.clone(),
                block_v6: plan.block_v6,
                wintun,
                stop: None,
            })
            // 引擎說的是英文（服務與舊版都認得的那一種）：在同一個程序裡也照樣翻給這個人。
            // The engine speaks English (what a service and an older version know): said in this person's language here too.
            .map_err(|e| lang::wire::wire(&format!("{e:#}")).map_or(e, |said| anyhow!(said)))
            .map(|_| 0)
        }
        Some(how) => {
            let exe = std::env::current_exe().context(ts!("where is telepy?"))?;
            let helper = vpn::Helper {
                socks_port: port,
                nets: plan.nets.clone(),
                dns_domains: plan.domains.clone(),
                dns_server: plan.dns_server,
                agent: bridge.as_ref().map(|(p, path, _)| (*p, path.display().to_string())),
                sshd_names: plan.sshd_names,
                bypass: plan.bypass.clone(),
                block_v6: plan.block_v6,
                owner: std::process::id(),
            };
            far_engine(&exe, &helper, how)
        }
    };
    VPN_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some(keeper) = keeper {
        let _ = keeper.join();
    }
    // 在 Telepy 被結束的有自己的結束碼（5 = 有人按了結束，4 = 失去權限），顧著它的程式才不會把它又開回來；引擎自己
    // 出錯的結束碼不蓋掉。
    // Ended in Telepy has exit codes of its own (5 = someone pressed End, 4 = access lost), so whatever supervises it
    // does not bring it straight back; an error code of the engine itself is kept.
    let code = match VPN_ENDED.load(std::sync::atomic::Ordering::SeqCst) {
        0 => code,
        ended => code.map(|c| if c == 0 { ended } else { c }),
    };
    if let Some(b) = proxy_source.as_mut() {
        b.stop();
    }
    if let Some((_, path, _)) = bridge {
        let _ = std::fs::remove_file(path);
    }
    code
}

/// VPN 的一行輸出上色（stderr；終端機不吃顏色、`NO_COLOR`、`--color never` 時就是原字）。給人看時照終端機的寬度折行
/// （回傳的字串裡可能有換行）。
/// One line of VPN output, coloured for stderr (the text as it is when the terminal takes no colour, with `NO_COLOR`,
/// or `--color never`). For people it is wrapped to the terminal's width (the string returned may hold line breaks).
pub(crate) fn vpn_line(line: &str) -> String {
    let on = color::enabled(color::Stream::Err);
    ui::stamped(&vpn_line_at(line, ui::human_err().then(|| ui::prose_width(color::Stream::Err).saturating_sub(ui::stamp_width())), on))
}

/// [`vpn_line`] 的純函式：`width` = 折到幾格（None = 不折，給腳本的格式）。「標籤 內容」的那幾行（`kept`、`rest`…）
/// 內容在自己的那一欄折行；其他的行折下去時留著自己的縮排，`VPN up …` 折下去的行縮兩格。
/// The pure part of [`vpn_line`]: `width` = where to wrap (None = never, the script format). In the "label text" lines
/// (`kept`, `rest`…) the text wraps inside its own column; other lines keep their own indent when they wrap, and the
/// lines `VPN up …` wraps into are indented two cells.
pub(crate) fn vpn_line_at(line: &str, width: Option<usize>, on: bool) -> String {
    let style = |tone: vpn::Tone| match tone {
        vpn::Tone::Plain => color::PLAIN,
        vpn::Tone::Good => color::GOOD.bold(),
        vpn::Tone::Dim => color::DIM,
        vpn::Tone::Warn => color::WARN,
    };
    let said = in_words(vpn::tones(line));
    let tones: Vec<(vpn::Tone, &str)> = said.iter().map(|(tone, text)| (*tone, text.as_str())).collect();
    let line = tones.iter().map(|(_, text)| *text).collect::<String>();
    let Some(width) = width else {
        return tones.into_iter().map(|(tone, text)| color::paint(on, style(tone), text)).collect();
    };
    match tones.as_slice() {
        [(vpn::Tone::Dim, label), (tone, text)] if label.starts_with("  ") => {
            let column = table::width(label);
            let lines = ui::wrap(text, width.saturating_sub(column));
            lines.iter().enumerate().map(|(i, l)| format!("{}{}", if i == 0 { color::paint(on, color::DIM, label) } else { " ".repeat(column) }, color::paint(on, style(*tone), l))).collect::<Vec<_>>().join("\n")
        }
        [(vpn::Tone::Good, head), (vpn::Tone::Plain, _)] => {
            let lines = ui::wrap_hanging(&line, width, width.saturating_sub(2));
            lines.iter().enumerate().map(|(i, l)| if i == 0 { format!("{}{}", color::paint(on, style(vpn::Tone::Good), head), l.strip_prefix(head).unwrap_or(l)) } else { format!("  {l}") }).collect::<Vec<_>>().join("\n")
        }
        [(tone, _)] => ui::wrap(&line, width).iter().map(|l| color::paint(on, style(*tone), l)).collect::<Vec<_>>().join("\n"),
        _ => tones.into_iter().map(|(tone, text)| color::paint(on, style(tone), text)).collect(),
    }
}

/// 引擎說的是英文（`lang/wire.rs`）：語氣照英文分好之後，才把每一段換成這次的語言。
/// The engine speaks English (`lang/wire.rs`): each piece is put into this run's language only after the tones were read from the English.
fn in_words(tones: Vec<(vpn::Tone, &str)>) -> Vec<(vpn::Tone, String)> {
    let said = lang::wire::said;
    match tones.as_slice() {
        _ if lang::current() == lang::Lang::En => {}
        [(vpn::Tone::Dim, label), (tone, text)] if label.starts_with("  ") => {
            return vec![(vpn::Tone::Dim, format!("  {}", table::pad(&said(label.trim()), 9))), (*tone, said(text))];
        }
        [(vpn::Tone::Good, up), (vpn::Tone::Plain, rest)] => {
            let (up, line) = (said(up), said(&format!("{up}{rest}")));
            if let Some(rest) = line.strip_prefix(&up).map(str::to_string) {
                return vec![(vpn::Tone::Good, up), (vpn::Tone::Plain, rest)];
            }
        }
        [(tone, text)] => return vec![(*tone, said(text))],
        _ => {}
    }
    tones.into_iter().map(|(tone, text)| (tone, text.to_string())).collect()
}

/// 特權那一半在另一個程序時，怎麼把它叫起來。/ How the privileged half is started when it is another process.
pub(crate) enum Far {
    /// sudo（密碼，或開了 Touch ID 的指紋）。/ sudo (a password, or a fingerprint where Touch ID is on).
    #[cfg(unix)]
    Sudo,
    /// Windows 的「是否允許」提示。/ Windows' "allow this app" prompt.
    #[cfg(windows)]
    Uac,
    /// 已經接上、確認過的服務。/ The service, connected and checked.
    Service(std::net::TcpStream),
}

fn far_engine(exe: &std::path::Path, helper: &vpn::Helper, how: Far) -> Result<i32> {
    match how {
        #[cfg(unix)]
        Far::Sudo => {
            ui::tell(color::PLAIN, ts!("Bringing up the network device needs admin rights here: sudo may ask for your password."));
            // 標準輸入是一條管子：關掉它就是請引擎收工（sudo 問密碼用的是終端機本身，不是標準輸入）。
            // Standard input is a pipe: closing it asks the engine to stop (sudo asks for the password on the terminal itself, not on standard input).
            // sudo 不把環境變數帶過去（`NO_COLOR`、`TELEPY_PLAIN`、`TELEPY_LANG`），所以顏色、排版與語言的決定用參數交給特權那一半：它印在同一個終端機上。
            // sudo passes no environment on (`NO_COLOR`, `TELEPY_PLAIN`, `TELEPY_LANG`), so the colour, layout and
            // language decisions go to the privileged half as arguments: it prints on the same terminal.
            let mut look = vec!["--color", if color::enabled(color::Stream::Err) { "always" } else { "never" }, "--speak", lang::current().code()];
            if ui::forced_plain() {
                look.push("--plain");
            }
            let mut helper = Command::new("sudo").arg("--").arg(exe).args(vpn::helper_argv(helper)).arg("--stop-stdin").args(look).stdin(std::process::Stdio::piped()).spawn().context(ts!("cannot run sudo"))?;
            wait_engine(&mut helper)
        }
        #[cfg(windows)]
        Far::Uac => {
            let _ = exe;
            admin::through_prompt(helper)
        }
        Far::Service(stream) => admin::through_service(stream, helper),
    }
}

/// `telepy vpn-service [status|install|remove]`。
pub(crate) fn vpn_service_cmd(action: &str) -> Result<i32> {
    match action {
        "install" => admin::install().map(|_| 0),
        "remove" => admin::remove().map(|_| 0),
        _ => admin::status(),
    }
}

/// `telepy _vpn-service run | install | remove`：服務本體，以及提升權限後的安裝 / 移除（錯誤也寫到 `--report`：Windows 上
/// 它沒有終端機）。
/// `telepy _vpn-service run | install | remove`: the service itself, and the elevated install / removal (errors go to
/// `--report` too: on Windows it has no terminal).
pub(crate) fn vpn_service_helper(a: &VpnServiceHelperArgs) -> Result<i32> {
    let result = match a.action.as_str() {
        "run" => return vpn_service::run_service().map(|_| 0),
        "install" => match &a.key_file {
            Some(file) => vpn_service::install(file),
            None => Err(anyhow!("--key-file is missing")),
        },
        _ => vpn_service::remove(),
    };
    if let (Err(e), Some(report)) = (&result, &a.report) {
        let _ = std::fs::write(report, format!("{e:#}"));
    }
    result.map(|_| 0)
}

/// 一行 `_vpn …` 參數（服務收到的請求）讀成跟指令列一樣的結構。/ A `_vpn …` argument list (a request to the service) read into the same structure the command line gives.
pub(crate) fn parse_helper_args(argv: &[String]) -> std::result::Result<VpnHelperArgs, String> {
    #[derive(Parser)]
    #[command(no_binary_name = true)]
    enum Line {
        #[command(name = "_vpn")]
        Vpn(VpnHelperArgs),
    }
    Line::try_parse_from(argv).map(|Line::Vpn(a)| a).map_err(|e| e.kind().to_string())
}

/// 特權那一半真正做的事：照參數跑引擎。`stop` = 另一個程序裡的 `telepy vpn` 說收工的旗標。
/// What the privileged half really does: run the engine from its arguments. `stop` = the flag the `telepy vpn` in
/// another process raises to end it.
pub(crate) fn run_helper(a: &VpnHelperArgs, stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) -> Result<()> {
    let nets: Vec<vpn::Net> = a.nets.iter().map(|n| vpn::parse_net(n)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    let domains: Vec<String> = a.dns_domain.iter().map(|d| vpn::check_domain(d)).collect::<std::result::Result<_, _>>().map_err(|e| anyhow!(e))?;
    let agent = match (a.agent, &a.agent_token, &a.agent_token_hex) {
        (Some(addr), Some(path), _) => Some((addr, std::fs::read(path).context(wire_str!("reading the carrier bridge's token"))?)),
        (Some(addr), None, Some(hex)) => Some((addr, vpn_service::unhex(hex).ok_or_else(|| anyhow!(wire_str!("the carrier bridge's token is not hex")))?)),
        _ => None,
    };
    #[cfg(windows)]
    let wintun = Some(wintun::ensure()?);
    #[cfg(not(windows))]
    let wintun = None;
    vpn_engine::run(vpn_engine::Options { socks: a.socks, nets, dns_domains: domains, dns_server: a.dns_server, owner: a.owner, agent, sshd_names: !a.no_sshd_names, bypass: a.bypass.clone(), block_v6: a.block_v6, wintun, stop })
}

/// `telepy _vpn`（root / 管理員）：虛擬網卡、路由、DNS，轉到收工。給了 `--control` 就連回啟動它的 `telepy vpn`：
/// 輸出送過去，線一斷就收工（Windows 的提示那條路）。
/// `telepy _vpn` (root / an administrator): the device, routes, DNS, until stopped. With `--control` it connects back to
/// the `telepy vpn` that started it: output goes there and a dropped line ends it (the Windows prompt's way).
pub(crate) fn vpn_helper(a: &VpnHelperArgs) -> Result<i32> {
    // 沒說語言的（Windows 的提示那條路）是跟另一個 telepy 說話：那條線上只有英文，由它翻。
    // Not told a language (the way through Windows' prompt): it talks to another telepy, and that line is English only; the other side translates.
    lang::set(a.speak.as_deref().and_then(lang::Lang::of_tag).unwrap_or_default());
    if let Some(addr) = a.control {
        use std::io::Write;
        let token = std::fs::read(a.control_token.as_ref().ok_or_else(|| anyhow!("--control needs --control-token"))?).context("reading the token of the telepy vpn that started this")?;
        let mut stream = std::net::TcpStream::connect(addr).context("the telepy vpn that started this is gone")?;
        stream.write_all(&token)?;
        vpn_link::serve(stream, |stop| run_helper(a, Some(stop)));
        return Ok(0);
    }
    #[cfg(unix)]
    {
        // sudo 那條路：啟動它的 `telepy vpn` 把標準輸入關掉 = 收工。不靠訊號：sudo 不轉送同一個程序群組送來的訊號，
        // 而 `telepy vpn` 跟 sudo 就在同一組；root 的程序它也送不了訊號。
        // The sudo way: the `telepy vpn` that started this closes standard input to say "stop". Not a signal: sudo does
        // not pass on signals sent from its own process group, which is where `telepy vpn` is, and it may not signal a
        // root process itself.
        let stop = a.stop_stdin.then(|| {
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = stop.clone();
            std::thread::spawn(move || {
                use std::io::Read;
                let mut buf = [0u8; 64];
                let mut stdin = std::io::stdin();
                while matches!(stdin.read(&mut buf), Ok(n) if n > 0) {}
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            stop
        });
        run_helper(a, stop).map_err(|e| lang::wire::wire(&format!("{e:#}")).map_or(e, |said| anyhow!(said)))?;
        Ok(0)
    }
    #[cfg(not(unix))]
    {
        bail!("telepy _vpn is started by telepy vpn")
    }
}

/// 裝置資訊沒說是什麼系統時，經同一個設定檔問裝置一次 `uname`（唯讀；最多等 20 秒）。`None` = 這次問不出來。
/// When the facts name no system, asks the device `uname` once through the same config (read-only; 20 s at most).
/// `None` = no answer this time.
fn device_says_windows(file: &std::path::Path, alias: &str, extra: &[String], control: Option<&std::path::Path>) -> Option<bool> {
    let mut c = Command::new("ssh");
    c.arg("-F").arg(file).args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15"]);
    if let Some(path) = control {
        c.arg("-o").arg("ControlMaster=no").arg("-o").arg(format!("ControlPath={}", path.display()));
    }
    c.args(extra).arg(alias).arg("uname");
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    dies_with_us(&mut c);
    let mut child = c.spawn().ok()?;
    let mut out = child.stdout.take()?;
    // 讀的那邊另開 thread、結果等有限的時間：搭主連線時，主連線也拿著這個 stdout，ssh 結束了它也不一定關。
    // The reading is on a thread of its own and its result is waited for a bounded time: riding a master connection,
    // the master holds this stdout too, and it may stay open after ssh ends.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        let _ = tx.send(s);
    });
    let deadline = std::time::Instant::now().checked_add(std::time::Duration::from_secs(20))?;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = rx.recv_timeout(std::time::Duration::from_secs(2)).ok()?;
    vpn::uname_says_windows(code, &text)
}
