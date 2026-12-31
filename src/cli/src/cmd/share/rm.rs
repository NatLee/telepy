//! `telepy share rm`：取消給一個人或一個群組的分享。只動到點名的就直接做；會動到別人、會讓對方建的 token 失效、從選單選的，或
//! 對方照群組的還進得來，先說清楚，問一次。做完說誰還進得來、怎麼再分享一次、什麼不會跟著回來。
//! `telepy share rm`: stop sharing with a person or a group. When it reaches only the ones named it is done at once; when
//! others change along, tokens they made end, it was picked from a menu, or a group still lets them in, that is told first
//! and asked about once. Then it says who still gets in, how to share it again, and what doesn't come back with that.

use super::access::{self, Access};
use super::change::{self, Change, Did, Line, Live, Making, Next, Question, Request, Statement, Told};
use super::menu::{self, Menus, Spot, Tunnel};
use super::moments::{self, Stay};
use super::tokens;
use super::who::{Kind, Who};
use super::*;
use crate::cli_def::Permission;

pub(super) const PATH: [&str; 2] = ["share", "rm"];

pub(super) fn run(api: Api, a: ShareRm) -> Result<i32> {
    let how = How::of(&api, a.yes, a.json);
    let typed = how.typed(&PATH, a.tunnel.as_deref(), a.who.as_deref())?;
    let (api, me, d) = ready(api, how.someone)?;
    let menus = Menus {
        sub: "rm",
        which: ts!("stop sharing which tunnel?"),
        whom: ts!("stop sharing it with whom?"),
        not_tunnel: edit::unshared,
        no_tunnel: ts!("None of the tunnels you manage is shared with anybody, so there is nothing to take back."),
        listed: edit::shared,
        now: edit::has_now,
        not_who: edit::not_their_own,
        nobody: |tunnel| tr!("{tunnel} isn't shared with anybody, so there is nothing to take back."),
    };
    let hands = Live { api: &api, how: &how };
    let mut stopping = Stopping { api: &api, how: &how, typed: &a, me: &me.name, ticked: None, printed: false, making: Making::of(&hands, &me.name) };
    menu::walk(&api, d, &me, typed, &menus, |spot| stopping.round(spot))
}

/// 一個 `rm` 做到哪裡了；名單重讀幾次都是同一個。/ How far an `rm` has got: one and the same however often the lists are read.
struct Stopping<'a> {
    api: &'a Api,
    how: &'a How,
    typed: &'a ShareRm,
    me: &'a str,
    /// 在清單上勾了要留下哪些 token；None = 沒出過那張清單。/ Which tokens were ticked to be kept; None = that list didn't show.
    ticked: Option<Vec<String>>,
    /// 等於選了什麼的那一行說過了。/ The line that says what was picked has been printed.
    printed: bool,
    making: Making<'a>,
}

impl Stopping<'_> {
    /// 照這一份名單做：對方建的 token 會失效的話，先問要留下哪些。/ Do it by these lists: when tokens they made would end, which ones to keep is asked first.
    fn round(&mut self, spot: &Spot) -> Result<Next<i32>> {
        let (on, who) = (spot.on, spot.who);
        let mut said = Said { me: self.me, server: &self.api.server, yes: self.how.yes, back_to_group: self.typed.back_to_group, picked: spot.picked(), ticked: false, kept: Vec::new() };
        Taking::of(spot, &said)?;
        // 打錯的 token 名稱在問任何事之前就說。/ A mistyped token is told before anything is asked.
        let named = tokens::kept(&self.typed.keep_token, on, who)?;
        let Some(ends) = self.ending(on, who)? else { return Ok(self.making.again()) };
        if self.ticked.is_none() && self.how.someone && self.typed.keep_token.is_empty() && !ends.is_empty() {
            match tokens::pick(on, who, &ends, spot.esc())? {
                Some(names) => self.ticked = Some(names),
                None => return Ok(Next::Back),
            }
        }
        let keep = self.ticked.as_ref().map_or(Ok(named.clone()), |names| tokens::kept(names, on, who))?;
        said.kept = keep.into_iter().filter(|id| ends.contains(id)).collect();
        said.ticked = self.ticked.is_some();
        said.picked |= said.ticked;
        let unused = (said.kept.is_empty() && !named.is_empty()).then(|| tokens::unused(who));
        let taking = Taking::of(spot, &said)?;
        let change = Change { on: on.into(), request: &request(on, who, &said.kept), doing: &tr!("Stopping the sharing of {} with {}", on.name(), who.text()), see: &spot.see() };
        let asks = |told: &Told, stale: Option<change::Stale>| {
            // 照打的那一行到要問的時候才印：名單要是舊的，選到的那一份可能已經不在了。/ The line to type is printed when it is about to ask: by old lists, what was picked may be gone already.
            if said.picked && !std::mem::replace(&mut self.printed, true) {
                let flags: Vec<String> = self.ticked.iter().flatten().flat_map(|name| [tokens::FLAG.to_string(), name.clone()]).collect();
                let (typed, words) = spot.words(&flags);
                choose::say_line(spot.tunnels, &PATH, typed, &words);
            }
            taking.question(told, stale.is_some())
        };
        let made = self.making.make(&change, |told| taking.statement(told), asks)?;
        let Some(made) = made else { return Ok(self.making.again()) };
        made.said(self.api, on, self.how.json, |did| change::done(taking.says(did).into_iter().chain(unused).collect())).map(Next::Done)
    }

    /// 對方為這條通道建的、會跟著失效的 token。由伺服器說：群組還讓對方當「管理」的話就照用，沒有要留下的事。它不讓取消的話，現在就說。
    /// None = 名單要重讀。
    /// The tokens they made for this tunnel that would end with it. That is the server's to say: while a group still makes them an ADMIN they
    /// go on working, and there is nothing to keep. When it won't have the share taken back, that is said right now. None = the lists have to be read again.
    fn ending(&mut self, on: &Tunnel, who: &Who) -> Result<Option<Vec<i64>>> {
        if who.tokens().is_empty() {
            return Ok(Some(Vec::new()));
        }
        let Some(told) = self.making.look(on, ts!("Asking Telepy who else it would change"), &[request(on, who, &[])])? else { return Ok(None) };
        match told.iter().find_map(Told::refused) {
            Some(no) => Err(change::refusal(self.api, on, no)),
            None => Ok(Some(told.iter().flat_map(|told| told.ends(&who.name)).collect())),
        }
    }
}

/// 指令（和選單）怎麼說的：名單重讀幾次都一樣。/ How the command (and the menus) said it: the same however often the lists are read.
struct Said<'a> {
    /// 我的名字。/ My name.
    me: &'a str,
    /// 這台 Telepy 的網址。/ This Telepy's address.
    server: &'a str,
    yes: bool,
    back_to_group: bool,
    /// 從選單選的，或勾過 token：一定要問一次。/ Picked from a menu, or tokens were ticked: it is asked about in any case.
    picked: bool,
    /// 要留下哪些 token 勾過了，不必再說怎麼寫。/ Which tokens to keep was ticked, so how to write that isn't said.
    ticked: bool,
    /// 留下哪幾把 token。/ The tokens that are kept.
    kept: Vec<i64>,
}

/// 要取消的這一份，照最後讀到的名單。/ The share that is taken back, by the lists read last.
struct Taking<'a> {
    spot: &'a Spot<'a>,
    said: &'a Said<'a>,
    /// 到現在為止有什麼。/ What they had until now.
    had: Access,
}

impl<'a> Taking<'a> {
    /// 沒有自己的可以取消，就說為什麼。/ With nothing of their own to take back it says why.
    fn of(spot: &'a Spot<'a>, said: &'a Said<'a>) -> Result<Taking<'a>> {
        let had = spot.who.own().and_then(Access::of);
        let taking = Taking { spot, said, had: had.clone().unwrap_or(Access::NOTHING) };
        if had.is_none() {
            bail!(taking.nothing_of_theirs());
        }
        Ok(taking)
    }

    /// 要說的全部，沒有縮短的。/ All there is to say, with nothing shortened.
    fn statement(&self, told: &Told) -> Statement {
        let left = self.left(told);
        let about = left.iter().flat_map(|left| std::iter::once(left.told(self.spot.who, self.spot.on)).chain(self.way_out(&left.out_of))).collect();
        let others = self.named(told, left.as_ref()).into_iter().chain(told.others(None)).chain(self.unaffected(left.as_ref())).collect();
        Statement { about, others, exactly: None, kept: told.kept() }
    }

    /// 點名的會怎麼變；跟現在一樣的不在伺服器的清單上，說照舊的是什麼。/ How the ones named change; what stays the same isn't on the server's list, so what it stays is said.
    fn named(&self, told: &Told, left: Option<&Left>) -> Vec<Line> {
        let named = told.named();
        if !named.is_empty() {
            return named;
        }
        let still = |left: &Left| (told.by_group(tr!("still {}", left.gives.in_short()), left.held), &self.spot.who.name);
        left.map(still).map(|(what, name)| tr!("{}: {what}", name).into()).into_iter().collect()
    }

    /// 做之前要先問什麼；不必問就是 None。`changed` = 說過的不算數了。/ What has to be asked first; None when nothing has. `changed` = what was said no longer counts.
    fn question(&self, told: &Told, changed: bool) -> Option<Question> {
        let (on, who) = (self.spot.on, self.spot.who);
        let person = who.kind == Kind::Person;
        let left = self.left(told);
        let others = told.others((person && !self.said.ticked).then_some(who.name.as_str()));
        // 以為收回了、其實還進得來（或之後又進得來）：只有寫了 `--back-to-group` 才算答應過，`--yes` 不算（腳本常常一律加它）。
        // Taken for gone while they still get in, or get in again later: only `--back-to-group` has agreed to that. `--yes` hasn't: scripts tend to add it everywhere.
        let let_in = left.is_some() && !self.said.back_to_group;
        let rest = !self.said.yes && (self.said.picked || changed || !others.is_empty());
        if !let_in && !rest {
            return None;
        }
        let named = || self.named(told, left.as_ref());
        let and_others = |what: String| if others.is_empty() { what } else { tr!("{what} Others change with it:") };
        let (heading, about) = match (&left, changed) {
            (_, true) => (change::changed_meanwhile().to_string(), named()),
            (Some(left), _) => (left.told(who, on), named()),
            (None, _) if person => (and_others(tr!("Without this share, {} can't use {} any more.", who.called(), on.name())), Vec::new()),
            (None, _) => (and_others(tr!("Without this share, nobody can use {} through {} any more.", on.name(), who.text())), if self.said.picked { named() } else { Vec::new() }),
        };
        let way_out = left.iter().flat_map(|left| self.way_out(&left.out_of));
        let ask = if left.is_some() { tr!("Let {} have what the group gives?", who.name) } else { tr!("Stop sharing {} with {}?", on.name(), who.text()) };
        let flag = match (let_in, rest) {
            (true, true) => "--back-to-group --yes",
            (true, false) => "--back-to-group",
            (false, _) => "--yes",
        };
        let rest = others.into_iter().chain(self.unaffected(left.as_ref())).collect();
        let kept = tokens::yours(who, &self.said.kept).filter(|_| changed);
        Some(Question { lines: std::iter::once(heading).chain(change::texts(about)).chain(kept).chain(way_out).chain(change::texts(rest)).collect(), ask, flag })
    }

    /// 收回自己的那一份之後，群組還給什麼，馬上的或之後才有的；None = 進不來了（取消的是群組的那一份時，沒有「對方」）。
    /// What a group still gives once their own is taken back, at once or only later; None = they are out (or it is a group's share, which has no such person).
    fn left<'t>(&self, told: &'t Told) -> Option<Left<'t>>
    where
        'a: 't,
    {
        let (on, who) = (self.spot.on, self.spot.who);
        let without = who.own().filter(|_| who.kind == Kind::Person)?.at("without_own");
        let change = told.change(&who.name);
        // 伺服器列得出每一刻的話，有東西的每一段都在這裡；不然只說得出一段。/ Where the server lists every moment, each stretch with something is here; else one can be told of.
        let every = change.and_then(|change| moments::held_after(change, None));
        let listed = every.is_some();
        let one = || {
            let (held, from) = match change {
                Some(change) if change.at("after").is_object() => (change.at("after"), None),
                // 現在進不來，之後又進得來：群組的那一份到那時候才開始。/ Out for now and in again later: what the group gives only begins then.
                Some(_) if without.at("from").is_string() => (without, without.at("from").as_str()),
                // 讀完名單之後才變成那樣，而沒有記號的名單（v2.52.0）看不出來：預覽自己寫著。/ It became so after the lists were read, which lists without a mark (v2.52.0) don't show: the preview has it.
                Some(change) if change.at("later").at("after").is_object() => (change.at("later").at("after"), change.at("later").at("from").as_str()),
                Some(_) => return Vec::new(),
                // 不在清單上：每一刻都跟現在一樣，群組給的就是這些。/ Not on the list: the same at every moment, so this is just what the group gives.
                None => (without, None),
            };
            vec![Stay { held, from, until: held.at("expires_at").as_str() }]
        };
        let mut every = every.unwrap_or_else(one).into_iter();
        let first = every.next()?;
        let groups = on.people.lets_in(&who.name, first.held.at("group_id").as_i64());
        let mut gives = first.gives()?;
        if !listed && groups.len() > 1 {
            gives.until = None;
        }
        let named = change.into_iter().flat_map(moments::groups_after).chain(first.held.at("group_id").as_i64());
        Some(Left { held: first.held, from: first.from, groups, gives, later: every.filter_map(|stay| stay.told(&on.people)).collect(), out_of: on.people.lets_in(&who.name, named) })
    }

    /// 怎麼讓對方完全進不來：從每一個給了對方這條通道的群組裡拿掉（只拿掉一個，下一個還是讓人進來），或整個群組都不分享。
    /// 是我的群組，就給拿掉對方的那個指令。
    /// How to keep them out for good: taken out of every group that gives them this tunnel (with one gone, the next still
    /// lets them in), or the tunnel not shared with that group at all. For a group of mine it is the command that takes them out.
    fn way_out(&self, groups: &[&Who]) -> Vec<String> {
        let (on, name) = (self.spot.on, self.spot.who.name.as_str());
        let owner = |g: &Who| g.share.as_ref().and_then(|share| share.at("owner").as_str()).map(str::to_string);
        let one = |g: &&Who| match owner(g) {
            _ if g.mine() => tr!("{} (yours)", g.text()),
            Some(owner) => tr!("{} ({owner} can do that)", g.text()),
            None => tr!("{} (an admin can do that)", g.text()),
        };
        let take_out = |g: &Who| format!("{} --remove {}", group::to_edit(&on.people, g), choose::shell_word(&on.people.written(self.spot.who)));
        let ways = match groups {
            [] => return Vec::new(),
            [only] if only.mine() => vec![tr!("To keep {name} out: {command}", command = take_out(only))],
            _ => {
                let list = groups.iter().map(one).collect::<Vec<_>>().join(ts!(", "));
                let mine = groups.iter().filter(|g| g.mine()).map(|g| tr!("Out of {group}: {command}", group = g.text(), command = take_out(g)));
                std::iter::once(tr!("To keep {name} out, take them out of {list}.")).chain(mine).collect()
            }
        };
        let whole = groups.iter().map(|g| tr!("Or stop sharing {} with the whole group: {}", on.name(), self.spot.command_for("rm", g)));
        ways.into_iter().chain(whole).collect()
    }

    /// 對方分享出去的不會跟著取消：說出來，不然會以為一起收回了。群組還讓對方當「管理」的話，那些照舊歸對方管，不必說。
    /// What they shared with others stays: told, or it would be taken for gone along with it. While a group still makes them an ADMIN those stay theirs to manage, and it goes without saying.
    fn unaffected(&self, left: Option<&Left>) -> Option<Line> {
        let (on, who) = (self.spot.on, self.spot.who);
        let admin = left.is_some_and(|left| left.from.is_none() && left.gives.permission == Permission::Admin);
        let theirs = |w: &&Who| w.own().is_some_and(|share| share.at("shared_by") == who.name.as_str() && share.at("owner") != who.name.as_str());
        let names: Vec<String> = on.people.all().iter().filter(theirs).map(Who::text).collect();
        (who.kind == Kind::Person && !admin && !names.is_empty()).then(|| Line::of(names, |names| tr!("{}: not affected ({} shared {} with them, and taking that back is a step of its own)", names, who.name, on.name())))
    }

    /// 做完了說的：第一句是結果，再來是還進得來的人、怎麼再分享一次、什麼不會跟著回來。問題裡剛說過的不再說。
    /// What is said once it is done: the result first, then who still gets in, how to share it again, what doesn't come back. What the question just told isn't repeated.
    fn says(&self, did: &Did) -> Vec<String> {
        let (on, who) = (self.spot.on, self.spot.who);
        // 還不會說拿掉幾把金鑰的伺服器：不知道。/ From a server that doesn't say yet how many keys went: not known.
        let keys = did.answer.at("device_keys_removed").as_u64().map(|n| usize::try_from(n).unwrap_or(usize::MAX));
        let left = self.left(&did.told);
        let out_now = || match keys {
            Some(0) => tr!("{} can't use {} any more: their connections through Telepy end", who.called(), on.name()),
            _ => tr!("{} can't use {} any more: their connections through Telepy end, and the keys Telepy put on the device for them come off", who.called(), on.name()),
        };
        let mut out = match (&left, who.kind) {
            (Some(left), _) => {
                let gone = left.from.map(|_| out_now());
                // 問過的話，之後的每一段和怎麼讓對方進不來都說過了。/ When it was asked, every later stretch and the way to keep them out were told there.
                let rest = if did.asked { Vec::new() } else { left.later.iter().cloned().chain(self.way_out(&left.out_of)).collect() };
                gone.into_iter().chain(std::iter::once(left.result(who, on))).chain(rest).collect()
            }
            (None, Kind::Group) => self.of_the_group(did),
            (None, Kind::Person) => vec![out_now()],
        };
        // 我自己也因此管不了它了的話，就沒有「再分享一次」。/ When that has taken it out of my own hands, there is no sharing it again.
        if did.told.after(self.said.me).is_none_or(|after| after.at("permission_type") == "admin") {
            out.extend(self.again(left.as_ref().is_some_and(|left| left.from.is_none())));
        }
        out.extend(keys.filter(|n| *n > 0).map(|n| tr!("Sharing it again doesn't bring back their {} on {}", noun::KEY.count(n), on.name())));
        out.extend(change::offline(&on.device.tunnel, &did.told, keys));
        out.extend(tokens::yours(who, &self.said.kept));
        out.extend(self.unaffected(left.as_ref()).filter(|_| !did.asked).map(|line| line.text));
        out
    }

    /// 怎麼再給一次一樣的：原本的權限、帳號和期限。暫時的不寫，寫了就變成一直給。/ How to give the same again: the permission, the accounts and the end there were. What was for a while is left out: written, it would be for good.
    fn again(&self, left: bool) -> Vec<String> {
        let (on, spot) = (self.spot.on, self.spot);
        if on.people.less_only {
            return vec![ts!("You can't share it again yourself: sharing is turned off for your account").to_string()];
        }
        // 別人自己的群組，只有對方能分享給它。/ Somebody else's own group: only they can share with it.
        let theirs = spot.who.share.as_ref().filter(|share| spot.who.kind == Kind::Group && share.at("mine") != true).and_then(|share| share.at("owner").as_str());
        if let Some(owner) = theirs {
            return vec![tr!("Only {owner} can share it with that group again")];
        }
        if on.asks_first() {
            return vec![tr!("To share it again, in the web app: {}", on.page(self.said.server))];
        }
        let flags = self.had.flags(&chrono::Local).into_iter().map(|w| choose::shell_word(&w));
        let command = std::iter::once(spot.command("add")).chain(flags).collect::<Vec<_>>().join(" ");
        let first = if left { tr!("With settings of their own again: {command}") } else { tr!("To share it again: {command}") };
        let raised = self.had.raised.as_ref().map(|_| access::level(self.had.permission).to_string());
        let accounts = self.had.accounts.iter().filter(|(_, until)| until.is_some()).map(|(name, _)| name.clone());
        let short: Vec<String> = raised.into_iter().chain(accounts).collect();
        let left_out = (!short.is_empty()).then(|| tr!("Left out there, as it was only for a while: {}", short.join(ts!(", "))));
        std::iter::once(first).chain(left_out).collect()
    }

    /// 取消給一個群組的：幾個人不能再用，誰還能用、為什麼（有自己的設定，或在別的群組裡）。
    /// No longer shared with a group: how many can't use it any more, and who still can and why (settings of their own, or another group).
    fn of_the_group(&self, did: &Did) -> Vec<String> {
        let (on, who, told) = (self.spot.on, self.spot.who, &did.told);
        let members = who.share.as_ref().map(|share| share.at("member_names").clone()).unwrap_or_default();
        let mut lost: Vec<String> = Vec::new();
        // 為什麼還能用，和是哪些人。/ Why they still can, and who that is.
        let mut still: Vec<(Still, Vec<String>)> = Vec::new();
        for name in members.as_array().into_iter().flatten().filter_map(Value::as_str) {
            let why = match told.after(name) {
                Some(held) if held.is_object() => self.still(&did.answer, name, held.at("group_id").as_i64()),
                Some(_) => {
                    lost.push(if name == self.said.me { ts!("you").to_string() } else { name.to_string() });
                    continue;
                }
                // 沒變的：有自己的設定，或別的群組給一樣的。擁有者和我自己不在名單上，不必說。
                // Unchanged: settings of their own, or another group that gives the same. The owner and I are not on the list, and go without saying.
                None => match on.people.all().iter().find(|w| w.kind == Kind::Person && w.name == name).and_then(|w| w.share.as_ref()) {
                    Some(share) => self.still(&did.answer, name, share.at("via_group").at("group_id").as_i64()),
                    None => continue,
                },
            };
            match still.iter_mut().find(|(had, _)| *had == why) {
                Some((_, names)) => names.push(name.to_string()),
                None => still.push((why, vec![name.to_string()])),
            }
        }
        let gone = if lost.is_empty() {
            tr!("{} is no longer shared with {}. Nobody had it only through that group", on.name(), who.text())
        } else {
            tr!("{} is no longer shared with {}: {} can't use it any more ({})", on.name(), who.text(), ui::count(lost.len(), noun::PERSON), change::several(&lost))
        };
        let why = |(why, names): (Still, Vec<String>)| match why {
            Still::Own => tr!("Still able to use it, with settings of their own: {}", change::several(&names)),
            Still::Through(groups) => tr!("Still able to use it through {}: {}", groups.join(ts!(", ")), change::several(&names)),
            Still::Unknown => tr!("Still able to use it: {}", change::several(&names)),
        };
        std::iter::once(gone).chain(still.into_iter().map(why)).collect()
    }

    /// 群組的分享拿掉之後，這個人為什麼還能用。`through` = 名單或伺服器說的是哪個群組（None = 自己的設定）；就是拿掉的這一個的話，
    /// 是還在的那幾個給了一樣的。還算不算數看伺服器回的（`answer`）：建群組的人也是靠拿掉的那一個才管得了這條通道的話，他的群組就跟著暫停了。
    /// Why this person can still use it with the group's share gone. `through` = the group the list or the server names (None = settings of their own); when that is the very one taken away, those that are left give the same.
    /// Which of them still count is the server's to say (`answer`): with a maker who managed the tunnel only through the one that went, their own group is paused along with it.
    fn still(&self, answer: &Value, name: &str, through: Option<i64>) -> Still {
        let (on, gone) = (self.spot.on, self.spot.who.id);
        let Some(id) = through else { return Still::Own };
        let counts = |g: &&Who| answer.at("shares").as_array().is_none_or(|shares| shares.iter().any(|share| share.at("group_id") == g.id && share.at("active") != false));
        let left = on.people.lets_in(name, Some(id)).into_iter().filter(|g| g.id != gone && (id == gone || g.id == id)).filter(counts);
        match left.map(Who::text).collect::<Vec<_>>() {
            none if none.is_empty() => Still::Unknown,
            some => Still::Through(some),
        }
    }

    /// 沒有自己的可以取消：根本沒分享，或只經由群組。/ Nothing of their own to take back: not shared at all, or only through a group.
    fn nothing_of_theirs(&self) -> String {
        let (on, who) = (self.spot.on, self.spot.who);
        let Some(group) = who.through() else {
            return tr!("{} isn't shared with {}, so there is nothing to take back.", on.name(), who.called());
        };
        let named = who.share.iter().flat_map(moments::groups_of);
        let what = tr!("{} has {} only through group:{group}, so there are no settings of their own to take back.", who.called(), on.name());
        std::iter::once(what).chain(self.way_out(&on.people.lets_in(&who.name, named))).collect::<Vec<_>>().join("\n  ")
    }
}

/// 一個群組的分享拿掉之後，為什麼還能用。/ Why somebody can still use it once a group's share is gone.
#[derive(PartialEq)]
enum Still {
    Own,
    Through(Vec<String>),
    /// 名單上看不出來是經由哪一個。/ The lists don't show through which one.
    Unknown,
}

/// 收回自己的那一份之後，還經由群組有的。/ What still comes through a group once their own is taken back.
struct Left<'t> {
    /// 伺服器寫的那一份。/ As the server writes it.
    held: &'t Value,
    /// 從什麼時候起；None = 馬上。/ From when on; None = at once.
    from: Option<&'t str>,
    /// 那時候讓對方進得來的那幾個群組。/ The groups that let them in at that time.
    groups: Vec<&'t Who>,
    /// 給什麼、到什麼時候。好幾個群組的話，到什麼時候要看到時候剩下哪一個：伺服器沒有列出每一刻的話看不出來，就不說。
    /// What is given and until when. With several groups the end depends on which of them is left by then: where the server doesn't list every moment that doesn't show, and isn't said.
    gives: Access,
    /// 那之後又不一樣的每一段，各一句。/ Every stretch after it in which that is another, a sentence each.
    later: Vec<String>,
    /// 要讓對方進不來，得拿掉的每一個群組：之後才讓人進來的也算。/ Every group that has to go to keep them out: those that let them in only later as well.
    out_of: Vec<&'t Who>,
}

impl Left<'_> {
    /// 是哪個群組，好幾個的話是哪幾個。/ Which group it is, or which ones.
    fn through(&self) -> String {
        let names: Vec<String> = self.groups.iter().map(|g| g.text()).collect();
        // 兩份名單之間剛改過：至少說得出伺服器寫的那一個。/ Changed between the two lists: the one the server names at least.
        if names.is_empty() { format!("group:{}", s(self.held, "group")) } else { names.join(ts!(", ")) }
    }

    fn when(&self) -> Option<String> {
        self.from.map(|from| access::short_moment(from, access::MINUTES))
    }

    /// 問的時候：對方沒有自己的設定也還進得來。/ On asking: without settings of their own they get in all the same.
    fn told(&self, who: &Who, on: &Tunnel) -> String {
        let (called, name, groups) = (who.called(), on.name(), self.through());
        match self.when() {
            None => tr!("{called} is in {groups} as well. Without settings of their own they still get into {name}, with what the group gives:"),
            // 給什麼一定要在這裡說：不比現在多的，伺服器不寫在那個人的那一行裡。/ What it gives has to be said here: when it is no more than now the server doesn't write it into that person's line.
            Some(when) => {
                let what = self.gives.in_full();
                tr!("{called} is in {groups} as well. Without settings of their own they are out for now, and get into {name} again from {when} on, with what the group gives ({what}):")
            }
        }
    }

    /// 做完之後。/ Once it is done.
    fn result(&self, who: &Who, on: &Tunnel) -> String {
        let (called, name, groups, has) = (who.called(), on.name(), self.through(), self.gives.in_full());
        match self.when() {
            None => tr!("{called} still gets into {name}, through {groups}: {has}"),
            Some(when) => tr!("From {when} on {called} gets into {name} again, through {groups}: {has}"),
        }
    }
}

fn request(on: &Tunnel, who: &Who, kept: &[i64]) -> Request {
    let path = match who.kind {
        Kind::Group => format!("{}/{}", list::group_shares(&on.id()), who.share.as_ref().map(id_text).unwrap_or_default()),
        Kind::Person => {
            // 群組給得更多時，伺服器要說好才做：這裡一定先問過了。/ When a group gives more the server wants that agreed to: here it always has been asked about.
            let kept = kept.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            let kept = if kept.is_empty() { kept } else { format!("&keep_machine_tokens={kept}") };
            format!("/tunnels/unshare/{}/{}?back_to_group=true{kept}", on.id(), who.id)
        }
    };
    Request { method: Method::DELETE, path, body: None }
}

#[cfg(test)]
mod tests {
    use super::super::who::People;
    use super::*;
    use crate::lang::{Lang, Speaking};

    const LATER: &str = "2126-12-25T10:40:00Z";

    fn account(name: &str, until: Option<&str>) -> Value {
        json!({ "id": 11, "username": name, "until": until })
    }

    /// 名單上的一個人；`more` = 跟一般不同的欄位。/ Somebody on the list; `more` = the fields that differ from the usual.
    fn person(id: i64, name: &str, level: &str, accounts: Vec<Value>, more: Value) -> Value {
        let mut v = json!({ "id": id, "username": name, "email": format!("{name}@example.com"), "permission_type": level, "allowed_target_usernames": accounts, "via_group": null, "expires_at": null, "without_own": null, "shared_by": "me" });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    }

    fn through(share: i64, id: i64, name: &str) -> Value {
        json!({ "via_group": { "group_share_id": share, "group_id": id, "name": name }, "shared_by": null })
    }

    /// 分享給一個群組的；alice 的群組暫停中：alice 已經不是「管理」。/ What is shared with a group; that of alice's group is paused, as alice is no longer an ADMIN.
    fn share(id: i64, group: i64, name: &str, level: &str, owner: Option<&str>, members: &[&str]) -> Value {
        let (kind, active) = (if owner.is_some() { "personal" } else { "org" }, owner != Some("alice"));
        json!({ "id": id, "group_id": group, "name": name, "permission_type": level, "expires_at": null, "kind": kind, "owner": owner, "mine": owner == Some("me"), "active": active, "member_names": members, "members": members.len(), "shared_by": owner.unwrap_or("carol"), "allowed_target_usernames": [account("pi", None)] })
    }

    fn tunnel(health: &str, asks_first: bool, shared: Vec<Value>, shares: Vec<Value>) -> Tunnel {
        let groups = json!({ "shares": shares, "groups": [{ "id": 12, "name": "ops", "members": 4, "kind": "org" }, { "id": 14, "name": "crew", "members": 2, "kind": "personal" }] });
        let people = People::of(&json!({ "users": shared }), &json!({ "users": [{ "id": 10, "username": "ivan", "email": "" }] }), &groups, "me", "owner");
        Tunnel { device: Device::of(&json!({ "id": 7, "host_friendly_name": "nas", "health": health, "require_step_up": asks_first })), people, accounts: vec![(11, "pi".into()), (12, "root".into())], state: None }
    }

    /// alice 自己有（檢視，pi），還有一個群組 old-team（bob、frank、ivan），給它的暫停中。carol 是「管理」，建了一把 token、分享給
    /// bob 和群組 ops，還有自己的群組 night-shift（dave、erin）。bob 自己有，也在 ops 裡（管理）。frank 自己有，ops 之外還在我的
    /// 群組 crew 裡，照群組的跟現在一樣。grace 的有期限，另有暫時的。
    /// alice has her own (view, pi), and a group old-team (bob, frank, ivan) whose share is paused. carol is an ADMIN who made a
    /// token, shared it with bob and the group ops, and has a group night-shift of her own (dave, erin). bob has his own and is
    /// in ops (ADMIN) too. frank has his own, is in crew, a group of mine, and in ops, which gives him the same. grace has an
    /// end, and more that is only for a while.
    fn nas(health: &str, asks_first: bool) -> Tunnel {
        let shared = vec![
            person(2, "alice", "view", vec![account("pi", None)], json!({})),
            person(3, "bob", "view", vec![], json!({ "without_own": ops("admin", &[]), "shared_by": "carol" })),
            person(4, "carol", "admin", vec![account("pi", None)], json!({ "machine_tokens": [{ "id": 1, "name": "deploy-bot" }] })),
            person(5, "dave", "view", vec![account("pi", None)], through(32, 13, "night-shift")),
            person(6, "erin", "view", vec![account("pi", None)], through(32, 13, "night-shift")),
            person(7, "frank", "edit", vec![account("pi", None)], json!({ "without_own": ops("edit", &["pi"]) })),
            person(8, "grace", "admin", vec![account("pi", None), account("root", Some(LATER))], json!({ "base_permission": "edit", "permission_until": LATER, "expires_at": LATER })),
            person(9, "heidi", "admin", vec![], through(31, 12, "ops")),
        ];
        let shares = vec![
            share(31, 12, "ops", "admin", None, &["bob", "frank", "heidi", "owner"]),
            share(32, 13, "night-shift", "view", Some("carol"), &["dave", "erin"]),
            share(33, 14, "crew", "view", Some("me"), &["frank", "me"]),
            share(34, 15, "old-team", "view", Some("alice"), &["bob", "frank", "ivan"]),
        ];
        tunnel(health, asks_first, shared, shares)
    }

    /// 群組 ops 給的。/ What the group ops gives.
    fn ops(level: &str, accounts: &[&str]) -> Value {
        json!({ "permission_type": level, "every_account": level == "admin", "accounts": accounts, "expires_at": null, "group": "ops", "group_id": 12, "personal": false, "owner": null })
    }

    fn own(level: &str, accounts: &[&str]) -> Value {
        json!({ "permission_type": level, "every_account": level == "admin", "accounts": accounts, "expires_at": null, "group": null, "group_id": null, "personal": false, "owner": null })
    }

    fn shift() -> Value {
        json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"], "expires_at": null, "group": "night-shift", "group_id": 13, "personal": true, "owner": "carol" })
    }

    /// 這個人從什麼變成什麼；`named` = 指令上點了名的。/ This person goes from one to the other; `named` = named by the command.
    fn moves(name: &str, named: bool, before: Value, after: Value) -> Value {
        json!({ "tunnel": { "id": 7, "name": "nas" }, "person": { "id": 1, "username": name, "email": "" }, "group": null, "named": named, "more": false, "before": before, "after": after, "later": null, "until": null })
    }

    fn told(changes: Vec<Value>, tokens: Value) -> Told {
        told_among(Vec::new(), changes, tokens)
    }

    /// `twins` = 名稱跟別的群組一樣的那幾個。/ `twins` = the groups that share their name with another.
    fn told_among(twins: Vec<i64>, changes: Vec<Value>, tokens: Value) -> Told {
        Told::answered(json!({ "dry_run": true, "seen": "9f", "changes": changes, "tokens": tokens, "refused": null }), "me", twins).unwrap()
    }

    fn lines(all: &[&str]) -> Vec<String> {
        all.iter().map(|l| l.to_string()).collect()
    }

    fn said(how: &str) -> Said<'static> {
        let says = |word: &str| how.split(' ').any(|w| w == word);
        Said { me: "me", server: "https://t.example", yes: says("yes"), back_to_group: says("back"), picked: says("picked"), ticked: says("ticked"), kept: if says("kept") { vec![1] } else { Vec::new() } }
    }

    fn taking<'a>(spot: &'a Spot<'a>, said: &'a Said<'a>) -> Taking<'a> {
        Taking::of(spot, said).unwrap()
    }

    /// 什麼時候先問、問什麼。只動到點名的直接做；從選單選的、會動到別人的問一次；照群組的還進得來時，`--yes` 不算答應，要 `--back-to-group`。
    /// When it asks first, and what. Reaching only the ones named it is just done; picked from a menu or reaching others it
    /// asks once; and where a group still lets them in, `--yes` is no agreement: that takes `--back-to-group`.
    #[test]
    fn what_is_asked_before_a_share_is_taken_back() {
        let _said = Speaking::now(Lang::En);
        let on = nas("online", false);
        let tunnels = [on.device.tunnel.clone()];
        let (none, pi) = (Value::Null, own("view", &["pi"]));
        let token = json!([{ "id": 1, "name": "deploy-bot", "made_by": "carol", "tunnel_id": 7, "keep": false }]);
        let alice = || vec![moves("alice", true, pi.clone(), none.clone())];
        let carol = || vec![moves("carol", true, own("admin", &[]), none.clone()), moves("dave", false, shift(), none.clone()), moves("erin", false, shift(), none.clone())];
        let bob = || vec![moves("bob", true, own("view", &[]), ops("admin", &[]))];
        let team = || vec![moves("dave", true, shift(), none.clone()), moves("erin", true, shift(), none.clone())];
        let stop = |who: &str| format!("Stop sharing nas with {who}?");
        let gone = |who: &str| format!("Without this share, {who} ({who}@example.com) can't use nas any more.");
        let shares = "bob, group:ops: not affected (carol shared nas with them, and taking that back is a step of its own)";
        let lost = "dave, erin: view, pi → no access (in group:night-shift, which carol made)";
        let bobs = [
            "bob (bob@example.com) is in group:ops as well. Without settings of their own they still get into nas, with what the group gives:",
            "bob: view, can't sign in → admin, every account (in group:ops)",
            "To keep bob out, take them out of group:ops (an admin can do that).",
            "Or stop sharing nas with the whole group: telepy share rm nas group:ops",
        ];
        let changed = "Somebody changed this just now, so nothing was done yet. What it would do by now:";
        let cases: Vec<(&str, &str, &str, Told, bool, Option<(Vec<String>, String, &str)>)> = vec![
            ("only the one named", "alice", "", told(alice(), json!([])), false, None),
            ("picked from a menu", "alice", "picked", told(alice(), json!([])), false, Some((vec![gone("alice")], stop("alice"), "--yes"))),
            (
                "others too, and a token",
                "carol",
                "",
                told(carol(), token.clone()),
                false,
                Some((lines(&[&format!("{} Others change with it:", gone("carol")), lost, "token deploy-bot: stops working (carol made it; to keep it: --keep-token deploy-bot)", shares]), stop("carol"), "--yes")),
            ),
            // 勾過要留下哪些了：不再說怎麼寫。/ Which to keep was ticked already: how to write it isn't said again.
            ("the token wasn't ticked", "carol", "picked ticked", told(vec![], token.clone()), false, Some((lines(&[&format!("{} Others change with it:", gone("carol")), "token deploy-bot: stops working (carol made it)", shares]), stop("carol"), "--yes"))),
            ("others too, and told not to ask", "carol", "yes", told(carol(), token.clone()), false, None),
            ("changed in between", "alice", "", told(alice(), json!([])), true, Some((lines(&[changed, "alice: view, pi → no access"]), stop("alice"), "--yes"))),
            // 整份再說一次：說好要留下的 token 也在裡面。/ All of it is told again, the tokens that are to be kept included.
            (
                "changed in between, with a token to be kept",
                "carol",
                "picked ticked kept",
                told(vec![moves("carol", true, own("admin", &[]), none.clone())], json!([{ "id": 1, "name": "deploy-bot", "made_by": "carol", "tunnel_id": 7, "keep": true }])),
                true,
                Some((lines(&[changed, "carol: admin, every account → no access", "Kept, and yours from now on: token deploy-bot", shares]), stop("carol"), "--yes")),
            ),
            // 剛勾好、什麼都沒變：不必再說一次。/ Just ticked, and nothing has changed since: it isn't said again.
            (
                "a token to be kept, just ticked",
                "carol",
                "picked ticked kept",
                told(vec![moves("carol", true, own("admin", &[]), none.clone())], json!([{ "id": 1, "name": "deploy-bot", "made_by": "carol", "tunnel_id": 7, "keep": true }])),
                false,
                Some((lines(&[&gone("carol"), shares]), stop("carol"), "--yes")),
            ),
            // 還進得來。/ Still let in.
            ("a group lets them in", "bob", "", told(bob(), json!([])), false, Some((lines(&bobs), "Let bob have what the group gives?".into(), "--back-to-group"))),
            ("a group lets them in, and --yes", "bob", "yes", told(bob(), json!([])), false, Some((lines(&bobs), "Let bob have what the group gives?".into(), "--back-to-group"))),
            ("a group lets them in, and that was said", "bob", "back", told(bob(), json!([])), false, None),
            ("that was said, but it was picked", "bob", "back picked", told(bob(), json!([])), false, Some((lines(&bobs), "Let bob have what the group gives?".into(), "--yes"))),
            (
                "a group lets them in, and others lose it",
                "bob",
                "",
                told(bob().into_iter().chain([moves("dave", false, shift(), none.clone())]).collect(), json!([])),
                false,
                Some((lines(&[&bobs[..], &["dave: view, pi → no access (in group:night-shift, which carol made)"]].concat()), "Let bob have what the group gives?".into(), "--back-to-group --yes")),
            ),
            (
                "it was changed in between, and a group lets them in",
                "bob",
                "",
                told(bob(), json!([])),
                true,
                Some((lines(&[&[changed], &bobs[1..]].concat()), "Let bob have what the group gives?".into(), "--back-to-group --yes")),
            ),
            // 跟現在一樣：伺服器的清單上沒有他，照樣要說。在兩個群組裡，兩個都要拿掉。/ The same as now: the server's list doesn't have him, and it is told all the same. In two groups, both have to go.
            (
                "a group gives the same",
                "frank",
                "",
                told(vec![], json!([])),
                false,
                Some((
                    lines(&[
                        "frank (frank@example.com) is in group:ops, group:crew as well. Without settings of their own they still get into nas, with what the group gives:",
                        "frank: still edit, pi (in group:ops)",
                        "To keep frank out, take them out of group:ops (an admin can do that), group:crew (yours).",
                        "Out of group:crew: telepy share group edit crew --remove frank",
                        "Or stop sharing nas with the whole group: telepy share rm nas group:ops",
                        "Or stop sharing nas with the whole group: telepy share rm nas group:crew",
                    ]),
                    "Let frank have what the group gives?".into(),
                    "--back-to-group",
                )),
            ),
            // 名單上還沒有的那個群組，伺服器說了就算；自己的還在別處的不必提。/ A group the list doesn't have them in yet counts when the server names it; what they shared with others isn't brought up while they stay.
            (
                "a group they were put in just now",
                "carol",
                "",
                told(vec![moves("carol", true, own("admin", &[]), ops("admin", &[]))], json!([])),
                false,
                Some((
                    lines(&[
                        "carol (carol@example.com) is in group:ops as well. Without settings of their own they still get into nas, with what the group gives:",
                        "carol: still admin, every account (in group:ops)",
                        "To keep carol out, take them out of group:ops (an admin can do that).",
                        "Or stop sharing nas with the whole group: telepy share rm nas group:ops",
                    ]),
                    "Let carol have what the group gives?".into(),
                    "--back-to-group",
                )),
            ),
            // 群組給的不到「管理」：對方分享出去的不再歸對方管，要說還在。/ The group gives less than ADMIN: what they shared is no longer theirs to manage, and it is told that it stays.
            (
                "a group gives them less, and what they shared stays",
                "carol",
                "back",
                told(vec![moves("carol", true, own("admin", &[]), ops("view", &["pi"])), moves("dave", false, shift(), none.clone())], json!([])),
                false,
                Some((
                    lines(&[
                        "carol (carol@example.com) is in group:ops as well. Without settings of their own they still get into nas, with what the group gives:",
                        "carol: admin, every account → view, pi (in group:ops)",
                        "To keep carol out, take them out of group:ops (an admin can do that).",
                        "Or stop sharing nas with the whole group: telepy share rm nas group:ops",
                        "dave: view, pi → no access (in group:night-shift, which carol made)",
                        shares,
                    ]),
                    "Let carol have what the group gives?".into(),
                    "--yes",
                )),
            ),
            // 群組：寫了它就等於寫了裡面的人。/ A group: naming it names the people in it.
            ("a group", "group:night-shift", "", told(team(), json!([])), false, None),
            (
                "a group, picked from a menu",
                "group:night-shift",
                "picked",
                told(team(), json!([])),
                false,
                Some((lines(&["Without this share, nobody can use nas through group:night-shift any more.", lost]), stop("group:night-shift"), "--yes")),
            ),
            (
                "a group I am in",
                "group:crew",
                "",
                told(vec![moves("me", true, own("admin", &[]), none.clone())], json!([])),
                false,
                Some((lines(&["Without this share, nobody can use nas through group:crew any more. Others change with it:", "you: admin, every account → no access"]), stop("group:crew"), "--yes")),
            ),
        ];
        for (what, who, how, told, changed, want) in cases {
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
            let got = taking(&spot, &said(how)).question(&told, changed).map(|q| (q.lines, q.ask, q.flag));
            assert_eq!(got, want, "{what}");
        }
    }

    /// 名單重讀之後，說過的還算不算數：點名的、照群組的、別人、不受影響的和留下的 token，有一樣不同就要從頭說。
    /// Whether what was said still counts once the lists are read again: when any of it differs (the one named, what a group gives, others, who isn't affected, the tokens kept), all of it is told again.
    #[test]
    fn what_was_said_counts_while_all_of_it_is_the_same() {
        let _said = Speaking::now(Lang::En);
        let none = Value::Null;
        let now = || nas("online", false);
        let crowd = |last: &str| ["a", "b", "c", "d", "e", "f", last].map(|name| moves(name, false, shift(), none.clone())).to_vec();
        let bob = |gives: Value| vec![moves("bob", true, own("view", &[]), gives)];
        let admin = || ops("admin", &[]);
        // 同一條通道，名單上有一處不同。/ The same tunnel with one thing on its lists that differs.
        let but = |what: &str, name: &str| {
            let mut shared = vec![person(3, "bob", "view", vec![], json!({ "without_own": admin(), "shared_by": "carol" })), person(4, "carol", "admin", vec![], json!({}))];
            let mut shares = vec![share(31, 12, "ops", "admin", None, &["bob"])];
            match what {
                "one more they shared with" => shared.push(person(5, name, "view", vec![], json!({ "shared_by": "carol" }))),
                "one more group" => shares.push(share(33, 14, name, "view", Some("me"), &["bob"])),
                "somebody's group" => shares = vec![share(31, 12, "ops", "admin", Some(name), &["bob"])],
                _ => {}
            }
            tunnel("online", false, shared, shares)
        };
        let token = |keep: bool| json!([{ "id": 1, "name": "deploy-bot", "made_by": "carol", "tunnel_id": 7, "keep": keep }]);
        let carol = |tokens: Value| told(vec![moves("carol", true, own("admin", &[]), none.clone())], tokens);
        let empty = || json!([]);
        // (情況, 誰, 說的時候, 之後, 還算不算數) / (the case, who, as it was said, by then, whether it still counts)
        for (what, who, (on, was), (on_then, is), same) in [
            ("nothing changed", "bob", (now(), told(bob(admin()), empty())), (now(), told(bob(admin()), empty())), true),
            ("the group gives something else", "bob", (now(), told(bob(admin()), empty())), (now(), told(bob(ops("view", &["pi"])), empty())), false),
            ("another group lets them in as well", "bob", (but("", ""), told(bob(admin()), empty())), (but("one more group", "crew"), told(bob(admin()), empty())), false),
            // 叫同一個名字、別人建的群組：說的「誰可以把對方拿掉」不一樣了。/ A group by the same name that somebody made: who can take them out of it is another now.
            ("a group by that name, made by somebody", "bob", (but("", ""), told(bob(admin()), empty())), (but("somebody's group", "dave"), told(bob(admin()), empty())), false),
            ("the group gives the same, in the end", "frank", (now(), told(vec![], empty())), (now(), told(vec![moves("frank", true, own("edit", &["pi"]), ops("edit", &[]))], empty())), false),
            ("somebody else loses it", "bob", (now(), told(bob(admin()), empty())), (now(), told([bob(admin()), vec![moves("dave", false, shift(), none.clone())]].concat(), empty())), false),
            // 太長而沒有寫出來的名字也算。/ A name that was left out of a long line counts too.
            ("another of many", "alice", (now(), told(crowd("g"), empty())), (now(), told(crowd("h"), empty())), false),
            ("the same many", "alice", (now(), told(crowd("g"), empty())), (now(), told(crowd("g"), empty())), true),
            ("they shared it with one more", "carol", (but("", ""), carol(empty())), (but("one more they shared with", "erin"), carol(empty())), false),
            ("the token is kept", "carol", (now(), carol(token(true))), (now(), carol(token(true))), true),
            ("the token isn't kept any more", "carol", (now(), carol(token(true))), (now(), carol(token(false))), false),
            ("there is no token to keep any more", "carol", (now(), carol(token(true))), (now(), carol(empty())), false),
        ] {
            let of = |on: &Tunnel, told: &Told| {
                let tunnels = [on.device.tunnel.clone()];
                let spot = Spot { tunnels: &tunnels, on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
                taking(&spot, &said("")).statement(told)
            };
            assert_eq!(of(&on, &was).same(&of(&on_then, &is)), same, "{what}");
        }
    }

    /// 兩句話接在一起時，照那個語言的寫法：中文、日文的句號後面沒有空白。/ Two sentences on one line are joined the way the language does it: Chinese and Japanese put no blank after a full stop.
    #[test]
    fn the_question_has_no_blank_after_a_chinese_or_japanese_full_stop() {
        let on = nas("online", false);
        let tunnels = [on.device.tunnel.clone()];
        let who = on.people.all().iter().find(|w| w.name == "carol").unwrap();
        let spot = Spot { tunnels: &tunnels, on: &on, who, typed: (None, None) };
        let tokens = json!([{ "id": 1, "name": "deploy-bot", "made_by": "carol", "tunnel_id": 7, "keep": false }]);
        for lang in [Lang::ZhTw, Lang::Ja] {
            let _said = Speaking::now(lang);
            let question = taking(&spot, &said("")).question(&told(vec![], tokens.clone()), false).unwrap();
            let heading = &question.lines[0];
            assert!(heading.contains('。') && !heading.contains("。 ") && heading.ends_with('：'), "{lang:?}: {heading}");
        }
    }

    /// 做完說什麼：誰進不來了、照群組的還有什麼、怎麼再分享一次、什麼不會跟著回來。問過的那幾行不再說一次。
    /// What is said once it is done: who is out, what a group still gives, how to share it again, what doesn't come back with that. What the question told already isn't said twice.
    #[test]
    fn what_is_said_once_a_share_is_taken_back() {
        let _said = Speaking::now(Lang::En);
        let end = until::written(table::parse_iso(LATER).unwrap(), &chrono::Local);
        let none = Value::Null;
        let out = |who: &str, before: Value| told(vec![moves(who, true, before, none.clone())], json!([]));
        let bye = |who: &str| format!("{who} ({who}@example.com) can't use nas any more: their connections through Telepy end, and the keys Telepy put on the device for them come off");
        let bye_no_keys = |who: &str| format!("{who} ({who}@example.com) can't use nas any more: their connections through Telepy end");
        let again = "To share it again: telepy share add nas alice --account pi";
        let team = told(vec![moves("dave", true, shift(), none.clone()), moves("erin", true, shift(), ops("admin", &[]))], json!([]));
        // 群組自己的那一筆，說的是之後加入的人：沒有誰因此進不來。/ A group's own entry is about whoever joins later: nobody is out because of it.
        let mut later = moves("", true, own("view", &["pi"]), none.clone());
        later["person"] = none.clone();
        later["group"] = json!({ "id": 14, "name": "crew" });
        // (情況, 裝置, 要先確認, 誰, 指令, 清單, 伺服器說拿掉幾把金鑰, 問過, 說什麼) / (the case, the device, whether it asks to confirm, who, the command, the list, how many keys the server says went, whether it was asked, what is said)
        let cases = vec![
            ("out", "online", false, "alice", "", out("alice", own("view", &["pi"])), json!(2), false, lines(&[&bye("alice"), again, "Sharing it again doesn't bring back their 2 keys on nas"])),
            ("out, without a key", "offline", false, "alice", "", out("alice", own("view", &["pi"])), json!(0), false, lines(&[&bye_no_keys("alice"), again])),
            (
                "out, the device is away",
                "offline",
                false,
                "alice",
                "",
                out("alice", own("view", &["pi"])),
                json!(1),
                false,
                lines(&[&bye("alice"), again, "Sharing it again doesn't bring back their 1 key on nas", "nas is offline: the keys come off once it is back"]),
            ),
            // 還不會說有幾把的伺服器。/ A server that doesn't say how many yet.
            ("an older server", "offline", false, "alice", "", out("alice", own("view", &["pi"])), none.clone(), false, lines(&[&bye("alice"), again, "nas is offline: the keys come off once it is back"])),
            ("it asks to confirm", "online", true, "alice", "", out("alice", own("view", &["pi"])), json!(0), false, lines(&[&bye_no_keys("alice"), "To share it again, in the web app: https://t.example/tunnels/7?tab=access"])),
            (
                "some of it was for a while",
                "online",
                false,
                "grace",
                "",
                out("grace", own("admin", &[])),
                json!(0),
                false,
                lines(&[&bye_no_keys("grace"), &format!("To share it again: telepy share add nas grace --permission edit --account pi --until {end}"), "Left out there, as it was only for a while: admin, root"]),
            ),
            (
                "a token is kept, and it was asked",
                "online",
                false,
                "carol",
                "kept",
                out("carol", own("admin", &[])),
                json!(0),
                true,
                lines(&[&bye_no_keys("carol"), "To share it again: telepy share add nas carol --permission admin", "Kept, and yours from now on: token deploy-bot"]),
            ),
            (
                "what they shared stays, and nobody was asked",
                "online",
                false,
                "carol",
                "",
                out("carol", own("admin", &[])),
                json!(0),
                false,
                lines(&[&bye_no_keys("carol"), "To share it again: telepy share add nas carol --permission admin", "bob, group:ops: not affected (carol shared nas with them, and taking that back is a step of its own)"]),
            ),
            // 問的時候說過了。/ It was told on asking.
            (
                "what they shared stays, which was told on asking",
                "online",
                false,
                "carol",
                "",
                out("carol", own("admin", &[])),
                json!(0),
                true,
                lines(&[&bye_no_keys("carol"), "To share it again: telepy share add nas carol --permission admin"]),
            ),
            // 照群組的還進得來。/ A group still lets them in.
            (
                "back to the group",
                "offline",
                false,
                "bob",
                "back",
                told(vec![moves("bob", true, own("view", &[]), ops("admin", &[]))], json!([])),
                json!(0),
                false,
                lines(&[
                    "bob (bob@example.com) still gets into nas, through group:ops: admin, every account",
                    "To keep bob out, take them out of group:ops (an admin can do that).",
                    "Or stop sharing nas with the whole group: telepy share rm nas group:ops",
                    "With settings of their own again: telepy share add nas bob --no-accounts",
                ]),
            ),
            // 群組給的帳號比較少：多出來的那幾把一樣要拿掉，伺服器數的只有完全進不來的人。/ The group gives fewer accounts: the keys of the others come off all the same, while the server counts only those who are out altogether.
            (
                "back to a group that gives less",
                "offline",
                false,
                "frank",
                "",
                told(vec![moves("frank", true, own("edit", &["pi", "root"]), ops("edit", &["pi"]))], json!([])),
                json!(0),
                true,
                lines(&[
                    "frank (frank@example.com) still gets into nas, through group:ops, group:crew: edit, pi",
                    "With settings of their own again: telepy share add nas frank --permission edit --account pi",
                    "nas is offline: keys for the accounts they lost come off once it is back",
                ]),
            ),
            (
                "back to the group, on an older server",
                "offline",
                false,
                "frank",
                "",
                told(vec![], json!([])),
                none.clone(),
                true,
                lines(&["frank (frank@example.com) still gets into nas, through group:ops, group:crew: edit, pi", "With settings of their own again: telepy share add nas frank --permission edit --account pi"]),
            ),
            (
                "back to the group, which was asked about",
                "online",
                false,
                "frank",
                "",
                told(vec![], json!([])),
                json!(0),
                true,
                lines(&["frank (frank@example.com) still gets into nas, through group:ops, group:crew: edit, pi", "With settings of their own again: telepy share add nas frank --permission edit --account pi"]),
            ),
            // 群組：幾個人不能再用，誰還能用、為什麼。擁有者不必說。/ A group: how many can't any more, who still can and why. Its owner goes without saying.
            (
                "a group",
                "online",
                false,
                "group:night-shift",
                "",
                team,
                json!(1),
                false,
                lines(&[
                    "nas is no longer shared with group:night-shift: 1 person can't use it any more (dave)",
                    "Still able to use it through group:ops: erin",
                    // carol 自己的群組：只有 carol 能分享給它。/ carol's own group: only carol can share with it.
                    "Only carol can share it with that group again",
                    "Sharing it again doesn't bring back their 1 key on nas",
                ]),
            ),
            (
                "a group whose people have their own",
                "online",
                false,
                "group:ops",
                "",
                told(vec![moves("heidi", true, ops("admin", &[]), none.clone())], json!([])),
                json!(0),
                false,
                lines(&[
                    "nas is no longer shared with group:ops: 1 person can't use it any more (heidi)",
                    "Still able to use it, with settings of their own: bob, frank",
                    "To share it again: telepy share add nas group:ops --permission admin",
                ]),
            ),
            // 我自己也是靠它的：管不了了，就不說怎麼再分享。/ I had it through that group too: out of my hands now, so how to share it again isn't said.
            (
                "a group I was in",
                "online",
                false,
                "group:crew",
                "",
                told(vec![moves("me", true, own("admin", &[]), none.clone())], json!([])),
                json!(0),
                true,
                lines(&["nas is no longer shared with group:crew: 1 person can't use it any more (you)", "Still able to use it, with settings of their own: frank"]),
            ),
            // 不會說有幾把的伺服器：沒有人因此進不來，就不說有東西要拿掉。/ From a server that doesn't say how many: with nobody out because of it, nothing is said to come off.
            (
                "a group nobody needed",
                "offline",
                false,
                "group:crew",
                "",
                told(vec![later], json!([])),
                none.clone(),
                false,
                lines(&["nas is no longer shared with group:crew. Nobody had it only through that group", "Still able to use it, with settings of their own: frank", "To share it again: telepy share add nas group:crew --account pi"]),
            ),
            // 暫停中的：ivan 本來就什麼都沒有，不必說。/ A paused one: ivan had nothing in the first place, and goes without saying.
            (
                "a group whose share was paused",
                "online",
                false,
                "group:old-team",
                "",
                told(vec![], json!([])),
                json!(0),
                false,
                lines(&["nas is no longer shared with group:old-team. Nobody had it only through that group", "Still able to use it, with settings of their own: bob, frank", "Only alice can share it with that group again"]),
            ),
        ];
        for (what, health, asks_first, who, how, told, keys, asked, want) in cases {
            let on = nas(health, asks_first);
            let tunnels = [on.device.tunnel.clone()];
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
            let did = Did { told, answer: json!({ "device_keys_removed": keys }), asked };
            assert_eq!(taking(&spot, &said(how)).says(&did), want, "{what}");
        }
    }

    /// 現在進不來、之後群組又讓人進來的：說得出什麼時候、有什麼，而且一樣只有 `--back-to-group` 才算答應過。
    /// Out for now and let in again by a group later: when, and with what, is told, and here too only `--back-to-group` has agreed to it.
    #[test]
    fn who_gets_in_again_later_is_told_when() {
        let _said = Speaking::now(Lang::En);
        let when = access::short_moment(LATER, access::MINUTES);
        let mut soon = shift();
        soon["from"] = json!(LATER);
        let erin = person(6, "erin", "view", vec![], json!({ "without_own": soon }));
        let on = tunnel("online", false, vec![erin], vec![share(32, 13, "night-shift", "view", Some("carol"), &["dave", "erin"])]);
        let tunnels = [on.device.tunnel.clone()];
        let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("erin").unwrap(), typed: (Some("nas"), Some("erin")) };
        // 伺服器把之後的那一段寫在 `later`；群組給的不比現在多時不寫，名單上還是有。/ The server writes the later stretch as `later`; when a group gives no more than now it doesn't, and the list still has it.
        let mut entry = moves("erin", true, own("view", &[]), Value::Null);
        let without = told(vec![entry.clone()], json!([]));
        entry["later"] = json!({ "from": LATER, "before": own("view", &[]), "after": shift() });
        let with = told(vec![entry], json!([]));
        let heading = format!("erin (erin@example.com) is in group:night-shift as well. Without settings of their own they are out for now, and get into nas again from {when} on, with what the group gives (view, pi):");
        let way_out = ["To keep erin out, take them out of group:night-shift (carol can do that).", "Or stop sharing nas with the whole group: telepy share rm nas group:night-shift"];
        let now = "erin: view, can't sign in → no access";
        let then = format!("erin: from {when} on, view, can't sign in → view, pi (in group:night-shift, which carol made)");
        for (told, about) in [(&with, vec![now, &then]), (&without, vec![now])] {
            for (how, asked) in [("", Some("--back-to-group")), ("yes", Some("--back-to-group")), ("back", None), ("back picked", Some("--yes"))] {
                let got = taking(&spot, &said(how)).question(told, false).map(|q| (q.lines, q.ask, q.flag));
                let want = asked.map(|flag| ([&[heading.as_str()], &about[..], &way_out].concat().into_iter().map(str::to_string).collect::<Vec<_>>(), "Let erin have what the group gives?".to_string(), flag));
                assert_eq!(got, want, "{how}");
            }
            let did = Did { told: told.clone(), answer: json!({ "device_keys_removed": 0 }), asked: false };
            let gone = "erin (erin@example.com) can't use nas any more: their connections through Telepy end";
            let back = format!("From {when} on erin (erin@example.com) gets into nas again, through group:night-shift: view, pi");
            assert_eq!(taking(&spot, &said("back")).says(&did), lines(&[gone, &back, way_out[0], way_out[1], "To share it again: telepy share add nas erin --no-accounts"]));
        }
        // 讀完名單之後才被加進群組，而沒有記號的名單（v2.52.0）看不出來：預覽說的就算，一樣不是 `--yes` 就夠。
        // Put into the group after the lists were read, which lists without a mark (v2.52.0) don't show: what the preview says counts, and here too `--yes` isn't enough.
        let on = tunnel("online", false, vec![person(6, "erin", "view", vec![], json!({}))], vec![share(32, 13, "night-shift", "view", Some("carol"), &["dave"])]);
        let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("erin").unwrap(), typed: (Some("nas"), Some("erin")) };
        let asked = taking(&spot, &said("yes")).question(&with, false).map(|q| (q.lines[0].clone(), q.flag));
        assert_eq!(asked, Some((heading, "--back-to-group")));
    }

    /// 之後不只一段的話，說的是第一次又進得來的時候，不是群組給得最多的那一段。/ With more than one stretch to come, the first time they get in again is the one told, and not the one in which the groups give most.
    #[test]
    fn the_first_time_they_get_in_again_is_the_one_told() {
        let _said = Speaking::now(Lang::En);
        const NOON: &str = "2126-12-25T04:00:00Z";
        let (view, mut most) = (own("view", &[]), shift());
        (most["permission_type"], most["from"]) = (json!("edit"), json!(LATER));
        let on = tunnel("online", false, vec![person(6, "erin", "view", vec![], json!({ "without_own": most }))], vec![share(32, 13, "night-shift", "view", Some("carol"), &["dave", "erin"])]);
        let tunnels = [on.device.tunnel.clone()];
        let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("erin").unwrap(), typed: (Some("nas"), Some("erin")) };
        let step = |from: Option<&str>, after: &Value| json!({ "from": from, "before": view, "after": after, "more": false });
        let mut entry = moves("erin", true, view.clone(), Value::Null);
        entry["later"] = json!({ "from": LATER, "before": view, "after": most });
        entry["steps"] = json!([step(None, &Value::Null), step(Some(NOON), &shift()), step(Some(LATER), &most)]);
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        let question = taking(&spot, &said("")).question(&told(vec![entry], json!([])), false).unwrap();
        assert_eq!(
            question.lines[..4],
            [
                format!("erin (erin@example.com) is in group:night-shift as well. Without settings of their own they are out for now, and get into nas again from {} on, with what the group gives (view, pi, until {}):", at(NOON), at(LATER)),
                "erin: view, can't sign in → no access".into(),
                format!("erin: from {} on, view, can't sign in → view, pi (in group:night-shift, which carol made)", at(NOON)),
                format!("erin: from {} on, view, can't sign in → edit, pi (in group:night-shift, which carol made)", at(LATER)),
            ]
        );
    }

    /// 之後不只一個群組讓人進來的：要讓對方進不來，每一個都得拿掉，現在暫停中的也是。沒有先問過的話，做完也把之後的每一段說完。
    /// With more than one group that lets them in later: to keep them out every one of them has to go, one that is paused now included. And where nothing was asked, what is said once it is done goes on to every stretch that follows.
    #[test]
    fn every_group_that_lets_them_in_later_is_told() {
        let _said = Speaking::now(Lang::En);
        let [noon, two, three] = ["2126-12-25T04:00:00Z", "2126-12-25T06:00:00Z", "2126-12-25T07:00:00Z"];
        let at = |iso: &str| access::short_moment(iso, access::MINUTES);
        let by = |id: i64, name: &str, owner: &str, level: &str, accounts: &[&str]| {
            let mut held = ops(level, accounts);
            (held["group"], held["group_id"], held["personal"], held["owner"]) = (json!(name), json!(id), json!(true), json!(owner));
            held
        };
        let (view, day, night) = (own("view", &[]), by(13, "day", "carol", "view", &["pi"]), by(15, "night", "dave", "admin", &[]));
        let paused = |id: i64, group: i64, name: &str, owner: &str| {
            let mut share = share(id, group, name, "view", Some(owner), &["erin", "heidi"]);
            share["active"] = json!(false);
            share
        };
        let mut heidi = person(9, "heidi", "admin", vec![], through(31, 12, "ops"));
        heidi["ahead"] = json!([{ "from": noon, "held": night }]);
        let shares = vec![paused(32, 13, "day", "carol"), paused(34, 15, "night", "dave"), paused(35, 16, "dawn", "gina"), share(31, 12, "ops", "admin", None, &["heidi"])];
        let on = tunnel("online", false, vec![person(6, "erin", "view", vec![], json!({ "without_own": night })), heidi], shares);
        let tunnels = [on.device.tunnel.clone()];
        let spot = |who: &'static str| Spot { tunnels: &tunnels, on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
        let step = |from: Option<&str>, after: &Value| json!({ "from": from, "before": view, "after": after, "more": false });
        let mut entry = moves("erin", true, view.clone(), Value::Null);
        entry["steps"] = json!([step(None, &Value::Null), step(Some(noon), &day), step(Some(two), &Value::Null), step(Some(three), &night)]);
        // dawn 之後也讓人進來，只是給得比別的少：每一刻都不會寫它，伺服器另外說。/ dawn lets them in later as well, and gives less than another: no moment names it, the server tells it apart.
        entry["via_groups"] = json!([{ "id": 16, "name": "dawn" }, { "id": 13, "name": "day" }, { "id": 15, "name": "night" }]);
        let told = told(vec![entry], json!([]));
        let way_out = lines(&[
            "To keep erin out, take them out of group:day (carol can do that), group:night (dave can do that), group:dawn (gina can do that).",
            "Or stop sharing nas with the whole group: telepy share rm nas group:day",
            "Or stop sharing nas with the whole group: telepy share rm nas group:night",
            "Or stop sharing nas with the whole group: telepy share rm nas group:dawn",
        ]);
        let asked = [
            format!("erin (erin@example.com) is in group:day as well. Without settings of their own they are out for now, and get into nas again from {} on, with what the group gives (view, pi, until {}):", at(noon), at(two)),
            "erin: view, can't sign in → no access".into(),
            format!("erin: from {} on, view, can't sign in → view, pi (in group:day, which carol made)", at(noon)),
            format!("erin: from {} on, view, can't sign in → no access", at(two)),
            format!("erin: from {} on, view, can't sign in → admin, every account (in group:night, which dave made)", at(three)),
        ];
        assert_eq!(taking(&spot("erin"), &said("")).question(&told, false).unwrap().lines, [&asked[..], &way_out].concat());
        let done = [
            "erin (erin@example.com) can't use nas any more: their connections through Telepy end".to_string(),
            format!("From {} on erin (erin@example.com) gets into nas again, through group:day: view, pi, until {}", at(noon), at(two)),
            format!("From {} on, through group:night: admin, every account", at(three)),
        ];
        let did = |asked: bool| Did { told: told.clone(), answer: json!({ "device_keys_removed": 0 }), asked };
        let again = lines(&["To share it again: telepy share add nas erin --no-accounts"]);
        assert_eq!(taking(&spot("erin"), &said("back yes")).says(&did(false)), [&done[..], &way_out, &again].concat());
        assert_eq!(taking(&spot("erin"), &said("back")).says(&did(true)), [&done[..2], &again].concat(), "the question told the rest");
        // 只經由群組有的：名單上說之後還會經由哪一個，也要拿掉。/ One who has it only through groups: the one the list says it comes through later has to go too.
        assert_eq!(
            Taking::of(&spot("heidi"), &said("")).err().unwrap().to_string(),
            "heidi (heidi@example.com) has nas only through group:ops, so there are no settings of their own to take back.\n  \
             To keep heidi out, take them out of group:ops (an admin can do that), group:night (dave can do that).\n  \
             Or stop sharing nas with the whole group: telepy share rm nas group:ops\n  \
             Or stop sharing nas with the whole group: telepy share rm nas group:night"
        );
    }

    /// 群組給的到什麼時候：只有一個群組時才說得出來，好幾個的話到時候剩下哪一個，名單上看不出來。
    /// Until when a group gives it can be told while it is the only one: with several, the lists don't show which of them is left by then.
    #[test]
    fn what_a_group_still_gives_has_its_end_while_it_is_the_only_one() {
        let _said = Speaking::now(Lang::En);
        let mut gives = shift();
        gives["expires_at"] = json!(LATER);
        let until = format!("view, pi, until {}", access::short_moment(LATER, access::MINUTES));
        let crew = share(33, 14, "crew", "view", Some("carol"), &["erin"]);
        for (more, groups, what) in [(None, "group:night-shift", until.as_str()), (Some(crew), "group:crew, group:night-shift", "view, pi")] {
            let shares = std::iter::once(share(32, 13, "night-shift", "view", Some("carol"), &["dave", "erin"])).chain(more).collect();
            let on = tunnel("online", false, vec![person(6, "erin", "view", vec![], json!({ "without_own": gives }))], shares);
            let tunnels = [on.device.tunnel.clone()];
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("erin").unwrap(), typed: (Some("nas"), Some("erin")) };
            let did = Did { told: told(vec![moves("erin", true, own("view", &[]), gives.clone())], json!([])), answer: json!({ "device_keys_removed": 0 }), asked: false };
            assert_eq!(taking(&spot, &said("back")).says(&did)[0], format!("erin (erin@example.com) still gets into nas, through {groups}: {what}"));
        }
    }

    /// 對方分享出去的還在，要說；群組馬上讓對方當「管理」的話，照舊歸對方管，不必說。之後才讓的不算。
    /// What they shared with others stays, and is told; not while a group makes them an ADMIN at once, as it stays theirs to manage then. One that does so only later is no such reason.
    #[test]
    fn what_they_shared_stays_theirs_only_with_an_admins_rights() {
        let _said = Speaking::now(Lang::En);
        let stays = "bob: not affected (carol shared nas with them, and taking that back is a step of its own)";
        for (level, from, says) in [("admin", None, None), ("admin", Some(LATER), Some(stays)), ("edit", None, Some(stays))] {
            let mut gives = ops(level, &[]);
            gives["from"] = json!(from);
            let shared = vec![person(4, "carol", "admin", vec![], json!({ "without_own": gives })), person(3, "bob", "view", vec![], json!({ "shared_by": "carol" }))];
            let mut group = share(31, 12, "ops", level, None, &["carol"]);
            group["shared_by"] = json!("owner");
            let on = tunnel("online", false, shared, vec![group]);
            let tunnels = [on.device.tunnel.clone()];
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("carol").unwrap(), typed: (Some("nas"), Some("carol")) };
            let told = told(vec![moves("carol", true, own("admin", &[]), if from.is_some() { Value::Null } else { ops(level, &[]) })], json!([]));
            let (said, asked) = (said("back picked"), said("back"));
            let lines = taking(&spot, &said).question(&told, false).unwrap().lines;
            assert_eq!(lines.iter().find(|line| line.contains("not affected")).map(String::as_str), says, "{level} {from:?}");
            let after = taking(&spot, &asked).says(&Did { told, answer: json!({ "device_keys_removed": 0 }), asked: false });
            assert_eq!(after.iter().find(|line| line.contains("not affected")).map(String::as_str), says, "{level} {from:?}, once it is done");
        }
    }

    /// 還有別的群組的時候：照編號和成員看是哪幾個，不看名字；拿掉的那一個不算在還能用的理由裡。
    /// With other groups about: which ones count goes by their number and members, not by the name, and the one that was taken away is no reason why somebody still gets in.
    #[test]
    fn groups_go_by_their_number_and_their_people() {
        let _said = Speaking::now(Lang::En);
        let bobs = |held: Value| person(3, "bob", "view", vec![], json!({ "without_own": held }));
        // 兩個群組都叫 ops：我的那個沒有 bob。/ Two groups called ops: bob isn't in mine.
        let shares = vec![share(31, 12, "ops", "admin", Some("carol"), &["bob"]), share(33, 17, "ops", "view", Some("me"), &["dave"]), share(35, 16, "leads", "view", None, &["bob", "erin"])];
        let on = tunnel("online", false, vec![bobs(ops("admin", &[])), person(6, "erin", "view", vec![account("pi", None)], through(35, 16, "leads"))], shares);
        let tunnels = [on.device.tunnel.clone()];
        let spot = |who: &'static str| Spot { tunnels: &tunnels, on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
        let bob = told_among(on.people.twins(), vec![moves("bob", true, own("view", &[]), ops("admin", &[]))], json!([]));
        let q = taking(&spot("bob"), &said("")).question(&bob, false).unwrap();
        assert_eq!(
            q.lines,
            [
                "bob (bob@example.com) is in group:ops (group-id:12), group:leads as well. Without settings of their own they still get into nas, with what the group gives:",
                "bob: view, can't sign in → admin, every account (in group:ops (group-id:12))",
                "To keep bob out, take them out of group:ops (group-id:12) (carol can do that), group:leads (an admin can do that).",
                "Or stop sharing nas with the whole group: telepy share rm nas group-id:12",
                "Or stop sharing nas with the whole group: telepy share rm nas group:leads",
            ]
        );
        // 經由 leads 進來的 erin：拿掉它、而另一個群組給一樣的，她就不在伺服器的清單上。/ erin comes in through leads: with it gone and another group giving the same she isn't on the server's list.
        // `after` = 做完之後伺服器回的那份名單。/ `after` = the list the server answers with once it is done.
        let still = |shares: Vec<Value>, after: Value, told: Told| {
            let on = tunnel("online", false, vec![person(6, "erin", "view", vec![account("pi", None)], through(35, 16, "leads"))], shares);
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("group:leads").unwrap(), typed: (Some("nas"), Some("group:leads")) };
            let did = Did { told, answer: json!({ "device_keys_removed": 0, "shares": after }), asked: true };
            let said = taking(&spot, &said("")).says(&did);
            said[1].clone()
        };
        let leads = || share(35, 16, "leads", "view", None, &["erin"]);
        let crew = || share(33, 14, "crew", "view", Some("me"), &["erin"]);
        // carol 是靠 leads 才管得了這條通道的：它一拿掉，carol 的群組也不算了。/ carol manages the tunnel only through leads: with that gone, carol's own group counts no more.
        let night = |active: bool| {
            let mut night = share(32, 13, "night-shift", "view", Some("carol"), &["erin"]);
            night["active"] = json!(active);
            night
        };
        let ops_share = || share(31, 12, "ops", "admin", None, &[]);
        let moved = told(vec![moves("erin", true, own("view", &["pi"]), ops("admin", &[]))], json!([]));
        for (what, shares, after, told, says) in [
            ("another gives the same", vec![leads(), crew()], json!([crew()]), told(vec![], json!([])), "Still able to use it through group:crew: erin"),
            ("nothing shows which one", vec![leads()], json!([]), told(vec![], json!([])), "Still able to use it: erin"),
            ("the server says which one", vec![leads(), crew(), ops_share()], json!([crew(), ops_share()]), moved, "Still able to use it through group:ops: erin"),
            ("one of the others stops counting with it", vec![leads(), crew(), night(true)], json!([crew(), night(false)]), told(vec![], json!([])), "Still able to use it through group:crew: erin"),
            ("an answer without the list", vec![leads(), crew()], Value::Null, told(vec![], json!([])), "Still able to use it through group:crew: erin"),
        ] {
            assert_eq!(still(shares, after, told), says, "{what}");
        }
    }

    /// 群組可以跟一個人同名：取消 `group:carol` 的，不當成取消 carol 的。carol 在那個群組裡（管理），也在 ops 裡（檢視）。
    /// A group may be called what a person is: taking back what group:carol has is not taking back what carol has. carol is in that group (ADMIN), and in ops (view).
    #[test]
    fn a_group_named_like_a_person_is_not_that_person() {
        let _said = Speaking::now(Lang::En);
        let mut carol = person(4, "carol", "admin", vec![], through(34, 15, "carol"));
        carol["machine_tokens"] = json!([{ "id": 1, "name": "deploy-bot" }]);
        let on = tunnel("online", false, vec![carol], vec![share(31, 12, "ops", "view", None, &["carol"]), share(34, 15, "carol", "admin", None, &["carol"])]);
        let mut before = ops("admin", &[]);
        before["group"] = json!("carol");
        before["group_id"] = json!(15);
        let told = told(vec![moves("carol", true, before, ops("view", &["pi"]))], json!([{ "id": 1, "name": "deploy-bot", "made_by": "carol", "tunnel_id": 7, "keep": false }]));
        let tunnels = [on.device.tunnel.clone()];
        let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("group:carol").unwrap(), typed: (Some("nas"), Some("group:carol")) };
        let asked = taking(&spot, &said("")).question(&told, false).unwrap();
        let want = lines(&["Without this share, nobody can use nas through group:carol any more. Others change with it:", "token deploy-bot: stops working (carol made it)"]);
        assert_eq!((asked.lines, asked.ask.as_str(), asked.flag), (want, "Stop sharing nas with group:carol?", "--yes"));
    }

    /// 沒有自己的可以取消：還沒分享的說沒有，只經由群組的說兩條路。/ Nothing of their own to take back: not shared says so, and one who is in through a group is told the two ways.
    #[test]
    fn somebody_without_a_share_of_their_own_is_told_what_to_do() {
        let _said = Speaking::now(Lang::En);
        let on = nas("online", false);
        let tunnels = [on.device.tunnel.clone()];
        for (who, says) in [
            ("ivan", "nas isn't shared with ivan, so there is nothing to take back."),
            (
                "dave",
                "dave (dave@example.com) has nas only through group:night-shift, so there are no settings of their own to take back.\n  To keep dave out, take them out of group:night-shift (carol can do that).\n  Or stop sharing nas with the whole group: telepy share rm nas group:night-shift",
            ),
            (
                "heidi",
                "heidi (heidi@example.com) has nas only through group:ops, so there are no settings of their own to take back.\n  To keep heidi out, take them out of group:ops (an admin can do that).\n  Or stop sharing nas with the whole group: telepy share rm nas group:ops",
            ),
        ] {
            let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find(who).unwrap(), typed: (Some("nas"), Some(who)) };
            assert_eq!(Taking::of(&spot, &said("")).err().unwrap().to_string(), says);
        }
    }

    /// 怎麼讓對方完全進不來：是我的群組就給得出指令，照打就是那個群組、那個人；別人的說誰可以。一個都沒有就什麼都不說。
    /// How to keep them out for good: for a group of mine there is a command, and typed it means that group and that person; for anybody else's, who can do it. Without a group nothing is said.
    #[test]
    fn the_way_out_of_a_group_of_mine_is_a_command() {
        let _said = Speaking::now(Lang::En);
        let mut on = nas("online", false);
        let shares = vec![
            share(31, 12, "ops", "admin", None, &["frank"]),
            share(33, 14, "crew", "view", Some("me"), &["frank"]),
            share(35, 16, "-night", "view", Some("me"), &["frank"]),
            // 管理員也有一個叫 crew 的。/ The admins keep one called crew as well.
            share(36, 17, "crew", "view", None, &["frank"]),
            share(37, 18, "R&D team", "view", Some("me"), &["frank"]),
        ];
        on.people = People::of(&json!({ "users": [person(7, "frank", "edit", vec![], json!({}))] }), &json!({ "users": [] }), &json!({ "shares": shares, "groups": [] }), "me", "owner");
        let tunnels = [on.device.tunnel.clone()];
        let spot = Spot { tunnels: &tunnels, on: &on, who: on.people.find("frank").unwrap(), typed: (Some("nas"), Some("frank")) };
        let stop = |group: &str| format!("Or stop sharing nas with the whole group: telepy share rm nas {group}");
        let cases: [(&[i64], Vec<String>); 6] = [
            (&[], vec![]),
            (&[16], vec!["To keep frank out: telepy share group edit group-id:16 --remove frank".into(), stop("group:-night")]),
            (&[14], vec!["To keep frank out: telepy share group edit group-id:14 --remove frank".into(), stop("group-id:14")]),
            (&[12], vec!["To keep frank out, take them out of group:ops (an admin can do that).".into(), stop("group:ops")]),
            (
                &[12, 18],
                vec![
                    "To keep frank out, take them out of group:ops (an admin can do that), group:R&D team (yours).".into(),
                    "Out of group:R&D team: telepy share group edit 'R&D team' --remove frank".into(),
                    stop("group:ops"),
                    stop("'group:R&D team'"),
                ],
            ),
            (
                &[14, 17],
                vec![
                    "To keep frank out, take them out of group:crew (group-id:14) (yours), group:crew (group-id:17) (an admin can do that).".into(),
                    "Out of group:crew (group-id:14): telepy share group edit group-id:14 --remove frank".into(),
                    stop("group-id:14"),
                    stop("group-id:17"),
                ],
            ),
        ];
        for (ids, says) in cases {
            let groups: Vec<&Who> = ids.iter().map(|id| on.people.all().iter().find(|w| w.kind == Kind::Group && w.id == *id).unwrap()).collect();
            assert_eq!(taking(&spot, &said("")).way_out(&groups), says, "{ids:?}");
        }
    }

    /// 送去哪裡：人要說照群組的也行（問過了），和留下哪幾把 token；群組的分享有自己的編號。/ Where it goes: for a person, that the group's settings are fine (that was asked) and which tokens are kept; a group's share has a number of its own.
    #[test]
    fn what_is_asked_of_the_server() {
        let on = nas("online", false);
        for (who, kept, path) in [
            ("alice", &[][..], "/tunnels/unshare/7/2?back_to_group=true"),
            ("carol", &[1, 5], "/tunnels/unshare/7/4?back_to_group=true&keep_machine_tokens=1,5"),
            ("group:ops", &[], "/api/reverse/server/7/group-shares/31"),
        ] {
            let r = request(&on, on.people.find(who).unwrap(), kept);
            assert_eq!((r.method, r.path.as_str(), r.body), (Method::DELETE, path, None), "{who}");
        }
    }
}
