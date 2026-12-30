//! 改存取之前要過的規矩。/ The rules a change of access has to pass.
//!
//! 1. 動手的人帳號還在用，而且現在管得了那條通道。/ The account of whoever does it works, and they manage the tunnel now.
//! 2. 「分享通道」被管理員關掉的人，給不了，收得回：每一筆（自己的分享、給群組的、群組裡的人、核可的申請）只能變少或拿掉。
//!    / With "Share tunnels" turned off by an administrator, somebody can take away and not give: every single grant (a share of
//!    somebody's own, one with a group, who is in a group, an approved request) only gets smaller, or goes.
//! 3. 拿走不會讓人變多：自己離開不行，管理的人要明說「改照群組的」。/ Taking away never gives more: leaving is refused,
//!    and a manager has to say "back to the group".
//! 4. 有人會變多，token 和登入就要有 `tunnels:share`，不管走的是哪一條路由（改帳號的名字也會讓人變多）。
//!    / Someone getting more takes `tunnels:share` from a token or a sign-in, whatever the route (renaming an account can give
//!    more, too).
//! 5. 「要先確認是你」的通道上有人會變多，就要先確認；CLI、token、app 沒辦法確認，所以不做。
//!    / On a tunnel that asks first, someone getting more needs a confirmation; a CLI, a token or an app can't give one, so it
//!    is refused.
//!
//! 群組也算「有人」：答應給它的變多了，之後加入的人就會拿到，所以就算現在裡面沒有人、或暫停中，4 和 5 也算。
//! A group counts as someone: what it is promised goes to whoever joins later, so 4 and 5 hold even while nobody is in the group,
//! or its share is paused.
//!
//! 公司帳號同步、時間到了、主控台不擋：沒有人可以問。啟用帳號也不擋：只是恢復以前給過的。
//! Company directory sync, time and the console are never stopped: there is nobody to ask. Nor is switching an account
//! on: it only brings back what was given before.

use super::actor::{Actor, Via};
use super::apply::Change;
use super::lines::Line;
use super::world::{Row, Tunnel, World};

/// 為什麼不做。/ Why it is not done.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// 先確認是你，再送一次。/ Confirm it's you, then send it again.
    AskFirst { tunnel: i64 },
    /// 這裡沒辦法確認，要到網頁。/ There is no confirming from here; the web can.
    NotFromHere { tunnel: i64 },
    /// 取消之後對方照群組的反而更多：要明說。/ Their group gives more than what is taken away: it has to be said.
    SayBackToGroup(Line),
    /// 自己離開之後照群組的反而更多。/ Leaving would give the person more, through their group.
    LeavingGivesMore(Line),
    NotAManager { tunnel: i64 },
    /// 這個 token 或登入沒有拿到分享的權限。/ This token or sign-in was not given the permission to share.
    MayNotShare { tunnel: i64 },
    /// 輪到的時候，動手的人帳號已經停用。/ By their turn, the account of whoever makes the change was off.
    SwitchedOff,
    /// 管理員把這個人的「分享通道」關掉了，而這個改動會讓哪一筆變多。/ An administrator has turned "Share tunnels" off for them, and something would be given by this.
    SharingOff,
}

/// 依序檢查上面五條；None = 可以做。`may_give` = 「分享通道」有開著。/ Checks the five above in order; None = go ahead. `may_give` = "Share tunnels" is on for them.
pub fn judge(before: &World, after: &World, lines: &[Line], actor: &Actor, changes: &[Change], back_to_group: bool, may_give: bool) -> Option<Refusal> {
    let can_confirm = match actor.via {
        Via::Web => true,
        Via::Cli { .. } | Via::Token { .. } | Via::TunnelToken { .. } | Via::App { .. } => false,
        Via::Directory { .. } | Via::Time | Via::Console => return None,
    };
    let me = actor.id();
    // 照輪到的時候讀的來看：排隊的時候帳號被停用的人，什麼都不能再改；被拿掉「管理」的人，改不了那條通道。
    // Judged by what was read once it was their turn: someone whose account was switched off while they waited changes
    // nothing any more, and someone who lost ADMIN nothing on that tunnel.
    if !me.is_some_and(|me| before.people.get(&me).is_some_and(|p| p.active)) {
        return Some(Refusal::SwitchedOff);
    }
    if let Some(tunnel) = changes.iter().filter_map(|c| managed(before, me, c)).find(|t| !me.is_some_and(|me| before.manages(*t, me))) {
        return Some(Refusal::NotAManager { tunnel });
    }
    if !may_give && something_given(before, after) {
        return Some(Refusal::SharingOff);
    }
    for change in changes {
        let Change::End { tunnel, person } = change else { continue };
        let Some(line) = lines.iter().find(|l| (l.tunnel, l.person) == (*tunnel, *person) && l.more()) else { continue };
        if me == Some(*person) {
            return Some(Refusal::LeavingGivesMore(line.clone()));
        }
        if !back_to_group {
            return Some(Refusal::SayBackToGroup(line.clone()));
        }
    }
    if actor.confirmed || changes.iter().all(|c| matches!(c, Change::Active { .. })) {
        return None;
    }
    if let Some(tunnel) = given_on(before, after, lines).first().copied().filter(|_| !actor.may_share) {
        return Some(Refusal::MayNotShare { tunnel });
    }
    let tunnel = asks_first(before, after, lines)?;
    Some(if can_confirm { Refusal::AskFirst { tunnel } } else { Refusal::NotFromHere { tunnel } })
}

/// 有沒有哪一筆是新的，或在哪一刻比原來多。看的是每一筆本身，不是每個人加起來有多少：現在被別筆蓋著的，那一筆結束就會露出來。
/// 登入帳號改名字不算給：那是通道的設定，不是分享。所以兩邊用同一份名字，擁有者接手的同名帳號也就不算新的。
/// Whether any single grant is new, or more than it was at any moment. It goes by the grant itself, not by what somebody comes to altogether: what another one covers now
/// comes to light when that one ends. Another name for a login account isn't giving, it is a setting of the tunnel: both sides are read with the same names, so an account
/// the owner takes over under its name isn't a new one either.
fn something_given(before: &World, after: &World) -> bool {
    let named = |id: i64| {
        let is = after.tunnels.get(&id)?;
        let was = before.tunnels.get(&id).into_iter().flat_map(|t| &t.accounts);
        Some(Tunnel { accounts: was.chain(&is.accounts).map(|(id, account)| (*id, account.clone())).collect(), ..is.clone() })
    };
    let more = |tunnel: i64, was: Option<&Row>, is: &Row| match was.zip(named(tunnel)) {
        Some((was, tunnel)) => is.by_itself(&after.now, &tunnel).more_than(&was.by_itself(&before.now, &tunnel)),
        None => true,
    };
    let own = |row: &&Row| row.group_share.is_none();
    let shared = after.rows.iter().filter(|(_, is)| own(is)).any(|(key, is)| more(key.0, before.rows.get(key).filter(own), is));
    let with_a_group = after.shares.iter().any(|(id, is)| more(is.tunnel, before.shares.get(id).map(|was| was.row()).as_ref(), &is.row()));
    let into_a_group = after.groups.iter().any(|(id, is)| before.groups.get(id).is_none_or(|was| !is.members.is_subset(&was.members)));
    let approved = after.decided.keys().any(|request| !before.decided.contains_key(request));
    shared || with_a_group || into_a_group || approved
}

/// 哪幾條通道上有人會變多：先是人，再來是答應給群組的。/ The tunnels on which somebody gets more: people first, then what groups are promised.
fn given_on(before: &World, after: &World, lines: &[Line]) -> Vec<i64> {
    let people = lines.iter().filter(|l| l.more()).map(|l| l.tunnel);
    let groups = after.shares.iter().filter(|(id, _)| after.promised(**id).more_than(&before.promised(**id))).map(|(_, s)| s.tunnel);
    people.chain(groups).collect()
}

/// 有人會變多、又要先確認是本人的那一條；None = 沒有，哪裡都做得了。/ The tunnel on which somebody gets more and that asks for a confirmation first; None = there is none, and it can be done from anywhere.
pub(super) fn asks_first(before: &World, after: &World, lines: &[Line]) -> Option<i64> {
    given_on(before, after, lines).into_iter().find(|t| after.tunnels.get(t).is_some_and(|t| t.step_up))
}

/// 要管得了哪條通道才能做；None = 不用（自己離開、停用帳號），或由路由自己看（群組的成員）。
/// The tunnel they have to manage for it; None = none (leaving, switching an account off), or the route checks (a group's
/// members).
fn managed(before: &World, me: Option<i64>, change: &Change) -> Option<i64> {
    match change {
        Change::Share { tunnel, .. } | Change::Edit { tunnel, .. } | Change::Grant { tunnel, .. } | Change::GroupShare { tunnel, .. } => Some(*tunnel),
        Change::RenameAccount { tunnel, .. } | Change::DeleteAccount { tunnel, .. } => Some(*tunnel),
        Change::End { tunnel, person } => (me != Some(*person)).then_some(*tunnel),
        Change::EditGroupShare { share, .. } | Change::EndGroupShare { share } => before.shares.get(share).map(|s| s.tunnel),
        Change::Members { .. } | Change::DeleteGroup { .. } | Change::Active { .. } => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use super::super::actor::{Actor, Via};
    use super::super::apply::{Change, MemberEdit};
    use super::super::lines::lines;
    use super::super::samples::*;
    use super::super::world::World;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    /// 一條要先確認的通道，每一種改動在這裡都有得給、有得拿。alice 和 carol 是「管理」；heidi 也是，但帳號停用了，所以她
    /// 分享給 frank 的群組暫停中。grace 自己的設定比 ops 給的少。
    /// A tunnel that asks first, where every kind of change has something to give and something to take. alice and carol
    /// hold ADMIN; so does heidi, whose account is off, so the group she shared with frank is paused. grace's own share
    /// gives less than ops does.
    pub(crate) fn busy() -> World {
        let mut w = nas()
            .with_row(ALICE, own(Admin, &[]))
            .with_row(BOB, own(View, &[PI]))
            .with_row(CAROL, own(Admin, &[]))
            .with_ops(View, &[PI], &[DAVE, GRACE])
            .with_row(GRACE, own(View, &[]))
            .with_night(View, &[PI], &[ERIN])
            .with_row(HEIDI, own(Admin, &[]))
            .with_group(DAY, Some(HEIDI), "day-shift", &[FRANK])
            .with_share(DAY_SHARE, DAY, HEIDI, View, &[PI], None)
            .with_group(LEADS, None, "leads", &[FRANK]);
        w.people.get_mut(&HEIDI).unwrap().active = false;
        w.tunnels.get_mut(&NAS).unwrap().step_up = true;
        w.stored()
    }

    fn edit(person: i64, level: Option<crate::permissions::Permission>, accounts: Option<&[i64]>, end: Option<Option<&str>>) -> Change {
        Change::Edit { tunnel: NAS, person, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at: end.map(|e| e.map(Into::into)) }
    }
    fn group_edit(level: Option<crate::permissions::Permission>, accounts: Option<&[i64]>, end: Option<Option<&str>>) -> Change {
        Change::EditGroupShare { share: OPS_SHARE, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at: end.map(|e| e.map(Into::into)) }
    }
    fn members(add: &[i64], remove: &[i64]) -> Change {
        Change::Members { group: OPS, edit: MemberEdit::Delta { add: add.iter().copied().collect(), remove: remove.iter().copied().collect() } }
    }

    /// 在 [`busy`] 上，讓人變多的改動。/ Changes that give someone more, on [`busy`].
    pub(crate) fn changes_that_give() -> Vec<(&'static str, Change)> {
        vec![
            ("share", Change::Share { tunnel: NAS, person: FRANK, by: ALICE, level: View, accounts: BTreeSet::new(), expires_at: Some(NOON.into()) }),
            ("a higher level", edit(BOB, Some(Edit), None, None)),
            ("one more account", edit(BOB, None, Some(&[PI, SU]), None)),
            ("another account instead", edit(BOB, None, Some(&[SU]), None)),
            ("back to a group that gives more", Change::End { tunnel: NAS, person: GRACE }),
            ("approve an account", Change::Grant { request: 7, tunnel: NAS, person: BOB, by: ALICE, level: None, accounts: [SU].into(), until: NOON.into() }),
            ("approve a level", Change::Grant { request: 7, tunnel: NAS, person: DAVE, by: ALICE, level: Some(Edit), accounts: BTreeSet::new(), until: NOON.into() }),
            ("share with a group", Change::GroupShare { tunnel: NAS, group: LEADS, by: ALICE, level: View, accounts: BTreeSet::new(), expires_at: None }),
            ("a higher level for a group", group_edit(Some(Edit), None, None)),
            ("one more account for a group", group_edit(None, Some(&[PI, SU]), None)),
            ("add someone to a group", members(&[FRANK], &[])),
            ("swap someone in a group", members(&[FRANK], &[DAVE])),
            ("rename an account people may use", Change::RenameAccount { tunnel: NAS, account: PI, name: "admin".into() }),
            ("switch an account on", Change::Active { person: HEIDI, on: true }),
        ]
    }

    /// 在 [`busy`] 上，只會讓人變少的改動。/ Changes that only take, on [`busy`].
    pub(crate) fn changes_that_take() -> Vec<(&'static str, Change)> {
        vec![
            ("a share of their own with less than the group's", Change::Share { tunnel: NAS, person: DAVE, by: ALICE, level: View, accounts: BTreeSet::new(), expires_at: None }),
            ("a lower level", edit(CAROL, Some(Edit), None, None)),
            ("no accounts", edit(BOB, None, Some(&[]), None)),
            ("an end", edit(BOB, None, None, Some(Some(NOON)))),
            ("unshare", Change::End { tunnel: NAS, person: BOB }),
            ("unshare someone who made a group", Change::End { tunnel: NAS, person: CAROL }),
            ("no accounts for a group", group_edit(None, Some(&[]), None)),
            ("an end for a group", group_edit(None, None, Some(Some(NOON)))),
            ("stop sharing with a group", Change::EndGroupShare { share: OPS_SHARE }),
            ("take someone out of a group", members(&[], &[DAVE])),
            ("delete a group", Change::DeleteGroup { group: OPS }),
            ("delete an account", Change::DeleteAccount { tunnel: NAS, account: PI }),
            ("switch an account off", Change::Active { person: CAROL, on: false }),
        ]
    }

    /// 改動能從哪裡來。新增一種 [`Via`] 就要加在這裡，不然編譯不過。/ Every way in. A new [`Via`] has to be added here to compile.
    pub(crate) fn every_way_in() -> Vec<(&'static str, Actor)> {
        let alice = |via| Actor { via, ..Actor::web(ALICE, "alice") };
        let all = vec![
            ("the web, confirmed", alice(Via::Web).confirmed()),
            ("the web", alice(Via::Web)),
            ("the CLI", alice(Via::Cli { host: "natlee-mbp".into(), sign_in: 41, verified: true })),
            ("an API token", alice(Via::Token { name: "ci".into() })),
            ("an API token that may not share", Actor { may_share: false, ..alice(Via::Token { name: "labels".into() }) }),
            ("a tunnel token", Actor { may_share: false, ..alice(Via::TunnelToken { name: "backup".into() }) }),
            ("an app", alice(Via::App { name: "notes".into(), sign_in: 44 })),
            ("the company directory", Actor::directory("Keycloak")),
            ("time", Actor::time()),
            ("the console", Actor::console()),
        ];
        for (_, actor) in &all {
            match actor.via {
                Via::Web | Via::Cli { .. } | Via::Token { .. } | Via::TunnelToken { .. } | Via::App { .. } | Via::Directory { .. } | Via::Time | Via::Console => {}
            }
        }
        all
    }

    /// 每一種改動；新增一種就要加在這裡，不然編譯不過。/ Every kind of change; a new one has to be added here to compile.
    fn kind(c: &Change) -> usize {
        match c {
            Change::Share { .. } => 0,
            Change::Edit { .. } => 1,
            Change::End { .. } => 2,
            Change::Grant { .. } => 3,
            Change::GroupShare { .. } => 4,
            Change::EditGroupShare { .. } => 5,
            Change::EndGroupShare { .. } => 6,
            Change::Members { .. } => 7,
            Change::DeleteGroup { .. } => 8,
            Change::RenameAccount { .. } => 9,
            Change::DeleteAccount { .. } => 10,
            Change::Active { .. } => 11,
        }
    }

    fn name(r: Refusal) -> &'static str {
        match r {
            Refusal::AskFirst { .. } => "ask first",
            Refusal::NotFromHere { .. } => "not from here",
            Refusal::SayBackToGroup(_) => "say back to the group",
            Refusal::LeavingGivesMore(_) => "leaving gives more",
            Refusal::NotAManager { .. } => "not a manager",
            Refusal::MayNotShare { .. } => "may not share",
            Refusal::SwitchedOff => "switched off",
            Refusal::SharingOff => "sharing off",
        }
    }
    fn judged(w: &World, actor: &Actor, change: &Change, back_to_group: bool) -> Option<&'static str> {
        judged_as(w, actor, change, back_to_group, true)
    }
    /// 「分享通道」被關掉的人（`may_give` = false）也試得到。/ Somebody whose "Share tunnels" is turned off (`may_give` = false) can be tried as well.
    fn judged_as(w: &World, actor: &Actor, change: &Change, back_to_group: bool, may_give: bool) -> Option<&'static str> {
        let changes = std::slice::from_ref(change);
        let after = w.apply(changes).unwrap();
        judge(w, &after, &lines(w, &after), actor, changes, back_to_group, may_give).map(name)
    }

    #[test]
    fn the_lists_say_what_they_claim_and_leave_no_kind_out() {
        let w = busy();
        let more = |c: &Change| lines(&w, &w.apply(std::slice::from_ref(c)).unwrap()).iter().any(|l| l.more());
        for (what, change) in changes_that_give() {
            assert!(more(&change), "{what} gives");
        }
        for (what, change) in changes_that_take() {
            assert!(!more(&change), "{what} only takes");
            assert!(!lines(&w, &w.apply(&[change]).unwrap()).is_empty(), "{what} takes something");
        }
        let kinds: BTreeSet<usize> = changes_that_give().iter().chain(&changes_that_take()).map(|(_, c)| kind(c)).collect();
        assert_eq!(kinds, (0..12).collect());
    }

    /// 要先確認的話，從這裡來的會得到什麼。沒有分享權限的，不管要不要確認都一樣。
    /// What someone coming this way gets when a confirmation is due. Without the permission to share it is the same either way.
    fn unconfirmed(actor: &Actor) -> Option<&'static str> {
        if !actor.may_share {
            return Some("may not share");
        }
        match (&actor.via, actor.confirmed) {
            (Via::Directory { .. } | Via::Time | Via::Console, _) | (_, true) => None,
            (Via::Web, false) => Some("ask first"),
            (Via::Cli { .. } | Via::Token { .. } | Via::TunnelToken { .. } | Via::App { .. }, false) => Some("not from here"),
        }
    }

    #[test]
    fn on_a_tunnel_that_asks_first_nobody_gets_more_unasked() {
        for (what, change) in changes_that_give() {
            for (way, actor) in every_way_in() {
                let want = if matches!(change, Change::Active { .. }) { None } else { unconfirmed(&actor) };
                assert_eq!(judged(&busy(), &actor, &change, true), want, "{what} from {way}");
            }
        }
    }

    #[test]
    fn giving_to_a_group_asks_even_while_nobody_gets_more_by_it() {
        // staff 還沒有人（之後由公司帳號同步放人進來）；day-shift 的建立者帳號停用了，所以它的分享暫停中。
        // Nobody is in staff yet (the company directory fills it later); the maker of day-shift is switched off, so its share is paused.
        const STAFF: i64 = 35;
        const STAFF_SHARE: i64 = 45;
        let w = busy().with_group(STAFF, None, "staff", &[]).with_share(STAFF_SHARE, STAFF, ROOT, View, &[PI], None).with_group(36, None, "nobody", &[]).with_group(37, None, "managers", &[ALICE, CAROL]);
        let with = |group| Change::GroupShare { tunnel: NAS, group, by: ALICE, level: View, accounts: BTreeSet::new(), expires_at: None };
        let gets = |share, level, accounts: Option<&[i64]>, end: Option<Option<&str>>| Change::EditGroupShare { share, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at: end.map(|e| e.map(Into::into)) };
        let cases = [
            ("share with a group nobody is in", with(36), true),
            ("share with a group where everyone has as much", with(37), true),
            ("a higher level for an empty group", gets(STAFF_SHARE, Some(Edit), None, None), true),
            ("one more account for a paused share", gets(DAY_SHARE, None, Some(&[PI, SU]), None), true),
            ("fewer accounts for a paused share", gets(DAY_SHARE, None, Some(&[]), None), false),
            ("an end for an empty group", gets(STAFF_SHARE, None, None, Some(Some(NOON))), false),
            ("stop sharing with an empty group", Change::EndGroupShare { share: STAFF_SHARE }, false),
            ("delete a group whose share is paused", Change::DeleteGroup { group: DAY }, false),
        ];
        for (what, change, asks) in cases {
            let after = w.apply(std::slice::from_ref(&change)).unwrap();
            assert!(!lines(&w, &after).iter().any(|l| l.more()), "{what}: nobody gets more by it now");
            for (way, actor) in every_way_in() {
                assert_eq!(judged(&w, &actor, &change, false), unconfirmed(&actor).filter(|_| asks), "{what} from {way}");
            }
        }
    }

    /// 哪一條通道上會有人變多、又要先確認：誰做的都一樣，連已經確認過的也是；沒有人變多，或那條通道不問的，就沒有。
    /// The tunnel on which somebody would get more and that asks for a confirmation: whoever does it, even confirmed; none where nobody gets more, or where that tunnel doesn't ask.
    #[test]
    fn the_tunnel_that_asks_first_is_one_where_somebody_gets_more() {
        let asks = |w: &World, change: &Change| {
            let after = w.apply(std::slice::from_ref(change)).unwrap();
            asks_first(w, &after, &lines(w, &after))
        };
        let (w, nobody_in_it) = (busy(), busy().with_group(36, None, "nobody", &[]));
        let mut never = busy();
        never.tunnels.get_mut(&NAS).unwrap().step_up = false;
        for (what, change) in changes_that_give() {
            assert_eq!((asks(&w, &change), asks(&never, &change)), (Some(NAS), None), "{what}");
        }
        for (what, change) in changes_that_take() {
            assert_eq!(asks(&w, &change), None, "{what}");
        }
        let promised = Change::GroupShare { tunnel: NAS, group: 36, by: ALICE, level: View, accounts: BTreeSet::new(), expires_at: None };
        assert_eq!(asks(&nobody_in_it, &promised), Some(NAS), "promised to a group nobody is in yet");
    }

    #[test]
    fn taking_away_is_never_refused() {
        for (what, change) in changes_that_take() {
            for (way, actor) in every_way_in() {
                assert_eq!(judged(&busy(), &actor, &change, false), None, "{what} from {way}");
            }
        }
    }

    #[test]
    fn a_tunnel_that_does_not_ask_first_asks_nobody() {
        let mut w = busy();
        w.tunnels.get_mut(&NAS).unwrap().step_up = false;
        for (what, change) in changes_that_give() {
            for (way, actor) in every_way_in() {
                let want = (!actor.may_share && !matches!(change, Change::Active { .. })).then_some("may not share");
                assert_eq!(judged(&w, &actor, &change, true), want, "{what} from {way}");
            }
        }
    }

    #[test]
    fn taking_away_never_gives_more_unless_a_manager_says_so() {
        let as_ = |id: i64| Actor::web(id, "someone").confirmed();
        let end = |person| Change::End { tunnel: NAS, person };
        // (自己的, 群組給的, 自己離開, 管理的人取消) / (their own, the group's, leaving, taken away by a manager)
        let more = (Some("leaving gives more"), Some("say back to the group"));
        let cases = [
            ("the group gives a higher level", own(View, &[PI]), (Edit, vec![PI]), more),
            ("the group gives another account", own(Admin, &[]), (Admin, vec![]), (None, None)),
            ("the group gives one more account", own(View, &[PI]), (View, vec![PI, SU]), more),
            ("a lower level but another account", own(Edit, &[PI]), (View, vec![SU]), more),
            ("the group gives the same", own(View, &[PI]), (View, vec![PI]), (None, None)),
            ("the group gives less", own(Edit, &[PI, SU]), (View, vec![PI]), (None, None)),
            ("more only after their own share would have been lower", raised(own(View, &[PI]), Admin, NOON), (Edit, vec![PI]), more),
        ];
        for (what, row, (level, accounts), (leaving, taken)) in cases {
            let w = nas().with_ops(level, &accounts, &[BOB]).with_row(ALICE, own(Admin, &[])).with_row(BOB, row).stored();
            for said in [false, true] {
                assert_eq!(judged(&w, &as_(BOB), &end(BOB), said), leaving, "{what}: bob leaves, said {said}");
                assert_eq!(judged(&w, &as_(ALICE), &end(BOB), said), taken.filter(|_| !said), "{what}: alice, said {said}");
            }
        }
    }

    #[test]
    fn someone_who_no_longer_manages_the_tunnel_changes_nothing() {
        let w = {
            let mut w = busy();
            w.rows.get_mut(&(NAS, ALICE)).unwrap().level = Edit;
            w.stored()
        };
        let only_managers = [0, 1, 2, 3, 4, 5, 6, 9, 10];
        for (what, change) in changes_that_give().into_iter().chain(changes_that_take()) {
            for (way, actor) in every_way_in().into_iter().filter(|(_, a)| a.person.is_some()) {
                let stopped = judged(&w, &actor, &change, true) == Some("not a manager");
                assert_eq!(stopped, only_managers.contains(&kind(&change)), "{what} from {way}");
                assert_ne!(judged(&busy(), &actor, &change, true), Some("not a manager"), "{what} from {way}, by a manager");
            }
        }
        let web = |id: i64| Actor::web(id, "someone").confirmed();
        let to = |person, level| edit(person, Some(level), None, None);
        let cases = [
            ("the owner", ROOT, Change::End { tunnel: NAS, person: BOB }, None),
            ("leaving needs nobody's say", BOB, Change::End { tunnel: NAS, person: BOB }, None),
            ("nobody makes themselves a manager", BOB, to(BOB, Admin), Some("not a manager")),
            ("giving up your own ADMIN", CAROL, to(CAROL, View), None),
        ];
        for (what, who, change, want) in cases {
            assert_eq!(judged(&w, &web(who), &change, false), want, "{what}");
        }
    }

    #[test]
    fn someone_switched_off_while_they_waited_changes_nothing_at_all() {
        // 不分改的是通道、群組還是帳號；讀到的時候已經沒有這個人也一樣。沒有人動手的照做。
        // Whether it is about a tunnel, a group or an account; the same when the person is not there any more by then.
        // What nobody's hand is behind goes ahead.
        let (mut off, mut gone) = (busy(), busy());
        off.people.get_mut(&ALICE).unwrap().active = false;
        gone.people.remove(&ALICE);
        for (what, change) in changes_that_give().into_iter().chain(changes_that_take()) {
            for (way, actor) in every_way_in() {
                let want = actor.person.is_some().then_some("switched off");
                assert_eq!([&off, &gone].map(|w| judged(w, &actor, &change, true)), [want; 2], "{what} from {way}");
            }
        }
    }

    #[test]
    fn switching_an_account_on_does_not_wave_the_rest_through() {
        let w = busy();
        let changes = [Change::Active { person: HEIDI, on: true }, members(&[FRANK], &[])];
        let after = w.apply(&changes).unwrap();
        for (way, actor) in every_way_in().into_iter().filter(|(_, a)| a.person.is_some() && !a.confirmed) {
            let refused = judge(&w, &after, &lines(&w, &after), &actor, &changes, false, true).map(name);
            assert_eq!(refused, unconfirmed(&actor), "{way}");
        }
    }

    /// 「分享通道」被關掉的人：給不了，收得回；確認過是本人的、手上有分享權限的也一樣。沒有人動手的（同步、時間、主控台）不看這個。
    /// Somebody whose "Share tunnels" is turned off can give nothing and take back everything, confirmed or not and whatever their token holds. What nobody's hand is behind
    /// (the directory, time, the console) isn't asked.
    #[test]
    fn with_sharing_off_nothing_is_given_and_everything_can_be_taken_back() {
        // 每一筆各自看，跟「有沒有人變多」不一樣的：拿掉自己的一筆是拿掉，就算群組給得更多；改帳號的名字不是分享；換成自己的一筆是新的一筆，就算比群組給的少。
        // Where each grant by itself comes out otherwise than who ends up with more: a share of their own that goes is taken away, even when a group gives more; another
        // name for an account isn't sharing; and a share of their own is a new one, even when the group gives more than it.
        let otherwise = ["back to a group that gives more", "rename an account people may use", "switch an account on", "a share of their own with less than the group's"];
        let w = busy();
        let all = changes_that_give().into_iter().map(|c| (true, c)).chain(changes_that_take().into_iter().map(|c| (false, c)));
        for (more, (what, change)) in all {
            for (way, actor) in every_way_in() {
                let given = actor.person.is_some() && more != otherwise.contains(&what);
                let want = if given { Some("sharing off") } else { judged(&w, &actor, &change, true) };
                assert_eq!(judged_as(&w, &actor, &change, true, false), want, "{what} from {way}");
            }
        }
    }

    /// 看的是每一筆，不是每個人加起來有多少：群組現在蓋著的、暫時提高的，之後都會露出來。
    /// It goes by each grant, not by what somebody comes to altogether: what a group covers now, or a raise, comes to light later.
    #[test]
    fn with_sharing_off_every_single_grant_only_gets_smaller_or_goes() {
        let with = |person, row| busy().with_row(person, row).stored();
        let (w, noon, evening) = (busy(), with(GRACE, until(own(View, &[]), NOON)), with(GRACE, until(own(View, &[]), EVENING)));
        let admin_for_now = with(BOB, raised(own(View, &[PI]), Admin, NOON));
        let set = |ids: &[i64]| ids.iter().copied().collect::<BTreeSet<i64>>();
        let copy = |accounts: &[i64]| Change::Share { tunnel: NAS, person: DAVE, by: ALICE, level: View, accounts: set(accounts), expires_at: None };
        let exactly = |group, people: &[i64]| Change::Members { group, edit: MemberEdit::Exactly(set(people)) };
        let paused = |accounts: &[i64]| Change::EditGroupShare { share: DAY_SHARE, level: None, accounts: Some(set(accounts)), expires_at: None };
        let cases = [
            ("a share of their own with just what the group gives", &w, copy(&[PI]), true),
            ("a later end, while a group gives as much", &noon, edit(GRACE, None, None, Some(Some(EVENING))), true),
            ("no end any more, while a group gives as much", &noon, edit(GRACE, None, None, Some(None)), true),
            ("an earlier end", &evening, edit(GRACE, None, None, Some(Some(NOON))), false),
            ("an account for somebody who is an admin just now", &w, Change::Grant { request: 7, tunnel: NAS, person: CAROL, by: ALICE, level: None, accounts: set(&[SU]), until: NOON.into() }, true),
            ("for good what was a raise", &admin_for_now, edit(BOB, Some(Admin), None, None), true),
            ("a level in between", &admin_for_now, edit(BOB, Some(Edit), None, None), true),
            ("back to what it was before the raise", &admin_for_now, edit(BOB, Some(View), None, None), false),
            ("into a group that is shared nowhere", &w, exactly(LEADS, &[FRANK, BOB]), true),
            ("out of a group that is shared nowhere", &w, exactly(LEADS, &[]), false),
            ("a list with somebody who has left meanwhile", &w, exactly(OPS, &[DAVE, GRACE, FRANK]), true),
            ("the same list", &w, exactly(OPS, &[DAVE, GRACE]), false),
            ("one more account for a paused share", &w, paused(&[PI, SU]), true),
            ("no account for a paused share", &w, paused(&[]), false),
            ("the same setting again", &w, edit(BOB, Some(View), Some(&[PI]), Some(None)), false),
        ];
        for (what, w, change, given) in cases {
            let alice = Actor::web(ALICE, "alice").confirmed();
            assert_eq!(judged_as(w, &alice, &change, true, false), given.then_some("sharing off"), "{what}");
            assert_eq!(judged_as(w, &alice, &change, true, true), None, "{what}, with sharing on");
        }
    }

    /// 帳號登記的人不能再改這條通道了，他登記的換成擁有者同名的那一個：別人名單上的編號變了，名字沒變，不算給。
    /// Whoever registered an account may no longer change the tunnel, and it becomes the owner's of the same name: other people's lists have another id and the same name, which gives nothing.
    #[test]
    fn an_account_handed_back_to_the_owner_is_not_given_anew() {
        const TWIN: i64 = 99;
        let mut w = busy();
        let nas = w.tunnels.get_mut(&NAS).unwrap();
        let pi = nas.accounts[&PI].clone();
        nas.accounts.insert(TWIN, super::super::world::Account { owner: CAROL, ..pi });
        w.rows.get_mut(&(NAS, BOB)).unwrap().accounts = [(TWIN, None)].into();
        let w = w.stored();
        let change = edit(CAROL, Some(View), None, None);
        let after = w.apply(std::slice::from_ref(&change)).unwrap();
        assert_eq!(after.rows[&(NAS, BOB)].accounts.keys().collect::<Vec<_>>(), [&PI], "bob's list names the owner's now");
        assert_eq!(judged_as(&w, &Actor::web(ALICE, "alice").confirmed(), &change, false, false), None);
    }

    /// 管不了那條通道、帳號停用了的人，聽到的還是那個原因。/ Somebody who doesn't manage the tunnel, or whose account is off, is still told that.
    #[test]
    fn with_sharing_off_the_other_reasons_come_first() {
        let give = edit(BOB, Some(Edit), None, None);
        let mut off = busy();
        off.people.get_mut(&ALICE).unwrap().active = false;
        assert_eq!(judged_as(&busy(), &Actor::web(DAVE, "dave"), &give, false, false), Some("not a manager"));
        assert_eq!(judged_as(&off, &Actor::web(ALICE, "alice"), &give, false, false), Some("switched off"));
    }
}
