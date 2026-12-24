//! 改動本身在紀錄裡的那一行。誰因此多了或少了什麼，另外一人一行（[`words::line`]）。
//! The log's line about the change itself. Who has more or less because of it gets a line each ([`words::line`]).

use super::actor::{Actor, Via};
use super::apply::Change;
use super::words;
use super::world::World;
use crate::util::utc_minutes;

#[derive(Debug, Clone, PartialEq)]
pub struct Headline {
    /// 事件的種類。/ The event's kind.
    pub kind: &'static str,
    pub tunnel: i64,
    pub text: String,
    /// 這一行已經說了這個人的，不必再寫一行。/ It tells of this person's access already, so they get no line of their own.
    pub about: Option<i64>,
}

pub fn headlines(before: &World, after: &World, by: &Actor, changes: &[Change]) -> Vec<Headline> {
    let over = before.shares.iter().filter(|(id, _)| by.via == Via::Time && !after.shares.contains_key(id));
    let ran_out = over.filter_map(|(_, share)| {
        let (tunnel, group) = (before.tunnels.get(&share.tunnel)?, before.groups.get(&share.group)?);
        Some(Headline { kind: "group_share", tunnel: share.tunnel, text: format!("The share of \"{}\" with the group \"{}\" expired", tunnel.name, group.label), about: None })
    });
    ran_out.chain(changes.iter().filter_map(|change| headline(after, by, change))).collect()
}

fn headline(after: &World, by: &Actor, change: &Change) -> Option<Headline> {
    match change {
        // 對方早就有了也寫：有人決定過。/ Written even when they had it all already: somebody decided.
        Change::Grant { request, tunnel, person, level, accounts, until, .. } => {
            let known = &after.tunnels.get(tunnel)?.accounts;
            let accounts: Vec<String> = accounts.iter().filter_map(|a| Some(known.get(a)?.name.clone())).collect();
            let (by, who, asked, until) = (words::actor(by), after.name(*person), words::asked(&accounts, *level), utc_minutes(until));
            Some(Headline { kind: "access_request", tunnel: *tunnel, text: format!("access request #{request}: {by} approved {who}'s request for {asked} until {until}"), about: Some(*person) })
        }
        // 其他的，每個人那一行就說完了。/ For the rest, the line about each person says it all.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::samples::*;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    #[test]
    fn the_change_itself_has_a_line_when_no_single_person_tells_it() {
        let alice = |via| Actor { person: Some((ALICE, "alice".into())), via, confirmed: false };
        let grant = |level, accounts: &[i64]| Change::Grant { request: 7, tunnel: NAS, person: BOB, by: ALICE, level, accounts: accounts.iter().copied().collect(), until: NOON.into() };
        let bob = |row| nas().with_row(BOB, row).stored();
        let cases = [
            (bob(own(View, &[PI])), alice(Via::Web), grant(Some(Edit), &[SU]), Some("access request #7: alice approved bob's request for root and Edit permission until 2026-12-24 12:00 UTC")),
            (bob(own(View, &[])), alice(Via::Token { name: "ci".into() }), grant(None, &[PI, SU]), Some("access request #7: alice via API token \"ci\" approved bob's request for pi and root until 2026-12-24 12:00 UTC")),
            (bob(own(Admin, &[])), alice(Via::Web), grant(Some(Edit), &[]), Some("access request #7: alice approved bob's request for Edit permission until 2026-12-24 12:00 UTC")),
            (bob(own(View, &[])), alice(Via::Web), Change::End { tunnel: NAS, person: BOB }, None),
        ];
        for (w, by, change, want) in cases {
            let after = w.apply(std::slice::from_ref(&change)).unwrap();
            let want = want.map(|text| Headline { kind: "access_request", tunnel: NAS, text: text.into(), about: Some(BOB) });
            assert_eq!(headlines(&w, &after, &by, &[change]), want.into_iter().collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_group_share_that_ran_out_is_told_once_however_many_people_it_reached() {
        let w = nas().with_group(OPS, None, "ops", &[BOB, DAVE]).with_share(OPS_SHARE, OPS, ALICE, View, &[PI], Some(NOON)).with_night(View, &[PI], &[ERIN]).stored();
        let then = World { now: NOON.into(), ..w };
        let after = then.apply(&[]).unwrap();
        let text = "The share of \"nas\" with the group \"ops\" expired".to_string();
        assert_eq!(headlines(&then, &after, &Actor::time(), &[]), [Headline { kind: "group_share", tunnel: NAS, text, about: None }]);
    }
}
