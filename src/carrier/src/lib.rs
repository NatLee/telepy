//! `telepy-carrier`：裝置端 ssh 的 ProxyCommand。把 stdin / stdout 接到 Telepy：先試 SSH 的 port（看到 gateway 的 `SSH-`
//! banner 才算），連不上就把位元組包進 `/ws/gateway/` 的 WebSocket 二進位 frame（只放行網頁 port 的網路）。裡面的 SSH
//! 一模一樣：同一組金鑰、同一個 host key 檢查，沒有多信任任何東西。走網頁 port 成功會記 30 分鐘（暫存目錄的小檔），
//! 之後再先試 SSH 的 port；走網頁 port 的頭 10 分鐘會再試 SSH 的 port，通了就結束連線讓 ssh 重連過去。
//!
//! 這是 `templates/telepy_ws.py` 的 Rust 版：靜態 binary，裝置不需要 python3，也不會碰裝置主人的 Python 環境；
//! 多了 HTTP CONNECT 代理（`HTTPS_PROXY` / `--proxy`，公司內網只能經代理出去時）與內建的根憑證（沒裝 ca-certificates 的
//! 路由器也能驗 TLS）。`telepy` CLI 的 `_carrier` 用同一組函式（它的順序相反：先網頁 port，退回 SSH 的 port 要同意）。
//!
//! `telepy-carrier`: the device's ssh ProxyCommand. stdin / stdout become a connection to Telepy: the SSH port first
//! (counted only once the gateway's `SSH-` banner arrives), else the bytes ride binary WebSocket frames to
//! `/ws/gateway/` (networks that only let the web port out). The SSH inside is unchanged — same keys, same host-key
//! check, nothing extra trusted. A working web port is remembered for 30 minutes, then the SSH port is tried first again;
//! during a web-port connection's first 10 minutes the SSH port is tried again, and once it answers the connection ends
//! so ssh reconnects there.
//!
//! The Rust twin of `templates/telepy_ws.py`: a static binary, so the device needs no python3 and its owner's Python
//! setup is never touched; plus an HTTP CONNECT proxy (`HTTPS_PROXY` / `--proxy`) and built-in root certificates.
//! The `telepy` CLI's `_carrier` shares these functions (with the opposite order: web port first, consent to fall back).

use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context as _, Result};
use base64::Engine;
/// 不會 panic 的輸出（`out!` / `outln!` / `eout!` / `eoutln!`），CLI 也用。/ Output that cannot panic, used by the CLI too.
#[macro_use]
pub mod out;

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

/// `telepy vpn --carrier` 在裝置上的幫手（UDP、ping、查名稱），只活在那條 SSH 連線裡。
/// The device-side helper of `telepy vpn --carrier` (UDP, ping, names), alive only inside that SSH session.
pub mod agent;
/// `telepy vpn --carrier` 的一條 TCP 連線（兩端共用）。/ One TCP connection of `telepy vpn --carrier` (shared by both ends).
pub mod flow;

/// 內建的 SSH client：沒有可用 ssh 的裝置由它自己跑反向隧道（`telepy-carrier tunnel`）。
/// The built-in SSH client: runs the reverse tunnel itself on devices without a usable ssh (`telepy-carrier tunnel`).
#[cfg(feature = "client")]
pub mod tunnel;

/// 版本：發行版由 CI 帶 `TELEPY_VERSION`（Telepy 發行的 tag 去掉 `v`）。/ The version: release builds carry `TELEPY_VERSION`.
pub const VERSION: &str = match option_env!("TELEPY_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
/// 接受 PROXY protocol 的 gateway 會等 5 秒才先說話。/ A gateway that accepts PROXY protocol headers waits 5 s before it speaks.
pub const BANNER_TIMEOUT: Duration = Duration::from_secs(8);
pub const WS_TIMEOUT: Duration = Duration::from_secs(20);
/// 走通的網頁 port 記多久。/ How long a working web port is preferred.
pub const REMEMBER: Duration = Duration::from_secs(1800);
/// 自動模式走了網頁 port 之後，再試 SSH 的 port 前各等多久（約 10 分鐘內試六次）：伺服器重啟那幾秒，SSH 的 port 可能
/// 還沒開、網頁 port 已經通（容器的 port 轉發比容器之間的網路慢），裝置這時連進來就整條連線都留在較慢的網頁 port 上。
/// SSH 的 port 回來了就結束這條連線，讓 ssh 重連到 SSH 的 port（服務會重啟它）。之後就不再試，免得打斷正在用的連線。
/// After automatic mode took the web port, the waits before each new try of the SSH port (six tries within about 10
/// minutes): for a few seconds after a server restart its SSH port may still be closed while the web port already works
/// (container port publishing lags behind the containers' own network), and a device that reconnects then would stay on
/// the slower web port for the whole connection. When the SSH port answers again the connection is ended so ssh
/// reconnects there (the service restarts it). No tries after that, so a connection in use is not cut later.
pub const RETRY_SSH_PORT: [u64; 6] = [10, 20, 40, 80, 160, 320];
/// 蓋掉 [`RETRY_SSH_PORT`]：逗號分隔的秒數，`off` = 不再試（測試用）。/ Overrides [`RETRY_SSH_PORT`]: comma-separated
/// seconds, `off` = never (for tests).
pub const RETRY_SSH_PORT_ENV: &str = "TELEPY_SSH_PORT_RETRY";

// ------------------------------------------------------------------ User-Agent

/// 預設的 User-Agent：一般的桌面 Chrome（Windows），跟 Telepy 區網掃描的預設同一串
/// （`telepy_server::lan::fingerprint::DEFAULT_USER_AGENT`，測試會比對）。只看 UA 的代理與防火牆把它當成一般的瀏覽；
/// TLS 指紋仍是 rustls 的，看指紋的服務（例如 Cloudflare 的 bot 偵測）認得出不是瀏覽器。
/// The default User-Agent: an ordinary desktop Chrome on Windows, the same string as Telepy's LAN scan default (a test
/// compares them). Proxies and firewalls that only read the User-Agent see an ordinary visit; the TLS fingerprint is still
/// rustls's, so services that read it (Cloudflare's bot detection, say) can tell it is not a browser.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0 Safari/537.36";

/// 換掉預設 User-Agent 的環境變數（`--user-agent` 優先）。/ The variable that replaces the default (`--user-agent` wins).
pub const USER_AGENT_ENV: &str = "TELEPY_USER_AGENT";

/// User-Agent 最長幾個字元（跟 Telepy 的網站設定一樣）。/ The longest User-Agent (the same as Telepy's site setting).
pub const USER_AGENT_MAX: usize = 256;

static USER_AGENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// 整理一個 User-Agent：先解開 `%XX`（裝置的服務檔用空白切參數，Telepy 送來的值把空白、括號與分號編成 `%20` 這種樣子），
/// 再去頭尾空白；空的 = 沒給。只收看得見的 ASCII 與空白、最多 [`USER_AGENT_MAX`] 字——它原封不動放進 HTTP 標頭，換行就能多
/// 塞一個標頭。要一個真的 `%` 就寫 `%25`。
/// Tidy a User-Agent: `%XX` escapes are decoded first (device service files split arguments at spaces, so Telepy sends
/// spaces, parentheses and semicolons as `%20` and the like), then it is trimmed; empty = not given. Visible ASCII and
/// spaces only, at most [`USER_AGENT_MAX`] characters: it goes into an HTTP header as is, and a line break would add a
/// header of its own. A literal `%` is `%25`.
pub fn parse_user_agent(raw: &str) -> Result<Option<String>, String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        if byte == b'%' {
            let hex = bytes.get(i.saturating_add(1)..i.saturating_add(3)).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
            match hex {
                Some(b) => {
                    out.push(b);
                    i = i.saturating_add(3);
                    continue;
                }
                None => return Err(format!("{raw:?}: a % must start an escape like %20 (a literal % is %25)")),
            }
        }
        out.push(byte);
        i = i.saturating_add(1);
    }
    let s = String::from_utf8_lossy(&out).trim().to_string();
    if s.is_empty() {
        return Ok(None);
    }
    if !s.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err(format!("{s:?}: a User-Agent is one line of visible ASCII"));
    }
    if s.chars().count() > USER_AGENT_MAX {
        return Err(format!("a User-Agent has at most {USER_AGENT_MAX} characters"));
    }
    Ok(Some(s))
}

/// 決定這個行程送的 User-Agent：`--user-agent` → `TELEPY_USER_AGENT` → [`DEFAULT_USER_AGENT`]。參數不合規是錯；環境變數
/// 不合規就用預設並說一聲（`note`）。程式一開始呼叫一次；沒呼叫時 [`user_agent`] 自己照環境變數與預設決定。
/// Settle the User-Agent this process sends: `--user-agent`, else `TELEPY_USER_AGENT`, else [`DEFAULT_USER_AGENT`]. A bad
/// flag is an error; a bad variable falls back to the default with a note. Called once at start; without the call
/// [`user_agent`] settles it from the variable and the default by itself.
pub fn init_user_agent(flag: Option<&str>, note: &dyn Fn(&str)) -> Result<(), String> {
    let chosen = match flag {
        Some(f) => parse_user_agent(f).map_err(|e| format!("--user-agent: {e}"))?,
        None => from_env_user_agent(note),
    };
    let _ = USER_AGENT.set(chosen.unwrap_or_else(|| DEFAULT_USER_AGENT.to_string()));
    Ok(())
}

fn from_env_user_agent(note: &dyn Fn(&str)) -> Option<String> {
    let v = std::env::var(USER_AGENT_ENV).ok()?;
    match parse_user_agent(&v) {
        Ok(ua) => ua,
        Err(e) => {
            note(&format!("{USER_AGENT_ENV} ignored ({e}); using the default User-Agent"));
            None
        }
    }
}

/// 送出的 User-Agent（WebSocket 的升級請求與代理的 CONNECT 都用它）。/ The User-Agent sent (the WebSocket upgrade and the
/// proxy's CONNECT alike).
pub fn user_agent() -> &'static str {
    USER_AGENT.get_or_init(|| from_env_user_agent(&|m| eoutln!("telepy-carrier: {m}")).unwrap_or_else(|| DEFAULT_USER_AGENT.to_string()))
}

// ------------------------------------------------------------------ HTTP CONNECT proxy

/// 一個 HTTP 代理（`http://[user:pass@]host:port`）。/ An HTTP proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    pub host: String,
    pub port: u16,
    pub auth: Option<(String, String)>,
}

impl Proxy {
    /// `http://host:3128`、`host:3128`、`http://user:pass@host`（沒有 port = 80）。socks:// 不支援 → None。
    /// Parse a proxy URL; no port = 80; a socks:// proxy is not supported (None).
    pub fn parse(s: &str) -> Option<Proxy> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let with_scheme = if s.contains("://") { s.to_string() } else { format!("http://{s}") };
        let u = url::Url::parse(&with_scheme).ok()?;
        if u.scheme() != "http" && u.scheme() != "https" {
            return None;
        }
        let host = u.host_str()?.trim_matches(['[', ']']).to_string();
        let port = u.port().unwrap_or(80);
        let auth = if u.username().is_empty() {
            None
        } else {
            let dec = |p: &str| url::form_urlencoded::parse(format!("x={p}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
            Some((dec(u.username()), dec(u.password().unwrap_or(""))))
        };
        Some(Proxy { host, port, auth })
    }

    /// 環境變數：`HTTPS_PROXY` / `https_proxy` → `ALL_PROXY` / `all_proxy`；`NO_PROXY` / `no_proxy` 列到的主機不走代理。
    /// From the environment, honouring NO_PROXY for `target_host`.
    pub fn from_env(target_host: &str) -> Option<Proxy> {
        let get = |names: &[&str]| names.iter().find_map(|n| std::env::var(n).ok()).filter(|v| !v.trim().is_empty());
        let no = get(&["NO_PROXY", "no_proxy"]).unwrap_or_default();
        if no_proxy_matches(&no, target_host) {
            return None;
        }
        get(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]).and_then(|v| Proxy::parse(&v))
    }
}

/// `NO_PROXY` 的規則（curl 的）：`*` = 全部；`.example.com` / `example.com` = 這個網域與其子網域；IP 要完全一樣。
/// curl's NO_PROXY rule: `*` = everything; a name matches itself and its subdomains; an IP must match exactly.
pub fn no_proxy_matches(list: &str, host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    list.split([',', ' ']).map(str::trim).filter(|e| !e.is_empty()).any(|e| {
        let e = e.trim_start_matches('.').to_ascii_lowercase();
        let e = e.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(e.as_str(), |(h, _)| h).to_string();
        e == "*" || host == e || host.ends_with(&format!(".{e}"))
    })
}

/// 經代理：送 `CONNECT host:port`，回 2xx 才算。回 (連線, 標頭後多讀到的位元組)。
/// Through the proxy: `CONNECT host:port`, success on 2xx. Returns the stream and any bytes read past the headers.
pub async fn http_connect(mut stream: TcpStream, proxy: &Proxy, host: &str, port: u16) -> Result<(TcpStream, Vec<u8>)> {
    let target = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let ua = user_agent();
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nUser-Agent: {ua}\r\nProxy-Connection: Keep-Alive\r\n");
    if let Some((u, p)) = &proxy.auth {
        req.push_str(&format!("Proxy-Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(format!("{u}:{p}"))));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.context("writing CONNECT to the proxy")?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        let n = stream.read(&mut chunk).await.context("reading the proxy's answer")?;
        if n == 0 {
            bail!("the proxy closed the connection before answering CONNECT");
        }
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i.saturating_add(4);
        }
        if buf.len() > 64 * 1024 {
            bail!("the proxy's answer to CONNECT is too large");
        }
    };
    let head = String::from_utf8_lossy(buf.get(..end).unwrap_or_default()).to_string();
    let status = connect_status(&head).ok_or_else(|| anyhow!("the proxy answered CONNECT with something that is not HTTP: {}", head.lines().next().unwrap_or("")))?;
    if !(200..300).contains(&status) {
        bail!("the proxy refused CONNECT {target}: {}", head.lines().next().unwrap_or(""));
    }
    Ok((stream, buf.get(end..).unwrap_or_default().to_vec()))
}

/// `HTTP/1.1 200 Connection established` → 200。/ The status code of a CONNECT answer.
pub fn connect_status(head: &str) -> Option<u16> {
    let first = head.lines().next()?;
    let mut it = first.split_whitespace();
    let proto = it.next()?;
    if !proto.starts_with("HTTP/") {
        return None;
    }
    it.next()?.parse().ok()
}

/// 直連或經代理的 TCP 連線。/ A TCP connection, direct or through the proxy.
pub async fn tcp_connect(host: &str, port: u16, proxy: Option<&Proxy>, timeout: Duration) -> Result<(TcpStream, Vec<u8>)> {
    let fut = async {
        match proxy {
            None => {
                let s = TcpStream::connect((host, port)).await.with_context(|| format!("cannot connect to {host}:{port}"))?;
                let _ = s.set_nodelay(true);
                Ok((s, Vec::new()))
            }
            Some(p) => {
                let s = TcpStream::connect((p.host.as_str(), p.port)).await.with_context(|| format!("cannot connect to the proxy {}:{}", p.host, p.port))?;
                let _ = s.set_nodelay(true);
                http_connect(s, p, host, port).await
            }
        }
    };
    tokio::time::timeout(timeout, fut).await.map_err(|_| anyhow!("connecting to {host}:{port} timed out"))?
}

// ------------------------------------------------------------------ a stream with bytes already read

/// 代理回 CONNECT 時多讀到的位元組要先吐出來。/ A stream that first yields bytes already read past the proxy's headers.
pub struct Prefixed<S> {
    inner: S,
    pending: Vec<u8>,
    at: usize,
}

impl<S> Prefixed<S> {
    pub fn new(inner: S, pending: Vec<u8>) -> Self {
        Self { inner, pending, at: 0 }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Prefixed<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.at < this.pending.len() {
            let n = buf.remaining().min(this.pending.len().saturating_sub(this.at));
            buf.put_slice(this.pending.get(this.at..this.at.saturating_add(n)).unwrap_or_default());
            this.at = this.at.saturating_add(n);
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Prefixed<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, data)
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

pub type Ws = WebSocketStream<MaybeTlsStream<Prefixed<TcpStream>>>;

// ------------------------------------------------------------------ locks

/// `Mutex::lock()` 不必 unwrap 的寫法（`telepy` CLI 也用這個）。持鎖的 thread panic 過，標準庫就把鎖標成「中毒」，之後
/// 每次 `lock().unwrap()` 都跟著 panic。這裡的鎖保護的都是幾行就放開的值，沒有做到一半的狀態，所以中毒時照樣取回繼續用。
/// `Mutex::lock()` without the unwrap (the `telepy` CLI uses it too). Once a thread panics while holding a lock, std
/// marks it poisoned and every later `lock().unwrap()` panics as well. The locks here guard values held for a few
/// lines, with no half-done state to protect, so a poisoned lock hands its data back and work goes on.
pub trait Locked<T> {
    fn locked(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> Locked<T> for std::sync::Mutex<T> {
    fn locked(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

// ------------------------------------------------------------------ TLS

/// 根憑證 = 系統的（私有 CA）+ webpki 內建的（沒裝 ca-certificates 的機器）。/ System roots plus webpki's.
pub fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for c in native.certs {
        let _ = roots.add(c);
    }
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .context("tls versions")?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

/// 網址的主機與 port（`wss://` 443、`ws://` 80）。/ The URL's host and port.
pub fn ws_endpoint(url: &str) -> Result<(String, u16, bool)> {
    let u = url::Url::parse(url).with_context(|| format!("the URL must look like wss://host/ws/gateway/, got {url}"))?;
    let tls = match u.scheme() {
        "wss" => true,
        "ws" => false,
        other => bail!("the URL must be ws:// or wss://, got {other}://"),
    };
    let host = u.host_str().ok_or_else(|| anyhow!("the URL has no host: {url}"))?.trim_matches(['[', ']']).to_string();
    let port = u.port().unwrap_or(if tls { 443 } else { 80 });
    Ok((host, port, tls))
}

/// 伺服器在升級前就拒絕了（HTTP 狀態 + body）。/ The server refused before upgrading (HTTP status and body).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    pub body: String,
}

/// 帶 `Authorization: Bearer` 連一個 WebSocket（`/ws/proxy/`）。伺服器用一般的 HTTP 狀態拒絕時回 `Ok(Err(Refused))`
/// ——那是答案，不是連線錯誤（401 沒有權限、404 沒有這條通道、502 裝置連不到目標…）。
/// Opens a WebSocket with `Authorization: Bearer` (`/ws/proxy/`). A plain HTTP refusal comes back as
/// `Ok(Err(Refused))`: it is an answer, not a connection error (401, 404 no such tunnel, 502 the device couldn't reach
/// the target…).
/// 伺服器同意「只關一半」時回應裡的標頭（客戶端在網址帶 `halfclose=1` 要求）。/ The response header by which the server agrees to half-closes (asked for with `halfclose=1` in the URL).
pub const HALF_CLOSE_HEADER: &str = "x-telepy-half-close";

/// 回傳的布林 = 伺服器同意「只關一半」（[`relay_ws_half_close`]）。/ The boolean returned = the server agreed to half-closes ([`relay_ws_half_close`]).
pub async fn connect_ws_bearer(url: &str, bearer: &str, proxy: Option<&Proxy>, timeout: Duration) -> Result<std::result::Result<(Ws, bool), Refused>> {
    let (host, port, tls) = ws_endpoint(url)?;
    let fut = async {
        let (tcp, pending) = tcp_connect(&host, port, proxy, timeout).await?;
        let stream = Prefixed::new(tcp, pending);
        let mut req = url.into_client_request().context("websocket request")?;
        req.headers_mut().insert("User-Agent", user_agent().parse().context("User-Agent")?);
        req.headers_mut().insert("Authorization", format!("Bearer {bearer}").parse().context("the token has characters a header can't carry")?);
        let connector = if tls { Some(Connector::Rustls(tls_config()?)) } else { None };
        match tokio_tungstenite::client_async_tls_with_config(req, stream, None, connector).await {
            Ok((ws, response)) => {
                let half_close = response.headers().get(HALF_CLOSE_HEADER).is_some_and(|v| v.as_bytes() == b"1");
                Ok(Ok((ws, half_close)))
            }
            Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => Ok(Err(Refused { status: resp.status().as_u16(), body: resp.body().as_ref().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default() })),
            Err(e) => Err(anyhow::Error::new(e).context("the server did not accept the WebSocket")),
        }
    };
    tokio::time::timeout(timeout, fut).await.map_err(|_| anyhow!("the web port {host}:{port} did not answer in time"))?
}

/// 連上 `/ws/gateway/`（直連或經代理）。/ Open the gateway WebSocket, directly or through the proxy.
pub async fn connect_ws(url: &str, proxy: Option<&Proxy>, timeout: Duration) -> Result<Ws> {
    let (host, port, tls) = ws_endpoint(url)?;
    let fut = async {
        let (tcp, pending) = tcp_connect(&host, port, proxy, timeout).await?;
        let stream = Prefixed::new(tcp, pending);
        let mut req = url.into_client_request().context("websocket request")?;
        req.headers_mut().insert("User-Agent", user_agent().parse().context("User-Agent")?);
        let connector = if tls { Some(Connector::Rustls(tls_config()?)) } else { None };
        let (ws, _) = tokio_tungstenite::client_async_tls_with_config(req, stream, None, connector).await.context("the server did not accept the WebSocket")?;
        Ok::<Ws, anyhow::Error>(ws)
    };
    tokio::time::timeout(timeout, fut).await.map_err(|_| anyhow!("the web port {host}:{port} did not answer in time"))?
}

// ------------------------------------------------------------------ the SSH port

/// 連 SSH 的 port，看到 `SSH-` banner 才算成功（關掉的 port、只轉網頁的代理都算失敗）。回 (連線, 已讀到的位元組)。
/// Connect to the SSH port; success only once the server's SSH banner arrived (a closed port or a web-only proxy fails).
pub async fn connect_ssh_port(host: &str, port: u16, proxy: Option<&Proxy>) -> Result<(TcpStream, Vec<u8>)> {
    let (mut stream, mut seen) = tcp_connect(host, port, proxy, CONNECT_TIMEOUT).await?;
    let fut = async {
        let mut chunk = [0u8; 4096];
        loop {
            if has_banner(&seen) {
                return Ok(());
            }
            if seen.len() > 8192 {
                bail!("no SSH banner on {host}:{port}");
            }
            let n = stream.read(&mut chunk).await.context("reading the SSH banner")?;
            if n == 0 {
                bail!("{host}:{port} closed before an SSH banner");
            }
            seen.extend_from_slice(chunk.get(..n).unwrap_or_default());
        }
    };
    tokio::time::timeout(BANNER_TIMEOUT, fut).await.map_err(|_| anyhow!("no SSH banner from {host}:{port} in time"))??;
    Ok((stream, seen))
}

/// RFC 4253 容許 banner 前有別的行；任何一行以 `SSH-` 開頭就是。/ RFC 4253 allows lines before the banner.
pub fn has_banner(seen: &[u8]) -> bool {
    seen.split(|b| *b == b'\n').any(|l| l.starts_with(b"SSH-"))
}

/// 再試 SSH 的 port 的時間表：[`RETRY_SSH_PORT_ENV`] 的值（看不懂的值 = 預設），沒有就用 [`RETRY_SSH_PORT`]。
/// When to try the SSH port again: the [`RETRY_SSH_PORT_ENV`] value (unreadable = the default), else [`RETRY_SSH_PORT`].
pub fn retry_schedule(env: Option<&str>) -> Vec<Duration> {
    let default = || RETRY_SSH_PORT.iter().map(|s| Duration::from_secs(*s)).collect();
    match env.map(str::trim) {
        None | Some("") => default(),
        Some("off") => Vec::new(),
        Some(v) => v.split(',').map(|s| s.trim().parse::<u64>().ok().map(Duration::from_secs)).collect::<Option<Vec<_>>>().unwrap_or_else(default),
    }
}

/// 照時間表一次次試 SSH 的 port（看到 banner 才算，探完就關）；通了就回來，全部不通就一直等下去。
/// Tries the SSH port on the schedule (a banner counts; each probe is closed at once); returns once it answers, waits
/// forever when every try failed.
pub async fn ssh_port_back(host: &str, port: u16, proxy: Option<&Proxy>, schedule: &[Duration]) {
    for wait in schedule {
        tokio::time::sleep(*wait).await;
        if connect_ssh_port(host, port, proxy).await.is_ok() {
            return;
        }
    }
    std::future::pending::<()>().await
}

// ------------------------------------------------------------------ open files

/// 把「這個程序能開幾個檔案」調到系統允許的上限（macOS 的預設只有 256，Linux 1024），回傳調完的值；Windows 沒有
/// 這個上限可調。每條 VPN 連線在引擎裡是一個、在 `ssh -D` 裡也是一個（`telepy vpn` 啟動 ssh 前先調，ssh 會繼承），
/// 裝置上的 agent 每條連線、每個 UDP 流也各一個。
/// Raise how many files this process may open to what the system allows (macOS starts at 256, Linux at 1024) and
/// return the value in force; nothing to raise on Windows. Every VPN connection is one in the engine and one in
/// `ssh -D` (`telepy vpn` raises it before starting ssh, which inherits it), and on the device the agent holds one
/// per connection and per UDP flow.
#[cfg(unix)]
pub fn raise_open_files() -> Option<u64> {
    // macOS：硬上限是「無限」時，軟上限最多只能設到 OPEN_MAX（10240）。/ macOS: with an unlimited hard limit the soft one may go to OPEN_MAX (10240) at most.
    let most: u64 = if cfg!(target_os = "macos") { 10240 } else { 65536 };
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit / setrlimit 只讀寫這個區域變數。/ They only read and write this local.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    let (cur, max) = (lim.rlim_cur as u64, lim.rlim_max as u64);
    let want = most.min(max);
    if cur < want {
        let raised = libc::rlimit { rlim_cur: want as libc::rlim_t, rlim_max: lim.rlim_max };
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } == 0 {
            return Some(want);
        }
    }
    Some(cur)
}

#[cfg(not(unix))]
pub fn raise_open_files() -> Option<u64> {
    None
}

/// 這個錯誤是不是「開不出更多檔案 / socket 了」。/ Whether this error means no more files / sockets can be opened.
pub fn out_of_files(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    let codes = [libc::EMFILE, libc::ENFILE];
    // WSAEMFILE、WSAENOBUFS。
    #[cfg(not(unix))]
    let codes = [10024, 10055];
    e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

// ------------------------------------------------------------------ relays

/// stdin ↔ WebSocket 二進位 frame；Ping 回 Pong，Close = 結束。/ stdin ↔ binary frames; Ping → Pong, Close = done.
pub async fn relay_ws<S>(ws: WebSocketStream<S>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    relay_ws_io(ws, tokio::io::stdin(), tokio::io::stdout()).await
}

/// 這頭讀到結尾、該送 Close 之後，再等對方多久。WebSocket 沒有「只關一半」：Close 送出去之後對方不能再送資料，
/// 會到的只剩已經在路上的那些。/ How long the other side is waited for once this side read its end and a Close is
/// due. A WebSocket has no half-close: after our Close the other side may send no more data, so only what is
/// already on its way can still arrive.
const CLOSE_LINGER: Duration = Duration::from_secs(5);

/// 任一對讀寫 ↔ WebSocket 二進位 frame（stdin / stdout，或內建 SSH client 的那一頭）。讀的那邊結束 = 送 Close；
/// WebSocket 結束 = 寫的那邊關掉（對方讀到 EOF）。
///
/// 讀的那邊結束之後最多再等 `CLOSE_LINGER`：以前是等到對方回 Close 為止，對方不回（或根本不收資料，Close 排不出去）
/// 的話，這條連線連同它的 WebSocket 就一直留著——`telepy proxy` 的每條連線都走這裡。
///
/// Any reader / writer pair ↔ binary frames (stdin / stdout, or the built-in SSH client's end). The reader ending sends
/// a Close; the WebSocket ending shuts the writer (the other side reads EOF).
///
/// Once the reader has ended this waits `CLOSE_LINGER` at most. It used to wait until the other side answered the
/// Close, and when that never came (or the other side was not taking data at all, so the Close could not even be
/// queued) the connection stayed with its WebSocket for good — every `telepy proxy` connection goes through here.
pub async fn relay_ws_io<S, R, W>(ws: WebSocketStream<S>, mut input: R, mut output: W)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::channel::<Message>(64);
    // 只有一個地方寫：資料、Pong 與最後的 Close 都排進同一條。/ One writer: data, pongs and the final close.
    let mut writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let close = matches!(m, Message::Close(_));
            if sink.send(m).await.is_err() || close {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let input_ended = Arc::new(tokio::sync::Notify::new());
    let up = {
        let (tx, input_ended) = (tx.clone(), input_ended.clone());
        tokio::spawn(async move {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match input.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let Some(data) = buf.get(..n) else { break };
                        if tx.send(Message::Binary(data.to_vec().into())).await.is_err() {
                            return;
                        }
                    }
                }
            }
            // 先說「讀完了」再排 Close：對方不收資料時 Close 排不進去，期限也得已經在算。
            // Said before the Close is queued: when the other side takes no data the Close can't be queued, and the
            // time limit has to be running by then.
            input_ended.notify_one();
            let _ = tx.send(Message::Close(None)).await;
        })
    };
    let mut linger = None;
    loop {
        let msg = tokio::select! {
            msg = stream.next() => msg,
            _ = input_ended.notified(), if linger.is_none() => {
                linger = Some(Box::pin(tokio::time::sleep(CLOSE_LINGER)));
                continue;
            }
            _ = async {
                match linger.as_mut() {
                    Some(limit) => limit.await,
                    None => std::future::pending().await,
                }
            } => break,
        };
        match msg {
            Some(Ok(Message::Binary(b))) => {
                if output.write_all(&b).await.is_err() || output.flush().await.is_err() {
                    break;
                }
            }
            Some(Ok(Message::Text(t))) => {
                if output.write_all(t.as_bytes()).await.is_err() || output.flush().await.is_err() {
                    break;
                }
            }
            Some(Ok(Message::Ping(p))) => {
                let _ = tx.send(Message::Pong(p)).await;
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            Some(Ok(_)) => {}
        }
    }
    up.abort();
    drop(tx);
    let _ = output.shutdown().await;
    drop(output);
    // 給寫的那邊一秒把最後的 Close 送出去；送不出去就中止它，不留一個卡著的工作拿著 WebSocket。
    // The writer gets a second to send the final Close; when it can't, it is aborted, so no stuck task keeps the WebSocket.
    if tokio::time::timeout(Duration::from_secs(1), &mut writer).await.is_err() {
        writer.abort();
    }
}

/// 跟 [`relay_ws_io`] 一樣，但對方同意了「只關一半」（`/ws/proxy/`，見 [`HALF_CLOSE_HEADER`]）：**空的二進位 frame =
/// 「這一頭講完了」**，WebSocket 照樣開著。所以這頭讀到結尾時送的是那個記號、不是 Close，對方的回覆還收得到——
/// 送完資料、關掉送出端再等回覆的程式，經 `telepy proxy`、`telepy vpn --over proxy` 以前收不到回覆。對方送來記號 =
/// 把寫的那邊關掉（程式讀到結尾），這頭還能繼續送。兩頭都講完才真的 Close；一頭講完之後 `quiet` 內兩個方向都沒有
/// 資料經過，也 Close（跟 VPN 引擎同一條規則）。
/// Like [`relay_ws_io`], but the other side agreed to half-closes (`/ws/proxy/`, see [`HALF_CLOSE_HEADER`]): **an empty
/// binary frame = "this side has finished"**, and the WebSocket stays open. So when this side reads its end it sends
/// that mark, not a Close, and the other side's answer still arrives — a program that sends, shuts down its sending
/// side and waits used to lose the answer through `telepy proxy` and `telepy vpn --over proxy`. The mark from the
/// other side shuts the writer (the program reads the end) while this side may go on sending. The real Close comes
/// when both sides finished, or when one has and nothing passed either way for `quiet` (the VPN engine's rule).
pub async fn relay_ws_half_close<S, R, W>(ws: WebSocketStream<S>, mut input: R, mut output: W, quiet: Duration)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::channel::<Message>(64);
    let mut writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let close = matches!(m, Message::Close(_));
            if sink.send(m).await.is_err() || close {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let (input_ended, input_moved) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
    let up = {
        let (tx, input_ended, input_moved) = (tx.clone(), input_ended.clone(), input_moved.clone());
        tokio::spawn(async move {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match input.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let Some(data) = buf.get(..n) else { break };
                        if tx.send(Message::Binary(data.to_vec().into())).await.is_err() {
                            return;
                        }
                        input_moved.notify_one();
                    }
                }
            }
            // 先說「讀完了」再排記號（對方不收資料時記號排不進去，期限也得已經在算）。
            // Said before the mark is queued (a peer that takes no data keeps it out of the queue, and the limit has to be running by then).
            input_ended.notify_one();
            let _ = tx.send(Message::Binary(Vec::new().into())).await;
        })
    };
    let (mut local_done, mut server_done) = (false, false);
    let mut limit = Box::pin(tokio::time::sleep(quiet));
    while !(local_done && server_done) {
        let msg = tokio::select! {
            msg = stream.next() => msg,
            _ = input_ended.notified(), if !local_done => {
                local_done = true;
                limit.as_mut().reset(tokio::time::Instant::now().checked_add(quiet).unwrap_or_else(tokio::time::Instant::now));
                continue;
            }
            _ = input_moved.notified() => {
                limit.as_mut().reset(tokio::time::Instant::now().checked_add(quiet).unwrap_or_else(tokio::time::Instant::now));
                continue;
            }
            _ = &mut limit, if local_done || server_done => break,
        };
        limit.as_mut().reset(tokio::time::Instant::now().checked_add(quiet).unwrap_or_else(tokio::time::Instant::now));
        match msg {
            Some(Ok(Message::Binary(b))) if b.is_empty() => {
                server_done = true;
                if output.shutdown().await.is_err() {
                    break;
                }
            }
            Some(Ok(Message::Binary(b))) => {
                if output.write_all(&b).await.is_err() || output.flush().await.is_err() {
                    break;
                }
            }
            Some(Ok(Message::Text(t))) => {
                if output.write_all(t.as_bytes()).await.is_err() || output.flush().await.is_err() {
                    break;
                }
            }
            Some(Ok(Message::Ping(p))) => {
                let _ = tx.send(Message::Pong(p)).await;
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            Some(Ok(_)) => {}
        }
    }
    up.abort();
    let _ = tokio::time::timeout(Duration::from_secs(1), tx.send(Message::Close(None))).await;
    drop(tx);
    let _ = output.shutdown().await;
    drop(output);
    if tokio::time::timeout(Duration::from_secs(1), &mut writer).await.is_err() {
        writer.abort();
    }
}

/// ssh 把自己那一半關掉之後，再等伺服器那頭多久。/ How long the server's side is waited for once ssh closed its own.
const SERVER_LINGER: Duration = Duration::from_secs(2);

/// stdin / stdout ↔ TCP，原封不動；`pending` = 已經讀到的 banner，先吐給 ssh。
///
/// **伺服器那頭結束 = 整條結束，馬上回傳**（呼叫的人接著結束程序，ssh 才讀得到結尾）。以前這裡是一個
/// `copy_bidirectional`：它要兩個方向都結束才回傳，而把結尾傳給 ssh 的方式是 `shutdown(stdout)`，tokio 的 stdout
/// 只會 flush、不會關掉 fd 1。所以伺服器只送結尾（後端重啟、中間的 port 轉發被收掉）時，ssh 完全不知道連線沒了，
/// 要等它自己下一次送東西才撞到錯誤：一般裝置是 ServerAlive 的 30–60 秒，相容模式（`ServerAliveInterval 0`）
/// 的閒置通道則永遠不重連。python3 那一份（`relay_raw`）一直是對的。
///
/// stdin / stdout ↔ TCP, unchanged; `pending` = the banner already read, written to ssh first.
///
/// **The server's side ending ends everything, and this returns at once** (the caller then exits the process, which
/// is what lets ssh read the end). This used to be one `copy_bidirectional`: that returns only when both directions
/// are done, and it passed the end on to ssh with `shutdown(stdout)`, which for tokio's stdout only flushes and never
/// closes fd 1. So when the server sent only an end (the backend restarted, a port forward in between went away) ssh
/// never learned the connection was gone until its own next write hit an error: 30–60 s of ServerAlive for an
/// ordinary device, and never for an idle tunnel in compat mode (`ServerAliveInterval 0`). The python3 twin
/// (`relay_raw`) always had it right.
pub async fn relay_tcp(tcp: TcpStream, pending: &[u8]) {
    let mut stdout = tokio::io::stdout();
    if !pending.is_empty() && (stdout.write_all(pending).await.is_err() || stdout.flush().await.is_err()) {
        return;
    }
    let (mut from_server, mut to_server) = tcp.into_split();
    let mut stdin = tokio::io::stdin();
    // ssh → 伺服器；ssh 關掉自己那一半時把結尾傳過去。/ ssh → the server; ssh closing its half is passed on.
    let up = async {
        let _ = tokio::io::copy(&mut stdin, &mut to_server).await;
        let _ = to_server.shutdown().await;
    };
    // 伺服器 → ssh。/ The server → ssh.
    let down = async {
        let _ = tokio::io::copy(&mut from_server, &mut stdout).await;
        let _ = stdout.flush().await;
    };
    tokio::pin!(up, down);
    tokio::select! {
        _ = &mut down => {}
        // ssh 先走：伺服器還有話就讓它說完，但不久等。/ ssh left first: the server may finish what it is saying, briefly.
        _ = &mut up => {
            let _ = tokio::time::timeout(SERVER_LINGER, &mut down).await;
        }
    }
}

// ------------------------------------------------------------------ remembering the web port

/// 走通網頁 port 的記憶：暫存目錄裡一個小檔（內容 = 時間戳），每個 (SSH 位址, 網址, 使用者) 一個。
/// The memory that the web port worked: a small file in the temp dir, one per (SSH address, URL, user).
pub struct Memory {
    pub path: PathBuf,
}

impl Memory {
    pub fn for_route(tcp: &str, url: &str) -> Memory {
        Memory { path: memory_path(&std::env::temp_dir(), tcp, url, uid()) }
    }
    pub fn remembers_ws(&self) -> bool {
        remembers_ws_at(&self.path, now_secs())
    }
    pub fn remember(&self, ws: bool) {
        if ws {
            let _ = std::fs::write(&self.path, format!("{} websocket\n", now_secs()));
        } else if self.path.exists() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub fn memory_path(temp: &Path, tcp: &str, url: &str, uid: &str) -> PathBuf {
    use sha2::Digest;
    let tag: String = hex(&sha2::Sha256::digest(format!("{tcp} {url}").as_bytes())).chars().take(12).collect();
    temp.join(format!("telepy-ws-{tag}-{uid}"))
}

/// 檔案裡的時間戳在 REMEMBER 之內。/ The stamp in the file is within REMEMBER.
pub fn remembers_ws_at(path: &Path, now: u64) -> bool {
    std::fs::read_to_string(path).ok().and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok()).is_some_and(|t| now.saturating_sub(t) < REMEMBER.as_secs())
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn uid() -> &'static str {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no preconditions.
        let u = unsafe { libc::getuid() };
        Box::leak(u.to_string().into_boxed_str())
    }
    #[cfg(not(unix))]
    {
        "u"
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ------------------------------------------------------------------ the device's policy

/// 連上 Telepy 的一條連線：SSH 的 port（已讀到的 banner 一起帶著），或 `/ws/gateway/` 的 WebSocket。
/// A connection to Telepy: the SSH port (with the banner already read) or the `/ws/gateway/` WebSocket.
pub enum Link {
    Ssh(TcpStream, Vec<u8>),
    Web(Box<Ws>),
}

/// 能交給 SSH 函式庫的雙向位元組流。/ A byte stream an SSH library can run over.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

impl Link {
    /// 走了哪條（給 log 用）。/ Which way it took, for the log.
    pub fn way(&self) -> &'static str {
        match self {
            Link::Ssh(..) => "ssh port",
            Link::Web(_) => "web port",
        }
    }

    /// 變成一條普通的位元組流：SSH 的 port 先吐出已讀的 banner；WebSocket 在背景轉成二進位 frame。
    /// As a plain byte stream: the SSH port replays the banner already read; the WebSocket is relayed in the background.
    pub fn into_io(self) -> Box<dyn Io> {
        match self {
            Link::Ssh(tcp, seen) => Box::new(Prefixed::new(tcp, seen)),
            Link::Web(ws) => {
                let (ours, theirs) = tokio::io::duplex(256 * 1024);
                let (r, w) = tokio::io::split(theirs);
                tokio::spawn(relay_ws_io(*ws, r, w));
                Box::new(ours)
            }
        }
    }
}

/// 連線策略：`tcp` 與 `url` 都有 = 自動（SSH 的 port 先，記得網頁 port 走通就反過來）；只有 `url` = 只走網頁 port；
/// 只有 `tcp` = 只走 SSH 的 port。`note` 收 stderr 的訊息（服務的 log 會看到走了哪條）。
/// The connection policy: `tcp` and `url` = automatic (the SSH port first, reversed while the web port is remembered);
/// `url` only = the web port only; `tcp` only = the SSH port only. `note` gets the stderr lines (which way it took).
pub async fn connect_link(tcp: Option<&str>, url: Option<&str>, proxy: Option<&Proxy>, note: &dyn Fn(&str)) -> Result<Link> {
    let Some(tcp) = tcp else {
        let Some(url) = url else { bail!("nothing to connect to: give Telepy's SSH port (host:port) and / or its web port URL") };
        let ws = connect_ws(url, proxy, WS_TIMEOUT).await?;
        note(&format!("connected through the web port ({url}){}", via(proxy)));
        return Ok(Link::Web(Box::new(ws)));
    };
    let Some((host, port)) = split_host_port(tcp) else { bail!("--tcp wants host:port, got {tcp:?}") };
    let Some(url) = url else {
        let (stream, seen) = connect_ssh_port(&host, port, proxy).await.map_err(|e| anyhow!("the SSH port {host}:{port}: {e:#}"))?;
        note(&format!("connected on the SSH port {host}:{port}{}", via(proxy)));
        return Ok(Link::Ssh(stream, seen));
    };
    let memory = Memory::for_route(tcp, url);
    let order: [bool; 2] = if memory.remembers_ws() { [true, false] } else { [false, true] };
    let mut errors: Vec<String> = Vec::new();
    for ws_first in order {
        if ws_first {
            match connect_ws(url, proxy, WS_TIMEOUT).await {
                Ok(ws) => {
                    memory.remember(true);
                    let why = errors.first().map(|e| format!("; the SSH port {host}:{port}: {e}")).unwrap_or_default();
                    note(&format!("connected through the web port ({url}){}{why}", via(proxy)));
                    return Ok(Link::Web(Box::new(ws)));
                }
                Err(e) => errors.push(format!("{e:#}")),
            }
        } else {
            match connect_ssh_port(&host, port, proxy).await {
                Ok((stream, seen)) => {
                    memory.remember(false);
                    note(&format!("connected on the SSH port {host}:{port}{}", via(proxy)));
                    return Ok(Link::Ssh(stream, seen));
                }
                Err(e) => errors.push(format!("{e:#}")),
            }
        }
    }
    bail!("the SSH port {host}:{port} and the web port both failed ({})", errors.join("; "))
}

/// 裝置端的 ProxyCommand：有 `tcp` = 自動，沒有 = 只走網頁 port。連上後把連線接到 stdin / stdout，結束時回 0；
/// 兩邊都連不上回 255。/ The device's ProxyCommand: with `tcp` automatic, without the web port only. Relays stdin /
/// stdout until the connection ends (0); 255 when nothing could be reached.
///
/// `stay` = 筆電（[`laptop_install`] 或 `--stay`）：走了網頁 port 就一直走到這條連線結束，不因為 SSH 的 port 回來就切掉
/// ——那會斷掉編輯器正在用的 session（CLI 的 `telepy _carrier` 也是這樣）。
/// `stay` = a laptop ([`laptop_install`] or `--stay`): once on the web port it stays there until the connection ends,
/// never cut because the SSH port came back — that would drop an editor's session (as the CLI's `telepy _carrier`).
pub async fn run_device(tcp: Option<&str>, url: &str, proxy: Option<&Proxy>, note: &dyn Fn(&str), stay: bool) -> i32 {
    match connect_link(tcp, Some(url), proxy, note).await {
        Ok(Link::Ssh(stream, seen)) => {
            relay_tcp(stream, &seen).await;
            0
        }
        Ok(Link::Web(ws)) if stay => {
            relay_ws(*ws).await;
            0
        }
        Ok(Link::Web(ws)) => {
            // 自動模式：SSH 的 port 回來就結束，ssh 結束、服務重啟後連到 SSH 的 port。
            // Automatic: end once the SSH port answers again; ssh ends and the service reconnects on the SSH port.
            tokio::select! {
                _ = relay_ws(*ws) => {}
                _ = wait_ssh_port_back(tcp, Some(url), proxy, note) => {}
            }
            0
        }
        Err(e) => {
            note(&format!("cannot connect: {e:#}"));
            255
        }
    }
}

/// 自動模式（`tcp` 與 `url` 都有）走了網頁 port 時呼叫：照時間表再試 SSH 的 port，通了就清掉「網頁 port 走得通」的
/// 記憶、說一聲再回來，呼叫的人結束這條連線。不是自動模式、或每次都不通，就一直等下去。
/// Called after automatic mode (`tcp` and `url`) took the web port: tries the SSH port on the schedule; once it answers,
/// forgets that the web port worked, says so and returns, and the caller ends the connection. Waits forever when not
/// automatic or when no try succeeds.
pub async fn wait_ssh_port_back(tcp: Option<&str>, url: Option<&str>, proxy: Option<&Proxy>, note: &dyn Fn(&str)) {
    let (Some(tcp), Some(url)) = (tcp, url) else { return std::future::pending().await };
    let Some((host, port)) = split_host_port(tcp) else { return std::future::pending().await };
    let schedule = retry_schedule(std::env::var(RETRY_SSH_PORT_ENV).ok().as_deref());
    ssh_port_back(&host, port, proxy, &schedule).await;
    Memory::for_route(tcp, url).remember(false);
    note(&format!("the SSH port {host}:{port} answers again: leaving the web port to reconnect there"));
}

pub fn via(proxy: Option<&Proxy>) -> String {
    proxy.map(|p| format!(" via the proxy {}:{}", p.host, p.port)).unwrap_or_default()
}

/// `host:port`、`[v6]:port`。/ Split `host:port`.
pub fn split_host_port(s: &str) -> Option<(String, u16)> {
    let (h, p) = s.rsplit_once(':')?;
    let port: u16 = p.parse().ok()?;
    let h = h.trim_matches(['[', ']']);
    (!h.is_empty()).then(|| (h.to_string(), port))
}

// ------------------------------------------------------------------ the command line

/// `telepy-carrier [--tcp host:port] [--proxy URL | --no-proxy] <ws url>`。/ The binary's arguments.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cli {
    pub url: Option<String>,
    pub tcp: Option<String>,
    pub proxy: Option<String>,
    pub no_proxy: bool,
    /// `--user-agent`（還沒解開 `%XX`）。/ `--user-agent`, `%XX` escapes not decoded yet.
    pub user_agent: Option<String>,
    pub version: bool,
    pub help: bool,
    /// `--stay`：走了網頁 port 就不切回 SSH 的 port（筆電）。/ `--stay`: once on the web port, never cut back (laptops).
    pub stay: bool,
}

/// 這個執行檔是不是網頁安裝指令放在筆電上的那份：`.ssh` 資料夾裡的 `telepy-carrier`（Windows 是 `.exe`）。裝置上的叫
/// `telepy-<代號>-ws.bin`，所以不算；這樣伺服器產生的設定不用多寫旗標，舊版 carrier 也照舊看得懂。
/// Whether this executable is the copy the web's install command puts on a laptop: `telepy-carrier` (`.exe` on Windows)
/// inside a `.ssh` folder. A device's is called `telepy-<id>-ws.bin`, so it doesn't count; the server's config needs no
/// extra flag, and older carriers still understand it.
///
/// Windows 上它也可能在 `%LOCALAPPDATA%\telepy`（網頁的安裝指令從那裡起改放在那，加進 PATH，手動貼的區塊照 PATH 找它）。
/// On Windows it may also live in `%LOCALAPPDATA%\telepy` (where the web's install puts it from then on, on PATH, so
/// hand-pasted blocks find it by name).
pub fn laptop_install(exe: &std::path::Path) -> bool {
    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let dir = exe.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).unwrap_or("");
    let windows = name.eq_ignore_ascii_case("telepy-carrier.exe");
    ((name == "telepy-carrier" || windows) && dir == ".ssh") || (windows && dir.eq_ignore_ascii_case("telepy"))
}

pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tcp" => cli.tcp = Some(it.next().ok_or("--tcp wants host:port")?),
            "--proxy" => cli.proxy = Some(it.next().ok_or("--proxy wants a URL")?),
            "--no-proxy" => cli.no_proxy = true,
            "--stay" => cli.stay = true,
            "--user-agent" => cli.user_agent = Some(it.next().ok_or("--user-agent wants a string")?),
            "--version" | "-V" => cli.version = true,
            "--help" | "-h" => cli.help = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            _ => {
                if cli.url.is_some() {
                    return Err("only one URL".into());
                }
                cli.url = Some(a);
            }
        }
    }
    if !cli.version && !cli.help && cli.url.is_none() {
        return Err("usage: telepy-carrier [--tcp host:port] [--stay] [--proxy http://host:port | --no-proxy] [--user-agent UA] wss://host/ws/gateway/".into());
    }
    Ok(cli)
}

pub const USAGE: &str = "telepy-carrier: carries a device's SSH connection to Telepy (ssh ProxyCommand)\n\n\
usage: telepy-carrier [--tcp host:port] [--stay] [--proxy http://[user:pass@]host:port | --no-proxy]\n\
                      [--user-agent UA] wss://host/ws/gateway/\n\n\
  --tcp host:port   try Telepy's SSH port first (success = its SSH banner), the web port only when that fails;\n\
                    a working web port is remembered for 30 minutes, then the SSH port is tried first again;\n\
                    on the web port the SSH port is tried again for about 10 minutes, and once it answers\n\
                    the connection ends so ssh reconnects there\n\
  --stay            on the web port, stay there until the connection ends (a laptop's editor keeps its session);\n\
                    the default for ~/.ssh/telepy-carrier, the copy Telepy's install command puts on a computer\n\
  --proxy URL       go through this HTTP proxy (CONNECT); without it HTTPS_PROXY / ALL_PROXY and NO_PROXY apply\n\
  --no-proxy        ignore the proxy variables\n\
  --user-agent UA   the User-Agent of the WebSocket and the proxy's CONNECT (%XX escapes are decoded, so %20 is a\n\
                    space; inside an ssh ProxyCommand write %%20, ssh expands % first); without it\n\
                    TELEPY_USER_AGENT, else an ordinary desktop Chrome's\n\
  --version         print the version\n\n\
Everything ssh writes to stdin goes to Telepy; everything that comes back goes to stdout. The SSH inside is unchanged:\n\
the same keys, the same host-key check. Which way it took is written to stderr.\n\n\
Without a usable ssh on the device, `telepy-carrier tunnel` runs the reverse tunnel with its built-in SSH client and\n\
`telepy-carrier keygen` makes its key (see telepy-carrier tunnel --help).\n\n\
`telepy-carrier vpn-agent` is started by `telepy vpn --carrier` over an SSH session: it sends UDP, pings and looks\n\
names up for that VPN while the session lasts, through stdin / stdout only; it writes no files and needs no root.\n";

/// 要用哪個代理：`--no-proxy` 一律不；`--proxy` 指定；否則看環境變數（對網址的主機套 NO_PROXY）。
/// Which proxy to use: none with `--no-proxy`, `--proxy` when given, else the environment (NO_PROXY against the URL's host).
pub fn choose_proxy(cli: &Cli, url_host: &str) -> Result<Option<Proxy>, String> {
    proxy_choice(cli.no_proxy, cli.proxy.as_deref(), url_host)
}

/// 同上，給 `tunnel` 子指令用。/ The same, for the `tunnel` subcommand.
pub fn proxy_choice(no_proxy: bool, proxy: Option<&str>, url_host: &str) -> Result<Option<Proxy>, String> {
    if no_proxy {
        return Ok(None);
    }
    match proxy {
        Some(p) => Proxy::parse(p).map(Some).ok_or_else(|| format!("--proxy: not an http proxy URL: {p}")),
        None => Ok(Proxy::from_env(url_host)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 筆電那份（`.ssh` 裡的 telepy-carrier）不切回 SSH 的 port；裝置的、測試編出來的照舊。`--stay` 誰都能給。
    /// The laptop copy (telepy-carrier in `.ssh`) never cuts back; a device's or a test build's still does. `--stay` works for anyone.
    #[test]
    fn laptops_stay_on_the_web_port() {
        use std::path::Path;
        assert!(laptop_install(Path::new("/home/a/.ssh/telepy-carrier")));
        assert!(laptop_install(Path::new("C:\\Users\\a\\.ssh\\telepy-carrier.exe")) || cfg!(not(windows)), "a Windows path parses only on Windows");
        assert!(laptop_install(Path::new("/c/Users/a/.ssh/Telepy-Carrier.EXE")), "Windows names ignore case");
        assert!(!laptop_install(Path::new("/home/a/.ssh/Telepy-Carrier")), "the Unix name is exact");
        assert!(!laptop_install(Path::new("/home/a/.ssh/telepy-ab12cd34-ws.bin")), "a device's carrier");
        assert!(!laptop_install(Path::new("/etc/ssh/telepy-ab12cd34-ws.bin")));
        assert!(!laptop_install(Path::new("/repo/target/debug/telepy-carrier")), "a test build");
        assert!(laptop_install(Path::new("/c/Users/a/AppData/Local/telepy/telepy-carrier.exe")), "the Windows install's own folder");
        assert!(!laptop_install(Path::new("/home/a/src/telepy/telepy-carrier")), "a checkout named telepy is not it");
        assert!(!laptop_install(Path::new("/usr/local/bin/telepy-carrier")));
        let cli = parse_args(["--tcp", "h:1", "--stay", "wss://t/ws/gateway/"].map(String::from)).unwrap();
        assert!(cli.stay && cli.tcp.as_deref() == Some("h:1"));
        assert!(!parse_args(["wss://t/ws/gateway/".to_string()]).unwrap().stay);
    }

    #[test]
    fn proxy_urls_parse_with_defaults_and_auth() {
        assert_eq!(Proxy::parse("http://proxy.corp:3128"), Some(Proxy { host: "proxy.corp".into(), port: 3128, auth: None }));
        assert_eq!(Proxy::parse("proxy.corp:8080").unwrap().port, 8080);
        assert_eq!(Proxy::parse("http://proxy.corp").unwrap().port, 80);
        let p = Proxy::parse("http://al%40ice:s%3Acret@10.0.0.9:3128").unwrap();
        assert_eq!(p.auth, Some(("al@ice".into(), "s:cret".into())));
        assert_eq!(Proxy::parse("socks5://h:1080"), None);
        assert_eq!(Proxy::parse(""), None);
    }

    #[test]
    fn no_proxy_follows_curls_rule() {
        assert!(no_proxy_matches("*", "anything"));
        assert!(no_proxy_matches("localhost,.corp.example", "telepy.corp.example"));
        assert!(no_proxy_matches("corp.example", "corp.example"));
        assert!(no_proxy_matches("corp.example", "a.corp.example"));
        assert!(!no_proxy_matches("corp.example", "notcorp.example"));
        assert!(no_proxy_matches("127.0.0.1, 10.0.0.0", "127.0.0.1"));
        assert!(no_proxy_matches("telepy.example:443", "telepy.example"));
        assert!(!no_proxy_matches("", "x"));
    }

    #[test]
    fn connect_answers_are_read_by_status() {
        assert_eq!(connect_status("HTTP/1.1 200 Connection established\r\nProxy-Agent: x\r\n\r\n"), Some(200));
        assert_eq!(connect_status("HTTP/1.0 407 Proxy Authentication Required\r\n\r\n"), Some(407));
        assert_eq!(connect_status("SSH-2.0-OpenSSH\r\n"), None);
    }

    #[test]
    fn banners_may_follow_other_lines() {
        assert!(has_banner(b"SSH-2.0-russh\r\n"));
        assert!(has_banner(b"welcome\nSSH-2.0-x\r\n"));
        assert!(!has_banner(b"HTTP/1.1 400 Bad Request\r\n"));
        assert!(!has_banner(b"SSH"));
    }

    #[test]
    fn memory_is_per_route_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let a = memory_path(dir.path(), "h:24242", "wss://h/ws/gateway/", "501");
        let b = memory_path(dir.path(), "h:24242", "wss://other/ws/gateway/", "501");
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_str().unwrap().starts_with("telepy-ws-"));
        std::fs::write(&a, "1000 websocket\n").unwrap();
        assert!(remembers_ws_at(&a, 1000 + 1799));
        assert!(!remembers_ws_at(&a, 1000 + 1800));
        assert!(!remembers_ws_at(&b, 1000));
        std::fs::write(&a, "garbage").unwrap();
        assert!(!remembers_ws_at(&a, 1000));
    }

    #[test]
    fn the_ssh_port_is_tried_again_on_a_schedule() {
        let secs = |v: Vec<Duration>| v.iter().map(|d| d.as_secs()).collect::<Vec<_>>();
        assert_eq!(secs(retry_schedule(None)), RETRY_SSH_PORT.to_vec());
        assert!(RETRY_SSH_PORT.iter().sum::<u64>() <= 15 * 60, "only the first minutes of a connection");
        assert_eq!(secs(retry_schedule(Some("1, 2,3"))), vec![1, 2, 3]);
        assert!(retry_schedule(Some("off")).is_empty());
        assert_eq!(secs(retry_schedule(Some(""))), RETRY_SSH_PORT.to_vec());
        assert_eq!(secs(retry_schedule(Some("1,x"))), RETRY_SSH_PORT.to_vec(), "unreadable = the default");
    }

    #[tokio::test]
    async fn with_half_closes_agreed_the_answer_arrives_after_this_side_finished() {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let (near, far) = tokio::io::duplex(1 << 16);
        let ws = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(far, Role::Server, None).await;
        // 程式那頭：送出問題、關掉送出端，然後等答案。/ The program's side: it sends its question, shuts its sending side, then waits for the answer.
        let (mut program, relay_end) = tokio::io::duplex(1 << 16);
        let (relay_in, relay_out) = tokio::io::split(relay_end);
        let relay = tokio::spawn(relay_ws_half_close(ws, relay_in, relay_out, Duration::from_secs(30)));
        program.write_all(b"question").await.unwrap();
        program.shutdown().await.unwrap();
        // 伺服器：收到問題，然後是空的 frame（不是 Close）。/ The server gets the question, then an empty frame (not a Close).
        let mut got = Vec::new();
        loop {
            match tokio::time::timeout(Duration::from_secs(5), server.next()).await.unwrap() {
                Some(Ok(Message::Binary(b))) if b.is_empty() => break,
                Some(Ok(Message::Binary(b))) => got.extend_from_slice(&b),
                other => panic!("a Close (or worse) where the empty frame was due: {other:?}"),
            }
        }
        assert_eq!(got, b"question");
        // 這時才回答，再說自己也講完了。/ Only now it answers, and then says it has finished too.
        server.send(Message::Binary(b"answer".to_vec().into())).await.unwrap();
        server.send(Message::Binary(Vec::new().into())).await.unwrap();
        let mut answer = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), program.read_to_end(&mut answer)).await.unwrap().unwrap();
        assert_eq!(answer, b"answer", "the answer reached the program, followed by the end");
        // 兩頭都講完了：這頭送出真的 Close。/ Both sides finished: this side sends the real Close.
        assert!(matches!(tokio::time::timeout(Duration::from_secs(5), server.next()).await.unwrap(), Some(Ok(Message::Close(_)))));
        relay.await.unwrap();
    }

    #[tokio::test]
    async fn after_a_half_close_a_silent_other_side_is_waited_for_only_so_long() {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let (near, far) = tokio::io::duplex(1 << 16);
        let ws = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        let (out, _held) = tokio::io::duplex(64);
        let started = std::time::Instant::now();
        let done = tokio::time::timeout(Duration::from_secs(5), relay_ws_half_close(ws, tokio::io::empty(), out, Duration::from_millis(600))).await;
        assert!(done.is_ok(), "it waited for an answer that never came");
        assert!(started.elapsed() >= Duration::from_millis(600));
        drop(far);
    }

    #[tokio::test]
    async fn a_relay_whose_reader_ended_does_not_wait_for_the_other_side_for_good() {
        use tokio_tungstenite::tungstenite::protocol::Role;
        // 對方收下了 WebSocket，可是什麼都不讀、不回、也不關。/ The other side holds the WebSocket but reads nothing, answers nothing and never closes.
        let (near, far) = tokio::io::duplex(1 << 16);
        let ws = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        let (out, _held) = tokio::io::duplex(64);
        let started = std::time::Instant::now();
        // 這頭一開始就讀到結尾（程式關了連線）。/ This side reads its end at once (the program closed the connection).
        let done = tokio::time::timeout(CLOSE_LINGER.saturating_add(Duration::from_secs(4)), relay_ws_io(ws, tokio::io::empty(), out)).await;
        assert!(done.is_ok(), "it waited for an answer to its Close that never came");
        assert!(started.elapsed() >= CLOSE_LINGER, "the other side still gets {CLOSE_LINGER:?} for what is on its way");
        drop(far);
    }

    #[tokio::test]
    async fn the_ssh_port_counts_as_back_only_with_a_banner() {
        // 先是只會回 HTTP 的 port（像只轉網頁的代理）：不算；換成會回 banner 的就算。
        // First a port that answers HTTP (like a web-only proxy): not back; one that sends a banner: back.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let answers = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = answers.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let first = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
                let _ = s.write_all(if first { b"HTTP/1.1 400 Bad Request\r\n\r\n".as_slice() } else { b"SSH-2.0-test\r\n".as_slice() }).await;
            }
        });
        let ms = |v: &[u64]| v.iter().map(|m| Duration::from_millis(*m)).collect::<Vec<_>>();
        tokio::time::timeout(Duration::from_secs(5), ssh_port_back("127.0.0.1", port, None, &ms(&[10, 10]))).await.expect("back on the second try");
        assert_eq!(answers.load(std::sync::atomic::Ordering::SeqCst), 2);
        // 一直不通：不回來。/ Never answering: never returns.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(tokio::time::timeout(Duration::from_millis(300), ssh_port_back("127.0.0.1", closed, None, &ms(&[10, 10]))).await.is_err());
    }

    #[test]
    fn user_agents_are_decoded_trimmed_and_kept_to_one_line() {
        assert_eq!(parse_user_agent("Mozilla/5.0%20(X11%3B%20Linux)").unwrap().as_deref(), Some("Mozilla/5.0 (X11; Linux)"));
        assert_eq!(parse_user_agent("  Acme/1 ").unwrap().as_deref(), Some("Acme/1"));
        assert_eq!(parse_user_agent("100%25%20sure").unwrap().as_deref(), Some("100% sure"));
        assert_eq!(parse_user_agent("").unwrap(), None);
        assert_eq!(parse_user_agent("%20%20").unwrap(), None);
        assert!(parse_user_agent("a%0D%0AX-Extra:%201").is_err(), "no header smuggling");
        assert!(parse_user_agent("caf\u{e9}").is_err());
        assert!(parse_user_agent("50%").is_err() && parse_user_agent("%zz").is_err());
        assert!(parse_user_agent(&"a".repeat(USER_AGENT_MAX + 1)).is_err());
        assert!(parse_user_agent(&"a".repeat(USER_AGENT_MAX)).is_ok());
        assert!(DEFAULT_USER_AGENT.starts_with("Mozilla/5.0 ") && parse_user_agent(DEFAULT_USER_AGENT).unwrap().as_deref() == Some(DEFAULT_USER_AGENT));
        let c = parse_args(["--user-agent", "Acme%2F1", "wss://x/"].map(String::from)).unwrap();
        assert_eq!(c.user_agent.as_deref(), Some("Acme%2F1"));
        assert!(parse_args(["wss://x/", "--user-agent"].map(String::from)).is_err());
    }

    #[test]
    fn arguments() {
        let c = parse_args(["--tcp", "ssh.example:24242", "wss://telepy.example/ws/gateway/"].map(String::from)).unwrap();
        assert_eq!(c.tcp.as_deref(), Some("ssh.example:24242"));
        assert_eq!(c.url.as_deref(), Some("wss://telepy.example/ws/gateway/"));
        assert!(parse_args(["--version"].map(String::from)).unwrap().version);
        assert!(parse_args(Vec::<String>::new()).is_err());
        assert!(parse_args(["--bogus", "wss://x/"].map(String::from)).is_err());
        assert!(parse_args(["wss://x/", "wss://y/"].map(String::from)).is_err());
        let c = parse_args(["--proxy", "http://p:3128", "--no-proxy", "ws://x/"].map(String::from)).unwrap();
        assert!(choose_proxy(&c, "x").unwrap().is_none(), "--no-proxy wins");
        let c = parse_args(["--proxy", "socks5://p:1080", "ws://x/"].map(String::from)).unwrap();
        assert!(choose_proxy(&c, "x").is_err());
        assert_eq!(split_host_port("[::1]:22"), Some(("::1".into(), 22)));
        assert_eq!(split_host_port("h:x"), None);
        assert_eq!(ws_endpoint("wss://telepy.example/ws/gateway/").unwrap(), ("telepy.example".into(), 443, true));
        assert_eq!(ws_endpoint("ws://127.0.0.1:8787/ws/gateway/").unwrap(), ("127.0.0.1".into(), 8787, false));
        assert!(ws_endpoint("https://x/").is_err());
    }
}
