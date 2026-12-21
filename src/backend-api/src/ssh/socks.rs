//! 行程內的 SOCKS5 代理（遠端瀏覽器用），取代 `ssh -D` 子程序：每個 CONNECT 是連線池那條裝置連線上的一條
//! direct-tcpip channel（由裝置的 sshd 連出去，與 `ssh -D` 完全相同的機制）。只做 CONNECT、不做認證
//! （Chromium 的 SOCKS 不支援帳密）。所以它只聽在通往瀏覽器容器的那個介面上（[`listen_for`]；後端同時接著別的
//! 網路，例如 guacd 那個），而且只收瀏覽器容器的位址來的連線，其他來源一接上就關掉、不讀任何位元組。
//! 目標是名稱時先經 `ssh::resolve`（macOS 的 sshd-session 對名稱的 direct-tcpip 會 crash、整條連線斷掉）。
//! In-process SOCKS5 (CONNECT only, no auth) over direct-tcpip channels on the shared device connection. With no
//! credentials to check (Chromium's SOCKS has none), it listens only on the interface that leads to the browser
//! container ([`listen_for`]) and accepts connections only from that container's address; anything else is closed at
//! once, unread.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use anyhow::{bail, Context};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::pool::Lease;
use super::resolve::Resolver;
use crate::state::AppState;

/// 一個開著的代理。drop 即停止接新連線，**已經在傳的連線也一起結束**（它們是接連線那個工作底下的工作）：遠端瀏覽器的
/// session 停了，它的連線沒有理由留著——以前它們各自拿著一份 lease 繼續跑，要等瀏覽器那頭的 socket 自己關。
/// An open proxy. Dropping it stops accepting **and ends the connections already relaying** (they are tasks of the
/// accepting task): once the remote browser's session has stopped nothing should keep its connections — they used to
/// run on, each holding a lease, until the browser's own sockets closed.
pub struct SocksProxy {
    pub port: u16,
    lease: Arc<Lease>,
    accept: JoinHandle<()>,
}

impl Drop for SocksProxy {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

/// 代理聽在哪、收誰的連線。/ Where a proxy listens and whose connections it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listen {
    /// 聽在這個位址（通往瀏覽器容器的那個介面）。/ The address to listen on (the interface towards the browser container).
    pub bind: IpAddr,
    /// 只收這些來源。/ The only sources accepted.
    pub allow: Vec<IpAddr>,
}

/// 瀏覽器容器（`KASM_BROWSER_HOST`）解析出來的位址 = 允許的來源；聽的位址 = 系統連向它時會用的本機位址（問路由表：
/// 對它 `connect` 一個 UDP socket 再看 `local_addr`，不送任何封包），本機測試時兩者都是 127.0.0.1。解析不到就是錯誤：
/// 不能退回「全部都收」。/ The browser container's addresses are the allowed sources, and the listening address is the
/// local address the system would use to reach it (a route lookup: `connect` a UDP socket and read `local_addr`; no
/// packet is sent) — both 127.0.0.1 on a developer machine. A name that does not resolve is an error, never "accept all".
pub async fn listen_for(browser_host: &str) -> anyhow::Result<Listen> {
    let mut allow: Vec<IpAddr> = tokio::net::lookup_host((browser_host, 0)).await.with_context(|| format!("cannot resolve the browser container ({browser_host})"))?.map(|a| canonical(a.ip())).collect();
    allow.sort();
    allow.dedup();
    let Some(first) = allow.first().copied() else { bail!("the browser container ({browser_host}) has no address") };
    let probe = tokio::net::UdpSocket::bind(if first.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await.context("route lookup socket")?;
    probe.connect((first, 9)).await.with_context(|| format!("no route to the browser container ({first})"))?;
    Ok(Listen { bind: probe.local_addr()?.ip(), allow })
}

/// `::ffff:a.b.c.d` 當成 IPv4 看。/ An IPv4-mapped address counts as its IPv4 form.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

/// 純函式：這個來源收不收。/ Pure: whether a source is accepted.
pub fn source_allowed(allow: &[IpAddr], peer: IpAddr) -> bool {
    allow.contains(&canonical(peer))
}

impl SocksProxy {
    /// 照 `listen` 開始聽（port 由系統挑）。`lease` 是傳輸 lease（direct-tcpip 不占 session 額度）。
    /// Start listening as `listen` says (the system picks the port); `lease` is a transport lease (direct-tcpip takes no session slot).
    pub async fn start(state: AppState, lease: Lease, listen: &Listen) -> anyhow::Result<Self> {
        let listener = TcpListener::bind((listen.bind, 0)).await.with_context(|| format!("bind {}", listen.bind))?;
        let port = listener.local_addr()?.port();
        let allow = listen.allow.clone();
        let lease = Arc::new(lease);
        let resolver = Arc::new(Resolver::default());
        let for_task = lease.clone();
        let accept = tokio::spawn(async move {
            // 這個集合跟著這個工作走：工作被中止，裡面的連線全部中止。/ The set lives with this task: aborting the task aborts every connection in it.
            let mut conns = tokio::task::JoinSet::new();
            loop {
                let accepted = tokio::select! {
                    accepted = listener.accept() => accepted,
                    // 結束了的收掉，不然集合只會長大。/ Reap the finished ones, or the set only grows.
                    Some(_) = conns.join_next(), if !conns.is_empty() => continue,
                };
                // 接不了（多半是開不出更多檔案）：等一下再試。不能就此結束：這個工作一結束，正在傳的連線會跟著被中止。
                // An accept that failed (mostly: no more files): try again shortly. Ending here is not an option: when this task ends, the connections relaying end with it.
                let Ok((client, peer)) = accepted else {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    continue;
                };
                // 不是瀏覽器容器來的：直接關掉，什麼都不讀（誰都能來敲，所以只記 debug）。
                // Not from the browser container: closed unread (anyone can knock, so debug level only).
                if !source_allowed(&allow, peer.ip()) {
                    tracing::debug!(%peer, "socks: connection from a source that is not the browser container, closed");
                    continue;
                }
                let (state, lease, resolver) = (state.clone(), for_task.clone(), resolver.clone());
                conns.spawn(async move {
                    if let Err(e) = serve(&state, lease, resolver, client, peer).await {
                        tracing::debug!(error = %e, "socks: connection ended with error");
                    }
                });
            }
        });
        Ok(Self { port, lease, accept })
    }

    /// 底下的裝置連線還開著、也還在接連線。/ The device connection underneath is open and we still accept.
    pub fn alive(&self) -> bool {
        !self.lease.device().is_closed() && !self.accept.is_finished()
    }
}

/// SOCKS5 握手 → CONNECT → direct-tcpip → 雙向複製。/ Handshake, CONNECT, then relay.
async fn serve(state: &AppState, lease: Arc<Lease>, resolver: Arc<Resolver>, mut client: TcpStream, peer: SocketAddr) -> anyhow::Result<()> {
    let _ = client.set_nodelay(true);
    // 方法協商：只接受 0x00（無認證）。/ Method selection: only "no authentication".
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    if head[0] != 5 {
        bail!("not SOCKS5");
    }
    let mut methods = vec![0u8; head[1] as usize];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        client.write_all(&[5, 0xff]).await?;
        bail!("client offers no acceptable auth method");
    }
    client.write_all(&[5, 0]).await?;

    // 請求：VER CMD RSV ATYP DST.ADDR DST.PORT。/ The request.
    let mut req = [0u8; 4];
    client.read_exact(&mut req).await?;
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            client.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut l = [0u8; 1];
            client.read_exact(&mut l).await?;
            let mut n = vec![0u8; l[0] as usize];
            client.read_exact(&mut n).await?;
            String::from_utf8_lossy(&n).into_owned()
        }
        4 => {
            let mut a = [0u8; 16];
            client.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => {
            reply(&mut client, 8).await?;
            bail!("address type not supported");
        }
    };
    let mut p = [0u8; 2];
    client.read_exact(&mut p).await?;
    let port = u16::from_be_bytes(p);
    if req[1] != 1 {
        reply(&mut client, 7).await?;
        bail!("command {} not supported", req[1]);
    }

    // 由裝置的 sshd 連出去（名稱視裝置 OS 先解析）。/ The device's sshd connects out (names resolved per OS first).
    let target = match resolver.target(state, &lease, &host).await {
        Ok(t) => t,
        Err(e) => {
            reply(&mut client, 4).await?; // host unreachable
            bail!("resolve {host}: {e:#}");
        }
    };
    let channel = match lease.direct_tcpip(target.as_str(), u32::from(port), peer.ip().to_string(), u32::from(peer.port())).await {
        Ok(c) => c,
        Err(e @ crate::ssh::open::OpenError::Unanswered(_)) => {
            reply(&mut client, 6).await?; // TTL expired: the closest SOCKS5 word for "no answer in time"
            bail!("direct-tcpip to {host}:{port}: {e}");
        }
        Err(e) => {
            reply(&mut client, 5).await?; // connection refused
            bail!("direct-tcpip to {host}:{port}: {e}");
        }
    };
    reply(&mut client, 0).await?;
    crate::relay::both(client, channel.into_stream(), state.config.relay_half_closed).await;
    Ok(())
}

/// 回覆：VER REP RSV ATYP(IPv4) BND.ADDR BND.PORT（綁定位址填 0）。/ Reply with a zero bind address.
async fn reply(client: &mut TcpStream, code: u8) -> std::io::Result<()> {
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_sources_are_accepted() {
        let allow = vec!["172.20.0.5".parse().unwrap()];
        assert!(source_allowed(&allow, "172.20.0.5".parse().unwrap()));
        assert!(source_allowed(&allow, "::ffff:172.20.0.5".parse().unwrap()), "the IPv4-mapped form is the same host");
        assert!(!source_allowed(&allow, "172.20.0.6".parse().unwrap()));
        assert!(!source_allowed(&allow, "127.0.0.1".parse().unwrap()));
        assert!(!source_allowed(&[], "172.20.0.5".parse().unwrap()), "an empty list accepts nobody");
    }

    #[tokio::test]
    async fn a_local_browser_container_means_loopback_only() {
        let l = listen_for("127.0.0.1").await.unwrap();
        assert_eq!(l, Listen { bind: "127.0.0.1".parse().unwrap(), allow: vec!["127.0.0.1".parse().unwrap()] });
    }

    #[tokio::test]
    async fn a_browser_container_that_does_not_resolve_is_an_error() {
        assert!(listen_for("no-such-host.invalid").await.is_err(), "never falls back to accepting everyone");
    }
}
