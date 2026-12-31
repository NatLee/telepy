//! 設定頁：給什麼權限、可以用哪些帳號登入、到什麼時候。`add` 從預設開始，`edit` 從現在的樣子開始；指令上說了的那幾樣不再
//! 列。「結果」那幾句是把整條指令讀回來算的，所以說的就是要做的；按 Enter 就是答應它們，之後不再問一次。
//! The settings page: which permission, which accounts to sign in to, until when. `add` starts from the defaults, `edit`
//! from how things are; what the command line said already is not listed. The result is worked out from the whole command
//! read back, so what it says is what will be done; Enter agrees to it, and nothing is asked again after that.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::access::{self, Access};
use super::change::{self, Line, Making, Request, Statement, Told};
use super::menu::{Spot, Tunnel};
use super::moments::{self, Stay};
use super::terms::Terms;
use super::tokens;
use super::who::{Kind, Off, People, Who};
use super::*;
use crate::cli_def::Permission;
use crate::settings::{Choice, Page, Setting, Tick};

/// 給誰、給哪一條，和現在是怎樣。/ Whom it is given to, on which tunnel, and how things are now.
pub(super) struct Giving<'a> {
    pub on: &'a Tunnel,
    pub who: &'a Who,
    /// 現在有什麼：自己的，或經由群組的。/ What they have now: their own, or what comes through a group.
    pub had: Option<Access>,
    /// 這個指令的現在：`--for` 從這裡算。/ The moment of this command, from which `--for` counts.
    pub now: i64,
    /// 網頁上管這條通道分享的那一頁。/ The web page where this tunnel's sharing is managed.
    pub web: String,
}

/// 沒有自己的設定時，給對方的一個群組。/ A group that gives them something without settings of their own.
struct Gives<'a> {
    id: Option<i64>,
    /// 名稱，寫成指令認得的樣子。/ Its name, as a command takes it.
    group: String,
    what: Access,
    /// 從什麼時候起；None = 現在就給。/ Since when; None = it does now.
    from: Option<&'a str>,
}

/// 自己的那一份結束之後，群組給的每一段（伺服器列的，照先後），一段一句。/ Every stretch of what groups give once their own has ended (as the server lists them, in turn), a sentence each.
pub(super) fn then_each(name: &str, people: &People, all: &[Stay]) -> Vec<String> {
    let first = all.first().and_then(|stay| Some(then_through(name, &people.giver(stay.held), &stay.gives()?, stay.from)));
    first.into_iter().chain(all.iter().skip(1).filter_map(|stay| stay.told(people))).collect()
}

/// 自己的那一份結束之後，照哪個群組的、給什麼；`gap` = 中間進不來，到這時候才有。/ Once their own ends, which group counts and what it gives; `gap` = they are out in between, until this moment.
pub(super) fn then_through(name: &str, group: &str, what: &Access, gap: Option<&str>) -> String {
    match gap {
        Some(from) => tr!("After that {name} is out until {}, and from then on has what {group} gives: {}.", access::short_moment(from, access::MINUTES), what.in_full()),
        None => tr!("After that, {name} has what {group} gives: {}.", what.in_full()),
    }
}

/// 伺服器說的那一段看得出是誰給的：寫著一個群組，而且照名單（`groups`）它一個就給得了那麼多。/ Whether a stretch as the server tells it shows who gives it: it names a group, and by the lists (`groups`) that one alone gives as much.
fn shows_who_gives(stay: &Stay, groups: &[Gives]) -> bool {
    let Some(id) = stay.held.at("group_id").as_i64() else { return false };
    let accounts = |access: &Access| access.rights().1;
    let alone = groups.iter().find(|group| group.id == Some(id)).map(|group| accounts(&group.what));
    alone.zip(stay.gives()).is_none_or(|(alone, all)| accounts(&all).is_subset(&alone))
}

fn names_of(groups: &[Gives]) -> String {
    groups.iter().map(|one| one.group.as_str()).collect::<Vec<_>>().join(ts!(", "))
}

impl<'a> Giving<'a> {
    pub fn at(spot: &Spot<'a>, api: &Api, now: i64) -> Giving<'a> {
        Giving { on: spot.on, who: spot.who, had: spot.who.share.as_ref().and_then(Access::of), now, web: spot.on.page(&api.server) }
    }

    /// 對方自己有的；只經由群組有的沒有自己的。/ What they have themselves; one who has it only through a group has none of their own.
    pub fn own(&self) -> Option<&Access> {
        self.had.as_ref().filter(|_| self.who.own().is_some())
    }

    /// 照這些旗標給，之後是什麼；說了通道沒有的帳號就說不行。`first` = 第一次分享，沒說的照預設。
    /// What they have once these flags are given; an account the tunnel doesn't have is refused. `first` = a first share: what isn't said is the default.
    pub fn terms(&self, said: &AccessArgs, first: bool) -> Result<Terms> {
        let terms = Terms::of(said, &self.on.accounts, self.on.name(), self.now)?;
        Ok(if first { terms.first() } else { terms })
    }

    /// 之後會怎樣：第一句是對方能做什麼、到什麼時候；再來是為什麼現在沒有作用、只有一陣子的權限之後回到哪裡，和跟群組的關係。
    /// `called` = 怎麼叫對方（頁面的標題已經有 email，做完那一行才寫）；`lasts` = 說的是多久（`--for`），還沒按 Enter：從按下去算起。
    /// How it will be: first what they can do and until when; then why it doesn't count now, where a permission that is only for a
    /// while goes back to, and what becomes of a group's settings. `called` = how they are called (a page has the email in its
    /// title, the line at the end says it); `lasts` = a length was said (`--for`) and Enter is still to come: it counts from there.
    /// `told` = 伺服器對要送的那個請求說的；設定頁上還沒問，照名單上的。/ What the server says about the very request that is sent; on the page it isn't asked yet, and it goes by the lists.
    pub fn says(&self, called: &str, will: &Access, lasts: Option<i64>, told: Option<&Told>) -> Vec<String> {
        let whom = match self.who.kind {
            Kind::Person => called.to_string(),
            Kind::Group if self.who.members() == 0 => tr!("{called} (whoever joins it; nobody is in it now)"),
            Kind::Group => tr!("{called} ({} now, and whoever joins later)", ui::count(self.who.members(), noun::PERSON)),
        };
        let what = access::sentence(&whom, self.on.name(), will);
        let first = lasts.map_or_else(|| access::with_end(&what, will, self.now), |secs| tr!("{what}, for {} from when you press Enter", until::spelled(secs)));
        let back = will.goes_back().map(|(until, after)| tr!("That permission is only until {}; then it goes back to: {}.", access::short_moment(until, access::MINUTES), after.in_short()));
        let instead = self.who.through().map(|_| tr!("From then on these settings count for {}, not those of {}.", self.who.name, names_of(&self.by_groups())));
        std::iter::once(first).chain(self.not_for_all()).chain(back).chain(instead).chain(self.after_that(will, told)).collect()
    }

    /// 給了也不是馬上每個人都有的：帳號停用了、群組的分享暫停中、裡面有人照自己的設定。
    /// Why giving it doesn't mean that everybody has it at once: a disabled account, a group's share that is paused, people in it with settings of their own.
    fn not_for_all(&self) -> Vec<String> {
        let entry = self.who.share.as_ref().unwrap_or(&self.who.entry);
        let off = Off::of(entry).map(|off| match off {
            Off::Disabled => ts!("Their account is disabled: none of this counts until an admin enables it again.").to_string(),
            Off::Paused if self.who.mine() => tr!("Paused: its members get nothing through it now. A group you made counts only while you own {0}, or are an ADMIN on it directly or through a group the admins keep.", self.on.name()),
            Off::Paused => tr!("Paused: its members get nothing through it now. A group {0} made counts only while {0}'s account is enabled and they own {1}, or are an ADMIN on it directly or through a group the admins keep.", s(entry, "owner"), self.on.name()),
        });
        let own = entry.at("direct").as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0 && self.who.kind == Kind::Group);
        off.into_iter().chain(own.map(|n| tr!("Settings of their own go on counting for {} in it.", ui::count(n, noun::PERSON)))).collect()
    }

    /// 沒有自己的設定的話，哪些群組給對方什麼：現在就讓對方進得來的，各照它的分享（給到什麼時候也看對方那一列：建群組的人先不再管這條通道的話，
    /// 分享上沒有寫）；後面是伺服器說之後才輪到的那一個。這是人的事：群組就算跟誰同名，也不是那個人。
    /// Which groups give them what without settings of their own: those that let them in now, each by its share (until when is for their row to say as
    /// well: when whoever made the group stops managing the tunnel first, the share doesn't show it), and behind them the one the server says begins
    /// only later. That is about a person: a group isn't one, whoever has the same name.
    fn by_groups(&self) -> Vec<Gives<'a>> {
        let Some(row) = self.who.share.as_ref().filter(|_| self.who.kind == Kind::Person) else { return Vec::new() };
        let through = self.who.through();
        let (next, end) = if through.is_some() { (row.at("after_end"), self.had.as_ref().and_then(|had| had.until.clone())) } else { (row.at("without_own"), None) };
        let id = next.at("group_id").as_i64();
        let now = self.on.people.lets_in(&self.who.name, None);
        let given = |group: &&'a Who| Some(Gives { id: Some(group.id), group: group.text(), what: Access::of(group.share.as_ref()?)?.ends_by(end.clone()), from: None });
        let mut all: Vec<Gives> = now.iter().filter_map(given).collect();
        if !now.iter().any(|group| Some(group.id) == id) {
            all.extend(Access::of(next).map(|what| Gives { id, group: self.on.people.giver(next), what, from: next.at("from").as_str() }));
        }
        // 兩份名單之間剛改過：照對方那一列寫的。/ It changed between the two lists: by what their row says.
        if all.is_empty() {
            all.extend(through.zip(self.had.clone()).map(|(name, what)| Gives { id: None, group: format!("group:{name}"), what, from: None }));
        }
        all
    }

    /// 自己的這一份先結束的話，之後照到那時候還在給的群組：哪幾個、各給什麼；那時候還沒開始的，說從什麼時候起。
    /// Should their own end first, the groups that still give by then count after it: which ones, and what each of them gives; of one that hasn't begun by then, since when.
    fn after_that(&self, will: &Access, told: Option<&Told>) -> Vec<String> {
        let name = &self.who.name;
        // 問過伺服器的話，那之後的每一段都在它的回答裡，好幾個群組一起給的也算好了。第一段看不出是誰給的時候，那一段照名單上的（之後的還是照它說的）：跟自己的一樣多，
        // 沒有自己的一刻；或好幾個群組合起來才有，而它只寫著給最多的那一個。
        // Once the server was asked, every stretch from then on is in its answer, with what several groups give together in one. Where the first of them doesn't show who gives it, that one goes by the lists (and the later ones still by the
        // answer): it is as much as their own and has no moment of its own, or only several groups together give it, and the answer names just the one that gives the most.
        let listed = told.filter(|_| self.who.kind == Kind::Person).and_then(|told| moments::held_after(told.change(name)?, Some(will.until.as_deref()?)));
        let mut left: Vec<Gives> = self.by_groups().into_iter().filter(|one| one.what.lasts_longer(will)).collect();
        let mut later = Vec::new();
        if let Some(all) = &listed {
            let Some((first, rest)) = all.split_first().filter(|(first, _)| !shows_who_gives(first, &left)) else { return then_each(name, &self.on.people, all) };
            // 那一段之後就什麼都沒有的話，每一個都到那時候為止。/ With nothing right after it, each of them ends by then.
            if rest.first().is_none_or(|next| next.from != first.until) {
                left.iter_mut().for_each(|one| one.what = one.what.clone().ends_by(first.until.map(str::to_string)));
            }
            later = rest.iter().filter_map(|stay| stay.told(&self.on.people)).collect();
        }
        let first = match left.as_slice() {
            [] => None,
            [Gives { group, what, from, .. }] => Some(then_through(name, group, what, will.gap(*from))),
            several => {
                let one = |Gives { group, what, from, .. }: &Gives| match will.gap(*from) {
                    Some(from) => tr!("{group} (from {} on: {what})", access::short_moment(from, access::MINUTES), what = what.in_full()),
                    None => tr!("{group} ({what})", what = what.in_full()),
                };
                Some(tr!("After that, {name} has what these groups give: {}.", several.iter().map(one).collect::<Vec<_>>().join(ts!(", "))))
            }
        };
        first.into_iter().chain(later).collect()
    }

    /// 這樣給了之後，會不會有哪一刻比現在多。自己有的，結束之後群組給什麼照伺服器說的（給得最多的那一段）；經由群組有的不必算：之後再回到群組，不會比現在的這一列多。
    /// `alone` = 只拿自己的那一份比，群組給什麼都不算：伺服器擋分享被關掉的人就是這樣看的，要不要先確認則是連群組一起看（`access_change/rules.rs`）。
    /// Whether there would be any moment with more than now. For somebody with their own, what the groups give after it is what the server says (the stretch that gives
    /// most); for one who has it through a group there is nothing to add: going back to the group later is never more than the row they have now.
    /// `alone` = that share of their own held against itself, whatever a group gives: so the server goes when it stops somebody whose sharing is turned off, while for a confirmation the groups count too (`access_change/rules.rs`).
    fn gives_more(&self, will: &Access, alone: bool) -> bool {
        let gives = self.who.own().filter(|_| !alone).map(|own| own.at("without_own"));
        let after = gives.and_then(|gives| Some((Access::of(gives)?, gives.at("from").as_str().and_then(table::parse_iso))));
        self.had.as_ref().is_none_or(|had| will.exceeds(had, after.as_ref()))
    }

    /// 對方現在有什麼，再從頭說一次之後會怎樣：說過的不算數了，看得出差在哪裡。
    /// What they have now, and then all of how it will be: once what was said no longer counts, the difference is in sight.
    pub fn now_and_then(&self, will: &Access, told: Option<&Told>) -> Vec<String> {
        let row = self.who.share.as_ref().unwrap_or(&Value::Null);
        let (who, had) = (self.who.called(), self.had.clone().map_or_else(|| ts!("no access").to_string(), |had| had.while_so(row).in_full()));
        let groups: Vec<Gives> = self.by_groups().into_iter().filter(|one| one.from.is_none()).collect();
        let now = if self.who.through().is_some() { tr!("{who} has now, through {}: {had}", names_of(&groups)) } else { tr!("{who} has now: {had}") };
        std::iter::once(now).chain(self.says(&who, will, None, told)).collect()
    }

    /// 要做的時候說的全部：對方會怎樣（照名單上的，設定頁說的就是那樣）、還會牽動誰，和伺服器對要送的那個請求說的（`told`）每一刻，對方的也在裡面，改不改都一樣的那幾段也算。
    /// All there is to say when it is to be done: how it will be for them (by the lists, which is how the page says it), who else changes, and every moment the server tells of about the very request that is sent (`told`), theirs included, also where it is no other than without the change.
    pub fn statement(&self, will: &Access, told: &Told) -> Statement {
        let then = self.after_that(will, Some(told)).into_iter().map(Line::from);
        let exactly = told.others(None).into_iter().chain(told.named()).chain(then).collect();
        Statement { about: self.now_and_then(will, None), others: told.at_once().into_iter().chain(told.once_ended()).collect(), exactly: Some(exactly), kept: told.kept() }
    }

    /// 這一頁的「結果」：會怎樣、還會牽動誰（`also`）；給更多而做不了的話（分享被關掉了，或這條通道要先確認是你、只能在網頁上），現在就說。
    /// The page's result: how it will be and who else changes (`also`); and when it gives more and can't be done here (sharing is turned off, or the tunnel confirms it's you first, which works only on the web), that is said now.
    pub fn result(&self, will: &Access, lasts: Option<i64>, also: Vec<String>) -> Vec<String> {
        let mut out = self.says(&self.who.text(), will, lasts, None);
        out.extend(also);
        if self.on.people.less_only && self.gives_more(will, true) {
            out.push(ts!("This gives more than now, and Telepy won't do that: sharing is turned off for your account.").to_string());
        } else if self.on.asks_first() && self.gives_more(will, false) {
            out.push(tr!("This gives more than now, and {} asks for a confirmation first: that works only in the web app, {}", self.on.name(), self.web));
        }
        out
    }
}

/// 這一頁出來之前先問伺服器的：給「管理」、給別的，各會讓誰跟著變（只看是不是「管理」：對方建立的群組和 token 跟著它走）。
/// None = 這一頁選不到，或跟現在一樣。
/// Asked of the server before the page shows: who changes along when ADMIN is given, and when something else is (that is
/// all that matters: the groups and tokens they made go with it). None = not to be chosen on this page, or as it is now.
#[derive(Default)]
pub(super) struct Ahead {
    pub admin: Option<Told>,
    pub rest: Option<Told>,
    /// 視窗太矮，結果沒有整個寫出來（[`Page::cut`]）。/ The window was too low for all of the result ([`Page::cut`]).
    cut: AtomicBool,
}

impl Ahead {
    /// None = 名單不是最新的（[`Making::look`]）。/ None = the lists aren't the latest ([`Making::look`]).
    pub fn ask(making: &mut Making, on: &Tunnel, admin: Option<Request>, rest: Option<Request>) -> Result<Option<Ahead>> {
        let (to_admin, to_rest) = (admin.is_some(), rest.is_some());
        let some: Vec<Request> = admin.into_iter().chain(rest).collect();
        let told = making.look(on, ts!("Asking Telepy who else it would change"), &some)?;
        Ok(told.map(|all| Ahead::told(to_admin, to_rest, all)))
    }

    /// 問了哪幾份（給「管理」的在前），回答照同樣的順序。/ Which of the two were asked about (the one that gives ADMIN first), the answers in the same order.
    fn told(admin: bool, rest: bool, all: Vec<Told>) -> Ahead {
        let mut all = all.into_iter();
        let mut next = |asked: bool| if asked { all.next() } else { None };
        Ahead { admin: next(admin), rest: next(rest), ..Ahead::default() }
    }

    /// 選了這個權限，問到的是哪一份；None = 是不是「管理」跟現在一樣。/ Which of the two was asked for this permission; None = whether they are an ADMIN stays as it is now.
    fn of(&self, level: Permission) -> Option<&Told> {
        if level == Permission::Admin { self.admin.as_ref() } else { self.rest.as_ref() }
    }

    /// 馬上會跟著變的，一行一件；`kept` = 說好要留下的 token。/ Who changes along at once, a line each; `kept` = the tokens that are to be kept.
    fn others(&self, level: Permission, kept: &[i64]) -> Vec<Line> {
        self.of(level).map(|told| told.keeping(kept).at_once()).unwrap_or_default()
    }

    /// 還是「管理」、但當到什麼時候改了：到那時候跟著失去的人，就是現在不當「管理」會跟著失去的那些。之後群組也讓對方當「管理」的話，
    /// 沒有誰會跟著變。
    /// Still an ADMIN, but until another moment: who loses it along with them then are those who would if they stopped being one now.
    /// Nobody does when a group makes them an ADMIN after that anyway.
    fn once_ended(&self, giving: &Giving, will: &Access) -> Vec<Line> {
        let own = giving.own();
        let moves = own.and_then(Access::admin_until).zip(will.admin_until()).is_some_and(|(was, will)| was != will);
        let after = giving.who.own().and_then(|own| Access::of(own.at("without_own"))).is_some_and(|gives| gives.permission == Permission::Admin);
        self.rest.as_ref().filter(|_| moves && !after).map(Told::people_at_once).unwrap_or_default()
    }

    /// 還會牽動誰，頁面上寫的那幾行：馬上的，和之後的。/ Who else changes, as the page writes it: at once, and later.
    fn also(&self, giving: &Giving, will: &Access, kept: &[i64]) -> Vec<String> {
        let later = self.of(will.permission).map(Told::later_on).unwrap_or_default();
        let also = change::texts(self.others(will.permission, kept)).chain(change::texts(later)).map(|line| tr!("Also: {line}"));
        // 沒有結束的時候，那之後就是你移除它的時候。/ With no end to it, it is over once you remove it.
        let ends = will.admin_until().flatten().is_some();
        let over = |line: String| if ends { tr!("Also, once that has ended: {line}") } else { tr!("Also, once you remove it: {line}") };
        also.chain(change::texts(self.once_ended(giving, will)).map(over)).collect()
    }

    /// 這樣給、留下這些 token，按 Enter 的時候那一頁說的全部：答應的就是這些。/ All the page said when Enter was pressed, with this given and these tokens kept: that is what was agreed to.
    pub fn statement(&self, giving: &Giving, will: &Access, kept: &[i64]) -> Statement {
        let later = self.of(will.permission).map_or_else(|| self.once_ended(giving, will), Told::once_ended);
        Statement { about: giving.now_and_then(will, None), others: self.others(will.permission, kept).into_iter().chain(later).collect(), exactly: None, kept: kept.to_vec() }
    }

    /// 整個結果都寫出來了。/ All of the result was in sight.
    pub fn whole(&self) -> bool {
        !self.cut.load(Relaxed)
    }

    /// 每一種選法伺服器都不讓做：不必出這一頁。/ The server allows none of the choices, so there is no page to show.
    pub fn refused(&self) -> Option<&Value> {
        let mut all = self.admin.iter().chain(&self.rest).map(Told::refused);
        let first = all.next().flatten()?;
        all.all(|no| no.is_some()).then_some(first)
    }
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|w| w.to_string()).collect()
}

/// 這一頁上的設定：`said` 沒說的那幾樣。`own` = 他們自己現在有的（`edit`）；None = 第一次分享。`tokens` = 勾要留下哪些 token 的那一列。
/// The page's settings: what `said` leaves open. `own` = what they have now themselves (`edit`); None = a first share. `tokens` = the row where the tokens to keep are ticked.
pub(super) fn settings(said: &AccessArgs, registered: &[(i64, String)], own: Option<&Access>, now: i64, tokens: Option<Setting>) -> Vec<Setting> {
    let accounts_said = said.no_accounts || !said.account.is_empty();
    let until_said = said.for_.is_some() || said.until.is_some();
    let permission = said.permission.is_none().then(|| permission(own, !accounts_said));
    let accounts = (!accounts_said && said.permission != Some(Permission::Admin) && !registered.is_empty()).then(|| accounts(registered, own));
    let ends = (!until_said).then(|| ends(own, now));
    permission.into_iter().chain(accounts).chain(tokens).chain(ends).collect()
}

/// `admin` = 可以選「管理」：帳號已經說了哪幾個時不行。/ `admin` = ADMIN may be chosen: not when accounts were named already.
fn permission(own: Option<&Access>, admin: bool) -> Setting {
    let every = || Choice { text: ts!("every account").to_string(), note: ts!("Whoever is an ADMIN can use them all.").to_string(), ..Choice::default() };
    let level = |p: Permission, note: &str| Choice {
        text: access::level(p).to_string(),
        note: note.to_string(),
        words: words(&["--permission", access::word(p)]),
        settles: if p == Permission::Admin { vec![(ts!("Can sign in to"), every()), (tokens::name(), tokens::untouched())] } else { Vec::new() },
    };
    let mut all = vec![
        level(Permission::View, ts!("They see the tunnel and whether it is online, and can't change its settings.")),
        level(Permission::Edit, ts!("They can change its settings too.")),
    ];
    if admin {
        all.push(level(Permission::Admin, ts!("Everything you can do with it: share it with others, delete it.")));
    }
    let name = ts!("Permission");
    // 暫時提高的：現在是哪個、到什麼時候、之後是哪個，自己一個選擇；改選別的，暫時的就結束。
    // One raised for a while is a choice of its own (what it is, until when, what comes after); choosing any other ends it.
    if let Some((text, raised)) = own.and_then(|o| Some((o.raise()?, o.permission))) {
        let same = all.iter().find(|c| c.text == access::level(raised));
        let first = Choice { text, note: same.map(|c| c.note.clone()).unwrap_or_default(), words: Vec::new(), settles: same.map(|c| c.settles.clone()).unwrap_or_default() };
        return Setting::new(name, std::iter::once(first).chain(all).collect());
    }
    let at = own.and_then(|o| all.iter().position(|c| c.text == access::level(o.permission))).unwrap_or(0);
    Setting::new(name, all).from(at)
}

fn accounts(registered: &[(i64, String)], own: Option<&Access>) -> Setting {
    let tick = |(_, name): &(i64, String)| {
        let has = own.and_then(|o| o.accounts.iter().find(|(n, _)| n == name));
        let note = has.and_then(|(_, until)| until.as_deref()).map(|at| tr!("until {}", access::short_moment(at, access::MINUTES))).unwrap_or_default();
        Tick { name: name.clone(), note, on: has.is_some() }
    };
    let none = Choice { text: ts!("none").to_string(), note: ts!("Only the accounts that are ticked. With none, they see the tunnel and can't sign in to it.").to_string(), words: words(&["--no-accounts"]), ..Choice::default() };
    let ticks = Setting::ticks(ts!("Can sign in to"), noun::ACCOUNT, registered.iter().map(tick).collect(), "--account", none);
    // 第一次分享一定要寫；「管理」旁邊存著的名單在當「管理」時沒有作用，也看不到：降下來時照它勾好，但要寫出來。
    // A first share always writes them. The list kept beside ADMIN has no effect and is in nobody's sight while they are one: coming down from it, it is ticked, and written out.
    if own.is_some_and(|o| o.permission != Permission::Admin) { ticks.kept() } else { ticks }
}

/// 可以選的長度跟網頁一樣。/ The lengths to choose from are the web's.
fn ends(own: Option<&Access>, now: i64) -> Setting {
    let length = |flag: &str, time: String| Choice { text: tr!("in {time}"), words: words(&["--for", flag]), ..Choice::default() };
    let never = Choice { text: ts!("when you remove it").to_string(), words: words(&["--until", "never"]), ..Choice::default() };
    let had = own.and_then(|o| o.until.as_deref()).map(|at| Choice { text: ui::moment(at, now), ..Choice::default() });
    let lengths = [length("1h", noun::HOUR.count(1)), length("8h", noun::HOUR.count(8)), length("1d", noun::DAY.count(1)), length("7d", noun::DAY.count(7)), length("30d", noun::DAY.count(30))];
    Setting::new(ts!("Access ends"), had.into_iter().chain([never]).chain(lengths).collect()).typed("--until <date>")
}

/// 這條指令說要給什麼、留下哪些 token；不是分享的指令就沒有。/ What a command says is given, and which tokens are kept; nothing for one that isn't about sharing.
pub(super) fn given(cmd: Cmd) -> Option<(AccessArgs, Vec<String>)> {
    match cmd {
        Cmd::Share(ShareArgs { action: Some(ShareAction::Add(ShareAdd { access, .. })), .. }) => Some((access, Vec::new())),
        Cmd::Share(ShareArgs { action: Some(ShareAction::Edit(ShareEdit { access, keep_token, .. })), .. }) => Some((access, keep_token)),
        _ => None,
    }
}

/// 組出這一頁。`line` = 加上這些字的整條指令，`will` = 照這些旗標給，之後是什麼。
/// Put the page together. `line` = the whole command with these words added, `will` = what they have once these flags are given.
pub(super) fn page<'p>(giving: &'p Giving<'p>, sub: &str, settings: Vec<Setting>, line: &'p dyn Fn(&[String]) -> choose::Line, will: impl Fn(&AccessArgs) -> Option<Access> + 'p, ahead: &'p Ahead) -> Page<'p> {
    let command = format!("telepy share {sub}");
    let title = format!("{command} › {} › {}", giving.on.name(), giving.who.called());
    let result = move |more: &[String]| {
        let Some((said, keep)) = line(more).parse().ok().and_then(given) else { return Vec::new() };
        let kept = tokens::kept(&keep, giving.on, giving.who).unwrap_or_default();
        will(&said).map(|will| giving.result(&will, said.for_, ahead.also(giving, &will, &kept))).unwrap_or_default()
    };
    Page::new(title, command, settings, move |more| line(more).shown.ok()).result(result).cut(&ahead.cut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, Speaking};

    const NOW: i64 = 1_798_000_000;

    /// 一條通道：帳號 `pi` 和一個要加引號的。還沒分享給 alice、O'Neil 和兩個群組；bob 經由 ops 有它；carol（「管理」，建了兩把 token）、
    /// dave（有期限，ops 也給他）和 frank（暫時提高到「管理」）有自己的。
    /// A tunnel: the account `pi` and one that needs quotes. Not shared yet with alice, O'Neil and two groups; bob has it through
    /// ops; carol (an ADMIN who made two tokens), dave (with an end, and ops gives some too), frank (raised to ADMIN for a while) and heidi (with an end, and ops gives some only a good while after it) have their own.
    fn nas(asks_first: bool) -> Tunnel {
        let person = |id: i64, name: &str| json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": true });
        let has = |id: i64, name: &str, level: &str, more: Value| {
            let mut v = person(id, name);
            let share = json!({ "permission_type": level, "expires_at": null, "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "via_group": null });
            v.as_object_mut().unwrap().extend(share.as_object().unwrap().clone().into_iter().chain(more.as_object().unwrap().clone()));
            v
        };
        let ops = json!({ "permission_type": "admin", "accounts": [], "every_account": true, "expires_at": null, "group": "ops", "group_id": 12 });
        let shared = [
            has(3, "bob", "admin", json!({ "allowed_target_usernames": [], "via_group": { "group_id": 12, "name": "ops", "group_share_id": 1 } })),
            has(4, "carol", "admin", json!({ "machine_tokens": [{ "id": 1, "name": "deploy bot", "prefix": "tlpm_" }, { "id": 2, "name": "nightly", "prefix": "tlpm_" }] })),
            has(5, "dave", "view", json!({ "expires_at": "2127-01-31T00:00:00Z", "without_own": ops })),
            has(6, "frank", "admin", json!({ "permission_until": "2126-12-25T10:40:00Z", "base_permission": "view" })),
            has(9, "heidi", "view", json!({ "expires_at": "2126-12-25T10:40:00Z", "without_own": { "permission_type": "edit", "accounts": ["pi"], "every_account": false, "expires_at": null, "group": "ops", "group_id": 12, "from": "2127-01-31T00:00:00Z" } })),
        ];
        let groups = json!({ "shares": [], "groups": [{ "id": 12, "name": "ops", "members": 5, "kind": "org" }, { "id": 15, "name": "R&D team", "members": 0, "kind": "personal" }] });
        let people = People::of(&json!({ "users": shared }), &json!({ "users": [person(2, "alice"), person(8, "O'Neil")] }), &groups, "me", "me");
        Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas", "can_share": true, "require_step_up": asks_first })), people, accounts: vec![(11, "pi".into()), (12, "it's me".into())], state: None }
    }

    fn giving<'a>(on: &'a Tunnel, who: &str) -> Giving<'a> {
        let who = on.people.find(who).unwrap();
        Giving { on, who, had: who.share.as_ref().and_then(Access::of), now: NOW, web: "https://t.example/tunnels/7?tab=access".into() }
    }

    fn strings(line: &str) -> Vec<String> {
        // 單引號、雙引號、反斜線，像 shell 那樣拆。/ Split the way a shell does: single quotes, double quotes, backslashes.
        let (mut out, mut word, mut quote, mut chars) = (Vec::new(), None::<String>, None, line.chars());
        while let Some(c) = chars.next() {
            match (quote, c) {
                (None, ' ') => out.extend(word.take()),
                (None, '\'' | '"') => (quote, word) = (Some(c), Some(word.unwrap_or_default())),
                (Some(q), c) if c == q => quote = None,
                (None | Some('"'), '\\') if !cfg!(windows) || quote.is_some() => word.get_or_insert_default().extend(chars.next()),
                (_, c) => word.get_or_insert_default().push(c),
            }
        }
        out.extend(word);
        out
    }

    fn said(flags: &str) -> AccessArgs {
        given(crate::cli_def::again(&strings(&format!("share edit nas alice {flags}"))).unwrap_or_else(|e| panic!("{flags}: {e}"))).unwrap().0
    }

    /// 一條 `share add` / `share edit` 說的：通道、誰、給什麼、留下哪些 token。/ What a `share add` / `share edit` says: the tunnel, who, what is given, which tokens are kept.
    fn parts(words: &[String]) -> (String, String, AccessArgs, Vec<String>) {
        match crate::cli_def::again(words).unwrap_or_else(|e| panic!("{words:?}: {e:#}")) {
            Cmd::Share(ShareArgs { action: Some(ShareAction::Add(a)), .. }) => (a.tunnel.unwrap(), a.who.unwrap(), a.access, Vec::new()),
            Cmd::Share(ShareArgs { action: Some(ShareAction::Edit(a)), .. }) => (a.tunnel.unwrap(), a.who.unwrap(), a.access, a.keep_token),
            other => panic!("{words:?}: {other:?}"),
        }
    }

    /// 每一種選法、每一種打法：印出來的那一行照打，就是要做的那一份、同一條通道、同一個人；第一次分享和從「管理」降下來時，可以
    /// 用哪些帳號一定說出來；「結果」說的就是照它給之後的樣子。
    /// Every way to choose, however the line was begun: the printed line typed again is what is done, on the same tunnel, for
    /// the same one; for a first share, and coming down from ADMIN, which accounts is always said; and the result tells what they have once that is given.
    #[test]
    fn every_combination_reads_back() {
        let on = nas(false);
        let tunnels = [on.device.tunnel.clone()];
        let nothing = Ahead::default();
        // (打的那一行、打的通道、打的人、是誰、幾種選法：權限 × 勾哪幾個 × 期限) / (the typed line, the tunnel and the person typed, who it is, how many ways: permission × ticks × ends)
        let cases = [
            ("share add", None, None, "alice", 3 * 4 * 6),
            ("share add 7 --permission edit", Some("7"), None, "group:R&D team", 4 * 6),
            ("share add --for 8h nas", Some("nas"), None, "bob", 3 * 4),
            ("share add nas user-id:8 --until never", Some("nas"), Some("user-id:8"), "O'Neil", 3 * 4),
            ("share add --account pi --color never", None, None, "group:ops", 2 * 6),
            ("share add --permission view nas -- O'Neil", Some("nas"), Some("O'Neil"), "O'Neil", 4 * 6),
            // 改：再乘上要留下哪幾把 token；期限多一個「現在的」。/ Changing: times which of the two tokens are kept; one more end, the one there is.
            ("share edit --until never", None, None, "carol", 3 * 4 * 4),
            ("share edit nas dave --permission edit", Some("nas"), Some("dave"), "dave", 4 * 7),
            ("share edit 7 --for 1h", Some("7"), None, "frank", 4 * 4),
        ];
        let check = |(typed, tunnel, person, who, ways): (&str, Option<&str>, Option<&str>, &str, usize)| {
            let _said = Speaking::now(Lang::En);
            let args: Vec<String> = typed.split(' ').map(str::to_string).collect();
            let (sub, giving) = (typed.split(' ').nth(1).unwrap(), giving(&on, who));
            let spot = Spot { tunnels: &tunnels, on: &on, who: giving.who, typed: (tunnel, person) };
            let line = |more: &[String]| {
                let (typed, words) = spot.words(more);
                choose::line_in(&args, &tunnels, &["share", sub], typed, &words)
            };
            let own = giving.had.as_ref().filter(|_| sub == "edit");
            let will = |said: &AccessArgs| giving.terms(said, own.is_none()).ok().map(|terms| terms.over(own.unwrap_or(&Access::NOTHING)));
            let before = line(&[]).parse().map(|cmd| given(cmd).unwrap().0).unwrap();
            let mut page = page(&giving, sub, settings(&before, &on.accounts, own, NOW, own.and_then(|_| tokens::setting(giving.who))), &line, will, &nothing);
            let all = page.every_way();
            assert_eq!(all.len(), ways, "{typed}");
            for more in all {
                let shown = page.line(&more).unwrap();
                let (t, w, access, keep) = parts(&strings(&shown)[1..]);
                let (run, kept) = given(line(&more).parse().unwrap()).unwrap();
                assert_eq!((&run, &kept), (&access, &keep), "{shown}");
                assert_eq!((super::super::tunnel(&tunnels, &t).unwrap().at("id"), on.people.find(&w).unwrap().id), (&json!(7), giving.who.id), "{shown}");
                let will = will(&run).unwrap();
                let listed = will.permission == Permission::Admin || own.is_some_and(|own| own.permission != Permission::Admin);
                assert!(run.no_accounts || !run.account.is_empty() || listed, "{shown}");
                assert!(kept.is_empty() || will.permission != Permission::Admin, "an ADMIN's tokens work anyway: {shown}");
                assert_eq!(page.told(&more), giving.result(&will, run.for_, Vec::new()), "{shown}");
            }
        };
        std::thread::scope(|scope| cases.into_iter().for_each(|case| drop(scope.spawn(move || check(case)))));
    }

    /// 說了的那幾樣不再列；沒登記帳號的通道沒有得勾；已經說了哪幾個帳號，就不能再選「管理」。
    /// What was said is not listed again; a tunnel with no accounts has none to tick; with accounts named, ADMIN can't be chosen any more.
    #[test]
    fn only_what_is_open_is_on_the_page() {
        let _said = Speaking::now(Lang::En);
        let some = nas(false).accounts;
        for (flags, registered, want) in [
            ("", &some[..], "Permission 3, Can sign in to, Access ends 6"),
            ("--permission view", &some, "Can sign in to, Access ends 6"),
            ("--permission admin", &some, "Access ends 6"),
            ("--account pi", &some, "Permission 2, Access ends 6"),
            ("--no-accounts --for 1h", &some, "Permission 2"),
            ("--permission edit --no-accounts --until never", &some, ""),
            ("", &[], "Permission 3, Access ends 6"),
        ] {
            let all = settings(&said(flags), registered, None, NOW, None);
            let shown: Vec<String> = all.iter().map(|s| if s.choices.is_empty() { s.name.to_string() } else { format!("{} {}", s.name, s.choices.len()) }).collect();
            assert_eq!(shown.join(", "), want, "{flags}");
        }
    }

    /// 改的那一頁從現在的樣子開始：沒動過就一個字都不加；從「管理」降下來，存著的名單勾好而且寫出來；暫時的帳號寫出到什麼時候，
    /// 暫時提高的權限自己一個選擇。
    /// The page of a change starts from how things are: untouched, it adds no word; coming down from ADMIN, the list kept is ticked and written out; a temporary account says until when, and a permission raised for a while is a choice of its own.
    #[test]
    fn a_change_starts_from_how_things_are() {
        let _said = Speaking::now(Lang::En);
        let on = nas(false);
        let later = "2126-12-25T10:40:00Z";
        let when = access::short_moment(later, access::MINUTES);
        let had = |permission, raised: Option<(String, Permission)>| Access { permission, accounts: vec![("it's me".into(), Some(later.into()))], until: Some(later.into()), raised };
        let raised = || Some((later.to_string(), Permission::View));
        for (what, own, untouched, choices, down) in [
            ("a VIEW", had(Permission::View, None), "", vec!["view", "edit", "admin"], "--permission edit"),
            // 「管理」時名單沒有作用、也看不到：不管有沒有動過都寫。/ Beside ADMIN the list has no effect and isn't in sight: written, touched or not.
            ("an ADMIN", had(Permission::Admin, None), "", vec!["view", "edit", "admin"], "--permission edit --account it's me"),
            ("raised for a while", Access { until: Some("2126-12-26T10:40:00Z".into()), ..had(Permission::Admin, raised()) }, "", vec![&format!("admin until {when}, then view"), "view", "edit", "admin"], "--permission edit --account it's me"),
            // 整份那時候也結束了：沒有「之後」。/ The whole of it is over by then too: there is no "then".
            ("raised until all of it ends", had(Permission::Admin, raised()), "", vec!["view", "edit", "admin"], "--permission edit --account it's me"),
        ] {
            let all = settings(&AccessArgs::default(), &on.accounts, Some(&own), NOW, None);
            assert_eq!(all[0].choices.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), choices, "{what}");
            assert_eq!(all[2].choices[..2].iter().map(|c| c.words.join(" ")).collect::<Vec<_>>(), ["", "--until never"], "{what}");
            let mut page = Page::new(String::new(), String::new(), all, |_| None);
            let ways = page.every_way();
            assert!(ways.iter().any(|w| w.join(" ") == untouched) && ways.iter().any(|w| w.join(" ") == down), "{what}: {ways:?}");
        }
        // 要留下哪些 token 跟在帳號後面。/ Which tokens to keep stands behind the accounts.
        let all = settings(&AccessArgs::default(), &on.accounts, Some(&had(Permission::Admin, None)), NOW, tokens::setting(on.people.find("carol").unwrap()));
        assert_eq!(all.iter().map(|s| s.name).collect::<Vec<_>>(), ["Permission", "Can sign in to", "Tokens to keep", "Access ends"]);
    }

    /// 說得出跟原本不一樣的：群組是現在的人和之後加入的人；經由群組的人之後照這裡的設定；自己的先結束的話，之後照群組的；暫時提高
    /// 的權限之後回到哪裡；給更多要先確認的通道，現在就說只能在網頁上做。
    /// What is different is told: a group is who is in it now and who joins later; for somebody in through a group these settings count from then on; when their own ends first, what the group gives counts after it; where a permission raised for a while goes back to; and on a tunnel that confirms first, that more works only on the web.
    #[test]
    fn the_result_says_what_becomes_of_them() {
        let _said = Speaking::now(Lang::En);
        let (plain, asks_first) = (nas(false), nas(true));
        let day = "2026-12-31T00:00:00Z";
        let until = ui::moment(day, NOW);
        let view = Access { accounts: vec![("pi".into(), None)], ..Access::NOTHING };
        let short = Access { until: Some(day.into()), ..view.clone() };
        let more = "This gives more than now, and nas asks for a confirmation first: that works only in the web app, https://t.example/tunnels/7?tab=access";
        let raised = Access { permission: Permission::Admin, raised: Some(("2126-12-25T10:40:00Z".into(), Permission::View)), ..view.clone() };
        let raise = access::short_moment("2126-12-25T10:40:00Z", access::MINUTES);
        let edit = Access { permission: Permission::Edit, ..view.clone() };
        let (longer, begins) = ("2127-01-15T00:00:00Z", access::short_moment("2127-01-31T00:00:00Z", access::MINUTES));
        let gap = Access { until: Some(longer.into()), ..view.clone() };
        let every = "can sign in to nas with every account, share it with others and delete it";
        let instead = "From then on these settings count for bob, not those of group:ops.";
        for (on, who, will, lasts, want) in [
            (&plain, "alice", &view, None, vec!["alice can sign in to nas as pi, until you remove it".to_string()]),
            // 說的是多久：從按下 Enter 算起，不寫成現在算出來的那一刻。/ A length was said: it counts from Enter, so the moment it would be by now isn't written.
            (&plain, "alice", &short, Some(8 * 3600), vec!["alice can sign in to nas as pi, for 8 hours from when you press Enter".into()]),
            (&plain, "group:ops", &view, None, vec!["group:ops (5 people now, and whoever joins later) can sign in to nas as pi, until you remove it".into()]),
            (&plain, "group:R&D team", &Access::NOTHING, None, vec!["group:R&D team (whoever joins it; nobody is in it now) can see nas, but can't sign in to it, until you remove it".into()]),
            (&plain, "bob", &view, None, vec!["bob can sign in to nas as pi, until you remove it".into(), instead.into()]),
            (&plain, "bob", &short, None, vec![format!("bob can sign in to nas as pi, until {until}"), instead.into(), "After that, bob has what group:ops gives: admin, every account.".into()]),
            // 自己有的，群組也給：只有自己的會先結束時才說。/ Somebody with their own whom a group gives some too: said only when their own ends first.
            (&plain, "dave", &short, None, vec![format!("dave can sign in to nas as pi, until {until}"), "After that, dave has what group:ops gives: admin, every account.".into()]),
            (&plain, "dave", &view, None, vec!["dave can sign in to nas as pi, until you remove it".into()]),
            (&plain, "frank", &raised, None, vec![format!("frank {every}, until you remove it"), format!("That permission is only until {raise}; then it goes back to: view, pi.")]),
            (&asks_first, "alice", &view, None, vec!["alice can sign in to nas as pi, until you remove it".into(), more.into()]),
            // 經由群組已經有「管理」的：給少一點不用確認。/ Somebody who is an ADMIN through a group: giving less needs no confirmation.
            (&asks_first, "bob", &view, None, vec!["bob can sign in to nas as pi, until you remove it".into(), instead.into()]),
            // 自己的早一點結束，群組給的就早一點來：那時候比現在多。反過來，一直照自己的就沒有更多。
            // With their own over sooner, what the group gives comes sooner, and is more by then. The other way round, their own for good gives no more.
            (&asks_first, "dave", &short, None, vec![format!("dave can sign in to nas as pi, until {until}"), "After that, dave has what group:ops gives: admin, every account.".into(), more.into()]),
            (&asks_first, "dave", &view, None, vec!["dave can sign in to nas as pi, until you remove it".into()]),
            // 暫時的「管理」換成一直是「編輯」：那之後比原本多。/ EDIT for good instead of ADMIN for a while: more than there would be after it.
            (&asks_first, "frank", &edit, None, vec!["frank can sign in to nas as pi and change its settings, until you remove it".into(), more.into()]),
            // 群組給的之後才開始：自己的延長到中間那一段，那一段原本什麼都沒有。/ What the group gives begins only later: their own, made to last into the gap, is there where nothing was.
            (&asks_first, "heidi", &gap, None, vec![format!("heidi can sign in to nas as pi, until {}", ui::moment(longer, NOW)), format!("After that heidi is out until {begins}, and from then on has what group:ops gives: edit, pi."), more.into()]),
        ] {
            assert_eq!(giving(on, who).result(will, lasts, Vec::new()), want, "{who}");
        }
        // 分享被關掉的人：選了給更多的，現在就說不會做；給少的不說。要先確認的通道也一樣，去網頁上也沒有用。伺服器看的是自己的這一份，不管群組之後給多少：早一點結束是給少，不再結束是給多。
        // 早一點結束，群組給的就早一點來：要先確認的通道看的是這個，所以那一步只有網頁做得到，照樣要先說。
        // For somebody whose sharing is turned off, choosing more says at once that it won't be done, and choosing less says nothing. The same on a tunnel that confirms first: the web wouldn't do it either.
        // The server goes by their own share, whatever a group gives after it: a sooner end is less, and no end any more is more.
        // With a sooner end, what a group gives comes sooner. That is what a tunnel that confirms first goes by, so there it takes the web, and that is said beforehand as ever.
        let refused = "This gives more than now, and Telepy won't do that: sharing is turned off for your account.";
        for mut on in [nas(false), nas(true)] {
            on.people.less_only = true;
            let sooner = if on.asks_first() { vec![more] } else { vec![] };
            for (who, will, want) in [("dave", &edit, vec![refused]), ("frank", &edit, vec![refused]), ("dave", &view, vec![refused]), ("dave", &short, sooner), ("carol", &edit, vec![])] {
                let says = giving(&on, who).result(will, None, Vec::new());
                assert_eq!(says.iter().filter(|line| line.starts_with("This gives more")).map(String::as_str).collect::<Vec<_>>(), want, "{who}");
            }
        }
        // 還會牽動誰接在後面，網頁那一句還是最後。/ Who else changes comes behind it, the sentence about the web still last.
        let all = giving(&asks_first, "alice").result(&view, None, vec!["Also: x".into()]);
        assert_eq!(all[1..], ["Also: x", more]);
    }

    /// 群組的分享和帳號不是每次都照寫的那樣算：裡面有人有自己的設定、分享暫停中、帳號停用了；同時在幾個群組裡，各給什麼；群組
    /// 的那一份之後才開始的，中間那一段說沒有。重新問的時候先說現在有什麼。
    /// What is given to a group or an account doesn't always count the way it is written: somebody in it has settings of their own, the
    /// share is paused, the account is disabled; in several groups at once, what each of them gives; and what a group gives only later
    /// leaves a gap, which is told. Asked again, what they have now comes first.
    #[test]
    fn what_does_not_count_for_everybody_is_told() {
        let _said = Speaking::now(Lang::En);
        let (day, later) = ("2026-12-31T00:00:00Z", "2126-12-25T10:40:00Z");
        let (until, when) = (ui::moment(day, NOW), access::short_moment(later, access::MINUTES));
        let person = |id: i64, name: &str, more: Value| {
            let mut v = json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": true, "permission_type": "view", "expires_at": null, "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "via_group": null });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let gives = |name: &str, id: i64, from: Value| json!({ "permission_type": "edit", "accounts": ["root"], "every_account": false, "expires_at": later, "group": name, "group_id": id, "from": from });
        let share = |id: i64, name: &str, owner: Option<&str>, direct: i64, members: &[&str]| json!({ "id": id + 20, "group_id": id, "name": name, "permission_type": "view", "expires_at": null, "allowed_target_usernames": [], "active": owner != Some("erin"), "mine": false, "owner": owner, "direct": direct, "members": members.len(), "member_names": members });
        let shared = json!({ "users": [
            person(3, "bob", json!({ "without_own": gives("guild", 23, Value::Null) })),
            person(4, "carol", json!({ "without_own": gives("night-shift", 13, json!(later)) })),
            person(5, "dave", json!({ "is_active": false })),
            // 兩個群組裡先到期的那個是 `later`；全部結束還要更晚。/ `later` is when the first of the two groups ends; the last of it is over later still.
            person(6, "erin", json!({ "permission_type": "edit", "via_group": { "group_id": 12, "name": "ops", "group_share_id": 32 }, "expires_at": "2127-06-01T00:00:00Z", "after_end": gives("leads", 14, json!(later)) })),
            // 核准給 frank 的一陣子，給了自己的設定就沒有了：群組給的還是只有「檢視」。/ What was approved for frank for a while is gone once there are settings of their own: the group gives VIEW and no more.
            person(8, "frank", json!({ "permission_type": "edit", "permission_until": later, "base_permission": "view", "via_group": { "group_id": 12, "name": "ops", "group_share_id": 32 } })),
            // 現在沒有哪個群組讓 heidi 進來，之後才開始的那一個叫的名字還有別的群組也在用。/ No group lets heidi in now, and the one that begins later shares its name with another.
            person(9, "heidi", json!({ "without_own": gives("pager", 20, json!(later)) })),
            // 群組的那一筆沒有寫期限，這一列有：建的人到時候就不再管這條通道。/ The group's share has no end written on it and this row does: whoever made the group stops managing the tunnel by then.
            person(10, "ivan", json!({ "via_group": { "group_id": 22, "name": "shift", "group_share_id": 42 }, "expires_at": later })),
        ] });
        let mut guild = share(23, "guild", None, 0, &["bob"]);
        (guild["permission_type"], guild["allowed_target_usernames"], guild["expires_at"]) = (json!("edit"), json!([{ "id": 12, "username": "root" }]), json!(later));
        let mut mine = share(17, "door", Some("erin"), 0, &["dave"]);
        (mine["mine"], mine["owner"]) = (json!(true), json!("me"));
        // 舊的伺服器只在分享上說暫停，「可以選的」那一筆沒說。/ An older server says "paused" only of the share, not of the group among those to choose from.
        let old = json!({ "id": 38, "group_id": 18, "name": "club", "permission_type": "view", "expires_at": null, "allowed_target_usernames": [], "active": false, "mine": true, "owner": "me", "direct": 1, "members": 1, "member_names": ["dave"] });
        let shares = [
            share(12, "ops", None, 1, &["erin", "frank"]),
            share(13, "night-shift", Some("erin"), 0, &["carol"]),
            share(14, "leads", None, 2, &["erin"]),
            share(20, "pager", Some("erin"), 0, &["heidi"]),
            share(22, "shift", Some("carol"), 0, &["ivan"]),
            guild,
            mine,
            old,
        ];
        // 有一個群組叫 bob，跟 bob 這個人無關；別的伺服器（v2.52.0）沒說的，它也沒說。/ One group is called bob, which has nothing to do with the person; and it says no more of itself than v2.52.0 does.
        let groups = json!({ "shares": shares, "groups": [{ "id": 19, "name": "bob", "members": 2, "kind": "personal" }, { "id": 21, "name": "pager", "members": 1, "kind": "personal" }, { "id": 18, "name": "club", "members": 1, "kind": "personal" }, { "id": 15, "name": "crew", "members": 3, "kind": "personal", "direct": 2, "active": true }, { "id": 16, "name": "mates", "members": 1, "kind": "personal", "direct": 1, "active": false }] });
        let people = People::of(&shared, &json!({ "users": [] }), &groups, "me", "me");
        let on = Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas", "can_share": true, "require_step_up": true })), people, accounts: vec![(11, "pi".into())], state: None };
        let short = Access { until: Some(day.into()), ..Access::NOTHING };
        let first = |who: &str| format!("{who} can see nas, but can't sign in to it, until {until}");
        let own = "Paused: its members get nothing through it now. A group you made counts only while you own nas, or are an ADMIN on it directly or through a group the admins keep.".to_string();
        for (who, rest) in [
            ("bob", vec![format!("After that, bob has what group:guild gives: edit, root, until {when}.")]),
            ("carol", vec![format!("After that carol is out until {when}, and from then on has what group:night-shift gives: edit, root, until {when}.")]),
            ("dave", vec!["Their account is disabled: none of this counts until an admin enables it again.".into()]),
            ("erin", vec!["From then on these settings count for erin, not those of group:ops, group:leads.".into(), format!("After that, erin has what these groups give: group:ops (view, can't sign in, until {0}), group:leads (view, can't sign in, until {0}).", access::short_moment("2127-06-01T00:00:00Z", access::MINUTES))]),
            ("frank", vec!["From then on these settings count for frank, not those of group:ops.".into(), "After that, frank has what group:ops gives: view, can't sign in.".into()]),
            ("heidi", vec![format!("After that heidi is out until {when}, and from then on has what group:pager (group-id:20) gives: edit, root, until {when}.")]),
            ("ivan", vec!["From then on these settings count for ivan, not those of group:shift.".into(), format!("After that, ivan has what group:shift gives: view, can't sign in, until {when}.")]),
            ("group:bob", vec![]),
            ("group:ops", vec!["Settings of their own go on counting for 1 person in it.".into()]),
            ("group:night-shift", vec!["Paused: its members get nothing through it now. A group erin made counts only while erin's account is enabled and they own nas, or are an ADMIN on it directly or through a group the admins keep.".into()]),
            ("group:door", vec![own.clone()]),
            ("group:club", vec![own.clone(), "Settings of their own go on counting for 1 person in it.".into()]),
            // 還沒分享的，給之前就說。/ One it isn't shared with yet: told before it is.
            ("group:mates", vec![own, "Settings of their own go on counting for 1 person in it.".into()]),
            ("group:crew", vec!["Settings of their own go on counting for 2 people in it.".into()]),
        ] {
            let giving = giving(&on, who);
            let called = if giving.who.kind == Kind::Person { who.to_string() } else { format!("{who} ({} now, and whoever joins later)", ui::count(giving.who.members(), noun::PERSON)) };
            assert_eq!(giving.says(who, &short, None, None), std::iter::once(first(&called)).chain(rest).collect::<Vec<_>>());
        }
        // 一直有自己的設定：群組給的到時候就沒有了的人，那之後比現在多。/ Settings of their own for good: more than now for one whose group's part is over by then.
        for (who, more) in [("ivan", true), ("frank", false)] {
            assert_eq!(giving(&on, who).result(&Access::NOTHING, None, Vec::new()).iter().any(|line| line.starts_with("This gives more than now")), more, "{who}");
        }
        // v2.52.0 給了之後才說暫停中、有幾個人照自己的：照它回的那一筆說。/ v2.52.0 says only once it is given that it is paused, and how many go by settings of their own: told by the entry it answers with.
        let given = giving(&on, "group:bob");
        let now = given.who.after(&json!({ "shares": [{ "group_id": 12, "active": true, "direct": 3 }, { "group_id": 19, "active": false, "mine": true, "direct": 1 }] }));
        let paused = "Paused: its members get nothing through it now. A group you made counts only while you own nas, or are an ADMIN on it directly or through a group the admins keep.";
        assert_eq!(Giving { who: &now, ..given }.says("group:bob", &short, None, None)[1..], [paused, "Settings of their own go on counting for 1 person in it."]);
        // 人的那一份不在群組的名單裡，就算編號一樣。/ A person's share is on no list of groups, not even under the same number.
        let bob = giving(&on, "bob").who;
        assert_eq!(bob.after(&json!({ "shares": [{ "group_id": 3, "active": false }] })), *bob);
        for (who, now) in [("bob", "bob (bob@example.com) has now: view, pi".to_string()), ("erin", format!("erin (erin@example.com) has now, through group:ops, group:leads: edit, pi, until {when}")), ("group:crew", "group:crew has now: no access".into())] {
            let all = giving(&on, who).now_and_then(&short, None);
            assert!(all[0] == now && all[1].contains("can see nas") && all.len() >= 2, "{who}: {all:?}");
        }
    }

    /// 自己的設定結束之後靠誰：到那時候還在給的每一個群組各給什麼，不管它現在就給還是之後才開始。
    /// Whom they have it through once settings of their own are over: what each group that still gives by then gives, whether it does now or begins only later.
    #[test]
    fn what_comes_after_their_own_is_what_still_gives_by_then() {
        let _said = Speaking::now(Lang::En);
        let (soon, noon, day, later) = ("2026-12-30T00:00:00Z", "2026-12-30T12:00:00Z", "2026-12-31T00:00:00Z", "2126-12-25T10:40:00Z");
        let when = |at: &str| access::short_moment(at, access::MINUTES);
        let gives = |group: (&str, i64), level: &str, until: Option<&str>, from: Option<&str>| json!({ "permission_type": level, "accounts": ["pi"], "every_account": level == "admin", "expires_at": until, "group": group.0, "group_id": group.1, "from": from });
        let person = |id: i64, name: &str, via: Option<(&str, i64)>, until: Option<&str>, next: Value| {
            let through = via.map(|(group, id)| json!({ "group_id": id, "name": group, "group_share_id": id + 20 }));
            let key = if via.is_some() { "after_end" } else { "without_own" };
            json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "is_active": true, "permission_type": "view", "expires_at": until, "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "via_group": through, key: next })
        };
        let share = |id: i64, name: &str, until: Option<&str>, active: bool, members: &[&str]| json!({ "id": id + 20, "group_id": id, "name": name, "permission_type": "view", "expires_at": until, "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "active": active, "mine": false, "owner": "erin", "direct": 0, "members": members.len(), "member_names": members });
        let (ops, crew, night, pager) = (("ops", 12), ("crew", 13), ("night", 14), ("pager", 15));
        let shared = json!({ "users": [
            person(3, "bob", None, None, gives(ops, "edit", None, Some(later))),
            person(4, "carol", None, None, gives(night, "admin", None, Some(later))),
            person(5, "dave", Some(crew), None, gives(pager, "edit", Some(noon), Some(soon))),
            // 群組一直給；伺服器說的是它跟另一個一起給的那份什麼時候少了一塊。/ The group gives all along; what the server names is when a part of what it gives together with another goes.
            person(6, "erin", None, None, gives(crew, "view", None, Some(later))),
            person(8, "frank", Some(("ops", 11)), Some(soon), gives(night, "admin", None, Some(later))),
            // 之後才開始，但在自己的結束之前：中間沒有進不來的時候。/ It begins later, yet before their own is over: they are never out in between.
            person(9, "grace", None, None, gives(night, "admin", None, Some(soon))),
        ] });
        let shares = [
            share(11, "ops", Some(soon), true, &["bob", "frank"]),
            share(12, "ops", None, false, &["bob"]),
            share(13, "crew", None, true, &["carol", "dave", "erin"]),
            share(14, "night", None, false, &["carol", "frank"]),
            share(15, "pager", Some(noon), false, &["dave"]),
            // 跟 dave 同名的群組：裡面有誰、誰在別的群組裡，都跟它無關。/ A group with dave's name: who is in it, and which groups dave is in, are none of its business.
            share(16, "dave", None, true, &[]),
        ];
        let people = People::of(&shared, &json!({ "users": [] }), &json!({ "shares": shares, "groups": [] }), "me", "me");
        let on = Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas", "can_share": true })), people, accounts: vec![(11, "pi".into())], state: None };
        let short = Access { until: Some(day.into()), ..Access::NOTHING };
        for (who, now, rest) in [
            ("bob", "bob (bob@example.com) has now: view, pi".to_string(), vec![format!("After that bob is out until {}, and from then on has what group:ops (group-id:12) gives: edit, pi.", when(later))]),
            ("carol", "carol (carol@example.com) has now: view, pi".into(), vec![format!("After that, carol has what these groups give: group:crew (view, pi), group:night (from {} on: admin, every account).", when(later))]),
            ("dave", format!("dave (dave@example.com) has now, through group:crew: view, pi, until {}", when(soon)), vec!["From then on these settings count for dave, not those of group:crew, group:pager.".into(), "After that, dave has what group:crew gives: view, pi.".into()]),
            ("erin", "erin (erin@example.com) has now: view, pi".into(), vec!["After that, erin has what group:crew gives: view, pi.".into()]),
            ("frank", format!("frank (frank@example.com) has now, through group:ops (group-id:11): view, pi, until {}", when(soon)), vec!["From then on these settings count for frank, not those of group:ops (group-id:11), group:night.".into(), format!("After that frank is out until {}, and from then on has what group:night gives: admin, every account.", when(later))]),
            ("grace", "grace (grace@example.com) has now: view, pi".into(), vec!["After that, grace has what group:night gives: admin, every account.".into()]),
            ("group:dave", "group:dave has now: view, pi".into(), vec![]),
        ] {
            let all = giving(&on, who).now_and_then(&short, None);
            assert_eq!((&all[0], &all[2..]), (&now, &rest[..]), "{who}");
        }
    }

    /// 伺服器列出了每一刻，自己的結束之後就照它說的：給到什麼時候、再之後又換成哪個群組、或根本沒有了；第一段看不出是哪個群組給的（跟自己的一樣多，所以沒有另外
    /// 列一刻）、或沒有列的，照名單上的。
    /// Where the server lists every moment, what comes once their own is over is told by those: until when, which other group after that, or that there is nothing; where the first of them doesn't show which group
    /// gives it (it is as much as their own, so there is no moment for it), or none are listed, it goes by the lists.
    #[test]
    fn what_comes_after_their_own_is_told_by_the_moments_the_server_lists() {
        let _said = Speaking::now(Lang::En);
        let on = nas(false);
        let (noon, two, six) = ("2126-12-25T04:00:00Z", "2126-12-25T06:00:00Z", "2126-12-25T10:00:00Z");
        let when = |at: &str| access::short_moment(at, access::MINUTES);
        let will = Access { until: Some(noon.into()), ..Access::NOTHING };
        let by = |level: &str, group: &str, id: i64| json!({ "permission_type": level, "accounts": ["pi"], "every_account": level == "admin", "expires_at": null, "group": group, "group_id": id });
        let own = |level: &str| json!({ "permission_type": level, "accounts": ["pi"], "every_account": level == "admin", "expires_at": noon });
        let (ops, night) = (by("admin", "ops", 12), by("edit", "night", 13));
        let by_the_lists = "After that, dave has what group:ops gives: admin, every account.".to_string();
        for (what, steps, want) in [
            ("a group, until it ends as well", vec![(None, own("view")), (Some(noon), ops.clone()), (Some(two), Value::Null)], vec![format!("After that, dave has what group:ops gives: admin, every account, until {}.", when(two))]),
            (
                "one group and then another",
                vec![(None, own("view")), (Some(noon), ops.clone()), (Some(two), night.clone())],
                vec![format!("After that, dave has what group:ops gives: admin, every account, until {}.", when(two)), format!("From {} on, through group:night: edit, pi", when(two))],
            ),
            (
                "nothing at first",
                vec![(None, own("view")), (Some(noon), Value::Null), (Some(six), night.clone())],
                vec![format!("After that dave is out until {}, and from then on has what group:night gives: edit, pi.", when(six))],
            ),
            ("nothing at all", vec![(None, own("view")), (Some(noon), Value::Null)], vec![]),
            ("as much as their own", vec![(None, own("admin"))], vec![by_the_lists.clone()]),
            // 之後的那一刻還是說得出來。/ The moment that comes later can be told all the same.
            ("as much as their own, and another later", vec![(None, own("admin")), (Some(six), night.clone())], vec![by_the_lists.clone(), format!("From {} on, through group:night: edit, pi", when(six))]),
            ("not listed", vec![], vec![by_the_lists]),
        ] {
            let steps: Vec<Value> = steps.iter().map(|(from, after)| json!({ "from": from, "before": own("view"), "after": after, "more": true })).collect();
            let steps = if steps.is_empty() { Value::Null } else { json!(steps) };
            let dave = json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "username": "dave" }, "group": null, "named": true, "before": own("view"), "after": own("view"), "later": null, "until": null, "steps": steps });
            let all = giving(&on, "dave").now_and_then(&will, told(vec![dave], Vec::new()).as_ref());
            assert_eq!(all[2..], want, "{what}");
        }
    }

    /// 好幾個群組合起來才有的，每一刻只寫著給最多的那一個群組：各給什麼照名單說，不算在它一個頭上；它一個就給得了的，還是照那一刻說。之後什麼都沒有了的話，各寫到那時候。
    /// What only several groups together give comes with the name of the one that gives the most: what each of them gives is told by the lists, and not put down to that one alone; where that one gives all of it, it is still told by the moment. When there is nothing after it, each is told with that end.
    #[test]
    fn what_several_groups_give_together_is_told_of_each() {
        let _said = Speaking::now(Lang::En);
        let (noon, six) = ("2126-12-25T04:00:00Z", "2126-12-25T10:00:00Z");
        let when = |at: &str| access::short_moment(at, access::MINUTES);
        let share = |id: i64, name: &str, level: &str, account: &str| json!({ "id": id + 20, "group_id": id, "name": name, "permission_type": level, "expires_at": null, "allowed_target_usernames": [{ "id": 11, "username": account }], "active": true, "mine": false, "owner": null, "direct": 0, "members": 1, "member_names": ["bob"] });
        let own = json!({ "permission_type": "view", "accounts": ["pi"], "every_account": false, "expires_at": noon });
        let bob = json!({ "id": 3, "username": "bob", "email": "bob@example.com", "is_active": true, "permission_type": "view", "expires_at": null, "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "via_group": null, "without_own": null });
        let people = People::of(&json!({ "users": [bob] }), &json!({ "users": [] }), &json!({ "shares": [share(12, "ops", "edit", "pi"), share(13, "night", "view", "root")], "groups": [] }), "me", "me");
        let on = Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas", "can_share": true })), people, accounts: vec![(11, "pi".into())], state: None };
        let ops = |accounts: &[&str]| json!({ "permission_type": "edit", "accounts": accounts, "every_account": false, "expires_at": null, "group": "ops", "group_id": 12 });
        let night = json!({ "permission_type": "view", "accounts": ["root"], "every_account": false, "expires_at": null, "group": "night", "group_id": 13 });
        let will = Access { until: Some(noon.into()), ..Access::NOTHING };
        for (what, steps, want) in [
            ("both, for good", vec![(noon, ops(&["pi", "root"]))], vec!["After that, bob has what these groups give: group:ops (edit, pi), group:night (view, root).".to_string()]),
            (
                "both, and then one of them",
                vec![(noon, ops(&["pi", "root"])), (six, night)],
                vec!["After that, bob has what these groups give: group:ops (edit, pi), group:night (view, root).".into(), format!("From {} on, through group:night: view, root", when(six))],
            ),
            ("both, and then nothing", vec![(noon, ops(&["pi", "root"])), (six, Value::Null)], vec![format!("After that, bob has what these groups give: group:ops (edit, pi, until {0}), group:night (view, root, until {0}).", when(six))]),
            ("no more than one of them gives", vec![(noon, ops(&["pi"]))], vec!["After that, bob has what group:ops gives: edit, pi.".into()]),
        ] {
            let first = json!({ "from": null, "before": own, "after": own, "more": false });
            let steps: Vec<Value> = std::iter::once(first).chain(steps.iter().map(|(from, after)| json!({ "from": from, "before": own, "after": after, "more": true }))).collect();
            let bob = json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "username": "bob" }, "group": null, "named": true, "before": own, "after": own, "later": null, "until": null, "steps": steps });
            let all = giving(&on, "bob").now_and_then(&will, told(vec![bob], Vec::new()).as_ref());
            assert_eq!(all[2..], want, "{what}");
        }
    }

    /// 點名的人之後會怎樣，也是說過的話：兩次問之間變了，就不是同一份；改不改都一樣的那一段到什麼時候，問題裡寫了，所以也算。
    /// What becomes of the one named is part of what was said as well: when that has changed between two askings, it isn't the same; so is until when it stays that way where it would be so without the change too, which the question tells.
    #[test]
    fn what_becomes_of_the_one_named_is_part_of_it() {
        let _said = Speaking::now(Lang::En);
        let on = nas(false);
        let will = Access { until: Some("2126-12-25T10:40:00Z".into()), ..Access::NOTHING };
        let view = json!({ "permission_type": "view", "accounts": ["pi"] });
        let then = |level: &str, ends: &str| {
            let given = json!({ "permission_type": level, "accounts": ["pi"], "group": "ops", "group_id": 12 });
            let steps = [
                json!({ "from": null, "before": view, "after": view, "more": false }),
                json!({ "from": "2126-12-25T10:40:00Z", "before": view, "after": given, "more": true }),
                json!({ "from": "2126-12-25T12:00:00Z", "before": given, "after": given, "more": false }),
                json!({ "from": ends, "before": null, "after": null, "more": false }),
            ];
            let dave = json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "username": "dave" }, "group": null, "named": true, "before": view, "after": view, "later": null, "until": null, "steps": steps });
            giving(&on, "dave").statement(&will, &told(vec![dave], Vec::new()).unwrap())
        };
        let (eight, ten) = ("2126-12-25T20:00:00Z", "2126-12-25T22:00:00Z");
        for (what, other, same) in [("nothing changed", then("edit", eight), true), ("it gives more by now", then("admin", eight), false), ("it gives it for longer by now", then("edit", ten), false)] {
            assert_eq!(then("edit", eight).same(&other), same, "{what}");
        }
    }

    /// `rest` = 對方不再是「管理」會怎樣：grace 跟著失去，對方建的那把 token 失效。/ `rest` = what becomes of it when they are an ADMIN no longer: grace loses it along with them, and the token they made ends.
    fn ahead_of_carol() -> Ahead {
        let held = json!({ "permission_type": "view", "accounts": ["pi"], "group": "carol-team", "group_id": 3, "owner": "carol" });
        let grace = json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "username": "grace" }, "group": null, "named": false, "before": held, "after": null, "later": null, "until": null });
        let token = json!({ "id": 1, "name": "deploy bot", "made_by": "carol", "tunnel_id": 7, "keep": false });
        Ahead { rest: told(vec![grace], vec![token]), ..Ahead::default() }
    }

    fn told(changes: Vec<Value>, tokens: Vec<Value>) -> Option<Told> {
        Told::answered(json!({ "dry_run": true, "seen": "9f", "changes": changes, "tokens": tokens, "refused": null }), "me", Vec::new()).ok()
    }

    /// 還是「管理」而當到什麼時候改了：到那時候會跟著失去的人，現在就說——縮短、延長、改成一直都是，都算。沒改、降下來（馬上的那一份
    /// 已經說了）、本來是經由群組的、之後群組也讓對方當「管理」的，都不說。
    /// Still an ADMIN but until another moment: who loses it along with them by then is told now, whether the end comes sooner, comes later or is
    /// taken off. Not when it stays, when they come down (that is told as happening at once), for one who had it through a group, or when a group makes them one after that anyway.
    #[test]
    fn who_loses_it_along_with_an_admin_is_told() {
        let _said = Speaking::now(Lang::En);
        let mut on = nas(false);
        let ahead = ahead_of_carol();
        let admin = |until: Option<&str>| Access { permission: Permission::Admin, until: until.map(str::to_string), accounts: vec![("pi".into(), None)], raised: None };
        let day = Some("2126-12-31T00:00:00Z");
        let (lost, token) = ("grace: view, pi → no access (in group:carol-team, which carol made)", "Also: token deploy bot: stops working (carol made it)");
        let (ended, removed) = (format!("Also, once that has ended: {lost}"), format!("Also, once you remove it: {lost}"));
        // 自己那一份原本到什麼時候。/ Until when their own share was before.
        for (what, who, was, will, says) in [
            ("an end where there was none", "carol", None, admin(day), vec![ended.as_str()]),
            ("a later end", "carol", Some("2126-12-30T00:00:00Z"), admin(day), vec![&ended]),
            ("no end where there was one", "carol", day, admin(None), vec![&removed]),
            ("no end, as it was", "carol", None, admin(None), vec![]),
            ("coming down", "carol", None, Access { permission: Permission::View, ..admin(day) }, vec![&format!("Also: {lost}"), token]),
            ("through a group", "bob", None, admin(day), vec![]),
        ] {
            let mut giving = giving(&on, who);
            giving.had = giving.had.map(|had| Access { until: was.map(str::to_string), ..had });
            assert_eq!(ahead.also(&giving, &will, &[]), says, "{what}");
        }
        assert_eq!(ahead.also(&giving(&on, "carol"), &Access { permission: Permission::View, ..admin(None) }, &[1]).len(), 1, "a token that is kept is not listed");
        let gives = json!({ "permission_type": "admin", "accounts": [], "every_account": true, "expires_at": null, "group": "ops", "group_id": 12 });
        let shared = json!({ "users": [{ "id": 4, "username": "carol", "permission_type": "admin", "expires_at": null, "allowed_target_usernames": [], "via_group": null, "without_own": gives }] });
        on.people = People::of(&shared, &json!({ "users": [] }), &json!({}), "me", "me");
        assert!(ahead.also(&giving(&on, "carol"), &admin(day), &[]).is_empty(), "a group makes them an ADMIN after it");
    }

    /// Enter 答應的是整份話：現況、之後照群組的、還會牽動誰（馬上的和之後的）、留下哪些 token 都還是那樣，才算同一份。
    /// Enter agrees to the whole statement: it is the same only while how things are, what a group gives after it, who else changes (at once and later) and which tokens are kept all still are as it said.
    #[test]
    fn enter_agrees_to_what_the_page_said() {
        let _said = Speaking::now(Lang::En);
        let on = nas(false);
        let day = Some("2126-12-31T00:00:00Z".to_string());
        let held = json!({ "permission_type": "view", "accounts": ["pi"], "group": null });
        let entry = |before: &Value, after: &Value, later: Value| json!({ "person": { "username": "grace" }, "group": null, "named": false, "before": before, "after": after, "later": later, "until": null });
        let none = Value::Null;
        let (now, soon) = (entry(&held, &none, none.clone()), entry(&held, &held, json!({ "from": day, "before": held, "after": null })));
        let token = |keep: bool| json!({ "id": 1, "name": "deploy bot", "made_by": "carol", "tunnel_id": 7, "keep": keep });
        let nothing = || told(vec![], vec![]);
        // 自己的先結束，之後照群組的。/ Their own ends first, and then what the group gives counts.
        let will = Access { until: day.clone(), ..Access::NOTHING };
        let group = |level: &str| {
            let mut on = nas(false);
            let gives = json!({ "permission_type": level, "accounts": [], "every_account": level == "admin", "expires_at": null, "group": "ops", "group_id": 12 });
            let dave = json!({ "id": 5, "username": "dave", "permission_type": "view", "expires_at": "2127-01-31T00:00:00Z", "allowed_target_usernames": [{ "id": 11, "username": "pi" }], "via_group": null, "without_own": gives });
            on.people = People::of(&json!({ "users": [dave] }), &json!({ "users": [] }), &json!({}), "me", "me");
            on
        };
        let (as_it_was, by_now) = (group("admin"), group("view"));
        // (誰, 那一頁問到的, 勾了要留下的 token, 要做的時候伺服器說的, 那時候的名單, 那時候對方有的, 是不是同一份話)
        // (who, what the page was told, the tokens ticked, what the server says when it is to be done, the lists by then, what they have by then, whether it says the same)
        let cases = [
            ("as it was", "carol", nothing(), &[][..], nothing(), &on, None, true),
            ("another end", "carol", nothing(), &[], nothing(), &on, Some(has(&on, "carol").map(|a| Access { until: day.clone(), ..a })), false),
            ("taken back", "carol", nothing(), &[], nothing(), &on, Some(None), false),
            ("still nothing", "alice", nothing(), &[], nothing(), &on, None, true),
            ("given something by now", "alice", nothing(), &[], nothing(), &on, Some(has(&on, "carol")), false),
            // 自己的沒變，群組給的變了：那一頁說的「之後」不算數了。/ Their own is the same and what the group gives isn't: what the page said comes after it no longer counts.
            ("the group gives something else", "dave", nothing(), &[], nothing(), &by_now, None, false),
            ("the group gives the same", "dave", nothing(), &[], nothing(), &as_it_was, None, true),
            ("the same others", "carol", told(vec![now.clone()], vec![]), &[], told(vec![now.clone()], vec![]), &on, None, true),
            ("somebody else as well", "carol", nothing(), &[], told(vec![now], vec![]), &on, None, false),
            // 馬上沒有誰會變，之後才有。/ Nobody changes at once, but somebody does later.
            ("somebody else later on", "carol", nothing(), &[], told(vec![soon.clone()], vec![]), &on, None, false),
            ("the same one later on", "carol", told(vec![soon.clone()], vec![]), &[], told(vec![soon], vec![]), &on, None, true),
            // 頁面問的時候不知道要留下哪幾把，勾了的寫成留下。/ The page asks before it is known which to keep: the ones that were ticked count as kept.
            ("the token was ticked", "carol", told(vec![], vec![token(false)]), &[1], told(vec![], vec![token(true)]), &on, None, true),
            ("the token was ticked, and isn't kept", "carol", told(vec![], vec![token(false)]), &[1], told(vec![], vec![token(false)]), &on, None, false),
            ("a token by now", "carol", nothing(), &[], told(vec![], vec![token(false)]), &on, None, false),
        ];
        for (what, who, before, kept, after, on_now, had, same) in cases {
            let at = if who == "dave" { &as_it_was } else { &on };
            let page = Ahead { rest: before, ..Ahead::default() }.statement(&giving(at, who), &will, kept);
            let mut now = giving(on_now, who);
            now.had = had.unwrap_or(now.had);
            assert_eq!(page.same(&now.statement(&will, &after.unwrap())), same, "{what}");
        }
        // 還是「管理」、但說好了到什麼時候：跟著的人到那時候失去。頁面照「不當管理會怎樣」說的，跟要做的時候伺服器說的是同一件事。
        // Still an ADMIN, with an end by now: whoever goes along with them loses it then. What the page says by "what if they stopped being one" is the same as what the server says when it is to be done.
        let will = Access { permission: Permission::Admin, until: day.clone(), ..Access::NOTHING };
        let lost = |name: &str, later: bool| {
            let mut entry = entry(&held, if later { &held } else { &Value::Null }, if later { json!({ "from": day, "before": held, "after": null }) } else { Value::Null });
            entry["person"]["username"] = json!(name);
            told(vec![entry], vec![])
        };
        for (by_then, same) in [(lost("grace", true), true), (lost("heidi", true), false), (nothing(), false)] {
            let page = Ahead { rest: lost("grace", false), ..Ahead::default() }.statement(&giving(&on, "carol"), &will, &[]);
            assert_eq!(page.same(&giving(&on, "carol").statement(&will, &by_then.unwrap())), same);
        }
    }

    fn has(on: &Tunnel, who: &str) -> Option<Access> {
        on.people.find(who).unwrap().share.as_ref().and_then(Access::of)
    }

    /// 先問好的：選了「管理」看那一份，別的看另一份；每一種都不讓做，就不必出這一頁。
    /// What was asked ahead: with ADMIN chosen the one list counts, else the other; when nothing is allowed there is no page to show.
    #[test]
    fn what_was_asked_ahead_goes_by_the_permission() {
        let _said = Speaking::now(Lang::En);
        let asked = |name: Option<&str>, refused: bool| {
            let held = json!({ "permission_type": "view", "accounts": ["pi"], "group": null });
            let one = |name: &str| json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "username": name }, "group": null, "named": false, "before": null, "after": held, "later": null, "until": null });
            Told::answered(json!({ "dry_run": true, "seen": "9f", "changes": name.map(one).into_iter().collect::<Vec<_>>(), "tokens": [], "refused": refused.then(|| json!({ "code": "step_up_refused" })) }), "me", Vec::new()).ok()
        };
        let others = |ahead: &Ahead, level| change::texts(ahead.others(level, &[])).collect::<Vec<_>>();
        let ahead = Ahead { admin: asked(Some("dave"), true), rest: asked(None, false), ..Ahead::default() };
        assert_eq!(others(&ahead, Permission::Admin), ["dave: no access → view, pi"]);
        assert!(others(&ahead, Permission::Edit).is_empty() && ahead.refused().is_none());
        // 只問了其中一份的，回答就是那一份的。/ With only one of the two asked about, the answer is that one's.
        for (admin, rest) in [(true, true), (true, false), (false, true), (false, false)] {
            let answers = [(admin, "dave"), (rest, "erin")].into_iter().filter(|(asked, _)| *asked).filter_map(|(_, name)| asked(Some(name), false)).collect();
            let ahead = Ahead::told(admin, rest, answers);
            let says = |asked: bool, name: &str| if asked { vec![format!("{name}: no access → view, pi")] } else { vec![] };
            assert_eq!((others(&ahead, Permission::Admin), others(&ahead, Permission::View)), (says(admin, "dave"), says(rest, "erin")));
        }
        for (what, admin, rest, refused) in [("both", asked(None, true), asked(None, true), true), ("the only one", None, asked(None, true), true), ("one of two", asked(None, true), asked(None, false), false), ("none asked", None, None, false)] {
            assert_eq!(Ahead { admin, rest, ..Ahead::default() }.refused().is_some(), refused, "{what}");
        }
    }
}
