//! 開網卡（unix 的 TUN、Windows 的 Wintun）、加路由與 DNS、讀寫封包的主迴圈與收工（`run_on`），以及交給 ipstack 的 `Packets`。
//! Bringing the device up (TUN on unix, Wintun on Windows), routes and DNS, the main loop reading and writing packets and the stop (`run_on`), and `Packets` for ipstack.

use std::net::Ipv6Addr;

use super::*;

/// Windows 上虛擬網卡的名字（網路連線裡看得到）。/ The adapter's name on Windows (shown in Network Connections).
#[cfg(windows)]
const ADAPTER: &str = "telepy";
#[cfg(windows)]
const ADAPTER_GUID: u128 = 0x7e1e_9a00_5c1d_4b7e_9f3a_7465_6c65_7079;

/// 安靜多久的 TCP 連線才放掉：跟一般網路一樣幾乎不放（堆疊預設 60 秒，閒置的 SSH 一分鐘就被切）。
/// How long a quiet TCP connection is kept: practically for good, like a normal network (the stack's default of 60 s cut
/// an idle SSH session after a minute).
const IDLE: Duration = Duration::from_secs(7 * 24 * 3600);

/// 把 IPv6 收進虛擬網卡（`address` 替它加位址，再加兩條路由），回傳結果與第一個錯誤。
/// Take IPv6 into the device (`address` gives it its address, then two routes); what came of it, and the first error.
fn take_v6(name: &str, stop: &Stop, address: impl Fn() -> std::io::Result<()>) -> (vpn::V6, String) {
    let mut why = address().err().map(|e| e.to_string());
    // 這台電腦有 IPv6（網卡拿得到位址，或現在就有路出去）：路由加不上就只是系統還沒認得新網卡（Windows 要一兩秒），多試幾次，因為
    // 加不上的話 VPN 不會起來。兩個都沒有 = IPv6 關著：路由試一次就夠，不讓每次啟動多等幾秒。
    // This computer has IPv6 (the device took its address, or there is a way out right now): a route that does not go in is
    // only the system not knowing the new device yet (a second or two on Windows), so it is tried again, because without the
    // routes the VPN does not start. Neither = IPv6 is off: one try at the routes, so that no start waits seconds for nothing.
    let has_v6 = why.is_none() || v6_source().is_some();
    let mut routed = true;
    for cmd in vpn::v6_routes(os(), name).into_iter().take_while(|_| !stop.asked()) {
        if let Err(e) = if has_v6 { run_cmd_settled(&cmd, stop) } else { run_cmd(&cmd) } {
            routed = false;
            why.get_or_insert_with(|| format!("{e:#}"));
        }
    }
    (vpn::v6_outcome(routed, v6_source()), why.unwrap_or_default())
}

/// 現在從這台電腦連 IPv6 的網際網路會用哪個位址；沒有路就是 None，只拿得出離不開這條線的位址（[`vpn::v6_leaves`]）也是。UDP 的
/// connect 只查路由，什麼都不送。
/// The address this computer would reach the IPv6 internet from now; None without a way there, and also when all it has is an
/// address that can't leave its own link ([`vpn::v6_leaves`]). Connecting UDP only looks the route up and sends nothing.
fn v6_source() -> Option<Ipv6Addr> {
    let s = std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((vpn::V6_OUTSIDE, 53)).ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V6(ip) => Some(ip).filter(|ip| vpn::v6_leaves(*ip)),
        std::net::IpAddr::V4(_) => None,
    }
}

/// 外層的錯誤 = 沒有起來；裡層 = 怎麼結束的（起來過，或還在設定時就要它停）。
/// The outer error = it never came up; the inner result = how it ended, after being up or asked to stop on the way there.
pub(super) fn run_on(rt: &tokio::runtime::Runtime, o: Options, (max, ceiling): (usize, vpn::Ceiling), stop: &Arc<Stop>) -> Result<Result<()>> {
    rt.block_on(async move {
        // 動這台電腦的網路之前就開始聽。下面每一步之間都看一次：要停就不再往下做，把做了的收回。
        // Listened to before this computer's network is touched. Looked at between the steps below: once asked to stop,
        // nothing more is set up and what was done is put back.
        stop.listen(&o);
        let (socks, owner) = (o.socks, o.owner);
        // Windows：只有啟動它的 `telepy vpn` 已經不在（被硬砍）才找它留下的 ssh，還在的話它自己會關。這一找要開 PowerShell，
        // 平常的 Ctrl-C 幾乎所有的等待都是它（量過：測試機上 0.9 秒，其他步驟加起來 5 毫秒）。別的系統找起來很快，每次都找。
        // Windows: only when the `telepy vpn` that started this is gone (killed) is its ssh looked for, a living one ends
        // it itself. The look starts PowerShell there and was nearly all of the wait after an ordinary Ctrl-C (measured:
        // 0.9 s on a test machine, every other step together 5 ms). Elsewhere the look is quick and always made.
        let end_ssh = || {
            if cfg!(not(windows)) || owner.is_some_and(|pid| !pid_alive(pid)) {
                end_socks_ssh(socks);
            }
        };
        if stop.asked() {
            end_ssh();
            return Ok(Ok(()));
        }
        // Windows：不給對端位址——tun-rs 在那裡會把它當成「預設閘道」加一條 0.0.0.0/0，只導一個網段的 VPN 也會搶走全部流量。
        // 198.18.0.2 本來就在這張網卡的 /30 裡，直接到得了。
        // Windows: no peer address — there tun-rs turns it into a default gateway (a 0.0.0.0/0 route), so a VPN for one
        // network would take all traffic. 198.18.0.2 is inside the adapter's own /30 and reachable anyway.
        let peer = if cfg!(windows) { None } else { Some(DNS_ADDR) };
        // IPv6 的位址等網卡開好再加（`take_v6`）：關掉 IPv6 的電腦加不上去，網卡不該因此開不起來。
        // The IPv6 address is added once the device is there (`take_v6`): a computer with IPv6 turned off refuses it, and
        // that must not keep the device from coming up.
        let builder = tun_rs::DeviceBuilder::new().ipv4(TUN_ADDR, 30u8, peer);
        #[cfg(not(windows))]
        let builder = builder.mtu(MTU);
        #[cfg(windows)]
        let builder = {
            // tun-rs 的 `mtu` 在 Windows 連 IPv6 的一起設，而設之前要先讀這張網卡 IPv6 的那一列（`GetIpInterfaceEntry(AF_INET6)`）。IPv6 整個關掉的
            // Windows 上新網卡沒有那一列，整個建立就以「Element not found (1168)」失敗（v3.1.0 連指定網段都起不來）。所以這裡只設 IPv4，
            // IPv6 的等開好再設，在那裡分得出「沒有 IPv6 的那一半」和真的錯誤（`vpn::v6_mtu_set`）。
            // On Windows tun-rs' `mtu` sets the IPv6 one too, and to set it reads the device's IPv6 row first (`GetIpInterfaceEntry(AF_INET6)`).
            // With IPv6 turned off for the whole computer a new adapter has no such row, and the whole build failed with "Element not found (1168)"
            // (v3.1.0 did not start for a named network either). IPv4 only here; the IPv6 one is set once the device is there, where
            // "no IPv6 half" and a real error are told apart (`vpn::v6_mtu_set`).
            let mut builder = builder.mtu_v4(MTU);
            // 固定的識別碼：Windows 每看到一張新識別碼的網卡就多記一個「網路 N」；固定就只有一個。
            // A fixed identifier: Windows keeps one more "Network N" profile for every new adapter GUID; fixed means one.
            builder = builder.name(ADAPTER).device_guid(ADAPTER_GUID);
            if let Some(dll) = &o.wintun {
                builder = builder.wintun_file(dll.display().to_string());
            }
            builder
        };
        let how = if cfg!(windows) { wire_str!("open the terminal as administrator") } else { wire_str!("run as root / with sudo") };
        let made = || -> Result<_> {
            let dev = builder.build_async().with_context(|| wire!("cannot create the network device ({how})"))?;
            #[cfg(windows)]
            vpn::v6_mtu_set(dev.set_mtu_v6(MTU)).with_context(|| wire!("cannot create the network device ({how})"))?;
            let shown = dev.name().context(wire_str!("the network device has no name"))?;
            // 指令裡怎麼指這張網卡：Windows 用介面編號，其他用名字。/ How commands name the device: its interface index on Windows, its name elsewhere.
            let name = if cfg!(windows) { dev.if_index().context(wire_str!("the network device has no interface index"))?.to_string() } else { shown.clone() };
            Ok((dev, shown, name))
        };
        let (dev, shown, name) = match made() {
            Ok(made) => made,
            Err(e) => return stop.unless_first(e),
        };
        // 先收回上一次被硬砍時留下的，再開這一次的記錄。/ First undo what a killed earlier run left, then open this run's record.
        sweep_leftovers();
        let _ledger = Ledger::open();
        // 先讓 Telepy 伺服器留在原本的路上，再把網段導進來（順序反了會有一瞬間自己咬自己）。
        // The Telepy server's exceptions go in first, the networks after (the other order swallows the connection for a moment).
        // 已經要停了就不加：它要先查名稱，網路不好時會等很久。/ Not once asked to stop: it looks names up first, a long wait on a bad network.
        let bypass = match if stop.asked() { Ok(None) } else { Bypass::set_up(&o.bypass) } {
            Ok(b) => b.map(|b| Arc::new(Mutex::new(b))),
            Err(e) => return stop.unless_first(e),
        };
        let undo_bypass = |b: &Option<Arc<Mutex<Bypass>>>| {
            if let Some(b) = b {
                if let Ok(mut b) = b.lock() {
                    b.undo();
                }
            }
        };
        let put_back = |dns: &Dns, bypass: &Option<Arc<Mutex<Bypass>>>| {
            dns.undo();
            undo_bypass(bypass);
            end_ssh();
        };
        let mut routed = vpn::routed_nets(&o.nets);
        if !o.dns_domains.is_empty() {
            routed.push(FAKE_NET);
        }
        // 已經連進這台電腦的人（Telepy 伺服器上 = 每台裝置的通道）也先留在原本的路上，路由一加他們才不會斷。
        // Whoever is already connected to this computer (on the Telepy server: every device's tunnel) keeps the original
        // path too, before the routes go in, so they don't stall when the routes appear.
        let listening = Arc::new(RwLock::new(HashSet::<u16>::new()));
        let mut already = 0usize;
        if let Some((b, sockets)) = bypass.as_ref().and_then(|b| Some((b, read_sockets()?))) {
            if let Ok(mut b) = b.lock() {
                b.told = true;
                // 這台電腦自己所在的網段本來就直接到，不必（也不該）改走預設閘道。/ This computer's own networks are reached directly; they need no exception (and must not get one through the gateway).
                let own: Vec<Net> = crate::local_addrs().into_iter().map(|(ip, prefix)| Net::new(ip, prefix)).collect();
                for ip in sockets.callers().into_iter().filter(|ip| routed.iter().any(|n| n.contains(*ip)) && !own.iter().any(|n| n.contains(*ip))).take(CALLERS_MAX).take_while(|_| !stop.asked()) {
                    already = already.saturating_add(usize::from(b.caller(ip, None)));
                }
                b.told = already > 0;
            }
            if let Ok(mut l) = listening.write() {
                *l = sockets.listening;
            }
        }
        for cmd in vpn::route_commands(os(), &name, &routed) {
            if stop.asked() {
                break;
            }
            if let Err(e) = run_cmd_settled(&cmd, stop).with_context(|| wire!("adding the route ({})", cmd.join(" "))) {
                let over = stop.unless_first(e);
                undo_bypass(&bypass);
                return over;
            }
        }
        let v6 = (o.block_v6 && !stop.asked()).then(|| take_v6(&name, stop, || dev.add_address_v6(vpn::TUN_V6, 64u8)));
        // 說了全部流量，IPv6 卻收不進來、又有路出去：起來的話，支援 IPv6 的網站（很多）看到的是這台電腦自己的位址。不起來，說怎麼照樣開。
        // Everything was asked for, IPv6 can't be taken in and has a way out: started like this, the many sites that
        // support IPv6 would see this computer's own address. It does not start, and says how to start it all the same.
        if let (Some((vpn::V6::Around, why)), false) = (&v6, stop.asked()) {
            undo_bypass(&bypass);
            // 系統的錯誤自己可能是兩句（「Element not found. (os error 1168)」）：收成一句，這一行才認得出來、翻得出來（`lang::wire`）。
            // The system's error may be two sentences by itself ("Element not found. (os error 1168)"): made one clause, so that
            // this line is still known and said in the user's language (`lang::wire`).
            let why = why.replace(". (", " (").replace(". ", "; ");
            return Err(anyhow!(wire!("IPv6 could not be taken into the VPN ({why}), and this computer has a way out over IPv6: sites that support IPv6 would see its own address, so the VPN was not started. To start it with IPv6 left on your own network, add --keep-ipv6.")));
        }
        let domains = if stop.asked() { &[][..] } else { o.dns_domains.as_slice() };
        let dns = match Dns::set_up(&name, domains) {
            Ok(d) => d,
            Err(e) => {
                let over = stop.unless_first(e);
                undo_bypass(&bypass);
                return over;
            }
        };
        if stop.asked() {
            put_back(&dns, &bypass);
            return Ok(Ok(()));
        }
        let nets = o.nets.iter().map(Net::to_string).collect::<Vec<_>>().join(", ");
        let everything = o.nets.iter().any(|n| n.prefix == 0);
        let nets = if everything { wire_str!("everything").to_string() } else { nets };
        // 一件事一行、標籤對齊，不擠成一長串。/ One thing a line with aligned labels, not one long run of text.
        say!("VPN up on {shown}: {nets}");
        say!("{}", vpn::up_line("carried", if o.agent.is_some() { wire_str!("TCP and DNS; asking the device's carrier for ping and UDP") } else { wire_str!("TCP and DNS; not ping or other UDP") }));
        if !everything {
            say!("{}", vpn::up_line("rest", vpn::REST_NOTE));
        }
        match (dns.domains.is_empty(), o.dns_server) {
            (true, _) => {}
            (false, Some(server)) => say!("{}", vpn::up_line("names", &wire!("under {} are asked of {server}", dns.domains.join(", ")))),
            (false, None) => say!("{}", vpn::up_line("names", &wire!("under {} are found by the device", dns.domains.join(", ")))),
        }
        if let Some(ips) = bypass.as_ref().and_then(|b| b.lock().ok().filter(|b| !b.added.is_empty()).map(|b| b.added.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(", "))) {
            say!("{}", vpn::up_line("kept", &wire!("the Telepy server ({ips}) stays on your own network")));
        }
        match already {
            0 => {}
            1 => say!("{}", vpn::up_line("kept", wire_str!("1 computer connected to this one keeps its own path"))),
            n => say!("{}", vpn::up_line("kept", &wire!("{n} computers connected to this one keep their own path"))),
        }
        // 照真的結果說。收不進來又有路出去的，上面已經不讓它起來；剩下的是要它停的時候（什麼都不說）。
        // Said as it really turned out. One that can't be taken in and has a way out was not started, above; what is left
        // of it is a stop that was asked for (nothing to say).
        match v6 {
            Some((vpn::V6::Refused, _)) => say!("{}", vpn::up_line("IPv6", wire_str!("refused while it runs, so nothing leaves around the VPN"))),
            Some((vpn::V6::Absent, _)) => say!("{}", vpn::up_line("IPv6", wire_str!("this computer has no way out over IPv6, so nothing leaves around the VPN"))),
            Some((vpn::V6::Around, _)) => {}
            // `--keep-ipv6`：有路出去才有「自己的位址」讓網站看到；沒有 IPv6 的電腦照實說沒有。
            // `--keep-ipv6`: only with a way out is there an address of its own for sites to see; a computer without IPv6 is told so.
            None if everything && !o.block_v6 && v6_source().is_none() => say!("{}", vpn::up_line("IPv6", wire_str!("this computer has no way out over IPv6, so nothing leaves around the VPN"))),
            None if everything && !o.block_v6 => say!("{}", vpn::up_line("IPv6", wire_str!("stays on your own network (--keep-ipv6): sites that support IPv6 see this computer's own address"))),
            None => {}
        }
        say!("  Press Ctrl-C to stop.");
        let block_v6 = o.block_v6;

        let dev = Arc::new(dev);
        let (to_stack, from_dev) = mpsc::channel::<Vec<u8>>(1024);
        let (to_dev, mut from_stack) = mpsc::unbounded_channel::<Vec<u8>>();
        let ctx = Arc::new(Ctx {
            socks: o.socks,
            domains: dns.domains.clone(),
            dns_server: o.dns_server,
            fake: Mutex::new(FakeDns::default()),
            down: AtomicBool::new(false),
            to_stack: to_stack.clone(),
            to_dev: to_dev.clone(),
            conns: Mutex::new(Conns::default()),
            said: Mutex::new(HashMap::new()),
            agent: Agent::new(o.agent.clone()),
            sshd_names: o.sshd_names,
            started: Instant::now(),
            max,
            ceiling,
            nets: o.nets.clone(),
            fake_routed: everything || !dns.domains.is_empty(),
            bypass: bypass.clone(),
            dns_by_device: Mutex::new(HashMap::new()),
        });
        tokio::spawn(run_agent(ctx.clone()));
        let (caller_tx, caller_rx) = std::sync::mpsc::channel::<(Ipv4Addr, u16)>();
        let reader = {
            let (dev, ctx) = (dev.clone(), ctx.clone());
            let listening = bypass.is_some().then(|| listening.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; MTU as usize + 64];
                // 剛報過的人（路由加好之前同一條連線還會再掉進來幾個封包）。/ Callers just reported (a few more packets arrive before the route is in).
                let mut reported: HashMap<Ipv4Addr, Instant> = HashMap::new();
                while let Ok(n) = dev.recv(&mut buf).await {
                    let p = buf.get(..n).unwrap_or_default().to_vec();
                    if block_v6 && p.first().is_some_and(|b| b >> 4 == 6) {
                        if let Some(reply) = vpn::reject_v6(&p) {
                            let _ = ctx.to_dev.send(reply);
                        }
                        continue;
                    }
                    // 這台電腦在回答連進來的人：不是 VPN 的流量，替對方留原本的路，這個封包丟掉（TCP 會重送，那時就走對了）。
                    // This computer answering someone who connected to it: not the VPN's traffic. Keep the caller's original
                    // path and drop this packet (TCP resends it, and then it takes the right way).
                    if let (Some(listening), Some(seg)) = (&listening, vpn::tcp_segment(&p)) {
                        let from_listener = (seg.syn && seg.ack) || (!seg.syn && listening.read().is_ok_and(|l| l.contains(&seg.src.port())));
                        if from_listener {
                            let key = (seg.src, seg.dst);
                            let known = ctx.conns.lock().is_ok_and(|c| c.live.contains_key(&key) || c.ready.contains_key(&key) || c.pending.contains(&key));
                            let ports = listening.read().map(|l| l.clone()).unwrap_or_default();
                            if let Some(ip) = vpn::answers_a_caller(&seg, known, &ports) {
                                let now = Instant::now();
                                if reported.get(&ip).is_none_or(|at| now.duration_since(*at) >= Duration::from_secs(1)) {
                                    reported.retain(|_, at| now.duration_since(*at) < Duration::from_secs(60));
                                    reported.insert(ip, now);
                                    let _ = caller_tx.send((ip, seg.src.port()));
                                }
                                continue;
                            }
                        }
                    }
                    match vpn::classify(&p) {
                        Inbound::Pass => {
                            if to_stack.send(p).await.is_err() {
                                break;
                            }
                        }
                        Inbound::Connect(syn) => on_syn(&ctx, syn, p).await,
                        Inbound::Ping(echo) => on_ping(&ctx, echo, p),
                        Inbound::Udp(d) if ctx.agent.up() => {
                            tokio::spawn(udp_out(ctx.clone(), d));
                        }
                        // 沒有 carrier：DNS 交給堆疊改走 TCP，其他的回 ICMP 禁止。/ Without the carrier: DNS goes as TCP, the rest is refused.
                        Inbound::Udp(d) if d.dst.port() == 53 => {
                            if to_stack.send(p).await.is_err() {
                                break;
                            }
                        }
                        Inbound::Udp(d) => {
                            if let Some(reply) = vpn::icmp_prohibited(&p, DNS_ADDR) {
                                let _ = ctx.to_dev.send(reply);
                            }
                            ctx.refused(&Refused::Udp(d.dst));
                        }
                        Inbound::Refuse(why) => {
                            if let Some(reply) = vpn::icmp_prohibited(&p, DNS_ADDR) {
                                let _ = ctx.to_dev.send(reply);
                            }
                            ctx.refused(&why);
                        }
                        Inbound::Drop => {}
                    }
                }
            })
        };
        let writer = {
            let dev = dev.clone();
            tokio::spawn(async move {
                while let Some(p) = from_stack.recv().await {
                    if dev.send(&p).await.is_err() {
                        break;
                    }
                }
            })
        };
        let mut cfg = IpStackConfig::default();
        cfg.mtu(MTU).map_err(|e| anyhow!("{e:?}"))?;
        let mut tcp = TcpConfig::default();
        tcp.timeout = IDLE;
        cfg.with_tcp_config(tcp);
        let mut stack = IpStack::new(cfg, Packets { rx: from_dev, tx: to_dev });

        // 例外路由的維護（另一條執行緒：查名稱、跑指令會卡住）：有人連進來就加、定期重查 Telepy 伺服器的位址、
        // 定期看連線表（在聽的埠、誰已經走了）。
        // Keeping the exceptions (its own thread: lookups and commands block): add a caller when one shows up, look the
        // Telepy server up again now and then, and read the sockets regularly (listening ports, who has left).
        let stop_refresh = Arc::new(AtomicBool::new(false));
        if let Some(b) = bypass.clone() {
            let (stop, listening) = (stop_refresh.clone(), listening.clone());
            std::thread::spawn(move || {
                let (mut hosts_at, mut sockets_at) = (Instant::now(), Instant::now());
                while !stop.load(Ordering::Relaxed) {
                    match caller_rx.recv_timeout(Duration::from_millis(500)) {
                        Ok((ip, port)) => {
                            if let Ok(mut b) = b.lock() {
                                b.caller(ip, Some(port));
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(500)),
                    }
                    if sockets_at.elapsed() >= SOCKETS_EVERY {
                        sockets_at = Instant::now();
                        if let Some(sockets) = read_sockets() {
                            if let Ok(mut b) = b.lock() {
                                b.sweep(&sockets.peers());
                            }
                            if let Ok(mut l) = listening.write() {
                                *l = sockets.listening;
                            }
                        }
                    }
                    if hosts_at.elapsed() >= BYPASS_EVERY {
                        hosts_at = Instant::now();
                        // 鎖只拿來抄名單與記結果；查名稱在鎖外面。/ The lock only covers copying the list and recording the result.
                        let hosts = b.lock().map(|b| b.hosts.clone()).unwrap_or_default();
                        let found = look_up(&hosts);
                        if let Ok(mut b) = b.lock() {
                            b.keep(found);
                        }
                    }
                }
            });
        }
        // 每條 TCP 連線的工作都記在這裡，收工時要在執行環境還活著的時候一條一條結束掉（原因見迴圈後面）。
        // Every TCP connection's task is kept here: at the end they must be finished while the runtime is still alive
        // (why: after the loop).
        let mut relays = tokio::task::JoinSet::new();
        let asked = stop.wait();
        tokio::pin!(asked);
        let result: Result<()> = loop {
            tokio::select! {
                // 結束了的收掉，不然這個集合只會長大。/ Reap the finished ones, or the set only grows.
                Some(_) = relays.join_next(), if !relays.is_empty() => {}
                s = stack.accept() => match s {
                    Ok(IpStackStream::Tcp(tcp)) => {
                        let (SocketAddr::V4(src), SocketAddr::V4(dst)) = (tcp.local_addr(), tcp.peer_addr()) else { continue };
                        let (up, live) = ctx.accepted((src, dst));
                        relays.spawn(relay(ctx.clone(), tcp, (src, dst), up, live));
                    }
                    Ok(IpStackStream::Udp(udp)) => {
                        let SocketAddr::V4(to) = udp.peer_addr() else { continue };
                        if to == SocketAddrV4::new(DNS_ADDR, 53) {
                            tokio::spawn(answer_here(ctx.clone(), udp));
                        } else if to.port() == 53 {
                            tokio::spawn(dns_relay(ctx.clone(), udp, *to.ip()));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => break Err(anyhow!(wire!("the network stack stopped: {e:?}"))),
                },
                () = &mut asked => break Ok(()),
            }
        };
        // 網路堆疊自己停下來的也一樣收。/ The same when the network stack stopped by itself.
        stop.ask();
        // 還開著的 TCP 連線先在這裡結束。ipstack 的連線被丟掉時會**同步等**它自己的背景工作結束；留到執行環境關閉時
        // 才丟，那個工作永遠不會結束，程序就卡在「VPN down.」之後不退出——Ctrl-C 當下只要有一條連線開著就會這樣
        // （`--all` 的電腦上一定有）。等不到 3 秒就不等了，後面 `run` 關執行環境時也有期限。
        // Finish the TCP connections that are still open, here. An ipstack stream **waits synchronously** for its own
        // background task when dropped; dropped only at runtime shutdown that task never ends, and the process hung
        // after "VPN down." instead of exiting — with any connection open at Ctrl-C, which a computer running `--all`
        // always has. Give up after 3 s; `run` also shuts the runtime down with a time limit.
        relays.abort_all();
        let _ = tokio::time::timeout(Duration::from_secs(3), async { while relays.join_next().await.is_some() {} }).await;
        reader.abort();
        writer.abort();
        stop_refresh.store(true, Ordering::Relaxed);
        put_back(&dns, &bypass);
        Ok(result)
    })
}

/// 一次一個封包的 AsyncRead / AsyncWrite（ipstack 要的介面），兩端是通往虛擬網卡的 channel。
/// One packet per read / write (what ipstack wants); both ends are channels to the TUN device.
struct Packets {
    rx: mpsc::Receiver<Vec<u8>>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
}

impl AsyncRead for Packets {
    fn poll_read(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &mut ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
        use std::task::Poll;
        let p = match self.rx.poll_recv(cx) {
            Poll::Ready(Some(p)) => p,
            Poll::Ready(None) => return Poll::Ready(Ok(())),
            Poll::Pending => return Poll::Pending,
        };
        if p.len() > buf.remaining() {
            // 太大的封包丟掉（MTU 之外，不該發生）。/ An oversized packet is dropped (beyond the MTU).
            return Poll::Ready(Ok(()));
        }
        buf.put_slice(&p);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Packets {
    fn poll_write(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>, data: &[u8]) -> std::task::Poll<std::io::Result<usize>> {
        // 一次寫入 = 一個封包；寫網卡的工作很快就收走。/ One write = one packet; the device writer drains it quickly.
        match self.tx.send(data.to_vec()) {
            Ok(()) => std::task::Poll::Ready(Ok(data.len())),
            Err(_) => std::task::Poll::Ready(Err(std::io::ErrorKind::BrokenPipe.into())),
        }
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}
