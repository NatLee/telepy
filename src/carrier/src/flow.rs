//! 一條 TCP 連線，走在 `telepy vpn --carrier` 那條 SSH 連線的 frame 裡（[`crate::agent`]）：一頭是本機的位元組串流
//! （裝置上 = 連到目的地的 socket；`telepy vpn` 那邊 = 引擎轉送的那一頭），另一頭是 `TcpData` / `TcpEof` /
//! `TcpWindow` / `Close` 這幾種 frame。兩端跑的是同一個 [`run`]。
//!
//! 所有連線共用同一條 SSH 連線，所以每條要有自己的額度（跟 SSH 的 channel window 一樣）：對方說可以再收多少
//! （`TcpWindow`），這邊才送多少；一條連線的收方不讀，只會停住那一條，不會把整條線塞住。
//!
//! 結束：兩個方向都講完（各送一個 `TcpEof`）是正常結束；任一頭出錯或被要求放掉就送 `Close`，對方馬上把它那一頭
//! 關掉——連線什麼時候結束完全由我們決定，不像 `ssh -D` 要等兩邊都結束才放。
//!
//! One TCP connection carried in frames inside the SSH session of `telepy vpn --carrier` ([`crate::agent`]): one end
//! is a local byte stream (on the device, the socket to the destination; in `telepy vpn`, the end the engine relays
//! to), the other is the `TcpData` / `TcpEof` / `TcpWindow` / `Close` frames. Both ends run the same [`run`].
//!
//! Every connection shares the one SSH session, so each has a credit of its own (like an SSH channel window): this
//! side sends only as much as the other said it can take (`TcpWindow`). A receiver that stops reading holds up its
//! own connection only, never the whole line.
//!
//! The end: both directions finished (a `TcpEof` each) is the normal one; an error on either end, or being told to
//! let go, sends `Close`, and the other end closes its side at once — when a connection ends is ours to decide,
//! unlike `ssh -D`, which frees a connection only once both sides are done.

use std::collections::VecDeque;
use std::future::Future;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::agent::Frame;

/// 一條連線一開始可以送多少、之後對方最多欠著多少沒確認。/ How much a connection may send at the start, and the most the other side ever holds unacknowledged.
pub const WINDOW: u32 = 1 << 20;
/// 一筆 `TcpData` 最多帶多少。/ The most one `TcpData` carries.
pub const CHUNK: usize = 32 * 1024;

/// 對方送來、屬於這條連線的東西。/ What the other end sent for this connection.
#[derive(Debug)]
pub enum FromPeer {
    Data(Vec<u8>),
    /// 對方講完了。/ The other end has finished.
    Eof,
    /// 可以再送這麼多。/ This much more may be sent.
    Window(u32),
    /// 對方把連線放掉了。/ The other end let the connection go.
    Close,
}

/// 一條連線怎麼結束的。/ How a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// 兩個方向都講完了。/ Both directions finished.
    Done,
    /// 對方送了 `Close`。/ The other end sent `Close`.
    Reset,
    /// 本機這一頭讀寫出錯（已經送了 `Close`）。/ The local end failed (a `Close` was sent).
    Failed,
    /// 被要求放掉（已經送了 `Close`）。/ Told to let go (a `Close` was sent).
    Dropped,
    /// 整條線不在了。/ The whole line is gone.
    Gone,
}

/// 在本機串流 `io` 與 frame 之間搬這條連線，到結束為止。`from_peer` = 對方送來的；`to_peer` = 送給對方的 frame
/// （所有連線共用，滿了就等：整條線的背壓）；`let_go` 完成 = 放掉這條連線。
/// Carry this connection between the local stream `io` and the frames until it ends. `from_peer` = what the other
/// end sent; `to_peer` = frames for the other end (shared by every connection; a full queue waits, which is the
/// line's own backpressure); `let_go` resolving = drop this connection.
pub async fn run<S>(io: S, flow: u32, mut from_peer: mpsc::UnboundedReceiver<FromPeer>, to_peer: mpsc::Sender<Frame>, let_go: impl Future<Output = ()>) -> End
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut rd, mut wr) = tokio::io::split(io);
    let mut buf = vec![0u8; CHUNK];
    // 還可以送多少；本機收下了多少還沒告訴對方。/ How much may still be sent; how much was taken locally and not yet told.
    let mut credit: u32 = WINDOW;
    let mut unacked: u32 = 0;
    // 對方送來、還沒寫進本機的資料。/ Data from the other end not yet written locally.
    let mut queue: VecDeque<Vec<u8>> = VecDeque::new();
    let mut written: usize = 0;
    let (mut local_done, mut peer_done, mut local_shut) = (false, false, false);
    tokio::pin!(let_go);
    let close = |to_peer: &mpsc::Sender<Frame>| {
        let to_peer = to_peer.clone();
        async move {
            let _ = to_peer.send(Frame::Close { flow }).await;
        }
    };
    loop {
        if peer_done && queue.is_empty() && !local_shut {
            // 對方講完、它的資料也都寫完了：把結尾傳給本機這一頭。/ The other end finished and all it sent is written: pass the end on locally.
            if wr.shutdown().await.is_err() {
                close(&to_peer).await;
                return End::Failed;
            }
            local_shut = true;
        }
        if local_done && local_shut {
            return End::Done;
        }
        let room = usize::try_from(credit).unwrap_or(usize::MAX).min(CHUNK);
        let front = queue.front().and_then(|d| d.get(written..)).unwrap_or_default();
        tokio::select! {
            _ = &mut let_go => {
                close(&to_peer).await;
                return End::Dropped;
            }
            got = from_peer.recv() => match got {
                Some(FromPeer::Data(d)) => queue.push_back(d),
                Some(FromPeer::Eof) => peer_done = true,
                Some(FromPeer::Window(n)) => credit = credit.saturating_add(n),
                Some(FromPeer::Close) => return End::Reset,
                None => return End::Gone,
            },
            read = async { rd.read(buf.get_mut(..room).unwrap_or_default()).await }, if !local_done && room > 0 => match read {
                Ok(0) => {
                    local_done = true;
                    if to_peer.send(Frame::TcpEof { flow }).await.is_err() {
                        return End::Gone;
                    }
                }
                Ok(n) => {
                    credit = credit.saturating_sub(u32::try_from(n).unwrap_or(u32::MAX));
                    let data = buf.get(..n).unwrap_or_default().to_vec();
                    if to_peer.send(Frame::TcpData { flow, data }).await.is_err() {
                        return End::Gone;
                    }
                }
                Err(_) => {
                    close(&to_peer).await;
                    return End::Failed;
                }
            },
            wrote = wr.write(front), if !front.is_empty() => match wrote {
                Ok(n) if n > 0 => {
                    written = written.saturating_add(n);
                    unacked = unacked.saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
                    if queue.front().is_some_and(|d| written >= d.len()) {
                        queue.pop_front();
                        written = 0;
                    }
                    // 收下的量告訴對方：累積到四分之一個視窗，或手上沒有待寫的了。
                    // Tell the other end what was taken: once a quarter of the window has gathered, or nothing is left to write.
                    if unacked >= WINDOW / 4 || queue.is_empty() {
                        if wr.flush().await.is_err() {
                            close(&to_peer).await;
                            return End::Failed;
                        }
                        if to_peer.send(Frame::TcpWindow { flow, credit: unacked }).await.is_err() {
                            return End::Gone;
                        }
                        unacked = 0;
                    }
                }
                _ => {
                    close(&to_peer).await;
                    return End::Failed;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// 兩端各跑一個 `run`，中間的 frame 直接互相轉交（真的線上是 `agent` 的編碼與分派）。
    /// A `run` on each end with their frames handed straight across (on the real line `agent` encodes and routes them).
    fn pair<A, B>(a: A, b: B) -> (tokio::task::JoinHandle<End>, tokio::task::JoinHandle<End>, tokio::sync::oneshot::Sender<()>)
    where
        A: AsyncRead + AsyncWrite + Unpin + Send + 'static,
        B: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (a_out, a_frames) = mpsc::channel::<Frame>(8);
        let (b_out, b_frames) = mpsc::channel::<Frame>(8);
        let (to_a, a_in) = mpsc::unbounded_channel();
        let (to_b, b_in) = mpsc::unbounded_channel();
        let cross = |mut frames: mpsc::Receiver<Frame>, to: mpsc::UnboundedSender<FromPeer>| {
            tokio::spawn(async move {
                while let Some(f) = frames.recv().await {
                    let m = match f {
                        Frame::TcpData { data, .. } => FromPeer::Data(data),
                        Frame::TcpEof { .. } => FromPeer::Eof,
                        Frame::TcpWindow { credit, .. } => FromPeer::Window(credit),
                        Frame::Close { .. } => FromPeer::Close,
                        other => panic!("unexpected frame {other:?}"),
                    };
                    if to.send(m).is_err() {
                        break;
                    }
                }
                // 真的 agent 要等這條連線自己的 `run` 結束才拿掉它的管道；一頭先結束，不代表另一頭的線斷了。
                // The real agent drops a connection's sender only once that connection's own `run` ends: one end
                // finishing first does not mean the other end's line is gone.
                std::future::pending::<()>().await;
            })
        };
        cross(a_frames, to_b);
        cross(b_frames, to_a);
        let (let_go, gone) = tokio::sync::oneshot::channel::<()>();
        let a = tokio::spawn(run(a, 7, a_in, a_out, async move {
            // 送出端被丟掉不算「放掉」。/ A dropped sender is not "let go".
            if gone.await.is_err() {
                std::future::pending::<()>().await;
            }
        }));
        let b = tokio::spawn(run(b, 7, b_in, b_out, std::future::pending()));
        (a, b, let_go)
    }

    #[tokio::test]
    async fn data_goes_both_ways_and_a_half_close_still_gets_its_answer() {
        let (near, a) = tokio::io::duplex(4096);
        let (far, b) = tokio::io::duplex(4096);
        let (mut near, mut far) = (near, far);
        let (ra, rb, _let_go) = pair(a, b);
        near.write_all(b"question").await.unwrap();
        near.shutdown().await.unwrap();
        let mut asked = Vec::new();
        far.read_to_end(&mut asked).await.unwrap();
        assert_eq!(asked, b"question", "the end was passed on too");
        far.write_all(b"answer").await.unwrap();
        far.shutdown().await.unwrap();
        let mut answer = Vec::new();
        near.read_to_end(&mut answer).await.unwrap();
        assert_eq!(answer, b"answer");
        assert_eq!((ra.await.unwrap(), rb.await.unwrap()), (End::Done, End::Done));
    }

    #[tokio::test]
    async fn more_than_a_window_gets_through_and_a_reader_that_stops_holds_the_sender() {
        let (near, a) = tokio::io::duplex(64 * 1024);
        let (far, b) = tokio::io::duplex(64 * 1024);
        let (mut near, mut far) = (near, far);
        let (_ra, _rb, _let_go) = pair(a, b);
        let total = 3 * WINDOW as usize + 12_345;
        let sender = tokio::spawn(async move {
            let block = vec![0xabu8; 50_000];
            let mut sent = 0;
            while sent < total {
                let n = block.len().min(total - sent);
                near.write_all(&block[..n]).await.unwrap();
                sent += n;
            }
            near
        });
        // 收方先不讀：送方最多送出一個視窗（加上兩頭各一個緩衝），然後停住。
        // The receiver reads nothing at first: the sender gets one window out (plus a buffer on each end), then stops.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!sender.is_finished(), "three windows went out although nobody was reading");
        let mut got = vec![0u8; total];
        tokio::time::timeout(Duration::from_secs(20), far.read_exact(&mut got)).await.expect("the rest never came once the receiver read").unwrap();
        assert!(got.iter().all(|b| *b == 0xab));
        sender.await.unwrap();
    }

    #[tokio::test]
    async fn letting_go_closes_the_other_end_at_once() {
        let (_near, a) = tokio::io::duplex(4096);
        let (mut far, b) = tokio::io::duplex(4096);
        let (ra, rb, let_go) = pair(a, b);
        // 兩頭都開著、誰也沒說話：以前這種連線只能等對方先關。/ Both ends open and silent: such a connection used to wait for the other side to close first.
        let_go.send(()).unwrap();
        assert_eq!(ra.await.unwrap(), End::Dropped);
        assert_eq!(rb.await.unwrap(), End::Reset);
        let mut rest = Vec::new();
        assert!(far.read_to_end(&mut rest).await.is_ok(), "the far end's stream was closed");
    }

    #[tokio::test]
    async fn a_line_that_is_gone_ends_the_connection() {
        let (_near, a) = tokio::io::duplex(4096);
        let (to_peer, frames) = mpsc::channel::<Frame>(8);
        let (from, from_peer) = mpsc::unbounded_channel();
        let r = tokio::spawn(run(a, 1, from_peer, to_peer, std::future::pending()));
        drop(from);
        drop(frames);
        assert_eq!(r.await.unwrap(), End::Gone);
    }
}
