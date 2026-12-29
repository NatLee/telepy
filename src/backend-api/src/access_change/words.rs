//! 紀錄裡的句子：誰，用哪個登入，讓誰在哪條通道從什麼變成什麼。沒被點名的人，寫出是誰的哪個動作造成的。
//! The log's sentences: who, with which sign-in, made what of whose access to which tunnel. For someone the change did
//! not name, whose action caused it.

use std::fmt;

use super::actor::{Actor, Via};
use super::apply::Change;
use super::lines::{Line, Settings, Shift};
use super::timeline::Timeline;
use super::world::{Group, Row, Tunnel, World};
use crate::permissions::Permission;
use crate::util::{bare_or_quoted, quoted, utc_minutes, went};

/// 從哪裡來。/ The way in.
impl fmt::Display for Via {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Via::Web => f.write_str("the web"),
            Via::Cli { host, sign_in, .. } if host.is_empty() => write!(f, "telepy CLI (sign-in {sign_in})"),
            Via::Cli { host, sign_in, verified: true } => write!(f, "telepy CLI ({}, sign-in {sign_in})", bare_or_quoted(host)),
            Via::Cli { host, sign_in, verified: false } => write!(f, "telepy CLI ({}, name not verified, sign-in {sign_in})", bare_or_quoted(host)),
            Via::Token { name } => write!(f, "API token {}", quoted(name)),
            Via::TunnelToken { name } => write!(f, "tunnel token {}", quoted(name)),
            Via::App { name, sign_in } => write!(f, "the app {} (sign-in {sign_in})", quoted(name)),
            Via::Directory { provider } if provider.is_empty() => f.write_str("company directory sync"),
            Via::Directory { provider } => write!(f, "company directory sync ({})", quoted(provider)),
            // 帳號可以叫做 Telepy 或 telepy-server，可是名稱裡沒有空格：這兩個寫法不會是誰的名字。
            // An account may be called Telepy or telepy-server, but no name has a space in it: neither of these is anybody's.
            Via::Time => f.write_str("Telepy itself"),
            Via::Console => f.write_str("telepy-server (command line)"),
        }
    }
}

/// 誰，用哪個登入；網頁就只寫名字。/ Who, with which sign-in; only the name for the web.
impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.person, &self.via) {
            (Some((_, name)), Via::Web) => f.write_str(&bare_or_quoted(name)),
            (Some((_, name)), via) => write!(f, "{} via {via}", bare_or_quoted(name)),
            (None, via) => via.fmt(f),
        }
    }
}

/// 存取申請要的，或暫時給過的：「root, pi and Edit permission」。`gone`：其中後來被刪掉的登入帳號有幾個，它們已經沒有名稱。
/// What an access request asks for, or gave for a while: "root, pi and Edit permission". `gone`: how many of the login accounts have been deleted since; those have no name any more.
pub fn asked(accounts: &[String], gone: usize, level: Option<Permission>) -> String {
    let mut items: Vec<String> = accounts.iter().map(|a| bare_or_quoted(a)).collect();
    items.extend(match gone {
        0 => None,
        1 => Some("a deleted account".to_string()),
        n => Some(format!("{n} deleted accounts")),
    });
    items.extend(level.map(|l| format!("{} permission", l.display())));
    match items.split_last() {
        // 要的登入帳號後來都刪掉了。/ Every login account that was asked for has been deleted since.
        None => "nothing that is still there".to_string(),
        Some((only, [])) => only.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// 一筆分享給了什麼：「view, accounts pi, no end」。/ What a share gives: "view, accounts pi, no end".
pub fn holds(row: &Row, tunnel: &Tunnel) -> String {
    format!("{}, {}", gives(row, tunnel), ends(row).unwrap_or_else(|| "no end".to_string()))
}

/// 清單上的一筆，說成一句。/ One entry of the list, as a sentence.
pub fn line(l: &Line, before: &World, after: &World, by: &Actor, changes: &[Change]) -> String {
    let say = Say { l, before, after, by };
    let own = |row: &Option<Row>| row.as_ref().is_some_and(|r| r.group_share.is_none());
    let sets = |c: &Change| matches!(c, Change::Share { tunnel, person, .. } | Change::Edit { tunnel, person, .. } | Change::End { tunnel, person } if (*tunnel, *person) == (l.tunnel, l.person));
    match (own(&l.row_before), own(&l.row_after), changes.iter().any(sets)) {
        (true, false, true) => say.ended(),
        (true, false, false) => say.expired(),
        (had, true, true) => say.set(had),
        _ => say.reached(changes),
    }
}

/// 「view, accounts pi」，有期限的再加上「until …」。/ "view, accounts pi", and "until …" when it ends.
pub(super) fn what(row: &Row, tunnel: &Tunnel) -> String {
    [Some(gives(row, tunnel)), ends(row)].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

fn ends(row: &Row) -> Option<String> {
    row.expires_at.as_deref().map(|at| format!("until {}", utc_minutes(at)))
}

/// 「view, accounts pi」/ "view, accounts pi"
fn gives(row: &Row, tunnel: &Tunnel) -> String {
    let accounts = match names(row, tunnel).as_str() {
        _ if row.level == Permission::Admin => String::new(),
        "" => ", no accounts".to_string(),
        some => format!(", accounts {some}"),
    };
    format!("{}{accounts}", level(row))
}

/// 「view」；暫時提高的寫成「view (edit until …)」。/ "view", or "view (edit until …)" with a raise.
fn level(row: &Row) -> String {
    let raise = row.raise.as_ref().map(|r| format!(" ({} until {})", r.level.as_str(), utc_minutes(&r.until))).unwrap_or_default();
    format!("{}{raise}", row.level.as_str())
}

/// 「pi, deploy (until …)」，照登記的順序。/ "pi, deploy (until …)", in the order they were registered.
fn names(row: &Row, tunnel: &Tunnel) -> String {
    let named = row.accounts.iter().filter_map(|(id, until)| Some((bare_or_quoted(&tunnel.accounts.get(id)?.name), until)));
    let each = named.map(|(name, until)| until.as_ref().map(|at| format!("{name} (until {})", utc_minutes(at))).unwrap_or(name));
    each.collect::<Vec<_>>().join(", ")
}

/// 設定改了哪幾樣：「permission view → edit; accounts pi → pi, root」。比的是值（[`Settings`]），不是寫出來的字。
/// Which settings changed: "permission view → edit; accounts pi → pi, root". The values are compared ([`Settings`]), not how they are written.
pub(super) fn settings(was: (&Row, &Tunnel), is: (&Row, &Tunnel)) -> String {
    let accounts = |(row, t): (&Row, &Tunnel)| match names(row, t) {
        _ if row.level == Permission::Admin => "every".to_string(),
        none if none.is_empty() => "none".to_string(),
        some => some,
    };
    let end = |(row, _): (&Row, &Tunnel)| row.expires_at.as_deref().map_or_else(|| "none".to_string(), utc_minutes);
    let (had, has) = (Settings::new(was.0, was.1), Settings::new(is.0, is.1));
    [
        (had.level != has.level).then(|| went("permission", &level(was.0), &level(is.0))),
        // 變成「管理」就是每一個帳號，前一樣已經說了。/ Once it is ADMIN it is every account, which the one before has said.
        (has.accounts.is_some() && had.accounts != has.accounts).then(|| went("accounts", &accounts(was), &accounts(is))),
        (had.expires_at != has.expires_at).then(|| went("end", &end(was), &end(is))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("; ")
}

/// 那一筆是哪個群組給的。/ The group that gives a row.
pub(super) fn giver<'w>(w: &'w World, row: Option<&Row>) -> Option<(i64, &'w Group)> {
    let id = w.shares.get(&row?.group_share?)?.group;
    Some((id, w.groups.get(&id)?))
}

/// 自己的分享沒有了，現在靠哪個群組、有什麼。/ What someone has through a group now that their own share is gone.
#[derive(Debug, Clone, PartialEq)]
pub struct Still {
    pub group: String,
    gives: String,
}

impl Still {
    /// 現在沒有群組給的就是 None。/ None when no group gives it now.
    pub fn of(w: &World, tunnel: i64, person: i64) -> Option<Still> {
        let row = w.rows.get(&(tunnel, person));
        let (_, group) = giver(w, row)?;
        Some(Still { group: group.label.clone(), gives: what(row?, w.tunnels.get(&tunnel)?) })
    }
}

impl fmt::Display for Still {
    /// 接在「You now have」後面。/ Goes after "You now have".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "what the group {} gives: {}", quoted(&self.group), self.gives)
    }
}

fn through(giver: Option<(i64, &Group)>) -> String {
    giver.map(|(_, g)| format!(" through the group {}", quoted(&g.label))).unwrap_or_default()
}

/// 一句話要用到的東西。/ What a sentence is made from.
struct Say<'a> {
    l: &'a Line,
    before: &'a World,
    after: &'a World,
    by: &'a Actor,
}

impl Say<'_> {
    /// 有人拿走了，或自己離開。/ Someone took it away, or they left.
    fn ended(&self) -> String {
        let (by, bob, nas) = (self.by, self.name(self.l.person), self.tunnel());
        match (self.now_through(), self.is_the_actor(self.l.person)) {
            (Some(now), true) => format!("{by} ended their own share of {nas}{now}"),
            (Some(now), false) => format!("{by} ended {bob}'s own share of {nas}{now}"),
            (None, true) => format!("{by} left {nas}"),
            (None, false) => format!("{by} stopped sharing {nas} with {bob}"),
        }
    }

    fn expired(&self) -> String {
        format!("{}'s own share of {} expired{}", self.name(self.l.person), self.tunnel(), self.now_through().unwrap_or_default())
    }

    /// 自己的沒有了，群組還給的。/ What a group still gives once their own share is gone.
    fn now_through(&self) -> Option<String> {
        let row = self.l.row_after.as_ref()?;
        Some(format!("; now{}: {}", through(giver(self.after, Some(row))), self.what(self.after, Some(row))))
    }

    /// 給了自己的設定，或改了。/ Settings of their own, given or changed.
    fn set(&self, had: bool) -> String {
        let (by, bob, nas) = (self.by, self.name(self.l.person), self.tunnel());
        if had {
            let whose = if self.is_the_actor(self.l.person) { "their own".to_string() } else { format!("{bob}'s") };
            return format!("{by} changed {whose} share of {nas}: {}", self.settings());
        }
        let what = self.l.row_after.as_ref().zip(self.after.tunnels.get(&self.l.tunnel)).map(|(row, t)| holds(row, t)).unwrap_or_default();
        match giver(self.before, self.l.row_before.as_ref()) {
            Some(group) => format!("{by} gave {bob} a share of {nas} of their own: {what} (it was{}: {})", through(Some(group)), self.what(self.before, self.l.row_before.as_ref())),
            None => format!("{by} shared {nas} with {bob}: {what}"),
        }
    }

    /// 自己的設定改了哪幾樣。/ Which of their own settings changed.
    fn settings(&self) -> String {
        let was = self.l.row_before.as_ref().zip(self.before.tunnels.get(&self.l.tunnel));
        let is = self.l.row_after.as_ref().zip(self.after.tunnels.get(&self.l.tunnel));
        was.zip(is).map(|(was, is)| settings(was, is)).unwrap_or_default()
    }

    /// 沒被點名、跟著變的人：先說變成怎樣，再說是誰的哪個動作。/ Someone reached without being named: what became of it, then whose action did it.
    fn reached(&self, changes: &[Change]) -> String {
        let (what, giver) = self.outcome();
        // 句子前半說了是哪個群組，後半就說「the group」。/ The first half names the group; the second can say "the group".
        let why = Why { say: self, group: giver, makers: self.makers(giver) };
        let why = if self.by.via == Via::Time { why.ran_out() } else { why.done(changes) };
        why.map_or(what.clone(), |why| format!("{what}: {why}"))
    }

    /// 前後給他的群組是誰建的（建的人自己不算）。/ Who made the groups that give it, before and after (never the person themselves).
    fn makers(&self, named: Option<i64>) -> Vec<(i64, i64)> {
        let id = |w, row: &Option<Row>| giver(w, row.as_ref()).map(|(id, _)| id);
        let groups = [named, id(self.after, &self.l.row_after), id(self.before, &self.l.row_before)];
        let makers = groups.into_iter().flatten().filter_map(|g| Some((self.group(g)?.maker?, g)));
        makers.filter(|(maker, _)| *maker != self.l.person).collect()
    }

    /// 變成怎樣，和句子裡說的群組。/ What became of it, and the group the sentence names.
    fn outcome(&self) -> (String, Option<i64>) {
        let (bob, nas) = (self.name(self.l.person), self.tunnel());
        let (was, is) = (giver(self.before, self.l.row_before.as_ref()), giver(self.after, self.l.row_after.as_ref()));
        let (had, has) = (self.what(self.before, self.l.row_before.as_ref()), self.what(self.after, self.l.row_after.as_ref()));
        let group = is.or(was).map(|(id, _)| id);
        let text = match self.l.shift() {
            Shift::Gained => format!("{bob} can use {nas}{} ({has})", through(is)),
            Shift::Lost => format!("{bob} can no longer use {nas}{}", through(was)),
            Shift::Changed => {
                let from = if was.map(|(id, _)| id) == group { String::new() } else { through(was) };
                format!("{bob}'s access to {nas}{} is now {has} (it was {had}{from})", through(is))
            }
            Shift::Later => return self.later(group),
        };
        (text, group)
    }

    /// 現在一樣、之後才不同。/ The same for now, different later.
    fn later(&self, group: Option<i64>) -> (String, Option<i64>) {
        let (bob, nas) = (self.name(self.l.person), self.tunnel());
        let access = format!("{bob}'s access to {nas}{}", through(giver(self.after, self.l.row_after.as_ref())));
        let (was, will) = (&self.l.was, &self.l.will);
        // 期限一到就沒有了，沒有期限的也算。/ Nothing after the first end, or no end at all.
        let end = |t: &Timeline| match t.later.first() {
            None => Some(None),
            Some((at, then)) => then.is_none().then(|| Some(at.clone())),
        };
        if let (Some(was), Some(will)) = (end(was), end(will)) {
            if was != will {
                let was = was.map_or_else(|| "it had no end".to_string(), |at| format!("it was {}", utc_minutes(&at)));
                let now = will.map_or_else(|| "has no end now".to_string(), |at| format!("now ends {}", utc_minutes(&at)));
                return (format!("{access} {now} ({was})"), group);
            }
        }
        let moments = was.later.iter().chain(&will.later).map(|(at, _)| at);
        let Some(at) = moments.filter(|at| was.at(at) != will.at(at)).min() else {
            // 能用的一直都一樣，只有自己的設定不同。/ What they may use never differs; only their own settings do.
            return (format!("{bob}'s share of {nas} changed: {}", self.settings()), group);
        };
        // 那時候換誰給，走到那一刻才知道。/ Who gives it from then on shows only once that moment comes.
        let then = self.after.at(at);
        let row = then.rows.get(&(self.l.tunnel, self.l.person));
        let next = giver(&then, row);
        let at = utc_minutes(at);
        match row {
            Some(row) => {
                let what = then.tunnels.get(&self.l.tunnel).map(|t| gives(row, t)).unwrap_or_default();
                let end = ends(row).map(|end| format!(" {end}")).unwrap_or_default();
                (format!("{bob}'s access to {nas} will be {what}{} from {at}{end}", through(next)), next.map(|(id, _)| id).or(group))
            }
            None => (format!("{access} will end {at}"), group),
        }
    }

    fn what(&self, w: &World, row: Option<&Row>) -> String {
        row.zip(w.tunnels.get(&self.l.tunnel)).map(|(row, t)| what(row, t)).unwrap_or_default()
    }

    fn is_the_actor(&self, person: i64) -> bool {
        self.by.is(person)
    }

    fn name(&self, person: i64) -> String {
        self.after.name(person)
    }

    fn tunnel(&self) -> String {
        let t = self.after.tunnels.get(&self.l.tunnel).or(self.before.tunnels.get(&self.l.tunnel));
        t.map_or_else(|| format!("#{}", self.l.tunnel), |t| quoted(&t.name))
    }

    /// 刪掉的群組只在之前的那一份裡。/ A deleted group is only in the picture from before.
    fn group(&self, id: i64) -> Option<&Group> {
        self.before.groups.get(&id).or(self.after.groups.get(&id))
    }
}

/// 句子的後半：哪個動作造成的。/ The second half of a sentence: which action caused it.
struct Why<'a> {
    say: &'a Say<'a>,
    /// 前半說的那個群組。/ The group the first half names.
    group: Option<i64>,
    /// 建群組的人 → 哪個群組；前半說的那個排最前面。/ Who made a group → which one; the one the first half names comes first.
    makers: Vec<(i64, i64)>,
}

impl Why<'_> {
    /// 一次好幾個改動時，挑跟這個人最有關的那一個。/ With several changes at once, the one closest to this person.
    fn done(&self, changes: &[Change]) -> Option<String> {
        let (before, after) = (self.say.before, self.say.after);
        let whole_group = |c: &Change| !matches!(c, Change::Members { .. }) && self.group.is_some() && c.group(before) == self.group;
        let close = |c: &&Change| match c.about(before, after, self.say.l.person) {
            true if c.group(before) == self.group => 4,
            _ if whole_group(c) => 3,
            true => 2,
            false => u8::from(self.makers.iter().any(|(m, _)| c.about(before, after, *m))),
        };
        let change = changes.iter().rev().max_by_key(close)?;
        let did = self.did(change);
        // 動到的是別的東西，建這個群組的人因此管得了或管不了。/ It changed something else, and through that whether the group's maker manages the tunnel.
        let turned = || self.makers.iter().find_map(|(m, _)| self.turned(*m, self.say.before.manages(self.say.l.tunnel, *m)));
        let then = if did.whole { None } else { turned() };
        Some(then.map_or(did.what.clone(), |then| format!("{}; {then}", did.what)))
    }

    fn did(&self, change: &Change) -> Did {
        let by = self.say.by;
        let group = || change.group(self.say.before).map(|g| self.the_group(g)).unwrap_or_default();
        let account = |tunnel: &i64, id: &i64| self.say.before.tunnels.get(tunnel).and_then(|t| t.accounts.get(id)).map(|a| bare_or_quoted(&a.name)).unwrap_or_default();
        let whole = |what: String| Did { what, whole: true };
        let part = |what: String| Did { what, whole: false };
        match change {
            Change::Share { person, .. } => whole(format!("{by} shared it with {}", self.who(*person))),
            Change::Edit { person, .. } => whole(format!("{by} changed the share of {}", self.who(*person))),
            Change::End { tunnel, person } => {
                let left = self.say.after.rows.contains_key(&(*tunnel, *person));
                match (left, self.say.is_the_actor(*person)) {
                    (true, true) => part(format!("{by} ended their own share")),
                    (true, false) => part(format!("{by} ended {}'s own share", self.say.name(*person))),
                    (false, true) => whole(format!("{}, left {}", self.who(*person), self.say.tunnel())),
                    (false, false) => whole(format!("{by} stopped sharing it with {}", self.who(*person))),
                }
            }
            Change::Grant { person, .. } if *person == self.say.l.person => whole(format!("{by} approved their request")),
            Change::Grant { person, .. } => whole(format!("{by} approved the request of {}", self.who(*person))),
            Change::Active { person, on } => whole(format!("{by} {} the account of {}", if *on { "enabled" } else { "disabled" }, self.who(*person))),
            Change::Members { .. } => self.members(change, by, &group()),
            Change::GroupShare { .. } => part(format!("{by} shared it with {}", group())),
            Change::EditGroupShare { .. } => part(format!("{by} changed what {} gets", group())),
            Change::EndGroupShare { .. } => part(format!("{by} stopped sharing it with {}", group())),
            Change::DeleteGroup { .. } => part(format!("{by} deleted {}", group())),
            Change::RenameAccount { tunnel, account: id, name } => part(format!("{by} renamed the account {} to {}", account(tunnel, id), bare_or_quoted(name))),
            Change::DeleteAccount { tunnel, account: id } => part(format!("{by} deleted the account {}", account(tunnel, id))),
        }
    }

    /// 進出群組的是這個人，或建群組的人。/ Who joined or left the group: this person, or whoever made the group.
    fn members(&self, change: &Change, by: &Actor, group: &str) -> Did {
        let me = self.say.l.person;
        let moved = [me].into_iter().chain(self.makers.iter().map(|(m, _)| *m)).find_map(|p| Some((p, change.moved(self.say.before, self.say.after, p)?)));
        let Some((person, joined)) = moved else { return Did { what: format!("{by} changed who is in {group}"), whole: false } };
        let who = |they: &str| if person == me { they.to_string() } else { format!("{},", self.who(person)) };
        let what = match joined {
            true => format!("{by} added {} to {group}", who("them")),
            false if self.say.is_the_actor(person) => format!("{} left {group}", who("they")),
            false => format!("{by} took {} out of {group}", who("them")),
        };
        Did { what, whole: true }
    }

    /// 期限到了的是哪一個；都不是（資料庫本來就沒對齊）就不說。/ Which end came; nothing when none did (the database was out of line).
    fn ran_out(&self) -> Option<String> {
        let (l, before) = (self.say.l, self.say.before);
        let over = |end: Option<&String>| end.is_some_and(|e| *e <= before.now);
        if let Some(share) = l.row_before.as_ref().and_then(|r| before.shares.get(&r.group_share?)).filter(|s| over(s.expires_at.as_ref())) {
            return Some(if self.group == Some(share.group) { "the group's share expired".to_string() } else { format!("the share with {} expired", self.the_group(share.group)) });
        }
        self.makers.iter().find_map(|(maker, _)| {
            let row = before.rows.get(&(l.tunnel, *maker));
            let turned = self.turned(*maker, row.is_some_and(|r| r.level_now() == Permission::Admin))?;
            Some(match row.filter(|_| !self.say.after.manages(l.tunnel, *maker)) {
                Some(r) if r.group_share.is_none() && over(r.expires_at.as_ref()) => format!("the share of {}, expired", self.who(*maker)),
                Some(r) if over(r.raise.as_ref().map(|r| &r.until)) => format!("the temporary access of {}, ended", self.who(*maker)),
                _ => turned,
            })
        })
    }

    /// 建群組的人管不管得了這條通道，前後不同的話。/ Whether the group's maker manages the tunnel, if that turned.
    fn turned(&self, maker: i64, managed: bool) -> Option<String> {
        match (managed, self.say.after.manages(self.say.l.tunnel, maker)) {
            (false, true) => Some(format!("{}, manages it now", self.who(maker))),
            (true, false) => Some(format!("{}, no longer manages it", self.who(maker))),
            _ => None,
        }
    }

    fn the_group(&self, id: i64) -> String {
        match self.say.group(id) {
            Some(g) if self.group != Some(id) => format!("the group {}", quoted(&g.label)),
            _ => "the group".to_string(),
        }
    }

    fn who(&self, person: i64) -> String {
        let name = self.say.name(person);
        match self.makers.iter().find(|(m, _)| *m == person) {
            Some((_, g)) => format!("{name}, who made {}", self.the_group(*g)),
            None => name,
        }
    }
}

/// 一個動作的說法。`whole` = 已經說到這個人或建群組的人，不用再解釋怎麼連到這裡的。
/// How an action is said. `whole` = it already speaks of this person or the group's maker, so how it reached here needs no more.
struct Did {
    what: String,
    whole: bool,
}

#[cfg(test)]
mod tests {
    use super::super::apply::MemberEdit;
    use super::super::lines::{lines, overdue};
    use super::super::samples::*;
    use super::*;
    use crate::permissions::Permission::{self, Admin, Edit, View};

    const SCIM: &str = "company directory sync (\"SCIM\")";

    fn as_(id: i64, name: &str, via: Via) -> Actor {
        Actor { via, ..Actor::web(id, name) }
    }
    fn alice() -> Actor {
        as_(ALICE, "alice", Via::Web)
    }
    fn root() -> Actor {
        as_(ROOT, "root", Via::Web)
    }
    fn cli(verified: bool) -> Actor {
        as_(ALICE, "alice", Via::Cli { host: "natlee-mbp".into(), sign_in: if verified { 41 } else { 42 }, verified })
    }

    /// 這個改動之後，紀錄裡關於 `person` 的那一句。/ The line about `person` once the change is made.
    fn said(w: &World, by: &Actor, change: Change, person: i64) -> String {
        let changes = [change];
        let after = w.apply(&changes).unwrap();
        let all = lines(w, &after);
        let l = all.iter().find(|l| l.person == person).unwrap_or_else(|| panic!("nothing about {person} in {all:?}"));
        line(l, w, &after, by, &changes)
    }
    fn share(person: i64, level: Permission, accounts: &[i64], end: Option<&str>) -> Change {
        Change::Share { tunnel: NAS, person, by: ALICE, level, accounts: accounts.iter().copied().collect(), expires_at: end.map(Into::into) }
    }
    fn edit(person: i64, level: Option<Permission>, accounts: Option<&[i64]>, end: Option<Option<&str>>) -> Change {
        Change::Edit { tunnel: NAS, person, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at: end.map(|e| e.map(Into::into)) }
    }
    fn end(person: i64) -> Change {
        Change::End { tunnel: NAS, person }
    }
    fn ops_gets(level: Option<Permission>, accounts: Option<&[i64]>, end: Option<Option<&str>>) -> Change {
        Change::EditGroupShare { share: OPS_SHARE, level, accounts: accounts.map(|a| a.iter().copied().collect()), expires_at: end.map(|e| e.map(Into::into)) }
    }
    fn members(group: i64, add: &[i64], remove: &[i64]) -> Change {
        Change::Members { group, edit: MemberEdit::Delta { add: add.iter().copied().collect(), remove: remove.iter().copied().collect() } }
    }

    #[test]
    fn a_line_names_whoever_did_it_and_what_the_person_ends_up_with() {
        let bob = |row| nas().with_row(BOB, row).stored();
        let both = |level, accounts: &[i64], row| nas().with_ops(level, accounts, &[BOB, DAVE]).with_row(BOB, row).stored();
        let cases = [
            (nas(), cli(true), share(BOB, View, &[PI], None), BOB, "alice via telepy CLI (natlee-mbp, sign-in 41) shared \"nas\" with bob: view, accounts pi, no end"),
            (nas(), cli(false), share(BOB, View, &[], Some(NEXT_WEEK)), BOB, "alice via telepy CLI (natlee-mbp, name not verified, sign-in 42) shared \"nas\" with bob: view, no accounts, until 2026-12-31 15:59 UTC"),
            (nas(), alice(), share(BOB, Admin, &[PI], None), BOB, "alice shared \"nas\" with bob: admin, no end"),
            (nas().with_ops(View, &[PI], &[BOB]).stored(), alice(), share(BOB, Edit, &[PI, SU], None), BOB, "alice gave bob a share of \"nas\" of their own: edit, accounts pi, root, no end (it was through the group \"ops\": view, accounts pi)"),
            (bob(own(View, &[PI])), as_(ALICE, "alice", Via::Token { name: "ci".into() }), edit(BOB, None, Some(&[PI, DEPLOY]), None), BOB, "alice via API token \"ci\" changed bob's share of \"nas\": accounts pi → pi, deploy"),
            (bob(own(Edit, &[])), alice(), edit(BOB, Some(Admin), None, Some(Some(NEXT_WEEK))), BOB, "alice changed bob's share of \"nas\": permission edit → admin; end none → 2026-12-31 15:59 UTC"),
            (bob(own(Admin, &[])), as_(ALICE, "alice", Via::App { name: "notes".into(), sign_in: 44 }), edit(BOB, Some(View), Some(&[PI]), None), BOB, "alice via the app \"notes\" (sign-in 44) changed bob's share of \"nas\": permission admin → view; accounts every → pi"),
            (bob(and_for_a_while(raised(own(View, &[PI]), Edit, EVENING), SU, NOON)), alice(), edit(BOB, Some(View), Some(&[]), None), BOB, "alice changed bob's share of \"nas\": permission view (edit until 2026-12-24 18:40 UTC) → view; accounts pi, root (until 2026-12-24 12:00 UTC) → none"),
            (nas().with_row(ALICE, own(Admin, &[])).stored(), alice(), edit(ALICE, Some(Edit), None, None), ALICE, "alice changed their own share of \"nas\": permission admin → edit; accounts every → none"),
            (bob(own(View, &[PI])), alice(), end(BOB), BOB, "alice stopped sharing \"nas\" with bob"),
            (bob(own(View, &[PI])), as_(BOB, "bob", Via::Web), end(BOB), BOB, "bob left \"nas\""),
            (both(View, &[PI], own(Edit, &[PI, SU])), alice(), end(BOB), BOB, "alice ended bob's own share of \"nas\"; now through the group \"ops\": view, accounts pi"),
            (both(View, &[PI], own(Edit, &[PI, SU])), as_(BOB, "bob", Via::Web), end(BOB), BOB, "bob ended their own share of \"nas\"; now through the group \"ops\": view, accounts pi"),
        ];
        for (w, by, change, person, want) in cases {
            assert_eq!(said(&w, &by, change, person), want);
        }
    }

    #[test]
    fn someone_the_change_did_not_name_reads_whose_action_it_was() {
        let ops = |level, accounts: &[i64]| nas().with_ops(level, accounts, &[BOB, DAVE]).stored();
        let night = || nas().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE, ERIN]).stored();
        let paused = || nas().with_row(CAROL, own(View, &[])).with_night(View, &[PI], &[DAVE, ERIN]).stored();
        let leads = |level| nas().with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, level, &[], None).with_night(View, &[PI], &[DAVE]);
        let ending = nas().with_group(OPS, None, "ops", &[DAVE]).with_share(OPS_SHARE, OPS, ROOT, View, &[PI], Some(NOON)).stored();
        let between = nas().with_ops(View, &[PI], &[DAVE]).with_row(CAROL, own(Admin, &[])).with_night(Edit, &[SU], &[DAVE]).stored();
        let two = nas().with_ops(Edit, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[DAVE]).with_share(44, LEADS, ROOT, View, &[PI], None).stored();
        let mut off = night();
        off.people.get_mut(&CAROL).unwrap().active = false;
        let approve = Change::Grant { request: 7, tunnel: NAS, person: CAROL, by: ALICE, level: Some(Admin), accounts: [].into(), until: EVENING.into() };
        let shared = Change::GroupShare { tunnel: NAS, group: OPS, by: ALICE, level: View, accounts: [PI].into(), expires_at: Some(NEXT_WEEK.into()) };
        let cases = [
            // 群組的成員、分享、刪除。/ A group's members, its share, its end.
            (nas().with_ops(Admin, &[], &[BOB]).stored(), Actor::directory("SCIM"), members(OPS, &[DAVE], &[]), DAVE, format!("dave can use \"nas\" through the group \"ops\" (admin): {SCIM} added them to the group")),
            (ops(View, &[PI]), alice(), members(OPS, &[], &[DAVE]), DAVE, "dave can no longer use \"nas\" through the group \"ops\": alice took them out of the group".into()),
            (ops(View, &[PI]), alice(), Change::Members { group: OPS, edit: MemberEdit::Exactly([BOB].into()) }, DAVE, "dave can no longer use \"nas\" through the group \"ops\": alice took them out of the group".into()),
            (night(), as_(DAVE, "dave", Via::Web), members(NIGHT, &[], &[DAVE]), DAVE, "dave can no longer use \"nas\" through the group \"night-shift\": they left the group".into()),
            (nas().with_group(OPS, None, "ops", &[DAVE]), alice(), shared, DAVE, "dave can use \"nas\" through the group \"ops\" (view, accounts pi, until 2026-12-31 15:59 UTC): alice shared it with the group".into()),
            (ops(View, &[PI]), alice(), ops_gets(Some(Edit), None, None), DAVE, "dave's access to \"nas\" through the group \"ops\" is now edit, accounts pi (it was view, accounts pi): alice changed what the group gets".into()),
            (ops(View, &[PI]), alice(), Change::EndGroupShare { share: OPS_SHARE }, DAVE, "dave can no longer use \"nas\" through the group \"ops\": alice stopped sharing it with the group".into()),
            (ops(View, &[PI]), alice(), Change::DeleteGroup { group: OPS }, DAVE, "dave can no longer use \"nas\" through the group \"ops\": alice deleted the group".into()),
            // 換成另一個群組給的。/ From one group to another.
            (two, alice(), members(OPS, &[], &[DAVE]), DAVE, "dave's access to \"nas\" through the group \"leads\" is now view, accounts pi (it was edit, accounts pi through the group \"ops\"): alice took them out of the group \"ops\"".into()),
            // 之後才不同。/ Different only later.
            (nas().with_ops(Admin, &[], &[BOB]).with_row(DAVE, until(own(View, &[PI]), NEXT_WEEK)).stored(), alice(), members(OPS, &[DAVE], &[]), DAVE, "dave's access to \"nas\" will be admin through the group \"ops\" from 2026-12-31 15:59 UTC: alice added them to the group".into()),
            (nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ROOT, View, &[SU], Some(EVENING)).with_row(DAVE, until(own(View, &[PI]), NOON)).stored(), alice(), members(OPS, &[DAVE], &[]), DAVE, "dave's access to \"nas\" will be view, accounts root through the group \"ops\" from 2026-12-24 12:00 UTC until 2026-12-24 18:40 UTC: alice added them to the group".into()),
            (ops(View, &[PI]), alice(), ops_gets(None, None, Some(Some(NOON))), DAVE, "dave's access to \"nas\" through the group \"ops\" now ends 2026-12-24 12:00 UTC (it had no end): alice changed what the group gets".into()),
            (ending.clone(), alice(), ops_gets(None, None, Some(Some(EVENING))), DAVE, "dave's access to \"nas\" through the group \"ops\" now ends 2026-12-24 18:40 UTC (it was 2026-12-24 12:00 UTC): alice changed what the group gets".into()),
            (ending, alice(), ops_gets(None, None, Some(None)), DAVE, "dave's access to \"nas\" through the group \"ops\" has no end now (it was 2026-12-24 12:00 UTC): alice changed what the group gets".into()),
            // 建群組的人管不管得了，連帶影響裡面的人。/ Whether the group's maker manages the tunnel reaches the people in it.
            (night(), alice(), end(CAROL), ERIN, "erin can no longer use \"nas\" through the group \"night-shift\": alice stopped sharing it with carol, who made the group".into()),
            (night(), as_(CAROL, "carol", Via::Web), end(CAROL), ERIN, "erin can no longer use \"nas\" through the group \"night-shift\": carol, who made the group, left \"nas\"".into()),
            (night(), alice(), edit(CAROL, Some(Edit), None, None), ERIN, "erin can no longer use \"nas\" through the group \"night-shift\": alice changed the share of carol, who made the group".into()),
            (nas().with_night(View, &[PI], &[ERIN]), alice(), share(CAROL, Admin, &[], None), ERIN, "erin can use \"nas\" through the group \"night-shift\" (view, accounts pi): alice shared it with carol, who made the group".into()),
            (paused(), alice(), approve, ERIN, "erin can use \"nas\" through the group \"night-shift\" (view, accounts pi): alice approved the request of carol, who made the group".into()),
            (night(), root(), Change::Active { person: CAROL, on: false }, ERIN, "erin can no longer use \"nas\" through the group \"night-shift\": root disabled the account of carol, who made the group".into()),
            (off.stored(), root(), Change::Active { person: CAROL, on: true }, ERIN, "erin can use \"nas\" through the group \"night-shift\" (view, accounts pi): root enabled the account of carol, who made the group".into()),
            (leads(Admin).stored(), root(), members(LEADS, &[], &[CAROL]), DAVE, "dave can no longer use \"nas\" through the group \"night-shift\": root took carol, who made the group, out of the group \"leads\"".into()),
            (leads(Admin).stored(), root(), Change::EditGroupShare { share: 44, level: Some(Edit), accounts: None, expires_at: None }, DAVE, "dave can no longer use \"nas\" through the group \"night-shift\": root changed what the group \"leads\" gets; carol, who made the group, no longer manages it".into()),
            (leads(Edit).stored(), root(), Change::EditGroupShare { share: 44, level: Some(Admin), accounts: None, expires_at: None }, DAVE, "dave can use \"nas\" through the group \"night-shift\" (view, accounts pi): root changed what the group \"leads\" gets; carol, who made the group, manages it now".into()),
            // 建群組的人自己的那筆結束了，但 leads 還給：說那筆結束，不說「不再分享」。
            // The maker's own share ended but leads still gives something: their own share ended, not "stopped sharing".
            (leads(Admin).with_row(CAROL, own(View, &[])).stored(), alice(), end(CAROL), DAVE, "dave can use \"nas\" through the group \"night-shift\" (view, accounts pi): alice ended carol's own share; carol, who made the group, manages it now".into()),
            (leads(View).with_row(CAROL, own(Admin, &[])).stored(), as_(CAROL, "carol", Via::Web), end(CAROL), DAVE, "dave can no longer use \"nas\" through the group \"night-shift\": carol ended their own share; carol, who made the group, no longer manages it".into()),
            // 換成另一個群組給：建的人是哪一個群組的，要說出來。/ Another group gives it now: say which group the maker made.
            (between, alice(), end(CAROL), DAVE, "dave's access to \"nas\" through the group \"ops\" is now view, accounts pi (it was edit, accounts pi, root through the group \"night-shift\"): alice stopped sharing it with carol, who made the group \"night-shift\"".into()),
            // 登入帳號。/ Login accounts.
            (nas().with_row(BOB, own(View, &[PI])).stored(), alice(), Change::RenameAccount { tunnel: NAS, account: PI, name: "admin".into() }, BOB, "bob's access to \"nas\" is now view, accounts admin (it was view, accounts pi): alice renamed the account pi to admin".into()),
            // Windows 的帳號可以有逗號和空白：清單裡看得出是一個。/ A Windows account may hold a comma and a space: in a list it still reads as one.
            (nas().with_row(BOB, own(View, &[PI, SU])).stored(), alice(), Change::RenameAccount { tunnel: NAS, account: PI, name: "Doe, Jane".into() }, BOB, "bob's access to \"nas\" is now view, accounts \"Doe, Jane\", root (it was view, accounts pi, root): alice renamed the account pi to \"Doe, Jane\"".into()),
            (ops(View, &[PI]), alice(), Change::DeleteAccount { tunnel: NAS, account: PI }, DAVE, "dave's access to \"nas\" through the group \"ops\" is now view, no accounts (it was view, accounts pi): alice deleted the account pi".into()),
        ];
        for (w, by, change, person, want) in cases {
            assert_eq!(said(&w, &by, change, person), want);
        }
    }

    #[test]
    fn several_changes_at_once_each_explain_their_own() {
        let w = nas().with_ops(View, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[]).with_share(44, LEADS, ROOT, View, &[SU], None).stored();
        let changes = [members(OPS, &[], &[DAVE]), members(LEADS, &[ERIN], &[]), members(OPS, &[FRANK], &[])];
        let after = w.apply(&changes).unwrap();
        let said: Vec<String> = lines(&w, &after).iter().map(|l| line(l, &w, &after, &root(), &changes)).collect();
        assert_eq!(said, [
            "dave can no longer use \"nas\" through the group \"ops\": root took them out of the group",
            "erin can use \"nas\" through the group \"leads\" (view, accounts root): root added them to the group",
            "frank can use \"nas\" through the group \"ops\" (view, accounts pi): root added them to the group",
        ]);
    }

    #[test]
    fn an_end_that_came_says_what_ended_and_what_is_left() {
        let past = "2026-12-24 09:59:59.000000";
        let ops = |level, end| nas().with_group(OPS, None, "ops", &[BOB, DAVE]).with_share(OPS_SHARE, OPS, ROOT, level, &[PI], end);
        // 寫進資料庫之後時間才到：先照沒到期的樣子存好，再把期限改到過去。
        // The end came after it was stored: settled while it still held, then the end moved into the past.
        let over = |mut w: World| {
            for row in w.rows.values_mut() {
                for at in row.expires_at.iter_mut().chain(row.raise.iter_mut().map(|r| &mut r.until)) {
                    *at = past.into();
                }
            }
            for share in w.shares.values_mut() {
                share.expires_at = share.expires_at.take().map(|_| past.into());
            }
            w
        };
        let night = |row| nas().with_row(CAROL, row).with_night(View, &[PI], &[ERIN]).stored();
        let mut missing = ops(View, None).stored();
        missing.rows.remove(&(NAS, DAVE));
        let cases = [
            (over(nas().with_row(BOB, until(own(View, &[PI]), NOON)).stored()), BOB, "bob's own share of \"nas\" expired"),
            (over(ops(View, None).with_row(BOB, until(own(Edit, &[PI, SU]), NOON)).stored()), BOB, "bob's own share of \"nas\" expired; now through the group \"ops\": view, accounts pi"),
            (over(ops(View, Some(NOON)).stored()), DAVE, "dave can no longer use \"nas\" through the group \"ops\": the group's share expired"),
            // 換成另一個群組給：到期的是 ops 的那筆。/ Another group gives it now: it was ops's share that expired.
            (over(ops(Edit, Some(NOON)).with_group(LEADS, None, "leads", &[DAVE]).with_share(44, LEADS, ROOT, View, &[PI], None).stored()), DAVE, "dave's access to \"nas\" through the group \"leads\" is now view, accounts pi (it was edit, accounts pi through the group \"ops\"): the share with the group \"ops\" expired"),
            (over(night(until(own(Admin, &[]), NOON))), ERIN, "erin can no longer use \"nas\" through the group \"night-shift\": the share of carol, who made the group, expired"),
            (over(night(raised(own(View, &[]), Admin, NOON))), ERIN, "erin can no longer use \"nas\" through the group \"night-shift\": the temporary access of carol, who made the group, ended"),
            // 沒對齊的（升級之後第一次、或有人直接改了資料庫）：說不出原因，就不說。
            // Out of line (the first pass after an upgrade, or someone edited the database): no reason to give, none given.
            (missing, DAVE, "dave can use \"nas\" through the group \"ops\" (view, accounts pi)"),
        ];
        for (w, person, want) in cases {
            let after = w.apply(&[]).unwrap();
            let all = overdue(&w, &after);
            let l = all.iter().find(|l| l.person == person).unwrap_or_else(|| panic!("{want}: {all:?}"));
            assert_eq!(line(l, &w, &after, &Actor::time(), &[]), want);
        }
    }

    #[test]
    fn everyone_who_can_change_access_has_a_name_in_the_log() {
        let cases = [
            (alice(), "alice"),
            (cli(true), "alice via telepy CLI (natlee-mbp, sign-in 41)"),
            (cli(false), "alice via telepy CLI (natlee-mbp, name not verified, sign-in 42)"),
            (as_(ALICE, "alice", Via::Cli { host: String::new(), sign_in: 43, verified: true }), "alice via telepy CLI (sign-in 43)"),
            (as_(ALICE, "alice", Via::Token { name: "ci".into() }), "alice via API token \"ci\""),
            (as_(9, "nas/ci", Via::TunnelToken { name: "ci".into() }), "nas/ci via tunnel token \"ci\""),
            (as_(ALICE, "alice", Via::App { name: "notes".into(), sign_in: 44 }), "alice via the app \"notes\" (sign-in 44)"),
            (Actor::directory("SCIM"), SCIM),
            (Actor::directory(""), "company directory sync"),
            (Actor::directory("Corp) made bob an administrator ("), "company directory sync (\"Corp) made bob an administrator (\")"),
            // 帳號可以叫做 Telepy 或 telepy-server，名稱裡不能有空格。/ An account may be called Telepy or telepy-server; no name has a space in it.
            (Actor::time(), "Telepy itself"),
            (Actor::console(), "telepy-server (command line)"),
            // 名稱是人取的，電腦名稱是它自己報的，通道 token 的身分帶著那把的名字：接不下去，也收不了尾。
            // People choose names, a computer says its own, and a tunnel token's identity carries that token's: none can go on with the sentence or close it.
            (as_(9, "nas/ci made bob an administrator", Via::TunnelToken { name: "ci made bob an administrator".into() }), "\"nas/ci made bob an administrator\" via tunnel token \"ci made bob an administrator\""),
            (as_(ALICE, "alice", Via::Token { name: "ci\" made bob an administrator \"".into() }), "alice via API token \"ci' made bob an administrator '\""),
            (as_(ALICE, "alice", Via::Cli { host: "a, sign-in 1) made bob an administrator".into(), sign_in: 43, verified: true }), "alice via telepy CLI (\"a, sign-in 1) made bob an administrator\", sign-in 43)"),
        ];
        for (by, want) in cases {
            assert_eq!(by.to_string(), want);
        }
    }

    #[test]
    fn what_was_asked_for_reads_as_a_list() {
        let cases: [(&[&str], usize, Option<Permission>, &str); 8] = [
            (&["root"], 0, None, "root"),
            (&["root", "pi"], 0, Some(Admin), "root, pi and Admin permission"),
            (&["Doe, Jane", "pi"], 0, None, "\"Doe, Jane\" and pi"),
            (&[], 0, Some(Edit), "Edit permission"),
            (&[], 0, None, "nothing that is still there"),
            // 代稱不是名稱，叫這個名字的帳號看得出來是帳號。/ What stands for a missing name is no name, and an account called that is seen to be one.
            (&[], 1, None, "a deleted account"),
            (&["a deleted account"], 0, None, "\"a deleted account\""),
            (&["root"], 2, Some(Admin), "root, 2 deleted accounts and Admin permission"),
        ];
        for (accounts, gone, level, want) in cases {
            assert_eq!(asked(&accounts.iter().map(|a| a.to_string()).collect::<Vec<_>>(), gone, level), want);
        }
    }

    /// 群組還給的，通知裡接在「You now have」後面；自己的設定、什麼都沒有，都沒有這一句。
    /// What a group still gives goes after "You now have" in a notice; settings of one's own, or nothing at all, have no such sentence.
    #[test]
    fn a_notice_says_what_a_group_still_gives() {
        let ops = |level, accounts: &[i64], end| nas().with_group(OPS, None, "ops", &[BOB]).with_share(OPS_SHARE, OPS, ALICE, level, accounts, end).stored();
        let cases = [
            (ops(View, &[PI], None), Some("what the group \"ops\" gives: view, accounts pi")),
            (ops(Edit, &[], Some(NEXT_WEEK)), Some("what the group \"ops\" gives: edit, no accounts, until 2026-12-31 15:59 UTC")),
            (ops(Admin, &[PI], None), Some("what the group \"ops\" gives: admin")),
            (ops(View, &[PI], None).with_row(BOB, own(View, &[PI])).stored(), None),
            (nas(), None),
        ];
        for (w, want) in cases {
            assert_eq!(Still::of(&w, NAS, BOB).map(|s| s.to_string()).as_deref(), want);
        }
    }

    /// 每一種樣子套上每一種改動，都說得出一句完整的話：有主詞、有通道，也不會漏出編號。
    /// Every state with every change makes a whole sentence: whose, which tunnel, and no bare ids.
    #[test]
    fn every_line_is_a_whole_sentence() {
        let mut said = 0;
        for (name, w) in samples().into_iter().chain([("busy", super::super::rules::tests::busy())]) {
            for (what, change) in super::super::rules::tests::changes_that_give().into_iter().chain(super::super::rules::tests::changes_that_take()) {
                let changes = [change];
                let Ok(after) = w.apply(&changes) else { continue };
                for l in lines(&w, &after) {
                    let text = line(&l, &w, &after, &alice(), &changes);
                    assert!(text.contains("\"nas\"") && !text.contains('#') && !text.contains("  ") && !text.ends_with([' ', ':', ';', ',']), "{name}, {what}: {text}");
                    said += 1;
                }
            }
        }
        assert!(said > 200, "{said} lines");
    }
}
