//! `share_set` 和 `share_remove`：名稱變成一個人或一個群組，說的變成一個改動，連同讀的是哪一份名單交給 [`crate::access_change`]；做成了就說寫進去的那一份。
//!
//! `share_set` and `share_remove`: a name becomes a person or a group, what was said becomes one change, and it goes to
//! [`crate::access_change`] together with which list was read; once done, what was written is told.

use chrono::Utc;

use super::list::{named, Listed};
use super::names::{self, Miss, Whom};
use super::said::{self, quoted, Voice};
use super::*;
use crate::access_change::{marks, Change, Done, Only, Unfit};
use crate::api::sharing;

/// 說得到的人或群組：編號和名稱。/ The people or groups that can be named: ids and names.
type Known<'a> = Vec<(i64, &'a str)>;

/// 名稱說的是誰（照清單上的寫法），和對方的編號。/ Whom a name means (as the list has them), and their id.
fn whom<'a>(who: &str, people: &Known<'a>, groups: &Known<'a>) -> Result<(Whom<'a>, i64), Miss> {
    Ok(match Whom::read(who) {
        Whom::Person(name) => names::one(name, people, |(_, name)| name, |(id, _)| *id).map(|(id, name)| (Whom::Person(name), *id))?,
        Whom::Group(_) => {
            let found = names::group(who, groups, |(_, name)| name, |(id, _)| *id).map_err(|why| match why {
                Miss::Unknown { near } => Miss::Unknown { near: near.iter().map(|group| named(group)).collect() },
                why => why,
            });
            found.map(|(id, name)| (Whom::Group(name), *id))?
        }
    })
}

/// 這條通道分享給哪些群組：那一筆的編號、群組的編號和名稱。/ The groups this tunnel is shared with: the share's id, the group's id and its name.
fn shares_on(now: &World, tunnel: i64) -> Vec<(i64, i64, &str)> {
    now.shares.iter().filter(|(_, s)| s.tunnel == tunnel).filter_map(|(id, s)| Some((*id, s.group, now.groups.get(&s.group)?.label.as_str()))).collect()
}

/// 照這一份名單想的。/ Worked out from this list.
fn read(tunnel: i64, state: String) -> Only {
    Only { read: Some((tunnel, state)), ..Only::default() }
}

/// 這條通道的名單上有誰：現在或之後用得到它的人，和擁有者。/ Who is on this tunnel's list: those who can use it now or later on, and its owner.
fn people_on(now: &World, tunnel: i64) -> Known<'_> {
    let owner = now.tunnels.get(&tunnel).map(|on| on.owner);
    now.timelines(tunnel).into_keys().chain(owner).filter_map(|id| Some((id, now.people.get(&id)?.name.as_str()))).collect()
}

/// 沒有自己的分享可以拿掉的人：是經由哪些群組來的，或從什麼時候起會進來。None = 有自己的分享。
/// Somebody without a share of their own to take away: through which groups they come, or from when they will. None = they have one.
fn only_through_groups(now: &World, tunnel: i64, person: i64, tz: i32) -> Option<String> {
    if now.rows.get(&(tunnel, person)).is_some_and(|row| row.group_share.is_none()) {
        return None;
    }
    let line = now.timeline(tunnel, person);
    let from = line.held_from(&now.now)?;
    let groups = said::list(&Listed::new(&now.at(from), person, tz).through(tunnel, person), "and");
    let (bob, nas) = (quoted(&now.name(person)), quoted(&now.tunnels.get(&tunnel)?.name));
    let has = if from == now.now { format!("{bob} has {nas} only through {groups}") } else { format!("{bob} can't use {nas} now but would from {} on, through {groups}", said::when(from, tz)) };
    let off = if now.people.get(&person).is_some_and(|p| !p.active) { format!(" {}", said::switched_off(&now.name(person))) } else { String::new() };
    Some(format!("{has}, so there is no share of their own to end.{off} Taking them out of a group reaches every tunnel that group is shared with; ending a group's share takes {nas} from everybody who has it through that group. Ask the person which they mean."))
}

/// 「分享通道」被關掉的人說了一個不在名單上的名字：不說站上有沒有，只說像名單上的哪一個。
/// Somebody with "Share tunnels" turned off named one who isn't on the list: whether they are on the site isn't said, only whom on the list it is like.
fn nothing_there(who: Whom, near: &[String], groups: &Known, tunnel: &str) -> String {
    let (name, near) = match who {
        Whom::Person(name) if groups.iter().any(|(_, group)| *group == name) => (name.to_string(), vec![named(name)]),
        Whom::Person(name) => (name.to_string(), near.to_vec()),
        Whom::Group(name) => (named(name), near.to_vec()),
    };
    let meant = if near.is_empty() { String::new() } else { format!(" Ask the person whether they mean {}.", said::list(&near, "or")) };
    format!("{}, so only what somebody already has can be made smaller, and {} has nothing on {}.{meant}", said::SHARING_OFF, quoted(&name), quoted(tunnel))
}

/// 網頁上管這條通道分享的那一頁。/ The page on the web where this tunnel's sharing is managed.
fn access_page(tunnel: i64) -> String {
    format!("/tunnels/{tunnel}?tab=access")
}

impl Call {
    pub(super) async fn set(&mut self, args: ShareSetArgs) -> Result<Value, No> {
        let level = Permission::from(args.permission);
        let with = if args.accounts.is_empty() { "no accounts".to_string() } else { format!("accounts {}", args.accounts.join(", ")) };
        self.detail = Some(format!("{}: {}, {with}, until {}", args.who, level.as_str(), args.until));
        let (t, now) = self.tunnel_and_now(&args.tunnel).await?;
        let on = now.tunnels.get(&t.id).ok_or_else(|| gone(&t))?;
        let (me, tunnel, shares) = (self.p.user.clone(), t.id, shares_on(&now, t.id));

        // 全站的人；能分享的群組，加上已經分享給的。「分享通道」被關掉的人只能把已經給的改少，所以只在這條通道的名單上找，站上還有誰不說。
        // Everybody on the site; the groups that can be shared with, and those it is shared with already. Somebody with "Share tunnels" turned off can only make smaller what was given, so names
        // are looked for on this tunnel's list alone, and who else is on the site isn't told.
        let gives = !self.p.feature_denied(Feature::TunnelsShare);
        let everybody = if gives { db::users::all_except(&self.state.db, &[]).await? } else { Vec::new() };
        let choices = if gives { db::group_shares::share_choices(&self.state.db, me.id, tunnel).await? } else { Vec::new() };
        let people = if gives { everybody.iter().map(|(id, name, ..)| (*id, name.as_str())).collect() } else { people_on(&now, tunnel) };
        let groups = choices.iter().map(|(id, name, ..)| (*id, name.as_str())).chain(shares.iter().map(|(_, id, name)| (*id, *name))).collect();
        let (who, id) = whom(&args.who, &people, &groups).map_err(|why| match (&why, Whom::read(&args.who)) {
            (Miss::Unknown { near }, said) if !gives => No::Said(nothing_there(said, near, &groups, &on.name)),
            (Miss::Unknown { .. }, Whom::Person(name)) if groups.iter().any(|(_, group)| *group == name) => {
                No::Said(format!("there is no person called {}. {} is a group: ask the person whether they mean everybody in it.", quoted(name), quoted(&named(name))))
            }
            // 要先確認是本人的通道，給人什麼只有網頁做得到。/ On a tunnel that asks for a confirmation, giving is for the web alone.
            _ => self.miss(&why, &args.who, tunnel, !on.step_up),
        })?;

        let accounts = terms::accounts(level, &args.accounts, on).map_err(No::Said)?;
        let ends = terms::until(&args.until, Utc::now()).map_err(No::Said)?;
        let list = accounts.clone().unwrap_or_default();
        let done = match who {
            Whom::Person(name) => {
                if id == t.user_id {
                    return Err(No::Said(format!("{} owns {} and can do everything there already.", quoted(name), quoted(&on.name))));
                }
                // 帳號停用的人：新的給不了，自己已經有的還改得了，跟網頁一樣。/ Somebody whose account is switched off: nothing new can be given, and what they have of their own can still be changed, as on the web.
                let own = now.rows.get(&(tunnel, id)).is_some_and(|row| row.group_share.is_none());
                let off = || now.people.get(&id).map_or_else(|| everybody.iter().any(|(one, .., active)| *one == id && !active), |on_the_list| !on_the_list.active);
                if !own && off() {
                    return Err(No::Said(said::switched_off(name)));
                }
                if own {
                    let edit = Change::Edit { tunnel, person: id, level: Some(level), accounts, expires_at: Some(ends) };
                    sharing::change(&self.state, &me, &t, id, self.ask(edit, read(tunnel, args.state))).await
                } else {
                    let share = Change::Share { tunnel, person: id, by: me.id, level, accounts: list, expires_at: ends };
                    sharing::give(&self.state, &me, &t, id, self.ask(share, read(tunnel, args.state))).await
                }
            }
            Whom::Group(_) => match shares.iter().find(|(_, group, _)| *group == id) {
                Some((share, ..)) => {
                    let edit = Change::EditGroupShare { share: *share, level: Some(level), accounts, expires_at: Some(ends) };
                    sharing::change_group(&self.state, &me, &t, self.ask(edit, read(tunnel, args.state))).await
                }
                None => {
                    let group = db::features::sharing_group(&self.state.db, id).await?.ok_or_else(|| self.stopped(&Stopped::Unfit(Unfit::NoGroup), &access_page(tunnel)))?;
                    let share = Change::GroupShare { tunnel, group: id, by: me.id, level, accounts: list, expires_at: ends };
                    sharing::give_group(&self.state, &me, &t, &group, self.ask(share, read(tunnel, args.state))).await
                }
            },
        };
        let done = done.map_err(|why| self.stopped(&why, &access_page(tunnel)))?;
        Ok(self.told(&done, tunnel, (who, id)).await)
    }

    /// 只在名單上找：拿掉的是看得到的那些，不必問站上還有誰。/ Looks among those on the list only: what is taken away is there to be seen, and who else is on the site doesn't matter.
    pub(super) async fn remove(&mut self, args: ShareRemoveArgs) -> Result<Value, No> {
        self.detail = Some(args.who.clone());
        let (t, now) = self.tunnel_and_now(&args.tunnel).await?;
        let (me, tunnel, shares, nas) = (self.p.user.clone(), t.id, shares_on(&now, t.id), quoted(&t.host_friendly_name));
        let groups = shares.iter().map(|(_, id, name)| (*id, *name)).collect();
        let (who, id) = whom(&args.who, &people_on(&now, tunnel), &groups).map_err(|why| {
            let (who, near) = match (&why, Whom::read(&args.who)) {
                (Miss::Unknown { near }, who) => (who, near),
                // 拿掉自己的分享，也可能換成群組給的、反而更多；是哪一個還不知道。/ Taking away a share of one's own can leave them with more, through a group; which one it is about isn't known yet.
                _ => return self.miss(&why, &args.who, tunnel, now.tunnels.get(&tunnel).is_some_and(|on| !on.step_up)),
            };
            let meant = if near.is_empty() { String::new() } else { format!(" Ask the person whether they mean {}.", said::list(near, "or")) };
            let nothing = match who {
                Whom::Person(name) => format!("{} can't use {nas}", quoted(name)),
                Whom::Group(name) => format!("{nas} isn't shared with {}", quoted(&named(name))),
            };
            No::Said(format!("{nothing}: there is nothing to take away.{meant}"))
        })?;

        let done = match who {
            Whom::Person(name) if id == t.user_id => return Err(No::Said(format!("{} owns {nas}, and an owner can't be taken off their own tunnel.", quoted(name)))),
            Whom::Person(_) => match only_through_groups(&now, tunnel, id, self.tz()) {
                Some(why) => return Err(No::Said(why)),
                None => sharing::end(&self.state, &me, &t, id, self.ask(Change::End { tunnel, person: id }, read(tunnel, args.state))).await,
            },
            Whom::Group(_) => {
                let share = shares.iter().find(|(_, group, _)| *group == id).map(|(share, ..)| *share).unwrap_or_default();
                sharing::end_group(&self.state, &me, &t, self.ask(Change::EndGroupShare { share }, read(tunnel, args.state))).await
            }
        };
        let (done, keys) = done.map_err(|why| self.stopped(&why, &access_page(tunnel)))?;
        let mut told = self.told(&done, tunnel, (who, id)).await;
        told.put("device_keys_removed", json!(keys));
        Ok(told)
    }

    /// 要改的那條通道，和它現在的樣子。/ The tunnel to change, and how it stands now.
    async fn tunnel_and_now(&mut self, name: &str) -> Result<(Tunnel, World), No> {
        let t = self.theirs_to_share(name).await?;
        let now = self.now(&Scope::tunnel(t.id)).await?;
        Ok((t, now))
    }

    /// 名稱對不到剛好一個；`terminal` = 在終端機裡也做得到。/ The name isn't exactly one; `terminal` = it can be done in a terminal as well.
    fn miss(&self, why: &Miss, who: &str, tunnel: i64, terminal: bool) -> No {
        let (kind, name) = match Whom::read(who) {
            Whom::Person(name) => ("person", name),
            // 不只一個的時候，說的是打的那整串。/ Where it is more than one, it is about the whole of what was written.
            Whom::Group(_) if *why == Miss::Twice => ("group", who),
            Whom::Group(name) => ("group", name),
        };
        No::Said(said::miss(why, kind, name, Voice { page: &self.page(&access_page(tunnel)), terminal, tz: self.tz() }))
    }

    /// 做成了什麼，帶著下一次要用的 `state`；這時候讀不到的話是 null，請 app 再看一次名單。
    /// What was done, with the `state` for the next call; null when it can't be read just now, and the app looks at the list again.
    async fn told(&self, done: &Done, tunnel: i64, who: (Whom<'_>, i64)) -> Value {
        let mut told = done::on_a_tunnel(done, tunnel, who, self.p.user.id, self.tz()).unwrap_or_else(|| json!({ "done": true }));
        let mark = marks(&self.state, &done.after, [tunnel]).await.ok().and_then(|mut marks| marks.remove(&tunnel));
        told.put("state", json!(mark));
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_change::samples::*;
    use crate::access_change::{Share, Tunnel};
    use crate::permissions::Permission::{Admin, Edit, View};

    /// 名單只有這一條通道的：別條上的人和群組不會被當成在這裡。/ A list is one tunnel's alone: nobody on another one is taken for being on it.
    #[test]
    fn only_those_on_this_tunnel_can_be_taken_off_it() {
        const CAM: i64 = 12;
        let mut w = nas().with_row(BOB, own(View, &[])).with_ops(View, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[ERIN]).stored();
        w.tunnels.insert(CAM, Tunnel { name: "cam".into(), owner: ALICE, step_up: false, accounts: Default::default(), default_account: None });
        w.rows.insert((CAM, FRANK), own(View, &[]));
        w.shares.insert(77, Share { tunnel: CAM, group: LEADS, shared_by: ALICE, level: View, accounts: Default::default(), expires_at: None });
        assert_eq!((people_on(&w, NAS), shares_on(&w, NAS)), (vec![(BOB, "bob"), (DAVE, "dave"), (ROOT, "root")], vec![(OPS_SHARE, OPS, "ops")]));
        assert_eq!((people_on(&w, CAM), shares_on(&w, CAM)), (vec![(ERIN, "erin"), (FRANK, "frank"), (ALICE, "alice")], vec![(77, LEADS, "leads")]));
    }

    /// 回答裡的名稱照名單上的寫，所以抄回去說的是同一個。/ An answer has the name the list has, so copied back it means the same one.
    #[test]
    fn a_name_that_is_found_is_the_lists() {
        let (people, groups): (Known, Known) = (vec![(BOB, "bob"), (DAVE, "group:ops")], vec![(OPS, "ops"), (LEADS, "group:leads")]);
        let near = |names: &[&str]| Err(Miss::Unknown { near: names.iter().map(|n| n.to_string()).collect() });
        for (who, want) in [
            ("bob", Ok((Whom::Person("bob"), BOB))),
            ("group:ops", Ok((Whom::Group("ops"), OPS))),
            ("group:group:leads", Ok((Whom::Group("group:leads"), LEADS))),
            // 自己就叫 `group:leads` 的那一個，不會因為沒有 `leads` 就算它 / the one that is itself called `group:leads` isn't taken for it just because there is no `leads`
            ("group:leads", near(&["group:group:leads"])),
            // 找人就只在人裡面找，叫得像群組的人也一樣 / a person is looked for among people only, one with a name like a group's too
            ("ops", near(&["group:ops"])),
            ("group:opps", near(&["group:ops"])),
        ] {
            assert_eq!(whom(who, &people, &groups), want, "{who}");
        }
    }

    /// 沒有自己的分享可以拿掉的，說是經由哪些群組來；現在還進不來、晚點才會的，說從什麼時候起。
    /// With no share of their own to take away, it says which groups they come through; for somebody who gets in only later on, from when.
    #[test]
    fn without_a_share_of_their_own_it_says_what_lets_them_in() {
        let groups = |by: &str, off: &str| format!("so there is no share of their own to end.{off} Taking them out of a group reaches every tunnel that group is shared with; ending {by}'s share takes \"nas\" from everybody who has it through that group. Ask the person which they mean.");
        // carol 今晚起才是「管理」，她的群組那時候才算數。/ carol is an admin from this evening on, and only then does her group count.
        let later = nas().with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, until(own(View, &[]), EVENING)).with_night(View, &[DEPLOY], &[BOB]);
        for (what, w, who, want) in [
            ("a share of their own", nas().with_row(BOB, own(View, &[])), (BOB, "bob"), None),
            ("a share of their own, and a group", nas().with_row(DAVE, own(View, &[])).with_ops(Edit, &[PI], &[DAVE]), (DAVE, "dave"), None),
            ("a group", nas().with_ops(View, &[PI], &[DAVE]), (DAVE, "dave"), Some(format!("\"dave\" has \"nas\" only through \"group:ops\", {}", groups("a group", "")))),
            ("a group, later on", later.clone(), (BOB, "bob"), Some(format!("\"bob\" can't use \"nas\" now but would from 2026-12-25T02:40:00+08:00 on, through \"group:night-shift\", {}", groups("a group", "")))),
            (
                "the same, with an account that is switched off",
                {
                    let mut w = later.clone();
                    w.people.get_mut(&BOB).unwrap().active = false;
                    w
                },
                (BOB, "bob"),
                Some(format!("\"bob\" can't use \"nas\" now but would from 2026-12-25T02:40:00+08:00 on, through \"group:night-shift\", {}", groups("a group", " \"bob\" can't sign in to Telepy at all: their account is switched off, and only an administrator can switch it on again."))),
            ),
        ] {
            let w = w.stored();
            assert!(people_on(&w, NAS).contains(&who), "{what}: they can be named");
            assert_eq!(only_through_groups(&w, NAS, who.0, 480), want, "{what}");
        }
        assert!(!people_on(&nas().with_group(LEADS, None, "leads", &[ERIN]).stored(), NAS).iter().any(|(id, _)| *id == ERIN), "a group it isn't shared with lets nobody in");
    }
}
