//! 裝置上 carrier 的 agent（`Agent`）：接著它的工作、經它走的 TCP 連線（`AgentStream`）、ping 與 UDP。
//! The device carrier's agent (`Agent`): the task keeping it connected, TCP connections carried by it (`AgentStream`), ping and UDP.

use super::*;

/// 經 agent 走的那條連線，引擎與搬它的工作（`flow::run`）共用的狀態。/ What the engine and the task carrying a connection through the agent (`flow::run`) share.
#[derive(Default)]
struct AgentConn {
    /// 不是好好結束的（對方放掉、裝置那頭出錯、整條線斷了）：讀寫要回錯誤，不能看起來像正常結尾。
    /// It did not end cleanly (the other end let go, the device's end failed, the line dropped): reads and writes must fail, not look like a normal end.
    reset: AtomicBool,
    /// 引擎這一頭不要了（串流被丟掉）：叫裝置那頭馬上關。/ The engine's end is done with it (the stream was dropped): tell the device's end to close at once.
    gone: tokio::sync::Notify,
}

/// 引擎拿在手上的那一頭。丟掉它 = 放掉這條連線：裝置那頭的 socket 馬上關，不必等對方（`ssh -D` 做不到這件事）。
/// The end the engine holds. Dropping it lets the connection go: the device's socket closes at once, without waiting for the far side (what `ssh -D` can't do).
pub(super) struct AgentStream {
    io: tokio::io::DuplexStream,
    conn: Arc<AgentConn>,
    /// 裝置那頭的結尾讀到了。/ The device side's end was read.
    read_end: bool,
    /// 這一頭的結尾送出去了。/ This side's end was sent.
    sent_end: bool,
}

impl Drop for AgentStream {
    fn drop(&mut self) {
        // 兩個方向都好好結束的不必「放掉」：搬它的工作會把還在路上的最後一段送完再自己結束。這時叫它放掉，那一段就丟了。
        // Nothing to let go when both directions ended properly: the task carrying it sends what is still on its way
        // and ends by itself. Telling it to let go then would lose that last piece.
        if !(self.read_end && self.sent_end) {
            self.conn.gone.notify_one();
        }
    }
}

fn reset_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::ConnectionReset, wire_str!("the device's end of the connection is gone"))
}

impl AsyncRead for AgentStream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut TaskContext<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        match Pin::new(&mut this.io).poll_read(cx, buf) {
            // 讀到結尾，但其實是被放掉的：回錯誤。/ An end that really is the connection being let go: an error.
            Poll::Ready(Ok(())) if buf.filled().len() == before && this.conn.reset.load(Ordering::Relaxed) => Poll::Ready(Err(reset_error())),
            Poll::Ready(Ok(())) => {
                this.read_end |= buf.filled().len() == before;
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

impl AsyncWrite for AgentStream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut TaskContext<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        if this.conn.reset.load(Ordering::Relaxed) {
            return Poll::Ready(Err(reset_error()));
        }
        Pin::new(&mut this.io).poll_write(cx, data)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let done = Pin::new(&mut this.io).poll_shutdown(cx);
        this.sent_end |= matches!(done, Poll::Ready(Ok(())));
        done
    }
}

/// 請 agent 從裝置開一條 TCP 連線。`Ok(None)` = agent 不在（或剛斷）。
/// Ask the agent to open a TCP connection from the device. `Ok(None)` = the agent is not there (or just dropped).
pub(super) async fn agent_tcp(ctx: &Arc<Ctx>, to: SocketAddrV4) -> std::result::Result<Option<AgentStream>, Fail> {
    let Some(tx) = ctx.agent.tx.lock().ok().and_then(|t| t.clone()) else { return Ok(None) };
    let id = ctx.agent.id();
    let (opened_tx, opened) = oneshot::channel();
    let (from_peer_tx, from_peer) = mpsc::unbounded_channel();
    ctx.agent.opens.locked().insert(id, opened_tx);
    ctx.agent.conns.locked().insert(id, from_peer_tx);
    let forget = |ctx: &Ctx| {
        ctx.agent.opens.locked().remove(&id);
        ctx.agent.conns.locked().remove(&id);
    };
    if tx.send(Frame::TcpOpen { flow: id, to }).await.is_err() {
        forget(ctx);
        return Ok(None);
    }
    let status = match tokio::time::timeout(agent::TCP_CONNECT_WAIT.saturating_add(Duration::from_secs(5)), opened).await {
        Ok(Ok(status)) => status,
        // 線斷了：等著的都被丟掉。/ The line dropped: everything waiting was dropped.
        Ok(Err(_)) => {
            forget(ctx);
            return Ok(None);
        }
        Err(_) => {
            forget(ctx);
            let _ = tx.send(Frame::Close { flow: id }).await;
            return Err(Fail::Refused(wire_str!("the device's carrier didn't answer in time").to_string()));
        }
    };
    if let Err(fail) = vpn::agent_tcp_result(status) {
        forget(ctx);
        return Err(match fail {
            vpn::AgentTcpFail::Refused(why) => Fail::Refused(why.to_string()),
            vpn::AgentTcpFail::Full(why) => Fail::Busy(why),
        });
    }
    let (near, mut far) = tokio::io::duplex(64 * 1024);
    let conn = Arc::new(AgentConn::default());
    let (task_ctx, task_conn) = (ctx.clone(), conn.clone());
    tokio::spawn(async move {
        let end = flow::run(&mut far, id, from_peer, tx, task_conn.gone.notified()).await;
        // 先記下「不是好好結束的」，再把這一頭關掉：引擎讀到的結尾才會是錯誤。
        // Note "not a clean end" first and close this end after, so the end the engine reads is an error.
        if end != flow::End::Done {
            task_conn.reset.store(true, Ordering::Relaxed);
        }
        drop(far);
        task_ctx.agent.conns.locked().remove(&id);
    });
    Ok(Some(AgentStream { io: near, conn, read_end: false, sent_end: false }))
}

/// 裝置上 carrier 的 agent（`telepy vpn --carrier`）：ping、UDP、查名稱，新的還帶 TCP 連線。沒接上時 `up()` 是 false，
/// 一切照沒有它的方式走。
/// The device carrier's agent (`telepy vpn --carrier`): ping, UDP, names, and with a current one TCP connections too.
/// While it isn't connected `up()` is false and everything goes the way it does without it.
pub(super) struct Agent {
    pub(super) link: Option<(SocketAddr, Vec<u8>)>,
    tx: Mutex<Option<mpsc::Sender<Frame>>>,
    can_ping: AtomicBool,
    /// 這個 agent 會帶 TCP 連線（`Hello` 說的）。/ This agent carries TCP connections (its `Hello` said so).
    tcp: AtomicBool,
    next: AtomicU32,
    pings: Mutex<HashMap<u32, oneshot::Sender<u8>>>,
    resolves: Mutex<HashMap<u32, oneshot::Sender<Vec<Ipv4Addr>>>>,
    /// 最近查過的名稱（`RESOLVED_FOR` 內不再問）：不然每個 UDP 封包、每個 ping 都要裝置查一次。
    /// Names looked up lately (not asked again within `RESOLVED_FOR`): otherwise every UDP datagram and every ping had the device look one up.
    resolved: Mutex<HashMap<String, (Vec<Ipv4Addr>, Instant)>>,
    flows: Mutex<HashMap<Key, u32>>,
    by_id: Mutex<HashMap<u32, Key>>,
    /// 經 agent 走的 TCP 連線：agent 送來的東西交給哪一條。/ TCP connections carried by the agent: where what it sends goes.
    conns: Mutex<HashMap<u32, mpsc::UnboundedSender<FromPeer>>>,
    /// 等著「開好了沒」的。/ Those waiting to hear whether it opened.
    opens: Mutex<HashMap<u32, oneshot::Sender<u8>>>,
}

/// 查過的名稱記多久（跟假位址的 TTL 一樣）。/ How long a looked-up name is remembered (the fake addresses' TTL).
const RESOLVED_FOR: Duration = Duration::from_secs(60);

impl Agent {
    pub(super) fn new(link: Option<(SocketAddr, Vec<u8>)>) -> Agent {
        Agent {
            link,
            tx: Mutex::new(None),
            can_ping: AtomicBool::new(false),
            tcp: AtomicBool::new(false),
            next: AtomicU32::new(1),
            pings: Mutex::new(HashMap::new()),
            resolves: Mutex::new(HashMap::new()),
            resolved: Mutex::new(HashMap::new()),
            flows: Mutex::new(HashMap::new()),
            by_id: Mutex::new(HashMap::new()),
            conns: Mutex::new(HashMap::new()),
            opens: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn up(&self) -> bool {
        self.tx.lock().is_ok_and(|t| t.is_some())
    }

    /// TCP 連線現在是不是經 agent 走。/ Whether TCP connections go through the agent right now.
    pub(super) fn carries_tcp(&self) -> bool {
        self.tcp.load(Ordering::Relaxed) && self.up() && std::env::var("TELEPY_VPN_TCP").as_deref() != Ok("ssh")
    }

    async fn send(&self, f: Frame) -> bool {
        let tx = self.tx.lock().ok().and_then(|t| t.clone());
        match tx {
            Some(tx) => tx.send(f).await.is_ok(),
            None => false,
        }
    }

    fn id(&self) -> u32 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) async fn resolve(&self, name: &str) -> Option<Vec<Ipv4Addr>> {
        if let Some(ips) = self.resolved.locked().get(name).filter(|(_, at)| at.elapsed() < RESOLVED_FOR).map(|(ips, _)| ips.clone()) {
            return Some(ips);
        }
        let id = self.id();
        let (tx, rx) = oneshot::channel();
        self.resolves.locked().insert(id, tx);
        let answer = match self.send(Frame::Resolve { id, name: name.to_string() }).await {
            true => tokio::time::timeout(Duration::from_secs(10), rx).await.ok().and_then(std::result::Result::ok),
            false => None,
        };
        // 沒等到（逾時、送不出去）也要把這一筆拿掉，不然只會越積越多。/ Taken off the list also when nothing came (a timeout, nothing sent), or the list only grows.
        self.resolves.locked().remove(&id);
        if let Some(ips) = &answer {
            let mut resolved = self.resolved.locked();
            resolved.retain(|_, (_, at)| at.elapsed() < RESOLVED_FOR);
            resolved.insert(name.to_string(), (ips.clone(), Instant::now()));
        }
        answer
    }

    async fn ping(&self, to: Ipv4Addr, seq: u16, data: Vec<u8>) -> Option<u8> {
        let id = self.id();
        let (tx, rx) = oneshot::channel();
        self.pings.locked().insert(id, tx);
        let answer = match self.send(Frame::Ping { id, to, seq, data }).await {
            true => tokio::time::timeout(agent::PING_WAIT.saturating_add(Duration::from_secs(2)), rx).await.ok().and_then(std::result::Result::ok),
            false => None,
        };
        self.pings.locked().remove(&id);
        answer
    }

    /// 這個 (程式那頭, 目的地) 的 UDP 流編號。查與發在同一把鎖裡：兩個封包同時到也只會有一個流（不然裝置上是兩個
    /// socket、兩個來源 port）。/ The UDP flow id of this (program end, destination). Looked up and handed out under
    /// one lock: two datagrams arriving together still get one flow (else two sockets, two source ports on the device).
    fn flow(&self, key: Key) -> u32 {
        let mut flows = self.flows.locked();
        if let Some(id) = flows.get(&key) {
            return *id;
        }
        let id = self.id();
        flows.insert(key, id);
        self.by_id.locked().insert(id, key);
        id
    }

    /// 裝置說這個流結束了。只在那組位址現在還是這個流時才忘掉它：晚到的結束不能抹掉後來的新流。
    /// The device says this flow ended. Its addresses are forgotten only while they still belong to this flow: a late end must not wipe a newer one.
    fn forget_flow(&self, id: u32) {
        let mut flows = self.flows.locked();
        if let Some(key) = self.by_id.locked().remove(&id) {
            if flows.get(&key) == Some(&id) {
                flows.remove(&key);
            }
        }
    }

    /// 連線斷了：等著的 ping / 查詢 / 開連線都失敗，流都忘掉，經它走的 TCP 連線都斷（它們的工作讀到「線不在了」）。
    /// The link dropped: waiting pings / lookups / opens fail, flows are forgotten, and the TCP connections it carried end (their tasks read "the line is gone").
    fn reset(&self) {
        if let Ok(mut t) = self.tx.lock() {
            *t = None;
        }
        self.tcp.store(false, Ordering::Relaxed);
        self.pings.locked().clear();
        self.resolves.locked().clear();
        self.opens.locked().clear();
        self.conns.locked().clear();
        self.flows.locked().clear();
        self.by_id.locked().clear();
    }
}

enum AgentEnd {
    /// 裝置上沒有能用的 carrier：不再試。/ No usable carrier on the device: stop trying.
    NoCarrier,
    /// 連線斷了（SSH 重連中之類）：等一下再試。/ The link dropped (SSH reconnecting, say): try again shortly.
    Dropped,
}

/// 一直接著 agent（經 `telepy` 的本機轉接）；斷了就隔 2 秒再接。/ Keep the agent connected (through telepy's local bridge).
pub(super) async fn run_agent(ctx: Arc<Ctx>) {
    let Some((addr, token)) = ctx.agent.link.clone() else { return };
    loop {
        let end = agent_session(&ctx, addr, &token).await;
        ctx.agent.reset();
        if let AgentEnd::NoCarrier = end {
            say!("  No Telepy carrier that can help is in this account's ~/.ssh on the device, so ping and UDP other than DNS don't go through. The tunnel's owner can put one in, on the tunnel's page in Telepy: Device to Telepy, then Reinstall (or Switch to automatic).");
            return;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// 等 agent 開場最多多久：包括 ssh 登入裝置、找到並啟動 carrier（沒有主連線可搭時要自己連）。
/// How long the agent's opening may take: ssh's login to the device and finding and starting the carrier included
/// (with no master connection to ride, ssh connects on its own).
const AGENT_OPENING_WAIT: Duration = Duration::from_secs(60);

async fn agent_session(ctx: &Arc<Ctx>, addr: SocketAddr, token: &[u8]) -> AgentEnd {
    let Ok(mut s) = TcpStream::connect(addr).await else { return AgentEnd::Dropped };
    s.set_nodelay(true).ok();
    if s.write_all(token).await.is_err() {
        return AgentEnd::Dropped;
    }
    let (r, mut w) = s.into_split();
    let mut r = BufReader::new(r);
    // agent 的開場（那一行加上第一個 `Hello`）等有限的時間：ssh 卡住時轉接那頭永遠不說話，這裡放掉、隔一下再連，
    // 新的那條會把卡住的收掉。/ The agent's opening (its line and the first `Hello`) is waited for a bounded time: with
    // ssh stuck the bridge never speaks, so let go and connect again shortly; the new connection ends the stuck one.
    let opening_until = tokio::time::Instant::now().checked_add(AGENT_OPENING_WAIT).unwrap_or_else(tokio::time::Instant::now);
    match tokio::time::timeout_at(opening_until, agent::read_opening(&mut r)).await {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return AgentEnd::NoCarrier,
        Ok(Err(_)) | Err(_) => return AgentEnd::Dropped,
    }
    let (tx, mut rx) = mpsc::channel::<Frame>(256);
    let writer = tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            if w.write_all(&agent::encode(&f)).await.is_err() {
                break;
            }
        }
    });
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 65536];
    let mut greeted = false;
    'read: loop {
        // 期限自己看：`timeout_at` 遇到馬上就好的讀取不會說逾時，agent 一直送別的 frame 就永遠不到期。
        // The deadline is checked here: `timeout_at` never times out a read that is ready at once, so an agent sending
        // other frames all along would never run out.
        if !greeted && tokio::time::Instant::now() >= opening_until {
            break;
        }
        let read = if greeted {
            r.read(&mut chunk).await
        } else {
            match tokio::time::timeout_at(opening_until, r.read(&mut chunk)).await {
                Ok(read) => read,
                // 開場那一行到了，`Hello` 卻沒來。/ The opening line came, the `Hello` did not.
                Err(_) => break,
            }
        };
        let n = match read {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        loop {
            let (f, used) = match agent::decode(&buf) {
                Ok(Some(x)) => x,
                Ok(None) => break,
                Err(_) => break 'read,
            };
            buf.drain(..used);
            match f {
                Frame::Hello { version, ping, tcp } => {
                    greeted = true;
                    ctx.agent.can_ping.store(ping, Ordering::Relaxed);
                    ctx.agent.tcp.store(tcp, Ordering::Relaxed);
                    if let Ok(mut t) = ctx.agent.tx.lock() {
                        *t = Some(tx.clone());
                    }
                    ctx.note("agent up".into(), vpn::agent_up_note(&version, ping, tcp && ctx.agent.carries_tcp()));
                }
                Frame::UdpIn { flow, data, .. } => {
                    let key = ctx.agent.by_id.lock().ok().and_then(|b| b.get(&flow).copied());
                    if let Some((app, dst)) = key {
                        // 回覆一律從程式送去的那個位址回來（假位址也是）。/ Replies come from where the program sent (fake addresses too).
                        let _ = ctx.to_dev.send(vpn::udp_packet(dst, app, &data));
                    }
                }
                Frame::Close { flow } => {
                    // 先放開鎖再做事。/ Let the lock go before acting.
                    let conn = ctx.agent.conns.locked().remove(&flow);
                    match conn {
                        Some(conn) => {
                            let _ = conn.send(FromPeer::Close);
                        }
                        None => ctx.agent.forget_flow(flow),
                    }
                }
                Frame::TcpOpened { flow, status } => {
                    let waiting = ctx.agent.opens.locked().remove(&flow);
                    if let Some(tx) = waiting {
                        let _ = tx.send(status);
                    }
                }
                Frame::TcpData { flow, data } => to_conn(&ctx.agent, flow, FromPeer::Data(data)),
                Frame::TcpEof { flow } => to_conn(&ctx.agent, flow, FromPeer::Eof),
                Frame::TcpWindow { flow, credit } => to_conn(&ctx.agent, flow, FromPeer::Window(credit)),
                Frame::Pong { id, status } => {
                    if let Some(tx) = ctx.agent.pings.lock().ok().and_then(|mut m| m.remove(&id)) {
                        let _ = tx.send(status);
                    }
                }
                Frame::Resolved { id, ips } => {
                    if let Some(tx) = ctx.agent.resolves.lock().ok().and_then(|mut m| m.remove(&id)) {
                        let _ = tx.send(ips);
                    }
                }
                Frame::UdpOut { .. } | Frame::Ping { .. } | Frame::Resolve { .. } | Frame::TcpOpen { .. } => {}
            }
        }
    }
    writer.abort();
    AgentEnd::Dropped
}

/// agent 送來的東西交給那條 TCP 連線（已經不在的就算了）。/ What the agent sent goes to that TCP connection (nothing when it is gone).
fn to_conn(agent: &Agent, flow: u32, what: FromPeer) {
    if let Some(conn) = agent.conns.locked().get(&flow) {
        let _ = conn.send(what);
    }
}

/// ping：有 carrier 且能 ping 就請裝置 ping，通了回 echo reply；不然回 ICMP 禁止。
/// A ping: the device pings through the carrier when it can, and an echo reply comes back; else ICMP prohibited.
pub(super) fn on_ping(ctx: &Arc<Ctx>, echo: Echo, packet: Vec<u8>) {
    let refuse = |ctx: &Ctx, packet: &[u8]| {
        if let Some(reply) = vpn::icmp_prohibited(packet, DNS_ADDR) {
            let _ = ctx.to_dev.send(reply);
        }
    };
    if !ctx.agent.up() || !ctx.agent.can_ping.load(Ordering::Relaxed) {
        refuse(ctx, &packet);
        if ctx.agent.up() {
            ctx.note(format!("ping {}", echo.dst), wire!("ping {}: the account you log in with may not ping on the device (Linux: net.ipv4.ping_group_range).", echo.dst));
        } else {
            ctx.refused(&Refused::Ping(echo.dst));
        }
        return;
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let Ok(to) = ctx.real_ip(echo.dst).await else { return };
        match ctx.agent.ping(to, echo.seq, echo.data.clone()).await {
            Some(agent::PONG_OK) => {
                let _ = ctx.to_dev.send(vpn::echo_reply(&echo));
            }
            Some(agent::PONG_NOT_ALLOWED) => {
                refuse(&ctx, &packet);
                ctx.note(format!("ping {}", echo.dst), wire!("ping {}: the account you log in with may not ping on the device (Linux: net.ipv4.ping_group_range).", echo.dst));
            }
            // 沒回應就像真的網路一樣不回。/ No answer, like a real network.
            _ => {}
        }
    });
}

/// 一個 UDP 封包經裝置的 carrier 送出。/ One UDP datagram sent through the device's carrier.
pub(super) async fn udp_out(ctx: Arc<Ctx>, d: Datagram) {
    let to = match ctx.real_ip(*d.dst.ip()).await {
        Ok(ip) => SocketAddrV4::new(ip, d.dst.port()),
        Err(why) => {
            ctx.note(format!("udp {}", d.dst), wire!("UDP to {}: {why}", d.dst));
            return;
        }
    };
    let flow = ctx.agent.flow((d.src, d.dst));
    ctx.agent.send(Frame::UdpOut { flow, to, data: d.data }).await;
}
