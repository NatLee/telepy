//! 一條 TCP 連線的轉送與什麼時候結束（`relay` / `pump`），裝置那頭的串流（`Up`），以及經本機 SOCKS5 連到目的地。
//! Relaying one TCP connection and when it ends (`relay` / `pump`), the device side's stream (`Up`), and connecting through the local SOCKS5.

use super::*;

use telepy_carrier::out_of_files;

/// 一頭已經講完（程式關了送出的那一半，或伺服器先關了）之後，另一頭最多能安靜多久；超過就整條收掉。沒有這條，
/// 「程式關了、伺服器卻一直不關」的連線會永遠留著，各佔引擎與 ssh 一個檔案代號。120 秒是 Linux 連線追蹤對同一種
/// 狀態的預設（`nf_conntrack_tcp_timeout_fin_wait`），也就是任何 Linux NAT 路由器後面本來就有的規則。兩頭都開著的
/// 連線不受影響（那是 `IDLE`）。
/// Once one side has finished (the program closed its sending half, or the server closed first), how long the other
/// may stay silent before the whole connection goes. Without it a connection the program closed but the server never
/// does stays for good, holding a file descriptor in the engine and one in ssh. 120 s is Linux connection tracking's
/// default for the same state (`nf_conntrack_tcp_timeout_fin_wait`) — the rule behind any Linux NAT router already.
/// Connections open both ways are not affected (that is `IDLE`).
const HALF_CLOSED: Duration = Duration::from_secs(120);

/// 轉完（或被中止）時把這條從表裡拿掉。/ Takes the connection off the list when its relay ends (or is aborted).
struct Finished(Arc<Ctx>, Key, Arc<Live>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.finished(self.1, &self.2);
    }
}

/// 一個方向：讀到多少寫多少，讀到結尾就把結尾也傳過去（關掉寫入那一半）。
/// One direction: write what was read, and pass the end on too (shut down the writing half).
async fn pump<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(from: &mut R, to: &mut W, ctx: &Ctx, live: &Live) -> std::io::Result<()> {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = from.read(&mut buf).await?;
        live.seen.store(ctx.now_ms(), Ordering::Relaxed);
        if n == 0 {
            break;
        }
        to.write_all(buf.get(..n).unwrap_or_default()).await?;
    }
    // 在把結尾傳過去**之前**就記下「這頭講完了」：傳結尾要等對方確認，對方不見了的話會等很久，期限得已經在算。
    // Noted **before** the end is passed on: passing it on waits for the other side to confirm, which takes long when
    // that side is gone, and the deadline has to be running by then.
    live.closing.store(true, Ordering::Relaxed);
    live.ending.notify_one();
    to.shutdown().await
}

/// 一條 TCP 連線：通常裝置那頭已經連好；沒有的話（不該發生）現在連。
///
/// **什麼時候結束**（之前只有「兩個方向都讀到結尾」，而且堆疊在程式關連線時不會叫醒在等的那一頭，所以程式關掉的
/// 連線要等伺服器先說話才收得掉——每條都佔引擎與 ssh 各一個檔案代號，開久了就是「too many open files」）：
/// - 兩個方向都講完：正常結束。一頭先講完時，結尾照樣傳給另一頭（半關閉），另一頭還能繼續講。
/// - 任一方向出錯（被重置）：馬上整條收掉，剩下的也送不到了。
/// - 一頭講完之後，另一頭安靜超過 `HALF_CLOSED`：收掉。
/// - VPN 滿了、它被選去讓位（`Live.cut`）。
///
/// One TCP connection: the device side is normally connected already; if not (it shouldn't happen) connect now.
///
/// **When it ends** (it used to be only "both directions read their end", and the stack did not wake the waiting
/// side when the program closed, so a connection the program closed went only once the server spoke first — each
/// holding a file descriptor in the engine and one in ssh: "too many open files" after a while):
/// - both directions finished: the normal end. When one finishes first its end is passed on (a half-close) and the
///   other may go on;
/// - an error either way (a reset): everything goes at once, nothing more could be delivered;
/// - one side finished and the other silent for more than `HALF_CLOSED`;
/// - the VPN is full and this one was picked to make room (`Live.cut`).
pub(super) async fn relay(ctx: Arc<Ctx>, tcp: ipstack::IpStackTcpStream, key: Key, up: Option<Up>, live: Arc<Live>) {
    let _finished = Finished(ctx.clone(), key, live.clone());
    let up = match up {
        Some(up) => Some(up),
        None => connect(&ctx, *key.1.ip(), key.1.port()).await.ok(),
    };
    // 沒有裝置那頭：丟掉 `tcp` 就會跟程式說結束。/ No device side: dropping `tcp` tells the program it is over.
    let Some(up) = up else { return };
    let (mut from_app, mut to_app) = tokio::io::split(tcp);
    let (mut from_device, mut to_device) = tokio::io::split(up);
    let out = pump(&mut from_app, &mut to_device, &ctx, &live);
    let back = pump(&mut from_device, &mut to_app, &ctx, &live);
    tokio::pin!(out, back);
    let (mut out_done, mut back_done) = (false, false);
    while !(out_done && back_done) {
        let closing = live.closing.load(Ordering::Relaxed);
        // 一頭講完之後才有期限：從最後一次有資料經過算起。/ A deadline only once one side has finished: counted from when data last passed.
        let quiet_until = ctx.started.plus(Duration::from_millis(live.seen.load(Ordering::Relaxed))).plus(HALF_CLOSED);
        tokio::select! {
            r = &mut out, if !out_done => {
                if r.is_err() {
                    break;
                }
                out_done = true;
            }
            r = &mut back, if !back_done => {
                if r.is_err() {
                    break;
                }
                back_done = true;
            }
            _ = live.cut.notified() => break,
            // 回到迴圈開頭，這次帶著期限等。/ Back to the top of the loop, to wait with the deadline this time.
            _ = live.ending.notified(), if !closing => {}
            _ = tokio::time::sleep_until(quiet_until.into()), if closing => {
                if ctx.now_ms().saturating_sub(live.seen.load(Ordering::Relaxed)) >= HALF_CLOSED.as_millis() as u64 {
                    break;
                }
            }
        }
    }
    // 兩頭在這裡丟掉：裝置那頭的 socket 關閉（ssh 收掉那條 channel），堆疊跟程式說結束。
    // Both ends are dropped here: the device side's socket closes (ssh ends that channel) and the stack tells the program it is over.
}

/// 一條連線在裝置那一頭的串流：本機 SOCKS（`ssh -D`、裝置代理）的 socket，或經裝置 carrier 的 agent 走的那一條。
/// A connection's stream on the device side: the socket to the local SOCKS (`ssh -D`, the device proxy), or one carried by the device carrier's agent.
pub(super) enum Up {
    Socks(TcpStream),
    Agent(AgentStream),
}

impl AsyncRead for Up {
    fn poll_read(self: Pin<&mut Self>, cx: &mut TaskContext<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Up::Socks(s) => Pin::new(s).poll_read(cx, buf),
            Up::Agent(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Up {
    fn poll_write(self: Pin<&mut Self>, cx: &mut TaskContext<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Up::Socks(s) => Pin::new(s).poll_write(cx, data),
            Up::Agent(s) => Pin::new(s).poll_write(cx, data),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Up::Socks(s) => Pin::new(s).poll_flush(cx),
            Up::Agent(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Up::Socks(s) => Pin::new(s).poll_shutdown(cx),
            Up::Agent(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// 從裝置連到這個位址：agent 會帶 TCP 就經它（不佔 ssh 的位子、放掉時裝置那頭馬上關），否則經本機的 SOCKS。
/// 失敗時連同說給人看的名字一起回。`TELEPY_VPN_TCP=ssh` = 一律走 SOCKS（實驗室比較兩條路用）。
/// Connect to this address from the device: through the agent when it carries TCP (no place taken in ssh, and the
/// device's end closes at once when let go), else through the local SOCKS. A failure comes with the name to show.
/// `TELEPY_VPN_TCP=ssh` = always the SOCKS (for the lab, to compare the two ways).
pub(super) async fn connect(ctx: &Arc<Ctx>, ip: Ipv4Addr, port: u16) -> std::result::Result<Up, (Fail, String)> {
    if ctx.agent.carries_tcp() {
        let what = ctx.name_of(ip).unwrap_or_else(|| ip.to_string());
        let real = match ctx.real_ip(ip).await {
            Ok(real) => real,
            Err(why) => return Err((Fail::Refused(why), what)),
        };
        match agent_tcp(ctx, SocketAddrV4::new(real, port)).await {
            Ok(Some(stream)) => return Ok(Up::Agent(stream)),
            // agent 剛好不在了：照沒有它的方式走。/ The agent just went away: go the way it goes without one.
            Ok(None) => {}
            Err(fail) => return Err((fail, what)),
        }
    }
    match ctx.request(ip, port).await {
        Ok((request, what)) => socks_connect(ctx, &request).await.map(Up::Socks).map_err(|f| (f, what)),
        Err(why) => Err((Fail::Refused(why), ip.to_string())),
    }
}

/// 經本機的 SOCKS5（`ssh -D`）連到目的地。/ Connect through the local SOCKS5 (`ssh -D`).
async fn socks_connect(ctx: &Ctx, request: &[u8]) -> std::result::Result<TcpStream, Fail> {
    socks_connect_within(ctx, request, Duration::from_secs(20)).await
}

/// 同上；`device_wait` = 裝置最多花多久把連線接通。/ The same; `device_wait` = how long the device may take to get through.
pub(super) async fn socks_connect_within(ctx: &Ctx, request: &[u8], device_wait: Duration) -> std::result::Result<TcpStream, Fail> {
    let refused = |why: &str| Fail::Refused(why.to_string());
    let mut s = match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(ctx.socks)).await {
        Ok(Ok(s)) => {
            if ctx.down.swap(false, Ordering::Relaxed) {
                say!("  The SSH connection is back.");
            }
            s
        }
        // 不是 SSH 斷了，是這台電腦開不出更多 socket：照實說，不要說「重連中」。
        // Not SSH being down: this computer can't open another socket. Say that, not "reconnecting".
        Ok(Err(e)) if out_of_files(&e) => return Err(Fail::Busy(wire_str!("This computer can't open another connection right now (too many open files); new ones are refused until others close."))),
        _ => {
            if !ctx.down.swap(true, Ordering::Relaxed) {
                say!("  The SSH connection to the device is down; telepy is reconnecting.");
            }
            return Err(Fail::Down);
        }
    };
    s.set_nodelay(true).ok();
    let mut hello = [0u8; 2];
    // 這一問一答是 ssh 在本機自己回的。等不到 = ssh 沒在接新連線（它帶滿了），不是裝置的問題；以前這裡沒有期限，
    // 會一直等下去。/ ssh answers this exchange itself, locally. No answer = ssh isn't taking new connections (it
    // holds all it can), not the device's doing; without a limit this used to wait for good.
    match tokio::time::timeout(Duration::from_secs(10), async { s.write_all(&[5, 1, 0]).await.is_ok() && s.read_exact(&mut hello).await.is_ok() }).await {
        Err(_) => return Err(Fail::Busy(wire_str!("ssh on this computer isn't taking new connections (it holds all it can); new ones are refused until others close."))),
        Ok(ok) if !ok || hello != [5, 0] => return Err(Fail::Down),
        Ok(_) => {}
    }
    s.write_all(request).await.map_err(|_| Fail::Down)?;
    let mut head = [0u8; 4];
    match tokio::time::timeout(device_wait, s.read_exact(&mut head)).await {
        Err(_) => return Err(refused(&wire!("the device didn't get through within {} seconds", device_wait.as_secs()))),
        // ssh -D 在裝置開不出連線時直接關掉（不回 SOCKS 錯誤）。/ ssh -D just closes when the device couldn't open it.
        Ok(Err(_)) => return Err(refused(wire_str!("the device couldn't connect (refused, unreachable, or no such name there)"))),
        Ok(Ok(_)) => {}
    }
    let rest = vpn::socks5_reply_rest(head).map_err(|e| refused(&e))?;
    let mut skip = vec![0u8; rest];
    s.read_exact(&mut skip).await.map_err(|_| refused(wire_str!("the SOCKS reply was cut short")))?;
    Ok(s)
}
