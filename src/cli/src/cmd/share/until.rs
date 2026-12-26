//! 分享到什麼時候：`--for 8h` 讀成多久，`--until 2026-12-31` 讀成哪一刻；反過來，把一個期限寫成打得出來的旗標。
//! When a share ends: `--for 8h` read as a length, `--until 2026-12-31` as a moment; and the other way, an end written as
//! a flag that can be typed.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Timelike};

use crate::lang::noun;

/// `--until` 說的。/ What `--until` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Never,
    /// Unix 秒。/ Unix seconds.
    At(i64),
}

/// 最久一百年：再久就是沒有期限。/ A hundred years at most: longer than that is no end.
const FAR: i64 = 36_500 * 86_400;

/// `--for` 的值 → 秒。/ A value of `--for` → seconds.
pub fn length(raw: &str) -> Result<i64, String> {
    let bad = || tr!("write it as 30m, 8h, 7d or 4w (not '{raw}'); a day goes in --until");
    let mut digits = raw.trim().chars();
    let unit = match digits.next_back().map(|c| c.to_ascii_lowercase()) {
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => 86_400,
        Some('w') => 7 * 86_400,
        _ => return Err(bad()),
    };
    let digits = digits.as_str();
    let n = Some(digits).filter(|d| d.bytes().all(|b| b.is_ascii_digit())).and_then(|d| d.parse::<i64>().ok());
    n.and_then(|n| n.checked_mul(unit)).filter(|secs| (60..=FAR).contains(secs)).ok_or_else(bad)
}

/// 用整除得了的最大單位來說：幾個，和它在 `--for` 裡的字母。/ In the largest unit it is a whole number of: how many, and that unit's letter in `--for`.
fn in_units(secs: i64) -> (i64, char) {
    match secs {
        _ if secs % 86_400 == 0 => (secs / 86_400, 'd'),
        _ if secs % 3600 == 0 => (secs / 3600, 'h'),
        _ => (secs / 60, 'm'),
    }
}

/// 多久，寫成字：`8 hours`、`7 days`。/ A length in words: `8 hours`, `7 days`.
pub fn spelled(secs: i64) -> String {
    let (n, unit) = in_units(secs);
    let noun = match unit {
        'd' => noun::DAY,
        'h' => noun::HOUR,
        _ => noun::MINUTE,
    };
    noun.count(usize::try_from(n).unwrap_or(0))
}

/// 多久，寫成 `--for` 的值：`8h`、`7d`。/ A length as a value of `--for`: `8h`, `7d`.
pub fn for_flag(secs: i64) -> String {
    let (n, unit) = in_units(secs);
    format!("{n}{unit}")
}

/// `--until` 的值，照這台電腦的時鐘與時區。/ A value of `--until`, by this computer's clock and time zone.
pub fn end(raw: &str) -> Result<End, String> {
    read(raw, crate::cmd::now(), |wall| chrono::Local.from_local_datetime(&wall).latest().map(|at| at.timestamp()))
}

/// 同 [`end`]；`here` = 牆上的時間在這裡是哪一刻（出現兩次的用後面那次，跳過的是 None）。
/// As [`end`]; `here` = which moment a wall-clock time is here (the later one when it comes twice, None when it is skipped).
fn read(raw: &str, now: i64, here: impl Fn(NaiveDateTime) -> Option<i64>) -> Result<End, String> {
    let said = raw.trim();
    if said.eq_ignore_ascii_case("never") {
        return Ok(End::Never);
    }
    // 換時間時跳過的時刻：之後最早有的一刻鐘。/ A time skipped when the clocks change: the first quarter hour after it that exists.
    let moment = |wall: NaiveDateTime| (0..=1440).step_by(15).find_map(|minutes| here(wall.checked_add_signed(Duration::try_minutes(minutes)?)?));
    let wall = |format: &&str| NaiveDateTime::parse_from_str(said, format).ok();
    let at = if let Ok(day) = NaiveDate::parse_from_str(said, "%Y-%m-%d") {
        day.and_hms_opt(23, 59, 59)
    } else {
        ["%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"].iter().find_map(wall)
    };
    let at = match at {
        Some(at) => Some(at).filter(|at| (1..=9999).contains(&at.year())).and_then(moment),
        None => DateTime::parse_from_rfc3339(said).ok().map(|at| at.timestamp()),
    };
    match at {
        None => Err(tr!("write a day as 2026-12-31, a time as 2026-12-31T18:00, or never (not '{raw}')")),
        Some(at) if at <= now => Err(tr!("{said} is over already")),
        Some(at) => Ok(End::At(at)),
    }
}

/// 一個期限寫成 `--until` 的值：剛好過完一天的寫那一天，其他的寫到秒、帶著時區。
/// An end written as a value of `--until`: the day when it ends with a day, else to the second, with the time zone.
pub fn written<Z: TimeZone>(at: i64, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    let Some(at) = zone.timestamp_opt(at, 0).single() else { return "never".into() };
    if (at.hour(), at.minute(), at.second()) == (23, 59, 59) { at.format("%Y-%m-%d").to_string() } else { at.to_rfc3339_opts(SecondsFormat::Secs, false) }
}

/// 送給伺服器的寫法。/ As the server is told.
pub fn iso(at: i64) -> String {
    DateTime::from_timestamp(at, 0).unwrap_or_default().to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 台北的牆上時間 → 那一刻。/ Taipei's wall clock → the moment.
    fn taipei(wall: NaiveDateTime) -> Option<i64> {
        Some(wall.and_utc().timestamp() - 8 * 3600)
    }
    fn at(iso: &str) -> i64 {
        DateTime::parse_from_rfc3339(iso).unwrap().timestamp()
    }

    #[test]
    fn a_length_is_minutes_hours_days_or_weeks() {
        for (raw, want) in [("30m", 1800), ("8h", 8 * 3600), ("7d", 7 * 86_400), ("4w", 28 * 86_400), (" 1H ", 3600), ("1m", 60), ("36500d", 36_500 * 86_400)] {
            assert_eq!(length(raw), Ok(want), "{raw}");
        }
        // 秒不夠長；一年、一個月有幾天要看是哪一年哪一月，寫成日期。/ Seconds are too short; how long a year or a month is depends on which: a date says it.
        for raw in ["0h", "59s", "90s", "5 h", "1y", "1mo", "-1h", "h", "8", "", "1.5h", "36501d", "99999999999999999999h", "9223372036854775807w"] {
            let said = length(raw).expect_err(raw);
            assert!(said.contains("30m, 8h, 7d or 4w"), "{raw}: {said}");
        }
    }

    /// 打成什麼都一樣長：說最大的那個單位。/ However it was typed, the largest unit is the one that is said.
    #[test]
    fn a_length_is_said_in_words() {
        let _said = crate::lang::Speaking::now(crate::lang::Lang::En);
        for (typed, says, flag) in [
            ("1m", "1 minute", "1m"),
            ("90m", "90 minutes", "90m"),
            ("60m", "1 hour", "1h"),
            ("8h", "8 hours", "8h"),
            ("24h", "1 day", "1d"),
            ("36h", "36 hours", "36h"),
            ("7d", "7 days", "7d"),
            ("4w", "28 days", "28d"),
        ] {
            let secs = length(typed).unwrap();
            assert_eq!((spelled(secs).as_str(), for_flag(secs).as_str()), (says, flag), "{typed}");
            assert_eq!(length(flag), Ok(secs), "{typed}");
        }
    }

    #[test]
    fn an_end_is_a_day_a_time_or_never() {
        let now = at("2026-12-25T11:30:00+08:00");
        let read = |raw: &str| read(raw, now, taipei);
        for (raw, want) in [
            ("never", End::Never),
            (" Never ", End::Never),
            // 那一天過完為止，今天也行。/ Until that day is over; today will do.
            ("2026-12-31", End::At(at("2026-12-31T23:59:59+08:00"))),
            ("2026-12-25", End::At(at("2026-12-25T23:59:59+08:00"))),
            // 這台電腦的時鐘；`share ls` 印的就是第二種。/ This computer's clock; `share ls` prints the second form.
            ("2026-12-31T18:00", End::At(at("2026-12-31T18:00:00+08:00"))),
            ("2026-12-31 18:00", End::At(at("2026-12-31T18:00:00+08:00"))),
            ("2026-12-31T18:00:30", End::At(at("2026-12-31T18:00:30+08:00"))),
            // 寫了時區就照它。/ With a zone it goes by that.
            ("2026-12-31T18:00:00+09:00", End::At(at("2026-12-31T17:00:00+08:00"))),
            ("2026-12-31T10:00:00Z", End::At(at("2026-12-31T18:00:00+08:00"))),
        ] {
            assert_eq!(read(raw), Ok(want), "{raw}");
        }
        for raw in ["2026-12-24", "2026-12-25T11:30:00+08:00", "2026-12-25 11:29", "1999-01-01"] {
            let said = read(raw).expect_err(raw);
            assert!(said.contains(&format!("{raw} is over already")), "{raw}: {said}");
        }
        for raw in ["", "tomorrow", "2026-02-30", "31/12/2026", "2026-12-31T25:00", "2026-12-31T18:00:00+99:00", "8h", "+12026-01-01"] {
            let said = read(raw).expect_err(raw);
            assert!(said.contains("2026-12-31") && said.contains("never"), "{raw}: {said}");
        }
    }

    /// 換時間的那一晚：跳過的時刻用之後最早有的，出現兩次的用後面那次（那天要過完）。
    /// The night the clocks change: a time that is skipped becomes the first one after it that exists, and one that comes twice the later of them (the day has to be over).
    #[test]
    fn a_day_ends_even_when_the_clock_skips_its_end() {
        let skips = |wall: NaiveDateTime| match (wall.day(), wall.hour()) {
            (day, _) if day < 28 => taipei(wall),
            (28, hour) if hour < 23 => taipei(wall),
            (28, _) => None,
            _ => taipei(wall).map(|at| at - 3600),
        };
        let now = at("2027-03-01T00:00:00+08:00");
        assert_eq!(read("2027-03-28", now, skips), Ok(End::At(at("2027-03-28T23:14:59+08:00"))));
        assert_eq!(read("2027-03-27", now, skips), Ok(End::At(at("2027-03-27T23:59:59+08:00"))));
        assert!(read("2027-03-28", now, |_| None).is_err(), "a zone without that day");
    }

    /// 印出來的期限，照打是同一刻。/ An end as printed is the same moment when typed.
    #[test]
    fn an_end_reads_back_as_written() {
        let zone = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        for (iso, want) in [("2026-12-31T23:59:59+08:00", "2026-12-31"), ("2026-12-31T18:40:12+08:00", "2026-12-31T18:40:12+08:00"), ("2026-12-31T15:59:58Z", "2026-12-31T23:59:58+08:00")] {
            assert_eq!(written(at(iso), &zone), want);
            assert_eq!(read(want, 0, taipei), Ok(End::At(at(iso))), "{iso}");
        }
        assert_eq!(iso(at("2026-12-31T23:59:59+08:00")), "2026-12-31T15:59:59Z", "as the server is told");
    }
}
