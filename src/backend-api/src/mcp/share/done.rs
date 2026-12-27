//! 做成之後說什麼：這筆分享現在是什麼、誰因此從什麼變成什麼，和點名的群組裡誰沒變、為什麼。說的是寫進去的那一份前後（[`Done`]），不另外再讀一次：
//! 別人緊接著改的，不會說成是這一次做的。
//!
//! What is said once it is done: what the share is now, who went from what to what because of it, and who of the group that was named didn't, and
//! why. It tells the very before and after that were written ([`Done`]) and reads nothing again, so what somebody else changes right after is
//! never told as part of this.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::list::{named, sorted, with, Listed};
use super::names::Whom;
use super::said::quoted;
use crate::access_change::{Done, Share, Tunnel, World};
use crate::util::JsonAt;

/// 這個人或這個群組在 `tunnel` 上的分享改過了。None = 通道不在了。/ The share of this person or this group on `tunnel` was changed. None = the tunnel is gone.
pub(super) fn on_a_tunnel(done: &Done, tunnel: i64, who: (Whom<'_>, i64), me: i64, tz: i32) -> Option<Value> {
    let (now, on) = (Listed::new(&done.after, me, tz), done.after.tunnels.get(&tunnel)?);
    let told = |who: String, share: Option<Value>, changed: bool| json!({ "done": true, "changed": changed || !done.lines.is_empty(), "tunnel": on.name, "tunnel_id": tunnel, "who": who, "share": share });
    Some(match who {
        (Whom::Person(name), id) => {
            let mut told = told(name.to_string(), done.after.rows.get(&(tunnel, id)).map(|row| now.settings(row, on)), false);
            told.put("people", moved(done, &now, tunnel));
            told
        }
        (Whom::Group(name), id) => {
            let share = shared(&done.after, tunnel, id);
            let members = done.after.groups.get(&id).map(|g| g.members.clone()).unwrap_or_default();
            let told = told(named(name), share.map(|s| now.settings(&s.row(), on)), shared(&done.before, tunnel, id) != share);
            with(told, through(done, &now, (tunnel, on), id, &members))
        }
    })
}

/// 群組裡的人換過了：現在有誰，和它通到的每一條通道上，說到的人（`those`）變了什麼。
/// The people in a group were changed: who is in it now, and what changed for the ones named (`those`) on every tunnel it reaches.
pub(super) fn in_a_group(done: &Done, group: i64, those: &BTreeSet<i64>, me: i64, tz: i32) -> Value {
    let now = Listed::new(&done.after, me, tz);
    let (none, name) = (BTreeSet::new(), |id: &i64| (done.after.name(*id), done.after.name(*id)));
    let [was, is] = [&done.before, &done.after].map(|w| w.groups.get(&group).map_or(&none, |g| &g.members));
    let tunnels = done.after.shares.values().filter(|s| s.group == group).filter_map(|s| {
        let on = done.after.tunnels.get(&s.tunnel)?;
        Some((on.name.clone(), with(json!({ "tunnel": on.name, "tunnel_id": s.tunnel }), through(done, &now, (s.tunnel, on), group, those))))
    });
    json!({
        "done": true,
        "changed": was != is,
        "group": done.after.groups.get(&group).map(|g| named(&g.label)),
        "people": sorted(is.iter().map(name)),
        "added": sorted(is.difference(was).map(name)),
        "taken_out": sorted(was.difference(is).map(name)),
        "tunnels": sorted(tunnels),
    })
}

/// 這條通道上，誰從什麼變成什麼。/ Who went from what to what on this tunnel.
fn moved(done: &Done, now: &Listed, tunnel: i64) -> Value {
    sorted(done.lines.iter().filter(|l| l.tunnel == tunnel).map(|l| (done.after.name(l.person), now.shift(l))))
}

/// 這條通道分享給這個群組的那一筆。/ The share of this tunnel with this group.
fn shared(w: &World, tunnel: i64, group: i64) -> Option<&Share> {
    w.shares.values().find(|s| s.tunnel == tunnel && s.group == group)
}

/// 一條通道上，經由這個群組的：誰變了、`those` 裡的誰沒變和為什麼；還分享給它的話，現在算不算數。
/// What goes through this group on one tunnel: who changed, who of `those` didn't and why; and, while it is still shared with it, whether that counts now.
fn through(done: &Done, now: &Listed, (tunnel, on): (i64, &Tunnel), group: i64, those: &BTreeSet<i64>) -> Value {
    let (share, counts) = (shared(&done.after, tunnel, group), now.counts(tunnel, group));
    let mut told = json!({ "people": moved(done, now, tunnel), "as_before": as_before(done, (tunnel, on), share.map(|s| (s, counts)), those) });
    if share.is_some() {
        told.put("in_force", json!(counts));
        told.put("why_not", json!((!counts).then(|| why_not(done, group))));
    }
    told
}

/// 誰沒有因此改變，和為什麼；`share` = 給群組的那一筆，和它現在算不算數。不再分享給它了、又本來就什麼都沒有的不說。
/// Who it changed nothing for, and why; `share` = the group's share and whether it counts now. Once it is no longer shared with the group, those who had nothing and have nothing aren't told.
fn as_before(done: &Done, (tunnel, on): (i64, &Tunnel), share: Option<(&Share, bool)>, those: &BTreeSet<i64>) -> Value {
    let changed = |person: &i64| done.lines.iter().any(|l| (l.tunnel, l.person) == (tunnel, *person));
    let why = |person: i64| {
        Some(match done.after.rows.get(&(tunnel, person)) {
            _ if on.owner == person => "owns the tunnel",
            Some(own) if own.group_share.is_none() => "has a share of their own, and that is what counts",
            _ if share.is_some_and(|(s, _)| s.shared_by == person) => "shares it with the group themselves",
            _ if share.is_some_and(|(_, counts)| !counts) => "the share with this group doesn't count now",
            Some(row) if share.is_some_and(|(s, _)| s.row().access(on) == row.access(on)) => "could do this already",
            Some(_) => "could do this already, and more",
            None => return None,
        })
    };
    sorted(those.iter().filter(|person| !changed(person)).filter_map(|person| {
        let name = done.after.name(*person);
        Some((name.clone(), json!({ "who": name, "why": why(*person)? })))
    }))
}

/// 個人群組現在為什麼不算數（`group_shares::counting`）。/ Why a personal group doesn't count now (`group_shares::counting`).
fn why_not(done: &Done, group: i64) -> Option<String> {
    let maker = done.after.groups.get(&group)?.maker?;
    Some(format!("{} made this group for themselves, and it counts only while their account works and they own the tunnel or are admin there other than through somebody's own group. That isn't so now.", quoted(&done.after.name(maker))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_change::rule_tests::busy;
    use crate::access_change::samples::*;
    use crate::access_change::{lines, Change, MemberEdit, World};
    use crate::permissions::Permission::{self, Admin, Edit, View};

    const NOON_IN_TAIPEI: &str = "2026-12-24T20:00:00+08:00";

    fn done(before: &World, change: Change) -> Done {
        let after = before.apply(&[change]).unwrap();
        Done { before: before.clone(), lines: lines(before, &after), after, tokens_revoked: 0 }
    }
    /// 做了這個改動之後說的。/ What is said after this change.
    fn told(before: &World, change: Change, who: (Whom<'_>, i64)) -> Value {
        on_a_tunnel(&done(before, change), NAS, who, ALICE, 480).unwrap()
    }
    const CAM: i64 = 12;
    /// carol 自己的另一條通道，也分享給這個群組。/ Another tunnel, carol's own, shared with this group as well.
    fn and_cam(mut w: World, share: i64, group: i64, level: Permission) -> World {
        w.tunnels.insert(CAM, Tunnel { name: "cam".into(), owner: CAROL, step_up: false, accounts: Default::default(), default_account: None });
        w.shares.insert(share, Share { tunnel: CAM, group, shared_by: CAROL, level, accounts: Default::default(), expires_at: None });
        w.stored()
    }
    fn has(permission: Option<&str>, accounts: &[&str]) -> Value {
        json!({ "permission": permission, "accounts": accounts })
    }
    fn person(who: &str, was: Value, now: Value, later: Value) -> Value {
        json!({ "who": who, "switched_off": who == "heidi", "was": was, "was_later": [], "now": now, "later": later })
    }
    /// 本來中午就會沒有的。/ Somebody who would have had nothing from noon on.
    fn until_noon(mut told: Value) -> Value {
        told["was_later"] = json!([{ "from": NOON_IN_TAIPEI, "permission": null, "accounts": [] }]);
        told
    }
    fn share(permission: &str, accounts: &[&str], until: Option<&str>) -> Value {
        json!({ "permission": permission, "accounts": accounts, "until": until })
    }

    #[test]
    fn somebody_is_told_with_what_they_had_and_what_they_have() {
        let edit = |level: Permission, accounts: &[i64], end: Option<&str>| Change::Edit { tunnel: NAS, person: BOB, level: Some(level), accounts: Some(accounts.iter().copied().collect()), expires_at: Some(end.map(Into::into)) };
        let nothing = || has(None, &[]);
        let with_ops = || nas().with_ops(View, &[DEPLOY], &[BOB]).stored();
        for (what, before, change, now, changed, people) in [
            ("a share of their own", nas(), Change::Share { tunnel: NAS, person: BOB, by: ALICE, level: View, accounts: [PI].into(), expires_at: None }, share("view", &["pi"], None), true, json!([person("bob", nothing(), has(Some("view"), &["pi"]), json!([]))])),
            (
                "other settings, with an end",
                nas().with_row(BOB, own(View, &[PI])),
                edit(Edit, &[PI, SU], Some(NOON)),
                share("edit", &["pi", "root"], Some(NOON_IN_TAIPEI)),
                true,
                json!([person("bob", has(Some("view"), &["pi"]), has(Some("edit"), &["pi", "root"]), json!([{ "from": NOON_IN_TAIPEI, "permission": null, "accounts": [] }]))]),
            ),
            ("the same again", nas().with_row(BOB, own(View, &[PI])), edit(View, &[PI], None), share("view", &["pi"], None), false, json!([])),
            // 現在能做的一樣，不同的是之後：只寫 `was` 和 `now` 看不出改了什麼。/ They can do the same now, and what differs comes later: `was` and `now` alone wouldn't show what was changed.
            (
                "the same for now, and no longer over at noon",
                nas().with_row(BOB, until(own(View, &[PI]), NOON)),
                edit(View, &[PI], None),
                share("view", &["pi"], None),
                true,
                json!([until_noon(person("bob", has(Some("view"), &["pi"]), has(Some("view"), &["pi"]), json!([])))]),
            ),
            (
                "settings of their own instead of the group's",
                with_ops(),
                Change::Share { tunnel: NAS, person: BOB, by: ALICE, level: Admin, accounts: [].into(), expires_at: None },
                share("admin", &["all"], None),
                true,
                json!([person("bob", has(Some("view"), &["deploy"]), has(Some("admin"), &["all"]), json!([]))]),
            ),
            ("taken away", nas().with_row(BOB, own(View, &[PI])), Change::End { tunnel: NAS, person: BOB }, Value::Null, true, json!([person("bob", has(Some("view"), &["pi"]), nothing(), json!([]))])),
        ] {
            let want = json!({ "done": true, "changed": changed, "tunnel": "nas", "tunnel_id": NAS, "who": "bob", "share": now, "people": people });
            assert_eq!(told(&before, change, (Whom::Person("bob"), BOB)), want, "{what}");
        }
    }

    /// 群組：每個變了的人都寫出名字，沒變的說為什麼；暫停的說誰都進不來。/ A group: everybody who changed by name, and why for those who didn't; for a paused one, that nobody gets in.
    #[test]
    fn a_group_is_told_with_everybody_in_it() {
        let ops = |level: Permission, accounts: &[i64]| Change::EditGroupShare { share: OPS_SHARE, level: Some(level), accounts: Some(accounts.iter().copied().collect()), expires_at: Some(None) };
        let leads = |level: Permission, accounts: &[i64]| Change::GroupShare { tunnel: NAS, group: LEADS, by: ALICE, level, accounts: accounts.iter().copied().collect(), expires_at: None };
        let stays = |who: &str, why: &str| json!({ "who": who, "why": why });
        let (own_share, the_same, not_now) = ("has a share of their own, and that is what counts", "could do this already", "the share with this group doesn't count now");
        let everyone = busy().with_group(LEADS, None, "leads", &[ROOT, ALICE, BOB, DAVE, FRANK]).stored();
        let off = {
            let mut w = busy().with_group(LEADS, None, "leads", &[HEIDI]);
            w.rows.remove(&(NAS, HEIDI));
            w.stored()
        };
        let view = |accounts: &[&str]| has(Some("view"), accounts);
        let paused = "\"heidi\" made this group for themselves, and it counts only while their account works and they own the tunnel or are admin there other than through somebody's own group. That isn't so now.";
        for (what, before, change, who, now, changed, people, as_before, why_not) in [
            ("other settings", busy(), ops(Edit, &[SU]), ("ops", OPS), share("edit", &["root"], None), true, json!([person("dave", view(&["pi"]), has(Some("edit"), &["root"]), json!([]))]), json!([stays("grace", own_share)]), None),
            ("the same again", busy(), ops(View, &[PI]), ("ops", OPS), share("view", &["pi"], None), false, json!([]), json!([stays("dave", the_same), stays("grace", own_share)]), None),
            (
                "one more group",
                everyone,
                leads(View, &[PI]),
                ("leads", LEADS),
                share("view", &["pi"], None),
                true,
                json!([person("frank", has(None, &[]), view(&["pi"]), json!([]))]),
                json!([stays("alice", own_share), stays("bob", own_share), stays("dave", the_same), stays("root", "owns the tunnel")]),
                None,
            ),
            ("somebody whose account is off", off, leads(View, &[]), ("leads", LEADS), share("view", &[], None), true, json!([person("heidi", has(None, &[]), view(&[]), json!([]))]), json!([]), None),
            (
                "less than another group gives them",
                nas().with_ops(Edit, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[DAVE]).with_share(44, LEADS, ROOT, Edit, &[PI, SU], None).stored(),
                ops(View, &[PI]),
                ("ops", OPS),
                share("view", &["pi"], None),
                true,
                json!([]),
                json!([stays("dave", "could do this already, and more")]),
                None,
            ),
            ("nobody in it", busy().with_group(LEADS, None, "leads", &[]), leads(View, &[]), ("leads", LEADS), share("view", &[], None), true, json!([]), json!([]), None),
            ("paused", busy(), Change::EditGroupShare { share: DAY_SHARE, level: Some(Edit), accounts: None, expires_at: None }, ("day-shift", DAY), share("edit", &["pi"], None), true, json!([]), json!([stays("frank", not_now)]), Some(paused)),
            // 暫停中的給不了誰什麼：別處來的比較少，也不說成「本來就可以」。/ A paused one gives nobody anything: whoever has less from elsewhere isn't told to have had this already.
            (
                "paused, for somebody another group gives less",
                busy().with_group(DAY, Some(HEIDI), "day-shift", &[DAVE, FRANK, GRACE]).stored(),
                Change::EditGroupShare { share: DAY_SHARE, level: Some(Admin), accounts: None, expires_at: None },
                ("day-shift", DAY),
                share("admin", &["all"], None),
                true,
                json!([]),
                json!([stays("dave", not_now), stays("frank", not_now), stays("grace", own_share)]),
                Some(paused),
            ),
            ("no longer shared with it", busy(), Change::EndGroupShare { share: OPS_SHARE }, ("ops", OPS), Value::Null, true, json!([person("dave", view(&["pi"]), has(None, &[]), json!([]))]), json!([stays("grace", own_share)]), None),
        ] {
            let mut want = json!({ "done": true, "changed": changed, "tunnel": "nas", "tunnel_id": NAS, "who": format!("group:{}", who.0), "share": now, "people": people, "as_before": as_before });
            if !now.is_null() {
                want["in_force"] = json!(why_not.is_none());
                want["why_not"] = json!(why_not);
            }
            assert_eq!(told(&before, change, (Whom::Group(who.0), who.1)), want, "{what}");
        }
        // 同一個群組在別條通道上的分享不會混進來：那裡是別的設定，也照樣算數。/ The same group's share on another tunnel doesn't get mixed in: other settings there, and it counts there.
        let on_both = told(&and_cam(busy(), 40, OPS, Admin), ops(Edit, &[SU]), (Whom::Group("ops"), OPS));
        assert_eq!((&on_both["share"], on_both["people"].as_array().unwrap().len()), (&share("edit", &["root"], None), 1));
        let mut w = and_cam(busy(), 40, NIGHT, View);
        w.rows.remove(&(NAS, CAROL));
        let elsewhere = told(&w.stored(), Change::EditGroupShare { share: NIGHT_SHARE, level: Some(Edit), accounts: None, expires_at: None }, (Whom::Group("night-shift"), NIGHT));
        assert_eq!((&elsewhere["in_force"], &elsewhere["share"]["permission"]), (&json!(false), &json!("edit")), "carol made it, and owns cam only");
        // 分享給群組的人自己也在裡面，靠別的群組當「管理」：群組給不了他。/ Whoever shares with a group is in it themselves, and admin through another one: the group gives them nothing.
        let w = nas().with_ops(Admin, &[], &[ALICE]).with_group(LEADS, None, "leads", &[ALICE, BOB]).stored();
        assert_eq!(told(&w, leads(View, &[PI]), (Whom::Group("leads"), LEADS))["as_before"], json!([stays("alice", "shares it with the group themselves")]));
    }

    /// 換了群組的人：現在有誰，和它通到的每一條通道上，說到的人從什麼變成什麼，沒變的為什麼。
    /// After people were put in or taken out: who is in it now, and on every tunnel it reaches what the ones named went from and to, or why nothing changed.
    #[test]
    fn a_groups_people_are_told_on_every_tunnel_it_reaches() {
        let members = |group: i64, add: &[i64], remove: &[i64]| Change::Members { group, edit: MemberEdit::Delta { add: add.iter().copied().collect(), remove: remove.iter().copied().collect() } };
        let (nothing, view) = (has(None, &[]), |accounts: &[&str]| has(Some("view"), accounts));
        let on = |tunnel: &str, id: i64, people: Value, as_before: Value| json!({ "tunnel": tunnel, "tunnel_id": id, "people": people, "as_before": as_before, "in_force": true, "why_not": null });
        let stays = |who: &str, why: &str| json!({ "who": who, "why": why });
        let (own_share, not_now) = ("has a share of their own, and that is what counts", "the share with this group doesn't count now");
        let both = and_cam(busy(), 40, NIGHT, View);
        let paused = "\"heidi\" made this group for themselves, and it counts only while their account works and they own the tunnel or are admin there other than through somebody's own group. That isn't so now.";
        for (what, before, (group, label), add, remove, people, added, out, tunnels) in [
            (
                "two in, one out",
                &both,
                (NIGHT, "night-shift"),
                &[BOB, FRANK][..],
                &[ERIN][..],
                json!(["bob", "frank"]),
                json!(["bob", "frank"]),
                json!(["erin"]),
                json!([
                    on("cam", CAM, json!([person("bob", nothing.clone(), view(&[]), json!([])), person("erin", view(&[]), nothing.clone(), json!([])), person("frank", nothing.clone(), view(&[]), json!([]))]), json!([])),
                    on("nas", NAS, json!([person("erin", view(&["pi"]), nothing.clone(), json!([])), person("frank", nothing.clone(), view(&["pi"]), json!([]))]), json!([stays("bob", own_share)])),
                ]),
            ),
            ("in it already", &busy(), (OPS, "ops"), &[DAVE], &[], json!(["dave", "grace"]), json!([]), json!([]), json!([on("nas", NAS, json!([]), json!([stays("dave", "could do this already")]))])),
            ("out, with a share of their own", &busy(), (OPS, "ops"), &[], &[GRACE], json!(["dave"]), json!([]), json!(["grace"]), json!([on("nas", NAS, json!([]), json!([stays("grace", own_share)]))])),
            (
                "a group that is paused there",
                &busy(),
                (DAY, "day-shift"),
                &[DAVE, ERIN],
                &[FRANK],
                json!(["dave", "erin"]),
                json!(["dave", "erin"]),
                json!(["frank"]),
                json!([{ "tunnel": "nas", "tunnel_id": NAS, "people": [], "as_before": [stays("dave", not_now), stays("erin", not_now), stays("frank", not_now)], "in_force": false, "why_not": paused }]),
            ),
            ("shared nowhere", &busy().with_group(LEADS, None, "leads", &[]), (LEADS, "leads"), &[BOB], &[], json!(["bob"]), json!(["bob"]), json!([]), json!([])),
        ] {
            let changed = added != json!([]) || out != json!([]);
            let named = add.iter().chain(remove).copied().collect();
            let want = json!({ "done": true, "changed": changed, "group": format!("group:{label}"), "people": people, "added": added, "taken_out": out, "tunnels": tunnels });
            assert_eq!(in_a_group(&done(before, members(group, add, remove)), group, &named, CAROL, 480), want, "{what}");
        }
    }
}
