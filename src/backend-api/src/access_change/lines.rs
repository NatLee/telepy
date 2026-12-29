//! 改動前後的差別，一人一條通道一筆：這就是說給人聽的、寫進紀錄的、也是規矩檢查的那份清單。
//! What a change makes different, one entry per person and tunnel: the list people are told, the log records and the
//! rules check.

use std::collections::{BTreeMap, BTreeSet};

use super::timeline::{Access, Timeline};
use super::world::{Raise, Row, Tunnel, World};
use crate::permissions::Permission;

/// 一個人在一條通道上，從什麼變成什麼。/ What one person goes from and to on one tunnel.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub tunnel: i64,
    pub person: i64,
    pub row_before: Option<Row>,
    pub row_after: Option<Row>,
    pub was: Timeline,
    pub will: Timeline,
}

/// 改完的那一刻看得到什麼。/ What shows the moment it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    Gained,
    Lost,
    Changed,
    /// 現在一樣：之後才不同，或只是換成自己的設定（或群組的）。
    /// The same for now: it differs later, or only whose settings apply did.
    Later,
}

impl Line {
    /// 往後有任何一刻變多。/ More at any moment from now on.
    pub fn more(&self) -> bool {
        self.will.more_than(&self.was)
    }

    /// 從現在起不再是「管理」：他在這條通道建的通道 token 跟著失效。
    /// No longer ADMIN as of now: the tunnel tokens they made on this tunnel end with it.
    pub(super) fn loses_admin(&self) -> bool {
        let admin = Some(Permission::Admin);
        self.was.now.level == admin && self.will.now.level != admin
    }

    pub fn shift(&self) -> Shift {
        match (self.was.now.is_none(), self.will.now.is_none()) {
            (true, false) => Shift::Gained,
            (false, true) => Shift::Lost,
            _ if self.was.now != self.will.now => Shift::Changed,
            _ => Shift::Later,
        }
    }
}

/// 這個改動碰到的每一個人，依通道、人排好：能用的變了，或他自己的設定變了（給得一樣也算，那是有人動手改的）。只是換一筆
/// 群組來給、能用的都一樣的不算。
/// Everyone a change touches, by tunnel and person: what they may use differs, or their own settings do (even when that
/// makes no difference: somebody set them). Only getting the same through another group is not on the list.
pub fn lines(before: &World, after: &World) -> Vec<Line> {
    let tunnels: BTreeSet<i64> = before.tunnels.keys().chain(after.tunnels.keys()).copied().collect();
    let mut out = Vec::new();
    for tunnel in tunnels {
        let (mut was, mut will) = (before.timelines(tunnel), after.timelines(tunnel));
        let people: BTreeSet<i64> = was.keys().chain(will.keys()).copied().collect();
        for person in people {
            let (was, will) = (was.remove(&person).unwrap_or_else(Timeline::nothing), will.remove(&person).unwrap_or_else(Timeline::nothing));
            if was != will || Settings::of(before, tunnel, person) != Settings::of(after, tunnel, person) {
                let row = |w: &World| w.rows.get(&(tunnel, person)).cloned();
                out.push(Line { tunnel, person, row_before: row(before), row_after: row(after), was, will });
            }
        }
    }
    out
}

/// 期限到了（或本來就沒對齊）造成的差別：`raw` = 資料庫裡寫的，`settled` = 現在該有的。時間線本來就把期限算進去，兩邊看起來
/// 一樣，所以照寫著的列比；`was` 是那一筆到剛剛為止給的。
/// What an end that came (or a row out of line) made different: `raw` = as stored, `settled` = as it should be now.
/// Timelines already count the ends, so both look the same there; the rows are compared instead, and `was` is what the
/// row gave until just now.
pub fn overdue(raw: &World, settled: &World) -> Vec<Line> {
    let keys: BTreeSet<(i64, i64)> = raw.rows.keys().chain(settled.rows.keys()).copied().collect();
    let gave = |w: &World, key: &(i64, i64)| w.rows.get(key).and_then(|r| Some(r.access(w.tunnels.get(&key.0)?))).unwrap_or_else(Access::none);
    let own = |w: &World, key: &(i64, i64)| w.rows.get(key).is_some_and(|r| r.group_share.is_none());
    let differs = |key: &(i64, i64)| gave(raw, key) != gave(settled, key) || own(raw, key) != own(settled, key);
    let changed = keys.into_iter().filter(differs);
    let line = |key: (i64, i64)| Line {
        tunnel: key.0,
        person: key.1,
        row_before: raw.rows.get(&key).cloned(),
        row_after: settled.rows.get(&key).cloned(),
        was: Timeline { now: gave(raw, &key), later: Vec::new() },
        will: settled.timeline(key.0, key.1),
    };
    changed.map(line).collect()
}

/// 一筆分享的設定裡看得到的部分：有沒有變、變了哪幾樣（`words::settings`），都照它比。
/// What shows of a share's settings: whether they changed, and which of them did (`words::settings`), both go by this.
#[derive(PartialEq)]
pub(super) struct Settings<'a> {
    pub level: (Permission, Option<&'a Raise>),
    /// None = 每一個：「管理」本來就能用全部，名單有沒有都一樣。/ None = every one: ADMIN is all of them to begin with, so the list makes no difference.
    pub accounts: Option<BTreeMap<&'a str, Option<&'a str>>>,
    pub expires_at: Option<&'a str>,
}

impl<'a> Settings<'a> {
    pub fn new(row: &'a Row, tunnel: &'a Tunnel) -> Self {
        let accounts = (row.level != Permission::Admin).then(|| named(row, tunnel));
        Self { level: (row.level, row.raise.as_ref()), accounts, expires_at: row.expires_at.as_deref() }
    }

    /// 一個人自己的；經由群組的人沒有。/ Somebody's own; whoever has it through a group has none.
    fn of(w: &'a World, tunnel: i64, person: i64) -> Option<Self> {
        let row = w.rows.get(&(tunnel, person)).filter(|r| r.group_share.is_none())?;
        Some(Self::new(row, w.tunnels.get(&tunnel)?))
    }
}

fn named<'a>(row: &'a Row, tunnel: &'a Tunnel) -> BTreeMap<&'a str, Option<&'a str>> {
    row.accounts.iter().filter_map(|(id, until)| Some((tunnel.accounts.get(id)?.name.as_str(), until.as_deref()))).collect()
}

#[cfg(test)]
mod tests {
    use super::super::apply::{Change, MemberEdit};
    use super::super::samples::*;
    use super::super::world::World;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    fn after(w: &World, c: Change) -> Vec<(i64, Shift, bool)> {
        lines(w, &w.apply(&[c]).unwrap()).iter().map(|l| (l.person, l.shift(), l.more())).collect()
    }
    fn join(group: i64, person: i64) -> Change {
        Change::Members { group, edit: MemberEdit::Delta { add: [person].into(), remove: [].into() } }
    }
    fn edit(person: i64) -> (i64, i64) {
        (NAS, person)
    }

    #[test]
    fn everyone_a_change_touches_is_on_the_list() {
        let w = nas().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE, ERIN]).with_row(BOB, own(View, &[PI])).stored();
        assert_eq!(after(&w, Change::End { tunnel: NAS, person: CAROL }), vec![(CAROL, Shift::Lost, false), (DAVE, Shift::Lost, false), (ERIN, Shift::Lost, false)]);
        assert_eq!(after(&w, join(NIGHT, ALICE)), vec![(ALICE, Shift::Gained, true)]);
        assert_eq!(after(&w, Change::RenameAccount { tunnel: NAS, account: PI, name: "admin".into() }), vec![(BOB, Shift::Changed, true), (DAVE, Shift::Changed, true), (ERIN, Shift::Changed, true)]);
        let lines = lines(&w, &w.apply(&[Change::End { tunnel: NAS, person: DAVE + 100 }]).unwrap_or(w.clone()));
        assert!(lines.is_empty(), "nothing changed, nobody is listed");
    }

    #[test]
    fn someone_with_a_share_of_their_own_is_listed_only_when_it_will_end() {
        let w = |row| nas().with_ops(Admin, &[], &[BOB]).with_row(DAVE, row).stored();
        assert_eq!(after(&w(own(View, &[PI])), join(OPS, DAVE)), vec![]);
        let timed = w(until(own(View, &[PI]), NOON));
        assert_eq!(after(&timed, join(OPS, DAVE)), vec![(DAVE, Shift::Later, true)]);
        let line = lines(&timed, &timed.apply(&[join(OPS, DAVE)]).unwrap()).remove(0);
        assert_eq!((line.was.later, line.will.later), (vec![(NOON.to_string(), Access::none())], vec![(NOON.to_string(), Access::new(Admin, []))]));
    }

    #[test]
    fn what_someone_set_is_listed_even_when_it_makes_no_difference() {
        let had = nas().with_ops(View, &[PI], &[BOB]).with_row(BOB, own(View, &[PI])).stored();
        let (tunnel, person) = edit(BOB);
        let set = |level, accounts: Option<&[i64]>, expires_at| Change::Edit { tunnel, person, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at };
        let cases = [
            ("back to a group that gives the same", Change::End { tunnel, person }, 1),
            ("an end, after which the group gives the same", set(None, None, Some(Some(NOON.into()))), 1),
            ("the settings it already has", set(Some(View), Some(&[PI]), Some(None)), 0),
        ];
        for (what, change, listed) in cases {
            let after = after(&had, change);
            assert_eq!((after.len(), after.iter().any(|(_, _, more)| *more)), (listed, false), "{what}: {after:?}");
        }
        // 換成自己的設定，給得跟群組一樣。/ A share of their own that gives what the group gave.
        let via = nas().with_ops(View, &[PI], &[BOB]).stored();
        assert_eq!(after(&via, Change::Share { tunnel, person, by: ROOT, level: View, accounts: [PI].into(), expires_at: None }), vec![(BOB, Shift::Later, false)]);
        // 「管理」的名單有沒有都一樣；經由群組的人換一筆群組給，看不出差別。
        // The list of someone with ADMIN makes no difference; nor does which of two groups gives the same.
        let admin = nas().with_row(BOB, own(Admin, &[PI, SU])).stored();
        assert_eq!(after(&admin, Change::DeleteAccount { tunnel, account: SU }), vec![]);
        let two = nas().with_ops(View, &[PI], &[BOB]).with_group(34, None, "leads", &[BOB]).with_share(44, 34, ROOT, View, &[PI], None).stored();
        assert_eq!(after(&two, Change::EndGroupShare { share: OPS_SHARE }), vec![]);
    }

    /// 時間線本來就把期限算進去了，所以「期限到了」在時間線上看不出差別，要照寫著的列比。
    /// Timelines already count the ends, so an end that came makes no difference there; the rows as stored show it.
    #[test]
    fn what_ran_out_is_seen_in_the_rows_not_in_the_timelines() {
        let past = "2026-12-24 09:59:59.000000";
        let bob = |row| nas().with_ops(View, &[PI], &[BOB, DAVE]).stored().with_row(BOB, row);
        let cases = [
            ("nothing ended", bob(own(Edit, &[SU])), vec![]),
            ("nor does an end still ahead", bob(until(own(Edit, &[SU]), NOON)), vec![]),
            ("their own share, for less through the group", bob(until(own(Edit, &[SU]), past)), vec![(BOB, Shift::Changed)]),
            ("their own share, for the same through the group", bob(until(own(View, &[PI]), past)), vec![(BOB, Shift::Later)]),
            ("their own share, with nothing left", nas().with_row(BOB, until(own(Edit, &[SU]), past)), vec![(BOB, Shift::Lost)]),
            ("a raise", bob(raised(own(View, &[PI]), Edit, past)), vec![(BOB, Shift::Changed)]),
            ("an account they had for a while", bob(and_for_a_while(own(View, &[PI]), SU, past)), vec![(BOB, Shift::Changed)]),
            // 「管理」本來就能用每一個帳號。/ ADMIN is every account anyway.
            ("an account an admin had for a while", bob(and_for_a_while(own(Admin, &[]), SU, past)), vec![]),
        ];
        for (what, w, want) in cases {
            let settled = w.apply(&[]).unwrap();
            assert_eq!(w.timelines(NAS), settled.timelines(NAS), "{what}: the timelines agree");
            assert_eq!(overdue(&w, &settled).iter().map(|l| (l.person, l.shift())).collect::<Vec<_>>(), want, "{what}");
        }
        // 只換了是哪一筆群組分享給的、或記的是誰分享的，給的一樣：不算。/ Which group share gives it, or who shared it, alone is no difference.
        let mut w = nas().with_ops(View, &[PI], &[BOB]).stored();
        w.rows.get_mut(&(NAS, BOB)).unwrap().shared_by = ALICE;
        let settled = w.apply(&[]).unwrap();
        assert!(settled != w && overdue(&w, &settled).is_empty(), "who shared it is put right without a word");
    }

    #[test]
    fn a_list_is_empty_exactly_when_nothing_changed() {
        for (name, w) in samples() {
            assert_eq!(lines(&w, &w), vec![], "{name}");
            for ((_, person), row) in &w.rows {
                if row.group_share.is_none() {
                    let listed = after(&w, Change::End { tunnel: NAS, person: *person });
                    assert!(listed.iter().any(|(p, _, _)| p == person), "{name}: {person} is on the list of their own end");
                }
            }
        }
        let _ = Edit;
    }
}
