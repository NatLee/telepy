//! 一個改動，從現在起的每一刻：不改的話那時有什麼，改了那時有什麼。回答裡說「會怎樣」的地方都從這一份寫出來：先問再做的清單（[`super::asked`]）和改群組
//! 之前的預告（[`super::answers`]），看的人照著列就好，不必自己推算。
//! A change at every moment from now on: what is held then without it, and with it. Wherever an answer says what a change would do it is written from this, the
//! list of asking first ([`super::asked`]) and the preview of a group ([`super::answers`]), and whoever shows it writes it out and works out nothing.

use std::collections::BTreeMap;

use serde::Serialize;

use super::timeline::Timeline;
use super::world::World;
use crate::util::db_to_iso_utc_z;

/// 其中一刻；`T` = 回答裡「有什麼」的寫法。/ One of those moments; `T` = how the answer writes what is held.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Step<T> {
    /// 從什麼時候起（UTC）；None = 現在。/ From when (UTC); None = now.
    pub from: Option<String>,
    pub before: T,
    pub after: T,
    /// 那時候改了的比較多。/ With the change there is more, at that moment.
    pub more: bool,
    /// 那時候兩邊能做的事不一樣。/ What they can do differs, at that moment.
    #[serde(skip)]
    differs: bool,
}

/// 第一個一定是現在，之後每一個任何一邊會變的時刻各一個。`held` = 那一刻（資料庫的時間）兩邊各有什麼。
/// The first is always now, then one for each moment at which either side changes. `held` = what each side holds at a moment (as the database writes it).
pub(super) fn steps<T>(was: &Timeline, will: &Timeline, now: &str, mut held: impl FnMut(&str) -> (T, T)) -> Vec<Step<T>> {
    let step = |at: &str| {
        let ((before, after), (had, has)) = (held(at), (was.at(at), will.at(at)));
        Step { from: (at > now).then(|| db_to_iso_utc_z(at)), before, after, more: has.more_than(had), differs: has != had }
    };
    Timeline::moments_of([was, will], now).into_iter().map(step).collect()
}

/// 只能說一刻的話，說哪一刻：第一次變多的時候；從來不會多，就是第一次不一樣的時候。None = 能做的事從頭到尾都一樣。
/// Which one to tell where only one can be: the first with more, or, if there never is more, the first that differs. None = what they can do is the same all along.
pub(super) fn one<T>(steps: &[Step<T>]) -> Option<&Step<T>> {
    steps.iter().find(|s| s.more).or_else(|| steps.iter().find(|s| s.differs))
}

/// 每一刻都說，只說給管得了那條通道的人，和說的就是自己的時候：別人之後還從哪裡拿到什麼，不是誰都該知道的。不說的地方，回答裡是 null。
/// Every moment is told to those who manage the tunnel, and of oneself: what others have later, and from where, is not for everyone to know. Where it isn't told, the answer says null.
pub(super) struct Reader<'w> {
    before: &'w World,
    /// None = 每一刻都看得到的：維護群組的網站管理員、時間到了、這台機器上的指令。/ None = whoever may see it all: a site administrator who keeps the groups, time itself, a command on this machine.
    me: Option<i64>,
    manages: BTreeMap<i64, bool>,
}

impl<'w> Reader<'w> {
    pub fn new(before: &'w World, me: Option<i64>) -> Self {
        Self { before, me, manages: BTreeMap::new() }
    }

    /// `about`（None = 一個群組）在這條通道上的每一刻，說不說給這個人聽。/ Whether they are told every moment of what `about` (None = a group) has on this tunnel.
    pub fn hears_all(&mut self, tunnel: i64, about: Option<i64>) -> bool {
        let Some(me) = self.me else { return true };
        about == Some(me) || *self.manages.entry(tunnel).or_insert_with(|| self.before.manages(tunnel, me))
    }
}

#[cfg(test)]
mod tests {
    use super::super::samples::{nas, own, BOB, CAROL, DAVE, EVENING, NAS, NEXT_WEEK, NOON, ROOT};
    use super::super::timeline::Access;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    #[test]
    fn every_moment_is_told_to_those_who_manage_the_tunnel_and_of_oneself() {
        let w = nas().with_row(CAROL, own(Admin, &[])).with_row(BOB, own(View, &[])).stored();
        for (what, me, about, all) in [
            ("nobody in particular, or a site administrator", None, Some(BOB), true),
            ("the owner", Some(ROOT), Some(BOB), true),
            ("ADMIN", Some(CAROL), Some(BOB), true),
            ("the owner, of a group", Some(ROOT), None, true),
            ("oneself", Some(BOB), Some(BOB), true),
            ("somebody else", Some(BOB), Some(CAROL), false),
            ("a group", Some(BOB), None, false),
            ("somebody it isn't shared with", Some(DAVE), Some(BOB), false),
        ] {
            assert_eq!(Reader::new(&w, me).hears_all(NAS, about), all, "{what}");
        }
    }

    #[test]
    fn every_moment_from_now_on_is_there_and_one_of_them_stands_for_all() {
        const NOW: &str = "2026-12-24 08:00:00.000000";
        let line = |all: &[(&str, &Access)]| Timeline::build(NOW, &all.iter().map(|(at, _)| at.to_string()).collect(), |moment| all.iter().rev().find(|(at, _)| *at <= moment).map_or_else(Access::none, |(_, has)| (*has).clone()));
        let (none, view, edit, all) = (Access::none(), Access::new(View, []), Access::new(Edit, []), Access::new(Admin, []));
        let word = |a: &Access| a.level.map_or("nothing", |level| level.as_str());
        // (改之前, 改完, 每一刻, 只能說一刻時的那一刻) / (before, after, every moment, the one that stands for all)
        let cases: [(&str, Timeline, Timeline, &[&str], Option<&str>); 6] = [
            ("at once and for good", line(&[(NOW, &view)]), line(&[(NOW, &edit)]), &["now view → edit, more"], Some("now")),
            ("less now, more once a raise is over", line(&[(NOW, &all), (EVENING, &view)]), line(&[(NOW, &edit)]), &["now admin → edit", "2026-12-24T18:40:00Z view → edit, more"], Some("2026-12-24T18:40:00Z")),
            ("less, and only later", line(&[(NOW, &view)]), line(&[(NOW, &view), (NOON, &none)]), &["now view → view", "2026-12-24T12:00:00Z view → nothing"], Some("2026-12-24T12:00:00Z")),
            ("more until both are over", line(&[(NOW, &view), (NOON, &none)]), line(&[(NOW, &edit), (NOON, &none)]), &["now view → edit, more", "2026-12-24T12:00:00Z nothing → nothing"], Some("now")),
            (
                "each side changes at moments of its own",
                line(&[(NOW, &edit), (NOON, &view), (NEXT_WEEK, &none)]),
                line(&[(NOW, &view), (EVENING, &none)]),
                &["now edit → view", "2026-12-24T12:00:00Z view → view", "2026-12-24T18:40:00Z view → nothing", "2026-12-31T15:59:00Z nothing → nothing"],
                Some("now"),
            ),
            ("nothing differs", line(&[(NOW, &view), (NOON, &none)]), line(&[(NOW, &view), (NOON, &none)]), &["now view → view", "2026-12-24T12:00:00Z nothing → nothing"], None),
        ];
        for (what, was, will, want, told) in cases {
            let got = steps(&was, &will, NOW, |at| (word(was.at(at)), word(will.at(at))));
            let from = |s: &Step<&str>| s.from.clone().unwrap_or_else(|| "now".into());
            assert_eq!(got.iter().map(|s| format!("{} {} → {}{}", from(s), s.before, s.after, if s.more { ", more" } else { "" })).collect::<Vec<_>>(), want, "{what}");
            assert_eq!(one(&got).map(from).as_deref(), told, "{what}");
        }
    }
}
