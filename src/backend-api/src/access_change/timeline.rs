//! 一個人在一條通道上，從現在起的每一刻有什麼：權限，加上能用哪些登入帳號。
//! 比「之後有沒有變多」一定要看每一刻：暫時的「管理」換成一直有的「編輯」，現在看是變少，期限一過就是變多。
//!
//! What someone holds on a tunnel at every moment from now on: a level, and the accounts they may log in as.
//! "Do they end up with more" has to look at every moment: a temporary ADMIN replaced by a lasting EDIT is less now
//! and more once the temporary one would have ended.

use std::collections::BTreeSet;

use crate::permissions::Permission;

/// 能用哪些登入帳號。比的是名稱，不是編號：把 `pi` 改名成 `root`，拿著它的人就是多了 `root`。
/// Which accounts someone may log in as. Names, not ids: renaming `pi` to `root` gives `root` to whoever holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accounts {
    /// 每一個，包含之後才登記的（「管理」）。/ Every one, those registered later included (ADMIN).
    Every,
    Named(BTreeSet<String>),
}

impl Accounts {
    fn more_than(&self, before: &Self) -> bool {
        match (self, before) {
            (_, Accounts::Every) => false,
            (Accounts::Every, Accounts::Named(_)) => true,
            (Accounts::Named(now), Accounts::Named(was)) => !now.is_subset(was),
        }
    }

    fn both(&self, other: &Self) -> Self {
        match (self, other) {
            (Accounts::Every, all) | (all, Accounts::Every) => all.clone(),
            (Accounts::Named(a), Accounts::Named(b)) => Accounts::Named(a.intersection(b).cloned().collect()),
        }
    }

    fn but(&self, other: &Self) -> Self {
        match (self, other) {
            (_, Accounts::Every) => Accounts::Named(BTreeSet::new()),
            // 少了幾個有名字的，還是「每一個」：之後才登記的也算。/ Without a few by name it is still every one: those registered later count too.
            (Accounts::Every, Accounts::Named(_)) => Accounts::Every,
            (Accounts::Named(a), Accounts::Named(b)) => Accounts::Named(a.difference(b).cloned().collect()),
        }
    }
}

/// 某一刻的存取。/ What someone holds at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    /// None = 看不到這條通道。/ None = the tunnel is out of their sight.
    pub level: Option<Permission>,
    pub accounts: Accounts,
}

impl Access {
    pub fn none() -> Self {
        Self { level: None, accounts: Accounts::Named(BTreeSet::new()) }
    }

    /// 「管理」一律是每一個帳號，不管名單上寫什麼。/ ADMIN is every account, whatever the list says.
    pub fn new(level: Permission, names: impl IntoIterator<Item = String>) -> Self {
        let accounts = if level == Permission::Admin { Accounts::Every } else { Accounts::Named(names.into_iter().collect()) };
        Self { level: Some(level), accounts }
    }

    pub fn is_none(&self) -> bool {
        self.level.is_none()
    }

    /// 權限比 `before` 高，或多一個帳號。/ A higher level than `before`, or one more account.
    pub fn more_than(&self, before: &Self) -> bool {
        self.level > before.level || self.accounts.more_than(&before.accounts)
    }

    /// 兩邊都有的。/ What both of them have.
    pub fn both(&self, other: &Self) -> Self {
        Self { level: self.level.min(other.level), accounts: self.accounts.both(&other.accounts) }
    }

    /// `other` 沒有的那些：比它高的權限，和它沒有的帳號。/ What `other` doesn't have of it: a level above its own, and the accounts it lacks.
    pub fn but(&self, other: &Self) -> Self {
        Self { level: self.level.filter(|level| Some(*level) > other.level), accounts: self.accounts.but(&other.accounts) }
    }
}

/// 從現在起的每一段：現在的，和之後每次改變的時刻與那時起的存取。相鄰兩段一定不同，依時間排好。
/// From now on: what holds now, then each moment it changes and what holds from there. Neighbours differ; in time order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline {
    pub now: Access,
    pub later: Vec<(String, Access)>,
}

impl Timeline {
    /// 從頭到尾什麼都沒有。/ Nothing, now or later.
    pub fn nothing() -> Self {
        Self { now: Access::none(), later: Vec::new() }
    }

    /// `ends` = 可能改變的時刻（已經過去的略過）；時間是資料庫的文字格式，直接比大小。
    /// `ends` = the moments it may change (past ones are skipped); times are the database's text, compared as such.
    pub fn build(now: &str, ends: &BTreeSet<String>, at: impl Fn(&str) -> Access) -> Self {
        let first = at(now);
        let mut later: Vec<(String, Access)> = Vec::new();
        for end in ends.iter().filter(|e| e.as_str() > now) {
            let then = at(end);
            if later.last().map_or(&first, |(_, a)| a) != &then {
                later.push((end.clone(), then));
            }
        }
        Self { now: first, later }
    }

    /// `moment` 那一刻的（比第一段早就當成現在）。/ What holds at `moment` (before the first change = now).
    pub fn at(&self, moment: &str) -> &Access {
        self.later.iter().rev().find(|(from, _)| from.as_str() <= moment).map_or(&self.now, |(_, a)| a)
    }

    /// `moment` 那一刻的樣子是從什麼時候起的；None = 現在就是這樣。/ Since when things are as they are at `moment`; None = they are so now.
    pub fn since(&self, moment: &str) -> Option<&str> {
        self.later.iter().rev().map(|(from, _)| from.as_str()).find(|from| *from <= moment)
    }

    /// 往後有任何一刻比 `before` 多。別的時候變少不能抵銷。
    /// More than `before` at any moment from now on. Being less at another moment does not make up for it.
    pub fn more_than(&self, before: &Self) -> bool {
        self.more_from(before, "").is_some()
    }

    /// 第一個比 `before` 多的時刻（現在就是的話回 `now`）；None = 從來不會。
    /// The first moment there is more than `before` (`now` when that is right away); None = never.
    pub fn more_from<'a>(&'a self, before: &'a Self, now: &'a str) -> Option<&'a str> {
        self.first(before, now, Access::more_than)
    }

    /// 比 `before` 多出來的到什麼時候為止；None = 沒有多，或一直都多。/ Until when there is more than `before`; None = never more, or for good.
    pub fn more_until<'a>(&'a self, before: &'a Self) -> Option<&'a str> {
        let mut end = None;
        for moment in self.moments(before, "").into_iter().rev() {
            if self.at(moment).more_than(before.at(moment)) {
                return end;
            }
            end = Some(moment);
        }
        None
    }

    /// 第一個跟 `before` 不一樣的時刻；None = 從頭到尾都一樣。/ The first moment it is not what `before` is; None = never.
    pub fn differs_from<'a>(&'a self, before: &'a Self, now: &'a str) -> Option<&'a str> {
        self.first(before, now, Access::ne)
    }

    fn first<'a>(&'a self, before: &'a Self, now: &'a str, holds: impl Fn(&Access, &Access) -> bool) -> Option<&'a str> {
        self.moments(before, now).into_iter().find(|m| holds(self.at(m), before.at(m)))
    }

    fn moments<'a>(&'a self, before: &'a Self, now: &'a str) -> BTreeSet<&'a str> {
        Self::moments_of([self, before], now)
    }

    /// 現在，和這幾條裡任何一條之後會改變的每一刻。/ Now, and every later moment any of these changes.
    pub fn moments_of<'a, const N: usize>(all: [&'a Self; N], now: &'a str) -> BTreeSet<&'a str> {
        all.into_iter().flat_map(|line| &line.later).map(|(at, _)| at.as_str()).chain([now]).collect()
    }

    /// `moment` 之後，第一次自己會變的時刻；None = 不會再變。/ The first change that comes by itself after `moment`; None = there is none.
    pub fn next_after(&self, moment: &str) -> Option<&str> {
        self.later.iter().map(|(at, _)| at.as_str()).find(|at| *at > moment)
    }

    /// 這些（權限和登入帳號）到什麼時候為止全都還有；None = 一直都有。/ Until when all of this (a level and login accounts) is held; None = for good.
    pub fn held_until(&self, level: Option<Permission>, accounts: impl IntoIterator<Item = String>) -> Option<&str> {
        let all = Access { level, accounts: Accounts::Named(accounts.into_iter().collect()) };
        self.later.iter().find(|(_, has)| all.more_than(has)).map(|(at, _)| at.as_str())
    }

    /// 第一個有東西的時刻；None = 從頭到尾什麼都沒有。/ The first moment there is anything at all; None = never.
    pub fn held_from<'a>(&'a self, now: &'a str) -> Option<&'a str> {
        [now].into_iter().chain(self.later.iter().map(|(at, _)| at.as_str())).find(|m| !self.at(m).is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(level: Permission, names: &[&str]) -> Access {
        Access::new(level, names.iter().map(|n| n.to_string()))
    }
    fn v(names: &[&str]) -> Access {
        some(Permission::View, names)
    }
    fn e(names: &[&str]) -> Access {
        some(Permission::Edit, names)
    }
    fn admin() -> Access {
        some(Permission::Admin, &[])
    }
    fn tl(now: Access, later: &[(&str, Access)]) -> Timeline {
        Timeline { now, later: later.iter().map(|(at, a)| (at.to_string(), a.clone())).collect() }
    }

    #[test]
    fn more_is_a_higher_level_or_one_more_account_at_any_later_moment() {
        let none = Access::none;
        let cases = [
            ("the same", tl(v(&["pi"]), &[]), tl(v(&["pi"]), &[]), false),
            ("a higher level", tl(v(&["pi"]), &[]), tl(e(&["pi"]), &[]), true),
            ("one more account", tl(v(&["pi"]), &[]), tl(v(&["pi", "root"]), &[]), true),
            ("another account instead", tl(v(&["pi"]), &[]), tl(v(&["root"]), &[]), true),
            ("fewer accounts", tl(v(&["pi", "root"]), &[]), tl(v(&["pi"]), &[]), false),
            ("a lower level, the same accounts", tl(e(&["pi"]), &[]), tl(v(&["pi"]), &[]), false),
            ("every account beats any list", tl(e(&["pi", "root"]), &[]), tl(admin(), &[]), true),
            ("from every account to a list", tl(admin(), &[]), tl(e(&["pi"]), &[]), false),
            ("nothing to something, without a single account", tl(none(), &[]), tl(v(&[]), &[]), true),
            ("something to nothing", tl(v(&["pi"]), &[]), tl(none(), &[]), false),
            // 暫時的「管理」到 18:40 再回「檢視」→ 一直有的「編輯」：18:40 之後變多了。
            // A temporary ADMIN until 18:40, then VIEW → a lasting EDIT: more after 18:40.
            ("less now, more later", tl(admin(), &[("18:40", v(&["pi"]))]), tl(e(&["pi"]), &[]), true),
            ("a later end", tl(v(&["pi"]), &[("18:40", none())]), tl(v(&["pi"]), &[("20:00", none())]), true),
            ("an earlier end", tl(v(&["pi"]), &[("20:00", none())]), tl(v(&["pi"]), &[("18:40", none())]), false),
            ("no end any more", tl(v(&["pi"]), &[("18:40", none())]), tl(v(&["pi"]), &[]), true),
            // 中間短暫多一個帳號也算。/ One more account for a while in between counts too.
            ("more only in between", tl(v(&["pi"]), &[]), tl(v(&["pi"]), &[("18:40", v(&["pi", "root"])), ("19:00", v(&["pi"]))]), true),
        ];
        for (what, before, after, more) in cases {
            assert_eq!(after.more_than(&before), more, "{what}");
        }
    }

    #[test]
    fn what_was_given_is_held_until_any_of_it_is_gone() {
        let none = Access::none;
        let root_for_now = || tl(e(&["root"]), &[("12:00", v(&["root"])), ("18:00", none())]);
        for (what, has, level, accounts, until) in [
            ("for good", tl(v(&["pi", "root"]), &[]), None, vec!["root"], None),
            ("the whole share ends", tl(v(&["root"]), &[("12:00", none())]), None, vec!["root"], Some("12:00")),
            ("the level goes first", root_for_now(), Some(Permission::Edit), vec!["root"], Some("12:00")),
            ("only the account was asked for", root_for_now(), None, vec!["root"], Some("18:00")),
            ("gone for a while", tl(v(&["root"]), &[("12:00", v(&[])), ("13:00", v(&["root"]))]), None, vec!["root"], Some("12:00")),
            ("one of two", tl(v(&["pi", "root"]), &[("12:00", v(&["pi"]))]), None, vec!["pi", "root"], Some("12:00")),
            ("ADMIN has every account", tl(admin(), &[("18:00", v(&["root"]))]), None, vec!["root"], None),
            ("nothing that is still there", tl(v(&[]), &[("12:00", none())]), None, vec![], None),
        ] {
            assert_eq!(has.held_until(level, accounts.into_iter().map(String::from)), until, "{what}");
        }
    }

    #[test]
    fn the_first_moments_there_is_more_something_else_and_anything() {
        let none = Access::none;
        let was = tl(v(&["pi"]), &[("19:00", none())]);
        // 18:30 多了一個帳號，19:00 之後是什麼都沒有變成有東西：兩次都變多，要的是先到的那個。
        // One more account at 18:30, and something instead of nothing from 19:00 on: more both times; the first is asked for.
        let more = |now, later: &[(&str, Access)]| tl(now, later).more_from(&was, "18:00").map(str::to_string);
        assert_eq!(more(v(&["pi"]), &[("18:30", v(&["pi", "root"]))]).as_deref(), Some("18:30"));
        assert_eq!(more(e(&["pi"]), &[("18:30", v(&["pi", "root"]))]).as_deref(), Some("18:00"), "right away");
        assert_eq!(more(v(&["pi"]), &[]).as_deref(), Some("19:00"), "where the other one ends");
        assert_eq!(more(v(&["pi"]), &[("18:30", none())]), None);
        let differs = |now, later: &[(&str, Access)]| tl(now, later).differs_from(&was, "18:00").map(str::to_string);
        assert_eq!(differs(v(&["pi"]), &[("18:30", none())]).as_deref(), Some("18:30"), "less is different too");
        assert_eq!(differs(e(&["pi"]), &[("19:00", none())]).as_deref(), Some("18:00"));
        assert_eq!(differs(v(&["pi"]), &[]).as_deref(), Some("19:00"), "where the other one ends");
        assert_eq!(differs(v(&["pi"]), &[("19:00", none())]), None);
        let held = |now, later: &[(&str, Access)]| tl(now, later).held_from("18:00").map(str::to_string);
        assert_eq!(held(v(&[]), &[("19:00", none())]).as_deref(), Some("18:00"));
        assert_eq!(held(none(), &[("18:30", v(&[])), ("19:00", none()), ("20:00", admin())]).as_deref(), Some("18:30"));
        assert_eq!(held(none(), &[]), None);
    }

    #[test]
    fn what_is_more_ends_when_there_is_no_more_of_it_for_good() {
        let none = Access::none;
        let cases = [
            ("never more", tl(v(&["pi"]), &[]), tl(v(&[]), &[]), None),
            ("for good", tl(none(), &[]), tl(v(&["pi"]), &[]), None),
            ("until it ends", tl(none(), &[]), tl(v(&["pi"]), &[("20:00", none())]), Some("20:00")),
            ("raised for a while, then as before", tl(v(&["pi"]), &[]), tl(admin(), &[("18:40", v(&["pi"]))]), Some("18:40")),
            ("raised for a while on a share that ends later", tl(v(&["pi"]), &[("20:00", none())]), tl(admin(), &[("18:40", v(&["pi"])), ("20:00", none())]), Some("18:40")),
            ("bit by bit: until the last of it", tl(v(&["pi"]), &[]), tl(e(&["pi", "root"]), &[("18:40", v(&["pi", "root"])), ("20:00", v(&["pi"]))]), Some("20:00")),
            ("a later end", tl(v(&["pi"]), &[("18:40", none())]), tl(v(&["pi"]), &[("20:00", none())]), Some("20:00")),
            ("no end any more", tl(v(&["pi"]), &[("18:40", none())]), tl(v(&["pi"]), &[]), None),
            // 換成少一點、但久一點的：多出來的那一段到新的期限為止。/ Less, but for longer: what is more ends with the new end.
            ("less but longer", tl(e(&["pi"]), &[("18:40", none())]), tl(v(&["pi"]), &[("20:00", none())]), Some("20:00")),
        ];
        for (what, was, will, want) in cases {
            assert_eq!(will.more_until(&was), want, "{what}");
        }
    }

    /// 兩份存取拆成「兩邊都有的」和「只有這邊有的」：合起來剛好是這一份。/ Two accesses taken apart into what both have and what only this one has: together they are this one.
    #[test]
    fn what_both_have_and_what_only_one_has() {
        let none = Access::none;
        // 只多了帳號、權限沒有比較高的，權限那一格是空的 / where only accounts are more and the level is no higher, there is no level in it
        let only = |names: &[&str]| Access { level: None, ..v(names) };
        for (what, one, other, both, but) in [
            ("the same", v(&["pi"]), v(&["pi"]), v(&["pi"]), none()),
            ("nothing", none(), v(&["pi"]), none(), none()),
            ("to nothing", v(&["pi"]), none(), none(), v(&["pi"])),
            ("a higher level", e(&["pi"]), v(&["pi"]), v(&["pi"]), e(&[])),
            ("a lower level", v(&["pi"]), e(&["pi"]), v(&["pi"]), none()),
            ("other accounts", v(&["pi", "root"]), v(&["root", "deploy"]), v(&["root"]), only(&["pi"])),
            ("a higher level, and other accounts", e(&["pi", "root"]), v(&["root", "deploy"]), v(&["root"]), e(&["pi"])),
            ("every account beside some", admin(), v(&["pi"]), v(&["pi"]), admin()),
            ("some beside every account", v(&["pi"]), admin(), v(&["pi"]), none()),
            ("every account beside every account", admin(), admin(), admin(), none()),
        ] {
            assert_eq!((one.both(&other), one.but(&other)), (both, but), "{what}");
        }
    }

    #[test]
    fn the_next_change_comes_after_the_moment_asked_about() {
        let line = tl(v(&["pi"]), &[("18:40", v(&[])), ("20:00", Access::none())]);
        for (moment, want) in [("18:00", Some("18:40")), ("18:40", Some("20:00")), ("19:00", Some("20:00")), ("20:00", None), ("23:00", None)] {
            assert_eq!(line.next_after(moment), want, "{moment}");
        }
        assert_eq!(tl(v(&[]), &[]).next_after("18:00"), None);
    }

    #[test]
    fn admin_means_every_account_whatever_list_it_came_with() {
        assert_eq!(some(Permission::Admin, &["pi"]).accounts, Accounts::Every);
        assert_eq!(admin(), some(Permission::Admin, &["pi", "root"]));
    }

    #[test]
    fn a_timeline_keeps_only_the_moments_something_changes() {
        let ends = ["17:00", "18:00", "18:40", "19:00", "20:00"].map(String::from).into();
        let t = Timeline::build("18:00", &ends, |m| if m < "19:00" { v(&["pi"]) } else { Access::none() });
        assert_eq!(t, tl(v(&["pi"]), &[("19:00", Access::none())]));
        for (moment, want, since) in [("18:00", v(&["pi"]), None), ("18:59", v(&["pi"]), None), ("19:00", Access::none(), Some("19:00")), ("23:00", Access::none(), Some("19:00"))] {
            assert_eq!((t.at(moment), t.since(moment)), (&want, since), "{moment}");
        }
    }
}
