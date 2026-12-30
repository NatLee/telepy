//! `telepy share group edit`、`group rm`：加人、拿掉人、改名、刪除一個群組。哪些通道分享給它，指令上看不出來，所以群組有分享通道時都先說
//! 每一個人在每一條通道上會怎麼變、還會牽動誰，再問一次。作法跟分享的改動一樣（`change.rs`）：會改到誰由伺服器說，照看過的那一份做，
//! 有人先改了就重讀、重說。說過要加誰、拿掉誰之後，名單重讀幾次都是同樣的人。
//! `telepy share group edit` and `group rm`: adding people, taking them out, renaming and deleting a group. Which tunnels are
//! shared with it can't be seen in the command, so whenever some are, it is told first how each person changes on each
//! tunnel and who else does, and asked about once. It goes the way of the changes of a share (`change.rs`): the server says
//! whom it reaches, it is done by what was seen, and when somebody was faster it is read and told again. Who comes in and
//! who goes out stays the same however often the lists are read.

use super::change::{self, Change, Did, Line, Live, Making, Next, Question, Request, Stale, Statement, Told};
use super::group::{self, Groups, Mine};
use super::who::{Off, Who};
use super::*;
use crate::pick::{self, Cell, List, Row, Step, Words};

const EDIT: [&str; 3] = ["share", "group", "edit"];
const RM: [&str; 3] = ["share", "group", "rm"];

pub(super) fn edit(api: Api, a: &GroupEdit) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    let written = !a.add.is_empty() || !a.remove.is_empty() || a.name.is_some();
    if !how.someone && (a.group.is_none() || !written) {
        let (telepy, group) = (choose::telepy(), a.group.as_deref().map(choose::shell_word));
        let what = match group {
            Some(group) => tr!("Say what to change: {telepy} share group edit {group} --add <username> (or --remove <username>, or --name <new name>)"),
            None => tr!("Say which group, and what to change: {telepy} share group edit <group> --add <username> (or --remove <username>, or --name <new name>)"),
        };
        return Err(unsaid(&what, a.yes || a.json).into());
    }
    let name = a.name.as_deref().map(group::to_call_it).transpose()?;
    let (api, me, d) = ready(api, how.someone)?;
    let hands = Live { api: &api, how: &how };
    let mut tunnels = d.tunnels;
    loop {
        let groups = Groups::read(&api, &tunnels, &me)?;
        let mut at = Reading::of(tunnels, groups, a.group.as_deref(), &EDIT, ts!("change which group?"))?;
        if let Some(name) = name {
            return rename(&api, &at, a, name);
        }
        let mut editing = Editing { api: &api, how: &how, typed: a, delta: None, printed: false, making: Making::of(&hands, &me.name) };
        match change::rounds(&mut at, |at| at.again(&api, &me), |at| editing.round(at))? {
            Some(code) => return Ok(code),
            None if a.group.is_none() => tunnels = at.tunnels,
            None => return Err(pick::Cancelled.into()),
        }
    }
}

pub(super) fn rm(api: Api, a: &GroupRm) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    if !how.someone && a.group.is_none() {
        return Err(unsaid(&tr!("Say which group: {} share group rm <group>", choose::telepy()), a.yes || a.json).into());
    }
    let (api, me, d) = ready(api, how.someone)?;
    let hands = Live { api: &api, how: &how };
    let groups = Groups::read(&api, &d.tunnels, &me)?;
    let mut at = Reading::of(d.tunnels, groups, a.group.as_deref(), &RM, ts!("delete which group?"))?;
    let mut deleting = Deleting { api: &api, how: &how, typed: a, printed: false, making: Making::of(&hands, &me.name) };
    change::rounds(&mut at, |at| at.again(&api, &me), |at| deleting.round(at))?.ok_or_else(|| pick::Cancelled.into())
}

/// 少說了什麼；`quiet` = 自己說了不要問（`--yes`、`--json`）。在終端機上而沒有人可以問，就是因為用的是 token。
/// What was left unsaid; `quiet` = it was said not to ask (`--yes`, `--json`). On a terminal with nobody to ask otherwise, that is because a token is used.
fn unsaid(what: &str, quiet: bool) -> Unsaid {
    let list = tr!("Your groups: {}", group::see());
    let token = (!quiet && pick::may_ask(false)).then(|| ts!("With --token or TELEPY_TOKEN nothing is asked.").to_string());
    Unsaid([what.to_string(), list].into_iter().chain(token).collect::<Vec<_>>().join("\n"))
}

/// 最後讀到的：我的通道、我的群組，和要動的是哪一個。/ What was read last: my tunnels, my groups, and which one it is about.
struct Reading {
    tunnels: Vec<Value>,
    groups: Groups,
    id: i64,
    name: String,
}

impl Reading {
    /// 打在指令上的那一個，或從選單選。/ The one typed on the command line, or picked from a menu.
    fn of(tunnels: Vec<Value>, groups: Groups, typed: Option<&str>, path: &[&str], which: &str) -> Result<Reading> {
        let group = match typed {
            Some(raw) => groups.find(raw).map_err(|why| anyhow!(why))?,
            None => group::pick(&groups, path, which)?,
        };
        let (id, name) = (group.id, group.name.clone());
        Ok(Reading { tunnels, groups, id, name })
    }

    /// 全部重讀一次，同一個群組（照編號）。/ All of it read again, for the same group (by its number).
    fn again(&self, api: &Api, me: &Me) -> Result<Reading> {
        let tunnels = dashboard(api)?.tunnels;
        let groups = Groups::read(api, &tunnels, me)?;
        Ok(Reading { tunnels, groups, id: self.id, name: self.name.clone() })
    }

    fn group(&self) -> Result<&Mine> {
        self.groups.mine.iter().find(|g| g.id == self.id).ok_or_else(|| anyhow!(tr!("{} is no longer one of your groups, so nothing was done.", self.name)))
    }

    /// 編號是這個的通道叫什麼。/ What the tunnel of this number is called.
    fn called(&self, id: i64) -> String {
        self.tunnels.iter().find(|t| t.at("id") == id).map_or_else(|| format!("#{id}"), |t| name_of(t).to_string())
    }

    /// 印出來的那一行裡怎麼寫這個群組：打過的照打的寫，除非它在某種 shell 裡會變成別的意思。/ How the printed line names this group: as it was typed, unless that means something else in one of the shells.
    fn spelled(&self, group: &Mine, typed: Option<&str>) -> String {
        typed.filter(|text| super::who::plain(text)).map_or_else(|| self.groups.written(group), str::to_string)
    }

    /// 印出來的那一行：選的群組，接上 `more`。/ The printed line: the group that was picked, then `more`.
    fn say_line(&self, group: &Mine, path: &[&str], typed: Option<&str>, more: Vec<String>) {
        let words: Vec<choose::Said> = std::iter::once(self.spelled(group, typed)).chain(more).map(choose::Said::Word).collect();
        choose::say_line(&[], path, typed, &words);
    }

    /// 有誰因此少了東西、而裝置現在沒連上：金鑰還在上面。/ Where somebody has less by this and the device isn't connected now: their keys are still on it.
    fn offline(&self, told: &Told) -> Vec<String> {
        self.tunnels.iter().filter_map(|t| change::offline(t, &told.only(t), None)).collect()
    }

    /// 這些人各在哪一條通道上怎麼變，變得一樣的寫在一起。`head` = 那一行怎麼開始（第二個 = 他們什麼都沒變）。
    /// How these people change on each tunnel, those who change alike in one line. `head` = how the line begins (the second = nothing changes for them).
    fn moves(told: &Told, names: Vec<String>, head: impl Fn(&str, bool) -> String) -> Vec<Line> {
        let mut all: Vec<Alike> = Vec::new();
        for name in names {
            let how = told.on_each(&name);
            match all.iter_mut().find(|alike| alike.how == how) {
                Some(alike) => alike.names.push(name),
                None => all.push(Alike { names: vec![name], how }),
            }
        }
        let line = |Alike { names, how }: Alike| {
            Line::of(names, |who| std::iter::once(head(who, how.is_empty())).chain(how.iter().map(|(tunnel, what)| format!("  {}", tr!("{}: {what}", tunnel)))).collect::<Vec<_>>().join("\n"))
        };
        all.into_iter().map(line).collect()
    }

    /// 沒點名、也會跟著變的人，和跟著失效的 token。/ Those who weren't named and change along, and the tokens that end with it.
    fn others(&self, told: &Told) -> Vec<Line> {
        let rest = Self::moves(told, told.who(false), |names, _| tr!("Others change with it: {names}"));
        rest.into_iter().chain(told.ending_on(|id| self.called(id))).collect()
    }
}

/// 變得一樣的人，和他們在每一條通道上怎麼變 (通道, 從什麼到什麼)。/ People who change alike, and how on each tunnel: (the tunnel, from what to what).
struct Alike {
    names: Vec<String>,
    how: Vec<(String, String)>,
}

/// 誰進來、誰出去。/ Who comes in, and who goes out.
#[derive(Clone, Debug, Default, PartialEq)]
struct Delta {
    add: Vec<Who>,
    remove: Vec<Who>,
}

impl Delta {
    /// 照打的名字。打錯的一次全說；同一個人不能又加又拿掉。/ By the names as typed. All that are wrong are told at once; nobody can be both added and taken out.
    fn typed(groups: &Groups, a: &GroupEdit) -> Result<Delta> {
        // 加不了人的時候看不到別人，找不到不是打錯：先說為什麼。/ While nobody can be added nobody else is seen, and not finding them is no typing mistake: why comes first.
        if !a.add.is_empty() {
            groups.may_add()?;
        }
        groups.persons(&[a.add.as_slice(), a.remove.as_slice()].concat())?;
        let (add, remove) = (groups.newcomers(&a.add)?, groups.persons(&a.remove)?);
        if let Some(both) = add.iter().find(|who| remove.iter().any(|out| out.id == who.id)) {
            return Err(Unsaid(tr!("{} is written after both --add and --remove.", both.text())).into());
        }
        Ok(Delta { add, remove })
    }

    /// 清單上勾好之後：多勾的加進來，取消勾選的拿掉。/ After the list: those ticked in addition come in, those no longer ticked go out.
    fn ticked(group: &Mine, all: &[&Who], chosen: &[usize]) -> Delta {
        let mut delta = Delta::default();
        for (at, who) in all.iter().enumerate() {
            match (group.has(who.id), chosen.contains(&at)) {
                (false, true) => delta.add.push((*who).clone()),
                (true, false) => delta.remove.push((*who).clone()),
                _ => {}
            }
        }
        delta
    }

    /// 接在指令後面的旗標。/ The flags that go behind the command.
    fn flags(&self, groups: &Groups) -> Vec<String> {
        let one = |flag: &str, who: &Who| [flag.to_string(), groups.people.written(who)];
        self.add.iter().flat_map(|who| one("--add", who)).chain(self.remove.iter().flat_map(|who| one("--remove", who))).collect()
    }
}

/// 一個 `group edit` 做到哪裡了；名單重讀幾次都是同一個。/ How far a `group edit` has got: one and the same however often the lists are read.
struct Editing<'a> {
    api: &'a Api,
    how: &'a How,
    typed: &'a GroupEdit,
    /// 誰進來、誰出去：打的，或勾的。/ Who comes in and who goes out, as typed or as ticked.
    delta: Option<Delta>,
    /// 等於選了什麼的那一行說過了。/ The line that says what was picked has been printed.
    printed: bool,
    making: Making<'a>,
}

impl Editing<'_> {
    fn round(&mut self, at: &Reading) -> Result<Next<i32>> {
        let (group, a) = (at.group()?, self.typed);
        let picks = a.add.is_empty() && a.remove.is_empty();
        let delta = match self.delta.take() {
            Some(delta) => delta,
            None if !picks => Delta::typed(&at.groups, a)?,
            None => match tick(&at.groups, group, if a.group.is_none() { ts!("back") } else { ts!("cancel") }, &self.api.server)? {
                Some(delta) => delta,
                None => return Ok(Next::Back),
            },
        };
        self.delta = Some(delta.clone());
        let moving = Moving::of(at, group, &delta);
        if moving.add.is_empty() && moving.remove.is_empty() {
            return moving.nothing(a.json).map(Next::Done);
        }
        let see = group::see();
        let change = Change { on: group.into(), request: &moving.request(), doing: &tr!("Changing who is in {}", group.name), see: &see };
        let asks = |told: &Told, stale: Option<Stale>| {
            // 照打的那一行跟問題一起：看了那一份名單之後才印。/ The line to type comes with the question: only once these lists are known to hold.
            if (picks || a.group.is_none()) && !std::mem::replace(&mut self.printed, true) {
                at.say_line(group, &EDIT, a.group.as_deref(), if picks { delta.flags(&at.groups) } else { Vec::new() });
            }
            moving.question(told, stale, a.yes)
        };
        let made = self.making.make(&change, |told| moving.statement(told), asks)?;
        let Some(made) = made else { return Ok(self.making.again()) };
        made.said(self.api, group, self.how.json, |did| change::done(moving.done(did))).map(Next::Done)
    }
}

/// 這一個群組，照最後讀到的名單：真的要加的、真的要拿掉的，和本來就那樣的。/ This group by the lists read last: who really comes in, who really goes out, and who was so already.
struct Moving<'a> {
    at: &'a Reading,
    group: &'a Mine,
    add: Vec<&'a Who>,
    remove: Vec<&'a Who>,
    /// 要加的，本來就在裡面；要拿掉的，本來就不在。/ To be added and in it already; to be taken out and not in it.
    already: Vec<&'a Who>,
    absent: Vec<&'a Who>,
}

impl<'a> Moving<'a> {
    fn of(at: &'a Reading, group: &'a Mine, delta: &'a Delta) -> Moving<'a> {
        let (already, add) = delta.add.iter().partition(|who| group.has(who.id));
        let (remove, absent) = delta.remove.iter().partition(|who| group.has(who.id));
        Moving { at, group, add, remove, already, absent }
    }

    fn request(&self) -> Request {
        let ids = |some: &[&Who]| some.iter().map(|who| who.id).collect::<Vec<_>>();
        Request { method: Method::POST, path: format!("/api/user/groups/{}/members", self.group.id), body: Some(json!({ "add": ids(&self.add), "remove": ids(&self.remove) })) }
    }

    /// 誰會怎麼變：加進來的、拿掉的、沒點名的，一行一群人；最後是哪幾條通道上它現在不算數。/ Who changes and how: those who come in, those who go out, and those who weren't named, a line for each set of people; last, on which tunnels it doesn't count now.
    fn lines(&self, told: &Told) -> Vec<Line> {
        let add = Reading::moves(told, names(&self.add), |who, same| if same { tr!("add {who}: nothing changes for them") } else { tr!("add {who}") });
        let remove = Reading::moves(told, names(&self.remove), |who, same| if same { tr!("remove {who}: nothing changes for them") } else { tr!("remove {who}") });
        let paused = self.group.paused();
        let paused = (!paused.is_empty()).then(|| tr!("Paused on {}: nobody gets anything there through {} now. A group you made counts only where you own the tunnel, or are an ADMIN on it directly or through a group the admins keep.", paused.join(ts!(", ")), self.group.name).into());
        add.into_iter().chain(remove).chain(self.at.others(told)).chain(paused).collect()
    }

    fn statement(&self, told: &Told) -> Statement {
        Statement { others: self.lines(told), kept: told.kept(), ..Statement::default() }
    }

    /// 有通道分享給它：名單上有，或伺服器說會有人變（分享比名單新）。/ Whether a tunnel is shared with it: the lists have one, or the server says that somebody changes (a share newer than the lists).
    fn shared(&self, told: &Told) -> bool {
        self.group.shares().next().is_some() || told.touches()
    }

    /// 要先問的：有通道分享給它，或說過的不算數了。/ What is asked first: when a tunnel is shared with it, or what was said no longer counts.
    fn question(&self, told: &Told, stale: Option<Stale>, yes: bool) -> Option<Question> {
        if yes || (stale.is_none() && !self.shared(told)) {
            return None;
        }
        let heading = stale.map_or_else(|| tr!("{} will change like this:", self.group.name), |why| why.heading().to_string());
        Some(Question { lines: std::iter::once(heading).chain(change::texts(self.lines(told))).collect(), ask: ts!("Apply it?").to_string(), flag: "--yes" })
    }

    /// 本來就那樣的，說一聲。/ Those who were so already are mentioned.
    fn notes(&self) -> impl Iterator<Item = String> + '_ {
        let name = &self.group.name;
        let already = (!self.already.is_empty()).then(|| tr!("In {name} already: {}", change::several(&names(&self.already))));
        let absent = (!self.absent.is_empty()).then(|| tr!("Not in {name}: {}", change::several(&names(&self.absent))));
        already.into_iter().chain(absent)
    }

    fn nothing(&self, json: bool) -> Result<i32> {
        if json {
            return print_json(&json!({ "done": false, "changes": [], "tokens": [] })).map(|_| 0);
        }
        ui::say(ui::Mark::Off, &tr!("Nothing to change in {}.", self.group.name));
        self.notes().for_each(|line| ui::hint(&line));
        Ok(0)
    }

    fn done(&self, did: &Did) -> Vec<String> {
        let (name, added, gone) = (&self.group.name, change::several(&names(&self.add)), change::several(&names(&self.remove)));
        let first = match (self.add.is_empty(), self.remove.is_empty()) {
            (false, true) => tr!("Added {added} to {name}"),
            (true, _) => tr!("Took {gone} out of {name}"),
            (false, false) => tr!("Added {added} to {name}, and took {gone} out"),
        };
        let shared = self.shared(&did.told);
        let told = if did.asked || !shared { Vec::new() } else { self.lines(&did.told) };
        let how = (!shared && !self.at.groups.less_only()).then(|| group::nothing_shared(&self.at.groups, self.group));
        std::iter::once(first).chain(change::texts(told)).chain(self.at.offline(&did.told)).chain(how).chain(self.notes()).collect()
    }
}

fn names(some: &[&Who]) -> Vec<String> {
    some.iter().map(|who| who.name.clone()).collect()
}

/// 誰可以在這個群組裡：已經在的在前面，其他照名稱。一個都沒有的話說是為什麼。/ Who can be in this group: those who are in it first, the others by name. When there is nobody at all, why.
fn listed_for<'a>(groups: &'a Groups, group: &Mine) -> Result<Vec<&'a Who>> {
    let can = |who: &&Who| group.has(who.id) || (groups.can_add && Off::of(&who.entry).is_none());
    let mut all: Vec<&Who> = groups.people.all().iter().filter(can).collect();
    if all.is_empty() {
        groups.may_add()?;
        bail!(ts!("There is nobody else on this Telepy yet."));
    }
    all.sort_by_key(|who| (!group.has(who.id), who.name.to_lowercase()));
    Ok(all)
}

/// 清單上面先說的：為什麼在這裡加不了人（拿掉都可以）。/ What is said above the list: why nobody can be added here (taking out always works).
fn beforehand(groups: &Groups, group: &Mine, server: &str) -> Option<String> {
    let web = || tr!("Adding somebody works only in the web app, because {} asks for a confirmation first: {server}/tunnels/groups", group.asks.join(ts!(", ")));
    groups.cannot_add().map(str::to_string).or_else(|| (!group.asks.is_empty()).then(web))
}

/// 勾選清單的一列：名字、email（也打得到，編號也是）、停用了沒有。/ A row of the list to tick: the name, the email (which can be typed too, as can the number), and whether the account is disabled.
fn row(who: &Who) -> Row {
    let (email, note) = (s(&who.entry, "email"), Off::of(&who.entry).map(Off::note).unwrap_or_default());
    let cell = |text: &str| Cell { text: text.to_string(), style: color::DIM, right: false };
    Row { name: who.name.clone(), cells: vec![cell(email), cell(note)], also: vec![email.to_string()], unseen: vec![who.by_number()], enabled: true, ..Row::default() }
}

/// 所有人的勾選清單，已經在裡面的勾好了；None = 按了 Esc。/ The list of everybody to tick, with those who are in it ticked; None = Esc.
fn tick(groups: &Groups, group: &Mine, esc: &'static str, server: &str) -> Result<Option<Delta>> {
    let all = listed_for(groups, group)?;
    if let Some(why) = beforehand(groups, group, server) {
        ui::hint(&why);
    }
    let mut list = list_of(groups, group, &all).esc(esc);
    match pick::run(&mut list)? {
        Step::Chose => Ok(Some(Delta::ticked(group, &all, &list.chosen()))),
        Step::Back => Ok(None),
        _ => Err(pick::Cancelled.into()),
    }
}

/// 上面那份勾選清單。打的字先照指令上指名的讀法：認得、但不能在裡面的，空白鍵不會勾到別人。
/// The list of the above. What is typed is first read as a command names somebody: for one who is known and can't be in it, Space ticks nobody else.
fn list_of(groups: &Groups, group: &Mine, all: &[&Who]) -> List {
    let words = Words { title: format!("telepy {} › {} › {}", EDIT.join(" "), group.name, ts!("who is in it?")), hint: ts!("type a name or an email"), enter: ts!("go on"), noun: noun::PERSON, none_enabled: "" };
    let inside: Vec<usize> = all.iter().enumerate().filter(|(_, who)| group.has(who.id)).map(|(at, _)| at).collect();
    let (people, those) = (groups.people.clone(), all.iter().map(|who| who.id).collect::<Vec<_>>());
    List::new(words, all.iter().map(|who| row(who)).collect()).several().ticked(&inside).or_none().read_as(move |typed| people.in_menu(typed, |who| those.iter().position(|id| *id == who.id)))
}

fn rename(api: &Api, at: &Reading, a: &GroupEdit, new: &str) -> Result<i32> {
    let group = at.group()?;
    if a.group.is_none() {
        at.say_line(group, &EDIT, None, Vec::new());
    }
    group::taken(&at.groups, new, Some(group.id))?;
    if new == group.name {
        if a.json {
            return print_json(&json!({ "done": false, "group": group.entry })).map(|_| 0);
        }
        ui::say(ui::Mark::Off, &tr!("It is called {new} already."));
        return Ok(0);
    }
    let answer = ui::wait(&tr!("Renaming {}", group.name), || api.json(Method::PATCH, &format!("/api/user/groups/{}", group.id), Some(&json!({ "name": new })))).map_err(|e| change::unsure(e, &group::see()))?;
    let now = at.renamed(&answer)?;
    let named = now.group()?;
    if a.json {
        return print_json(&json!({ "done": true, "group": named.entry })).map(|_| 0);
    }
    change::done(new_name((&at.groups, group), (&now.groups, named)));
    Ok(0)
}

/// 改好了：現在叫什麼，和哪些指令要跟著改。/ It is renamed: what it is called now, and which commands have to follow.
fn new_name(before: (&Groups, &Mine), after: (&Groups, &Mine)) -> Vec<String> {
    let (was, is) = (before.0.as_who(before.1), after.0.as_who(after.1));
    let commands = (was != is).then(|| tr!("Commands that say {was} have to say {is} from now on."));
    std::iter::once(tr!("Renamed {} to {}", before.1.name, after.1.name)).chain(commands).collect()
}

impl Reading {
    /// 改完名字之後的同一份。/ The same once it has its new name.
    fn renamed(&self, answer: &Value) -> Result<Reading> {
        Ok(Reading { tunnels: self.tunnels.clone(), groups: self.groups.now(answer, &self.tunnels)?, id: self.id, name: self.name.clone() })
    }
}

/// 一個 `group rm` 做到哪裡了；名單重讀幾次都是同一個。/ How far a `group rm` has got: one and the same however often the lists are read.
struct Deleting<'a> {
    api: &'a Api,
    how: &'a How,
    typed: &'a GroupRm,
    printed: bool,
    making: Making<'a>,
}

impl Deleting<'_> {
    fn round(&mut self, at: &Reading) -> Result<Next<i32>> {
        let (group, a) = (at.group()?, self.typed);
        let without = Without { at, group, picked: a.group.is_none() };
        let request = Request { method: Method::DELETE, path: format!("/api/user/groups/{}", group.id), body: None };
        let see = group::see();
        let change = Change { on: group.into(), request: &request, doing: &tr!("Deleting the group {}", group.name), see: &see };
        let asks = |told: &Told, stale: Option<Stale>| {
            if without.picked && !std::mem::replace(&mut self.printed, true) {
                at.say_line(group, &RM, None, Vec::new());
            }
            without.question(told, stale, a.yes)
        };
        let made = self.making.make(&change, |told| Statement { others: without.lines(told), kept: told.kept(), ..Statement::default() }, asks)?;
        let Some(made) = made else { return Ok(self.making.again()) };
        made.said(self.api, group, self.how.json, |did| change::done(without.done(did))).map(Next::Done)
    }
}

/// 沒有了這個群組之後，照最後讀到的名單。/ How it is without this group, by the lists read last.
struct Without<'a> {
    at: &'a Reading,
    group: &'a Mine,
    /// 從選單選的：一定要問一次。/ Picked from a menu: it is asked about in any case.
    picked: bool,
}

impl Without<'_> {
    /// 誰會失去什麼：裡面的人，和沒點名的。/ Who loses what: the people in it, and those who weren't named.
    fn lines(&self, told: &Told) -> Vec<Line> {
        let seen = told.who(true).into_iter().filter(|name| !told.on_each(name).is_empty()).collect();
        Reading::moves(told, seen, |who, _| tr!("{}:", who)).into_iter().chain(self.at.others(told)).collect()
    }

    fn question(&self, told: &Told, stale: Option<Stale>, yes: bool) -> Option<Question> {
        let (name, lines) = (&self.group.name, self.lines(told));
        if yes || (stale.is_none() && !self.picked && lines.is_empty()) {
            return None;
        }
        let nobody = lines.is_empty().then(|| tr!("Nobody gets anything through {name} now, so nothing changes for anybody."));
        let heading = match stale {
            Some(why) => Some(why.heading().to_string()),
            None => nobody.is_none().then(|| tr!("Without {name}, its people lose what they have through it:")),
        };
        Some(Question { lines: heading.into_iter().chain(nobody).chain(change::texts(lines)).collect(), ask: tr!("Delete {name}?"), flag: "--yes" })
    }

    fn done(&self, did: &Did) -> Vec<String> {
        let told = if did.asked { Vec::new() } else { self.lines(&did.told) };
        std::iter::once(tr!("Deleted the group {}", self.group.name)).chain(change::texts(told)).chain(self.at.offline(&did.told)).chain(self.again()).collect()
    }

    /// 怎麼再建一個一樣的：人，和要再分享給它一次的通道。停用了的加不進去。/ How to make the same again: the people, and the tunnels to share with it once more. Somebody whose account is disabled can't be added.
    fn again(&self) -> Vec<String> {
        let people = &self.at.groups.people;
        let (off, there): (Vec<&Who>, Vec<&Who>) = people.all().iter().filter(|who| self.group.has(who.id)).partition(|who| Off::of(&who.entry).is_some());
        let tunnels: Vec<String> = self.group.shares().filter_map(|share| share.at("tunnel_name").as_str()).map(str::to_string).collect();
        if there.is_empty() && tunnels.is_empty() {
            return Vec::new();
        }
        if self.at.groups.less_only() {
            return vec![ts!("You can't make it again yourself: sharing is turned off for your account").to_string()];
        }
        // 名稱在某種 shell 裡、或在指令裡會變成別的意思：留給人自己取。/ A name that means something else in one of the shells, or in a command, is left for the person to choose.
        let name = if super::who::plain(&self.group.name) && !group::odd(&self.group.name) { choose::shell_word(&self.group.name) } else { ts!("<name>").to_string() };
        let words: Vec<String> = std::iter::once(name).chain(there.iter().map(|who| people.typed(who))).collect();
        let make = tr!("To make it again: {} share group add {}", choose::telepy(), words.join(" "));
        let left = (!off.is_empty()).then(|| tr!("Left out there, because their accounts are disabled: {}", change::several(&names(&off))));
        let share = (!tunnels.is_empty()).then(|| tr!("Then these tunnels have to be shared with it again: {}", tunnels.join(ts!(", "))));
        std::iter::once(make).chain(left).chain(share).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::group::tests::{group as made, groups, only, person, share, tunnels};
    use super::*;
    use crate::lang::{Lang, Speaking};

    fn reading(id: i64) -> Reading {
        let groups = groups(true);
        let name = groups.mine.iter().find(|g| g.id == id).unwrap().name.clone();
        Reading { tunnels: tunnels(), groups, id, name }
    }

    fn held(level: &str, accounts: &[&str], group: Option<(&str, i64, &str)>) -> Value {
        json!({
            "permission_type": level, "every_account": level == "admin", "accounts": accounts, "expires_at": null, "personal": group.is_some(),
            "group": group.map(|g| g.0), "group_id": group.map(|g| g.1), "owner": group.map(|g| g.2),
        })
    }

    /// 一個人在一條通道上的那一筆。/ One person's entry on one tunnel.
    fn entry(tunnel: (i64, &str), name: &str, named: bool, before: Value, after: Value) -> Value {
        json!({ "tunnel": { "id": tunnel.0, "name": tunnel.1 }, "person": { "id": 1, "username": name, "email": "" }, "group": null, "named": named, "more": false, "before": before, "after": after, "later": null, "until": null })
    }

    fn told(group: &Mine, changes: Vec<Value>, tokens: Value) -> Told {
        Told::of_group(json!({ "dry_run": true, "seen": "9f", "states": {}, "changes": changes, "tokens": tokens, "refused": null }), "alice", group).unwrap()
    }

    fn typed(add: &[&str], remove: &[&str]) -> GroupEdit {
        let list = |some: &[&str]| some.iter().map(|t| t.to_string()).collect();
        GroupEdit { group: Some("ops".into()), add: list(add), remove: list(remove), ..GroupEdit::default() }
    }

    const NAS: (i64, &str) = (1, "nas");
    const WEB: (i64, &str) = (2, "web-01");

    /// 有通道分享給它：先說每一個人在每一條通道上會怎麼變（一樣的寫在一起），還會牽動誰，再問；`--yes` 照做，同樣的話做完說。
    /// With tunnels shared with it: how each person changes on each tunnel is told first (those who change alike together), and who else does; then it asks. `--yes` does it and says the same afterwards.
    #[test]
    fn who_comes_and_goes_is_told_tunnel_by_tunnel() {
        let _said = Speaking::now(Lang::En);
        let at = reading(12);
        let group = at.group().unwrap();
        let delta = Delta::typed(&at.groups, &typed(&["dave", "erin", "O'Neil", "bob"], &["gina", "bob", "dave"])).map_err(|e| e.to_string());
        assert_eq!(delta.unwrap_err(), "dave is written after both --add and --remove.");
        let delta = Delta::typed(&at.groups, &typed(&["dave", "erin", "O'Neil", "bob"], &["gina"])).unwrap();
        let moving = Moving::of(&at, group, &delta);
        assert_eq!((moving.request().path.as_str(), moving.request().body), ("/api/user/groups/12/members", Some(json!({ "add": [5, 6, 9], "remove": [8] }))));
        let edit = || held("edit", &["pi"], Some(("ops", 12, "alice")));
        let hers = |level: &str| held(level, &[], Some(("carol-team", 3, "carol")));
        let all = told(
            group,
            vec![
                entry(NAS, "dave", true, Value::Null, edit()),
                entry(WEB, "dave", true, held("view", &["pi"], None), held("admin", &[], Some(("ops", 12, "alice")))),
                entry(NAS, "erin", true, Value::Null, edit()),
                entry(WEB, "erin", true, held("view", &["pi"], None), held("admin", &[], Some(("ops", 12, "alice")))),
                entry(NAS, "gina", true, edit(), Value::Null),
                entry(WEB, "grace", false, hers("view"), Value::Null),
            ],
            json!([{ "id": 4, "name": "deploy-bot", "made_by": "gina", "tunnel_id": 2, "keep": false }, { "id": 5, "name": "nightly", "made_by": "alice", "tunnel_id": 77, "keep": false }]),
        );
        let lines = [
            "add dave, erin\n  nas: no access → edit, pi\n  web-01: view, pi → admin, every account",
            "add O'Neil: nothing changes for them",
            "remove gina\n  nas: edit, pi → no access",
            "Others change with it: grace\n  web-01: view, can't sign in → no access (in group:carol-team, which carol made)",
            "token deploy-bot of web-01: stops working (gina made it)",
            "token nightly of #77: stops working (you made it)",
            "Paused on web-01: nobody gets anything there through ops now. A group you made counts only where you own the tunnel, or are an ADMIN on it directly or through a group the admins keep.",
        ];
        let question = moving.question(&all, None, false).unwrap();
        assert_eq!((question.lines[0].as_str(), &question.lines[1..], question.ask.as_str(), question.flag), ("ops will change like this:", &lines.map(str::to_string)[..], "Apply it?", "--yes"));
        assert!(moving.question(&all, Some(Stale::Changed), false).unwrap().lines[0].starts_with("Somebody changed this just now"));
        assert!(moving.question(&all, None, true).is_none(), "--yes agrees to it beforehand");
        // 這一次誰都不會變的（分享暫停著，或本來就從別處拿到一樣的）也先說、先問：指令上看不出它通到哪裡，以後也不一定還是這樣。
        // Nobody changes by it this time (the share is paused, or they have the same from elsewhere): told and asked about all the same, since the command doesn't show where the group leads, and later it may not stay so.
        let none = moving.question(&told(group, vec![], json!([])), None, false).unwrap();
        assert_eq!(none.lines[1..], ["add dave, erin, O'Neil: nothing changes for them", "remove gina: nothing changes for them", lines[6]]);
        let first = "Added dave, erin, O'Neil to ops, and took gina out".to_string();
        let rest = ["In ops already: bob".to_string()];
        let did = |asked: bool| Did { told: all.clone(), answer: Value::Null, asked };
        assert_eq!(moving.done(&did(true)), [std::slice::from_ref(&first), &rest].concat());
        assert_eq!(moving.done(&did(false)), [std::slice::from_ref(&first), &lines.map(str::to_string)[..], &rest].concat());
    }

    /// 沒有通道分享給它的，誰的存取都不會變：直接做。本來就那樣的不送；全都是的話什麼都不做。
    /// With nothing shared with it, nobody's access changes: it is done at once. Whoever was so already isn't sent; when that is everybody, nothing is done.
    #[test]
    fn a_group_nothing_is_shared_with_is_changed_at_once() {
        let _said = Speaking::now(Lang::En);
        let at = reading(14);
        let group = at.group().unwrap();
        let delta = Delta::typed(&at.groups, &typed(&["dave"], &["bob"])).unwrap();
        let moving = Moving::of(&at, group, &delta);
        let none = told(group, vec![], json!([]));
        assert!(moving.question(&none, None, false).is_none());
        // 問著的時候才沒有通道分享給它的：說過的不算數了，還是再問一次。/ Nothing shared with it only since it was asked about: what was said no longer counts, so it is asked again.
        assert!(moving.question(&none, Some(Stale::Changed), false).is_some_and(|q| q.lines[0].starts_with("Somebody changed this just now") && q.lines[1..] == ["add dave: nothing changes for them"]));
        let hint = "Nothing is shared with it yet. To share a tunnel: telepy share add <tunnel> group-id:14";
        assert_eq!(moving.done(&Did { told: none, answer: Value::Null, asked: false }), ["Added dave to 50%", hint, "Not in 50%: bob"]);
        // 勾著的時候有人把通道分享給它了：名單上還沒有，伺服器說的才算。先說、先問；做完也照說，不說還沒有分享。
        // A tunnel was shared with it while the list was being ticked: the lists don't have it yet, and what the server says counts. It is told and asked about first, and said afterwards; not that nothing is shared with it.
        let some = told(group, vec![entry(NAS, "dave", true, Value::Null, held("admin", &[], Some(("50%", 14, "alice"))))], json!([]));
        let line = "add dave\n  nas: no access → admin, every account".to_string();
        assert_eq!(moving.question(&some, None, false).map(|q| q.lines), Some(vec!["50% will change like this:".to_string(), line.clone()]));
        assert!(moving.question(&some, None, true).is_none());
        assert_eq!(moving.done(&Did { told: some, answer: Value::Null, asked: false }), ["Added dave to 50%".to_string(), line, "Not in 50%: bob".into()]);
        let token = told(group, vec![], json!([{ "id": 4, "name": "deploy-bot", "made_by": "bob", "tunnel_id": 2, "keep": false }]));
        assert!(moving.question(&token, None, false).is_some(), "a token that ends is asked about too");
        let delta = Delta::typed(&at.groups, &typed(&[], &["bob", "erin"])).unwrap();
        let moving = Moving::of(&at, group, &delta);
        assert!(moving.add.is_empty() && moving.remove.is_empty());
        assert_eq!(moving.notes().collect::<Vec<_>>(), ["Not in 50%: bob, erin"]);
    }

    /// 勾選清單：已經在的在前面、勾好了，停用了的也拿得掉；不能加人的時候只列裡面的。勾完是多了誰、少了誰，印出來的指令照打就是同一件事。
    /// The list to tick: those who are in it first, and ticked, and a disabled one can be taken out too; while nobody can be added it lists only those in it. What comes of it is who is in addition and who is gone, and the printed command does the same.
    #[test]
    fn the_ticks_say_who_comes_and_who_goes() {
        let all = groups(true);
        let group = all.find("ops").unwrap();
        let some = listed_for(&all, group).unwrap();
        assert_eq!(names(&some), ["bob", "gina", "50%", "dave", "erin", "O'Neil"]);
        // 停用了的 gina 只在 ops 裡：別的群組加不了。/ gina, who is disabled, is in ops only: no other group can have her.
        assert_eq!(names(&listed_for(&all, all.find("group-id:14").unwrap()).unwrap()), ["50%", "bob", "dave", "erin", "O'Neil"]);
        let delta = Delta::ticked(group, &some, &[0, 2, 3, 5]);
        assert_eq!((names(&delta.add.iter().collect::<Vec<_>>()), names(&delta.remove.iter().collect::<Vec<_>>())), (vec!["50%".to_string(), "dave".into(), "O'Neil".into()], vec!["gina".to_string()]));
        assert_eq!(delta.flags(&all), ["--add", "user-id:10", "--add", "dave", "--add", "O'Neil", "--remove", "gina"]);
        assert_eq!(Delta::ticked(group, &some, &[0, 1]), Delta::default());
        let few = groups(false);
        assert_eq!(names(&listed_for(&few, few.find("ops").unwrap()).unwrap()), ["bob", "gina"]);
        for who in ["bob", "erin"] {
            assert_eq!(crate::exit_code(&Delta::typed(&few, &typed(&[who], &[])).unwrap_err()), 4, "nobody can be added, and that comes before not finding {who}");
        }
        assert_eq!(Delta::typed(&few, &typed(&[], &["bob"])).map(|d| d.remove.len()).unwrap(), 1, "taking somebody out always works");
        let wrong = Delta::typed(&all, &typed(&["Dave"], &["nobody-like-this"])).unwrap_err().to_string();
        assert!(["Dave", "nobody-like-this"].iter().all(|name| wrong.contains(name)), "both flags are read before anything is said: {wrong}");
    }

    /// 清單上寫著可以打 email：整個打出來就是那個人，不是信箱裡剛好含有它、排在前面的另一位。
    /// The list says an email can be typed: in full it is that person, not somebody listed before them whose address merely holds it.
    #[test]
    fn an_email_is_that_person_in_the_list() {
        let _said = Speaking::now(Lang::En);
        let all = groups(true);
        let some = listed_for(&all, all.find("ops").unwrap()).unwrap();
        let longer = Who { name: "adave".into(), entry: json!({ "id": 88, "username": "adave", "email": "adave@example.com", "is_active": true }), ..some[0].clone() };
        let mut list = List::new(Words { title: String::new(), hint: "", enter: "", noun: noun::PERSON, none_enabled: "" }, std::iter::once(&longer).chain(some.iter().copied()).map(row).collect());
        for c in "dave@example.com".chars() {
            assert_eq!(list.press(pick::Key::Char(c)), Step::Stay);
        }
        assert_eq!(list.press(pick::Key::Enter), Step::Picked(1 + some.iter().position(|who| who.name == "dave").unwrap()));
        assert_eq!(row(some[1]).cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["gina@example.com", "account disabled"]);
    }

    /// 認得、但不能在這個群組裡的（我自己、停用了的、現在加不了的）：空白鍵不會勾到名字更長的那一個。
    /// Somebody known who can't be in this group (myself, a disabled account, one who can't be added now): Space ticks nobody else whose name is longer.
    #[test]
    fn whoever_cannot_be_in_it_is_not_mistaken_for_another() {
        let _said = Speaking::now(Lang::En);
        let answer = |can: bool| json!({ "groups": [made(12, "ops", &[person(21, "erin-2", true)], vec![]), made(13, "night", &[person(8, "gina", false), person(6, "erin", true)], vec![])], "users": [person(22, "alice-ann", true), person(23, "gina-2", true), person(21, "erin-2", true), person(6, "erin", true)], "can_share": can });
        for (can, typed, want) in [
            (true, "alice", None),
            (true, "ALICE", None),
            (true, "gina", None),
            (true, "gina@example.com", None),
            (true, "gina-2", Some("gina-2")),
            (true, "al", Some("alice-ann")),
            (true, "erin", Some("erin")),
            (true, "user-id:22", Some("alice-ann")),
            (true, "USER-ID:22", Some("alice-ann")),
            (true, "user-id:8", None),
            (true, "User-Id:8", None),
            (false, "erin", None),
            (false, "erin-2", Some("erin-2")),
        ] {
            let all = groups(can).now(&answer(can), &tunnels()).unwrap();
            let group = all.find("ops").unwrap();
            let some = listed_for(&all, group).unwrap();
            let mut list = list_of(&all, group, &some);
            let before = list.chosen();
            typed.chars().chain([' ']).for_each(|c| assert_eq!(list.press(pick::Key::Char(c)), Step::Stay));
            let changed: Vec<&str> = (0..some.len()).filter(|at| before.contains(at) != list.chosen().contains(at)).map(|at| some[at].name.as_str()).collect();
            assert_eq!(changed, want.into_iter().collect::<Vec<_>>(), "{can} {typed}");
        }
    }

    /// 印出來的那一行裡，打過的照打的寫；在某種 shell 裡會變成別的意思的，和從選單選的，寫照打就是同一個群組的寫法。
    /// In the printed line what was typed stays as typed; what means something else in one of the shells, and what was picked from a menu, is written so that typing it names the same group.
    #[test]
    fn the_printed_line_names_the_same_group() {
        for (id, typed, want) in [(12, Some("ops"), "ops"), (12, Some("group:ops"), "group:ops"), (12, Some("group-id:12"), "group-id:12"), (12, None, "ops"), (13, Some("night shift"), "night shift"), (14, Some("50%"), "group-id:14"), (14, None, "group-id:14")] {
            let at = reading(id);
            assert_eq!(at.spelled(at.group().unwrap(), typed), want, "{typed:?}");
        }
    }

    /// 清單上面說為什麼加不了人（分享被關掉了，或那條通道要先確認是你）；一個人都沒有的話就沒有清單。
    /// Above the list it says why nobody can be added (sharing is turned off, or that tunnel asks for a confirmation first); with nobody at all there is no list.
    #[test]
    fn why_the_list_cannot_add_anybody_is_told() {
        let _said = Speaking::now(Lang::En);
        let web = "Adding somebody works only in the web app, because vault asks for a confirmation first: https://t.example/tunnels/groups";
        let off = "Sharing is turned off for your account: you can give less or take back what you gave, but not give anybody more. Ask an admin if you need it.";
        for (can, name, want) in [(true, "ops", None), (true, "night shift", Some(web)), (false, "ops", Some(off)), (false, "night shift", Some(off))] {
            let all = groups(can);
            assert_eq!(beforehand(&all, all.find(name).unwrap(), "https://t.example").as_deref(), want, "{can} {name}");
        }
        for (can, exits, says) in [(true, 1, "There is nobody else on this Telepy yet."), (false, 4, off)] {
            let alone = only(&[made(14, "50%", &[], vec![])], can);
            let e = listed_for(&alone, &alone.mine[0]).map(|all| names(&all)).unwrap_err();
            assert_eq!((crate::exit_code(&e), e.to_string().as_str()), (exits, says));
        }
    }

    /// 改了名字：指令裡的寫法變了才說。/ Renamed: that commands have to follow is said only when they name it differently.
    #[test]
    fn a_new_name_says_which_commands_follow() {
        let _said = Speaking::now(Lang::En);
        for (was, is, want) in [
            ("ops", "on call", vec!["Renamed ops to on call", "Commands that say group:ops have to say 'group:on call' from now on."]),
            ("ops", "50%", vec!["Renamed ops to 50%", "Commands that say group:ops have to say group-id:12 from now on."]),
            ("50%", "60%", vec!["Renamed 50% to 60%"]),
        ] {
            let one = |name: &str| only(&[made(12, name, &[], vec![])], true);
            let (before, after) = (one(was), one(is));
            assert_eq!(new_name((&before, &before.mine[0]), (&after, &after.mine[0])), want);
        }
    }

    /// 刪除：先列出誰會失去什麼再問；打全了而沒有人會變的直接刪。做完說怎麼再建一個一樣的。
    /// Deleting: who loses what is listed first and asked about; written in full with nobody changing, it is done at once. Then it says how to make the same again.
    #[test]
    fn deleting_a_group_says_who_loses_what() {
        let _said = Speaking::now(Lang::En);
        let at = reading(12);
        let group = at.group().unwrap();
        let edit = || held("edit", &["pi"], Some(("ops", 12, "alice")));
        // 群組自己的那一筆：說的是以後加入的人。/ The group's own entry speaks of whoever joins later.
        let mut own = entry(NAS, "", true, edit(), Value::Null);
        (own["person"], own["group"]) = (Value::Null, json!({ "id": 12, "name": "ops", "members": 2, "personal": true, "owner": "alice" }));
        let some = told(group, vec![own.clone(), entry(NAS, "bob", true, edit(), Value::Null), entry(NAS, "gina", true, edit(), Value::Null)], json!([]));
        let none = told(group, vec![own], json!([]));
        let line = "bob, gina:\n  nas: edit, pi → no access".to_string();
        for (what, picked, told, stale, want) in [
            ("somebody loses something", false, &some, None, Some(vec!["Without ops, its people lose what they have through it:".to_string(), line.clone()])),
            ("nobody does, written in full", false, &none, None, None),
            ("nobody does any more since it was told", false, &none, Some(Stale::Changed), Some(vec!["Somebody changed this just now, so nothing was done yet. What it would do by now:".into(), "Nobody gets anything through ops now, so nothing changes for anybody.".into()])),
            ("nobody does, picked", true, &none, None, Some(vec!["Nobody gets anything through ops now, so nothing changes for anybody.".into()])),
        ] {
            let without = Without { at: &at, group, picked };
            assert_eq!(without.question(told, stale, false).map(|q| q.lines), want, "{what}");
            assert!(without.question(told, stale, true).is_none(), "{what}");
        }
        let without = Without { at: &at, group, picked: false };
        let again = ["To make it again: telepy share group add ops bob", "Left out there, because their accounts are disabled: gina", "Then these tunnels have to be shared with it again: nas, web-01"].map(str::to_string);
        assert_eq!(without.done(&Did { told: some.clone(), answer: Value::Null, asked: true }), [&["Deleted the group ops".to_string()][..], &again].concat());
        assert_eq!(without.done(&Did { told: some, answer: Value::Null, asked: false }), [&["Deleted the group ops".to_string(), line][..], &again].concat());
        // 怎麼再做一次一樣的：沒有人也沒有通道的，什麼都不必說；名稱在某種 shell 裡會變成別的意思的，留給人打。
        // How to make the same again: nothing to say where there is nobody and no tunnel; a name that means something else in one of the shells is left to be typed.
        let nas = || vec![share(1, Some("nas"), "edit", true)];
        let (dave, gina) = (person(5, "dave", true), person(8, "gina", false));
        for (what, name, people, shares, want) in [
            ("nobody and no tunnel", "ops", vec![], vec![], vec![]),
            ("nobody who could be added", "ops", vec![gina], nas(), vec!["To make it again: telepy share group add ops", "Left out there, because their accounts are disabled: gina", "Then these tunnels have to be shared with it again: nas"]),
            ("a name that isn't plain", "50%", vec![dave.clone()], vec![], vec!["To make it again: telepy share group add <name> dave"]),
            ("a name a command would read as another group's", "group:ops", vec![dave.clone()], vec![], vec!["To make it again: telepy share group add <name> dave"]),
            ("a name with a blank", "on call", vec![dave], vec![], vec!["To make it again: telepy share group add 'on call' dave"]),
        ] {
            let at = Reading { tunnels: tunnels(), groups: only(&[made(12, name, &people, shares)], true), id: 12, name: name.into() };
            assert_eq!(Without { at: &at, group: at.group().unwrap(), picked: false }.again(), want, "{what}");
        }
    }

    /// 刪除牽動的不只是裡面的人：經由他們才有的人、跟著失效的 token 都說。還有同樣存取的人看不出差別，不說；換成照同名的另一個群組時附上編號。
    /// Deleting reaches more than the people in it: those who had something only by way of them, and the tokens that end with it, are told. Somebody left with the very same is not; and another group of the same name that counts from then on is told with its number.
    #[test]
    fn who_else_a_deleted_group_touches_is_told() {
        let _said = Speaking::now(Lang::En);
        let at = reading(12);
        let group = at.group().unwrap();
        let from = |level: &str, id: i64, name: &str, owner: &str| held(level, &["pi"], Some((name, id, owner)));
        let some = told(
            group,
            vec![
                entry(NAS, "bob", true, from("edit", 12, "ops", "alice"), from("view", 31, "ops", "carol")),
                entry(NAS, "gina", true, from("edit", 12, "ops", "alice"), from("edit", 32, "crew", "carol")),
                entry(WEB, "grace", false, from("view", 33, "bob-team", "bob"), Value::Null),
            ],
            json!([{ "id": 4, "name": "deploy-bot", "made_by": "bob", "tunnel_id": 2, "keep": false }]),
        );
        let lines = change::texts(Without { at: &at, group, picked: false }.lines(&some));
        assert_eq!(lines.collect::<Vec<_>>(), [
            "bob:\n  nas: edit, pi → view, pi (in group:ops (group-id:31), which carol made)",
            "Others change with it: grace\n  web-01: view, pi → no access (in group:bob-team, which bob made)",
            "token deploy-bot of web-01: stops working (bob made it)",
        ]);
    }

    /// 裝置沒連上而有人少了東西：每一條說一次，金鑰還在上面。/ Where the device isn't connected and somebody has less: said for each such tunnel, their keys are still on it.
    #[test]
    fn keys_left_on_offline_devices_are_told_for_each_tunnel() {
        let _said = Speaking::now(Lang::En);
        let mut at = reading(12);
        for t in &mut at.tunnels {
            t["health"] = json!("offline");
        }
        let group = at.group().unwrap();
        let edit = |accounts: &[&str]| held("edit", accounts, Some(("ops", 12, "alice")));
        let all = told(group, vec![entry(NAS, "bob", true, edit(&["pi"]), Value::Null), entry(WEB, "bob", true, edit(&["pi", "root"]), held("view", &["pi"], None)), entry((3, "vault"), "bob", true, Value::Null, edit(&["pi"]))], json!([]));
        assert_eq!(at.offline(&all), ["nas is offline: the keys come off once it is back", "web-01 is offline: keys for the accounts they lost come off once it is back"]);
    }
}
