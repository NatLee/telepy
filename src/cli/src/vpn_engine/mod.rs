//! `telepy vpn` 的引擎（要 root，Windows 上是系統管理員：開虛擬網卡、加路由）：虛擬網卡收到的 TCP 連線交給使用者空間的 TCP/IP 堆疊
//! （ipstack），每一條再經本機的 `ssh -D` SOCKS5（= 裝置的 sshd 開的 direct-tcpip）連到目的地。
//!
//! **先連再接**：新連線的 SYN 先攔下來，等裝置那頭真的連上了才交給堆疊回 SYN+ACK；連不上就回 RST，
//! 程式馬上看到「連線被拒」（不然每個埠看起來都開著，等伺服器先說話的程式還會一直等）。
//!
//! 名稱：指定網域底下的名字由這裡自己回一個假位址（198.18.128.0/17），連到假位址的連線用**名稱**交給 SOCKS5，
//! 由裝置的 sshd 照裝置自己的方式解析——裝置上不跑任何東西；給了 `--dns-server` 就改問那台 DNS（走 TCP）。
//! 問任何 DNS 伺服器的 UDP 查詢都改走 TCP 經裝置送過去；經裝置問不到的那一台，照 `vpn::dns_way` 留在這台電腦自己的
//! 網路上，或改由裝置找名稱。ping 與其他 UDP 不轉（SSH 只帶 TCP），回 ICMP
//! 「禁止」讓程式馬上知道。SSH 斷了由 `cmd/vpn_socks.rs` 重連；這裡在斷線期間只是連不出去，不會收工。
//!
//! `telepy vpn`'s engine (needs root, an administrator on Windows: a TUN device and routes). TCP connections reaching the TUN device are terminated
//! by a userspace TCP/IP stack (ipstack), and each one goes on through the local `ssh -D` SOCKS5 (= a direct-tcpip
//! channel the device's sshd opens).
//!
//! **Connect first, accept after**: a new connection's SYN is held until the device side really connected, and only
//! then the stack answers SYN+ACK; when it can't, an RST goes back, so the program sees "connection refused" at once
//! (otherwise every port looked open and programs waiting for the server to speak first hung).
//!
//! Names: names under the chosen domains get a fake address from here (198.18.128.0/17), and a connection to a fake
//! address is handed to SOCKS5 **by name**, so the device's sshd resolves it the device's own way — nothing runs on the
//! device; with `--dns-server` that DNS server is asked instead (over TCP). UDP DNS queries to any server are carried as
//! TCP through the device; a server that can't be asked that way keeps this computer's own path or has the device find
//! the names instead (`vpn::dns_way`). Ping and other UDP are not carried (SSH carries TCP only); an ICMP "prohibited" tells the
//! program at once. When SSH drops, `cmd/vpn_socks.rs` reconnects it; meanwhile connections simply fail here, the engine goes on.
//!
//! 檔案 / Files:
//! - `mod.rs`：輸出（`say!`，要定義在 `mod` 之前子模組才用得到）、`Options`、`run`。/ Output (`say!`, defined before the `mod`s so the child modules can use it), `Options`, `run`.
//! - `run_loop.rs`：開網卡（unix 的 TUN、Windows 的 Wintun）、加路由、主迴圈與收工；`Packets`。/ Bringing the device up (TUN on unix, Wintun on Windows), the routes, the main loop and the stop; `Packets`.
//! - `bypass.rs`：例外路由（Telepy 伺服器、連進來的人）。/ The exception routes (the Telepy server, callers).
//! - `conns.rs`：共用的 `Ctx`、連線表、新連線的 SYN。/ The shared `Ctx`, the connection table, a new connection's SYN.
//! - `relay.rs`：一條 TCP 連線的轉送、經本機 SOCKS5 連線。/ Relaying one TCP connection, connecting through the local SOCKS5.
//! - `carrier.rs`：裝置上 carrier 的 agent（TCP、ping、UDP、查名稱）。/ The device carrier's agent (TCP, ping, UDP, names).
//! - `dns.rs`：DNS 查詢與這台電腦的名稱設定。/ DNS queries and this computer's name settings.
//! - `leftovers.rs`：記錄檔與被硬砍的執行留下的東西。/ The record file and what killed runs left.
//! - `process.rs`：跑指令、看程序在不在、結束留下的 `ssh -D`。/ Running commands, whether a process lives, ending a leftover `ssh -D`.

use crate::time_math::TimeMath;
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use ipstack::{IpStack, IpStackConfig, IpStackStream, TcpConfig};
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};

use telepy_carrier::agent::{self, Frame};
use telepy_carrier::flow::{self, FromPeer};
use telepy_carrier::Locked;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};

use crate::vpn::{self, Datagram, Echo, FakeDns, Inbound, Net, Os, Refused, Syn, DNS_ADDR, FAKE_NET, MTU, TUN_ADDR};

/// 引擎的輸出往哪裡去：平常是 stderr；特權那一半在另一個程序裡時（Windows 的 UAC / 服務）是連回 `telepy vpn` 的那條線。
/// Where the engine's output goes: stderr usually; the line back to `telepy vpn` when the privileged half is another
/// process (UAC / the service on Windows).
static SINK: Mutex<Option<std::net::TcpStream>> = Mutex::new(None);

pub fn set_sink(to: Option<std::net::TcpStream>) {
    if let Ok(mut sink) = SINK.lock() {
        *sink = to;
    }
}

pub(crate) fn say_line(line: String) {
    use std::io::Write;
    if let Ok(mut sink) = SINK.lock() {
        if let Some(s) = sink.as_mut() {
            let _ = writeln!(s, "{line}").and_then(|_| s.flush());
            return;
        }
    }
    crate::ui::over_spinner(|| eoutln!("{}", crate::vpn_line(&line)));
}

/// 輸出是不是送去另一個程序的 `telepy vpn`（那邊自己說「正在停止」）。/ Whether the output goes to a `telepy vpn` in another process (which says "stopping" itself).
fn told_elsewhere() -> bool {
    SINK.lock().is_ok_and(|sink| sink.is_some())
}

macro_rules! say {
    ($($t:tt)*) => { say_line(format!($($t)*)) };
}

mod bypass;
mod carrier;
mod conns;
mod dns;
mod leftovers;
mod process;
mod relay;
mod run_loop;
mod stop;

use bypass::*;
use carrier::*;
use conns::*;
use dns::*;
use leftovers::*;
use process::*;
use relay::*;
use run_loop::*;
use stop::*;

pub struct Options {
    pub socks: SocketAddr,
    pub nets: Vec<Net>,
    pub dns_domains: Vec<String>,
    /// 網域底下的名稱改問這台 DNS（經裝置、走 TCP）。/ Ask this DNS server for the domains' names (through the device, over TCP).
    pub dns_server: Option<Ipv4Addr>,
    /// 啟動它的 `telepy`（不在了就收工）。/ The `telepy` that started it (stop once it is gone).
    pub owner: Option<u32>,
    /// 裝置上 carrier 的 agent：`telepy` 開的本機轉接與通行碼。/ The device carrier's agent: telepy's local bridge and its token.
    pub agent: Option<(SocketAddr, Vec<u8>)>,
    /// 名稱能不能交給裝置的 sshd（Mac 的 sshd 一收到名稱就整條斷）。/ Whether names may go to the device's sshd (a Mac's drops the connection).
    pub sshd_names: bool,
    /// 要照原本的路出去的主機名稱（Telepy 伺服器）：路由範圍會蓋到它們時才給。
    /// Host names that keep their original path (the Telepy server): given when the routed networks would cover them.
    pub bypass: Vec<String>,
    /// IPv6 也收進來拒絕掉（`--all`：不然雙協定的網站會直接從這台電腦出去）。
    /// Take IPv6 in and refuse it (`--all`: dual-stack sites would otherwise leave straight from this computer).
    pub block_v6: bool,
    /// Windows：`wintun.dll` 的完整路徑（核對過的那一個）。/ Windows: the full path of `wintun.dll` (the checked one).
    pub wintun: Option<std::path::PathBuf>,
    /// 變成 true = 收工（另一個程序裡的 `telepy vpn` 說的，或它不見了）。/ Turns true = stop (the `telepy vpn` in another process said so, or it is gone).
    pub stop: Option<Arc<AtomicBool>>,
}

/// 把「這個程序能開幾個檔案」調到系統允許的上限，回傳調完的值（`telepy_carrier::raise_open_files`：引擎、`telepy vpn`
/// 啟動 ssh 之前、裝置上的 agent 用的是同一個）。/ Raise how many files this process may open to what the system allows and
/// return the value in force (`telepy_carrier::raise_open_files`: the engine, `telepy vpn` before it starts ssh, and
/// the agent on the device all use the same one).
pub fn raise_open_files() -> Option<u64> {
    telepy_carrier::raise_open_files()
}

fn os() -> Os {
    vpn::this_os()
}

/// 開網卡、加路由、設 DNS，轉到 Ctrl-C / SIGTERM / SIGHUP / 啟動它的 telepy 不在為止，最後把 DNS 設定收回。
/// Bring the device up, route, set DNS, relay until Ctrl-C / SIGTERM / SIGHUP / the starting telepy is gone, then undo DNS.
pub fn run(o: Options) -> Result<()> {
    // ssh 的上限只在本機 SOCKS 真的是 ssh 時才算（經裝置代理時在聽的是 telepy 自己）。只有 Windows 的上限跟這個有關，
    // 所以只在那裡查。/ ssh's limit only counts when the local SOCKS really is ssh (through the device proxy telepy
    // itself listens). Only the Windows limit depends on it, so only there is it looked up.
    let over_ssh = os() != Os::Windows || vpn::socks_is_ssh(socks_owner(o.socks).as_ref().map(|(_, name)| name.as_str()));
    let limit = vpn::max_connections(os(), raise_open_files(), over_ssh);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let stop = Stop::new();
    let ended = run_on(&rt, o, limit, &stop);
    // 設定都收回了：剩下的工作最多再等 2 秒，不讓哪一個卡住的把程序留著（直接丟掉 `rt` 會一直等）。
    // Everything is undone by now: leftover tasks get 2 s more, so a stuck one can't keep the process (dropping `rt` waits for good).
    rt.shutdown_timeout(Duration::from_secs(2));
    stop.done();
    // 真的都收好了（網卡也沒了）才說，這樣它是最後一行，後面沒有不出聲的等待。
    // Said once everything really is gone (the adapter too), so it is the last line and no silent wait follows it.
    // 要它停了之後才出的錯不算錯：那正是沒做完就停下來的樣子。/ An error after being asked to stop is none: that is what stopping half way looks like.
    let result = match ended {
        Err(_) if stop.asked() => Ok(()),
        ended => ended?,
    };
    say!("{}", vpn::DOWN);
    result
}
