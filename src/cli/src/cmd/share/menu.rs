//! 指令沒寫哪條通道、或沒寫誰：從選單選。`add`、`edit`、`rm` 走同一段路：通道 → 誰 → 接下來的（設定頁、問題）；Esc 一次退
//! 一步，前面沒有選單就是不做了。已經寫在指令上的那一步不出現。
//!
//! A command that leaves out which tunnel, or who, has them picked from menus. `add`, `edit` and `rm` go the same way: the
//! tunnel, who, then what follows (a page, a question). Esc goes one step back, and leaves when no menu came before. A step
//! whose answer is on the command line doesn't show.

use super::change::{self, Next};
use super::who::{Kind, People, Who};
use super::*;
use crate::pick::{self, Cell, List, Row, Words};

/// 一條通道，和分享它要知道的：可以指名的每一個人和群組、它登記了哪些帳號。
/// A tunnel with what sharing it needs: everyone who can be named, people and groups, and the accounts registered on it.
pub(super) struct Tunnel {
    pub device: Device,
    pub people: People,
    pub accounts: Vec<(i64, String)>,
    /// 讀這些的時候，它的分享是什麼樣子（伺服器給的記號）；None = 還不會說的伺服器。/ How its sharing was when these were read (a mark the server gives); None = a server that doesn't say yet.
    pub state: Option<String>,
}

impl Tunnel {
    pub fn name(&self) -> &str {
        name_of(&self.device.tunnel)
    }

    pub fn id(&self) -> String {
        id_text(&self.device.tunnel)
    }

    /// 要先確認是你的通道：給人更多存取只能在網頁上做。/ A tunnel that confirms it's you first: giving anybody more works only on the web.
    pub fn asks_first(&self) -> bool {
        self.device.tunnel.at("require_step_up") == true
    }

    /// 名單重讀之後的同一個對象，照編號；不在了就說清楚，什麼都不做。/ The same one on lists that may have been read again, by the number; when they are gone, that is said and nothing is done.
    fn still(&self, who: &Who) -> Result<&Who> {
        self.people.find(&who.by_number()).map_err(|_| anyhow!(tr!("{} is no longer on the lists of {}, so nothing was done.", who.text(), self.name())))
    }

    /// 網頁上管它的分享的那一頁。/ The page of the web app where its sharing is managed.
    pub fn page(&self, server: &str) -> String {
        page_of(server, &self.device.tunnel)
    }
}

/// 網頁上管這條通道分享的那一頁。/ The page of the web app where this tunnel's sharing is managed.
pub(super) fn page_of(server: &str, t: &Value) -> String {
    format!("{server}/tunnels/{}?tab=access", id_text(t))
}

/// 要動的是哪一條、對誰，和是怎麼來的。/ Which tunnel and whom it is about, and how that was said.
pub(super) struct Spot<'a> {
    pub tunnels: &'a [Value],
    pub on: &'a Tunnel,
    pub who: &'a Who,
    /// 指令上打的通道、打的人；選出來的是 None。/ The tunnel and the person as typed on the command line; None for one that was picked.
    pub typed: (Option<&'a str>, Option<&'a str>),
}

impl<'a> Spot<'a> {
    /// 有哪一個是從選單選的。/ Whether either was picked from a menu.
    pub fn picked(&self) -> bool {
        self.typed.0.is_none() || self.typed.1.is_none()
    }

    /// 印出來的那一行：打的字裡換掉哪一個，換成什麼（選的通道、人），再接上 `more`。
    /// The printed line: which of the typed words is replaced, and by what (the tunnel and the person picked), then `more`.
    pub fn words(&self, more: &[String]) -> (Option<&'a str>, Vec<choose::Said<'a>>) {
        let (typed, first) = match self.typed {
            (_, Some(who)) => (Some(who), vec![choose::Said::Word(who.to_string())]),
            (tunnel, None) => {
                let on = as_taken(self.tunnels, &self.on.device, tunnel).map_or_else(|why| choose::Said::Unwritable(why.to_string()), choose::Said::Word);
                (tunnel, vec![on, choose::Said::Word(self.on.people.written(self.who))])
            }
        };
        (typed, first.into_iter().chain(more.iter().cloned().map(choose::Said::Word)).collect())
    }

    /// 只差最後那幾個旗標的一整行，寫給人照打：`telepy share edit nas alice`。/ A whole line for the person to type, save for its flags: `telepy share edit nas alice`.
    pub fn command(&self, sub: &str) -> String {
        self.command_for(sub, self.who)
    }

    /// 同一條通道，對別人（或那個群組）的。/ The same tunnel, for somebody else (or the group).
    pub fn command_for(&self, sub: &str, who: &Who) -> String {
        format!("{} share {sub} {} {}", choose::telepy(), in_a_command(self.tunnels, &self.on.device, self.typed.0), choose::shell_word(&self.on.people.written(who)))
    }

    /// 看這條通道現在分享給誰的指令。/ The command that shows with whom this tunnel is shared now.
    pub fn see(&self) -> String {
        format!("{} share ls {}", choose::telepy(), in_a_command(self.tunnels, &self.on.device, self.typed.0))
    }

    /// Esc 在接下來的那一頁叫什麼。/ What Esc is called on the page that follows.
    pub fn esc(&self) -> &'static str {
        if self.picked() { ts!("back") } else { ts!("cancel") }
    }
}

/// 一個指令的選單上寫什麼。/ What the menus of one command say.
pub(super) struct Menus {
    /// `add`：標題寫 `telepy share add`。/ `add`: the titles say `telepy share add`.
    pub sub: &'static str,
    pub which: &'static str,
    pub whom: &'static str,
    /// 這條通道為什麼選不得。/ Why a tunnel can't be picked.
    pub not_tunnel: fn(&Value) -> Option<String>,
    /// 每一條都選不得時說的。/ What is said when no tunnel can be picked.
    pub no_tunnel: &'static str,
    /// 名單上有哪些人和群組。/ Which people and groups are listed.
    pub listed: fn(&Who) -> bool,
    /// 每一個後面寫的現況。/ How things are, said after each.
    pub now: fn(&Who) -> String,
    /// 這個人或群組為什麼選不得。/ Why a person or a group can't be picked.
    pub not_who: fn(&Who) -> Option<String>,
    /// 一個都選不了時說的；`{}` 的位置是通道的名稱。/ What is said when nobody can be picked, given the tunnel's name.
    pub nobody: fn(&str) -> String,
}

/// 一條通道的名單和帳號，問伺服器。先問誰有它：那一份帶著分享現在是什麼樣子的記號，其他幾份之後才讀，之間有人改了的話，
/// 伺服器說會改到誰的時候記號就對不上（[`change::rounds`]）。
/// A tunnel's lists and accounts, asked of the server. Who has it goes first: that answer carries the mark of how the sharing is
/// now, and the others are read after it, so should somebody change things in between, the mark no longer matches what the
/// server says a change would do ([`change::rounds`]).
pub(super) fn open(api: &Api, t: &Value, me: &Me) -> Result<Tunnel> {
    let id = id_text(t);
    ui::wait(&tr!("Reading who can use {}", name_of(t)), || {
        let shared = api.get(&list::shared_users(&id))?;
        // 不能讓誰得到更多的人，伺服器不說還可以分享給誰：也沒有誰可以加。/ Whoever can give nobody more isn't told who else it could be shared with, and has nobody to add.
        let free = me.may_give.then(|| format!("/tunnels/available-users/{id}"));
        let paths: Vec<String> = [list::group_shares(&id), usernames_of(t.at("id").as_i64().unwrap_or_default())].into_iter().chain(free).collect();
        let mut all = each(&paths, |path| api.get(path)).into_iter().map(|r| r.unwrap_or_else(|| Err(anyhow!(ts!("Telepy didn't answer; try again in a moment.")))));
        let mut next = || all.next().unwrap_or_else(|| Ok(json!({ "users": [] })));
        let (groups, accounts, free) = (next()?, next()?, next()?);
        for (answer, key) in [(&shared, "users"), (&free, "users"), (&groups, "shares"), (&groups, "groups")] {
            listed(answer, key)?;
        }
        // 還不說擁有者是誰的伺服器：只知道是不是我。/ From a server that doesn't say who the owner is yet, only whether it is me is known.
        let owner = shared.at("owner").at("username").as_str().unwrap_or(if t.at("is_owner") == true { &me.name } else { "" });
        let one = |u: &Value| Some((u.at("id").as_i64()?, s(u, "username").to_string()));
        let mut people = People::of(&shared, &free, &groups, &me.name, owner);
        people.less_only = !me.may_give;
        Ok(Tunnel {
            device: Device::of(t),
            people,
            accounts: listed(&accounts, "usernames")?.iter().filter_map(one).collect(),
            state: shared.at("state").as_str().map(str::to_string),
        })
    })
}

/// 最後讀到的：我的通道，和要動的那一條的名單。/ What was read last: my tunnels, and the lists of the one it is about.
struct Reading {
    tunnels: Vec<Value>,
    on: Tunnel,
}

impl Reading {
    /// 全部重讀一次，同一條通道（照編號）。不在了、或不歸我管了，就說清楚，什麼都不做。/ All of it read again, for the same tunnel (by its number). When it is gone, or no longer mine to manage, that is said and nothing is done.
    fn again(&self, api: &Api, me: &Me) -> Result<Reading> {
        let tunnels = dashboard(api)?.tunnels;
        let on = open(api, still_mine(&tunnels, &self.on)?, me)?;
        Ok(Reading { tunnels, on })
    }
}

/// 走到 `next`：打在指令上的照打的，其他的從選單選。`next` 說名單不是最新的，就全部重讀、同一個對象再來一次；說按了 Esc，就退回
/// 前一張選單（用最後讀到的）。
/// Get to `next`: what is on the command line is taken as typed, the rest is picked. When `next` says that the lists aren't the
/// latest, all of it is read again and it starts over with the same one; when it says that Esc was pressed, it goes back to
/// the menu before (by what was read last).
pub(super) fn walk<T>(api: &Api, d: Dashboard, me: &Me, typed: (Option<&str>, Option<&str>), menus: &Menus, mut next: impl FnMut(&Spot) -> Result<Next<T>>) -> Result<T> {
    let mut tunnels = d.tunnels;
    loop {
        let t = match typed.0 {
            Some(raw) => mine(&tunnels, raw)?.clone(),
            None => pick_tunnel(&tunnels, menus)?,
        };
        let mut at = Reading { on: open(api, &t, me)?, tunnels };
        loop {
            let who = match typed.1 {
                Some(raw) => at.on.people.find(raw).map_err(|why| anyhow!(why))?,
                None => match pick_who(&at.on, menus, typed.0.is_none())? {
                    Some(who) => who,
                    None => break,
                },
            }
            .clone();
            let done = change::rounds(&mut at, |at| at.again(api, me), |at| next(&Spot { tunnels: &at.tunnels, on: &at.on, who: at.on.still(&who)?, typed }))?;
            match done {
                Some(done) => return Ok(done),
                None if typed.1.is_none() => {}
                None => return Err(pick::Cancelled.into()),
            }
        }
        tunnels = at.tunnels;
    }
}

/// 重讀之後的同一條通道。/ The same tunnel, once read again.
pub(super) fn still_mine<'a>(tunnels: &'a [Value], on: &Tunnel) -> Result<&'a Value> {
    let Some(t) = tunnels.iter().find(|t| id_text(t) == on.id()) else {
        bail!(tr!("{} is no longer among your tunnels, so nothing was done.", on.name()));
    };
    managed(t)
}

/// 打在指令上的那一條；分享不歸我管的就說不行。/ The one typed on the command line; one whose sharing isn't mine to manage is refused.
pub(super) fn mine<'a>(tunnels: &'a [Value], raw: &str) -> Result<&'a Value> {
    managed(tunnel(tunnels, raw)?)
}

fn managed(t: &Value) -> Result<&Value> {
    if !manages(t) {
        bail!(tr!("{} is not yours to share: only its owner, or an ADMIN on it, decides who uses it.", name_of(t)));
    }
    Ok(t)
}

/// 我管的通道；選不得的排最後。/ The tunnels I manage, the ones that can't be picked last.
fn pick_tunnel(tunnels: &[Value], menus: &Menus) -> Result<Value> {
    let mut mine: Vec<Value> = tunnels.iter().filter(|t| manages(t)).cloned().collect();
    if mine.is_empty() {
        bail!(ts!("None of the tunnels you can use is yours to share: only a tunnel's owner, or an ADMIN on it, decides who uses it."));
    }
    mine.sort_by_key(|t| (menus.not_tunnel)(t).is_some());
    let d = Dashboard { tunnels: mine, latency: Value::Null };
    choose::tunnel_itself(&d, tunnels, &format!("telepy share {} › {}", menus.sub, menus.which), ts!("choose"), menus.no_tunnel, menus.not_tunnel).map(|device| device.tunnel)
}

/// 選一個人或群組；None = Esc，回前一張（`back`：前面有選單）。/ Pick a person or a group; None = Esc, back to the menu before (`back`: there is one).
fn pick_who<'a>(on: &'a Tunnel, menus: &Menus, back: bool) -> Result<Option<&'a Who>> {
    let list = order(on.people.all(), menus.listed, menus.not_who);
    if !list.iter().any(|(_, why)| why.is_none()) {
        bail!((menus.nobody)(on.name()));
    }
    let menu = menu_of(&on.people, &list, menus.now, format!("telepy share {} › {} › {}", menus.sub, on.name(), menus.whom));
    match pick::pick_from(if back { menu.esc(ts!("back")) } else { menu }) {
        Ok(at) => Ok(Some(list.get(at).ok_or(pick::Cancelled)?.0)),
        Err(e) if e.is::<pick::Back>() => Ok(None),
        Err(e) => Err(e),
    }
}

/// 選單：打的字先照指令上指名的讀法（[`People::in_menu`]）。/ The menu: what is typed is first read as a command names somebody ([`People::in_menu`]).
fn menu_of(people: &People, list: &[(&Who, Option<String>)], now: fn(&Who) -> String, title: String) -> List {
    let rows = list.iter().map(|(who, why)| row(who, why.clone(), now)).collect();
    let words = Words { title, hint: ts!("type a name or an email"), enter: ts!("choose"), noun: noun::WHO, none_enabled: ts!("None of those that match can be picked") };
    let (people, those) = (people.clone(), list.iter().map(|(who, _)| (who.kind, who.id)).collect::<Vec<_>>());
    List::new(words, rows).read_as(move |typed| people.in_menu(typed, |who| those.iter().position(|one| *one == (who.kind, who.id))))
}

/// 群組在前，再來是人；選不得的排最後，附上為什麼。/ Groups first, then people; the ones that can't be picked last, each with why.
fn order(all: &[Who], listed: fn(&Who) -> bool, not: fn(&Who) -> Option<String>) -> Vec<(&Who, Option<String>)> {
    let mut list: Vec<(&Who, Option<String>)> = all.iter().filter(|who| listed(who)).map(|who| (who, not(who))).collect();
    list.sort_by_key(|(who, why)| (why.is_some(), who.kind == Kind::Person));
    list
}

/// 一列：名字，是什麼（email、幾個人），再來是現在的情況。/ A row: the name, what it is (an email, how many people), then how things are now.
fn row(who: &Who, why: Option<String>, now: fn(&Who) -> String) -> Row {
    let email = s(&who.entry, "email");
    let what = match who.kind {
        Kind::Person => email.to_string(),
        // 同名的群組：是誰的才分得出來。/ Groups of one name are told apart by whose they are.
        Kind::Group if who.twin => tr!("{}, {}", ui::count(who.members(), noun::PERSON), who.whose()),
        Kind::Group => ui::count(who.members(), noun::PERSON),
    };
    let dim = |text: String| Cell { text, style: color::DIM, right: false };
    // 指令不收、整個打出來也是它的：email；編號，前面的字大小寫不同也行；群組自己的名稱（列上寫的是 `group:` 加名稱），和同名的群組不寫編號的樣子（這張選單上可能只有它一個）。
    // Typed in full these mean them as well, though no command takes them: an email; a number whose prefix is in another case; a group's own name, which the row shows behind `group:`, and that without the number where another has the name too (in this menu it may be the only one).
    let unseen = vec![who.name.clone(), who.spelled(), who.by_number()];
    Row { name: who.text(), enabled: why.is_none(), cells: vec![dim(what), dim(why.unwrap_or_else(|| now(who)))], also: vec![email.to_string()], unseen, ..Row::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// 誰排在前面、每一列寫什麼：群組、人、選不得的；整個打出來也是它的：人的 email、群組的編號（名稱不好打的群組 CLI 這樣寫）和它自己的名稱，編號不在清單上的不會拿到別人。
    /// Who comes first and what each row says: groups, people, the ones that can't be picked. Typed in full these mean them as well: a person's email, a group's number (as the CLI writes one whose name is hard to type) and its own name; a number that isn't listed takes nobody else.
    #[test]
    fn whom_to_pick_from() {
        let person = |id: i64, name: &str, active: bool| json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": active });
        let shared = |id: i64, name: &str, via: Value| {
            let mut p = person(id, name, true);
            p["permission_type"] = json!("view");
            p["via_group"] = via;
            p
        };
        let shared = json!({ "users": [shared(4, "carol", Value::Null), shared(3, "bob", json!({ "group_id": 12, "name": "ops", "group_share_id": 1 })), shared(6, "erin", json!({ "group_id": 17, "name": "night", "group_share_id": 2 }))] });
        let free = json!({ "users": [person(5, "dave", false), person(2, "alice", true)] });
        let groups = json!({
            "shares": [{ "id": 1, "group_id": 12, "name": "ops", "members": 5, "permission_type": "admin", "allowed_target_usernames": [] }],
            "groups": [{ "id": 12, "name": "ops", "members": 5, "kind": "personal" }, { "id": 13, "name": "roommates", "members": 1, "kind": "personal" }, { "id": 14, "name": "mates", "members": 3, "kind": "personal", "active": false }, { "id": 15, "name": "R&D", "members": 1, "kind": "org" }, { "id": 16, "name": "night", "members": 2, "kind": "personal" }, { "id": 17, "name": "night", "members": 2, "kind": "org" }],
        });
        let all = People::of(&shared, &free, &groups, "me", "me");
        let _said = Speaking::now(Lang::En);
        let taken = |who: &Who| who.own().map(|_| "shared already".to_string());
        let rows = |listed, now, not| -> Vec<Row> { order(all.all(), listed, not).into_iter().map(|(who, why)| row(who, why, now)).collect() };
        let shown = |listed, now, not| -> Vec<String> {
            let text = |r: &Row| format!("{}{} | {} | {}", if r.enabled { "" } else { "- " }, r.name, r.cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" | "), r.also.join(" "));
            rows(listed, now, not).iter().map(text).collect()
        };
        assert_eq!(
            shown(|_| true, Who::now, taken),
            [
                "group:roommates | 1 person |  | ",
                "group:mates | 3 people | would be paused | ",
                "group:R&D | 1 person | kept by the admins | ",
                "group:night (group-id:16) | 2 people, yours |  | ",
                "group:night (group-id:17) | 2 people, kept by the admins | kept by the admins | ",
                "bob | bob@example.com | now through group:ops | bob@example.com",
                "erin | erin@example.com | now through group:night (group-id:17) | erin@example.com",
                "dave | dave@example.com | account disabled | dave@example.com",
                "alice | alice@example.com |  | alice@example.com",
                "- group:ops | 5 people | shared already | ",
                "- carol | carol@example.com | shared already | carol@example.com",
            ]
        );
        // 改和收回：只列有它的，寫著現在有什麼；只經由群組有的選不得。/ Changing and taking back: only those who have it, with what they have; one who has it only through a group can't be picked.
        let theirs = shown(edit::shared, edit::has_now, edit::not_their_own);
        assert_eq!(theirs, ["group:ops | 5 people | admin, every account | ", "carol | carol@example.com | view, can't sign in | carol@example.com", "- bob | bob@example.com | only through group:ops | bob@example.com", "- erin | erin@example.com | only through group:night (group-id:17) | erin@example.com"]);
    }

    /// 在選單上打這幾個字再按 Enter，跟直接寫在指令裡說的是同一個；選不得的（已經分享了）和不在清單上的，都不會變成別人。指令不收、列上看得到的（email）和一看就知道的（群組自己的名稱）在那之後，而且看得到的先。
    /// Typing this in the menu and pressing Enter means the same one as writing it in the command; one that can't be picked (shared already) or isn't listed never turns into somebody else.
    /// What no command takes but the row shows (an email), or what is plain enough (a group's own name), comes after that, and what is shown goes first.
    #[test]
    fn whom_the_menu_takes_for_what_is_typed() {
        let _said = Speaking::now(Lang::En);
        let person = |id: i64, name: &str, email: &str| json!({ "id": id, "username": name, "email": email, "is_active": true });
        let group = |id: i64, name: &str, kind: &str| json!({ "id": id, "name": name, "members": 2, "kind": kind });
        let share = |id: i64, name: &str| json!({ "id": id, "group_id": id, "name": name, "members": 2, "permission_type": "view", "allowed_target_usernames": [] });
        // 人和群組的編號各算各的（14 有兩個）；同名的 night 前面還有一個名稱更長的。/ People and groups are numbered apart (there are two of 14), and a longer name stands before the two called night.
        let free = json!({ "users": [person(2, "alice", "ops@example.com"), person(3, "Bob", "bob@example.com"), person(14, "carol", "carol@example.com")] });
        let groups = json!({
            "shares": [share(12, "ops"), share(13, "night-old"), share(40, "night")],
            "groups": [group(12, "ops", "org"), group(15, "group-id:12", "personal"), group(18, "ops@example.com", "personal"), group(13, "night-old", "personal"), group(19, "night", "personal"), group(40, "night", "org"), group(20, "roommates", "personal"), group(14, "mates", "personal")],
        });
        let all = People::of(&json!({}), &free, &groups, "me", "me");
        let taken = |who: &Who| who.own().map(|_| "shared already".to_string());
        let giving = order(all.all(), |_| true, taken);
        let changing = order(all.all(), edit::shared, edit::not_their_own);
        for (list, typed, want) in [
            (&giving, "group-id:14", Some(14)),
            (&giving, "group-id:19", Some(19)),
            (&giving, "group-id:12", None),
            (&giving, "group-id:2", None),
            (&giving, "group:group-id:12", Some(15)),
            (&giving, "user-id:3", Some(3)),
            (&giving, "user-id:14", Some(14)),
            (&giving, "bob", Some(3)),
            (&giving, "ops@example.com", Some(2)),
            (&giving, "OPS@example.com", Some(2)),
            (&giving, "group:ops@example.com", Some(18)),
            (&giving, "mates", Some(14)),
            (&giving, "Mates", Some(14)),
            (&giving, "ops", None),
            (&giving, "group:ops", None),
            // 同名的有兩個，這裡只有一個：指令要問是哪一個，這張選單上就是它。/ There are two of that name and one of them here: a command would ask which one, in this menu it is this one.
            (&changing, "group:night", Some(40)),
            (&changing, "night", Some(40)),
            (&changing, "group-id:19", None),
            (&changing, "group-id:1", None),
            // 編號前面的字大小寫不同，指令不收，選單還是認得：同名的兩個分得出來。/ With the prefix in another case a command doesn't take it, and the menu still knows which one it is: two of one name are told apart.
            (&giving, "GROUP-ID:19", Some(19)),
            (&changing, "Group-Id:40", Some(40)),
            // 認得的人不在這張清單上：不拿名字更長的那一個。/ Somebody known who isn't in this list: not the one with a longer name.
            (&changing, "alice", None),
            (&changing, "user-id:3", None),
        ] {
            let at = pick::taken(menu_of(&all, list, Who::now, String::new()), typed);
            assert_eq!(at.map(|at| list[at].0.id), want, "{typed}");
            // 指令認得的，選單上就是同一個，或者選不了。/ What the command knows is the same one in the menu, or can't be picked there.
            if let Ok(who) = all.find(typed) {
                assert!(at.is_none_or(|at| (list[at].0.kind, list[at].0.id) == (who.kind, who.id)), "{typed}");
            }
        }
    }

    /// 打得出來的每一段字都打一次：指令認得的，選單上就是同一個，不在這張清單上、或選不了的，就什麼都不拿；指令不認得、但整個就是誰的名字、email 或編號的，就是清單上叫那樣的其中一個，大小寫不同也一樣，選不了才什麼都不拿。長得像的，從不代替說的那一個。
    /// Every text that can be typed is typed once: one the command knows is the same one in the menu, and nobody when they aren't in this list or can't be picked; one it doesn't know, but which is somebody's whole name, email or number, is one of those in the list who go by it, whatever its case, and nobody only when that one can't be picked.
    /// Whoever merely looks like the one that was meant is never taken instead.
    #[test]
    fn nobody_is_taken_for_somebody_else() {
        let _said = Speaking::now(Lang::En);
        let person = |id: i64, name: &str, email: &str| json!({ "id": id, "username": name, "email": email, "is_active": true });
        let group = |id: i64, name: &str, kind: &str| json!({ "id": id, "name": name, "members": 2, "kind": kind });
        let share = |id: i64, name: &str| json!({ "id": id, "group_id": id, "name": name, "members": 2, "permission_type": "view", "allowed_target_usernames": [] });
        let has = |mut p: Value, via: Value| {
            p["permission_type"] = json!("view");
            p["via_group"] = via;
            p
        };
        // 有的已經分享了、有的沒有，名字一個比一個長；還有名字像編號、像群組、只差大小寫、同名的，和我自己、擁有者。
        // Some have it and some don't, each name longer than the one before; names that look like a number or a group, that differ in case, that are the same; and me and the owner.
        let shared = json!({ "users": [has(person(2, "bobby", "bobby@example.com"), Value::Null), has(person(3, "carol-ann", "xbob@example.com"), Value::Null), has(person(4, "dave", "dave@example.com"), json!({ "group_id": 31, "name": "ops-old", "group_share_id": 31 })), has(person(21, "Alice", ""), Value::Null), has(person(12, "nights", ""), Value::Null), has(person(13, "med", "owner-2@example.com"), Value::Null)] });
        let free = json!({ "users": [person(1, "bob", "bob@example.com"), person(5, "carol", "carol@example.com"), person(6, "Dave2", ""), person(7, "alice", ""), person(8, "user-id:1", ""), person(14, "ops-old", "group:ops"), person(15, "owner2", "me@example.com")] });
        let groups = json!({
            "shares": [share(31, "ops-old"), share(32, "night"), share(35, "group:ops"), share(120, "bob"), share(41, "devops")],
            "groups": [group(30, "ops", "org"), group(31, "ops-old", "personal"), group(32, "night", "org"), group(33, "night", "personal"), group(34, "group-id:30", "personal"), group(35, "group:ops", "personal"), group(36, "Nights", "personal"), group(120, "bob", "personal"), group(3, "carol", "org"), group(40, "dev", "org"), group(41, "devops", "org")],
        });
        let all = People::of(&shared, &free, &groups, "me", "owner");
        let taken = |who: &Who| who.own().map(|_| "shared already".to_string());
        let goes_by = |who: &Who, text: &str| [who.name.clone(), who.spelled(), who.by_number(), s(&who.entry, "email").to_string()].iter().any(|one| one.to_lowercase() == text);
        let names: Vec<String> = all.all().iter().flat_map(|who| [who.name.clone(), who.spelled(), who.by_number(), who.text(), s(&who.entry, "email").to_string()]).chain(["me", "owner", "user-id:99", "group-id:999"].map(String::from)).collect();
        // `rm` 列的跟 `edit` 一樣。/ `rm` lists the same as `edit`.
        for (what, list) in [("add", order(all.all(), |_| true, taken)), ("edit", order(all.all(), edit::shared, edit::not_their_own))] {
            for typed in pick::every_text(&names) {
                let took = pick::taken(menu_of(&all, &list, Who::now, String::new()), &typed).map(|at| list[at].0);
                let here = |who: &Who| list.iter().any(|(one, why)| why.is_none() && (one.kind, one.id) == (who.kind, who.id));
                let text = typed.trim().to_lowercase();
                let nobodys_number = ["user-id:", "group-id:"].iter().any(|prefix| typed.trim().strip_prefix(prefix).is_some_and(|n| n.parse::<i64>().is_ok()));
                match all.find(&typed) {
                    Ok(who) => assert_eq!(took.map(Who::by_number), here(who).then(|| who.by_number()), "{what} {typed:?}"),
                    Err(_) if nobodys_number || ["me", "owner"].contains(&typed.trim()) => assert_eq!(took.map(Who::by_number), None, "{what} {typed:?}"),
                    Err(_) if all.all().iter().any(|who| goes_by(who, &text)) => {
                        let refused = list.iter().any(|(who, why)| why.is_some() && goes_by(who, &text));
                        let nobody = refused || !list.iter().any(|(who, _)| goes_by(who, &text));
                        assert!(took.map_or(nobody, |who| goes_by(who, &text)), "{what} {typed:?}: {took:?}");
                    }
                    Err(_) => {}
                }
            }
        }
    }

    /// 選出來的通道，印出來的那一行和訊息裡的指令照打都收，而且是同一條：名稱剛好是別條的編號、前後有空白的，寫編號。
    /// A picked tunnel is written so that the command takes it when typed and means the same one, in the printed line and in a message: by its number when its name is another one's number, or has blanks around it.
    #[test]
    fn a_picked_tunnel_is_written_as_share_takes_it() {
        let _said = Speaking::now(Lang::En);
        let tunnel = |id: i64, name: &str| json!({ "id": id, "host_friendly_name": name, "can_share": true });
        let tunnels = [tunnel(7, "42"), tunnel(42, "router"), tunnel(11, " box"), tunnel(9, "box"), tunnel(10, "me@home"), tunnel(5, "my nas"), tunnel(8, "-9")];
        for (t, word) in tunnels.iter().zip(["7", "router", "11", "box", "me@home", "my nas", "8"]) {
            let free = json!({ "users": [{ "id": 2, "username": "alice", "is_active": true }] });
            let on = Tunnel { device: Device::of(t), people: People::of(&json!({}), &free, &json!({}), "me", "me"), accounts: Vec::new(), state: None };
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("alice").unwrap(), typed: (None, None) };
            let (typed, words) = spot.words(&[]);
            let line = choose::line_in(&["share".to_string(), "add".to_string()], &tunnels, &["share", "add"], typed, &words).shown.unwrap();
            let want = format!("telepy share add {} alice", choose::shell_word(word));
            assert_eq!((line.as_str(), spot.command("add").as_str()), (want.as_str(), want.as_str()));
            assert_eq!(super::super::tunnel(&tunnels, word).unwrap()["id"], t["id"], "{word}");
        }
    }

    /// 名稱和編號都會讀成別條的通道，訊息裡的指令留空格給人填，不寫一個會動到另一條的。
    /// A tunnel whose name and number both read as another one's leaves a gap to fill in the commands of a message, which would act on that other tunnel otherwise.
    #[test]
    fn a_tunnel_that_cant_be_written_is_a_gap_in_a_command() {
        let _said = Speaking::now(Lang::En);
        let tunnel = |id: i64, name: &str| json!({ "id": id, "host_friendly_name": name, "can_share": true });
        let tunnels = [tunnel(3, "nas"), tunnel(42, "nas"), tunnel(5, "42")];
        let free = json!({ "users": [{ "id": 2, "username": "alice", "is_active": true }] });
        let on = |t: &Value| Tunnel { device: Device::of(t), people: People::of(&json!({}), &free, &json!({}), "me", "me"), accounts: Vec::new(), state: None };
        for (t, says) in tunnels.iter().zip(["telepy share add nas alice", "telepy share add <tunnel> alice", "telepy share add 5 alice"]) {
            let on = on(t);
            assert_eq!(Spot { tunnels: &tunnels, on: &on, who: on.people.find("alice").unwrap(), typed: (None, None) }.command("add"), says);
        }
    }

    /// 名單重讀之後，通道或對象不在了、或不歸我管了：說清楚是哪一個。/ Once the lists are read again and the tunnel or the one it is about is gone, or no longer mine to manage: which one it is is said.
    #[test]
    fn what_is_gone_by_the_time_it_is_read_again_is_named() {
        let _said = Speaking::now(Lang::En);
        let tunnel = |id: i64, name: &str, mine: bool| json!({ "id": id, "host_friendly_name": name, "can_share": mine });
        let person = |id: i64, name: &str| json!({ "id": id, "username": name, "is_active": true });
        let on = Tunnel { device: Device::of(&tunnel(7, "nas", true)), people: People::of(&json!({}), &json!({ "users": [person(2, "alice")] }), &json!({}), "me", "me"), accounts: Vec::new(), state: None };
        let old = "nas is not yours to share: only its owner, or an ADMIN on it, decides who uses it.";
        for (what, now, says) in [
            ("there", vec![tunnel(9, "web", true), tunnel(7, "nas-2", true)], Ok("nas-2")),
            ("gone", vec![tunnel(9, "nas", true)], Err("nas is no longer among your tunnels, so nothing was done.")),
            ("not mine any more", vec![tunnel(7, "nas", false)], Err(old)),
        ] {
            assert_eq!(still_mine(&now, &on).map(name_of).map_err(|e| e.to_string()), says.map_err(str::to_string), "{what}");
        }
        let who = |id: i64, name: &str| Who { kind: Kind::Person, id, name: name.into(), entry: Value::Null, share: None, twin: false };
        assert_eq!(on.still(&who(2, "called something else by now")).map(|who| who.name.as_str()).ok(), Some("alice"));
        assert_eq!(on.still(&who(3, "bob")).unwrap_err().to_string(), "bob is no longer on the lists of nas, so nothing was done.");
    }

    /// 改和收回的選單上，每一個現在有什麼：一陣子的管理說到什麼時候，不管用的說為什麼。
    /// What each of them has now, in the menus for changing and taking back: an ADMIN for a while says until when, one that isn't in force says why.
    #[test]
    fn what_each_of_them_has_now() {
        let _said = Speaking::now(Lang::En);
        let who = |kind: Kind, mut share: Value| {
            share["allowed_target_usernames"] = json!([{ "id": 1, "username": "pi" }]);
            edit::has_now(&Who { kind, id: 1, name: "x".into(), entry: json!({}), share: Some(share), twin: false })
        };
        let until = "2030-01-31T12:00:00Z";
        let raised = format!("admin until {}, then view, pi", access::short_moment(until, access::MINUTES));
        for (kind, share, now) in [
            (Kind::Person, json!({ "permission_type": "view", "is_active": true }), "view, pi"),
            (Kind::Person, json!({ "permission_type": "admin", "permission_until": until, "base_permission": "view", "is_active": true }), raised.as_str()),
            (Kind::Person, json!({ "permission_type": "edit", "is_active": false }), "edit, pi; account disabled"),
            (Kind::Group, json!({ "permission_type": "view", "active": true }), "view, pi"),
            (Kind::Group, json!({ "permission_type": "view", "active": false }), "view, pi; paused"),
        ] {
            assert_eq!(who(kind, share.clone()), now, "{share}");
        }
    }
}
