//! guacd ↔ 裝置之間的橋。guacd 只會主動連 TCP，所以每個 session 在後端開一個**一次性**的 listener
//! （compose 內網、隨機埠），guacd 連進來的那一條就接到裝置 sshd 的 direct-tcpip 通道：目標是裝置自己的
//! `127.0.0.1:<port>`，或裝置區網裡的另一台。只收 guacd 那個位址來的連線，接到一條後 listener 就關掉。
//! Bridge between guacd (which can only dial TCP) and the device: a one-shot rendezvous listener per session,
//! whose single accepted connection is piped into a direct-tcpip channel opened on the device's sshd.

use crate::util::TimeMath;
use crate::util::Locked;
use std::net::IpAddr;
use std::time::Duration;

use russh::client::Msg;
use russh::ChannelStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::vnc;
use crate::ssh::pool::Lease;

/// 等 guacd 回連的 listener。/ The listener guacd connects back to.
pub struct Rendezvous {
    listener: TcpListener,
    pub port: u16,
}

impl Rendezvous {
    pub async fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    /// 接 guacd 的那一條（來源要在 `expected` 裡；空清單 = 不檢查）。逾時回 Err；回傳後 listener 關閉。
    /// Accept guacd's connection (peer must be in `expected`; empty = unchecked). The listener closes on return.
    pub async fn accept(self, expected: &[IpAddr], timeout: Duration) -> std::io::Result<TcpStream> {
        let deadline = tokio::time::Instant::now().plus(timeout);
        loop {
            let (stream, peer) = tokio::time::timeout_at(deadline, self.listener.accept())
                .await
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "guacd did not connect back in time"))??;
            if expected.is_empty() || expected.iter().any(|ip| canonical(*ip) == canonical(peer.ip())) {
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            tracing::warn!(%peer, "desktop: refused a connection to the rendezvous port from an unexpected peer");
        }
    }
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

/// guacd 位址解析成 IP（給 rendezvous 驗證來源）。解析不到就回空（不檢查）並記 log。
/// Resolve guacd's address for the peer check; unresolvable = unchecked (logged).
pub async fn resolve(addr: &str) -> Vec<IpAddr> {
    match tokio::net::lookup_host(addr).await {
        Ok(it) => it.map(|s| s.ip()).collect(),
        Err(e) => {
            tracing::warn!(addr, error = %e, "desktop: cannot resolve the guacd address; rendezvous peer check disabled");
            Vec::new()
        }
    }
}

/// 把 guacd 那條 TCP 跟裝置通道對接到任一端關閉為止。lease 跟著活（= 池裡那條連線的一個額度）。
/// Pipe guacd's TCP connection and the device channel until either side closes; the lease lives as long.
pub fn spawn_bridge(tcp: TcpStream, channel: ChannelStream<Msg>, lease: Lease) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _lease = lease;
        let mut tcp = tcp;
        let mut channel = channel;
        match tokio::io::copy_bidirectional(&mut tcp, &mut channel).await {
            Ok((to_device, to_guacd)) => tracing::debug!(to_device, to_guacd, "desktop: bridge closed"),
            Err(e) => tracing::debug!(error = %e, "desktop: bridge ended with an error"),
        }
    })
}

/// VNC 版的橋：先走安全握手（[`vnc::negotiate`]，guacd 做不了的 VeNCrypt 由後端做），結果從 `report` 回報，再對接。
/// 失敗時 guacd 那條多留一下才關：讓中繼先把真正的原因送到瀏覽器，免得被 guacd 自己那句籠統的錯誤搶先。
/// The VNC bridge: the security handshake first (Telepy does the VeNCrypt guacd cannot), its result on `report`, then
/// the pipe. After a failure guacd's socket is held a moment so the relay's reason reaches the browser before guacd's.
pub fn spawn_vnc_bridge(tcp: TcpStream, channel: ChannelStream<Msg>, lease: Lease, login: String, password: String, report: tokio::sync::oneshot::Sender<Result<vnc::Outcome, vnc::VncError>>, ending: EndingSlot) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _lease = lease;
        let mut tcp = tcp;
        let negotiated = tokio::time::timeout(vnc::TIMEOUT, vnc::negotiate(&mut tcp, channel, &login, &password)).await.unwrap_or(Err(vnc::VncError::Timeout));
        drop(password);
        match negotiated {
            Ok((mut server, outcome)) => {
                let _ = report.send(Ok(outcome));
                let end = pipe(&mut tcp, &mut server).await;
                tracing::debug!(ending = %end, "desktop: bridge closed");
                *ending.locked() = Some(end.to_string());
            }
            Err(e) => {
                tracing::debug!(error = %e, "desktop: VNC handshake failed");
                let _ = report.send(Err(e));
                tokio::time::sleep(VNC_FAILURE_LINGER).await;
            }
        }
    })
}

/// 橋是怎麼結束的（給 `desktop_close` 看）。/ How the bridge ended, for `desktop_close`.
pub type EndingSlot = std::sync::Arc<std::sync::Mutex<Option<String>>>;

/// 對接結束的原因：哪一端先關、各方向過了多少。guacd 只會說「處理 VNC 伺服器的訊息時出錯」，分不出是伺服器關了連線、
/// 通道斷了，還是它自己看不懂 —— 這裡分得出前兩種。
/// Why the pipe ended: which side closed first and how much went each way. guacd only says "Error handling message
/// from VNC server", which cannot tell a server that closed from a broken channel from data it did not understand.
#[derive(Debug, PartialEq, Eq)]
pub struct Ending {
    pub by: EndedBy,
    pub error: Option<String>,
    pub to_server: u64,
    pub to_guacd: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedBy {
    Server,
    Guacd,
}

impl std::fmt::Display for Ending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let who = match (self.by, &self.error) {
            (EndedBy::Server, None) => "the VNC server closed the connection".to_string(),
            (EndedBy::Server, Some(e)) => format!("the connection to the VNC server broke ({e})"),
            (EndedBy::Guacd, None) => "the desktop engine closed the connection".to_string(),
            (EndedBy::Guacd, Some(e)) => format!("the connection to the desktop engine broke ({e})"),
        };
        write!(f, "{who} after {} from it and {} to it", super::stats::fmt_bytes(self.to_guacd), super::stats::fmt_bytes(self.to_server))
    }
}

/// guacd ⇄ 伺服器雙向對接，到任一端關閉或出錯為止，並記下是哪一端。/ Pipes both ways until either side closes or fails, and says which.
pub async fn pipe<G: vnc::Stream, S: vnc::Stream + ?Sized>(guacd: &mut G, server: &mut S) -> Ending {
    use std::sync::atomic::{AtomicU64, Ordering};
    let (mut guacd_rx, mut guacd_tx) = tokio::io::split(guacd);
    let (mut server_rx, mut server_tx) = tokio::io::split(server);
    let (to_server, to_guacd) = (AtomicU64::new(0), AtomicU64::new(0));
    // 兩個方向各自跑（一邊卡在寫入時另一邊照樣讀），先結束的那個說明原因。
    // Each direction runs on its own (a blocked write on one never stops the other's reads); the first to end gives the reason.
    let up = async {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match guacd_rx.read(&mut buf).await {
                Ok(0) => return (EndedBy::Guacd, None),
                Err(e) => return (EndedBy::Guacd, Some(e.to_string())),
                Ok(n) => {
                    if let Err(e) = async { server_tx.write_all(buf.get(..n).unwrap_or_default()).await?; server_tx.flush().await }.await {
                        return (EndedBy::Server, Some(e.to_string()));
                    }
                    to_server.fetch_add(n as u64, Ordering::Relaxed);
                }
            }
        }
    };
    let down = async {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match server_rx.read(&mut buf).await {
                Ok(0) => return (EndedBy::Server, None),
                // TLS 那一端沒送 close_notify 就關了 TCP：就是「關了」。/ TCP closed without a TLS close_notify: simply closed.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return (EndedBy::Server, None),
                Err(e) => return (EndedBy::Server, Some(e.to_string())),
                Ok(n) => {
                    if let Err(e) = guacd_tx.write_all(buf.get(..n).unwrap_or_default()).await {
                        return (EndedBy::Guacd, Some(e.to_string()));
                    }
                    to_guacd.fetch_add(n as u64, Ordering::Relaxed);
                }
            }
        }
    };
    let (by, error) = tokio::select! {
        r = up => r,
        r = down => r,
    };
    Ending { by, error, to_server: to_server.load(Ordering::Relaxed), to_guacd: to_guacd.load(Ordering::Relaxed) }
}

/// 握手失敗後 guacd 那條連線再留多久。/ How long guacd's socket stays open after a failed handshake.
const VNC_FAILURE_LINGER: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn mapped_ipv4_matches_ipv4() {
        let v4 = IpAddr::V4(Ipv4Addr::new(172, 18, 0, 5));
        let mapped = IpAddr::V6(Ipv4Addr::new(172, 18, 0, 5).to_ipv6_mapped());
        assert_eq!(canonical(v4), canonical(mapped));
        assert_ne!(canonical(v4), canonical(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    }

    #[tokio::test]
    async fn rendezvous_refuses_unexpected_peers_and_times_out() {
        let r = Rendezvous::bind().await.unwrap();
        let port = r.port;
        // 來源 127.0.0.1，但只允許 10.0.0.9 → 拒收，然後逾時。/ Loopback peer, only 10.0.0.9 allowed: refused, then timeout.
        let _intruder = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let err = r.accept(&[IpAddr::V4(Ipv4Addr::new(10, 0, 0, 9))], Duration::from_millis(300)).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn the_pipe_says_which_side_closed() {
        // 伺服器送 5 bytes 後關：算在伺服器頭上。/ The server sends five bytes and closes: the server ended it.
        let (mut guacd, mut guacd_far) = tokio::io::duplex(64);
        let (mut server, mut server_far) = tokio::io::duplex(64);
        tokio::spawn(async move {
            server_far.write_all(b"hello").await.unwrap();
            let mut hi = [0u8; 2];
            server_far.read_exact(&mut hi).await.unwrap();
        });
        let reader = tokio::spawn(async move {
            guacd_far.write_all(b"hi").await.unwrap();
            let mut got = Vec::new();
            guacd_far.read_to_end(&mut got).await.unwrap();
            got
        });
        let end = pipe(&mut guacd, &mut server).await;
        assert_eq!(end.by, EndedBy::Server);
        assert_eq!(end.to_guacd, 5);
        assert!(end.to_string().starts_with("the VNC server closed the connection after 5 B from it"), "{end}");
        drop(guacd);
        assert_eq!(reader.await.unwrap(), b"hello", "guacd got everything, then the end");

        // guacd 先關。/ guacd closes first.
        let (mut guacd, guacd_far) = tokio::io::duplex(64);
        let (mut server, _server_far) = tokio::io::duplex(64);
        drop(guacd_far);
        let end = pipe(&mut guacd, &mut server).await;
        assert_eq!((end.by, end.to_guacd, end.to_server), (EndedBy::Guacd, 0, 0));
    }

    #[tokio::test]
    async fn rendezvous_accepts_the_expected_peer() {
        let r = Rendezvous::bind().await.unwrap();
        let port = r.port;
        let client = tokio::spawn(async move { TcpStream::connect(("127.0.0.1", port)).await.unwrap() });
        let accepted = r.accept(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], Duration::from_secs(2)).await.unwrap();
        let client = client.await.unwrap();
        assert_eq!(accepted.peer_addr().unwrap().port(), client.local_addr().unwrap().port());
    }
}
