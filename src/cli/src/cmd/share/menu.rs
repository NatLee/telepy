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
        format!("{server}/tunnels/{}?tab=access", self.id())
    }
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
pub(super) fn open(api: &Api, t: &Value, me: &str) -> Result<Tunnel> {
    let id = id_text(t);
    ui::wait(&tr!("Reading who can use {}", name_of(t)), || {
        let shared = api.get(&list::shared_users(&id))?;
        let paths = [format!("/tunnels/available-users/{id}"), list::group_shares(&id), usernames_of(t.at("id").as_i64().unwrap_or_default())];
        let mut all = each(&paths, |path| api.get(path)).into_iter().map(|r| r.unwrap_or_else(|| Err(anyhow!(ts!("Telepy didn't answer; try again in a moment.")))));
        let mut next = || all.next().unwrap_or_else(|| Ok(Value::Null));
        let (free, groups, accounts) = (next()?, next()?, next()?);
        for (answer, key) in [(&shared, "users"), (&free, "users"), (&groups, "shares"), (&groups, "groups")] {
            listed(answer, key)?;
        }
        // 還不說擁有者是誰的伺服器：只知道是不是我。/ From a server that doesn't say who the owner is yet, only whether it is me is known.
        let owner = shared.at("owner").at("username").as_str().unwrap_or(if t.at("is_owner") == true { me } else { "" });
        let one = |u: &Value| Some((u.at("id").as_i64()?, s(u, "username").to_string()));
        Ok(Tunnel {
            device: Device::of(t),
            people: People::of(&shared, &free, &groups, me, owner),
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
    fn again(&self, api: &Api, me: &str) -> Result<Reading> {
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
pub(super) fn walk<T>(api: &Api, d: Dashboard, me: &str, typed: (Option<&str>, Option<&str>), menus: &Menus, mut next: impl FnMut(&Spot) -> Result<Next<T>>) -> Result<T> {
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
fn still_mine<'a>(tunnels: &'a [Value], on: &Tunnel) -> Result<&'a Value> {
    let Some(t) = tunnels.iter().find(|t| id_text(t) == on.id()) else {
        bail!(tr!("{} is no longer among your tunnels, so nothing was done.", on.name()));
    };
    managed(t)
}

/// 打在指令上的那一條；分享不歸我管的就說不行。/ The one typed on the command line; one whose sharing isn't mine to manage is refused.
fn mine<'a>(tunnels: &'a [Value], raw: &str) -> Result<&'a Value> {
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
    choose::tunnel_itself(&d, &format!("telepy share {} › {}", menus.sub, menus.which), ts!("choose"), menus.no_tunnel, menus.not_tunnel).map(|device| device.tunnel)
}

/// 選一個人或群組；None = Esc，回前一張（`back`：前面有選單）。/ Pick a person or a group; None = Esc, back to the menu before (`back`: there is one).
fn pick_who<'a>(on: &'a Tunnel, menus: &Menus, back: bool) -> Result<Option<&'a Who>> {
    let list = order(on.people.all(), menus.listed, menus.not_who);
    if !list.iter().any(|(_, why)| why.is_none()) {
        bail!((menus.nobody)(on.name()));
    }
    let rows = list.iter().map(|(who, why)| row(who, why.clone(), menus.now)).collect();
    let words = Words { title: format!("telepy share {} › {} › {}", menus.sub, on.name(), menus.whom), hint: ts!("type a name or an email"), enter: ts!("choose"), noun: noun::WHO, none_enabled: ts!("None of those that match can be picked") };
    let menu = List::new(words, rows);
    match pick::pick_from(if back { menu.esc(ts!("back")) } else { menu }) {
        Ok(at) => Ok(Some(list.get(at).ok_or(pick::Cancelled)?.0)),
        Err(e) if e.is::<pick::Back>() => Ok(None),
        Err(e) => Err(e),
    }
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
    let words = Some(email.to_string()).into_iter().filter(|e| !e.is_empty()).collect();
    Row { name: who.text(), enabled: why.is_none(), cells: vec![dim(what), dim(why.unwrap_or_else(|| now(who)))], words }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// 誰排在前面、每一列寫什麼：群組、人、選不得的；email 打得到。/ Who comes first and what each row says: groups, people, the ones that can't be picked; an email can be typed.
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
            "groups": [{ "id": 12, "name": "ops", "members": 5, "kind": "personal" }, { "id": 14, "name": "mates", "members": 3, "kind": "personal", "active": false }, { "id": 15, "name": "R&D", "members": 1, "kind": "org" }, { "id": 16, "name": "night", "members": 2, "kind": "personal" }, { "id": 17, "name": "night", "members": 2, "kind": "org" }],
        });
        let all = People::of(&shared, &free, &groups, "me", "me");
        let _said = Speaking::now(Lang::En);
        let taken = |who: &Who| who.own().map(|_| "shared already".to_string());
        let shown = |listed, now, not| -> Vec<String> {
            let row = |(who, why)| row(who, why, now);
            let text = |r: Row| format!("{}{} | {} | {}", if r.enabled { "" } else { "- " }, r.name, r.cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" | "), r.words.join(" "));
            order(all.all(), listed, not).into_iter().map(row).map(text).collect()
        };
        assert_eq!(
            shown(|_| true, Who::now, taken),
            [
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
