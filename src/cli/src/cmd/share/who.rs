//! 指名一個人或一個群組：`alice`、`group:ops`；名字分不出是誰時用編號（`user-id:7`、`group-id:12`）。只認一字不差的名字，從不
//! 猜；只寫名字永遠是指人，所以沒有人能註冊一個跟群組同名的帳號，讓別人的腳本分享過去。純函式。
//! Naming a person or a group: `alice`, `group:ops`; by number where the name does not tell who (`user-id:7`,
//! `group-id:12`). Only the exact name counts and nothing is guessed. A bare name is always a person, so nobody can
//! register an account named like a group and have other people's scripts share with it. Pure.

use super::*;
use crate::pick::Read;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Person,
    Group,
}

/// 現在為什麼不管用。/ Why it isn't in force now.
#[derive(Clone, Copy, Debug)]
pub(super) enum Off {
    /// 這個人的帳號停用了。/ The person's account is disabled.
    Disabled,
    /// 群組的分享暫停中。/ The group's share is paused.
    Paused,
}

impl Off {
    /// 一個人的那一筆，或一個群組的分享。/ From a person's entry, or from a group's share.
    pub fn of(entry: &Value) -> Option<Off> {
        match (entry.at("is_active") == false, entry.at("active") == false) {
            (true, _) => Some(Off::Disabled),
            (_, true) => Some(Off::Paused),
            _ => None,
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Off::Disabled => ts!("account disabled"),
            Off::Paused => ts!("paused"),
        }
    }

    /// 接在名字後面。/ After the name.
    pub fn after(self, name: &str) -> String {
        match self {
            Off::Disabled => tr!("{name} (disabled)"),
            Off::Paused => tr!("{name} (paused)"),
        }
    }
}

/// 一個人或一個群組，連同在這條通道上的分享。/ A person or a group, with the share they have on this tunnel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Who {
    pub kind: Kind,
    pub id: i64,
    pub name: String,
    /// 名單上的那一筆：email、停用了沒有；群組有幾個人、誰維護。/ Their entry in the list: email, disabled or not; for a group how many people, who keeps it.
    pub entry: Value,
    /// 他們在這條通道上的分享；None = 還沒有。人經由群組拿到的也算（`via_group`）。
    /// Their share on this tunnel; None = none yet. A person who has it through a group counts too (`via_group`).
    pub share: Option<Value>,
    /// 還有別的群組也叫這個名字，看名字分不出是哪一個：說的是這個群組，或這個人是經由它才有的那一個。
    /// Another group has this name as well, so the name alone doesn't tell which one it is: said of a group, or of the one this person has it through.
    pub twin: bool,
}

impl Who {
    /// 名單上的一筆：`id`、`name` = 編號和名稱在哪一欄。/ From an entry of a list: `id`, `name` = the fields with the number and the name.
    fn of(kind: Kind, (id, name): (&str, &str), entry: &Value, share: Option<&Value>) -> Option<Who> {
        Some(Who { kind, id: entry.at(id).as_i64()?, name: s(entry, name).to_string(), entry: entry.clone(), share: share.cloned(), twin: false })
    }

    /// 給人看的名字；同名的群組附上編號。/ The name as people read it; a group that shares its name with another carries its number.
    pub fn text(&self) -> String {
        if self.twin && self.kind == Kind::Group { format!("{} ({})", self.spelled(), self.by_number()) } else { self.spelled() }
    }

    /// 指令上的寫法。/ As written in a command.
    pub(super) fn spelled(&self) -> String {
        match self.kind {
            Kind::Person => self.name.clone(),
            Kind::Group => format!("group:{}", self.name),
        }
    }

    /// 我自己建的群組。/ A group of my own.
    pub fn mine(&self) -> bool {
        // 還沒分享的，名單上只有我自己的和管理員的。/ Of those it isn't shared with, only my own and the admins' are listed.
        self.share.as_ref().map_or(s(&self.entry, "kind") == "personal", |share| share.at("mine") == true)
    }

    /// 群組是誰的：我的、誰建的、管理員維護的。/ Whose group it is: mine, made by somebody, kept by the admins.
    pub fn whose(&self) -> String {
        match self.share.as_ref().and_then(|share| share.at("owner").as_str()) {
            _ if self.mine() => ts!("yours").to_string(),
            Some(owner) => tr!("{owner} made it"),
            None => ts!("kept by the admins").to_string(),
        }
    }

    /// 給人看的叫法：附上 email，長得很像的名字才分得出來。/ What people are shown: with the email, so names that look alike can be told apart.
    pub fn called(&self) -> String {
        match (self.kind, s(&self.entry, "email")) {
            (Kind::Person, email) if !email.is_empty() => tr!("{} ({email})", self.name),
            _ => self.text(),
        }
    }

    /// 做完之後的樣子：分享給群組的，伺服器回的是改好的整份名單。/ As they are once it is done: about a group's share the server answers with the whole list as it is then.
    pub fn after(&self, answer: &Value) -> Who {
        let now = answer.at("shares").as_array().into_iter().flatten().find(|share| self.kind == Kind::Group && share.at("group_id") == self.id);
        Who { share: now.or(self.share.as_ref()).cloned(), ..self.clone() }
    }

    /// 直接分享給他們的那一份；經由群組拿到的不算。/ The share that is their own; what comes through a group is not.
    pub fn own(&self) -> Option<&Value> {
        self.share.as_ref().filter(|share| !share.at("via_group").is_object())
    }

    /// 自己沒有，是經由哪個群組拿到的：名稱，同名的附上編號。/ The group it comes through, when none is their own: its name, with the number when another has that name too.
    pub fn through(&self) -> Option<String> {
        let via = self.share.as_ref()?.at("via_group");
        let name = via.at("name").as_str()?;
        Some(if self.twin { format!("{name} (group-id:{})", via.at("group_id")) } else { name.to_string() })
    }

    /// 對方為這條通道建的 token：編號和名稱。/ The tunnel tokens they made for this tunnel: number and name.
    pub fn tokens(&self) -> Vec<(i64, &str)> {
        let all = self.share.as_ref().and_then(|share| share.at("machine_tokens").as_array());
        all.into_iter().flatten().filter_map(|t| Some((t.at("id").as_i64()?, s(t, "name")))).collect()
    }

    /// 群組裡有幾個人。/ How many people a group has.
    pub fn members(&self) -> usize {
        usize::try_from(self.entry.at("members").as_u64().unwrap_or(0)).unwrap_or(0)
    }

    /// 選單上附帶說的現況；沒有特別的就是空的。/ What a menu adds about how things are; empty when there is nothing to say.
    pub fn now(&self) -> String {
        if let Some(group) = self.through() {
            return tr!("now through group:{group}");
        }
        match (Off::of(&self.entry), self.kind) {
            // 還沒分享給它：說的是給了會怎樣。/ It isn't shared with it yet: this is what giving it would come to.
            (Some(Off::Paused), _) => ts!("would be paused").to_string(),
            (Some(off), _) => off.note().to_string(),
            (None, Kind::Group) if s(&self.entry, "kind") == "org" => ts!("kept by the admins").to_string(),
            _ => String::new(),
        }
    }

    /// 這段字整個就是叫他們的哪一種說法，大小寫不管：名字、`group:` 加名稱、編號、email。/ Whether this text is, in full and whatever its case, one of the ways to call them: the name, `group:` and the name, the number, the email.
    fn goes_by(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        [&self.name, &self.spelled(), &self.by_number(), s(&self.entry, "email")].iter().any(|one| one.to_lowercase() == text)
    }

    pub(super) fn by_number(&self) -> String {
        match self.kind {
            Kind::Person => format!("user-id:{}", self.id),
            Kind::Group => format!("group-id:{}", self.id),
        }
    }
}

/// 打的字為什麼沒有說到剛好一個。/ Why a typed text doesn't name exactly one.
enum Not<'a> {
    /// 這個前面的字後面不是編號。/ What follows this prefix is no number.
    Number(&'static str),
    /// 誰都沒有這個編號。/ Nobody has this number.
    Nobodys(&'static str, i64),
    /// 沒寫名字。/ There is no name.
    Empty,
    /// 我自己。/ Myself.
    Me,
    /// 這條通道的擁有者。/ The owner of this tunnel.
    Owner,
    /// 叫這個名字的有這幾個（只差大小寫、或群組同名），一個都沒有就是空的。/ Those called that (differing in case only, or groups of one name); empty when nobody is.
    Called(Kind, String, Vec<&'a Who>),
}

/// 在一條通道上可以指名的每一個人和群組。/ Everyone who can be named on a tunnel, people and groups.
#[derive(Clone)]
pub(crate) struct People {
    all: Vec<Who>,
    me: String,
    owner: String,
    /// 我不能讓誰得到更多（[`Me::may_give`]）：站上還有誰也就看不到，這裡只有現在有它的人，或在我的群組裡的人。
    /// I can give nobody more ([`Me::may_give`]), so who else is on the site isn't seen either: here are only those who have it now, or who are in my groups.
    pub less_only: bool,
    /// 這些是群組裡可以有的人，不是一條通道上的。/ These are the people a group can have, not those of a tunnel.
    of_groups: bool,
}

/// 在 sh、PowerShell 或 cmd 裡，就算加了引號也會變成別的意思的字。/ Characters that mean something else in sh, PowerShell or cmd even inside quotes.
const HARD: &str = "\"$`%!,\\\u{201c}\u{201d}\u{201e}";

/// 照印的打，在哪一種 shell 裡都還是這幾個字：沒有會變成別的意思的字，也沒有看起來像一般空白的其他空白（印出來就成了一般的）。
/// Typed as it is printed, it is the same text in every shell: no character that means something else, and no blank that only looks like the usual one (and is printed as that).
pub(super) fn plain(text: &str) -> bool {
    let odd = |c: char| c.is_control() || HARD.contains(c) || (c.is_whitespace() && c != ' ');
    !text.starts_with(['-', '@']) && !text.chars().any(odd)
}

impl People {
    /// 群組裡可以有的人：`some` = 伺服器說可以加的，和已經在我的群組裡的（停用了的也在），重複的一次。
    /// The people a group can have: `some` = those the server says can be added and those already in one of my groups (disabled ones too), each of them once.
    pub fn persons<'v>(some: impl Iterator<Item = &'v Value>, me: &str) -> People {
        let mut seen = std::collections::BTreeSet::new();
        let all = some.filter_map(|p| Who::of(Kind::Person, ("id", "username"), p, None)).filter(|who| seen.insert(who.id)).collect();
        People { all, me: me.to_string(), owner: String::new(), less_only: false, of_groups: true }
    }

    /// `shared` = `shared-users` 的回答，`free` = `available-users` 的，`groups` = `group-shares` 的。
    /// `shared` = the answer of `shared-users`, `free` that of `available-users`, `groups` that of `group-shares`.
    pub fn of(shared: &Value, free: &Value, groups: &Value, me: &str, owner: &str) -> People {
        let list = |v: &Value, key: &str| v.at(key).as_array().cloned().unwrap_or_default();
        let shares = list(groups, "shares");
        let choices = list(groups, "groups");
        // 別人的個人群組不在「可以選的」裡，但它在這條通道上的分享我管得到。/ Somebody else's personal group is none of the choices, but its share on this tunnel is mine to manage.
        let elsewhere = shares.iter().filter(|share| !choices.iter().any(|g| g.at("id") == share.at("group_id")));
        let people = list(shared, "users").into_iter().filter(|p| s(p, "username") != me);
        let mut all: Vec<Who> = people
            .filter_map(|p| Who::of(Kind::Person, ("id", "username"), &p, Some(&p)))
            .chain(list(free, "users").iter().filter_map(|p| Who::of(Kind::Person, ("id", "username"), p, None)))
            .chain(choices.iter().filter_map(|g| Who::of(Kind::Group, ("id", "name"), g, shares.iter().find(|share| share.at("group_id") == g.at("id")))))
            .chain(elsewhere.filter_map(shared_group))
            .collect();
        let groups: Vec<(i64, String)> = all.iter().filter(|w| w.kind == Kind::Group).map(|w| (w.id, w.name.clone())).collect();
        let several = |id: i64| groups.iter().any(|(one, name)| *one == id && groups.iter().filter(|(_, n)| n == name).count() > 1);
        all.iter_mut().for_each(|w| {
            let group = if w.kind == Kind::Group { Some(w.id) } else { w.share.as_ref().and_then(|share| share.at("via_group").at("group_id").as_i64()) };
            w.twin = group.is_some_and(several);
        });
        People { all, me: me.to_string(), owner: owner.to_string(), less_only: false, of_groups: false }
    }

    pub fn all(&self) -> &[Who] {
        &self.all
    }

    /// 跟別的群組同名的那幾個，編號。/ The groups that share their name with another, by number.
    pub fn twins(&self) -> Vec<i64> {
        self.all.iter().filter(|w| w.twin && w.kind == Kind::Group).map(|w| w.id).collect()
    }

    /// 讓這個人進得來的群組：這條通道分享給它、沒有暫停，而對方在裡面。把通道分享給那個群組的人自己不靠它（伺服器也不算）。
    /// `named` = 伺服器說的那幾個：名單上還沒有對方、或現在暫停中（之後才讓人進來）的也算。
    /// The groups that let this person in: the tunnel is shared with it, not paused, and they are in it. Whoever shared it with the
    /// group doesn't have it through that (nor does the server count it). `named` = those the server names, which count even when their list doesn't have them yet, or they are paused now and let them in only later.
    pub fn lets_in(&self, name: &str, named: impl IntoIterator<Item = i64>) -> Vec<&Who> {
        let named: Vec<i64> = named.into_iter().collect();
        let has = |share: &Value| share.at("active") != false && share.at("shared_by") != name && share.at("member_names").as_array().is_some_and(|all| all.iter().any(|m| m == name));
        self.all.iter().filter(|w| w.kind == Kind::Group && w.share.as_ref().is_some_and(|share| named.contains(&w.id) || has(share))).collect()
    }

    /// 伺服器寫的那一份是經由哪個群組，叫法跟名單上一樣；名單上沒有它的，照伺服器說的名字。
    /// Through which group the server says something is held, called as in the lists; one that isn't in them goes by the name the server gives.
    pub fn giver(&self, held: &Value) -> String {
        let group = self.all.iter().find(|w| w.kind == Kind::Group && held.at("group_id") == w.id);
        group.map_or_else(|| format!("group:{}", s(held, "group")), Who::text)
    }

    /// 打的字說的是誰，只看名單，不寫句子：句子要說別的名字怎麼寫（[`Self::written`]），那又得問這裡，連在一起就可能沒完沒了。
    /// Whom the typed text names, by the lists alone and without a sentence: a sentence says how other names are written ([`Self::written`]), which has to ask here, and tied together the two could go round for ever.
    fn look(&self, typed: &str) -> Result<&Who, Not<'_>> {
        let typed = typed.trim();
        for (prefix, kind) in [("user-id:", Kind::Person), ("group-id:", Kind::Group)] {
            if let Some(number) = typed.strip_prefix(prefix) {
                let id: i64 = number.parse().map_err(|_| Not::Number(prefix))?;
                return self.all.iter().find(|w| w.kind == kind && w.id == id).ok_or(Not::Nobodys(prefix, id));
            }
        }
        let (kind, name) = typed.strip_prefix("group:").map_or((Kind::Person, typed), |name| (Kind::Group, name));
        if name.is_empty() {
            return Err(Not::Empty);
        }
        if kind == Kind::Person && name == self.me {
            return Err(Not::Me);
        }
        if kind == Kind::Person && name == self.owner {
            return Err(Not::Owner);
        }
        let alike: Vec<&Who> = self.all.iter().filter(|w| w.kind == kind && w.name.to_lowercase() == name.to_lowercase()).collect();
        match alike.as_slice() {
            [one] if one.name == name => Ok(one),
            _ => Err(Not::Called(kind, name.to_string(), alike)),
        }
    }

    /// 打的字指的是誰；不是剛好一個就說為什麼，什麼都不做。/ Whom the typed text names; when that isn't exactly one, why, and nothing is done.
    pub fn find(&self, raw: &str) -> Result<&Who, String> {
        self.look(raw).map_err(|not| match not {
            Not::Number(prefix) => tr!("Write the number after it, as in {prefix}12 (not '{raw}')."),
            Not::Nobodys(prefix, id) => tr!("There is no {prefix}{id} to share this tunnel with."),
            Not::Empty => ts!("Say who: a username, or group:<name> for a group.").into(),
            Not::Me => tr!("{name} is yourself: your own access isn't changed here. You can leave a tunnel in the Telepy web app.", name = self.me),
            Not::Owner => tr!("{name} owns this tunnel, and its owner can always do everything with it.", name = self.owner),
            // 只差大小寫、或群組同名：打的是哪一個，不猜。/ Only the case differs, or two groups share a name: which one was meant is not guessed.
            Not::Called(_, name, alike) if alike.len() > 1 => several(&name, &alike),
            Not::Called(kind, name, _) => self.nobody(kind, &name),
        })
    }

    /// 打在選單上的字，照指令的讀法；`place` = 這一個是選單的第幾列，沒列出來就是 None。指令說不準是誰、但整個就是誰的叫法（[`Who::goes_by`]），而那些人一個都沒列出來，也是不在這裡：不拿長得像的。
    /// What is typed in a menu, read as the command reads it; `place` = which row of the menu this one is, None when it isn't listed. Where the command can't say who it is, but the text is a way to call somebody in full ([`Who::goes_by`]) and none of those is listed, it isn't here either: nobody who looks like them is taken.
    pub fn in_menu(&self, typed: &str, place: impl Fn(&Who) -> Option<usize>) -> Read {
        match self.look(typed) {
            Ok(who) => Read::at(place(who)),
            Err(Not::Me | Not::Owner | Not::Nobodys(..)) => Read::Elsewhere,
            Err(_) => {
                let those: Vec<Option<usize>> = self.all.iter().filter(|who| who.goes_by(typed)).map(place).collect();
                let not_named = [&self.me, &self.owner].iter().any(|name| name.to_lowercase() == typed.to_lowercase());
                if those.iter().all(Option::is_none) && (not_named || !those.is_empty()) { Read::Elsewhere } else { Read::Unknown }
            }
        }
    }

    /// 印出來的寫法：照打就是同一個人。名字在某種 shell 裡會變成別的意思（[`plain`]），或分不出是誰，就用編號。
    /// As printed: typed again it names the same one. A name that means something else in one of the shells ([`plain`]), or that doesn't tell who, goes by its number.
    pub fn written(&self, who: &Who) -> String {
        let text = who.spelled();
        let same = |found: &Who| (found.kind, found.id) == (who.kind, who.id);
        if plain(&text) && self.look(&text).is_ok_and(same) { text } else { who.by_number() }
    }

    /// 同上，加好引號，照抄就能打。/ The same with its quotes, ready to be typed.
    pub fn typed(&self, who: &Who) -> String {
        choose::shell_word(&self.written(who))
    }

    /// 沒有這個人或群組：說像誰。名單是站上其他人的名字，不整份列出來。
    /// No such person or group: who it looks like. The list is other people's names on the site, so it is not printed whole.
    fn nobody(&self, kind: Kind, name: &str) -> String {
        let what = match kind {
            // 看不到站上還有誰，就說不了沒有這個人。/ While who else is on the site isn't seen, it can't be said that there is no such person.
            Kind::Person if self.less_only && self.of_groups => tr!("Nobody in your groups is called '{name}'."),
            Kind::Person if self.less_only => tr!("This tunnel isn't shared with anybody called '{name}'."),
            Kind::Person => tr!("No person called '{name}'."),
            Kind::Group => tr!("No group called '{name}'."),
        };
        // 是群組的名稱：說怎麼寫，不自己改用；同名的有好幾個就說編號。/ It is a group's name: how to write it is said, it isn't used instead; with several of that name, their numbers.
        let groups: Vec<&Who> = self.all.iter().filter(|w| kind == Kind::Person && w.kind == Kind::Group && w.name == name).collect();
        match groups.as_slice() {
            [] => {}
            [group] => return format!("{what} {}", tr!("That is the name of a group: write {}.", self.typed(group))),
            _ => return format!("{what} {}", several(&format!("group:{name}"), &groups)),
        }
        let same_kind = || self.all.iter().filter(|w| w.kind == kind);
        let by_email: Vec<&Who> = same_kind().filter(|w| kind == Kind::Person && s(&w.entry, "email").eq_ignore_ascii_case(name)).collect();
        let near: Vec<String> = if by_email.is_empty() {
            let names: Vec<&str> = same_kind().map(|w| w.name.as_str()).collect();
            target::alike(name, &names).iter().filter_map(|near| same_kind().find(|w| w.name == *near)).map(|w| self.typed(w)).collect()
        } else {
            by_email.into_iter().map(|w| self.typed(w)).collect()
        };
        match near.split_last() {
            None => what,
            Some((last, [])) => format!("{what} {}", tr!("Did you mean {last}?")),
            Some((last, before)) => format!("{what} {}", tr!("Did you mean {} or {last}?", before.join(ts!(", ")))),
        }
    }
}

/// 一個群組的分享說的是哪個群組。/ Which group a group's share is about.
fn shared_group(share: &Value) -> Option<Who> {
    Who::of(Kind::Group, ("group_id", "name"), share, Some(share))
}

/// 打的字可能是這裡面的哪一個：一行一個，附上分得出來的東西和編號。/ Which of these the typed text could be: a line each, with what tells them apart and the number.
fn several(name: &str, alike: &[&Who]) -> String {
    let one = |w: &&Who| match w.kind {
        Kind::Person => format!("{}   {}", w.called(), w.by_number()),
        Kind::Group => format!("{} ({}; {})   {}", w.spelled(), ui::count(w.members(), noun::PERSON), w.whose(), w.by_number()),
    };
    let lines: Vec<String> = alike.iter().map(one).collect();
    tr!("'{name}' could be any of these. Write the number instead of the name:\n  {}", lines.join("\n  "))
}

/// 這些分享（名稱都是打的那個）說的是不是同一個群組；不是的話要寫編號。/ Whether these shares (all by the name that was typed) are about one group; when they aren't, it has to be named by its number.
pub(super) fn one_group<'a>(typed: &str, shares: impl Iterator<Item = &'a Value>) -> Result<(), String> {
    let mut alike: Vec<Who> = Vec::new();
    for who in shares.filter_map(shared_group) {
        if !alike.iter().any(|had| had.id == who.id) {
            alike.push(who);
        }
    }
    if alike.len() > 1 { Err(several(typed, &alike.iter().collect::<Vec<_>>())) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: i64, name: &str) -> Value {
        json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": true })
    }
    fn group(id: i64, name: &str, members: usize) -> Value {
        json!({ "id": id, "name": name, "members": members, "kind": "org", "synced": false, "shared": false })
    }
    fn everyone() -> People {
        let free = [person(3, "bob"), person(4, "Alice"), person(5, "ops"), person(6, "-rf"), person(8, "O'Neil"), person(9, "50%"), person(10, "carol")];
        let shared = json!({ "users": [
            { "id": 7, "username": "alice", "email": "alice@example.com", "is_active": true, "permission_type": "view", "via_group": null },
            { "id": 22, "username": "hal", "email": "hal@example.com", "is_active": true, "permission_type": "view", "via_group": { "group_id": 17, "name": "crew", "group_share_id": 32 } },
        ] });
        let groups = json!({
            "can_manage": true,
            // 別人的個人群組：我不能拿去分享，但它的分享在這條通道上。/ Somebody else's personal group: not mine to share with, but its share is on this tunnel.
            "shares": [
                { "id": 31, "group_id": 14, "name": "night-shift", "kind": "personal", "owner": "erin", "mine": false, "members": 2, "member_names": ["bob", "alice"], "active": true, "permission_type": "view", "allowed_target_usernames": [] },
                { "id": 32, "group_id": 17, "name": "crew", "kind": "personal", "owner": "me", "mine": true, "members": 3, "member_names": ["bob"], "active": true, "permission_type": "view", "allowed_target_usernames": [] },
                { "id": 33, "group_id": 18, "name": "crew", "kind": "personal", "owner": "erin", "mine": false, "members": 3, "member_names": ["bob"], "active": false, "permission_type": "view", "allowed_target_usernames": [] },
                { "id": 34, "group_id": 19, "name": "door", "kind": "org", "owner": null, "mine": false, "members": 2, "member_names": ["dan", "gina"], "shared_by": "dan", "active": true, "permission_type": "view", "allowed_target_usernames": [] },
            ],
            "groups": [group(11, "ops", 5), group(12, "leads", 2), group(13, "leads", 3), group(15, "R&D team", 4), group(16, "$HOME", 1), group(20, "QA\u{a0}team", 2), group(21, "QA team", 2), json!({ "id": 17, "name": "crew", "members": 3, "kind": "personal" })],
        });
        People::of(&shared, &json!({ "users": free }), &groups, "me", "owner")
    }

    #[test]
    fn a_name_means_exactly_one_or_nothing_happens() {
        let all = everyone();
        for (raw, want) in [("bob", (Kind::Person, 3)), ("ops", (Kind::Person, 5)), ("group:ops", (Kind::Group, 11)), ("group:night-shift", (Kind::Group, 14)), ("user-id:7", (Kind::Person, 7)), ("user-id:4", (Kind::Person, 4)), ("group-id:13", (Kind::Group, 13)), ("group:R&D team", (Kind::Group, 15)), ("O'Neil", (Kind::Person, 8))] {
            let who = all.find(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert_eq!((who.kind, who.id), want, "{raw}");
        }
        for (raw, says) in [
            // 只差大小寫的兩個人：打對了也先不做。/ Two people that differ only in case: even spelled right, nothing is done yet.
            ("alice", &["alice (alice@example.com)", "user-id:7", "Alice (Alice@example.com)", "user-id:4"][..]),
            ("ALICE", &["user-id:7", "user-id:4"]),
            ("group:leads", &["group-id:12", "group-id:13"]),
            // 名字是群組的：說怎麼寫，不自己改用。/ The name of a group: how to write it is said, it is not used instead.
            ("leads", &["No person called 'leads'", "group-id:12", "group-id:13"]),
            // 說怎麼寫的，照抄就能打。/ How to write it can be typed as it is said.
            ("R&D team", &[if cfg!(windows) { "write \"group:R&D team\"." } else { "write 'group:R&D team'." }]),
            // 同名的說得出哪個是誰的。/ Of two with one name it is told whose each is.
            ("group:crew", &["group:crew (3 people; yours)   group-id:17", "group:crew (3 people; erin made it)   group-id:18"]),
            ("night-shift", &["group:night-shift"]),
            ("carlo", &["No person called 'carlo'", "Did you mean carol?"]),
            // 打的是 email：說是誰。/ An email was typed: whose it is.
            ("bob@example.com", &["Did you mean bob?"]),
            ("BOB", &["Did you mean bob?"]),
            ("nobody-like-this", &["No person called 'nobody-like-this'"]),
            ("group:op", &["No group called 'op'", "Did you mean group:ops?"]),
            ("group:Ops", &["Did you mean group:ops?"]),
            ("user-id:99", &["99"]),
            ("group-id:x", &["group-id:12"]),
            ("me", &["yourself"]),
            ("owner", &["owns"]),
            ("", &["group:"]),
            ("group:", &["group:"]),
        ] {
            let said = all.find(raw).map(|w| w.id).expect_err(raw);
            assert!(says.iter().all(|part| said.contains(part)), "{raw}: {said}");
        }
        assert!(!all.find("nobody-like-this").unwrap_err().contains("bob"), "people are not listed to whoever mistypes");
        // 分享被關掉的人看不到站上還有誰：不能說沒有這個人。/ Somebody whose sharing is turned off doesn't see who else is on the site: it can't be said that there is no such person.
        let all = People { less_only: true, ..everyone() };
        for (raw, says) in [("dave", "This tunnel isn't shared with anybody called 'dave'."), ("carlo", "This tunnel isn't shared with anybody called 'carlo'. Did you mean carol?"), ("group:nope", "No group called 'nope'.")] {
            assert_eq!(all.find(raw).map(|w| w.id), Err(says.to_string()), "{raw}");
        }
    }

    /// 印出來的寫法照打就是同一個人；在任何一種 shell 裡會變成別的意思的名字，印編號。
    /// What is printed names the same one when typed; a name that means something else in one of the shells is printed by its number.
    #[test]
    fn a_name_as_printed_reads_back() {
        let all = everyone();
        for (raw, want) in [("bob", "bob"), ("user-id:7", "user-id:7"), ("user-id:4", "user-id:4"), ("ops", "ops"), ("group:ops", "group:ops"), ("group-id:12", "group-id:12"), ("group:R&D team", "group:R&D team"), ("O'Neil", "O'Neil"), ("user-id:6", "user-id:6"), ("user-id:9", "user-id:9"), ("group-id:16", "group-id:16"), ("group-id:14", "group:night-shift"), ("group-id:20", "group-id:20"), ("group-id:21", "group:QA team")] {
            let who = all.find(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
            let written = all.written(&who);
            assert_eq!(written, want, "{raw}");
            assert_eq!(all.find(&written).map(|w| (w.kind, w.id)), Ok((who.kind, who.id)), "{raw}");
        }
    }

    /// 同名的群組附上編號，指令裡還是一般的寫法；誰經由哪幾個群組進得來，看的是編號和成員，不是名字。
    /// Groups of one name carry their number, and a command is written as usual; which groups let somebody in goes by numbers and members, not by names.
    #[test]
    fn groups_of_one_name_are_told_apart() {
        let _said = crate::lang::Speaking::now(crate::lang::Lang::En);
        let all = everyone();
        for (id, text, written, whose) in [
            ("group-id:11", "group:ops", "group:ops", "kept by the admins"),
            ("group-id:13", "group:leads (group-id:13)", "group-id:13", "kept by the admins"),
            ("group-id:14", "group:night-shift", "group:night-shift", "erin made it"),
            ("group-id:17", "group:crew (group-id:17)", "group-id:17", "yours"),
            ("group-id:18", "group:crew (group-id:18)", "group-id:18", "erin made it"),
        ] {
            let who = all.find(id).unwrap();
            assert_eq!((who.text(), all.written(who), who.whose()), (text.to_string(), written.to_string(), whose.to_string()), "{id}");
        }
        // 經由同名群組的人也看得出是哪一個；只有群組才算同名。/ Somebody who has it through one of them shows which; only groups count as sharing a name.
        assert_eq!((all.find("hal").unwrap().through().as_deref(), all.twins()), (Some("crew (group-id:17)"), vec![12, 13, 17, 18]));
        for (name, id, want) in [("bob", None, &[17, 14][..]), ("alice", None, &[14]), ("alice", Some(17), &[17, 14]), ("bob", Some(18), &[17, 14, 18]), ("carol", None, &[]), ("bob", Some(11), &[17, 14]), ("gina", None, &[19]), ("dan", None, &[]), ("dan", Some(19), &[19])] {
            assert_eq!(all.lets_in(name, id).iter().map(|w| w.id).collect::<Vec<_>>(), want, "{name} {id:?}");
        }
        assert_eq!(all.lets_in("carol", [18, 19]).iter().map(|w| w.id).collect::<Vec<_>>(), [18, 19], "several the server names");
        for (id, name, says) in [(13, "leads", "group:leads (group-id:13)"), (77, "away", "group:away")] {
            assert_eq!(all.giver(&json!({ "group": name, "group_id": id })), says);
        }
    }

    #[test]
    fn what_they_have_already_comes_with_them() {
        let all = everyone();
        assert!(all.find("user-id:7").unwrap().share.is_some() && all.find("bob").unwrap().share.is_none());
        assert!(all.find("group:night-shift").unwrap().share.is_some() && all.find("group:ops").unwrap().share.is_none());
        assert_eq!(all.find("user-id:7").unwrap().called(), "alice (alice@example.com)");
        assert_eq!(all.find("group:ops").unwrap().called(), "group:ops");
    }
}
