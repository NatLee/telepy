//! 一個分享的改動怎麼做完。先問伺服器會改到誰（同一個請求加 `dry_run`）；要先問人的就把清單拿出來問一次；做的時候帶著看過的
//! 那一份。哪些改動會牽動別人是伺服器說的，這裡不猜。
//!
//! 說的話是照名單算的，所以名單和伺服器說的得是同一刻的：兩邊都帶著那條通道的分享是什麼樣子的記號（`state`），對不上就把名單
//! 重讀一次再來（[`rounds`]），不拿舊的名單說話。說過的話記著：重來之後要說的還是那些，就不再問一次；不一樣了，就從頭再說、再問。
//!
//! How a change of a share is carried through. The server is first asked whom it would reach (the same request with
//! `dry_run`); when somebody has to agree, the list is shown and asked about, once; what was seen goes along when it is
//! done. Which changes reach others is the server's to say, never guessed here.
//!
//! What is said is worked out from the lists, so the lists and what the server says have to be of one moment: both carry a
//! mark of how the tunnel's sharing is (`state`), and when the two differ the lists are read again ([`rounds`]) rather than
//! speaking by old ones. What was said is remembered: when it comes to the same after that, nobody is asked a second time;
//! when it doesn't, all of it is told and asked about again.

use super::access::{self, Access};
use super::group::Mine;
use super::menu::Tunnel;
use super::moments::Stretch;
use super::*;
use crate::unreached::Unreached;

/// 一個改動：送去哪裡、送什麼。/ One change: where it goes and what it says.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Request {
    pub method: Method,
    pub path: String,
    pub body: Option<Value>,
}

/// 照看過的做：會改到誰（`seen`），和說那些話時的分享是什麼樣子（`state`；None = 還不會說的伺服器）。兩個都沒變，伺服器才做。
/// Doing it by what was seen: whom it changes (`seen`), and how the sharing was when that was told (`state`; None = a server that doesn't say yet). The server does it only while both are still so.
#[derive(Clone, Copy, Debug)]
pub(super) struct Marks<'a> {
    pub seen: &'a str,
    pub state: Option<&'a str>,
}

impl Request {
    /// 要打的網址：只是問（None），或照看過的做。/ The address to call: only asking (None), or doing it by what was seen.
    fn at(&self, marks: Option<Marks>) -> String {
        let more = match marks {
            None => "dry_run=true".to_string(),
            Some(Marks { seen, state: None }) => format!("seen={seen}"),
            Some(Marks { seen, state: Some(state) }) => format!("seen={seen}&state={state}"),
        };
        format!("{}{}{more}", self.path, if self.path.contains('?') { '&' } else { '?' })
    }

    fn send(&self, api: &Api, marks: Option<Marks>) -> Result<Value> {
        api.json(self.method.clone(), &self.at(marks), self.body.as_ref())
    }
}

/// 說的時候怎麼稱呼：我自己的說「你」，同名的群組附上編號。/ How others are called when it is told: what is mine says "you", and a group that shares its name with another carries its number.
#[derive(Clone, Debug, Default, PartialEq)]
struct Names {
    me: String,
    /// 跟別的群組同名的那幾個，編號。/ The groups that share their name with another, by number.
    twins: Vec<i64>,
    /// 改的就是這個群組：每一句說的都是它，不必再寫一次。/ The very group that is changed: every line is about it, so it isn't named again.
    about: Option<i64>,
}

/// 改的是什麼：一條通道的分享，或我的一個群組。/ What is changed: the sharing of a tunnel, or one of my groups.
#[derive(Clone, Copy)]
pub(super) enum On<'a> {
    Tunnel(&'a Tunnel),
    Group(&'a Mine),
}

impl<'a> From<&'a Tunnel> for On<'a> {
    fn from(on: &'a Tunnel) -> On<'a> {
        On::Tunnel(on)
    }
}

impl<'a> From<&'a Mine> for On<'a> {
    fn from(group: &'a Mine) -> On<'a> {
        On::Group(group)
    }
}

impl On<'_> {
    /// 名單是哪一個樣子的分享。群組的改動說的全部照伺服器的預告，不靠名單，所以沒有。
    /// Which state of the sharing the lists show. What is said about a group's change comes from the server's preview alone, not from the lists, so there is none.
    fn state(&self) -> Option<&str> {
        match self {
            On::Tunnel(on) => on.state.as_deref(),
            On::Group(_) => None,
        }
    }

    /// 伺服器的預告；None = 跟手上的名單不是同一個樣子的分享。/ The server's preview; None = it isn't of the same state of the sharing as the lists at hand.
    fn told(&self, answer: Value, me: &str) -> Result<Option<Told>> {
        Ok(match self {
            On::Tunnel(on) => Some(Told::answered(answer, me, on.people.twins())?).filter(|told| told.speaks_of(on)),
            On::Group(group) => Some(Told::of_group(answer, me, group)?),
        })
    }
}

/// 伺服器說會改到什麼：`dry_run` 的回答。/ What the server says would change: the answer to a `dry_run`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Told {
    answer: Value,
    names: Names,
}

/// 說出來的一行，和它說的是哪些人：人多的時候只寫前幾個，是不是同一句話要看全部。
/// A line as it is told, and whom it is about: of many people only the first few are written, while whether it says the same goes by all of them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    names: Vec<String>,
    pub text: String,
}

impl Line {
    pub fn of(names: Vec<String>, say: impl FnOnce(&str) -> String) -> Line {
        let text = say(&several(&names));
        Line { names, text }
    }
}

impl From<String> for Line {
    fn from(text: String) -> Line {
        Line { names: Vec::new(), text }
    }
}

/// 只要那幾行字。/ Just the text of the lines.
pub(super) fn texts(lines: Vec<Line>) -> impl Iterator<Item = String> {
    lines.into_iter().map(|line| line.text)
}

impl Told {
    /// `dry_run` 的回答。沒說自己是的話，那台伺服器不認得它，已經做了：停下來說清楚。清單要在裡面：沒讀到不是「沒有人會變」。
    /// The answer to a `dry_run`. One that doesn't say it is comes from a server that doesn't know it and has made the change: stop, and say so. The lists have to be in it: not read is not "nobody changes".
    pub fn answered(answer: Value, me: &str, twins: Vec<i64>) -> Result<Told> {
        if answer.at("dry_run") != true {
            bail!(ts!("This Telepy can't be asked first what a change would do: it made the change right away. See what it is now: telepy share ls"));
        }
        for key in ["changes", "tokens"] {
            listed(&answer, key)?;
        }
        Ok(Told { answer, names: Names { me: me.to_string(), twins, about: None } })
    }

    /// 改的是我的一個群組：會動到的通道可能有好幾條，所以同名的群組從預告自己寫的裡面找。
    /// The change is one of a group of mine: it may reach several tunnels, so groups of one name are looked for among those the preview itself names.
    pub fn of_group(answer: Value, me: &str, group: &Mine) -> Result<Told> {
        let mut told = Told::answered(answer, me, Vec::new())?;
        let mut all = vec![(group.id, group.name.clone())];
        for change in told.list("changes") {
            for moment in [change, change.at("later")].into_iter().chain(change.at("steps").as_array().into_iter().flatten()) {
                for held in [moment.at("before"), moment.at("after")] {
                    all.extend(held.at("group_id").as_i64().map(|id| (id, s(held, "group").to_string())));
                }
            }
        }
        let another = |(id, name): &(i64, String)| all.iter().any(|(one, other)| one != id && other == name);
        let twins = all.iter().filter(|one| another(one)).map(|(id, _)| *id).collect();
        told.names = Names { twins, about: Some(group.id), ..told.names };
        Ok(told)
    }

    /// 有人會變，或有 token 會失效。/ Whether anybody changes by it, or a token ends.
    pub fn touches(&self) -> bool {
        self.list("changes").next().is_some() || self.list("tokens").next().is_some()
    }

    /// 這個人在每一條通道上怎麼變：通道的名稱，和怎麼變。/ How this person changes on each tunnel: the tunnel's name, and how.
    pub fn on_each(&self, name: &str) -> Vec<(String, String)> {
        let entries = self.list("changes").filter(|c| of(c) == Some(name));
        entries.flat_map(|c| self.names.moves(c).into_iter().map(|what| (s(c.at("tunnel"), "name").to_string(), what))).collect()
    }

    /// 會怎麼變的人：點名的，或沒點名的。/ The people who change: the ones who are named, or those who aren't.
    pub fn who(&self, named: bool) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for name in self.list("changes").filter(|c| (c.at("named") == true) == named).filter_map(of) {
            if !all.iter().any(|had| had == name) {
                all.push(name.to_string());
            }
        }
        all
    }

    /// 會失效的 token，和它是哪一條通道的（`on` = 編號換成名稱）。/ The tokens that end, each with its tunnel (`on` = the name for a number).
    pub fn ending_on(&self, on: impl Fn(i64) -> String) -> Vec<Line> {
        let one = |t: &Value| {
            let (name, by, on) = (s(t, "name"), s(t, "made_by"), on(t.at("tunnel_id").as_i64().unwrap_or_default()));
            if by == self.names.me { tr!("token {name} of {on}: stops working (you made it)") } else { tr!("token {name} of {on}: stops working ({by} made it)") }
        };
        self.list("tokens").map(|t| one(t).into()).collect()
    }

    /// 只看這一條通道的部分。/ The part of it that is about this tunnel.
    pub fn only(&self, tunnel: &Value) -> Told {
        let id = tunnel.at("id");
        let mut told = self.clone();
        for (key, of) in [("changes", "id"), ("tokens", "tunnel_id")] {
            let about = |entry: &Value| if key == "changes" { entry.at("tunnel").at(of) == id } else { entry.at(of) == id };
            told.answer.get_mut(key).and_then(Value::as_array_mut).into_iter().for_each(|all| all.retain(about));
        }
        told
    }

    /// 說的跟名單是不是同一個樣子的分享。兩邊有一邊沒有記號（還不會說的伺服器）就當作是；通道的名稱是從另一份名單來的，另外對。
    /// Whether it speaks of the same state of the sharing as the lists. With no mark on either side (a server that doesn't say yet) it is taken to; the tunnel's name comes from another list, and is compared by itself.
    fn speaks_of(&self, on: &Tunnel) -> bool {
        let id = on.id();
        let state = self.answer.at("states").at(&id).as_str();
        let name = self.list("changes").map(|c| c.at("tunnel")).find(|t| id_text(t) == id).map(|t| s(t, "name"));
        on.state.as_deref().zip(state).is_none_or(|(lists, says)| lists == says) && name.is_none_or(|name| name == on.name())
    }

    fn seen(&self) -> &str {
        s(&self.answer, "seen")
    }

    fn list(&self, key: &str) -> std::slice::Iter<'_, Value> {
        self.answer.at(key).as_array().map(Vec::as_slice).unwrap_or_default().iter()
    }

    /// 同一份，而這幾把 token 說好要留下。/ The same list, with these tokens to be kept.
    pub fn keeping(&self, ids: &[i64]) -> Told {
        let mut told = self.clone();
        let tokens = told.answer.get_mut("tokens").and_then(Value::as_array_mut).into_iter().flatten();
        let kept = tokens.filter(|t| t.at("id").as_i64().is_some_and(|id| ids.contains(&id)));
        kept.filter_map(Value::as_object_mut).for_each(|t| drop(t.insert("keep".into(), json!(true))));
        told
    }

    /// 說這個人會怎麼變的那一筆；None = 不在清單上，每一刻都跟現在一樣。/ The entry that says how this person changes; None = not on the list, so the same at every moment.
    pub fn change(&self, name: &str) -> Option<&Value> {
        self.list("changes").find(|c| of(c) == Some(name))
    }

    /// 這個人之後有什麼（null = 什麼都沒有）；None = 不在清單上，跟現在一樣。/ What this person has afterwards (null = nothing); None = not on the list, so the same as now.
    pub fn after(&self, name: &str) -> Option<&Value> {
        self.change(name).map(|c| c.at("after"))
    }

    /// 還進得來、但少了帳號的人：多出來的那幾把金鑰也要從裝置上拿掉。/ Whether somebody who still gets in loses accounts: the keys for those have to come off the device as well.
    pub fn takes_accounts(&self) -> bool {
        let names = |held: &Value| held.at("accounts").as_array().cloned().unwrap_or_default();
        let fewer = |was: &Value, will: &Value| will.at("every_account") != true && (was.at("every_account") == true || names(was).iter().any(|a| !names(will).contains(a)));
        self.list("changes").any(|c| of(c).is_some() && c.at("after").is_object() && fewer(c.at("before"), c.at("after")))
    }

    /// 有沒有人本來登得進去、因此什麼都沒有了。只看得到通道的人，裝置上沒有金鑰。/ Whether somebody who could sign in there is left with nothing. Whoever could only see the tunnel has no key on the device.
    pub fn shuts_out(&self) -> bool {
        let could = |was: &Value| was.at("every_account") == true || was.at("accounts").as_array().is_some_and(|a| !a.is_empty());
        self.list("changes").any(|c| of(c).is_some() && could(c.at("before")) && c.at("after").is_null())
    }

    /// 會失效、而說好留下的 token。/ The tokens that would end and are to be kept.
    pub fn kept(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.list("tokens").filter(|t| t.at("keep") == true).filter_map(|t| t.at("id").as_i64()).collect();
        ids.sort_unstable();
        ids
    }

    /// 這個人建的、會跟著失效的 token。/ The tokens this person made that end with it.
    pub fn ends(&self, by: &str) -> Vec<i64> {
        self.list("tokens").filter(|t| t.at("keep") != true && s(t, "made_by") == by).filter_map(|t| t.at("id").as_i64()).collect()
    }

    /// 沒點名、也會跟著變的：一行一件，變得一樣的人寫在一起；你自己在最前面，跟著失效的通道 token 在最後（`keepable`：
    /// 這個指令留得下這個人建的，附上怎麼寫）。
    /// Those who weren't named and change along: a line each, people who change alike on one line; yourself first, the
    /// tunnel tokens that end with it last (`keepable`: this command can keep the ones this person made, so each of those says how).
    pub fn others(&self, keepable: Option<&str>) -> Vec<Line> {
        let mut out = self.people(Names::moves);
        out.extend(self.ending(|name, by| if keepable == Some(by) { tr!("token {name}: stops working ({by} made it; to keep it: {} {})", tokens::FLAG, choose::shell_word(name)) } else { self.names.ended(name, by) }));
        out
    }

    /// 同上，只說馬上變的、不說到什麼時候：設定頁上寫的（期限在它自己的那一句裡），按了 Enter 之後也照這個比有沒有變。
    /// The same, only what changes at once and without its end: what a page says (its own sentence has the end), and what is compared after its Enter.
    pub fn at_once(&self) -> Vec<Line> {
        let mut out = self.people_at_once();
        out.extend(self.ending(|name, by| self.names.ended(name, by)));
        out
    }

    /// 同上，只有人，不說 token。/ The same, only the people and not the tokens.
    pub fn people_at_once(&self) -> Vec<Line> {
        self.people(|names, change| names.moved(change.at("before"), change.at("after"), None).into_iter().collect())
    }

    /// 之後才變的：怎麼變，不說是什麼時候（設定頁按了 Enter 之後，照這個比有沒有變）。先是伺服器說的那一刻（`later`）：現在照舊、變的是能用到什麼時候
    /// 的人，從現在有的，到那時候過了剩下的（那一頁算得出來的就是這樣）；再來是它列出來的其他時刻。
    /// What changes only later: how, without when (this is what is compared after a page's Enter). First the one moment the server names (`later`): for those
    /// who keep what they have for now, but for longer or not for as long, from what they have to what is left once it is over (which is what a page can work out); then the other moments it lists.
    pub fn once_ended(&self) -> Vec<Line> {
        self.people(|names, change| {
            let (now, later) = (change.at("before"), change.at("later"));
            let stays = |v: &Value| names.moved(now, v, None).is_none();
            let (from, to) = match (stays(change.at("after")), stays(later.at("after"))) {
                (false, _) => (later.at("before"), later.at("after")),
                // 兩邊之中跟現在不同的那一邊，就是過了之後的。/ Of the two sides, the one that isn't as now is how it is once it is over.
                (true, true) => (now, later.at("before")),
                (true, false) => (now, later.at("after")),
            };
            let one = names.moved(from, to, None).filter(|_| later.is_object());
            let others = moments::stretches(change).into_iter().filter(|s| s.from.is_some() && s.from != later.at("from").as_str());
            one.into_iter().chain(others.filter_map(|s| names.moved(s.before, s.after, None))).collect()
        })
    }

    /// 之後才變的：從什麼時候起，怎麼變。/ What changes only later: from when on, and how.
    pub fn later_on(&self) -> Vec<Line> {
        self.people(|names, change| moments::stretches(change).iter().filter(|s| s.from.is_some()).filter_map(|s| names.stretch(s)).collect())
    }

    fn people(&self, moves: fn(&Names, &Value) -> Vec<String>) -> Vec<Line> {
        let me = Some(self.names.me.as_str());
        let mine = self.list("changes").filter(|c| of(c) == me).map(|c| (ts!("you").to_string(), c));
        let rest = self.list("changes").filter(|c| c.at("named") != true && of(c) != me);
        self.names.lines(mine, moves).into_iter().chain(self.names.lines(self.called(rest), moves)).collect()
    }

    /// 會失效的 token：名稱、誰建的，寫成一行。/ The tokens that end: the name and who made it, as a line.
    fn ending<'a>(&'a self, line: impl Fn(&str, &str) -> String + 'a) -> impl Iterator<Item = Line> + 'a {
        self.list("tokens").filter(|t| t.at("keep") != true).map(move |t| line(s(t, "name"), s(t, "made_by")).into())
    }

    /// 點名的人會怎麼變。/ How the ones who were named change.
    pub fn named(&self) -> Vec<Line> {
        let me = Some(self.names.me.as_str());
        self.names.lines(self.called(self.list("changes").filter(|c| c.at("named") == true && of(c) != me)), Names::moves)
    }

    /// 點名的人自己的設定到 `end` 就結束，那之後有的都是群組給的：有沒有哪一刻比不改的時候還多。
    /// The settings of the one named end at `end`, and all there is from then on comes from groups: whether at any moment of it there is more than without the change.
    fn more_once_over(&self, end: &str) -> bool {
        self.list("changes").filter(|c| c.at("named") == true && of(c).is_some()).any(|c| moments::more_from(c, end))
    }

    /// 後面接上它是哪個群組給的；自己的設定就不必說。/ With the group that gives it after it; nothing for settings of their own.
    pub fn by_group(&self, what: String, held: &Value) -> String {
        self.names.by_group(what, held)
    }

    /// 伺服器不讓做；它說的。/ What the server says when it won't do it.
    pub fn refused(&self) -> Option<&Value> {
        self.answer.get("refused").filter(|no| !no.is_null())
    }

    /// 說好要留下 token，而我自己也因此不再是「管理」：留下的算我的，馬上又會失效。新的伺服器自己會擋下來，v2.52.0 說留得下來，做完就撤銷。
    /// Tokens are to be kept while by this I stop being an ADMIN myself: kept they are mine, and would end right away. A newer server won't do it; v2.52.0 says they are kept and revokes them right after.
    fn kept_in_vain(&self) -> Option<Value> {
        let kept: Vec<&Value> = self.list("tokens").filter(|t| t.at("keep") == true).collect();
        let out = self.after(&self.names.me).is_some_and(|after| after.at("permission_type") != "admin");
        (out && !kept.is_empty()).then(|| json!({ "code": "cannot_keep", "tokens": kept }))
    }

    /// 每一筆說的是誰。群組自己的那一筆（之後加入的人）只在裡面沒有人會變的時候寫：有的話，那些人的那一行已經說了。
    /// Whom each entry is about. A group's own entry (whoever joins later) is written only when none of its people change: otherwise their line says it.
    fn called<'a>(&'a self, some: impl Iterator<Item = &'a Value>) -> impl Iterator<Item = (String, &'a Value)> {
        some.filter_map(|c| {
            let group = c.at("group");
            match of(c) {
                Some(name) => Some((name.to_string(), c)),
                None => (!self.list("changes").any(|other| of(other).is_some() && through(other) == Some(group.at("id")))).then(|| (format!("group:{}", self.names.group(s(group, "name"), group.at("id"))), c)),
            }
        })
    }

    /// 給程式讀的：做了沒有，和伺服器說的清單。/ For programs: whether it was done, and the server's list.
    pub fn json(&self, done: bool) -> Value {
        json!({ "done": done, "changes": self.answer.at("changes"), "tokens": self.answer.at("tokens") })
    }
}

/// 這一筆說的是哪個人；說的是群組就是 None。/ Which person an entry is about; None when it is about a group.
fn of(change: &Value) -> Option<&str> {
    change.at("person").at("username").as_str()
}

/// 經由哪個群組（編號）：之後的，之後什麼都沒有就是之前的。/ Through which group (its number): the one afterwards, or with nothing left the one before.
fn through(change: &Value) -> Option<&Value> {
    let last = [change.at("after"), change.at("before")].into_iter().find(|held| held.is_object())?;
    Some(last.at("group_id")).filter(|id| !id.is_null())
}

impl Names {
    /// 一個群組的名稱，同名的附上編號。/ A group's name, with its number when another has that name as well.
    fn group(&self, name: &str, id: &Value) -> String {
        match id.as_i64().filter(|id| self.twins.contains(id)) {
            Some(id) => format!("{name} (group-id:{id})"),
            None => name.to_string(),
        }
    }

    /// 我自己建的說「你」。/ One I made myself says "you".
    fn ended(&self, name: &str, by: &str) -> String {
        if by == self.me { tr!("token {name}: stops working (you made it)") } else { tr!("token {name}: stops working ({by} made it)") }
    }

    /// 一行一件；變得一樣的人寫在同一行。/ A line each; people who change alike share one.
    fn lines<'a>(&self, some: impl Iterator<Item = (String, &'a Value)>, moves: fn(&Names, &Value) -> Vec<String>) -> Vec<Line> {
        let mut all: Vec<(String, Vec<String>)> = Vec::new();
        for (name, change) in some {
            for what in moves(self, change) {
                match all.iter_mut().find(|(had, _)| *had == what) {
                    Some((_, names)) => names.push(name.clone()),
                    None => all.push((what, vec![name.clone()])),
                }
            }
        }
        all.into_iter().map(|(what, names)| Line::of(names, |names| tr!("{}: {what}", names))).collect()
    }

    /// 馬上變的，和之後才變的，一段一句。看不出差別的（只是換成照另一個群組的）不寫。
    /// What changes at once, and what changes later, a sentence for each stretch. One that makes no difference to see (only another group's settings apply) isn't written.
    fn moves(&self, change: &Value) -> Vec<String> {
        moments::stretches(change).iter().filter_map(|s| self.stretch(s)).collect()
    }

    fn stretch(&self, s: &Stretch) -> Option<String> {
        let what = self.moved(s.before, s.after, s.until)?;
        Some(s.from.map_or_else(|| what.clone(), |from| tr!("from {} on, {what}", access::short_moment(from, access::MINUTES))))
    }

    fn moved(&self, before: &Value, after: &Value, until: Option<&str>) -> Option<String> {
        let held = |v: &Value| Access::of(v).map_or_else(|| ts!("no access").to_string(), |a| a.in_short());
        let (was, will) = (held(before), held(after));
        // 寫出來一樣，能做的也一樣才算沒變：帳號的名字裡可以有逗號。/ The same only when it reads the same and allows the same: the name of an account may have a comma in it.
        if was == will && moments::rights(before) == moments::rights(after) {
            return None;
        }
        let what = format!("{was} → {will}");
        let what = until.map_or_else(|| what.clone(), |at| access::until_then(&what, at));
        Some(self.by_group(what, if after.is_object() { after } else { before }))
    }

    fn by_group(&self, what: String, held: &Value) -> String {
        let Some(name) = held.at("group").as_str().filter(|_| self.about.is_none() || held.at("group_id").as_i64() != self.about) else { return what };
        let group = self.group(name, held.at("group_id"));
        match held.at("owner").as_str() {
            Some(owner) if owner == self.me => tr!("{what} (in group:{group}, which you made)"),
            Some(owner) => tr!("{what} (in group:{group}, which {owner} made)"),
            None => tr!("{what} (in group:{group})"),
        }
    }
}

/// 好幾個名字；太多就寫前幾個，和還有幾個。/ Several names; the first few and how many more when they are many.
pub(super) fn several(names: &[String]) -> String {
    const SHOWN: usize = 6;
    let list = names.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join(ts!(", "));
    match names.len().saturating_sub(SHOWN) {
        0 => list,
        more => tr!("{list} and {more} more"),
    }
}

/// 一個改動說的全部，沒有縮短的：只用來看是不是同一份話，不印。
/// All that is said about a change, with nothing shortened: only for telling whether it is the same again, never printed.
#[derive(Clone, Debug, Default)]
pub(super) struct Statement {
    /// 點名的那一個：現在有什麼、之後會怎樣。/ The one named: what they have now, and how it will be.
    pub about: Vec<String>,
    /// 還會牽動誰。/ Who else changes.
    pub others: Vec<Line>,
    /// 同上，連時刻一起。設定頁說的時刻不是照要送的那個請求算的，不拿來比：None。
    /// The same with its moments. Those a page tells aren't worked out from the request that is sent, and are not compared: None.
    pub exactly: Option<Vec<Line>>,
    /// 會失效、而說好留下的 token。/ The tokens that would end and are to be kept.
    pub kept: Vec<i64>,
}

impl Statement {
    pub fn same(&self, than: &Statement) -> bool {
        let moments = self.exactly.as_ref().zip(than.exactly.as_ref()).is_none_or(|(a, b)| a == b);
        moments && self.about == than.about && self.others == than.others && self.kept == than.kept
    }
}

/// 說過的為什麼不算數了。/ Why what was said no longer counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stale {
    /// 視窗太矮，那一頁沒有整份寫出來：沒看到的不算答應。/ The window was too low for all of the page: nobody agrees to what they couldn't see.
    Cut,
    /// 跟那一頁說的不一樣。/ It isn't what the page said.
    Differs,
    /// 有人在這段時間裡改了。/ Somebody changed things meanwhile.
    Changed,
}

impl Stale {
    /// 從頭再說一次的標題：為什麼。/ The heading under which all of it is told again: why.
    pub fn heading(self) -> &'static str {
        match self {
            Stale::Changed => changed_meanwhile(),
            Stale::Differs => ts!("This is not what the page said, so nothing was done yet. What it would do:"),
            Stale::Cut => ts!("The window was too small to show all of this, so nothing was done yet:"),
        }
    }
}

/// 做之前要先問的。/ What has to be asked about before it is done.
#[derive(Debug)]
pub(super) struct Question {
    /// 會怎樣，一行一件；第一行是標題。/ What would happen, a line each, the first being the heading.
    pub lines: Vec<String>,
    pub ask: String,
    /// 腳本裡答應要寫的旗標。/ The flag by which a script agrees.
    pub flag: &'static str,
}

impl Question {
    /// 標題，再一行一件。/ The heading, then a line each.
    fn print(&self) {
        let mut lines = self.lines.iter();
        if let Some(heading) = lines.next() {
            ui::tell(color::BOLD, heading);
        }
        lines.for_each(|line| ui::say(ui::Mark::Off, line));
    }
}

/// 什麼時候要先問：點名的人之後照群組的反而更多（看起來是收回，其實是給更多）；會動到沒點名的人、會讓 token 失效；說過的不算數了。
/// When it has to be asked about first: the one named has more by a group later on (it looks like taking away and gives more); it reaches somebody who wasn't named, or ends a token; what was said no longer counts.
pub(super) struct Asks<'a> {
    /// `--yes`：照列出來的做，不問。/ `--yes`: do what is listed, without asking.
    pub yes: bool,
    /// 這個指令的 `--keep-token` 留得下誰建的 token。/ Whose tokens this command's `--keep-token` can keep.
    pub keepable: Option<&'a str>,
    /// 改的是一個人自己的設定，而它到這一刻結束：那之後照群組的反而比不改多的話，也要先問。None = 沒有結束，或說的是一個群組：多出來的就是要給的。
    /// What is changed are somebody's own settings, which end at this moment: when groups then give more than without the change, that is asked about as well. None = there is no end, or it is a group's share: what is more is the very thing that is given.
    pub over: Option<&'a str>,
    pub ask: String,
}

impl Asks<'_> {
    /// `stale` = 說過、而為什麼不算數了；None = 還沒說過。`about` = 點名的那一個現在有什麼、之後會怎樣：那之後反而有更多的時候要說；說過的不算數了，
    /// 也從頭到尾再說一次，看得出差在哪裡。
    /// `stale` = it was said, and why that no longer counts; None = nothing was said yet. `about` = what the one named has now and how it will be: told when they have more later on, and all over again once what was said no longer counts, so the difference is in sight.
    pub fn first(&self, told: &Told, stale: Option<Stale>, about: impl FnOnce() -> Vec<String>) -> Option<Question> {
        let others = told.others(self.keepable);
        let more = self.over.is_some_and(|end| told.more_once_over(end));
        let heading = match stale {
            Some(why) => why.heading(),
            None if more => ts!("Once their own settings end, a group takes over and gives more than if you change nothing:"),
            None if others.is_empty() => return None,
            None => ts!("Others change with it:"),
        };
        if self.yes {
            return None;
        }
        let about = if stale.is_some() || more { about() } else { Vec::new() };
        Some(Question { lines: std::iter::once(heading.to_string()).chain(about).chain(texts(others)).collect(), ask: self.ask.clone(), flag: "--yes" })
    }
}

/// 有人在這段時間裡改了：問題的標題。/ Somebody changed things meanwhile: the heading of the question.
pub(super) fn changed_meanwhile() -> &'static str {
    ts!("Somebody changed this just now, so nothing was done yet. What it would do by now:")
}

/// 照這一份名單做到哪裡。/ How far it got by these lists.
#[derive(Debug, PartialEq)]
pub(super) enum Next<T> {
    Done(T),
    /// 按了 Esc：退回前一張選單。/ Esc was pressed: back to the menu before.
    Back,
    /// 名單不是最新的：重讀一次再來。/ The lists aren't the latest: read them again and start over.
    Again,
}

/// 名單最多重讀幾次。/ How often the lists are read again, at most.
const AGAIN: usize = 4;

/// 照名單做；名單不是最新的就重讀（`read`）再來，`at` 留著最後讀到的。None = 按了 Esc。
/// Do it by the lists; when those aren't the latest they are read again (`read`) and it starts over, `at` keeping the last ones read. None = Esc was pressed.
pub(super) fn rounds<R, T>(at: &mut R, mut read: impl FnMut(&R) -> Result<R>, mut once: impl FnMut(&R) -> Result<Next<T>>) -> Result<Option<T>> {
    let mut left = AGAIN;
    loop {
        match once(at)? {
            Next::Done(done) => return Ok(Some(done)),
            Next::Back => return Ok(None),
            Next::Again if left == 0 => bail!(ts!("Somebody keeps changing this, so nothing was done. Try again in a moment.")),
            Next::Again => (*at, left) = (read(at)?, left.saturating_sub(1)),
        }
    }
}

/// 伺服器與人；測試時換成寫好的。/ The server and the person, scripted in the tests.
pub(super) trait Hands {
    /// 只問這幾個各會改到什麼，一起問。/ Only ask what each of these would change, all at once.
    fn look(&self, doing: &str, some: &[Request]) -> Vec<Result<Value>>;
    fn send(&self, doing: &str, request: &Request, marks: Marks) -> Result<Value>;
    /// 問人；None = 這裡沒有人可以問。/ Ask the person; None = there is nobody here to ask.
    fn ask(&self, question: &Question) -> Option<bool>;
}

pub(super) struct Live<'a> {
    pub api: &'a Api,
    pub how: &'a How,
}

impl Hands for Live<'_> {
    fn look(&self, doing: &str, some: &[Request]) -> Vec<Result<Value>> {
        if some.is_empty() {
            return Vec::new();
        }
        let answers = ui::wait(doing, || each(some, |r| r.send(self.api, None)));
        answers.into_iter().map(|r| r.unwrap_or_else(|| Err(anyhow!(ts!("Telepy didn't answer; try again in a moment."))))).collect()
    }

    fn send(&self, doing: &str, request: &Request, marks: Marks) -> Result<Value> {
        ui::wait(doing, || request.send(self.api, Some(marks)))
    }

    fn ask(&self, question: &Question) -> Option<bool> {
        self.how.someone.then(|| {
            question.print();
            // 沒回答（Ctrl+D）就是不要。/ No answer (Ctrl+D) is a no.
            matches!(uninstall_cmd::ask(&format!("{} [y/N] ", question.ask)).as_deref(), Some("y" | "yes"))
        })
    }
}

/// 要做的那一件，照手上的名單。/ What is to be done, by the lists at hand.
pub(super) struct Change<'a> {
    pub on: On<'a>,
    pub request: &'a Request,
    /// 等的時候說什麼。/ What is said while waiting.
    pub doing: &'a str,
    /// 看現在是什麼樣子的指令。/ The command that shows how it is now.
    pub see: &'a str,
}

/// 伺服器不收的：那時候的分享是什麼樣子、送的是什麼、它怎麼說。/ What the server wouldn't take: how the sharing was then, what was sent, and what it said.
struct Declined {
    state: Option<String>,
    request: Request,
    why: anyhow::Error,
}

/// 一個改動做到哪裡了；名單重讀幾次都是同一個。/ How far a change has got: one and the same however often the lists are read.
pub(super) struct Making<'a> {
    hands: &'a dyn Hands,
    /// 我的名字。/ My name.
    me: &'a str,
    /// 說過的（問過、寫在設定頁上，或沒有什麼要問的），和是不是整份都看得到。/ What was said (asked about, written on the page, or nothing in it to ask about), and whether all of it was in sight.
    said: Option<(Statement, bool)>,
    /// 說過之後，名單又重讀過。/ The lists were read again since that was said.
    reread: bool,
    /// 人答應過說的那些：在設定頁按了 Enter，或問了說好。那時沒有東西要問的不算：重來的時候有了，就要問。
    /// The person agreed to what was said: Enter on the page, or a yes to the question. Not where there was nothing to ask about: when there is by the time it starts over, it is asked.
    agreed: bool,
    asked: bool,
    declined: Option<Declined>,
}

/// 做了什麼：照哪一份清單、伺服器怎麼回、做之前有沒有問過人。/ What was done: by which list, what the server answered, and whether the person was asked before.
#[derive(Debug)]
pub(super) struct Did {
    pub told: Told,
    pub answer: Value,
    pub asked: bool,
}

#[derive(Debug)]
pub(super) enum Made {
    Done(Did),
    /// 人說不要。/ The person said no.
    Kept,
    /// 要先問，而這裡沒有人可以問。/ It has to be asked about and there is nobody here to ask.
    Unasked(Told, Question),
    /// 伺服器不讓做；裡面是它說的。/ The server won't do it; with what it said.
    Refused(Value),
}

impl<'a> Making<'a> {
    pub fn of(hands: &'a dyn Hands, me: &'a str) -> Making<'a> {
        Making { hands, me, said: None, reread: false, agreed: false, asked: false, declined: None }
    }

    /// 名單要重讀，從頭再來。/ The lists have to be read again, and it starts over.
    pub fn again<T>(&mut self) -> Next<T> {
        self.reread = true;
        Next::Again
    }

    /// 設定頁說了這些，按了 Enter：那就是答應。`whole` = 整份都看得到。/ The page said this and Enter was pressed, which agrees to it. `whole` = all of it was in sight.
    pub fn shown(&mut self, all: Statement, whole: bool) {
        self.agreed = true;
        self.say(all, whole);
    }

    fn say(&mut self, all: Statement, whole: bool) {
        (self.said, self.reread) = (Some((all, whole)), false);
    }

    /// 說過的為什麼不算數了；還算數，或什麼都還沒說，是 None。/ Why what was said no longer counts; None while it does, and when nothing was said yet.
    fn stale(&self, all: &Statement) -> Option<Stale> {
        let (said, whole) = self.said.as_ref()?;
        match (said.same(all), whole, self.reread) {
            (true, true, _) => None,
            (true, false, _) => Some(Stale::Cut),
            (false, _, true) => Some(Stale::Changed),
            (false, _, false) => Some(Stale::Differs),
        }
    }

    /// 問伺服器這幾個各會改到什麼。None = 名單不是它說的那個樣子的（或它不收，而名單要先重讀一次才說得出是怎麼回事）。
    /// 它不收、名單重讀了還是同一個樣子、要送的也一樣：那它說的就是答案。
    /// Ask the server what each of these would change. None = the lists aren't of the state it speaks of (or it won't take it, and only lists that are read again can say what that is about).
    /// When it wouldn't take it, and the lists are of the same state again and the same is to be sent, what it said is the answer.
    pub fn look<'o>(&mut self, on: impl Into<On<'o>>, doing: &str, some: &[Request]) -> Result<Option<Vec<Told>>> {
        let on = on.into();
        if let Some(no) = self.declined.take().filter(|no| no.state.as_deref() == on.state() && some.contains(&no.request)) {
            return Err(in_our_words(no.why));
        }
        let mut all = Vec::new();
        for (request, answer) in some.iter().zip(self.hands.look(doing, some)) {
            match answer {
                Ok(answer) => all.push(on.told(answer, self.me)?),
                Err(why) if declined(&why) => {
                    self.declined = Some(Declined { state: on.state().map(str::to_string), request: request.clone(), why });
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(all.into_iter().collect())
    }

    /// 做它：先問伺服器會改到什麼，要問人的問，再照看過的做。`all` = 要說的全部；`question` = 要不要先問（第二個 = 說過、而為什麼不算數
    /// 了）。說過的還是那樣就不再問。None = 名單要重讀。
    /// Do it: ask the server what it would change, ask the person where that is called for, then do it by what was seen. `all` =
    /// everything there is to say; `question` = whether it has to be asked about (the second = it was said, and why that no longer
    /// counts). What was said and still is so isn't asked about again. None = the lists have to be read again.
    pub fn make(&mut self, change: &Change, all: impl FnOnce(&Told) -> Statement, question: impl FnOnce(&Told, Option<Stale>) -> Option<Question>) -> Result<Option<Made>> {
        let &Change { on, request, doing, see } = change;
        let Some(told) = self.look(on, doing, std::slice::from_ref(request))?.and_then(|all| all.into_iter().next()) else { return Ok(None) };
        if let Some(no) = told.refused().cloned().or_else(|| told.kept_in_vain()) {
            return Ok(Some(Made::Refused(no)));
        }
        let all = all(&told);
        let stale = self.stale(&all);
        let settled = self.agreed && stale.is_none();
        if let Some(question) = if settled { None } else { question(&told, stale) } {
            match self.hands.ask(&question) {
                Some(true) => (self.asked, self.agreed) = (true, true),
                Some(false) => return Ok(Some(Made::Kept)),
                None => return Ok(Some(Made::Unasked(told, question))),
            }
        }
        // 沒有什麼要問的也算說過：別人改的不相干的話，接著做，不停下來。/ With nothing to ask about it counts as said: when somebody changes something that makes no difference it goes on, and doesn't stop.
        self.say(all, true);
        match self.hands.send(doing, request, Marks { seen: told.seen(), state: on.state() }) {
            Ok(answer) => Ok(Some(Made::Done(Did { told, answer, asked: self.asked }))),
            Err(e) if anew(&e) => Ok(None),
            Err(why) if declined(&why) => {
                self.declined = Some(Declined { state: on.state().map(str::to_string), request: request.clone(), why });
                Ok(None)
            }
            Err(e) => Err(unsure(e, see)),
        }
    }
}

/// 送出去之後的錯誤；可能已經做了的話，說怎麼看現在是什麼樣子（`see` = 那個指令）。/ An error after it was sent; when it may have been done all the same, how to see how it is now (`see` = the command for that).
pub(super) fn unsure(e: anyhow::Error, see: &str) -> anyhow::Error {
    if may_be_done(&e) { anyhow!("{e:#}\n{}", tr!("It may have been done all the same. See how it is now: {see}")) } else { e }
}

/// 伺服器不收，而這裡有自己的話可以說的：分享被關掉了，還能做什麼。/ What the server won't take and this has its own words for: sharing is turned off, and what still works.
fn in_our_words(e: anyhow::Error) -> anyhow::Error {
    let off = e.downcast_ref::<api::HttpError>().filter(|h| s(&h.body, "code") == "feature_disabled" && s(&h.body, "feature") == SHARE_FEATURE).map(|h| h.status);
    off.map_or(e, |status| api::Explained { status, message: only_less().to_string() }.into())
}

/// 沒有做，因為跟看過的不一樣了。/ Not done, because it is no longer what was seen.
fn anew(e: &anyhow::Error) -> bool {
    e.downcast_ref::<api::HttpError>().is_some_and(|h| h.status == 409 && s(&h.body, "code") == "share_changed")
}

/// 伺服器不收，什麼都沒做。/ The server won't take it, and nothing was done.
fn declined(e: &anyhow::Error) -> bool {
    e.downcast_ref::<api::HttpError>().is_some_and(|h| matches!(h.status, 400 | 403 | 404 | 409))
}

/// 送出去之後伺服器出錯，或沒有（完整的）回答：可能已經做了。/ It was sent, and the server failed or no (whole) answer came back: it may have been done.
fn may_be_done(e: &anyhow::Error) -> bool {
    match (e.downcast_ref::<api::HttpError>(), e.downcast_ref::<Unreached>()) {
        (Some(h), _) => h.status >= 500,
        (_, Some(unreached)) => unreached.may_have_arrived(),
        _ => !e.is::<api::SignInGone>(),
    }
}

impl Made {
    /// 說結果，回結束碼。`done` = 做了的話，給人看的那幾行。/ Say how it went and return the exit code. `done` = the lines for people when it was done.
    pub fn said<'o>(self, api: &Api, on: impl Into<On<'o>>, json: bool, done: impl FnOnce(&Did)) -> Result<i32> {
        match self {
            Made::Done(did) if json => print_json(&did.told.json(true)).map(|_| 0),
            Made::Done(did) => {
                done(&did);
                Ok(0)
            }
            Made::Kept => {
                ui::say(ui::Mark::Off, ts!("Nothing was changed."));
                Ok(1)
            }
            Made::Unasked(told, q) => {
                q.print();
                ui::say(ui::Mark::Warn, &tr!("Nothing was done: this has to be agreed to. To do it without being asked, add {}.", q.flag));
                if json {
                    let mut out = told.json(false);
                    out.as_object_mut().into_iter().for_each(|o| drop(o.insert("needs".into(), json!(q.flag))));
                    print_json(&out)?;
                }
                Ok(2)
            }
            Made::Refused(no) => Err(refusal(api, on.into(), &no)),
        }
    }
}

/// 做完了：第一句是結果（stdout），其他的是說明（stderr）。/ It is done: the first sentence is the result (stdout), the others explain it (stderr).
pub(super) fn done(lines: Vec<String>) {
    let mut lines = lines.into_iter();
    lines.next().into_iter().for_each(|line| ui::say_out(ui::Mark::Ok, &line));
    lines.for_each(|line| ui::hint(&line));
}

/// 裝置現在沒連上，而有人因此少了東西：該拿掉的金鑰還在上面。`keys` = 伺服器說進不來的人有幾把（None = 沒說）。
/// The device isn't connected now and somebody has less by this: the keys that go are still on it. `keys` = how many the server says belong to those who are out (None = it doesn't say).
pub(super) fn offline(tunnel: &Value, told: &Told, keys: Option<usize>) -> Option<String> {
    if choose::online(tunnel) {
        return None;
    }
    // 還不會說有幾把的話，有人因此進不來了才一定有要拿掉的。/ When it isn't said how many, some come off for sure only where somebody is out.
    if keys.map_or_else(|| told.shuts_out(), |n| n > 0) {
        return Some(tr!("{} is offline: the keys come off once it is back", name_of(tunnel)));
    }
    told.takes_accounts().then(|| tr!("{} is offline: keys for the accounts they lost come off once it is back", name_of(tunnel)))
}

/// 伺服器不讓做：為什麼，和怎麼辦。/ The server won't do it: why, and what to do.
pub(super) fn refusal<'o>(api: &Api, on: impl Into<On<'o>>, no: &Value) -> anyhow::Error {
    match (on.into(), s(no, "code"), s(no, "scope")) {
        (On::Tunnel(on), "step_up_refused", _) => {
            // 不知道自己網址的伺服器只給得出路徑。/ A server that doesn't know its own address can only give the path.
            let link = Some(s(no, "link")).filter(|link| link.starts_with("http")).map_or_else(|| on.page(&api.server), str::to_string);
            api::Explained { status: 403, message: tr!("Nothing was changed: {} asks for a confirmation before anybody gets more access to it, and that works only in the web app.\n{link}", on.name()) }.into()
        }
        // 伺服器給的連結是那條通道的，群組的人要在群組那一頁改。/ The server's link is about the tunnel; who is in a group is changed on the page of the groups.
        (On::Group(group), "step_up_refused", _) => {
            api::Explained { status: 403, message: tr!("Nothing was changed: before anybody gets more access to {}, Telepy asks for a confirmation, and that works only in the web app.\n{}/tunnels/groups", group.asks.join(ts!(", ")), api.server) }.into()
        }
        (_, "token_scope", SHARE_SCOPE) => Lack::Permission.asked(api),
        (On::Tunnel(on), "cannot_keep", _) => anyhow!(cannot_keep(on, no)),
        _ => anyhow!("{}", s(no, "error")),
    }
}

/// 說好要留下的 token 留不下來：是哪幾把、為什麼。/ The tokens that were to be kept can't be: which ones, and why.
fn cannot_keep(on: &Tunnel, no: &Value) -> String {
    let names: Vec<&str> = no.at("tokens").as_array().into_iter().flatten().map(|t| s(t, "name")).collect();
    tr!("Nothing was changed: token {} can't be kept. A kept token becomes yours, and with this you stop managing {} yourself, so it would end all the same.", names.join(ts!(", ")), on.name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// 伺服器寫的「有什麼」：`(權限, 帳號, 群組與建它的人)`。/ "What is held" as the server writes it: `(level, accounts, the group and who made it)`.
    fn held(level: &str, accounts: &[&str], group: Option<(&str, Option<&str>)>) -> Value {
        json!({
            "permission_type": level, "every_account": level == "admin", "accounts": accounts, "expires_at": null,
            "group": group.map(|(name, _)| name), "group_id": group.map(|_| 3), "personal": group.is_some_and(|(_, owner)| owner.is_some()), "owner": group.and_then(|(_, owner)| owner),
        })
    }

    fn person(name: &str, named: bool, before: Value, after: Value) -> Value {
        json!({ "tunnel": { "id": 2, "name": "web" }, "person": { "id": 7, "username": name, "email": "" }, "group": null, "named": named, "more": after.is_object(), "before": before, "after": after, "later": null, "until": null })
    }

    fn group(name: &str, named: bool, before: Value, after: Value) -> Value {
        let mut v = person("", named, before, after);
        v["person"] = Value::Null;
        v["group"] = json!({ "id": 3, "name": name, "members": 2, "personal": true, "owner": "bob" });
        v
    }

    fn told(changes: Vec<Value>, tokens: Value) -> Told {
        Told::answered(json!({ "dry_run": true, "seen": "9f2c", "changes": changes, "tokens": tokens, "refused": null }), "me", Vec::new()).unwrap()
    }

    fn said(lines: Vec<Line>) -> Vec<String> {
        texts(lines).collect()
    }

    fn nas(state: Option<&str>, health: &str) -> Tunnel {
        let none = Value::Null;
        Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas", "health": health })), people: who::People::of(&none, &none, &none, "me", "me"), accounts: Vec::new(), state: state.map(str::to_string) }
    }

    fn with(mut change: Value, more: Value) -> Value {
        for (k, v) in more.as_object().unwrap() {
            change[k] = v.clone();
        }
        change
    }

    /// 沒點名的人會怎麼變，一行一件：變得一樣的寫在一起，說得出為什麼（在誰建的哪個群組裡）；點名的不在裡面。
    /// How those who weren't named change, a line each: people who change alike stand together, with the reason (in which
    /// group, made by whom); the ones named are not among them.
    #[test]
    fn who_else_changes_is_said_a_line_each() {
        let team = Some(("bob-team", Some("bob")));
        let (none, admin, deploy) = (Value::Null, held("admin", &[], None), held("view", &["deploy"], team));
        let later = |before: &Value, after: &Value| json!({ "later": { "from": "someday", "before": before, "after": after } });
        let token = |name: &str, keep: bool| json!({ "id": 3, "name": name, "made_by": "bob", "tunnel_id": 2, "keep": keep });
        let bob = |before: &Value, after: &Value| person("bob", true, before.clone(), after.clone());
        for (what, changes, tokens, want) in [
            ("nobody else", vec![bob(&none, &admin)], json!([]), vec![]),
            (
                "bob's group counts again",
                vec![bob(&none, &admin), with(person("frank", false, none.clone(), deploy.clone()), json!({ "until": "someday" })), with(person("grace", false, none.clone(), deploy.clone()), json!({ "until": "someday" }))],
                json!([]),
                vec!["frank, grace: no access → view, deploy, until someday (in group:bob-team, which bob made)"],
            ),
            (
                "bob's group stops counting, and bob's token too",
                vec![bob(&admin, &none), person("frank", false, deploy.clone(), none.clone()), person("grace", false, deploy.clone(), none.clone())],
                json!([token("deploy-bot", false), token("nightly", true)]),
                vec!["frank, grace: view, deploy → no access (in group:bob-team, which bob made)", "token deploy-bot: stops working (bob made it)"],
            ),
            (
                "only later",
                vec![with(person("frank", false, deploy.clone(), deploy.clone()), later(&deploy, &none))],
                json!([]),
                vec!["frank: from someday on, view, deploy → no access (in group:bob-team, which bob made)"],
            ),
            (
                "now, and again later",
                vec![with(person("frank", false, deploy.clone(), held("edit", &[], Some(("ops", None)))), later(&held("edit", &[], Some(("ops", None))), &none))],
                json!([]),
                vec!["frank: view, deploy → edit, can't sign in (in group:ops)", "frank: from someday on, edit, can't sign in → no access (in group:ops)"],
            ),
            (
                "yourself first, even among the ones named",
                vec![person("dave", false, admin.clone(), none.clone()), person("me", true, admin.clone(), held("view", &[], None))],
                json!([]),
                vec!["you: admin, every account → view, can't sign in", "dave: admin, every account → no access"],
            ),
            // 我自己的東西說「你」，不寫自己的名字。/ What is mine says "you", not my own name.
            (
                "a group and a token of mine",
                vec![person("frank", false, held("view", &["deploy"], Some(("crew", Some("me")))), none.clone())],
                json!([{ "id": 5, "name": "mine", "made_by": "me", "tunnel_id": 2, "keep": false }]),
                vec!["frank: view, deploy → no access (in group:crew, which you made)", "token mine: stops working (you made it)"],
            ),
            // 群組自己的那一筆：裡面有人的話，人的那一行已經說了。/ The group's own entry: with people in it, their line says it.
            ("a group with people", vec![group("bob-team", false, none.clone(), held("view", &["deploy"], None)), person("frank", false, none.clone(), deploy.clone())], json!([]), vec!["frank: no access → view, deploy (in group:bob-team, which bob made)"]),
            ("a group with nobody in it", vec![group("bob-team", false, none.clone(), held("view", &["deploy"], None))], json!([]), vec!["group:bob-team: no access → view, deploy"]),
        ] {
            let _said = Speaking::now(Lang::En);
            assert_eq!(said(told(changes, tokens).others(None)), want, "{what}");
        }
        let many: Vec<Value> = (0..9).map(|i| person(&format!("u{i}"), false, none.clone(), deploy.clone())).collect();
        let all = told(many, json!([token("deploy-bot", false)]));
        for (lang, people, token) in [
            (Lang::En, "u0, u1, u2, u3, u4, u5 and 3 more: no access → view, deploy (in group:bob-team, which bob made)", "token deploy-bot: stops working (bob made it)"),
            (Lang::ZhTw, "u0、u1、u2、u3、u4、u5，另外還有 3 個：沒有存取權 → 檢視，deploy（在 bob 建立的 group:bob-team 裡）", "token deploy-bot：會失效（bob 建的）"),
            (Lang::Ja, "u0、u1、u2、u3、u4、u5 ほか 3 件：アクセスなし → 閲覧、deploy（bob が作った group:bob-team のメンバー）", "トークン deploy-bot：使えなくなります（bob が作成）"),
        ] {
            let _said = Speaking::now(lang);
            assert_eq!(said(all.others(None)), [people, token]);
        }
        let _said = Speaking::now(Lang::En);
        assert_eq!(said(told(vec![bob(&none, &admin), person("frank", false, none.clone(), deploy.clone())], json!([])).named()), ["bob: no access → admin, every account"]);
        let both = told(vec![bob(&admin, &none), person("frank", false, none.clone(), deploy.clone())], json!([]));
        assert_eq!([both.after("bob"), both.after("frank"), both.after("grace")], [Some(&none), Some(&deploy), None], "nothing left, something, and as it was");
        // 設定頁上只說馬上變的，不說到什麼時候。/ A page says only what changes at once, without its end.
        let ends = |change: Value| with(change, json!({ "until": "someday" }));
        let all = told(vec![ends(person("frank", false, none.clone(), deploy.clone())), with(person("grace", false, deploy.clone(), deploy.clone()), later(&deploy, &none))], json!([token("deploy-bot", false)]));
        assert_eq!(said(all.at_once()), ["frank: no access → view, deploy (in group:bob-team, which bob made)", "token deploy-bot: stops working (bob made it)"]);
        assert_eq!(said(all.people_at_once()), ["frank: no access → view, deploy (in group:bob-team, which bob made)"]);
        assert_eq!(all.others(None).len(), 3, "{:?}", all.others(None));
        // 現在照舊、之後才變的：說的是從現在有的，到那時候過了剩下的，不管是提早結束還是延長。中午才開始有的不是這一種，照實說；
        // 馬上就變、之後又變的，之後的那一半也要在，不然那一頁按 Enter 之前沒有人說過。
        // Those for whom nothing changes yet: from what they have to what is left once it is over, whether that comes sooner or later than it would have. Something that only begins at noon is not that, and is told as it is; and for those who change at once and again later, the later half has to be there too, or nobody would have said it before Enter.
        let now = |some: &Value, side: Value| with(person("grace", false, some.clone(), some.clone()), side);
        let lost = "grace: view, deploy → no access (in group:bob-team, which bob made)";
        let back = "no access → view, deploy (in group:bob-team, which bob made)";
        for (what, change, says, then) in [
            ("ends sooner", now(&deploy, later(&deploy, &none)), Some(lost), Some("view, deploy → no access (in group:bob-team, which bob made)")),
            ("ends later than it would have", now(&deploy, later(&none, &deploy)), Some(lost), Some(back)),
            ("less from then on", now(&deploy, later(&deploy, &held("view", &[], Some(("ops", None))))), Some("grace: view, deploy → view, can't sign in (in group:ops)"), Some("view, deploy → view, can't sign in (in group:ops)")),
            ("begins only then", now(&none, later(&none, &deploy)), Some("grace: no access → view, deploy (in group:bob-team, which bob made)"), Some(back)),
            ("changes at once", with(person("grace", false, deploy.clone(), none.clone()), later(&none, &deploy)), Some("grace: no access → view, deploy (in group:bob-team, which bob made)"), Some(back)),
            ("nothing later", now(&deploy, json!({})), None, None),
        ] {
            let all = told(vec![bob(&admin, &admin), change], json!([token("deploy-bot", false)]));
            assert_eq!(said(all.once_ended()), says.into_iter().collect::<Vec<_>>(), "{what}");
            // 同一件事，連那一刻一起說。/ The same thing told with its moment.
            assert_eq!(said(all.later_on()), then.map(|then| format!("grace: from someday on, {then}")).into_iter().collect::<Vec<_>>(), "{what}");
        }
        // 留得下 token 的指令說怎麼寫；說好留下的不再列。/ A command that can keep the tokens says how; one that is to be kept is not listed.
        // 只留得下點名的那個人建的：跟著失去「管理」的別人建的，說不了怎麼留。/ Only the ones the named person made can be kept: for those of somebody else who stops being an ADMIN along with them there is nothing to write.
        let ends = told(vec![], json!([token("deploy-bot", false), json!({ "id": 9, "name": "my bot", "made_by": "bob", "tunnel_id": 2, "keep": false }), json!({ "id": 11, "name": "nightly", "made_by": "dave", "tunnel_id": 2, "keep": false })]));
        assert_eq!(
            said(ends.others(Some("bob"))),
            ["token deploy-bot: stops working (bob made it; to keep it: --keep-token deploy-bot)", &format!("token my bot: stops working (bob made it; to keep it: --keep-token {})", choose::shell_word("my bot")), "token nightly: stops working (dave made it)"]
        );
        assert_eq!(said(ends.keeping(&[9, 11]).others(None)), ["token deploy-bot: stops working (bob made it)"]);
        assert_eq!((ends.ends("bob"), ends.keeping(&[3]).ends("bob"), ends.ends("me")), (vec![3, 9], vec![9], vec![]));
        assert_eq!(ends.keeping(&[]), ends);
        assert_eq!((ends.kept(), ends.keeping(&[11, 9, 99]).kept()), (vec![], vec![9, 11]));
    }

    /// 伺服器列得出每一刻的話，不一樣的每一段各一行，不是只有代表全部的那一刻；設定頁上，馬上的和之後的分開說。按了 Enter 之後比的，也是全部。
    /// From a server that lists every moment, each stretch that differs has a line of its own, and not just the one moment that stands for all; a page tells those at once and those later apart. What is compared after its Enter is all of them, too.
    #[test]
    fn every_later_change_has_a_line_of_its_own() {
        let _said = Speaking::now(Lang::En);
        let (team, noon, night) = (Some(("bob-team", Some("bob"))), "2126-12-25T04:00:00Z", "2126-12-25T12:00:00Z");
        let (none, admin, edit, deploy, shift) = (Value::Null, held("admin", &[], None), held("edit", &["pi"], None), held("view", &["deploy"], team), held("view", &["pi"], Some(("ops", None))));
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        let step = |from: Option<&str>, before: &Value, after: &Value| json!({ "from": from, "before": before, "after": after, "more": false });
        // `one` = 代表全部的那一刻（`later`），舊的 `telepy` 只看它。/ `one` = the moment that stands for all (`later`), the only one an older `telepy` looks at.
        let entry = |name: &str, steps: Vec<Value>, one: Option<usize>, until: Option<&str>| {
            let later = one.map(|i| json!({ "from": steps[i]["from"], "before": steps[i]["before"], "after": steps[i]["after"] }));
            with(person(name, false, steps[0]["before"].clone(), steps[0]["after"].clone()), json!({ "later": later, "until": until, "steps": steps }))
        };
        let lines = |all: &[&str]| all.iter().map(|line| line.to_string()).collect::<Vec<_>>();
        let twice = told(vec![entry("frank", vec![step(None, &deploy, &deploy), step(Some(noon), &deploy, &none), step(Some(night), &none, &shift)], Some(1), None)], json!([]));
        let (gone, back) = ("view, deploy → no access (in group:bob-team, which bob made)", "no access → view, pi (in group:ops)");
        let both = [format!("frank: from {} on, {gone}", at(noon)), format!("frank: from {} on, {back}", at(night))];
        assert_eq!((said(twice.others(None)), said(twice.at_once()), said(twice.later_on())), (both.to_vec(), vec![], both.to_vec()));
        assert_eq!(said(twice.once_ended()), [format!("frank: {gone}"), format!("frank: {back}")]);
        assert_eq!(twice.on_each("frank").into_iter().map(|(on, what)| format!("{on}, {what}")).collect::<Vec<_>>(), [format!("web, from {} on, {gone}", at(noon)), format!("web, from {} on, {back}", at(night))]);
        // 到什麼時候為止，只在真的是這個改動給到那時候才說：群組反正到那時候會給的，沒有「到」。/ An end is told only where it is this change that gives it until then: what a group would give from then on anyway has none.
        for (what, steps, until, says) in [
            ("for a while", vec![step(None, &none, &deploy), step(Some(noon), &none, &none)], Some(noon), format!("frank: no access → view, deploy, until {} (in group:bob-team, which bob made)", at(noon))),
            ("a group would have given it later anyway", vec![step(None, &none, &deploy), step(Some(noon), &deploy, &deploy)], Some(noon), "frank: no access → view, deploy (in group:bob-team, which bob made)".into()),
        ] {
            assert_eq!(said(told(vec![entry("frank", steps, None, until)], json!([])).others(None)), [says], "{what}");
        }
        // 只有前面一樣的人：一樣的那一行寫在一起，之後的各說各的。/ Two who change alike only at first: they share the line in which they do, and each has their own for what follows.
        let two = told(vec![entry("frank", vec![step(None, &admin, &edit)], None, None), entry("grace", vec![step(None, &admin, &edit), step(Some(noon), &shift, &edit)], Some(1), None)], json!([]));
        assert_eq!(said(two.others(None)), lines(&["frank, grace: admin, every account → edit, pi", &format!("grace: from {} on, view, pi → edit, pi", at(noon))]));
    }

    /// 改一個群組的時候，同名的群組分得出是哪一個，之後哪一刻才出現的也一樣。/ When a group is changed, groups of one name are told apart, one that shows only at a later moment included.
    #[test]
    fn groups_of_one_name_are_told_apart_at_every_moment() {
        let _said = Speaking::now(Lang::En);
        let (none, ops, noon, night) = (Value::Null, held("view", &["pi"], Some(("ops", None))), "2126-12-25T04:00:00Z", "2126-12-25T12:00:00Z");
        let mut other = ops.clone();
        other["group_id"] = json!(9);
        let step = |from: Option<&str>, before: &Value, after: &Value| json!({ "from": from, "before": before, "after": after, "more": false });
        let steps = json!([step(None, &none, &ops), step(Some(noon), &none, &none), step(Some(night), &none, &other)]);
        let frank = with(person("frank", true, none.clone(), ops.clone()), json!({ "until": noon, "steps": steps }));
        let mine = Mine { id: 4, name: "crew".into(), entry: Value::Null, asks: Vec::new() };
        let told = Told::of_group(json!({ "dry_run": true, "seen": "9f2c", "changes": [frank], "tokens": [], "refused": null }), "me", &mine).unwrap();
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        assert_eq!(said(told.named()), [format!("frank: no access → view, pi, until {} (in group:ops (group-id:3))", at(noon)), format!("frank: from {} on, no access → view, pi (in group:ops (group-id:9))", at(night))]);
    }

    /// 裝置沒連上時，該拿掉的金鑰還在上面：進不來了的人有幾把由伺服器說；還進得來、但少了帳號的人也一樣要說。只動到期限、只多不少的不說。
    /// While the device is away the keys that go are still on it: how many of those who are out is the server's to say, and somebody who still gets in but with fewer accounts is told about as well. Not when only an end changes, or when there is only more.
    #[test]
    fn keys_stay_on_a_device_that_is_away() {
        let _said = Speaking::now(Lang::En);
        let (none, admin, both, pi) = (Value::Null, held("admin", &[], None), held("view", &["pi", "root"], None), held("view", &["pi"], None));
        let gone = Some("nas is offline: the keys come off once it is back");
        let fewer = Some("nas is offline: keys for the accounts they lost come off once it is back");
        for (what, health, before, after, keys, says) in [
            ("out, with a key", "offline", &pi, &none, Some(1), gone),
            ("out, without one", "offline", &pi, &none, Some(0), None),
            ("out, and the server doesn't say", "offline", &pi, &none, None, gone),
            ("out, who couldn't sign in there, and the server doesn't say", "offline", &held("view", &[], None), &none, None, None),
            ("an ADMIN who is out, and the server doesn't say", "offline", &admin, &none, None, gone),
            ("one account less", "offline", &both, &pi, Some(0), fewer),
            ("one account less, by a server that doesn't say", "offline", &both, &pi, None, fewer),
            ("no longer every account", "offline", &admin, &pi, None, fewer),
            ("another account instead", "offline", &pi, &held("view", &["root"], None), None, fewer),
            ("one account more", "offline", &pi, &both, None, None),
            ("every account instead of some", "offline", &pi, &admin, None, None),
            ("the same accounts", "offline", &both, &both, None, None),
            ("connected", "online", &both, &none, Some(2), None),
        ] {
            let told = told(vec![person("bob", true, before.clone(), after.clone())], json!([]));
            assert_eq!(offline(&nas(None, health).device.tunnel, &told, keys).as_deref(), says, "{what}");
        }
    }

    /// 同名的群組說得出是哪一個；人多的一行只寫前幾個，但第七個人換了一個就不是同一句話。
    /// Of groups by one name it is told which one it is; a line about many people names only the first few, and yet with another seventh person it isn't the same line.
    #[test]
    fn a_line_tells_which_group_and_is_about_everybody_in_it() {
        let _said = Speaking::now(Lang::En);
        let (none, ops) = (Value::Null, held("view", &["pi"], Some(("ops", None))));
        let twins = |changes: Vec<Value>, twins: Vec<i64>| Told { names: Names { twins, ..Names::default() }, ..told(changes, json!([])) };
        let one = || vec![person("frank", false, none.clone(), ops.clone())];
        let empty = || vec![group("ops", false, none.clone(), held("view", &["pi"], None))];
        for (changes, others, says) in [
            (one(), vec![], "frank: no access → view, pi (in group:ops)"),
            (one(), vec![3], "frank: no access → view, pi (in group:ops (group-id:3))"),
            (one(), vec![4], "frank: no access → view, pi (in group:ops)"),
            (empty(), vec![3], "group:ops (group-id:3): no access → view, pi"),
        ] {
            assert_eq!(said(twins(changes, others).others(None)), [says]);
        }
        let crowd = |last: &str| told(["a", "b", "c", "d", "e", "f", last].map(|name| person(name, false, none.clone(), ops.clone())).to_vec(), json!([])).others(None);
        assert_eq!(said(crowd("g")), said(crowd("h")));
        assert!(crowd("g") == crowd("g") && crowd("g") != crowd("h"));
    }

    /// 說好要留下的 token 留不下來：說是哪幾把、為什麼。/ A token that was to be kept can't be: which one it is, and why.
    #[test]
    fn a_token_that_cant_be_kept_is_named() {
        let _said = Speaking::now(Lang::En);
        let no = json!({ "code": "cannot_keep", "error": "Nothing was done", "tokens": [{ "id": 1, "name": "deploy-bot" }, { "id": 2, "name": "nightly" }] });
        let says = "Nothing was changed: token deploy-bot, nightly can't be kept. A kept token becomes yours, and with this you stop managing nas yourself, so it would end all the same.";
        let api = Api::with_token("https://t.example", "x").unwrap();
        assert_eq!(refusal(&api, &nas(None, "online"), &no).to_string(), says);
    }

    /// 什麼時候先問：還沒說過的，會動到別人、或那之後群組給得更多才問；說過而不算數了（沒寫完、不一樣、有人改了）就連點名的一起整份再說；`--yes` 不問。
    /// When it asks first: with nothing said yet, when others are reached or a group gives more later on; once what was said no longer counts (not all of it in sight, something else than the page said, changed by somebody) the whole of it is told again, the one named included; never with `--yes`.
    #[test]
    fn it_asks_when_others_are_reached_or_a_group_gives_more() {
        let _said = Speaking::now(Lang::En);
        let (bob, frank) = (person("bob", true, Value::Null, held("admin", &[], None)), with(person("frank", false, Value::Null, held("view", &[], None)), json!({ "until": "someday" })));
        let (alone, both) = (told(vec![bob.clone()], json!([])), told(vec![bob, frank.clone()], json!([])));
        // erin 自己的設定到中午。/ erin's own settings end at noon.
        let (noon, two) = ("2026-12-31T12:00:00Z", "2026-12-31T14:00:00Z");
        let (view, edit, admin, none) = (held("view", &["pi"], None), held("edit", &["pi"], None), held("admin", &[], None), Value::Null);
        let ops = |level: &str| held(level, &["pi"], Some(("ops", Some("carol"))));
        let erin = |more: Value| with(person("erin", true, view.clone(), view.clone()), more);
        // 每一刻：從什麼時候起、不改有什麼、改了有什麼、改了的是不是比較多。/ Every moment: from when, what there is without it and with it, and whether it is more.
        let steps = |all: &[(Option<&str>, &Value, &Value, bool)]| {
            let steps: Vec<Value> = all.iter().map(|(from, before, after, more)| json!({ "from": from, "before": before, "after": after, "more": more })).collect();
            told(vec![erin(json!({ "steps": steps }))], json!([]))
        };
        let same = (None, &view, &view, false);
        let sooner = steps(&[same, (Some(noon), &view, &ops("admin"), true)]);
        let older = |more: Value| told(vec![erin(more)], json!([]));
        let raised = json!({ "more": true, "after": admin });
        let gives = "Once their own settings end, a group takes over and gives more than if you change nothing:";
        let other = "frank: no access → view, can't sign in, until someday";
        let (has, will) = ("bob has now: no access", "bob can do everything");
        for (what, told, over, stale, yes, want) in [
            ("only the ones named", &alone, None, None, false, vec![]),
            ("others too", &both, None, None, false, vec!["Others change with it:", other]),
            ("a group gives more once their own are over", &sooner, Some(noon), None, false, vec![gives, has, will]),
            ("the same, and then nothing any more", &steps(&[same, (Some(noon), &view, &ops("admin"), true), (Some(two), &view, &none, false)]), Some(noon), None, false, vec![gives, has, will]),
            ("less right after, and more later on", &steps(&[(None, &admin, &admin, false), (Some(noon), &admin, &ops("edit"), false), (Some(two), &view, &ops("edit"), true)]), Some(noon), None, false, vec![gives, has, will]),
            ("more at once, and a group goes on giving it", &steps(&[(None, &view, &admin, true)]), Some(noon), None, false, vec![gives, has, will]),
            ("the same, told by a server up to 3.2", &older(raised.clone()), Some(noon), None, false, vec![gives, has, will]),
            ("later on, told by a server up to 3.2", &older(json!({ "more": true, "later": { "from": noon, "before": view, "after": ops("admin") } })), Some(noon), None, false, vec![gives, has, will]),
            ("a group gives more, and others change too", &told(vec![erin(sooner.answer.at("changes").at(0).clone()), frank], json!([])), Some(noon), None, false, vec![gives, has, will, other]),
            ("a group gives more, and told not to ask", &sooner, Some(noon), None, true, vec![]),
            // 沒有結束，或說的是一個群組：多出來的就是要給的。/ No end to it, or it is a group's share: what is more is the very thing that is given.
            ("more later on by what is given itself", &sooner, None, None, false, vec![]),
            ("a group gives the same once their own are over", &steps(&[same, (Some(noon), &view, &ops("view"), false)]), Some(noon), None, false, vec![]),
            ("more only until their own are over", &steps(&[(None, &view, &edit, true), (Some(noon), &view, &none, false)]), Some(noon), None, false, vec![]),
            ("the same, told by a server up to 3.2", &older(with(raised, json!({ "until": noon }))), Some(noon), None, false, vec![]),
            ("the page said something else", &both, None, Some(Stale::Differs), false, vec!["This is not what the page said, so nothing was done yet. What it would do:", has, will, other]),
            ("not all of the page was in sight", &alone, None, Some(Stale::Cut), false, vec!["The window was too small to show all of this, so nothing was done yet:", has, will]),
            ("changed meanwhile", &alone, None, Some(Stale::Changed), false, vec!["Somebody changed this just now, so nothing was done yet. What it would do by now:", has, will]),
            ("changed meanwhile, and a group gives more", &sooner, Some(noon), Some(Stale::Changed), false, vec!["Somebody changed this just now, so nothing was done yet. What it would do by now:", has, will]),
            ("told not to ask", &both, None, None, true, vec![]),
            ("changed meanwhile, and told not to ask", &both, None, Some(Stale::Changed), true, vec![]),
        ] {
            let asks = Asks { yes, keepable: None, over, ask: "Go on?".into() };
            let about = || vec![has.to_string(), will.to_string()];
            assert_eq!(asks.first(told, stale, about).map(|q| q.lines).unwrap_or_default(), want, "{what}");
        }
    }

    /// 名字裡有逗號的帳號：寫出來一樣，能用的不一樣，就還是變了。/ An account with a comma in its name: written the same, yet something else can be used, so it is a change.
    #[test]
    fn what_only_looks_the_same_is_a_change() {
        let _said = Speaking::now(Lang::En);
        let moves = |after: &[&str]| said(told(vec![person("bob", true, held("view", &["pi, root"], None), held("view", after, Some(("ops", None))))], json!([])).named());
        assert_eq!(moves(&["pi", "root"]), ["bob: view, pi, root → view, pi, root (in group:ops)"]);
        assert_eq!(moves(&["pi, root"]), [""; 0]);
    }

    /// 名單和伺服器說的是不是同一刻：照兩邊的記號，和改動裡通道的名稱（它是從另一份名單來的）。沒有記號的伺服器當作是。
    /// Whether the lists and what the server says are of one moment: by the marks on both sides, and by the tunnel's name in the changes (which comes from another list). A server without marks is taken at its word.
    #[test]
    fn the_lists_and_the_answer_are_of_one_moment() {
        let answer = |state: Value, name: &str| {
            let mut change = person("bob", true, Value::Null, held("view", &[], None));
            change["tunnel"] = json!({ "id": 7, "name": name });
            Told::answered(json!({ "dry_run": true, "seen": "a", "states": state, "changes": [change], "tokens": [] }), "me", Vec::new()).unwrap()
        };
        for (what, lists, state, name, same) in [
            ("the same mark", Some("s1"), json!({ "7": "s1", "8": "s2" }), "nas", true),
            ("another mark", Some("s1"), json!({ "7": "s2" }), "nas", false),
            ("the mark is another tunnel's", Some("s1"), json!({ "8": "s2" }), "nas", true),
            ("the tunnel was given another name", Some("s1"), json!({ "7": "s1" }), "nas-2", false),
            ("a server without marks", None, Value::Null, "nas", true),
        ] {
            assert_eq!(answer(state, name).speaks_of(&nas(lists, "online")), same, "{what}");
        }
        // 沒有清單的回答是沒讀到，不是「沒有人會變」；沒說只是問問的，是已經做了的那一種。
        // An answer without its lists wasn't read; it isn't "nobody changes". One that doesn't say it was only asked is of the kind where it has been done.
        let lists = |dry_run: Value| json!({ "dry_run": dry_run, "changes": [], "tokens": [] });
        assert!(Told::answered(lists(json!(true)), "me", Vec::new()).is_ok());
        for body in [json!({ "dry_run": true, "tokens": [] }), json!({ "dry_run": true, "changes": [] }), lists(json!(false)), lists(Value::Null), json!({ "message": "shared" })] {
            assert!(Told::answered(body.clone(), "me", Vec::new()).is_err(), "{body}");
        }
    }

    type Answer = std::result::Result<Value, (u16, Value)>;

    /// 伺服器與人的回答都是寫好的，做了什麼依序記下來。/ The server's answers and the person's are scripted, and what is done is written down in turn.
    struct Script {
        answers: std::cell::RefCell<std::vec::IntoIter<Answer>>,
        person: std::cell::RefCell<std::vec::IntoIter<bool>>,
        did: std::cell::RefCell<Vec<String>>,
    }

    impl Script {
        fn of(answers: Vec<Answer>, person: &[bool]) -> Script {
            Script { answers: std::cell::RefCell::new(answers.into_iter()), person: std::cell::RefCell::new(person.to_vec().into_iter()), did: std::cell::RefCell::default() }
        }

        fn note(&self, what: String) {
            self.did.borrow_mut().push(what);
        }

        fn answer(&self) -> Result<Value> {
            let answer = self.answers.borrow_mut().next().expect("one request too many");
            answer.map_err(|(status, body)| if status == 0 { anyhow!("cut off") } else { api::HttpError { status, body }.into() })
        }
    }

    impl Hands for Script {
        fn look(&self, _: &str, some: &[Request]) -> Vec<Result<Value>> {
            some.iter().map(|_| self.note("-".into())).map(|()| self.answer()).collect()
        }

        fn send(&self, _: &str, _: &Request, marks: Marks) -> Result<Value> {
            self.note(marks.state.map_or_else(|| marks.seen.to_string(), |state| format!("{}@{state}", marks.seen)));
            self.answer()
        }

        fn ask(&self, question: &Question) -> Option<bool> {
            self.note(format!("?{}", question.ask));
            self.person.borrow_mut().next()
        }
    }

    /// 先問、照看過的那一份做。名單和伺服器說的不是同一刻的，就重讀名單再來；它不收的也重讀一次，名單沒變才算它的。說過的話
    /// 還是那些就不再問一次，不一樣了就再問，不自己接著做。
    /// Ask first, then do it by the list that was seen. When the lists and what the server says aren't of one moment the lists are
    /// read again, and also when it won't take it, which counts only once the lists are as they were. What was said and still is so
    /// isn't asked about twice; when it no longer is, it is asked about again and nothing goes on by itself.
    #[test]
    fn a_change_is_made_by_the_list_that_was_seen() {
        // 伺服器說的：分享是哪一個樣子（"" = 不會說）、清單的記號、還會牽動誰。/ What the server says: the state of the sharing ("" = it doesn't say), the list's mark, who else changes.
        let says = |state: &str, seen: &str, others: &[&str]| {
            let others: Vec<Value> = others.iter().map(|name| person(name, false, Value::Null, held("view", &[], None))).collect();
            Ok(json!({ "dry_run": true, "seen": seen, "states": if state.is_empty() { json!(null) } else { json!({ "7": state }) }, "changes": others, "tokens": [], "refused": null }))
        };
        // 說的還是一樣（`told.others`），而現在點名的人之後有更多：要問的是這個。/ It reads the same (`told.others`), and by now the one named has more later on: that is what is asked about.
        let more = |state: &str, seen: &str| {
            let mut dave = person("dave", true, held("view", &["pi"], None), held("view", &["pi"], None));
            dave["more"] = json!(true);
            Ok(json!({ "dry_run": true, "seen": seen, "states": { "7": state }, "changes": [dave], "tokens": [], "refused": null }))
        };
        let done = || Ok(json!({ "message": "shared" }));
        let changed = || Err((409, json!({ "code": "share_changed", "error": "no longer so" })));
        let no = |status: u16| Err((status, json!({ "error": "no" })));
        let refused = || Ok(json!({ "dry_run": true, "seen": "a", "states": { "7": "s1" }, "changes": [], "tokens": [], "refused": { "code": "step_up_refused", "error": "no" } }));
        // 一把會失效的 token，留不留（`keep`），而我自己之後是（或不再是）「管理」；v2.52.0 兩種都說留得下來。/ One token that ends, to be kept or not, with me an ADMIN afterwards or no longer one; v2.52.0 says of both that it is kept.
        let keeps = |me: Value, keep: bool| Ok(json!({ "dry_run": true, "seen": "a", "changes": [person("me", false, held("admin", &[], Some(("team", Some("bob")))), me)], "tokens": [{ "id": 1, "name": "deploy-bot", "made_by": "bob", "tunnel_id": 7, "keep": keep }], "refused": null }));
        /// 設定頁說過還會牽動誰，和是不是整份看得到。/ Who else a page said would change, and whether all of it was in sight.
        type Page<'a> = Option<(&'a [&'a str], bool)>;
        const FRANK: &[&str] = &["frank"];
        // (名單依序是哪一個樣子的、那一頁、伺服器依序的回答、人依序的回答（空的 = 沒有人）、依序做了什麼、結果)
        // 做了什麼：`-` = 只是問，`a@s1` = 照 a 這一份、s1 這個樣子做，`?` = 問人（後面是為什麼再問），`read` = 重讀名單。
        // (the states of the lists in turn, the page, the server's answers in turn, the person's (none = nobody there), what was done in turn, what came of it)
        // What was done: `-` = only asking, `a@s1` = doing it by the list a and the state s1, `?` = asking the person (followed by why again), `read` = the lists read again.
        let cases: Vec<(&str, &[&str], Page, Vec<Answer>, &[bool], &str, &str)> = vec![
            ("nobody else changes", &["s1"], None, vec![says("s1", "a", &[]), done()], &[], "- a@s1", "Done shared"),
            ("others do, and that is fine", &["s1"], None, vec![says("s1", "a", FRANK), done()], &[true], "- ? a@s1", "Done asked shared"),
            ("others do, and it isn't", &["s1"], None, vec![says("s1", "a", FRANK)], &[false], "- ?", "Kept"),
            ("others do, and nobody is there", &["s1"], None, vec![says("s1", "a", FRANK)], &[], "- ?", "Unasked --yes"),
            ("the lists are older than what the server says", &["s1", "s2"], None, vec![says("s2", "a", &[]), says("s2", "b", &[]), done()], &[], "- read - b@s2", "Done shared"),
            ("they are, and nobody was asked by the old ones", &["s1", "s2"], None, vec![says("s2", "a", FRANK), says("s2", "b", FRANK)], &[false], "- read - ?", "Kept"),
            // 看過之後有人改了：說的還是一樣就接著做，不一樣就（再）問。/ Changed after it was seen: while it says the same it goes on, and otherwise it is asked about (again).
            ("changed in between, and it says the same", &["s1", "s2"], None, vec![says("s1", "a", &[]), changed(), says("s2", "b", &[]), done()], &[], "- a@s1 read - b@s2", "Done shared"),
            ("changed in between, and others change now", &["s1", "s2"], None, vec![says("s1", "a", &[]), changed(), says("s2", "b", FRANK), done()], &[true], "- a@s1 read - ?Changed b@s2", "Done asked shared"),
            ("changed in between, and nobody is there", &["s1", "s2"], None, vec![says("s1", "a", &[]), changed(), says("s2", "b", FRANK)], &[], "- a@s1 read - ?Changed", "Unasked --yes"),
            // 沒有東西要問的不算答應過：重來的時候有了，就要問。/ Nothing to ask about is no yes: when there is something once it starts over, it is asked.
            ("changed in between, reads the same, and has to be asked about by now", &["s1", "s2"], None, vec![says("s1", "a", &[]), changed(), more("s2", "b"), done()], &[true], "- a@s1 read - ? b@s2", "Done asked shared"),
            ("the same, and nobody is there", &["s1", "s2"], None, vec![says("s1", "a", &[]), changed(), more("s2", "b")], &[], "- a@s1 read - ?", "Unasked --yes"),
            ("asked about that, changed since, and it says the same", &["s1", "s2"], None, vec![more("s1", "a"), changed(), more("s2", "b"), done()], &[true], "- ? a@s1 read - b@s2", "Done asked shared"),
            ("asked, changed since, and it says the same", &["s1", "s2"], None, vec![says("s1", "a", FRANK), changed(), says("s2", "b", FRANK), done()], &[true], "- ? a@s1 read - b@s2", "Done asked shared"),
            ("asked, changed since, and fine by the new one", &["s1", "s2"], None, vec![says("s1", "a", FRANK), changed(), says("s2", "b", &["frank", "grace"]), done()], &[true, true], "- ? a@s1 read - ?Changed b@s2", "Done asked shared"),
            ("asked, changed since, and no longer wanted", &["s1", "s2"], None, vec![says("s1", "a", FRANK), changed(), says("s2", "b", &[])], &[true, false], "- ? a@s1 read - ?Changed", "Kept"),
            // 設定頁說過的：按了 Enter 就是答應。/ What a page said: its Enter was the yes.
            ("the page said so", &["s1"], Some((FRANK, true)), vec![says("s1", "a", FRANK), done()], &[], "- a@s1", "Done shared"),
            ("the page said so, and not all of it was in sight", &["s1"], Some((FRANK, false)), vec![says("s1", "a", FRANK), done()], &[true], "- ?Cut a@s1", "Done asked shared"),
            ("the page said otherwise", &["s1"], Some((&[], true)), vec![says("s1", "a", FRANK)], &[false], "- ?Differs", "Kept"),
            ("changed while the page was open, and it says the same", &["s1", "s2"], Some((FRANK, true)), vec![says("s2", "a", FRANK), says("s2", "b", FRANK), done()], &[], "- read - b@s2", "Done shared"),
            ("changed while the page was open", &["s1", "s2"], Some((FRANK, true)), vec![says("s2", "a", &[]), says("s2", "b", &[])], &[false], "- read - ?Changed", "Kept"),
            // 伺服器不收：名單先重讀，還是同一個樣子的才算。/ The server won't take it: the lists are read again first, and it counts only when they are of the same state.
            ("refused", &["s1"], None, vec![refused()], &[true], "-", "Refused no"),
            ("not taken", &["s1", "s1"], None, vec![no(400)], &[true], "- read", "error 400"),
            ("not taken by older lists", &["s1", "s2"], None, vec![no(404), says("s2", "a", &[]), done()], &[], "- read - a@s2", "Done shared"),
            ("not taken once it was agreed to", &["s1", "s1"], None, vec![says("s1", "a", FRANK), no(404)], &[true], "- ? a@s1 read", "error 404"),
            // 409 不都是「跟看過的不一樣了」。/ Not every 409 says that it is no longer what was seen.
            ("a conflict of another kind", &["s1", "s1"], None, vec![says("s1", "a", &[]), no(409)], &[], "- a@s1 read", "error 409"),
            ("not taken once it was agreed to, and fine by the new lists", &["s1", "s2"], None, vec![says("s1", "a", FRANK), no(403), says("s2", "b", FRANK), done()], &[true], "- ? a@s1 read - b@s2", "Done asked shared"),
            // 不是「不收」的錯誤，重讀名單也沒有用；做的時候出的錯，說得出可能已經做了。/ Errors of another kind aren't helped by reading the lists again; of one on doing it, it is told that it may have been done.
            ("signed out", &["s1"], None, vec![no(401)], &[], "-", "error 401"),
            ("too many requests", &["s1"], None, vec![says("s1", "a", &[]), no(429)], &[], "- a@s1", "error 429"),
            ("the server fails before anything is done", &["s1"], None, vec![no(502)], &[], "-", "error 502"),
            ("the server fails on doing it", &["s1"], None, vec![says("s1", "a", &[]), no(502)], &[], "- a@s1", "may be done"),
            ("the answer is cut off on doing it", &["s1"], None, vec![says("s1", "a", &[]), Err((0, Value::Null))], &[], "- a@s1", "may be done"),
            // 還不會說分享是哪一個樣子的伺服器：照清單的記號做。/ A server that doesn't say the state yet: it goes by the list's mark.
            ("an older server", &[""], None, vec![says("", "a", &[]), done()], &[], "- a", "Done shared"),
            ("an older server, changed in between", &["", ""], None, vec![says("", "a", &[]), changed(), says("", "b", FRANK), done()], &[true], "- a read - ?Changed b", "Done asked shared"),
            ("an older server that won't take it", &["", ""], None, vec![no(400)], &[], "- read", "error 400"),
            // 我自己也因此不再是「管理」：留下的那把馬上又會被它撤銷，所以不做。/ By this I stop being an ADMIN myself, and it would revoke the kept token right after: not done.
            ("an older server, and I am out by this", &[""], None, vec![keeps(Value::Null, true)], &[true], "-", "Refused cannot_keep"),
            ("an older server, and I am lowered by this", &[""], None, vec![keeps(held("view", &[], None), true)], &[true], "-", "Refused cannot_keep"),
            ("an older server, and I stay an ADMIN", &[""], None, vec![keeps(held("admin", &[], None), true), done()], &[], "- a", "Done shared"),
            ("I am out by this, and the token ends with it", &[""], None, vec![keeps(Value::Null, false), done()], &[true], "- ? a", "Done asked shared"),
            // 不認得 `dry_run` 的伺服器已經做了：停下來說清楚。/ A server that doesn't know `dry_run` has done it: stop, and say so.
            ("a server that can't be asked first", &["s1"], None, vec![done()], &[true], "-", "error"),
            ("it never stops changing", &["s1"], None, (0..10).map(|i| if i % 2 == 0 { says("s1", "a", &[]) } else { changed() }).collect(), &[], "- a@s1 read - a@s1 read - a@s1 read - a@s1 read - a@s1", "error"),
        ];
        let statement = |others: Vec<Line>| Statement { others, ..Statement::default() };
        for (what, lists, page, answers, person_says, did, want) in cases {
            let script = Script::of(answers, person_says);
            let request = Request { method: Method::PATCH, path: "/share".into(), body: None };
            let mut making = Making::of(&script, "me");
            if let Some((others, whole)) = page {
                let said = told(others.iter().map(|name| person(name, false, Value::Null, held("view", &[], None))).collect(), json!([]));
                making.shown(statement(said.others(None)), whole);
            }
            let state = |at: usize| Some(lists[at.min(lists.len() - 1)]).filter(|state| !state.is_empty());
            let read = |at: &(usize, Tunnel)| {
                script.note("read".into());
                Ok((at.0 + 1, nas(state(at.0 + 1), "online")))
            };
            let once = |at: &(usize, Tunnel)| {
                let change = Change { on: (&at.1).into(), request: &request, doing: "", see: "telepy share ls nas" };
                let question = |told: &Told, stale: Option<Stale>| {
                    let why = stale.map(|why| format!("{why:?}")).unwrap_or_default();
                    (stale.is_some() || !told.others(None).is_empty() || told.more_once_over("2026-12-25T04:00:00Z")).then(|| Question { lines: vec![], ask: why, flag: "--yes" })
                };
                Ok(match making.make(&change, |told| statement(told.others(None)), question)? {
                    Some(made) => Next::Done(made),
                    None => making.again(),
                })
            };
            let got = match rounds(&mut (0, nas(state(0), "online")), read, once).map(Option::unwrap) {
                Ok(Made::Done(did)) => format!("Done{} {}", if did.asked { " asked" } else { "" }, s(&did.answer, "message")),
                Ok(Made::Kept) => "Kept".into(),
                Ok(Made::Unasked(_, q)) => format!("Unasked {}", q.flag),
                Ok(Made::Refused(body)) => format!("Refused {}", if s(&body, "code") == "cannot_keep" { "cannot_keep" } else { s(&body, "error") }),
                Err(e) if e.to_string().contains("telepy share ls nas") => "may be done".into(),
                Err(e) => e.downcast_ref::<api::HttpError>().map_or("error".into(), |h| format!("error {}", h.status)),
            };
            assert_eq!((got.as_str(), script.did.borrow().join(" ").as_str()), (want, did), "{what}");
        }
    }

    /// 好幾個請求一起問的（設定頁的每一種選法），有一個不是名單那個樣子的就重讀；一個都不必問的，什麼都不送。
    /// Several asked about at once (every choice of a page): when one of them isn't of the lists' state they are read again; with none to ask about, nothing is sent.
    #[test]
    fn what_a_page_can_choose_is_asked_about_at_once() {
        let answer = |state: &str| Ok(json!({ "dry_run": true, "seen": "a", "states": { "7": state }, "changes": [], "tokens": [] }));
        for (answers, want) in [(vec![], Some(0)), (vec![answer("s1"), answer("s1")], Some(2)), (vec![answer("s1"), answer("s2")], None)] {
            let some: Vec<Request> = answers.iter().map(|_| Request { method: Method::PATCH, path: "/share".into(), body: None }).collect();
            let script = Script::of(answers, &[]);
            let told = Making::of(&script, "me").look(&nas(Some("s1"), "online"), "", &some).unwrap();
            assert_eq!(told.map(|all| all.len()), want);
        }
    }

    /// 伺服器說的不行，只算在那時候要送的那一個上：名單重讀之後要送的是別的，就重新問。
    /// The server's no counts for what was to be sent then: when something else is to be sent once the lists were read again, it is asked anew.
    #[test]
    fn a_no_counts_for_the_request_it_was_given_to() {
        let to = |level: &str| [Request { method: Method::PATCH, path: "/share".into(), body: Some(json!({ "permission_type": level })) }];
        for (then, asked, taken) in [("view", 1, false), ("edit", 2, true)] {
            let fine = json!({ "dry_run": true, "seen": "a", "states": { "7": "s1" }, "changes": [], "tokens": [] });
            let script = Script::of(vec![Err((400, json!({ "error": "no" }))), Ok(fine)], &[]);
            let (on, mut making) = (nas(Some("s1"), "online"), Making::of(&script, "me"));
            assert!(making.look(&on, "", &to("view")).unwrap().is_none(), "the lists have to be read again first");
            let told = making.look(&on, "", &to(then));
            assert_eq!((told.is_ok_and(|all| all.is_some()), script.did.borrow().len()), (taken, asked), "{then}");
        }
    }

    /// 說過的為什麼不算數：說過之後名單重讀過的，是有人改了；照重讀過的名單說的，就是那一頁說的不一樣。
    /// Why what was said no longer counts: when the lists were read again after it, somebody changed something; said by lists that had been read again, it is the page that told it otherwise.
    #[test]
    fn what_was_said_counts_from_the_lists_it_was_said_by() {
        let says = |what: &str| Statement { about: vec![what.to_string()], ..Statement::default() };
        // (依序發生的：`read` = 名單重讀、其他的 = 說了這個, 現在要說 now 的話為什麼不算數) / (what happened in turn: `read` = the lists read again, anything else = that was said; why it doesn't count when "now" is what there is to say)
        for (steps, want) in [
            (&["read"][..], None),
            (&["now"], None),
            (&["now", "read"], None),
            (&["else"], Some(Stale::Differs)),
            (&["else", "read"], Some(Stale::Changed)),
            (&["read", "else"], Some(Stale::Differs)),
            (&["else", "read", "now"], None),
        ] {
            let script = Script::of(Vec::new(), &[]);
            let mut making = Making::of(&script, "me");
            for step in steps {
                match *step {
                    "read" => drop(making.again::<()>()),
                    what => making.shown(says(what), true),
                }
            }
            assert_eq!(making.stale(&says("now")).map(|why| format!("{why:?}")), want.map(|why| format!("{why:?}")), "{steps:?}");
        }
    }

    /// 出了錯之後，不知道做了沒有的：伺服器出錯、等不到回答、斷在一半、看不懂回答。說不行的、根本沒送到的、沒有登入的，就是沒做。
    /// After which errors nobody knows whether it was done: the server failed, no answer in time, broken off, an answer that can't be read. After a no, when it never got there, and without a sign-in, it wasn't.
    #[test]
    fn it_may_be_done_only_when_it_got_there() {
        use std::net::TcpListener;
        let web = reqwest::blocking::Client::builder().no_proxy().timeout(std::time::Duration::from_millis(300)).build().unwrap();
        let listen = || TcpListener::bind("127.0.0.1:0").unwrap();
        let ask = |at: std::net::SocketAddr| {
            let url = format!("http://{at}");
            anyhow::Error::from(Unreached::new(&url, &web.post(&url).send().unwrap_err()))
        };
        let (closed, silent, hangs_up) = ({ listen().local_addr().unwrap() }, listen(), listen());
        let broken = hangs_up.local_addr().unwrap();
        std::thread::spawn(move || hangs_up.accept().map(drop));
        let status = |status: u16| anyhow::Error::from(api::HttpError { status, body: Value::Null });
        for (what, error, may) in [
            ("the server failed", status(502), true),
            ("the server said no", status(404), false),
            ("too many requests", status(429), false),
            ("nothing listens there", ask(closed), false),
            ("no answer in time", ask(silent.local_addr().unwrap()), true),
            ("broken off", ask(broken), true),
            ("no sign-in any more", api::SignInGone("gone".into()).into(), false),
            ("an answer that can't be read", anyhow!("not what was expected"), true),
        ] {
            assert_eq!(may_be_done(&error), may, "{what}: {error}");
        }
    }

    /// 說過的跟現在的是不是同一份話：人、時刻、要留下的 token 都算；設定頁說的時刻不算（不是照要送的請求算的）。
    /// Whether what was said is the same as now: the people, the moments and the tokens to be kept all count; the moments a page told don't (they aren't worked out from the request that is sent).
    #[test]
    fn the_same_is_said_when_every_part_of_it_is() {
        let line = |text: &str| vec![Line::from(text.to_string())];
        let had = Statement { about: vec!["bob has now: view".into()], others: line("frank: view → no access"), exactly: Some(line("frank: from noon on, view → no access")), kept: vec![1] };
        for (what, now, same) in [
            ("itself", had.clone(), true),
            ("a page that said so", Statement { exactly: None, ..had.clone() }, true),
            ("another moment", Statement { exactly: Some(line("frank: from midnight on, view → no access")), ..had.clone() }, false),
            ("somebody else", Statement { others: line("grace: view → no access"), ..had.clone() }, false),
            ("they have something else now", Statement { about: vec!["bob has now: edit".into()], ..had.clone() }, false),
            ("a token that isn't kept", Statement { kept: vec![], ..had.clone() }, false),
        ] {
            assert_eq!((had.same(&now), now.same(&had)), (same, same), "{what}");
        }
    }

    #[test]
    fn a_program_reads_whether_it_was_done_and_the_servers_list() {
        let told = told(vec![person("bob", true, Value::Null, held("view", &[], None))], json!([]));
        assert_eq!(told.json(false), json!({ "done": false, "changes": told.answer["changes"], "tokens": [] }), "without the marks between telepy and the server");
    }

    #[test]
    fn asking_and_doing_go_to_the_same_address() {
        for (path, state, asks, does) in [
            ("/tunnels/share/2", None, "/tunnels/share/2?dry_run=true", "/tunnels/share/2?seen=9f"),
            ("/tunnels/share/2", Some("s1"), "/tunnels/share/2?dry_run=true", "/tunnels/share/2?seen=9f&state=s1"),
            ("/tunnels/unshare/2/7?back_to_group=true", Some("s1"), "/tunnels/unshare/2/7?back_to_group=true&dry_run=true", "/tunnels/unshare/2/7?back_to_group=true&seen=9f&state=s1"),
        ] {
            let r = Request { method: Method::POST, path: path.into(), body: None };
            assert_eq!((r.at(None), r.at(Some(Marks { seen: "9f", state }))), (asks.to_string(), does.to_string()));
        }
    }
}
