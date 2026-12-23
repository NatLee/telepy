//! 轉連線時共用的 `Ctx`、連線表（`Conns` / `Live`）、連不出去的原因（`Fail`），以及新連線的 SYN（`on_syn`：先連再接）。
//! The relays' shared `Ctx`, the connection table (`Conns` / `Live`), why a connection failed (`Fail`), and a new connection's SYN (`on_syn`: connect first, accept after).

use super::*;

/// 同一句說明多久內不重複。/ How long the same note stays quiet.
const NOTE_EVERY: Duration = Duration::from_secs(60);

/// 連上了但堆疊還沒接的連線最多留多久。/ How long a connected upstream waits for the stack to accept.
const READY_FOR: Duration = Duration::from_secs(30);

/// (程式那頭, 目的地)。/ (the program's end, the destination).
pub(super) type Key = (SocketAddrV4, SocketAddrV4);

/// 一條正在轉的連線，引擎其他地方看得到的部分。/ What the rest of the engine sees of a connection being relayed.
#[derive(Default)]
pub(super) struct Live {
    /// 最後一次有資料經過（引擎啟動後的毫秒數）。/ When data last passed (milliseconds since the engine started).
    pub(super) seen: AtomicU64,
    /// 有一頭已經講完了（讀到它的結尾）。/ One side has finished (its end was read).
    pub(super) closing: AtomicBool,
    /// 剛有一頭講完：叫 `relay` 開始算安靜的期限。/ A side just finished: tells `relay` to start the quiet deadline.
    pub(super) ending: tokio::sync::Notify,
    /// 滿了、要它讓位。/ The VPN is full and this one has to make room.
    pub(super) cut: tokio::sync::Notify,
}

/// 連線在哪一步：連線中、連上了等堆疊接、已經在轉。/ Where connections stand: connecting, connected waiting, relaying.
#[derive(Default)]
pub(super) struct Conns {
    pub(super) pending: HashSet<Key>,
    pub(super) ready: HashMap<Key, (Up, Instant)>,
    pub(super) live: HashMap<Key, Arc<Live>>,
}

impl Conns {
    fn held(&self) -> usize {
        self.pending.len().saturating_add(self.ready.len()).saturating_add(self.live.len())
    }
}

/// 轉連線時共用的東西。/ What the relays share.
pub(super) struct Ctx {
    pub(super) socks: SocketAddr,
    pub(super) domains: Vec<String>,
    pub(super) dns_server: Option<Ipv4Addr>,
    pub(super) fake: Mutex<FakeDns>,
    /// SSH 那頭連不到（只說一次，回來再說一次）。/ The SSH side is unreachable (said once, and again when it's back).
    pub(super) down: AtomicBool,
    pub(super) to_stack: mpsc::Sender<Vec<u8>>,
    pub(super) to_dev: mpsc::UnboundedSender<Vec<u8>>,
    pub(super) conns: Mutex<Conns>,
    pub(super) said: Mutex<HashMap<String, Instant>>,
    pub(super) agent: Agent,
    pub(super) sshd_names: bool,
    /// `Live.seen` 從這裡算起。/ `Live.seen` counts from here.
    pub(super) started: Instant,
    /// 同時最多帶幾條連線（`vpn::max_connections`）。/ How many connections are carried at once (`vpn::max_connections`).
    pub(super) max: usize,
    /// 那個上限是誰定的（滿了的時候要說）。/ What sets that limit (said when the VPN is full).
    pub(super) ceiling: vpn::Ceiling,
    /// 使用者要導的網段（`--all` = 一個 /0）。/ The networks asked for (`--all` = one /0).
    pub(super) nets: Vec<Net>,
    /// 假位址有沒有導進來（`--all` 或給了網域）。/ Whether the fake addresses are routed in (`--all`, or domains were given).
    pub(super) fake_routed: bool,
    /// 例外路由（沒有預設路由可留時是 None）。/ The exceptions (None when there is no default route to keep anything on).
    pub(super) bypass: Option<Arc<Mutex<Bypass>>>,
    /// 經裝置問不到、名稱改由裝置找的 DNS 伺服器：什麼時候開始的、是不是正在背景重試。
    /// DNS servers that could not be asked through the device, whose names the device finds instead: since when, and whether a retry is running.
    pub(super) dns_by_device: Mutex<HashMap<Ipv4Addr, (Instant, bool)>>,
}

pub(super) enum Fail {
    /// SSH 那頭不在（重連中）：不回 RST，程式會自己重送 SYN。/ The SSH side is away (reconnecting): no RST, the program resends its SYN.
    Down,
    Refused(String),
    /// 是這台電腦這一頭帶不動了（ssh 帶滿、開不出 socket），跟目的地無關。/ This computer's own side can't take more (ssh is full, no socket to be had); nothing to do with the destination.
    Busy(&'static str),
}

impl Ctx {
    /// 同一句話一分鐘內只說一次。/ Say the same thing at most once a minute.
    pub(super) fn note(&self, key: String, line: String) {
        let Ok(mut said) = self.said.lock() else { return };
        let now = Instant::now();
        if said.get(&key).is_some_and(|t| now.duration_since(*t) < NOTE_EVERY) {
            return;
        }
        said.insert(key, now);
        say!("  {line}");
    }

    pub(super) fn refused(&self, why: &Refused) {
        // 給了 --carrier 卻沒找到 carrier：不要再叫人加 --carrier。/ --carrier given but none found: don't suggest it again.
        // 「加 --carrier」由 `telepy vpn` 自己在走 SSH 時說（經裝置代理時不能加）。/ "Add --carrier" is said by `telepy vpn` on the SSH path (the proxy path can't take it).
        let without = if self.agent.link.is_some() { wire_str!("without a carrier on the device") } else { wire_str!("without the device's carrier") };
        match why {
            Refused::Ping(ip) => self.note(format!("ping {ip}"), wire!("ping {ip}: ping (ICMP) doesn't go through the VPN {without}; TCP does. To check a host, try a port: nc -vz {ip} 22")),
            // 一分鐘一句就好，不要每個目的地各一句：`--all` 時瀏覽器的 QUIC 會連幾十個站。
            // One line a minute, not one per destination: with `--all` a browser's QUIC reaches dozens of sites.
            Refused::Udp(to) => self.note("udp".to_string(), wire!("UDP (seen to {to}) doesn't go through the VPN {without}; DNS does, as TCP. Programs fall back to TCP.")),
            Refused::Other(proto) => self.note(format!("proto {proto}"), wire!("IP protocol {proto} doesn't go through the VPN, only TCP does.")),
        }
    }

    /// 假位址背後的名稱。/ The name behind a fake address.
    pub(super) fn name_of(&self, ip: Ipv4Addr) -> Option<String> {
        let mut fake = self.fake.lock().ok()?;
        // 連過 = 用到：位址發完時，收回的是最久沒用到的。/ Connected to = used: when the addresses run out, the one unused the longest goes.
        fake.touch(ip);
        fake.name_of(ip).map(str::to_string)
    }

    /// 一台 DNS 伺服器經裝置問不到：照 [`vpn::dns_way`] 決定怎麼辦、做掉、說一句。回傳決定（None = 跟那台伺服器無關）。
    /// A DNS server could not be asked through the device: decide with [`vpn::dns_way`], do it, say one line. Returns
    /// the decision (None = nothing to do with that server).
    pub(super) async fn dns_failed(&self, server: Ipv4Addr, fail: &vpn::DnsFail) -> Option<vpn::DnsWay> {
        let named = self.nets.iter().any(|n| n.prefix > 0 && n.contains(server));
        let device_names = self.sshd_names && self.fake_routed;
        let mut way = vpn::dns_way(server, fail, named, self.bypass.is_some(), device_names)?;
        if way == vpn::DnsWay::Own {
            // 加路由是跑指令（會卡住）：不在這條工作上做。/ Adding the route runs a command (blocking): not on this task.
            let kept = match self.bypass.clone() {
                Some(b) => tokio::task::spawn_blocking(move || b.lock().is_ok_and(|mut b| b.keep_ip(server))).await.unwrap_or(false),
                None => false,
            };
            if !kept {
                way = vpn::dns_way(server, fail, named, false, device_names)?;
            }
        }
        if way == vpn::DnsWay::ByDevice {
            if let Ok(mut by_device) = self.dns_by_device.lock() {
                by_device.insert(server, (Instant::now(), false));
            }
        }
        self.note(format!("dns {server}"), vpn::dns_note(server, fail, way, !self.sshd_names));
        Some(way)
    }

    /// 這個位址真正要去哪：一般位址就是它；假位址 = 它的名稱，有 carrier 時請裝置查成位址。
    /// Where this address really goes: an ordinary one is itself; a fake one is its name, looked up on the device when
    /// the carrier is there.
    pub(super) async fn real_ip(&self, ip: Ipv4Addr) -> Result<Ipv4Addr, String> {
        if !FAKE_NET.contains(ip) {
            return Ok(ip);
        }
        let name = self.name_of(ip).ok_or(wire_str!("a name from before a restart; look it up again"))?;
        match self.agent.resolve(&name).await {
            Some(ips) => ips.first().copied().ok_or_else(|| wire!("{name}: no such name on the device")),
            None => Err(wire!("{name}: names need the device's carrier here")),
        }
    }

    /// 連到這個位址要送的 SOCKS5 請求與說給人看的名字。假位址：有 carrier 時由它查成位址，否則把名稱交給裝置的
    /// sshd（Mac 不行）。/ The SOCKS5 request for this address and the name to show. A fake address is looked up by the
    /// carrier when it is there, else the name goes to the device's sshd (not on a Mac).
    pub(super) async fn request(&self, ip: Ipv4Addr, port: u16) -> Result<(Vec<u8>, String), String> {
        if !FAKE_NET.contains(ip) {
            return Ok((vpn::socks5_connect(ip, port), ip.to_string()));
        }
        let name = self.name_of(ip).ok_or(wire_str!("a name from before a restart; look it up again"))?;
        if self.agent.up() {
            let real = self.real_ip(ip).await?;
            return Ok((vpn::socks5_connect(real, port), name));
        }
        if !self.sshd_names {
            return Err(wire!("{name}: the device is a Mac, whose sshd can't take a name; names need its carrier or --dns-server"));
        }
        Ok((vpn::socks5_connect_name(&name, port).ok_or(wire_str!("a name too long for SOCKS"))?, name))
    }

    /// 堆疊接下一條連線：拿走先連好的那頭。/ The stack accepted a connection: take the upstream connected for it.
    pub(super) fn accepted(&self, key: Key) -> (Option<Up>, Arc<Live>) {
        let live = Arc::new(Live::default());
        live.seen.store(self.now_ms(), Ordering::Relaxed);
        let Ok(mut c) = self.conns.lock() else { return (None, live) };
        c.live.insert(key, live.clone());
        (c.ready.remove(&key).map(|(s, _)| s), live)
    }

    /// 這條轉完了。只拿掉它自己那一筆：被要求讓位的那條已經不在表裡，同一組位址可能已經是下一條連線的了。
    /// This relay is over. Only its own entry goes: one that was asked to make room is no longer listed, and the same
    /// addresses may already belong to the next connection.
    pub(super) fn finished(&self, key: Key, live: &Arc<Live>) {
        if let Ok(mut c) = self.conns.lock() {
            if c.live.get(&key).is_some_and(|l| Arc::ptr_eq(l, live)) {
                c.live.remove(&key);
            }
        }
    }

    pub(super) fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// 新連線的 SYN：已經在轉 / 已經連上的重送照常交給堆疊；連線中的重送丟掉；新的先去連。
/// A new connection's SYN: a resend for one relaying / connected goes to the stack; a resend while connecting is
/// dropped; a new one starts connecting.
pub(super) async fn on_syn(ctx: &Arc<Ctx>, syn: Syn, packet: Vec<u8>) {
    let key = (syn.src, syn.dst);
    let mut full = (ctx.max, ctx.ceiling);
    // 新的 = Some(有沒有位子)；None = 已經連上的重送。/ A new one = Some(whether there is room); None = a resend for one already connected.
    let start = {
        let Ok(mut c) = ctx.conns.lock() else { return };
        if c.live.contains_key(&key) || c.ready.contains_key(&key) {
            None
        } else if c.pending.contains(&key) {
            return;
        } else {
            let now = Instant::now();
            c.ready.retain(|_, (_, at)| now.duration_since(*at) < READY_FOR);
            // 滿了：先請一條「一頭已經講完」的讓位；沒有就拒絕這條新的（兩頭都開著的不動）。
            // Full: a connection with one side finished makes room first; with none, this new one is refused (ones open both ways are never touched).
            // 經 carrier 走的連線不佔這台電腦的檔案，也不佔 ssh 的位子：只有引擎自己的上限。
            // Connections carried by the carrier take no file on this computer and no place in ssh: only the engine's own limit counts.
            let over_agent = ctx.agent.carries_tcp();
            let (max, ceiling) = if over_agent { (vpn::MOST_CONNECTIONS, vpn::Ceiling::BuiltIn) } else { (ctx.max, ctx.ceiling) };
            full = (max, ceiling);
            let mut room = c.held() < max;
            if !room {
                let ending = vpn::quietest_closing(c.live.iter().map(|(k, l)| (*k, l.closing.load(Ordering::Relaxed), l.seen.load(Ordering::Relaxed))));
                if let Some(gone) = ending.and_then(|k| c.live.remove(&k)) {
                    gone.cut.notify_one();
                    room = true;
                }
            }
            if room {
                c.pending.insert(key);
            }
            Some(room)
        }
    };
    match start {
        None => {
            let _ = ctx.to_stack.send(packet).await;
            return;
        }
        Some(false) => {
            let _ = ctx.to_dev.send(vpn::rst_for(&syn));
            ctx.note("full".to_string(), vpn::full_note(full.1, full.0));
            return;
        }
        Some(true) => {}
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let outcome = connect(&ctx, *syn.dst.ip(), syn.dst.port()).await;
        // 先在鎖裡記好，鎖放掉之後才送封包。`None` = 放行；`Some((哪一種, 要說的話))` = 回 RST 並說明。
        // Record under the lock, send packets after releasing it. `None` = let it through; `Some((which kind, the line))` = an RST and that note.
        let refused = {
            let Ok(mut c) = ctx.conns.lock() else { return };
            c.pending.remove(&key);
            match outcome {
                Ok(up) => {
                    c.ready.insert(key, (up, Instant::now()));
                    None
                }
                Err((Fail::Down, _)) => return,
                Err((Fail::Refused(why), what)) => {
                    let port = syn.dst.port();
                    Some((format!("refused {what}:{port}"), format!("{what}:{port}: {why}")))
                }
                // 跟目的地無關：一分鐘一句，不是每個目的地各一句。/ Not about the destination: one line a minute, not one per destination.
                Err((Fail::Busy(why), _)) => Some(("busy".to_string(), why.to_string())),
            }
        };
        match refused {
            None => {
                let _ = ctx.to_stack.send(packet).await;
            }
            Some((kind, line)) => {
                let _ = ctx.to_dev.send(vpn::rst_for(&syn));
                ctx.note(kind, line);
            }
        }
    });
}
