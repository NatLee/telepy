//! 沒做成時怎麼回，「沒有自己的設定的話，群組還給什麼」，和「這樣改的話誰會多了、少了什麼」。
//! What is answered when a change was not made, what the groups would still give without settings of one's own, and who a
//! change would give something to or take something from.

use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::apply::{Change, Unfit};
use super::held::Held;
use super::lines::{lines, Line, Shift};
use super::only::Beyond;
use super::rules::Refusal;
use super::steps::{one, steps, Reader};
use super::timeline::{Access, Accounts, Timeline};
use super::words::{giver, what};
use super::world::{Group, Row, Tunnel, World};
use crate::auth::api_tokens::SHARE;
use crate::db::access_world::WriteError;
use crate::error::ApiError;
use crate::permissions::Permission;
use crate::util::{db_to_iso_utc_z, utc_minutes, JsonAt};

/// 為什麼沒做成。/ Why a change was not made.
#[derive(Debug)]
pub enum Stopped {
    /// 套不上去；路由大多有自己的說法。/ It does not fit; most routes have their own words for that.
    Unfit(Unfit),
    /// 規矩不讓做，或清單已經不是看過的那一份。/ The rules say no, or the list is no longer the one that was seen.
    Refused(ApiError),
    /// 做出來不會是說的那樣（[`super::Ask::only`]）；`web_only` = 有人會在要先確認是本人的通道上多了什麼，所以人自己做也只能到網頁。
    /// It would not come out as said ([`super::Ask::only`]); `web_only` = somebody would get more on a tunnel that asks people to confirm it's them, so that the person themselves can do it on the web only.
    Beyond { why: Beyond, web_only: bool },
    /// 只是問問：這就是回答，什麼都沒做。/ It was only asked: this is the answer, and nothing was done.
    Told(Value),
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
            WriteError::Unfit(why) => why.into(),
            WriteError::Db(e) => e.into(),
        }
    }
}

/// 路由沒有自己的說法時用的。/ For a route with no words of its own.
impl From<Stopped> for ApiError {
    fn from(why: Stopped) -> Self {
        let why = match why {
            Stopped::Told(answer) => return ApiError::told(answer),
            Stopped::Refused(e) | Stopped::Failed(e) => return e,
            Stopped::Beyond { .. } => return coded(StatusCode::CONFLICT, "beyond", "It would not come out as it was said, so nothing was done.", vec![]),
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
            Unfit::Over => ApiError::field("expires_at", crate::expiry::NOT_AHEAD),
            Unfit::NameTaken => ApiError::validation_list("This tunnel already has a login account of that name."),
            Unfit::NotWaiting => coded(StatusCode::CONFLICT, "already_decided", "Someone else decided this request first.", vec![]),
            Unfit::LastAdministrator => last_admin(),
        }
    }
}

/// 最後一位管理員不能停用，也不能不當管理員：網站會沒有人管。/ The last administrator can't be switched off or lose the role: nobody would be left to run the site.
pub fn last_admin() -> ApiError {
    coded(StatusCode::CONFLICT, "last_admin", "This is the only administrator left, so nothing was changed. Make someone else an administrator first.", vec![])
}

pub(super) fn coded(status: StatusCode, code: &str, msg: impl Into<String>, more: Vec<(&str, Value)>) -> ApiError {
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

/// 名單上一個人的那一列之後會怎樣。/ What becomes of somebody's row on the list.
#[derive(Debug, PartialEq)]
pub struct Outlook {
    /// 到哪一刻就什麼都沒有了；None = 不會自己結束。/ The moment there is nothing left; None = it doesn't end by itself.
    pub ends: Option<String>,
    /// 那一列不再是那樣之後，群組給什麼。`from` = 從哪一刻起；自己的分享到期就馬上接著的話是 null。
    /// What the groups give once the row is no longer so. `from` = from which moment on; null when it follows at once on the end of their own share.
    pub after: Option<Value>,
    /// 之後的每一次改變（`{ from, held }`）：從哪一刻起、那時有什麼，null 就是什麼都沒有了。上面兩格說的都在裡面；它們留給 3.2 以前的 `telepy`。
    /// Every later change (`{ from, held }`): since when, and what is held then, null for nothing. It has all that the two above say; those stay for a `telepy` up to 3.2.
    pub ahead: Vec<Value>,
}

/// 一條通道的名單上，每一列之後會怎樣。/ What becomes of every row of a tunnel's list.
pub fn outlook(now: &World, tunnel: i64) -> BTreeMap<i64, Outlook> {
    let Some(on) = now.tunnels.get(&tunnel) else { return BTreeMap::new() };
    let mut lines = now.timelines(tunnel);
    let rows = now.rows.range((tunnel, i64::MIN)..=(tunnel, i64::MAX));
    // 每個時刻只推算一次。/ Each moment is worked out once.
    let mut then: BTreeMap<String, World> = BTreeMap::new();
    let one = |(&(_, person), row): (&(i64, i64), &Row)| {
        let line = lines.remove(&person).unwrap_or_else(Timeline::nothing);
        let own = row.group_share.is_none();
        let (ends, after) = if own { (row.expires_at.clone(), after_end(now, tunnel, person)) } else { through_groups(now, (tunnel, person), &line, |moment| row.alone(moment).access(on)) };
        // 自己的分享到期、群組還給一樣的：能做的事沒變，那一列卻換成群組的了，所以也算一次。
        // Their own share ends and a group gives the same: nothing changes in what they can do, yet the row turns into the group's, so it counts as well.
        let turns: BTreeSet<&str> = line.later.iter().map(|(at, _)| at.as_str()).chain(row.expires_at.as_deref().filter(|_| own)).collect();
        let step = |at: &str| {
            let then = then.entry(at.to_string()).or_insert_with(|| now.at(at));
            json!({ "from": db_to_iso_utc_z(at), "held": Held::by(then, tunnel, person) })
        };
        (person, Outlook { ends, after, ahead: turns.into_iter().map(step).collect() })
    };
    rows.map(one).collect()
}

/// 經由群組的一列：好幾個群組一起給的，先到期的那個結束之後就少了；個人群組的，建的人不再管這條通道時就停了。`alone` = 這一列自己走到
/// 那一刻的樣子（核准給一陣子的到期了，名單上寫著）：跟它不一樣的第一刻，才是群組變了。
/// A row that comes through groups: of what several give together, the part of the first one to end goes with it; and a personal group's stops
/// once its maker no longer manages the tunnel. `alone` = what the row by itself comes to by a moment (what was approved for a while has ended,
/// which the list says): the first moment that differs from it is when the groups' part changed.
fn through_groups(now: &World, (tunnel, person): (i64, i64), line: &Timeline, alone: impl Fn(&str) -> Access) -> (Option<String>, Option<Value>) {
    let changed = || line.later.iter().skip_while(|(at, has)| *has == alone(at));
    let left = changed().find(|(_, has)| !has.is_none()).and_then(|(at, has)| by_group(&now.at(at), (tunnel, person), has.more_than(&alone(at)), Some(at)));
    (changed().find(|(_, has)| has.is_none()).map(|(at, _)| at.clone()), left)
}

/// 自己的分享到期之後，群組給這個人什麼：第一段有東西的時候。`from` = 從哪一刻起，null = 到期的那一刻就接著；沒有期限、沒有自己的分享，或
/// 從那時候起一直都沒有群組給 = None。不能拿今天取消的結果來說：今天還給的群組，那時候可能也到期了。也不挑給得比較多的那一段（`moment` 是
/// 為了問「取消會不會反而變多」）：在那之前就進得來的話，說成從那時候起，等於說中間進不來。
/// What the groups give this person once their own share has ended: the first stretch with anything. `from` = since which moment, null = right on
/// the end; None without an end or a share of their own, or when no group gives anything from then on. What stopping it today leaves would not do:
/// a group that gives now may have ended by then. Nor the stretch that gives more (`moment` answers "does taking it away give more"): when they
/// get in before that already, "from then on" would say they are out in between.
fn after_end(now: &World, tunnel: i64, person: i64) -> Option<Value> {
    let end = now.rows.get(&(tunnel, person)).filter(|row| row.group_share.is_none())?.expires_at.as_deref()?;
    let over = now.at(end);
    let will = over.timeline(tunnel, person);
    let at = will.held_from(&over.now)?;
    let lasting = now.apply(&[Change::Edit { tunnel, person, level: None, accounts: None, expires_at: Some(None) }]).ok()?.timeline(tunnel, person);
    by_group(&over.at(at), (tunnel, person), will.at(at).more_than(lasting.at(at)), will.since(at))
}

/// `then` 那一刻群組給這個人什麼，加上是不是比本來多、從什麼時候起；那時候不是群組給的 = None。
/// What a group gives this person at the moment of `then`, with whether that is more than it would have been and since when; None when no group gives it.
fn by_group(then: &World, (tunnel, person): (i64, i64), more: bool, from: Option<&str>) -> Option<Value> {
    let mut gives = json!(Held::by(then, tunnel, person).filter(|held| held.group.is_some())?);
    gives.put("more", json!(more));
    gives.put("from", json!(from.map(db_to_iso_utc_z)));
    Some(gives)
}

/// 沒有自己的設定時，這個人照群組會怎樣；群組沒給 = None。`before` = 現在，`after` = 沒有之後。`more` = 反而比現在多；
/// `from` = 不是馬上，是到那時候。/ What the groups would give this person without settings of their own; None = nothing.
/// `before` = now, `after` = once those are gone. `more` = more than now; `from` = not at once but from then on.
pub fn fallback(before: &World, after: &World, tunnel: i64, person: i64) -> Option<Value> {
    let look = moment(before, after, tunnel, person)?;
    by_group(&look.then, (tunnel, person), look.more, look.from.as_deref())
}

/// 從 `now` 改成 `then` 的話，誰會多了、少了哪些通道，誰在同一條通道上的權限或帳號會變，和幾筆群組分享會結束。
/// Going from `now` to `then`: who gains and who loses which tunnels, whose level or accounts change on one they keep, and
/// how many group shares end. `me`: see [`Reader`].
pub(super) fn preview(now: &World, then: &World, me: Option<i64>) -> Value {
    let lines = lines(now, then);
    let mut reader = Reader::new(now, me);
    let name = |l: &Line| now.tunnels.get(&l.tunnel).map(|t| t.name.as_str());
    let people = |tunnel: &mut dyn FnMut(&Line) -> Option<Value>| {
        let mut found: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for l in &lines {
            if let Some(t) = tunnel(l) {
                found.entry(l.person).or_default().push(t);
            }
        }
        let person = |(id, tunnels)| json!({ "user_id": id, "username": now.name(id), "is_active": now.people.get(&id).is_some_and(|p| p.active), "tunnels": tunnels });
        found.into_iter().map(person).collect::<Vec<_>>()
    };
    let side = |shift: Shift| people(&mut |l| (l.shift() == shift).then(|| json!({ "id": l.tunnel, "name": name(l) })));
    let changed = people(&mut |l| {
        if matches!(l.shift(), Shift::Gained | Shift::Lost) {
            return None;
        }
        let steps = steps(&l.was, &l.will, &now.now, |at| (access(l.was.at(at)), access(l.will.at(at))));
        let told = one(&steps)?;
        let every_moment = reader.hears_all(l.tunnel, Some(l.person)).then_some(&steps);
        Some(json!({ "id": l.tunnel, "name": name(l), "more": told.more, "before": told.before, "after": told.after, "from": told.from, "steps": every_moment }))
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
        Refusal::SharingOff => crate::features::disabled_error(crate::features::Feature::TunnelsShare),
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
            assert_eq!(preview(&w, &w.apply(std::slice::from_ref(&change)).unwrap(), None), want, "{change:?}");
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
        let leads = |all: &[i64]| preview(&w, &w.apply(&[Change::Members { group: LEADS, edit: MemberEdit::Exactly(all.iter().copied().collect()) }]).unwrap(), None);
        let access = |level: Value, every: bool, accounts: &[&str]| json!({ "permission_type": level, "every_account": every, "accounts": accounts });
        let (all, pi, nothing) = (access(json!("admin"), true, &[]), access(json!("view"), false, &["pi"]), access(Value::Null, false, &[]));
        let who = |id: i64, name: &str, more: bool, before: &Value, after: &Value, from: Value, steps: Value| {
            json!({ "user_id": id, "username": name, "is_active": true, "tunnels": [{ "id": NAS, "name": "nas", "more": more, "before": before, "after": after, "from": from, "steps": steps }] })
        };
        let noon = json!(db_to_iso_utc_z(NOON));
        let step = |from: &Value, before: &Value, after: &Value, more: bool| json!({ "from": from, "before": before, "after": after, "more": more });
        let (now, own) = (Value::Null, access(json!("edit"), false, &["root"]));
        // 每一刻都有，第一個是現在：bob 要到中午才不同。/ Every moment is there, the first is now: for bob it differs only from noon on.
        let changed = [
            who(BOB, "bob", true, &nothing, &all, noon.clone(), json!([step(&now, &own, &own, false), step(&noon, &nothing, &all, true)])),
            who(DAVE, "dave", true, &pi, &all, Value::Null, json!([step(&now, &pi, &all, true)])),
            who(FRANK, "frank", false, &all, &pi, Value::Null, json!([step(&now, &all, &pi, false)])),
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
            let no = judge(&w, &after, &lines(&w, &after), by, std::slice::from_ref(change), false, true).unwrap();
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
        // 沒說是哪條通道、哪個人：這是這個人自己的事。/ No tunnel and nobody is named: it is about this person alone.
        let e = refusal(&Refusal::SharingOff, &w, &w, &site);
        let why = "Sharing tunnels is turned off for your account: you can make a share smaller, stop it, and take people out of your groups, but you can't give anybody more. Ask an administrator if you need it.";
        assert_eq!((e.status, e.body), (StatusCode::FORBIDDEN, json!({ "code": "feature_disabled", "feature": "tunnels.share", "error": why })));
    }

    #[test]
    fn someone_in_a_personal_group_is_told_they_can_leave_it() {
        let w = nas().with_row(ALICE, own(Admin, &[])).with_row(BOB, own(View, &[])).with_group(DAY, Some(ALICE), "day-shift", &[BOB]).with_share(DAY_SHARE, DAY, ALICE, View, &[PI], None).stored();
        let after = w.apply(&[end(BOB)]).unwrap();
        let bob = Actor::web(BOB, "bob");
        let no = judge(&w, &after, &lines(&w, &after), &bob, &[end(BOB)], false, true).unwrap();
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
        let no = judge(&w, &after, &lines(&w, &after), &alice, &[end(ERIN)], false, true).unwrap();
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

    /// 名單上經由群組的一列：到哪一刻就什麼都沒有了，和它第一次不再是那樣時還剩什麼。核准給對方一陣子的，那一列自己寫著什麼時候結束，不算。
    /// A row of the list that comes through groups: when there is nothing left, and what is left the first time it is no longer so. What was approved for a while says its own end in that row and doesn't count.
    #[test]
    fn a_row_through_groups_says_until_when_it_is_so_and_what_is_left_then() {
        let two = |ends: Option<&str>| nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, Edit, &[PI], Some(NOON)).with_group(LEADS, None, "leads", &[BOB]).with_share(44, LEADS, ROOT, View, &[SU], ends);
        let sample = |name: &str| samples().into_iter().find(|(what, _)| *what == name).unwrap().1;
        let for_a_while = |w: World, change: &dyn Fn(Row) -> Row| {
            let mut w = w.stored();
            let row = w.rows.remove(&(NAS, BOB)).map(change).unwrap();
            w.rows.insert((NAS, BOB), row);
            w
        };
        let left = |(group, id): (&str, i64), accounts: &[&str], ends: Option<&str>, more: bool, from: &str| {
            let owner = if id == NIGHT { json!("carol") } else { Value::Null };
            json!({ "group": group, "group_id": id, "personal": id == NIGHT, "owner": owner, "permission_type": "view", "every_account": false, "accounts": accounts, "expires_at": ends.map(db_to_iso_utc_z), "more": more, "from": db_to_iso_utc_z(from) })
        };
        let leads = ("leads", LEADS);
        let cases = [
            ("one group, no end", nas().with_ops(View, &[PI], &[BOB]), None, Value::Null),
            ("one group, until noon", sample("through a group whose share ends"), Some(NOON), Value::Null),
            ("the first of two ends", two(None), None, left(leads, &["root"], None, false, NOON)),
            ("and the second after it", two(Some(EVENING)), Some(EVENING), left(leads, &["root"], Some(EVENING), false, NOON)),
            ("both give the same", nas().with_ops(View, &[PI], &[BOB]).with_group(LEADS, None, "leads", &[BOB]).with_share(44, LEADS, ROOT, View, &[PI], Some(NOON)), None, Value::Null),
            // 建群組的人到中午就不再管這條通道：群組的分享沒有寫期限，也是到那時候為止。/ Whoever made the group manages the tunnel until noon only: its share has no end written on it, and is over then all the same.
            ("the maker stops managing it", nas().with_row(CAROL, until(own(Admin, &[]), NOON)).with_night(View, &[PI], &[BOB]), Some(NOON), Value::Null),
            ("raised for a while", for_a_while(nas().with_ops(View, &[PI], &[BOB]), &|r| raised(r, Admin, EVENING)), None, Value::Null),
            ("one more account for a while", sample("a group member with one more account for a while"), None, Value::Null),
            // 先到期的群組結束時還是「管理」：到提高的那一段結束，才是另一個群組給的。/ Still an ADMIN when the first group ends: what the other one gives counts from the end of the raise.
            ("raised past the end of the first", for_a_while(two(None), &|r| raised(r, Admin, EVENING)), None, left(leads, &["root"], None, false, EVENING)),
            ("two spells with a gap", sample("two groups, one after the other"), Some(NOON), left(("night-shift", NIGHT), &["deploy"], None, true, EVENING)),
        ];
        for (what, w, ends, after) in cases {
            let bob = outlook(&w.stored(), NAS).remove(&BOB).unwrap();
            assert_eq!((bob.ends.as_deref(), bob.after.unwrap_or(Value::Null)), (ends, after), "{what}");
        }
        // 自己的分享：它自己的期限，和那時候起群組給的（馬上接著 = `from` 是 null）。/ A share of their own: its own end, and what a group gives from then on (at once = `from` is null).
        let bob = outlook(&sample("their own share gives more and ends"), NAS).remove(&BOB).unwrap();
        let after = bob.after.unwrap();
        assert_eq!((bob.ends.as_deref(), &after["group"], &after["from"]), (Some(NOON), &json!("ops"), &Value::Null));
    }

    /// 名單上的一列之後的每一次改變：從哪一刻起、那時有什麼。網頁和指令列照著列，所以每一筆都要跟真的走到那一刻的樣子一樣。
    /// Every later change of a row on the list: since when, and what is held then. The web and the command line write it out as it is, so each has to be what
    /// really holds once that moment has come.
    #[test]
    fn a_row_says_every_later_change_and_what_is_held_from_then_on() {
        let sample = |name: &str| samples().into_iter().find(|(what, _)| *what == name).unwrap_or_else(|| panic!("{name}")).1;
        let needless = "a raise that a group makes needless at noon, and a group that hung on it";
        let cases: [(&str, World, i64, &[&str]); 11] = [
            ("for good", sample("a share of their own"), BOB, &[]),
            ("its own end", sample("a share of their own that ends"), BOB, &["12:00 nothing"]),
            ("one account for a while", sample("one account for a while"), BOB, &["18:40 view, pi"]),
            ("raised for a while", sample("raised for a while"), BOB, &["18:40 view, pi"]),
            ("raised, on a share that ends first", sample("raised, and the share ends before that"), BOB, &["12:00 nothing"]),
            ("a group after its end", sample("their own share gives more and ends"), BOB, &["12:00 view, pi (ops)"]),
            // 能做的事一樣，可是那一列換成群組的了，名單上看得出來：說。/ What they can do is the same, but the row turns into the group's, which the list shows: told.
            ("a group that gives the same after its end", nas().with_ops(View, &[PI], &[BOB]).with_row(BOB, until(own(View, &[PI]), NOON)), BOB, &["12:00 view, pi (ops)"]),
            ("a group for a while after its end", sample("their own share ends, the group's share ends later"), BOB, &["12:00 view, root until 2026-12-24 (ops)", "18:40 nothing"]),
            ("a gap between two groups", sample("two groups, one after the other"), BOB, &["12:00 nothing", "18:40 view, deploy (night-shift)"]),
            // 從一個群組換到另一個、能做的一樣：對誰都沒有差別，不說。/ From one group to another with the same rights: it makes no difference to anybody, so it isn't told.
            ("another group with the same", sample(needless), BOB, &[]),
            ("a group that hung on somebody's raise", sample(needless), DAVE, &["12:00 nothing"]),
        ];
        for (what, w, person, want) in cases {
            let ahead = outlook(&w.stored(), NAS).remove(&person).unwrap().ahead;
            assert_eq!(ahead.iter().map(|step| format!("{} {}", &step["from"].as_str().unwrap()[11..16], held_in_short(&step["held"]))).collect::<Vec<_>>(), want, "{what}");
        }
        let rights = |held: Value| [held["permission_type"].clone(), held["every_account"].clone(), held["accounts"].clone()];
        let mut seen = 0;
        for (what, w) in samples() {
            for (person, look) in outlook(&w, NAS) {
                for moment in w.ends(NAS).iter().filter(|end| **end > w.now) {
                    let by_then = |step: &&Value| step["from"].as_str().unwrap() <= db_to_iso_utc_z(moment).as_str();
                    let told = look.ahead.iter().rev().find(by_then).map_or_else(|| json!(Held::by(&w, NAS, person)), |step| step["held"].clone());
                    assert_eq!(rights(told), rights(json!(Held::by(&w.at(moment), NAS, person))), "{what}: {person} at {moment}");
                    seen += 1;
                }
            }
        }
        assert!(seen > 20, "{seen} moments were looked at");
    }

    /// 自己的分享到期之後有好幾段的話，說的是第一段：那時候還進得來，就不能因為之後有一段更多的而說中間進不來。
    /// With several stretches after the end of their own share, the first one is told: while they still get in then, a later one with more doesn't make it a time without access.
    #[test]
    fn what_follows_the_end_of_their_own_share_is_the_first_stretch_and_not_the_best() {
        // 晚上起 carol 才又經由 leads 是「管理」，night-shift 這時才算數，讓 bob 當「管理」。/ Only from the evening on is carol an ADMIN again, through leads; night-shift counts from then on and makes bob an ADMIN.
        let evening = |w: World| w.with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, until(own(View, &[]), EVENING)).with_night(Admin, &[], &[BOB]);
        let all_along = evening(nas().with_row(BOB, until(own(Edit, &[PI]), NOON)).with_ops(View, &[PI], &[BOB]));
        let nothing_first = evening(nas().with_row(BOB, until(own(Edit, &[PI]), NOON)));
        for (what, w, group, level, more, from) in [("ops gives view all along", all_along, "ops", "view", false, Value::Null), ("nothing until the evening", nothing_first, "night-shift", "admin", true, json!(db_to_iso_utc_z(EVENING)))] {
            let after = outlook(&w.stored(), NAS).remove(&BOB).unwrap().after.unwrap();
            assert_eq!((&after["group"], &after["permission_type"], &after["more"], &after["from"]), (&json!(group), &json!(level), &json!(more), &from), "{what}");
        }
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
            (Unfit::Over, 400, json!({ "expires_at": ["Pick a time in the future."] })),
            (Unfit::NameTaken, 400, json!(["This tunnel already has a login account of that name."])),
            (Unfit::NotWaiting, 409, json!({ "error": "Someone else decided this request first.", "code": "already_decided" })),
            (Unfit::LastAdministrator, 409, json!({ "error": "This is the only administrator left, so nothing was changed. Make someone else an administrator first.", "code": "last_admin" })),
        ];
        for (why, status, body) in cases {
            let e = ApiError::from(Stopped::Unfit(why));
            assert_eq!((e.status.as_u16(), e.body), (status, body), "{why:?}");
        }
        let e = ApiError::from(Stopped::Refused(ApiError::forbidden("no")));
        assert_eq!(e.body, json!({ "error": "no" }));
        let e = ApiError::from(Stopped::Beyond { why: Beyond::Stale { tunnel: "nas".into() }, web_only: false });
        assert_eq!((e.status, e.body), (StatusCode::CONFLICT, json!({ "error": "It would not come out as it was said, so nothing was done.", "code": "beyond" })));
    }
}
