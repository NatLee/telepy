//! 還沒認證的連線的額度，與它們產生的事件的節流。
//!
//! Gateway 的 port 對整個網際網路開著，握手與認證之前不知道對面是誰。以前所有連線（認證過的與還沒的）共用一個上限，
//! 握手與認證又各給一分鐘：開幾千條不說話的連線、每分鐘重開一次，額度就一直是滿的，斷線的裝置全部連不回來。而且每條
//! 沒認證就關掉的連線都寫一筆稽核事件，灌一陣子就把表的保留量洗掉、把唯一的寫入連線占住。
//!
//! - [`Preauth`]：還沒認證的連線另外計數（認證成功就歸還，不佔已認證連線的額度）。每個來源位址有上限，全部加起來也有；
//!   總數過半之後照 sshd `MaxStartups` 的做法隨機提早丟，越滿丟得越多，所以額度被占著的時候，正常裝置重試幾次仍然進得來。
//!   IPv6 以 /64 當一個來源（一個用戶通常拿到一整段）。
//! - [`NoiseGate`]：認證前的事件每個來源每分鐘只記前幾筆，全部來源加起來每分鐘也有上限；其餘的只數數，下一分鐘用一筆
//!   「還有 N 筆」帶過。
//!
//! 兩個都是記憶體裡的小結構，不碰 I/O，時鐘與亂數從外面給（測試用）。
//!
//! The allowance for connections that have not authenticated yet, and a throttle on the events they cause. The
//! gateway's port is open to the internet, and before the handshake and the authentication nobody knows who is on
//! the other end. All connections used to share one limit, with a minute each for the handshake and for
//! authenticating: a few thousand silent connections reopened every minute kept the limit full, and no device could
//! reconnect. Every connection closed before authenticating also wrote an audit event, enough of which pushed the
//! table's retention out and kept the single database writer busy.
//!
//! [`Preauth`] counts unauthenticated connections on their own (returned on success, so authenticated connections
//! are never squeezed by them), with a cap per source address and one overall; past half of the overall cap it drops
//! at random like sshd's `MaxStartups`, more the fuller it gets, so a device that retries still gets in. An IPv6 /64
//! is one source. [`NoiseGate`] records only the first few pre-authentication events per source per minute, and a
//! bounded number overall; the rest are counted and summed up in one line the next minute. Both are small in-memory
//! structures without I/O; the clock and the dice come from the caller, for tests.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 一個「來源」：IPv4 位址，或 IPv6 的 /64（IPv4-mapped 的 IPv6 算它的 IPv4）。
/// One source: an IPv4 address, or an IPv6 /64 (an IPv4-mapped IPv6 address counts as its IPv4).
pub fn source_of(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// 這個來源還沒認證的連線已經到上限。/ This source is at its cap of unauthenticated connections.
    PerSource,
    /// 所有來源加起來到上限。/ The overall cap is reached.
    Full,
    /// 過半之後的隨機提早丟。/ The random early drop past half of the overall cap.
    EarlyDrop,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::PerSource => "too many unauthenticated connections from this address",
            Refusal::Full | Refusal::EarlyDrop => "too many unauthenticated connections",
        }
    }
}

#[derive(Default)]
struct Counts {
    by_source: HashMap<IpAddr, usize>,
    total: usize,
}

/// 還沒認證的連線的額度。/ The allowance for unauthenticated connections.
pub struct Preauth {
    per_source: usize,
    max: usize,
    counts: Mutex<Counts>,
}

impl Preauth {
    pub fn new(per_source: usize, max: usize) -> Arc<Self> {
        Arc::new(Self { per_source: per_source.max(1), max: max.max(1), counts: Mutex::new(Counts::default()) })
    }

    /// 隨機提早丟的機率：一半以下是 0，之後線性升到滿的時候的 1。純函式。
    /// The early-drop probability: 0 up to half full, then linear up to 1 when full. Pure.
    pub fn drop_probability(total: usize, max: usize) -> f64 {
        let start = max / 2;
        if total < start {
            0.0
        } else if total >= max {
            1.0
        } else {
            total.saturating_sub(start) as f64 / max.saturating_sub(start) as f64
        }
    }

    /// 要一個位置。`roll` 是 0..1 的亂數（提早丟用）。拿到的 [`Slot`] 在認證成功或連線結束時歸還。
    /// Ask for a slot. `roll` is a random number in 0..1 for the early drop. The [`Slot`] is returned when the
    /// connection authenticates or ends.
    pub fn admit(self: &Arc<Self>, ip: IpAddr, roll: f64) -> Result<Slot, Refusal> {
        let source = source_of(ip);
        let mut c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if c.by_source.get(&source).copied().unwrap_or(0) >= self.per_source {
            return Err(Refusal::PerSource);
        }
        if c.total >= self.max {
            return Err(Refusal::Full);
        }
        if roll < Self::drop_probability(c.total, self.max) {
            return Err(Refusal::EarlyDrop);
        }
        let tally = c.by_source.entry(source).or_insert(0);
        *tally = tally.saturating_add(1);
        c.total = c.total.saturating_add(1);
        Ok(Slot { limiter: self.clone(), source, released: AtomicBool::new(false) })
    }

    fn release(&self, source: IpAddr) {
        let mut c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = c.by_source.get_mut(&source) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                c.by_source.remove(&source);
            }
        }
        c.total = c.total.saturating_sub(1);
    }

    /// （還沒認證的連線總數, 有幾個來源）。/ (unauthenticated connections, sources).
    pub fn counts(&self) -> (usize, usize) {
        let c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        (c.total, c.by_source.len())
    }
}

/// 一條還沒認證的連線佔的位置；`release`（認證成功）或 drop（連線結束）時歸還，只還一次。
/// The place one unauthenticated connection holds; given back by `release` (authenticated) or on drop (ended), once.
pub struct Slot {
    limiter: Arc<Preauth>,
    source: IpAddr,
    released: AtomicBool,
}

impl Slot {
    pub fn release(&self) {
        if !self.released.swap(true, Ordering::SeqCst) {
            self.limiter.release(self.source);
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.release();
    }
}

/// 一個來源一分鐘內記幾筆認證前事件。/ Pre-authentication events recorded per source per minute.
pub const EVENTS_PER_SOURCE: u32 = 5;
/// 所有來源加起來一分鐘記幾筆。/ Recorded per minute over all sources.
pub const EVENTS_PER_MINUTE: u32 = 60;
const WINDOW: Duration = Duration::from_secs(60);
/// 同時記著幾個來源（超過就只看全域的額度）。/ Sources tracked at once (beyond that only the overall budget counts).
const MAX_SOURCES: usize = 10_000;

#[derive(Default)]
struct Noise {
    window_start: Option<Instant>,
    written: u32,
    by_source: HashMap<IpAddr, u32>,
    suppressed: u64,
    suppressed_from: HashSet<IpAddr>,
}

/// 認證前事件的節流。/ The throttle on pre-authentication events.
#[derive(Default)]
pub struct NoiseGate {
    inner: Mutex<Noise>,
}

/// [`NoiseGate::note`] 的結果。/ What [`NoiseGate::note`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Noted {
    /// 這一筆要不要記。/ Whether this event is recorded.
    pub record: bool,
    /// 上一分鐘略過了幾筆、來自幾個來源（有的話先記一筆摘要）。/ How many the previous minute skipped and from how
    /// many sources; when present, a summary line is recorded first.
    pub summary: Option<(u64, usize)>,
}

impl NoiseGate {
    pub fn note(&self, ip: IpAddr, now: Instant) -> Noted {
        let source = source_of(ip);
        let mut n = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut summary = None;
        if n.window_start.is_none_or(|s| now.duration_since(s) >= WINDOW) {
            if n.suppressed > 0 {
                summary = Some((n.suppressed, n.suppressed_from.len()));
            }
            *n = Noise { window_start: Some(now), ..Noise::default() };
        }
        // 記不下的來源（同時太多）當作已經用完自己的額度。/ A source beyond what is tracked counts as having used its share.
        let tracked = n.by_source.len() < MAX_SOURCES || n.by_source.contains_key(&source);
        let seen = if tracked {
            let count = n.by_source.entry(source).or_insert(0);
            let before = *count;
            *count = (*count).saturating_add(1);
            before
        } else {
            EVENTS_PER_SOURCE
        };
        let record = seen < EVENTS_PER_SOURCE && n.written < EVENTS_PER_MINUTE;
        if record {
            n.written = n.written.saturating_add(1);
        } else {
            n.suppressed = n.suppressed.saturating_add(1);
            if n.suppressed_from.len() < MAX_SOURCES {
                n.suppressed_from.insert(source);
            }
        }
        Noted { record, summary }
    }
}

/// 摘要那一行。/ The summary line.
pub fn summary_line(skipped: u64, sources: usize) -> String {
    format!(
        "{skipped} more connection{} closed or refused before authenticating in the last minute, from {sources} address{} (not listed one by one)",
        if skipped == 1 { "" } else { "s" },
        if sources == 1 { "" } else { "es" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn a_source_is_an_ipv4_address_or_an_ipv6_64() {
        assert_eq!(source_of(ip("203.0.113.7")), ip("203.0.113.7"));
        assert_eq!(source_of(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")), ip("2001:db8:1:2::"));
        assert_eq!(source_of(ip("2001:db8:1:2::1")), source_of(ip("2001:db8:1:2:ffff::9")));
        assert_ne!(source_of(ip("2001:db8:1:2::1")), source_of(ip("2001:db8:1:3::1")));
        assert_eq!(source_of(ip("::ffff:203.0.113.7")), ip("203.0.113.7"));
    }

    #[test]
    fn one_source_cannot_take_more_than_its_share_and_slots_come_back() {
        let p = Preauth::new(3, 100);
        let a = ip("203.0.113.7");
        let held: Vec<Slot> = (0..3).map(|_| p.admit(a, 0.99).unwrap()).collect();
        assert_eq!(p.admit(a, 0.99).err(), Some(Refusal::PerSource));
        // 別的來源不受影響。/ Another source is unaffected.
        let other = p.admit(ip("198.51.100.1"), 0.99).unwrap();
        assert_eq!(p.counts(), (4, 2));
        // 認證成功（release）或連線結束（drop）都歸還，而且只還一次。/ Returned on success or on drop, once.
        held[0].release();
        held[0].release();
        assert_eq!(p.counts(), (3, 2));
        assert!(p.admit(a, 0.99).is_ok(), "a freed slot can be taken again (and is dropped at once here)");
        drop(held);
        drop(other);
        assert_eq!(p.counts(), (0, 0), "nothing is left behind");
        // 一段 IPv6 /64 算一個來源。/ An IPv6 /64 is one source.
        let v6: Vec<Slot> = (0..3).map(|i| p.admit(ip(&format!("2001:db8::{i:x}")), 0.99).unwrap()).collect();
        assert_eq!(p.admit(ip("2001:db8::ffff"), 0.99).err(), Some(Refusal::PerSource));
        assert!(p.admit(ip("2001:db8:0:1::1"), 0.99).is_ok());
        drop(v6);
    }

    #[test]
    fn past_half_full_connections_are_dropped_at_random_and_all_of_them_when_full() {
        assert_eq!(Preauth::drop_probability(0, 100), 0.0);
        assert_eq!(Preauth::drop_probability(49, 100), 0.0);
        assert_eq!(Preauth::drop_probability(50, 100), 0.0);
        assert!((Preauth::drop_probability(75, 100) - 0.5).abs() < 1e-9);
        assert_eq!(Preauth::drop_probability(100, 100), 1.0);
        let p = Preauth::new(1000, 10);
        let mut held = Vec::new();
        for i in 0..5 {
            held.push(p.admit(ip(&format!("203.0.113.{i}")), 0.0).unwrap());
        }
        // 過半：亂數決定。5/10 時機率 0，6/10 時 0.2。/ Past half the dice decide: 0 at 5 of 10, 0.2 at 6 of 10.
        held.push(p.admit(ip("203.0.113.50"), 0.0).unwrap());
        assert_eq!(p.admit(ip("203.0.113.51"), 0.1).err(), Some(Refusal::EarlyDrop));
        held.push(p.admit(ip("203.0.113.51"), 0.9).unwrap());
        while p.counts().0 < 10 {
            let n = p.counts().0;
            held.push(p.admit(ip(&format!("198.51.100.{n}")), 0.999).unwrap());
        }
        assert_eq!(p.admit(ip("192.0.2.1"), 0.999).err(), Some(Refusal::Full));
        drop(held);
        assert!(p.admit(ip("192.0.2.1"), 0.0).is_ok());
    }

    #[test]
    fn pre_authentication_events_are_recorded_a_few_per_source_and_summed_up_after() {
        let gate = NoiseGate::default();
        let t0 = Instant::now();
        let a = ip("203.0.113.7");
        // 一個來源：前 5 筆照記，之後只數。/ One source: the first five are recorded, the rest only counted.
        let recorded = (0..40).filter(|_| gate.note(a, t0).record).count();
        assert_eq!(recorded, EVENTS_PER_SOURCE as usize);
        // 別的來源照樣有自己的額度。/ Another source still has its own allowance.
        assert!(gate.note(ip("198.51.100.1"), t0).record);
        // 下一分鐘的第一筆帶出摘要：略過了 35 筆、1 個來源。/ The first event of the next minute carries the summary.
        let next = gate.note(a, t0 + Duration::from_secs(61));
        assert!(next.record);
        assert_eq!(next.summary, Some((35, 1)));
        assert_eq!(gate.note(a, t0 + Duration::from_secs(62)).summary, None, "the summary is given once");
        assert_eq!(summary_line(35, 1), "35 more connections closed or refused before authenticating in the last minute, from 1 address (not listed one by one)");
        assert_eq!(summary_line(1, 2), "1 more connection closed or refused before authenticating in the last minute, from 2 addresses (not listed one by one)");
    }

    #[test]
    fn many_sources_together_cannot_write_more_than_the_overall_budget() {
        let gate = NoiseGate::default();
        let t0 = Instant::now();
        let mut recorded = 0;
        for i in 0..2000u32 {
            let addr = IpAddr::V4(std::net::Ipv4Addr::from(0xCB00_7100 + i));
            if gate.note(addr, t0).record {
                recorded += 1;
            }
        }
        assert_eq!(recorded, EVENTS_PER_MINUTE);
        let next = gate.note(ip("192.0.2.1"), t0 + Duration::from_secs(60));
        let (skipped, sources) = next.summary.unwrap();
        assert_eq!(skipped, 2000 - u64::from(EVENTS_PER_MINUTE));
        assert_eq!(sources, 2000 - EVENTS_PER_MINUTE as usize);
    }
}
