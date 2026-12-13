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
//! 「禁止」讓程式馬上知道。SSH 斷了由 `lib.rs` 重連；這裡在斷線期間只是連不出去，不會收工。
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
//! program at once. When SSH drops, `lib.rs` reconnects it; meanwhile connections simply fail here, the engine goes on.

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
    eoutln!("{}", crate::vpn_line(&line));
}

macro_rules! say {
    ($($t:tt)*) => { say_line(format!($($t)*)) };
}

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

/// 多久重查一次要繞開的主機（CDN 後面的伺服器會換位址）。/ How often the bypassed hosts are looked up again (a server behind a CDN changes addresses).
const BYPASS_EVERY: Duration = Duration::from_secs(30);

/// 多久看一次這台電腦的連線表（在聽的埠、還連著的人）。/ How often this computer's sockets are read (listening ports, who is still connected).
const SOCKETS_EVERY: Duration = Duration::from_secs(5);
/// 連進來的人的例外路由最少留多久；之後連線表裡沒有它了才拿掉。/ How long a caller's exception stays at least; after that it goes once no connection to it is left.
const CALLER_KEEP: Duration = Duration::from_secs(600);
/// 最多替幾個連進來的人留路（對外的埠會被整個網際網路掃）。/ At most this many callers get an exception (a public port is scanned by the whole Internet).
const CALLERS_MAX: usize = 1024;

/// 例外路由：每個位址一條 /32，走這台電腦原本的預設路由；收工時拿掉。兩種位址——Telepy 伺服器（`hosts`），以及
/// **連進這台電腦的人**（`callers`）：這台電腦回給他們的封包要照原路回去，不然這台電腦同時在服務別人時
/// （Telepy 伺服器本身：每台裝置的通道）對方收不到回覆，連 VPN 自己走的通道也斷。
/// The exceptions: one /32 per address through this computer's own default route, removed at the end. Two kinds — the
/// Telepy server (`hosts`) and **whoever connected to this computer** (`callers`): its answers to them must go back
/// the way they came, or a computer that also serves others (the Telepy server itself: every device's tunnel) leaves
/// them without replies, the tunnel this VPN rides included.
struct Bypass {
    via: vpn::DefaultRoute,
    hosts: Vec<String>,
    added: Vec<Ipv4Addr>,
    callers: HashMap<Ipv4Addr, Instant>,
    /// 說過「有人連進來」了。/ The note about callers was printed.
    told: bool,
    /// 已經收掉：之後不再加路由。/ Undone: no route is added after this.
    done: bool,
}

impl Bypass {
    /// 沒有預設路由就沒有「原本的路」：有主機要留時是錯誤，否則就不留（`None`）。
    /// Without a default route there is no original path: an error when hosts must keep it, otherwise nothing is kept.
    fn set_up(hosts: &[String]) -> Result<Option<Bypass>> {
        let cmd = vpn::default_route_command(os());
        let via = command_of(&cmd).and_then(|mut c| c.output().ok()).and_then(|out| vpn::parse_default_route(os(), &String::from_utf8_lossy(&out.stdout)));
        let Some(via) = via else {
            if hosts.is_empty() {
                return Ok(None);
            }
            bail!("this computer has no default route, so there is no path to keep the Telepy server on");
        };
        let mut b = Bypass { via, hosts: hosts.to_vec(), added: Vec::new(), callers: HashMap::new(), told: false, done: false };
        b.refresh();
        if !hosts.is_empty() && b.added.is_empty() {
            bail!("could not look up {} to keep it outside the VPN", hosts.join(", "));
        }
        Ok(Some(b))
    }

    /// 查一次名稱，新出現的位址補上例外路由。/ Look the names up and add an exception for every new address.
    fn refresh(&mut self) {
        let found = look_up(&self.hosts);
        self.keep(found);
    }

    /// 查到的位址裡新出現的補上例外路由。/ Add an exception for every address not kept yet.
    fn keep(&mut self, found: Vec<(String, Ipv4Addr)>) {
        if self.done {
            return;
        }
        for (host, ip) in found {
            if self.added.contains(&ip) || ip.is_loopback() {
                continue;
            }
            // 之前當成「連進來的人」加過的同一個位址：路由已經在，改記成伺服器的。/ Already added as a caller: the route is there, keep it as the server's.
            if self.callers.remove(&ip).is_some() {
                self.added.push(ip);
                continue;
            }
            match run_cmd(&vpn::bypass_add(os(), &self.via, ip)) {
                Ok(()) => self.added.push(ip),
                Err(e) => say!("  could not keep {ip} ({host}) outside the VPN: {e:#}"),
            }
        }
        self.record();
    }

    /// 一個位址留在原本的路上（這台電腦自己網路上、裝置連不到的 DNS 伺服器）。回 true = 路由在了。
    /// One address keeps its original path (a DNS server of this computer's own network that the device can't reach). True = the route is in place.
    fn keep_ip(&mut self, ip: Ipv4Addr) -> bool {
        if self.done {
            return false;
        }
        if self.added.contains(&ip) {
            return true;
        }
        if self.callers.remove(&ip).is_none() {
            if let Err(e) = run_cmd(&vpn::bypass_add(os(), &self.via, ip)) {
                say!("  could not keep {ip} outside the VPN: {e:#}");
                return false;
            }
        }
        self.added.push(ip);
        self.record();
        true
    }

    /// 現在有哪些例外路由，記進記錄檔（引擎被硬砍時下一次照著收回）。/ Write the exceptions now in place to the record (undone by the next start when the engine is killed).
    fn record(&self) {
        ledger_update(|l| {
            l.via = Some(self.via.clone());
            l.ips = self.added.iter().chain(self.callers.keys()).copied().collect();
        });
    }

    /// 有人連進這台電腦：讓回給它的封包照原路走。回 true = 新加了一條。
    /// Someone connected to this computer: its replies keep their original path. True = an exception was added.
    fn caller(&mut self, ip: Ipv4Addr, port: Option<u16>) -> bool {
        if self.done || self.added.contains(&ip) || !vpn::routable_caller(ip) {
            return false;
        }
        if let Some(at) = self.callers.get_mut(&ip) {
            *at = Instant::now();
            return false;
        }
        if self.callers.len() >= CALLERS_MAX {
            // 滿了：放掉最久沒動靜的那個。/ Full: let go of the one quiet the longest.
            if let Some(oldest) = self.callers.iter().min_by_key(|(_, at)| **at).map(|(ip, _)| *ip) {
                let _ = run_cmd(&vpn::bypass_del(os(), &self.via, oldest));
                self.callers.remove(&oldest);
            }
        }
        if let Err(e) = run_cmd(&vpn::bypass_add(os(), &self.via, ip)) {
            say!("  could not keep the replies to {ip} outside the VPN: {e:#}");
            return false;
        }
        self.callers.insert(ip, Instant::now());
        self.record();
        if !self.told {
            self.told = true;
            let port = port.map(|p| format!(" (port {p})")).unwrap_or_default();
            say!("  {ip} connected to this computer{port}. Replies to whoever connects to this computer go back the way they came, not into the VPN.");
        }
        true
    }

    /// 放掉已經沒有連線的人（留滿 `CALLER_KEEP` 之後）。/ Let go of callers with no connection left (once `CALLER_KEEP` has passed).
    fn sweep(&mut self, connected: &HashSet<Ipv4Addr>) {
        let now = Instant::now();
        let mut changed = false;
        let ages: Vec<(Ipv4Addr, Duration)> = self.callers.iter().map(|(ip, at)| (*ip, now.duration_since(*at))).collect();
        for ip in vpn::callers_gone(&ages, connected, CALLER_KEEP) {
            let _ = run_cmd(&vpn::bypass_del(os(), &self.via, ip));
            self.callers.remove(&ip);
            changed = true;
        }
        if changed {
            self.record();
        }
        // 還連著的重新計時。/ Those still connected start their time again.
        for (ip, at) in self.callers.iter_mut() {
            if connected.contains(ip) {
                *at = now;
            }
        }
    }

    fn undo(&mut self) {
        self.done = true;
        for ip in self.added.iter().chain(self.callers.keys()) {
            let _ = run_cmd(&vpn::bypass_del(os(), &self.via, *ip));
        }
        self.added.clear();
        self.callers.clear();
        self.record();
    }
}

/// 查名稱（會卡住，網路不通時可以卡很久）：**不要拿著 `Bypass` 的鎖做**，不然收工時要等它。
/// Look names up (blocking, for long when the network is down): **never while holding the `Bypass` lock**, or stopping
/// waits for it.
fn look_up(hosts: &[String]) -> Vec<(String, Ipv4Addr)> {
    let mut found = Vec::new();
    for host in hosts {
        let Ok(addrs) = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443)) else { continue };
        found.extend(addrs.filter_map(|a| match a.ip() {
            std::net::IpAddr::V4(ip) => Some((host.clone(), ip)),
            _ => None,
        }));
    }
    found
}

/// 這台電腦現在的 TCP 連線表（讀不到 = 沒有）。/ This computer's TCP sockets right now (unreadable = none).
fn read_sockets() -> Option<vpn::Sockets> {
    let cmd = vpn::sockets_command(os());
    let out = command_of(&cmd)?.stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| vpn::parse_sockets(os(), &String::from_utf8_lossy(&out.stdout)))
}

/// 安靜多久的 TCP 連線才放掉：跟一般網路一樣幾乎不放（堆疊預設 60 秒，閒置的 SSH 一分鐘就被切）。
/// How long a quiet TCP connection is kept: practically for good, like a normal network (the stack's default of 60 s cut
/// an idle SSH session after a minute).
const IDLE: Duration = Duration::from_secs(7 * 24 * 3600);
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
/// 連上了但堆疊還沒接的連線最多留多久。/ How long a connected upstream waits for the stack to accept.
const READY_FOR: Duration = Duration::from_secs(30);

/// 把「這個程序能開幾個檔案」調到系統允許的上限，回傳調完的值（`telepy_carrier::raise_open_files`：引擎、`telepy vpn`
/// 啟動 ssh 之前、裝置上的 agent 用的是同一個）。/ Raise how many files this process may open to what the system allows and
/// return the value in force (`telepy_carrier::raise_open_files`: the engine, `telepy vpn` before it starts ssh, and
/// the agent on the device all use the same one).
pub fn raise_open_files() -> Option<u64> {
    telepy_carrier::raise_open_files()
}

use telepy_carrier::out_of_files;

/// 經裝置連一台 DNS 伺服器最多等多久（一般連線是 20 秒；解析程式自己幾秒就放棄了）。
/// How long a DNS server may take to accept the device's connection (20 s for ordinary connections; resolvers give up within seconds).
const DNS_CONNECT: Duration = Duration::from_secs(6);
/// 連上之後整個問答最多多久。/ How long the whole exchange may take once connected.
const DNS_ANSWER: Duration = Duration::from_secs(10);
/// 名稱改由裝置找之後，多久再試一次那台 DNS 伺服器。/ How long until a DNS server is tried again once names went to the device.
const DNS_RETRY: Duration = Duration::from_secs(300);

/// `DNS_RETRY`，或 `TELEPY_VPN_DNS_RETRY`（秒；給實驗室用，五分鐘太久）。/ `DNS_RETRY`, or `TELEPY_VPN_DNS_RETRY` (seconds; for the lab, where five minutes is too long).
fn dns_retry() -> Duration {
    std::env::var("TELEPY_VPN_DNS_RETRY").ok().and_then(|v| v.parse().ok()).map_or(DNS_RETRY, Duration::from_secs)
}

/// 同一句說明多久內不重複。/ How long the same note stays quiet.
const NOTE_EVERY: Duration = Duration::from_secs(60);

fn os() -> Os {
    vpn::this_os()
}

/// Windows 上虛擬網卡的名字（網路連線裡看得到）。/ The adapter's name on Windows (shown in Network Connections).
#[cfg(windows)]
const ADAPTER: &str = "telepy";
#[cfg(windows)]
const ADAPTER_GUID: u128 = 0x7e1e_9a00_5c1d_4b7e_9f3a_7465_6c65_7079;

/// 開網卡、加路由、設 DNS，轉到 Ctrl-C / SIGTERM / SIGHUP / 啟動它的 telepy 不在為止，最後把 DNS 設定收回。
/// Bring the device up, route, set DNS, relay until Ctrl-C / SIGTERM / SIGHUP / the starting telepy is gone, then undo DNS.
pub fn run(o: Options) -> Result<()> {
    // ssh 的上限只在本機 SOCKS 真的是 ssh 時才算（經裝置代理時在聽的是 telepy 自己）。只有 Windows 的上限跟這個有關，
    // 所以只在那裡查。/ ssh's limit only counts when the local SOCKS really is ssh (through the device proxy telepy
    // itself listens). Only the Windows limit depends on it, so only there is it looked up.
    let over_ssh = os() != Os::Windows || vpn::socks_is_ssh(socks_owner(o.socks).as_ref().map(|(_, name)| name.as_str()));
    let limit = vpn::max_connections(os(), raise_open_files(), over_ssh);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let result = run_on(&rt, o, limit);
    // 設定都收回了：剩下的工作最多再等 2 秒，不讓哪一個卡住的把程序留著（直接丟掉 `rt` 會一直等）。
    // Everything is undone by now: leftover tasks get 2 s more, so a stuck one can't keep the process (dropping `rt` waits for good).
    rt.shutdown_timeout(Duration::from_secs(2));
    result
}

fn run_on(rt: &tokio::runtime::Runtime, o: Options, (max, ceiling): (usize, vpn::Ceiling)) -> Result<()> {
    rt.block_on(async move {
        // Windows：不給對端位址——tun-rs 在那裡會把它當成「預設閘道」加一條 0.0.0.0/0，只導一個網段的 VPN 也會搶走全部流量。
        // 198.18.0.2 本來就在這張網卡的 /30 裡，直接到得了。
        // Windows: no peer address — there tun-rs turns it into a default gateway (a 0.0.0.0/0 route), so a VPN for one
        // network would take all traffic. 198.18.0.2 is inside the adapter's own /30 and reachable anyway.
        let peer = if cfg!(windows) { None } else { Some(DNS_ADDR) };
        let mut builder = tun_rs::DeviceBuilder::new().ipv4(TUN_ADDR, 30u8, peer).mtu(MTU);
        if o.block_v6 {
            builder = builder.ipv6(vpn::TUN_V6, 64u8);
        }
        #[cfg(windows)]
        {
            // 固定的識別碼：Windows 每看到一張新識別碼的網卡就多記一個「網路 N」；固定就只有一個。
            // A fixed identifier: Windows keeps one more "Network N" profile for every new adapter GUID; fixed means one.
            builder = builder.name(ADAPTER).device_guid(ADAPTER_GUID);
            if let Some(dll) = &o.wintun {
                builder = builder.wintun_file(dll.display().to_string());
            }
        }
        let how = if cfg!(windows) { "open the terminal as administrator" } else { "run as root / with sudo" };
        let dev = builder.build_async().with_context(|| format!("cannot create the network device ({how})"))?;
        let shown = dev.name().context("the network device has no name")?;
        // 指令裡怎麼指這張網卡：Windows 用介面編號，其他用名字。/ How commands name the device: its interface index on Windows, its name elsewhere.
        let name = if cfg!(windows) { dev.if_index().context("the network device has no interface index")?.to_string() } else { shown.clone() };
        // 先收回上一次被硬砍時留下的，再開這一次的記錄。/ First undo what a killed earlier run left, then open this run's record.
        sweep_leftovers();
        let _ledger = Ledger::open();
        // 先讓 Telepy 伺服器留在原本的路上，再把網段導進來（順序反了會有一瞬間自己咬自己）。
        // The Telepy server's exceptions go in first, the networks after (the other order swallows the connection for a moment).
        let bypass = Bypass::set_up(&o.bypass)?.map(|b| Arc::new(Mutex::new(b)));
        let undo_bypass = |b: &Option<Arc<Mutex<Bypass>>>| {
            if let Some(b) = b {
                if let Ok(mut b) = b.lock() {
                    b.undo();
                }
            }
        };
        let mut routed = vpn::routed_nets(&o.nets);
        if !o.dns_domains.is_empty() {
            routed.push(FAKE_NET);
        }
        // 已經連進這台電腦的人（Telepy 伺服器上 = 每台裝置的通道）也先留在原本的路上，路由一加他們才不會斷。
        // Whoever is already connected to this computer (on the Telepy server: every device's tunnel) keeps the original
        // path too, before the routes go in, so they don't stall when the routes appear.
        let listening = Arc::new(RwLock::new(HashSet::<u16>::new()));
        let mut already = 0usize;
        if let (Some(b), Some(sockets)) = (&bypass, read_sockets()) {
            if let Ok(mut b) = b.lock() {
                b.told = true;
                // 這台電腦自己所在的網段本來就直接到，不必（也不該）改走預設閘道。/ This computer's own networks are reached directly; they need no exception (and must not get one through the gateway).
                let own: Vec<Net> = crate::local_addrs().into_iter().map(|(ip, prefix)| Net::new(ip, prefix)).collect();
                for ip in sockets.callers().into_iter().filter(|ip| routed.iter().any(|n| n.contains(*ip)) && !own.iter().any(|n| n.contains(*ip))).take(CALLERS_MAX) {
                    already = already.saturating_add(usize::from(b.caller(ip, None)));
                }
                b.told = already > 0;
            }
            if let Ok(mut l) = listening.write() {
                *l = sockets.listening;
            }
        }
        for cmd in vpn::route_commands(os(), &name, &routed) {
            if let Err(e) = run_cmd_settled(&cmd).with_context(|| format!("adding the route ({})", cmd.join(" "))) {
                undo_bypass(&bypass);
                return Err(e);
            }
        }
        if o.block_v6 {
            let mut said = false;
            for cmd in vpn::v6_routes(os(), &name) {
                if let Err(e) = run_cmd(&cmd) {
                    if !said {
                        say!("  IPv6 could not be taken into the VPN ({e:#}). If this computer has IPv6, sites that support it may still see its own address.");
                        said = true;
                    }
                }
            }
        }
        let dns = match Dns::set_up(&name, &o.dns_domains) {
            Ok(d) => d,
            Err(e) => {
                undo_bypass(&bypass);
                return Err(e);
            }
        };
        let nets = o.nets.iter().map(Net::to_string).collect::<Vec<_>>().join(", ");
        let everything = o.nets.iter().any(|n| n.prefix == 0);
        let nets = if everything { "everything".to_string() } else { nets };
        // 一件事一行、標籤對齊，不擠成一長串。/ One thing a line with aligned labels, not one long run of text.
        say!("VPN up on {shown}: {nets}");
        say!("{}", vpn::up_line("carried", if o.agent.is_some() { "TCP and DNS; asking the device's carrier for ping and UDP" } else { "TCP and DNS; not ping or other UDP" }));
        if !everything {
            say!("{}", vpn::up_line("rest", vpn::REST_NOTE));
        }
        match (dns.domains.is_empty(), o.dns_server) {
            (true, _) => {}
            (false, Some(server)) => say!("{}", vpn::up_line("names", &format!("under {} are asked of {server}", dns.domains.join(", ")))),
            (false, None) => say!("{}", vpn::up_line("names", &format!("under {} are found by the device", dns.domains.join(", ")))),
        }
        if let Some(ips) = bypass.as_ref().and_then(|b| b.lock().ok().filter(|b| !b.added.is_empty()).map(|b| b.added.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(", "))) {
            say!("{}", vpn::up_line("kept", &format!("the Telepy server ({ips}) stays on your own network")));
        }
        match already {
            0 => {}
            1 => say!("{}", vpn::up_line("kept", "1 computer connected to this one keeps its own path")),
            n => say!("{}", vpn::up_line("kept", &format!("{n} computers connected to this one keep their own path"))),
        }
        if o.block_v6 {
            say!("{}", vpn::up_line("IPv6", "refused while it runs, so nothing leaves around the VPN"));
        }
        say!("  Press Ctrl-C to stop.");
        let block_v6 = o.block_v6;

        let dev = Arc::new(dev);
        let (to_stack, from_dev) = mpsc::channel::<Vec<u8>>(1024);
        let (to_dev, mut from_stack) = mpsc::unbounded_channel::<Vec<u8>>();
        let ctx = Arc::new(Ctx {
            socks: o.socks,
            domains: dns.domains.clone(),
            dns_server: o.dns_server,
            fake: Mutex::new(FakeDns::default()),
            down: AtomicBool::new(false),
            to_stack: to_stack.clone(),
            to_dev: to_dev.clone(),
            conns: Mutex::new(Conns::default()),
            said: Mutex::new(HashMap::new()),
            agent: Agent::new(o.agent.clone()),
            sshd_names: o.sshd_names,
            started: Instant::now(),
            max,
            ceiling,
            nets: o.nets.clone(),
            fake_routed: everything || !dns.domains.is_empty(),
            bypass: bypass.clone(),
            dns_by_device: Mutex::new(HashMap::new()),
        });
        tokio::spawn(run_agent(ctx.clone()));
        let (caller_tx, caller_rx) = std::sync::mpsc::channel::<(Ipv4Addr, u16)>();
        let reader = {
            let (dev, ctx) = (dev.clone(), ctx.clone());
            let listening = bypass.is_some().then(|| listening.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; MTU as usize + 64];
                // 剛報過的人（路由加好之前同一條連線還會再掉進來幾個封包）。/ Callers just reported (a few more packets arrive before the route is in).
                let mut reported: HashMap<Ipv4Addr, Instant> = HashMap::new();
                while let Ok(n) = dev.recv(&mut buf).await {
                    let p = buf.get(..n).unwrap_or_default().to_vec();
                    if block_v6 && p.first().is_some_and(|b| b >> 4 == 6) {
                        if let Some(reply) = vpn::reject_v6(&p) {
                            let _ = ctx.to_dev.send(reply);
                        }
                        continue;
                    }
                    // 這台電腦在回答連進來的人：不是 VPN 的流量，替對方留原本的路，這個封包丟掉（TCP 會重送，那時就走對了）。
                    // This computer answering someone who connected to it: not the VPN's traffic. Keep the caller's original
                    // path and drop this packet (TCP resends it, and then it takes the right way).
                    if let (Some(listening), Some(seg)) = (&listening, vpn::tcp_segment(&p)) {
                        let from_listener = (seg.syn && seg.ack) || (!seg.syn && listening.read().is_ok_and(|l| l.contains(&seg.src.port())));
                        if from_listener {
                            let key = (seg.src, seg.dst);
                            let known = ctx.conns.lock().is_ok_and(|c| c.live.contains_key(&key) || c.ready.contains_key(&key) || c.pending.contains(&key));
                            let ports = listening.read().map(|l| l.clone()).unwrap_or_default();
                            if let Some(ip) = vpn::answers_a_caller(&seg, known, &ports) {
                                let now = Instant::now();
                                if reported.get(&ip).is_none_or(|at| now.duration_since(*at) >= Duration::from_secs(1)) {
                                    reported.retain(|_, at| now.duration_since(*at) < Duration::from_secs(60));
                                    reported.insert(ip, now);
                                    let _ = caller_tx.send((ip, seg.src.port()));
                                }
                                continue;
                            }
                        }
                    }
                    match vpn::classify(&p) {
                        Inbound::Pass => {
                            if to_stack.send(p).await.is_err() {
                                break;
                            }
                        }
                        Inbound::Connect(syn) => on_syn(&ctx, syn, p).await,
                        Inbound::Ping(echo) => on_ping(&ctx, echo, p),
                        Inbound::Udp(d) if ctx.agent.up() => {
                            tokio::spawn(udp_out(ctx.clone(), d));
                        }
                        // 沒有 carrier：DNS 交給堆疊改走 TCP，其他的回 ICMP 禁止。/ Without the carrier: DNS goes as TCP, the rest is refused.
                        Inbound::Udp(d) if d.dst.port() == 53 => {
                            if to_stack.send(p).await.is_err() {
                                break;
                            }
                        }
                        Inbound::Udp(d) => {
                            if let Some(reply) = vpn::icmp_prohibited(&p, DNS_ADDR) {
                                let _ = ctx.to_dev.send(reply);
                            }
                            ctx.refused(&Refused::Udp(d.dst));
                        }
                        Inbound::Refuse(why) => {
                            if let Some(reply) = vpn::icmp_prohibited(&p, DNS_ADDR) {
                                let _ = ctx.to_dev.send(reply);
                            }
                            ctx.refused(&why);
                        }
                        Inbound::Drop => {}
                    }
                }
            })
        };
        let writer = {
            let dev = dev.clone();
            tokio::spawn(async move {
                while let Some(p) = from_stack.recv().await {
                    if dev.send(&p).await.is_err() {
                        break;
                    }
                }
            })
        };
        let mut cfg = IpStackConfig::default();
        cfg.mtu(MTU).map_err(|e| anyhow!("{e:?}"))?;
        let mut tcp = TcpConfig::default();
        tcp.timeout = IDLE;
        cfg.with_tcp_config(tcp);
        let mut stack = IpStack::new(cfg, Packets { rx: from_dev, tx: to_dev });

        // 關掉終端機（SIGHUP）、SIGTERM；Windows：關掉視窗、Ctrl+Break（關視窗後系統只給幾秒，路由會跟著網卡一起消失）。
        // 服務或藏起來的程序沒有主控台，沒有人會按 Ctrl-C：那裡靠 `stop`，註冊不到訊號也不算錯。
        // A closed terminal (SIGHUP), SIGTERM; on Windows a closed window or Ctrl+Break (the system allows a few seconds
        // after a closed window; the routes go with the adapter anyway). A service or a hidden process has no console
        // and nobody to press Ctrl-C: `stop` ends it there, and a signal that can't be registered is not an error.
        #[cfg(windows)]
        let console = o.stop.is_none();
        let (sig_tx, mut sig_rx) = mpsc::channel::<()>(1);
        #[cfg(unix)]
        // Ctrl-C（SIGINT）也在這裡註冊一次、一直聽著。不能放在下面的 select 裡每圈重新聽：流量大時 Ctrl-C 跟封包
        // 同時到，select 先挑到封包那一支，聽 Ctrl-C 的那個就被丟掉，按了等於沒按。
        // Ctrl-C (SIGINT) is registered here once and listened to for good. Never inside the select below, which would
        // listen anew every round: under load a Ctrl-C arriving together with a packet was dropped whenever the select
        // picked the packet's branch first, so the key press did nothing.
        for kind in [tokio::signal::unix::SignalKind::interrupt(), tokio::signal::unix::SignalKind::terminate(), tokio::signal::unix::SignalKind::hangup()] {
            let Ok(mut sig) = tokio::signal::unix::signal(kind) else { continue };
            let tx = sig_tx.clone();
            tokio::spawn(async move {
                sig.recv().await;
                let _ = tx.send(()).await;
            });
        }
        #[cfg(windows)]
        if console {
            if let Ok(mut sig) = tokio::signal::windows::ctrl_c() {
                let tx = sig_tx.clone();
                tokio::spawn(async move {
                    sig.recv().await;
                    let _ = tx.send(()).await;
                });
            }
            if let Ok(mut sig) = tokio::signal::windows::ctrl_close() {
                let tx = sig_tx.clone();
                tokio::spawn(async move {
                    sig.recv().await;
                    let _ = tx.send(()).await;
                });
            }
            if let Ok(mut sig) = tokio::signal::windows::ctrl_break() {
                let tx = sig_tx.clone();
                tokio::spawn(async move {
                    sig.recv().await;
                    let _ = tx.send(()).await;
                });
            }
        }
        let mut watch = tokio::time::interval(Duration::from_millis(500));
        // 例外路由的維護（另一條執行緒：查名稱、跑指令會卡住）：有人連進來就加、定期重查 Telepy 伺服器的位址、
        // 定期看連線表（在聽的埠、誰已經走了）。
        // Keeping the exceptions (its own thread: lookups and commands block): add a caller when one shows up, look the
        // Telepy server up again now and then, and read the sockets regularly (listening ports, who has left).
        let stop_refresh = Arc::new(AtomicBool::new(false));
        if let Some(b) = bypass.clone() {
            let (stop, listening) = (stop_refresh.clone(), listening.clone());
            std::thread::spawn(move || {
                let (mut hosts_at, mut sockets_at) = (Instant::now(), Instant::now());
                while !stop.load(Ordering::Relaxed) {
                    match caller_rx.recv_timeout(Duration::from_millis(500)) {
                        Ok((ip, port)) => {
                            if let Ok(mut b) = b.lock() {
                                b.caller(ip, Some(port));
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(500)),
                    }
                    if sockets_at.elapsed() >= SOCKETS_EVERY {
                        sockets_at = Instant::now();
                        if let Some(sockets) = read_sockets() {
                            if let Ok(mut b) = b.lock() {
                                b.sweep(&sockets.peers());
                            }
                            if let Ok(mut l) = listening.write() {
                                *l = sockets.listening;
                            }
                        }
                    }
                    if hosts_at.elapsed() >= BYPASS_EVERY {
                        hosts_at = Instant::now();
                        // 鎖只拿來抄名單與記結果；查名稱在鎖外面。/ The lock only covers copying the list and recording the result.
                        let hosts = b.lock().map(|b| b.hosts.clone()).unwrap_or_default();
                        let found = look_up(&hosts);
                        if let Ok(mut b) = b.lock() {
                            b.keep(found);
                        }
                    }
                }
            });
        }
        // 每條 TCP 連線的工作都記在這裡，收工時要在執行環境還活著的時候一條一條結束掉（原因見迴圈後面）。
        // Every TCP connection's task is kept here: at the end they must be finished while the runtime is still alive
        // (why: after the loop).
        let mut relays = tokio::task::JoinSet::new();
        let result: Result<()> = loop {
            tokio::select! {
                // 結束了的收掉，不然這個集合只會長大。/ Reap the finished ones, or the set only grows.
                Some(_) = relays.join_next(), if !relays.is_empty() => {}
                s = stack.accept() => match s {
                    Ok(IpStackStream::Tcp(tcp)) => {
                        let (SocketAddr::V4(src), SocketAddr::V4(dst)) = (tcp.local_addr(), tcp.peer_addr()) else { continue };
                        let (up, live) = ctx.accepted((src, dst));
                        relays.spawn(relay(ctx.clone(), tcp, (src, dst), up, live));
                    }
                    Ok(IpStackStream::Udp(udp)) => {
                        let SocketAddr::V4(to) = udp.peer_addr() else { continue };
                        if to == SocketAddrV4::new(DNS_ADDR, 53) {
                            tokio::spawn(answer_here(ctx.clone(), udp));
                        } else if to.port() == 53 {
                            tokio::spawn(dns_relay(ctx.clone(), udp, *to.ip()));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => break Err(anyhow!("the network stack stopped: {e:?}")),
                },
                // `sig_tx` 還在這個範圍裡，所以 None 不會出現。/ `sig_tx` is still in scope, so this never yields None.
                Some(()) = sig_rx.recv() => break Ok(()),
                _ = watch.tick() => {
                    // `vpn_ended`：同一個程序裡顧 SSH 的那一邊說「這條連線在 Telepy 被結束了」（另一個程序時由 `stop` 或關掉的管子傳過來）。
                    // `vpn_ended`: the side keeping SSH up, in this same process, says the connection was ended in Telepy (from another process it arrives as `stop` or the closed pipe).
                    if o.owner.is_some_and(|pid| !alive(pid)) || o.stop.as_ref().is_some_and(|s| s.load(Ordering::SeqCst)) || crate::vpn_ended() {
                        break Ok(());
                    }
                }
            }
        };
        // 先讓顧 SSH 的那一邊知道是收工，不是斷線（Windows 上 Ctrl-C 同時也停掉了 ssh）。
        // Tell the side keeping SSH up that this is the end, not a drop (on Windows Ctrl-C stopped ssh too).
        crate::vpn_stop_now();
        drop(sig_tx);
        // 還開著的 TCP 連線先在這裡結束。ipstack 的連線被丟掉時會**同步等**它自己的背景工作結束；留到執行環境關閉時
        // 才丟，那個工作永遠不會結束，程序就卡在「VPN down.」之後不退出——Ctrl-C 當下只要有一條連線開著就會這樣
        // （`--all` 的電腦上一定有）。等不到 3 秒就不等了，後面 `run` 關執行環境時也有期限。
        // Finish the TCP connections that are still open, here. An ipstack stream **waits synchronously** for its own
        // background task when dropped; dropped only at runtime shutdown that task never ends, and the process hung
        // after "VPN down." instead of exiting — with any connection open at Ctrl-C, which a computer running `--all`
        // always has. Give up after 3 s; `run` also shuts the runtime down with a time limit.
        relays.abort_all();
        let _ = tokio::time::timeout(Duration::from_secs(3), async { while relays.join_next().await.is_some() {} }).await;
        reader.abort();
        writer.abort();
        dns.undo();
        stop_refresh.store(true, Ordering::Relaxed);
        undo_bypass(&bypass);
        end_socks_ssh(o.socks);
        say!("VPN down.");
        result
    })
}

/// 這個程序還在不在（root 對誰都能 `kill(pid, 0)`）。/ Whether a process still exists.
#[cfg(not(unix))]
fn alive(_: u32) -> bool {
    // Windows 上引擎就在 `telepy vpn` 自己裡面，沒有另一個要顧的程序。/ On Windows the engine runs inside `telepy vpn` itself.
    true
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    let found = unsafe { libc::kill(pid, 0) } == 0;
    found || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// 這次執行的記錄檔與內容（[`vpn::Leftovers`]）。/ This run's record file and what it holds ([`vpn::Leftovers`]).
static LEDGER: Mutex<Option<(std::path::PathBuf, vpn::Leftovers)>> = Mutex::new(None);

/// 改記錄並寫回檔案（沒開記錄就什麼都不做）。/ Change the record and write it out (nothing when no record is open).
fn ledger_update(f: impl FnOnce(&mut vpn::Leftovers)) {
    let Ok(mut g) = LEDGER.lock() else { return };
    if let Some((path, l)) = g.as_mut() {
        f(l);
        let _ = std::fs::write(path, l.to_text());
    }
}

/// 開著的記錄；離開時（收工或啟動到一半出錯）全部收回了就刪掉檔案，還有沒收回的就留給下一次。
/// The open record; when dropped (a stop, or an error halfway through the start) the file goes once everything was
/// undone, and stays for the next start otherwise.
struct Ledger;

impl Ledger {
    fn open() -> Ledger {
        let dir = vpn::leftovers_dir(os());
        if std::fs::create_dir_all(&dir).is_ok() {
            if let Ok(mut g) = LEDGER.lock() {
                *g = Some((dir.join(format!("{}.state", std::process::id())), vpn::Leftovers::default()));
            }
        }
        Ledger
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        let Ok(mut g) = LEDGER.lock() else { return };
        if let Some((path, l)) = g.take() {
            if l.is_empty() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// 收回之前被硬砍的執行留下的（記錄檔裡程序已經不在的那些），macOS 上還有舊版留下、沒有記錄的 `/etc/resolver` 檔。
/// Undo what killed earlier runs left (records whose process is gone), and on macOS `/etc/resolver` files an older
/// version left with no record.
fn sweep_leftovers() {
    let dir = vpn::leftovers_dir(os());
    let mut kept_files: HashSet<String> = HashSet::new();
    let (mut routes, mut names) = (0usize, 0usize);
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().to_string();
        let Some(pid) = vpn::leftovers_pid(&file) else { continue };
        let l = vpn::Leftovers::parse(&std::fs::read_to_string(entry.path()).unwrap_or_default());
        if pid == std::process::id() || pid_alive(pid) {
            kept_files.extend(l.files);
            continue;
        }
        if let Some(via) = &l.via {
            for ip in &l.ips {
                routes = routes.saturating_add(usize::from(run_cmd(&vpn::bypass_del(os(), via, *ip)).is_ok()));
            }
        }
        for f in &l.files {
            if std::fs::read_to_string(f).is_ok_and(|t| t.contains("telepy vpn")) && std::fs::remove_file(f).is_ok() {
                names = names.saturating_add(1);
            }
        }
        if !l.nrpt.is_empty() && run_cmd(&vpn::windows_nrpt_remove(&l.nrpt)).is_ok() {
            names = names.saturating_add(l.nrpt.len());
        }
        let _ = std::fs::remove_file(entry.path());
    }
    if os() == Os::Macos {
        for entry in std::fs::read_dir("/etc/resolver").into_iter().flatten().flatten() {
            let path = entry.path().display().to_string();
            if !kept_files.contains(&path) && std::fs::read_to_string(&path).is_ok_and(|t| t.starts_with("# telepy vpn")) && std::fs::remove_file(&path).is_ok() {
                names = names.saturating_add(1);
            }
        }
    }
    let what = [(routes, "route"), (names, "name setting")].iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}{}", if *n == 1 { "" } else { "s" })).collect::<Vec<_>>();
    if !what.is_empty() {
        say!("  An earlier telepy vpn was stopped without cleaning up; removed what it left: {}.", what.join(" and "));
    }
}

/// 啟動這個 VPN 的 `ssh -D` 如果還在（`telepy vpn` 被硬砍了），把它結束：不然它一直佔著 port、裝置那邊也一直看到
/// 一個 SSH 連線。只動在那個 127.0.0.1 port 上聽、而且是 ssh 的程序。
/// End the `ssh -D` this VPN used if it is still there (`telepy vpn` was killed): it would hold the port and keep an SSH
/// session open on the device. Only a process that is ssh and listens on that 127.0.0.1 port.
fn end_socks_ssh(socks: SocketAddr) {
    let Some((pid, name)) = socks_owner(socks) else { return };
    if name != "ssh" {
        return;
    }
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    #[cfg(windows)]
    let _ = run_cmd(&["taskkill".into(), "/PID".into(), pid.to_string(), "/F".into()]);
}

/// 誰在本機的 SOCKS port 上聽：(pid, 程式名稱)。查不到（Linux 不查、指令失敗）= `None`。
/// Who listens on the local SOCKS port: (pid, program name). `None` when it can't be told (never looked up on Linux, or the command failed).
fn socks_owner(socks: SocketAddr) -> Option<(u32, String)> {
    if !socks.ip().is_loopback() {
        return None;
    }
    let cmd = vpn::socks_owner_command(os(), socks.port())?;
    let out = command_of(&cmd)?.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    vpn::parse_socks_owner(os(), &String::from_utf8_lossy(&out.stdout))
}

/// 這個 pid 的程序還在不在（看記錄檔是不是還有人在用）。/ Whether the process with this pid still runs (is a record still in use).
#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    alive(pid)
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// argv → 可以跑的指令；空的 argv = None。/ An argv as a command that can be run; None for an empty one.
fn command_of<S: AsRef<std::ffi::OsStr>>(argv: &[S]) -> Option<std::process::Command> {
    let (program, args) = argv.split_first()?;
    let mut command = std::process::Command::new(program);
    command.args(args);
    Some(command)
}

fn run_cmd(cmd: &[String]) -> Result<()> {
    let mut command = command_of(cmd).context("there is no command to run")?;
    let out = command.output().with_context(|| format!("cannot run {}", cmd.first().map_or("", String::as_str)))?;
    if !out.status.success() {
        // netsh 把錯誤印在 stdout（而且是系統語言的編碼）。/ netsh prints its errors on stdout (in the system's own encoding).
        let said = if out.stderr.iter().any(|b| !b.is_ascii_whitespace()) { &out.stderr } else { &out.stdout };
        bail!("{}", String::from_utf8_lossy(said).trim());
    }
    Ok(())
}

/// 加路由。Windows 上網卡剛建好的頭一兩秒系統可能還沒認得它，所以失敗就再試幾次。
/// Add a route. On Windows the system may not know a brand-new adapter for a second or two, so a failure is retried a few times.
fn run_cmd_settled(cmd: &[String]) -> Result<()> {
    let tries = if cfg!(windows) { 10 } else { 1 };
    let mut last = run_cmd(cmd);
    for _ in 1..tries {
        if last.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
        last = run_cmd(cmd);
    }
    last
}

/// (程式那頭, 目的地)。/ (the program's end, the destination).
type Key = (SocketAddrV4, SocketAddrV4);

/// 一條正在轉的連線，引擎其他地方看得到的部分。/ What the rest of the engine sees of a connection being relayed.
#[derive(Default)]
struct Live {
    /// 最後一次有資料經過（引擎啟動後的毫秒數）。/ When data last passed (milliseconds since the engine started).
    seen: AtomicU64,
    /// 有一頭已經講完了（讀到它的結尾）。/ One side has finished (its end was read).
    closing: AtomicBool,
    /// 剛有一頭講完：叫 `relay` 開始算安靜的期限。/ A side just finished: tells `relay` to start the quiet deadline.
    ending: tokio::sync::Notify,
    /// 滿了、要它讓位。/ The VPN is full and this one has to make room.
    cut: tokio::sync::Notify,
}

/// 連線在哪一步：連線中、連上了等堆疊接、已經在轉。/ Where connections stand: connecting, connected waiting, relaying.
#[derive(Default)]
struct Conns {
    pending: HashSet<Key>,
    ready: HashMap<Key, (Up, Instant)>,
    live: HashMap<Key, Arc<Live>>,
}

impl Conns {
    fn held(&self) -> usize {
        self.pending.len().saturating_add(self.ready.len()).saturating_add(self.live.len())
    }
}

/// 轉連線時共用的東西。/ What the relays share.
struct Ctx {
    socks: SocketAddr,
    domains: Vec<String>,
    dns_server: Option<Ipv4Addr>,
    fake: Mutex<FakeDns>,
    /// SSH 那頭連不到（只說一次，回來再說一次）。/ The SSH side is unreachable (said once, and again when it's back).
    down: AtomicBool,
    to_stack: mpsc::Sender<Vec<u8>>,
    to_dev: mpsc::UnboundedSender<Vec<u8>>,
    conns: Mutex<Conns>,
    said: Mutex<HashMap<String, Instant>>,
    agent: Agent,
    sshd_names: bool,
    /// `Live.seen` 從這裡算起。/ `Live.seen` counts from here.
    started: Instant,
    /// 同時最多帶幾條連線（`vpn::max_connections`）。/ How many connections are carried at once (`vpn::max_connections`).
    max: usize,
    /// 那個上限是誰定的（滿了的時候要說）。/ What sets that limit (said when the VPN is full).
    ceiling: vpn::Ceiling,
    /// 使用者要導的網段（`--all` = 一個 /0）。/ The networks asked for (`--all` = one /0).
    nets: Vec<Net>,
    /// 假位址有沒有導進來（`--all` 或給了網域）。/ Whether the fake addresses are routed in (`--all`, or domains were given).
    fake_routed: bool,
    /// 例外路由（沒有預設路由可留時是 None）。/ The exceptions (None when there is no default route to keep anything on).
    bypass: Option<Arc<Mutex<Bypass>>>,
    /// 經裝置問不到、名稱改由裝置找的 DNS 伺服器：什麼時候開始的、是不是正在背景重試。
    /// DNS servers that could not be asked through the device, whose names the device finds instead: since when, and whether a retry is running.
    dns_by_device: Mutex<HashMap<Ipv4Addr, (Instant, bool)>>,
}

enum Fail {
    /// SSH 那頭不在（重連中）：不回 RST，程式會自己重送 SYN。/ The SSH side is away (reconnecting): no RST, the program resends its SYN.
    Down,
    Refused(String),
    /// 是這台電腦這一頭帶不動了（ssh 帶滿、開不出 socket），跟目的地無關。/ This computer's own side can't take more (ssh is full, no socket to be had); nothing to do with the destination.
    Busy(&'static str),
}

impl Ctx {
    /// 同一句話一分鐘內只說一次。/ Say the same thing at most once a minute.
    fn note(&self, key: String, line: String) {
        let Ok(mut said) = self.said.lock() else { return };
        let now = Instant::now();
        if said.get(&key).is_some_and(|t| now.duration_since(*t) < NOTE_EVERY) {
            return;
        }
        said.insert(key, now);
        say!("  {line}");
    }

    fn refused(&self, why: &Refused) {
        // 給了 --carrier 卻沒找到 carrier：不要再叫人加 --carrier。/ --carrier given but none found: don't suggest it again.
        // 「加 --carrier」由 `telepy vpn` 自己在走 SSH 時說（經裝置代理時不能加）。/ "Add --carrier" is said by `telepy vpn` on the SSH path (the proxy path can't take it).
        let without = if self.agent.link.is_some() { "without a carrier on the device" } else { "without the device's carrier" };
        match why {
            Refused::Ping(ip) => self.note(format!("ping {ip}"), format!("ping {ip}: ping (ICMP) doesn't go through the VPN {without}; TCP does. To check a host, try a port: nc -vz {ip} 22")),
            // 一分鐘一句就好，不要每個目的地各一句：`--all` 時瀏覽器的 QUIC 會連幾十個站。
            // One line a minute, not one per destination: with `--all` a browser's QUIC reaches dozens of sites.
            Refused::Udp(to) => self.note("udp".to_string(), format!("UDP (seen to {to}) doesn't go through the VPN {without}; DNS does, as TCP. Programs fall back to TCP.")),
            Refused::Other(proto) => self.note(format!("proto {proto}"), format!("IP protocol {proto} doesn't go through the VPN, only TCP does.")),
        }
    }

    /// 假位址背後的名稱。/ The name behind a fake address.
    fn name_of(&self, ip: Ipv4Addr) -> Option<String> {
        let mut fake = self.fake.lock().ok()?;
        // 連過 = 用到：位址發完時，收回的是最久沒用到的。/ Connected to = used: when the addresses run out, the one unused the longest goes.
        fake.touch(ip);
        fake.name_of(ip).map(str::to_string)
    }

    /// 一台 DNS 伺服器經裝置問不到：照 [`vpn::dns_way`] 決定怎麼辦、做掉、說一句。回傳決定（None = 跟那台伺服器無關）。
    /// A DNS server could not be asked through the device: decide with [`vpn::dns_way`], do it, say one line. Returns
    /// the decision (None = nothing to do with that server).
    async fn dns_failed(&self, server: Ipv4Addr, fail: &vpn::DnsFail) -> Option<vpn::DnsWay> {
        let named = self.nets.iter().any(|n| n.prefix > 0 && n.contains(server));
        let device_names = self.sshd_names && self.fake_routed;
        let mut way = vpn::dns_way(server, fail, named, self.bypass.is_some(), device_names)?;
        if way == vpn::DnsWay::Own {
            // 加路由是跑指令（會卡住）：不在這條工作上做。/ Adding the route runs a command (blocking): not on this task.
            let kept = match self.bypass.clone() {
                Some(b) => tokio::task::spawn_blocking(move || b.lock().is_ok_and(|mut b| b.keep_ip(server))).await.unwrap_or(false),
                None => false,
            };
            if !kept {
                way = vpn::dns_way(server, fail, named, false, device_names)?;
            }
        }
        if way == vpn::DnsWay::ByDevice {
            if let Ok(mut by_device) = self.dns_by_device.lock() {
                by_device.insert(server, (Instant::now(), false));
            }
        }
        self.note(format!("dns {server}"), vpn::dns_note(server, fail, way, !self.sshd_names));
        Some(way)
    }

    /// 這個位址真正要去哪：一般位址就是它；假位址 = 它的名稱，有 carrier 時請裝置查成位址。
    /// Where this address really goes: an ordinary one is itself; a fake one is its name, looked up on the device when
    /// the carrier is there.
    async fn real_ip(&self, ip: Ipv4Addr) -> Result<Ipv4Addr, String> {
        if !FAKE_NET.contains(ip) {
            return Ok(ip);
        }
        let name = self.name_of(ip).ok_or("a name from before a restart; look it up again")?;
        match self.agent.resolve(&name).await {
            Some(ips) => ips.first().copied().ok_or_else(|| format!("{name}: no such name on the device")),
            None => Err(format!("{name}: names need the device's carrier here")),
        }
    }

    /// 連到這個位址要送的 SOCKS5 請求與說給人看的名字。假位址：有 carrier 時由它查成位址，否則把名稱交給裝置的
    /// sshd（Mac 不行）。/ The SOCKS5 request for this address and the name to show. A fake address is looked up by the
    /// carrier when it is there, else the name goes to the device's sshd (not on a Mac).
    async fn request(&self, ip: Ipv4Addr, port: u16) -> Result<(Vec<u8>, String), String> {
        if !FAKE_NET.contains(ip) {
            return Ok((vpn::socks5_connect(ip, port), ip.to_string()));
        }
        let name = self.name_of(ip).ok_or("a name from before a restart; look it up again")?;
        if self.agent.up() {
            let real = self.real_ip(ip).await?;
            return Ok((vpn::socks5_connect(real, port), name));
        }
        if !self.sshd_names {
            return Err(format!("{name}: the device is a Mac, whose sshd can't take a name; names need its carrier or --dns-server"));
        }
        Ok((vpn::socks5_connect_name(&name, port).ok_or("a name too long for SOCKS")?, name))
    }

    /// 堆疊接下一條連線：拿走先連好的那頭。/ The stack accepted a connection: take the upstream connected for it.
    fn accepted(&self, key: Key) -> (Option<Up>, Arc<Live>) {
        let live = Arc::new(Live::default());
        live.seen.store(self.now_ms(), Ordering::Relaxed);
        let Ok(mut c) = self.conns.lock() else { return (None, live) };
        c.live.insert(key, live.clone());
        (c.ready.remove(&key).map(|(s, _)| s), live)
    }

    /// 這條轉完了。只拿掉它自己那一筆：被要求讓位的那條已經不在表裡，同一組位址可能已經是下一條連線的了。
    /// This relay is over. Only its own entry goes: one that was asked to make room is no longer listed, and the same
    /// addresses may already belong to the next connection.
    fn finished(&self, key: Key, live: &Arc<Live>) {
        if let Ok(mut c) = self.conns.lock() {
            if c.live.get(&key).is_some_and(|l| Arc::ptr_eq(l, live)) {
                c.live.remove(&key);
            }
        }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// 新連線的 SYN：已經在轉 / 已經連上的重送照常交給堆疊；連線中的重送丟掉；新的先去連。
/// A new connection's SYN: a resend for one relaying / connected goes to the stack; a resend while connecting is
/// dropped; a new one starts connecting.
async fn on_syn(ctx: &Arc<Ctx>, syn: Syn, packet: Vec<u8>) {
    let key = (syn.src, syn.dst);
    let mut full = (ctx.max, ctx.ceiling);
    // 新的 = Some(有沒有位子)；None = 已經連上的重送。/ A new one = Some(whether there is room); None = a resend for one already connected.
    let start = {
        let Ok(mut c) = ctx.conns.lock() else { return };
        if c.live.contains_key(&key) || c.ready.contains_key(&key) {
            None
        } else if c.pending.contains(&key) {
            return;
        } else {
            let now = Instant::now();
            c.ready.retain(|_, (_, at)| now.duration_since(*at) < READY_FOR);
            // 滿了：先請一條「一頭已經講完」的讓位；沒有就拒絕這條新的（兩頭都開著的不動）。
            // Full: a connection with one side finished makes room first; with none, this new one is refused (ones open both ways are never touched).
            // 經 carrier 走的連線不佔這台電腦的檔案，也不佔 ssh 的位子：只有引擎自己的上限。
            // Connections carried by the carrier take no file on this computer and no place in ssh: only the engine's own limit counts.
            let over_agent = ctx.agent.carries_tcp();
            let (max, ceiling) = if over_agent { (vpn::MOST_CONNECTIONS, vpn::Ceiling::BuiltIn) } else { (ctx.max, ctx.ceiling) };
            full = (max, ceiling);
            let mut room = c.held() < max;
            if !room {
                let ending = vpn::quietest_closing(c.live.iter().map(|(k, l)| (*k, l.closing.load(Ordering::Relaxed), l.seen.load(Ordering::Relaxed))));
                if let Some(gone) = ending.and_then(|k| c.live.remove(&k)) {
                    gone.cut.notify_one();
                    room = true;
                }
            }
            if room {
                c.pending.insert(key);
            }
            Some(room)
        }
    };
    match start {
        None => {
            let _ = ctx.to_stack.send(packet).await;
            return;
        }
        Some(false) => {
            let _ = ctx.to_dev.send(vpn::rst_for(&syn));
            ctx.note("full".to_string(), vpn::full_note(full.1, full.0));
            return;
        }
        Some(true) => {}
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let outcome = connect(&ctx, *syn.dst.ip(), syn.dst.port()).await;
        // 先在鎖裡記好，鎖放掉之後才送封包。`None` = 放行；`Some((哪一種, 要說的話))` = 回 RST 並說明。
        // Record under the lock, send packets after releasing it. `None` = let it through; `Some((which kind, the line))` = an RST and that note.
        let refused = {
            let Ok(mut c) = ctx.conns.lock() else { return };
            c.pending.remove(&key);
            match outcome {
                Ok(up) => {
                    c.ready.insert(key, (up, Instant::now()));
                    None
                }
                Err((Fail::Down, _)) => return,
                Err((Fail::Refused(why), what)) => {
                    let port = syn.dst.port();
                    Some((format!("refused {what}:{port}"), format!("{what}:{port}: {why}")))
                }
                // 跟目的地無關：一分鐘一句，不是每個目的地各一句。/ Not about the destination: one line a minute, not one per destination.
                Err((Fail::Busy(why), _)) => Some(("busy".to_string(), why.to_string())),
            }
        };
        match refused {
            None => {
                let _ = ctx.to_stack.send(packet).await;
            }
            Some((kind, line)) => {
                let _ = ctx.to_dev.send(vpn::rst_for(&syn));
                ctx.note(kind, line);
            }
        }
    });
}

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
async fn relay(ctx: Arc<Ctx>, tcp: ipstack::IpStackTcpStream, key: Key, up: Option<Up>, live: Arc<Live>) {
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
enum Up {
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
struct AgentStream {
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
    std::io::Error::new(std::io::ErrorKind::ConnectionReset, "the device's end of the connection is gone")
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

/// 從裝置連到這個位址：agent 會帶 TCP 就經它（不佔 ssh 的位子、放掉時裝置那頭馬上關），否則經本機的 SOCKS。
/// 失敗時連同說給人看的名字一起回。`TELEPY_VPN_TCP=ssh` = 一律走 SOCKS（實驗室比較兩條路用）。
/// Connect to this address from the device: through the agent when it carries TCP (no place taken in ssh, and the
/// device's end closes at once when let go), else through the local SOCKS. A failure comes with the name to show.
/// `TELEPY_VPN_TCP=ssh` = always the SOCKS (for the lab, to compare the two ways).
async fn connect(ctx: &Arc<Ctx>, ip: Ipv4Addr, port: u16) -> std::result::Result<Up, (Fail, String)> {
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

/// 請 agent 從裝置開一條 TCP 連線。`Ok(None)` = agent 不在（或剛斷）。
/// Ask the agent to open a TCP connection from the device. `Ok(None)` = the agent is not there (or just dropped).
async fn agent_tcp(ctx: &Arc<Ctx>, to: SocketAddrV4) -> std::result::Result<Option<AgentStream>, Fail> {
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
            return Err(Fail::Refused("the device's carrier didn't answer in time".to_string()));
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
struct Agent {
    link: Option<(SocketAddr, Vec<u8>)>,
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
    fn new(link: Option<(SocketAddr, Vec<u8>)>) -> Agent {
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

    fn up(&self) -> bool {
        self.tx.lock().is_ok_and(|t| t.is_some())
    }

    /// TCP 連線現在是不是經 agent 走。/ Whether TCP connections go through the agent right now.
    fn carries_tcp(&self) -> bool {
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

    async fn resolve(&self, name: &str) -> Option<Vec<Ipv4Addr>> {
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
async fn run_agent(ctx: Arc<Ctx>) {
    let Some((addr, token)) = ctx.agent.link.clone() else { return };
    loop {
        let end = agent_session(&ctx, addr, &token).await;
        ctx.agent.reset();
        if let AgentEnd::NoCarrier = end {
            say!("  No Telepy carrier that can help was found on the device (one is installed with the automatic or web-port way, and needs this release or newer), so ping and UDP other than DNS don't go through.");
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
fn on_ping(ctx: &Arc<Ctx>, echo: Echo, packet: Vec<u8>) {
    let refuse = |ctx: &Ctx, packet: &[u8]| {
        if let Some(reply) = vpn::icmp_prohibited(packet, DNS_ADDR) {
            let _ = ctx.to_dev.send(reply);
        }
    };
    if !ctx.agent.up() || !ctx.agent.can_ping.load(Ordering::Relaxed) {
        refuse(ctx, &packet);
        if ctx.agent.up() {
            ctx.note(format!("ping {}", echo.dst), format!("ping {}: the account you log in with may not ping on the device (Linux: net.ipv4.ping_group_range).", echo.dst));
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
                ctx.note(format!("ping {}", echo.dst), format!("ping {}: the account you log in with may not ping on the device (Linux: net.ipv4.ping_group_range).", echo.dst));
            }
            // 沒回應就像真的網路一樣不回。/ No answer, like a real network.
            _ => {}
        }
    });
}

/// 一個 UDP 封包經裝置的 carrier 送出。/ One UDP datagram sent through the device's carrier.
async fn udp_out(ctx: Arc<Ctx>, d: Datagram) {
    let to = match ctx.real_ip(*d.dst.ip()).await {
        Ok(ip) => SocketAddrV4::new(ip, d.dst.port()),
        Err(why) => {
            ctx.note(format!("udp {}", d.dst), format!("UDP to {}: {why}", d.dst));
            return;
        }
    };
    let flow = ctx.agent.flow((d.src, d.dst));
    ctx.agent.send(Frame::UdpOut { flow, to, data: d.data }).await;
}

/// 經本機的 SOCKS5（`ssh -D`）連到目的地。/ Connect through the local SOCKS5 (`ssh -D`).
async fn socks_connect(ctx: &Ctx, request: &[u8]) -> std::result::Result<TcpStream, Fail> {
    socks_connect_within(ctx, request, Duration::from_secs(20)).await
}

/// 同上；`device_wait` = 裝置最多花多久把連線接通。/ The same; `device_wait` = how long the device may take to get through.
async fn socks_connect_within(ctx: &Ctx, request: &[u8], device_wait: Duration) -> std::result::Result<TcpStream, Fail> {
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
        Ok(Err(e)) if out_of_files(&e) => return Err(Fail::Busy("This computer can't open another connection right now (too many open files); new ones are refused until others close.")),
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
        Err(_) => return Err(Fail::Busy("ssh on this computer isn't taking new connections (it holds all it can); new ones are refused until others close.")),
        Ok(ok) if !ok || hello != [5, 0] => return Err(Fail::Down),
        Ok(_) => {}
    }
    s.write_all(request).await.map_err(|_| Fail::Down)?;
    let mut head = [0u8; 4];
    match tokio::time::timeout(device_wait, s.read_exact(&mut head)).await {
        Err(_) => return Err(refused(&format!("the device didn't get through within {} seconds", device_wait.as_secs()))),
        // ssh -D 在裝置開不出連線時直接關掉（不回 SOCKS 錯誤）。/ ssh -D just closes when the device couldn't open it.
        Ok(Err(_)) => return Err(refused("the device couldn't connect (refused, unreachable, or no such name there)")),
        Ok(Ok(_)) => {}
    }
    let rest = vpn::socks5_reply_rest(head).map_err(|e| refused(&e))?;
    let mut skip = vec![0u8; rest];
    s.read_exact(&mut skip).await.map_err(|_| refused("the SOCKS reply was cut short"))?;
    Ok(s)
}

/// 一個 DNS 查詢經 SOCKS 用 TCP 問那台 DNS 伺服器。問不到時說是哪一種（`vpn::DnsFail`）。
/// One DNS query asked of a server over TCP through SOCKS. A failure says which kind (`vpn::DnsFail`).
async fn dns_over_tcp(ctx: &Ctx, server: Ipv4Addr, query: &[u8]) -> std::result::Result<Vec<u8>, vpn::DnsFail> {
    let mut s = match socks_connect_within(ctx, &vpn::socks5_connect(server, 53), DNS_CONNECT).await {
        Ok(s) => s,
        Err(Fail::Refused(why)) => return Err(vpn::DnsFail::Unreachable(why)),
        Err(Fail::Busy(why)) => {
            ctx.note("busy".to_string(), why.to_string());
            return Err(vpn::DnsFail::NotItsFault);
        }
        Err(Fail::Down) => return Err(vpn::DnsFail::NotItsFault),
    };
    // 整個問答一個期限：以前只有長度那兩個位元組有，伺服器送了長度就不動的話，這條連線會一直留著。
    // One limit for the whole exchange: only the two length bytes had one, so a server that sent a length and then
    // nothing kept this connection for good.
    let answer = tokio::time::timeout(DNS_ANSWER, async {
        s.write_all(&vpn::dns_tcp_frame(query)).await.ok()?;
        let mut len = [0u8; 2];
        s.read_exact(&mut len).await.ok()?;
        let mut answer = vec![0u8; usize::from(u16::from_be_bytes(len))];
        s.read_exact(&mut answer).await.ok()?;
        Some(answer)
    })
    .await;
    match answer {
        Ok(Some(answer)) => Ok(answer),
        _ => Err(vpn::DnsFail::Silent),
    }
}

/// 問某台 DNS 伺服器的一個查詢，連同問不到時的處理：已經知道它經裝置問不到的，名稱直接由裝置找（隔 `DNS_RETRY`
/// 在背景再試那台伺服器一次，通了就改回去）；這次才問不到的，照 `Ctx::dns_failed` 決定。回傳要回給程式的答案。
/// One query for a DNS server, with what happens when it can't be asked: for a server already known not to answer
/// through the device, the device finds the name at once (and every `DNS_RETRY` that server is tried again in the
/// background, going back to it when it answers); a failure now is decided by `Ctx::dns_failed`. Returns the answer
/// for the program.
async fn dns_ask(ctx: &Arc<Ctx>, server: Ipv4Addr, query: &[u8]) -> Option<Vec<u8>> {
    let by_device = |ctx: &Ctx| ctx.fake.lock().ok().and_then(|mut f| vpn::answer_any(query, &mut f));
    // Some(要不要現在重試) = 這台的名稱由裝置找。/ Some(whether to retry now) = the device finds this server's names.
    let known = ctx.dns_by_device.lock().ok().and_then(|mut m| {
        let (since, retrying) = m.get_mut(&server)?;
        let due = !*retrying && since.elapsed() >= dns_retry();
        *retrying |= due;
        Some(due)
    });
    match known {
        Some(due) => {
            if due {
                let (ctx, query) = (ctx.clone(), query.to_vec());
                tokio::spawn(async move {
                    let back = dns_over_tcp(&ctx, server, &query).await.is_ok();
                    if let Ok(mut m) = ctx.dns_by_device.lock() {
                        if back {
                            m.remove(&server);
                        } else {
                            m.insert(server, (Instant::now(), false));
                        }
                    }
                    if back {
                        ctx.note(format!("dns back {server}"), format!("DNS server {server} answers through the device again; lookups go to it."));
                    }
                });
            }
            by_device(ctx)
        }
        None => match dns_over_tcp(ctx, server, query).await {
            Ok(answer) => Some(answer),
            Err(fail) => match ctx.dns_failed(server, &fail).await {
                Some(vpn::DnsWay::ByDevice) => by_device(ctx),
                _ => None,
            },
        },
    }
}

/// 送到 198.18.0.2:53 的查詢：網域底下的名稱給假位址（或問 `--dns-server`），其他的拒絕。
/// Queries to 198.18.0.2:53: names under the domains get a fake address (or are asked of `--dns-server`), others are refused.
async fn answer_here(ctx: Arc<Ctx>, mut udp: ipstack::IpStackUdpStream) {
    let mut q = vec![0u8; 4096];
    while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(30), udp.read(&mut q)).await {
        if n == 0 {
            break;
        }
        let query = q.get(..n).unwrap_or_default().to_vec();
        let ours = vpn::parse_query(&query).is_some_and(|parsed| vpn::in_domains(&parsed.name, &ctx.domains));
        let answer = match ctx.dns_server {
            // 使用者自己指定的那台：問不到就說原因，不改由裝置找（指定它就是要它的答案）。
            // The server the user chose: a failure is said, and the device is not asked instead (its answers were the point).
            Some(server) if ours => match dns_over_tcp(&ctx, server, &query).await {
                Ok(answer) => Some(answer),
                Err(vpn::DnsFail::NotItsFault) => None,
                Err(fail) => {
                    ctx.note(format!("dns {server}"), vpn::dns_note(server, &fail, vpn::DnsWay::Nothing, !ctx.sshd_names));
                    None
                }
            },
            _ => ctx.fake.lock().ok().and_then(|mut f| vpn::answer_query(&query, &ctx.domains, &mut f)),
        };
        if let Some(a) = answer {
            if udp.write_all(&a).await.is_err() {
                break;
            }
        }
    }
    let _ = udp.shutdown().await;
}

/// 問 VPN 後面某台 DNS 伺服器的 UDP 查詢：改走 TCP，經裝置送過去。
/// A UDP query to a DNS server behind the VPN: carried as TCP through the device.
async fn dns_relay(ctx: Arc<Ctx>, mut udp: ipstack::IpStackUdpStream, server: Ipv4Addr) {
    let mut q = vec![0u8; 4096];
    while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(30), udp.read(&mut q)).await {
        if n == 0 {
            break;
        }
        let Some(query) = q.get(..n) else { break };
        if let Some(a) = dns_ask(&ctx, server, query).await {
            if udp.write_all(&a).await.is_err() {
                break;
            }
        }
    }
    let _ = udp.shutdown().await;
}

/// 設好的 DNS（結束時收回）。/ The DNS setup made (undone at the end).
struct Dns {
    domains: Vec<String>,
    files: Vec<String>,
    /// 收工時要跑的指令（Windows 的名稱規則）。/ Commands to run at the end (the Windows name rules).
    undo: Vec<Vec<String>>,
}

impl Dns {
    fn set_up(dev: &str, domains: &[String]) -> Result<Dns> {
        let mut d = Dns { domains: vec![], files: vec![], undo: vec![] };
        if domains.is_empty() {
            return Ok(d);
        }
        match os() {
            Os::Macos => {
                std::fs::create_dir_all("/etc/resolver").context("creating /etc/resolver")?;
                for domain in domains {
                    let (path, text) = vpn::macos_resolver(domain);
                    if std::path::Path::new(&path).exists() && !std::fs::read_to_string(&path).unwrap_or_default().contains("telepy vpn") {
                        say!("  {path} already exists and isn't Telepy's; names under {domain} keep using it.");
                        continue;
                    }
                    std::fs::write(&path, text).with_context(|| format!("writing {path}"))?;
                    d.files.push(path);
                    d.domains.push(domain.clone());
                }
            }
            Os::Linux => {
                d.domains = domains.to_vec();
                if !vpn::linux_resolved_commands(dev, domains).iter().all(|c| run_cmd(c).is_ok()) {
                    say!("  This computer has no systemd-resolved (resolvectl), so lookups aren't sent here on their own. Ask {DNS_ADDR} directly, e.g. dig @{DNS_ADDR} <name>.");
                }
            }
            Os::Windows => {
                d.domains = domains.to_vec();
                d.undo.push(vpn::windows_nrpt_remove(domains));
                // 第一條是清掉上次留下的（沒有也無妨），其餘才是加規則。/ The first clears leftovers (fine if there are none); the rest add the rules.
                let cmds = vpn::windows_nrpt_add(domains);
                if let Some(first) = cmds.first() {
                    let _ = run_cmd(first);
                }
                let failed = cmds.iter().skip(1).filter_map(|c| run_cmd(c).err()).collect::<Vec<_>>().pop();
                if let Some(e) = failed {
                    say!("  Windows did not take the name rule ({e:#}), so lookups aren't sent here on their own. Ask {DNS_ADDR} directly, e.g. nslookup <name> {DNS_ADDR}.");
                }
            }
        }
        ledger_update(|l| {
            l.files = d.files.clone();
            if os() == Os::Windows {
                l.nrpt = d.domains.clone();
            }
        });
        Ok(d)
    }

    fn undo(&self) {
        for f in &self.files {
            let _ = std::fs::remove_file(f);
        }
        for cmd in &self.undo {
            let _ = run_cmd(cmd);
        }
        ledger_update(|l| {
            l.files.clear();
            l.nrpt.clear();
        });
    }
}

/// 一次一個封包的 AsyncRead / AsyncWrite（ipstack 要的介面），兩端是通往虛擬網卡的 channel。
/// One packet per read / write (what ipstack wants); both ends are channels to the TUN device.
struct Packets {
    rx: mpsc::Receiver<Vec<u8>>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
}

impl AsyncRead for Packets {
    fn poll_read(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &mut ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
        use std::task::Poll;
        let p = match self.rx.poll_recv(cx) {
            Poll::Ready(Some(p)) => p,
            Poll::Ready(None) => return Poll::Ready(Ok(())),
            Poll::Pending => return Poll::Pending,
        };
        if p.len() > buf.remaining() {
            // 太大的封包丟掉（MTU 之外，不該發生）。/ An oversized packet is dropped (beyond the MTU).
            return Poll::Ready(Ok(()));
        }
        buf.put_slice(&p);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Packets {
    fn poll_write(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>, data: &[u8]) -> std::task::Poll<std::io::Result<usize>> {
        // 一次寫入 = 一個封包；寫網卡的工作很快就收走。/ One write = one packet; the device writer drains it quickly.
        match self.tx.send(data.to_vec()) {
            Ok(()) => std::task::Poll::Ready(Ok(data.len())),
            Err(_) => std::task::Poll::Ready(Err(std::io::ErrorKind::BrokenPipe.into())),
        }
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}
