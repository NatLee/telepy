//! `telepy share edit`：改一個人或一個群組現在有的。寫在指令上的那幾樣直接改，沒寫的照舊，一次寫完；沒說要改什麼的，在終端機上
//! 出設定頁：從現在的樣子開始，改了的才進指令，按 Enter 就是答應頁面上寫的結果。
//! `telepy share edit`: change what a person or a group has. What the command says is changed at once and the rest stays, in
//! one write; when it doesn't say what to change, the page comes up on a terminal: it starts from how things are, only what
//! was changed goes into the command, and its Enter agrees to the result it tells.

use super::access::{self, Access};
use super::change::{self, Asks, Change, Live, Making, Next, Request};
use super::menu::{self, Menus, Spot, Tunnel};
use super::page::{self, Ahead, Giving};
use super::terms::Terms;
use super::tokens;
use super::who::{Kind, Off, Who};
use super::*;
use crate::cli_def::Permission;
use crate::settings::Setting;

const PATH: [&str; 2] = ["share", "edit"];

pub(super) fn run(api: Api, a: ShareEdit) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    let typed = how.typed(&PATH, a.tunnel.as_deref(), a.who.as_deref())?;
    if let Some(no) = a.access.contradicts() {
        return Err(Unsaid(no.to_string()).into());
    }
    let (api, me, d) = ready(api, how.someone)?;
    let menus = Menus {
        sub: "edit",
        which: ts!("change the sharing of which tunnel?"),
        whom: ts!("change whose access?"),
        not_tunnel: unshared,
        no_tunnel: ts!("None of the tunnels you manage is shared with anybody yet. To share one: telepy share add"),
        listed: shared,
        now: has_now,
        not_who: not_their_own,
        nobody: |tunnel| tr!("{tunnel} isn't shared with anybody yet. To share it: telepy share add"),
    };
    let hands = Live { api: &api, how: &how };
    let mut editing = Editing { api: &api, how: &how, typed: &a, chosen: None, now: now(), making: Making::of(&hands, &me.name) };
    menu::walk(&api, d, &me, typed, &menus, |spot| editing.round(spot))
}

/// 沒有分享給任何人、也沒有分享給任何群組的通道：沒有東西可以改，也沒有東西可以收回。
/// A tunnel that is shared with nobody and with no group: nothing to change, and nothing to take back.
pub(super) fn unshared(t: &Value) -> Option<String> {
    (t.at("shared_with_count") == 0 && t.at("shared_group_count") == 0).then(|| ts!("shared with nobody").to_string())
}

/// 選單上只列現在有它的。/ The menu lists only those who have it now.
pub(super) fn shared(who: &Who) -> bool {
    who.share.is_some()
}

/// 只經由群組有的：沒有自己的可以改、可以收回。/ One who has it only through a group: nothing of their own to change or take back.
pub(super) fn not_their_own(who: &Who) -> Option<String> {
    who.through().map(|group| tr!("only through group:{group}"))
}

/// 選單上，每一個現在有什麼；現在不管用的，後面說為什麼。/ What each of them has now, for the menu; one that isn't in force is followed by why.
pub(super) fn has_now(who: &Who) -> String {
    let Some(share) = &who.share else { return String::new() };
    let has = Access::of(share).map(|had| had.held());
    let off = Off::of(share).map(|off| off.note().to_string());
    has.into_iter().chain(off).collect::<Vec<_>>().join(ts!("; "))
}

/// 一個 `edit` 做到哪裡了；名單重讀幾次都是同一個。/ How far an `edit` has got: one and the same however often the lists are read.
struct Editing<'a> {
    api: &'a Api,
    how: &'a How,
    /// 指令上說的。/ What the command says.
    typed: &'a ShareEdit,
    /// 在設定頁上說好的：要改成怎樣、留下哪些 token；None = 沒出過那一頁。/ What was settled on the page: what it is to be, and which tokens are kept; None = it didn't show.
    chosen: Option<(AccessArgs, Vec<String>)>,
    /// `--for` 從這裡算：指令開始的時候，或在設定頁按 Enter 的時候。/ `--for` counts from here: when the command began, or when Enter was pressed on the page.
    now: i64,
    making: Making<'a>,
}

impl Editing<'_> {
    /// 照這一份名單做：從現在的樣子開始，沒說的先在設定頁問。/ Do it by these lists: it starts from how things are, and what wasn't said is asked on the page first.
    fn round(&mut self, spot: &Spot) -> Result<Next<i32>> {
        let (on, who) = (spot.on, spot.who);
        let Some(had) = who.own().and_then(Access::of) else { bail!(none_of_their_own(spot)) };
        let (said, keep) = self.chosen.as_ref().map_or((&self.typed.access, &self.typed.keep_token), |(said, keep)| (said, keep));
        let open = Open::of(self.typed, on, who, &had);
        if let Some(unsaid) = every_account(said, on, who, &had).or_else(|| open.unsaid(on, who, &had, self.how.someone)) {
            return Err(Unsaid(unsaid).into());
        }
        // 打錯的帳號、token 在出設定頁之前就說。/ A mistyped account or token is told before any page.
        Giving::at(spot, self.api, self.now).terms(said, false)?;
        tokens::kept(keep, on, who)?;
        let paged = self.chosen.is_none() && self.how.someone && (spot.picked() || open.asks());
        if paged {
            match self.page(spot, &had)? {
                Next::Done(()) => {}
                Next::Back => return Ok(Next::Back),
                Next::Again => return Ok(Next::Again),
            }
        }
        self.save(spot, &had, paged)
    }

    /// 設定頁，從現在的樣子（`had`）開始；按了 Enter 就是答應它寫的。/ The page, which starts from how things are (`had`); its Enter agrees to what it says.
    fn page(&mut self, spot: &Spot, had: &Access) -> Result<Next<()>> {
        let (on, who, typed) = (spot.on, spot.who, self.typed);
        let giving = Giving::at(spot, self.api, now());
        let Some(ahead) = ahead(&mut self.making, &typed.access, on, who, had.permission)? else { return Ok(self.making.again()) };
        let line = |more: &[String]| {
            let (typed, words) = spot.words(more);
            choose::line(spot.tunnels, &PATH, typed, &words)
        };
        let settings = page::settings(&typed.access, &on.accounts, Some(had), giving.now, which_tokens(typed, who));
        let will = |said: &AccessArgs| giving.terms(said, false).ok().map(|terms| terms.over(had));
        let page = page::page(&giving, "edit", settings, &line, will, &ahead).in_force().enter(ts!("save")).esc(spot.esc());
        let Some(cmd) = ready::on_page(line, Some(page))? else { return Ok(Next::Back) };
        let (said, keep) = page::given(cmd).unwrap_or_else(|| (typed.access.clone(), typed.keep_token.clone()));
        self.now = now();
        let giving = Giving::at(spot, self.api, self.now);
        let will = giving.terms(&said, false)?.over(had);
        self.making.shown(ahead.statement(&giving, &will, &to_keep(&keep, on, who, had, &will)?), ahead.whole());
        self.chosen = Some((said, keep));
        Ok(Next::Done(()))
    }

    /// 照說好的改，從現在的樣子開始。`paged` = 這份名單是出設定頁之前讀的。/ Change it as agreed, starting from how things are now. `paged` = these lists were read before the page showed.
    fn save(&mut self, spot: &Spot, had: &Access, paged: bool) -> Result<Next<i32>> {
        let (on, who) = (spot.on, spot.who);
        let (said, keep) = self.chosen.as_ref().map_or((&self.typed.access, &self.typed.keep_token), |(said, keep)| (said, keep));
        let giving = Giving::at(spot, self.api, self.now);
        let terms = giving.terms(said, false)?;
        let will = terms.over(had);
        let still = only_for_a_while(said, &will, on.people.less_only);
        if will.same(had) {
            // 那一頁開著的時候別人可能改過：要讀過最新的，才說得出「跟現在一樣」。/ Somebody may have changed it while the page was open: only the latest lists can say that it is as it is now.
            if paged {
                return Ok(self.making.again());
            }
            ui::say(ui::Mark::Off, &tr!("Nothing to change: {} has exactly that on {} ({}).", who.called(), on.name(), had.in_short()));
            still.iter().for_each(|line| ui::hint(line));
            if self.how.json {
                print_json(&json!({ "done": false, "changes": [], "tokens": [] }))?;
            }
            return Ok(Next::Done(0));
        }
        let kept = to_keep(keep, on, who, had, &will)?;
        let unused = (kept.is_empty() && !keep.is_empty()).then(|| tokens::unused(who));
        let person = who.kind == Kind::Person;
        let ask = tr!("Change what {} has on {} all the same?", who.text(), on.name());
        let asks = Asks { yes: self.how.yes, keepable: person.then_some(who.name.as_str()), over: will.until.as_deref().filter(|_| person), ask };
        let change = Change { on: on.into(), request: &request(on, who, &terms, &kept), doing: &tr!("Changing what {} has on {}", who.text(), on.name()), see: &spot.see() };
        let made = self.making.make(&change, |told| giving.statement(&will, told), |told, stale| asks.first(told, stale, || giving.now_and_then(&will, Some(told)).into_iter().chain(tokens::yours(who, &kept)).collect()))?;
        let Some(made) = made else { return Ok(self.making.again()) };
        let code = made.said(self.api, on, self.how.json, |did| {
            let now = written(&did.answer, who, &will);
            let away = change::offline(&on.device.tunnel, &did.told, None);
            change::done(giving.says(&who.called(), &now, None, Some(&did.told)).into_iter().chain(still).chain(tokens::yours(who, &kept)).chain(unused).chain(away).collect());
        })?;
        Ok(Next::Done(code))
    }
}

/// 要留下的 token，只在不再是「管理」的時候：還是「管理」就照用，沒有要留下的事。
/// The tokens to be kept, which is only about somebody who stops being an ADMIN: for one who stays, they go on working and there is nothing to keep.
fn to_keep(names: &[String], on: &Tunnel, who: &Who, had: &Access, will: &Access) -> Result<Vec<i64>> {
    let kept = tokens::kept(names, on, who)?;
    let down = had.permission == Permission::Admin && will.permission != Permission::Admin;
    Ok(if down { kept } else { Vec::new() })
}

/// 伺服器說改完之後是什麼：人的回那一份，群組的回整份名單。沒說的（舊的伺服器）照算出來的。
/// What it is now, as the server answers: for a person that share, for a group the whole list. What it doesn't say (an older server) goes by what was worked out.
fn written(answer: &Value, who: &Who, will: &Access) -> Access {
    let share = who.share.as_ref().map(|share| share.at("id"));
    let one = match who.kind {
        Kind::Person => Some(answer),
        Kind::Group => answer.at("shares").as_array().into_iter().flatten().find(|now| Some(now.at("id")) == share),
    };
    let now = one.and_then(|now| Some((now, Access::of(now)?)));
    now.map_or_else(|| will.clone(), |(now, has)| if now.get("permission_until").is_some() { has } else { Access { raised: will.raised.clone(), ..has } })
}

/// 設定頁上問要留下哪些 token：已經說了，或說好還是「管理」的，不問。/ Which tokens to keep, as the page asks it: not once that was said, nor for somebody who is to be an ADMIN anyway.
fn which_tokens(a: &ShareEdit, who: &Who) -> Option<Setting> {
    tokens::setting(who).filter(|_| a.keep_token.is_empty() && a.access.permission != Some(Permission::Admin))
}

/// 說了要給、而原本就只有一陣子的帳號：寫進清單不會變成一直給，說怎麼做。`less_only` = 分享被關掉了：那個做法是再給一次，不會成，所以不說。
/// An account that was named and is only theirs for a while: naming it doesn't make it last, so this says how to. `less_only` = sharing is turned off: that way is to give it again, which would be refused, so it isn't told.
fn only_for_a_while(said: &AccessArgs, will: &Access, less_only: bool) -> Option<String> {
    let some: Vec<(String, Option<String>)> = will.accounts.iter().filter(|(name, until)| until.is_some() && said.account.contains(name)).cloned().collect();
    let names = access::names(&some, |at| access::short_moment(at, access::MINUTES));
    (!some.is_empty()).then(|| if less_only { tr!("Still only for a while: {names}.") } else { tr!("Still only for a while: {names}. To give it for good, take it off first and then add it again.") })
}

/// 對方是「管理」（每一個帳號），卻只說了哪幾個帳號：要連權限一起說，帳號才有作用。設定頁開著的時候才變成「管理」的也算。
/// They are an ADMIN (every account) and only accounts are named: those count only with a permission beside them. One who became an ADMIN while the page was open is no different.
fn every_account(said: &AccessArgs, on: &Tunnel, who: &Who, had: &Access) -> Option<String> {
    let named = said.no_accounts || !said.account.is_empty();
    (had.permission == Permission::Admin && named && said.permission.is_none())
        .then(|| tr!("{} is an ADMIN on {} now, and an ADMIN can use every account. To let them use only some, say the permission as well: --permission view or --permission edit.", who.text(), on.name()))
}

/// 指令沒說、而一定要說的。/ What the command leaves open and has to be said.
#[derive(Debug, PartialEq)]
struct Open {
    /// 什麼都沒說要改。/ Nothing is said to change at all.
    everything: bool,
    /// 從「管理」降下來，沒說之後能用哪些帳號。/ Down from ADMIN, and not said which accounts from then on.
    accounts: bool,
    /// 從「管理」降下來，對方建的 token 會失效，沒說要留下哪些。/ Down from ADMIN the tokens they made stop working, and not said which to keep.
    tokens: bool,
}

impl Open {
    fn of(a: &ShareEdit, on: &Tunnel, who: &Who, had: &Access) -> Open {
        let said = &a.access;
        let named = said.no_accounts || !said.account.is_empty();
        let admin = had.permission == Permission::Admin;
        let down = admin && said.permission.is_some_and(|to| to != Permission::Admin);
        Open {
            everything: *said == AccessArgs::default(),
            accounts: down && !named && !on.accounts.is_empty(),
            tokens: down && a.keep_token.is_empty() && !who.tokens().is_empty(),
        }
    }

    /// 終端機上要出設定頁。/ Whether a terminal shows the page.
    fn asks(&self) -> bool {
        self.everything || self.accounts || self.tokens
    }

    /// 不能就這樣做時，要說清楚什麼；設定頁補得上的，有人在的時候不算。沒說要留下哪些 token 的，之後那份清單會說。
    /// What has to be said before it can be done; what the page can ask is none of it while there is a person. Tokens that nobody said to keep are told by the list that comes later.
    fn unsaid(&self, on: &Tunnel, who: &Who, had: &Access, someone: bool) -> Option<String> {
        let names = |all: Vec<&str>| all.join(ts!(", "));
        if someone {
            return None;
        }
        if self.everything {
            return Some(tr!(
                "Say what to change: --permission <level>, --account <name> for each account (or --no-accounts), --for <length> or --until <when>.\n  {} has now on {}: {}",
                who.text(),
                on.name(),
                had.in_short()
            ));
        }
        let all = names(on.accounts.iter().map(|(_, name)| name.as_str()).collect());
        let before = names(had.accounts.iter().map(|(name, _)| name.as_str()).collect());
        self.accounts.then(|| {
            let what = tr!("Say which accounts of {} {} may sign in to without ADMIN: --account <name> for each, or --no-accounts for none (they only see the tunnel).\n  It has: {all}", on.name(), who.text());
            if before.is_empty() { what } else { format!("{what}\n  {}", tr!("On their list from before: {before}")) }
        })
    }
}

/// 對方沒有自己的設定可以改：是經由群組的話有兩條路，不然就是還沒分享。怎麼給對方自己的，分享被關掉的人不必知道。
/// They have no settings of their own to change: two ways when it comes through a group, else it isn't shared yet. How to give them some is nothing for somebody whose sharing is turned off.
fn none_of_their_own(spot: &Spot) -> String {
    let (on, who, name) = (spot.on, spot.who, spot.who.called());
    let Some(through) = who.through() else {
        return if on.people.less_only { tr!("{} isn't shared with {name}.", on.name()) } else { tr!("{} isn't shared with {}. To share it: {}", on.name(), name, spot.command("add")) };
    };
    let id = who.share.as_ref().map(|share| share.at("via_group").at("group_id"));
    let group = on.people.all().iter().find(|w| w.kind == Kind::Group && Some(&json!(w.id)) == id);
    let whole = group.map(|group| format!("\n  {}", tr!("For everybody in the group: {}", spot.command_for("edit", group)))).unwrap_or_default();
    let what = tr!("{} has {} only through group:{through}, so there are no settings of their own to change.", name, on.name());
    let own = if on.people.less_only { String::new() } else { format!("\n  {}", tr!("Settings of their own, which then count instead: {}", spot.command("add"))) };
    format!("{what}{whole}{own}")
}

fn request(on: &Tunnel, who: &Who, terms: &Terms, kept: &[i64]) -> Request {
    let share = who.share.as_ref().map(id_text).unwrap_or_default();
    let path = match who.kind {
        Kind::Person => format!("/tunnels/share/{}/{}", on.id(), who.id),
        Kind::Group => format!("{}/{share}", list::group_shares(&on.id())),
    };
    let mut body = terms.body();
    if !kept.is_empty() {
        body.insert("keep_machine_tokens".into(), json!(kept));
    }
    Request { method: Method::PATCH, path, body: Some(Value::Object(body)) }
}

/// 設定頁上選得到、而且會牽動別人的：變成「管理」，或不再是「管理」（還是「管理」、只改期限的，到時候跟著變的也是這些人）。本來就
/// 不是、之後也不是的，不必問。
/// What the page can choose that reaches others: becoming an ADMIN, or being one no longer (and for one who stays an ADMIN with
/// another end, those are the people who change along by then). For one who neither is nor becomes one there is nothing to ask.
/// None = 名單要重讀。/ None = the lists have to be read again.
fn ahead(making: &mut Making, said: &AccessArgs, on: &Tunnel, who: &Who, now: Permission) -> Result<Option<Ahead>> {
    let named = said.no_accounts || !said.account.is_empty();
    // 分享被關掉的人給不了「管理」，伺服器連問都不讓問。/ Somebody whose sharing is turned off can't give ADMIN, and the server won't even say what it would do.
    let to_admin = !on.people.less_only && said.permission.map_or(!named, |to| to == Permission::Admin);
    let admin = Terms { permission: Some(Permission::Admin), ..Terms::default() };
    let least = Terms { permission: Some(Permission::View), accounts: Some(Vec::new()), until: None };
    let was = now == Permission::Admin;
    Ahead::ask(making, on, (to_admin && !was).then(|| request(on, who, &admin, &[])), was.then(|| request(on, who, &least, &[])))
}

#[cfg(test)]
mod tests {
    use super::super::who::People;
    use super::*;
    use crate::lang::{Lang, Speaking};

    /// alice 有自己的（檢視，pi）；carol 是「管理」，旁邊存著 pi，建了一把 token；frank 暫時是「管理」；erin 經由群組 ops；bob 還沒有。
    /// alice has her own (view, pi); carol is an ADMIN with pi kept beside it and a token she made; frank is one for a while; erin has it through the group ops; bob has nothing.
    fn nas(accounts: &[(i64, &str)]) -> Tunnel {
        let person = |id: i64, name: &str, level: &str, more: Value| {
            let mut v = json!({ "id": id, "username": name, "permission_type": level, "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "via_group": null, "expires_at": null });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let shared = [
            person(2, "alice", "view", json!({})),
            person(4, "carol", "admin", json!({ "machine_tokens": [{ "id": 1, "name": "deploy-bot" }] })),
            person(6, "frank", "admin", json!({ "permission_until": "2126-12-25T10:40:00Z", "base_permission": "view" })),
            person(7, "erin", "admin", json!({ "via_group": { "group_id": 12, "name": "ops", "group_share_id": 31 } })),
        ];
        let groups = json!({ "shares": [{ "id": 31, "group_id": 12, "name": "ops", "permission_type": "admin", "allowed_target_usernames": [] }], "groups": [{ "id": 12, "name": "ops", "members": 5 }] });
        let people = People::of(&json!({ "users": shared }), &json!({ "users": [{ "id": 3, "username": "bob" }] }), &groups, "me", "me");
        Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas" })), people, accounts: accounts.iter().map(|(id, name)| (*id, name.to_string())).collect(), state: None }
    }

    fn typed(flags: &str) -> ShareEdit {
        let words: Vec<String> = format!("share edit nas x {flags}").split_whitespace().map(str::to_string).collect();
        let Ok(Cmd::Share(ShareArgs { action: Some(ShareAction::Edit(a)), .. })) = crate::cli_def::again(&words) else { panic!("{flags}") };
        a
    }

    /// 說清楚了就直接做；沒說要改什麼、從「管理」降下來沒說帳號或 token，終端機出設定頁，腳本說要寫什麼（token 之後那份清單會說）。
    /// 「管理」只寫帳號沒有作用：不管有沒有人，都要連權限一起說。
    /// Said in full it is just done. With no word on what to change, or coming down from ADMIN with none on the accounts or the tokens, a terminal shows the page and a script is told what to write (for the tokens the list that follows does). Only accounts named for an ADMIN have no effect: the permission has to be said along, person or no person.
    #[test]
    fn what_was_left_open() {
        let _said = Speaking::now(Lang::En);
        let (some, none) = (nas(&[(11, "pi"), (12, "root")]), nas(&[]));
        let what = "Say what to change: --permission <level>, --account <name> for each account (or --no-accounts), --for <length> or --until <when>.\n  alice has now on nas: view, pi";
        let accounts = "Say which accounts of nas carol may sign in to without ADMIN: --account <name> for each, or --no-accounts for none (they only see the tunnel).\n  It has: pi, root\n  On their list from before: pi";
        let level = |who: &str| format!("{who} is an ADMIN on nas now, and an ADMIN can use every account. To let them use only some, say the permission as well: --permission view or --permission edit.");
        // (通道, 誰, 打的, 終端機出不出設定頁, 腳本要說什麼, 終端機也要說什麼) / (tunnel, who, typed, whether a terminal shows the page, what a script has to say, what a terminal has to say too)
        for (on, who, flags, page, script, always) in [
            (&some, "alice", "", true, Some(what.to_string()), None),
            (&some, "alice", "--keep-token x", true, Some(what.to_string()), None),
            (&some, "alice", "--permission edit", false, None, None),
            (&some, "alice", "--account root --for 1h", false, None, None),
            (&some, "alice", "--permission admin", false, None, None),
            (&some, "carol", "--until never", false, None, None),
            (&some, "carol", "--permission view", true, Some(accounts.to_string()), None),
            (&some, "carol", "--permission view --keep-token deploy-bot", true, Some(accounts.to_string()), None),
            (&some, "carol", "--permission view --account pi", true, None, None),
            (&some, "carol", "--permission view --account pi --keep-token deploy-bot", false, None, None),
            (&some, "carol", "--account pi", false, Some(level("carol")), Some(level("carol"))),
            (&some, "frank", "--no-accounts", false, Some(level("frank")), Some(level("frank"))),
            (&some, "frank", "--permission view --account pi", false, None, None),
            (&some, "frank", "--permission admin", false, None, None),
            // 沒有登記帳號的通道：沒有帳號好說。/ A tunnel with no accounts: none to speak of.
            (&none, "frank", "--permission view", false, None, None),
        ] {
            let (a, who) = (typed(flags), on.people.find(who).unwrap());
            let had = who.share.as_ref().and_then(Access::of).unwrap();
            let (open, no) = (Open::of(&a, on, who, &had), || every_account(&a.access, on, who, &had));
            assert_eq!((open.asks(), no().or_else(|| open.unsaid(on, who, &had, false)), no().or_else(|| open.unsaid(on, who, &had, true))), (page, script, always), "{} {flags}", who.name);
        }
        for (who, flags, asked) in [("carol", "", true), ("carol", "--permission view", true), ("carol", "--permission admin", false), ("carol", "--keep-token deploy-bot", false), ("alice", "", false)] {
            assert_eq!(which_tokens(&typed(flags), some.people.find(who).unwrap()).is_some(), asked, "{who} {flags}");
        }
    }

    /// 送去哪裡、送什麼：只有說了的那幾樣；群組的分享有自己的編號。/ Where it goes and what is sent: only what was said; a group's share has a number of its own.
    #[test]
    fn only_what_is_said_is_changed() {
        let on = nas(&[(11, "pi"), (12, "root")]);
        for (who, flags, kept, path, body) in [
            ("alice", "--permission edit", &[][..], "/tunnels/share/7/2", json!({ "permission_type": "edit" })),
            ("alice", "--until never", &[], "/tunnels/share/7/2", json!({ "expires_at": null })),
            ("carol", "--permission view --account root", &[1], "/tunnels/share/7/4", json!({ "permission_type": "view", "allowed_target_username_ids": [12], "keep_machine_tokens": [1] })),
            ("group:ops", "--no-accounts", &[], "/api/reverse/server/7/group-shares/31", json!({ "allowed_target_username_ids": [] })),
        ] {
            let terms = Terms::of(&typed(flags).access, &on.accounts, on.name(), 0).unwrap();
            let r = request(&on, on.people.find(who).unwrap(), &terms, kept);
            assert_eq!((r.method, r.path.as_str(), r.body), (Method::PATCH, path, Some(body)), "{who} {flags}");
        }
    }

    /// 改完之後有什麼照伺服器回的；它沒說的（舊的伺服器不說暫時的到什麼時候、有的什麼都不說）照要改成的。群組的從整份名單裡找自己那一筆。
    /// What there is after a change is as the server answers. What it leaves out (an older one doesn't say until when something is raised, or says nothing at all) is as it was to be. For a group its own entry is looked up in the whole list.
    #[test]
    fn what_was_written_is_what_the_server_says() {
        let on = nas(&[(11, "pi")]);
        let raised = Some(("2126-12-25T10:40:00Z".to_string(), Permission::View));
        let will = Access { permission: Permission::Edit, raised: raised.clone(), ..Access::NOTHING };
        let now = |more: Value| {
            let mut v = json!({ "permission_type": "view", "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "expires_at": null });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let has = |raised| Access { permission: Permission::View, accounts: vec![("pi".into(), None)], until: None, raised };
        let list = |id: i64| json!({ "can_manage": true, "shares": [{ "id": 40, "permission_type": "admin", "allowed_target_usernames": [], "permission_until": null }, now(json!({ "id": id, "permission_until": null }))] });
        for (what, who, answer, want) in [
            ("said in full", "frank", now(json!({ "permission_until": null })), has(None)),
            ("raised, and it says until when", "frank", now(json!({ "permission_until": "2126-12-25T10:40:00Z", "base_permission": "view" })), has(raised.clone())),
            ("nothing about a raise", "frank", now(json!({})), has(raised)),
            ("nothing at all", "frank", json!({ "message": "updated" }), will.clone()),
            ("a group, in the whole list", "group:ops", list(31), has(None)),
            ("a group that isn't in it", "group:ops", list(32), will.clone()),
        ] {
            assert_eq!(written(&answer, on.people.find(who).unwrap(), &will), want, "{what}");
        }
    }

    /// 沒有自己的設定可以改：經由群組的說兩條路，還沒分享的說怎麼分享。/ With no settings of their own to change: two ways for one who has it through a group, and how to share for one who has nothing.
    #[test]
    fn somebody_without_settings_of_their_own_is_told_what_to_do() {
        let _said = Speaking::now(Lang::En);
        let on = nas(&[(11, "pi")]);
        for (who, says) in [
            ("bob", "nas isn't shared with bob. To share it: telepy share add nas bob"),
            ("erin", "erin has nas only through group:ops, so there are no settings of their own to change.\n  For everybody in the group: telepy share edit nas group:ops\n  Settings of their own, which then count instead: telepy share add nas erin"),
        ] {
            let spot = Spot { tunnels: std::slice::from_ref(&on.device.tunnel), on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
            assert_eq!(none_of_their_own(&spot), says);
        }
        // 分享被關掉的人：不教他做不到的那個指令。/ Somebody whose sharing is turned off isn't told the command that won't work for them.
        let mut on = on;
        on.people.less_only = true;
        for (who, says) in [
            ("bob", "nas isn't shared with bob."),
            ("erin", "erin has nas only through group:ops, so there are no settings of their own to change.\n  For everybody in the group: telepy share edit nas group:ops"),
        ] {
            let spot = Spot { tunnels: std::slice::from_ref(&on.device.tunnel), on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
            assert_eq!(none_of_their_own(&spot), says);
        }
    }

    /// 只有一陣子的帳號，寫進清單也不會變成一直給：說了才提。怎麼一直給，分享被關掉的人做不到，就不說。
    /// An account that is only for a while doesn't last by being named: mentioned when it was. How to give it for good isn't told to somebody whose sharing is turned off, since they can't.
    #[test]
    fn a_temporary_account_stays_temporary() {
        let _said = Speaking::now(Lang::En);
        let will = Access { accounts: vec![("pi".into(), None), ("root".into(), Some("2126-12-25T10:40:00Z".into()))], ..Access::NOTHING };
        let when = access::short_moment("2126-12-25T10:40:00Z", access::MINUTES);
        for (flags, says) in [("--account pi --account root", Some(format!("Still only for a while: root (until {when}). To give it for good, take it off first and then add it again."))), ("--account pi", None), ("--permission edit", None)] {
            assert_eq!(only_for_a_while(&typed(flags).access, &will, false), says, "{flags}");
            assert_eq!(only_for_a_while(&typed(flags).access, &will, true), says.map(|_| format!("Still only for a while: root (until {when}).")), "{flags}");
        }
    }

    /// 一條通道有沒有人可以改、可以收回。/ Whether a tunnel has anybody to change or take back from.
    #[test]
    fn a_tunnel_shared_with_nobody_is_not_offered() {
        let _said = Speaking::now(Lang::En);
        // 分享給一個還沒有人的群組：人數是 0，但有東西可以改、可以收回；看不到群組數的（較舊的伺服器）就不說。
        // Shared with a group nobody is in yet: no people, but something to change and to take back; where the number of groups isn't known (an older server), nothing is said.
        for (people, groups, says) in [(0, json!(0), Some("shared with nobody")), (2, json!(0), None), (0, json!(1), None), (0, Value::Null, None)] {
            assert_eq!(unshared(&json!({ "shared_with_count": people, "shared_group_count": groups })).as_deref(), says, "{people} {groups}");
        }
    }
}
