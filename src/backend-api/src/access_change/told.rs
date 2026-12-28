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

/// 網頁上做的、自己發生的、通道 token 做的（那是身分，不是要通知的人），和什麼都沒改到的，就沒有這一則。
/// None for what was made on the web, happened by itself, was done by a tunnel token (an identity, nobody to tell), or changed nothing.
pub(super) fn told(before: &World, after: &World, lines: &[Line], changes: &[Change], by: &Actor) -> Option<Told> {
    let (via, page) = match &by.via {
        Via::Cli { host, sign_in, verified } => (json!({ "kind": "cli", "name": host, "sign_in": sign_in, "verified": verified }), "/tunnels/api"),
        Via::Token { name } => (json!({ "kind": "token", "name": name }), "/tunnels/api"),
        Via::App { name, sign_in } => (json!({ "kind": "app", "name": name, "sign_in": sign_in }), "/tunnels/mcp"),
        Via::Web | Via::TunnelToken { .. } | Via::Directory { .. } | Via::Time | Via::Console => return None,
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

/// 誰、在哪條通道、有什麼。只說一段：能做的事第一次跟原本不一樣的那一刻，落在改完之後的哪一段，就說那一段，從它開始（現在就是的話不必說）到下一次自己會變為止。
/// 所以只是拖得更久的，說的是變長的那一段，連它原本就有的前半；好幾個群組給的各到各的時候，合起來的這一段就只到先結束的那個為止。給的是哪個群組，看的也是不一樣的那一刻：
/// 同一段裡可以先後由不同的群組給，改到的是那一刻在給的。能做的事從頭到尾都一樣（只有自己那份分享的設定變了）的，說現在這一段。
/// Who, on which tunnel, and what they have. One stretch is told: of how things are to be, the one that holds at the first moment what they can do isn't what it was,
/// from where that stretch begins (left out when it is so now) until the next change that comes by itself. So where something merely lasts longer it is the stretch that got longer, the
/// part they had anyway included; and what several groups give together lasts, as such, only until the first of them is over. Which group gives it is looked at in that first moment as well:
/// one stretch can come from several groups in turn, and what changed is what gives it then. Where what they can do is the same throughout (only the settings of their own share changed), the present stretch is told.
fn entry(e: &Entry, before: &World, after: &World) -> Value {
    let label = |id: i64| after.groups.get(&id).or(before.groups.get(&id)).map(|g| g.label.clone());
    let differs = e.will.differs_from(&e.was, &before.now).unwrap_or(&before.now);
    let (from, until) = (e.will.since(differs), e.will.next_after(differs));
    let then = after.at(differs);
    let held = match e.who {
        Who::Person(person) => Held::by(&then, e.tunnel, person),
        Who::Group { share, .. } => Held::promised(&then, share),
    };
    let (user, group) = match e.who {
        Who::Person(id) => (Some(after.name(id)), held.as_ref().and_then(|h| h.group.clone())),
        Who::Group { group, .. } => (None, label(group)),
    };
    json!({
        "tunnel": after.tunnels.get(&e.tunnel).or(before.tunnels.get(&e.tunnel)).map(|t| &t.name),
        "user": user,
        "group": group,
        "permission": held.as_ref().map(|h| h.permission_type),
        "every_account": held.as_ref().is_some_and(|h| h.every_account),
        "accounts": held.as_ref().map(|h| h.accounts.as_slice()).unwrap_or_default(),
        "expires_at": until.map(db_to_iso_utc_z),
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
        let (natlee, ci, notes) = ("telepy CLI (natlee-mbp, sign-in 41)", alice(Via::Token { name: "ci".into() }), alice(Via::App { name: "notes".into(), sign_in: 44 }));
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
            (nobody, notes, to_group(LEADS, Admin, &[]), "The app \"notes\" (sign-in 44) changed sharing with your account: the group leads on nas (ADMIN). Not you? Revoke it on the MCP page.".into()),
            // 核可一個申請：給的只到傍晚。/ A request approved: what it gives lasts until the evening.
            (
                had.clone(),
                cli("natlee-mbp", true),
                Change::Grant { request: 12, tunnel: NAS, person: BOB, by: ALICE, level: Some(Edit), accounts: [SU].into(), until: EVENING.into() },
                format!("{natlee} changed sharing with your account: bob on nas (EDIT: pi, root, until 2026-12-24 18:40 UTC). Not you? Revoke it on the API page."),
            ),
            // 現在跟原本一樣，只有另一個群組結束之後才不同：不能說成「管理」到下禮拜。/ The same as before for now, and different only once another group's share is over: it isn't ADMIN until next week.
            (
                nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, Admin, &[], Some(EVENING)).with_group(LEADS, None, "leads", &[BOB]).stored(),
                cli("natlee-mbp", true),
                Change::GroupShare { tunnel: NAS, group: LEADS, by: ALICE, level: View, accounts: [PI].into(), expires_at: Some(NEXT_WEEK.into()) },
                format!("{natlee} changed sharing with your account: bob on nas (from 2026-12-24 18:40 UTC: VIEW: pi, until 2026-12-31 15:59 UTC, through the group leads). Not you? Revoke it on the API page."),
            ),
            // 兩個群組合成一列，各到各的時候：說的是現在這一段，到先結束的那個為止。/ Two groups make one row and end at different times: this first stretch is told, until the first of them is over.
            (
                nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, Edit, &[PI], Some(EVENING)).with_group(LEADS, None, "leads", &[BOB]).stored(),
                cli("natlee-mbp", true),
                Change::GroupShare { tunnel: NAS, group: LEADS, by: ALICE, level: View, accounts: [DEPLOY].into(), expires_at: Some(NEXT_WEEK.into()) },
                format!("{natlee} changed sharing with your account: bob on nas (EDIT: pi, deploy, until 2026-12-24 18:40 UTC, through the group ops). Not you? Revoke it on the API page."),
            ),
            // 只是期限變晚：現在說的就是全部，沒有「從什麼時候起」。/ Only a later end: what holds now says it all, with no "from when".
            (
                nas().with_row(BOB, until(own(View, &[PI]), NOON)).stored(),
                cli("natlee-mbp", true),
                Change::Edit { tunnel: NAS, person: BOB, level: None, accounts: None, expires_at: Some(Some(EVENING.into())) },
                format!("{natlee} changed sharing with your account: bob on nas (VIEW: pi, until 2026-12-24 18:40 UTC). Not you? Revoke it on the API page."),
            ),
            // 馬上就變少、晚上才在別的地方多一點：說的是現在這一段。/ Less right away, and a little more elsewhere tonight: what holds now is told.
            (
                nas().with_ops(View, &[PI, DEPLOY], &[BOB]).with_row(BOB, raised(own(View, &[PI]), Admin, EVENING)).stored(),
                cli("natlee-mbp", true),
                Change::Edit { tunnel: NAS, person: BOB, level: Some(Edit), accounts: Some([PI].into()), expires_at: Some(Some(NOON.into())) },
                format!("{natlee} changed sharing with your account: bob on nas (EDIT: pi, until 2026-12-24 12:00 UTC). Not you? Revoke it on the API page."),
            ),
            // 中午起先變少，之後才拖得比原本久：從第一次不一樣的中午說起，不能只說後面多出來的那一截。/ Less from noon on, and only later for longer than before: it is told from noon, where it first differs, and not from where there is more.
            (
                nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, Admin, &[], Some(NOON)).with_group(LEADS, None, "leads", &[BOB]).with_share(44, LEADS, ROOT, Edit, &[PI], Some(EVENING)).stored(),
                cli("natlee-mbp", true),
                Change::EditGroupShare { share: 44, level: Some(View), accounts: Some([PI].into()), expires_at: Some(Some(NEXT_WEEK.into())) },
                format!("{natlee} changed sharing with your account: bob on nas (from 2026-12-24 12:00 UTC: VIEW: pi, until 2026-12-31 15:59 UTC, through the group leads). Not you? Revoke it on the API page."),
            ),
            // 中間有一段是別的群組給的，改之前就是那樣：說的是真的變長的那一段，不是現在這一段。/ Another group's spell lies in between, as it did before: what is told is the stretch that got longer, not the one that holds now.
            (
                nas()
                    .with_group(OPS, None, "ops", &[BOB])
                    .with_share(OPS_SHARE, OPS, ROOT, Edit, &[PI], Some(NOON))
                    .with_group(LEADS, None, "leads", &[CAROL])
                    .with_share(44, LEADS, ROOT, Admin, &[], Some("2026-12-24 11:30:00.000000"))
                    .with_row(CAROL, until(own(View, &[]), "2026-12-24 11:00:00.000000"))
                    .with_night(Admin, &[], &[BOB])
                    .stored(),
                cli("natlee-mbp", true),
                Change::EditGroupShare { share: OPS_SHARE, level: None, accounts: None, expires_at: Some(Some(EVENING.into())) },
                format!("{natlee} changed sharing with your account: bob on nas (from 2026-12-24 11:30 UTC: EDIT: pi, until 2026-12-24 18:40 UTC, through the group ops). Not you? Revoke it on the API page."),
            ),
            // 能做的事一直一樣，給的群組中午換了一個，拖得更久的是後面那個：說的是它，不是中午就結束的那個。/ What they can do stays the same while another group takes over at noon, and it is that one that lasts longer: it is the one told, not the one that is over by noon.
            (
                nas()
                    .with_group(OPS, None, "ops", &[BOB])
                    .with_share(OPS_SHARE, OPS, ROOT, View, &[PI], Some(NOON))
                    .with_group(LEADS, None, "leads", &[CAROL])
                    .with_share(44, LEADS, ROOT, Admin, &[], None)
                    .with_row(CAROL, until(own(View, &[]), NOON))
                    .with_group(NIGHT, Some(CAROL), "night-shift", &[BOB])
                    .with_share(NIGHT_SHARE, NIGHT, CAROL, View, &[PI], Some("2026-12-24 15:00:00.000000"))
                    .stored(),
                cli("natlee-mbp", true),
                Change::EditGroupShare { share: NIGHT_SHARE, level: None, accounts: None, expires_at: Some(Some(EVENING.into())) },
                format!("{natlee} changed sharing with your account: bob on nas (VIEW: pi, until 2026-12-24 18:40 UTC, through the group night-shift). Not you? Revoke it on the API page."),
            ),
            // 期限提早，之後有一段什麼都沒有，暫停的群組要到下禮拜才又算數。/ An earlier end, then nothing for a while: a paused group counts again only next week.
            (
                nas().with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, until(own(View, &[]), NEXT_WEEK)).with_night(View, &[PI], &[BOB]).with_row(BOB, until(own(View, &[PI]), EVENING)).stored(),
                cli("natlee-mbp", true),
                Change::Edit { tunnel: NAS, person: BOB, level: None, accounts: None, expires_at: Some(Some(NOON.into())) },
                format!("{natlee} changed sharing with your account: bob on nas (from 2026-12-24 12:00 UTC: no access until 2026-12-31 15:59 UTC). Not you? Revoke it on the API page."),
            ),
            // 還沒有人的群組，期限提早：說的是中午起，不是現在還有的。/ A group nobody is in yet, with an earlier end: it is told from noon on, not what the share still gives now.
            (
                nas().with_group(LEADS, None, "leads", &[]).with_share(44, LEADS, ROOT, View, &[PI], None).stored(),
                cli("natlee-mbp", true),
                Change::EditGroupShare { share: 44, level: None, accounts: None, expires_at: Some(Some(NOON.into())) },
                format!("{natlee} changed sharing with your account: the group leads on nas (from 2026-12-24 12:00 UTC: no access any more). Not you? Revoke it on the API page."),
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
