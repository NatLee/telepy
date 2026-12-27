//! 給到什麼時候、可以用哪些帳號：app 寫的字 → 要存的。沒說清楚的不猜，請它去問人：app 不知道對方在哪個時區，也不知道「星期五」是幾點。
//! Until when, and which accounts: what the app wrote → what is stored. Nothing is guessed, the app is told to ask: it knows neither the
//! person's time zone nor at what time "Friday" ends.

use std::collections::BTreeSet;

use chrono::{DateTime, TimeDelta, Timelike, Utc};

use super::said::{list, quoted};
use crate::access_change::Tunnel;
use crate::permissions::Permission;
use crate::util::db_time;

/// 期限可以怎麼寫。/ The ways an end can be written.
const ENDS: &str = "\"until\" is \"never\", a length such as \"30m\", \"8h\", \"7d\" or \"4w\" (a day is 24 hours), or a time with its zone such as \"2026-12-31T18:00+08:00\". Ask the person which one they mean; don't fill in a time or a zone yourself.";

/// 最久一百年（跟 `telepy` 一樣）：再久就是沒有期限。/ A hundred years at most, as in `telepy`: longer than that is no end.
const FAR: i64 = 36_500 * 86_400;

/// 到什麼時候為止，寫成資料庫的時間；None = 沒有期限。已經過去的不在這裡擋：排隊的時候也可能過去，所以輪到的時候才看。
/// Until when, as the database writes it; None = no end. One that has passed isn't refused here: it may pass while the change waits for its turn, so it is looked at then.
pub(super) fn until(text: &str, now: DateTime<Utc>) -> Result<Option<String>, String> {
    if text.eq_ignore_ascii_case("never") {
        return Ok(None);
    }
    let after = |secs| now.checked_add_signed(TimeDelta::try_seconds(secs)?)?.with_nanosecond(0);
    let at = length(text).and_then(after).or_else(|| moment(text));
    at.map(|at| Some(db_time(at))).ok_or_else(|| ENDS.to_string())
}

/// 「8h」→ 秒。/ "8h" → seconds.
fn length(text: &str) -> Option<i64> {
    let mut digits = text.chars();
    let unit = match digits.next_back()?.to_ascii_lowercase() {
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        'w' => 7 * 86_400,
        _ => return None,
    };
    let n = Some(digits.as_str()).filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?.parse::<i64>().ok()?;
    n.checked_mul(unit).filter(|secs| (1..=FAR).contains(secs))
}

/// 帶時區的時間；秒可以不寫。/ A time with its zone; the seconds may be left out.
fn moment(text: &str) -> Option<DateTime<Utc>> {
    let to_the_minute = || {
        let zoned = text.strip_suffix('Z').map_or_else(|| text.to_string(), |wall| format!("{wall}+00:00"));
        DateTime::parse_from_str(&zoned, "%Y-%m-%dT%H:%M%:z").ok()
    };
    DateTime::parse_from_rfc3339(text).ok().or_else(to_the_minute).map(|at| at.to_utc())
}

/// 可以用哪些登入帳號；None = 每一個（「管理」）。有一個不認得就整個不收。/ Which login accounts; None = every one (ADMIN). With one unknown among them none is taken.
pub(super) fn accounts(level: Permission, names: &[String], on: &Tunnel) -> Result<Option<BTreeSet<i64>>, String> {
    if level == Permission::Admin {
        let every = matches!(names, [one] if one == "all");
        return if every { Ok(None) } else { Err("admin is every account, those added later too: write accounts as [\"all\"].".to_string()) };
    }
    let id = |name: &String| on.accounts.iter().find(|(_, account)| account.name == *name).map(|(id, _)| *id);
    let unknown: Vec<&String> = names.iter().filter(|name| id(name).is_none()).collect();
    if unknown.is_empty() {
        return Ok(Some(names.iter().filter_map(id).collect()));
    }
    let there: Vec<&str> = on.accounts.values().map(|account| account.name.as_str()).collect();
    let (nas, there) = (quoted(&on.name), list(&there, "and"));
    Err(if there.is_empty() {
        format!("{nas} has no accounts yet: they are added on its page in Telepy. With accounts [] somebody can see the tunnel but not log in.")
    } else if unknown.iter().any(|name| *name == "all") {
        format!("\"all\" goes with admin only. Name each account they may use; {nas} has {there}.")
    } else {
        format!("{nas} has no account called {}. Its accounts: {there}.", list(&unknown, "or"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_change::samples::{nas, DEPLOY, NAS, PI, SU};
    use crate::access_change::Account;
    use crate::permissions::Permission::{Admin, Edit, View};

    #[test]
    fn an_end_is_never_a_length_or_a_time_with_its_zone() {
        let now = "2026-12-24T10:00:00.5Z".parse().unwrap();
        for (text, want) in [
            ("never", None),
            ("Never", None),
            ("30m", Some("2026-12-24 10:30:00.000000")),
            ("8h", Some("2026-12-24 18:00:00.000000")),
            ("7D", Some("2026-12-31 10:00:00.000000")),
            ("4w", Some("2027-01-21 10:00:00.000000")),
            ("36500d", Some("2126-11-30 10:00:00.000000")),
            ("2026-12-31T18:00:00+08:00", Some("2026-12-31 10:00:00.000000")),
            ("2026-12-31T18:00+08:00", Some("2026-12-31 10:00:00.000000")),
            ("2026-12-31T10:00Z", Some("2026-12-31 10:00:00.000000")),
            ("2026-12-31T10:00:00.250Z", Some("2026-12-31 10:00:00.250000")),
            // 已經過去的，輪到的時候才看。/ One that has passed is looked at in its turn.
            ("2020-01-01T00:00:00Z", Some("2020-01-01 00:00:00.000000")),
        ] {
            assert_eq!(until(text, now), Ok(want.map(str::to_string)), "{text}");
        }
        for text in ["", " ", "2026-12-31", "2026-12-31T18:00:00", "2026-12-31T18:00", "18:00", "friday", "forever", "0h", "0m", "8", "h", "-8h", "+8h", "8 h", "1.5h", "8h30m", "8x", "٨h", "36501d", "99999999999999999999h", "null"] {
            assert_eq!(until(text, now), Err(ENDS.to_string()), "{text:?}");
        }
    }

    #[test]
    fn accounts_are_the_tunnels_own_and_every_one_goes_with_admin() {
        let on = nas().tunnels.remove(&NAS).unwrap();
        // 真的有人把帳號取名叫 all。/ Somebody really did call an account that.
        let mut odd = on.clone();
        odd.accounts.insert(24, Account { name: "all".into(), owner: 1 });
        let mut bare = on.clone();
        bare.accounts.clear();
        let ids = |ids: &[i64]| Ok(Some(ids.iter().copied().collect::<BTreeSet<i64>>()));
        let every = "admin is every account, those added later too: write accounts as [\"all\"].";
        let whole = "\"all\" goes with admin only. Name each account they may use; \"nas\" has \"pi\", \"root\" and \"deploy\".";
        for (what, on, level, names, want) in [
            ("one", &on, View, &["pi"][..], ids(&[PI])),
            ("two", &on, Edit, &["root", "pi"], ids(&[PI, SU])),
            ("the same twice", &on, View, &["deploy", "deploy"], ids(&[DEPLOY])),
            ("none", &on, View, &[], ids(&[])),
            ("every one, with admin", &on, Admin, &["all"], Ok(None)),
            ("admin without saying so", &on, Admin, &[], Err(every)),
            ("admin with some", &on, Admin, &["pi"], Err(every)),
            ("admin with all and one more", &on, Admin, &["all", "pi"], Err(every)),
            ("all without admin", &on, Edit, &["all"], Err(whole)),
            ("an account that is called all", &odd, Edit, &["all"], ids(&[24])),
            ("in another case", &on, View, &["Pi"], Err("\"nas\" has no account called \"Pi\". Its accounts: \"pi\", \"root\" and \"deploy\".")),
            ("two that aren't there", &on, View, &["pi", "ci", "bot"], Err("\"nas\" has no account called \"ci\" or \"bot\". Its accounts: \"pi\", \"root\" and \"deploy\".")),
            ("a tunnel without accounts", &bare, View, &["pi"], Err("\"nas\" has no accounts yet: they are added on its page in Telepy. With accounts [] somebody can see the tunnel but not log in.")),
        ] {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            assert_eq!(accounts(level, &names, on), want.map_err(str::to_string), "{what}");
        }
    }
}
