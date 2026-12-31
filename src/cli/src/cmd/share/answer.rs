//! `telepy share approve`、`telepy share decline`：回答別人的申請。核准會改變對方能做的事，所以先說清楚：能做什麼、多久、之後回到
//! 哪裡、還會牽動誰、為什麼要；再問一次（設定頁上按 Enter 就是答應）。婉拒誰的存取都不會變：不問，做完說婉拒了什麼。
//! `telepy share approve` and `telepy share decline`: answering what somebody asks for. Approving changes what they can do,
//! so that is told first: what it is, for how long, what it goes back to, who else changes, and why they ask; then it is asked
//! about once (the page's Enter is that yes). Declining changes nobody's access: nothing is asked, and it says what was declined.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::access::{self, Access};
use super::change::{self, Change, Did, Hands, Live, Made, Making, Next, Question, Request, Stale, Statement, Told};
use super::menu::{self, Tunnel};
use super::moments::Stay;
use super::requests::{self, Inbox, Waiting, Why};
use super::who::{Kind, Who};
use super::*;
use crate::cli_def::request_number;
use crate::pick::{self, Cell, List, Read, Row, Words};
use crate::settings::{Choice, Page, Setting};

const APPROVE: [&str; 2] = ["share", "approve"];
const DECLINE: [&str; 2] = ["share", "decline"];

/// 核准時可以改成多久，跟網頁一樣（秒）。/ How long it can be made instead when approving, the web's choices (seconds).
const LENGTHS: [i64; 6] = [3600, 4 * 3600, 8 * 3600, 86_400, 3 * 86_400, 7 * 86_400];

pub(super) fn approve(api: Api, a: ShareApprove) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    number_said(&how, a.request, &APPROVE)?;
    let (api, me, d) = ready_to_give(api, how.someone)?;
    let hands = Live { api: &api, how: &how };
    let to = To { api: &api, me: &me, hands: &hands };
    let inbox = requests::waiting(&api, &d.tunnels)?;
    if a.request.is_none() {
        inbox.say_unread(&api);
    }
    loop {
        let w = match a.request {
            Some(id) => to.found(&inbox, id)?,
            None => pick_one(&inbox, &APPROVE, ts!("approve which request?"), &api.server, |w| w.no_approval(&me.name))?,
        };
        if a.request.is_none() && a.for_.is_some() {
            choose::say_line(&d.tunnels, &APPROVE, None, &[number(w)]);
        }
        let mut at = to.read(d.tunnels.clone(), w.tunnel, w.id())?;
        let mut approving = Approving { to: &to, how: &how, picked: a.request.is_none(), secs: a.for_, making: Making::of(&hands, &me.name) };
        if let Some(code) = change::rounds(&mut at, |at| to.again(at), |at| approving.round(at))? {
            return Ok(code);
        }
    }
}

pub(super) fn decline(api: Api, a: ShareDecline) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    number_said(&how, a.request, &DECLINE)?;
    let (api, me, d) = ready(api, how.someone)?;
    let id = match a.request {
        Some(id) => id,
        None => {
            let inbox = requests::waiting(&api, &d.tunnels)?;
            inbox.say_unread(&api);
            let w = pick_one(&inbox, &DECLINE, ts!("decline which request?"), &api.server, |w| w.mine(&me.name))?;
            choose::say_line(&d.tunnels, &DECLINE, None, &[number(w)]);
            w.id()
        }
    };
    let entry = ui::wait(&tr!("Declining request {id}"), || api.json(Method::POST, &format!("/api/reverse/access-requests/{id}/deny"), None)).map_err(|e| undecided(e, id, &me.name))?;
    let nowhere = Value::Null;
    let w = Waiting { tunnel: d.tunnels.iter().find(|t| t.at("id") == entry.at("tunnel_id")).unwrap_or(&nowhere), entry };
    if a.json {
        return print_json(&w.json()).map(|_| 0);
    }
    // 停用、刪除的帳號看不到，也不能再申請。/ A disabled or deleted account sees nothing and can't ask again.
    let again = (w.entry.at("requester").at("is_active") == true).then(|| ts!("They see the answer in the web app, and can ask again.").to_string());
    change::done(std::iter::once(tr!("Declined: {}", w.asks())).chain(again).collect());
    Ok(0)
}

/// 在終端機上用 token 跑而沒寫編號：不問，說要寫。/ On a terminal where a token is used and no number is written: it isn't asked for but has to be written.
fn number_said(how: &How, said: Option<i64>, path: &[&str]) -> Result<()> {
    if how.someone || said.is_some() {
        return Ok(());
    }
    let (telepy, command) = (choose::telepy(), path.join(" "));
    Err(Unsaid(format!("{}\n{}\n{}", tr!("Say which request: {telepy} {command} <number>"), what_waits(), ts!("With --token or TELEPY_TOKEN nothing is asked."))).into())
}

fn what_waits() -> String {
    tr!("What waits for you: {} share requests", choose::telepy())
}

/// 印出來的指令裡，這個申請怎麼寫。/ How a printed command names this request.
fn number(w: &Waiting) -> choose::Said<'static> {
    choose::Said::Word(w.id().to_string())
}

/// 從還在等的裡面選一個。`not` = 這一個為什麼不行：那幾列是暗的、寫著原因、排在最後。
/// Pick one of those that wait. `not` = why one won't do: those rows are dim, say why, and come last.
fn pick_one<'a>(inbox: &'a Inbox<'a>, path: &[&str], which: &str, server: &str, not: impl Fn(&Waiting) -> Option<Why>) -> Result<&'a Waiting<'a>> {
    let mut all: Vec<(&Waiting, Option<Why>)> = inbox.all.iter().map(|w| (w, not(w))).collect();
    all.sort_by_key(|(_, why)| why.is_some());
    if all.is_empty() {
        bail!(ts!("No access requests wait for you."));
    }
    if all.iter().all(|(_, why)| why.is_some()) {
        return Err(none_here(&all, path, server));
    }
    let at = pick::pick_from(menu_of(&all, path, which, now()))?;
    all.get(at).map(|(w, _)| *w).ok_or_else(|| pick::Cancelled.into())
}

/// 選單。指令收的是編號：打的是編號就是那一個；已經有人回答了的不在這裡，不拿編號裡剛好有它的。
/// The menu. A command takes a number: typed here it is that very request, and one that somebody has answered by now isn't here, so none whose number merely holds it is taken.
fn menu_of(all: &[(&Waiting, Option<Why>)], path: &[&str], which: &str, now: i64) -> List {
    let rows = all.iter().map(|(w, why)| row(w, *why, now)).collect();
    let words = Words { title: format!("telepy {} › {which}", path.join(" ")), hint: ts!("type a name or a number"), enter: ts!("choose"), noun: noun::REQUEST, none_enabled: ts!("None of those that match can be picked") };
    let ids: Vec<i64> = all.iter().map(|(w, _)| w.id()).collect();
    let reads = move |typed: &str| request_number(typed).map_or(Read::Unknown, |id| Read::at(ids.iter().position(|one| *one == id)));
    List::new(words, rows).columns(&["#", ts!("WHO"), ts!("TUNNEL"), ts!("WANTS"), ts!("FOR"), ts!("ASKED"), ts!("WHY")]).read_as(reads)
}

/// 每一個都不行：各是什麼、為什麼；只有網頁能核准的附上那一頁，結束碼跟打編號時一樣（4）。
/// None of them will do: what each one is, and why; one that only the web app can approve comes with its page, and the exit code is what its number would give (4).
fn none_here(all: &[(&Waiting, Option<Why>)], path: &[&str], server: &str) -> anyhow::Error {
    let heading = if path == APPROVE { ts!("None of the requests that wait can be approved here:") } else { ts!("None of the requests that wait can be answered here:") };
    let number = all.iter().map(|(w, _)| w.id().to_string().len()).max().unwrap_or(0);
    let one = |(w, why): &(&Waiting, Option<Why>)| {
        let page = (*why == Some(Why::Web)).then(|| menu::page_of(server, w.tunnel));
        let below = why.map(|why| why.whole(w)).into_iter().chain(page).map(|line| format!("{}{line}", " ".repeat(number.saturating_add(4))));
        std::iter::once(format!("  {:>number$}  {}", w.id(), w.asks())).chain(below).collect::<Vec<_>>()
    };
    let message = std::iter::once(heading.to_string()).chain(all.iter().flat_map(one)).collect::<Vec<_>>().join("\n");
    if all.iter().any(|(_, why)| *why == Some(Why::Web)) { api::Explained { status: 403, message }.into() } else { anyhow!(message) }
}

/// 一列：編號、誰、哪一條通道、要什麼、多久、多久以前、為什麼要（或為什麼不行）。編號（`12`、`#12`）或名字（有沒有後面的「（停用）」都算）整個打出來就是那一個；通道只幫忙找。
/// A row: its number, who, which tunnel, what, for how long, how long ago, and why they ask (or why it won't do). The number (`12` or `#12`) or the name (with or without the "(disabled)" behind it) typed in full is that request; the tunnel only helps to find it.
fn row(w: &Waiting, why: Option<Why>, now: i64) -> Row {
    let cell = |text: String, style| Cell { text, style, right: false };
    let ago = table::ago(w.entry.at("created_at").as_str(), now);
    let cells = vec![cell(w.who(), color::PLAIN), cell(name_of(w.tunnel).to_string(), color::PLAIN), cell(w.wants(), color::PLAIN), cell(until::spelled(w.secs()), color::PLAIN), cell(ago, color::DIM), cell(why.map_or_else(|| w.why(), |why| why.brief().to_string()), color::DIM)];
    // 停用的，格子裡多寫了「（停用）」：只打名字也是對方。/ A disabled account has "(disabled)" behind it in its cell: the bare name is them too.
    let name = s(w.entry.at("requester"), "username").to_string();
    Row { name: w.id().to_string(), cells, also: vec![format!("#{}", w.id()), name, w.who()], words: vec![name_of(w.tunnel).to_string()], enabled: why.is_none(), ..Row::default() }
}

/// 核准之後對方會怎樣。/ What approving comes to for whoever asked.
struct Outcome {
    /// 能做什麼；None = 什麼都沒有變。/ What they can do; None = nothing changes for them.
    can: Option<Access>,
    /// 整份分享先到期，這些跟著它一起結束。/ The whole share ends first, and this with it.
    ends_first: bool,
    /// 那之後照群組的：還有什麼，一段一句。/ What groups still give after that, a sentence for each stretch.
    after: Vec<String>,
    /// 提高的權限之後回到哪裡，再之後又變成什麼。/ Where a raised permission goes back to, and what becomes of that later.
    back: Vec<String>,
}

/// 在哪裡說的，也就是「多久」從什麼時候算起。/ Where it is said, and so what the length counts from.
#[derive(Clone, Copy)]
enum At<'t> {
    /// 設定頁：從按下 Enter 算起。/ The page: from its Enter.
    Page,
    /// 問題：現在答應的話。/ The question: if it is agreed to now.
    Question,
    /// 做完了：伺服器說的結束時刻。/ It is done: the end as the server says it.
    Done(Option<&'t str>),
}

/// 一個申請，和對方在那條通道上現在的樣子。/ A request, and how things are for the requester on that tunnel now.
struct Approval<'a> {
    w: &'a Waiting<'a>,
    /// 那條通道的名單。/ The lists of that tunnel.
    lists: &'a Tunnel,
    /// 名單上的對方；沒有就是 None。/ The requester as the lists have them; None when they don't.
    who: Option<&'a Who>,
    now: i64,
}

impl<'a> Approval<'a> {
    fn of(w: &'a Waiting<'a>, on: &'a Tunnel, now: i64) -> Approval<'a> {
        let who = on.people.all().iter().find(|who| who.kind == Kind::Person && who.id == w.requester());
        Approval { w, lists: on, who, now }
    }

    /// 附上 email 的叫法。/ How they are called, with the email.
    fn called(&self) -> String {
        self.who.map_or_else(|| self.w.who(), Who::called)
    }

    fn on(&self) -> &'a str {
        name_of(self.w.tunnel)
    }

    /// 現在有什麼：自己的，或經由群組的。/ What they have now: their own, or what comes through a group.
    fn had(&self) -> Option<Access> {
        self.who?.share.as_ref().and_then(Access::of)
    }

    fn change<'t>(&self, told: &'t Told) -> Option<&'t Value> {
        told.change(s(self.w.entry.at("requester"), "username"))
    }

    /// 核准的那一段時間裡對方能做什麼：申請權限的，是全部（沒有一起申請的帳號照自己的期限）；只申請帳號的，是因此能用（或能用得更久）的
    /// 那幾個，一直都能用的不算。
    /// What they can do while it lasts: all of it when a permission was asked for (an account that wasn't asked for along with it keeps its own end);
    /// when it was only about accounts, those they can use because of it (or for longer), and not the ones that are theirs anyway.
    fn can(&self, change: &Value) -> Option<Access> {
        let (had, until) = (self.had().map(|had| had.accounts).unwrap_or_default(), change.at("until").as_str().map(str::to_string));
        if self.w.level().is_some() {
            let (after, asked) = (Access::of(change.at("after"))?, self.w.here());
            // 「會怎樣」的清單只有帳號的名字，期限在名單上。/ The list of what it would do has only the accounts' names; their ends are in the tunnel's lists.
            let own = |name: &String| had.iter().find(|(has, ends)| has == name && !asked.contains(name) && access::later(&until, ends)).and_then(|(_, ends)| ends.clone());
            let accounts = after.accounts.iter().map(|(name, _)| (name.clone(), own(name))).collect();
            return Some(Access { accounts, ..after });
        }
        let more = |name: &String| had.iter().find(|(has, _)| has == name).is_none_or(|(_, ends)| access::later(&until, ends));
        let accounts: Vec<(String, Option<String>)> = self.w.here().into_iter().filter(more).map(|name| (name, None)).collect();
        (!accounts.is_empty()).then_some(Access { accounts, ..Access::NOTHING })
    }

    /// 到那時候，提高的權限回到哪裡：伺服器說的從那一刻起有的，一份說不完的一段一句；它沒有列出每一刻的話，照現在有的推，那之後到什麼時候就不說了。
    /// Where the raised permission goes back to by then: what the server says there is from that moment on, with a sentence of its own for every stretch that isn't more of the same; where it doesn't list the moments, worked out from what there is now, and until when that lasts isn't told.
    fn back(&self, change: &Value, until: &str) -> Vec<String> {
        let goes_back = |back: &Access| tr!("Then it goes back to: {}.", back.in_full());
        if let Some(all) = moments::held_after(change, Some(until)) {
            let Some((back, later)) = moments::as_one(&all) else { return Vec::new() };
            return std::iter::once(goes_back(&back)).chain(self.later_on(later)).collect();
        }
        let Some(had) = self.had() else { return Vec::new() };
        let after = had.raised.as_ref().map_or(had.permission, |(_, after)| *after);
        let raised = Access { raised: Some((until.to_string(), after)), ..had };
        raised.goes_back().map(|(_, back)| goes_back(&Access { until: None, ..back })).into_iter().collect()
    }

    /// 再之後的每一段，各寫一句。/ Every stretch after that, a sentence each.
    fn later_on<'s>(&'s self, all: &'s [Stay]) -> impl Iterator<Item = String> + 's {
        all.iter().filter_map(|stay| stay.told(&self.lists.people))
    }

    fn outcome(&self, told: &Told) -> Outcome {
        let change = self.change(told);
        let can = change.and_then(|change| self.can(change));
        let end = change.and_then(|change| end(change, None)).filter(|_| can.is_some());
        let back = change.zip(end).filter(|(_, (_, first))| !first && self.w.level().is_some()).map(|(change, (at, _))| self.back(change, at)).unwrap_or_default();
        let ends = end.filter(|(_, first)| *first).map(|(at, _)| Access { until: Some(at.to_string()), ..Access::NOTHING });
        let after = change.zip(ends.as_ref()).map(|(change, ends)| self.after_that(change, ends)).unwrap_or_default();
        Outcome { can, ends_first: ends.is_some(), after, back }
    }

    /// 自己的那一份到期之後，群組還給什麼、到什麼時候：伺服器說的每一段，好幾個群組一起給的也算好了。不能拿今天還給的來推：那個群組到時候可能也停了。`ends` = 自己的這一份。
    /// What groups still give once their own share has ended, and until when: every stretch as the server tells it, with what several give together in one. What gives today doesn't tell: that group may have stopped by then as well. `ends` = what is their own.
    fn after_that(&self, change: &Value, ends: &Access) -> Vec<String> {
        let all = moments::held_after(change, ends.until.as_deref());
        let later: Vec<String> = all.as_deref().and_then(<[Stay]>::split_first).into_iter().flat_map(|(_, rest)| self.later_on(rest)).collect();
        self.right_after(ends, all.as_deref()).into_iter().chain(later).collect()
    }

    /// 其中的第一段。/ The first of them.
    fn right_after(&self, ends: &Access, all: Option<&[Stay]>) -> Option<String> {
        let who = self.who?;
        let (then, gives, gap) = match all {
            Some(all) => {
                let then = all.first()?;
                (then.held, then.gives()?, then.from)
            }
            // 沒有列出每一刻的伺服器：名單上那一列的下一段。只經由群組的人，那是先到期的那個群組結束之後還剩什麼：跟最後一個一起到期的，不是「在那之後」。
            // A server that doesn't list the moments: the next stretch of their row in the lists. For one who comes in only through groups that is what is left once the first of them has ended: what ends with the last is not "after that".
            None => {
                let then = who.share.as_ref()?.at("after_end");
                let gives = Access::of(then).filter(|gives| access::later(&gives.until, &ends.until))?;
                (then, gives, ends.gap(then.at("from").as_str()))
            }
        };
        Some(page::then_through(&who.name, &self.lists.people.giver(then), &gives, gap))
    }

    /// 第一句：對方能做什麼、多久。頁面的標題已經有 email，在那裡只寫名字。
    /// The first sentence: what they can do, and for how long. The page has the email in its title, so there it is the name alone.
    fn first(&self, told: &Told, secs: i64, at: At) -> String {
        let who = match at {
            At::Page => self.who.map_or_else(|| self.w.who(), Who::text),
            _ => self.called(),
        };
        let Some(can) = self.outcome(told).can else {
            return match at {
                At::Done(_) => tr!("Approved, but nothing changes for {who}: they have what they asked for already, or it is no longer there."),
                _ => tr!("Nothing changes for {who}: they have what they asked for already, or it is no longer there."),
            };
        };
        let what = access::sentence(&who, self.on(), &can);
        let granted = if let At::Done(ends) = at { ends } else { None };
        match (self.change(told).and_then(|change| end(change, granted)), at) {
            (Some((_, false)), At::Page) => tr!("{what}, for {} from when you press Enter", until::spelled(secs)),
            (Some((iso, false)), At::Question) => tr!("{what}, for {}: it ends by itself at {}", until::spelled(secs), access::short_moment(iso, access::MINUTES)),
            (Some((iso, _)), _) => tr!("{what}, until {}", ui::moment(iso, self.now)),
            (None, _) => what,
        }
    }

    /// 對方的其他事：為什麼比說的短、之後回到哪裡、帳號停用中。/ What else there is to know about them: why it is shorter than what was said, where it goes back to, an account that is disabled.
    fn terms(&self, told: &Told, secs: i64) -> impl Iterator<Item = String> {
        let outcome = self.outcome(told);
        let shorter = outcome.ends_first.then(|| match outcome.after.is_empty() {
            false => tr!("That is when their own share of {} ends, which is sooner than {}.", self.on(), until::spelled(secs)),
            true => tr!("That is when all of their access to {} ends, which is sooner than {}.", self.on(), until::spelled(secs)),
        });
        let off = (self.w.entry.at("requester").at("is_active") == false).then(|| ts!("Their account is disabled: none of this counts until an admin enables it again.").to_string());
        shorter.into_iter().chain(outcome.after).chain(outcome.back).chain(off)
    }

    /// 第一句之後的：對方的其他事、還會牽動誰。/ What follows the first sentence: the rest about them, and who else changes.
    fn besides(&self, told: &Told, secs: i64, at: At) -> Vec<String> {
        // 設定頁上不寫別人到什麼時候：從按下 Enter 才算起。/ The page doesn't say until when others have it: that counts from its Enter.
        let also = match at {
            At::Page => told.at_once().into_iter().chain(told.later_on()).collect(),
            _ => told.others(None),
        };
        self.terms(told, secs).chain(change::texts(also).map(|line| tr!("Also: {line}"))).collect()
    }

    /// 設定頁和問題裡寫的整份；為什麼寫在最後（別人寫的，可能很長）。/ All that the page and the question say; the reason comes last (somebody else's words, and maybe many).
    fn says(&self, told: &Told, secs: i64, at: At) -> Vec<String> {
        let why = self.w.reason().map_or_else(|| ts!("They gave no reason.").to_string(), |said| tr!("Why they ask: {said}"));
        std::iter::once(self.first(told, secs, at)).chain(self.besides(told, secs, at)).chain([why]).collect()
    }

    /// 說的全部，用來比是不是還是那樣。從現在算起的那個時刻不算在內：它每一秒都不同，而多久已經說了。
    /// All that is said, for telling whether it still is so. A moment that counts from now is left out: it is another one every second, and for how long is said.
    fn statement(&self, told: &Told, secs: i64) -> Statement {
        let about = std::iter::once(self.first(told, secs, At::Page)).chain(self.terms(told, secs)).collect();
        Statement { about, others: told.at_once().into_iter().chain(told.once_ended()).collect(), exactly: None, kept: told.kept() }
    }

    /// 要不要核准：先說清楚會怎樣；`stale` = 說過、而為什麼不算數了。/ Whether to approve it, with all it comes to said first; `stale` = it was said, and why that no longer counts.
    fn question(&self, told: &Told, secs: i64, stale: Option<Stale>) -> Question {
        let heading = stale.map(|why| why.heading().to_string());
        Question { lines: heading.into_iter().chain(self.says(told, secs, At::Question)).collect(), ask: ts!("Approve it?").to_string(), flag: "--yes" }
    }

    /// 做完了說的；問題裡剛說過的不再說。/ What is said once it is done; not again what the question just told.
    fn done(&self, did: &Did, secs: i64) -> Vec<String> {
        let at = At::Done(did.answer.at("ends_at").as_str());
        let besides = if did.asked { Vec::new() } else { self.besides(&did.told, secs, at) };
        std::iter::once(self.first(&did.told, secs, at)).chain(besides).collect()
    }
}

/// 什麼時候結束，和是不是整份分享先結束（那就是跟著它一起）。/ When it ends, and whether that is the end of the whole share, coming first.
fn end<'t>(change: &'t Value, granted: Option<&'t str>) -> Option<(&'t str, bool)> {
    let until = granted.or(change.at("until").as_str())?;
    let share = change.at("after").at("expires_at").as_str().filter(|share| table::parse_iso(share) <= table::parse_iso(until));
    Some(share.map_or((until, false), |share| (share, true)))
}

/// 核准一個申請，給這麼久。/ Approve a request, for this long.
fn request(id: i64, secs: i64) -> Request {
    Request { method: Method::POST, path: format!("/api/reverse/access-requests/{id}/approve"), body: Some(json!({ "duration_secs": secs })) }
}

/// 讀回來的那條指令說要給多久；沒說就是照申請的。/ How long the command that was read back gives it; as asked when it doesn't say.
fn length_in(cmd: &Cmd, asked: i64) -> i64 {
    match cmd {
        Cmd::Share(ShareArgs { action: Some(ShareAction::Approve(a)), .. }) => a.for_.unwrap_or(asked),
        _ => asked,
    }
}

/// 要給多久：申請的那個在前，再來是網頁上也有的那幾個。/ How long: what they asked for first, then the lengths the web has too.
fn lengths(asked: i64) -> Vec<i64> {
    std::iter::once(asked).chain(LENGTHS.into_iter().filter(|secs| *secs != asked)).collect()
}

fn how_long(all: &[i64]) -> Setting {
    let one = |(i, secs): (usize, &i64)| match i {
        0 => Choice { text: until::spelled(*secs), note: ts!("What they asked for.").to_string(), ..Choice::default() },
        _ => Choice { text: until::spelled(*secs), words: vec!["--for".into(), until::for_flag(*secs)], ..Choice::default() },
    };
    Setting::new(ts!("How long"), all.iter().enumerate().map(one).collect()).typed("--for <length>")
}

/// 一個還在等的申請，和它那條通道的名單。/ A request that waits, and the lists of its tunnel.
struct Reading {
    tunnels: Vec<Value>,
    on: Tunnel,
    entry: Value,
}

impl Reading {
    fn waiting(&self) -> Waiting<'_> {
        Waiting { tunnel: &self.on.device.tunnel, entry: self.entry.clone() }
    }

    /// 看這條通道現在分享給誰的指令。/ The command that shows with whom this tunnel is shared now.
    fn see(&self) -> String {
        format!("{} share ls {}", choose::telepy(), in_a_command(&self.tunnels, &self.on.device, None))
    }
}

/// 問哪一台伺服器，和我是誰。/ Which server is asked, and who I am.
struct To<'a> {
    api: &'a Api,
    me: &'a Me,
    hands: &'a dyn Hands,
}

impl To<'_> {
    /// 還在等的那一個；不在的話，伺服器說得出為什麼。/ The one that waits; when it isn't among them, the server can say why.
    fn found<'w>(&self, inbox: &'w Inbox<'w>, id: i64) -> Result<&'w Waiting<'w>> {
        if let Some(w) = inbox.all.iter().find(|w| w.id() == id) {
            return Ok(w);
        }
        // 只是問，不會核准它。/ This only asks and approves nothing.
        match self.hands.look(&tr!("Looking for request {id}"), &[request(id, 3600)]).pop() {
            Some(Err(e)) => Err(unanswered(e, id, &self.me.name)),
            _ => bail!(ts!("Telepy didn't answer; try again in a moment.")),
        }
    }

    /// 讀那條通道的名單，再讀這個申請：記號是跟著名單來的，之後讀的要是變了，伺服器說的就對不上它。
    /// The tunnel's lists, and then the request: the mark comes with the lists, so whatever changes before the rest is read no longer matches what the server says.
    fn read(&self, tunnels: Vec<Value>, t: &Value, id: i64) -> Result<Reading> {
        let on = menu::open(self.api, t, self.me)?;
        let inbox = requests::waiting(self.api, [t])?;
        let entry = self.found(&inbox, id)?.entry.clone();
        Ok(Reading { tunnels, on, entry })
    }

    fn again(&self, at: &Reading) -> Result<Reading> {
        let tunnels = dashboard(self.api)?.tunnels;
        let t = menu::still_mine(&tunnels, &at.on)?.clone();
        self.read(tunnels, &t, at.waiting().id())
    }
}

/// 一次核准做到哪裡了；名單重讀幾次都是同一個。/ How far approving one has got: one and the same however often the lists are read.
struct Approving<'a> {
    to: &'a To<'a>,
    how: &'a How,
    /// 從清單選的：沒說多久就出設定頁。/ Picked from the list: the page comes up unless it was said for how long.
    picked: bool,
    /// 給多久：指令上說的，或設定頁上選的；None = 還沒說，照申請的。/ For how long: as the command says, or as chosen on the page; None = not said, so what was asked for.
    secs: Option<i64>,
    making: Making<'a>,
}

impl Approving<'_> {
    fn round(&mut self, at: &Reading) -> Result<Next<i32>> {
        if self.picked && self.secs.is_none() {
            match self.page(at)? {
                Next::Done(()) => {}
                Next::Back => return Ok(Next::Back),
                Next::Again => return Ok(Next::Again),
            }
        }
        self.give(at)
    }

    /// 設定頁：給多久；上面寫著會怎樣，按 Enter 就是答應。/ The page: how long. It says what comes of it, and its Enter agrees to that.
    fn page(&mut self, at: &Reading) -> Result<Next<()>> {
        let (w, on) = (at.waiting(), &at.on);
        let all = lengths(w.secs());
        let some: Vec<Request> = all.iter().map(|secs| request(w.id(), *secs)).collect();
        let told = self.making.look(on, ts!("Asking Telepy what it would change"), &some).map_err(|e| unanswered(e, w.id(), &self.to.me.name))?;
        let Some(told) = told else { return Ok(self.making.again()) };
        if let Some(no) = told.iter().find_map(Told::refused) {
            return Err(change::refusal(self.to.api, on, no));
        }
        let line = |more: &[String]| {
            let words: Vec<choose::Said> = std::iter::once(number(&w)).chain(more.iter().cloned().map(choose::Said::Word)).collect();
            choose::line(&at.tunnels, &APPROVE, None, &words)
        };
        let told_for = |secs: i64| told.get(all.iter().position(|one| *one == secs)?);
        let this = Approval::of(&w, on, now());
        let result = |more: &[String]| {
            let secs = line(more).parse().ok().map(|cmd| length_in(&cmd, w.secs()));
            secs.and_then(|secs| Some(this.says(told_for(secs)?, secs, At::Page))).unwrap_or_default()
        };
        let cut = AtomicBool::new(false);
        let command = format!("telepy {}", APPROVE.join(" "));
        let title = format!("{command} › {} › {}", on.name(), this.called());
        let page = Page::new(title, command, vec![how_long(&all)], |more| line(more).shown.ok()).enter(ts!("approve")).result(result).cut(&cut);
        let Some(cmd) = ready::on_page(line, Some(page))? else { return Ok(Next::Back) };
        let secs = length_in(&cmd, w.secs());
        if let Some(told) = told_for(secs) {
            self.making.shown(this.statement(told, secs), !cut.load(Relaxed));
        }
        self.secs = Some(secs);
        Ok(Next::Done(()))
    }

    /// 核准，給說好的那麼久。/ Approve it, for as long as was said.
    fn give(&mut self, at: &Reading) -> Result<Next<i32>> {
        let (w, on) = (at.waiting(), &at.on);
        let secs = self.secs.unwrap_or_else(|| w.secs());
        let (this, yes) = (Approval::of(&w, on, now()), self.how.yes);
        let change = Change { on: on.into(), request: &request(w.id(), secs), doing: &tr!("Approving request {}", w.id()), see: &at.see() };
        let made = self.making.make(&change, |told| this.statement(told, secs), |told, stale| (!yes).then(|| this.question(told, secs, stale)));
        let Some(made) = made.map_err(|e| unanswered(e, w.id(), &self.to.me.name))? else { return Ok(self.making.again()) };
        let code = match made {
            Made::Done(did) if self.how.json => {
                let mut out = did.told.json(true);
                let answered = Waiting { tunnel: w.tunnel, entry: did.answer }.json();
                out.as_object_mut().into_iter().for_each(|o| drop(o.insert("request".into(), answered.clone())));
                print_json(&out).map(|_| 0)
            }
            made => made.said(self.to.api, on, self.how.json, |did| change::done(this.done(did, secs))),
        }?;
        Ok(Next::Done(code))
    }
}

/// 伺服器為什麼不讓回答它，和怎麼辦；別的錯誤照原樣。/ Why the server doesn't take the answer, and what to do; any other error as it is.
fn unanswered(e: anyhow::Error, id: i64, me: &str) -> anyhow::Error {
    let Some(no) = e.downcast_ref::<api::HttpError>() else { return e };
    let message = match (no.status, s(&no.body, "code")) {
        (_, "already_decided") => decided(no.body.at("request"), id, me, now()),
        (_, "share_gone") => tr!("The tunnel is no longer shared with whoever asked, so there is nothing to approve.\nTo take the request off the list: {} share decline {id}", choose::telepy()),
        (_, "own_request") => tr!("Request {id} is your own: somebody else has to answer it."),
        (_, "not_manager") => tr!("Request {id} isn't yours to answer: only the tunnel's owner, or an ADMIN on it, decides."),
        // 界線是伺服器的；這句話說的是它收的範圍。/ The limits are the server's; this says what it takes.
        (_, "bad_duration") => return Unsaid(ts!("An approval lasts from 15 minutes to 7 days: --for 15m up to --for 7d.").to_string()).into(),
        (404, _) => format!("{}\n{}", tr!("There is no request {id} for you to answer."), what_waits()),
        _ => return e,
    };
    api::Explained { status: no.status, message }.into()
}

/// 同上，婉拒送出去之後的：沒有好好回答的，可能已經做了。/ The same once a decline was sent: without a proper answer it may have been done.
fn undecided(e: anyhow::Error, id: i64, me: &str) -> anyhow::Error {
    unanswered(change::unsure(e, &[&choose::telepy(), "share", "requests"].join(" ")), id, me)
}

/// 已經有人決定了：誰、怎麼決定的、多久以前。`r` = 它現在的樣子；還不會說的伺服器給的是 null。
/// Somebody answered it already: who, how, and how long ago. `r` = how it is now; null from a server that doesn't say yet.
fn decided(r: &Value, id: i64, me: &str, now: i64) -> String {
    let by = r.at("decided_by").as_str();
    let when = ui::since(s(r, "decided_at"), now);
    match (s(r, "status"), by) {
        ("approved", Some(by)) if by == me => tr!("You approved request {id} already ({when})."),
        ("approved", Some(by)) => tr!("{by} approved request {id} already ({when})."),
        ("denied", Some(by)) if by == me => tr!("You declined request {id} already ({when})."),
        ("denied", Some(by)) => tr!("{by} declined request {id} already ({when})."),
        ("cancelled", Some(by)) => tr!("{by} withdrew request {id} ({when})."),
        ("cancelled", None) => tr!("Request {id} is closed: the tunnel is no longer shared with whoever asked."),
        _ => tr!("Request {id} has been answered already."),
    }
}

#[cfg(test)]
mod tests {
    use super::super::requests::tests::{bob, entry};
    use super::super::who::People;
    use super::*;
    use crate::cli_def::Permission;
    use crate::lang::{Lang, Speaking};

    const NOW: i64 = 1_798_000_000;
    /// 核准的到這時候；整份分享可能先到期。都在很久以後：今天的時刻只寫幾點，寫法會跟著日子變。
    /// What is approved ends then, and the whole share maybe sooner. Both far off: a moment of today is written as the time alone, so what is written would change with the day.
    const THEN: &str = "2126-12-26T10:40:00Z";
    const SOONER: &str = "2126-12-26T09:00:00Z";
    const FIRST: &str = "2126-12-26T08:00:00Z";
    const NEXT: &str = "2126-12-27T10:40:00Z";
    const LATER: &str = "2126-12-28T10:40:00Z";
    /// 真的核准時算的，比預告的晚了一分鐘。/ As it was reckoned when it was really approved, a minute after the preview.
    const GIVEN: &str = "2126-12-26T10:41:00Z";

    fn tunnel(asks_first: bool) -> Value {
        json!({ "id": 7, "host_friendly_name": "nas", "can_share": true, "require_step_up": asks_first })
    }

    /// nas 的名單：bob 可以看，一直能用 `pi`；`more` = 他的分享不一樣的地方。/ The lists of nas: bob can see it and use `pi` for good; `more` = where his share is different.
    fn nas(more: Value) -> Tunnel {
        let mut share = json!({ "id": 3, "username": "bob", "email": "bob@example.com", "is_active": true, "permission_type": "view", "expires_at": null, "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }], "via_group": null });
        share.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let people = People::of(&json!({ "users": [share] }), &json!({ "users": [] }), &json!({ "shares": [], "groups": [] }), "me", "me");
        Tunnel { device: Device::of(&tunnel(false)), people, accounts: vec![(11, "pi".into()), (12, "root".into())], state: None }
    }

    /// 申請的帳號。/ The accounts asked for.
    fn accounts(names: &[&str]) -> Value {
        names.iter().map(|name| json!({ "id": if *name == "pi" { 11 } else { 12 }, "username": name })).collect()
    }

    fn held(level: &str, accounts: &[&str], ends: Option<&str>, group: bool) -> Value {
        json!({
            "permission_type": level, "every_account": level == "admin", "accounts": accounts, "expires_at": ends,
            "group": group.then_some("bob-team"), "group_id": group.then_some(3), "personal": group, "owner": group.then_some("bob"),
        })
    }

    /// 伺服器說會變的一筆。/ One entry of what the server says would change.
    fn change(name: &str, before: Value, after: Value, until: &str) -> Value {
        json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "id": 3, "username": name, "email": "" }, "group": null, "named": name == "bob", "more": true, "before": before, "after": after, "later": null, "until": until })
    }

    fn told(changes: Vec<Value>) -> Told {
        Told::answered(json!({ "dry_run": true, "seen": "9f2c", "changes": changes, "tokens": [], "refused": null }), "me", Vec::new()).unwrap()
    }

    /// 核准會怎樣，設定頁、問題、做完各說一次：能做什麼、多久、之後回到哪裡、還會牽動誰、為什麼要。
    /// What approving comes to, as the page says it, as it is asked about, and once it is done: what they can do, for how long, what it goes back to, who else changes, why they ask.
    #[test]
    fn what_an_approval_is_said_to_do() {
        let _said = Speaking::now(Lang::En);
        let nas_now = tunnel(false);
        let (at, moment) = (|iso: &str| access::short_moment(iso, access::MINUTES), |iso: &str| ui::moment(iso, NOW));
        let view = |names: &[&str]| held("view", names, None, false);
        let frank = change("frank", Value::Null, held("view", &["deploy"], None, true), THEN);
        // grace 有自己的，到 SOONER；之後才輪到群組的。/ grace has settings of their own until SOONER; only then does the group's count.
        let mut grace = change("grace", view(&["pi"]), view(&["pi"]), THEN);
        grace["later"] = json!({ "from": SOONER, "before": null, "after": held("view", &["deploy"], None, true) });
        let off = json!({ "id": 3, "username": "bob", "is_active": false, "deleted": false });
        let s = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let nothing = "bob (bob@example.com): they have what they asked for already, or it is no longer there.";
        // 群組給的，像伺服器在名單上寫的。/ What a group gives, as the server writes it in the list.
        let gives = |accounts: Value, from: Value| json!({ "permission_type": "view", "every_account": false, "accounts": accounts, "expires_at": null, "group": "ops", "group_id": 9, "personal": false, "owner": null, "more": false, "from": from });
        // 只經由群組的那一列：先到期的群組結束之後還剩什麼，也跟著最後一個一起結束。/ On a row that comes through groups: what is left once the first of them has ended, which ends with the last.
        let mut last = gives(json!(["deploy"]), json!(FIRST));
        last["expires_at"] = json!(SOONER);
        for (what, share, (who, names, level, secs, reason), changes, page, asked, done) in [
            (
                "an account",
                json!({}),
                (bob(), accounts(&["root"]), None, 7200, "swap a disk"),
                vec![change("bob", view(&["pi"]), view(&["pi", "root"]), THEN)],
                s(&["bob can sign in to nas as root, for 2 hours from when you press Enter", "Why they ask: “swap a disk”"]),
                vec![format!("bob (bob@example.com) can sign in to nas as root, for 2 hours: it ends by itself at {}", at(THEN)), "Why they ask: “swap a disk”".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(GIVEN))],
            ),
            (
                "one of the two is theirs for good by now",
                json!({}),
                (bob(), accounts(&["pi", "root"]), None, 7200, ""),
                vec![change("bob", view(&["pi"]), view(&["pi", "root"]), THEN)],
                s(&["bob can sign in to nas as root, for 2 hours from when you press Enter", "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas as root, for 2 hours: it ends by itself at {}", at(THEN)), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(GIVEN))],
            ),
            (
                "one they have, but not for as long",
                json!({ "allowed_target_usernames": [{ "id": 12, "username": "root", "until": SOONER }] }),
                (bob(), accounts(&["root"]), None, 7200, ""),
                vec![change("bob", view(&["root"]), view(&["root"]), THEN)],
                s(&["bob can sign in to nas as root, for 2 hours from when you press Enter", "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas as root, for 2 hours: it ends by itself at {}", at(THEN)), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(GIVEN))],
            ),
            (
                "a permission, and the whole share ends sooner",
                json!({ "expires_at": SOONER }),
                (bob(), json!([]), Some("edit"), 86_400, ""),
                vec![change("bob", held("view", &["pi"], Some(SOONER), false), held("edit", &["pi"], Some(SOONER), false), SOONER)],
                vec![format!("bob can sign in to nas as pi and change its settings, until {}", moment(SOONER)), "That is when all of their access to nas ends, which is sooner than 1 day.".into(), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as pi and change its settings, until {}", moment(SOONER)), "That is when all of their access to nas ends, which is sooner than 1 day.".into(), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as pi and change its settings, until {}", moment(SOONER)), "That is when all of their access to nas ends, which is sooner than 1 day.".into()],
            ),
            (
                "a permission, beside an account that is theirs for less long",
                json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, { "id": 12, "username": "root", "until": SOONER }] }),
                (bob(), json!([]), Some("edit"), 86_400, ""),
                vec![change("bob", view(&["pi", "root"]), held("edit", &["pi", "root"], None, false), THEN)],
                s(&[&format!("bob can sign in to nas as pi, root (until {}) and change its settings, for 1 day from when you press Enter", at(SOONER)), "Then it goes back to: view, pi.", "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas as pi, root (until {}) and change its settings, for 1 day: it ends by itself at {}", at(SOONER), at(THEN)), "Then it goes back to: view, pi.".into(), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as pi, root (until {}) and change its settings, until {}", at(SOONER), moment(GIVEN)), "Then it goes back to: view, pi.".into()],
            ),
            (
                "a permission, beside an account that is theirs for longer than that",
                json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, { "id": 12, "username": "root", "until": LATER }] }),
                (bob(), json!([]), Some("edit"), 86_400, ""),
                vec![change("bob", view(&["pi", "root"]), held("edit", &["pi", "root"], None, false), THEN)],
                s(&["bob can sign in to nas as pi, root and change its settings, for 1 day from when you press Enter", &format!("Then it goes back to: view, pi, root (until {}).", at(LATER)), "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas as pi, root and change its settings, for 1 day: it ends by itself at {}", at(THEN)), format!("Then it goes back to: view, pi, root (until {}).", at(LATER)), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as pi, root and change its settings, until {}", moment(GIVEN)), format!("Then it goes back to: view, pi, root (until {}).", at(LATER))],
            ),
            (
                "a permission, and the account they had for less long along with it",
                json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, { "id": 12, "username": "root", "until": SOONER }] }),
                (bob(), accounts(&["root"]), Some("edit"), 86_400, ""),
                vec![change("bob", view(&["pi", "root"]), held("edit", &["pi", "root"], None, false), THEN)],
                s(&["bob can sign in to nas as pi, root and change its settings, for 1 day from when you press Enter", "Then it goes back to: view, pi.", "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas as pi, root and change its settings, for 1 day: it ends by itself at {}", at(THEN)), "Then it goes back to: view, pi.".into(), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as pi, root and change its settings, until {}", moment(GIVEN)), "Then it goes back to: view, pi.".into()],
            ),
            (
                "their own share ends sooner, and a group lets them in after it",
                json!({ "expires_at": SOONER, "without_own": gives(json!(["pi"]), Value::Null), "after_end": gives(json!(["pi"]), Value::Null) }),
                (bob(), accounts(&["root"]), None, 86_400, ""),
                vec![change("bob", held("view", &["pi"], Some(SOONER), false), held("view", &["pi", "root"], Some(SOONER), false), SOONER)],
                vec![
                    format!("bob can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    "After that, bob has what group:ops gives: view, pi.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    "After that, bob has what group:ops gives: view, pi.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    "After that, bob has what group:ops gives: view, pi.".into(),
                ],
            ),
            (
                "a group lets them in now, but no longer by then",
                json!({ "expires_at": SOONER, "without_own": gives(json!(["pi"]), Value::Null), "after_end": null }),
                (bob(), accounts(&["root"]), None, 86_400, ""),
                vec![change("bob", held("view", &["pi"], Some(SOONER), false), held("view", &["pi", "root"], Some(SOONER), false), SOONER)],
                vec![
                    format!("bob can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when all of their access to nas ends, which is sooner than 1 day.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when all of their access to nas ends, which is sooner than 1 day.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when all of their access to nas ends, which is sooner than 1 day.".into(),
                ],
            ),
            (
                "only through groups, and the first of them ends before the other",
                json!({ "via_group": { "group_share_id": 1, "group_id": 9, "name": "ops" }, "expires_at": SOONER, "after_end": last }),
                (bob(), accounts(&["root"]), None, 86_400, ""),
                vec![change("bob", held("view", &["pi"], Some(SOONER), true), held("view", &["pi", "root"], Some(SOONER), true), SOONER)],
                vec![
                    format!("bob can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when all of their access to nas ends, which is sooner than 1 day.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when all of their access to nas ends, which is sooner than 1 day.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when all of their access to nas ends, which is sooner than 1 day.".into(),
                ],
            ),
            (
                "two groups together give more by then than either does",
                json!({ "expires_at": SOONER, "without_own": gives(json!(["pi"]), Value::Null), "after_end": gives(json!(["pi", "deploy"]), Value::Null) }),
                (bob(), accounts(&["root"]), None, 86_400, ""),
                vec![change("bob", held("view", &["pi"], Some(SOONER), false), held("view", &["pi", "root"], Some(SOONER), false), SOONER)],
                vec![
                    format!("bob can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    "After that, bob has what group:ops gives: view, pi, deploy.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    "After that, bob has what group:ops gives: view, pi, deploy.".into(),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    "After that, bob has what group:ops gives: view, pi, deploy.".into(),
                ],
            ),
            (
                "a group lets them in again only some time after it",
                json!({ "expires_at": SOONER, "without_own": null, "after_end": gives(json!(["pi"]), json!(LATER)) }),
                (bob(), accounts(&["root"]), None, 86_400, ""),
                vec![change("bob", held("view", &["pi"], Some(SOONER), false), held("view", &["pi", "root"], Some(SOONER), false), SOONER)],
                vec![
                    format!("bob can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    format!("After that bob is out until {}, and from then on has what group:ops gives: view, pi.", at(LATER)),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    format!("After that bob is out until {}, and from then on has what group:ops gives: view, pi.", at(LATER)),
                    "They gave no reason.".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(SOONER)),
                    "That is when their own share of nas ends, which is sooner than 1 day.".into(),
                    format!("After that bob is out until {}, and from then on has what group:ops gives: view, pi.", at(LATER)),
                ],
            ),
            (
                "an ADMIN whose group counts again",
                json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, { "id": 12, "username": "root", "until": SOONER }] }),
                (bob(), json!([]), Some("admin"), 3 * 3600, "on call"),
                vec![change("bob", view(&["pi", "root"]), held("admin", &[], None, false), THEN), frank.clone()],
                s(&[
                    "bob can sign in to nas with every account, share it with others and delete it, for 3 hours from when you press Enter",
                    "Then it goes back to: view, pi.",
                    "Also: frank: no access → view, deploy (in group:bob-team, which bob made)",
                    "Why they ask: “on call”",
                ]),
                vec![
                    format!("bob (bob@example.com) can sign in to nas with every account, share it with others and delete it, for 3 hours: it ends by itself at {}", at(THEN)),
                    "Then it goes back to: view, pi.".into(),
                    format!("Also: frank: no access → view, deploy, until {} (in group:bob-team, which bob made)", at(THEN)),
                    "Why they ask: “on call”".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas with every account, share it with others and delete it, until {}", moment(GIVEN)),
                    "Then it goes back to: view, pi.".into(),
                    format!("Also: frank: no access → view, deploy, until {} (in group:bob-team, which bob made)", at(THEN)),
                ],
            ),
            (
                "one of the group's people has settings of their own for now",
                json!({}),
                (bob(), json!([]), Some("admin"), 3 * 3600, "on call"),
                vec![change("bob", view(&["pi"]), held("admin", &[], None, false), THEN), grace.clone()],
                vec![
                    "bob can sign in to nas with every account, share it with others and delete it, for 3 hours from when you press Enter".into(),
                    "Then it goes back to: view, pi.".into(),
                    format!("Also: grace: from {} on, no access → view, deploy, until {} (in group:bob-team, which bob made)", at(SOONER), at(THEN)),
                    "Why they ask: “on call”".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas with every account, share it with others and delete it, for 3 hours: it ends by itself at {}", at(THEN)),
                    "Then it goes back to: view, pi.".into(),
                    format!("Also: grace: from {} on, no access → view, deploy, until {} (in group:bob-team, which bob made)", at(SOONER), at(THEN)),
                    "Why they ask: “on call”".into(),
                ],
                vec![
                    format!("bob (bob@example.com) can sign in to nas with every account, share it with others and delete it, until {}", moment(GIVEN)),
                    "Then it goes back to: view, pi.".into(),
                    format!("Also: grace: from {} on, no access → view, deploy, until {} (in group:bob-team, which bob made)", at(SOONER), at(THEN)),
                ],
            ),
            (
                "raised for a while already, and the whole share ends long after it",
                json!({ "permission_type": "edit", "base_permission": "view", "permission_until": SOONER, "expires_at": LATER }),
                (bob(), json!([]), Some("admin"), 3 * 3600, ""),
                vec![change("bob", held("edit", &["pi"], Some(LATER), false), held("admin", &[], Some(LATER), false), THEN)],
                s(&["bob can sign in to nas with every account, share it with others and delete it, for 3 hours from when you press Enter", "Then it goes back to: view, pi.", "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas with every account, share it with others and delete it, for 3 hours: it ends by itself at {}", at(THEN)), "Then it goes back to: view, pi.".into(), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas with every account, share it with others and delete it, until {}", moment(GIVEN)), "Then it goes back to: view, pi.".into()],
            ),
            (
                "an account that is theirs for longer than that already",
                json!({ "expires_at": SOONER, "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, { "id": 12, "username": "root", "until": LATER }] }),
                (bob(), accounts(&["root"]), None, 7200, ""),
                vec![change("bob", held("view", &["pi", "root"], Some(SOONER), false), held("view", &["pi", "root"], Some(SOONER), false), SOONER)],
                s(&["Nothing changes for bob: they have what they asked for already, or it is no longer there.", "They gave no reason."]),
                vec![format!("Nothing changes for {nothing}"), "They gave no reason.".into()],
                vec![format!("Approved, but nothing changes for {nothing}")],
            ),
            (
                "somebody whose account is disabled",
                json!({ "is_active": false }),
                (off, accounts(&["root"]), None, 7200, ""),
                vec![change("bob", view(&["pi"]), view(&["pi", "root"]), THEN)],
                s(&["bob can sign in to nas as root, for 2 hours from when you press Enter", "Their account is disabled: none of this counts until an admin enables it again.", "They gave no reason."]),
                vec![format!("bob (bob@example.com) can sign in to nas as root, for 2 hours: it ends by itself at {}", at(THEN)), "Their account is disabled: none of this counts until an admin enables it again.".into(), "They gave no reason.".into()],
                vec![format!("bob (bob@example.com) can sign in to nas as root, until {}", moment(GIVEN)), "Their account is disabled: none of this counts until an admin enables it again.".into()],
            ),
            (
                "what they have already",
                json!({}),
                (bob(), accounts(&["pi"]), None, 7200, ""),
                vec![],
                s(&["Nothing changes for bob: they have what they asked for already, or it is no longer there.", "They gave no reason."]),
                vec![format!("Nothing changes for {nothing}"), "They gave no reason.".into()],
                vec![format!("Approved, but nothing changes for {nothing}")],
            ),
        ] {
            let (on, w) = (nas(share), Waiting { tunnel: &nas_now, entry: entry(12, who, names, level, secs, reason) });
            let (this, told) = (Approval::of(&w, &on, NOW), told(changes));
            assert_eq!(this.says(&told, secs, At::Page), page, "{what}: the page");
            let question = this.question(&told, secs, None);
            assert_eq!((question.lines, question.ask.as_str(), question.flag), (asked, "Approve it?", "--yes"), "{what}: the question");
            let did = |asked| Did { told: told.clone(), answer: json!({ "ends_at": GIVEN }), asked };
            assert_eq!(this.done(&did(false), secs), done, "{what}: done");
            assert_eq!(this.done(&did(true), secs), done.iter().take(1).cloned().collect::<Vec<_>>(), "{what}: what was just asked about isn't said again");
        }
    }

    /// 核准的結束之後回到哪裡、群組還給什麼，照伺服器說的那一刻：名單上今天的樣子到那時候可能已經不同，它說的下一段也可能不是。
    /// What it goes back to once an approval ends, and what a group still gives then, go by what the server says of that very moment: how the lists have it today may be over by then, and the next stretch they tell of may be another one.
    #[test]
    fn what_comes_after_an_approval_is_what_the_server_says_of_that_moment() {
        let _said = Speaking::now(Lang::En);
        let nas_now = tunnel(false);
        let none = Value::Null;
        let by = |level: &str, accounts: &[&str], id: i64, group: &str| {
            let mut held = held(level, accounts, None, false);
            (held["group"], held["group_id"]) = (json!(group), json!(id));
            held
        };
        let own = |level: &str, accounts: &[&str], ends: Option<&str>| held(level, accounts, ends, false);
        let step = |from: Option<&str>, before: &Value, after: &Value| json!({ "from": from, "before": before, "after": after, "more": false });
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        let root = json!({ "id": 12, "username": "root", "until": LATER });
        let (edit, leads, all, both, kept) = (by("edit", &["pi"], 9, "ops"), by("view", &["root"], 3, "leads"), own("admin", &[], None), own("view", &["pi", "root"], None), own("view", &["pi"], None));
        let (short, with_root) = (own("view", &["pi"], Some(SOONER)), own("view", &["pi", "root"], Some(SOONER)));
        let (sooner, all_ends) = ("That is when their own share of nas ends, which is sooner than 1 day.".to_string(), "That is when all of their access to nas ends, which is sooner than 1 day.".to_string());
        let gives = |from: Value| json!({ "permission_type": "view", "every_account": false, "accounts": ["deploy"], "expires_at": null, "group": "ops", "group_id": 9, "personal": false, "owner": null, "more": false, "from": from });
        for (what, share, asked, level, steps, until, says) in [
            (
                "the group that gives it now has ended by then, and another gives less",
                json!({ "permission_type": "edit", "via_group": { "group_share_id": 1, "group_id": 9, "name": "ops" } }),
                json!([]),
                Some("admin"),
                vec![step(None, &edit, &all), step(Some(SOONER), &leads, &all), step(Some(THEN), &leads, &leads)],
                THEN,
                vec!["Then it goes back to: view, root.".to_string()],
            ),
            (
                "an account of their own that lasts longer keeps its end",
                json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, root] }),
                json!([]),
                Some("edit"),
                vec![step(None, &both, &own("edit", &["pi", "root"], None)), step(Some(THEN), &both, &both), step(Some(LATER), &kept, &kept)],
                THEN,
                vec![format!("Then it goes back to: view, pi, root (until {}).", at(LATER))],
            ),
            // 名單上寫著那個帳號到更晚，可是整份在那之前就結束了。/ The lists say the account is theirs for longer, but all of it is over before that.
            (
                "their own share ends before an account that was given for longer",
                json!({ "expires_at": NEXT, "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, root] }),
                json!([]),
                Some("edit"),
                vec![step(None, &both, &own("edit", &["pi", "root"], None)), step(Some(THEN), &both, &both), step(Some(NEXT), &none, &none)],
                THEN,
                vec![format!("Then it goes back to: view, pi, root, until {}.", at(NEXT))],
            ),
            (
                "their own share ends before that account, and a group gives the rest from then on",
                json!({ "expires_at": NEXT, "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, root] }),
                json!([]),
                Some("edit"),
                vec![step(None, &both, &own("edit", &["pi", "root"], None)), step(Some(THEN), &both, &both), step(Some(NEXT), &by("view", &["pi"], 9, "ops"), &by("view", &["pi"], 9, "ops"))],
                THEN,
                vec![format!("Then it goes back to: view, pi, root (until {}).", at(NEXT))],
            ),
            // 「管理」就是每一個帳號：到那時候它們還在。/ ADMIN is every account: they are still there by then.
            (
                "a group makes them an ADMIN later, and all of it ends after that",
                json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }] }),
                json!([]),
                Some("edit"),
                vec![step(None, &kept, &own("edit", &["pi"], None)), step(Some(THEN), &kept, &kept), step(Some(NEXT), &by("admin", &[], 9, "ops"), &by("admin", &[], 9, "ops")), step(Some(LATER), &none, &none)],
                THEN,
                vec![format!("Then it goes back to: view, pi, until {}.", at(NEXT)), format!("From {} on, through group:ops: admin, every account, until {}", at(NEXT), at(LATER))],
            ),
            // 一個群組給「編輯」到這裡為止、另一個給「檢視」更久：不能說成編輯一直到後面那一刻。/ One group gives EDIT until here and another VIEW for longer: that isn't EDIT until the later moment.
            (
                "one group's EDIT ends, and another group's VIEW goes on",
                json!({ "permission_type": "edit", "via_group": { "group_share_id": 1, "group_id": 9, "name": "ops" } }),
                json!([]),
                Some("admin"),
                vec![step(None, &edit, &all), step(Some(THEN), &edit, &edit), step(Some(NEXT), &leads, &leads), step(Some(LATER), &none, &none)],
                THEN,
                vec![format!("Then it goes back to: edit, pi, until {}.", at(NEXT)), format!("From {} on, through group:leads: view, root, until {}", at(NEXT), at(LATER))],
            ),
            (
                "nothing for a while after their own share ends, and then a group",
                json!({ "expires_at": NEXT }),
                json!([]),
                Some("edit"),
                vec![step(None, &kept, &own("edit", &["pi"], None)), step(Some(THEN), &kept, &kept), step(Some(NEXT), &none, &none), step(Some(LATER), &by("view", &["pi"], 9, "ops"), &by("view", &["pi"], 9, "ops"))],
                THEN,
                vec![format!("Then it goes back to: view, pi, until {}.", at(NEXT)), format!("From {} on, through group:ops: view, pi", at(LATER))],
            ),
            (
                "their own share ends first, and a group gives something at once",
                json!({ "expires_at": SOONER, "after_end": gives(json!(LATER)) }),
                accounts(&["root"]),
                None,
                vec![step(None, &short, &with_root), step(Some(SOONER), &by("view", &["pi"], 9, "ops"), &by("view", &["pi"], 9, "ops"))],
                SOONER,
                vec![sooner.clone(), "After that, bob has what group:ops gives: view, pi.".into()],
            ),
            (
                "their own share ends first, and a group begins only later",
                json!({ "expires_at": SOONER, "after_end": gives(Value::Null) }),
                accounts(&["root"]),
                None,
                vec![step(None, &short, &with_root), step(Some(SOONER), &none, &none), step(Some(LATER), &by("view", &["pi"], 4, "night"), &by("view", &["pi"], 4, "night"))],
                SOONER,
                vec![sooner.clone(), format!("After that bob is out until {}, and from then on has what group:night gives: view, pi.", at(LATER))],
            ),
            // 兩個群組一起給，各到各的時候：說的是這一段到什麼時候，不是全部都結束的時候。/ Two groups give together, each until a time of its own: what is told is until when this stretch lasts, not when all of it is over.
            (
                "their own share ends first, and two groups give together, one longer than the other",
                json!({ "expires_at": SOONER, "after_end": gives(Value::Null) }),
                accounts(&["root"]),
                None,
                {
                    let until_later = |mut held: Value| {
                        held["expires_at"] = json!(LATER);
                        held
                    };
                    let (both, one) = (until_later(by("edit", &["pi", "deploy"], 9, "ops")), until_later(by("view", &["deploy"], 4, "readers")));
                    vec![step(None, &short, &with_root), step(Some(SOONER), &both, &both), step(Some(THEN), &one, &one), step(Some(LATER), &none, &none)]
                },
                SOONER,
                vec![sooner, format!("After that, bob has what group:ops gives: edit, pi, deploy, until {}.", at(THEN)), format!("From {} on, through group:readers: view, deploy, until {}", at(THEN), at(LATER))],
            ),
            (
                "their own share ends first, and nothing comes after it",
                json!({ "expires_at": SOONER, "after_end": gives(Value::Null) }),
                accounts(&["root"]),
                None,
                vec![step(None, &short, &with_root), step(Some(SOONER), &none, &none)],
                SOONER,
                vec![all_ends],
            ),
        ] {
            let (on, w) = (nas(share), Waiting { tunnel: &nas_now, entry: entry(12, bob(), asked, level, 86_400, "") });
            let mut change = change("bob", steps[0]["before"].clone(), steps[0]["after"].clone(), until);
            change["steps"] = json!(steps);
            assert_eq!(Approval::of(&w, &on, NOW).terms(&told(vec![change]), 86_400).collect::<Vec<_>>(), says, "{what}");
        }
    }

    /// 自己的分享到期之後照的是哪個群組，叫法跟名單上一樣：同名的有編號，編號跟某個人一樣的也不會弄錯；名單上沒有它的，照伺服器說的名字。那時候群組
    /// 還沒開始給的，說中間進不來。
    /// Which group counts once their own share has ended, called as in the lists: with its number when two share the name, and never mistaken for a person who has the same number;
    /// one that isn't in the lists goes by the name the server gives. When the group doesn't give anything by then, it says that they are out in between.
    #[test]
    fn what_still_gives_after_that_is_called_as_in_the_lists() {
        let _said = Speaking::now(Lang::En);
        let nas_now = tunnel(false);
        let w = Waiting { tunnel: &nas_now, entry: entry(12, bob(), accounts(&["root"]), None, 86_400, "") };
        let group = |id: i64, name: &str| json!({ "id": id, "name": name, "members": 1, "kind": "org", "synced": false, "shared": false, "active": true, "direct": 0 });
        let groups = json!([group(4, "night"), group(3, "ops"), group(9, "ops")]);
        let ends = Access { until: Some(SOONER.to_string()), ..Access::NOTHING };
        for (what, id, name, from, says) in [
            ("one of two with that name", 3, "ops", Value::Null, "After that, bob has what group:ops (group-id:3) gives: view, pi.".to_string()),
            ("the only one", 4, "night", Value::Null, "After that, bob has what group:night gives: view, pi.".into()),
            ("one that isn't in the lists", 77, "away", Value::Null, "After that, bob has what group:away gives: view, pi.".into()),
            ("from the very moment theirs ends", 4, "night", json!(SOONER), "After that, bob has what group:night gives: view, pi.".into()),
            ("only from later on", 4, "night", json!(THEN), format!("After that bob is out until {}, and from then on has what group:night gives: view, pi.", access::short_moment(THEN, access::MINUTES))),
        ] {
            let then = json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"], "expires_at": null, "group": name, "group_id": id, "personal": false, "owner": null, "more": false, "from": from });
            let mut on = nas(json!({ "expires_at": SOONER, "after_end": then }));
            on.people = People::of(&json!({ "users": on.people.all().iter().filter_map(|who| who.share.clone()).collect::<Vec<_>>() }), &json!({ "users": [] }), &json!({ "shares": [], "groups": groups }), "me", "me");
            assert_eq!(Approval::of(&w, &on, NOW).after_that(&Value::Null, &ends), [says], "{what}");
        }
    }

    /// 說過的什麼時候還算數：會怎樣還是那樣就算，只有從現在算起的時刻晚了一點不要緊；多了人、回到別的地方、整份分享先結束、給的長短不同，都
    /// 不是同一回事。不算數了就從頭再說一次，第一行說為什麼。
    /// When what was said still counts: while it comes to the same, and a moment that counts from now being a little later makes no difference; somebody else in it, another way back, a
    /// whole share that ends first or another length does. Once it doesn't count all of it is told again, the first line saying why.
    #[test]
    fn what_was_said_counts_while_it_comes_to_the_same() {
        let _said = Speaking::now(Lang::En);
        let nas_now = tunnel(false);
        let w = Waiting { tunnel: &nas_now, entry: entry(12, bob(), json!([]), Some("admin"), 7200, "") };
        let (minute, sooner) = ("2126-12-26T10:41:00Z", Some(SOONER));
        let admin = |until: &str, ends: Option<&str>| change("bob", held("view", &["pi"], ends, false), held("admin", &[], ends, false), until);
        let frank = |until: &str| change("frank", Value::Null, held("view", &["deploy"], None, true), until);
        let (plain, ending) = (nas(json!({})), nas(json!({ "expires_at": SOONER })));
        let mut later = frank(THEN);
        (later["before"], later["later"]) = (later["after"].clone(), json!({ "from": SOONER, "before": held("view", &["deploy"], None, true), "after": null }));
        let mut further = frank(THEN);
        further["later"] = json!({ "from": SOONER, "before": null, "after": held("view", &["deploy", "root"], None, true) });
        let more = nas(json!({ "allowed_target_usernames": [{ "id": 11, "username": "pi", "until": null }, { "id": 12, "username": "root", "until": null }] }));
        let said = |on: &Tunnel, told: &Told, secs: i64| Approval::of(&w, on, NOW).statement(told, secs);
        let was = said(&plain, &told(vec![admin(THEN, None), frank(THEN)]), 7200);
        for (what, on, changes, secs, same) in [
            ("as it said", &plain, vec![admin(THEN, None), frank(THEN)], 7200, true),
            ("a minute later", &plain, vec![admin(minute, None), frank(minute)], 7200, true),
            ("nobody else changes any more", &plain, vec![admin(THEN, None)], 7200, false),
            ("what else changes comes only later", &plain, vec![admin(THEN, None), later], 7200, false),
            ("what else changes becomes more later on", &plain, vec![admin(THEN, None), further], 7200, false),
            ("somebody else changes too", &plain, vec![admin(THEN, None), frank(THEN), change("grace", Value::Null, held("view", &[], None, true), THEN)], 7200, false),
            ("it goes back to something else", &more, vec![admin(THEN, None), frank(THEN)], 7200, false),
            ("the whole share ends first", &ending, vec![admin(SOONER, sooner), frank(SOONER)], 7200, false),
            ("for longer", &plain, vec![admin(THEN, None), frank(THEN)], 10_800, false),
        ] {
            assert_eq!(was.same(&said(on, &told(changes), secs)), same, "{what}");
        }
        let now = told(vec![admin(THEN, None)]);
        let this = Approval::of(&w, &plain, NOW);
        for (why, heading) in [
            (Stale::Changed, "Somebody changed this just now, so nothing was done yet. What it would do by now:"),
            (Stale::Differs, "This is not what the page said, so nothing was done yet. What it would do:"),
            (Stale::Cut, "The window was too small to show all of this, so nothing was done yet:"),
        ] {
            let lines = this.question(&now, 7200, Some(why)).lines;
            assert_eq!((lines[0].as_str(), &lines[1..]), (heading, &this.says(&now, 7200, At::Question)[..]));
        }
    }

    /// 要給多久：申請的那個在前面，不必寫；選了別的，印出來的那一行讀回來就是那麼久。
    /// How long: what they asked for comes first and needs no words; with another chosen, the printed line reads back as just that long.
    #[test]
    fn how_long_reads_back() {
        let _said = Speaking::now(Lang::En);
        for (asked, first, ways) in [(7200, "2 hours", 7), (8 * 3600, "8 hours", 6), (2700, "45 minutes", 7)] {
            let all = lengths(asked);
            assert_eq!(all.len(), ways, "{asked}: none is there twice");
            let setting = how_long(&all);
            assert_eq!((setting.choices[0].text.as_str(), setting.choices[0].words.len()), (first, 0));
            for (secs, choice) in all.iter().zip(&setting.choices) {
                let line: Vec<String> = ["share", "approve", "12"].iter().map(|w| w.to_string()).chain(choice.words.iter().cloned()).collect();
                assert_eq!(length_in(&crate::cli_def::again(&line).unwrap(), asked), *secs, "{line:?}");
            }
        }
    }

    /// 80 欄的視窗，選單最後一格剩三十格左右：不能選的原因，哪個語言都要整個放得下。
    /// A window of 80 columns leaves the menu's last cell some thirty: why one can't be picked fits whole, in every language.
    #[test]
    fn why_not_fits_a_row() {
        for lang in Lang::ALL {
            let _said = Speaking::now(lang);
            for why in [Why::Mine, Why::Web, Why::Deleted, Why::Empty] {
                assert!(crate::table::width(why.brief()) <= 30, "{lang:?}: {}", why.brief());
            }
        }
    }

    /// 80 欄的視窗裡，欄名在哪個語言都是完整的：原因那麼長本來就要切，讓出幾格給它們。
    /// In a window of 80 columns every column has its whole name in every language: a reason that long is cut either way, and gives them a few cells.
    #[test]
    fn the_columns_have_their_whole_names() {
        let there = json!({ "id": 7, "host_friendly_name": "lab-box" });
        for lang in Lang::ALL {
            let _said = Speaking::now(lang);
            let long = Waiting { tunnel: &there, entry: entry(12, bob(), accounts(&["root"]), Some("edit"), 7200, "the disk makes noises, so it has to be swapped and mounted again before the weekend") };
            let screen = menu_of(&[(&long, None)], &APPROVE, "?", NOW).frame(80, 24, crate::mascot::Paint::Mono).lines;
            let names = screen.iter().find(|line| line.trim_start().starts_with("# ")).unwrap();
            assert!(!names.contains('…'), "{lang:?}: {names}");
        }
    }

    /// 編號（照清單上的，或前面有 `#`）或名字整個打出來就是那一個：Enter 不能改拿編號或名字裡剛好有它的另一個，它選不了的時候也一樣。通道也找得到。
    /// A number (as in the list, or with its `#`) or a name typed in full is that request: Enter must not take another whose number or name merely holds it, nor when it can't be picked. The tunnel finds one too.
    #[test]
    fn a_number_or_a_name_typed_in_full_is_that_request_and_no_other() {
        let _said = Speaking::now(Lang::En);
        let nas = tunnel(false);
        let one = |id: i64, who: Value| Waiting { tunnel: &nas, entry: entry(id, who, accounts(&["root"]), None, 7200, "swap a disk") };
        let person = |id: i64, name: &str| json!({ "id": id, "username": name, "is_active": true, "deleted": false });
        let (bobbys, bobs, mine) = (one(11, person(8, "bobby")), one(12, bob()), one(1, person(1, "me")));
        // 停用的帳號在清單上多寫了「（停用）」：原來的名字，和清單上寫的整個，都是它。/ A disabled account has "(disabled)" behind it in the list: its bare name and all that the list says both mean it.
        let off = |id: i64, name: &str| json!({ "id": id, "username": name, "is_active": false, "deleted": false });
        let (robs, bigrobs, robs_own) = (one(13, person(9, "robbie")), one(14, off(10, "bigrob")), one(15, off(11, "rob")));
        let all = [(&bobbys, None), (&bobs, None), (&mine, Some(Why::Mine)), (&robs, None), (&bigrobs, None), (&robs_own, None)];
        for (typed, step) in [
            ("1", pick::Step::Stay),
            ("12", pick::Step::Picked(1)),
            ("#12", pick::Step::Picked(1)),
            ("bob", pick::Step::Picked(1)),
            ("bobb", pick::Step::Picked(0)),
            ("nas", pick::Step::Picked(0)),
            ("me", pick::Step::Stay),
            ("rob", pick::Step::Picked(5)),
            ("rob (disabled)", pick::Step::Picked(5)),
            ("disabled", pick::Step::Picked(4)),
            // 沒有在等的編號（已經有人回答了）：不拿編號裡剛好有它的另一個。/ A number that isn't waiting (somebody has answered it): not another one whose number holds it.
            ("2", pick::Step::Stay),
            ("#3", pick::Step::Stay),
        ] {
            let mut list = menu_of(&all, &DECLINE, "decline which request?", NOW);
            for c in typed.chars() {
                assert_eq!(list.press(pick::Key::Char(c)), pick::Step::Stay);
            }
            assert_eq!(list.press(pick::Key::Enter), step, "{typed}");
        }
    }

    /// 一個都不能在這裡回答：每一個是什麼、為什麼；只有網頁能核准的附上連結，結束碼跟打編號一樣是 4。
    /// None of them can be answered here: what each one is and why; one that only the web app can approve comes with its link, and the exit code is 4 as with its number typed.
    #[test]
    fn when_none_can_be_answered_here() {
        let _said = Speaking::now(Lang::En);
        let (plain, safe) = (tunnel(false), tunnel(true));
        let one = |tunnel, id: i64, who: Value| Waiting { tunnel, entry: entry(id, who, accounts(&["root"]), None, 7200, "") };
        let (web, gone) = (one(&safe, 9, bob()), one(&plain, 12, json!({ "id": 3, "username": null, "is_active": false, "deleted": true })));
        let e = none_here(&[(&web, Some(Why::Web)), (&gone, Some(Why::Deleted))], &APPROVE, "https://t.example");
        assert_eq!(
            e.to_string(),
            "None of the requests that wait can be approved here:\n   9  bob wants to sign in to nas as root, for 2 hours\n      approve it in the web app: nas asks for a confirmation first\n      https://t.example/tunnels/7?tab=access\n  12  somebody whose account is deleted wants to sign in to nas as root, for 2 hours\n      their account is deleted, so there is nothing to approve"
        );
        assert_eq!(e.downcast_ref::<api::Explained>().map(|e| e.status), Some(403));
        let e = none_here(&[(&gone, Some(Why::Mine))], &DECLINE, "https://t.example");
        assert_eq!(e.to_string(), "None of the requests that wait can be answered here:\n  12  somebody whose account is deleted wants to sign in to nas as root, for 2 hours\n      your own request: somebody else has to answer it");
        assert!(!e.is::<api::Explained>());
    }

    /// 婉拒送出去了、而沒有好好回答：可能已經做了，說怎麼看；被拒絕的就是沒做。
    /// Declining was sent and not properly answered: it may be done, and how to see that is said; one that was refused is not done.
    #[test]
    fn a_decline_that_may_have_been_done_says_so() {
        let _said = Speaking::now(Lang::En);
        let http = |status: u16, body: Value| anyhow::Error::from(api::HttpError { status, body });
        let cut = undecided(http(502, json!({ "error": "Bad gateway" })), 12, "alice").to_string();
        assert!(cut.ends_with("\nIt may have been done all the same. See how it is now: telepy share requests"), "{cut}");
        assert_eq!(undecided(http(409, json!({ "code": "already_decided" })), 12, "alice").to_string(), "Request 12 has been answered already.");
    }

    /// 哪些不能在這裡核准，和為什麼；選單上的一列寫什麼、打編號找得到。/ Which ones can't be approved here, and why; what a row of the menu says, and that the number finds it.
    #[test]
    fn what_can_be_approved_here() {
        let _said = Speaking::now(Lang::En);
        let (plain, safe) = (tunnel(false), tunnel(true));
        let gone = json!({ "id": 3, "username": null, "is_active": false, "deleted": true });
        let none = json!([{ "id": 12, "username": null }]);
        // (什麼, 通道, 誰, 帳號, 權限, 整句, 選單的一格) / (what, the tunnel, who, accounts, permission, the whole sentence, the cell of the menu)
        for (what, on, who, names, level, whole, cell) in [
            ("an account", &plain, bob(), accounts(&["root"]), None, None, "“swap a disk”"),
            ("a tunnel that asks first", &safe, bob(), accounts(&["root"]), None, Some("approve it in the web app: nas asks for a confirmation first"), "approve it in the web app"),
            ("an account that is deleted", &plain, gone, accounts(&["root"]), None, Some("their account is deleted, so there is nothing to approve"), "their account is deleted"),
            ("nothing is left of it", &plain, bob(), none.clone(), None, Some("what they ask for is no longer there"), "the account is gone"),
            ("the permission is still there", &plain, bob(), none, Some("edit"), None, "“swap a disk”"),
            ("one of mine", &safe, json!({ "id": 1, "username": "me", "is_active": true, "deleted": false }), accounts(&["root"]), None, Some("your own request: somebody else has to answer it"), "your own request"),
        ] {
            let w = Waiting { tunnel: on, entry: entry(12, who, names, level, 7200, "swap a disk") };
            let why = w.no_approval("me");
            assert_eq!(why.map(|why| why.whole(&w)).as_deref(), whole, "{what}");
            let row = row(&w, why, NOW);
            assert_eq!((row.enabled, row.cells.last().unwrap().text.as_str()), (whole.is_none(), cell), "{what}");
            assert_eq!((row.name.as_str(), &row.also, &row.words), ("12", &vec!["#12".to_string(), s(w.entry.at("requester"), "username").to_string(), w.who()], &vec!["nas".to_string()]), "{what}");
        }
        let w = Waiting { tunnel: &plain, entry: entry(12, bob(), accounts(&["root"]), Some("edit"), 7200, "") };
        // 名單上沒有對方，而有個群組剛好是同一個編號。/ The requester isn't in the lists, and a group happens to have the same number.
        let group = json!({ "id": 3, "name": "ops", "kind": "org", "members": 2, "synced": false, "shared": false, "active": true, "direct": 0 });
        let people = People::of(&json!({ "users": [] }), &json!({ "users": [] }), &json!({ "shares": [], "groups": [group] }), "me", "me");
        assert!(people.all().iter().any(|who| who.id == 3) && Approval::of(&w, &Tunnel { people, ..nas(json!({})) }, NOW).who.is_none());
        assert_eq!(row(&w, None, NOW).cells.iter().map(|c| c.text.as_str()).take(4).collect::<Vec<_>>(), ["bob", "nas", "edit, root", "2 hours"]);
        assert_eq!((w.mine("bob").is_some(), w.mine("alice").is_some()), (true, false), "nobody answers their own");
        assert_eq!(w.level(), Some(Permission::Edit));
    }

    /// 已經有人回答過的：誰、怎麼回答的、多久以前；別的拒絕各說為什麼、該怎麼辦。
    /// One that was answered already: by whom, how, and how long ago; every other refusal says why, and what to do.
    #[test]
    fn why_a_request_cannot_be_answered() {
        let _said = Speaking::now(Lang::En);
        let was = |status: &str, by: Option<&str>| json!({ "status": status, "decided_by": by, "decided_at": "2026-12-22T15:06:40Z" });
        let now = table::parse_iso("2026-12-22T15:09:40Z").unwrap();
        for (request, says) in [
            (was("approved", Some("alice")), "You approved request 12 already (3 minutes ago)."),
            (was("approved", Some("carol")), "carol approved request 12 already (3 minutes ago)."),
            (was("denied", Some("alice")), "You declined request 12 already (3 minutes ago)."),
            (was("denied", Some("carol")), "carol declined request 12 already (3 minutes ago)."),
            (was("cancelled", Some("bob")), "bob withdrew request 12 (3 minutes ago)."),
            (was("cancelled", None), "Request 12 is closed: the tunnel is no longer shared with whoever asked."),
            // 還不會說是誰的伺服器。/ A server that doesn't say by whom yet.
            (Value::Null, "Request 12 has been answered already."),
        ] {
            assert_eq!(decided(&request, 12, "alice", now), says);
        }
        let http = |status: u16, body: Value| anyhow::Error::from(api::HttpError { status, body });
        for (status, code, starts, unsaid) in [
            (409, "already_decided", "Request 12 has been answered already.", false),
            (409, "share_gone", "The tunnel is no longer shared with whoever asked, so there is nothing to approve.\nTo take the request off the list: telepy share decline 12", false),
            (403, "own_request", "Request 12 is your own: somebody else has to answer it.", false),
            (403, "not_manager", "Request 12 isn't yours to answer: only the tunnel's owner, or an ADMIN on it, decides.", false),
            (404, "", "There is no request 12 for you to answer.\nWhat waits for you: telepy share requests", false),
            (400, "bad_duration", "An approval lasts from 15 minutes to 7 days: --for 15m up to --for 7d.", true),
        ] {
            let e = unanswered(http(status, json!({ "code": code })), 12, "alice");
            assert_eq!((e.to_string().as_str(), e.is::<Unsaid>()), (starts, unsaid), "{status} {code}");
        }
        // 別的錯誤照原樣：權限不夠、連不上。/ Any other error is left as it is: a missing permission, no connection.
        assert!(unanswered(http(403, json!({ "code": "token_scope", "scope": "tunnels:share" })), 12, "alice").is::<api::HttpError>());
        assert_eq!(unanswered(anyhow!("no answer"), 12, "alice").to_string(), "no answer");
    }
}
