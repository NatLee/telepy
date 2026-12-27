//! `share_list` 說的：一條通道誰能用、之後會變成怎樣，或每一條的概況。都從同一份 [`World`] 來，識別碼說的也是那一份；只有等待中的申請是另外讀的。
//! 名稱照 `share_set` 收的寫法寫（群組前面有 `group:`），抄回去說的就是同一個。
//!
//! What `share_list` says: who can use a tunnel and how that changes later on, or every tunnel in short. It all comes from one [`World`], the one
//! the mark stands for; only the waiting requests are read beside it. Names are written the way `share_set` takes them (a group with `group:` in
//! front), so what is copied back means the same one.

use std::collections::{BTreeSet, HashMap};

use serde_json::{json, Value};

use crate::access_change::{Access, Accounts, ForNow, Group, Line, Row, Share, Thing, Timeline, Tunnel, World};
use crate::db::access_requests::AccessRequest;
use crate::permissions::Permission;
use crate::util::{db_to_iso, JsonAt};

/// 替誰看的一份名單。/ A list, as looked at for somebody.
pub(super) struct Listed<'a> {
    w: &'a World,
    me: i64,
    tz: i32,
    /// 現在算數的群組分享。/ The group shares that count now.
    in_force: BTreeSet<i64>,
}

impl<'a> Listed<'a> {
    /// `w` 要是到期的都收掉之後的。/ `w` has to be settled (nothing left in it that has ended).
    pub fn new(w: &'a World, me: i64, tz: i32) -> Listed<'a> {
        Listed { w, me, tz, in_force: w.active_shares() }
    }

    /// 一條通道：每個人自己的設定、經由哪些群組、現在和之後有什麼；`state` = 這份名單的識別碼，`waiting` = 還在等的申請。None = 通道不在了。
    /// One tunnel: everybody's own settings, the groups they come through, what they have now and later on; `state` = the mark of this list, `waiting` = the requests that wait. None = the tunnel is gone.
    pub fn one(&self, tunnel: i64, state: &str, waiting: &[AccessRequest]) -> Option<Value> {
        let on = self.w.tunnels.get(&tunnel)?;
        let shares: Vec<(i64, &Share, &Group)> = self.w.shares.iter().filter(|(_, s)| s.tunnel == tunnel).filter_map(|(id, s)| Some((*id, s, self.w.groups.get(&s.group)?))).collect();
        let approved = ForNow::on(self.w, tunnel);
        let people = self.w.timelines(tunnel).into_iter().map(|(id, line)| (self.w.name(id), self.person((tunnel, on), id, &line, approved.get(&id).map_or(&[], Vec::as_slice))));
        let groups = shares.iter().map(|(id, share, group)| {
            let mut told = self.group(group);
            told.put("in_force", json!(self.in_force.contains(id)));
            (group.label.clone(), with(told, self.settings(&share.row(), on)))
        });
        let told = json!({
            "state": state,
            "tunnel": on.name,
            "tunnel_id": tunnel,
            "owner": self.w.name(on.owner),
            "asks_first": on.step_up,
            "accounts": sorted(on.accounts.values().map(|a| (a.name.clone(), a.name.as_str()))),
            "people": sorted(people),
            "groups": sorted(groups),
            "requests": waiting.iter().map(|r| self.request(on, r)).collect::<Vec<_>>(),
        });
        Some(with(told, self.top()))
    }

    /// 這個人能分享的每一條（`seen` 裡面他管得了的）和他用得到的群組。`limited` = 這個 app 只看得到其中幾條：看不到的有幾條也不說。
    /// Every tunnel this person can share (those of `seen` they manage), and the groups that matter to them. `limited` = this app sees only some of them: how many it doesn't see isn't told either.
    pub fn every(&self, seen: &BTreeSet<i64>, waiting: &HashMap<i64, i64>, limited: bool) -> Value {
        let theirs: Vec<(i64, &Tunnel)> = self.w.tunnels.iter().filter(|(id, _)| seen.contains(id) && self.w.manages(**id, self.me)).map(|(id, t)| (*id, t)).collect();
        let tunnels = theirs.iter().map(|(id, on)| {
            let gets_in = |person: &i64| self.w.people.get(person).filter(|p| p.active).map(|p| (p.name.clone(), p.name.as_str()));
            let shared_with = self.w.shares.values().filter(|s| s.tunnel == *id).filter_map(|s| self.w.groups.get(&s.group));
            let told = json!({
                "tunnel": on.name,
                "tunnel_id": id,
                "owner": self.w.name(on.owner),
                "asks_first": on.step_up,
                "people": sorted(self.w.rows.keys().filter(|(tunnel, _)| tunnel == id).filter_map(|(_, person)| gets_in(person))),
                "groups": sorted(shared_with.map(|g| (g.label.clone(), named(&g.label)))),
                "waiting_requests": waiting.get(id).copied().unwrap_or_default(),
            });
            (on.name.clone(), told)
        });
        let groups = self.w.groups.iter().filter_map(|(id, group)| {
            let mine = group.maker == Some(self.me);
            let reaches: Vec<(i64, &Share)> = self.w.shares.iter().filter(|(_, s)| s.group == *id).map(|(id, s)| (*id, s)).collect();
            let on: Vec<(&str, i64)> = reaches.iter().filter_map(|(share, s)| theirs.iter().find(|(id, _)| *id == s.tunnel).map(|(_, t)| (t.name.as_str(), *share))).collect();
            if on.is_empty() && (limited || !mine) {
                return None;
            }
            let mut told = self.group(group);
            told.put("tunnels", sorted(on.iter().map(|(name, _)| (name.to_string(), *name))));
            told.put("paused_on", sorted(on.iter().filter(|(_, share)| !self.in_force.contains(share)).map(|(name, _)| (name.to_string(), *name))));
            told.put("other_tunnels", json!((mine && !limited).then(|| reaches.len().saturating_sub(on.len()))));
            Some((group.label.clone(), told))
        });
        with(json!({ "only_some_tunnels": limited, "tunnels": sorted(tunnels), "groups": sorted(groups) }), self.top())
    }

    /// 說的是哪一刻，替誰看的。/ Which moment this is, and whom it is looked at for.
    fn top(&self) -> Value {
        json!({ "as_of": self.at(&self.w.now), "acting_for": self.w.name(self.me) })
    }

    /// 這個人在這條通道上是經由哪幾個群組來的。/ Through which groups this person has this tunnel.
    pub fn through(&self, tunnel: i64, person: i64) -> Vec<String> {
        // 給不了自己分享它的那個人（`group_shares::wants`）。/ It gives nothing to whoever shared it (`group_shares::wants`).
        let gives = self.in_force.iter().filter_map(|id| self.w.shares.get(id)).filter(|s| s.tunnel == tunnel && s.shared_by != person);
        let groups = gives.filter_map(|s| self.w.groups.get(&s.group)).filter(|g| g.members.contains(&person));
        in_order(groups.map(|g| (g.label.clone(), named(&g.label))))
    }

    fn person(&self, (tunnel, on): (i64, &Tunnel), id: i64, line: &Timeline, approved: &[ForNow]) -> Value {
        let own = self.w.rows.get(&(tunnel, id)).filter(|r| r.group_share.is_none()).map(|r| self.settings(r, on));
        let short = approved.iter().map(|f| match &f.what {
            Thing::Level(level) => json!({ "permission": level.as_str(), "until": self.at(&f.until) }),
            Thing::Account(name) => json!({ "account": name, "until": self.at(&f.until) }),
        });
        json!({
            "who": self.w.name(id),
            "switched_off": self.off(id),
            "own_share": own,
            "groups": self.through(tunnel, id),
            "for_a_while": short.collect::<Vec<_>>(),
            "now": access(&line.now),
            "later": self.later(line),
        })
    }

    /// 之後每一次自己會變的：從什麼時候起，變成什麼。/ Every later change that comes by itself: from when, and what it is then.
    fn later(&self, line: &Timeline) -> Vec<Value> {
        let each = line.later.iter().map(|(from, then)| {
            let mut then = access(then);
            then.put("from", json!(self.at(from)));
            then
        });
        each.collect()
    }

    /// 一個人因為一個改動，從什麼變成什麼；兩邊都連之後會自己變的一起說，因為有時候現在一樣，不同的是之後。
    /// What somebody went from and to because of a change, each with what comes by itself later: sometimes nothing differs now, and what does comes then.
    pub fn shift(&self, l: &Line) -> Value {
        json!({ "who": self.w.name(l.person), "switched_off": self.off(l.person), "was": access(&l.was.now), "was_later": self.later(&l.was), "now": access(&l.will.now), "later": self.later(&l.will) })
    }

    /// 帳號停用了。/ Whether their account is switched off.
    fn off(&self, person: i64) -> bool {
        self.w.people.get(&person).is_some_and(|p| !p.active)
    }

    /// 分享給這個群組的那一筆現在算不算數。/ Whether the share with this group counts now.
    pub fn counts(&self, tunnel: i64, group: i64) -> bool {
        self.in_force.iter().filter_map(|id| self.w.shares.get(id)).any(|s| s.tunnel == tunnel && s.group == group)
    }

    /// 一筆分享本身：一直有的那些和它的期限；只給一陣子的不在裡面。/ A share itself: what lasts as long as it does, and its end; what is only there for a while is not among it.
    pub fn settings(&self, row: &Row, on: &Tunnel) -> Value {
        let lasting = row.accounts.iter().filter(|(_, until)| until.is_none()).filter_map(|(id, _)| on.accounts.get(id)).map(|a| a.name.clone());
        let mut told = access(&Access::new(row.level, lasting));
        told.put("until", json!(row.expires_at.as_deref().map(|at| self.at(at))));
        told
    }

    fn group(&self, group: &Group) -> Value {
        let people = group.members.iter().filter_map(|id| self.w.people.get(id)).map(|p| (p.name.clone(), p.name.as_str()));
        json!({ "group": named(&group.label), "yours": group.maker == Some(self.me), "made_by": group.maker.map(|id| self.w.name(id)), "people": sorted(people) })
    }

    /// 誰要什麼、多久；原因只說有沒有寫。申請之後被刪掉的登入帳號已經沒有名稱，只說有幾個。
    /// Who wants what and for how long; of the reason only whether there is one. Login accounts deleted since have no name any more: only how many there were is told.
    fn request(&self, on: &Tunnel, r: &AccessRequest) -> Value {
        let (there, deleted): (Vec<_>, Vec<_>) = r.usernames().into_iter().map(|id| on.accounts.get(&id)).partition(Option::is_some);
        let accounts = there.into_iter().flatten().map(|a| (a.name.clone(), a.name.as_str()));
        json!({
            "request": r.id,
            "who": self.w.people.get(&r.requester_id).map(|p| p.name.as_str()),
            "wants": { "permission": r.permission, "accounts": sorted(accounts), "deleted_accounts": deleted.len() },
            "for": length(r.duration_secs),
            "asked_at": self.at(&r.created_at),
            "has_reason": !r.reason.trim().is_empty(),
        })
    }

    /// 一點都不差地寫：抄回去就是同一刻。/ Written exactly: copied back, it is the same moment.
    fn at(&self, moment: &str) -> String {
        db_to_iso(moment, self.tz)
    }
}

/// 群組在 `share_set` 裡的寫法。/ A group as `share_set` takes it.
pub(super) fn named(group: &str) -> String {
    format!("group:{group}")
}

/// 「管理」的帳號寫成 `share_set` 收的 `["all"]`。/ The accounts of an ADMIN, written `["all"]` as `share_set` takes them.
fn access(a: &Access) -> Value {
    let accounts = match &a.accounts {
        Accounts::Every => json!(["all"]),
        Accounts::Named(names) => json!(names),
    };
    json!({ "permission": a.level.map(Permission::as_str), "accounts": accounts })
}

/// 兩個物件合成一個。/ Two objects as one.
pub(super) fn with(mut told: Value, more: Value) -> Value {
    if let (Some(told), Value::Object(more)) = (told.as_object_mut(), more) {
        told.extend(more);
    }
    told
}

/// 照名稱排，不看大小寫。/ In the order of the names, whatever their case.
fn in_order<T>(named: impl Iterator<Item = (String, T)>) -> Vec<T> {
    let mut all: Vec<(String, String, T)> = named.map(|(name, what)| (name.to_lowercase(), name, what)).collect();
    all.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    all.into_iter().map(|(_, _, what)| what).collect()
}

pub(super) fn sorted<T: serde::Serialize>(named: impl Iterator<Item = (String, T)>) -> Value {
    json!(in_order(named))
}

/// 秒 → 「8h」：最大的、剛好除得盡的單位。/ Seconds → "8h": the largest unit that goes in evenly.
fn length(secs: i64) -> String {
    let unit = [(86_400, 'd'), (3600, 'h'), (60, 'm')].into_iter().find_map(|(unit, letter)| Some((secs.checked_div(unit).filter(|_| secs.checked_rem(unit) == Some(0))?, letter)));
    let (n, letter) = unit.unwrap_or((secs, 's'));
    format!("{n}{letter}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_change::rule_tests::busy;
    use crate::access_change::samples::*;
    use crate::access_change::{Share, Tunnel};
    use crate::permissions::Permission::{Admin, Edit, View};

    const TAIPEI: i32 = 480;

    fn on_nas(w: &World, me: i64, waiting: &[AccessRequest]) -> Value {
        Listed::new(w, me, TAIPEI).one(NAS, "4f1c", waiting).unwrap()
    }
    /// `nas` 上的這個人。/ This person on `nas`.
    fn person(w: &World, who: &str) -> Value {
        on_nas(w, ROOT, &[])["people"].as_array().unwrap().iter().find(|p| p["who"] == who).cloned().unwrap_or_else(|| panic!("{who} isn't listed"))
    }
    fn has(permission: &str, accounts: &[&str]) -> Value {
        json!({ "permission": permission, "accounts": accounts })
    }
    fn until(mut what: Value, at: Value) -> Value {
        what["until"] = at;
        what
    }
    fn from(at: &str, mut what: Value) -> Value {
        what["from"] = json!(at);
        what
    }

    /// 整份：自己的、經由群組的、兩種都有的、帳號停用的，和暫停中的群組。/ The whole of it: a share of their own, through a group, both, an account switched off, and a paused group.
    #[test]
    fn a_tunnel_is_told_with_everybody_on_it() {
        let someone = |who: &str, has_now: Value, own: bool, groups: &[&str]| {
            let own_share = if own { until(has_now.clone(), Value::Null) } else { Value::Null };
            json!({ "who": who, "switched_off": who == "heidi", "own_share": own_share, "groups": groups, "for_a_while": [], "now": has_now, "later": [] })
        };
        let group = |group: &str, made_by: Option<&str>, in_force: bool, people: &[&str]| {
            json!({ "group": group, "yours": made_by == Some("carol"), "made_by": made_by, "in_force": in_force, "people": people, "permission": "view", "accounts": ["pi"], "until": null })
        };
        let request = |id: i64, requester_id: i64, accounts: &str, permission: Option<&str>, secs: i64, reason: &str| AccessRequest {
            id,
            tunnel_id: NAS,
            requester_id,
            username_ids: accounts.into(),
            permission: permission.map(Into::into),
            duration_secs: secs,
            reason: reason.into(),
            status: "pending".into(),
            created_at: NOW.into(),
            decided_by_id: None,
            decided_at: None,
            ends_at: None,
        };
        // 帳號已經刪掉的人提的、裡面有一個已經不在的登入帳號 / by somebody whose account is gone, for a login account that is gone as well
        let waiting = [request(12, BOB, "[22]", Some("edit"), 8 * 3600, "deploy the fix"), request(13, 99, "[23, 77]", None, 90 * 60, "  "), request(14, GRACE, "[21]", None, 7 * 86_400, ""), request(15, DAVE, "[22]", None, 61, "")];
        assert_eq!(
            on_nas(&busy(), CAROL, &waiting),
            json!({
                "as_of": "2026-12-24T18:00:00+08:00",
                "acting_for": "carol",
                "state": "4f1c",
                "tunnel": "nas",
                "tunnel_id": NAS,
                "owner": "root",
                "asks_first": true,
                "accounts": ["deploy", "pi", "root"],
                "people": [
                    someone("alice", has("admin", &["all"]), true, &[]),
                    someone("bob", has("view", &["pi"]), true, &[]),
                    someone("carol", has("admin", &["all"]), true, &[]),
                    someone("dave", has("view", &["pi"]), false, &["group:ops"]),
                    someone("erin", has("view", &["pi"]), false, &["group:night-shift"]),
                    someone("grace", has("view", &[]), true, &["group:ops"]),
                    someone("heidi", has("admin", &["all"]), true, &[]),
                ],
                "groups": [
                    group("group:day-shift", Some("heidi"), false, &["frank"]),
                    group("group:night-shift", Some("carol"), true, &["erin"]),
                    group("group:ops", None, true, &["dave", "grace"]),
                ],
                "requests": [
                    { "request": 12, "who": "bob", "wants": { "permission": "edit", "accounts": ["root"], "deleted_accounts": 0 }, "for": "8h", "asked_at": "2026-12-24T18:00:00+08:00", "has_reason": true },
                    { "request": 13, "who": null, "wants": { "permission": null, "accounts": ["deploy"], "deleted_accounts": 1 }, "for": "90m", "asked_at": "2026-12-24T18:00:00+08:00", "has_reason": false },
                    { "request": 14, "who": "grace", "wants": { "permission": null, "accounts": ["pi"], "deleted_accounts": 0 }, "for": "7d", "asked_at": "2026-12-24T18:00:00+08:00", "has_reason": false },
                    { "request": 15, "who": "dave", "wants": { "permission": null, "accounts": ["root"], "deleted_accounts": 0 }, "for": "61s", "asked_at": "2026-12-24T18:00:00+08:00", "has_reason": false },
                ],
            })
        );
        assert_eq!(Listed::new(&busy(), CAROL, TAIPEI).one(99, "", &[]), None, "a tunnel that is gone");
    }

    /// 一直有的、只有一陣子的、之後會變成的，各說各的：照抄自己那筆給別人，不會把暫時的變成一直有。
    /// What lasts, what is there for a while and what comes later are told apart: copying somebody's own share to someone else never makes the temporary part last.
    #[test]
    fn what_ends_by_itself_and_what_comes_after_are_told_apart() {
        const NOON_IN_TAIPEI: &str = "2026-12-24T20:00:00+08:00";
        const EVENING_IN_TAIPEI: &str = "2026-12-25T02:40:00+08:00";
        let ops_until_noon = |w: World, members: &[i64]| w.with_group(OPS, None, "ops", members).with_share(OPS_SHARE, OPS, ROOT, View, &[PI], Some(NOON));
        let for_a_while = json!([{ "permission": "admin", "until": NOON_IN_TAIPEI }, { "account": "root", "until": EVENING_IN_TAIPEI }]);
        for (what, w, own_share, groups, short, now, later) in [
            (
                "raised, and one more account",
                nas().with_row(BOB, raised(and_for_a_while(own(View, &[PI]), SU, EVENING), Admin, NOON)),
                until(has("view", &["pi"]), Value::Null),
                json!([]),
                for_a_while.clone(),
                has("admin", &["all"]),
                json!([from(NOON_IN_TAIPEI, has("view", &["pi", "root"])), from(EVENING_IN_TAIPEI, has("view", &["pi"]))]),
            ),
            (
                // 分享中午就結束了，核可的也跟著沒有。/ The share ends at noon, and what was approved goes with it.
                "approved for longer than the share lasts",
                nas().with_row(BOB, crate::access_change::samples::until(raised(and_for_a_while(own(View, &[PI]), SU, EVENING), Edit, EVENING), NOON)),
                until(has("view", &["pi"]), json!(NOON_IN_TAIPEI)),
                json!([]),
                json!([{ "permission": "edit", "until": NOON_IN_TAIPEI }, { "account": "root", "until": NOON_IN_TAIPEI }]),
                has("edit", &["pi", "root"]),
                json!([from(NOON_IN_TAIPEI, json!({ "permission": null, "accounts": [] }))]),
            ),
            (
                // 核可的到中午，之後群組給得一樣多：`for_a_while` 說核可的，做得了什麼看 `later`。/ Approved until noon, and a group gives as much from then on: `for_a_while` is about the approval, and `later` about what they can do.
                "approved until noon, and a group gives as much until the evening",
                nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, Admin, &[], Some(EVENING)).with_row(BOB, crate::access_change::samples::until(raised(own(View, &[PI]), Admin, NOON), NOON)),
                until(has("view", &["pi"]), json!(NOON_IN_TAIPEI)),
                json!(["group:ops"]),
                json!([{ "permission": "admin", "until": NOON_IN_TAIPEI }]),
                has("admin", &["all"]),
                json!([from(EVENING_IN_TAIPEI, json!({ "permission": null, "accounts": [] }))]),
            ),
            (
                "approved until noon, and a group gives as much for good",
                nas().with_ops(Admin, &[], &[BOB]).with_row(BOB, crate::access_change::samples::until(raised(own(View, &[PI]), Admin, NOON), NOON)),
                until(has("view", &["pi"]), json!(NOON_IN_TAIPEI)),
                json!(["group:ops"]),
                json!([{ "permission": "admin", "until": NOON_IN_TAIPEI }]),
                has("admin", &["all"]),
                json!([]),
            ),
            (
                // 核可的加在自己的分享上，跟著它中午就沒了，不管自己寫的期限。/ What was approved sits on a share of their own and goes with it at noon, whatever end it has itself.
                "approved until the evening, and a group gives more for good",
                nas().with_ops(Admin, &[], &[BOB]).with_row(BOB, crate::access_change::samples::until(raised(and_for_a_while(own(View, &[PI]), SU, EVENING), Edit, EVENING), NOON)),
                until(has("view", &["pi"]), json!(NOON_IN_TAIPEI)),
                json!(["group:ops"]),
                json!([{ "permission": "edit", "until": NOON_IN_TAIPEI }, { "account": "root", "until": NOON_IN_TAIPEI }]),
                has("edit", &["pi", "root"]),
                json!([from(NOON_IN_TAIPEI, has("admin", &["all"]))]),
            ),
            (
                // night-shift 中午起又算數，自己就給 root：從那時候起不是核可給的了。/ night-shift counts again from noon on and gives root itself: from then on it isn't the approval's any more.
                "approved until the evening, and another group gives the same from noon on",
                approved(nas().with_ops(View, &[PI], &[BOB]).with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, crate::access_change::samples::until(own(View, &[]), NOON)).with_night(View, &[SU], &[BOB]), BOB, SU, EVENING),
                Value::Null,
                json!(["group:ops"]),
                json!([{ "account": "root", "until": NOON_IN_TAIPEI }]),
                has("view", &["pi", "root"]),
                json!([]),
            ),
            (
                "two groups, the first ends sooner",
                ops_until_noon(nas(), &[BOB]).with_group(LEADS, None, "Leads", &[BOB]).with_share(44, LEADS, ROOT, View, &[DEPLOY], None),
                Value::Null,
                json!(["group:Leads", "group:ops"]),
                json!([]),
                has("view", &["deploy", "pi"]),
                json!([from(NOON_IN_TAIPEI, has("view", &["deploy"]))]),
            ),
            (
                "their own ends, the group's goes on",
                nas().with_ops(View, &[PI], &[BOB]).with_row(BOB, crate::access_change::samples::until(own(Edit, &[PI, SU]), NOON)),
                until(has("edit", &["pi", "root"]), json!(NOON_IN_TAIPEI)),
                json!(["group:ops"]),
                json!([]),
                has("edit", &["pi", "root"]),
                json!([from(NOON_IN_TAIPEI, has("view", &["pi"]))]),
            ),
            (
                "their own ends, and nothing after it",
                nas().with_row(BOB, crate::access_change::samples::until(own(Edit, &[]), NOON)),
                until(has("edit", &[]), json!(NOON_IN_TAIPEI)),
                json!([]),
                json!([]),
                has("edit", &[]),
                json!([from(NOON_IN_TAIPEI, json!({ "permission": null, "accounts": [] }))]),
            ),
            (
                "nothing now, but later on",
                nas().with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, crate::access_change::samples::until(own(View, &[]), EVENING)).with_night(View, &[DEPLOY], &[BOB]),
                Value::Null,
                json!([]),
                json!([]),
                json!({ "permission": null, "accounts": [] }),
                json!([from(EVENING_IN_TAIPEI, has("view", &["deploy"]))]),
            ),
        ] {
            let want = json!({ "who": "bob", "switched_off": false, "own_share": own_share, "groups": groups, "for_a_while": short, "now": now, "later": later });
            assert_eq!(person(&w.stored(), "bob"), want, "{what}");
        }
        // 核可的東西也會在群組給的那一列上。/ What was approved sits on a row a group gives as well.
        let mut w = nas().with_ops(View, &[PI], &[BOB]).stored();
        let row = w.rows.remove(&(NAS, BOB)).unwrap();
        w.rows.insert((NAS, BOB), raised(and_for_a_while(row, SU, EVENING), Admin, NOON));
        let bob = person(&w, "bob");
        assert_eq!((&bob["own_share"], &bob["for_a_while"]), (&Value::Null, &for_a_while));
        // 群組給不了自己分享它的那個人，所以不說他是經由它來的。/ A group gives nothing to whoever shared it, so they aren't said to come through it.
        let w = nas().with_row(ALICE, own(Admin, &[])).with_group(OPS, None, "ops", &[ALICE, BOB]).with_share(OPS_SHARE, OPS, ALICE, View, &[PI], None).stored();
        assert_eq!((&person(&w, "alice")["groups"], &person(&w, "bob")["groups"]), (&json!([]), &json!(["group:ops"])));
    }

    /// 期限照存的寫，一點都不差：抄回去就是同一個期限。/ An end is written exactly as it is kept: copied back, it is the same end.
    #[test]
    fn an_end_can_be_copied_back() {
        let w = nas().with_row(BOB, crate::access_change::samples::until(own(View, &[]), "2026-12-31 15:59:59.999999")).stored();
        let end = person(&w, "bob")["own_share"]["until"].as_str().unwrap().to_string();
        assert_eq!(end, "2026-12-31T23:59:59.999999+08:00");
        assert_eq!(super::super::terms::until(&end, chrono::Utc::now()), Ok(Some("2026-12-31 15:59:59.999999".into())));
    }

    /// 每一條的概況：只有管得了的；群組通到的都要寫，暫停的也寫，看不到的只寫有幾條。
    /// Every tunnel in short: only those they manage; whatever a group reaches is told, paused ones too, and of those out of sight only how many.
    #[test]
    fn the_overview_has_what_this_person_can_share() {
        let (router, cam) = (11, 12);
        let mut w = busy();
        let tunnel = |name: &str, owner: i64| Tunnel { name: name.into(), owner, step_up: false, accounts: Default::default(), default_account: None };
        w.tunnels.extend([(router, tunnel("Router", CAROL)), (cam, tunnel("cam", ROOT))]);
        let share = |tunnel: i64, group: i64, shared_by: i64| Share { tunnel, group, shared_by, level: View, accounts: BTreeSet::new(), expires_at: None };
        // carol 自己的 night-shift 也通到 router 和 cam；cam 是別人的，carol 只看得到。/ carol's own night-shift reaches router and cam as well; cam is somebody else's, carol only sees it.
        w.shares.extend([(51, share(router, NIGHT, CAROL)), (52, share(cam, NIGHT, CAROL)), (53, share(router, OPS, CAROL))]);
        w.rows.insert((cam, CAROL), own(View, &[]));
        // 還沒分享給任何一條的 / shared with no tunnel yet
        let w = w.with_group(35, Some(CAROL), "Friends", &[BOB, HEIDI]).stored();
        let (seen, waiting) = (BTreeSet::from([NAS, router, cam]), HashMap::from([(NAS, 2), (cam, 1)]));

        let on = |tunnel: &str, id: i64, owner: &str, asks_first: bool, people: &[&str], groups: &[&str], waiting: i64| {
            json!({ "tunnel": tunnel, "tunnel_id": id, "owner": owner, "asks_first": asks_first, "people": people, "groups": groups, "waiting_requests": waiting })
        };
        let group = |group: &str, made_by: Option<&str>, people: &[&str], tunnels: &[&str], paused_on: &[&str], other_tunnels: Option<i64>| {
            json!({ "group": group, "yours": made_by == Some("carol"), "made_by": made_by, "people": people, "tunnels": tunnels, "paused_on": paused_on, "other_tunnels": other_tunnels })
        };
        let nas = on("nas", NAS, "root", true, &["alice", "bob", "carol", "dave", "erin", "grace"], &["group:day-shift", "group:night-shift", "group:ops"], 2);
        let day = group("group:day-shift", Some("heidi"), &["frank"], &["nas"], &["nas"], None);
        assert_eq!(
            Listed::new(&w, CAROL, TAIPEI).every(&seen, &waiting, false),
            json!({
                "as_of": "2026-12-24T18:00:00+08:00",
                "acting_for": "carol",
                "only_some_tunnels": false,
                "tunnels": [nas, on("Router", router, "carol", false, &["dave", "erin", "grace"], &["group:night-shift", "group:ops"], 0)],
                "groups": [
                    day,
                    group("group:Friends", Some("carol"), &["bob", "heidi"], &[], &[], Some(0)),
                    group("group:night-shift", Some("carol"), &["erin"], &["nas", "Router"], &[], Some(1)),
                    group("group:ops", None, &["dave", "grace"], &["nas", "Router"], &[], None),
                ],
            })
        );
        // 單看一條時，別條的群組分享不會混進來。/ Looked at alone, a tunnel's list has no other one's groups in it.
        let groups_on = |id: i64| Listed::new(&w, CAROL, TAIPEI).one(id, "", &[]).unwrap()["groups"].as_array().unwrap().iter().map(|g| g["group"].clone()).collect::<Vec<_>>();
        assert_eq!((groups_on(cam), groups_on(router)), (vec![json!("group:night-shift")], vec![json!("group:night-shift"), json!("group:ops")]));
        let through = |tunnel: i64| Listed::new(&w, CAROL, TAIPEI).through(tunnel, DAVE);
        assert_eq!((through(router), through(cam)), (vec!["group:ops".to_string()], vec![]));
        // 只限 nas 的 app：別條的事一樣都不說。/ An app limited to nas: nothing about any other one.
        assert_eq!(
            Listed::new(&w, CAROL, TAIPEI).every(&[NAS].into(), &waiting, true),
            json!({
                "as_of": "2026-12-24T18:00:00+08:00",
                "acting_for": "carol",
                "only_some_tunnels": true,
                "tunnels": [nas],
                "groups": [day, group("group:night-shift", Some("carol"), &["erin"], &["nas"], &[], None), group("group:ops", None, &["dave", "grace"], &["nas"], &[], None)],
            })
        );
    }
}
