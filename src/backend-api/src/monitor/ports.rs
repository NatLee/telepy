//! `update_ports` 的純邏輯：去彈跳（hysteresis）與延遲廣播節流。
//! 從 Django management command 原封移植成純函式，M3 的監控迴圈與 M5 的 gateway 事件都用它。
//! Pure port-monitor logic (debounce + latency throttle) ported from the Django command.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// port 狀態需連續 FLAP_THRESHOLD 次與「已承認狀態」不同，才承認變更。
pub const FLAP_THRESHOLD: u32 = 2;
pub const LATENCY_BROADCAST_THRESHOLD_MS: f64 = 5.0;
pub const LATENCY_BROADCAST_KEEPALIVE_CYCLES: u32 = 6;

#[derive(Default, Debug)]
pub struct Debouncer {
    counters: HashMap<i64, u32>,
}

impl Debouncer {
    /// 回傳本輪「承認」的狀態表。/ Returns the committed state map for this cycle.
    pub fn apply(&mut self, raw: &BTreeMap<i64, bool>, committed: &BTreeMap<i64, bool>) -> BTreeMap<i64, bool> {
        let mut now = BTreeMap::new();
        let mut next_counters = HashMap::new();
        for (port, raw_status) in raw {
            let prev = committed.get(port).copied().unwrap_or(false);
            if *raw_status == prev {
                now.insert(*port, prev);
            } else {
                let count = self.counters.get(port).copied().unwrap_or(0).saturating_add(1);
                if count >= FLAP_THRESHOLD {
                    now.insert(*port, *raw_status);
                } else {
                    now.insert(*port, prev);
                    next_counters.insert(*port, count);
                }
            }
        }
        self.counters = next_counters;
        now
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transitions {
    pub connected: Vec<i64>,
    pub disconnected: Vec<i64>,
}

pub fn transitions(previous: &BTreeMap<i64, bool>, now: &BTreeMap<i64, bool>) -> Transitions {
    let mut t = Transitions { connected: vec![], disconnected: vec![] };
    for (port, status) in now {
        let prev = previous.get(port).copied().unwrap_or(false);
        if *status && !prev {
            t.connected.push(*port);
        } else if !*status && prev {
            t.disconnected.push(*port);
        }
    }
    t
}

/// 動過的 port（`moved`）裡，狀態已經跟原來一樣的：變化太短、不算數，所以沒有通知會說。算數的（有通知）與已經一樣的都從 `moved`
/// 拿掉，還沒定案的留著下一輪再看。
/// Of the ports that moved (`moved`), those already as they were: the change was too short to count, so no notice tells
/// of it. These and the ones that did count (a notice tells) leave `moved`; the undecided stay for the next round.
pub fn back_as_before(moved: &mut BTreeSet<i64>, raw: &BTreeMap<i64, bool>, previous: &BTreeMap<i64, bool>, now: &BTreeMap<i64, bool>) -> BTreeSet<i64> {
    let up = |map: &BTreeMap<i64, bool>, port: &i64| map.get(port).copied().unwrap_or(false);
    let counted: BTreeSet<i64> = moved.iter().filter(|p| up(now, p) != up(previous, p)).copied().collect();
    let back: BTreeSet<i64> = moved.iter().filter(|p| !counted.contains(p) && up(raw, p) == up(now, p)).copied().collect();
    moved.retain(|p| !counted.contains(p) && !back.contains(p));
    back
}

#[derive(Default, Debug)]
pub struct LatencyThrottle {
    last: HashMap<u16, f64>,
    counter: u32,
}

impl LatencyThrottle {
    /// 任一 port 變化 ≥ 門檻、或 port 集合變動 → 廣播；否則累計，到 keep-alive 週期強制廣播一次。
    pub fn should_broadcast(&mut self, latency: &HashMap<u16, f64>) -> bool {
        let mut changed = latency.len() != self.last.len() || latency.keys().any(|k| !self.last.contains_key(k));
        if !changed {
            for (port, rtt) in latency {
                match self.last.get(port) {
                    Some(prev) if (rtt - prev).abs() < LATENCY_BROADCAST_THRESHOLD_MS => {}
                    _ => {
                        changed = true;
                        break;
                    }
                }
            }
        }
        let force = self.counter.saturating_add(1) >= LATENCY_BROADCAST_KEEPALIVE_CYCLES;
        if changed || force {
            self.last = latency.clone();
            self.counter = 0;
            true
        } else {
            self.counter = self.counter.saturating_add(1);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pairs: &[(i64, bool)]) -> BTreeMap<i64, bool> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn debounce_requires_two_consecutive_cycles() {
        let mut d = Debouncer::default();
        let committed = m(&[(1, false)]);
        let c1 = d.apply(&m(&[(1, true)]), &committed);
        assert_eq!(c1, m(&[(1, false)]), "first differing sample is held");
        let c2 = d.apply(&m(&[(1, true)]), &c1);
        assert_eq!(c2, m(&[(1, true)]), "second consecutive sample commits");
        // a flap resets the counter
        let c3 = d.apply(&m(&[(1, false)]), &c2);
        assert_eq!(c3, m(&[(1, true)]));
        let c4 = d.apply(&m(&[(1, true)]), &c3);
        assert_eq!(c4, m(&[(1, true)]));
        assert!(d.counters.is_empty());
    }

    #[test]
    fn transition_detection() {
        let t = transitions(&m(&[(1, false), (2, true)]), &m(&[(1, true), (2, false), (3, false)]));
        assert_eq!(t, Transitions { connected: vec![1], disconnected: vec![2] });
    }

    #[test]
    fn a_change_too_short_to_count_is_told_once_it_is_over() {
        let (up, down) = (m(&[(1, true)]), m(&[(1, false)]));
        // (現在實際的, 原來承認的, 這輪承認的) → 回到原樣的, 還沒定案的 / (raw, committed before, committed now) → back, undecided
        for (what, raw, previous, now, back, left) in [
            ("came back between two rounds", &up, &up, &up, vec![1], vec![]),
            ("up for a moment only", &down, &down, &down, vec![1], vec![]),
            ("still down, not counted yet", &down, &up, &up, vec![], vec![1]),
            ("down for good: a notice tells", &down, &up, &down, vec![], vec![]),
            ("its tunnel is gone", &m(&[]), &m(&[]), &m(&[]), vec![1], vec![]),
        ] {
            let mut moved: BTreeSet<i64> = [1].into();
            assert_eq!(back_as_before(&mut moved, raw, previous, now), back.into_iter().collect(), "{what}");
            assert_eq!(moved, left.into_iter().collect(), "{what}");
        }
    }

    #[test]
    fn latency_throttle() {
        let mut th = LatencyThrottle::default();
        let a: HashMap<u16, f64> = [(1u16, 80.0)].into_iter().collect();
        assert!(th.should_broadcast(&a), "first sample always broadcasts");
        let b: HashMap<u16, f64> = [(1u16, 83.0)].into_iter().collect();
        assert!(!th.should_broadcast(&b), "jitter under threshold is suppressed");
        let c: HashMap<u16, f64> = [(1u16, 90.0)].into_iter().collect();
        assert!(th.should_broadcast(&c), "change ≥ 5ms broadcasts");
        for _ in 0..(LATENCY_BROADCAST_KEEPALIVE_CYCLES - 1) {
            assert!(!th.should_broadcast(&c));
        }
        assert!(th.should_broadcast(&c), "keep-alive forces a broadcast");
        let d: HashMap<u16, f64> = [(1u16, 90.0), (2u16, 10.0)].into_iter().collect();
        assert!(th.should_broadcast(&d), "new port broadcasts");
    }
}
