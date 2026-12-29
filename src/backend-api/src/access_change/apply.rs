//! 把改動套到 [`World`] 上：照著改，收掉到期的、把群組給的對齊，再把登入帳號交還擁有者。
//! Applying a change to a [`World`]: make it, settle what it (and time) brings along, hand login accounts back to the owner.

use std::collections::BTreeSet;

use super::world::{Decision, Raise, Row, Share, Tunnel, World};
use crate::permissions::Permission;

/// 會改到「誰能用哪條通道」的每一種動作。新增一種就要在這裡加：規矩、紀錄和寫入都從這裡認得它。
/// Every kind of action that changes who may use which tunnel. A new one goes here: the rules, the log and the write
/// know it from here.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// 分享給一個人；已經經由群組拿到的，換成自己的設定。/ Shared with a person; one who has it through a group gets settings of their own.
    Share { tunnel: i64, person: i64, by: i64, level: Permission, accounts: BTreeSet<i64>, expires_at: Option<String> },
    /// 只改有給的；`expires_at` 的 `Some(None)` = 不再有期限。/ Changes only what is given; `Some(None)` = no end any more.
    Edit { tunnel: i64, person: i64, level: Option<Permission>, accounts: Option<BTreeSet<i64>>, expires_at: Option<Option<String>> },
    /// 取消，或自己離開。/ Taken away, or left.
    End { tunnel: i64, person: i64 },
    /// 核可一個存取申請。/ An access request approved.
    Grant { request: i64, tunnel: i64, person: i64, by: i64, level: Option<Permission>, accounts: BTreeSet<i64>, until: String },
    GroupShare { tunnel: i64, group: i64, by: i64, level: Permission, accounts: BTreeSet<i64>, expires_at: Option<String> },
    EditGroupShare { share: i64, level: Option<Permission>, accounts: Option<BTreeSet<i64>>, expires_at: Option<Option<String>> },
    EndGroupShare { share: i64 },
    Members { group: i64, edit: MemberEdit },
    DeleteGroup { group: i64 },
    RenameAccount { tunnel: i64, account: i64, name: String },
    DeleteAccount { tunnel: i64, account: i64 },
    /// 停用或啟用一個帳號：他建的個人群組跟著暫停或恢復。/ An account switched off or on: the personal groups they made pause or resume.
    Active { person: i64, on: bool },
}

impl Change {
    /// 動到的群組。/ The group it is about.
    pub(super) fn group(&self, before: &World) -> Option<i64> {
        match self {
            Change::GroupShare { group, .. } | Change::Members { group, .. } | Change::DeleteGroup { group } => Some(*group),
            Change::EditGroupShare { share, .. } | Change::EndGroupShare { share } => before.shares.get(share).map(|s| s.group),
            _ => None,
        }
    }

    /// 把這個人放進群組（true）或拿出來（false）；沒動到就是 None。/ Whether it put them in the group (true) or took them out (false); None = neither.
    pub(super) fn moved(&self, before: &World, after: &World, person: i64) -> Option<bool> {
        let Change::Members { group, .. } = self else { return None };
        let has = |w: &World| w.groups.get(group).is_some_and(|g| g.members.contains(&person));
        let (was, is) = (has(before), has(after));
        (was != is).then_some(is)
    }

    /// 動到的就是這個人。/ Whether it is about this very person.
    pub(super) fn about(&self, before: &World, after: &World, person: i64) -> bool {
        match self {
            Change::Share { person: p, .. } | Change::Edit { person: p, .. } | Change::End { person: p, .. } | Change::Grant { person: p, .. } | Change::Active { person: p, .. } => *p == person,
            _ => self.moved(before, after, person).is_some(),
        }
    }

    /// 請求裡寫好的期限。/ The end written in the request.
    fn end_said(&self) -> Option<&String> {
        match self {
            Change::Share { expires_at, .. } | Change::GroupShare { expires_at, .. } => expires_at.as_ref(),
            Change::Edit { expires_at, .. } | Change::EditGroupShare { expires_at, .. } => expires_at.as_ref()?.as_ref(),
            _ => None,
        }
    }

    /// 從動手那一刻算起的期限（核可申請）；別的期限都是請求寫好的。/ An end counted from the moment it is made (approving a request); any other end is written in the request.
    pub(super) fn ends_from_now(&self) -> Option<&str> {
        match self {
            Change::Grant { until, .. } => Some(until),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MemberEdit {
    Exactly(BTreeSet<i64>),
    /// 先拿掉再加進來，所以兩邊都有的人會在裡面。/ Taken out first, then added: someone named in both ends up in.
    Delta { add: BTreeSet<i64>, remove: BTreeSet<i64> },
}

/// 這個改動套不上去：要改的東西不在，或已經有了。/ The change does not fit: what it is about isn't there, or already is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    NoTunnel,
    NoPerson,
    /// 對象是通道的擁有者。/ The person is the tunnel's owner.
    Owner,
    NoShare,
    AlreadyShared,
    /// 他是經由群組拿到的，沒有自己的可以改。/ They have it through a group; there is nothing of their own to change.
    ViaGroup,
    NoGroup,
    NoGroupShare,
    GroupAlreadyShared,
    NoAccount,
    /// 說的期限已經過了：輪到的時候才知道，請求送來的時候可能還沒。/ The end that was said has passed by now: only known in its turn, it may still have been ahead when the request came.
    Over,
    /// 這條通道上已經有一個同名的登入帳號。/ The tunnel already has a login account of that name.
    NameTaken,
    /// 申請已經有人決定了（寫的時候才看得到）。/ Somebody else decided the request (only seen when writing).
    NotWaiting,
    /// 要停用的是最後一位啟用中的管理員（寫的時候才看得到）。/ The one to be switched off is the last administrator whose account is on (only seen when writing).
    LastAdministrator,
}

/// 還沒寫進資料庫的群組分享從這裡編號：排在每一筆舊的後面，寫進去之後也是（給得一樣多時，算最早的那一筆給的）。
/// Group shares not in the database yet are numbered from here: after every older one, as they will be once written (of
/// two that give as much, the earlier one is the one that gives it).
pub const NEW_SHARE: i64 = 1 << 62;

impl World {
    /// 套上改動之後的樣子。什麼都不改（空的）= 只收掉到期的。/ How things stand after the changes. None at all = only what has run out ends.
    pub fn apply(&self, changes: &[Change]) -> Result<World, Unfit> {
        let mut after = self.clone();
        for change in changes {
            after.make(change)?;
        }
        let mut after = after.settled();
        after.hand_accounts_back(self);
        Ok(after)
    }

    fn make(&mut self, change: &Change) -> Result<(), Unfit> {
        if change.end_said().is_some_and(|end| *end <= self.now) {
            return Err(Unfit::Over);
        }
        match change {
            Change::Share { tunnel, person, by, level, accounts, expires_at } => {
                let t = self.tunnels.get(tunnel).ok_or(Unfit::NoTunnel)?;
                if t.owner == *person {
                    return Err(Unfit::Owner);
                }
                if !self.people.contains_key(person) {
                    return Err(Unfit::NoPerson);
                }
                let had = self.rows.get(&(*tunnel, *person));
                if had.is_some_and(|r| r.group_share.is_none()) {
                    return Err(Unfit::AlreadyShared);
                }
                let accounts = t.its(accounts).into_iter().map(|a| (a, None)).collect();
                let row = Row { id: had.and_then(|r| r.id), shared_by: *by, group_share: None, level: *level, raise: None, accounts, expires_at: expires_at.clone() };
                self.rows.insert((*tunnel, *person), row);
            }
            Change::Edit { tunnel, person, level, accounts, expires_at } => {
                let accounts = accounts.as_ref().map(|a| self.tunnels.get(tunnel).map(|t| t.its(a)).unwrap_or_default());
                let row = self.own_row(*tunnel, *person)?;
                if let Some(level) = level {
                    row.level = *level;
                    row.raise = None;
                }
                if let Some(accounts) = accounts {
                    // 留下的暫時帳號保留期限：改清單不會讓它變成一直給。/ A temporary account that stays keeps its end.
                    row.accounts = accounts.into_iter().map(|a| (a, row.accounts.get(&a).cloned().flatten())).collect();
                }
                if let Some(end) = expires_at {
                    row.expires_at = end.clone();
                }
            }
            Change::End { tunnel, person } => {
                let now = self.now.clone();
                self.own_row(*tunnel, *person)?.expires_at = Some(now);
            }
            Change::Grant { request, tunnel, person, by, level, accounts, until } => {
                let accounts = self.tunnels.get(tunnel).map(|t| t.its(accounts)).unwrap_or_default();
                let row = self.rows.get_mut(&(*tunnel, *person)).ok_or(Unfit::NoShare)?;
                row.grant(*level, accounts, until);
                self.decided.insert(*request, Decision { by: *by, ends_at: until.clone() });
            }
            Change::GroupShare { tunnel, group, by, level, accounts, expires_at } => {
                let t = self.tunnels.get(tunnel).ok_or(Unfit::NoTunnel)?;
                if !self.groups.contains_key(group) {
                    return Err(Unfit::NoGroup);
                }
                if self.shares.values().any(|s| (s.tunnel, s.group) == (*tunnel, *group)) {
                    return Err(Unfit::GroupAlreadyShared);
                }
                let share = Share { tunnel: *tunnel, group: *group, shared_by: *by, level: *level, accounts: t.its(accounts), expires_at: expires_at.clone() };
                let id = self.shares.keys().last().map_or(NEW_SHARE, |last| last.saturating_add(1).max(NEW_SHARE));
                self.shares.insert(id, share);
            }
            Change::EditGroupShare { share, level, accounts, expires_at } => {
                let share = self.shares.get_mut(share).ok_or(Unfit::NoGroupShare)?;
                if let Some(level) = level {
                    share.level = *level;
                }
                if let Some(accounts) = accounts {
                    share.accounts = self.tunnels.get(&share.tunnel).map(|t| t.its(accounts)).unwrap_or_default();
                }
                if let Some(end) = expires_at {
                    share.expires_at = end.clone();
                }
            }
            Change::EndGroupShare { share } => {
                self.shares.remove(share).ok_or(Unfit::NoGroupShare)?;
            }
            Change::Members { group, edit } => {
                let members = &mut self.groups.get_mut(group).ok_or(Unfit::NoGroup)?.members;
                match edit {
                    MemberEdit::Exactly(all) => members.clone_from(all),
                    MemberEdit::Delta { add, remove } => {
                        members.retain(|m| !remove.contains(m));
                        members.extend(add);
                    }
                }
            }
            Change::DeleteGroup { group } => {
                self.groups.remove(group).ok_or(Unfit::NoGroup)?;
                self.shares.retain(|_, s| s.group != *group);
            }
            Change::RenameAccount { tunnel, account, name } => {
                let t = self.tunnels.get_mut(tunnel).ok_or(Unfit::NoTunnel)?;
                let taken = t.accounts.iter().any(|(id, a)| id != account && a.name == *name);
                let account = t.accounts.get_mut(account).ok_or(Unfit::NoAccount)?;
                if taken {
                    return Err(Unfit::NameTaken);
                }
                account.name.clone_from(name);
            }
            Change::DeleteAccount { tunnel, account } => {
                self.drop_account(*tunnel, *account, None)?;
            }
            Change::Active { person, on } => self.people.get_mut(person).ok_or(Unfit::NoPerson)?.active = *on,
        }
        Ok(())
    }

    fn own_row(&mut self, tunnel: i64, person: i64) -> Result<&mut Row, Unfit> {
        let row = self.rows.get_mut(&(tunnel, person)).ok_or(Unfit::NoShare)?;
        if row.group_share.is_some() {
            return Err(Unfit::ViaGroup);
        }
        Ok(row)
    }

    /// 拿掉一個登入帳號；`instead` = 名單上改寫成哪一個。/ Drops a login account; `instead` = the one the lists name from then on.
    fn drop_account(&mut self, tunnel: i64, account: i64, instead: Option<i64>) -> Result<(), Unfit> {
        let t = self.tunnels.get_mut(&tunnel).ok_or(Unfit::NoTunnel)?;
        t.accounts.remove(&account).ok_or(Unfit::NoAccount)?;
        if t.default_account == Some(account) {
            t.default_account = instead;
        }
        for (_, row) in self.rows.range_mut((tunnel, i64::MIN)..=(tunnel, i64::MAX)) {
            if let (Some(until), Some(instead)) = (row.accounts.remove(&account), instead) {
                row.allow(instead, until);
            }
        }
        for share in self.shares.values_mut().filter(|s| s.tunnel == tunnel) {
            if share.accounts.remove(&account) {
                share.accounts.extend(instead);
            }
        }
        Ok(())
    }

    /// 登記登入帳號的人不能用這條通道了，或不能再改它了：他登記的交給擁有者。擁有者已經有同名的，就改用擁有者那一個，
    /// 別人名單上寫的跟著改，不會因此少掉。
    /// Whoever registered login accounts lost the tunnel, or may no longer change it: theirs go to the owner. Where the
    /// owner has one of the same name, that one is used instead and other people's lists follow, so nobody loses it.
    fn hand_accounts_back(&mut self, before: &World) {
        let mut back: Vec<(i64, i64)> = Vec::new();
        for (id, t) in &self.tunnels {
            for (account, a) in t.accounts.iter().filter(|(_, a)| a.owner != t.owner) {
                let level = |w: &World| w.rows.get(&(*id, a.owner)).map(Row::level_now);
                let (was, is) = (level(before), level(self));
                if (was.is_some() && is.is_none()) || (was >= Some(Permission::Edit) && is < Some(Permission::Edit)) {
                    back.push((*id, *account));
                }
            }
        }
        for (tunnel, account) in back {
            // 一個一個來：前一個剛交還的，可能就是這一個的同名帳號。/ One by one: the one just handed back may be this one's namesake.
            let Some(t) = self.tunnels.get_mut(&tunnel) else { continue };
            let Some(name) = t.accounts.get(&account).map(|a| a.name.clone()) else { continue };
            let owner = t.owner;
            let twin = t.accounts.iter().find(|(_, a)| a.owner == owner && a.name == name).map(|(twin, _)| *twin);
            if twin.is_some() {
                // 帳號是剛從這條通道上讀到的，一定在。/ The account was just read from this tunnel, so it is there.
                let _ = self.drop_account(tunnel, account, twin);
            } else {
                t.accounts.entry(account).and_modify(|a| a.owner = owner);
            }
        }
    }
}

impl Tunnel {
    /// 只留這條通道自己的登入帳號。/ Only the login accounts that are this tunnel's.
    fn its(&self, accounts: &BTreeSet<i64>) -> BTreeSet<i64> {
        accounts.iter().filter(|a| self.accounts.contains_key(a)).copied().collect()
    }
}

impl Row {
    /// 多給一個帳號；已經有的只會變久，不會變短。/ One more account; one already there only gets longer, never shorter.
    fn allow(&mut self, account: i64, until: Option<String>) {
        let had = self.accounts.get(&account).cloned();
        self.accounts.insert(account, had.map_or(until.clone(), |had| Some(had?.max(until?))));
    }

    fn grant(&mut self, level: Option<Permission>, accounts: BTreeSet<i64>, until: &str) {
        for account in accounts {
            self.allow(account, Some(until.to_string()));
        }
        // 一次只記得住一個提高：更高的換掉原本的，一樣高的取較晚的期限，已經一直有的不用記。
        // Only one raise can be remembered: a higher one replaces it, one as high keeps the later end, and a level they
        // have for good needs none.
        let Some(level) = level.filter(|l| *l > self.level) else { return };
        let had = self.raise.take();
        self.raise = Some(match had {
            Some(r) if r.level > level => r,
            Some(r) if r.level == level => Raise { level, until: r.until.max(until.to_string()) },
            _ => Raise { level, until: until.to_string() },
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::samples::*;
    use super::super::timeline::{Access, Accounts, Timeline};
    use super::super::world::{Decision, Row, World};
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    fn names(w: &World, row: &Row) -> Vec<String> {
        row.accounts.keys().filter_map(|a| w.tunnels.get(&NAS)?.accounts.get(a)).map(|a| a.name.clone()).collect()
    }
    fn holders(w: &World) -> Vec<i64> {
        w.rows.keys().map(|(_, p)| *p).collect()
    }
    fn end(person: i64) -> Change {
        Change::End { tunnel: NAS, person }
    }
    fn after(w: &World, c: Change) -> World {
        w.apply(&[c]).unwrap()
    }

    #[test]
    fn ending_an_own_share_turns_the_row_into_the_groups_in_place() {
        let mut row = until(raised(own(View, &[]), Admin, EVENING), NEXT_WEEK);
        row.accounts.insert(SU, Some(EVENING.into()));
        let w = nas().with_ops(View, &[PI], &[BOB, DAVE]).with_row(BOB, row).stored();
        let done = after(&w, end(BOB));
        let row = &done.rows[&(NAS, BOB)];
        assert_eq!((row.id, row.group_share, row.level), (w.rows[&(NAS, BOB)].id, Some(OPS_SHARE), View), "the same row, now the group's");
        assert_eq!((names(&done, row), &row.raise, &row.expires_at), (vec!["pi".to_string()], &None, &None), "what was theirs for a while ends with their share");
        // 群組不給的人：列就沒了。/ Nobody's group gives it: the row goes.
        assert_eq!(holders(&after(&nas().with_row(BOB, own(View, &[PI])), end(BOB))), Vec::<i64>::new());
    }

    #[test]
    fn a_share_that_ran_out_settles_like_one_that_was_ended() {
        for (name, w) in samples() {
            for ((_, person), row) in &w.rows {
                if row.group_share.is_some() {
                    continue;
                }
                let mut timed = w.clone();
                timed.rows.get_mut(&(NAS, *person)).unwrap().expires_at = Some(NOW.into());
                assert_eq!(timed.settled().rows, after(&w, end(*person)).rows, "{name}: {person}");
            }
        }
    }

    /// 從 `at` 起的那一段。/ The part of a timeline from `at` on.
    fn from(t: &Timeline, at: &str) -> Timeline {
        Timeline { now: t.at(at).clone(), later: t.later.iter().filter(|(m, _)| m.as_str() > at).cloned().collect() }
    }

    #[test]
    fn time_running_out_changes_nobodys_timeline() {
        for (name, w) in samples() {
            for at in [NOON, EVENING, NEXT_WEEK] {
                let then = World { now: at.into(), ..w.clone() }.settled();
                for person in [BOB, CAROL, DAVE, ERIN] {
                    assert_eq!(then.timeline(NAS, person), from(&w.timeline(NAS, person), at), "{name}: {person} at {at}");
                }
            }
        }
    }

    #[test]
    fn a_settled_worlds_rows_say_what_the_rules_say() {
        for (name, w) in samples() {
            for at in [NOW, NOON, EVENING] {
                let w = World { now: at.into(), ..w.clone() }.settled();
                assert_eq!(w.settled(), w, "{name}: settling twice changes nothing");
                for person in [BOB, CAROL, DAVE, ERIN] {
                    let stored = match w.rows.get(&(NAS, person)) {
                        Some(r) => Access::new(r.raise.as_ref().map_or(r.level, |x| x.level), names(&w, r)),
                        None => Access::none(),
                    };
                    assert_eq!(w.timeline(NAS, person).now, stored, "{name}: {person} at {at}");
                }
            }
        }
    }

    #[test]
    fn two_people_raised_through_each_others_groups_do_not_keep_each_other_in() {
        // carol 與 dave 各把對方放進自己的個人群組，兩個人都暫時提高到「管理」；沒有別的來源。
        // carol and dave each put the other in their own group, both raised to ADMIN for a while, with nothing else.
        let mut w = nas().with_night(View, &[], &[DAVE]).with_group(33, Some(DAVE), "day-shift", &[CAROL]).with_share(43, 33, DAVE, View, &[], None);
        for (person, share) in [(DAVE, NIGHT_SHARE), (CAROL, 43)] {
            let mut row = raised(own(View, &[]), Admin, EVENING);
            row.group_share = Some(share);
            w = w.with_row(person, row);
        }
        assert_eq!(w.active_shares(), BTreeSet::new());
        assert_eq!(holders(&w.settled()), Vec::<i64>::new());
        // 只要其中一個人另外站得住，兩個都算。/ Once one of them stands on their own, both count.
        let w = w.with_ops(Edit, &[], &[CAROL]);
        assert_eq!(w.active_shares(), [OPS_SHARE, NIGHT_SHARE, 43].into());
    }

    #[test]
    fn taking_an_admins_share_pauses_the_groups_they_made_and_bringing_it_back_resumes_them() {
        let w = nas().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE, ERIN]).stored();
        assert_eq!(holders(&w), vec![CAROL, DAVE, ERIN]);
        assert_eq!(holders(&after(&w, end(CAROL))), Vec::<i64>::new());
        let edit = |level| Change::Edit { tunnel: NAS, person: CAROL, level: Some(level), accounts: None, expires_at: None };
        let lower = after(&w, edit(Edit));
        assert_eq!(holders(&lower), vec![CAROL]);
        assert_eq!(holders(&after(&lower, edit(Admin))), vec![CAROL, DAVE, ERIN]);
        let off = after(&w, Change::Active { person: CAROL, on: false });
        assert_eq!(holders(&off), vec![CAROL], "a disabled maker's groups pause; the account's own share stays");
        assert_eq!(holders(&after(&off, Change::Active { person: CAROL, on: true })), vec![CAROL, DAVE, ERIN]);
    }

    #[test]
    fn ending_a_makers_weaker_share_brings_their_group_back_when_ops_gives_admin() {
        let w = nas().with_ops(Admin, &[], &[CAROL]).with_row(CAROL, own(View, &[])).with_night(View, &[PI], &[DAVE]).stored();
        assert_eq!(holders(&w), vec![CAROL], "their own VIEW wins over ops, so night-shift is paused");
        let done = after(&w, end(CAROL));
        assert_eq!((holders(&done), done.timeline(NAS, CAROL).now), (vec![CAROL, DAVE], Access::new(Admin, [])));
    }

    #[test]
    fn people_who_are_not_there_get_nothing_and_a_disabled_member_keeps_their_share() {
        let mut w = nas().with_ops(View, &[PI], &[BOB, DAVE, 999]);
        w.people.get_mut(&DAVE).unwrap().active = false;
        assert_eq!(holders(&w.settled()), vec![BOB, DAVE]);
        assert_eq!(w.apply(&[Change::Share { tunnel: NAS, person: 999, by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: None }]), Err(Unfit::NoPerson));
    }

    #[test]
    fn handing_accounts_back_never_takes_someone_elses() {
        // 舊資料：carol 也登記過一個 `pi`（99），bob 的名單上是那一個。/ Old data: carol registered a `pi` too (99) and bob's list names that one.
        let mut w = nas().with_row(CAROL, own(Edit, &[PI])).with_ops(View, &[99], &[DAVE]).with_row(BOB, own(View, &[99, SU]));
        let t = w.tunnels.get_mut(&NAS).unwrap();
        t.accounts.insert(99, super::super::world::Account { name: "pi".into(), owner: CAROL });
        t.accounts.insert(98, super::super::world::Account { name: "backup".into(), owner: CAROL });
        t.default_account = Some(99);
        let w = w.stored();
        let to = |level| Change::Edit { tunnel: NAS, person: CAROL, level: Some(level), accounts: None, expires_at: None };
        for (what, change) in [("ended", end(CAROL)), ("down to view", to(View))] {
            let done = after(&w, change);
            let t = &done.tunnels[&NAS];
            assert_eq!((t.accounts.contains_key(&99), t.default_account, t.accounts[&98].owner), (false, Some(PI), ROOT), "{what}: the owner has a pi already, and looks after backup now");
            assert_eq!(done.rows[&(NAS, BOB)].accounts.keys().copied().collect::<Vec<_>>(), vec![PI, SU], "{what}");
            assert_eq!(done.shares[&OPS_SHARE].accounts, [PI].into(), "{what}");
            for person in [BOB, DAVE] {
                assert_eq!(done.timeline(NAS, person), w.timeline(NAS, person), "{what}: {person} lost nothing");
            }
        }
        // 有「檢視」的人登記過的（舊資料）：等他整個沒有了才交還。/ Registered by someone who only views (old data): handed back once they lose it all.
        for (level, change, back) in [(Admin, to(Edit), false), (Edit, to(Admin), false), (View, to(View), false), (View, end(CAROL), true), (Admin, to(View), true)] {
            let mut w = w.clone();
            w.rows.get_mut(&(NAS, CAROL)).unwrap().level = level;
            assert_eq!(after(&w, change.clone()).tunnels != w.tunnels, back, "{level:?}: {change:?}");
        }
    }

    #[test]
    fn two_accounts_of_one_name_coming_back_at_once_become_one() {
        // carol（經由 ops）和 dave 各登記過一個 `backup`，擁有者沒有；ops 不再分享，兩個一起交還。
        // carol (through ops) and dave each registered a `backup`, the owner has none; ops stops, and both come back at once.
        let mut w = nas().with_ops(Edit, &[97, 98], &[CAROL, DAVE]).with_row(BOB, own(View, &[98]));
        let t = w.tunnels.get_mut(&NAS).unwrap();
        for (id, owner) in [(97, CAROL), (98, DAVE)] {
            t.accounts.insert(id, super::super::world::Account { name: "backup".into(), owner });
        }
        let w = w.stored();
        let done = after(&w, Change::EndGroupShare { share: OPS_SHARE });
        let backups: Vec<(i64, i64)> = done.tunnels[&NAS].accounts.iter().filter(|(_, a)| a.name == "backup").map(|(id, a)| (*id, a.owner)).collect();
        assert_eq!(backups, vec![(97, ROOT)], "one person can register a name only once on a tunnel");
        assert_eq!(done.timeline(NAS, BOB), w.timeline(NAS, BOB), "bob, whose list named the other one, lost nothing");
    }

    #[test]
    fn what_a_request_gave_a_group_member_stays_until_the_group_gives_as_much() {
        let w = nas().with_ops(View, &[PI], &[BOB]).stored();
        let w = after(&w, Change::Grant { request: 7, tunnel: NAS, person: BOB, by: ROOT, level: Some(Edit), accounts: [SU].into(), until: EVENING.into() });
        let ops = |level, accounts: &[i64]| Change::EditGroupShare { share: OPS_SHARE, level: Some(level), accounts: Some(accounts.iter().copied().collect()), expires_at: None };
        let given = |level, accounts: &[i64]| Row { group_share: Some(OPS_SHARE), ..own(level, accounts) };
        let cases = [
            ("the group gives another account", ops(View, &[DEPLOY]), and_for_a_while(raised(given(View, &[DEPLOY]), Edit, EVENING), SU, EVENING)),
            ("the group gives the same account", ops(View, &[SU]), raised(given(View, &[SU]), Edit, EVENING)),
            ("the group gives the same level", ops(Edit, &[PI]), and_for_a_while(given(Edit, &[PI]), SU, EVENING)),
            ("the group gives more", ops(Admin, &[]), and_for_a_while(given(Admin, &[]), SU, EVENING)),
        ];
        for (what, change, want) in cases {
            assert_eq!(after(&w, change).rows, nas().with_row(BOB, want).rows, "{what}");
        }
    }

    #[test]
    fn an_approval_adds_for_a_while_and_never_takes() {
        let grant = |level, accounts: &[i64], until: &str| Change::Grant { request: 7, tunnel: NAS, person: BOB, by: ALICE, level, accounts: accounts.iter().copied().collect(), until: until.into() };
        let had = and_for_a_while(raised(own(View, &[PI]), Edit, NOON), SU, NOON);
        let cases = [
            ("a permanent account stays permanent", own(View, &[PI]), grant(None, &[PI], EVENING), own(View, &[PI])),
            ("a new one ends", own(View, &[PI]), grant(None, &[SU], EVENING), and_for_a_while(own(View, &[PI]), SU, EVENING)),
            ("a temporary one gets the later end", had.clone(), grant(None, &[SU], EVENING), and_for_a_while(had.clone(), SU, EVENING)),
            ("and never an earlier one", and_for_a_while(own(View, &[]), SU, EVENING), grant(None, &[SU], NOON), and_for_a_while(own(View, &[]), SU, EVENING)),
            ("a higher level for a while", own(View, &[PI]), grant(Some(Edit), &[], EVENING), raised(own(View, &[PI]), Edit, EVENING)),
            ("the level they are raised to: the new end", had.clone(), grant(Some(Edit), &[], EVENING), raised(had.clone(), Edit, EVENING)),
            ("and never an earlier one", raised(own(View, &[]), Edit, EVENING), grant(Some(Edit), &[], NOON), raised(own(View, &[]), Edit, EVENING)),
            ("less than they are raised to", raised(own(View, &[]), Admin, NOON), grant(Some(Edit), &[], EVENING), raised(own(View, &[]), Admin, NOON)),
            ("the level they have for good", own(Edit, &[]), grant(Some(Edit), &[], EVENING), own(Edit, &[])),
            ("a lower level than they have", own(Edit, &[]), grant(Some(View), &[], EVENING), own(Edit, &[])),
            ("another tunnel's account", own(View, &[]), grant(None, &[777], EVENING), own(View, &[])),
        ];
        for (what, before, change, want) in cases {
            let w = nas().with_row(BOB, before);
            let done = after(&w, change);
            assert_eq!(done.rows, nas().with_row(BOB, want).rows, "{what}");
            assert_eq!(done.decided[&7].by, ALICE, "{what}");
        }
        let _: Decision;
    }

    #[test]
    fn editing_an_own_share_changes_what_was_given_and_nothing_else() {
        let had = until(and_for_a_while(raised(own(View, &[PI]), Admin, EVENING), SU, EVENING), NEXT_WEEK);
        let edit = |level, accounts: Option<&[i64]>, expires_at| Change::Edit { tunnel: NAS, person: BOB, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at };
        let cases = [
            ("the level ends a raise", edit(Some(Edit), None, None), until(and_for_a_while(own(Edit, &[PI]), SU, EVENING), NEXT_WEEK)),
            ("a temporary account that stays keeps its end", edit(None, Some(&[SU, DEPLOY]), None), until(and_for_a_while(raised(own(View, &[DEPLOY]), Admin, EVENING), SU, EVENING), NEXT_WEEK)),
            ("no end any more", edit(None, None, Some(None)), and_for_a_while(raised(own(View, &[PI]), Admin, EVENING), SU, EVENING)),
            ("nothing given, nothing changed", edit(None, None, None), had.clone()),
        ];
        for (what, change, want) in cases {
            assert_eq!(after(&nas().with_row(BOB, had.clone()), change).rows, nas().with_row(BOB, want).rows, "{what}");
        }
    }

    /// 說的期限已經過了：不做，不然就是給出去又馬上收回來。/ An end that has passed: it isn't made, or it would be given and taken back at once.
    #[test]
    fn an_end_that_has_passed_is_no_end_to_give() {
        let w = nas().with_ops(View, &[PI], &[DAVE]).with_row(BOB, own(View, &[PI])).with_group(LEADS, None, "leads", &[]).stored();
        let ways: [(&str, fn(Option<String>) -> Change); 4] = [
            ("shared with somebody", |end| Change::Share { tunnel: NAS, person: CAROL, by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: end }),
            ("another end for somebody", |end| Change::Edit { tunnel: NAS, person: BOB, level: None, accounts: None, expires_at: Some(end) }),
            ("shared with a group", |end| Change::GroupShare { tunnel: NAS, group: LEADS, by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: end }),
            ("another end for a group", |end| Change::EditGroupShare { share: OPS_SHARE, level: None, accounts: None, expires_at: Some(end) }),
        ];
        for (what, change) in ways {
            for (end, over) in [(None, false), (Some("2026-12-24 09:59:59.999999"), true), (Some(NOW), true), (Some(NOON), false)] {
                assert_eq!(w.apply(&[change(end.map(Into::into))]).err(), over.then_some(Unfit::Over), "{what}: {end:?}");
            }
        }
    }

    #[test]
    fn a_share_of_their_own_replaces_what_the_group_gave() {
        let w = nas().with_ops(Edit, &[PI], &[BOB, DAVE]).stored();
        let done = after(&w, Change::Share { tunnel: NAS, person: BOB, by: ALICE, level: View, accounts: [SU, 777].into(), expires_at: Some(NEXT_WEEK.into()) });
        let row = &done.rows[&(NAS, BOB)];
        assert_eq!((row.id, row.group_share, row.shared_by, row.level, names(&done, row)), (w.rows[&(NAS, BOB)].id, None, ALICE, View, vec!["root".to_string()]));
        assert_eq!(done.timeline(NAS, BOB).later, vec![(NEXT_WEEK.to_string(), Access::new(Edit, ["pi".to_string()]))], "and the group's comes back after that");
        assert_eq!(done.rows[&(NAS, DAVE)], w.rows[&(NAS, DAVE)]);
    }

    #[test]
    fn a_new_group_share_does_not_take_over_from_an_older_one_that_gives_the_same() {
        let w = nas().with_ops(View, &[PI], &[BOB]).with_group(34, None, "night", &[BOB]).stored();
        let done = after(&w, Change::GroupShare { tunnel: NAS, group: 34, by: ROOT, level: View, accounts: [SU].into(), expires_at: None });
        let row = &done.rows[&(NAS, BOB)];
        assert_eq!((row.group_share, names(&done, row)), (Some(OPS_SHARE), vec!["pi".to_string(), "root".to_string()]));
        // 給得比較多才換人。/ It takes over only when it gives more.
        let new = *done.shares.keys().last().unwrap();
        let done = after(&done, Change::EditGroupShare { share: new, level: Some(Edit), accounts: None, expires_at: None });
        assert_eq!((done.rows[&(NAS, BOB)].group_share, done.rows[&(NAS, BOB)].level), (Some(new), Edit));
    }

    #[test]
    fn groups_and_accounts_change_everyone_they_reach() {
        let w = nas().with_ops(View, &[PI, SU], &[BOB, DAVE]).with_row(ERIN, own(View, &[SU])).stored();
        let members = |edit| Change::Members { group: OPS, edit };
        assert_eq!(holders(&after(&w, members(MemberEdit::Delta { add: [CAROL].into(), remove: [BOB].into() }))), vec![CAROL, DAVE, ERIN]);
        assert_eq!(holders(&after(&w, members(MemberEdit::Delta { add: [BOB].into(), remove: [BOB, DAVE].into() }))), vec![BOB, ERIN], "taken out and added in one request: in");
        assert_eq!(holders(&after(&w, members(MemberEdit::Exactly([CAROL].into())))), vec![CAROL, ERIN]);
        assert_eq!(holders(&after(&w, Change::DeleteGroup { group: OPS })), vec![ERIN]);
        assert_eq!(holders(&after(&w, Change::EndGroupShare { share: OPS_SHARE })), vec![ERIN]);
        let renamed = after(&w, Change::RenameAccount { tunnel: NAS, account: SU, name: "admin".into() });
        assert_eq!(renamed.timeline(NAS, ERIN).now.accounts, Accounts::Named(["admin".to_string()].into()));
        assert!(renamed.timeline(NAS, ERIN).more_than(&w.timeline(NAS, ERIN)), "a name they could not use before");
        let gone = after(&w, Change::DeleteAccount { tunnel: NAS, account: SU });
        assert_eq!((names(&gone, &gone.rows[&(NAS, ERIN)]), names(&gone, &gone.rows[&(NAS, DAVE)])), (vec![], vec!["pi".to_string()]));
        assert_eq!(gone.shares[&OPS_SHARE].accounts, [PI].into());
    }

    #[test]
    fn a_change_that_does_not_fit_says_why() {
        let w = nas().with_ops(View, &[PI], &[DAVE]).with_row(BOB, own(View, &[])).stored();
        let share = |person| Change::Share { tunnel: NAS, person, by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: None };
        let edit = |person| Change::Edit { tunnel: NAS, person, level: Some(Edit), accounts: None, expires_at: None };
        let group = |group| Change::GroupShare { tunnel: NAS, group, by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: None };
        let cases = [
            (share(BOB), Unfit::AlreadyShared),
            (share(ROOT), Unfit::Owner),
            (share(999), Unfit::NoPerson),
            (Change::Share { tunnel: 11, person: CAROL, by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: None }, Unfit::NoTunnel),
            (edit(CAROL), Unfit::NoShare),
            (edit(DAVE), Unfit::ViaGroup),
            (end(CAROL), Unfit::NoShare),
            (end(DAVE), Unfit::ViaGroup),
            (Change::Grant { request: 1, tunnel: NAS, person: CAROL, by: ROOT, level: None, accounts: BTreeSet::new(), until: NOON.into() }, Unfit::NoShare),
            (group(OPS), Unfit::GroupAlreadyShared),
            (group(77), Unfit::NoGroup),
            (Change::EndGroupShare { share: 77 }, Unfit::NoGroupShare),
            (Change::EditGroupShare { share: 77, level: None, accounts: None, expires_at: None }, Unfit::NoGroupShare),
            (Change::Members { group: 77, edit: MemberEdit::Exactly(BTreeSet::new()) }, Unfit::NoGroup),
            (Change::DeleteGroup { group: 77 }, Unfit::NoGroup),
            (Change::RenameAccount { tunnel: NAS, account: 77, name: "x".into() }, Unfit::NoAccount),
            (Change::RenameAccount { tunnel: NAS, account: PI, name: "root".into() }, Unfit::NameTaken),
            (Change::DeleteAccount { tunnel: NAS, account: 77 }, Unfit::NoAccount),
            (Change::Active { person: 999, on: true }, Unfit::NoPerson),
        ];
        for (change, why) in cases {
            assert_eq!(w.apply(std::slice::from_ref(&change)).err(), Some(why), "{change:?}");
        }
    }

    #[test]
    fn who_manages_a_tunnel() {
        let w = nas().with_ops(Admin, &[], &[DAVE]).with_row(BOB, own(Edit, &[PI])).with_row(CAROL, raised(own(View, &[]), Admin, NOON)).stored();
        let manages = |w: &World| [ROOT, BOB, CAROL, DAVE, ERIN].map(|p| w.manages(NAS, p));
        assert_eq!(manages(&w), [true, false, true, true, false]);
        assert_eq!(manages(&World { now: NOON.into(), ..w }), [true, false, false, true, false], "a raise that ended no longer counts");
    }
}
