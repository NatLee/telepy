//! SSH over WebSocket：`GET /ws/gateway/` 載的是和 24242 一模一樣的 SSH session（同一組 host key、同樣的金鑰驗證、
//! 同樣的 forward 規則），只是換一條線 —— 給只放行網頁 port 的網路（公司內網、飯店、4G 路由器）用。
//! 沒有 auth 第一則訊息：認證在裡面的 SSH 做。來源 IP 取自 `ClientMeta`（X-Forwarded-For，信任的代理層數見
//! `TRUSTED_PROXY_HOPS`），事件 / endpoint 的 port 是 0（代理後面看不到）。二進位 frame ↔ bytes 的轉接在 [`WsStream`]。
//! SSH over WebSocket: the same SSH session port 24242 carries, on a WebSocket, for networks that only allow the
//! web port out. No auth frame — SSH authenticates inside. The client IP comes from the forwarded headers.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket};
use futures::{Sink, SinkExt, Stream};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::client_ip::ClientMeta;
use crate::gateway::{self, Transport};
use crate::state::AppState;

/// 最前面那個代理說的協定：https（Traefik 對 WebSocket 會寫成 wss）= 裝置那頭有 TLS。只影響標籤（WSS / WS），
/// 所以客戶端自己帶的值也無妨。
/// The protocol the outermost proxy reports: https (Traefik writes wss for WebSockets) = TLS on the device's side.
/// It only labels the connection (WSS / WS), so a client-supplied value does no harm.
pub fn forwarded_tls(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "https" | "wss"))
        .unwrap_or(false)
}

pub async fn handle(state: AppState, mut socket: WebSocket, meta: ClientMeta, tls: bool) {
    let ip = meta.ip.as_deref().and_then(|s| s.parse::<IpAddr>().ok()).unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    let peer = SocketAddr::new(ip, 0);
    if state.gateway.at_capacity() {
        tracing::warn!(%peer, "gateway: connection limit reached; dropping websocket");
        let _ = socket.close().await;
        return;
    }
    gateway::serve(state.gateway.clone(), WsStream::new(socket), peer, Transport::WebSocket { tls }).await;
}

/// 客戶端要求、伺服器同意「只關一半」時，回應裡的標頭（`/ws/proxy/?…&halfclose=1`）。
/// The response header saying the server agreed to half-closes, when the client asked (`/ws/proxy/?…&halfclose=1`).
pub const HALF_CLOSE_HEADER: &str = "x-telepy-half-close";

/// 把 WebSocket 當成位元組串流：收到的二進位（或文字）frame 是讀入的資料，寫出的資料一律是二進位 frame。
/// Ping / Pong 由 axum 處理，Close = EOF。
///
/// 兩個只給 `/ws/proxy/` 用的選項（[`WsStream::for_proxy`]）：
/// - **只關一半**：WebSocket 本身沒有半關閉，Close 一送出，另一個方向也不能再送。雙方講好之後，**空的二進位
///   frame = 「我這一頭講完了」**，連線照樣開著，另一個方向還能送——送完資料、關掉送出端再等回覆的程式才收得到回覆。
///   真的 Close 留到兩頭都講完（第二次 `shutdown`）。
/// - **存活偵測**：每隔一段時間送一個 Ping，太久什麼都沒收到就回 `TimedOut`。筆電睡著、換網路時不會有人送
///   Close，沒有這個的話，那條連線（與它佔的名額）就一直留著。**讀寫兩半要在同一個工作裡輪詢**（`relay::both`
///   就是）：Ping 是在讀的那一半裡送的。
///
/// A WebSocket as a byte stream: frames in, binary frames out, Close = EOF. Ping / Pong are axum's.
///
/// Two options for `/ws/proxy/` only ([`WsStream::for_proxy`]):
/// - **Half-close**: a WebSocket has none; once a Close is sent the other direction may send no more. When both
///   sides agreed, **an empty binary frame = "my side has finished"**, the socket stays open and the other
///   direction goes on — which is what lets a program that sends, shuts down its sending side and then waits get
///   its answer. The real Close waits until both sides finished (the second `shutdown`).
/// - **Keepalive**: a Ping every so often, and `TimedOut` when nothing at all arrived for too long. A laptop that
///   falls asleep or changes network sends no Close, and without this the connection (and the slot it holds) stays.
///   **Both halves must be polled by one task** (`relay::both` does): the Ping is sent from the reading half.
pub struct WsStream {
    ws: WebSocket,
    pending: Bytes,
    eof: bool,
    half_close: bool,
    /// 我們這一頭的「講完了」送出去了。/ Our own "finished" was sent.
    sent_end: bool,
    /// 記號排進去了、還在送（這一次 `shutdown` 到送完為止，不關連線）。/ The mark is queued and going out (this `shutdown` lasts until it is out and closes nothing).
    sending_mark: bool,
    keep: Option<Keepalive>,
}

struct Keepalive {
    tick: tokio::time::Interval,
    timeout: std::time::Duration,
    seen: std::time::Instant,
    /// 該送一個 Ping 了（送得出去時才送）。/ A Ping is due (sent once the sink takes it).
    ping_due: bool,
    /// 排進去的 Ping 還沒送出。/ A queued Ping is not out yet.
    flush_due: bool,
}

impl WsStream {
    pub fn new(ws: WebSocket) -> Self {
        Self { ws, pending: Bytes::new(), eof: false, half_close: false, sent_end: false, sending_mark: false, keep: None }
    }

    /// 給 `/ws/proxy/`：`half_close` = 客戶端要求了、我們同意；每 `interval` 一個 Ping，`timeout` 沒收到任何東西就算對方不在了。
    /// For `/ws/proxy/`: `half_close` = the client asked and we agreed; a Ping every `interval`, and nothing received for `timeout` = the other side is gone.
    pub fn for_proxy(ws: WebSocket, half_close: bool, interval: std::time::Duration, timeout: std::time::Duration) -> Self {
        let mut tick = tokio::time::interval(interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.reset();
        Self { ws, pending: Bytes::new(), eof: false, half_close, sent_end: false, sending_mark: false, keep: Some(Keepalive { tick, timeout, seen: std::time::Instant::now(), ping_due: false, flush_due: false }) }
    }

    /// 存活偵測的那一步；`Err` = 太久沒收到任何東西。/ The keepalive's step; `Err` = nothing arrived for too long.
    fn poll_keepalive(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        let Some(keep) = self.keep.as_mut() else { return Ok(()) };
        while keep.tick.poll_tick(cx).is_ready() {
            if keep.seen.elapsed() >= keep.timeout {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "nothing from the client for too long"));
            }
            keep.ping_due = true;
        }
        if keep.ping_due {
            // 送不出去（正在送別的）就下一輪再說：有資料在流的時候不差這一個。/ When the sink is busy the next round will do: with data flowing this one is not missed.
            if let Poll::Ready(Ok(())) = Pin::new(&mut self.ws).poll_ready(cx) {
                if Pin::new(&mut self.ws).start_send(Message::Ping(Bytes::new())).is_ok() {
                    keep.flush_due = true;
                }
                keep.ping_due = false;
            }
        }
        if keep.flush_due && Pin::new(&mut self.ws).poll_flush(cx).is_ready() {
            keep.flush_due = false;
        }
        Ok(())
    }
}

fn io_err(e: axum::Error) -> io::Error {
    io::Error::other(e)
}

impl AsyncRead for WsStream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if !this.pending.is_empty() {
                let n = out.remaining().min(this.pending.len());
                out.put_slice(&this.pending.split_to(n));
                return Poll::Ready(Ok(()));
            }
            if this.eof {
                return Poll::Ready(Ok(()));
            }
            this.poll_keepalive(cx)?;
            let got = ready!(Pin::new(&mut this.ws).poll_next(cx));
            if let (Some(keep), Some(Ok(_))) = (this.keep.as_mut(), &got) {
                keep.seen = std::time::Instant::now();
            }
            match got {
                None | Some(Ok(Message::Close(_))) => {
                    this.eof = true;
                    return Poll::Ready(Ok(()));
                }
                Some(Err(e)) => return Poll::Ready(Err(io_err(e))),
                // 講好的記號：對方這一頭講完了，連線還開著。/ The agreed mark: the other side has finished, the socket stays open.
                Some(Ok(Message::Binary(b))) if b.is_empty() && this.half_close => {
                    this.eof = true;
                    return Poll::Ready(Ok(()));
                }
                Some(Ok(Message::Binary(b))) => this.pending = b,
                Some(Ok(Message::Text(t))) => this.pending = Bytes::copy_from_slice(t.as_bytes()),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            }
        }
    }
}

impl AsyncWrite for WsStream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // 空的寫入不能變成空的 frame：那是「講完了」的記號。/ An empty write must not become an empty frame: that is the "finished" mark.
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        ready!(Pin::new(&mut this.ws).poll_ready(cx)).map_err(io_err)?;
        Pin::new(&mut this.ws).start_send(Message::Binary(Bytes::copy_from_slice(data))).map_err(io_err)?;
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().ws).poll_flush(cx).map_err(io_err)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // 只關一半：第一次送記號（連線照樣開著），第二次才是真的 Close。/ Half-close: the first time sends the mark (the socket stays open), the second is the real Close.
        if this.half_close && !this.sent_end {
            ready!(Pin::new(&mut this.ws).poll_ready(cx)).map_err(io_err)?;
            Pin::new(&mut this.ws).start_send(Message::Binary(Bytes::new())).map_err(io_err)?;
            this.sent_end = true;
            // 對方還沒講完：這一次只送記號。對方也講完了的話，接下去就是真的 Close。
            // The other side has not finished: this time only the mark goes out. When it has, the real Close follows right away.
            this.sending_mark = !this.eof;
        }
        if this.sending_mark {
            let flushed = ready!(Pin::new(&mut this.ws).poll_flush(cx)).map_err(io_err);
            this.sending_mark = false;
            return Poll::Ready(flushed);
        }
        Pin::new(&mut this.ws).poll_close(cx).map_err(io_err)
    }
}

#[cfg(test)]
mod tests {
    use super::forwarded_tls;
    use axum::http::HeaderMap;

    fn with(v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-proto", v.parse().unwrap());
        h
    }

    #[test]
    fn the_outermost_proxys_protocol_decides() {
        assert!(forwarded_tls(&with("https")));
        assert!(forwarded_tls(&with("wss")));
        assert!(forwarded_tls(&with("HTTPS, http")));
        assert!(!forwarded_tls(&with("http, https")));
        assert!(!forwarded_tls(&with("ws")));
        assert!(!forwarded_tls(&HeaderMap::new()));
    }
}
