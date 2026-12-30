//! `telepy share group`：我建立的群組。一條通道分享給一個群組一次，裡面的每一個人都能用，之後加進來的也是。這裡讀它們、指名一個、
//! 列出來、建一個新的：這些誰的存取都不會變。會動到別人的（加人、拿掉人、刪除）和改名在 `members.rs`。
//! `telepy share group`: the groups I made. A tunnel is shared with a group once, and everybody in it can use it, those who
//! join later included. Here they are read, one is named, they are listed and a new one is made: none of that changes
//! anybody's access. What does (adding people, taking them out, deleting) and renaming is in `members.rs`.

use super::access;
use super::change;
use super::who::{self, Off, People, Who};
use super::*;
use crate::pick::{self, Cell, List, Read, Row, Words};

const GROUPS: &str = "/api/user/groups";

pub(super) fn run(api: Api, a: ShareGroup) -> Result<i32> {
    match settled(a) {
        GroupAction::Ls(a) => ls(api, a.json),
        GroupAction::Add(a) => add(api, &a),
        GroupAction::Edit(a) => members::edit(api, &a),
        GroupAction::Rm(a) => members::rm(api, &a),
    }
}

/// 打的是哪一件事：沒寫就是列出來；寫在它前面的 `--json` 也算。/ Which of them was typed: the list when none is; a `--json` in front of it counts as well.
fn settled(a: ShareGroup) -> GroupAction {
    let json = a.json;
    match a.action {
        None => GroupAction::Ls(GroupLs { json }),
        Some(GroupAction::Ls(ls)) => GroupAction::Ls(GroupLs { json: ls.json || json }),
        Some(GroupAction::Add(add)) => GroupAction::Add(GroupAdd { json: add.json || json, ..add }),
        Some(GroupAction::Edit(edit)) => GroupAction::Edit(GroupEdit { json: edit.json || json, ..edit }),
        Some(GroupAction::Rm(rm)) => GroupAction::Rm(GroupRm { json: rm.json || json, ..rm }),
    }
}

/// 我的一個群組。/ One of my groups.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mine {
    pub id: i64,
    pub name: String,
    /// 伺服器說的那一筆：有誰、哪些通道分享給它。/ Its entry as the server has it: who is in it, and which tunnels are shared with it.
    pub entry: Value,
    /// 分享給它的通道裡，要先確認是你才給人更多的那幾條。/ Of the tunnels shared with it, those that confirm it's you before anybody gets more.
    pub asks: Vec<String>,
}

impl Mine {
    fn of(entry: &Value, tunnels: &[Value]) -> Option<Mine> {
        let mut mine = Mine { id: entry.at("id").as_i64()?, name: s(entry, "name").to_string(), entry: entry.clone(), asks: Vec::new() };
        mine.asks = tunnels.iter().filter(|t| t.at("require_step_up") == true && mine.shares().any(|share| share.at("tunnel_id") == t.at("id"))).map(|t| name_of(t).to_string()).collect();
        Some(mine)
    }

    /// 裡面的人，停用了的也在。/ The people in it, disabled ones too.
    pub fn people(&self) -> impl Iterator<Item = &Value> {
        self.entry.at("member_people").as_array().into_iter().flatten()
    }

    fn by_number(&self) -> String {
        format!("{NUMBER}{}", self.id)
    }

    pub fn has(&self, person: i64) -> bool {
        self.people().any(|p| p.at("id") == person)
    }

    /// 分享給它的通道。/ The tunnels shared with it.
    pub fn shares(&self) -> impl Iterator<Item = &Value> {
        self.entry.at("shares").as_array().into_iter().flatten()
    }

    /// 裡面的人，給人看的：停用的說出來。/ The people in it as they are read; a disabled account says so.
    fn names(&self) -> Vec<String> {
        self.people().map(|p| Off::of(p).map_or_else(|| s(p, "username").to_string(), |off| off.after(s(p, "username")))).collect()
    }

    /// 分享給它的通道，給人看的：給的是哪個權限、暫停中的說出來。/ The tunnels shared with it as they are read: which permission it gives, and which are paused.
    fn tunnels(&self) -> Vec<String> {
        let one = |share: &Value| {
            let Some(name) = share.at("tunnel_name").as_str() else { return tr!("tunnel #{} (you can't see it any more)", share.at("tunnel_id")) };
            let level = access::permission(s(share, "permission_type")).map_or("?", access::level);
            if share.at("active") == false { tr!("{name} ({level}, paused)") } else { tr!("{name} ({level})") }
        };
        self.shares().map(one).collect()
    }

    /// 暫停中的通道，名稱。/ The names of the tunnels whose share is paused.
    pub fn paused(&self) -> Vec<String> {
        self.shares().filter(|share| share.at("active") == false).filter_map(|share| share.at("tunnel_name").as_str()).map(str::to_string).collect()
    }
}

/// 打的字為什麼不是我的哪一個群組。/ Why a typed text is none of my groups.
enum Not<'a> {
    /// `group-id:` 後面不是編號。/ What follows `group-id:` is no number.
    Number,
    /// 歸別人管的群組。/ A group that is somebody else's to change.
    Theirs(&'a Value),
    /// 哪一個都沒有這個編號。/ None has this number.
    Nobodys(i64),
    /// 沒有一個叫這個名稱。/ None is called that.
    Called,
}

const NUMBER: &str = "group-id:";

/// 我的群組，和我在裡面但歸別人管的；可以加進去的人。/ My groups, the ones of others that I am in, and the people who can be added.
#[derive(Clone)]
pub(super) struct Groups {
    pub mine: Vec<Mine>,
    /// 別人建立的、或管理員維護的，裡面有我。/ Made by somebody else, or kept by the admins, with me in them.
    theirs: Vec<Value>,
    pub people: People,
    /// 能加人：我有自己的通道，或在哪一條上是「管理」，而且分享沒有被關掉。/ People can be added: I own a tunnel or am an ADMIN on one, and sharing isn't turned off for me.
    pub can_add: bool,
    /// 有分享歸我管的通道。/ There is a tunnel whose sharing is mine to manage.
    manages: bool,
    me: Me,
}

impl Groups {
    pub fn read(api: &Api, tunnels: &[Value], me: &Me) -> Result<Groups> {
        Groups::of(&answered(api)?, tunnels, me)
    }

    fn of(answer: &Value, tunnels: &[Value], me: &Me) -> Result<Groups> {
        let mine: Vec<Mine> = listed(answer, "groups")?.iter().filter_map(|g| Mine::of(g, tunnels)).collect();
        let can_add = answer.at("can_share") == true;
        let mut people = People::persons(listed(answer, "users")?.iter().chain(mine.iter().flat_map(Mine::people)), &me.name);
        people.less_only = !can_add;
        let theirs = answer.at("member_of").as_array().cloned().unwrap_or_default();
        Ok(Groups { people, theirs, can_add, manages: tunnels.iter().any(manages), me: me.clone(), mine })
    }

    /// 改完之後的同一份：伺服器回的是改好的整份名單。/ The same once it was changed: the server answers with the whole list as it is then.
    pub fn now(&self, answer: &Value, tunnels: &[Value]) -> Result<Groups> {
        Groups::of(answer, tunnels, &self.me)
    }

    /// 打的字說的是我的哪一個群組，不寫句子：句子要說別的群組怎麼寫（[`Self::written`]），那又得問這裡，連在一起就可能沒完沒了。
    /// Which of my groups the typed text names, without a sentence: a sentence says how another group is written ([`Self::written`]), which has to ask here, and tied together the two could go round for ever.
    fn look(&self, typed: &str) -> Result<&Mine, Not<'_>> {
        let typed = typed.trim();
        if let Some(number) = typed.strip_prefix(NUMBER) {
            let id: i64 = number.parse().map_err(|_| Not::Number)?;
            let other = || self.theirs.iter().find(|g| g.at("id") == id).map_or(Not::Nobodys(id), Not::Theirs);
            return self.mine.iter().find(|g| g.id == id).ok_or_else(other);
        }
        let name = bare(typed);
        let mine = target::called(&self.mine, |g| &g.name, name);
        if let Some(group) = mine.filter(|g| g.name == name) {
            return Ok(group);
        }
        // 只差大小寫的，我的先。/ Of those that differ in case only, mine go first.
        let theirs = target::called(&self.theirs, |g| s(g, "name"), name).filter(|g| mine.is_none() || s(g, "name") == name);
        Err(theirs.map_or(Not::Called, Not::Theirs))
    }

    /// 打的字指的是我的哪一個群組：`ops`、`group:ops`、`group-id:12`。只認一字不差的名稱。
    /// Which of my groups the typed text names: `ops`, `group:ops` or `group-id:12`. Only the exact name counts.
    pub fn find(&self, raw: &str) -> Result<&Mine, String> {
        self.look(raw).map_err(|not| match not {
            Not::Number => tr!("Write the number after it, as in {prefix}12 (not '{raw}').", prefix = NUMBER),
            Not::Nobodys(id) => tr!("None of your groups has the number {id}."),
            Not::Theirs(group) => whose(group),
            Not::Called if self.mine.is_empty() => none_yet(),
            Not::Called => {
                let (name, names) = (bare(raw), self.mine.iter().map(|g| g.name.as_str()).collect::<Vec<_>>());
                let near = target::alike(name, &names).first().and_then(|near| self.mine.iter().find(|g| g.name == **near));
                let what = tr!("None of your groups is called '{name}'.");
                near.map_or_else(|| what.clone(), |g| format!("{what} {}", tr!("Did you mean {last}?", last = choose::shell_word(&self.written(g)))))
            }
        })
    }

    /// 打在選單上的字，照指令的讀法：歸別人管的、誰都沒有的編號，不在這張清單裡。/ What is typed in the menu, read as the command reads it: a group that is somebody else's to change, or a number none has, isn't in this list.
    fn in_menu(&self, typed: &str) -> Read {
        match self.look(typed) {
            Ok(group) => Read::at(self.mine.iter().position(|one| one.id == group.id)),
            Err(Not::Theirs(_) | Not::Nobodys(_)) => Read::Elsewhere,
            Err(Not::Number | Not::Called) => Read::Unknown,
        }
    }

    /// 指令裡怎麼寫這個群組：照打就是同一個。/ How a command names this group: typed again, it is the same one.
    pub fn written(&self, group: &Mine) -> String {
        let same = self.look(&group.name).is_ok_and(|found| found.id == group.id);
        if same && who::plain(&group.name) { group.name.clone() } else { group.by_number() }
    }

    /// 同上，寫在 `share add` 這些指令裡（它們也收人，所以要說是群組）。/ The same for `share add` and the like, which take people too, so that it is a group has to be said.
    pub fn as_who(&self, group: &Mine) -> String {
        let written = self.written(group);
        choose::shell_word(&if written.starts_with("group-id:") { written } else { format!("group:{written}") })
    }

    /// 打的每一個名字是誰，重複的一次；有一個找不到就整個不做，錯的一次全說。/ Whom each of the typed names means, each of them once; when one can't be found nothing is done, and all that are wrong are told at once.
    pub fn persons(&self, typed: &[String]) -> Result<Vec<Who>> {
        let (mut found, mut wrong): (Vec<Who>, Vec<String>) = (Vec::new(), Vec::new());
        for raw in typed {
            match self.person(raw) {
                Ok(who) if found.iter().any(|had| had.id == who.id) => {}
                Ok(who) => found.push(who.clone()),
                Err(why) => wrong.push(why),
            }
        }
        if wrong.is_empty() { Ok(found) } else { Err(anyhow!(wrong.join("\n"))) }
    }

    /// 要加進來的人：現在加得了人，而且每一個的帳號都還在用。停用了的只有本來就在群組裡的，才認得出來。
    /// The people who are to come in: people can be added now, and the account of each of them is in use. Of the disabled ones, only those who are in a group already are known here at all.
    pub fn newcomers(&self, typed: &[String]) -> Result<Vec<Who>> {
        if typed.is_empty() {
            return Ok(Vec::new());
        }
        self.may_add()?;
        let people = self.persons(typed)?;
        let off: Vec<String> = people.iter().filter(|who| Off::of(&who.entry).is_some()).map(Who::text).collect();
        if off.is_empty() { Ok(people) } else { Err(anyhow!(tr!("Their accounts are disabled, so they can't be added to a group: {}", off.join(ts!(", "))))) }
    }

    fn person(&self, raw: &str) -> Result<&Who, String> {
        let typed = raw.trim();
        if typed.is_empty() {
            return Err(ts!("Say who: a username.").into());
        }
        if typed.starts_with("group:") || typed.starts_with("group-id:") {
            return Err(tr!("A group holds people, not other groups: '{raw}'."));
        }
        if typed == self.me.name {
            return Err(tr!("{typed} is yourself: a group is for the others you share with, so you don't need to be in it."));
        }
        // 看不到別人的時候（還沒有可以分享的通道），找不到不是打錯。/ While nobody else can be seen (there is no tunnel to share yet), not finding them is no mistake of theirs.
        match typed.strip_prefix("user-id:").map(str::parse::<i64>) {
            Some(Ok(id)) => self.people.all().iter().find(|w| w.id == id).ok_or_else(|| tr!("There is no user-id:{id} to put into a group.")),
            _ => self.people.find(typed),
        }
    }

    /// 分享被關掉了：拿掉人、改名、刪除都可以，加人和建新的不行。伺服器沒說有沒有被關掉的（[`Me::of`]），看得出來就算：有通道可以分享，還是加不了人。
    /// Sharing is turned off: people can be taken out and a group renamed or deleted, but nobody added and none made. A server that doesn't say whether it is ([`Me::of`]) shows it in another way: there is a tunnel to share, and still nobody can be added.
    pub fn less_only(&self) -> bool {
        !self.can_add && (!self.me.may_give || self.manages)
    }

    /// 現在能不能把人加進群組；不能的話是為什麼。/ Whether people can be added to a group now; when they can't, why.
    pub fn may_add(&self) -> Result<()> {
        no(self.cannot_add())
    }

    pub fn cannot_add(&self) -> Option<&'static str> {
        let why = || if self.less_only() { only_less() } else { ts!("You can't add anybody to a group yet: that takes a tunnel you own, or one you are an ADMIN on.") };
        (!self.can_add).then(why)
    }
}

/// 不是我的群組：歸誰管。/ A group that isn't mine: whose it is to change.
fn whose(group: &Value) -> String {
    let name = s(group, "name");
    match group.at("owner").as_str() {
        Some(owner) => tr!("{name} is a group {owner} made: only {owner} can change it."),
        None => tr!("{name} is kept by the admins: they decide who is in it."),
    }
}

/// 不行的話是為什麼（結束碼 4）。/ Why not, if so (exit code 4).
pub(super) fn no(why: Option<&str>) -> Result<()> {
    why.map_or(Ok(()), |why| Err(api::Explained { status: 403, message: why.to_string() }.into()))
}

/// 看我的群組現在是什麼樣子的指令。/ The command that shows how my groups are now.
pub(super) fn see() -> String {
    format!("{} {}", choose::telepy(), ["share", "group", "ls"].join(" "))
}

pub(super) fn none_yet() -> String {
    tr!("You have no groups yet. Make one: {} share group add <name> <username>", choose::telepy())
}

/// 伺服器的回答：我的群組。/ The server's answer about my groups.
fn answered(api: &Api) -> Result<Value> {
    asked(api).map_err(|e| refused(api, e))
}

fn asked(api: &Api) -> Result<Value> {
    ui::wait(ts!("Reading your groups"), || api.get(GROUPS))
}

/// 為什麼看不到、改不了群組。/ Why the groups can't be seen or changed.
fn refused(api: &Api, e: anyhow::Error) -> anyhow::Error {
    // 一個群組可能通到我的每一條通道：只管得到其中幾條的登入不能動它。/ A group may reach every tunnel of mine: a sign-in that is limited to some of them can't touch it.
    if e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 403 && s(&h.body, "code") == "token_tunnels") {
        let what = ts!("This sign-in works for some of your tunnels only, and a group can reach any of them, so groups can't be seen or changed with it.");
        let how = if api.is_token() { ts!("Use an API token that isn't limited to some tunnels.").to_string() } else { tr!("Sign in again for all of your tunnels: telepy login {}", api.server) };
        return api::Explained { status: 403, message: format!("{what}\n{how}") }.into();
    }
    match Lack::of(&e) {
        Some(lack) => lack.asked(api),
        None => e,
    }
}

/// 看自己的群組也要分享的權限：在終端機上還沒有的話，跟要改的時候一樣去要一次（[`ready`]），再列出來。
/// Looking at one's groups needs the permission to share as well: on a terminal, where it is missing it is asked for once as for a change ([`ready`]), and then they are listed.
fn ls(api: Api, json: bool) -> Result<i32> {
    let answer = match asked(&api) {
        Err(e) if Lack::of(&e) == Some(Lack::Permission) => answered(&ready(api, true)?.0)?,
        answer => answer.map_err(|e| refused(&api, e))?,
    };
    let all = listed(&answer, "groups")?;
    if json {
        return print_json(&Value::Array(all.clone())).map(|_| 0);
    }
    let mine: Vec<Mine> = all.iter().filter_map(|g| Mine::of(g, &[])).collect();
    if mine.is_empty() {
        ui::say(ui::Mark::Off, &none_yet());
    } else if ui::human() {
        ui::print(&mine.iter().map(block).collect::<Vec<_>>());
    } else {
        print_table_sparing(&["GROUP", "PEOPLE", "TUNNELS"], &mine.iter().map(cells).collect::<Vec<_>>(), &[], |_, _| color::PLAIN);
    }
    Ok(0)
}

/// 給人看的一個群組：名稱，底下是有誰、分享了什麼。/ A group for people: its name, and under it who is in it and what is shared with it.
fn block(group: &Mine) -> ui::Group {
    let mut out = ui::Group::new(&group.name);
    let or = |all: Vec<String>, none: &str| if all.is_empty() { none.to_string() } else { all.join(ts!(", ")) };
    out.row(ts!("people"), or(group.names(), ts!("nobody yet")));
    out.row(ts!("tunnels"), or(group.tunnels(), ts!("none yet")));
    out
}

/// 給腳本的一列。/ A line for scripts.
fn cells(group: &Mine) -> Vec<String> {
    let list = |all: Vec<String>| if all.is_empty() { "-".to_string() } else { all.join(",") };
    let people = group.people().map(|p| s(p, "username").to_string()).collect();
    let tunnels = group.shares().map(|share| share.at("tunnel_name").as_str().map_or_else(|| format!("#{}", share.at("tunnel_id")), str::to_string)).collect();
    vec![group.name.clone(), list(people), list(tunnels)]
}

/// 選單：名稱、有誰、分享了什麼；打的字先照指令上指名的讀法（[`Groups::in_menu`]）。`group:` 加名稱和編號不寫在列上，大小寫不同也認得。
/// The menu: the name, who is in it, what is shared with it. What is typed is first read as a command names a group ([`Groups::in_menu`]). The name behind `group:` and the number aren't on the row, and are known in another case as well.
fn menu_of(groups: &Groups, title: String) -> List {
    let cell = |all: Vec<String>| Cell { text: if all.is_empty() { "-".to_string() } else { change::several(&all) }, style: color::DIM, right: false };
    let rows = groups.mine.iter().map(|g| Row { name: g.name.clone(), cells: vec![cell(g.names()), cell(g.tunnels())], unseen: vec![format!("group:{}", g.name), g.by_number()], enabled: true, ..Row::default() }).collect();
    let words = Words { title, hint: ts!("type a name"), enter: ts!("choose"), noun: noun::GROUP, none_enabled: "" };
    let all = groups.clone();
    List::new(words, rows).columns(&[ts!("GROUP"), ts!("PEOPLE"), ts!("TUNNELS")]).read_as(move |typed| all.in_menu(typed))
}

/// 從選單選我的一個群組。/ Pick one of my groups from a menu.
pub(super) fn pick<'a>(groups: &'a Groups, path: &[&str], which: &str) -> Result<&'a Mine> {
    if groups.mine.is_empty() {
        bail!(none_yet());
    }
    let at = pick::pick_from(menu_of(groups, format!("telepy {} › {which}", path.join(" "))))?;
    groups.mine.get(at).ok_or_else(|| pick::Cancelled.into())
}

/// 打的字裡的名稱：前面的 `group:` 和前後的空白不算。指名和取名都照這個讀，建好的群組照打才找得到。
/// The name in what was typed, without `group:` in front and blanks around it. Naming a group and giving it a name both read it this way, so that the one just made is found by typing the same.
fn bare(typed: &str) -> &str {
    let typed = typed.trim();
    typed.strip_prefix("group:").unwrap_or(typed).trim()
}

/// 指令上給它取的名稱。`group:ops` 就是叫 ops，跟指名它的時候一樣；名稱自己以這兩個開頭的不收，之後怎麼寫都會是別的意思。
/// What a command calls it. `group:ops` calls it ops, as when it is named; a name that begins with either of them itself isn't taken, since it would mean something else however it is written.
pub(super) fn to_call_it(typed: &str) -> Result<&str> {
    let name = bare(typed);
    let wrong = if name.is_empty() {
        ts!("A group needs a name.")
    } else if odd(name) {
        ts!("A group's name can't begin with group: or group-id: here, since that is how a command says which group it means.")
    } else {
        return Ok(name);
    };
    Err(Unsaid(wrong.to_string()).into())
}

/// 名稱自己就以指令的開頭開始（網頁上取得到）：照打會讀成別的群組。/ A name that itself begins like a command's way of naming one (the web app takes it): typed as it is, it reads as another group.
pub(super) fn odd(name: &str) -> bool {
    name.starts_with("group:") || name.starts_with("group-id:")
}

fn add(api: Api, a: &GroupAdd) -> Result<i32> {
    let name = to_call_it(&a.name)?;
    let how = How::of(&api, a.yes, a.json);
    let (api, me, d) = ready_to_give(api, how.someone)?;
    let groups = Groups::read(&api, &d.tunnels, &me)?;
    taken(&groups, name, None)?;
    let people = groups.newcomers(&a.people)?;
    let body = json!({ "name": name, "description": "", "members": people.iter().map(|who| who.id).collect::<Vec<_>>() });
    let answer = ui::wait(&tr!("Creating the group {name}"), || api.json(Method::POST, GROUPS, Some(&body))).map_err(|e| change::unsure(e, &see()))?;
    let groups = Groups::of(&answer, &d.tunnels, &me)?;
    let Some(made) = groups.mine.iter().find(|g| answer.at("created_id") == g.id) else { bail!(ts!("Telepy didn't answer; try again in a moment.")) };
    if a.json {
        return print_json(&json!({ "done": true, "group": made.entry })).map(|_| 0);
    }
    change::done(created(&groups, made, &people));
    Ok(0)
}

/// 建好了：有誰，和接下來怎麼用它。/ It is made: who is in it, and how to go on from here.
fn created(groups: &Groups, made: &Mine, people: &[Who]) -> Vec<String> {
    let name = &made.name;
    let first = if people.is_empty() { tr!("Created the group {name}, with nobody in it yet") } else { tr!("Created the group {name}: {}", change::several(&people.iter().map(Who::text).collect::<Vec<_>>())) };
    let add = people.is_empty().then(|| add_people(&edit_command(&groups.written(made))));
    std::iter::once(first).chain([nothing_shared(groups, made)]).chain(add).collect()
}

/// 改一個群組的指令怎麼開始；`written` = 它在指令裡的寫法。/ How a command that changes a group begins; `written` = how a command names it.
fn edit_command(written: &str) -> String {
    [choose::telepy(), "share".into(), "group".into(), "edit".into(), choose::shell_word(written)].join(" ")
}

/// 同上，群組是一條通道的名單上的（歸我管）。那裡的寫法多一個 `group:`，拿掉之後會讀成別的就寫編號。
/// The same for a group as a tunnel's lists have it (one of mine). There it is written with `group:` in front; where the rest would read as something else, its number is written.
pub(super) fn to_edit(people: &People, group: &Who) -> String {
    let written = people.written(group);
    let name = written.strip_prefix("group:").filter(|name| who::plain(name) && !odd(name));
    edit_command(&name.map_or_else(|| group.by_number(), str::to_string))
}

/// 怎麼把人加進去。`edit` = 改那個群組的指令怎麼開始。/ How to put people into it. `edit` = how the command that changes that group begins.
pub(super) fn add_people(edit: &str) -> String {
    tr!("Add people: {edit} --add <username>")
}

/// 還沒有通道分享給它：怎麼分享。/ Nothing is shared with it yet: how to do that.
pub(super) fn nothing_shared(groups: &Groups, group: &Mine) -> String {
    tr!("Nothing is shared with it yet. To share a tunnel: {} share add <tunnel> {}", choose::telepy(), groups.as_who(group))
}

/// 這個名稱我已經有了（大小寫不算不同，跟伺服器一樣）。`but` = 要改名的那一個自己。/ I have a group of this name already (a different case doesn't make it another, as the server sees it). `but` = the one that is being renamed.
pub(super) fn taken(groups: &Groups, name: &str, but: Option<i64>) -> Result<()> {
    let Some(had) = groups.mine.iter().find(|g| Some(g.id) != but && g.name.to_lowercase() == name.to_lowercase()) else { return Ok(()) };
    bail!("{}", tr!("You already have a group called {}. To change who is in it: {} share group edit {}", had.name, choose::telepy(), choose::shell_word(&groups.written(had))));
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    pub fn person(id: i64, name: &str, active: bool) -> Value {
        json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": active })
    }

    pub fn share(tunnel: i64, name: Option<&str>, level: &str, active: bool) -> Value {
        json!({ "id": tunnel + 100, "tunnel_id": tunnel, "tunnel_name": name, "permission_type": level, "active": active })
    }

    pub fn group(id: i64, name: &str, people: &[Value], shares: Vec<Value>) -> Value {
        let ids: Vec<&Value> = people.iter().map(|p| p.at("id")).collect();
        json!({ "id": id, "name": name, "description": "", "members": ids, "member_names": people.iter().map(|p| p.at("username")).collect::<Vec<_>>(), "member_people": people, "shares": shares })
    }

    pub fn tunnels() -> Vec<Value> {
        let one = |id: i64, name: &str, mine: bool, asks: bool| json!({ "id": id, "host_friendly_name": name, "can_share": mine, "require_step_up": asks, "health": "healthy" });
        vec![one(1, "nas", true, false), one(2, "web-01", true, false), one(3, "vault", true, true), one(4, "attic", false, false)]
    }

    /// 我（alice）的三個群組，兩個別人的；可以加 bob、dave、erin、O'Neil，gina 停用了、只在 ops 裡。
    /// My (alice's) three groups and two of others; bob, dave, erin and O'Neil can be added, and gina, who is disabled, is only in ops.
    pub fn answer(can_share: bool) -> Value {
        let (bob, dave, gina) = (person(3, "bob", true), person(5, "dave", true), person(8, "gina", false));
        let groups = [
            group(12, "ops", &[bob, gina], vec![share(1, Some("nas"), "edit", true), share(2, Some("web-01"), "view", false), share(9, None, "view", true)]),
            group(13, "night shift", &[dave], vec![share(3, Some("vault"), "admin", true)]),
            group(14, "50%", &[], vec![]),
        ];
        let theirs = [json!({ "id": 21, "name": "crew", "kind": "personal", "owner": "carol", "synced": false, "tunnels": [] }), json!({ "id": 22, "name": "staff", "kind": "org", "owner": null, "synced": true, "tunnels": [] })];
        let users = if can_share { vec![person(3, "bob", true), person(5, "dave", true), person(6, "erin", true), person(9, "O'Neil", true), person(10, "50%", true)] } else { Vec::new() };
        json!({ "groups": groups, "member_of": theirs, "can_share": can_share, "users": users, "limit": 50, "max_members": 200 })
    }

    /// 我是 alice；`may_give` = 分享沒有被關掉。/ I am alice; `may_give` = sharing isn't turned off for me.
    pub fn alice(may_give: bool) -> Me {
        Me { name: "alice".into(), may_give }
    }

    pub fn groups(can_share: bool) -> Groups {
        Groups::of(&answer(can_share), &tunnels(), &alice(can_share)).unwrap()
    }

    /// 只有這幾個群組，除了我和它們裡面的人沒有別人。/ These groups only, and nobody but me and the people in them.
    pub fn only(some: &[Value], can_share: bool) -> Groups {
        Groups::of(&json!({ "groups": some, "member_of": [], "can_share": can_share, "users": [] }), &tunnels(), &alice(can_share)).unwrap()
    }

    /// `--json` 寫在子指令前面、後面都算；沒寫子指令就是列出來。/ `--json` counts in front of the subcommand and behind it; without a subcommand it is the list.
    #[test]
    fn json_counts_wherever_it_stands() {
        let run = |line: &str| {
            let words: Vec<String> = format!("share group {line}").split_whitespace().map(str::to_string).collect();
            let Cmd::Share(ShareArgs { action: Some(ShareAction::Group(a)), .. }) = crate::cli_def::again(&words).unwrap() else { panic!("{line}") };
            match settled(a) {
                GroupAction::Ls(a) => ("ls", a.json),
                GroupAction::Add(a) => ("add", a.json),
                GroupAction::Edit(a) => ("edit", a.json),
                GroupAction::Rm(a) => ("rm", a.json),
            }
        };
        assert_eq!((run(""), run("--json")), (("ls", false), ("ls", true)));
        for (what, line) in [("ls", "ls"), ("add", "add ops"), ("edit", "edit ops"), ("rm", "rm ops")] {
            assert_eq!([run(line), run(&format!("{line} --json")), run(&format!("--json {line}"))], [(what, false), (what, true), (what, true)]);
        }
    }

    /// 只認一字不差的名稱；不是我的，說歸誰管。/ Only the exact name counts; of one that isn't mine it says whose it is.
    #[test]
    fn a_group_is_named_by_its_name_or_its_number() {
        let _said = Speaking::now(Lang::En);
        let all = groups(true);
        for (raw, want) in [
            ("ops", Ok(12)),
            (" ops ", Ok(12)),
            ("group:ops", Ok(12)),
            ("group-id:13", Ok(13)),
            ("night shift", Ok(13)),
            ("group: night shift ", Ok(13)),
            ("Ops", Err("None of your groups is called 'Ops'. Did you mean ops?")),
            ("50", Err("None of your groups is called '50'. Did you mean group-id:14?")),
            ("bob", Err("None of your groups is called 'bob'.")),
            ("crew", Err("crew is a group carol made: only carol can change it.")),
            ("group-id:22", Err("staff is kept by the admins: they decide who is in it.")),
            ("group-id:99", Err("None of your groups has the number 99.")),
            ("group-id:ops", Err("Write the number after it, as in group-id:12 (not 'group-id:ops').")),
        ] {
            assert_eq!(all.find(raw).map(|g| g.id), want.map_err(str::to_string), "{raw}");
        }
        let none = Groups::of(&json!({ "groups": [], "users": [] }), &[], &alice(true)).unwrap();
        assert!(none.find("ops").is_err_and(|why| why.starts_with("You have no groups yet. Make one: telepy share group add <name> <username>")));
        // 印出來的，照打就是同一個。/ What is printed names the same one when it is typed.
        for (id, name, who) in [(12, "ops", "group:ops"), (13, "night shift", "'group:night shift'"), (14, "group-id:14", "group-id:14")] {
            let group = all.mine.iter().find(|g| g.id == id).unwrap();
            assert_eq!((all.written(group).as_str(), all.as_who(group).as_str()), (name, who));
            assert_eq!(all.find(&all.written(group)).map(|g| g.id), Ok(id));
        }
        // 名稱打出來會被讀成另一個群組的：寫編號。/ A name that would be read as another group when it is typed: its number is written.
        let all = only(&[group(12, "ops", &[], vec![]), group(15, "group:ops", &[], vec![])], true);
        let odd = &all.mine[1];
        assert_eq!((all.written(odd).as_str(), all.as_who(odd).as_str(), all.find("group:ops").map(|g| g.id)), ("group-id:15", "group-id:15", Ok(12)));
    }

    /// 指令裡的 `group:` 是說「這是群組」：建立和改名時寫了也一樣，不會變成名稱的一部分。名稱自己以這兩個開頭的不收：之後怎麼寫都是別的意思。
    /// 網頁上取的可以是那樣：改它的指令寫編號。
    /// In a command `group:` says that this is a group: written when one is made or renamed it means the same and is no part of the name. A name that begins with
    /// either of them is not taken, since it would mean something else however it is written. In the web app one can be called that: the command to change it has its number.
    #[test]
    fn the_prefix_is_no_part_of_a_name() {
        let _said = Speaking::now(Lang::En);
        let (none, odd) = ("A group needs a name.", "A group's name can't begin with group: or group-id: here, since that is how a command says which group it means.");
        for (typed, want) in [
            ("ops", Ok("ops")),
            (" group:ops ", Ok("ops")),
            ("group: ops", Ok("ops")),
            ("group:night shift", Ok("night shift")),
            ("groupies", Ok("groupies")),
            (" ", Err(none)),
            ("group: ", Err(none)),
            ("group-id:12", Err(odd)),
            ("group:group:ops", Err(odd)),
            ("group:group-id:12", Err(odd)),
        ] {
            assert_eq!(to_call_it(typed).map_err(|e| (e.is::<Unsaid>(), e.to_string())), want.map_err(|e| (true, e.to_string())), "{typed}");
        }
        for (name, want) in [("ops", "telepy share group edit ops"), ("group:ops", "telepy share group edit group-id:15"), ("group-id:12", "telepy share group edit group-id:15"), ("50%", "telepy share group edit group-id:15")] {
            let group = json!({ "id": 15, "name": name, "kind": "personal", "members": 0, "synced": false, "shared": false, "active": true, "direct": 0 });
            let people = People::of(&json!({ "users": [] }), &json!({ "users": [] }), &json!({ "shares": [], "groups": [group] }), "alice", "alice");
            assert_eq!(to_edit(&people, &people.all()[0]), want, "{name}");
        }
    }

    /// 一個群組只裝人；錯的一次全說，一個都不加。/ A group holds people only; everything that is wrong is told at once, and nobody is added.
    #[test]
    fn whoever_goes_into_a_group_is_named_exactly() {
        let _said = Speaking::now(Lang::En);
        let all = groups(true);
        let ids = |typed: &[&str]| all.persons(&typed.iter().map(|t| t.to_string()).collect::<Vec<_>>()).map(|who| who.iter().map(|w| w.id).collect::<Vec<_>>()).map_err(|e| e.to_string());
        for (typed, want) in [
            (&["dave", " erin ", "user-id:5"][..], Ok(vec![5, 6])),
            // 停用了的還在 ops 裡：拿得掉。/ One who is disabled is still in ops: they can be taken out.
            (&["gina"], Ok(vec![8])),
            (&["dave", "Erin", "group:ops", "group-id:12", "alice", "user-id:77", ""], Err([
                "No person called 'Erin'. Did you mean erin?",
                "A group holds people, not other groups: 'group:ops'.",
                "A group holds people, not other groups: 'group-id:12'.",
                "alice is yourself: a group is for the others you share with, so you don't need to be in it.",
                "There is no user-id:77 to put into a group.",
                "Say who: a username.",
            ].join("\n"))),
        ] {
            assert_eq!(ids(typed), want, "{typed:?}");
        }
        // 加不了人的時候只看得到自己群組裡的人：說不了沒有這個人，只說不在裡面。/ While nobody can be added only the people in one's own groups are seen: it can't be said that there is no such person, only that they aren't in any.
        let few = groups(false);
        for (typed, want) in [("bob", Ok(3)), ("Bob", Err("Nobody in your groups is called 'Bob'. Did you mean bob?")), ("erin", Err("Nobody in your groups is called 'erin'."))] {
            assert_eq!(few.persons(&[typed.to_string()]).map(|who| who[0].id).map_err(|e| e.to_string()), want.map_err(str::to_string), "{typed}");
        }
        // 停用了的加不進去，別的群組也一樣。/ They can't be added while they are disabled, to another group either.
        assert!(all.newcomers(&["dave".into(), "gina".into()]).is_err_and(|e| e.to_string() == "Their accounts are disabled, so they can't be added to a group: gina"));
    }

    /// 還沒有可以分享的通道，或分享被關掉了：加不了人，其他都可以；為什麼是兩句不同的話。兩樣都有的話說被關掉了：有了通道也還是不行。伺服器沒說有沒有被關掉的，看得出來才說。
    /// Without a tunnel to share, or with sharing turned off, nobody can be added and all else works; why is told in two different sentences. With both it is that sharing is turned off: a tunnel would be of no use. A server that doesn't say whether it is: only where it shows.
    #[test]
    fn why_nobody_can_be_added_to_a_group_is_told() {
        let _said = Speaking::now(Lang::En);
        let off = "Sharing is turned off for your account: you can give less or take back what you gave, but not give anybody more. Ask an admin if you need it.";
        let yet = "You can't add anybody to a group yet: that takes a tunnel you own, or one you are an ADMIN on.";
        for (what, can, may_give, tunnels, add, less_only) in [
            ("a tunnel to share", true, true, tunnels(), None, false),
            ("sharing is turned off", false, false, tunnels(), Some(off), true),
            ("the same, and the server doesn't say so", false, true, tunnels(), Some(off), true),
            ("no tunnel yet", false, true, Vec::new(), Some(yet), false),
            ("no tunnel, and sharing is turned off", false, false, Vec::new(), Some(off), true),
        ] {
            let groups = Groups::of(&answer(can), &tunnels, &alice(may_give)).unwrap();
            let says = |r: Result<()>| r.err().map(|e| (crate::exit_code(&e), e.to_string()));
            assert_eq!((says(groups.may_add()), groups.cannot_add(), groups.less_only()), (add.map(|text| (4, text.to_string())), add, less_only), "{what}");
        }
    }

    /// 在選單上打編號，拿到的就是那一個；別人的群組、不存在的編號，不會拿到編號長得像的。/ A number typed in the menu takes that very group; one of somebody else's, or of none at all, takes no group whose number looks like it.
    #[test]
    fn a_number_in_the_menu_of_my_groups_is_that_group() {
        let _said = Speaking::now(Lang::En);
        let all = groups(true);
        for (typed, want) in [("group-id:12", Some("ops")), ("group-id:14", Some("50%")), ("group-id:1", None), ("ops", Some("ops")), ("group:ops", Some("ops")), ("OPS", Some("ops")), ("shift", Some("night shift"))] {
            assert_eq!(pick::taken(menu_of(&all, String::new()), typed).map(|at| all.mine[at].name.as_str()), want, "{typed}");
        }
    }

    /// 群組的名稱自己就叫 `group:ops`（網頁上取得到）：找不到 `ops` 時的「你是不是要…」要寫得出它，不能又去找一次而沒完沒了。
    /// A group that is itself called `group:ops` (the web app lets one be): what is said when there is no `ops` has to write it, without looking for it again and again for ever.
    #[test]
    fn a_suggestion_can_be_a_group_with_an_odd_name() {
        let _said = Speaking::now(Lang::En);
        let all = only(&[group(12, "group:ops", &[], vec![]), group(14, "night", &[], vec![])], true);
        assert_eq!(all.find("ops").map(|g| g.id), Err("None of your groups is called 'ops'. Did you mean group-id:12?".to_string()));
        assert_eq!(all.find("group:ops").map(|g| g.id), Err("None of your groups is called 'ops'. Did you mean group-id:12?".to_string()));
        assert_eq!((all.written(&all.mine[0]), pick::taken(menu_of(&all, String::new()), "group-id:14")), ("group-id:12".to_string(), Some(1)));
    }

    /// 打得出來的每一段字都打一次：指令認得的，選單上就是同一個；歸別人管的群組、誰都沒有的編號，什麼都不拿；整個就是哪一個的名稱或編號的，拿到的只會是它，大小寫不同也一樣。
    /// Every text that can be typed is typed once: one the command knows is the same group in the menu; a group that is somebody else's, or a number none has, takes nothing; and one that is a group's whole name or number takes only that one, whatever its case.
    #[test]
    fn no_group_is_taken_for_another() {
        let _said = Speaking::now(Lang::En);
        let mut answer = json!({ "groups": [group(10, "ops-old", &[], vec![]), group(1, "Ops2", &[], vec![]), group(12, "group:crew", &[], vec![]), group(120, "group-id:7", &[], vec![]), group(13, "night shift", &[], vec![]), group(14, "leads-2", &[], vec![]), group(15, "Mates", &[], vec![])], "users": [], "can_share": true });
        answer["member_of"] = json!([{ "id": 7, "name": "ops", "owner": "erin" }, { "id": 8, "name": "Leads", "owner": null }, { "id": 9, "name": "night", "owner": "erin" }, { "id": 6, "name": "mates", "owner": "erin" }]);
        let all = Groups::of(&answer, &tunnels(), &alice(true)).unwrap();
        let theirs = [(7, "ops"), (8, "Leads"), (9, "night"), (6, "mates")];
        let ways = |id: i64, name: &str| [name.to_string(), format!("group:{name}"), format!("group-id:{id}")];
        let names: Vec<String> = all.mine.iter().map(|g| (g.id, g.name.as_str())).chain(theirs).flat_map(|(id, name)| ways(id, name)).chain(["group-id:99".to_string()]).collect();
        let goes_by = |id: i64, name: &str, text: &str| ways(id, name).iter().any(|one| one.to_lowercase() == text);
        for typed in pick::every_text(&names) {
            let took = pick::taken(menu_of(&all, String::new()), &typed).map(|at| all.mine[at].id);
            let text = typed.trim().to_lowercase();
            match all.find(&typed) {
                Ok(group) => assert_eq!(took, Some(group.id), "{typed:?}"),
                Err(_) if typed.trim().strip_prefix("group-id:").is_some_and(|n| n.parse::<i64>().is_ok()) => assert_eq!(took, None, "{typed:?}"),
                Err(_) => {
                    let mine: Vec<i64> = all.mine.iter().filter(|g| goes_by(g.id, &g.name, &text)).map(|g| g.id).collect();
                    let hers = theirs.iter().any(|(id, name)| goes_by(*id, name, &text));
                    if hers || !mine.is_empty() {
                        assert!(took.map_or(hers, |id| mine.contains(&id)), "{typed:?}: {took:?}");
                    }
                }
            }
        }
        // 名稱只差大小寫的兩個：一字不差的那個先，都不是的話我的先；前面寫了 `group:` 也一樣。/ Two names that differ in case only: the one typed to the letter first, or else mine; with `group:` in front as well.
        let (hers, mine) = ("mates is a group erin made: only erin can change it.", "None of your groups is called 'MATES'. Did you mean Mates?");
        for (typed, said, took) in [("mates", hers, None), ("group:mates", hers, None), ("MATES", mine, Some(15)), ("group:MATES", mine, Some(15))] {
            assert_eq!(all.find(typed).map(|g| g.id), Err(said.to_string()), "{typed}");
            assert_eq!(pick::taken(menu_of(&all, String::new()), typed).map(|at| all.mine[at].id), took, "{typed}");
        }
        assert_eq!(pick::taken(menu_of(&all, String::new()), "GROUP-ID:1"), Some(1));
    }

    /// 清單：停用的、暫停的、已經看不到的都說出來；給腳本的固定三欄。/ The list: what is disabled, paused or out of sight says so; for scripts three fixed columns.
    #[test]
    fn a_group_is_listed_with_its_people_and_tunnels() {
        let _said = Speaking::now(Lang::En);
        let all = groups(true);
        let shown = ui::render_to(&all.mine.iter().map(block).collect::<Vec<_>>(), false, 100);
        let want = "ops\n  people   bob, gina (disabled)\n  tunnels  nas (edit), web-01 (view, paused), tunnel #9 (you can't see it any more)\n\nnight shift\n  people   dave\n  tunnels  vault (admin)\n\n50%\n  people   nobody yet\n  tunnels  none yet\n";
        assert_eq!(shown, want);
        assert_eq!(all.mine.iter().map(cells).collect::<Vec<_>>(), [["ops", "bob,gina", "nas,web-01,#9"], ["night shift", "dave", "vault"], ["50%", "-", "-"]]);
        // 要先確認的那幾條，和暫停中的。/ The ones that ask for a confirmation first, and the paused ones.
        assert_eq!(all.mine.iter().map(|g| (g.asks.join(","), g.paused().join(","))).collect::<Vec<_>>(), [("".to_string(), "web-01".to_string()), ("vault".into(), "".into()), ("".into(), "".into())]);
    }

    /// 建好之後接下來能做的，照打都行得通。/ What can follow once it is made works as it is printed.
    #[test]
    fn a_new_group_says_how_to_go_on() {
        let _said = Speaking::now(Lang::En);
        let all = groups(true);
        let (night, percent) = (&all.mine[1], &all.mine[2]);
        assert_eq!(created(&all, night, &all.persons(&["dave".into(), "O'Neil".into()]).unwrap()), ["Created the group night shift: dave, O'Neil", "Nothing is shared with it yet. To share a tunnel: telepy share add <tunnel> 'group:night shift'"]);
        assert_eq!(created(&all, percent, &[]), ["Created the group 50%, with nobody in it yet", "Nothing is shared with it yet. To share a tunnel: telepy share add <tunnel> group-id:14", "Add people: telepy share group edit group-id:14 --add <username>"]);
        // 我已經有的名稱，只差大小寫也算；改名的那一個自己不算。/ A name I have already, whatever its case; the one that is being renamed doesn't count.
        for (name, but, want) in [("ops", None, false), ("OPS", None, false), ("OPS", Some(12), true), ("crew", None, true)] {
            assert_eq!(taken(&all, name, but).is_ok(), want, "{name}");
        }
        assert!(taken(&all, "OPS", None).is_err_and(|e| e.to_string() == "You already have a group called ops. To change who is in it: telepy share group edit ops"));
    }
}
