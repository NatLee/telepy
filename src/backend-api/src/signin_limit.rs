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
//!
//! 每次嘗試在比對密碼**之前**就先記一次（[`SignInLimits::begin`]，查鎖與記數是同一步），所以同時送出一大批請求也只有
//! 上限那麼多次會真的比對密碼。帳號名稱照原樣當鍵（帳號本來就分大小寫，`Admin` 登入成功不會替 `admin` 歸零），過長的
//! 名稱用雜湊當鍵，IPv6 以 /64 為一個來源。
//! Every attempt is charged **before** the password is checked ([`SignInLimits::begin`]: the lock check and the count
//! are one step), so a burst of parallel requests still gets only as many password checks as the cap. The name is the
//! key as given (accounts are case-sensitive, so signing in as `Admin` does not clear `admin`), an overlong name is
//! keyed by its hash, and an IPv6 /64 is one source.

use crate::util::TimeMath;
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
        Rule { max_failures: max_failures.clamp(0, MAX_FAILURES_SETTING) as u32, lockout: Duration::from_secs((lockout_minutes.clamp(1, MAX_LOCKOUT_MINUTES) as u64).saturating_mul(60)) }
    }
}

/// 純函式：現在還鎖著嗎（剩多久）。/ Pure: is it locked now, and for how long.
pub fn locked_for(entry: Option<&Entry>, now: Instant) -> Option<Duration> {
    entry.and_then(|e| e.locked_until).filter(|until| *until > now).map(|until| until.saturating_duration_since(now))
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
        e.locked_until = Some(now.plus(rule.lockout));
    }
    e
}

/// 鍵裡的名稱最長留這麼多位元組；更長的改用雜湊（沒登入的人送什麼名稱都會被記下來，不能讓它無限長）。
/// The longest name kept verbatim in a key; a longer one is keyed by its hash (anyone can send any name).
const MAX_KEY_NAME: usize = 256;

/// 記憶體裡的計數（moka：最長留一天、最多十萬筆）。/ The in-memory counts.
pub struct SignInLimits {
    entries: moka::sync::Cache<(String, String), Entry>,
    /// 查鎖 + 記數要是同一步。/ Makes "check the lock, then count" one step.
    step: std::sync::Mutex<()>,
}

impl Default for SignInLimits {
    fn default() -> Self {
        Self { entries: moka::sync::Cache::builder().time_to_live(Duration::from_secs((MAX_LOCKOUT_MINUTES as u64).saturating_mul(60))).max_capacity(100_000).build(), step: Default::default() }
    }
}

/// 純函式：來源位址的鍵。IPv6 取 /64（一個用戶端通常拿到一整個 /64），IPv4 與看不懂的照原樣。
/// Pure: the key of a source address. An IPv6 address counts as its /64 (what one client usually holds).
pub fn source_key(ip: Option<&str>) -> String {
    let Some(ip) = ip else { return "unknown".to_string() };
    match ip.trim().parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(v6)) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            format!("{}/64", std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        Ok(std::net::IpAddr::V6(v6)) => v6.to_ipv4_mapped().map(|v4| v4.to_string()).unwrap_or_default(),
        Ok(v4) => v4.to_string(),
        Err(_) => ip.chars().take(64).collect(),
    }
}

/// 純函式：帳號名稱的鍵（照原樣；太長的用 SHA-256）。/ Pure: the key of an account name (as given; hashed when overlong).
pub fn name_key(username: &str) -> String {
    if username.len() <= MAX_KEY_NAME {
        return username.to_string();
    }
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(username.as_bytes()))
}

impl SignInLimits {
    fn key(username: &str, ip: Option<&str>) -> (String, String) {
        (name_key(username), source_key(ip))
    }

    /// 這組（帳號, IP）還鎖著多久。/ How long this pair stays locked.
    pub fn locked(&self, username: &str, ip: Option<&str>) -> Option<Duration> {
        locked_for(self.entries.get(&Self::key(username, ip)).as_ref(), Instant::now())
    }

    /// 開始一次嘗試：還鎖著 → `Err(剩多久)`，不能比對密碼；否則先把這次記成一次失敗（成功再 [`clear`](Self::clear)）。
    /// 查鎖與記數是同一步，所以同時進來的請求最多只有上限那麼多個拿得到 `Ok`。
    /// Start an attempt: `Err(time left)` while locked (don't check the password); otherwise the attempt is charged as
    /// a failure up front (a success clears it). One step, so at most the cap's worth of parallel requests get `Ok`.
    pub fn begin(&self, username: &str, ip: Option<&str>, rule: Rule) -> Result<(), Duration> {
        let key = Self::key(username, ip);
        let _step = self.step.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let current = self.entries.get(&key);
        if let Some(left) = locked_for(current.as_ref(), now) {
            return Err(left);
        }
        self.entries.insert(key, after_failure(current, rule, now));
        Ok(())
    }

    /// 成功登入：歸零。/ A success clears the count.
    pub fn clear(&self, username: &str, ip: Option<&str>) {
        let _step = self.step.lock().unwrap_or_else(|e| e.into_inner());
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
        let at = Some("203.0.113.5");
        assert!(limits.begin("alice", at, rule).is_ok() && limits.begin("alice", at, rule).is_ok());
        assert!(limits.begin("alice", at, rule).is_err(), "the cap's worth of attempts, then locked");
        assert!(limits.locked("alice", Some("198.51.100.7")).is_none(), "another address still gets in");
        assert!(limits.locked("bob", at).is_none(), "another account from the same address too");
        limits.clear("alice", at);
        assert!(limits.locked("alice", at).is_none());
    }

    /// 帳號分大小寫：`Alice` 是另一個帳號，登入它（歸零）不能替 `alice` 的計數歸零。
    /// Accounts are case-sensitive: `Alice` is another account, and signing in to it must not clear `alice`.
    #[test]
    fn another_account_whose_name_differs_only_in_case_does_not_clear_the_count() {
        let limits = SignInLimits::default();
        let rule = Rule::from_settings(2, 15);
        let at = Some("203.0.113.5");
        assert!(limits.begin("alice", at, rule).is_ok());
        limits.clear("Alice", at);
        limits.clear("alice ", at);
        assert!(limits.begin("alice", at, rule).is_ok());
        assert!(limits.begin("alice", at, rule).is_err(), "still two attempts in all");
    }

    /// 同時進來的一大批請求：拿到 `Ok`（= 可以比對密碼）的最多就是上限那麼多個。
    /// A burst of parallel attempts: at most the cap's worth get `Ok` (= may check a password).
    #[test]
    fn a_burst_of_parallel_attempts_gets_only_the_caps_worth_of_password_checks() {
        let limits = std::sync::Arc::new(SignInLimits::default());
        let rule = Rule::from_settings(5, 15);
        let go = std::sync::Arc::new(std::sync::Barrier::new(64));
        let threads: Vec<_> = (0..64)
            .map(|_| {
                let (limits, go) = (limits.clone(), go.clone());
                std::thread::spawn(move || {
                    go.wait();
                    limits.begin("admin", Some("203.0.113.5"), rule).is_ok()
                })
            })
            .collect();
        let allowed = threads.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count();
        assert_eq!(allowed, 5);
    }

    #[test]
    fn overlong_names_and_ipv6_neighbours_do_not_make_new_keys() {
        let long = "x".repeat(2_000_000);
        let key = name_key(&long);
        assert!(key.len() < 80 && key.starts_with("sha256:"), "{key}");
        assert_ne!(key, name_key(&"y".repeat(2_000_000)));
        assert_eq!(name_key("alice"), "alice");
        assert_eq!(source_key(Some("2001:db8:1:2:aaaa::1")), source_key(Some("2001:db8:1:2:bbbb::2")));
        assert_ne!(source_key(Some("2001:db8:1:2::1")), source_key(Some("2001:db8:1:3::1")));
        assert_eq!(source_key(Some("::ffff:203.0.113.5")), "203.0.113.5");
        assert_eq!(source_key(Some("203.0.113.5")), "203.0.113.5");
        assert_eq!(source_key(None), "unknown");
        assert!(source_key(Some(&"z".repeat(10_000))).len() <= 64);
    }
}
