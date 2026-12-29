//! 小工具：Django 相容的時間格式、隨機字串、JSON 取值。
//! Helpers: Django-compatible datetime formats, random strings, JSON accessors.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Offset, Utc};
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde_json::Value;
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// `Mutex::lock()` 不必 unwrap 的寫法。持鎖的 task panic 過，標準庫就把鎖標成「中毒」，之後每次 `lock().unwrap()`
/// 都跟著 panic：一個請求出錯，之後碰到同一把鎖的請求全倒。這裡的鎖保護的都是幾行就放開的表（快取、計數、
/// 最後使用時間），資料沒有做到一半的狀態，所以中毒時照樣取回繼續用。
/// `Mutex::lock()` without the unwrap. Once a task panics while holding a lock, std marks it poisoned and every later
/// `lock().unwrap()` panics too: one failed request takes down each later one that touches the same lock. The locks
/// here guard maps held for a few lines (caches, counters, last-used times) with no half-done state to protect, so a
/// poisoned lock hands its data back and work goes on.
pub trait Locked<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> Locked<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 同 [`Locked`]，給 `RwLock`。/ The same as [`Locked`], for an `RwLock`.
pub trait RwLocked<T> {
    fn read_locked(&self) -> RwLockReadGuard<'_, T>;
    fn write_locked(&self) -> RwLockWriteGuard<'_, T>;
}

impl<T> RwLocked<T> for RwLock<T> {
    fn read_locked(&self) -> RwLockReadGuard<'_, T> {
        self.read().unwrap_or_else(PoisonError::into_inner)
    }
    fn write_locked(&self) -> RwLockWriteGuard<'_, T> {
        self.write().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 寫死在程式裡的 regex。樣式是常數，編不過是程式寫錯而不是執行期的輸入，所以這裡（也只有這裡）讓它 panic；
/// 每個用到的模組都有一個測試把自己的樣式全編一遍（`patterns_compile`），寫錯的在 `cargo test` 就擋下來。
/// A regex written into the program. The pattern is a constant, so one that does not compile is a mistake in the code,
/// not runtime input, and this is the one place that panics on it; each module using it has a test that compiles all of
/// its patterns (`patterns_compile`), so a bad one stops at `cargo test`.
#[allow(clippy::panic)]
pub fn static_regex(pattern: &'static str) -> regex::Regex {
    regex::Regex::new(pattern).unwrap_or_else(|e| panic!("constant regex {pattern:?} does not compile: {e}"))
}

/// 任意長度金鑰的 HMAC。`new_from_slice` 回 `Result` 是因為這個 trait 也給固定金鑰長度的 MAC 用；HMAC 每種長度都收，
/// 所以錯誤發生不了，`expect` 只留在這一處。
/// An HMAC keyed with bytes of any length. `new_from_slice` returns a `Result` because the trait also serves MACs with
/// a fixed key size; HMAC takes every length, so the error cannot happen and the `expect` lives only here.
#[allow(clippy::expect_used)]
pub fn hmac<M: hmac::digest::KeyInit>(key: &[u8]) -> M {
    M::new_from_slice(key).expect("HMAC takes a key of any length")
}

/// JSON 取值：缺了（或型別不對）回 `null`，跟 `value["key"]` / `value[0]` 的結果一樣，只是不用索引運算子——
/// `clippy::indexing_slicing` 分不出 JSON 的索引（不會 panic）與陣列的索引（會），所以全專案都寫 `.at(…)`。
/// Reads from JSON: a missing key (or the wrong kind of value) is `null`, exactly what `value["key"]` / `value[0]`
/// give, without the index operator: `clippy::indexing_slicing` cannot tell JSON's index (never panics) from a
/// slice's (does), so the whole project writes `.at(…)`.
/// `.put(key, value)` 是寫入的那一半：物件就設欄位，`null` 先變成空物件（跟 `value["key"] = …` 一樣）；其他型別
/// （陣列、字串…）不動它——索引運算子在這裡會 panic。
/// `.put(key, value)` is the writing half: an object gets the field, `null` becomes an empty object first (as with
/// `value["key"] = …`); any other kind of value (an array, a string…) is left alone, where the index operator panics.
pub trait JsonAt {
    fn at<I: serde_json::value::Index>(&self, index: I) -> &Value;
    fn put(&mut self, key: &str, value: Value);
}

impl JsonAt for Value {
    fn at<I: serde_json::value::Index>(&self, index: I) -> &Value {
        static NULL: Value = Value::Null;
        self.get(index).unwrap_or(&NULL)
    }

    fn put(&mut self, key: &str, value: Value) {
        if self.is_null() {
            *self = Value::Object(serde_json::Map::new());
        }
        if let Some(map) = self.as_object_mut() {
            map.insert(key.to_string(), value);
        }
    }
}

/// 時間加減一段長度，不會 panic：`+` / `-` 在結果超出型別範圍時會 panic（長度若來自設定或請求，就是別人能觸發的）。
/// 超出範圍時日期停在型別的最大 / 最小值；`Instant` 沒有最大值，往後超出時停在約一百年後，往前超出時留在原地。
/// A time plus or minus a length, without the panic: `+` / `-` panic when the result leaves the type's range (and a
/// length taken from a setting or a request is something others can cause). Out of range, a date stops at the type's
/// largest / smallest value; an `Instant` has no largest value, so it stops about a hundred years ahead, and stays
/// where it is when going back too far.
pub trait TimeMath<D>: Sized {
    fn plus(self, length: D) -> Self;
    fn minus(self, length: D) -> Self;
}

impl TimeMath<chrono::Duration> for DateTime<Utc> {
    fn plus(self, length: chrono::Duration) -> Self {
        self.checked_add_signed(length).unwrap_or(if length < chrono::Duration::zero() { DateTime::<Utc>::MIN_UTC } else { DateTime::<Utc>::MAX_UTC })
    }
    fn minus(self, length: chrono::Duration) -> Self {
        self.checked_sub_signed(length).unwrap_or(if length < chrono::Duration::zero() { DateTime::<Utc>::MAX_UTC } else { DateTime::<Utc>::MIN_UTC })
    }
}

impl TimeMath<chrono::Duration> for NaiveDateTime {
    fn plus(self, length: chrono::Duration) -> Self {
        self.checked_add_signed(length).unwrap_or(if length < chrono::Duration::zero() { NaiveDateTime::MIN } else { NaiveDateTime::MAX })
    }
    fn minus(self, length: chrono::Duration) -> Self {
        self.checked_sub_signed(length).unwrap_or(if length < chrono::Duration::zero() { NaiveDateTime::MAX } else { NaiveDateTime::MIN })
    }
}

/// 時間長度，不會 panic。chrono 的 `Duration::days(n)` / `seconds(n)` 在 n 超出它的範圍（約 ±2.9 億年）時會 panic，
/// 而 n 常常來自站台設定或請求；這裡超出時停在最長 / 最短的長度，跟 [`TimeMath`] 一起用就是「停在最遠的時間」。
/// chrono 的那幾個建構子在 `src/clippy.toml` 的 `disallowed-methods` 裡，寫了會被 `cargo clippy` 指出來。
/// Lengths of time, without the panic. chrono's `Duration::days(n)` / `seconds(n)` panic when n is beyond its range
/// (about ±290 million years), and n often comes from a site setting or a request; here such a length stops at the
/// longest / shortest one, which with [`TimeMath`] means "stops at the furthest time". chrono's constructors are in
/// `disallowed-methods` in `src/clippy.toml`, so `cargo clippy` points them out.
pub mod span {
    use chrono::Duration;

    fn clamp(n: i64, made: Option<Duration>) -> Duration {
        made.unwrap_or(if n < 0 { Duration::MIN } else { Duration::MAX })
    }
    pub fn weeks(n: i64) -> Duration {
        clamp(n, Duration::try_weeks(n))
    }
    pub fn days(n: i64) -> Duration {
        clamp(n, Duration::try_days(n))
    }
    pub fn hours(n: i64) -> Duration {
        clamp(n, Duration::try_hours(n))
    }
    pub fn minutes(n: i64) -> Duration {
        clamp(n, Duration::try_minutes(n))
    }
    pub fn seconds(n: i64) -> Duration {
        clamp(n, Duration::try_seconds(n))
    }
    pub fn milliseconds(n: i64) -> Duration {
        clamp(n, Duration::try_milliseconds(n))
    }
    /// `std::time::Duration` → chrono 的長度（超出就停在最長）。/ A std length as chrono's, stopping at the longest.
    pub fn from_std(d: std::time::Duration) -> Duration {
        Duration::from_std(d).unwrap_or(Duration::MAX)
    }
}

/// `Instant` 往後超出範圍時用的長度（約一百年）。/ How far ahead an `Instant` stops when the sum is out of range.
const FAR_AHEAD: std::time::Duration = std::time::Duration::from_secs(100 * 365 * 86_400);

impl TimeMath<std::time::Duration> for std::time::Instant {
    fn plus(self, length: std::time::Duration) -> Self {
        self.checked_add(length).or_else(|| self.checked_add(FAR_AHEAD)).unwrap_or(self)
    }
    fn minus(self, length: std::time::Duration) -> Self {
        self.checked_sub(length).unwrap_or(self)
    }
}

impl TimeMath<std::time::Duration> for tokio::time::Instant {
    fn plus(self, length: std::time::Duration) -> Self {
        self.checked_add(length).or_else(|| self.checked_add(FAR_AHEAD)).unwrap_or(self)
    }
    fn minus(self, length: std::time::Duration) -> Self {
        self.checked_sub(length).unwrap_or(self)
    }
}

/// 設定的時區位移（分鐘）；超出 ±24 小時的值當成 UTC。/ The configured offset in minutes; one beyond ±24 hours counts as UTC.
pub fn tz_offset(minutes: i32) -> FixedOffset {
    minutes.checked_mul(60).and_then(FixedOffset::east_opt).unwrap_or_else(|| Utc.fix())
}

/// Django 以 USE_TZ=True 存進 SQLite 的格式：UTC、無時區、6 位微秒。
/// How Django stores aware datetimes in SQLite: naive UTC with microseconds.
/// `12s` / `1m32s` / `2h05m`（日誌用的短持續時間）。/ Short duration for log lines.
pub fn fmt_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m{:02}s", s / 60, s % 60)
    } else {
        format!("{}h{:02}m", s / 3600, (s % 3600) / 60)
    }
}

pub fn now_db() -> String {
    db_time(Utc::now())
}

/// 任意時間點的 DB 格式（到期時間等）；字串可直接字典序比較。/ DB format for any instant; compares lexicographically.
pub fn db_time(t: DateTime<Utc>) -> String {
    // 停在 0001 年到 9999 年之間：之外的年份 chrono 寫成 `+10000-…`，用字串比的時候反而比現在早（到期的會變成「早就過期」）。
    // Kept within the years 1 to 9999: beyond them chrono writes `+10000-…`, which compares as text earlier than now
    // (something expiring that far ahead would read as long expired).
    let first = NaiveDate::from_ymd_opt(1, 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0));
    let last = NaiveDate::from_ymd_opt(9999, 12, 31).and_then(|d| d.and_hms_micro_opt(23, 59, 59, 999_999));
    let mut naive = t.naive_utc();
    if let Some(last) = last.filter(|l| naive > *l) {
        naive = last;
    }
    if let Some(first) = first.filter(|f| naive < *f) {
        naive = first;
    }
    naive.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

pub fn parse_db_datetime(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    let s = s.strip_suffix("+00:00").or_else(|| s.strip_suffix('Z')).unwrap_or(s);
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(dt);
        }
    }
    None
}

/// 寫給人看的時間，到分鐘：「2026-12-31 15:59 UTC」。/ A time for people to read, to the minute: "2026-12-31 15:59 UTC".
pub fn utc_minutes(db_time: &str) -> String {
    parse_db_datetime(db_time).map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_else(|| db_time.to_string())
}

/// DRF `DateTimeField.to_representation`：轉成 TIME_ZONE（Asia/Taipei）後 `isoformat()`；
/// 微秒為 0 時不帶小數。/ DRF representation: localtime isoformat, fractional part only when non-zero.
pub fn db_to_iso(s: &str, tz_offset_minutes: i32) -> String {
    match parse_db_datetime(s) {
        Some(naive) => {
            let offset = tz_offset(tz_offset_minutes);
            let local: DateTime<FixedOffset> = DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc).with_timezone(&offset);
            if local.timestamp_subsec_micros() == 0 {
                local.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
            } else {
                local.format("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string()
            }
        }
        None => s.to_string(),
    }
}

pub fn opt_db_to_iso(s: &Option<String>, tz_offset_minutes: i32) -> Value {
    match s {
        Some(v) => Value::String(db_to_iso(v, tz_offset_minutes)),
        None => Value::Null,
    }
}

/// DRF `JSONEncoder` 對 datetime 的處理（Response 直接放 datetime 物件時）：UTC isoformat，
/// `+00:00` 換成 `Z`。/ How DRF's JSONEncoder renders raw datetimes placed in a Response.
pub fn db_to_iso_utc_z(s: &str) -> String {
    match parse_db_datetime(s) {
        Some(naive) => {
            if naive.and_utc().timestamp_subsec_micros() == 0 {
                naive.format("%Y-%m-%dT%H:%M:%SZ").to_string()
            } else {
                naive.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
            }
        }
        None => s.to_string(),
    }
}

pub fn opt_db_to_iso_utc_z(s: &Option<String>) -> Value {
    match s {
        Some(v) => Value::String(db_to_iso_utc_z(v)),
        None => Value::Null,
    }
}

/// Python 的 `aware_dt.isoformat()`（UTC）：`+00:00` 原樣保留（ListSharedUsersView 的 shared_at）。
pub fn db_to_iso_utc_offset(s: &str) -> String {
    match parse_db_datetime(s) {
        Some(naive) => {
            if naive.and_utc().timestamp_subsec_micros() == 0 {
                naive.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
            } else {
                naive.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string()
            }
        }
        None => s.to_string(),
    }
}

/// Python `datetime.now().isoformat()`（容器內為 UTC、naive、無 offset）。
pub fn now_iso_naive() -> String {
    Utc::now().naive_utc().format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

pub fn random_alnum(len: usize) -> String {
    rand::thread_rng().sample_iter(&Alphanumeric).take(len).map(char::from).collect()
}

/// 日誌裡的一串名稱：前 `shown` 個，其餘寫「and N more」。/ A run of names for the log: the first `shown`, then "and N more".
pub fn listed(names: &[String], shown: usize) -> String {
    let first = names.iter().take(shown).map(String::as_str).collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(shown) {
        0 => first,
        more => format!("{first} and {more} more"),
    }
}

/// 日誌裡的一串名稱，每一個都要緊的那種（誰進了角色、誰離開）：全部說出來，真的太長才寫「and N more」。兩串加上前後的話，一行（最長 4000 字，
/// `event_log`）放得下，所以排在後面的話不會被切掉。
/// A run of names for the log when every one matters (who came to a role, who left it): all of them, and only a really long one ends in "and N more".
/// Two such runs and the words around them fit into a line (4000 characters at most, `event_log`), so what comes after them is never cut off.
pub fn listed_whole(names: &[String]) -> String {
    listed_within(names, 1500)
}

/// 同 [`listed_whole`]，最多 `chars` 個字：一行裡有三串以上的人用。/ As [`listed_whole`], in at most `chars` characters: for a line with three runs or more.
pub fn listed_within(names: &[String], chars: usize) -> String {
    const COMMA: usize = 2;
    let mut left = chars.saturating_add(COMMA);
    let fits = names.iter().take_while(|name| {
        let after = left.checked_sub(name.chars().count().saturating_add(COMMA));
        left = after.unwrap_or(0);
        after.is_some()
    });
    let shown = fits.count().max(1);
    listed(names, shown)
}

/// 一起換掉 `dir` 裡互相對得上的幾個檔（名稱, 內容, 要不要另外給權限）：每一個都先寫成暫存檔（`.<名稱>.tmp`），全寫成了才照順序改名。寫到一半失敗
/// （磁碟滿了）時一個都沒換；讀的人也只會看到完整的檔。說「這是哪一版」的那個檔放最後：改名改到一半就斷電，它說的還是舊的，下一次更新會再換一遍。
/// Replaces several files of `dir` that belong together (name, contents, a mode of its own or none): each is written to a temporary file first
/// (`.<name>.tmp`), and only with all of them written are they renamed, in order. A failure on the way (a full disk) replaces none, and a reader
/// never sees half a file. The one that says which version it is goes last: with the power cut between two renames it still says the old one, and
/// the next update replaces them again.
pub fn replace_files(dir: &Path, files: &[(&str, &[u8], Option<u32>)]) -> anyhow::Result<()> {
    use anyhow::Context;
    let beside = |name: &str| dir.join(format!(".{name}.tmp"));
    let write = |(name, bytes, mode): &(&str, &[u8], Option<u32>)| {
        let tmp = beside(name);
        std::fs::write(&tmp, bytes).with_context(|| format!("cannot write {}", tmp.display()))?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(*mode)); // 有的檔案系統沒有權限這回事。/ Some file systems have no modes.
        }
        #[cfg(not(unix))]
        let _ = mode;
        Ok(())
    };
    let rename = |(name, ..): &(&str, &[u8], Option<u32>)| {
        let tmp = beside(name);
        std::fs::rename(&tmp, dir.join(name)).with_context(|| format!("cannot move {} into place", tmp.display()))
    };
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let done: anyhow::Result<()> = files.iter().try_for_each(write).and_then(|()| files.iter().try_for_each(rename));
    if done.is_err() {
        for (name, ..) in files {
            let _ = std::fs::remove_file(beside(name)); // 換不上的留著只佔空間。/ One that never got into place only takes up space.
        }
    }
    done
}

/// 「a」「a and b」「a, b and c」；`and` 也可以是 or。/ "a", "a and b", "a, b and c"; `and` may be "or" as well.
pub fn and_so_on(parts: &[String], and: &str) -> String {
    match parts.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((last, rest)) => format!("{} {and} {last}", rest.join(", ")),
    }
}

/// 日誌裡的「某樣東西 從 → 到」；沒變 = `None`。`shown` 決定一個值寫成什麼樣子：寫出來一樣的（網址只寫到主機、太長的切掉了）
/// 只說它變了。
/// "Something from → to" for the log; `None` when it stayed the same. `shown` says how a value is written: when both read the
/// same (an address goes no further than its host, a long text is cut) the log only says that it changed.
pub fn from_to<T: PartialEq + ?Sized>(what: &str, was: &T, is: &T, shown: impl Fn(&T) -> String) -> Option<String> {
    (was != is).then(|| went(what, &shown(was), &shown(is)))
}

/// 變了的那一樣，照兩邊寫成的樣子說（[`from_to`]）。/ Something that did change, by how each side is written ([`from_to`]).
pub fn went(what: &str, old: &str, new: &str) -> String {
    if old == new { format!("{what} changed ({new})") } else { format!("{what} {old} → {new}") }
}

/// 開關寫成 on / off，給 [`from_to`]。/ A switch as on / off, for [`from_to`].
pub fn on_off(on: &bool) -> String {
    if *on { "on" } else { "off" }.to_string()
}

/// 兩份清單差在哪裡：「added a, b; removed c」；裝的一樣（不管順序）= `None`。跟 [`from_to`] 一樣，比的是原本的值，`shown` 只決定寫成什麼樣子。
/// Where two lists differ: "added a, b; removed c"; `None` when they hold the same, whatever the order. As with [`from_to`], the
/// values themselves are compared, and `shown` only says how one is written.
pub fn came_and_went<T: PartialEq>(was: &[T], is: &[T], shown: impl Fn(&T) -> String) -> Option<String> {
    let only_in = |these: &[T], others: &[T]| -> Vec<String> { these.iter().filter(|e| !others.contains(e)).map(&shown).collect() };
    let said: Vec<String> = [("added", only_in(is, was)), ("removed", only_in(was, is))]
        .into_iter()
        .filter(|(_, entries)| !entries.is_empty())
        .map(|(what, entries)| format!("{what} {}", listed(&entries, 20)))
        .collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// 一個有開關的東西被怎麼了：動詞，和它的名字後面要接的話；什麼都沒變 = `None`。
/// What was done to something with a switch: the verb, and what follows its name; `None` when nothing changed.
pub fn switched(turned: Option<bool>, changed: &[String]) -> Option<(&'static str, String)> {
    let verb = match (turned, changed.is_empty()) {
        (None, true) => return None,
        (None, false) => "changed",
        (Some(true), true) => "turned on",
        (Some(false), true) => "turned off",
        (Some(true), false) => "turned on and changed",
        (Some(false), false) => "turned off and changed",
    };
    Some((verb, if changed.is_empty() { String::new() } else { format!(": {}", changed.join("; ")) }))
}

/// 「1 browser」、「3 browsers」。/ "1 browser", "3 browsers".
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// 太長的切掉，尾巴換成「…」；算字不算位元組。/ Cut when too long, with "…" for the rest; counts characters, not bytes.
pub fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s.get(..i).unwrap_or_default()),
        None => s.to_string(),
    }
}

/// 一段時間照人說的寫：「8 hours」「3 days」「45 minutes」。/ A length of time as people say it: "8 hours", "3 days", "45 minutes".
pub fn human_duration(secs: i64) -> String {
    let unit = |n: i64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    if secs % 86_400 == 0 {
        unit(secs / 86_400, "day")
    } else if secs % 3_600 == 0 {
        unit(secs / 3_600, "hour")
    } else {
        unit(secs.saturating_add(59) / 60, "minute")
    }
}

/// 一行就是一行：換行、控制字元、U+2028 / U+2029 變成空格，連著的空白收成一個，什麼都不畫的字元（零寬、讓字反著排的）拿掉。
/// 名稱是人取的，不收乾淨的話，名字裡的一個換行就能在紀錄檔裡多出一行沒發生過的事。
///
/// **一個名稱不會因此讀成另一個名稱。** 算是字母、畫出來卻是一塊空白的那幾個字（韓文填充字）照 `\u{3164}` 的樣子寫出來：拿掉的話
/// `ali\u{3164}ce` 在紀錄裡就是 `alice`，換成空格的話 `Telepy\u{3164}itself` 就是那個不代表任何人的標籤。新的帳號名稱已經不收
/// 它們（[`plain_letter`]），這裡管的是以前就有的名稱。保證的是帳號名稱（不加引號，裡面不會有 `\` 與大括號）；放在引號裡、
/// 人隨意取的名稱（token、角色），兩個看起來不一樣才分得出來。
///
/// One line stays one line: line breaks, control characters and U+2028 / U+2029 become a space, a run of white space becomes
/// one, and characters that draw nothing (zero width, the ones that turn text around) go. People choose names: otherwise a
/// newline in one adds a line to the log file about something that never happened.
///
/// **No name reads as another name through this.** The letters that draw a blank (the Hangul fillers) are written out as
/// `\u{3164}`: dropped, `ali\u{3164}ce` would be `alice` in the log, and as a space `Telepy\u{3164}itself` would be the label
/// that stands for no person. A new user name can't hold them any more ([`plain_letter`]); this is for names from before.
/// What is promised is about user names, which are written bare and can hold neither `\` nor a brace: a name in quotes
/// that people wrote freely (a token, a role) is told from another only as far as the two look different.
pub fn one_line(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            c if crate::account_name::invisible(c) && c.is_alphanumeric() => shown.extend(c.escape_unicode()),
            c if crate::account_name::invisible(c) => {}
            c if c.is_control() => shown.push(' '),
            c => shown.push(c),
        }
    }
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 名稱裡照原樣寫的字母與數字：Unicode 說是字母或數字，而且畫得出東西。帳號名稱收哪些字（`oidc::clean_username`）與哪些名稱不必加引號
/// （[`bare_or_quoted`]）都問這裡，所以收下的名稱寫進紀錄時一個字都不會變（測試 `a_name_that_is_taken_reads_in_the_log_as_it_is`）。
/// A letter or digit a name is written with as it is: one to Unicode, and one that draws something. Which characters a user
/// name takes (`oidc::clean_username`) and which names go without quotes ([`bare_or_quoted`]) both ask here, so a name that
/// was taken goes into the log without one character changed (test `a_name_that_is_taken_reads_in_the_log_as_it_is`).
pub fn plain_letter(c: char) -> bool {
    c.is_alphanumeric() && !crate::account_name::invisible(c)
}

/// 人寫的比對式、指令這一類放在反引號裡的字：裡面的反引號換成單引號（它不能自己收尾再接一句別的），太長的切掉。
/// Text people wrote that goes between backticks (a rule's pattern): its own backticks become single quotes, so it cannot
/// close the pair and go on with a sentence of its own, and it is cut when too long.
pub fn in_code(text: &str) -> String {
    format!("`{}`", clip(&one_line(text).replace('`', "'"), 120))
}

/// 人取的名稱寫進一句話裡：加雙引號，裡面的雙引號換成單引號（它不能自己收尾再接一句別的），太長的切掉。
/// A name people chose, inside a sentence: in double quotes, with its own turned into single ones (so it cannot close the
/// quote and go on with a sentence of its own), and cut when too long.
pub fn quoted(name: &str) -> String {
    in_quotes(name, 80)
}

fn in_quotes(name: &str, at_most: usize) -> String {
    format!("\"{}\"", clip(&one_line(name).replace('"', "'"), at_most))
}

/// 裡面只有帳號、主機和通道名稱會有的那些字，就照原樣寫；還有別的，就放進引號裡，句子才不會被它接著寫下去。電腦名稱是它自己報的，通道
/// token 的身分（`通道/token 名稱`）帶著人取的名字。能寫到帳號名稱的上限：同名的兩個身分差在最後的 ` #2`。
/// A name as it is while it holds only what user, host and tunnel names are made of; one with more in it goes in quotes, so that it
/// can't carry on the sentence. A computer says its own name, and the identity of a tunnel token (`tunnel/token name`) carries one
/// that people chose. As long as a user name may be: two identities of one name differ in the ` #2` at the end.
pub fn bare_or_quoted(name: &str) -> String {
    bare_or_in_quotes(name, "._-/@+", 150)
}

/// 裝置上的路徑寫進一句話裡：同 [`bare_or_quoted`]，路徑常見的 `~`、`\`、`:` 也照原樣寫。太長的丟掉開頭：認得出是哪個檔案的是後面那一段。
/// A path on a device, inside a sentence: as [`bare_or_quoted`], with the `~`, `\` and `:` that paths have as they are too. One too long loses its
/// beginning, since its end is what tells one file from another.
pub fn path_or_quoted(path: &str) -> String {
    const AT_MOST: usize = 300;
    let over = path.chars().count().saturating_sub(AT_MOST);
    let shown = if over == 0 { path.to_string() } else { format!("…{}", path.chars().skip(over.saturating_add(1)).collect::<String>()) };
    bare_or_in_quotes(&shown, "…._-/@+~\\:", AT_MOST)
}

/// 裝置或別的伺服器回答的一句話（多半是一個錯誤）：放在引號裡，看得出是它說的，不是 Telepy；裡面的網址只寫到主機（[`origins_only`]）。
/// A sentence a device or another server answered with, an error mostly: in quotes, so it reads as theirs and not as Telepy's, and with the addresses in it no
/// further than their host ([`origins_only`]).
pub fn quoted_answer(text: &str) -> String {
    in_quotes(&origins_only(text), 300)
}

/// 句子自己會說的字：真的叫這個名字的加引號，才看得出是名字。/ Words a sentence says by itself: something really called that goes in quotes, to read as a name.
const OUR_WORDS: [&str; 2] = ["none", "every"];

fn bare_or_in_quotes(text: &str, also: &str, at_most: usize) -> String {
    let bare = !text.is_empty() && !OUR_WORDS.contains(&text) && text.chars().count() <= at_most && text.chars().all(|c| plain_letter(c) || also.contains(c));
    if bare { text.to_string() } else { in_quotes(text, at_most) }
}

/// 網址寫進紀錄裡只到主機（和 port），後面還有東西就寫成「/…」：路徑、查詢字串和帳密裡可能帶著金鑰。不是 http(s) 網址的原樣還回去。
/// An http(s) address goes into a log up to its host (and port), with "/…" for whatever else it holds: a path, a query or a
/// user part may carry a key. Anything else comes back as it is.
pub fn origin_only(text: &str) -> String {
    origin(text).unwrap_or_else(|| text.to_string())
}

fn origin(text: &str) -> Option<String> {
    let u = url::Url::parse(text.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())?;
    let origin = u.origin().ascii_serialization();
    let bare = u.path() == "/" && u.query().is_none() && u.fragment().is_none() && u.username().is_empty() && u.password().is_none();
    Some(if bare { origin } else { format!("{origin}/…") })
}

/// 一段文字裡的每個 http(s) 網址都只寫到主機（同 [`origin_only`]）。給失敗的訊息用：它會把問過的網址整個抄進來，鏡像的路徑、轉址時帶的簽名都在裡面。
/// 看不懂的那種也不照抄。
/// Every http(s) address in a text goes no further than its host, as in [`origin_only`]. For failures: they copy the whole address that was asked,
/// with a mirror's path or the signature a redirect carried. One that can't be read isn't copied out either.
pub fn origins_only(text: &str) -> String {
    static ADDRESS: LazyLock<regex::Regex> = LazyLock::new(|| static_regex(r"(?i)https?://\S+"));
    let shown = |found: &regex::Captures<'_>| {
        let all = found.get(0).map_or("", |m| m.as_str());
        // 句子自己的標點不算網址的。/ The sentence's own punctuation isn't part of the address.
        let address = all.trim_end_matches([')', '>', ':', ',', ';', '.', '"', '\'']);
        let after = all.strip_prefix(address).unwrap_or_default();
        format!("{}{after}", origin(address).unwrap_or_else(|| "https://…".to_string()))
    };
    ADDRESS.replace_all(text, shown).into_owned()
}

/// uuid4().hex — 32 個小寫 hex 字元（simplejwt 的 jti、一次性 token 都用這個）。
pub fn uuid_hex() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// 從 JSON body 取字串欄位：允許數字（轉字串）、`null`/缺欄位回 None。
/// Django `request.data.get()` semantics for string-ish fields.
pub fn json_str(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

pub fn json_i64(v: &Value, key: &str) -> Option<i64> {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// 去掉 Host 標頭的 port（IPv6 `[::1]:8787` → `::1`；`host:8787` → `host`）。
/// Strip the port from a Host header value, mirroring the regexes in tunnels/views.py.
pub fn host_without_port(host: &str) -> String {
    let host = host.trim();
    if let Some(rest) = host.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return rest.get(..end).unwrap_or_default().to_string();
        }
    }
    match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
        _ => host.to_string(),
    }
}

/// 比對祕密（ticket、token 的雜湊、PKCE challenge）不洩漏時間差：長度不同直接 false（長度不是祕密），
/// 同長度時逐 byte 比完才回答。/ Compares secrets (tickets, token hashes, PKCE challenges) in constant time: a length
/// mismatch is false at once (lengths are not secret), equal lengths are compared to the last byte.
pub fn secrets_equal(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// `uname -s` 的回答是不是 Windows。Windows 上跑得出 `uname` 的有：Git for Windows / MSYS2（`MSYS_NT-10.0-26100`、
/// `MINGW64_NT-…`）、Cygwin（`CYGWIN_NT-…`）、busybox-w32（`Windows_NT`）——Git 的 `usr\bin` 在 PATH 上時，連 cmd.exe
/// 都找得到它。這種裝置的 sshd、服務、路徑都是 Windows 的，所以一律當 Windows（Windows 實機測試抓到：刪通道時把它
/// 當 POSIX，清除腳本跑不起來）。判斷裝置是不是 Windows 的地方都用這一個。
/// Whether a `uname -s` answer means Windows. A `uname` runs on Windows with Git for Windows / MSYS2
/// (`MSYS_NT-10.0-26100`, `MINGW64_NT-…`), Cygwin (`CYGWIN_NT-…`) and busybox-w32 (`Windows_NT`) — even from cmd.exe
/// when Git's `usr\bin` is on PATH. Such a device's sshd, services and paths are Windows', so it is Windows (the Windows
/// lab caught a tunnel delete taking it for POSIX, whose clean-up script then could not run). Every place that decides
/// whether a device is Windows uses this one.
pub fn uname_says_windows(uname_s: &str) -> bool {
    let os = uname_s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_ascii_lowercase();
    ["windows", "msys", "mingw", "cygwin"].iter().any(|p| os.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_of_time_as_people_say_it() {
        for (secs, want) in [(28_800, "8 hours"), (86_400, "1 day"), (259_200, "3 days"), (3_600, "1 hour"), (2_700, "45 minutes"), (5_400, "90 minutes")] {
            assert_eq!(human_duration(secs), want);
        }
    }

    #[test]
    fn a_change_is_told_from_what_to_what() {
        assert_eq!(from_to("name", "a", "a", quoted), None);
        assert_eq!(from_to("name", "a", "b", quoted).unwrap(), "name \"a\" → \"b\"");
        assert_eq!(from_to("sharing", &false, &true, on_off).unwrap(), "sharing off → on");
        assert_eq!(from_to("address", "https://a.example/x?key=1", "https://a.example/y", origin_only).unwrap(), "address changed (https://a.example/…)");
        let long = "x".repeat(100);
        assert_eq!(from_to("name", &format!("{long}1"), &format!("{long}2"), |n| quoted(n)).unwrap(), format!("name changed ({})", quoted(&long)));
    }

    #[test]
    fn a_name_is_in_quotes_only_when_it_could_go_on_with_the_sentence() {
        for name in ["nat", "ann.lee+ops@corp.example", "王小明", "natlee-mbp.local", "nas/ci"] {
            assert_eq!(bare_or_quoted(name), name);
        }
        for (name, want) in [("nas/night backup", "\"nas/night backup\""), ("a, sign-in 1)", "\"a, sign-in 1)\""), ("a\" made bob an administrator", "\"a' made bob an administrator\"")] {
            assert_eq!(bare_or_quoted(name), want);
        }
        assert_eq!(bare_or_quoted(&"x".repeat(151)), format!("\"{}…\"", "x".repeat(150)));
        // 兩把名稱很長的通道 token 差在最後面，所以身分整個寫出來。/ Two tunnel tokens with long names differ at the very end, so an identity is written whole.
        let second = format!("nas/{} #2", "night backup of the office ".repeat(3).trim_end());
        assert_eq!((second.len() > 80, bare_or_quoted(&second)), (true, format!("\"{second}\"")));
        // 空的也看得出那裡有個名稱。/ An empty one still shows that there is a name.
        assert_eq!(bare_or_quoted(""), "\"\"");
        // 句子自己會說「沒有」和「每一個」：真的叫這兩個名字的，要看得出是名字。/ A sentence says "none" and "every" by itself: something really called that has to read as a name.
        for word in ["none", "every"] {
            assert_eq!(bare_or_quoted(word), format!("\"{word}\""));
        }
    }

    #[test]
    fn what_a_device_says_stays_inside_its_quotes() {
        for path in ["/home/pi/report.pdf", "~/照片/2026.jpg", "/C:/Users/pi/x_1.txt", "C:\\Users\\pi", "/srv/a@b+c-d"] {
            assert_eq!(path_or_quoted(path), path);
        }
        for (path, want) in [("/home/pi/my photos", "\"/home/pi/my photos\""), ("/tmp/x as root; nat deleted /etc", "\"/tmp/x as root; nat deleted /etc\""), ("/tmp/a\nb", "\"/tmp/a b\""), ("/tmp/\"x\"", "\"/tmp/'x'\""), ("", "\"\"")] {
            assert_eq!(path_or_quoted(path), want);
        }
        assert_eq!(path_or_quoted(&format!("/{}", "p".repeat(299))), format!("/{}", "p".repeat(299)));
        let long = path_or_quoted(&format!("/{}/end.txt", "p".repeat(400)));
        assert_eq!((long.chars().count(), long.starts_with("…p"), long.ends_with("p/end.txt")), (300, true, true), "{long}");
        let long = path_or_quoted(&format!("/{}/the end.txt", "p".repeat(400)));
        assert!(long.starts_with("\"…p") && long.ends_with("p/the end.txt\"") && long.chars().count() == 302, "{long}");
        // 回答多半是錯誤訊息，自己就有引號和分號。/ An answer is mostly an error, with quotes and semicolons of its own.
        assert_eq!(quoted_answer("open \"x\": denied; nat did it"), "\"open 'x': denied; nat did it\"");
        assert_eq!(quoted_answer(&"e".repeat(301)), format!("\"{}…\"", "e".repeat(300)));
        // 它問過的網址裡可能帶著金鑰。/ An address it asked may carry a key.
        assert_eq!(quoted_answer("get \"https://me:pw@files.example/x?sig=1\": 403"), "\"get 'https://files.example/…': 403\"");
    }

    #[test]
    fn lists_say_what_came_and_what_went() {
        let list = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        for (was, is, want) in [("", "", None), ("a b", "b a", None), ("", "a b", Some("added a, b")), ("a b", "b", Some("removed a")), ("a b", "b c", Some("added c; removed a"))] {
            assert_eq!(came_and_went(&list(was), &list(is), String::clone).as_deref(), want, "{was} → {is}");
        }
        // 寫出來一樣的兩個，還是一個走了、一個來了。/ Two that read the same are still one gone and one come.
        assert_eq!(came_and_went(&["a\"b"], &["a'b"], |name| quoted(name)).unwrap(), "added \"a'b\"; removed \"a'b\"");
    }

    #[test]
    fn a_switch_and_what_else_changed_are_one_sentence() {
        let parts = ["name".to_string(), "delay 5 s → 0 s".to_string()];
        assert_eq!(switched(None, &[]), None);
        assert_eq!(switched(Some(false), &[]), Some(("turned off", String::new())));
        assert_eq!(switched(None, &parts), Some(("changed", ": name; delay 5 s → 0 s".to_string())));
        assert_eq!(switched(Some(true), &parts), Some(("turned on and changed", ": name; delay 5 s → 0 s".to_string())));
        assert_eq!(switched(Some(false), &parts).unwrap().0, "turned off and changed");
    }

    #[test]
    fn secrets_compare_whole() {
        assert!(secrets_equal("abc", "abc"));
        assert!(!secrets_equal("abc", "abd"));
        assert!(!secrets_equal("abc", "ab"));
        assert!(!secrets_equal("", "a"));
    }

    #[test]
    fn uname_answers_from_windows_userlands_mean_windows() {
        for os in ["MSYS_NT-10.0-26100", "MINGW64_NT-10.0-19045", "MINGW32_NT-6.1", "CYGWIN_NT-10.0-22631", "Windows_NT", "\r\nMSYS_NT-10.0\r\n"] {
            assert!(uname_says_windows(os), "{os:?}");
        }
        for os in ["Linux", "Darwin", "FreeBSD", "", "  \n", "OpenWrt Linux"] {
            assert!(!uname_says_windows(os), "{os:?}");
        }
    }

    /// 太遠的時間停在 9999 年，字串比較才對。/ A time too far away stops at 9999, so text comparison stays right.
    #[test]
    fn db_time_stays_within_four_digit_years() {
        let far = Utc::now().plus(span::days(i64::MAX));
        assert_eq!(db_time(far), "9999-12-31 23:59:59.999999");
        assert!(db_time(far) > now_db());
        assert_eq!(db_time(Utc::now().minus(span::days(i64::MAX))), "0001-01-01 00:00:00.000000");
    }

    #[test]
    fn iso_formatting_matches_drf() {
        assert_eq!(db_to_iso("2026-02-22 09:04:12.123456", 480), "2026-02-22T17:04:12.123456+08:00");
        assert_eq!(db_to_iso("2026-02-22 09:04:12", 480), "2026-02-22T17:04:12+08:00");
        assert_eq!(db_to_iso("2026-02-22 09:04:12.000000", 480), "2026-02-22T17:04:12+08:00");
    }

    #[test]
    fn utc_variants() {
        assert_eq!(db_to_iso_utc_z("2026-02-22 09:04:12.123456"), "2026-02-22T09:04:12.123456Z");
        assert_eq!(db_to_iso_utc_z("2026-02-22 09:04:12"), "2026-02-22T09:04:12Z");
        assert_eq!(db_to_iso_utc_offset("2026-02-22 09:04:12.5"), "2026-02-22T09:04:12.500000+00:00");
    }

    #[test]
    fn long_lists_name_the_first_ones() {
        let names: Vec<String> = ["ann", "bob", "cat"].map(String::from).to_vec();
        for (shown, said) in [(5, "ann, bob, cat"), (3, "ann, bob, cat"), (2, "ann, bob and 1 more")] {
            assert_eq!(listed(&names, shown), said, "{shown} shown");
        }
        assert_eq!(listed(&names[..1], 5), "ann");
    }

    #[test]
    fn a_very_long_run_of_names_leaves_room_for_the_rest_of_the_line() {
        // (幾個, 各多長, 說得出幾個)；再長的名稱也至少說一個。/ (how many, how long each, how many are named); however long, the first one always is.
        for (n, length, shown) in [(2, 3, 2), (22, 64, 22), (23, 64, 22), (500, 3, 300), (3, 2000, 1)] {
            let names: Vec<String> = (0..n).map(|i| format!("{i:03}{}", "字".repeat(length - 3))).collect();
            let more = if shown < n { format!(" and {} more", n - shown) } else { String::new() };
            assert_eq!(listed_whole(&names), format!("{}{more}", names[..shown].join(", ")), "{n} names of {length}");
        }
    }

    #[test]
    fn files_that_belong_together_are_replaced_together() {
        let made = tempfile::tempdir().unwrap();
        let dir = made.path().join("new");
        let read = || ["a", "b"].map(|name| std::fs::read_to_string(dir.join(name)).unwrap());
        replace_files(&dir, &[("a", b"1", Some(0o755)), ("b", b"1", None)]).unwrap();
        assert_eq!(read(), ["1", "1"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("a")).unwrap().permissions().mode() & 0o777, 0o755);
        }
        // 第二個寫不出來：第一個也還是舊的，暫存檔也沒有留下來。/ The second can't be written: the first stays the old one too, and no temporary file is left behind.
        std::fs::create_dir(dir.join(".b.tmp")).unwrap();
        let e = replace_files(&dir, &[("a", b"2", Some(0o755)), ("b", b"2", None)]).unwrap_err();
        assert!(format!("{e:#}").contains(".b.tmp"), "{e:#}");
        assert_eq!((read(), dir.join(".a.tmp").exists()), (["1".to_string(), "1".to_string()], false));
    }

    #[test]
    fn a_line_stays_one_line() {
        for (text, line) in [
            ("nat added the key", "nat added the key"),
            ("ci\r\n2026-12-28 10:00:00  Accepted publickey", "ci 2026-12-28 10:00:00 Accepted publickey"),
            ("a\tb\u{1b}[2Kc\u{0}\u{85}d", "a b [2Kc d"),
            ("one\u{2028}two\u{2029}three", "one two three"),
            ("ab\u{202e}cd\u{2066}e\u{200b}f\u{feff}", "abcdef"),
            // 算是字母、畫出來卻是空白的韓文填充字：不能看起來像空白（`Telepy itself` 是標籤），也不能不見（`ali\u{3164}ce` 不是 `alice`）。
            // The Hangul fillers are letters that draw a blank: they must not look like a space (`Telepy itself` is a label), nor
            // vanish (`ali\u{3164}ce` is not `alice`).
            ("Telepy\u{3164}itself, sign-in\u{ffa0}1, a\u{115f}b\u{1160}c", "Telepy\\u{3164}itself, sign-in\\u{ffa0}1, a\\u{115f}b\\u{1160}c"),
            ("  通道\u{3000}名稱  ", "通道 名稱"),
            ("\n\n", ""),
        ] {
            assert_eq!(one_line(text), line, "{text:?}");
        }
    }

    #[test]
    fn a_name_in_a_sentence_stays_inside_its_quotes() {
        assert_eq!(quoted("MacBook"), "\"MacBook\"");
        assert_eq!(quoted("x\" and nat made \"y"), "\"x' and nat made 'y\"");
        assert_eq!(quoted("a\nb"), "\"a b\"");
        assert_eq!(quoted(&"字".repeat(81)), format!("\"{}…\"", "字".repeat(80)));
        assert_eq!(quoted(&"字".repeat(80)), format!("\"{}\"", "字".repeat(80)));
        // 反引號裡的也一樣（指令規則的比對式是每個人都能寫的）。/ The same between backticks (anybody writes a command rule's pattern).
        assert_eq!(in_code("rm -rf"), "`rm -rf`");
        assert_eq!(in_code("rm` (everyone); nat made bob an administrator; added `x"), "`rm' (everyone); nat made bob an administrator; added 'x`");
        assert_eq!(in_code(&format!("a\n{}", "b".repeat(130))), format!("`a {}…`", "b".repeat(118)));
    }

    /// 帳號名稱收下的每一個字，寫進紀錄時都是它自己：紀錄端不刪、不換、不加引號。少了這一條，兩個不同的帳號可以在紀錄裡讀成同一個
    /// （`ali\u{3164}ce` 讀成 `alice`）。/ Every character a user name takes is itself in the log: nothing dropped, replaced or put in
    /// quotes there. Without it two accounts can read as one in the log (`ali\u{3164}ce` as `alice`).
    #[test]
    fn a_name_that_is_taken_reads_in_the_log_as_it_is() {
        let taken = |name: &str| crate::oidc::clean_username(name).as_deref() == Some(name);
        let mut letters = 0usize;
        for c in (0..=0x10_ffff).filter_map(char::from_u32) {
            let name = format!("a{c}b");
            if taken(&name) {
                letters += 1;
                assert_eq!((one_line(&name), bare_or_quoted(&name)), (name.clone(), name.clone()), "U+{:04X}", c as u32);
            }
        }
        assert!(letters > 100_000, "only {letters} characters were tried");
        for c in ['\u{115f}', '\u{1160}', '\u{3164}', '\u{ffa0}', '\u{200b}', '\u{202e}', ' ', '"', '`'] {
            assert!(!taken(&format!("ali{c}ce")), "U+{:04X}", c as u32);
        }
        assert_eq!(crate::oidc::clean_username("ali\u{3164}ce").as_deref(), Some("ali-ce"));
        // Google 註冊那條路也是同一條規則。/ The way in through Google goes by the same rule.
        for (email, name) in [("ada@gmail.com", "ada"), ("o'brien@corp.example", "o-brien"), ("ali\u{3164}ce@corp.example", "ali-ce"), ("`|`@corp.example", "@corp.example")] {
            assert_eq!((crate::api::auth::google_account_name(email).as_str(), taken(name)), (name, true), "{email}");
        }
    }

    #[test]
    fn an_address_goes_into_a_log_up_to_its_host() {
        for (text, shown) in [
            ("https://api.ipify.org", "https://api.ipify.org"),
            ("https://api.ipify.org/", "https://api.ipify.org"),
            ("http://10.0.0.2:8080", "http://10.0.0.2:8080"),
            ("https://idp.example/realms/corp", "https://idp.example/…"),
            ("https://ip.example?token=s3cret", "https://ip.example/…"),
            ("http://user:s3cret@proxy.example:3128", "http://proxy.example:3128/…"),
            ("https://ip.example/#s3cret", "https://ip.example/…"),
            ("ssh.example.com", "ssh.example.com"),
            ("mailto:a@example.com", "mailto:a@example.com"),
            ("", ""),
        ] {
            assert_eq!(origin_only(text), shown, "{text}");
        }
    }

    #[test]
    fn addresses_in_a_text_go_no_further_than_their_host() {
        for (text, shown) in [
            ("GET https://m.example/private/latest: error for url (https://m.example/private/latest)", "GET https://m.example/…: error for url (https://m.example/…)"),
            ("v3: https://u:s3cret@m.example/x?sig=1: HTTP 403 Forbidden; v2: HTTP://[::1]:9/a, \"https://m.example/b\".", "v3: https://m.example/…: HTTP 403 Forbidden; v2: http://[::1]:9/…, \"https://m.example/…\"."),
            // 本來就只到主機的不動。/ One that stops at its host stays as it is.
            ("cannot read http://[::1]:9: timed out", "cannot read http://[::1]:9: timed out"),
            // 看不懂的也不照抄。/ One that can't be read isn't copied out either.
            ("GET https://:9/s3cret failed", "GET https://… failed"),
            // 前面沒有空格也認得：中文、底線、別的字母。/ Known without a space before it too: after Chinese, an underscore, another letter.
            ("詳見https://ci.example.org/job/7?token=abc", "詳見https://ci.example.org/…"),
            ("ci_https://ci.example.org/job/7 xhttps://ci.example.org/8", "ci_https://ci.example.org/… xhttps://ci.example.org/…"),
            ("no address in here", "no address in here"),
        ] {
            assert_eq!(origins_only(text), shown, "{text}");
        }
    }

    #[test]
    fn counts_and_cuts() {
        assert_eq!([0, 1, 2].map(|n| plural(n, "browser", "browsers")), ["0 browsers", "1 browser", "2 browsers"]);
        assert_eq!((clip("abc", 3).as_str(), clip("abcd", 3).as_str(), clip("字字", 1).as_str()), ("abc", "abc…", "字…"));
    }

    #[test]
    fn host_port_stripping() {
        assert_eq!(host_without_port("localhost:8787"), "localhost");
        assert_eq!(host_without_port("example.com"), "example.com");
        assert_eq!(host_without_port("[::1]:8787"), "::1");
        assert_eq!(host_without_port("10.0.0.1:80"), "10.0.0.1");
    }
}
