//! `telepy share add`：把一條通道分享給一個人或一個群組。通道、對象、可以用哪些帳號登入都寫了就直接做；少了的在終端機上
//! 補：選單、設定頁。設定頁上寫著結果，按 Enter 就是答應。
//! `telepy share add`: share a tunnel with a person or a group. With the tunnel, who, and which accounts all written, it
//! is done at once; what is missing is made up for on a terminal: menus, then the page, which says what it comes to and
//! whose Enter agrees to that.

use super::access::Access;
use super::change::{self, Asks, Change, Live, Making, Next, Request};
use super::menu::{self, Menus, Spot, Tunnel};
use super::page::{self, Ahead, Giving};
use super::terms::Terms;
use super::who::{Kind, Who};
use super::*;
use crate::cli_def::Permission;

const PATH: [&str; 2] = ["share", "add"];

pub(super) fn run(api: Api, a: ShareAdd) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    let typed = how.typed(&PATH, a.tunnel.as_deref(), a.who.as_deref())?;
    if let Some(no) = a.access.contradicts() {
        return Err(Unsaid(no.to_string()).into());
    }
    let (api, me, d) = ready_to_give(api, how.someone)?;
    let menus = Menus {
        sub: "add",
        which: ts!("share which tunnel?"),
        whom: ts!("share it with whom?"),
        not_tunnel: |t| (t.at("require_step_up") == true).then(|| ts!("asks for a confirmation: share it in the web app").to_string()),
        no_tunnel: ts!("Every tunnel you manage confirms it's you first, so sharing them is only possible in the web app."),
        listed: |_| true,
        now: Who::now,
        not_who: |who| who.own().map(|_| ts!("shared already: telepy share edit").to_string()),
        nobody: |tunnel| tr!("There is nobody left to share {tunnel} with: everyone on this Telepy has it already. To change what somebody has: telepy share edit"),
    };
    let hands = Live { api: &api, how: &how };
    let mut adding = Adding { api: &api, how: &how, typed: &a.access, chosen: None, now: now(), making: Making::of(&hands, &me.name) };
    menu::walk(&api, d, &me, typed, &menus, |spot| adding.round(spot))
}

/// 一個 `add` 做到哪裡了；名單重讀幾次都是同一個。/ How far an `add` has got: one and the same however often the lists are read.
struct Adding<'a> {
    api: &'a Api,
    how: &'a How,
    /// 指令上說的。/ What the command says.
    typed: &'a AccessArgs,
    /// 在設定頁上說好的；None = 沒出過那一頁。/ What was settled on the page; None = it didn't show.
    chosen: Option<AccessArgs>,
    /// `--for` 從這裡算：指令開始的時候，或在設定頁按 Enter 的時候。/ `--for` counts from here: when the command began, or when Enter was pressed on the page.
    now: i64,
    making: Making<'a>,
}

impl Adding<'_> {
    /// 照這一份名單做：少了的先在設定頁補。/ Do it by these lists: what is missing is made up for on the page first.
    fn round(&mut self, spot: &Spot) -> Result<Next<i32>> {
        not_theirs_yet(spot)?;
        if self.chosen.is_none() {
            let unsaid = accounts_unsaid(self.typed, spot.on);
            if unsaid && !self.how.someone {
                return Err(Unsaid(which_accounts(spot.on, spot.who)).into());
            }
            if self.how.someone && (spot.picked() || unsaid) {
                match self.page(spot)? {
                    Next::Done(()) => {}
                    Next::Back => return Ok(Next::Back),
                    Next::Again => return Ok(Next::Again),
                }
            }
        }
        self.give(spot)
    }

    /// 設定頁：按了 Enter 就是答應它寫的。/ The page, whose Enter agrees to what it says.
    fn page(&mut self, spot: &Spot) -> Result<Next<()>> {
        let (on, who, typed) = (spot.on, spot.who, self.typed);
        let giving = Giving::at(spot, self.api, now());
        let least = giving.terms(typed, true)?;
        let Some(ahead) = ahead(&mut self.making, typed, on, who, &least)? else { return Ok(self.making.again()) };
        if let Some(no) = ahead.refused() {
            return Err(change::refusal(self.api, on, no));
        }
        let line = |more: &[String]| {
            let (typed, words) = spot.words(more);
            choose::line(spot.tunnels, &PATH, typed, &words)
        };
        let settings = page::settings(typed, &on.accounts, None, giving.now, None);
        let will = |said: &AccessArgs| giving.terms(said, true).ok().map(|terms| terms.over(&Access::NOTHING));
        let page = page::page(&giving, "add", settings, &line, will, &ahead).enter(ts!("share")).esc(spot.esc());
        let Some(cmd) = ready::on_page(line, Some(page))? else { return Ok(Next::Back) };
        let said = page::given(cmd).map_or_else(|| typed.clone(), |(said, _)| said);
        self.now = now();
        let giving = Giving::at(spot, self.api, self.now);
        let will = giving.terms(&said, true)?.over(&Access::NOTHING);
        self.making.shown(ahead.statement(&giving, &will, &[]), ahead.whole());
        self.chosen = Some(said);
        Ok(Next::Done(()))
    }

    /// 照說好的分享。/ Share it as agreed.
    fn give(&mut self, spot: &Spot) -> Result<Next<i32>> {
        let (on, who) = (spot.on, spot.who);
        let giving = Giving::at(spot, self.api, self.now);
        let terms = giving.terms(self.chosen.as_ref().unwrap_or(self.typed), true)?;
        let will = terms.over(&Access::NOTHING);
        let asks = Asks { yes: self.how.yes, keepable: None, over: None, ask: tr!("Share {} with {} all the same?", on.name(), who.text()) };
        let change = Change { on: on.into(), request: &request(on, who, &terms), doing: &tr!("Sharing {} with {}", on.name(), who.text()), see: &spot.see() };
        let made = self.making.make(&change, |told| giving.statement(&will, told), |told, stale| asks.first(told, stale, || giving.now_and_then(&will, Some(told))))?;
        let Some(made) = made else { return Ok(self.making.again()) };
        let code = made.said(self.api, on, self.how.json, |did| {
            // 暫停中、有幾個人照自己的：給了之後的那一筆才準，v2.52.0 也只在那裡說。/ Whether it is paused, and how many go by settings of their own: as it stands once it is given, and v2.52.0 says so nowhere else.
            change::done(Giving { who: &who.after(&did.answer), ..giving }.says(&who.called(), &will, None, Some(&did.told)));
            if on.accounts.is_empty() && will.permission != Permission::Admin {
                ui::hint(&tr!("{} has no accounts to sign in to yet. Once you have added one in the web app: {} --account <name>", on.name(), spot.command("edit")));
            }
            if who.mine() && who.members() == 0 {
                ui::hint(&group::add_people(&group::to_edit(&on.people, who)));
            }
        })?;
        Ok(Next::Done(code))
    }
}

/// 已經直接分享給對方的，不在這裡動它：那是 `edit` 的事。/ What is shared with them already isn't touched here: that is for `edit`.
fn not_theirs_yet(spot: &Spot) -> Result<()> {
    let Some(own) = spot.who.own() else { return Ok(()) };
    let has = Access::of(own).map(|had| had.in_short()).unwrap_or_default();
    bail!(tr!("{} is shared with {} already: {has}.\nChange that: {}", spot.on.name(), spot.who.called(), spot.command("edit")))
}

/// 沒說可以用哪些帳號，而這條通道有：不能悄悄變成「一個都不能」。/ Which accounts wasn't said, and the tunnel has some: it must not quietly turn into none.
fn accounts_unsaid(said: &AccessArgs, on: &Tunnel) -> bool {
    said.account.is_empty() && !said.no_accounts && said.permission != Some(Permission::Admin) && !on.accounts.is_empty()
}

fn which_accounts(on: &Tunnel, who: &Who) -> String {
    let names: Vec<&str> = on.accounts.iter().map(|(_, name)| name.as_str()).collect();
    tr!(
        "Say which accounts of {} {} may sign in to: --account <name> for each, --no-accounts for none (they only see the tunnel), or --permission admin for all of them.\n  It has: {}",
        on.name(),
        who.text(),
        names.join(ts!(", "))
    )
}

fn request(on: &Tunnel, who: &Who, terms: &Terms) -> Request {
    let (path, whom) = match who.kind {
        Kind::Person => (format!("/tunnels/share/{}", on.id()), "shared_with_user_id"),
        Kind::Group => (list::group_shares(&on.id()), "group_id"),
    };
    let mut body = terms.body();
    body.insert(whom.into(), json!(who.id));
    Request { method: Method::POST, path, body: Some(Value::Object(body)) }
}

/// 設定頁上選得到的：給「管理」、給別的（最少的那一種就夠：是不是「管理」才有差），先各問一次。None = 名單要重讀。
/// What the page can choose: ADMIN, and anything else (the least of it will do: only whether it is ADMIN matters), each asked about ahead. None = the lists have to be read again.
fn ahead(making: &mut Making, said: &AccessArgs, on: &Tunnel, who: &Who, least: &Terms) -> Result<Option<Ahead>> {
    let admin = Terms { permission: Some(Permission::Admin), accounts: Some(Vec::new()), ..least.clone() };
    let named = said.no_accounts || !said.account.is_empty();
    let open = said.permission.is_none() && !named;
    let rest = said.permission != Some(Permission::Admin);
    Ahead::ask(making, on, (open || !rest).then(|| request(on, who, &admin)), rest.then(|| request(on, who, least)))
}
