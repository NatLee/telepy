//! 例外路由：Telepy 伺服器與連進這台電腦的人照原本的路走（`Bypass`），查名稱、讀連線表。
//! The exception routes: the Telepy server and whoever connected to this computer keep their original path (`Bypass`); name lookups and reading the sockets.

use super::*;

/// 多久重查一次要繞開的主機（CDN 後面的伺服器會換位址）。/ How often the bypassed hosts are looked up again (a server behind a CDN changes addresses).
pub(super) const BYPASS_EVERY: Duration = Duration::from_secs(30);

/// 多久看一次這台電腦的連線表（在聽的埠、還連著的人）。/ How often this computer's sockets are read (listening ports, who is still connected).
pub(super) const SOCKETS_EVERY: Duration = Duration::from_secs(5);
/// 連進來的人的例外路由最少留多久；之後連線表裡沒有它了才拿掉。/ How long a caller's exception stays at least; after that it goes once no connection to it is left.
const CALLER_KEEP: Duration = Duration::from_secs(600);
/// 最多替幾個連進來的人留路（對外的埠會被整個網際網路掃）。/ At most this many callers get an exception (a public port is scanned by the whole Internet).
pub(super) const CALLERS_MAX: usize = 1024;

/// 例外路由：每個位址一條 /32，走這台電腦原本的預設路由；收工時拿掉。兩種位址——Telepy 伺服器（`hosts`），以及
/// **連進這台電腦的人**（`callers`）：這台電腦回給他們的封包要照原路回去，不然這台電腦同時在服務別人時
/// （Telepy 伺服器本身：每台裝置的通道）對方收不到回覆，連 VPN 自己走的通道也斷。
/// The exceptions: one /32 per address through this computer's own default route, removed at the end. Two kinds — the
/// Telepy server (`hosts`) and **whoever connected to this computer** (`callers`): its answers to them must go back
/// the way they came, or a computer that also serves others (the Telepy server itself: every device's tunnel) leaves
/// them without replies, the tunnel this VPN rides included.
pub(super) struct Bypass {
    via: vpn::DefaultRoute,
    pub(super) hosts: Vec<String>,
    pub(super) added: Vec<Ipv4Addr>,
    callers: HashMap<Ipv4Addr, Instant>,
    /// 說過「有人連進來」了。/ The note about callers was printed.
    pub(super) told: bool,
    /// 已經收掉：之後不再加路由。/ Undone: no route is added after this.
    done: bool,
}

impl Bypass {
    /// 沒有預設路由就沒有「原本的路」：有主機要留時是錯誤，否則就不留（`None`）。
    /// Without a default route there is no original path: an error when hosts must keep it, otherwise nothing is kept.
    pub(super) fn set_up(hosts: &[String]) -> Result<Option<Bypass>> {
        let cmd = vpn::default_route_command(os());
        let via = command_of(&cmd).and_then(|mut c| c.output().ok()).and_then(|out| vpn::parse_default_route(os(), &String::from_utf8_lossy(&out.stdout)));
        let Some(via) = via else {
            if hosts.is_empty() {
                return Ok(None);
            }
            bail!(wire_str!("this computer has no default route, so there is no path to keep the Telepy server on"));
        };
        let mut b = Bypass { via, hosts: hosts.to_vec(), added: Vec::new(), callers: HashMap::new(), told: false, done: false };
        b.refresh();
        if !hosts.is_empty() && b.added.is_empty() {
            bail!(wire!("could not look up {} to keep it outside the VPN", hosts.join(", ")));
        }
        Ok(Some(b))
    }

    /// 查一次名稱，新出現的位址補上例外路由。/ Look the names up and add an exception for every new address.
    fn refresh(&mut self) {
        let found = look_up(&self.hosts);
        self.keep(found);
    }

    /// 查到的位址裡新出現的補上例外路由。/ Add an exception for every address not kept yet.
    pub(super) fn keep(&mut self, found: Vec<(String, Ipv4Addr)>) {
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
    pub(super) fn keep_ip(&mut self, ip: Ipv4Addr) -> bool {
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
    pub(super) fn caller(&mut self, ip: Ipv4Addr, port: Option<u16>) -> bool {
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
            match port {
                Some(p) => say!("  {ip} connected to this computer (port {p}). Replies to whoever connects to this computer go back the way they came, not into the VPN."),
                None => say!("  {ip} connected to this computer. Replies to whoever connects to this computer go back the way they came, not into the VPN."),
            }
        }
        true
    }

    /// 放掉已經沒有連線的人（留滿 `CALLER_KEEP` 之後）。/ Let go of callers with no connection left (once `CALLER_KEEP` has passed).
    pub(super) fn sweep(&mut self, connected: &HashSet<Ipv4Addr>) {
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

    pub(super) fn undo(&mut self) {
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
pub(super) fn look_up(hosts: &[String]) -> Vec<(String, Ipv4Addr)> {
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
pub(super) fn read_sockets() -> Option<vpn::Sockets> {
    let cmd = vpn::sockets_command(os());
    let out = command_of(&cmd)?.stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| vpn::parse_sockets(os(), &String::from_utf8_lossy(&out.stdout)))
}
