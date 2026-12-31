//! 隧道狀態來源：哪些 reverse port 正在被監聽、每個 port 的 RTT。
//! 由內建 SSH gateway 直接餵入。裝置只有經過 gateway 這一條路，所以沒有「不知道」：不在清單裡就是離線。
//! Tunnel status source (listening ports + per-port RTT), fed by the in-process gateway. A device is reached through
//! the gateway only, so there is no "unknown": a port that is not listed is offline.

pub mod alerts;
pub mod ports;
pub mod runner;

use crate::util::RwLocked;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::RwLock;

use crate::db::{self, Db};

#[derive(Default)]
struct Inner {
    listen_ports: HashSet<u16>,
    /// 上次 [`StatusState::take_moved`] 之後連上或斷開過的 port（現在可能又跟原來一樣）。
    /// Ports that came or went since the last [`StatusState::take_moved`] (they may be back to what they were).
    moved: HashSet<u16>,
    latency: HashMap<u16, f64>,
    /// 去彈跳後「已承認」的狀態（Django 的 cache `ports_status`）。/ The debounced, committed map.
    committed: BTreeMap<i64, bool>,
    /// 每個 forward 是從哪個公網位址連進來的（gateway 看到的 TCP 來源）。/ Who holds each forward, as the gateway sees it.
    endpoints: HashMap<u16, Endpoint>,
    /// 每個 forward 的延遲探測連續失敗次數（成功歸零；forward 消失就移除）。
    /// Consecutive failed latency probes per forward (reset on success, dropped with the forward).
    probe_failures: HashMap<u16, u32>,
}

/// 連續幾次探測失敗才算「降級」：一次失敗可能只是裝置忙。/ Failed probes in a row before a tunnel counts as degraded.
pub const DEGRADED_AFTER: u32 = 2;

/// 隧道健康狀態（參考 Cloudflare Tunnel 的 healthy / degraded / down / inactive）。
/// - `Online`：forward 在、經由隧道讀得到裝置 sshd 的 banner。
/// - `Degraded`：forward 在，但連續 [`DEGRADED_AFTER`] 次讀不到 sshd（裝置的 sshd 停了、被防火牆擋或卡住）。
/// - `Offline`：曾經連上過，現在沒有 forward。
/// - `Never`：建好後從沒連上過（還沒在裝置上跑腳本）。
///
/// Tunnel health, after Cloudflare Tunnel's healthy / degraded / down / inactive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Online,
    Degraded,
    Offline,
    Never,
}

impl Health {
    pub fn as_str(self) -> &'static str {
        match self {
            Health::Online => "online",
            Health::Degraded => "degraded",
            Health::Offline => "offline",
            Health::Never => "never",
        }
    }
}

/// `listening`：forward 是否在；`failures`：連續探測失敗次數；`ever_connected`：有沒有連上過的紀錄。
/// Pure classification used by the list, MCP and the monitor.
pub fn health(listening: bool, failures: u32, ever_connected: bool) -> Health {
    match (listening, failures >= DEGRADED_AFTER, ever_connected) {
        (true, false, _) => Health::Online,
        (true, true, _) => Health::Degraded,
        (false, _, true) => Health::Offline,
        (false, _, false) => Health::Never,
    }
}

/// 撐著某個 reverse port 的那條 SSH 連線：來源 IP 與連上的時間（DB 格式）。
/// The SSH connection holding a reverse port: source IP and when it connected (DB format).
#[derive(Debug, Clone, PartialEq)]
pub struct Endpoint {
    pub ip: String,
    pub since: String,
    /// `tcp`（24242）或 `websocket`（/ws/gateway/）。/ How the device reached the gateway.
    pub transport: &'static str,
    /// websocket 有沒有 TLS（wss）；tcp = None。/ Whether the WebSocket had TLS (wss); None for tcp.
    pub tls: Option<bool>,
}

#[derive(Default)]
pub struct StatusState {
    inner: RwLock<Inner>,
}

impl StatusState {
    pub fn set_listen_ports(&self, ports: HashSet<u16>) {
        let mut g = self.inner.write_locked();
        let moved: Vec<u16> = g.listen_ports.symmetric_difference(&ports).copied().collect();
        g.moved.extend(moved);
        g.listen_ports = ports;
    }

    /// 上次問過之後連上或斷開過的 port。/ The ports that came or went since this was last asked.
    pub fn take_moved(&self) -> HashSet<u16> {
        std::mem::take(&mut self.inner.write_locked().moved)
    }

    pub fn set_endpoints(&self, endpoints: HashMap<u16, Endpoint>) {
        self.inner.write_locked().endpoints = endpoints;
    }

    /// 目前每個 forward 的來源（沒有 gateway 時是空的）。/ Live source of every forward (empty without a gateway).
    pub fn endpoints(&self) -> HashMap<u16, Endpoint> {
        self.inner.read_locked().endpoints.clone()
    }

    pub fn set_latency(&self, latency: HashMap<u16, f64>) {
        self.inner.write_locked().latency = latency;
    }

    /// 一輪探測的結果：`probed` 是這輪探測的 forward，`latency` 是成功的那些。成功的歸零、失敗的加一，
    /// 不在 `probed` 裡的（forward 已經不在）丟掉。
    /// One probe round: `probed` = the forwards probed, `latency` = the ones that answered.
    pub fn record_probes(&self, probed: &[u16], latency: HashMap<u16, f64>) {
        let mut g = self.inner.write_locked();
        let previous = std::mem::take(&mut g.probe_failures);
        g.probe_failures = probed
            .iter()
            .map(|p| (*p, if latency.contains_key(p) { 0 } else { previous.get(p).copied().unwrap_or(0).saturating_add(1) }))
            .collect();
        g.latency = latency;
    }

    /// 這個 port 連續探測失敗幾次（沒探測過是 0）。/ Consecutive failed probes for a port (0 when never probed).
    pub fn probe_failures(&self, port: u16) -> u32 {
        self.inner.read_locked().probe_failures.get(&port).copied().unwrap_or(0)
    }

    /// 目前降級中的 port。/ Ports that are currently degraded.
    pub fn degraded_ports(&self) -> HashSet<u16> {
        let g = self.inner.read_locked();
        g.probe_failures.iter().filter(|(p, n)| **n >= DEGRADED_AFTER && g.listen_ports.contains(p)).map(|(p, _)| *p).collect()
    }

    pub fn committed_ports(&self) -> BTreeMap<i64, bool> {
        self.inner.read_locked().committed.clone()
    }

    pub fn set_committed(&self, committed: BTreeMap<i64, bool>) {
        self.inner.write_locked().committed = committed;
    }

    /// 現在有 forward 的 port。/ The ports with a forward right now.
    pub fn listen_ports(&self) -> HashSet<u16> {
        self.inner.read_locked().listen_ports.clone()
    }

    /// 這個 port 的裝置連著嗎。/ Is the device of this port connected?
    pub fn online(&self, reverse_port: i64) -> bool {
        u16::try_from(reverse_port).is_ok_and(|p| self.inner.read_locked().listen_ports.contains(&p))
    }

    /// 每個 port 最近量到的 RTT（毫秒）。/ The latest RTT of every port, in ms.
    pub fn latency(&self) -> HashMap<u16, f64> {
        self.inner.read_locked().latency.clone()
    }

    /// DB 裡每個 reverse_port → 裝置連著嗎。/ Every reverse_port in the DB → is its device connected.
    pub async fn ports_status(&self, db: &Db) -> sqlx::Result<BTreeMap<i64, bool>> {
        let listen = self.listen_ports();
        let ports = db::tunnels::all_ports(db).await?;
        Ok(ports.into_iter().map(|p| (p, u16::try_from(p).is_ok_and(|p| listen.contains(&p)))).collect())
    }

    /// 已用的 port：現有的 forward ∪ DB。/ Ports in use: live forwards and the DB's.
    pub async fn used_ports(&self, db: &Db) -> sqlx::Result<HashSet<i64>> {
        let mut used: HashSet<i64> = db::tunnels::all_ports(db).await?.into_iter().collect();
        used.extend(self.listen_ports().into_iter().map(i64::from));
        Ok(used)
    }
}

/// 新隧道的 reverse port：1024..65535 之間最小、沒被用（DB / 現有 forward）的號碼。gateway 不綁本機 port，
/// 所以它只是識別號碼，不必在主機上空著。/ The smallest unused number; the gateway binds nothing for it.
pub fn find_free_port(used: &HashSet<i64>) -> Result<i64, String> {
    (1024..65535).find(|p| !used.contains(p)).ok_or_else(|| "Not enough free ports available.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_port_skips_used() {
        let used: HashSet<i64> = [1024, 1025].into_iter().collect();
        assert_eq!(find_free_port(&used).unwrap(), 1026);
        let all: HashSet<i64> = (1024..65535).collect();
        assert!(find_free_port(&all).is_err());
    }

    #[test]
    fn health_states() {
        assert_eq!(health(true, 0, true), Health::Online);
        assert_eq!(health(true, 1, false), Health::Online, "one failed probe is not enough");
        assert_eq!(health(true, DEGRADED_AFTER, true), Health::Degraded);
        assert_eq!(health(false, 5, true), Health::Offline, "failures don't matter without a forward");
        assert_eq!(health(false, 0, false), Health::Never);
    }

    #[test]
    fn probe_failures_count_and_reset() {
        let s = StatusState::default();
        s.set_listen_ports([1u16, 2].into_iter().collect());
        s.record_probes(&[1, 2], [(1u16, 3.0)].into_iter().collect());
        assert_eq!((s.probe_failures(1), s.probe_failures(2)), (0, 1));
        assert!(s.degraded_ports().is_empty());
        s.record_probes(&[1, 2], HashMap::new());
        assert_eq!((s.probe_failures(1), s.probe_failures(2)), (1, 2));
        assert_eq!(s.degraded_ports(), [2u16].into_iter().collect());
        // 2 answers again; 1 is gone (its forward went away)
        s.record_probes(&[2], [(2u16, 4.0)].into_iter().collect());
        assert_eq!((s.probe_failures(1), s.probe_failures(2)), (0, 0));
        assert!(s.degraded_ports().is_empty());
    }
}
