//! 密碼登入的失敗次數上限：同一個帳號名稱從同一個 IP 連續打錯密碼達到上限（網站設定 `signin_max_failures`，預設 5，
//! 0 = 不限），就鎖住 `signin_lockout_minutes` 分鐘（預設 15），時間到自己解開；這段期間連密碼都不比對，直接回 429
//! `too_many_attempts`（帶剩幾秒）。成功登入就歸零。計數的時間窗等於鎖定時間：打錯一次之後隔這麼久沒再錯，就重新算。
//! 以（帳號名稱, IP）為單位，所以有人亂試別人的帳號，鎖住的是他自己那個 IP，本人從別處照樣登入。不存在的帳號也計數，
//! 並且照樣跑一次密碼雜湊，從回應時間看不出帳號存不存在。只在記憶體裡（重開機歸零）。
//! A cap on failed password sign-ins per (account name, client IP): after `signin_max_failures` (default 5; 0 = no
//! cap) wrong passwords the pair is locked for `signin_lockout_minutes` (default 15) and unlocks by itself; meanwhile
//! the password is not even checked and the answer is 429 `too_many_attempts` with the seconds left. A success clears
//! it. Failures count within a window as long as the lockout. Keyed on the pair, so someone guessing another person's
//! password locks out only their own address. Unknown names count too and still pay for one password hash, so the
//! timing doesn't tell whether an account exists. Memory only (a restart forgets).

use std::time::{Duration, Instant};

/// 鎖定最長可以設多久（分鐘）。/ The longest lockout that can be set, in minutes.
pub const MAX_LOCKOUT_MINUTES: i64 = 1440;
/// 失敗次數上限最多可以設多少。/ The highest failure cap that can be set.
pub const MAX_FAILURES_SETTING: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub failures: u32,
    pub window_start: Instant,
    pub locked_until: Option<Instant>,
}

/// 規則（來自網站設定）。/ The rule, from the site settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// 0 = 不限。/ 0 = no cap.
    pub max_failures: u32,
    pub lockout: Duration,
}

impl Rule {
    pub fn from_settings(max_failures: i64, lockout_minutes: i64) -> Self {
        Rule { max_failures: max_failures.clamp(0, MAX_FAILURES_SETTING) as u32, lockout: Duration::from_secs(lockout_minutes.clamp(1, MAX_LOCKOUT_MINUTES) as u64 * 60) }
    }
}

/// 純函式：現在還鎖著嗎（剩多久）。/ Pure: is it locked now, and for how long.
pub fn locked_for(entry: Option<&Entry>, now: Instant) -> Option<Duration> {
    entry.and_then(|e| e.locked_until).filter(|until| *until > now).map(|until| until - now)
}

/// 純函式：再錯一次之後的狀態。/ Pure: the state after one more failure.
pub fn after_failure(entry: Option<Entry>, rule: Rule, now: Instant) -> Entry {
    // 鎖過期、或時間窗過了：重新算。/ An expired lock or an old window starts over.
    let fresh = Entry { failures: 0, window_start: now, locked_until: None };
    let mut e = match entry {
        Some(e) if e.locked_until.is_some_and(|u| u <= now) => fresh,
        Some(e) if e.locked_until.is_none() && now.duration_since(e.window_start) > rule.lockout => fresh,
        Some(e) => e,
        None => fresh,
    };
    e.failures = e.failures.saturating_add(1);
    if rule.max_failures > 0 && e.failures >= rule.max_failures && e.locked_until.is_none() {
        e.locked_until = Some(now + rule.lockout);
    }
    e
}

/// 記憶體裡的計數（moka：最長留一天、最多十萬筆）。/ The in-memory counts.
pub struct SignInLimits {
    entries: moka::sync::Cache<(String, String), Entry>,
}

impl Default for SignInLimits {
    fn default() -> Self {
        Self { entries: moka::sync::Cache::builder().time_to_live(Duration::from_secs(MAX_LOCKOUT_MINUTES as u64 * 60)).max_capacity(100_000).build() }
    }
}

impl SignInLimits {
    fn key(username: &str, ip: Option<&str>) -> (String, String) {
        (username.trim().to_lowercase(), ip.unwrap_or("unknown").to_string())
    }

    /// 這組（帳號, IP）還鎖著多久。/ How long this pair stays locked.
    pub fn locked(&self, username: &str, ip: Option<&str>) -> Option<Duration> {
        locked_for(self.entries.get(&Self::key(username, ip)).as_ref(), Instant::now())
    }

    /// 記一次失敗；回傳這次是否剛好鎖住（與剩多久）。/ Count a failure; returns the lock if this one set it.
    pub fn fail(&self, username: &str, ip: Option<&str>, rule: Rule) -> Option<Duration> {
        let key = Self::key(username, ip);
        let now = Instant::now();
        let e = after_failure(self.entries.get(&key), rule, now);
        self.entries.insert(key, e);
        locked_for(Some(&e), now)
    }

    /// 成功登入：歸零。/ A success clears the count.
    pub fn clear(&self, username: &str, ip: Option<&str>) {
        self.entries.invalidate(&Self::key(username, ip));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn five_failures_lock_for_the_lockout_and_it_lifts_by_itself() {
        let rule = Rule::from_settings(5, 15);
        let t0 = Instant::now();
        let mut e = None;
        for i in 1..=4 {
            let next = after_failure(e, rule, t0 + Duration::from_secs(i));
            assert_eq!(locked_for(Some(&next), t0 + Duration::from_secs(i)), None, "{i} failures");
            e = Some(next);
        }
        let locked = after_failure(e, rule, t0 + Duration::from_secs(5));
        assert_eq!(locked_for(Some(&locked), t0 + Duration::from_secs(5)), Some(15 * MIN));
        assert!(locked_for(Some(&locked), t0 + Duration::from_secs(5) + 15 * MIN).is_none(), "unlocks by itself");
        // 解開之後重新算：再錯一次不會馬上又鎖。/ After it lifts the count starts over.
        let again = after_failure(Some(locked), rule, t0 + 16 * MIN);
        assert_eq!((again.failures, again.locked_until), (1, None));
    }

    #[test]
    fn an_old_window_starts_over_and_zero_means_no_cap() {
        let rule = Rule::from_settings(3, 10);
        let t0 = Instant::now();
        let e = after_failure(Some(after_failure(None, rule, t0)), rule, t0);
        assert_eq!(e.failures, 2);
        assert_eq!(after_failure(Some(e), rule, t0 + 11 * MIN).failures, 1, "a quiet window resets the count");
        let off = Rule::from_settings(0, 15);
        let mut e = None;
        for _ in 0..50 {
            e = Some(after_failure(e, off, t0));
        }
        assert_eq!(locked_for(e.as_ref(), t0), None);
    }

    #[test]
    fn keys_are_per_account_and_address() {
        let limits = SignInLimits::default();
        let rule = Rule::from_settings(2, 15);
        limits.fail("Alice", Some("203.0.113.5"), rule);
        assert!(limits.fail("alice ", Some("203.0.113.5"), rule).is_some(), "case and spaces don't make a new account");
        assert!(limits.locked("alice", Some("198.51.100.7")).is_none(), "another address still gets in");
        assert!(limits.locked("bob", Some("203.0.113.5")).is_none(), "another account from the same address too");
        limits.clear("alice", Some("203.0.113.5"));
        assert!(limits.locked("alice", Some("203.0.113.5")).is_none());
    }
}
