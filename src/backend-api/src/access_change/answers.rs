//! 沒做成時怎麼回，「沒有自己的設定的話，群組還給什麼」，和「這樣改的話誰會多了、少了什麼」。
//! What is answered when a change was not made, what the groups would still give without settings of one's own, and who a
//! change would give something to or take something from.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::apply::{Change, Unfit};
use super::lines::{lines, Line, Shift};
use super::rules::Refusal;
use super::timeline::{Access, Accounts};
use super::words::{giver, what};
use super::world::{Group, Row, Tunnel, World};
use crate::auth::api_tokens::SHARE;
use crate::db::access_world::WriteError;
use crate::error::ApiError;
use crate::permissions::Permission;
use crate::util::{db_to_iso_utc_z, utc_minutes};

/// 為什麼沒做成。/ Why a change was not made.
#[derive(Debug)]
pub enum Stopped {
    /// 套不上去；路由大多有自己的說法。/ It does not fit; most routes have their own words for that.
    Unfit(Unfit),
    /// 規矩不讓做。/ The rules say no.
    Refused(ApiError),
    /// 壞了，什麼都沒改。/ Something broke and nothing changed.
    Failed(ApiError),
}

impl From<Unfit> for Stopped {
    fn from(why: Unfit) -> Self {
        Stopped::Unfit(why)
    }
}

impl From<ApiError> for Stopped {
    fn from(e: ApiError) -> Self {
        Stopped::Failed(e)
    }
}

impl From<sqlx::Error> for Stopped {
    fn from(e: sqlx::Error) -> Self {
        Stopped::Failed(e.into())
    }
}

impl From<WriteError> for Stopped {
    fn from(e: WriteError) -> Self {
        match e {
            WriteError::NotWaiting => Stopped::Unfit(Unfit::NotWaiting),
            WriteError::Db(e) => e.into(),
        }
    }
}

/// 路由沒有自己的說法時用的。/ For a route with no words of its own.
impl From<Stopped> for ApiError {
    fn from(why: Stopped) -> Self {
        let why = match why {
            Stopped::Refused(e) | Stopped::Failed(e) => return e,
            Stopped::Unfit(why) => why,
        };
        match why {
            Unfit::NoTunnel => ApiError::not_found("Tunnel not found"),
            Unfit::NoPerson => ApiError::not_found("User not found"),
            Unfit::Owner => ApiError::bad_request("Cannot share tunnel with its owner"),
            Unfit::NoShare => ApiError::not_found("Sharing not found"),
            Unfit::AlreadyShared => ApiError::bad_request("Tunnel already shared with this user"),
            Unfit::ViaGroup => coded(
                StatusCode::BAD_REQUEST,
                "via_group",
                "This access comes from a group. Change the group's share, or share with this person directly to set their access on its own.",
                vec![],
            ),
            Unfit::NoGroup => ApiError::not_found("Group not found"),
            Unfit::NoGroupShare => ApiError::not_found("Group share not found"),
            Unfit::GroupAlreadyShared => ApiError::field("group_id", "This tunnel is already shared with that group."),
            Unfit::NoAccount => ApiError::drf_not_found(),
            Unfit::NameTaken => ApiError::validation_list("This tunnel already has a login account of that name."),
            Unfit::NotWaiting => coded(StatusCode::CONFLICT, "already_decided", "Someone else decided this request first.", vec![]),
        }
    }
}

fn coded(status: StatusCode, code: &str, msg: impl Into<String>, more: Vec<(&str, Value)>) -> ApiError {
    let all = [("error", json!(msg.into())), ("code", json!(code))].into_iter().chain(more);
    ApiError::new(status, Value::Object(all.map(|(key, value)| (key.to_string(), value)).collect()))
}

/// 群組還給的那一筆。/ The row the groups still give.
struct Given<'w> {
    row: &'w Row,
    tunnel: &'w Tunnel,
    group_id: i64,
    group: &'w Group,
}

/// `then` = 那一刻的樣子。/ `then` = how things stand at that moment.
fn given(then: &World, tunnel: i64, person: i64) -> Option<Given<'_>> {
    let row = then.rows.get(&(tunnel, person))?;
    let (group_id, group) = giver(then, Some(row))?;
    Some(Given { row, tunnel: then.tunnels.get(&tunnel)?, group_id, group })
}

/// 沒有自己的設定的話，要看的那一刻。/ The moment to look at, without settings of their own.
struct Moment {
    then: World,
    /// 那一刻比本來多。/ More, at that moment, than there would have been.
    more: bool,
    /// 群組給的從什麼時候起是那樣；None = 馬上。跟「從什麼時候起比較多」不一樣：群組一直給同一份，等到對方本來暫時多的那些結束，
    /// 才變成比較多。/ Since when the groups give what they give then; None = at once. Not when it becomes more: the groups may
    /// give the same all along, and it only counts as more once something the person had for a while would have ended.
    from: Option<String>,
}

/// 沒有自己的設定的話（`after`），看變多的第一刻；沒有變多就看第一個有東西的時刻。
/// Without settings of their own (`after`), look at the first moment there is more, or else the first there is anything.
fn moment(before: &World, after: &World, tunnel: i64, person: i64) -> Option<Moment> {
    let (was, will) = (before.timeline(tunnel, person), after.timeline(tunnel, person));
    let more = will.more_from(&was, &after.now);
    let at = more.or_else(|| will.held_from(&after.now))?;
    Some(Moment { then: after.at(at), more: more.is_some(), from: will.since(at).map(Into::into) })
}

/// 現在把這個人自己的設定拿掉的話，群組給什麼；本來就是群組給的、或群組沒給 = None。
/// What the groups would give this person if their own settings went now; None when they have none, or no group gives anything.
pub fn without_own(now: &World, tunnel: i64, person: i64) -> Option<Value> {
    fallback(now, &now.apply(&[Change::End { tunnel, person }]).ok()?, tunnel, person)
}

/// 自己的分享到期的那一刻，群組給這個人什麼；沒有期限、沒有自己的分享，或那時候沒有群組給 = None。不能拿今天取消的結果來說：今天還給的群組，
/// 那時候可能也到期了。
/// What the groups give this person the moment their own share ends; None without an end or a share of their own, or when no
/// group gives anything by then. What stopping it today leaves would not do: a group that gives now may have ended by then.
pub fn after_end(now: &World, tunnel: i64, person: i64) -> Option<Value> {
    let end = now.rows.get(&(tunnel, person)).filter(|row| row.group_share.is_none())?.expires_at.as_deref()?;
    let lasting = now.apply(&[Change::Edit { tunnel, person, level: None, accounts: None, expires_at: Some(None) }]).ok()?;
    fallback(&lasting.at(end), &now.at(end), tunnel, person)
}

/// 沒有自己的設定時，這個人照群組會怎樣；群組沒給 = None。`before` = 現在，`after` = 沒有之後。`more` = 反而比現在多；
/// `from` = 不是馬上，是到那時候。/ What the groups would give this person without settings of their own; None = nothing.
/// `before` = now, `after` = once those are gone. `more` = more than now; `from` = not at once but from then on.
pub fn fallback(before: &World, after: &World, tunnel: i64, person: i64) -> Option<Value> {
    let look = moment(before, after, tunnel, person)?;
    let g = given(&look.then, tunnel, person)?;
    let every = g.row.level_now() == Permission::Admin;
    let accounts: Vec<&str> = g.row.accounts.keys().filter(|_| !every).filter_map(|a| Some(g.tunnel.accounts.get(a)?.name.as_str())).collect();
    Some(json!({
        "group": g.group.label,
        "group_id": g.group_id,
        "personal": g.group.maker.is_some(),
        "owner": g.group.maker.map(|by| after.name(by)),
        "permission_type": g.row.level_now().as_str(),
        "every_account": every,
        "accounts": accounts,
        "expires_at": g.row.expires_at.as_deref().map(db_to_iso_utc_z),
        "more": look.more,
        "from": look.from.as_deref().map(db_to_iso_utc_z),
    }))
}

/// 從 `now` 改成 `then` 的話，誰會多了、少了哪些通道，誰在同一條通道上的權限或帳號會變，和幾筆群組分享會結束。
/// Going from `now` to `then`: who gains and who loses which tunnels, whose level or accounts change on one they keep, and
/// how many group shares end.
pub(super) fn preview(now: &World, then: &World) -> Value {
    let lines = lines(now, then);
    let name = |l: &Line| now.tunnels.get(&l.tunnel).map(|t| t.name.as_str());
    let people = |tunnel: &dyn Fn(&Line) -> Option<Value>| {
        let mut found: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for l in &lines {
            if let Some(t) = tunnel(l) {
                found.entry(l.person).or_default().push(t);
            }
        }
        let person = |(id, tunnels)| json!({ "user_id": id, "username": now.name(id), "is_active": now.people.get(&id).is_some_and(|p| p.active), "tunnels": tunnels });
        found.into_iter().map(person).collect::<Vec<_>>()
    };
    let side = |shift: Shift| people(&|l| (l.shift() == shift).then(|| json!({ "id": l.tunnel, "name": name(l) })));
    let changed = people(&|l| {
        if matches!(l.shift(), Shift::Gained | Shift::Lost) {
            return None;
        }
        let more = l.will.more_from(&l.was, &now.now);
        let at = more.or_else(|| l.will.differs_from(&l.was, &now.now))?;
        let from = Some(at).filter(|at| *at > now.now.as_str()).map(db_to_iso_utc_z);
        Some(json!({ "id": l.tunnel, "name": name(l), "more": more.is_some(), "before": access(l.was.at(at)), "after": access(l.will.at(at)), "from": from }))
    });
    let ended = now.shares.keys().filter(|id| !then.shares.contains_key(id)).count();
    json!({ "gain": side(Shift::Gained), "lose": side(Shift::Lost), "changed": changed, "shares": ended })
}

/// 某一刻的存取；看不到這條通道的話，權限是 null。/ What is held at one moment; the level is null when the tunnel is out of sight.
fn access(a: &Access) -> Value {
    let (every, names) = match &a.accounts {
        Accounts::Every => (true, Vec::new()),
        Accounts::Named(names) => (false, names.iter().collect()),
    };
    json!({ "permission_type": a.level.map(Permission::as_str), "every_account": every, "accounts": names })
}

/// 規矩不讓做時怎麼回。`link` 把網頁裡的路徑變成完整的網址（知道這個網站在哪裡的話）。
/// The answer when the rules say no. `link` turns a path in the web app into a full address, when the site knows its own.
pub(super) fn refusal(no: &Refusal, before: &World, after: &World, link: &dyn Fn(&str) -> Option<String>) -> ApiError {
    let nas = |id: &i64| after.tunnels.get(id).map(|t| t.name.as_str()).unwrap_or_default();
    match no {
        Refusal::AskFirst { tunnel } => coded(StatusCode::FORBIDDEN, "step_up_required", format!("\"{}\" asks you to confirm it's you before anyone gets more access to it.", nas(tunnel)), vec![]),
        Refusal::NotFromHere { tunnel } => {
            let path = format!("/tunnels/{tunnel}?tab=access");
            let link = link(&path).unwrap_or(path);
            let msg = format!("\"{}\" asks for a confirmation before anyone gets more access to it, and only the web app can ask you for one: {link}", nas(tunnel));
            coded(StatusCode::FORBIDDEN, "step_up_refused", msg, vec![("link", json!(link))])
        }
        Refusal::NotAManager { .. } => ApiError::forbidden("You do not have permission to manage sharing for this tunnel"),
        Refusal::MayNotShare { tunnel } => {
            let msg = format!("Someone would get more access to \"{}\" by this, and this token was not given the `{SHARE}` scope.", nas(tunnel));
            coded(StatusCode::FORBIDDEN, "token_scope", msg, vec![("scope", json!(SHARE))])
        }
        Refusal::SwitchedOff => crate::auth::extractor::inactive(),
        Refusal::SayBackToGroup(line) | Refusal::LeavingGivesMore(line) => {
            let look = moment(before, after, line.tunnel, line.person);
            let g = look.as_ref().and_then(|look| given(&look.then, line.tunnel, line.person));
            let (group, group_id, personal) = g.as_ref().map_or((String::new(), None, false), |g| (g.group.label.clone(), Some(g.group_id), g.group.maker.is_some()));
            let from = look.as_ref().and_then(|look| look.from.as_deref()).map(|at| format!(" from {}", utc_minutes(at))).unwrap_or_default();
            let gives = format!("the group \"{group}\" gives {}{from}", g.as_ref().map(|g| what(g.row, g.tunnel)).unwrap_or_default());
            let now = fallback(before, after, line.tunnel, line.person);
            let about = vec![("group", json!(group)), ("group_id", json!(group_id)), ("personal", json!(personal)), ("now", json!(now))];
            if matches!(no, Refusal::LeavingGivesMore(_)) {
                let instead = if personal { "Leave the group instead" } else { "An admin can take you out of the group" };
                let msg = format!("Leaving would give you more: {gives}. {instead}, or whoever manages \"{}\" can stop sharing it with the group.", nas(&line.tunnel));
                return coded(StatusCode::CONFLICT, "leave_gives_more", msg, about);
            }
            let msg = format!("Without a share of their own, {} gets more: {gives}. To do it anyway, add back_to_group=true.", after.name(line.person));
            coded(StatusCode::CONFLICT, "back_to_group", msg, about)
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::{json, Value};

    use super::super::actor::{Actor, Via};
    use super::super::apply::{Change, MemberEdit, Unfit};
    use super::super::lines::lines;
    use super::super::rules::judge;
    use super::super::rules::tests::busy;
    use super::super::samples::*;
    use super::super::world::World;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    fn end(person: i64) -> Change {
        Change::End { tunnel: NAS, person }
    }
    /// 拿掉自己的設定之後，群組還給什麼。/ What the groups still give once someone's own share is gone.
    fn without(w: &World, person: i64) -> Option<Value> {
        fallback(w, &w.apply(&[end(person)]).unwrap(), NAS, person)
    }

    #[test]
    fn what_the_groups_give_without_a_share_of_ones_own() {
        let ops = |more: bool, gives: Value| {
            let mut all = json!({ "group": "ops", "group_id": OPS, "personal": false, "owner": null, "every_account": false, "accounts": [], "expires_at": null, "more": more, "from": null });
            all.as_object_mut().unwrap().extend(gives.as_object().unwrap().clone());
            Some(all)
        };
        let bob = |w: World| without(&w.with_row(BOB, own(View, &[PI])).stored(), BOB);
        assert_eq!(bob(nas()), None, "no group gives anything");
        assert_eq!(bob(nas().with_ops(View, &[PI], &[BOB])), ops(false, json!({ "permission_type": "view", "accounts": ["pi"] })), "the same");
        assert_eq!(bob(nas().with_ops(Edit, &[SU, PI], &[BOB])), ops(true, json!({ "permission_type": "edit", "accounts": ["pi", "root"] })), "more");
        assert_eq!(bob(nas().with_ops(Admin, &[PI], &[BOB])), ops(true, json!({ "permission_type": "admin", "every_account": true })), "every account, so none is named");
        let ends = nas().with_group(DAY, Some(ALICE), "day-shift", &[BOB]).with_share(DAY_SHARE, DAY, ALICE, View, &[], Some("2026-12-31 15:59:00.000000"));
        let personal = json!({ "group": "day-shift", "group_id": DAY, "personal": true, "owner": "alice", "permission_type": "view", "expires_at": "2026-12-31T15:59:00Z" });
        assert_eq!(bob(ends.with_row(ALICE, own(Admin, &[]))), ops(false, personal), "a personal group's, with an end");
    }

    #[test]
    fn a_preview_says_who_gains_and_who_loses_which_tunnels() {
        // bob 有自己的分享，群組怎麼改都還有。erin 靠 carol 的群組，它只在 ops 讓 carol 當「管理」時算數。frank 的帳號停用了。
        // bob has a share of their own and keeps the tunnel whatever groups do. erin has it through carol's group, which counts
        // only while ops makes carol ADMIN. frank's account is off.
        let mut w = nas().with_ops(Admin, &[], &[BOB, CAROL, DAVE]).with_night(View, &[], &[ERIN]).with_row(BOB, own(View, &[]));
        w.people.get_mut(&FRANK).unwrap().active = false;
        let w = w.stored();
        let person = |id: i64, name: &str, active: bool| json!({ "user_id": id, "username": name, "is_active": active, "tunnels": [{ "id": NAS, "name": "nas" }] });
        let (carol, dave, erin) = (person(CAROL, "carol", true), person(DAVE, "dave", true), person(ERIN, "erin", true));
        let members = |all: &[i64]| Change::Members { group: OPS, edit: MemberEdit::Exactly(all.iter().copied().collect()) };
        let cases = [
            (members(&[CAROL, FRANK]), json!({ "gain": [person(FRANK, "frank", false)], "lose": [&dave], "changed": [], "shares": 0 })),
            (members(&[DAVE]), json!({ "gain": [], "lose": [&carol, &erin], "changed": [], "shares": 0 })),
            (Change::DeleteGroup { group: OPS }, json!({ "gain": [], "lose": [&carol, &dave, &erin], "changed": [], "shares": 1 })),
        ];
        for (change, want) in cases {
            assert_eq!(preview(&w, &w.apply(std::slice::from_ref(&change)).unwrap()), want, "{change:?}");
        }
    }

    #[test]
    fn a_preview_says_whose_access_changes_on_a_tunnel_they_keep() {
        // ops 給檢視，leads 給「管理」。bob 自己的分享中午到期，之後才輪到群組。
        // ops gives view, leads gives ADMIN. bob's own share ends at noon, and only then do groups count.
        let w = nas()
            .with_ops(View, &[PI], &[DAVE, FRANK])
            .with_group(LEADS, None, "leads", &[FRANK])
            .with_share(44, LEADS, ROOT, Admin, &[], None)
            .with_row(BOB, until(own(Edit, &[SU]), NOON))
            .stored();
        let leads = |all: &[i64]| preview(&w, &w.apply(&[Change::Members { group: LEADS, edit: MemberEdit::Exactly(all.iter().copied().collect()) }]).unwrap());
        let access = |level: Value, every: bool, accounts: &[&str]| json!({ "permission_type": level, "every_account": every, "accounts": accounts });
        let (all, pi, nothing) = (access(json!("admin"), true, &[]), access(json!("view"), false, &["pi"]), access(Value::Null, false, &[]));
        let who = |id: i64, name: &str, more: bool, before: &Value, after: &Value, from: Value| {
            json!({ "user_id": id, "username": name, "is_active": true, "tunnels": [{ "id": NAS, "name": "nas", "more": more, "before": before, "after": after, "from": from }] })
        };
        let changed = [
            who(BOB, "bob", true, &nothing, &all, json!(db_to_iso_utc_z(NOON))),
            who(DAVE, "dave", true, &pi, &all, Value::Null),
            who(FRANK, "frank", false, &all, &pi, Value::Null),
        ];
        assert_eq!(leads(&[BOB, DAVE]), json!({ "gain": [], "lose": [], "changed": changed, "shares": 0 }));
        assert_eq!(leads(&[FRANK])["changed"], json!([]), "the same members");
    }

    #[test]
    fn a_refusal_says_why_and_what_to_do_instead() {
        let w = busy();
        let alice = |via: Via| Actor { via, ..Actor::web(ALICE, "alice") };
        let grace = Actor { person: Some((GRACE, "grace".into())), ..alice(Via::Web) };
        let dave = Actor { person: Some((DAVE, "dave".into())), ..alice(Via::Web) };
        let more = Change::Edit { tunnel: NAS, person: BOB, level: Some(Edit), accounts: None, expires_at: None };
        let site = |path: &str| Some(format!("https://telepy.example.com{path}"));
        let answer = |by: &Actor, change: &Change, link: &dyn Fn(&str) -> Option<String>| {
            let after = w.apply(std::slice::from_ref(change)).unwrap();
            let no = judge(&w, &after, &lines(&w, &after), by, std::slice::from_ref(change), false).unwrap();
            let e = refusal(&no, &w, &after, link);
            (e.status, e.body)
        };
        let token = alice(Via::Token { name: "ci".into() });
        let labels = Actor { may_share: false, ..token.clone() };
        let cases = [
            (answer(&alice(Via::Web), &more, &site), StatusCode::FORBIDDEN, json!({ "code": "step_up_required", "error": "\"nas\" asks you to confirm it's you before anyone gets more access to it." })),
            (
                answer(&token, &more, &site),
                StatusCode::FORBIDDEN,
                json!({ "code": "step_up_refused", "link": "https://telepy.example.com/tunnels/10?tab=access",
                        "error": "\"nas\" asks for a confirmation before anyone gets more access to it, and only the web app can ask you for one: https://telepy.example.com/tunnels/10?tab=access" }),
            ),
            (
                answer(&token, &more, &|_| None),
                StatusCode::FORBIDDEN,
                json!({ "code": "step_up_refused", "link": "/tunnels/10?tab=access",
                        "error": "\"nas\" asks for a confirmation before anyone gets more access to it, and only the web app can ask you for one: /tunnels/10?tab=access" }),
            ),
            (
                answer(&alice(Via::Web), &end(GRACE), &site),
                StatusCode::CONFLICT,
                json!({ "code": "back_to_group", "group": "ops", "group_id": OPS, "personal": false, "now": without(&w, GRACE),
                        "error": "Without a share of their own, grace gets more: the group \"ops\" gives view, accounts pi. To do it anyway, add back_to_group=true." }),
            ),
            (
                answer(&grace, &end(GRACE), &site),
                StatusCode::CONFLICT,
                json!({ "code": "leave_gives_more", "group": "ops", "group_id": OPS, "personal": false, "now": without(&w, GRACE),
                        "error": "Leaving would give you more: the group \"ops\" gives view, accounts pi. An admin can take you out of the group, or whoever manages \"nas\" can stop sharing it with the group." }),
            ),
            (answer(&dave, &more, &site), StatusCode::FORBIDDEN, json!({ "error": "You do not have permission to manage sharing for this tunnel" })),
            (
                answer(&labels, &more, &site),
                StatusCode::FORBIDDEN,
                json!({ "code": "token_scope", "scope": "tunnels:share", "error": "Someone would get more access to \"nas\" by this, and this token was not given the `tunnels:share` scope." }),
            ),
        ];
        for ((status, body), want, json) in cases {
            assert_eq!((status, body), (want, json));
        }
    }

    #[test]
    fn someone_in_a_personal_group_is_told_they_can_leave_it() {
        let w = nas().with_row(ALICE, own(Admin, &[])).with_row(BOB, own(View, &[])).with_group(DAY, Some(ALICE), "day-shift", &[BOB]).with_share(DAY_SHARE, DAY, ALICE, View, &[PI], None).stored();
        let after = w.apply(&[end(BOB)]).unwrap();
        let bob = Actor::web(BOB, "bob");
        let no = judge(&w, &after, &lines(&w, &after), &bob, &[end(BOB)], false).unwrap();
        let e = refusal(&no, &w, &after, &|_| None);
        assert_eq!((&e.body["personal"], &e.body["now"]["owner"]), (&json!(true), &json!("alice")));
        assert_eq!(e.body["error"], "Leaving would give you more: the group \"day-shift\" gives view, accounts pi. Leave the group instead, or whoever manages \"nas\" can stop sharing it with the group.");
    }

    #[test]
    fn what_the_groups_give_only_later_says_from_when() {
        // carol 自己的（檢視）中午到期，之後 ops 讓對方變成「管理」，night-shift 這個個人群組才開始算數。
        // carol's own share (view) ends at noon; from then on ops makes them ADMIN, and only then their personal group night-shift counts.
        let w = nas().with_row(CAROL, until(own(View, &[]), NOON)).with_ops(Admin, &[], &[CAROL]).with_night(View, &[PI], &[ERIN]).with_row(ERIN, own(View, &[])).stored();
        let erin = without(&w, ERIN).unwrap();
        let noon = json!(db_to_iso_utc_z(NOON));
        assert_eq!((&erin["group"], &erin["accounts"], &erin["more"], &erin["from"]), (&json!("night-shift"), &json!(["pi"]), &json!(true), &noon));
        let alice = Actor::web(ROOT, "root");
        let after = w.apply(&[end(ERIN)]).unwrap();
        let no = judge(&w, &after, &lines(&w, &after), &alice, &[end(ERIN)], false).unwrap();
        let e = refusal(&no, &w, &after, &|_| None);
        let why = format!("Without a share of their own, erin gets more: the group \"night-shift\" gives view, accounts pi from {}. To do it anyway, add back_to_group=true.", utc_minutes(NOON));
        assert_eq!((&e.body["error"], &e.body["now"]), (&json!(why), &erin));
    }

    #[test]
    fn what_a_group_gives_at_once_is_not_said_to_start_later() {
        // bob 暫時是「管理」到中午，ops 一直給「編輯」：中午以後才算變多，但取消的那一刻就照群組的了。
        // bob is ADMIN until noon and ops gives edit all along: more only from noon on, yet they go by the group at once.
        let w = nas().with_row(BOB, raised(own(View, &[PI]), Admin, NOON)).with_ops(Edit, &[PI], &[BOB]).stored();
        let gives = without(&w, BOB).unwrap();
        assert_eq!((&gives["permission_type"], &gives["more"], &gives["from"]), (&json!("edit"), &json!(true), &Value::Null));
    }

    #[test]
    fn a_change_that_does_not_fit_has_an_answer() {
        let cases = [
            (Unfit::NoTunnel, 404, json!({ "error": "Tunnel not found" })),
            (Unfit::NoPerson, 404, json!({ "error": "User not found" })),
            (Unfit::Owner, 400, json!({ "error": "Cannot share tunnel with its owner" })),
            (Unfit::NoShare, 404, json!({ "error": "Sharing not found" })),
            (Unfit::AlreadyShared, 400, json!({ "error": "Tunnel already shared with this user" })),
            (Unfit::ViaGroup, 400, json!({ "error": "This access comes from a group. Change the group's share, or share with this person directly to set their access on its own.", "code": "via_group" })),
            (Unfit::NoGroup, 404, json!({ "error": "Group not found" })),
            (Unfit::NoGroupShare, 404, json!({ "error": "Group share not found" })),
            (Unfit::GroupAlreadyShared, 400, json!({ "group_id": ["This tunnel is already shared with that group."] })),
            (Unfit::NoAccount, 404, json!({ "detail": "Not found." })),
            (Unfit::NameTaken, 400, json!(["This tunnel already has a login account of that name."])),
            (Unfit::NotWaiting, 409, json!({ "error": "Someone else decided this request first.", "code": "already_decided" })),
        ];
        for (why, status, body) in cases {
            let e = ApiError::from(Stopped::Unfit(why));
            assert_eq!((e.status.as_u16(), e.body), (status, body), "{why:?}");
        }
        let e = ApiError::from(Stopped::Refused(ApiError::forbidden("no")));
        assert_eq!(e.body, json!({ "error": "no" }));
    }
}
