//! 兩個位元組串流互相轉送，而且**不靠兩邊都守規矩才結束**。
//!
//! 以前每個轉送點都是一個 `tokio::io::copy_bidirectional`：兩個方向都讀到結尾才回傳。一頭已經不在、另一個方向又
//! 卡在寫入時，它永遠不回傳——而寫進 russh 的 channel 正好會這樣卡住：對方的接收視窗是 0 時，寫入只等
//! WINDOW_ADJUST（`russh::channels::io::tx`），那條 SSH 連線斷了也沒有東西叫醒它。筆電經 gateway 大量下載時睡著、
//! 上傳到慢的裝置時裝置斷線，那條轉送連同它拿著的通道、名額與「即時 session」的那一列就一直留著。
//!
//! 這裡的規則跟 `telepy vpn` 的引擎一樣（Linux conntrack 的 `tcp_timeout_fin_wait`）：
//! - 兩個方向都結束：正常結束。一頭先結束時，結尾照樣傳給另一頭（半關閉），另一頭還能繼續說；
//! - 任一方向出錯：馬上整條結束；
//! - 一頭結束之後，超過 `quiet` 沒有任何資料經過：整條結束。兩頭都還開著的連線沒有這個期限。
//!
//! Two byte streams relayed both ways, with an end that **does not depend on both sides behaving**.
//!
//! Every relay used to be one `tokio::io::copy_bidirectional`, which returns only when both directions read their
//! end. With one side gone and the other direction stuck in a write it never returns — and a write into a russh
//! channel gets stuck exactly so: when the peer's receive window is 0 it waits for a WINDOW_ADJUST only
//! (`russh::channels::io::tx`), and nothing wakes it when that SSH connection dies. A laptop falling asleep in the
//! middle of a big download through the gateway, or a device dropping while a slow upload to it was under way, left
//! the relay behind for good, with the channel, the slot and the Live sessions row it held.
//!
//! The rules are those of `telepy vpn`'s engine (Linux conntrack's `tcp_timeout_fin_wait`):
//! - both directions ended: the normal end. When one ends first its end is passed on (a half-close) and the other
//!   may go on;
//! - an error either way: everything ends at once;
//! - one side ended and nothing passed for longer than `quiet`: everything ends. A connection open both ways has
//!   no such limit.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;

/// 一頭結束之後，另一頭最多能安靜多久。/ How long the other side may stay silent once one side has ended.
pub const HALF_CLOSED: Duration = Duration::from_secs(120);

/// 測試用的覆蓋值（毫秒；0 = 用 `HALF_CLOSED`）。/ An override for tests (milliseconds; 0 = `HALF_CLOSED`).
static QUIET_MS: AtomicU64 = AtomicU64::new(0);

/// 現在用的期限。/ The limit in force.
pub fn half_closed() -> Duration {
    match QUIET_MS.load(Ordering::Relaxed) {
        0 => HALF_CLOSED,
        ms => Duration::from_millis(ms),
    }
}

/// 測試把期限縮短（整個程序都受影響）。/ Tests shorten the limit (for the whole process).
#[doc(hidden)]
pub fn set_half_closed_for_tests(quiet: Duration) {
    QUIET_MS.store(u64::try_from(quiet.as_millis()).unwrap_or(u64::MAX).max(1), Ordering::Relaxed);
}

/// 各方向搬了多少位元組。/ How many bytes went each way.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub a_to_b: u64,
    pub b_to_a: u64,
}

struct Progress {
    started: Instant,
    /// 最後一次有資料經過（`started` 之後的毫秒數）。/ When data last passed (milliseconds since `started`).
    seen_ms: AtomicU64,
    /// 有一頭已經結束了。/ One side has ended.
    closing: AtomicBool,
    /// 剛有一頭結束：開始算期限。/ A side just ended: the limit starts.
    ending: Notify,
    a_to_b: AtomicU64,
    b_to_a: AtomicU64,
}

impl Progress {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn touch(&self) {
        self.seen_ms.store(self.now_ms(), Ordering::Relaxed);
    }
}

/// 一個方向：讀到多少寫多少，讀到結尾就把結尾也傳過去。/ One direction: write what was read, and pass the end on too.
async fn pump<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(from: &mut R, to: &mut W, count: &AtomicU64, progress: &Progress) -> std::io::Result<()> {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = from.read(&mut buf).await?;
        progress.touch();
        let Some(data) = buf.get(..n).filter(|d| !d.is_empty()) else { break };
        to.write_all(data).await?;
        // 寫完就送出去：有的串流（WebSocket）寫入只是排進去，不 flush 就一直留在那裡。
        // Sent as soon as written: for some streams (a WebSocket) a write only queues, and without a flush it stays there.
        to.flush().await?;
        count.fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
        progress.touch();
    }
    // 傳結尾之前就記下「這頭結束了」：傳結尾也可能卡住，期限得已經在算。
    // Noted before the end is passed on: passing it on can get stuck too, and the limit has to be running by then.
    progress.closing.store(true, Ordering::Relaxed);
    progress.ending.notify_one();
    to.shutdown().await
}

/// 兩邊互相轉送到結束為止（規則見檔頭），回傳各方向搬了多少。兩個串流在回傳時丟掉。
/// Relay both ways until the end (the rules are at the top of this file); returns how much went each way. Both
/// streams are dropped on return.
pub async fn both<A, B>(a: A, b: B, quiet: Duration) -> Moved
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let progress = Progress { started: Instant::now(), seen_ms: AtomicU64::new(0), closing: AtomicBool::new(false), ending: Notify::new(), a_to_b: AtomicU64::new(0), b_to_a: AtomicU64::new(0) };
    {
        let (mut from_a, mut to_a) = tokio::io::split(a);
        let (mut from_b, mut to_b) = tokio::io::split(b);
        let forth = pump(&mut from_a, &mut to_b, &progress.a_to_b, &progress);
        let back = pump(&mut from_b, &mut to_a, &progress.b_to_a, &progress);
        tokio::pin!(forth, back);
        let (mut forth_done, mut back_done) = (false, false);
        let quiet_ms = u64::try_from(quiet.as_millis()).unwrap_or(u64::MAX);
        while !(forth_done && back_done) {
            let closing = progress.closing.load(Ordering::Relaxed);
            // 還要安靜多久才到期（一頭結束之後才算）。/ How much longer the silence may last (counted only once a side has ended).
            let left = Duration::from_millis(progress.seen_ms.load(Ordering::Relaxed).saturating_add(quiet_ms).saturating_sub(progress.now_ms()));
            tokio::select! {
                r = &mut forth, if !forth_done => {
                    if r.is_err() {
                        break;
                    }
                    forth_done = true;
                }
                r = &mut back, if !back_done => {
                    if r.is_err() {
                        break;
                    }
                    back_done = true;
                }
                // 回到迴圈開頭，這次帶著期限等。/ Back to the top of the loop, to wait with the limit this time.
                _ = progress.ending.notified(), if !closing => {}
                _ = tokio::time::sleep(left), if closing => {
                    if progress.now_ms().saturating_sub(progress.seen_ms.load(Ordering::Relaxed)) >= quiet_ms {
                        break;
                    }
                }
            }
        }
    }
    Moved { a_to_b: progress.a_to_b.load(Ordering::Relaxed), b_to_a: progress.b_to_a.load(Ordering::Relaxed) }
}

/// 一次寫入最多可以多久沒有進展。/ How long one write may make no progress.
pub const WRITE_STALL: Duration = Duration::from_secs(60);

/// 把 `data` 全部寫出去，但每一段（32 KiB）最多等 `stall`：超過就當作對方不在了，回 `TimedOut`。用在寫入放在
/// `select!` 分支**裡面**的地方（那裡一卡住，同一個 `select!` 的停止訊號就都進不來）。
/// Write all of `data`, but each piece (32 KiB) may take `stall` at most: past that the other side counts as gone
/// and `TimedOut` comes back. For writes that sit **inside** a `select!` arm, where a stuck write keeps every stop
/// signal of that same `select!` out.
pub async fn write_all_moving<W: AsyncWrite + Unpin>(to: &mut W, data: &[u8], stall: Duration) -> std::io::Result<()> {
    for piece in data.chunks(32 * 1024) {
        match tokio::time::timeout(stall, to.write_all(piece)).await {
            Ok(r) => r?,
            Err(_) => return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the other side took nothing for too long")),
        }
    }
    to.flush().await
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use tokio::io::ReadBuf;

    use super::*;

    /// 一條已經不在的 SSH 連線上的 channel：讀到結尾，寫入永遠等不到（對方的視窗是 0，沒有人會再放大它）。
    /// A channel on an SSH connection that is gone: reads give the end, a write waits for good (the peer's window is
    /// 0 and nobody will ever widen it).
    struct Gone;

    impl AsyncRead for Gone {
        fn poll_read(self: Pin<&mut Self>, _: &mut Context<'_>, _: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncWrite for Gone {
        fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, _: &[u8]) -> Poll<std::io::Result<usize>> {
            Poll::Pending
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn both_directions_end_and_the_counts_come_back() {
        let (a, mut far_a) = tokio::io::duplex(1024);
        let (b, mut far_b) = tokio::io::duplex(1024);
        let relay = tokio::spawn(both(a, b, Duration::from_secs(30)));
        far_a.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        far_b.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        far_b.write_all(b"hi").await.unwrap();
        let mut got = [0u8; 2];
        far_a.read_exact(&mut got).await.unwrap();
        drop(far_a);
        drop(far_b);
        assert_eq!(relay.await.unwrap(), Moved { a_to_b: 5, b_to_a: 2 });
    }

    #[tokio::test]
    async fn what_is_written_is_sent_at_once_even_to_a_stream_that_only_queues() {
        // 像 WebSocket：寫入只是排進去，flush 才真的送出。/ Like a WebSocket: a write only queues, a flush really sends.
        let (a, mut far_a) = tokio::io::duplex(1024);
        let (b, mut far_b) = tokio::io::duplex(1024);
        let relay = tokio::spawn(both(a, tokio::io::BufWriter::new(b), Duration::from_secs(30)));
        far_a.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(2), far_b.read_exact(&mut got)).await.expect("the bytes stayed in the writer's buffer while the connection was open").unwrap();
        assert_eq!(&got, b"ping");
        drop(far_a);
        drop(far_b);
        relay.await.unwrap();
    }

    #[tokio::test]
    async fn an_answer_still_arrives_after_a_half_close() {
        let (a, mut far_a) = tokio::io::duplex(1024);
        let (b, mut far_b) = tokio::io::duplex(1024);
        let relay = tokio::spawn(both(a, b, Duration::from_secs(30)));
        far_a.write_all(b"question").await.unwrap();
        far_a.shutdown().await.unwrap();
        let mut asked = Vec::new();
        far_b.read_to_end(&mut asked).await.unwrap();
        assert_eq!(asked, b"question", "the end was passed on");
        far_b.write_all(b"answer").await.unwrap();
        far_b.shutdown().await.unwrap();
        let mut answer = Vec::new();
        far_a.read_to_end(&mut answer).await.unwrap();
        assert_eq!(answer, b"answer");
        assert_eq!(relay.await.unwrap(), Moved { a_to_b: 8, b_to_a: 6 });
    }

    #[tokio::test]
    async fn a_relay_with_one_side_gone_and_a_stuck_write_still_ends() {
        // 另一頭一直有資料要送給已經不在的那一頭。/ The other side keeps having data for the side that is gone.
        let feed = || {
            let (b, mut far_b) = tokio::io::duplex(64 * 1024);
            tokio::spawn(async move {
                let _ = far_b.write_all(&[7u8; 4096]).await;
                // 一直開著：這一頭自己不會結束。/ Stays open: this side never ends by itself.
                tokio::time::sleep(Duration::from_secs(60)).await;
            });
            b
        };
        // 以前的做法：永遠不回傳。/ What was there before: it never returns.
        let (mut gone, mut b) = (Gone, feed());
        let old = tokio::time::timeout(Duration::from_millis(600), tokio::io::copy_bidirectional(&mut gone, &mut b)).await;
        assert!(old.is_err(), "copy_bidirectional was expected to hang here; if it no longer does, this module can go");
        // 現在：一頭結束、安靜超過期限就結束。/ Now: one side ended and the silence passed the limit, so it ends.
        let started = Instant::now();
        let moved = tokio::time::timeout(Duration::from_secs(5), both(Gone, feed(), Duration::from_millis(300))).await.expect("the relay stayed although one side was gone");
        assert_eq!(moved, Moved::default(), "nothing could be delivered");
        assert!(started.elapsed() >= Duration::from_millis(300), "it waited the limit out first");
    }

    #[tokio::test]
    async fn a_connection_open_both_ways_is_never_cut_for_being_quiet() {
        let (a, mut far_a) = tokio::io::duplex(1024);
        let (b, mut far_b) = tokio::io::duplex(1024);
        let relay = tokio::spawn(both(a, b, Duration::from_millis(100)));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!relay.is_finished(), "silence alone ends nothing while both sides are open");
        far_a.write_all(b"still here").await.unwrap();
        let mut got = [0u8; 10];
        far_b.read_exact(&mut got).await.unwrap();
        drop(far_a);
        drop(far_b);
        relay.await.unwrap();
    }

    #[tokio::test]
    async fn a_write_that_moves_nothing_gives_up() {
        let stuck = write_all_moving(&mut Gone, &[1u8; 100], Duration::from_millis(100)).await;
        assert_eq!(stuck.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        let (mut near, mut far) = tokio::io::duplex(1 << 20);
        write_all_moving(&mut near, &[2u8; 100_000], Duration::from_secs(5)).await.unwrap();
        let mut got = vec![0u8; 100_000];
        far.read_exact(&mut got).await.unwrap();
        assert!(got.iter().all(|b| *b == 2));
    }
}
