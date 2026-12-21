//! `telepy-carrier vpn-agent`：`telepy vpn --carrier` 時在裝置上、經 SSH 的 stdin / stdout 幫忙做 SSH 的 TCP 轉送
//! 做不到的事——送 UDP、ping、用裝置自己的方式查名稱。只活在那一條 SSH 連線裡：不寫檔、不需要 root、stdin 一關就結束。
//! 能做的只是登入的帳號本來就能做的事（跟 `ssh -D` 一樣）。TCP 連線也可以經它走（[`crate::flow`]）：所有連線都是同一條
//! SSH 連線裡的 frame，不佔 ssh 的轉送名額，什麼時候放掉也由 `telepy vpn` 決定。
//!
//! 協定（兩端都是這個模組）：agent 先寫一行 `TELEPY-AGENT 1\n`，之後是一筆筆 frame：`[u32 長度][u8 種類][內容]`，
//! 長度 = 種類 + 內容的位元組數，大端序。
//!
//! `telepy-carrier vpn-agent`: on the device, over the SSH session's stdin / stdout, it does for `telepy vpn --carrier`
//! what SSH's TCP forwarding can't — send UDP, ping, look names up the device's own way. It lives only inside that SSH
//! session: no files, no root, it ends when stdin closes. It can only do what the logged-in account could anyway (like
//! `ssh -D`). TCP connections can go through it too ([`crate::flow`]): every one is frames inside the same SSH session,
//! takes none of ssh's forwarding slots, and is let go when `telepy vpn` says so.
//!
//! Protocol (both ends use this module): the agent first writes the line `TELEPY-AGENT 1\n`, then frames:
//! `[u32 length][u8 kind][body]`, length = kind + body bytes, big-endian.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, Notify, Semaphore};

use crate::flow::{self, FromPeer};
use crate::Locked;

/// agent 開頭寫的那一行。/ The line the agent starts with.
pub const HELLO_LINE: &str = "TELEPY-AGENT 1";
/// 找不到可用的 carrier 時，裝置上的小腳本寫的那一行。/ The line the device-side script writes when no usable carrier is found.
pub const NONE_LINE: &str = "TELEPY-AGENT-NONE";
/// 一筆 frame 最多多大（UDP 封包最大 64 KiB）。/ The largest frame (a UDP datagram is at most 64 KiB).
pub const MAX_FRAME: usize = 70_000;
/// UDP 流：程式那頭多久沒再送出封包就關（NAT 的做法：只有往外送的封包才延長對應，RFC 4787）。
/// A UDP flow closes once the program's side has sent nothing for this long (what a NAT does: only outbound packets
/// keep a mapping alive, RFC 4787).
pub const UDP_IDLE: Duration = Duration::from_secs(120);
/// 問 DNS 的流（目的地 port 53）：一問一答就結束了，不必佔兩分鐘。/ A flow to a DNS server (port 53): one question, one answer, no need to keep it two minutes.
pub const UDP_IDLE_DNS: Duration = Duration::from_secs(10);
/// 裝置連一個 TCP 目的地最多等多久。/ How long the device may take to connect to a TCP destination.
pub const TCP_CONNECT_WAIT: Duration = Duration::from_secs(20);
/// 同時查幾個名稱（每個佔一條會卡住的執行緒）。/ How many names are looked up at once (each takes a blocking thread).
pub const LOOKUPS_AT_ONCE: usize = 8;

/// `TcpOpened` 的結果。/ What `TcpOpened` says.
pub const TCP_OK: u8 = 0;
pub const TCP_REFUSED: u8 = 1;
pub const TCP_UNREACHABLE: u8 = 2;
pub const TCP_TIMED_OUT: u8 = 3;
/// 裝置上這個 agent 開不出更多 socket 了。/ The agent on the device can't open another socket.
pub const TCP_FULL: u8 = 4;
pub const TCP_FAILED: u8 = 5;

/// 一個流多久沒往外送就關。/ How long a flow may send nothing before it closes.
pub fn udp_idle(to_port: u16) -> Duration {
    if to_port == 53 {
        UDP_IDLE_DNS
    } else {
        UDP_IDLE
    }
}

/// 連不上的原因 → `TcpOpened` 的結果。/ Why a connection failed, as a `TcpOpened` result.
pub fn tcp_status(e: &std::io::Error) -> u8 {
    use std::io::ErrorKind;
    if crate::out_of_files(e) {
        return TCP_FULL;
    }
    match e.kind() {
        ErrorKind::ConnectionRefused => TCP_REFUSED,
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => TCP_UNREACHABLE,
        ErrorKind::TimedOut => TCP_TIMED_OUT,
        _ => TCP_FAILED,
    }
}

/// 這個 agent 同時最多開幾個 socket（UDP 流加 TCP 連線）：這個程序能開的檔案數（調高之後）留 64 個給自己，
/// 最多 4096。/ How many sockets (UDP flows plus TCP connections) the agent holds at once: the files this process may
/// open (after raising the limit) less 64 for itself, 4096 at most.
pub fn max_sockets(open_files: Option<u64>) -> usize {
    open_files.map_or(4096, |n| usize::try_from(n.saturating_sub(64)).unwrap_or(usize::MAX)).clamp(32, 4096)
}
/// 等 ping 回覆多久。/ How long a ping waits for its reply.
pub const PING_WAIT: Duration = Duration::from_secs(3);

/// ping 的結果。/ A ping's outcome.
pub const PONG_OK: u8 = 0;
pub const PONG_TIMEOUT: u8 = 1;
/// 這個帳號在裝置上不能 ping（Linux 的 net.ipv4.ping_group_range）。/ This account may not ping there.
pub const PONG_NOT_ALLOWED: u8 = 2;
pub const PONG_FAILED: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// agent → telepy：版本、能不能 ping、會不會帶 TCP 連線。/ agent → telepy: version, whether it may ping, whether it carries TCP connections.
    Hello { version: String, ping: bool, tcp: bool },
    /// telepy → agent：從這個流送一個 UDP 封包。/ telepy → agent: send a UDP datagram on this flow.
    UdpOut { flow: u32, to: SocketAddrV4, data: Vec<u8> },
    /// agent → telepy：這個流收到一個 UDP 封包。/ agent → telepy: this flow received a datagram.
    UdpIn { flow: u32, from: SocketAddrV4, data: Vec<u8> },
    /// 流結束（任一方）。/ A flow ended (either side).
    Close { flow: u32 },
    Ping { id: u32, to: Ipv4Addr, seq: u16, data: Vec<u8> },
    Pong { id: u32, status: u8 },
    Resolve { id: u32, name: String },
    Resolved { id: u32, ips: Vec<Ipv4Addr> },
    /// telepy → agent：從裝置開一條 TCP 連線。只送給 `Hello` 說會帶的 agent（舊的不認得）。
    /// telepy → agent: open a TCP connection from the device. Only sent to an agent whose `Hello` said it carries them (an older one does not know it).
    TcpOpen { flow: u32, to: SocketAddrV4 },
    /// agent → telepy：開好了沒有（`TCP_*`）。/ agent → telepy: whether it opened (`TCP_*`).
    TcpOpened { flow: u32, status: u8 },
    /// 這條連線的資料（[`crate::flow`]）。/ Data of this connection ([`crate::flow`]).
    TcpData { flow: u32, data: Vec<u8> },
    /// 這一頭講完了。/ This end has finished.
    TcpEof { flow: u32 },
    /// 對方可以再送這麼多位元組。/ The other end may send this many more bytes.
    TcpWindow { flow: u32, credit: u32 },
}

const K_HELLO: u8 = 1;
const K_UDP_OUT: u8 = 2;
const K_UDP_IN: u8 = 3;
const K_CLOSE: u8 = 4;
const K_PING: u8 = 5;
const K_PONG: u8 = 6;
const K_RESOLVE: u8 = 7;
const K_RESOLVED: u8 = 8;
const K_TCP_OPEN: u8 = 9;
const K_TCP_OPENED: u8 = 10;
const K_TCP_DATA: u8 = 11;
const K_TCP_EOF: u8 = 12;
const K_TCP_WINDOW: u8 = 13;

fn put_addr(out: &mut Vec<u8>, a: &SocketAddrV4) {
    out.extend_from_slice(&a.ip().octets());
    out.extend_from_slice(&a.port().to_be_bytes());
}

pub fn encode(f: &Frame) -> Vec<u8> {
    let mut b = Vec::new();
    match f {
        Frame::Hello { version, ping, tcp } => {
            b.push(K_HELLO);
            // 一個位元組的旗標：bit 0 = ping、bit 1 = TCP。舊的 telepy 只看「是不是 0」：不能 ping 卻會帶 TCP 的 agent
            // 在它眼中是「能 ping」，它送來的 ping 會得到 `PONG_NOT_ALLOWED`，照樣說得清楚。
            // One byte of flags: bit 0 = ping, bit 1 = TCP. An older telepy only asks "is it 0": an agent that may not
            // ping but carries TCP looks like one that may, and its pings get `PONG_NOT_ALLOWED`, which it explains anyway.
            b.push(u8::from(*ping) | (u8::from(*tcp) << 1));
            b.extend_from_slice(version.as_bytes());
        }
        Frame::UdpOut { flow, to, data } => {
            b.push(K_UDP_OUT);
            b.extend_from_slice(&flow.to_be_bytes());
            put_addr(&mut b, to);
            b.extend_from_slice(data);
        }
        Frame::UdpIn { flow, from, data } => {
            b.push(K_UDP_IN);
            b.extend_from_slice(&flow.to_be_bytes());
            put_addr(&mut b, from);
            b.extend_from_slice(data);
        }
        Frame::Close { flow } => {
            b.push(K_CLOSE);
            b.extend_from_slice(&flow.to_be_bytes());
        }
        Frame::Ping { id, to, seq, data } => {
            b.push(K_PING);
            b.extend_from_slice(&id.to_be_bytes());
            b.extend_from_slice(&to.octets());
            b.extend_from_slice(&seq.to_be_bytes());
            b.extend_from_slice(data);
        }
        Frame::Pong { id, status } => {
            b.push(K_PONG);
            b.extend_from_slice(&id.to_be_bytes());
            b.push(*status);
        }
        Frame::Resolve { id, name } => {
            b.push(K_RESOLVE);
            b.extend_from_slice(&id.to_be_bytes());
            b.extend_from_slice(name.as_bytes());
        }
        Frame::Resolved { id, ips } => {
            b.push(K_RESOLVED);
            b.extend_from_slice(&id.to_be_bytes());
            for ip in ips.iter().take(32) {
                b.extend_from_slice(&ip.octets());
            }
        }
        Frame::TcpOpen { flow, to } => {
            b.push(K_TCP_OPEN);
            b.extend_from_slice(&flow.to_be_bytes());
            put_addr(&mut b, to);
        }
        Frame::TcpOpened { flow, status } => {
            b.push(K_TCP_OPENED);
            b.extend_from_slice(&flow.to_be_bytes());
            b.push(*status);
        }
        Frame::TcpData { flow, data } => {
            b.push(K_TCP_DATA);
            b.extend_from_slice(&flow.to_be_bytes());
            b.extend_from_slice(data);
        }
        Frame::TcpEof { flow } => {
            b.push(K_TCP_EOF);
            b.extend_from_slice(&flow.to_be_bytes());
        }
        Frame::TcpWindow { flow, credit } => {
            b.push(K_TCP_WINDOW);
            b.extend_from_slice(&flow.to_be_bytes());
            b.extend_from_slice(&credit.to_be_bytes());
        }
    }
    let mut out = (b.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&b);
    out
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i.saturating_add(4))?.try_into().ok()?))
}

fn addr_at(b: &[u8], i: usize) -> Option<SocketAddrV4> {
    let ip = Ipv4Addr::new(*b.get(i)?, *b.get(i.saturating_add(1))?, *b.get(i.saturating_add(2))?, *b.get(i.saturating_add(3))?);
    Some(SocketAddrV4::new(ip, u16::from_be_bytes([*b.get(i.saturating_add(4))?, *b.get(i.saturating_add(5))?])))
}

/// 從緩衝區讀一筆 frame：`Ok(None)` = 還不夠；`Err` = 壞掉的資料（連線該斷）。
/// Read one frame from the buffer: `Ok(None)` = not enough yet; `Err` = broken data (the connection should end).
pub fn decode(buf: &[u8]) -> Result<Option<(Frame, usize)>, String> {
    let Some(len) = u32_at(buf, 0) else { return Ok(None) };
    let len = len as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(format!("frame of {len} bytes"));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let Some(b) = buf.get(4..4usize.saturating_add(len)) else { return Ok(None) };
    let Some(&kind) = b.first() else { return Ok(None) };
    let bad = || format!("short frame of kind {kind}");
    let f = match kind {
        K_HELLO => {
            let flags = *b.get(1).ok_or_else(bad)?;
            Frame::Hello { ping: flags & 1 != 0, tcp: flags & 2 != 0, version: String::from_utf8_lossy(b.get(2..).unwrap_or_default()).into_owned() }
        }
        K_UDP_OUT | K_UDP_IN => {
            let flow = u32_at(b, 1).ok_or_else(bad)?;
            let a = addr_at(b, 5).ok_or_else(bad)?;
            let data = b.get(11..).unwrap_or_default().to_vec();
            if kind == K_UDP_OUT {
                Frame::UdpOut { flow, to: a, data }
            } else {
                Frame::UdpIn { flow, from: a, data }
            }
        }
        K_CLOSE => Frame::Close { flow: u32_at(b, 1).ok_or_else(bad)? },
        K_PING => {
            let id = u32_at(b, 1).ok_or_else(bad)?;
            let to = addr_at(b, 5).ok_or_else(bad)?;
            Frame::Ping { id, to: *to.ip(), seq: to.port(), data: b.get(11..).unwrap_or_default().to_vec() }
        }
        K_PONG => Frame::Pong { id: u32_at(b, 1).ok_or_else(bad)?, status: *b.get(5).ok_or_else(bad)? },
        K_RESOLVE => Frame::Resolve { id: u32_at(b, 1).ok_or_else(bad)?, name: String::from_utf8_lossy(b.get(5..).ok_or_else(bad)?).into_owned() },
        K_RESOLVED => {
            let id = u32_at(b, 1).ok_or_else(bad)?;
            let ips = b.get(5..).ok_or_else(bad)?.as_chunks::<4>().0.iter().map(|c| Ipv4Addr::from(*c)).collect();
            Frame::Resolved { id, ips }
        }
        K_TCP_OPEN => Frame::TcpOpen { flow: u32_at(b, 1).ok_or_else(bad)?, to: addr_at(b, 5).ok_or_else(bad)? },
        K_TCP_OPENED => Frame::TcpOpened { flow: u32_at(b, 1).ok_or_else(bad)?, status: *b.get(5).ok_or_else(bad)? },
        K_TCP_DATA => Frame::TcpData { flow: u32_at(b, 1).ok_or_else(bad)?, data: b.get(5..).unwrap_or_default().to_vec() },
        K_TCP_EOF => Frame::TcpEof { flow: u32_at(b, 1).ok_or_else(bad)? },
        K_TCP_WINDOW => Frame::TcpWindow { flow: u32_at(b, 1).ok_or_else(bad)?, credit: u32_at(b, 5).ok_or_else(bad)? },
        k => return Err(format!("unknown frame kind {k}")),
    };
    Ok(Some((f, 4 + len)))
}

/// 名稱看起來像不像主機名稱（只讓這種去查）。/ Whether a name looks like a host name (only those are looked up).
pub fn plausible_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 253 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

/// ICMP echo request（給 ICMP datagram socket；識別碼由核心填）。/ An ICMP echo request (for an ICMP datagram socket).
pub fn echo_request(seq: u16, data: &[u8]) -> Vec<u8> {
    let mut m = vec![8u8, 0, 0, 0, 0, 0];
    m.extend_from_slice(&seq.to_be_bytes());
    m.extend_from_slice(data);
    let c = checksum(&m);
    if let Some(slot) = m.get_mut(2..4) {
        slot.copy_from_slice(&c.to_be_bytes());
    }
    m
}

/// 從 ICMP datagram socket 收到的東西裡找 echo reply 的序號（macOS 會連 IP 標頭一起給）。
/// The echo reply's sequence number in what an ICMP datagram socket returned (macOS includes the IP header).
pub fn echo_reply_seq(got: &[u8]) -> Option<u16> {
    let m = match got.first() {
        Some(b) if b >> 4 == 4 => got.get(usize::from(b & 0x0f) * 4..)?,
        _ => got,
    };
    match m {
        [0, _, _, _, _, _, hi, lo, ..] => Some(u16::from_be_bytes([*hi, *lo])),
        _ => None,
    }
}

fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data.chunks(2).map(|c| u32::from(u16::from_be_bytes([*c.first().unwrap_or(&0), *c.get(1).unwrap_or(&0)]))).sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff).saturating_add(sum >> 16);
    }
    !(sum as u16)
}

/// 開一個 ICMP datagram socket（不用 root；Linux 看 net.ipv4.ping_group_range，macOS 都行）。
/// Open an ICMP datagram socket (no root; Linux checks net.ipv4.ping_group_range, macOS allows it).
#[cfg(unix)]
fn icmp_socket() -> std::io::Result<UdpSocket> {
    use std::os::fd::FromRawFd;
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, libc::IPPROTO_ICMP) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let std_sock = unsafe { std::net::UdpSocket::from_raw_fd(fd) };
    std_sock.set_nonblocking(true)?;
    UdpSocket::from_std(std_sock)
}

#[cfg(not(any(unix, windows)))]
fn icmp_socket() -> std::io::Result<UdpSocket> {
    Err(std::io::Error::other("ping isn't available here"))
}

/// 這台能不能 ping。/ Whether this machine can ping.
#[cfg(not(windows))]
fn can_ping() -> bool {
    icmp_socket().is_ok()
}

/// Windows：IP Helper 的 ICMP（`IcmpSendEcho`）不用系統管理員。/ Windows: IP Helper's ICMP (`IcmpSendEcho`) needs no administrator.
#[cfg(windows)]
fn can_ping() -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::{IcmpCloseHandle, IcmpCreateFile};
    // SAFETY: IcmpCreateFile takes nothing and returns a handle (INVALID_HANDLE_VALUE on failure) closed right here.
    unsafe {
        let h = IcmpCreateFile();
        if h.is_null() || h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return false;
        }
        IcmpCloseHandle(h);
    }
    true
}

/// Windows：一次 echo，在 blocking 的執行緒裡（`IcmpSendEcho` 會等到回覆或逾時）。/ Windows: one echo on a blocking
/// thread (`IcmpSendEcho` waits for the reply or the timeout).
#[cfg(windows)]
async fn ping_once(to: Ipv4Addr, _seq: u16, data: &[u8]) -> u8 {
    let data = data.to_vec();
    tokio::task::spawn_blocking(move || icmp_echo(to, &data)).await.unwrap_or(PONG_FAILED)
}

#[cfg(windows)]
fn icmp_echo(to: Ipv4Addr, data: &[u8]) -> u8 {
    use windows_sys::Win32::NetworkManagement::IpHelper::{IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY};
    // IP_REQ_TIMED_OUT：沒有回覆。/ No reply in time.
    const TIMED_OUT: u32 = 11010;
    let Ok(len) = u16::try_from(data.len()) else { return PONG_FAILED };
    // 回覆區：一個 ICMP_ECHO_REPLY、回來的資料、8 位元組的 ICMP 錯誤，再留一點。/ The reply buffer: one ICMP_ECHO_REPLY,
    // the data that comes back, 8 bytes of an ICMP error, and some room.
    let mut reply = vec![0u8; std::mem::size_of::<ICMP_ECHO_REPLY>().saturating_add(data.len()).saturating_add(8).saturating_add(64)];
    let Ok(reply_len) = u32::try_from(reply.len()) else { return PONG_FAILED };
    let wait = u32::try_from(PING_WAIT.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: the handle is checked and closed here; the data and reply pointers come with their exact lengths and
    // live until the call returns; the reply is read unaligned only when the call says it wrote one.
    unsafe {
        let h = IcmpCreateFile();
        if h.is_null() || h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return PONG_NOT_ALLOWED;
        }
        let n = IcmpSendEcho(h, u32::from_ne_bytes(to.octets()), data.as_ptr().cast(), len, std::ptr::null(), reply.as_mut_ptr().cast(), reply_len, wait);
        let err = windows_sys::Win32::Foundation::GetLastError();
        IcmpCloseHandle(h);
        if n == 0 {
            return if err == TIMED_OUT { PONG_TIMEOUT } else { PONG_FAILED };
        }
        let r: ICMP_ECHO_REPLY = std::ptr::read_unaligned(reply.as_ptr().cast());
        match r.Status {
            0 => PONG_OK,
            TIMED_OUT => PONG_TIMEOUT,
            _ => PONG_FAILED,
        }
    }
}

#[cfg(not(windows))]
async fn ping_once(to: Ipv4Addr, seq: u16, data: &[u8]) -> u8 {
    let sock = match icmp_socket() {
        Ok(s) => s,
        Err(e) if matches!(e.raw_os_error(), Some(code) if code == libc_eacces() || code == libc_eperm()) => return PONG_NOT_ALLOWED,
        Err(_) => return PONG_FAILED,
    };
    if sock.send_to(&echo_request(seq, data), SocketAddr::from((to, 0))).await.is_err() {
        return PONG_FAILED;
    }
    let mut buf = vec![0u8; 2048];
    let wait = async {
        loop {
            match sock.recv_from(&mut buf).await {
                Ok((n, _)) if echo_reply_seq(buf.get(..n).unwrap_or_default()) == Some(seq) => return PONG_OK,
                Ok(_) => continue,
                Err(_) => return PONG_FAILED,
            }
        }
    };
    tokio::time::timeout(PING_WAIT, wait).await.unwrap_or(PONG_TIMEOUT)
}

#[cfg(unix)]
fn libc_eacces() -> i32 {
    libc::EACCES
}
#[cfg(unix)]
fn libc_eperm() -> i32 {
    libc::EPERM
}
#[cfg(not(any(unix, windows)))]
fn libc_eacces() -> i32 {
    -1
}
#[cfg(not(any(unix, windows)))]
fn libc_eperm() -> i32 {
    -1
}

/// 一個 UDP 流：它的 socket、程式那頭最後一次往外送的時刻（`Device.started` 之後的毫秒數）、叫它結束的訊號。
/// A UDP flow: its socket, when the program's side last sent on it (milliseconds since `Device.started`), and the signal that ends it.
struct UdpFlow {
    sock: Arc<UdpSocket>,
    last_out: Arc<AtomicU64>,
    stop: Arc<Notify>,
}

/// agent 手上的東西。/ What the agent holds.
struct Device {
    tx: mpsc::Sender<Frame>,
    started: Instant,
    udp: Mutex<HashMap<u32, UdpFlow>>,
    tcp: Mutex<HashMap<u32, mpsc::UnboundedSender<FromPeer>>>,
    limits: Limits,
    lookups: Arc<Semaphore>,
}

/// agent 的上限（測試會給小一點的）。/ The agent's limits (tests give smaller ones).
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// 同時最多幾個 socket（[`max_sockets`]）。/ The most sockets at once ([`max_sockets`]).
    pub max_sockets: usize,
    /// 一般的 UDP 流、問 DNS 的流各多久沒往外送就關（[`udp_idle`]）。/ How long an ordinary UDP flow and one to a DNS server may send nothing ([`udp_idle`]).
    pub udp_idle: Duration,
    pub udp_idle_dns: Duration,
}

impl Limits {
    /// 這個程序實際用的：把能開的檔案數調到系統允許的上限，再照它定。/ What this process really uses: the open-file limit raised to what the system allows, and the rest set from it.
    pub fn of_this_process() -> Limits {
        Limits { max_sockets: max_sockets(crate::raise_open_files()), udp_idle: UDP_IDLE, udp_idle_dns: UDP_IDLE_DNS }
    }

    fn idle(&self, to_port: u16) -> Duration {
        if udp_idle(to_port) == UDP_IDLE_DNS {
            self.udp_idle_dns
        } else {
            self.udp_idle
        }
    }
}

impl Device {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn held(&self) -> usize {
        self.udp.locked().len().saturating_add(self.tcp.locked().len())
    }

    /// 滿了的時候讓出一個位子：關掉最久沒往外送的那個 UDP 流（TCP 連線不動）。回 true = 有位子了。
    /// Make room when full: close the UDP flow that has sent nothing the longest (TCP connections are never touched). True = there is room.
    fn make_room(&self) -> bool {
        if self.held() < self.limits.max_sockets {
            return true;
        }
        let mut udp = self.udp.locked();
        let Some(oldest) = udp.iter().min_by_key(|(_, f)| f.last_out.load(Ordering::Relaxed)).map(|(id, _)| *id) else { return false };
        if let Some(gone) = udp.remove(&oldest) {
            gone.stop.notify_one();
        }
        true
    }
}

/// 在 stdin / stdout 上跑 agent，直到 stdin 關掉。/ Run the agent over stdin / stdout until stdin closes.
pub async fn serve<R, W>(input: R, output: W, version: &str) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_with(input, output, version, Limits::of_this_process()).await
}

/// 同上，上限由呼叫的人給。/ The same, with the limits given by the caller.
pub async fn serve_with<R, W>(input: R, mut output: W, version: &str, limits: Limits) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::channel::<Frame>(256);
    output.write_all(format!("{HELLO_LINE}\n").as_bytes()).await?;
    let can_ping = can_ping();
    output.write_all(&encode(&Frame::Hello { version: version.to_string(), ping: can_ping, tcp: true })).await?;
    output.flush().await?;
    let writer = tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            if output.write_all(&encode(&f)).await.is_err() {
                break;
            }
            // 後面還有排著的就先不 flush：大量資料時少很多次系統呼叫。/ No flush while more is queued: far fewer system calls under load.
            if rx.is_empty() && output.flush().await.is_err() {
                break;
            }
        }
    });
    let device = Arc::new(Device { tx, started: Instant::now(), udp: Mutex::new(HashMap::new()), tcp: Mutex::new(HashMap::new()), limits, lookups: Arc::new(Semaphore::new(LOOKUPS_AT_ONCE)) });
    let mut input = BufReader::new(input);
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 65536];
    loop {
        let n = input.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        let mut used_all: usize = 0;
        loop {
            match decode(buf.get(used_all..).unwrap_or_default()) {
                Ok(Some((f, used))) => {
                    used_all = used_all.saturating_add(used);
                    handle(f, &device).await;
                }
                Ok(None) => break,
                Err(e) => return Err(std::io::Error::other(e)),
            }
        }
        buf.drain(..used_all.min(buf.len()));
    }
    writer.abort();
    Ok(())
}

/// 一個新的 UDP 流：開 socket、收它的回覆，程式那頭 [`udp_idle`] 沒再送就關。
/// A new UDP flow: open its socket and receive its replies; it closes once the program's side has sent nothing for [`udp_idle`].
async fn open_udp(device: &Arc<Device>, flow: u32, to: SocketAddrV4) -> Option<Arc<UdpSocket>> {
    if !device.make_room() {
        return None;
    }
    let sock = Arc::new(UdpSocket::bind("0.0.0.0:0").await.ok()?);
    let (last_out, stop) = (Arc::new(AtomicU64::new(device.now_ms())), Arc::new(Notify::new()));
    device.udp.locked().insert(flow, UdpFlow { sock: sock.clone(), last_out: last_out.clone(), stop: stop.clone() });
    let (device, mine) = (device.clone(), sock.clone());
    tokio::spawn(async move {
        let idle = u64::try_from(device.limits.idle(to.port()).as_millis()).unwrap_or(u64::MAX);
        let mut b = vec![0u8; 65536];
        loop {
            let left = last_out.load(Ordering::Relaxed).saturating_add(idle).saturating_sub(device.now_ms());
            if left == 0 {
                break;
            }
            tokio::select! {
                _ = stop.notified() => break,
                got = tokio::time::timeout(Duration::from_millis(left), mine.recv_from(&mut b)) => match got {
                    Ok(Ok((n, SocketAddr::V4(from)))) => {
                        if device.tx.send(Frame::UdpIn { flow, from, data: b.get(..n).unwrap_or_default().to_vec() }).await.is_err() {
                            break;
                        }
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(_)) => break,
                    // 到期了再看一次：這期間程式那頭可能又送過。/ Time is up: look again, the program's side may have sent meanwhile.
                    Err(_) => {}
                },
            }
        }
        // 只拿掉自己：同一個編號可能已經換成新的流了。/ Remove only itself: the same id may already belong to a new flow.
        {
            let mut udp = device.udp.locked();
            if udp.get(&flow).is_some_and(|f| Arc::ptr_eq(&f.sock, &mine)) {
                udp.remove(&flow);
            }
        }
        let _ = device.tx.send(Frame::Close { flow }).await;
    });
    Some(sock)
}

/// 從裝置開一條 TCP 連線，開好就在它與 frame 之間搬到結束為止（[`flow::run`]）。
/// Open a TCP connection from the device; once open it is carried between its socket and the frames until it ends ([`flow::run`]).
fn open_tcp(device: &Arc<Device>, flow: u32, to: SocketAddrV4) {
    let (from_peer, rx) = mpsc::unbounded_channel();
    device.tcp.locked().insert(flow, from_peer);
    let device = device.clone();
    tokio::spawn(async move {
        let status = match tokio::time::timeout(TCP_CONNECT_WAIT, TcpStream::connect(to)).await {
            Ok(Ok(sock)) => {
                let _ = sock.set_nodelay(true);
                if device.tx.send(Frame::TcpOpened { flow, status: TCP_OK }).await.is_ok() {
                    flow::run(sock, flow, rx, device.tx.clone(), std::future::pending()).await;
                }
                None
            }
            Ok(Err(e)) => Some(tcp_status(&e)),
            Err(_) => Some(TCP_TIMED_OUT),
        };
        device.tcp.locked().remove(&flow);
        if let Some(status) = status {
            let _ = device.tx.send(Frame::TcpOpened { flow, status }).await;
        }
    });
}

async fn handle(f: Frame, device: &Arc<Device>) {
    match f {
        Frame::UdpOut { flow, to, data } => {
            let existing = device.udp.locked().get(&flow).map(|f| {
                f.last_out.store(device.now_ms(), Ordering::Relaxed);
                f.sock.clone()
            });
            let sock = match existing {
                Some(s) => s,
                None => match open_udp(device, flow, to).await {
                    Some(s) => s,
                    None => {
                        let _ = device.tx.send(Frame::Close { flow }).await;
                        return;
                    }
                },
            };
            let _ = sock.send_to(&data, to).await;
        }
        Frame::Close { flow } => {
            // 先放開鎖再做事。/ Let the locks go before acting.
            let tcp = device.tcp.locked().remove(&flow);
            if let Some(conn) = tcp {
                let _ = conn.send(FromPeer::Close);
                return;
            }
            let udp = device.udp.locked().remove(&flow);
            if let Some(gone) = udp {
                gone.stop.notify_one();
            }
        }
        Frame::TcpOpen { flow, to } => {
            if device.make_room() {
                open_tcp(device, flow, to);
            } else {
                let _ = device.tx.send(Frame::TcpOpened { flow, status: TCP_FULL }).await;
            }
        }
        Frame::TcpData { flow, data } => to_conn(device, flow, FromPeer::Data(data)),
        Frame::TcpEof { flow } => to_conn(device, flow, FromPeer::Eof),
        Frame::TcpWindow { flow, credit } => to_conn(device, flow, FromPeer::Window(credit)),
        Frame::Ping { id, to, seq, data } => {
            let tx = device.tx.clone();
            tokio::spawn(async move {
                let status = ping_once(to, seq, &data).await;
                let _ = tx.send(Frame::Pong { id, status }).await;
            });
        }
        Frame::Resolve { id, name } => {
            let (tx, lookups) = (device.tx.clone(), device.lookups.clone());
            tokio::spawn(async move {
                // 同時只查幾個：每個查詢佔一條會卡住的執行緒，裝置的 DNS 慢的時候不能讓它們堆上去。
                // Only a few at once: each lookup takes a blocking thread, and with a slow DNS server on the device they must not pile up.
                let _permit = lookups.acquire_owned().await;
                let ips = if plausible_name(&name) {
                    tokio::task::spawn_blocking(move || {
                        use std::net::ToSocketAddrs;
                        (name.as_str(), 0).to_socket_addrs().map(|it| it.filter_map(|a| if let SocketAddr::V4(v) = a { Some(*v.ip()) } else { None }).collect::<Vec<_>>()).unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let mut seen = std::collections::HashSet::new();
                let ips = ips.into_iter().filter(|ip| seen.insert(*ip)).collect();
                let _ = tx.send(Frame::Resolved { id, ips }).await;
            });
        }
        // 這些只會從 agent 送出。/ Only the agent sends these.
        Frame::Hello { .. } | Frame::UdpIn { .. } | Frame::Pong { .. } | Frame::Resolved { .. } | Frame::TcpOpened { .. } => {}
    }
}

/// 交給那條 TCP 連線（已經不在的就算了）。/ Hand it to that TCP connection (nothing when it is gone).
fn to_conn(device: &Device, flow: u32, what: FromPeer) {
    if let Some(conn) = device.tcp.locked().get(&flow) {
        let _ = conn.send(what);
    }
}

/// ssh 自己失敗（連不上、被拒、連線斷了、沒拿到結束碼）時的結束碼；Windows 的 OpenSSH 沒拿到結束碼時是 -1（Unix
/// 截成 255），被結束的 Windows 程式是 NTSTATUS（當成 i32 是負的）。其他值才是裝置上那個指令自己的結束碼。
/// The exit code of ssh's own failure (cannot connect, refused, connection lost, no exit status received); Windows'
/// OpenSSH gives -1 when no exit status came (Unix truncates it to 255), and a Windows program ended by an exception or
/// Ctrl+C gives an NTSTATUS (negative as an i32). Only other values are the device-side command's own exit code.
pub const SSH_OWN_FAILURE: i32 = 255;

/// 這個結束碼是不是裝置上那個指令自己的（不是 ssh 自己失敗）。/ Whether this exit code is the device-side command's own (not ssh's own failure).
pub fn device_command_exit(code: i32) -> bool {
    (0..SSH_OWN_FAILURE).contains(&code)
}

/// 一行未完的雜訊最多攔多久就放行（引擎每行最多讀 4096 個位元組，這麼長的早就不是開場了）。
/// How long an unfinished line of noise may grow before it is let through (the engine reads at most 4096 bytes a line;
/// one this long is not the opening anyway).
const OPENING_LINE_MAX: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Watching {
    /// 還在登入的雜訊裡找那一行。/ Still looking for the line among the login noise.
    Noise,
    /// 說了 `HELLO_LINE`，等後面的 `Hello` frame 好拿掉 TCP（`hold` 裡從那一行開始）。
    /// Said `HELLO_LINE`; waiting for the `Hello` frame to take TCP out (`hold` starts at that line).
    Hello { frame: usize },
    /// 開場交出去了，之後原樣轉。/ The opening is handed on; everything after it goes through as it is.
    Done,
}

/// 在中間轉接的 `telepy vpn` 看 agent 的開場：登入的雜訊一行一行馬上交出去，只認獨立而且有換行結尾的 `HELLO_LINE`
/// / `NONE_LINE`（受限 shell 會把被擋的指令原樣印出，裡面就有那幾個字；一讀剛好停在換行前也不算）。
///
/// 裝置的 sshd 限制了 TCP 轉送（`no_tcp`）時，從 `HELLO_LINE` 起攔住，等到緊接著的 `Hello` frame，把「會帶 TCP」
/// 拿掉再交出去，TCP 就留在 sshd 的轉送上（那些限制管不到 carrier 開的連線）。
///
/// ssh 在開場之前就結束時（[`OpeningWatch::finish`]），裝置上的指令確實跑完了（[`device_command_exit`]）卻沒有開場，
/// 這就是裝置的答案：這裡沒有能用的 agent——找它的指令在這個 shell 跑不起來（Windows 的 cmd 沒有 `exec` / `sh`）、
/// 受限 shell 或 `ForceCommand` 擋掉、carrier 一啟動就失敗。替它說 `NONE_LINE`，引擎就不再重試；以前引擎只認那一行，
/// 其他情況都當成連線斷了、每 2 秒再登入一次。
///
/// How `telepy vpn`, sitting in between, watches the agent's opening: login noise is handed on a line at a time, at
/// once, and only `HELLO_LINE` / `NONE_LINE` on a line of their own, ended by a newline, count (a restricted shell
/// prints the refused command back, words included; a read that stops just before the newline does not count).
///
/// When the device's sshd limits TCP forwarding (`no_tcp`), from `HELLO_LINE` on it is held until the `Hello` frame
/// right after it, "carries TCP" is taken out, then handed on, so TCP stays on sshd's forwarding (those limits can't
/// reach connections the carrier opens).
///
/// When ssh ends before the opening ([`OpeningWatch::finish`]), a device-side command that did run to its end
/// ([`device_command_exit`]) with no opening is the device's answer: there is no usable agent here — the finder cannot
/// run in this shell (Windows' cmd has no `exec` / `sh`), a restricted shell or `ForceCommand` stops it, the carrier
/// fails as it starts. `NONE_LINE` is said for it and the engine stops trying; the engine used to know only that line,
/// took everything else for a dropped link and logged in again every 2 s.
pub struct OpeningWatch {
    no_tcp: bool,
    hold: Vec<u8>,
    state: Watching,
    greeted: bool,
}

impl OpeningWatch {
    pub fn new(no_tcp: bool) -> Self {
        Self { no_tcp, hold: Vec::new(), state: Watching::Noise, greeted: false }
    }

    /// 說過 `HELLO_LINE` 了（carrier 在）。/ It said `HELLO_LINE` (the carrier is there).
    pub fn greeted(&self) -> bool {
        self.greeted
    }

    /// 開場交出去了：之後不必再看，直接轉。/ The opening is handed on: no more watching, just pass things through.
    pub fn done(&self) -> bool {
        self.state == Watching::Done
    }

    /// 又讀到這些：回傳現在可以交給引擎的。/ These bytes arrived: returns what can go to the engine now.
    pub fn feed(&mut self, got: &[u8]) -> Vec<u8> {
        if self.state == Watching::Done {
            return got.to_vec();
        }
        self.hold.extend_from_slice(got);
        let mut out = Vec::new();
        while self.state == Watching::Noise {
            let Some(nl) = self.hold.iter().position(|b| *b == b'\n') else {
                if self.hold.len() > OPENING_LINE_MAX {
                    out.append(&mut self.hold);
                }
                return out;
            };
            let line = self.hold.get(..nl).unwrap_or_default();
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line == HELLO_LINE.as_bytes() {
                self.greeted = true;
                self.state = Watching::Hello { frame: nl.saturating_add(1) };
            } else if line == NONE_LINE.as_bytes() {
                out.append(&mut self.hold);
                self.state = Watching::Done;
            } else {
                out.extend(self.hold.drain(..=nl));
            }
        }
        if let Watching::Hello { frame } = self.state {
            if !self.no_tcp {
                out.append(&mut self.hold);
                self.state = Watching::Done;
            } else if let (Some(&kind), Some(_)) = (self.hold.get(frame.saturating_add(4)), self.hold.get(frame.saturating_add(5))) {
                // [u32 長度][種類][旗標]…：是 `Hello` 就拿掉 TCP；不是（舊的 agent）原樣放行。
                // [u32 length][kind][flags]…: a `Hello` loses TCP; anything else (an older agent) goes as it is.
                if kind == K_HELLO {
                    if let Some(flags) = self.hold.get_mut(frame.saturating_add(5)) {
                        *flags &= !2;
                    }
                }
                out.append(&mut self.hold);
                self.state = Watching::Done;
            }
        }
        out
    }

    /// ssh 在開場交出去之前就結束了：還攔著的原樣交出，再看結束碼（`None` = 被訊號結束、等不到、或不該替它回答）
    /// 要不要替裝置說 `NONE_LINE`。ssh 自己失敗或被結束的，引擎照舊當作斷線、再連。
    /// ssh ended before the opening was handed on: what is still held goes as it is, then the exit code (`None` = ended
    /// by a signal, not exited in time, or not to be answered for) decides whether `NONE_LINE` is said for the device.
    /// ssh's own failure or an ended ssh stays a dropped link for the engine, connected again.
    pub fn finish(&mut self, exit_code: Option<i32>) -> Vec<u8> {
        let noise = self.state == Watching::Noise;
        let mut out = std::mem::take(&mut self.hold);
        self.state = Watching::Done;
        if noise && exit_code.is_some_and(device_command_exit) {
            out.extend_from_slice(format!("\n{NONE_LINE}\n").as_bytes());
        }
        out
    }
}

/// 讀 agent 的開頭：`Ok(true)` = agent 在，`Ok(false)` = 裝置上沒有能用的 carrier。
/// Read the agent's opening: `Ok(true)` = the agent is there, `Ok(false)` = no usable carrier on the device.
pub async fn read_opening<R: AsyncRead + Unpin>(r: &mut BufReader<R>) -> std::io::Result<bool> {
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).await? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        match line.trim_end() {
            HELLO_LINE => return Ok(true),
            NONE_LINE => return Ok(false),
            // 登入時的訊息（motd、shell 的雜訊）略過。/ Skip login noise (motd, shell chatter).
            _ if line.len() > 4096 => return Err(std::io::ErrorKind::InvalidData.into()),
            _ => continue,
        }
    }
}

/// 在裝置上找可用的 carrier 並啟動 agent 的指令（只讀、不寫）：`~/.ssh/telepy-*-ws.bin` 中 `--help` 提到 vpn-agent 的那個。
/// The device-side command that finds a usable carrier and starts the agent (reads only): the `~/.ssh/telepy-*-ws.bin`
/// whose `--help` mentions vpn-agent.
pub fn remote_command() -> String {
    format!(
        "exec sh -c 'for f in \"$HOME\"/.ssh/telepy-*-ws.bin; do if [ -x \"$f\" ] && \"$f\" --help 2>/dev/null | grep -q vpn-agent; then exec \"$f\" vpn-agent; fi; done; echo {NONE_LINE}; exit 3'"
    )
}

/// Windows 裝置上的同一件事，cmd 的寫法（Windows 的 sshd 預設用 `cmd.exe /c` 跑指令）：`%USERPROFILE%\.ssh\telepy-*-ws.exe`
/// 中 `--help` 提到 vpn-agent 的那個（加入時裝的）。用 cmd 不用 PowerShell：cmd 把 stdin / stdout 原封不動交給它，
/// Windows PowerShell 會把原生程式的輸出當文字重新編碼，二進位的 frame 就壞了。
/// The same on a Windows device, in cmd (Windows' sshd runs commands with `cmd.exe /c` by default): the
/// `%USERPROFILE%\.ssh\telepy-*-ws.exe` (the join's) whose `--help` mentions vpn-agent. cmd, not PowerShell: cmd hands
/// stdin / stdout to it as they are, while Windows PowerShell re-encodes a native program's output as text, which breaks
/// the binary frames.
pub fn remote_command_windows() -> String {
    // cmd 的那一行由編碼過的 PowerShell 用 `Start-Process -NoNewWindow` 啟動：sshd 的預設 shell 是 cmd 或 PowerShell 都
    // 一樣能跑，而且 PowerShell 不接手輸出，cmd 拿到的是原本的 stdin / stdout（`& cmd` 會被 PowerShell 當文字重編）。
    // The cmd line is started by encoded PowerShell with `Start-Process -NoNewWindow`: it runs whether sshd's default
    // shell is cmd or PowerShell, and PowerShell does not take the output, so cmd gets the original stdin / stdout
    // (`& cmd` would have PowerShell re-encode it as text).
    let ps = format!(
        "$p = Start-Process -FilePath $env:ComSpec -ArgumentList '/d /s /c \"{}\"' -NoNewWindow -Wait -PassThru; exit $p.ExitCode",
        windows_finder_line()
    );
    use base64::Engine;
    let utf16: Vec<u8> = ps.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}", base64::engine::general_purpose::STANDARD.encode(utf16))
}

/// cmd 的尋找那一行（沒有單引號：它放在 PowerShell 的單引號字串裡）。/ The cmd finder line (no single quote: it sits in a
/// PowerShell single-quoted string).
pub fn windows_finder_line() -> String {
    format!("(for %f in (\"%USERPROFILE%\\.ssh\\telepy-*-ws.exe\") do @(\"%~f\" --help 2>nul | findstr /c:vpn-agent >nul && (\"%~f\" vpn-agent & exit))) & echo {NONE_LINE}& exit 3")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_frame_round_trips_and_partial_input_waits() {
        let frames = vec![
            Frame::Hello { version: "2.18.0".into(), ping: true, tcp: false },
            Frame::Hello { version: "2.38.0".into(), ping: false, tcp: true },
            Frame::TcpOpen { flow: 11, to: "10.77.0.10:443".parse().unwrap() },
            Frame::TcpOpened { flow: 11, status: TCP_REFUSED },
            Frame::TcpData { flow: 11, data: vec![9; 300] },
            Frame::TcpEof { flow: 11 },
            Frame::TcpWindow { flow: 11, credit: 262_144 },
            Frame::UdpOut { flow: 7, to: "10.77.0.10:123".parse().unwrap(), data: vec![1, 2, 3] },
            Frame::UdpIn { flow: 7, from: "10.77.0.10:123".parse().unwrap(), data: vec![] },
            Frame::Close { flow: 9 },
            Frame::Ping { id: 1, to: Ipv4Addr::new(10, 77, 0, 10), seq: 513, data: b"abc".to_vec() },
            Frame::Pong { id: 1, status: PONG_NOT_ALLOWED },
            Frame::Resolve { id: 2, name: "nas.corp.lan".into() },
            Frame::Resolved { id: 2, ips: vec![Ipv4Addr::new(10, 77, 0, 10), Ipv4Addr::new(10, 77, 0, 11)] },
        ];
        let mut stream = Vec::new();
        for f in &frames {
            stream.extend(encode(f));
        }
        let mut got = Vec::new();
        let mut at = 0;
        while let Some((f, used)) = decode(&stream[at..]).unwrap() {
            got.push(f);
            at += used;
        }
        assert_eq!(got, frames);
        assert_eq!(decode(&stream[..3]).unwrap(), None, "a length prefix cut short waits");
        assert_eq!(decode(&encode(&frames[1])[..8]).unwrap(), None, "a body cut short waits");
        assert!(decode(&[0, 0, 0, 0]).is_err());
        assert!(decode(&[0, 0, 0, 1, 99]).is_err(), "unknown kind");
        assert!(decode(&[0, 0, 0, 2, K_PONG, 1]).is_err(), "too short for its kind");
    }

    #[test]
    fn an_older_telepy_still_reads_a_newer_agents_hello() {
        // 舊的 telepy 只看第二個位元組「是不是 0」，後面整段當版本。/ An older telepy only asks whether the second byte is 0 and takes the rest as the version.
        let old_reads = |f: &Frame| {
            let wire = encode(f);
            let body = &wire[4..];
            (body[0], body[1] != 0, String::from_utf8_lossy(&body[2..]).into_owned())
        };
        assert_eq!(old_reads(&Frame::Hello { version: "2.38.0".into(), ping: true, tcp: true }), (K_HELLO, true, "2.38.0".into()));
        // 不能 ping 卻會帶 TCP：舊的以為能 ping，它的 ping 會得到「不准」，照樣說得清楚。
        // May not ping but carries TCP: the older one believes it may, and its pings get "not allowed", which it explains.
        assert_eq!(old_reads(&Frame::Hello { version: "2.38.0".into(), ping: false, tcp: true }).1, true);
        assert_eq!(old_reads(&Frame::Hello { version: "2.38.0".into(), ping: false, tcp: false }).1, false);
        // 新的 telepy 讀舊 agent 的（0 或 1）：不帶 TCP。/ A newer telepy reading an older agent's (0 or 1): no TCP.
        for (byte, ping) in [(0u8, false), (1u8, true)] {
            let wire = [&[0u8, 0, 0, 7, K_HELLO, byte][..], b"2.18."].concat();
            assert_eq!(decode(&wire).unwrap().unwrap().0, Frame::Hello { version: "2.18.".into(), ping, tcp: false });
        }
    }

    /// 每次餵一個位元組：切在哪裡都一樣。/ Fed a byte at a time: wherever the reads split, the result is the same.
    fn fed_bytewise(watch: &mut OpeningWatch, bytes: &[u8]) -> Vec<u8> {
        bytes.iter().flat_map(|b| watch.feed(std::slice::from_ref(b))).collect()
    }

    #[test]
    fn the_tcp_flag_is_taken_out_of_the_opening_wherever_the_reads_split() {
        let hello = encode(&Frame::Hello { version: "2.38.0".into(), ping: true, tcp: true });
        let opening = [b"Welcome to the device\n".as_slice(), format!("{HELLO_LINE}\n").as_bytes(), &hello, b"after"].concat();
        let edited = |out: &[u8]| {
            let at = out.len() - hello.len() - 5;
            decode(&out[at..]).unwrap().unwrap().0
        };
        let mut whole = OpeningWatch::new(true);
        let out = whole.feed(&opening);
        assert!(whole.done() && whole.greeted());
        assert_eq!(edited(&out), Frame::Hello { version: "2.38.0".into(), ping: true, tcp: false }, "ping stays, TCP goes");
        let mut bytewise = OpeningWatch::new(true);
        assert_eq!(fed_bytewise(&mut bytewise, &opening), out);
        // 雜訊不等開場：那一行一完整就交出去。/ Noise does not wait for the opening: a line goes as soon as it is whole.
        let mut early = OpeningWatch::new(true);
        assert_eq!(early.feed(b"Welcome to the device\nLast lo"), b"Welcome to the device\n");
        // 不限制時原樣交出。/ Without the limit it goes as it is.
        let mut plain = OpeningWatch::new(false);
        assert_eq!(fed_bytewise(&mut plain, &opening), opening);
        // 64 KiB 以上的雜訊之後才打招呼、frame 又切開來：還是改得到（以前過了上限就原樣放行）。
        // A greeting after more than 64 KiB of noise, with the frame split: still edited (it used to be let through past the limit).
        let noise = "a login line\n".repeat(6000);
        let mut long = OpeningWatch::new(true);
        let mut out = long.feed(noise.as_bytes());
        out.extend(long.feed(HELLO_LINE.as_bytes()));
        assert!(!long.greeted(), "no newline yet: not a greeting");
        out.extend(long.feed(b"\n"));
        out.extend(fed_bytewise(&mut long, &[hello.as_slice(), b"after"].concat()));
        assert_eq!(edited(&out), Frame::Hello { version: "2.38.0".into(), ping: true, tcp: false });
        // 裝置說沒有：原樣交出。/ The device says none: through as it is.
        let mut none = OpeningWatch::new(true);
        assert_eq!(none.feed(format!("{NONE_LINE}\n").as_bytes()), format!("{NONE_LINE}\n").as_bytes());
        assert!(none.done() && !none.greeted());
    }

    /// 裝置上的指令跑完卻沒有 agent 就是答案；ssh 自己失敗、被結束、已經說過的都不是。
    /// A device-side command that ended with no agent is an answer; ssh's own failure, an ended ssh, or an opening that
    /// already spoke are not.
    #[test]
    fn an_ended_command_without_an_agent_is_an_answer() {
        let none = format!("\n{NONE_LINE}\n");
        let ended = |fed: &[u8], code: Option<i32>| {
            let mut w = OpeningWatch::new(false);
            let mut out = w.feed(fed);
            out.extend(w.finish(code));
            String::from_utf8(out).unwrap()
        };
        // Windows 的 cmd 不認得 `exec`：什麼都沒寫到 stdout、結束碼 1。/ Windows' cmd knows no `exec`: nothing on stdout, exit 1.
        assert_eq!(ended(b"", Some(1)), none);
        assert_eq!(ended(b"Welcome to the device\r\n", Some(127)), format!("Welcome to the device\r\n{none}"), "login noise, then a missing program");
        assert_eq!(ended(b"", Some(0)), none, "a ForceCommand that just ran and left");
        assert_eq!(ended(b"", Some(SSH_OWN_FAILURE)), "", "ssh's own failure is a dropped link");
        assert_eq!(ended(b"", None), "", "ended by a signal, or not exited in time");
        assert_eq!(ended(b"", Some(-1)), "", "Windows' OpenSSH with no exit status received");
        assert_eq!(ended(b"", Some(-1_073_741_510)), "", "a Windows ssh ended by Ctrl+C (STATUS_CONTROL_C_EXIT)");
        assert_eq!(ended(format!("motd\n{NONE_LINE}\n").as_bytes(), Some(3)), format!("motd\n{NONE_LINE}\n"), "it said so itself");
        assert_eq!(ended(format!("x{HELLO_LINE}\n").as_bytes(), Some(1)), format!("x{HELLO_LINE}\n{none}"), "only a line of its own counts");
        // 受限 shell 把被擋的指令原樣印出來：裡面有那幾個字，但不是獨立一行。/ A restricted shell prints the refused
        // command back: the words are in it, but not as a line of their own.
        let echoed = format!("command not allowed: exec sh -c '...; echo {NONE_LINE}; exit 3'\n");
        assert_eq!(ended(echoed.as_bytes(), Some(1)), format!("{echoed}{none}"));
        // 打過招呼的不替它回答（frame 還沒到就斷了：原樣交出）。/ Once greeted it is not answered for (cut before the frame: as it is).
        let mut w = OpeningWatch::new(true);
        let mut out = w.feed(format!("{HELLO_LINE}\n").as_bytes());
        assert!(w.greeted() && out.is_empty());
        out.extend(w.finish(Some(1)));
        assert_eq!(out, format!("{HELLO_LINE}\n").as_bytes());
    }

    #[test]
    fn limits_and_reasons() {
        assert_eq!(udp_idle(53), UDP_IDLE_DNS);
        assert_eq!(udp_idle(123), UDP_IDLE);
        assert_eq!(max_sockets(Some(1024)), 960);
        assert_eq!(max_sockets(Some(65536)), 4096);
        assert_eq!(max_sockets(Some(40)), 32, "never so low that nothing works");
        assert_eq!(max_sockets(None), 4096);
        let err = |kind| std::io::Error::from(kind);
        assert_eq!(tcp_status(&err(std::io::ErrorKind::ConnectionRefused)), TCP_REFUSED);
        assert_eq!(tcp_status(&err(std::io::ErrorKind::HostUnreachable)), TCP_UNREACHABLE);
        assert_eq!(tcp_status(&err(std::io::ErrorKind::TimedOut)), TCP_TIMED_OUT);
        assert_eq!(tcp_status(&err(std::io::ErrorKind::PermissionDenied)), TCP_FAILED);
        #[cfg(unix)]
        assert_eq!(tcp_status(&std::io::Error::from_raw_os_error(libc::EMFILE)), TCP_FULL);
    }

    #[test]
    fn echo_requests_and_replies() {
        let r = echo_request(513, b"hi");
        assert_eq!((r[0], r[6], r[7]), (8, 2, 1));
        assert_eq!(checksum(&r), 0);
        let mut reply = r.clone();
        reply[0] = 0;
        assert_eq!(echo_reply_seq(&reply), Some(513));
        let with_ip = [&[0x45u8; 1][..], &[0u8; 19][..], &reply[..]].concat();
        assert_eq!(echo_reply_seq(&with_ip), Some(513), "macOS hands the IP header too");
        assert_eq!(echo_reply_seq(&r), None, "a request isn't a reply");
        assert!(plausible_name("nas.corp.lan") && !plausible_name("a b") && !plausible_name(""));
    }

    #[test]
    fn the_device_command_only_reads_and_execs() {
        let c = remote_command();
        assert!(c.starts_with("exec sh -c '") && c.contains("vpn-agent") && c.contains(NONE_LINE));
        assert_eq!(c.matches('>').count(), 1, "the only redirection is the help's stderr to /dev/null");
    }

    /// Windows 版：cmd 的寫法、只讀不寫（兩個 `>nul`），沒有 PowerShell（它會改寫二進位輸出）。
    /// The Windows one: cmd syntax, reads only (two `>nul`), no PowerShell (which rewrites binary output).
    #[test]
    fn the_windows_device_command_only_reads_and_runs_in_cmd() {
        let c = windows_finder_line();
        assert!(c.contains(r"%USERPROFILE%\.ssh\telepy-*-ws.exe") && c.contains("vpn-agent") && c.contains(&format!("echo {NONE_LINE}&")), "{c}");
        assert!(remote_command_windows().starts_with("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand "));
        assert_eq!(c.matches('>').count(), 2, "only the help's stderr and findstr's output go to nul: {c}");
        assert!(!c.to_ascii_lowercase().contains("powershell") && !c.contains('$') && !c.contains('\''), "{c}");
        assert_eq!(c.matches('(').count(), c.matches(')').count(), "{c}");
        // Windows 實機測試用的是同一行。/ The Windows lab runs this very line.
        let lab = include_str!("../../../scripts/windows-lab/run.ps1");
        assert!(lab.contains(&format!("$AgentFinder = '{}'", remote_command_windows())), "scripts/windows-lab/run.ps1 has another finder");
    }

    #[tokio::test]
    async fn the_agent_answers_udp_and_names_over_its_pipes() {
        // 本機的 UDP 回聲伺服器。/ A local UDP echo server.
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = match echo.local_addr().unwrap() {
            SocketAddr::V4(a) => a,
            _ => unreachable!(),
        };
        tokio::spawn(async move {
            let mut b = [0u8; 1500];
            while let Ok((n, from)) = echo.recv_from(&mut b).await {
                let _ = echo.send_to(&b[..n], from).await;
            }
        });
        let (mut ours, theirs) = tokio::io::duplex(1 << 16);
        let (their_in, their_out) = tokio::io::split(theirs);
        tokio::spawn(serve(their_in, their_out, "test"));
        let (read_half, mut write_half) = tokio::io::split(&mut ours);
        let mut r = BufReader::new(read_half);
        assert!(read_opening(&mut r).await.unwrap());
        write_half.write_all(&encode(&Frame::UdpOut { flow: 1, to: echo_addr, data: b"hello".to_vec() })).await.unwrap();
        write_half.write_all(&encode(&Frame::Resolve { id: 5, name: "localhost".into() })).await.unwrap();
        let mut buf = Vec::new();
        let mut seen = Vec::new();
        let mut chunk = [0u8; 4096];
        while seen.len() < 3 {
            let n = tokio::time::timeout(Duration::from_secs(5), r.read(&mut chunk)).await.unwrap().unwrap();
            buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
            while let Some((f, used)) = decode(&buf).unwrap() {
                buf.drain(..used);
                seen.push(f);
            }
        }
        assert!(matches!(&seen[0], Frame::Hello { version, .. } if version == "test"));
        assert!(seen.contains(&Frame::UdpIn { flow: 1, from: echo_addr, data: b"hello".to_vec() }), "{seen:?}");
        assert!(seen.iter().any(|f| matches!(f, Frame::Resolved { id: 5, ips } if ips.contains(&Ipv4Addr::LOCALHOST))), "{seen:?}");
    }

    /// 接上一個 agent（兩條管子），回：寫給它的那一頭、讀它的 frame 的函式要用的東西。
    /// An agent on two pipes; returns the end that writes to it and what reading its frames needs.
    struct Rig {
        to_agent: tokio::io::WriteHalf<tokio::io::DuplexStream>,
        from_agent: BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        buf: Vec<u8>,
    }

    impl Rig {
        async fn start() -> Rig {
            Rig::with(Limits { max_sockets: 64, udp_idle: UDP_IDLE, udp_idle_dns: UDP_IDLE_DNS }).await
        }

        async fn with(limits: Limits) -> Rig {
            let (ours, theirs) = tokio::io::duplex(1 << 20);
            let (their_in, their_out) = tokio::io::split(theirs);
            tokio::spawn(serve_with(their_in, their_out, "test", limits));
            let (read_half, to_agent) = tokio::io::split(ours);
            let mut from_agent = BufReader::new(read_half);
            assert!(read_opening(&mut from_agent).await.unwrap());
            let mut rig = Rig { to_agent, from_agent, buf: Vec::new() };
            assert!(matches!(rig.next().await, Frame::Hello { tcp: true, .. }), "a current agent says it carries TCP");
            rig
        }

        async fn send(&mut self, f: Frame) {
            self.to_agent.write_all(&encode(&f)).await.unwrap();
        }

        async fn next(&mut self) -> Frame {
            loop {
                if let Some((f, used)) = decode(&self.buf).unwrap() {
                    self.buf.drain(..used);
                    return f;
                }
                let mut chunk = [0u8; 65536];
                let n = tokio::time::timeout(Duration::from_secs(5), self.from_agent.read(&mut chunk)).await.expect("the agent said nothing for 5 s").unwrap();
                assert!(n > 0, "the agent closed its side");
                self.buf.extend_from_slice(&chunk[..n]);
            }
        }
    }

    #[tokio::test]
    async fn the_agent_carries_a_tcp_connection_and_closes_it_when_told() {
        // 本機的伺服器：收到什麼回什麼；記下它那頭什麼時候讀到結尾。/ A local server that echoes, and notes when its end reads the end.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(addr) = listener.local_addr().unwrap() else { panic!("an IPv4 listener") };
        let (ended_tx, mut ended) = mpsc::unbounded_channel::<&'static str>();
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = listener.accept().await.unwrap();
                let ended_tx = ended_tx.clone();
                tokio::spawn(async move {
                    let mut b = [0u8; 4096];
                    loop {
                        match sock.read(&mut b).await {
                            Ok(0) => break ended_tx.send("end").unwrap(),
                            Ok(n) => sock.write_all(&b[..n]).await.unwrap(),
                            Err(_) => break ended_tx.send("reset").unwrap(),
                        }
                    }
                    // 讀到結尾後不關：等對方。/ It does not close after reading the end: it waits for the other side.
                    tokio::time::sleep(Duration::from_secs(30)).await;
                });
            }
        });
        let mut rig = Rig::start().await;

        rig.send(Frame::TcpOpen { flow: 3, to: addr }).await;
        assert_eq!(rig.next().await, Frame::TcpOpened { flow: 3, status: TCP_OK });
        rig.send(Frame::TcpData { flow: 3, data: b"hello".to_vec() }).await;
        let mut frames = vec![rig.next().await, rig.next().await];
        frames.sort_by_key(|f| matches!(f, Frame::TcpData { .. }));
        assert_eq!(frames, [Frame::TcpWindow { flow: 3, credit: 5 }, Frame::TcpData { flow: 3, data: b"hello".to_vec() }], "what it took is acknowledged, and the echo comes back");

        // 這一頭講完：伺服器讀到結尾，但它自己不關——以前這種連線只能等它。現在說放掉就放掉。
        // This end finishes: the server reads the end but never closes — such a connection used to wait for it. Now it goes when told.
        rig.send(Frame::TcpEof { flow: 3 }).await;
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), ended.recv()).await.unwrap(), Some("end"));
        rig.send(Frame::Close { flow: 3 }).await;

        // 沒人在聽的 port：說是被拒絕，不是含糊的「連不上」。/ A port nobody listens on: "refused", not a vague "could not connect".
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(nobody) = closed.local_addr().unwrap() else { panic!("an IPv4 listener") };
        drop(closed);
        rig.send(Frame::TcpOpen { flow: 4, to: nobody }).await;
        assert_eq!(rig.next().await, Frame::TcpOpened { flow: 4, status: TCP_REFUSED });
    }

    /// 一個收到第一個封包後就一直往回送的對方。/ A far side that keeps sending back once it got a first datagram.
    async fn chatty() -> SocketAddrV4 {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(addr) = sock.local_addr().unwrap() else { panic!("an IPv4 socket") };
        tokio::spawn(async move {
            let mut b = [0u8; 1500];
            let (_, from) = sock.recv_from(&mut b).await.unwrap();
            loop {
                let _ = sock.send_to(b"still here", from).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        addr
    }

    #[tokio::test]
    async fn a_udp_flow_the_program_stopped_using_is_closed_even_while_replies_keep_coming() {
        let to = chatty().await;
        let mut rig = Rig::with(Limits { max_sockets: 64, udp_idle: Duration::from_millis(800), udp_idle_dns: Duration::from_millis(800) }).await;
        rig.send(Frame::UdpOut { flow: 8, to, data: b"hi".to_vec() }).await;
        let started = Instant::now();
        let mut replies = 0;
        // 以前只要對方還在送，這個流（裝置上的一個 socket）就永遠留著。/ It used to stay (a socket on the device) for as long as the far side kept sending.
        loop {
            assert!(started.elapsed() < Duration::from_secs(5), "the flow stayed although the program had sent nothing");
            match rig.next().await {
                Frame::UdpIn { flow: 8, .. } => replies += 1,
                Frame::Close { flow: 8 } => break,
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(replies >= 3, "replies came in the meantime ({replies})");
        assert!(started.elapsed() >= Duration::from_millis(800));
    }

    #[tokio::test]
    async fn a_full_agent_lets_the_quietest_udp_flow_go_and_never_a_tcp_connection() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(tcp_to) = listener.local_addr().unwrap() else { panic!("an IPv4 listener") };
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                held.push(listener.accept().await.unwrap());
            }
        });
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(udp_to) = silent.local_addr().unwrap() else { panic!("an IPv4 socket") };
        let mut rig = Rig::with(Limits { max_sockets: 2, udp_idle: UDP_IDLE, udp_idle_dns: UDP_IDLE_DNS }).await;

        // 兩個位子：一個 UDP 流、一條 TCP 連線。/ Two places: a UDP flow and a TCP connection.
        rig.send(Frame::UdpOut { flow: 1, to: udp_to, data: b"a".to_vec() }).await;
        rig.send(Frame::TcpOpen { flow: 2, to: tcp_to }).await;
        assert_eq!(rig.next().await, Frame::TcpOpened { flow: 2, status: TCP_OK });
        // 第三個：UDP 流讓位。/ A third: the UDP flow makes room.
        rig.send(Frame::TcpOpen { flow: 3, to: tcp_to }).await;
        let mut got = vec![rig.next().await, rig.next().await];
        got.sort_by_key(|f| matches!(f, Frame::TcpOpened { .. }));
        assert_eq!(got, [Frame::Close { flow: 1 }, Frame::TcpOpened { flow: 3, status: TCP_OK }]);
        // 第四個：只剩 TCP 連線，沒有可以讓的。/ A fourth: only TCP connections are left, and none of them gives way.
        rig.send(Frame::TcpOpen { flow: 4, to: tcp_to }).await;
        assert_eq!(rig.next().await, Frame::TcpOpened { flow: 4, status: TCP_FULL });
        rig.send(Frame::UdpOut { flow: 5, to: udp_to, data: b"b".to_vec() }).await;
        assert_eq!(rig.next().await, Frame::Close { flow: 5 }, "a new UDP flow finds no room either");
        // 放掉一條，就又有位子。/ Let one go and there is room again.
        rig.send(Frame::Close { flow: 2 }).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        rig.send(Frame::TcpOpen { flow: 6, to: tcp_to }).await;
        assert_eq!(rig.next().await, Frame::TcpOpened { flow: 6, status: TCP_OK });
    }
}
