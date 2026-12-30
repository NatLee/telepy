//! `telepy share ls`：誰能用一條通道；不寫通道就是我管的每一條；`--who` 反過來，看一個人（或群組）能用其中哪幾條。
//!
//! 登入有 `tunnels:share` 時讀伺服器的兩份名單（人、群組）。沒有時照通道清單本來就帶著的說（名字、權限、經由哪個群組），再
//! 說怎麼看到其他的：看得到的先給，不因為少一個權限就什麼都不說。
//!
//! `telepy share ls`: who can use a tunnel; without one, every tunnel I manage; `--who` turns it around, which of those
//! one person (or group) can use.
//!
//! With `tunnels:share` it reads the server's two lists (people, groups). Without it, it says what the tunnel list has
//! anyway (names, permission, through which group), and then how to see the rest: what can be seen comes first, and one
//! missing permission is no reason to say nothing.

use super::access::{self, level, Access};
use super::who::Off;
use super::*;
use crate::cli_def::Permission;

/// 一條通道的名單，讀得到的部分。/ A tunnel's lists, as far as they can be read.
#[derive(Clone, Debug)]
struct Shared {
    tunnel: Value,
    /// 每個能用它的人（經由群組的也在內）。/ Everyone who can use it (those who come in through a group too).
    users: Vec<Value>,
    /// 分享給它的群組；None = 沒有讀到（沒有權限，或沒有回答）。/ The groups it is shared with; None = not read (no permission, or no answer).
    groups: Option<Vec<Value>>,
    /// 擁有者（編號和名字）；名單沒讀到、或伺服器還不說的，只知道通道清單上的編號，名字是 null。/ The owner (number and name); where the lists weren't read, or the server doesn't say yet, only the number the tunnel list has is known and the name is null.
    owner: Value,
    /// 分享給它的群組裡，跟另一個同名的那幾個，編號：這些要寫出編號才分得出來。/ Of the groups it is shared with, those that have the name of another one, by number: these need the number to be told apart.
    twins: Vec<i64>,
}

/// 寫給誰看：人（這台電腦的時區、說得出來的字），或腳本（伺服器的時間、固定的符號）。
/// For whom it is written: people (this computer's time zone, words) or scripts (the server's times, fixed signs).
#[derive(Clone, Copy)]
struct Reader {
    human: bool,
    /// 視窗的寬度。/ How wide the window is.
    columns: usize,
    now: i64,
    /// 沒讀到的寫成什麼。因為少了權限而給人看的時候是空的：整欄都空就不印，下面那一句說了為什麼。
    /// What stands for something that wasn't read. Empty for people who lack the permission: a column that is empty all through isn't printed, and the sentence below says why.
    unknown: &'static str,
}

/// 名單的一列：誰（`--who` 時是哪一條通道）、權限、其他的。/ A row of the list: who (which tunnel, with `--who`), the permission, the rest.
#[derive(Clone, Debug)]
struct Entry {
    first: String,
    off: Option<Off>,
    /// 給人看的字；None = 群組的那一份沒讀到。/ As it is printed; None = the groups' list wasn't read.
    permission: Option<&'static str>,
    /// None = 讀不到帳號和期限。/ None = the accounts and the end can't be read.
    access: Option<Access>,
    via: Option<String>,
    members: Option<u64>,
    note: Vec<String>,
    /// 給人看的，之後還會變的話：從現在起的每一刻，和那時候有什麼（給腳本的寫在備註）。/ For people, where it changes later: every moment from now on, and what there is then (a script finds it in the note).
    ahead: Vec<(String, String)>,
}

pub(super) fn shared_users(tunnel: &str) -> String {
    format!("/tunnels/shared-users/{tunnel}")
}

pub(super) fn group_shares(tunnel: &str) -> String {
    format!("/api/reverse/server/{tunnel}/group-shares")
}

pub(super) fn ls(api: &Api, a: &ShareLs) -> Result<i32> {
    let d = dashboard(api)?;
    let one = a.tunnel.as_deref().map(|raw| tunnel(&d.tunnels, raw)).transpose()?;
    let mine: Vec<&Value> = d.tunnels.iter().filter(|t| manages(t)).collect();
    let who = a.who.as_deref().map(str::trim);
    let about: Vec<&Value> = match (one, who) {
        (Some(t), _) => vec![t],
        // 一個人能用哪幾條，通道清單上就看得到：只細讀那幾條，和不是我的（擁有者可能就是這個人，清單上只有編號）。群組可能一個人都還沒有，每一條都要看。
        // Which tunnels a person can use shows on the tunnel list: only those are read closely, and the ones that aren't mine (their owner may be this very person, and the list has only a number). A group may have nobody in it yet, so every one is.
        (None, Some(who)) if !is_group(who) => mine.iter().copied().filter(|t| t.at("is_owner") != true || of_list(t).iter().any(|u| names_person(who, u))).collect(),
        (None, _) => mine.clone(),
    };
    let label = one.map_or_else(|| ts!("Reading who can use your tunnels").to_string(), |t| tr!("Reading who can use {}", name_of(t)));
    let lists = ui::wait(&label, || read(api, &about, one.is_some() || who.is_some() || a.json || a.members))?;
    // 沒有權限時什麼都看不到的：不是我管的通道，和找一個群組（群組的名單就是要它才讀得到的）。
    // Without the permission there is nothing to see of a tunnel that isn't mine to manage, nor when a group is looked for (their list is what it takes the permission for).
    if let Some(lack) = lists.lack.filter(|_| one.is_some_and(|t| !manages(t)) || who.is_some_and(is_group)) {
        return Err(lack.asked(api));
    }
    shown(api, a, &Asked { tunnels: &d.tunnels, one, mine, who }, lists)
}

/// 問的是什麼：哪一條通道（沒說 = 我管的每一條）、我管的有哪些、要找誰。/ What was asked: which tunnel (none said = every one I manage), the ones I manage, whom to look for.
struct Asked<'a> {
    /// 我看得到的每一條。/ Every tunnel I can see.
    tunnels: &'a [Value],
    one: Option<&'a Value>,
    mine: Vec<&'a Value>,
    who: Option<&'a str>,
}

fn shown(api: &Api, a: &ShareLs, asked: &Asked, lists: Lists) -> Result<i32> {
    let Lists { mut all, lack, unread } = lists;
    let to = Reader::now(lack.is_some());
    if let Some(who) = asked.who {
        all = only_of(who, all);
        who::one_group(who, all.iter().flat_map(|l| l.groups.iter().flatten())).map_err(|why| anyhow!(why))?;
        if all.is_empty() {
            absent(api, asked, who)?;
        }
    }
    if a.json {
        let mut out: Vec<Value> = all.iter().map(Shared::json).collect();
        print_json(&if asked.one.is_some() { out.pop().unwrap_or(Value::Null) } else { Value::Array(out) })?;
    } else if asked.who.is_some() {
        let list = by_tunnel(&all, to);
        if !list.is_empty() {
            print_list(ts!("TUNNEL"), &list, to);
            print_ahead(&list);
        }
    } else if let (Some(t), Some(l)) = (asked.one, all.first()) {
        of_one(asked.tunnels, t, entries(l, a.members, to), l, to);
    } else {
        of_every(&all, asked, a.members, to);
    }
    if let Some(line) = waiting(asked, a.tunnel.as_deref()).filter(|_| !a.json) {
        ui::say(ui::Mark::Warn, &line);
    }
    if !unread.is_empty() {
        ui::say(ui::Mark::Warn, &tr!("Telepy didn't answer for {}, so not everything about them is shown. Try again in a moment.", change::several(&unread)));
    }
    if let Some(lack) = lack {
        ui::say(ui::Mark::Off, &format!("{}\n{}", ts!("Shown without the accounts, the ends and the groups' own rows."), lack.asked(api)));
    }
    Ok(0)
}

/// `--who`：每一條通道只留下點名的那一個（擁有者也算能用）；沒分享給對方的通道不列。找的是群組、而群組的那一份沒讀到的，還留著：不知道不是沒有。
/// `--who`: of each tunnel only the one named is kept (its owner can use it too), and tunnels not shared with them are left out. When a group is looked for and the groups weren't read, the tunnel stays: not known isn't none.
fn only_of(who: &str, all: Vec<Shared>) -> Vec<Shared> {
    let theirs = |mut l: Shared| {
        l.users.retain(|u| names_person(who, u));
        l.groups = l.groups.map(|groups| groups.into_iter().filter(|g| names_group(who, g)).collect());
        l.owner = Some(l.owner).filter(|owner| owner.is_object() && names_person(who, owner)).unwrap_or(Value::Null);
        (l.owner.is_object() || !l.users.is_empty() || l.groups.as_ref().map_or(is_group(who), |g| !g.is_empty())).then_some(l)
    };
    all.into_iter().filter_map(theirs).collect()
}

/// `--who` 的每一列：第一欄是哪一條通道。停用的是那個人的帳號，不是通道，改寫在備註。第二個 = 那是不是我移除得了的分享。
/// The rows of `--who`: the first column is which tunnel. What is disabled is the person's account, not the tunnel, so the note says it. The second = whether it is a share I can take back.
fn by_tunnel(all: &[Shared], to: Reader) -> Vec<(Entry, bool)> {
    let on = |l: &Shared, mut e: Entry| {
        if to.human && matches!(e.off, Some(Off::Disabled)) {
            e.off = None;
            e.note.insert(0, Off::Disabled.note().to_string());
        }
        (Entry { first: name_of(&l.tunnel).to_string(), ..e }, manages(&l.tunnel) && !l.owner.is_object())
    };
    let rows = |l: &Shared| match entries(l, true, to) {
        _ if l.owner.is_object() => vec![Entry::owner()],
        none if none.is_empty() => vec![Entry::unknown()],
        some => some,
    };
    all.iter().flat_map(|l| rows(l).into_iter().map(|e| on(l, e))).collect()
}

/// 一條通道：表格，或說沒分享給任何人。群組沒讀到的時候，只說得出現在沒有別人能用：分享給一個空的群組也是這樣。
/// One tunnel: the table, or that it is shared with nobody. With the groups unread all that is known is that nobody else can use it now: it may be shared with a group nobody is in.
fn of_one(tunnels: &[Value], t: &Value, list: Vec<Entry>, l: &Shared, to: Reader) {
    let name = name_of(t);
    if list.is_empty() {
        ui::say(ui::Mark::Off, &if l.groups.is_none() { tr!("Nobody else can use {name} now.") } else { tr!("{name} isn't shared with anybody.") });
        if manages(t) {
            ui::hint(&tr!("Share it: {} share add {} <username>", choose::telepy(), in_a_command(tunnels, &Device::of(t), None)));
        }
        return;
    }
    let list: Vec<(Entry, bool)> = list.into_iter().map(|e| (e, manages(t))).collect();
    print_list(ts!("WHO"), &list, to);
    let people = ui::count(l.users.len(), noun::PERSON);
    ui::footer(&match l.groups.as_ref().map_or(0, Vec::len) {
        0 => people,
        groups => tr!("{people}, {}", ui::count(groups, noun::GROUP)),
    });
    print_ahead(&list);
}

/// 我管的每一條：一條一列。給人看時，沒分享的只說還有幾條。/ Every tunnel I manage, a row each. For people, the ones shared with nobody are only counted.
fn of_every(all: &[Shared], asked: &Asked, members: bool, to: Reader) {
    if asked.mine.is_empty() {
        ui::say(ui::Mark::Off, ts!("None of the tunnels you can use is yours to share: only a tunnel's owner, or an ADMIN on it, decides who uses it."));
        ui::hint(ts!("telepy share ls <tunnel> shows who uses one of them."));
        return;
    }
    let requests = |l: &Shared| l.tunnel.at("access_requests").as_u64().unwrap_or(0);
    let used = |l: &&Shared| !to.human || in_short(l, false, to, usize::MAX).is_some() || requests(l) > 0;
    let (listed, unused): (Vec<&Shared>, Vec<&Shared>) = all.iter().partition(used);
    let headers = [ts!("TUNNEL"), ts!("SHARED WITH"), ts!("REQUESTS")];
    // 中間那一欄有幾格：視窗扣掉另外兩欄（與欄位之間的空白、最後不寫的一格）。/ The room of the column in the middle: the window without the other two (and the gaps, and the last cell, which stays free).
    let names = listed.iter().map(|l| table::width(name_of(&l.tunnel))).chain([table::width(headers[0])]).max().unwrap_or(0);
    let last = if listed.iter().any(|l| requests(l) > 0) { table::width(headers[2]).saturating_add(2) } else { 0 };
    let room = to.columns.saturating_sub(names.saturating_add(last).saturating_add(3));
    let row = |l: &&Shared| {
        let waiting = Some(requests(l)).filter(|n| !to.human || *n > 0).map(|n| n.to_string());
        vec![name_of(&l.tunnel).to_string(), in_short(l, members, to, room).unwrap_or_else(|| to.none()), waiting.unwrap_or_default()]
    };
    let rows: Vec<Vec<String>> = listed.iter().map(row).collect();
    if !rows.is_empty() {
        print_table_sparing(&headers, &rows, &[], |col, _| if col == 2 { color::WARN } else { color::PLAIN });
        others(unused.len(), to).into_iter().for_each(|line| ui::footer(&line));
    } else {
        ui::say(ui::Mark::Off, if to.lacks() { ts!("Nobody else can use any of the tunnels you manage now.") } else { ts!("None of the tunnels you manage is shared with anybody.") });
        ui::hint(ts!("Share one: telepy share add <tunnel> <username>"));
    }
}

/// 沒列出來的那幾條。沒有權限就看不到群組：說得出來的只有現在沒有別人能用。/ The tunnels that aren't listed. Without the permission the groups don't show, and all that can be said is that nobody else can use them now.
fn others(n: usize, to: Reader) -> Option<String> {
    match (n, to.lacks()) {
        (0, _) => None,
        (1, false) => Some(ts!("1 more is shared with nobody.").to_string()),
        (n, false) => Some(tr!("{n} more are shared with nobody.")),
        (1, true) => Some(ts!("1 more: nobody else can use it now.").to_string()),
        (n, true) => Some(tr!("{n} more: nobody else can use them now.")),
    }
}

/// 有幾個申請在等我決定，和看得到它們的指令；沒有就是 None。/ How many access requests wait for my decision, and the command that shows them; None when there are none.
fn waiting(asked: &Asked, typed: Option<&str>) -> Option<String> {
    let of = |t: &Value| usize::try_from(t.at("access_requests").as_u64().unwrap_or(0)).unwrap_or(0);
    let n = asked.one.map_or_else(|| asked.mine.iter().map(|t| of(t)).fold(0, usize::saturating_add), of);
    let on = asked.one.map(|t| in_a_command(asked.tunnels, &Device::of(t), typed));
    let command = [choose::telepy(), "share".into(), "requests".into()].into_iter().chain(on).collect::<Vec<_>>().join(" ");
    (n > 0 && asked.who.is_none()).then(|| tr!("{n} waiting for you: {command}", n = ui::count(n, noun::REQUEST)))
}

/// 印出名單；給人看的，備註一條一行寫在表格下面。/ Print the list; for people, the notes go below the table, a line each.
fn print_list(first: &str, list: &[(Entry, bool)], to: Reader) {
    let headers = [first, ts!("PERMISSION"), ts!("ACCOUNTS"), ts!("UNTIL"), ts!("VIA"), ts!("MEMBERS"), ts!("NOTE")];
    let rows: Vec<Vec<String>> = list.iter().map(|(e, mine)| cells(e, *mine, to)).collect();
    print_table_sparing(&headers, &rows, &[ts!("MEMBERS")], |col, text| match col {
        1 if text == level(Permission::Admin) || text == owner() => color::BOLD,
        2 if text == ts!("can't sign in") => color::DIM,
        3 if text == ts!("you remove it") || text == ts!("no end") => color::DIM,
        4 | 6 => color::DIM,
        _ => color::PLAIN,
    });
    let room = ui::columns(color::Stream::Out).saturating_sub(1);
    for (e, _) in list.iter().filter(|(e, _)| !e.note.is_empty()) {
        ui::wrap(&format!("{}: {}", e.first.trim(), e.note.join(ts!("; "))), room).iter().for_each(|line| ui::footer(line));
    }
}

/// 之後還會變的，在最下面一個人一組（`--who` 時是一條通道），一刻一列。/ What changes later, at the very end: a group for each person (with `--who`, for each tunnel), a row for every moment.
fn print_ahead(list: &[(Entry, bool)]) {
    let clean = |text: &str| crate::clean::line(text).into_owned();
    let of = |e: &Entry| {
        let mut group = ui::Group::new(&tr!("{name}: what changes later", name = clean(e.first.trim())));
        for (when, what) in &e.ahead {
            group.row(&clean(when), what.as_str());
        }
        group
    };
    let groups: Vec<ui::Group> = list.iter().filter(|(e, _)| !e.ahead.is_empty()).map(|(e, _)| of(e)).collect();
    if !groups.is_empty() {
        out!("\n");
        ui::print(&groups);
    }
}

/// 名單上沒有這個人（或群組）：說沒有分享給對方。名字是打錯的、或現在查不到有沒有這個人，就是錯誤，不能看起來像「沒有」。
/// They are on none of the lists: say that it isn't shared with them. A mistyped name is an error, and so is not being able to look it up now: neither must look like "none".
fn absent(api: &Api, asked: &Asked, who: &str) -> Result<()> {
    let me = myself(api)?;
    if who == me.name {
        bail!(ts!("That is you, and these are the tunnels you manage: --who is for the people you share them with."));
    }
    // 任何一條我管的通道都說得出站上有誰；最好是自己的（別人的那條，擁有者不在名單裡）。沒有權限就查不了。
    // Any tunnel I manage tells who there is on the site, best one of my own (on somebody else's its owner isn't listed). It can't be looked up without the permission.
    let at = asked.one.filter(|t| manages(t)).or_else(|| asked.mine.iter().copied().find(|t| t.at("is_owner") == true)).or(asked.mine.first().copied());
    let known = match at.map(|t| menu::open(api, t, &me).map(|on| on.people)) {
        Some(Err(e)) if Lack::of(&e).is_none() => return Err(e),
        // 分享被關掉的人也看不到站上還有誰。/ Somebody whose sharing is turned off doesn't see who else is on the site either.
        read => read.and_then(Result::ok).filter(|people| !people.less_only),
    };
    let name = match &known {
        Some(all) => all.find(who).map_err(|why| anyhow!(why))?.called(),
        None => format!("'{who}'"),
    };
    let said = match asked.one {
        Some(t) => tr!("{} isn't shared with {name}.", name_of(t)),
        None => tr!("None of the tunnels you manage is shared with {name}."),
    };
    ui::say(ui::Mark::Off, &said);
    if known.is_none() {
        ui::hint(ts!("Whether there is anybody by that name couldn't be checked: look at the spelling."));
    }
    Ok(())
}

/// 讀到的名單：每一條一份，為什麼看不到全部，和哪幾條沒有整個讀到（名稱）。/ The lists as read: one for each tunnel, why not everything shows, and which weren't read as a whole (their names).
struct Lists {
    all: Vec<Shared>,
    lack: Option<Lack>,
    unread: Vec<String>,
}

/// 讀每一條的名單，同時最多問 8 件（[`each`]）。`people` = 每個人的帳號和期限也要；不要的話，人照通道清單上的，只問群組。
/// 先問第一條：沒有權限，其他的也不用問了。
/// Read every tunnel's lists, 8 requests at a time ([`each`]). `people` = each person's accounts and end as well; else the
/// people are the tunnel list's and only the groups are asked for. The first tunnel goes first: without the permission,
/// none of the others needs asking.
fn read(api: &Api, tunnels: &[&Value], people: bool) -> Result<Lists> {
    let of = |t: &&Value| {
        let id = id_text(t);
        people.then(|| shared_users(&id)).into_iter().chain([group_shares(&id)]).collect::<Vec<_>>()
    };
    let ask = |some: &[&Value]| each(&some.iter().flat_map(of).collect::<Vec<_>>(), |path| api.get(path));
    let (first, rest) = tunnels.split_at_checked(1).unwrap_or((tunnels, &[]));
    let mut answers = ask(first);
    if let Some(lack) = answers.iter().flatten().find_map(|r| Lack::of(r.as_ref().err()?)) {
        let all = tunnels.iter().map(|t| Shared { tunnel: (*t).clone(), users: of_list(t), groups: None, owner: owner_of_list(t), twins: Vec::new() }).collect();
        return Ok(Lists { all, lack: Some(lack), unread: Vec::new() });
    }
    answers.extend(ask(rest));
    gather(tunnels, people, answers.into_iter().map(|r| r.unwrap_or_else(|| Err(anyhow!(ts!("Telepy didn't answer; try again in a moment."))))))
}

/// 把回答接回每一條通道（順序跟問的一樣）。只問了一條而沒讀到就是錯誤；問了好幾條的，那一條還在，沒讀到的那一半照通道清單說得出來的。
/// 裡面沒有名單的回答也是沒讀到（[`listed`]）。
/// Put the answers with their tunnels (they come in the order they were asked for). With only one asked for, not reading it is an error; with several, that tunnel stays, and the half that wasn't read goes by what the tunnel list says. An answer without its list in it wasn't read either ([`listed`]).
fn gather(tunnels: &[&Value], people: bool, answers: impl IntoIterator<Item = Result<Value>>) -> Result<Lists> {
    let mut answers = answers.into_iter();
    let mut next = |key: &str| {
        let answer = answers.next().unwrap_or_else(|| Ok(Value::Null))?;
        listed(&answer, key).cloned().map(|list| (list, answer.at("owner").clone()))
    };
    let mut lists = Lists { all: Vec::new(), lack: None, unread: Vec::new() };
    for t in tunnels {
        let users = if people { next("users").map(Some) } else { Ok(None) };
        let groups = next("shares");
        if users.is_err() || groups.is_err() {
            lists.unread.push(name_of(t).to_string());
        }
        let (users, groups) = if tunnels.len() == 1 { (users?, Some(groups?)) } else { (users.unwrap_or(None), groups.ok()) };
        let (users, owner) = users.unwrap_or_else(|| (of_list(t), Value::Null));
        let owner = if owner.is_object() { owner } else { owner_of_list(t) };
        let groups = groups.map(|(shares, _)| shares);
        let twins = twins(groups.as_deref().unwrap_or_default());
        lists.all.push(Shared { tunnel: (*t).clone(), users, groups, owner, twins });
    }
    Ok(lists)
}

/// 通道清單上帶的人，欄位的名字換成名單的。帳號那一欄是 null：沒讀到，那時候期限的 null 也是沒讀到。
/// The people the tunnel list carries, under the lists' field names. The accounts are null: not read, and then a null end isn't known either.
fn of_list(t: &Value) -> Vec<Value> {
    let one = |u: &Value| json!({ "id": u.at("id"), "username": u.at("username"), "is_active": u.at("is_active"), "permission_type": u.at("permission"), "via_group": u.at("via_group"), "allowed_target_usernames": null, "expires_at": null });
    t.at("shared_with").as_array().into_iter().flatten().map(one).collect()
}

/// 通道清單上的擁有者：只有編號。/ The owner as the tunnel list has it: just a number.
fn owner_of_list(t: &Value) -> Value {
    t.at("user").as_i64().map_or(Value::Null, |id| json!({ "id": id, "username": null }))
}

/// 這些群組裡，跟另一個同名的，編號。/ Of these groups, those that have the name of another one, by number.
fn twins(groups: &[Value]) -> Vec<i64> {
    let several = |g: &&Value| groups.iter().filter(|other| other.at("name") == g.at("name")).count() > 1;
    groups.iter().filter(several).filter_map(|g| g.at("group_id").as_i64()).collect()
}

/// `--who` 找的是一個群組。/ Whether `--who` is after a group.
fn is_group(typed: &str) -> bool {
    ["group:", "group-id:"].iter().any(|kind| typed.trim().starts_with(kind))
}

fn names_person(typed: &str, u: &Value) -> bool {
    is_named(typed, who::Kind::Person, u.at("id").as_i64(), s(u, "username"))
}

fn names_group(typed: &str, g: &Value) -> bool {
    is_named(typed, who::Kind::Group, g.at("group_id").as_i64(), s(g, "name"))
}

impl Shared {
    /// 這個人是不是經由這個群組進來的：照編號。通道清單上只有名稱，那時候剛好一個群組叫這個名字才算。
    /// Whether this person comes in through this group: by the number. The tunnel list has only the name, which counts when exactly one group has it.
    fn inside(&self, u: &Value, g: &Value) -> bool {
        let via = u.at("via_group");
        match via.at("group_id").as_i64() {
            Some(id) => g.at("group_id").as_i64() == Some(id),
            None => via.is_object() && via.at("name") == g.at("name") && self.twin(g.at("group_id")).is_none(),
        }
    }

    /// 同名的群組：要看編號才分得出來。/ A group that has the name of another one: its number tells which one it is.
    fn twin(&self, id: &Value) -> Option<String> {
        id.as_i64().filter(|id| self.twins.contains(id)).map(|id| format!("group-id:{id}"))
    }

    /// 一個群組怎麼寫；給人看的，同名的附上編號（給腳本的寫在備註）。/ How a group is written; for people, one of several by that name has its number (a script finds it in the note).
    fn called(&self, name: &str, id: &Value, to: Reader) -> String {
        let name = format!("group:{name}");
        self.twin(id).filter(|_| to.human).map_or_else(|| name.clone(), |number| format!("{name} ({number})"))
    }

    /// 之後的一次改變：那時候有什麼，和換成照另一個群組的話是哪個。/ A later change: what there is then, and which group it is when it is another one's by then.
    fn then(&self, turn: &moments::Turn) -> (String, Option<String>) {
        let what = turn.held.as_ref().map_or_else(|| ts!("no access").to_string(), Access::in_short);
        (what, turn.through.map(|(name, id)| format!("group:{name}{}", self.twin(id).map(|number| format!(" ({number})")).unwrap_or_default())))
    }

    /// 寫成備註的一句：從什麼時候起。/ As a sentence for the note: since when.
    fn as_a_sentence(&self, turn: &moments::Turn, to: Reader) -> String {
        let when = to.at(turn.from);
        match self.then(turn) {
            (what, Some(group)) => tr!("from {when} on, through {group}: {what}"),
            (what, None) => tr!("from {when} on: {what}"),
        }
    }

    /// 給人看的：現在，和之後的每一刻。/ For people: now, and every moment later on.
    fn moment_by_moment(&self, now: Access, turns: &[moments::Turn], to: Reader) -> Vec<(String, String)> {
        let row = |turn: &moments::Turn| {
            let said = match self.then(turn) {
                (what, Some(group)) => tr!("{what} (through {group})"),
                (what, None) => what,
            };
            (to.at(turn.from), said)
        };
        std::iter::once((ts!("now").to_string(), now.bare().in_short())).chain(turns.iter().map(row)).collect()
    }

    /// 給程式讀的：伺服器自己的欄位。/ For programs: the server's own fields.
    fn json(&self) -> Value {
        let t = &self.tunnel;
        json!({ "id": t.at("id"), "name": name_of(t), "can_share": t.at("can_share"), "access_requests": t.at("access_requests"), "owner": self.owner, "users": self.users, "groups": self.groups })
    }
}

/// 擁有者在「權限」那一欄叫什麼。/ What the permission column calls the owner.
fn owner() -> &'static str {
    lang::value::level("owner")
}

impl Entry {
    /// 擁有者：什麼都能做，沒有期限。/ The owner: everything, with no end.
    fn owner() -> Entry {
        Entry { permission: Some(owner()), access: Some(Access { permission: Permission::Admin, ..Access::NOTHING }), ..Entry::unknown() }
    }

    /// 群組的那一份沒讀到：給了什麼不知道。/ The groups' list wasn't read: what is given isn't known.
    fn unknown() -> Entry {
        Entry { first: String::new(), off: None, permission: None, access: None, via: None, members: None, note: Vec::new(), ahead: Vec::new() }
    }
}

impl Reader {
    /// `lack` = 少了權限，有些欄位本來就讀不到。/ `lack` = the permission is missing, so some columns can't be read to begin with.
    fn now(lack: bool) -> Reader {
        let human = ui::human();
        Reader { human, columns: ui::columns(color::Stream::Out), now: now(), unknown: if human && lack { "" } else { "?" } }
    }

    /// 少了權限而給人看的：下面有一句話說為什麼。/ For people who lack the permission: a sentence below says why.
    fn lacks(self) -> bool {
        self.unknown.is_empty()
    }

    /// 一格裡的時刻。/ A moment inside a cell.
    fn at(self, iso: &str) -> String {
        if self.human { access::short_moment(iso, access::MINUTES) } else { iso.to_string() }
    }

    /// 沒有的東西。/ What isn't there.
    fn none(self) -> String {
        if self.human { String::new() } else { "-".into() }
    }
}

/// 名單的每一列：有自己設定的人、群組，`members` 時每個群組後面接著經由它進來的人。讀不到群組的時候，經由群組來的人自己一列。
/// The rows: people with settings of their own, then the groups, each followed (with `members`) by who comes in through
/// it. Where the groups can't be read, whoever comes through one has a row of their own.
fn entries(shared: &Shared, members: bool, to: Reader) -> Vec<Entry> {
    let (own, through): (Vec<&Value>, Vec<&Value>) = shared.users.iter().partition(|u| u.at("via_group").is_null());
    let groups = shared.groups.as_deref().unwrap_or_default();
    let mut out: Vec<Entry> = own.into_iter().filter_map(|u| person(u, shared, to)).collect();
    for g in groups {
        out.extend(group(g, shared, to));
        if members {
            let inside = through.iter().filter(|u| shared.inside(u, g)).filter_map(|u| person(u, shared, to));
            // 給人看的縮排在群組下面，就不用再寫一次經由哪個。/ For people they stand indented under the group, which says through which one.
            out.extend(inside.map(|e| if to.human { Entry { first: format!("  {}", e.first), via: None, ..e } } else { e }));
        }
    }
    // 對不上是哪個群組的（讀不到、兩份名單之間剛改過，或只知道名稱而有兩個都叫這個）：能用的人一個都不能漏。
    // Those that go with none of the groups (not readable, changed between the two lists, or known only by a name that two of them have): nobody who can use the tunnel may be missing.
    out.extend(through.into_iter().filter(|u| !groups.iter().any(|g| shared.inside(u, g))).filter_map(|u| person(u, shared, to)));
    out
}

fn person(u: &Value, shared: &Shared, to: Reader) -> Option<Entry> {
    let has = Access::of(u)?.while_so(u);
    let off = Off::of(u);
    let via = u.at("via_group");
    let mut note = off_note(off, to);
    note.extend(shared.twin(via.at("group_id")).filter(|_| !to.human));
    // 給腳本的那一格只有帳號的名字：暫時的在這裡說到什麼時候。/ A script's cell has the accounts' bare names: a temporary one says here until when.
    let soon: Vec<(String, Option<String>)> = has.accounts.iter().filter(|(_, until)| until.is_some()).cloned().collect();
    if !to.human && has.permission != Permission::Admin && !soon.is_empty() {
        note.push(access::names(&soon, |at| to.at(at)));
    }
    // 權限那一格說的只有現在的：提高的到什麼時候，寫在這裡。/ The cell of the permission says only what it is now: until when a raised one lasts is told here.
    let cells = Access { raised: None, ..has.clone() };
    let untold = moments::untold(u, &cells);
    // 給人看的，有要說的就把每一刻都列出來，那幾格說過的也在裡面：一條時間順著看，不必自己拼。
    // For people, where there is something to tell every moment is listed, those the cells say as well: one line of time to read along, nothing to piece together.
    let ahead = if to.human && !untold.is_empty() { shared.moment_by_moment(cells, &moments::turns(u), to) } else { Vec::new() };
    note.extend(untold.iter().filter(|_| !to.human).map(|turn| shared.as_a_sentence(turn, to)));
    let read = u.at("allowed_target_usernames").is_array();
    let via = via.at("name").as_str().map(|name| shared.called(name, via.at("group_id"), to));
    Some(Entry { first: s(u, "username").to_string(), off, permission: Some(level(has.permission)), access: read.then_some(has), via, members: None, note, ahead })
}

/// 給腳本的，名字那一格只有名字：不管用的原因寫在備註。/ A script's name cell has the bare name: why it isn't in force is said in the note.
fn off_note(off: Option<Off>, to: Reader) -> Vec<String> {
    off.filter(|_| !to.human).map(|off| off.note().to_string()).into_iter().collect()
}

/// 一個群組的那一列。/ A group's row.
fn group(g: &Value, shared: &Shared, to: Reader) -> Option<Entry> {
    let has = Access::of(g)?;
    let some = |key: &str| Some(g.at(key).as_u64().unwrap_or(0)).filter(|n| *n > 0);
    let off = Off::of(g);
    let mut note = off_note(off, to);
    note.extend(shared.twin(g.at("group_id")).filter(|_| !to.human));
    note.extend(some("direct").map(|n| tr!("{n} with settings of their own")));
    note.extend(some("elsewhere").map(|n| tr!("{n} through another group")));
    Some(Entry { first: shared.called(s(g, "name"), g.at("group_id"), to), off, permission: Some(level(has.permission)), access: Some(has), via: None, members: g.at("members").as_u64(), note, ahead: Vec::new() })
}

/// 一列的每一格；`mine` = 這條通道的分享是我管的。/ A row's cells; `mine` = its sharing is mine to manage.
fn cells(e: &Entry, mine: bool, to: Reader) -> Vec<String> {
    let unknown = || to.unknown.to_string();
    let (accounts, until) = e.access.as_ref().map_or_else(|| (unknown(), unknown()), |a| (accounts_cell(a, to), until_cell(a, mine, to)));
    let permission = e.permission.map_or_else(unknown, str::to_string);
    let text = |v: Option<String>| v.unwrap_or_else(|| to.none());
    // 給人看的：狀態跟在名字後面，備註在表格下面（[`print_list`]），視窗再窄也不會被切掉。/ For people the state follows the name and the notes go below the table ([`print_list`]), where no window is too narrow for them.
    let note = Some(e.note.join(ts!("; "))).filter(|n| !to.human && !n.is_empty());
    let first = e.off.filter(|_| to.human).map_or_else(|| e.first.clone(), |off| off.after(&e.first));
    vec![first, permission, accounts, until, text(e.via.clone()), text(e.members.map(|n| n.to_string())), text(note)]
}

fn accounts_cell(a: &Access, to: Reader) -> String {
    match (a.permission, a.accounts.is_empty()) {
        _ if to.human => a.sign_in(|at| to.at(at)),
        (Permission::Admin, _) => "*".into(),
        (_, true) => "-".into(),
        (_, false) => a.accounts.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(","),
    }
}

fn until_cell(a: &Access, mine: bool, to: Reader) -> String {
    match (&a.until, to.human) {
        // 寫得下多少就寫多少，不切一半：哪一天、幾點、還有多久。/ As much as there is room for, never half of it: the day, the time, how far off it is.
        (Some(at), true) => match to.columns {
            0..=71 => access::short_moment(at, "%Y-%m-%d"),
            72..=99 => access::short_moment(at, access::MINUTES),
            _ => ui::moment(at, to.now),
        },
        (Some(at), false) => at.clone(),
        (None, false) => "never".into(),
        (None, true) if mine => ts!("you remove it").into(),
        (None, true) => ts!("no end").into(),
    }
}

/// 一條通道寫成一格：分享給哪些群組、哪些人；給人看的寫到 `room` 格，其餘的說還有幾個。沒分享給任何人是 None。
/// 群組的那一份沒讀到：說得出來的後面再寫「不知道」，因為名單上看不出有沒有一個人都還沒有的群組。
/// A tunnel in one cell: which groups and people it is shared with; for people as many as `room` cells hold, and how many more. None = nobody.
/// With the groups unread, "not known" stands behind what can be told: a group that has nobody in it yet wouldn't show.
fn in_short(shared: &Shared, members: bool, to: Reader, room: usize) -> Option<String> {
    let via = |u: &Value| u.at("via_group").at("name").as_str().map(str::to_string);
    let inside = |through: &dyn Fn(&Value) -> bool| -> Vec<String> { shared.users.iter().filter(|u| members && through(u)).map(|u| s(u, "username").to_string()).collect() };
    let with = |name: String, inside: Vec<String>| match (to.human, inside.is_empty()) {
        (true, false) => vec![format!("{name} ({})", inside.join(ts!(", ")))],
        _ => std::iter::once(name).chain(inside).collect(),
    };
    let mut all: Vec<String> = Vec::new();
    for g in shared.groups.iter().flatten() {
        let name = shared.called(s(g, "name"), g.at("group_id"), to);
        let inside = inside(&|u| shared.inside(u, g));
        match Off::of(g).filter(|_| to.human) {
            Some(off) => all.push(off.after(&name)),
            // 不展開的，給人看時說有幾個人。/ Not listed by name: for people, how many they are.
            None if to.human && inside.is_empty() => all.push(format!("{name} ({})", ui::count(usize::try_from(g.at("members").as_u64().unwrap_or(0)).unwrap_or(0), noun::PERSON))),
            None => all.extend(with(name, inside)),
        }
    }
    // 讀不到群組：從人那邊看得到有哪些。/ The groups can't be read: which there are shows from the people.
    let mut seen: Vec<String> = Vec::new();
    for group in shared.users.iter().filter(|_| shared.groups.is_none()).filter_map(via) {
        if !seen.contains(&group) {
            all.extend(with(format!("group:{group}"), inside(&|u| via(u).as_ref() == Some(&group))));
            seen.push(group);
        }
    }
    // 群組讀到了、卻對不上是哪一個的人，展開成員時也不能漏。/ With the groups read, somebody who goes with none of them may not be missing where the members are listed.
    let lost = |u: &Value| members && shared.groups.as_ref().is_some_and(|groups| !groups.iter().any(|g| shared.inside(u, g)));
    let own = shared.users.iter().filter(|u| via(u).is_none() || lost(u));
    all.extend(own.map(|u| Off::of(u).filter(|_| to.human).map_or_else(|| s(u, "username").to_string(), |off| off.after(s(u, "username")))));
    all.extend(shared.groups.is_none().then(|| to.unknown.to_string()).filter(|unknown| !unknown.is_empty()));
    if all.is_empty() {
        return None;
    }
    if !to.human {
        return Some(all.join(","));
    }
    let shown = |n: usize| {
        let list = all.iter().take(n).map(String::as_str).collect::<Vec<_>>().join(ts!(", "));
        match all.len().saturating_sub(n) {
            0 => list,
            more => tr!("{list} and {more} more"),
        }
    };
    Some((1..=all.len()).rev().map(shown).find(|text| table::width(text) <= room).unwrap_or_else(|| shown(1)))
}

/// `--who` 指的是不是這一筆：一字不差的名字，或編號。/ Whether `--who` names this one: the exact name, or the number.
fn is_named(typed: &str, kind: who::Kind, id: Option<i64>, name: &str) -> bool {
    let typed = typed.trim();
    let (number, prefix) = match kind {
        who::Kind::Person => ("user-id:", ""),
        who::Kind::Group => ("group-id:", "group:"),
    };
    match typed.strip_prefix(number) {
        Some(n) => id.is_some() && n.parse().ok() == id,
        None => typed.strip_prefix(prefix) == Some(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    const SCRIPT: Reader = Reader { human: false, columns: 80, now: 0, unknown: "?" };
    /// 都在很久以後：今天的時刻只寫幾點，寫法會跟著日子變。/ Both far off: a moment of today is written as the time alone, so what is written would change with the day.
    const NOON: &str = "2126-12-25T04:00:00Z";
    const NIGHT: &str = "2126-12-25T12:00:00Z";

    fn people() -> Reader {
        Reader { human: true, columns: 80, now: table::parse_iso("2026-12-25T08:00:00Z").unwrap(), unknown: "?" }
    }

    /// 伺服器對一條通道的兩份回答：四個人（一個停用、一個暫時提高、一個只從群組來）、兩個群組（一個暫停中）。
    /// The server's two answers for one tunnel: four people (one disabled, one raised for a while, one only through a group), two groups (one paused).
    fn nas() -> Shared {
        let person = |id: i64, name: &str, level: &str, accounts: Value, more: Value| {
            let mut v = json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": true, "permission_type": level, "shared_at": "2026-12-01T00:00:00Z", "expires_at": null, "permission_until": null, "base_permission": null, "allowed_target_usernames": accounts, "via_group": null, "after_end": null });
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let pi = json!([{ "id": 1, "username": "pi", "until": null }]);
        let ops = json!({ "group_share_id": 31, "group_id": 11, "name": "ops" });
        let admin = json!({ "permission_type": "admin", "every_account": true, "accounts": [], "expires_at": null, "group": "ops", "group_id": 11, "personal": false, "owner": null });
        let group = |id: i64, name: &str, level: &str, members: u64, more: Value| {
            let mut v = json!({ "id": id, "group_id": id - 20, "name": name, "kind": "org", "owner": null, "active": true, "synced": false, "members": members, "member_names": ["erin"], "through": members, "direct": 0, "elsewhere": 0, "permission_type": level, "expires_at": null, "allowed_target_usernames": [] });
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        Shared {
            tunnel: json!({ "id": 4, "host_friendly_name": "nas", "can_share": true, "access_requests": 1 }),
            users: vec![
                person(7, "alice", "view", pi.clone(), json!({})),
                person(8, "carol", "edit", json!([]), json!({ "expires_at": "2026-12-31T15:59:00Z", "is_active": false, "after_end": admin })),
                person(9, "dave", "admin", json!([{ "id": 1, "username": "pi", "until": null }, { "id": 2, "username": "root", "until": NIGHT }]), json!({ "permission_until": NOON, "base_permission": "view" })),
                person(10, "erin", "admin", json!([]), json!({ "via_group": ops })),
            ],
            groups: Some(vec![group(31, "ops", "admin", 5, json!({ "through": 2, "direct": 2, "elsewhere": 1 })), group(34, "night-shift", "view", 1, json!({ "kind": "personal", "owner": "heidi", "active": false, "through": 0, "allowed_target_usernames": pi }))]),
            owner: json!({ "id": 2, "username": "me" }),
            twins: Vec::new(),
        }
    }

    /// 沒有 `tunnels:share`：通道清單上帶的那幾樣。/ Without `tunnels:share`: what the tunnel list carries.
    fn little() -> Shared {
        let user = |id: i64, name: &str, level: &str, via: Value| json!({ "id": id, "username": name, "permission_type": level, "is_active": true, "via_group": via });
        Shared { users: vec![user(7, "alice", "view", Value::Null), user(10, "erin", "admin", json!({ "name": "ops" }))], groups: None, ..nas() }
    }

    fn table(shared: &Shared, members: bool, to: Reader) -> Vec<String> {
        entries(shared, members, to).iter().map(|e| cells(e, true, to).join(" | ")).collect()
    }

    /// 有申請在等：說幾個、哪個指令看得到。只問一條通道就只算那一條；找一個人的時候不說。
    /// Requests that wait: how many, and the command that shows them. Asked about one tunnel only that one counts; nothing is said while somebody is looked for.
    #[test]
    fn what_waits_is_told_with_the_command_that_shows_it() {
        let _said = Speaking::now(Lang::En);
        let tunnel = |id: i64, name: &str, waits: i64| json!({ "id": id, "host_friendly_name": name, "can_share": true, "access_requests": waits });
        let all = [tunnel(4, "nas", 1), tunnel(5, "web 01", 2), tunnel(6, "quiet", 0), tunnel(7, "-odd", 1)];
        let cases = [
            (None, None, None, Some("4 access requests waiting for you: telepy share requests")),
            (Some(0), Some("nas"), None, Some("1 access request waiting for you: telepy share requests nas")),
            (Some(1), Some("web 01"), None, Some("2 access requests waiting for you: telepy share requests 'web 01'")),
            (Some(3), Some("7"), None, Some("1 access request waiting for you: telepy share requests 7")),
            (Some(2), Some("quiet"), None, None),
            (None, None, Some("bob"), None),
        ];
        for (one, typed, who, says) in cases {
            let asked = Asked { tunnels: &all, one: one.map(|i: usize| &all[i]), mine: all.iter().collect(), who };
            assert_eq!(waiting(&asked, typed).as_deref(), says, "{typed:?} {who:?}");
        }
    }

    /// 給腳本的：一人或一群組一列，欄位固定，時間和符號都是伺服器的；讀不到的是 `?`，沒有的是 `-`，「每一個帳號」是 `*`。
    /// For scripts: a line per person or group, fixed columns, the server's own times; `?` = can't be read, `-` = none, `*` = every account.
    #[test]
    fn a_script_gets_a_line_for_each_person_and_group() {
        let mine = [
            "alice | view | pi | never | - | - | -",
            "carol | edit | - | 2026-12-31T15:59:00Z | - | - | account disabled; from 2026-12-31T15:59:00Z on, through group:ops: admin, every account",
            "dave | admin | * | never | - | - | from 2126-12-25T04:00:00Z on: view, pi, root; from 2126-12-25T12:00:00Z on: view, pi",
            "group:ops | admin | * | never | - | 5 | 2 with settings of their own; 1 through another group",
            "group:night-shift | view | pi | never | - | 1 | paused",
        ];
        assert_eq!(table(&nas(), false, SCRIPT), mine);
        // 展開成員：從群組來的人也各一列，跟在那個群組後面；有自己設定的還是只有自己那一列。/ With the members: who comes in through a group gets a line too, after the group; those with settings of their own still have just that one.
        let mut all = mine.to_vec();
        all.insert(4, "erin | admin | * | never | group:ops | - | -");
        assert_eq!(table(&nas(), true, SCRIPT), all);
        // 沒有權限：每個人一列，看得到經由哪個群組。/ Without the permission: a line per person, and through which group.
        assert_eq!(table(&little(), false, SCRIPT), ["alice | view | ? | ? | - | - | -", "erin | admin | ? | ? | group:ops | - | -"]);
    }

    /// 給人看的一列印出來的全部：每一格、表格下面的備註、之後的每一刻。/ All that is printed of a row for people: its cells, the note below the table, and every moment later on.
    fn printed(e: &Entry, mine: bool, to: Reader) -> String {
        let ahead: String = e.ahead.iter().map(|(when, what)| format!(" / {when}: {what}")).collect();
        format!("{} || {}{ahead}", cells(e, mine, to).join(" | "), e.note.join(ts!("; ")))
    }

    /// 給人看的，三種語言：狀態跟在名字後面，備註和之後的每一刻在表格下面（這裡接在每一列後面）。/ For people, in the three languages: the state follows the name, the notes and every moment later on go below the table (here after each row).
    #[test]
    fn people_read_words() {
        let rows = |lang, mine, to: Reader| -> Vec<String> {
            let _said = Speaking::now(lang);
            entries(&nas(), true, to).iter().map(|e| printed(e, mine, to)).collect()
        };
        let said = rows(Lang::En, true, people());
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        let dave = format!("dave | admin | every account | you remove it |  |  |  ||  / now: admin, every account / {}: view, pi, root / {}: view, pi", at(NOON), at(NIGHT));
        assert_eq!(
            [&said[0], &said[2], &said[3], &said[4], &said[5]],
            [
                "alice | view | pi | you remove it |  |  |  || ",
                dave.as_str(),
                "group:ops | admin | every account | you remove it |  | 5 |  || 2 with settings of their own; 1 through another group",
                "  erin | admin | every account | you remove it |  |  |  || ",
                "group:night-shift (paused) | view | pi | you remove it |  | 1 |  || ",
            ]
        );
        // 期限寫多少看視窗多寬：哪一天、幾點、還有多久。/ How much of an end is written goes by the window: the day, the time, how far off it is.
        let day = |columns| rows(Lang::En, true, Reader { columns, ..people() })[1].split(" | ").nth(3).unwrap().to_string();
        assert!(said[1].starts_with("carol (disabled) | edit | can't sign in | ") && said[1].ends_with(&format!(" |  |  |  ||  / now: edit, can't sign in / {}: admin, every account (through group:ops)", at("2026-12-31T15:59:00Z"))), "{}", said[1]);
        let (narrow, usual, wide) = (day(60), day(80), day(100));
        assert!(narrow.len() == 10 && usual.starts_with(&format!("{narrow} ")) && usual.len() == 16 && wide == format!("{usual} (in 6 days)"), "{narrow} / {usual} / {wide}");
        // 不是我管的，不說「你移除」。/ On a tunnel I don't manage it isn't "you" who removes it.
        assert_eq!(rows(Lang::En, false, people())[0], "alice | view | pi | no end |  |  |  || ");
        assert_eq!(rows(Lang::ZhTw, true, people())[0], "alice | 檢視 | pi | 直到你移除 |  |  |  || ");
        assert_eq!(rows(Lang::Ja, true, people())[3], "group:ops | 管理 | すべてのアカウント | 取り消すまで |  | 5 |  || 2 人は個別の設定あり、1 人は別のグループ経由");
        assert!(rows(Lang::ZhTw, true, people())[2].ends_with(&format!(" ||  / 現在: 管理，每一個帳號 / {}: 檢視，pi、root / {}: 檢視，pi", at(NOON), at(NIGHT))), "{}", rows(Lang::ZhTw, true, people())[2]);
        assert!(rows(Lang::Ja, true, people())[1].ends_with(&format!(" / {}: 管理、すべてのアカウント（group:ops 経由）", at("2026-12-31T15:59:00Z"))), "{}", rows(Lang::Ja, true, people())[1]);
        // 暫時的帳號：給人看的寫在那一格裡，給腳本的那一格只有名字，到什麼時候寫在備註。那之後的樣子兩種都看得出來了，不再說一次。
        // A temporary account: people read its end in that cell; a script's cell has the bare names, and the note says until when. What comes after it shows from either, and isn't told once more.
        let mut lent = nas();
        lent.users[2]["permission_type"] = json!("view");
        let dave = |to| cells(&entries(&lent, false, to)[2], true, to);
        assert_eq!(dave(people())[2], format!("pi, root (until {})", at(NIGHT)));
        assert_eq!(dave(SCRIPT), ["dave", "view", "pi,root", "never", "-", "-", "root (until 2126-12-25T12:00:00Z)"]);
        // 少了權限，每一列都讀不到的欄位空著（整欄都空，表格就不印那一欄）；只有這一條沒回答的寫 `?`。
        // For lack of the permission, what no row can have is left empty (a column that is empty all through isn't printed); where just this one had no answer it is `?`.
        for (unknown, cell) in [("", " |  |  | "), ("?", " | ? | ? | ")] {
            let to = Reader { unknown, ..people() };
            assert_eq!(table(&little(), false, to), [format!("alice | view{cell} |  | "), format!("erin | admin{cell}group:ops |  | ")]);
        }
    }

    /// 每條通道一行：群組在前，再來是有自己設定的人；給人看的放不下就說還有幾個，不切斷名字。/ A line per tunnel: groups first, then the people with settings of their own; for people, what has no room is counted and no name is cut.
    #[test]
    fn a_tunnel_in_one_line() {
        let _said = Speaking::now(Lang::En);
        let many = Shared { users: (0..9).map(|i| json!({ "id": i, "username": format!("u{i}"), "permission_type": "view", "is_active": true, "via_group": null })).collect(), groups: Some(vec![]), ..nas() };
        for (list, members, to, room, want) in [
            (&nas(), false, people(), 90, "group:ops (5 people), group:night-shift (paused), alice, carol (disabled), dave"),
            (&nas(), true, people(), 90, "group:ops (erin), group:night-shift (paused), alice, carol (disabled), dave"),
            (&nas(), false, people(), 60, "group:ops (5 people), group:night-shift (paused) and 3 more"),
            (&nas(), false, people(), 5, "group:ops (5 people) and 4 more"),
            (&nas(), false, SCRIPT, 5, "group:ops,group:night-shift,alice,carol,dave"),
            (&nas(), true, SCRIPT, 5, "group:ops,erin,group:night-shift,alice,carol,dave"),
            // 沒讀到群組：說得出來的後面寫「不知道」；少了權限而給人看的，下面那一句已經說了。/ The groups weren't read: "not known" behind what can be told, save for people who lack the permission, whom the sentence below tells.
            (&little(), false, people(), 90, "group:ops, alice, ?"),
            (&little(), false, Reader { unknown: "", ..people() }, 90, "group:ops, alice"),
            (&little(), true, Reader { unknown: "", ..people() }, 90, "group:ops (erin), alice"),
            (&little(), true, SCRIPT, 90, "group:ops,erin,alice,?"),
            (&many, false, people(), 34, "u0, u1, u2, u3, u4, u5, u6, u7, u8"),
            (&many, false, people(), 33, "u0, u1, u2, u3, u4, u5 and 3 more"),
        ] {
            assert_eq!(in_short(list, members, to, room).as_deref(), Some(want), "{room}");
        }
        assert_eq!(in_short(&Shared { users: vec![], groups: Some(vec![]), ..nas() }, false, people(), 90), None);
        // 沒列出來的那幾條：沒有權限就看不到群組，不說「沒有分享」。/ The ones that aren't listed: without the permission the groups don't show, so it doesn't say they aren't shared.
        let little = Reader { unknown: "", ..people() };
        assert_eq!([0, 1, 3].map(|n| others(n, people())), [None, Some("1 more is shared with nobody.".to_string()), Some("3 more are shared with nobody.".into())]);
        assert_eq!([0, 1, 3].map(|n| others(n, little)), [None, Some("1 more: nobody else can use it now.".to_string()), Some("3 more: nobody else can use them now.".into())]);
    }

    /// 同名的兩個群組分得出是哪一個；`--who` 要寫編號，不把兩個混成一個。擁有者是查的那個人的話，照實說，不說「不能用」。
    /// Two groups of one name can be told apart, and `--who` wants a number instead of taking both for one. When the one asked about is the owner, that is said, never that they can't use it.
    #[test]
    fn whose_row_it_is_can_be_told() {
        let _said = Speaking::now(Lang::En);
        let mut two = nas();
        let mut other = two.groups.as_ref().unwrap()[1].clone();
        other["name"] = json!("ops");
        two.groups.as_mut().unwrap()[1] = other;
        two.twins = twins(two.groups.as_deref().unwrap());
        assert_eq!(two.twins, [11, 14]);
        // 經由它的人，和自己的結束之後照它的人，也說得出是哪一個；`--who` 只留下那個人時也是。/ So can which one somebody has it through, or will have it through once their own is over; also when `--who` leaves only that person.
        let bob = |who: &str, to| by_tunnel(&only_of(who, vec![two.clone()]), to).iter().map(|(e, mine)| printed(e, *mine, to)).collect::<Vec<_>>();
        assert_eq!(bob("erin", people()), ["nas | admin | every account | you remove it | group:ops (group-id:11) |  |  || "]);
        assert_eq!(bob("erin", SCRIPT), ["nas | admin | * | never | group:ops | - | group-id:11 || group-id:11"]);
        let ends = access::short_moment("2026-12-31T15:59:00Z", access::MINUTES);
        assert!(bob("carol", people())[0].ends_with(&format!(" || account disabled / now: edit, can't sign in / {ends}: admin, every account (through group:ops (group-id:11))")), "{:?}", bob("carol", people()));
        let first = |to| entries(&two, false, to)[3..].iter().map(|e| cells(e, true, to)).map(|c| (c[0].clone(), c[6].clone())).collect::<Vec<_>>();
        assert_eq!(first(people()), [("group:ops (group-id:11)".to_string(), String::new()), ("group:ops (group-id:14) (paused)".into(), String::new())]);
        assert_eq!(first(SCRIPT), [("group:ops".to_string(), "group-id:11; 2 with settings of their own; 1 through another group".to_string()), ("group:ops".into(), "paused; group-id:14".into())]);
        assert_eq!(in_short(&two, false, people(), 110).unwrap(), "group:ops (group-id:11) (5 people), group:ops (group-id:14) (paused), alice, carol (disabled), dave");
        let shares = |who: &str, l: &Shared| only_of(who, vec![l.clone()]).iter().flat_map(|l| l.groups.clone().unwrap()).collect::<Vec<_>>();
        assert_eq!(
            who::one_group("group:ops", shares("group:ops", &two).iter()).unwrap_err(),
            "'group:ops' could be any of these. Write the number instead of the name:\n  group:ops (5 people; kept by the admins)   group-id:11\n  group:ops (1 person; heidi made it)   group-id:14"
        );
        // 同一個群組在兩條通道上，不是兩個。/ One group on two tunnels is not two of them.
        assert_eq!(who::one_group("group:ops", shares("group:ops", &nas()).iter().chain(&shares("group:ops", &nas()))), Ok(()));
        assert_eq!(who::one_group("group-id:14", shares("group-id:14", &two).iter()), Ok(()));
        let rows = |who: &str, to| by_tunnel(&only_of(who, vec![nas()]), to).iter().map(|(e, mine)| cells(e, *mine, to).join(" | ")).collect::<Vec<_>>();
        assert_eq!((rows("me", SCRIPT), rows("user-id:2", SCRIPT)), (vec!["nas | owner | * | never | - | - | -".to_string()], vec!["nas | owner | * | never | - | - | -".into()]));
        assert_eq!(rows("me", people()), ["nas | owner | every account | no end |  |  | "]);
        assert_eq!(rows("alice", SCRIPT), ["nas | view | pi | never | - | - | -"]);
        assert!(rows("nobody", SCRIPT).is_empty() && only_of("", vec![Shared { owner: Value::Null, ..nas() }]).is_empty());
    }

    /// 暫時提高的權限之後回到哪裡，只在那時候分享還在的話才說。/ Where a permission raised for a while goes back to is told only when the share is still there by then.
    #[test]
    fn a_raise_that_outlives_the_share_goes_back_to_nothing() {
        let _said = Speaking::now(Lang::En);
        for (ends, raised, note) in [(NIGHT, NOON, "from 2126-12-25T04:00:00Z on: view, pi, root"), (NOON, NIGHT, "-"), (NOON, NOON, "-")] {
            let mut l = nas();
            l.users[2]["expires_at"] = json!(ends);
            l.users[2]["permission_until"] = json!(raised);
            assert_eq!(cells(&entries(&l, false, SCRIPT)[2], true, SCRIPT)[6], note, "{ends} {raised}");
        }
    }

    /// 一列到什麼時候就不是那樣了，和那之後的每一次改變：自己的到期；經由好幾個群組的，先到期的那一個，再來是最後一個；中間斷過的，說什麼時候才又進得來。
    /// Until when a row is so, and every change that comes then: its own end; with several groups behind it, the first of them to end and then the last; and where there is a gap, when they are in again.
    #[test]
    fn a_row_says_until_when_it_is_so_and_what_comes_then() {
        let _said = Speaking::now(Lang::En);
        let (first, second) = ("2126-12-25T04:00:00Z", "2126-12-31T15:59:00Z");
        let leads = |from: Option<&str>| json!({ "permission_type": "view", "every_account": false, "accounts": [], "expires_at": null, "group": "leads", "group_id": 12, "personal": false, "owner": null, "more": false, "from": from });
        let (own, ops) = (Value::Null, json!({ "group_share_id": 31, "group_id": 11, "name": "ops" }));
        for (what, via, ends, after, until, note) in [
            ("nothing after its end", &own, Some(first), Value::Null, first, "-"),
            ("the group's at once", &own, Some(first), leads(None), first, "from 2126-12-25T04:00:00Z on, through group:leads: view, can't sign in"),
            ("the group's only later", &own, Some(first), leads(Some(second)), first, "from 2126-12-31T15:59:00Z on, through group:leads: view, can't sign in"),
            ("the first of several groups ends", &ops, None, leads(Some(first)), first, "from 2126-12-25T04:00:00Z on, through group:leads: view, can't sign in"),
            ("and the last of them later", &ops, Some(second), leads(Some(first)), first, "from 2126-12-25T04:00:00Z on, through group:leads: view, can't sign in; from 2126-12-31T15:59:00Z on: no access"),
            ("the last of them ends", &ops, Some(second), Value::Null, second, "-"),
        ] {
            let row = json!({ "id": 7, "username": "alice", "is_active": true, "permission_type": "edit", "allowed_target_usernames": [], "expires_at": ends, "via_group": via, "after_end": after });
            let cells = cells(&entries(&Shared { users: vec![row], groups: Some(vec![]), ..nas() }, true, SCRIPT)[0], true, SCRIPT);
            assert_eq!((cells[3].as_str(), cells[6].as_str()), (until, note), "{what}");
        }
        // 伺服器列得出每一次的話，一次一句，不是只有最近的那一次。/ From a server that lists them, one sentence for each and not just the nearest.
        let (pi, third) = (json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"], "group": null, "group_id": null }), "2127-01-31T15:59:00Z");
        let row = json!({
            "id": 7, "username": "alice", "is_active": true, "permission_type": "admin", "permission_until": first, "base_permission": "view", "allowed_target_usernames": [{ "id": 1, "username": "pi", "until": null }], "expires_at": second,
            "via_group": null, "after_end": leads(None), "ahead": [{ "from": first, "held": pi }, { "from": second, "held": leads(None) }, { "from": third, "held": null }],
        });
        let of = |row: Value, to| entries(&Shared { users: vec![row], groups: Some(vec![]), ..nas() }, true, to).remove(0);
        assert_eq!(cells(&of(row.clone(), SCRIPT), true, SCRIPT)[6], "from 2126-12-25T04:00:00Z on: view, pi; from 2126-12-31T15:59:00Z on, through group:leads: view, can't sign in; from 2127-01-31T15:59:00Z on: no access");
        // 給人看的，有要說的就從現在起每一刻都在，那幾格已經說了的也在；沒有就什麼都不多說。
        // For people, where there is something to tell every moment is there from now on, those the cells say as well; else nothing more is said.
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        let raised = |ends: &str, ahead: Value| {
            let mut row = row.clone();
            (row["expires_at"], row["after_end"], row["ahead"]) = (json!(ends), Value::Null, ahead);
            printed(&of(row, people()), true, people())
        };
        let own = format!(" ||  / now: admin, every account / {}: view, pi / {}: no access", at(first), at(second));
        assert!(raised(second, json!([{ "from": first, "held": pi }, { "from": second, "held": null }])).ends_with(&own), "{}", raised(second, json!([])));
        assert!(raised(first, json!([{ "from": first, "held": null }])).ends_with(" || "));
    }

    /// 有一份沒讀到：那條通道還在，說得出來的照說（人、權限、經由哪個群組），其他的是「不知道」，不是「沒有」；是哪幾條說得出來。
    /// `--who` 找的是群組、而群組的那一份沒讀到，那一條也還在。
    /// One of the two lists wasn't read: the tunnel is still there with what can be said (who, the permission, through which
    /// group), and the rest is "not known" rather than "none"; which tunnels it is about can be told. With `--who` naming a group and the groups unread, that tunnel stays too.
    #[test]
    fn what_was_not_read_is_unknown_and_not_none() {
        let _said = Speaking::now(Lang::En);
        let all = nas();
        let listed = |id: i64, name: &str, with: &[(&str, &str, Value)]| {
            let with: Vec<Value> = with.iter().enumerate().map(|(i, (who, level, via))| json!({ "id": i, "username": who, "permission": level, "is_active": true, "via_group": via })).collect();
            json!({ "id": id, "host_friendly_name": name, "can_share": true, "user": 2, "shared_with": with })
        };
        // 通道清單上只有群組的名稱，沒有編號。/ The tunnel list has a group's name and not its number.
        let some = [("alice", "view", Value::Null), ("erin", "admin", json!({ "name": "ops" }))];
        let (nas, web, lab, spare) = (listed(4, "nas", &some), listed(5, "web", &some), listed(6, "lab", &some), listed(7, "spare", &[]));
        let users = || Ok(json!({ "users": [all.users[0].clone(), all.users[3].clone()] }));
        let groups = || Ok(json!({ "shares": [all.groups.as_ref().unwrap()[0].clone()] }));
        let nothing = || Ok(json!({ "users": [], "shares": [] }));
        let unread = || Err(anyhow!("no answer"));
        let lists = || gather(&[&nas, &web, &lab, &spare], true, [users(), groups(), unread(), groups(), users(), unread(), nothing(), unread()]).unwrap();
        assert_eq!(lists().unread, ["web", "lab", "spare"]);
        let ops = "group:ops | admin | * | never | - | 5 | 2 with settings of their own; 1 through another group";
        let rows: Vec<(Value, bool, Vec<String>)> = lists().all.iter().map(|l| (l.json()["name"].clone(), l.json()["groups"].is_null(), table(l, false, SCRIPT))).collect();
        assert_eq!(
            rows,
            [
                (json!("nas"), false, vec!["alice | view | pi | never | - | - | -".to_string(), ops.into()]),
                (json!("web"), false, vec!["alice | view | ? | ? | - | - | -".into(), ops.into()]),
                (json!("lab"), true, vec!["alice | view | pi | never | - | - | -".into(), "erin | admin | * | never | group:ops | - | -".into()]),
                (json!("spare"), true, vec![]),
            ]
        );
        // 一條一列：不知道的不寫成「沒有」。/ A row per tunnel: what isn't known isn't written as "none".
        assert_eq!(lists().all.iter().map(|l| in_short(l, false, SCRIPT, 90)).collect::<Vec<_>>(), [Some("group:ops,alice".to_string()), Some("group:ops,alice".into()), Some("group:ops,alice,?".into()), Some("?".into())]);
        // 給程式讀的：沒讀到的帳號是 null，不是少一個欄位。/ For programs: accounts that weren't read are null, not a missing field.
        let unknown = lists().all[1].json();
        assert_eq!((unknown["users"][0].get("allowed_target_usernames"), &unknown["owner"]), (Some(&Value::Null), &json!({ "id": 2, "username": null })));
        // 擁有者只知道編號：用編號找得到，用名字找不到的不說成有。/ Of the owner only the number is known: found by that, and a name that can't be told isn't said to be theirs.
        let owned = |who: &str| by_tunnel(&only_of(who, lists().all), SCRIPT).iter().map(|(e, mine)| cells(e, *mine, SCRIPT).join(" | ")).collect::<Vec<_>>();
        assert_eq!(owned("user-id:2")[1], "web | owner | * | never | - | - | -");
        assert!(owned("me").is_empty());
        // 展開成員：只知道群組名稱的人，剛好一個群組叫這個名字才放在它下面；兩個都叫這個名字就自己一列。
        // With the members: somebody whose group is known only by name stands under it when exactly one group has that name; with two of them, on a line by themselves.
        assert_eq!(table(&lists().all[1], true, SCRIPT), ["alice | view | ? | ? | - | - | -".to_string(), ops.into(), "erin | admin | ? | ? | group:ops | - | -".into()]);
        let mut two = lists().all[1].clone();
        let mut other = two.groups.as_ref().unwrap()[0].clone();
        other["group_id"] = json!(14);
        two.groups.as_mut().unwrap().push(other);
        two.twins = twins(two.groups.as_deref().unwrap());
        let by_name = table(&two, true, SCRIPT);
        assert_eq!((by_name.len(), by_name[3].as_str()), (4, "erin | admin | ? | ? | group:ops | - | -"));
        assert_eq!(in_short(&two, true, SCRIPT, 90).unwrap(), "group:ops,group:ops,alice,erin");
        for (who, want) in [
            ("alice", &["nas | view | pi | never | - | - | -", "web | view | ? | ? | - | - | -", "lab | view | pi | never | - | - | -"][..]),
            ("group:ops", &["nas | admin | * | never | - | 5 | 2 with settings of their own; 1 through another group", "web | admin | * | never | - | 5 | 2 with settings of their own; 1 through another group", "lab | ? | ? | ? | - | - | -", "spare | ? | ? | ? | - | - | -"]),
        ] {
            let rows: Vec<String> = by_tunnel(&only_of(who, lists().all), SCRIPT).iter().map(|(e, mine)| cells(e, *mine, SCRIPT).join(" | ")).collect();
            assert_eq!(rows, want, "{who}");
        }
        // 只問了一條：直接說沒有回答。/ Only one was asked about: it just says there was no answer.
        assert!(gather(&[&nas], true, [users(), unread()]).is_err());
        // 裡面沒有名單的回答（代理回的、伺服器出錯）也是沒讀到，不是沒有人。/ An answer without its list in it (from a proxy, or a server gone wrong) wasn't read either; it doesn't mean nobody.
        for odd in [json!({}), json!({ "users": null }), json!("Service restarting")] {
            let some = gather(&[&nas, &web], true, [Ok(odd.clone()), groups(), users(), Ok(odd.clone())]).unwrap();
            assert_eq!((some.unread, table(&some.all[0], false, SCRIPT)[0].as_str(), some.all[1].groups.is_none()), (vec!["nas".to_string(), "web".into()], "alice | view | ? | ? | - | - | -", true), "{odd}");
            let e = gather(&[&nas], true, [Ok(odd.clone()), groups()]).err().unwrap();
            assert_eq!(e.to_string(), "Telepy's answer made no sense (there is no \"users\" in it); try again in a moment.", "{odd}");
        }
    }

    /// `--who` 只認一字不差的名字，或編號。/ `--who` takes the exact name only, or a number.
    #[test]
    fn who_is_matched_to_the_letter() {
        use who::Kind::{Group, Person};
        for (typed, kind, id, name, yes) in [
            ("alice", Person, Some(7), "alice", true),
            (" alice ", Person, Some(7), "alice", true),
            ("Alice", Person, Some(7), "alice", false),
            ("ops", Group, Some(11), "ops", false),
            ("group:ops", Group, Some(11), "ops", true),
            ("group:ops", Person, Some(11), "ops", false),
            ("user-id:7", Person, Some(7), "alice", true),
            ("user-id:7", Group, Some(7), "seven", false),
            ("group-id:11", Group, Some(11), "ops", true),
            ("group-id:11", Group, None, "ops", false),
            ("group-id:ops", Group, None, "ops", false),
        ] {
            assert_eq!(is_named(typed, kind, id, name), yes, "{typed} {kind:?} {name}");
        }
    }
}
