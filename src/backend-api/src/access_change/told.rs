//! 用你的帳號、但不是在網頁上做的改動，說給你聽的那一則：是哪個登入，給了誰什麼。你自己在 CLI 打的也說：別人拿了你的登入來用，看起來
//! 一模一樣，只有你分得出來。
//! What you are told when your account made a change outside the web: which sign-in it was, and who got what. A command
//! you typed into the CLI yourself is told too: somebody using a sign-in of yours looks exactly the same, and only you can
//! tell the two apart.

use serde_json::{json, Value};

use super::actor::{Actor, Via};
use super::apply::Change;
use super::asked::{list, Entry, Who};
use super::held::Held;
use super::lines::Line;
use super::world::World;
use crate::util::db_to_iso_utc_z;

/// 最多說出幾筆，其餘只說還有幾筆。/ How many entries are spelled out; of the rest only the number is given.
const NAMED: usize = 3;

pub(super) struct Told {
    /// 用的是誰的帳號。/ Whose account it was.
    pub person: i64,
    /// 說的都是同一條通道的話，是哪一條。/ The tunnel, when it is all about one.
    pub tunnel: Option<i64>,
    pub data: Value,
    /// 撤銷那個登入或 token 的頁面。/ The page to revoke that sign-in or token on.
    pub page: &'static str,
}

/// 網頁上做的、自己發生的、和什麼都沒改到的，就沒有這一則。/ None for what was made on the web, happened by itself, or changed nothing.
pub(super) fn told(before: &World, after: &World, lines: &[Line], changes: &[Change], by: &Actor) -> Option<Told> {
    let (via, page) = match &by.via {
        Via::Cli { host, sign_in, verified } => (json!({ "kind": "cli", "name": host, "sign_in": sign_in, "verified": verified }), "/tunnels/api"),
        Via::Token { name } => (json!({ "kind": "token", "name": name }), "/tunnels/api"),
        Via::App { name } => (json!({ "kind": "app", "name": name }), "/tunnels/mcp"),
        Via::Web | Via::Directory { .. } | Via::Time | Via::Console => return None,
    };
    let (person, _) = by.person.as_ref()?;
    let is_person = |e: &Entry| matches!(e.who, Who::Person(_));
    let mut entries = list(before, after, lines, changes, by);
    // 群組裡有人的話，那些人都在清單上了；沒有人的群組才說群組。/ The people in a group are all on the list; only a group with nobody in it is told as a group.
    if entries.iter().any(is_person) {
        entries.retain(is_person);
    }
    let first = entries.first()?.tunnel;
    let tunnel = entries.iter().all(|e| e.tunnel == first).then_some(first);
    let said: Vec<Value> = entries.iter().take(NAMED).map(|e| entry(e, before, after)).collect();
    let data = json!({ "via": via, "others": entries.len().saturating_sub(said.len()), "changes": said });
    Some(Told { person: *person, tunnel, data, page })
}

/// 誰、在哪條通道、有什麼。現在一樣、之後才不同的，說從什麼時候起；只給一段時間的，說到什麼時候為止。
/// Who, on which tunnel, and what they have. What stays the same for now and differs later says from when; what is given for a
/// while only says until when.
fn entry(e: &Entry, before: &World, after: &World) -> Value {
    let label = |id: i64| after.groups.get(&id).or(before.groups.get(&id)).map(|g| g.label.clone());
    let (from, held): (Option<&str>, Option<&Held>) = match &e.later {
        Some(later) if e.before == e.after => (Some(&later.from), later.after.as_ref()),
        _ => (None, e.after.as_ref()),
    };
    // 現在變少、之後才變多的，期限說的是之後那一段，不是這裡說的這一段。/ With less now and more only later, the end is that later part's, not of what is said here.
    let until = e.until.as_deref().filter(|_| e.later.is_none() || from.is_some()).map(db_to_iso_utc_z);
    let (user, group) = match e.who {
        Who::Person(id) => (Some(after.name(id)), held.and_then(|h| h.group.clone())),
        Who::Group { group, .. } => (None, label(group)),
    };
    json!({
        "tunnel": after.tunnels.get(&e.tunnel).or(before.tunnels.get(&e.tunnel)).map(|t| &t.name),
        "user": user,
        "group": group,
        "permission": held.map(|h| h.permission_type),
        "every_account": held.is_some_and(|h| h.every_account),
        "accounts": held.map(|h| h.accounts.as_slice()).unwrap_or_default(),
        "expires_at": until.or_else(|| held.and_then(|h| h.expires_at.clone())),
        "from": from.map(db_to_iso_utc_z),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::actor::Via;
    use super::super::apply::MemberEdit;
    use super::super::lines::lines;
    use super::super::samples::*;
    use super::super::world::{Account, Person, Share, Tunnel};
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};
    use crate::webhooks::text::{sentence, Lang};
    use crate::webhooks::Kind;

    fn alice(via: Via) -> Actor {
        Actor { via, ..Actor::web(ALICE, "alice") }
    }
    fn cli(host: &str, verified: bool) -> Actor {
        alice(Via::Cli { host: host.into(), sign_in: 41, verified })
    }
    fn after(w: &World, by: &Actor, change: Change) -> Option<Told> {
        let then = w.apply(std::slice::from_ref(&change)).unwrap();
        told(w, &then, &lines(w, &then), &[change], by)
    }
    fn share(person: i64) -> Change {
        Change::Share { tunnel: NAS, person, by: ALICE, level: View, accounts: [PI].into(), expires_at: Some(NEXT_WEEK.into()) }
    }

    /// 那一則通知的英文。/ The notice in English.
    fn said(w: &World, by: &Actor, change: Change) -> Option<String> {
        Some(sentence(Kind::parse("share.by_credential").expect("the event"), Lang::En, None, &after(w, by, change)?.data))
    }

    #[test]
    fn a_notice_says_which_sign_in_did_it_and_who_got_what() {
        // 三十個人的群組；ops 中午之後才輪得到 dave。/ A group of thirty; ops reaches dave only after noon.
        let crowd: Vec<i64> = (100..130).collect();
        let mut many = nas().with_group(OPS, None, "ops", &crowd);
        many.people.extend(crowd.iter().map(|id| (*id, Person { name: format!("u{id}"), active: true })));
        let timed = nas().with_ops(Admin, &[], &[BOB]).with_row(DAVE, until(own(View, &[PI]), NOON)).stored();
        let had = nas().with_row(BOB, own(View, &[PI])).stored();
        let nobody = nas().with_group(LEADS, None, "leads", &[]).stored();
        let to_group = |group, level, accounts: &[i64]| Change::GroupShare { tunnel: NAS, group, by: ALICE, level, accounts: accounts.iter().copied().collect(), expires_at: None };
        let join = Change::Members { group: OPS, edit: MemberEdit::Delta { add: [DAVE].into(), remove: [].into() } };
        let (natlee, ci, notes) = ("telepy CLI (natlee-mbp, sign-in 41)", alice(Via::Token { name: "ci".into() }), alice(Via::App { name: "notes".into() }));
        let cases = [
            (nas(), cli("natlee-mbp", true), share(BOB), format!("{natlee} changed sharing with your account: bob on nas (VIEW: pi, until 2026-12-31 15:59 UTC). Not you? Revoke it on the API page.")),
            (
                had.clone(),
                cli("server-7", false),
                Change::End { tunnel: NAS, person: BOB },
                "telepy CLI (server-7, name not verified, sign-in 41) changed sharing with your account: bob on nas (no access any more). Not you? Revoke it on the API page.".into(),
            ),
            (
                many.stored(),
                ci,
                to_group(OPS, View, &[PI]),
                "API token \"ci\" changed sharing with your account: u100 on nas (VIEW: pi, through the group ops), u101 on nas (VIEW: pi, through the group ops), \
                 u102 on nas (VIEW: pi, through the group ops) and 27 more. Not you? Revoke it on the API page."
                    .into(),
            ),
            (nobody, notes, to_group(LEADS, Admin, &[]), "The app \"notes\" changed sharing with your account: the group leads on nas (ADMIN). Not you? Revoke it on the MCP page.".into()),
            // 核可一個申請：給的只到傍晚。/ A request approved: what it gives lasts until the evening.
            (
                had.clone(),
                cli("natlee-mbp", true),
                Change::Grant { request: 12, tunnel: NAS, person: BOB, by: ALICE, level: Some(Edit), accounts: [SU].into(), until: EVENING.into() },
                format!("{natlee} changed sharing with your account: bob on nas (EDIT: pi, root, until 2026-12-24 18:40 UTC). Not you? Revoke it on the API page."),
            ),
            (timed, cli("natlee-mbp", true), join, format!("{natlee} changed sharing with your account: dave on nas (from 2026-12-24 12:00 UTC: ADMIN, through the group ops). Not you? Revoke it on the API page.")),
        ];
        for (w, by, change, want) in cases {
            assert_eq!(said(&w, &by, change.clone()), Some(want), "{change:?}");
        }

        // 什麼都沒變、在網頁上做的、不是人做的：不說。/ Nothing changed, made on the web, or by nobody in particular: not told.
        let same = Change::Edit { tunnel: NAS, person: BOB, level: Some(View), accounts: Some([PI].into()), expires_at: Some(None) };
        let end = Change::End { tunnel: NAS, person: BOB };
        for (by, change) in [(cli("natlee-mbp", true), same), (alice(Via::Web), end.clone()), (Actor::directory("SCIM"), end.clone()), (Actor::time(), end.clone()), (alice(Via::Console), end)] {
            assert_eq!(said(&had, &by, change), None, "{by:?}");
        }
    }

    #[test]
    fn a_notice_carries_what_a_webhook_needs() {
        let one = after(&nas(), &cli("natlee-mbp", true), share(BOB)).expect("a notice");
        let bob = json!({ "tunnel": "nas", "user": "bob", "group": null, "permission": "view", "every_account": false, "accounts": ["pi"], "expires_at": "2026-12-31T15:59:00Z", "from": null });
        assert_eq!((one.person, one.tunnel), (ALICE, Some(NAS)));
        assert_eq!(one.data, json!({ "via": { "kind": "cli", "name": "natlee-mbp", "sign_in": 41, "verified": true }, "changes": [bob], "others": 0 }));

        // 一個群組分享了兩條通道：沒有哪一條可以當這則通知的通道。/ A group shared on two tunnels: neither of them is the notice's tunnel.
        let mut w = nas().with_ops(View, &[PI], &[BOB]);
        w.tunnels.insert(11, Tunnel { name: "web-01".into(), accounts: [(24, Account { name: "www".into(), owner: ROOT })].into(), ..w.tunnels[&NAS].clone() });
        w.shares.insert(45, Share { tunnel: 11, group: OPS, shared_by: ROOT, level: Admin, accounts: [].into(), expires_at: None });
        let two = after(&w.stored(), &alice(Via::Token { name: "ci".into() }), Change::Members { group: OPS, edit: MemberEdit::Delta { add: [ERIN].into(), remove: [].into() } }).expect("a notice");
        assert_eq!(two.tunnel, None);
        assert_eq!(two.data["via"], json!({ "kind": "token", "name": "ci" }));
        let on = |c: &Value| (c["tunnel"].clone(), c["user"].clone(), c["group"].clone(), c["permission"].clone(), c["every_account"].clone());
        let erin = |tunnel: &str, level: &str, every: bool| (json!(tunnel), json!("erin"), json!("ops"), json!(level), json!(every));
        assert_eq!(two.data["changes"].as_array().unwrap().iter().map(on).collect::<Vec<_>>(), [erin("nas", "view", false), erin("web-01", "admin", true)]);
    }
}
