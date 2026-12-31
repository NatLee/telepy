//! 改動本身在紀錄裡的那一行。誰因此多了或少了什麼，另外一人一行（[`words::line`]）。
//! The log's line about the change itself. Who has more or less because of it gets a line each ([`words::line`]).

use std::collections::BTreeSet;

use super::actor::{Actor, Via};
use super::apply::Change;
use super::words;
use super::world::{Group, World};
use crate::util::{bare_or_quoted, listed_whole, quoted, utc_minutes};

#[derive(Debug, Clone, PartialEq)]
pub struct Headline {
    /// 事件的種類。/ The event's kind.
    pub kind: &'static str,
    /// None = 不屬於哪一條通道。/ None = about no tunnel in particular.
    pub tunnel: Option<i64>,
    pub text: String,
    /// 說的是誰的存取：他讀得到這一行，也不必再為他另寫一行。/ Whose access it tells of: they may read the line, and need no other of their own.
    pub about: Option<i64>,
}

pub fn headlines(before: &World, after: &World, by: &Actor, changes: &[Change]) -> Vec<Headline> {
    let say = Say { before, after, by };
    if by.via == Via::Time {
        return say.ran_out();
    }
    changes.iter().flat_map(|change| say.change(change)).collect()
}

struct Say<'a> {
    before: &'a World,
    after: &'a World,
    by: &'a Actor,
}

fn on(tunnel: i64, text: String) -> Headline {
    Headline { kind: "group_share", tunnel: Some(tunnel), text, about: None }
}

fn admins(text: String) -> Headline {
    Headline { kind: "share_group", tunnel: None, text, about: None }
}

fn login(tunnel: i64, text: String) -> Headline {
    Headline { kind: "login_account", tunnel: Some(tunnel), text, about: None }
}

/// 「the group "ops"」；某個人自己建的是「the personal group "…"」。/ "the group "ops"", or "the personal group "…"" for one somebody made.
fn named(g: &Group) -> String {
    format!("the {}group {}", if g.maker.is_some() { "personal " } else { "" }, quoted(&g.label))
}

impl Say<'_> {
    fn change(&self, change: &Change) -> Vec<Headline> {
        let by = &self.by;
        match change {
            Change::Grant { .. } => self.grant(change).into_iter().collect(),
            Change::GroupShare { tunnel, group, .. } => {
                let given = self.after.shares.values().find(|s| (s.tunnel, s.group) == (*tunnel, *group)).zip(self.after.tunnels.get(tunnel));
                let what = given.map(|(share, t)| words::holds(&share.row(), t)).unwrap_or_default();
                self.group(*group).map(|g| on(*tunnel, format!("{by} shared {} with {}: {what}", self.nas(*tunnel), named(g)))).into_iter().collect()
            }
            Change::EditGroupShare { share, .. } => self.edited(*share).into_iter().collect(),
            Change::EndGroupShare { share } => {
                let gone = self.before.shares.get(share).and_then(|s| Some((s.tunnel, self.group(s.group)?)));
                gone.map(|(tunnel, g)| on(tunnel, format!("{by} stopped sharing {} with {}", self.nas(tunnel), named(g)))).into_iter().collect()
            }
            Change::DeleteGroup { group } => self.deleted(*group),
            Change::Members { group, .. } => self.members(*group),
            Change::RenameAccount { tunnel, account, .. } => self.renamed(*tunnel, *account).into_iter().collect(),
            Change::DeleteAccount { tunnel, account } => self.removed(*tunnel, *account).into_iter().collect(),
            // 其他的，每個人那一行就說完了。/ For the rest, the line about each person says it all.
            Change::Share { .. } | Change::Edit { .. } | Change::End { .. } | Change::Active { .. } => Vec::new(),
        }
    }

    /// 沒有人被允許用的帳號改了名字，也要說：通道的設定變了。/ Told even when nobody was allowed the account: the tunnel's settings changed.
    fn renamed(&self, tunnel: i64, account: i64) -> Option<Headline> {
        let (t, is) = (self.before.tunnels.get(&tunnel)?, self.after.tunnels.get(&tunnel)?.accounts.get(&account)?);
        let was = t.accounts.get(&account).filter(|was| was.name != is.name)?;
        Some(login(tunnel, format!("{} renamed the login account {} of {} to {}", self.by, bare_or_quoted(&was.name), t.name, bare_or_quoted(&is.name))))
    }

    fn removed(&self, tunnel: i64, account: i64) -> Option<Headline> {
        let t = self.before.tunnels.get(&tunnel)?;
        let default = if t.default_account == Some(account) { ", which was the default" } else { "" };
        Some(login(tunnel, format!("{} removed the login account {} of {}{default}", self.by, bare_or_quoted(&t.accounts.get(&account)?.name), t.name)))
    }

    /// 時間到了的群組分享。/ Group shares whose time came.
    fn ran_out(&self) -> Vec<Headline> {
        let over = self.before.shares.iter().filter(|(id, _)| !self.after.shares.contains_key(id));
        over.filter_map(|(_, s)| Some(on(s.tunnel, format!("The share of {} with {} expired", self.nas(s.tunnel), named(self.group(s.group)?))))).collect()
    }

    /// 核可了一個申請；對方早就有了也寫：有人決定過。/ A request approved; written even when they had it all already: somebody decided.
    fn grant(&self, change: &Change) -> Option<Headline> {
        let Change::Grant { request, tunnel, person, level, accounts, until, .. } = change else { return None };
        let known = &self.after.tunnels.get(tunnel)?.accounts;
        let until = self.after.approval_holds(*tunnel, *person, *level, accounts, until).unwrap_or_else(|| until.clone());
        let accounts: Vec<String> = accounts.iter().filter_map(|a| Some(known.get(a)?.name.clone())).collect();
        let (by, who, asked, until) = (&self.by, self.after.name(*person), words::asked(&accounts, 0, *level), utc_minutes(&until));
        let text = format!("access request #{request}: {by} approved {who}'s request for {asked} until {until}");
        Some(Headline { kind: "access_request", tunnel: Some(*tunnel), text, about: Some(*person) })
    }

    fn edited(&self, share: i64) -> Option<Headline> {
        let (was, is) = (self.before.shares.get(&share)?, self.after.shares.get(&share)?);
        let what = words::settings((&was.row(), self.before.tunnels.get(&was.tunnel)?), (&is.row(), self.after.tunnels.get(&is.tunnel)?));
        let g = self.group(is.group)?;
        (!what.is_empty()).then(|| on(is.tunnel, format!("{} changed the share of {} with {}: {what}", self.by, self.nas(is.tunnel), named(g))))
    }

    /// 每一條分享給它的通道一行；管理員維護的群組，再一行給管理員看。/ A line on every tunnel shared with it and, for an admin-kept group, one for the admins.
    fn deleted(&self, group: i64) -> Vec<Headline> {
        let Some(g) = self.group(group) else { return Vec::new() };
        let shared: Vec<i64> = self.before.shares.values().filter(|s| s.group == group).map(|s| s.tunnel).collect();
        let whole = g.maker.is_none().then(|| admins(format!("{} deleted {} ({} tunnel shares ended)", self.by, named(g), shared.len())));
        let each = shared.into_iter().map(|t| on(t, format!("The share of {} with {} ended: {} deleted the group", self.nas(t), named(g), self.by)));
        each.chain(whole).collect()
    }

    /// 進出的人。個人群組只有建立的人看得到，所以只在有人自己退出時，跟分享給它的通道說一聲。
    /// Who joined and who left. A personal group is seen by its maker only, so just someone leaving it by themselves is told, on the
    /// tunnels shared with it.
    fn members(&self, group: i64) -> Vec<Headline> {
        let none = BTreeSet::new();
        let of = |w: &'_ World| w.groups.get(&group).map_or_else(|| none.clone(), |g| g.members.clone());
        let (was, is) = (of(self.before), of(self.after));
        let Some(g) = self.group(group) else { return Vec::new() };
        let names = |of: Vec<&i64>| listed_whole(&of.into_iter().map(|p| self.after.name(*p)).collect::<Vec<_>>());
        if let Some(maker) = g.maker {
            let me = self.by.person.as_ref().filter(|(me, _)| was.contains(me) && !is.contains(me));
            let shared = self.before.shares.values().filter(|s| s.group == group && me.is_some());
            return shared.map(|s| on(s.tunnel, format!("{} left {}'s personal group {}", self.by, self.after.name(maker), quoted(&g.label)))).collect();
        }
        let moved = [("added", names(is.difference(&was).collect())), ("removed", names(was.difference(&is).collect()))];
        let moved: Vec<String> = moved.into_iter().filter(|(_, who)| !who.is_empty()).map(|(did, who)| format!("{did} {who}")).collect();
        if moved.is_empty() {
            return Vec::new();
        }
        vec![admins(format!("{} changed {}: {}", self.by, named(g), moved.join("; ")))]
    }

    /// 刪掉的群組只在之前的那一份裡。/ A deleted group is only in the picture from before.
    fn group(&self, id: i64) -> Option<&Group> {
        self.before.groups.get(&id).or(self.after.groups.get(&id))
    }

    fn nas(&self, tunnel: i64) -> String {
        let t = self.after.tunnels.get(&tunnel).or(self.before.tunnels.get(&tunnel));
        t.map_or_else(|| format!("#{tunnel}"), |t| quoted(&t.name))
    }
}

#[cfg(test)]
mod tests {
    use super::super::apply::MemberEdit;
    use super::super::samples::*;
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    fn as_(id: i64, name: &str) -> Actor {
        Actor::web(id, name)
    }

    /// 這個改動寫的行：（種類, 通道, 內容）。/ The lines a change writes: (kind, tunnel, text).
    fn said(w: &World, by: &Actor, change: Change) -> Vec<(&'static str, Option<i64>, String)> {
        let after = w.apply(std::slice::from_ref(&change)).unwrap();
        headlines(w, &after, by, &[change]).into_iter().map(|h| (h.kind, h.tunnel, h.text)).collect()
    }

    #[test]
    fn an_approval_is_told_with_what_was_asked_for() {
        let grant = |level, accounts: &[i64]| Change::Grant { request: 7, tunnel: NAS, person: BOB, by: ALICE, level, accounts: accounts.iter().copied().collect(), until: NOON.into() };
        let ci = Actor { via: Via::Token { name: "ci".into() }, ..as_(ALICE, "alice") };
        let cases = [
            (own(View, &[PI]), as_(ALICE, "alice"), grant(Some(Edit), &[SU]), "access request #7: alice approved bob's request for root and Edit permission until 2026-12-24 12:00 UTC"),
            (own(View, &[]), ci, grant(None, &[PI, SU]), "access request #7: alice via API token \"ci\" approved bob's request for pi and root until 2026-12-24 12:00 UTC"),
            (own(Admin, &[]), as_(ALICE, "alice"), grant(Some(Edit), &[]), "access request #7: alice approved bob's request for Edit permission until 2026-12-24 12:00 UTC"),
            // 自己的分享先到期：說的是那個時候。/ Their own share ends first: that is the moment told.
            (until(own(View, &[]), HALF_PAST_TEN), as_(ALICE, "alice"), grant(None, &[SU]), "access request #7: alice approved bob's request for root until 2026-12-24 10:30 UTC"),
        ];
        for (row, by, change, text) in cases {
            let w = nas().with_row(BOB, row).stored();
            let after = w.apply(std::slice::from_ref(&change)).unwrap();
            assert_eq!(headlines(&w, &after, &by, &[change]), [Headline { kind: "access_request", tunnel: Some(NAS), text: text.into(), about: Some(BOB) }]);
        }
    }

    #[test]
    fn a_change_to_a_group_is_told_once_however_many_people_it_reaches() {
        let ops = nas().with_ops(View, &[PI], &[BOB, DAVE]).stored();
        let night = nas().with_row(CAROL, own(Admin, &[])).with_night(View, &[], &[DAVE, ERIN]).stored();
        let empty = nas().with_group(OPS, None, "ops", &[]).with_group(NIGHT, Some(CAROL), "night-shift", &[]).stored();
        let share = |group, level, accounts: &[i64], at: Option<&str>| Change::GroupShare { tunnel: NAS, group, by: ROOT, level, accounts: accounts.iter().copied().collect(), expires_at: at.map(Into::into) };
        let edit = |level, accounts: Option<&[i64]>, at: Option<Option<&str>>| Change::EditGroupShare { share: OPS_SHARE, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at: at.map(|at| at.map(Into::into)) };
        let members = |group, add: &[i64], remove: &[i64]| Change::Members { group, edit: MemberEdit::Delta { add: add.iter().copied().collect(), remove: remove.iter().copied().collect() } };
        let nas_says = |text: &str| ("group_share", Some(NAS), text.to_string());
        let admins = |text: &str| ("share_group", None, text.to_string());
        let (root, scim) = (as_(ROOT, "root"), Actor::directory("SCIM"));
        let cases = [
            (&empty, &root, share(OPS, View, &[PI], Some(NOON)), vec![nas_says("root shared \"nas\" with the group \"ops\": view, accounts pi, until 2026-12-24 12:00 UTC")]),
            (&empty, &as_(CAROL, "carol"), share(NIGHT, Admin, &[], None), vec![nas_says("carol shared \"nas\" with the personal group \"night-shift\": admin, no end")]),
            (&ops, &root, edit(Some(Edit), Some(&[PI, SU]), Some(Some(NOON))), vec![nas_says("root changed the share of \"nas\" with the group \"ops\": permission view → edit; accounts pi → pi, root; end none → 2026-12-24 12:00 UTC")]),
            // 送來的跟現在一樣：沒有什麼好寫。/ What was sent is how it is: nothing to say.
            (&ops, &root, edit(Some(View), Some(&[PI]), Some(None)), vec![]),
            (&ops, &root, Change::EndGroupShare { share: OPS_SHARE }, vec![nas_says("root stopped sharing \"nas\" with the group \"ops\"")]),
            (&ops, &root, Change::DeleteGroup { group: OPS }, vec![nas_says("The share of \"nas\" with the group \"ops\" ended: root deleted the group"), admins("root deleted the group \"ops\" (1 tunnel shares ended)")]),
            (&empty, &root, Change::DeleteGroup { group: OPS }, vec![admins("root deleted the group \"ops\" (0 tunnel shares ended)")]),
            (&ops, &root, members(OPS, &[ERIN, CAROL, BOB], &[DAVE]), vec![admins("root changed the group \"ops\": added carol, erin; removed dave")]),
            (&ops, &scim, members(OPS, &[ERIN], &[]), vec![admins("company directory sync (\"SCIM\") changed the group \"ops\": added erin")]),
            (&ops, &root, members(OPS, &[BOB], &[ERIN]), vec![]),
            // 個人群組有誰，只有建立的人看得到。/ Who is in a personal group is seen by its maker only.
            (&night, &as_(CAROL, "carol"), members(NIGHT, &[BOB], &[ERIN]), vec![]),
            (&night, &as_(ERIN, "erin"), members(NIGHT, &[], &[ERIN]), vec![nas_says("erin left carol's personal group \"night-shift\"")]),
            (&night, &as_(CAROL, "carol"), Change::DeleteGroup { group: NIGHT }, vec![nas_says("The share of \"nas\" with the personal group \"night-shift\" ended: carol deleted the group")]),
            // 只關一個人的事，那個人那一行就說完了。/ About one person only: that person's line says it all.
            (&night, &root, Change::End { tunnel: NAS, person: CAROL }, vec![]),
        ];
        for (w, by, change, want) in cases {
            assert_eq!(said(w, by, change.clone()), want, "{change:?}");
        }
    }

    /// 變了沒有，看的是哪幾個帳號，不是寫出來的字：帳號可以真的叫 every 或 none。
    /// Whether it changed goes by the accounts and not by how they are written: one may really be called every, or none.
    #[test]
    fn an_account_called_like_a_word_of_the_sentence_is_still_told() {
        let called = |su: &str, deploy: &str, accounts: &[i64]| {
            let mut w = nas();
            for (id, name) in [(SU, su), (DEPLOY, deploy)] {
                w.tunnels.get_mut(&NAS).unwrap().accounts.get_mut(&id).unwrap().name = name.into();
            }
            w.with_ops(View, accounts, &[BOB]).stored()
        };
        let edit = |level, accounts: &[i64]| Change::EditGroupShare { share: OPS_SHARE, level, accounts: Some(accounts.iter().copied().collect()), expires_at: None };
        for (w, change, want) in [
            (called("every", "none", &[PI]), edit(None, &[SU]), Some("accounts pi → \"every\"")),
            (called("every", "none", &[]), edit(None, &[DEPLOY]), Some("accounts none → \"none\"")),
            // 兩個帳號寫出來一樣（引號換成了單引號），還是換了一個。/ Two that read the same, their quotes turned into single ones, are still another account.
            (called("a \"b\"", "a 'b'", &[SU]), edit(None, &[DEPLOY]), Some("accounts changed (\"a 'b'\")")),
            // 「管理」本來就是每一個帳號。/ ADMIN is every account to begin with.
            (called("every", "none", &[PI]), edit(Some(Admin), &[]), Some("permission view → admin")),
        ] {
            let want: Vec<_> = want.map(|what| ("group_share", Some(NAS), format!("root changed the share of \"nas\" with the group \"ops\": {what}"))).into_iter().collect();
            assert_eq!(said(&w, &as_(ROOT, "root"), change.clone()), want, "{change:?}");
        }
    }

    #[test]
    fn a_login_account_is_told_of_whether_or_not_somebody_may_use_it() {
        let (w, nat) = (nas().with_row(BOB, own(View, &[PI])).stored(), as_(ROOT, "root"));
        let ci = Actor { via: Via::Token { name: "ci".into() }, ..as_(ALICE, "alice") };
        let rename = |account, to: &str| Change::RenameAccount { tunnel: NAS, account, name: to.into() };
        for (by, change, want) in [
            (&nat, rename(PI, "admin"), Some("root renamed the login account pi of nas to admin")),
            (&ci, rename(DEPLOY, "ship"), Some("alice via API token \"ci\" renamed the login account deploy of nas to ship")),
            // 改成一樣的名字。/ To the name it has.
            (&nat, rename(PI, "pi"), None),
            (&nat, Change::DeleteAccount { tunnel: NAS, account: PI }, Some("root removed the login account pi of nas, which was the default")),
            (&nat, Change::DeleteAccount { tunnel: NAS, account: DEPLOY }, Some("root removed the login account deploy of nas")),
        ] {
            assert_eq!(said(&w, by, change.clone()), want.map(|text| ("login_account", Some(NAS), text.to_string())).into_iter().collect::<Vec<_>>(), "{change:?}");
        }
    }

    #[test]
    fn a_group_share_that_ran_out_is_told_once_however_many_people_it_reached() {
        let w = nas().with_group(OPS, None, "ops", &[BOB, DAVE]).with_share(OPS_SHARE, OPS, ALICE, View, &[PI], Some(NOON)).with_night(View, &[PI], &[ERIN]).stored();
        let then = World { now: NOON.into(), ..w };
        let after = then.apply(&[]).unwrap();
        let text = "The share of \"nas\" with the group \"ops\" expired".to_string();
        assert_eq!(headlines(&then, &after, &Actor::time(), &[]), [Headline { kind: "group_share", tunnel: Some(NAS), text, about: None }]);
    }
}
