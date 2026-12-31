//! 先問再做。同一個請求加上 `dry_run=true`，只回「會改到誰、從什麼變成什麼、哪些通道 token 跟著失效、會不會被擋」，什麼都不寫。
//! 做的時候帶著那份清單的識別碼（`seen`）：清單跟看過的不一樣了就不做，回新的那一份。話裡還用到通道的名單（`shared-users`）的，
//! 也帶著那份名單的（`state`，見 [`super::marks`]）：會改到的一樣，名單卻不同了，說過的話就不一定還對。
//! 會順便做別的事的路由（建立帳號、回絕申請…）沒辦法只問，所以問了就說不行，不會當作沒看到而真的做下去。
//!
//! Asking first. The same request with `dry_run=true` only answers who it would reach, from what to what, which tunnel
//! tokens end with it and whether it would be refused; it writes nothing. Doing it with that list's mark (`seen`) goes
//! ahead only while the list is still the one that was seen; otherwise nothing is done and the new list is the answer.
//! Whoever also spoke from the tunnel's own list (`shared-users`) sends that one's mark too (`state`, see [`super::marks`]):
//! it may change the very same people while that list is another one, and then what was said need not hold any more.
//! A route that does more than change access (making an account, declining a request) can't only be asked, so it says so
//! rather than overlook the question and go ahead.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::extract::Query;
use axum::http::{StatusCode, Uri};
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa::IntoParams;

use super::actor::Actor;
use super::apply::Change;
use super::held::Held;
use super::lines::Line;
use super::marks::{marks, short};
use super::steps::{one, steps, Reader, Step};
use super::timeline::Timeline;
use super::world::World;
use super::{Ask, Verdict};
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::{db_to_iso_utc_z, JsonAt};

/// 每一條會改到存取的路由，網址上都可以加這些。/ What the address of any route that changes access may add.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Asked {
    /// 只問會怎樣：什麼都不寫，回 200 和 `AccessChanges`（會改到誰、從什麼變成什麼）。
    /// Only ask what it would do: nothing is written, and the answer is 200 with `AccessChanges` (who it would reach, from what to what).
    #[serde(default)]
    dry_run: bool,
    /// 問到的那份清單的 `seen`：現在會改到的跟那時候不一樣的話不會做，回 409 `share_changed` 和新的清單。
    /// The `seen` of the list that was shown: if what this would change is different by now, nothing is done and the answer is 409 `share_changed` with the new list.
    #[serde(default)]
    seen: Option<String>,
    /// 照哪一份名單（`shared-users`）算出來的：那份名單的 `state`。那條通道的分享現在不是那樣了的話，就算會改到的還是一樣也不會做，回同樣的 409。
    /// The list (`shared-users`) this was worked out from: its `state`. Once the tunnel's sharing is no longer that, nothing is done and the answer is the same 409, even if this would change the very same people.
    #[serde(default)]
    state: Option<String>,
}

impl Asked {
    pub(super) fn of(uri: &Uri) -> ApiResult<Asked> {
        let Query(asked) = Query::try_from_uri(uri).map_err(|e| ApiError::bad_request(e.body_text()))?;
        Ok(asked)
    }

    /// 只是問問，不要真的做。/ Only asking, not to be done.
    pub fn only(&self) -> bool {
        self.dry_run
    }

    /// 看過清單才來做的，要跟那一份對。/ Doing what a list has shown, to be compared with that list.
    pub(super) fn after_a_look(&self) -> bool {
        self.seen.is_some() || self.state.is_some()
    }

    /// 這個請求沒有改到誰能用什麼：問的話，清單就是空的，也沒有哪條通道的狀況可以比。
    /// The request changes nobody's access: asked, the list is empty, and there is no tunnel whose state could be compared.
    pub fn nothing(&self) -> ApiResult<()> {
        let nobody = Shown::default();
        if self.dry_run {
            return Err(ApiError::told(nobody.told(None)));
        }
        Asked { state: None, ..self.clone() }.still(&nobody, None)
    }

    /// 這條路由還會做別的事，沒辦法只問。/ This route does other things as well, so it can't only be asked.
    pub fn not_here(&self) -> ApiResult<()> {
        if !self.dry_run && !self.after_a_look() {
            return Ok(());
        }
        let msg = "This does more than change who may use which tunnel, so it can't only be asked: leave out dry_run, seen and state.";
        Err(ApiError::new(StatusCode::BAD_REQUEST, json!({ "error": msg, "code": "no_dry_run" })))
    }

    /// 還是看過的那一份才能做。/ It may go ahead only while the list is still the one that was seen.
    pub(super) fn still(&self, now: &Shown, refused: Option<&ApiError>) -> ApiResult<()> {
        let as_seen = self.seen.as_ref().is_none_or(|seen| *seen == now.mark());
        let as_read = self.state.as_ref().is_none_or(|state| now.states.values().any(|now| now == state));
        if as_seen && as_read {
            return Ok(());
        }
        Err(now.changed(refused))
    }
}

/// 給人看的那一份：會改到誰，和跟著失效的通道 token（要不要留下）。
/// What is shown: who it would reach, and the tunnel tokens that end with it (and whether each is to be kept).
#[derive(Default)]
pub(super) struct Shown {
    changes: Vec<Value>,
    tokens: Vec<(Value, bool)>,
    /// 從動手那一刻算起的期限：每問一次都不一樣。/ Ends counted from the moment it is made: another one each time it is asked.
    from_now: Vec<String>,
    /// 改之前，每條相關的通道是哪一份狀況（只有動手的人管得了的）。/ Which state each tunnel in question is in before the change (only those whoever makes it manages).
    states: BTreeMap<i64, String>,
}

/// 這次的改動裡，從動手那一刻算起的期限，寫法跟清單上的一樣。/ The ends of these changes that count from the moment they are made, written as on the list.
fn from_now(changes: &[Change]) -> Vec<String> {
    changes.iter().filter_map(Change::ends_from_now).map(db_to_iso_utc_z).collect()
}

impl Shown {
    pub async fn of(state: &AppState, ask: &Ask, (before, after): (&World, &World), Verdict { lines, ending, .. }: &Verdict) -> ApiResult<Shown> {
        let people: Vec<i64> = lines.iter().map(|l| l.person).collect();
        let emails = db::users::emails_for(&state.db, &people).await?;
        let theirs = before.tunnels.keys().copied().filter(|t| ask.actor.id().is_some_and(|me| before.manages(*t, me)));
        Ok(Shown {
            changes: entries(before, after, lines, &ask.changes, &ask.actor, &emails),
            tokens: ending.iter().map(|e| e.told()).collect(),
            from_now: from_now(&ask.changes),
            states: marks(state, before, theirs).await?,
        })
    }

    /// 這一份的識別碼。請求自己說的不算在內：要留下哪幾把 token，和核可到什麼時候（從動手那一刻算起，再問一次就不同了），寫在哪一格都一樣。
    /// 別的時間都算：看到的是「到 18:40」，變了就是另一份。
    /// This list's mark. What the request itself says is no part of it: which tokens to keep, and until when an approval lasts (it
    /// counts from the moment it is made, so it is another one each time), wherever that is written. Any other time is: someone was shown
    /// "until 18:40", and with another time it is another list.
    fn mark(&self) -> String {
        let mut changes = self.changes.clone();
        let whenever = |at: Option<&mut Value>| {
            if let Some(at) = at.filter(|at| at.as_str().is_some_and(|at| self.from_now.iter().any(|end| end == at))) {
                *at = json!("counted from now");
            }
        };
        for change in &mut changes {
            whenever(change.get_mut("until"));
            whenever(change.pointer_mut("/later/from"));
            change.get_mut("steps").and_then(Value::as_array_mut).into_iter().flatten().for_each(|step| whenever(step.get_mut("from")));
        }
        let tokens: Vec<&Value> = self.tokens.iter().map(|(token, _)| token).collect();
        short(&json!([changes, tokens]))
    }

    fn answer(&self, refused: Option<&ApiError>) -> Value {
        let kept = |(token, keep): &(Value, bool)| {
            let mut token = token.clone();
            token.put("keep", json!(keep));
            token
        };
        let tokens: Vec<Value> = self.tokens.iter().map(kept).collect();
        json!({ "seen": self.mark(), "states": self.states, "changes": self.changes, "tokens": tokens, "refused": refused.map(|no| &no.body) })
    }

    /// 只是問問的回答；`refused` = 真的做的話會聽到的拒絕。/ The answer to only asking; `refused` = the refusal doing it would hear.
    pub fn told(&self, refused: Option<&ApiError>) -> Value {
        let mut answer = self.answer(refused);
        answer.put("dry_run", json!(true));
        answer
    }

    fn changed(&self, refused: Option<&ApiError>) -> ApiError {
        let mut answer = self.answer(refused);
        answer.put("error", json!("What this would change is no longer what you were shown, so nothing was done. Look at the new list and try again."));
        answer.put("code", json!("share_changed"));
        ApiError::new(StatusCode::CONFLICT, answer)
    }
}

/// 清單上的一筆。/ One entry of the list.
pub(super) struct Entry {
    pub tunnel: i64,
    pub who: Who,
    /// 改動說的就是他們；不是的話，是跟著變的。/ The change is about them; if not, they are reached along with it.
    pub named: bool,
    /// 從現在起的每一刻各有什麼，第一個是現在。/ What is held at every moment from now on; the first is now.
    pub steps: Vec<Step<Option<Held>>>,
    /// 改之前和改完之後，從現在起能做什麼。/ What they could do and what they can, from now on.
    pub was: Timeline,
    pub will: Timeline,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Who {
    Person(i64),
    /// 分享給一個群組：之後加入的人會照這個拿到，所以現在裡面沒有人、或暫停中，也算一筆。
    /// What a group is given. Whoever joins later gets it, so it is an entry even while nobody is in the group, or its share is paused.
    Group { group: i64, share: i64 },
}

impl Who {
    pub fn person(self) -> Option<i64> {
        match self {
            Who::Person(id) => Some(id),
            Who::Group { .. } => None,
        }
    }
}

/// 會改到的每一個人（照 `lines` 的順序），再來是每一筆給得不一樣了的群組分享。
/// Everyone it reaches (in the order of `lines`), then every group share that gives something else.
pub(super) fn list(before: &World, after: &World, lines: &[Line], changes: &[Change], by: &Actor) -> Vec<Entry> {
    let shares: BTreeSet<i64> = before.shares.keys().chain(after.shares.keys()).copied().collect();
    let promises: Vec<(i64, Timeline, Timeline)> = shares.into_iter().map(|id| (id, before.promised(id), after.promised(id))).filter(|(_, was, will)| was != will).collect();
    let people = lines.iter().map(|l| (l.tunnel, Who::Person(l.person), &l.was, &l.will));
    let groups = promises.iter().filter_map(|(id, was, will)| {
        let share = after.shares.get(id).or(before.shares.get(id))?;
        in_reach(before, by, share.tunnel, share.group).then_some((share.tunnel, Who::Group { group: share.group, share: *id }, was, will))
    });
    let now = before.now.as_str();
    // 之後的每個時刻只推算一次。/ Each later moment is worked out once.
    let mut then: BTreeMap<String, (World, World)> = BTreeMap::new();
    let entry = |(tunnel, who, was, will): (i64, Who, &Timeline, &Timeline)| {
        let held = |w: &World| match who {
            Who::Person(person) => Held::by(w, tunnel, person),
            Who::Group { share, .. } => Held::promised(w, share),
        };
        let steps = steps(was, will, now, |at| {
            if at == now {
                return (held(before), held(after));
            }
            let (was, will) = then.entry(at.to_string()).or_insert_with(|| (before.at(at), after.at(at)));
            (held(was), held(will))
        });
        Entry { tunnel, who, named: named(before, after, changes, who), steps, was: was.clone(), will: will.clone() }
    };
    people.chain(groups).map(entry).collect()
}

/// 改動說的就是這個人或這個群組。被點名的群組裡的人也算，除非改的就是「誰在裡面」：那時候只有進出的人算。
/// Whether the change is about this person or group. The people of a group it names count too, unless it changes who is in
/// it: then only those who come or go do.
pub(super) fn named(before: &World, after: &World, changes: &[Change], who: Who) -> bool {
    let in_it = |group: i64, person: i64| [before, after].iter().any(|w| w.groups.get(&group).is_some_and(|g| g.members.contains(&person)));
    changes.iter().any(|c| match who {
        Who::Person(p) => c.about(before, after, p) || (!matches!(c, Change::Members { .. }) && c.group(before).is_some_and(|g| in_it(g, p))),
        Who::Group { group, .. } => c.group(before) == Some(group),
    })
}

/// 自己建的群組，分享在一條自己已經進不去的通道上（暫停中）：那裡現在叫什麼、有哪些登入帳號，不再是他該知道的，所以不說。
/// One's own group, shared on a tunnel one can no longer reach (the share is paused): what the tunnel is called now and which
/// login accounts it has is no longer theirs to know, so it is left out.
fn in_reach(before: &World, by: &Actor, tunnel: i64, group: i64) -> bool {
    let Some((me, _)) = &by.person else { return true };
    let made_it = before.groups.get(&group).and_then(|g| g.maker) == Some(*me);
    !made_it || before.rows.contains_key(&(tunnel, *me)) || before.tunnels.get(&tunnel).is_some_and(|t| t.owner == *me)
}

pub(super) fn entries(before: &World, after: &World, lines: &[Line], changes: &[Change], by: &Actor, emails: &HashMap<i64, String>) -> Vec<Value> {
    let tunnel = |id: i64| json!({ "id": id, "name": after.tunnels.get(&id).or(before.tunnels.get(&id)).map(|t| &t.name) });
    let person = |id: i64| json!({ "id": id, "username": after.name(id), "email": emails.get(&id) });
    // 刪掉的群組只在之前的那一份裡。/ A deleted group is only in the picture from before.
    let group = |id: i64| {
        let g = after.groups.get(&id).or(before.groups.get(&id))?;
        Some(json!({ "id": id, "name": g.label, "members": g.members.len(), "personal": g.maker.is_some(), "owner": g.maker.map(|by| after.name(by)) }))
    };
    // 一條通道看一次就好：一個群組的分享改了，裡面每個人都是一筆。照名稱排。/ A tunnel is looked at once: when a group's share changes, everybody in it is an entry. By name.
    let mut ways: BTreeMap<i64, BTreeMap<i64, BTreeSet<i64>>> = BTreeMap::new();
    let mut letting_in = |tunnel: i64, id: i64| {
        let of_all = ways.entry(tunnel).or_insert_with(|| after.groups_letting_in(tunnel));
        let mut told: Vec<Value> = of_all.get(&id).into_iter().flatten().copied().filter_map(group).collect();
        told.sort_by_cached_key(|g| g.at("name").as_str().map(str::to_lowercase));
        told
    };
    let mut reader = Reader::new(before, by.person.as_ref().map(|(me, _)| *me));
    let said = |e: Entry| {
        let every_moment = reader.hears_all(e.tunnel, e.who.person());
        let (person, group) = match e.who {
            Who::Person(id) => (Some(person(id)), None),
            Who::Group { group: id, .. } => (None, group(id)),
        };
        // 3.2 以前的 `telepy` 只認得兩刻：現在，和（不是現在的話）代表全部的那一刻。/ A `telepy` up to 3.2 knows two moments: now and, when it is another, the one that stands for all.
        let now = e.steps.first();
        let later = one(&e.steps).filter(|s| s.from.is_some()).map(|s| json!({ "from": s.from, "before": s.before, "after": s.after }));
        json!({
            "tunnel": tunnel(e.tunnel), "person": person, "group": group, "named": e.named,
            "more": e.steps.iter().any(|s| s.more), "before": now.map(|s| &s.before), "after": now.map(|s| &s.after),
            "later": later, "until": e.will.more_until(&e.was).map(db_to_iso_utc_z), "steps": every_moment.then_some(&e.steps),
            "via_groups": e.who.person().filter(|_| every_moment).map(|id| letting_in(e.tunnel, id)),
        })
    };
    list(before, after, lines, changes, by).into_iter().map(said).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::apply::{Change, MemberEdit};
    use super::super::lines::lines;
    use super::super::rules::tests::busy;
    use super::super::samples::*;
    use super::super::world::World;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};
    use serde_json::json;

    fn said(w: &World, change: &Change) -> Vec<Value> {
        said_to(&Actor::web(ALICE, "alice"), w, change)
    }
    fn said_to(by: &Actor, w: &World, change: &Change) -> Vec<Value> {
        let after = w.apply(std::slice::from_ref(change)).unwrap();
        let emails = w.people.iter().map(|(id, p)| (*id, format!("{}@example.com", p.name))).collect::<HashMap<_, _>>();
        entries(w, &after, &lines(w, &after), std::slice::from_ref(change), by, &emails)
    }
    fn end(person: i64) -> Change {
        Change::End { tunnel: NAS, person }
    }
    fn edit_group(share: i64, level: crate::permissions::Permission) -> Change {
        Change::EditGroupShare { share, level: Some(level), accounts: None, expires_at: None }
    }

    /// 一筆寫成一句，好讀也好比。/ One entry as one sentence, to read and to compare.
    fn brief(e: &Value) -> String {
        let held = held_in_short;
        let who = e["person"]["username"].as_str().map_or_else(|| format!("the group {}", e["group"]["name"].as_str().unwrap()), Into::into);
        let named = if e["named"] == true { "" } else { ", not named" };
        let more = if e["more"] == true { ", more" } else { "" };
        let later = e["later"]["from"].as_str().map(|at| format!("; from {at} {} → {}", held(&e["later"]["before"]), held(&e["later"]["after"]))).unwrap_or_default();
        format!("{who}{named}{more}: {} → {}{later}", held(&e["before"]), held(&e["after"]))
    }

    #[test]
    fn everyone_a_change_reaches_is_on_the_list_and_whether_it_named_them() {
        // `busy`：frank 在 heidi 的群組 day-shift 裡，heidi 的帳號停用了，所以暫停中。/ `busy`: frank is in heidi's group day-shift, paused because heidi's account is off.
        let cases: Vec<(&str, Change, &[&str])> = vec![
            ("share", Change::Share { tunnel: NAS, person: FRANK, by: ALICE, level: View, accounts: [PI].into(), expires_at: Some(NEXT_WEEK.into()) }, &["frank, more: nothing → view, pi until 2026-12-31"]),
            ("back to a group that gives more", end(GRACE), &["grace, more: view, no account → view, pi (ops)"]),
            ("take away someone whose group others are in", end(CAROL), &["carol: admin, every account → nothing", "erin, not named: view, pi (night-shift) → nothing"]),
            ("change what a group gets", edit_group(OPS_SHARE, Edit), &["dave, more: view, pi (ops) → edit, pi (ops)", "the group ops, more: view, pi → edit, pi"]),
            ("change what a paused group gets", edit_group(DAY_SHARE, Edit), &["the group day-shift, more: view, pi → edit, pi"]),
            (
                "share with a group",
                Change::GroupShare { tunnel: NAS, group: LEADS, by: ALICE, level: View, accounts: [].into(), expires_at: None },
                &["frank, more: nothing → view, no account (leads)", "the group leads, more: nothing → view, no account"],
            ),
            (
                "swap someone in a group",
                Change::Members { group: OPS, edit: MemberEdit::Delta { add: [FRANK].into(), remove: [DAVE].into() } },
                &["dave: view, pi (ops) → nothing", "frank, more: nothing → view, pi (ops)"],
            ),
            ("delete a group", Change::DeleteGroup { group: OPS }, &["dave: view, pi (ops) → nothing", "the group ops: view, pi → nothing"]),
            (
                "rename an account",
                Change::RenameAccount { tunnel: NAS, account: PI, name: "admin".into() },
                &[
                    "bob, not named, more: view, pi → view, admin",
                    "dave, not named, more: view, pi (ops) → view, admin (ops)",
                    "erin, not named, more: view, pi (night-shift) → view, admin (night-shift)",
                    "the group ops, not named, more: view, pi → view, admin",
                    "the group night-shift, not named, more: view, pi → view, admin",
                    "the group day-shift, not named, more: view, pi → view, admin",
                ],
            ),
        ];
        let w = busy();
        for (what, change, want) in cases {
            assert_eq!(said(&w, &change).iter().map(brief).collect::<Vec<_>>(), want, "{what}");
        }
    }

    #[test]
    fn what_differs_only_later_says_from_when() {
        // bob 自己的到中午；之後照 ops。/ bob's own share lasts until noon; from then on ops gives it.
        let w = nas().with_ops(View, &[PI], &[BOB]).with_row(BOB, until(own(Edit, &[SU]), NOON)).stored();
        let noon = "2026-12-24T12:00:00Z";
        let (group, forever) = (edit_group(OPS_SHARE, Admin), Change::Edit { tunnel: NAS, person: BOB, level: None, accounts: None, expires_at: Some(None) });
        let own_until_noon = "edit, root until 2026-12-24";
        assert_eq!(brief(&said(&w, &group)[0]), format!("bob, more: {own_until_noon} → {own_until_noon}; from {noon} view, pi (ops) → admin, every account (ops)"));
        assert_eq!(brief(&said(&w, &forever)[0]), format!("bob, more: {own_until_noon} → edit, root; from {noon} view, pi (ops) → edit, root"));
    }

    /// 從現在起的每一刻，不管是本來會變的還是改完會變的，都在清單上：網頁和指令列照著列，不必自己推算。
    /// Every moment from now on is on the list, whether it is what they would have had that changes there or what they will have: the web and the command line
    /// write them out and work out nothing.
    #[test]
    fn every_moment_is_on_the_list_whichever_side_changes_there() {
        let steps = |e: &Value| {
            let one = |s: &Value| {
                let from = s["from"].as_str().map_or("now", |at| &at[11..16]);
                format!("{from} {} → {}{}", held_in_short(&s["before"]), held_in_short(&s["after"]), if s["more"] == true { ", more" } else { "" })
            };
            e["steps"].as_array().unwrap_or_else(|| panic!("{e}")).iter().map(one).collect::<Vec<_>>()
        };
        let edit = |level| Change::Edit { tunnel: NAS, person: BOB, level: Some(level), accounts: None, expires_at: None };
        let grant = Change::Grant { request: 12, tunnel: NAS, person: BOB, by: ALICE, level: Some(Edit), accounts: [SU].into(), until: EVENING.into() };
        let two = nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, Edit, &[PI], Some(NOON)).with_group(LEADS, None, "leads", &[BOB]).with_share(44, LEADS, ROOT, View, &[SU], Some(EVENING));
        let cases: Vec<(&str, World, Change, &[&str])> = vec![
            ("nothing later", nas().with_row(BOB, own(View, &[PI])), edit(Edit), &["now view, pi → edit, pi, more"]),
            // 現在變少，傍晚起變多：只說一段的話，兩句裡總有一句沒說。/ Less now and more from the evening on: with one stretch told, one of the two is always left out.
            ("a lasting edit in place of a temporary admin", nas().with_row(BOB, raised(own(View, &[PI]), Admin, EVENING)), edit(Edit), &["now admin, every account → edit, pi", "18:40 view, pi → edit, pi, more"]),
            ("approved until the evening on a share that ends at noon", nas().with_row(BOB, until(own(View, &[PI]), NOON)), grant, &["now view, pi until 2026-12-24 → edit, pi root until 2026-12-24, more", "12:00 nothing → nothing"]),
            (
                "one of two groups goes",
                two,
                Change::EndGroupShare { share: OPS_SHARE },
                &["now edit, pi root until 2026-12-24 (ops) → view, root until 2026-12-24 (leads)", "12:00 view, root until 2026-12-24 (leads) → view, root until 2026-12-24 (leads)", "18:40 nothing → nothing"],
            ),
        ];
        for (what, w, change, want) in cases {
            assert_eq!(steps(&said_to(&Actor::web(ROOT, "root"), &w.stored(), &change)[0]), want, "{what}");
        }
    }

    /// 之後會怎樣只說給管得了那條通道的人，和說的就是自己的時候；別人的只說這一次改了什麼。
    /// What comes later is told to those who manage the tunnel, and of oneself; of anybody else only what this change does.
    #[test]
    fn what_comes_later_is_for_those_who_manage_the_tunnel_and_about_oneself() {
        let w = nas().with_row(HEIDI, own(View, &[])).with_group(DAY, Some(HEIDI), "day-shift", &[FRANK]).with_share(DAY_SHARE, DAY, HEIDI, View, &[PI], None).with_row(BOB, own(View, &[])).stored();
        let delete = Change::DeleteGroup { group: DAY };
        for (what, by, change, told) in [
            ("a group of one's own on a tunnel one only sees", (HEIDI, "heidi"), &delete, false),
            ("the owner", (ROOT, "root"), &delete, true),
            ("somebody who leaves", (BOB, "bob"), &end(BOB), true),
        ] {
            let steps = &said_to(&Actor::web(by.0, by.1), &w, change)[0]["steps"];
            assert_eq!(steps.as_array().map(Vec::len), told.then_some(1), "{what}: {steps}");
        }
    }

    #[test]
    fn what_is_given_for_a_while_says_until_when() {
        // carol 暫時是「管理」：carol 的群組也只算到那時候。/ carol manages the tunnel for a while: carol's group counts only that long too.
        let w = nas().with_row(CAROL, own(View, &[PI])).with_night(View, &[PI], &[ERIN]).stored();
        let approve = |until: &str| Change::Grant { request: 12, tunnel: NAS, person: CAROL, by: ALICE, level: Some(Admin), accounts: [].into(), until: until.into() };
        let until = |change: &Change| said(&w, change).iter().map(|e| (e["person"]["username"].as_str().unwrap_or("a group").to_string(), e["until"].clone())).collect::<Vec<_>>();
        let evening = json!("2026-12-24T18:40:00Z");
        assert_eq!(until(&approve(EVENING)), [("carol".to_string(), evening.clone()), ("erin".to_string(), evening)]);
        let share = |expires_at: Option<&str>| Change::Share { tunnel: NAS, person: FRANK, by: ALICE, level: View, accounts: [PI].into(), expires_at: expires_at.map(Into::into) };
        assert_eq!(until(&share(Some(NEXT_WEEK))), [("frank".to_string(), json!("2026-12-31T15:59:00Z"))]);
        assert_eq!(until(&share(None)), [("frank".to_string(), Value::Null)]);
        assert_eq!(until(&end(CAROL)), [("carol".to_string(), Value::Null)], "taken away");

        // 核可的時間從動手那一刻算起：晚一分鐘做，還是看過的那一份。別的期限變了，就是另一份，不管是請求寫的還是別人的。
        // An approval lasts from the moment it is made: a minute later it is still the list that was seen. Any other end that is
        // different makes another list, whether the request wrote it or it is somebody else's.
        // 通道的擁有者問：之後的每一刻也在那一份裡。/ The tunnel's owner asks: every moment after that is in the list as well.
        let mark = |w: &World, change: &Change| Shown { changes: said_to(&Actor::web(ROOT, "root"), w, change), from_now: from_now(std::slice::from_ref(change)), ..Shown::default() }.mark();
        assert_eq!(mark(&w, &approve(EVENING)), mark(&w, &approve("2026-12-24 18:41:00.000000")));
        // 核可的一結束，什麼時候輪到群組：那一刻也是從動手算起的。/ When it is a group's turn once an approval is over: that moment counts from when it is made too.
        let beside_ops = nas().with_row(CAROL, own(View, &[PI])).with_night(View, &[PI], &[ERIN]).with_ops(View, &[SU], &[ERIN]).stored();
        assert_eq!(mark(&beside_ops, &approve(EVENING)), mark(&beside_ops, &approve("2026-12-24 18:41:00.000000")));
        assert_ne!(mark(&w, &share(Some(NEXT_WEEK))), mark(&w, &share(Some(EVENING))));
        // 只有之後的某一刻不一樣（那個帳號晚一小時才沒有）：現在、最後都看不出來，可是列出來的不同了。
        // Different at a later moment only (the account is theirs for an hour more): neither now nor the end shows it, but what is listed is another thing.
        let raise = Change::Grant { request: 12, tunnel: NAS, person: BOB, by: ALICE, level: Some(Edit), accounts: [].into(), until: EVENING.into() };
        let root_until = |at: &str| nas().with_row(BOB, and_for_a_while(own(View, &[PI]), SU, at)).stored();
        assert_ne!(mark(&root_until(NOON), &raise), mark(&root_until("2026-12-24 13:00:00.000000"), &raise));
        let carol_manages = |until: &str| nas().with_row(CAROL, raised(own(View, &[PI]), Admin, until)).with_night(View, &[PI], &[ERIN]).stored();
        assert_ne!(mark(&carol_manages(EVENING), &edit_group(NIGHT_SHARE, Edit)), mark(&carol_manages(NEXT_WEEK), &edit_group(NIGHT_SHARE, Edit)), "erin has it as long as carol manages the tunnel");
    }

    /// 每一刻只說給最多的那一個群組；要把人擋在外面，得知道每一個。/ A moment names only the group that gives the most; keeping somebody out takes every one of them.
    #[test]
    fn every_group_that_lets_somebody_in_is_named_not_only_the_one_that_gives_the_most() {
        let own_view = || own(View, &[]);
        let two = || nas().with_row(CAROL, own(Admin, &[])).with_ops(Edit, &[PI], &[BOB]).with_night(View, &[SU], &[BOB]);
        let leads = |by: i64, ends: Option<&str>| nas().with_ops(Edit, &[PI], &[BOB]).with_group(LEADS, None, "Leads", &[BOB]).with_share(44, LEADS, by, Edit, &[PI], ends).with_row(BOB, own_view());
        let leaves_night = Change::Members { group: NIGHT, edit: MemberEdit::Delta { add: [].into(), remove: [BOB].into() } };
        let raise = Change::Edit { tunnel: NAS, person: BOB, level: Some(Edit), accounts: None, expires_at: None };
        // carol 之後才管得了：到時候她的群組才算數。/ carol manages it only later, which is when her group counts.
        let only_later = nas().with_ops(View, &[PI], &[BOB]).with_group(LEADS, None, "Leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, until(own_view(), NOON)).with_night(View, &[SU], &[BOB]);
        let cases: Vec<(&str, World, Change, &[&str])> = vec![
            ("one gives more than the other", two().with_row(BOB, own_view()), end(BOB), &["night-shift of carol", "ops"]),
            ("both give the same", leads(ROOT, None), end(BOB), &["Leads", "ops"]),
            ("one of them ends", leads(ROOT, Some(NOON)), end(BOB), &["Leads", "ops"]),
            ("whoever shared it with a group doesn't have it through that", leads(BOB, None), end(BOB), &["ops"]),
            ("a paused one doesn't count", two().with_row(CAROL, own(Edit, &[])).with_row(BOB, own_view()), end(BOB), &["ops"]),
            ("one that counts for a while only", two().with_row(CAROL, raised(own_view(), Admin, NOON)).with_row(BOB, own_view()), end(BOB), &["night-shift of carol", "ops"]),
            ("one that lets them in only later", only_later.with_row(BOB, own_view()), end(BOB), &["night-shift of carol", "ops"]),
            ("their own share stays", two().with_row(BOB, own_view()), raise, &["night-shift of carol", "ops"]),
            ("the group they leave is not among them", two(), leaves_night, &["ops"]),
            ("in no group it is shared with", nas().with_ops(View, &[PI], &[DAVE]).with_row(BOB, own_view()), end(BOB), &[]),
        ];
        for (what, w, change, want) in cases {
            let via = |by: &Actor| said_to(by, &w.clone().stored(), &change).into_iter().find(|e| e["person"]["username"] == "bob").unwrap_or_else(|| panic!("{what}: bob is on the list"))["via_groups"].clone();
            let named = |g: &Value| format!("{}{}", g["name"].as_str().unwrap(), g["owner"].as_str().map(|by| format!(" of {by}")).unwrap_or_default());
            assert_eq!(via(&Actor::web(ROOT, "root")).as_array().unwrap().iter().map(named).collect::<Vec<_>>(), want, "{what}");
            // 別人在哪些群組裡，只說給管理通道的人。/ Which groups somebody else is in is told to those who manage the tunnel only.
            assert_eq!(via(&Actor::web(FRANK, "frank")), Value::Null, "{what}");
        }
    }

    #[test]
    fn what_is_on_a_tunnel_out_of_reach_is_not_said() {
        // heidi 的群組還分享在 nas 上（暫停中），但 heidi 自己已經進不去了：那裡現在有哪些帳號，不再是 heidi 該知道的。
        // heidi's group is still shared on nas (paused), but heidi can no longer reach it: which accounts it has now is no longer theirs to know.
        let paused = nas().with_group(DAY, Some(HEIDI), "day-shift", &[FRANK]).with_share(DAY_SHARE, DAY, HEIDI, View, &[PI], None);
        let (delete, end) = (Change::DeleteGroup { group: DAY }, Change::EndGroupShare { share: DAY_SHARE });
        let told = |by: (i64, &str), w: World, change: &Change| said_to(&Actor::web(by.0, by.1), &w.stored(), change).iter().map(brief).collect::<Vec<_>>();
        let gone = "the group day-shift: view, pi → nothing";
        assert_eq!(told((HEIDI, "heidi"), paused.clone(), &delete), Vec::<String>::new());
        assert_eq!(told((HEIDI, "heidi"), paused.clone().with_row(HEIDI, own(View, &[])), &delete), [gone], "they still see the tunnel");
        assert_eq!(told((ROOT, "root"), paused, &end), [gone], "the tunnel's owner");
    }

    #[test]
    fn an_entry_names_the_tunnel_and_the_person_or_the_group() {
        let w = busy();
        let nas = json!({ "id": NAS, "name": "nas" });
        let by_night = json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"], "expires_at": null, "group": "night-shift", "group_id": NIGHT, "personal": true, "owner": "carol" });
        assert_eq!(
            said(&w, &end(CAROL))[1],
            json!({ "tunnel": nas, "person": { "id": ERIN, "username": "erin", "email": "erin@example.com" }, "group": null, "named": false, "more": false, "before": by_night, "after": null, "later": null, "until": null, "steps": [{ "from": null, "before": by_night, "after": null, "more": false }], "via_groups": [] })
        );
        let its_own = |level: &str| json!({ "permission_type": level, "every_account": false, "accounts": ["pi"], "expires_at": null, "group": null, "group_id": null, "personal": false, "owner": null });
        assert_eq!(
            said(&w, &edit_group(DAY_SHARE, Edit))[0],
            json!({
                "tunnel": nas, "person": null, "group": { "id": DAY, "name": "day-shift", "members": 1, "personal": true, "owner": "heidi" },
                "named": true, "more": true, "before": its_own("view"), "after": its_own("edit"), "later": null, "until": null, "steps": [{ "from": null, "before": its_own("view"), "after": its_own("edit"), "more": true }], "via_groups": null,
            })
        );
    }
}
