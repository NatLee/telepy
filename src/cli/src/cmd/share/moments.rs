//! 伺服器說的每一刻：一個改動從現在起會怎樣（`steps`），和名單上的一列之後會怎麼變（`ahead`）。3.2 以前的伺服器只說得出其中一刻，它說得出的在這裡
//! 換成同一種東西，寫出來的地方不必知道是哪一種伺服器。純函式。
//! Every moment the server tells of: what a change does from now on (`steps`), and how a row of a list changes later (`ahead`). A server up to 3.2 can tell of
//! one of them only; what it can tell is turned into the same thing here, and whoever writes it out needn't know which kind of server it is. Pure.

use super::access::{self, Access, Rights};
use super::who::People;
use super::*;

/// 一個改動裡，改和不改能做的不一樣的一段。/ A stretch of a change in which what can be done differs with it and without it.
#[derive(Debug)]
pub(super) struct Stretch<'v> {
    /// 從什麼時候起；None = 現在。/ From when on; None = now.
    pub from: Option<&'v str>,
    pub before: &'v Value,
    pub after: &'v Value,
    /// 到什麼時候為止：那之後兩邊又一樣，而且變的是改了的那一邊。本來到那時候也會沒有（或會有）的，不是這個改動給到那時候。
    /// Until when: after it the two are the same again, and it is the changed side that moved. What would have ended (or come) by then anyway isn't given until then by this change.
    pub until: Option<&'v str>,
}

/// 改了之後有東西的其中一段。/ One of the stretches in which there is something with a change.
#[derive(Debug, PartialEq)]
pub(super) struct Stay<'v> {
    /// 伺服器寫的那一份。/ As the server writes it.
    pub held: &'v Value,
    /// 從什麼時候起；None = 問的那一刻就有。/ Since when; None = there is something right at the moment that is asked about.
    pub from: Option<&'v str>,
    /// 到什麼時候能做的就不一樣了，或沒有了；None = 之後都一樣。伺服器寫在那一份裡的期限是全部結束的時候：好幾個群組一起給的話，是最後結束的那個。
    /// Until when: by then what can be done is another, or nothing; None = it stays. The end the server writes into what is held is that of all of it: where several groups give together, the last one's.
    pub until: Option<&'v str>,
}

impl Stay<'_> {
    /// 能做什麼，和到什麼時候。/ What can be done, and until when.
    pub fn gives(&self) -> Option<Access> {
        Some(Access { until: self.until.map(str::to_string), ..Access::of(self.held)? })
    }

    /// 之後才有的一段，自己寫一句：從什麼時候起、經由哪個群組、給什麼。/ A stretch that comes later, in a sentence of its own: since when, through which group, and what it gives.
    pub fn told(&self, people: &People) -> Option<String> {
        Some(tr!("From {when} on, through {group}: {what}", when = access::short_moment(self.from?, access::MINUTES), group = people.giver(self.held), what = self.gives()?.in_full()))
    }
}

/// 名單上的一列之後的一次改變。/ One later change of a row of a list.
#[derive(Debug)]
pub(super) struct Turn<'v> {
    pub from: &'v str,
    /// 那時候起有什麼；None = 什麼都沒有了。/ What there is from then on; None = nothing any more.
    pub held: Option<Access>,
    /// 經由哪個群組：名稱和編號。那一列現在就經由的不必說，換過別的又回來才說。/ Through which group: its name and number. The one the row comes through now needn't be said, unless it is back after another.
    pub through: Option<(&'v str, &'v Value)>,
}

/// 伺服器寫的「有什麼」，能做的是什麼；None = 什麼都不能。/ What can be done with "what is held" as the server writes it; None = nothing.
pub(super) fn rights(held: &Value) -> Option<Rights> {
    Access::of(held).map(|has| has.rights())
}

/// 一個改動裡每一段不一樣的，照先後。/ Every stretch of a change that differs, in turn.
pub(super) fn stretches(change: &Value) -> Vec<Stretch<'_>> {
    let Some(steps) = change.at("steps").as_array() else { return of_two(change) };
    let mut all: Vec<Stretch> = Vec::new();
    // 最後那一段還沒結束。/ The last of them is still going on.
    let mut open = false;
    for step in steps {
        let (from, before, after) = (step.at("from").as_str(), step.at("before"), step.at("after"));
        let (was, will) = (rights(before), rights(after));
        let last = all.last_mut().filter(|_| open);
        open = was != will;
        match last {
            // 看不出有什麼不同（只換了一個群組）：還是同一段。/ Nothing to see is different (only the group is another): still the same stretch.
            Some(last) if open && rights(last.before) == was && rights(last.after) == will => {}
            Some(last) if !open && rights(last.after) != will => last.until = from,
            _ if open => all.push(Stretch { from, before, after, until: None }),
            _ => {}
        }
    }
    all
}

/// 3.2 以前的伺服器說得出兩段：現在，和代表其他全部的那一刻；`until` 說的是後面那一段。/ A server up to 3.2 can tell of two: now, and the moment that stands for all the others; its `until` is about the latter.
fn of_two(change: &Value) -> Vec<Stretch<'_>> {
    let (later, until) = (change.at("later"), change.at("until").as_str());
    let now = Stretch { from: None, before: change.at("before"), after: change.at("after"), until: until.filter(|_| later.is_null()) };
    let then = later.at("from").as_str().map(|from| Stretch { from: Some(from), before: later.at("before"), after: later.at("after"), until });
    std::iter::once(now).chain(then).filter(|s| rights(s.before) != rights(s.after)).collect()
}

/// 從那一刻起（`at`），有沒有哪一刻改了的比不改的多。3.2 以前的伺服器只說得出一刻，和它到什麼時候為止。
/// Whether at any moment from that one on (`at`) there is more with the change than without it. A server up to 3.2 tells of one moment only, and until when it is so.
pub(super) fn more_from(change: &Value, at: &str) -> bool {
    let at = table::parse_iso(at);
    // 一直到下一個時刻都是那樣；沒有下一個，就不會結束。/ It is so until the next moment, and with none after it for good.
    let goes_past = |next: &Value| next.as_str().is_none_or(|next| table::parse_iso(next) > at);
    match change.at("steps").as_array() {
        Some(steps) => {
            let next = steps.iter().skip(1).map(|next| next.at("from")).chain([&Value::Null]);
            steps.iter().zip(next).any(|(step, next)| step.at("more") == true && goes_past(next))
        }
        None => change.at("more") == true && goes_past(change.at("until")),
    }
}

/// 改了之後，從那一刻起（`at`；None = 現在）有東西的每一段，照先後；一段都沒有 = 再也沒有了。None = 伺服器沒有列出每一刻。
/// Every stretch from that moment on (`at`; None = now) in which there is something with the change, in turn; not one = never again. None = a server that doesn't list the moments.
pub(super) fn held_after<'v>(change: &'v Value, at: Option<&str>) -> Option<Vec<Stay<'v>>> {
    let steps = change.at("steps").as_array()?;
    // 「現在」比任何時刻都早。/ "Now" comes before every moment.
    let moment = |iso: Option<&str>| iso.and_then(table::parse_iso);
    let begin = steps.iter().rposition(|step| moment(step.at("from").as_str()) <= moment(at)).unwrap_or(0);
    let (mut all, mut had): (Vec<Stay>, Option<Rights>) = (Vec::new(), None);
    for (i, step) in steps.iter().enumerate().skip(begin) {
        let (from, held) = (step.at("from").as_str(), step.at("after"));
        let has = rights(held);
        // 能做的都一樣（只換了一個群組）：還是同一段。/ The same to do as before, only by another group: still the same stretch.
        if has == had {
            continue;
        }
        if let Some(last) = all.last_mut().filter(|_| had.is_some()) {
            last.until = from;
        }
        if has.is_some() {
            all.push(Stay { held, from: from.filter(|_| i > begin), until: None });
        }
        had = has;
    }
    Some(all)
}

/// 從第一段起接著有的，一份說得完的：能做什麼、哪些帳號在那之前就先沒有了、到什麼時候。第二個值是說不進去的那幾段，要自己寫一句（[`Stay::told`]）：
/// 權限不一樣了、多了帳號，或中間空了一段。併成一份的話，「編輯到星期五，之後檢視到星期天」會變成編輯到星期天。None = 問的那一刻什麼都沒有。
/// What there is from the first of these stretches on, as far as it is one thing: what can be done, which accounts are gone before the rest, and until when. The second value is the stretches that are not, each to be told
/// by itself ([`Stay::told`]): another permission, an account more, or nothing in between. As one, EDIT until Friday and VIEW until Sunday would read EDIT until Sunday. None = there is nothing at the moment that is asked about.
pub(super) fn as_one<'a, 'v>(all: &'a [Stay<'v>]) -> Option<(Access, &'a [Stay<'v>])> {
    let (first, mut rest) = all.split_first().filter(|(first, _)| first.from.is_none())?;
    let mut gives = first.gives()?;
    while let Some((next, later)) = rest.split_first().filter(|(next, _)| next.from == gives.until.as_deref()) {
        let Some((_, left)) = rights(next.held).filter(|(level, _)| *level == gives.permission) else { break };
        if !left.iter().all(|name| gives.accounts.iter().any(|(had, until)| had == name && until.is_none())) {
            break;
        }
        gives.accounts.iter_mut().filter(|(name, until)| until.is_none() && !left.contains(name)).for_each(|(_, until)| *until = next.from.map(str::to_string));
        gives.until = next.until.map(str::to_string);
        rest = later;
    }
    Some((gives, rest))
}

/// 改了之後，讓對方進得來的每一個群組（編號），伺服器說得出來的那些。每一刻只寫著給最多的那一個，其他的在 `via_groups`；沒有它的伺服器（3.3 以前），就只有每一刻寫著的。
/// Every group (by its number) that lets them in with the change, at one moment or another, as far as the server tells. A moment names only the one that gives the most;
/// the others are in `via_groups`, and a server without it (up to 3.3) tells of those the moments name.
pub(super) fn groups_after(change: &Value) -> Vec<i64> {
    let steps = change.at("steps").as_array().into_iter().flatten().chain([change, change.at("later")]);
    let named = steps.map(|step| step.at("after").at("group_id"));
    named.chain(change.at("via_groups").as_array().into_iter().flatten().map(|group| group.at("id"))).filter_map(Value::as_i64).collect()
}

/// 名單上的一列，現在和之後經由的每一個群組（編號）。/ Every group (by its number) that a row of a list comes through, now or later.
pub(super) fn groups_of(row: &Value) -> Vec<i64> {
    let ahead = row.at("ahead").as_array().into_iter().flatten().map(|turn| turn.at("held"));
    ahead.chain([row.at("via_group"), row.at("after_end")]).filter_map(|held| held.at("group_id").as_i64()).collect()
}

/// 名單上的一列之後的每一次改變，少掉那幾格已經說了的。`cells` = 那幾格說的：現在的權限、每個帳號到什麼時候、整份到什麼時候；之後換成經由哪個群組，它們說不出來。
/// Every later change of a row of a list, less what its cells say already. `cells` = what they say: the permission now, until when each account is theirs, and until when all of it; that it comes through another group later they can't.
pub(super) fn untold<'v>(row: &'v Value, cells: &Access) -> Vec<Turn<'v>> {
    let end = cells.until.as_deref().and_then(table::parse_iso);
    // 上一句說的：從什麼時候起、能做什麼。說過就照它的，直到那一格寫的結束；結束之後才說的，也照它的。
    // What the sentence before told: since when, and what can be done. Once told it counts, up to the end that the cell has; and so does one that was told after that end.
    let mut last: Option<(i64, Option<Rights>)> = None;
    let mut new = |turn: &Turn| {
        let Some(at) = table::parse_iso(turn.from) else { return true };
        let known = match &last {
            Some((since, told)) if end.is_none_or(|end| end <= *since || at < end) => told.clone(),
            _ => cells.at(at),
        };
        let has = turn.held.as_ref().map(Access::rights);
        let new = has != known || turn.through.is_some();
        if new {
            last = Some((at, has));
        }
        new
    };
    turns(row).into_iter().filter(|turn| new(turn)).collect()
}

/// 一列之後的每一次改變，照先後。/ Every later change of a row, in turn.
pub(super) fn turns(row: &Value) -> Vec<Turn<'_>> {
    let now = row.at("via_group").at("group_id");
    let Some(ahead) = row.at("ahead").as_array() else { return by_its_ends(row) };
    let (mut was, mut all) = (now, Vec::new());
    for (from, held) in ahead.iter().filter_map(|turn| Some((turn.at("from").as_str()?, turn.at("held")))) {
        all.push(Turn::of(from, held, now, was));
        was = held.at("group_id");
    }
    all
}

/// 3.2 以前的伺服器沒有列出來：照那一列自己的每一個期限，和伺服器說的下一段（`after_end`）。那一段到什麼時候它沒有說，這裡也就不說。
/// A server up to 3.2 has no such list: this goes by every end the row itself has, and by the one stretch the server tells of (`after_end`). Until when that one lasts it doesn't say, so neither is it said here.
fn by_its_ends(row: &Value) -> Vec<Turn<'_>> {
    static NOTHING: Value = Value::Null;
    let Some(has) = Access::of(row).map(|has| has.while_so(row)) else { return Vec::new() };
    let (then, now) = (row.at("after_end"), row.at("via_group").at("group_id"));
    let from = then.at("from").as_str();
    let next = from.map(|from| Turn::of(from, then, now, now));
    // 沒說從什麼時候起的，就是到期的那一刻接著。/ One that doesn't say since when follows right on the end.
    let end = row.at("expires_at").as_str().map(|end| Turn::of(end, if from.is_none() { then } else { &NOTHING }, now, now));
    let accounts = row.at("allowed_target_usernames").as_array().into_iter().flatten().map(|account| account.at("until"));
    let own = accounts.chain([row.at("permission_until")]).filter_map(Value::as_str).filter_map(|iso| Some(Turn { from: iso, held: Some(has.left_at(table::parse_iso(iso)?)?.bare()), through: None }));
    // 同一刻有好幾個的，留前面的：下一段跟到期是同一刻的話，那時候有的是下一段的。/ Of several at one moment the first stays: when the next stretch begins as the row ends, what is held then is the next one's.
    let mut all: Vec<(i64, Turn)> = next.into_iter().chain(end).chain(own).filter_map(|turn| Some((table::parse_iso(turn.from)?, turn))).collect();
    all.sort_by_key(|(at, _)| *at);
    all.dedup_by_key(|(at, _)| *at);
    all.into_iter().map(|(_, turn)| turn).collect()
}

impl<'v> Turn<'v> {
    /// `now` = 那一列現在經由哪個群組，`was` = 前一次的（編號；自己的就是 null）。/ `now` = the group the row comes through now, `was` = the one before this turn (the number; null for one of their own).
    fn of(from: &'v str, held: &'v Value, now: &Value, was: &Value) -> Turn<'v> {
        let id = held.at("group_id");
        Turn { from, held: Access::of(held), through: held.at("group").as_str().filter(|_| id != now || id != was).map(|name| (name, id)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    const NOON: &str = "2126-12-25T04:00:00Z";
    const EVENING: &str = "2126-12-25T10:40:00Z";
    const NIGHT: &str = "2126-12-25T16:00:00Z";

    /// 伺服器寫的「有什麼」：權限、帳號、經由哪個群組。/ "What is held" as the server writes it: permission, accounts, through which group.
    fn held(level: &str, accounts: &[&str], group: Option<(i64, &str)>) -> Value {
        json!({ "permission_type": level, "every_account": level == "admin", "accounts": accounts, "expires_at": null, "group": group.map(|(_, name)| name), "group_id": group.map(|(id, _)| id), "personal": false, "owner": null })
    }

    fn step(from: Option<&str>, before: &Value, after: &Value) -> Value {
        json!({ "from": from, "before": before, "after": after, "more": false })
    }

    fn clock(iso: &str) -> &str {
        &iso[11..16]
    }

    /// 一個改動讀成不一樣的那幾段：能做的都一樣的（只換了群組）併成一段，到什麼時候為止只在真的是這個改動給到那時候才有。網頁也讀這張表（`lib/alsoReached.test.ts`）。
    /// A change is read as the stretches in which it makes a difference: with the same to do all along (only the group is another) it is one, and there is an end only where it is this change that gives it until then. The web reads this table as well (`lib/alsoReached.test.ts`).
    #[test]
    fn a_change_is_read_as_the_stretches_in_which_it_makes_a_difference() {
        let table: Value = serde_json::from_str(include_str!("../../../../backend-api/tests/data/access_steps.json")).unwrap();
        let moment = |at: &str| format!("2126-12-25T{at}:00Z");
        // 「04:00 view → edit until 10:40」：從什麼時候起、改之前、改之後、到什麼時候為止。/ Since when, before, after, until when.
        let read = |line: &Value| {
            let words: Vec<&str> = line.as_str().unwrap().split(' ').collect();
            let held = |name: &str| table["held"].get(name).unwrap_or_else(|| panic!("{name}")).clone();
            (Some(words[0]).filter(|at| *at != "now").map(moment), held(words[1]), held(words[3]), words.get(5).map(|at| moment(at)))
        };
        let lines = |case: &Value, key: &str| case[key].as_array().unwrap().iter().map(read).collect::<Vec<_>>();
        let told = |change: &Value| stretches(change).iter().map(|s| (s.from.map(str::to_string), s.before.clone(), s.after.clone(), s.until.map(str::to_string))).collect::<Vec<_>>();
        for case in table["cases"].as_array().unwrap() {
            let steps: Vec<Value> = lines(case, "steps").iter().map(|(from, before, after, _)| json!({ "from": from, "before": before, "after": after, "more": false })).collect();
            assert_eq!(told(&json!({ "steps": steps })), lines(case, "stretches"), "{}", case["what"]);
        }
        // 3.2 以前的伺服器，和不說給你的時候：現在，和代表其他全部的那一刻。/ A server up to 3.2, and what isn't told to you: now, and the moment that stands for all the others.
        for case in table["in_two"].as_array().unwrap() {
            let both = lines(case, "told");
            let later = both.get(1).map(|(from, before, after, _)| json!({ "from": from, "before": before, "after": after }));
            let change = json!({ "before": both[0].1, "after": both[0].2, "later": later, "until": case["until"].as_str().map(moment), "steps": null });
            assert_eq!(told(&change), lines(case, "stretches"), "{}", case["what"]);
        }
    }

    /// 改了之後，從某一刻起有東西的每一段：從什麼時候起，和到什麼時候為止能做的都一樣。/ Every stretch from some moment on in which there is something with the change: since when, and until when what can be done stays the same.
    #[test]
    fn what_there_is_from_a_moment_on() {
        let (none, view, ops, admin) = (Value::Null, held("view", &["pi"], None), held("view", &[], Some((3, "ops"))), held("admin", &[], None));
        let steps = |after: &[(Option<&str>, &Value)]| json!({ "steps": after.iter().map(|(from, after)| step(*from, &view, after)).collect::<Vec<_>>() });
        let change = steps(&[(None, &admin), (Some(NOON), &none), (Some(EVENING), &ops), (Some(NIGHT), &none)]);
        let mut same = view.clone();
        (same["group"], same["group_id"]) = (json!("ops"), json!(3));
        let handed_on = steps(&[(None, &view), (Some(NOON), &same), (Some(NIGHT), &none)]);
        let less = steps(&[(None, &admin), (Some(NOON), &view)]);
        let stay = |held, from, until| Stay { held, from, until };
        for (what, change, at, want) in [
            ("now", &change, None, Some(vec![stay(&admin, None, Some(NOON)), stay(&ops, Some(EVENING), Some(NIGHT))])),
            ("between two moments", &change, Some("2126-12-25T03:00:00Z"), Some(vec![stay(&admin, None, Some(NOON)), stay(&ops, Some(EVENING), Some(NIGHT))])),
            ("nothing then, and something later", &change, Some(NOON), Some(vec![stay(&ops, Some(EVENING), Some(NIGHT))])),
            ("from that very moment, written in another zone", &change, Some("2126-12-25T18:40:00+08:00"), Some(vec![stay(&ops, None, Some(NIGHT))])),
            ("never again", &change, Some(NIGHT), Some(vec![])),
            ("less from then on, and that for good", &less, None, Some(vec![stay(&admin, None, Some(NOON)), stay(&view, Some(NOON), None)])),
            ("a group goes on giving the same", &handed_on, None, Some(vec![stay(&view, None, Some(NIGHT))])),
            ("a group goes on giving the same, seen from there", &handed_on, Some(NOON), Some(vec![stay(&same, None, Some(NIGHT))])),
            ("a server that doesn't say", &json!({ "after": view, "later": null }), None, None),
        ] {
            assert_eq!(held_after(change, at), want, "{what}");
        }
    }

    /// 一列之後的每一次改變，只留那幾格還沒說的：帳號後面的期限、最後一格的期限不再說一次。舊伺服器的那幾個欄位說得出來的，讀起來一樣。
    /// Every later change of a row, less what its cells say already: the end behind an account and the one in the last cell aren't told twice. What the fields of an older server can tell reads the same.
    #[test]
    fn a_row_tells_of_what_its_cells_dont_say() {
        let _said = Speaking::now(Lang::En);
        let account = |name: &str, until: Option<&str>| json!({ "id": 1, "username": name, "until": until });
        let (pi, root) = (|| account("pi", None), |until| account("root", Some(until)));
        let ops = json!({ "group_share_id": 31, "group_id": 3, "name": "ops" });
        let by = |group: (i64, &str)| held("view", &["pi"], Some(group));
        let (view, both) = (held("view", &["pi"], None), held("view", &["pi", "root"], None));
        let after = |held: Value, from: Option<&str>| {
            let mut held = held;
            (held["more"], held["from"]) = (json!(false), json!(from));
            held
        };
        let turn = |from: &str, held: &Value| json!({ "from": from, "held": held });
        let (none, raise) = (Value::Null, |until: &str| json!({ "permission_type": "admin", "permission_until": until, "base_permission": "view" }));
        // (什麼情況, 那一列, 新的伺服器列的每一刻, 要說的, 舊的伺服器說得出來的) / (the case, the row, every moment as a new server lists it, what is told, what an older server can tell)
        let cases: Vec<(&str, Value, Vec<Value>, &[&str], &[&str])> = vec![
            ("for good", json!({}), vec![], &[], &[]),
            ("its end, which its cell says", json!({ "expires_at": NIGHT }), vec![turn(NIGHT, &none)], &[], &[]),
            ("an account's end, which stands behind it", json!({ "allowed_target_usernames": [pi(), root(NOON)] }), vec![turn(NOON, &view)], &[], &[]),
            ("a raise", raise(NOON), vec![turn(NOON, &view)], &["04:00 view, pi"], &["04:00 view, pi"]),
            ("a raise, and an account that ends after it", { let mut row = raise(NOON); row["allowed_target_usernames"] = json!([pi(), root(NIGHT)]); row }, vec![turn(NOON, &both), turn(NIGHT, &view)], &["04:00 view, pi, root", "16:00 view, pi"], &["04:00 view, pi, root", "16:00 view, pi"]),
            ("a raise, and an account that ends before it", { let mut row = raise(NIGHT); row["allowed_target_usernames"] = json!([pi(), root(NOON)]); row }, vec![turn(NIGHT, &view)], &["16:00 view, pi"], &["16:00 view, pi"]),
            ("a raise that all of it ends before", { let mut row = raise(NIGHT); row["expires_at"] = json!(NOON); row }, vec![turn(NOON, &none)], &[], &[]),
            ("a raise, then its end", { let mut row = raise(NOON); row["expires_at"] = json!(NIGHT); row }, vec![turn(NOON, &view), turn(NIGHT, &none)], &["04:00 view, pi"], &["04:00 view, pi"]),
            (
                "a raise, its end, a group, and the end of that",
                { let mut row = raise(NOON); (row["expires_at"], row["after_end"]) = (json!(EVENING), after(by((3, "ops")), None)); row },
                vec![turn(NOON, &view), turn(EVENING, &by((3, "ops"))), turn(NIGHT, &none)],
                &["04:00 view, pi", "10:40 view, pi (ops 3)", "16:00 nothing"],
                &["04:00 view, pi", "10:40 view, pi (ops 3)"],
            ),
            ("a group that gives the same after its end", json!({ "expires_at": NOON, "after_end": after(by((3, "ops")), None) }), vec![turn(NOON, &by((3, "ops")))], &["04:00 view, pi (ops 3)"], &["04:00 view, pi (ops 3)"]),
            ("nothing for a while after its end", json!({ "expires_at": NOON, "after_end": after(by((3, "ops")), Some(NIGHT)) }), vec![turn(NOON, &none), turn(NIGHT, &by((3, "ops")))], &["16:00 view, pi (ops 3)"], &["16:00 view, pi (ops 3)"]),
            ("a group that begins the moment it ends", json!({ "expires_at": NOON, "after_end": after(by((3, "ops")), Some(NOON)) }), vec![turn(NOON, &by((3, "ops")))], &["04:00 view, pi (ops 3)"], &["04:00 view, pi (ops 3)"]),
            ("through a group, until it ends", json!({ "via_group": ops, "expires_at": NIGHT }), vec![turn(NIGHT, &none)], &[], &[]),
            (
                "through two groups, one after the other",
                json!({ "via_group": ops, "expires_at": NIGHT, "permission_type": "edit", "after_end": after(by((9, "leads")), Some(NOON)) }),
                vec![turn(NOON, &by((9, "leads"))), turn(NIGHT, &none)],
                &["04:00 view, pi (leads 9)", "16:00 nothing"],
                &["04:00 view, pi (leads 9)", "16:00 nothing"],
            ),
            // 能做什麼那幾格已經說了，經由哪個群組沒有：還是要說。舊的伺服器看不出來。/ What can be done the cells say already, through which group they don't: told all the same. An older server doesn't show it.
            (
                "an account's end, and by then through another group",
                json!({ "via_group": ops, "allowed_target_usernames": [pi(), root(NOON)] }),
                vec![turn(NOON, &by((9, "leads")))],
                &["04:00 view, pi (leads 9)"],
                &[],
            ),
            // 換過別的又回到原本那個群組：要再說一次，不然看起來還是別的。/ Back to its own group after another: said again, or it would look like the other one still.
            (
                "back to its own group after another",
                json!({ "via_group": ops, "permission_type": "edit" }),
                vec![turn(NOON, &by((9, "leads"))), turn(EVENING, &held("view", &[], Some((3, "ops"))))],
                &["04:00 view, pi (leads 9)", "10:40 view, can't sign in (ops 3)"],
                &[],
            ),
            // 還是同一個群組：不必再說經由哪個。/ Still the same group: through which one needn't be said again.
            ("less from the same group", json!({ "via_group": ops, "permission_type": "edit", "after_end": after(by((3, "ops")), Some(NOON)) }), vec![turn(NOON, &by((3, "ops")))], &["04:00 view, pi"], &["04:00 view, pi"]),
            ("a raise on a row that comes through a group", { let mut row = raise(NOON); row["via_group"] = ops.clone(); row }, vec![turn(NOON, &by((3, "ops")))], &["04:00 view, pi"], &["04:00 view, pi"]),
        ];
        for (what, more, ahead, want, old) in cases {
            let mut row = json!({ "id": 7, "username": "alice", "permission_type": "view", "expires_at": null, "permission_until": null, "base_permission": null, "allowed_target_usernames": [pi()], "via_group": null, "after_end": null });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            let told = |row: &Value| {
                let cells = Access { raised: None, ..Access::of(row).unwrap().while_so(row) };
                let one = |t: &Turn| format!("{} {}{}", clock(t.from), t.held.as_ref().map_or_else(|| "nothing".into(), Access::in_short), t.through.map(|(name, id)| format!(" ({name} {id})")).unwrap_or_default());
                untold(row, &cells).iter().map(one).collect::<Vec<_>>()
            };
            assert_eq!(told(&row), old, "{what}: a server up to 3.2");
            row["ahead"] = Value::Null;
            assert_eq!(told(&row), old, "{what}: a server that doesn't tell me");
            row["ahead"] = json!(ahead);
            assert_eq!(told(&row), want, "{what}");
        }
        // 沒讀到帳號和期限的一列：不知道的不說。/ A row whose accounts and end weren't read: what isn't known isn't told.
        let little = json!({ "username": "alice", "permission_type": "view", "expires_at": null, "allowed_target_usernames": null, "via_group": null });
        assert!(untold(&little, &Access::of(&little).unwrap()).is_empty());
    }
}
