//! 只做說出來的。有的動手的人沒辦法再問一次「這樣可以嗎」（MCP 的 app：它前面的人只說了一句話），所以由這裡看：**說好之後會怎樣，
//! 每個人從現在起的每一刻就要真的是那樣，不然什麼都不做**。拆開來是三件事：沒說到的人不變；說到哪一刻為止，就真的到那一刻為止；說的是
//! 一個群組的話，裡面的人少掉的，只能是這個群組自己給的，別處也給的、核可的都要還在（整個都沒有了的時候，核可的才跟著走：它本來就是加在
//! 別的存取上面的）。判斷的是輪到時讀到的前後兩份，跟寫進去的是同一份，中間沒有空檔。
//!
//! Only what was said. Some of those who make changes can't be asked "is this what you want?" (an app over MCP: the person in front of it said
//! one sentence). So it is looked at here: **what was said has to come out that way for everybody, at every moment from now on, or nothing is
//! done**. That is three things: nobody changes who wasn't meant; what lasts until some moment really ends there; where a group is meant, what its
//! people lose is that group's alone: what they are given elsewhere too stays, and so does what was approved (that goes along only when nothing at
//! all is left, being something on top of an access). It is judged on the before and after read in their turn, the very ones that are written, so
//! nothing fits in between.

use std::collections::{BTreeMap, BTreeSet};

use super::answers::Stopped;
use super::apply::{Change, MemberEdit};
use super::asked::{list, named, Who};
use super::lines::{lines as compare, Line};
use super::marks::marks;
use super::rules::asks_first;
use super::timeline::Timeline;
use super::words::giver;
use super::world::{Row, Tunnel, World};
use super::Ask;
use crate::api::machine_tokens;
use crate::db;
use crate::error::ApiResult;
use crate::permissions::Permission;
use crate::state::AppState;

/// 說了什麼。[`Ask::only`] 是 None 的（網頁、REST、CLI）沒有這些限制：那裡的人看得到清單，也能回答。
/// What was said. Without one ([`Ask::only`] is None: the web, REST, the CLI) none of this holds: people there see the list and can answer.
#[derive(Debug, Clone, Default)]
pub struct Only {
    /// 照哪一份名單想出來的：哪條通道，和那份名單的識別碼。/ The list it was worked out from: which tunnel, and the mark that list carried.
    pub read: Option<(i64, String)>,
    /// 改群組的成員會碰到分享給它的每一條通道：說到的是哪幾條（編號 → 說的名稱）。別的改動自己就說了是哪一條，這裡空著。
    /// Changing who is in a group reaches every tunnel it is shared with: the ones that were said (id → the name they were called by). Any other change names its tunnel itself, and this stays empty.
    pub tunnels: BTreeMap<i64, String>,
}

/// 為什麼不會是說的那樣。寫的是名稱，不是編號：這是要講給人聽的。/ Why it would not come out as said. Names, not ids: it is for telling somebody.
#[derive(Debug, Clone, PartialEq)]
pub enum Beyond {
    /// 名單已經不是讀的時候那一份。/ The list is no longer the one that was read.
    Stale { tunnel: String },
    /// 群組通到的不是說的那幾條；`not_theirs` = 其中有幾條動手的人現在管不了。
    /// The group reaches others than said; `not_theirs` = how many of them whoever asks doesn't manage now.
    Tunnels { group: String, missing: Vec<String>, extra: Vec<String>, not_theirs: usize },
    /// 說的就是動手的人自己，或他也會跟著變；`can_leave` = 自己離開通道就什麼都沒有了，不會有群組又讓他進來。/ It is about whoever asks, or reaches them as well; `can_leave` = leaving the tunnel gives all of it up, with no group that would still let them in.
    Yourself { tunnel: String, can_leave: bool },
    /// 對方有核可的申請暫時加給的，會被蓋掉。/ What an approved request gave them for a while would be overwritten.
    ForAWhile { person: String, tunnel: String, what: Vec<ForNow> },
    /// 對方會少掉的，不全是這個群組自己給的；`from` None = 馬上。/ Not all they would lose is that group's alone; `from` None = at once.
    Less { person: String, tunnel: String, group: String, from: Option<String> },
    /// 沒說到的人也會變。/ People who weren't named are reached as well.
    Others { people: Vec<String>, tunnel: String },
    /// 說的那一刻之後，還能經由群組進來；`from` = 要到那時候才又進得來。
    /// Still in through a group after the moment that was said; `from` = only from then on.
    StillIn { person: String, tunnel: String, group: String, from: Option<String> },
    /// 對方建的通道 token 會比較早失效；`from` None = 馬上。/ Tunnel tokens they made would end sooner; `from` None = at once.
    Token { made_by: String, tokens: Vec<String>, tunnel: String, from: Option<String> },
}

/// 核可的申請暫時加給的一樣東西，和這個核可到什麼時候為止。/ One thing an approved request added for a while, and when that approval is over.
#[derive(Debug, Clone, PartialEq)]
pub struct ForNow {
    pub what: Thing,
    pub until: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Thing {
    /// 暫時提高到的權限。/ The level they are raised to.
    Level(Permission),
    /// 一個登入帳號。/ A login account.
    Account(String),
}

impl ForNow {
    /// 這條通道上，核可的申請現在暫時加給每個人的：提高的權限，和有自己期限的帳號。`until` 是那一筆不再帶著它的第一刻：它自己的期限；底下的分享先結束、
    /// 或群組自己開始給同一樣，就更早。之後還做得了什麼是另一回事（時間線會說）。
    /// What approved requests give everybody on this tunnel for a while now: a raise, and accounts with an end of their own. `until` is the first moment their row no longer carries it: its own end, or sooner, when the share under it is over or a group starts to give the same itself. What they can do after that is another matter (the timeline tells).
    pub fn on(w: &World, tunnel: i64) -> BTreeMap<i64, Vec<ForNow>> {
        let Some(on) = w.tunnels.get(&tunnel) else { return BTreeMap::new() };
        let rows = w.rows_from_now(tunnel);
        let gone = |person: i64, carries: &dyn Fn(&Row) -> bool| rows.iter().find(|(_, then)| !then.get(&person).is_some_and(carries)).map(|(at, _)| at.clone());
        let approved = |person: i64, row: &Row| {
            let raise = row.raise.iter().filter_map(|r| Some(ForNow { what: Thing::Level(r.level), until: gone(person, &|then| then.raise.is_some())? }));
            let accounts = row.accounts.iter().filter(|(_, until)| until.is_some()).filter_map(|(id, _)| {
                let until = gone(person, &|then| then.accounts.get(id).is_some_and(Option::is_some))?;
                Some(ForNow { what: Thing::Account(on.accounts.get(id)?.name.clone()), until })
            });
            raise.chain(accounts).collect::<Vec<_>>()
        };
        let now = rows.get(&w.now).into_iter().flatten();
        now.map(|(person, row)| (*person, approved(*person, row))).filter(|(_, what)| !what.is_empty()).collect()
    }
}

/// 誰會因為這個改動更早不再是「管理」，從哪一刻起。/ Who stops being ADMIN sooner because of a change, and from which moment.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Managing {
    pub tunnel: i64,
    pub person: i64,
    pub until: String,
}

/// 名單還是讀的時候那一份才往下做。/ On with it only while the list is still the one that was read.
pub(super) async fn as_read(state: &AppState, before: &World, only: &Only) -> Result<(), Stopped> {
    let Some((tunnel, mark)) = &only.read else { return Ok(()) };
    // 通道不在了的話，改動自己會說。/ With the tunnel gone, the change says so itself.
    let Some(on) = before.tunnels.get(tunnel) else { return Ok(()) };
    if marks(state, before, [*tunnel]).await?.get(tunnel) == Some(mark) {
        return Ok(());
    }
    Err(Stopped::Beyond { why: Beyond::Stale { tunnel: on.name.clone() }, web_only: false })
}

/// 會不會是說的那樣（通道 token 另外看：[`tokens`]）；None = 會。說的是第一個不一樣的：群組通到哪些通道最先，後面說到的才不會是動手的人不該知道的通道；
/// 再來是動手的人自己的事，因為他怎麼改說法都不行；再來是點名的人自己會少掉的，然後才是牽連到別人的。
/// Whether it comes out as said (tunnel tokens are looked at in [`tokens`]); None = it does. What is told is the first thing that doesn't: the
/// tunnels a group reaches come first, so that nothing after them names one that isn't theirs to know; then what is about whoever asks, since no
/// way of saying it makes that theirs to do; then what those who are named would lose; then what reaches others.
pub(super) fn beyond(before: &World, after: &World, lines: &[Line], ask: &Ask) -> Option<Beyond> {
    let (only, changes) = (ask.only.as_ref()?, &ask.changes);
    let me = ask.actor.person.as_ref().map(|(id, _)| *id);
    let reached = changes.iter().find_map(|c| reached(before, c, only, me));
    let for_a_while = || changes.iter().find_map(|c| for_a_while(before, c));
    let less = || changes.iter().find_map(|c| less(before, after, lines, c));
    let still_in = || changes.iter().find_map(|c| still_in(before, after, c));
    reached.or_else(|| yourself(before, lines, changes, me)).or_else(for_a_while).or_else(less).or_else(|| others(before, after, lines, ask)).or_else(still_in)
}

/// 群組通到的每一條通道，暫停的也算，要跟說的一樣。有哪一條不歸動手的人管，就只說有幾條：那裡叫什麼、有誰，不是他該知道的。
/// Every tunnel the group reaches, paused shares too, has to be the ones that were said. When one isn't managed by whoever asks, only how many is
/// told: what such a tunnel is called and who is on it is not theirs to know.
fn reached(before: &World, change: &Change, only: &Only, me: Option<i64>) -> Option<Beyond> {
    let Change::Members { group, .. } = change else { return None };
    let reaches: BTreeSet<i64> = before.shares.values().filter(|s| s.group == *group).map(|s| s.tunnel).collect();
    let not_theirs = reaches.iter().filter(|t| !me.is_some_and(|me| before.manages(**t, me))).count();
    let (mut missing, mut extra) = (Vec::new(), Vec::new());
    if not_theirs == 0 {
        missing.extend(reaches.iter().filter(|t| !only.tunnels.contains_key(t)).map(|t| tunnel(before, *t)));
        extra.extend(only.tunnels.iter().filter(|(t, _)| !reaches.contains(t)).map(|(_, name)| name.clone()));
    }
    let as_said = not_theirs == 0 && missing.is_empty() && extra.is_empty();
    (!as_said).then(|| Beyond::Tunnels { group: label(before, *group), missing, extra, not_theirs })
}

/// 動手的人自己：說的就是他（就算跟現在一樣），或他也會跟著變。自己的存取不歸自己改，網頁和 CLI 也是。
/// Whoever asks: it is about them (even when nothing would change), or reaches them as well. One's own access isn't one's own to change, on the web and in the CLI alike.
fn yourself(before: &World, lines: &[Line], changes: &[Change], me: Option<i64>) -> Option<Beyond> {
    let about_me = changes.iter().find_map(|c| match c {
        Change::Share { tunnel, person, .. } | Change::Edit { tunnel, person, .. } | Change::End { tunnel, person } if Some(*person) == me => Some(*tunnel),
        _ => None,
    });
    let on = about_me.or_else(|| lines.iter().find(|l| Some(l.person) == me).map(|l| l.tunnel))?;
    let can_leave = me.is_some_and(|person| before.apply(&[Change::End { tunnel: on, person }]).is_ok_and(|left| left.timeline(on, person) == Timeline::nothing()));
    Some(Beyond::Yourself { tunnel: tunnel(before, on), can_leave })
}

/// 核可的申請暫時加給的，給對方新的設定會蓋掉，或留著卻不是說的那個期限。整個拿掉的不算：說的就是都沒有。
/// What an approved request added for a while: new settings overwrite it, or leave it with another end than was said. Taking it all away is no such case: nothing is what was said.
fn for_a_while(before: &World, change: &Change) -> Option<Beyond> {
    let (Change::Share { tunnel: on, person, .. } | Change::Edit { tunnel: on, person, .. }) = change else { return None };
    let what = ForNow::on(before, *on).remove(person)?;
    Some(Beyond::ForAWhile { person: before.name(*person), tunnel: tunnel(before, *on), what })
}

/// 說的是一個群組：分享給它、改它的設定、不再分享、換裡面的人。說到的人少掉的，要是這個群組自己給的，而且別處沒有給：他不在這個群組裡也有的，要還在；
/// 不是它給的（核可的申請），也要還在，除非整個都沒有了。看每一刻，不只看現在。
/// A group is meant: sharing with it, other settings for it, ending that, or changing who is in it. What those meant lose has to be given by that group, and by nothing else: what they would have without being in it has to stay, and so has what it didn't give (an approved request), unless nothing at all is left. Every moment counts, not only now.
fn less(before: &World, after: &World, lines: &[Line], change: &Change) -> Option<Beyond> {
    let group = change.group(before)?;
    // 大多數人什麼都沒少，就不必往下算。/ Most lose nothing, and there is no more to work out.
    let losing: Vec<&Line> = lines.iter().filter(|l| l.was.more_than(&l.will) && named(before, after, std::slice::from_ref(change), Who::Person(l.person))).collect();
    let outside = outside(before, group, &losing.iter().map(|l| (l.tunnel, l.person)).collect());
    // 這個群組在每條通道上給的。本來不在裡面的、和自己分享出去的人沒有拿到；他們不在這個群組裡也一樣有那些，少了什麼，`outside` 就看得到。
    // What the group gives on each tunnel. Those who weren't in it, or shared it themselves, have nothing from there; they have just as much without being in it, so whatever they lose, `outside` shows it.
    let gives: BTreeMap<i64, Timeline> = before.shares.iter().filter(|(_, s)| s.group == group && losing.iter().any(|l| l.tunnel == s.tunnel)).map(|(id, s)| (s.tunnel, before.gives(*id))).collect();
    let nothing = Timeline::nothing();
    losing.into_iter().find_map(|l| {
        let (outside, by_it) = (outside.get(&(l.tunnel, l.person)).unwrap_or(&nothing), gives.get(&l.tunnel).unwrap_or(&nothing));
        let wrongly = |at: &str| {
            let (was, will) = (l.was.at(at), l.will.at(at));
            was.both(outside.at(at)).more_than(will) || (!will.is_none() && was.but(by_it.at(at)).more_than(will))
        };
        let from = Timeline::moments_of([&l.was, &l.will, outside, by_it], &after.now).into_iter().find(|at| wrongly(at))?;
        Some(Beyond::Less { person: before.name(l.person), tunnel: tunnel(before, l.tunnel), group: label(before, group), from: later(after, from) })
    })
}

/// （通道, 人）的這幾個人，各自不在這個群組裡的話會有什麼：只少他一個，別人都還在。一直都沒有的不在裡面。
/// What each of these (tunnel, person) would have without being in the group: they alone are out, and everybody else still in. Those who would never have anything are left out.
fn outside(before: &World, group: i64, who: &BTreeSet<(i64, i64)>) -> BTreeMap<(i64, i64), Timeline> {
    // 拿出來只影響自己的，一起拿出來算一次就好：群組可以有兩百個人，一人算一次要好幾秒，而那段時間誰的存取都改不了。
    // Those whose being out reaches nobody else are taken out together, worked out once: a group can have two hundred people, one time each takes seconds, and nobody's access can be changed in the meantime.
    let reaching = reaching_others(before);
    let (each, together): (BTreeSet<i64>, BTreeSet<i64>) = who.iter().map(|(_, person)| *person).partition(|person| reaching.contains(person));
    let mut found = BTreeMap::new();
    for out in each.into_iter().map(|person| BTreeSet::from([person])).chain([together]) {
        let Ok(without) = before.apply(&[Change::Members { group, edit: MemberEdit::Delta { add: BTreeSet::new(), remove: out.clone() } }]) else { continue };
        for on in who.iter().filter(|(_, person)| out.contains(person)).map(|(on, _)| *on).collect::<BTreeSet<_>>() {
            found.extend(without.timelines(on).into_iter().filter(|(person, _)| out.contains(person)).map(|(person, line)| ((on, person), line)));
        }
    }
    found
}

/// 用不了一條通道的話，會牽連到別人的人：自己也建了群組的（管不了通道，那個群組就停了），和登記的登入帳號在那裡還有同名的（交還給擁有者時同名的變成一個，別人核可的
/// 期限可能跟著沒了）。
/// Those whose losing a tunnel reaches others: whoever made a group too (it stops where they no longer manage the tunnel), and whoever registered a login account that has a namesake there (handed back to the owner the two become one, and the end of somebody's approval can go with it).
fn reaching_others(w: &World) -> BTreeSet<i64> {
    let makers = w.groups.values().filter_map(|g| g.maker);
    let two_of_one_name = |t: &Tunnel| t.accounts.iter().filter(|(id, a)| t.accounts.iter().any(|(other, b)| other != *id && b.name == a.name)).map(|(_, a)| a.owner).collect::<Vec<_>>();
    makers.chain(w.tunnels.values().flat_map(two_of_one_name)).collect()
}

/// 沒說到的人，或沒說到的群組，也會變。/ People, or groups, that weren't named are reached as well.
fn others(before: &World, after: &World, lines: &[Line], ask: &Ask) -> Option<Beyond> {
    let entries = list(before, after, lines, &ask.changes, &ask.actor);
    let on = entries.iter().find(|e| !e.named)?.tunnel;
    let name = |who: Who| match who {
        Who::Person(person) => before.name(person),
        Who::Group { group, .. } => format!("group:{}", label(before, group)),
    };
    let people = entries.iter().filter(|e| e.tunnel == on && !e.named).map(|e| name(e.who)).collect();
    Some(Beyond::Others { people, tunnel: tunnel(before, on) })
}

/// 說到哪一刻為止的，那一刻起（和之後任何時候）還經由群組進得來。自己的分享不算：那是另外給的。
/// What was said to last until some moment, while a group still lets them in then, or at any time after. A share of their own is no such case: that was given separately.
fn still_in(before: &World, after: &World, change: &Change) -> Option<Beyond> {
    let members = |group: &i64| before.groups.get(group).map(|g| g.members.clone()).unwrap_or_default();
    // 哪幾條通道上的誰，從哪一刻起不該再有 / on which tunnels, who, and from which moment on they should have nothing
    let (tunnels, people, over): (Vec<i64>, BTreeSet<i64>, Option<&String>) = match change {
        Change::Share { tunnel, person, .. } | Change::Edit { tunnel, person, .. } => (vec![*tunnel], [*person].into(), after.rows.get(&(*tunnel, *person)).and_then(|r| r.expires_at.as_ref())),
        Change::End { tunnel, person } => (vec![*tunnel], [*person].into(), Some(&after.now)),
        Change::GroupShare { tunnel, group, expires_at, .. } => (vec![*tunnel], members(group), expires_at.as_ref()),
        Change::EditGroupShare { share, .. } => after.shares.get(share).map(|s| (vec![s.tunnel], members(&s.group), s.expires_at.as_ref()))?,
        Change::EndGroupShare { share } => before.shares.get(share).map(|s| (vec![s.tunnel], members(&s.group), Some(&after.now)))?,
        Change::Members { group, .. } => {
            let out = members(group).into_iter().filter(|m| change.moved(before, after, *m) == Some(false)).collect();
            (before.shares.values().filter(|s| s.group == *group).map(|s| s.tunnel).collect(), out, Some(&after.now))
        }
        _ => return None,
    };
    let over = over?;
    for on in tunnels {
        let moments = std::iter::once(over.clone()).chain(after.ends(on).into_iter().filter(|end| end > over));
        for moment in moments {
            let then = after.at(&moment);
            let through = |person: &i64| Some((*person, giver(&then, then.rows.get(&(on, *person)))?.1.label.clone()));
            if let Some((person, group)) = people.iter().find_map(through) {
                return Some(Beyond::StillIn { person: before.name(person), tunnel: tunnel(before, on), group, from: (moment != *over).then_some(moment) });
            }
        }
    }
    None
}

/// 人自己去做的話，是不是只有網頁做得到：做成說的那樣，要先確認是本人的通道上會有人多了什麼。一次就做得成的，跟現在的比。核可的帳號照字面套下去會留著自己的期限，要的是別的期限就得先拿掉再給一次，
/// 那就跟拿掉之後的比：說了權限，暫時提高的也不在了，本來被它蓋住的就成了多給的。
/// Whether only the web can do it, should the person do it themselves: getting it as said gives somebody more on a tunnel that asks for a confirmation. What takes one step is held against how things are now. Taken literally, though, the change lets an
/// approved account keep its own end; for another end it has to be taken away and given again, and that is held against what is left in between: the raise is gone by then as well (a level was said), and what it covered counts as given.
pub(super) fn web_only(before: &World, changes: &[Change]) -> bool {
    let mut without = before.clone();
    for change in changes {
        let (Change::Share { tunnel, person, .. } | Change::Edit { tunnel, person, .. }) = change else { continue };
        if let Some(row) = without.rows.get_mut(&(*tunnel, *person)) {
            row.accounts.retain(|_, until| until.is_none());
            row.raise = None;
        }
    }
    let (Ok(at_once), Ok(as_said)) = (before.apply(changes), without.apply(changes)) else { return false };
    let in_one_step = compare(&at_once, &as_said).iter().all(|l| l.was == l.will);
    let from = if in_one_step { before } else { &without };
    asks_first(from, &as_said, &compare(from, &as_said)).is_some()
}

/// 改完之後，誰會更早不再是「管理」。/ Whom the change makes stop being ADMIN sooner.
pub(super) fn stops_managing(before: &World, after: &World, lines: &[Line]) -> Vec<Managing> {
    let stops = |line: &Timeline, now: &str| std::iter::once(now).chain(line.later.iter().map(|(at, _)| at.as_str())).find(|at| line.at(at).level != Some(Permission::Admin)).map(str::to_string);
    let sooner = |l: &Line| {
        let until = stops(&l.will, &after.now)?;
        stops(&l.was, &before.now).is_none_or(|was| until < was).then_some(Managing { tunnel: l.tunnel, person: l.person, until })
    };
    lines.iter().filter_map(sooner).collect()
}

/// 對方這把 token 會不會因此更早失效：它自己的期限（`own`）先到的話就不會。/ Whether this token of theirs ends sooner because of it: not when its own end (`own`) comes first.
pub(super) fn sooner(m: &Managing, own: &str) -> bool {
    m.until.as_str() < own
}

/// 有沒有誰建的通道 token 會因此更早失效。/ Whether a tunnel token somebody made would end sooner because of it.
pub(super) async fn tokens(state: &AppState, before: &World, after: &World, lines: &[Line]) -> ApiResult<Option<Beyond>> {
    for m in stops_managing(before, after, lines) {
        let Some(on) = db::tunnels::by_id(&state.db, m.tunnel).await? else { continue };
        let made = machine_tokens::made_by(state, &on, m.person).await?;
        let tokens: Vec<String> = made.into_iter().filter(|token| sooner(&m, &token.expires_at)).map(|token| token.name).collect();
        if !tokens.is_empty() {
            return Ok(Some(Beyond::Token { made_by: before.name(m.person), tokens, tunnel: on.host_friendly_name, from: later(after, &m.until) }));
        }
    }
    Ok(None)
}

fn tunnel(w: &World, id: i64) -> String {
    w.tunnels.get(&id).map(|t| t.name.clone()).unwrap_or_default()
}
fn label(w: &World, group: i64) -> String {
    w.groups.get(&group).map(|g| g.label.clone()).unwrap_or_default()
}
/// 現在就是的話不必說從什麼時候起。/ What is so right away needs no "from when".
fn later(w: &World, moment: &str) -> Option<String> {
    (moment > w.now.as_str()).then(|| moment.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::actor::Actor;
    use super::super::lines::lines;
    use super::super::rules::tests::{busy, changes_that_give, changes_that_take};
    use super::super::samples::*;
    use super::super::timeline::{Access, Accounts};
    use super::super::world::{Account, Share};
    use super::*;
    use crate::permissions::Permission::{Admin, Edit, View};

    /// 第二條通道，ops 也通得到。/ A second tunnel, which ops reaches as well.
    const ROUTER: i64 = 11;
    /// `NOW` 和 `NOON` 之間。/ Between `NOW` and `NOON`.
    const ELEVEN: &str = "2026-12-24 11:00:00.000000";
    /// carol 登記的 `pi`；擁有者的是 `PI`。/ The `pi` carol registered; the owner's is `PI`.
    const CAROLS_PI: i64 = 99;

    fn set(ids: &[i64]) -> BTreeSet<i64> {
        ids.iter().copied().collect()
    }
    fn when(at: Option<&str>) -> Option<String> {
        at.map(Into::into)
    }
    // 照 MCP 工具會送的樣子：每一樣都說。/ As the tools send them: everything is said.
    fn share(person: i64, level: Permission, accounts: &[i64], end: Option<&str>) -> Change {
        Change::Share { tunnel: NAS, person, by: ALICE, level, accounts: set(accounts), expires_at: when(end) }
    }
    fn edit(person: i64, level: Permission, accounts: &[i64], end: Option<&str>) -> Change {
        Change::Edit { tunnel: NAS, person, level: Some(level), accounts: Some(set(accounts)), expires_at: Some(when(end)) }
    }
    fn end(person: i64) -> Change {
        Change::End { tunnel: NAS, person }
    }
    fn share_with(group: i64, level: Permission, accounts: &[i64], end: Option<&str>) -> Change {
        Change::GroupShare { tunnel: NAS, group, by: ALICE, level, accounts: set(accounts), expires_at: when(end) }
    }
    fn edit_group(share: i64, level: Permission, accounts: &[i64], end: Option<&str>) -> Change {
        Change::EditGroupShare { share, level: Some(level), accounts: Some(set(accounts)), expires_at: Some(when(end)) }
    }
    fn members(group: i64, add: &[i64], remove: &[i64]) -> Change {
        Change::Members { group, edit: MemberEdit::Delta { add: set(add), remove: set(remove) } }
    }

    fn ask(change: Change, said: &[(i64, &str)]) -> Ask {
        let only = Only { read: None, tunnels: said.iter().map(|(id, name)| (*id, name.to_string())).collect() };
        Ask { only: Some(only), ..Ask::new(Actor::web(ALICE, "alice"), vec![change]) }
    }
    fn judged(w: &World, change: Change, said: &[(i64, &str)]) -> Option<Beyond> {
        judged_for(ALICE, w, change, said)
    }
    fn judged_for(me: i64, w: &World, change: Change, said: &[(i64, &str)]) -> Option<Beyond> {
        let ask = Ask { actor: Actor::web(me, &w.name(me)), ..ask(change, said) };
        let after = w.apply(&ask.changes).unwrap();
        beyond(w, &after, &lines(w, &after), &ask)
    }

    fn still_in(person: &str, group: &str, from: Option<&str>) -> Option<Beyond> {
        Some(Beyond::StillIn { person: person.into(), tunnel: "nas".into(), group: group.into(), from: when(from) })
    }
    fn others(people: &[&str]) -> Option<Beyond> {
        Some(Beyond::Others { people: people.iter().map(|p| p.to_string()).collect(), tunnel: "nas".into() })
    }
    fn for_a_while(person: &str, what: &[(Thing, &str)]) -> Option<Beyond> {
        let what = what.iter().map(|(what, until)| ForNow { what: what.clone(), until: until.to_string() }).collect();
        Some(Beyond::ForAWhile { person: person.into(), tunnel: "nas".into(), what })
    }
    fn less(person: &str, group: &str, from: Option<&str>) -> Option<Beyond> {
        Some(Beyond::Less { person: person.into(), tunnel: "nas".into(), group: group.into(), from: when(from) })
    }
    /// `can_leave` = 離開之後就什麼都沒有了。/ `can_leave` = once they leave, nothing is left.
    fn yourself(can_leave: bool) -> Option<Beyond> {
        Some(Beyond::Yourself { tunnel: "nas".into(), can_leave })
    }

    /// alice 管理的 `nas`，還沒有別人。/ `nas`, managed by alice, with nobody else on it.
    fn hers() -> World {
        nas().with_row(ALICE, own(Admin, &[]))
    }
    /// 傍晚才又算數的群組：carol 自己那筆到傍晚，之後靠 leads 才又管理得了。
    /// night-shift counts again only from the evening on: carol's own share lasts until then, and after it leads makes her a manager.
    fn night_from_evening(w: World, accounts: &[i64], members: &[i64]) -> World {
        w.with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(CAROL, until(own(View, &[]), EVENING)).with_night(View, accounts, members)
    }

    /// 舊資料：carol 也登記過一個 `pi`，leads 一直給 bob `deploy`，day-shift 給 bob 的是 carol 那個 `pi`，到中午為止。carol 用不了這條通道的話，她那個就交還給擁有者，
    /// 跟擁有者的 `pi` 變成同一個。
    /// Old data: carol registered a `pi` too. leads gives bob `deploy` for good, and day-shift gives him carol's `pi` until noon. Once carol can no longer use the tunnel, hers goes back to the owner and becomes one with the owner's.
    fn two_named_pi(mut w: World) -> World {
        w.tunnels.get_mut(&NAS).unwrap().accounts.insert(CAROLS_PI, Account { name: "pi".into(), owner: CAROL });
        w.with_group(LEADS, None, "leads", &[BOB]).with_share(44, LEADS, ROOT, View, &[DEPLOY], None).with_group(DAY, None, "day-shift", &[BOB]).with_share(DAY_SHARE, DAY, ROOT, View, &[CAROLS_PI], Some(NOON))
    }

    /// 怎樣的時候、說了什麼、會怎樣。/ How things stand, what is said, and what comes of it.
    type Case = (&'static str, World, Change, Option<Beyond>);

    fn cases() -> Vec<Case> {
        let root_tonight = [(Thing::Account("root".into()), EVENING)];
        // night-shift 只在十一點到中午算數：carol 自己那筆到十一點，之後靠 leads 當「管理」到中午。/ night-shift counts between eleven and noon only: carol's own share lasts until eleven, and leads makes her an admin from then until noon.
        let night_for_an_hour = |w: World, accounts: &[i64], members: &[i64]| w.with_group(LEADS, None, "leads", &[CAROL]).with_share(44, LEADS, ROOT, Admin, &[], Some(NOON)).with_row(CAROL, until(own(View, &[]), ELEVEN)).with_night(View, accounts, members);
        // dave 在 ops 和 team 裡，erin 只在 ops 裡，另外核可了 root 到一點；team 中午停下來。/ dave is in ops and in team, erin in ops only, with root approved until one; team pauses at noon.
        let in_ops_and_team = || {
            let w = needless_at_noon(hers().with_ops(Edit, &[PI], &[DAVE, ERIN]), &[DAVE]).with_group(37, None, "crew", &[DAVE]).with_share(47, 37, ROOT, View, &[], None);
            approved(w, ERIN, SU, "2026-12-24 13:00:00.000000")
        };
        // day-shift 從十一點起才算數。/ day-shift counts from eleven on.
        let day_from_eleven = |w: World, accounts: &[i64], members: &[i64]| {
            let w = w.with_group(LEADS, None, "leads", &[HEIDI]).with_share(44, LEADS, ROOT, Admin, &[], None).with_row(HEIDI, until(own(View, &[]), ELEVEN));
            w.with_group(DAY, Some(HEIDI), "day-shift", members).with_share(DAY_SHARE, DAY, HEIDI, View, accounts, None)
        };
        vec![
            // 說好的期限到了，還能經由群組進來 / the end that was said comes, and a group still lets them in
            ("an end, while a group gives the same for good", hers().with_ops(View, &[PI], &[BOB, DAVE]).with_row(BOB, own(View, &[PI])), edit(BOB, View, &[PI], Some(NOON)), still_in("bob", "ops", None)),
            ("a new share with an end, in front of a group", hers().with_ops(View, &[PI], &[BOB, DAVE]), share(BOB, Edit, &[PI], Some(NOON)), still_in("bob", "ops", None)),
            ("an end, after which a group lets them in again only later", night_from_evening(hers().with_row(BOB, own(View, &[PI])), &[DEPLOY], &[BOB]), edit(BOB, View, &[PI], Some(NOON)), still_in("bob", "night-shift", Some(EVENING))),
            ("an end, and nothing after it", hers().with_ops(View, &[PI], &[DAVE]).with_row(BOB, own(View, &[PI])), edit(BOB, View, &[PI], Some(NOON)), None),
            ("no end, whatever a group gives", hers().with_ops(View, &[PI], &[BOB]).with_row(BOB, own(View, &[PI])), edit(BOB, Edit, &[PI], None), None),
            ("an end for a group, while another gives the same", hers().with_row(CAROL, own(Admin, &[])).with_ops(View, &[PI], &[DAVE]).with_night(View, &[PI], &[DAVE]), edit_group(OPS_SHARE, View, &[PI], Some(NOON)), still_in("dave", "night-shift", None)),
            ("a group with an end, while another gives as much", hers().with_ops(View, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[DAVE]), share_with(LEADS, View, &[PI], Some(NOON)), still_in("dave", "ops", None)),
            ("an end for a group, and nothing after it", hers().with_ops(View, &[PI], &[DAVE]), edit_group(OPS_SHARE, View, &[PI], Some(NOON)), None),
            ("a group until the evening, while another one lasts until noon only", hers().with_group(OPS, None, "ops", &[DAVE]).with_share(OPS_SHARE, OPS, ROOT, View, &[PI], Some(NOON)).with_group(LEADS, None, "leads", &[DAVE]), share_with(LEADS, View, &[PI], Some(EVENING)), None),
            // 拿掉之後還進得來 / taken away, and still in
            ("unshare, and a group gives less", hers().with_ops(View, &[PI], &[BOB]).with_row(BOB, own(Edit, &[PI, SU])), end(BOB), still_in("bob", "ops", None)),
            ("unshare, and a paused group comes back tonight", night_from_evening(hers().with_row(BOB, own(View, &[PI])), &[PI], &[BOB]), end(BOB), still_in("bob", "night-shift", Some(EVENING))),
            ("unshare", hers().with_row(BOB, own(View, &[PI])), end(BOB), None),
            ("a group that goes, and an own share until noon with another behind it", hers().with_row(CAROL, own(Admin, &[])).with_ops(View, &[PI], &[BOB]).with_row(BOB, until(own(Edit, &[PI]), NOON)).with_night(View, &[DEPLOY], &[BOB]), Change::EndGroupShare { share: OPS_SHARE }, still_in("bob", "night-shift", Some(NOON))),
            ("a group that goes, and with it one whose maker managed it through the first", hers().with_ops(Admin, &[], &[CAROL, DAVE]).with_night(View, &[DEPLOY], &[DAVE]), Change::EndGroupShare { share: OPS_SHARE }, less("dave", "ops", None)),
            ("the same, for somebody in it whom the first one gives nothing", hers().with_group(OPS, None, "ops", &[BOB, CAROL]).with_share(OPS_SHARE, OPS, BOB, Admin, &[], None).with_night(View, &[PI], &[BOB]), Change::EndGroupShare { share: OPS_SHARE }, less("bob", "ops", None)),
            ("a group that goes, and what was approved on top of it", approved(hers().with_ops(View, &[PI], &[DAVE]), DAVE, SU, EVENING), Change::EndGroupShare { share: OPS_SHARE }, None),
            ("a group that goes, and an own share for good", hers().with_ops(View, &[PI], &[BOB]).with_row(BOB, own(Edit, &[PI])), Change::EndGroupShare { share: OPS_SHARE }, None),
            ("somebody taken out of a group, and in another one", hers().with_row(CAROL, own(Admin, &[])).with_ops(View, &[PI], &[DAVE, ERIN]).with_night(View, &[PI], &[DAVE]), members(OPS, &[], &[DAVE]), still_in("dave", "night-shift", None)),
            ("somebody taken out of a group", hers().with_ops(View, &[PI], &[DAVE, ERIN]), members(OPS, &[], &[DAVE]), None),
            ("the same, and what was approved on top of it", approved(hers().with_ops(View, &[PI], &[DAVE, ERIN]), DAVE, SU, EVENING), members(OPS, &[], &[DAVE]), None),
            ("two taken out, one of them in the group of the other, who managed it through the first", hers().with_ops(Admin, &[], &[CAROL, DAVE]).with_night(View, &[DEPLOY], &[DAVE]), members(OPS, &[], &[CAROL, DAVE]), less("dave", "ops", None)),
            // 只給一陣子的，會被蓋掉 / what they hold for a while would be overwritten
            ("raised for a while", hers().with_row(BOB, raised(own(View, &[PI]), Admin, EVENING)), edit(BOB, Edit, &[PI], None), for_a_while("bob", &[(Thing::Level(Admin), EVENING)])),
            ("one account for a while", hers().with_row(BOB, and_for_a_while(own(View, &[PI]), SU, EVENING)), edit(BOB, View, &[PI, SU], None), for_a_while("bob", &root_tonight)),
            ("both, at different times", hers().with_row(BOB, raised(and_for_a_while(own(View, &[PI]), SU, NOON), Edit, EVENING)), edit(BOB, View, &[PI], None), for_a_while("bob", &[(Thing::Level(Edit), EVENING), (Thing::Account("root".into()), NOON)])),
            ("one account for longer than the share itself", hers().with_row(BOB, until(and_for_a_while(own(View, &[PI]), SU, EVENING), NOON)), edit(BOB, View, &[PI], None), for_a_while("bob", &[(Thing::Account("root".into()), NOON)])),
            ("one account for a while, on a group's row", approved(hers().with_ops(View, &[PI], &[DAVE]), DAVE, SU, EVENING), share(DAVE, View, &[PI], None), for_a_while("dave", &root_tonight)),
            ("all of it goes, what was for a while as well", hers().with_row(BOB, raised(and_for_a_while(own(View, &[PI]), SU, NOON), Edit, EVENING)), end(BOB), None),
            // 給東西反而拿走 / giving takes something away
            ("joining a group that gives the approved account for a shorter time", approved(hers().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE]).with_group(OPS, None, "ops", &[]).with_share(OPS_SHARE, OPS, ROOT, View, &[SU], Some(NOON)), DAVE, SU, EVENING), members(OPS, &[DAVE], &[]), less("dave", "ops", Some(NOON))),
            ("joining a group that gives it for good", approved(hers().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE]).with_ops(View, &[SU], &[]), DAVE, SU, EVENING), members(OPS, &[DAVE], &[]), None),
            ("sharing with a group for a shorter time than what was approved", approved(hers().with_ops(View, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[DAVE]), DAVE, SU, EVENING), share_with(LEADS, View, &[SU], Some(NOON)), less("dave", "leads", Some(NOON))),
            // 改群組的設定，對方從別處來的卻沒了 / a group gets other settings, and what somebody has from elsewhere goes with it
            ("a group gets for good what was approved, and is paused from noon on", approved(hers().with_row(CAROL, until(own(Admin, &[]), NOON)).with_ops(View, &[PI], &[BOB]).with_night(View, &[PI], &[BOB]), BOB, SU, EVENING), edit_group(NIGHT_SHARE, View, &[PI, SU], None), less("bob", "night-shift", Some(NOON))),
            ("the same, and another group has come back by then", approved(day_from_eleven(hers().with_row(CAROL, until(own(Admin, &[]), NOON)).with_night(View, &[PI], &[BOB]), &[PI], &[BOB]), BOB, SU, EVENING), edit_group(NIGHT_SHARE, View, &[PI, SU], None), less("bob", "night-shift", Some(NOON))),
            ("the same, and what the group gave was ADMIN: it gives nothing any more at noon either way", approved(day_from_eleven(hers().with_row(CAROL, until(own(Admin, &[]), NOON)).with_night(Admin, &[PI], &[BOB]), &[PI], &[BOB]), BOB, SU, EVENING), edit_group(NIGHT_SHARE, View, &[PI, SU], None), less("bob", "night-shift", Some(NOON))),
            ("a lower group, with which somebody's login account goes back to the owner, and the approval of its namesake with it", approved(two_named_pi(hers()).with_ops(Admin, &[], &[BOB, CAROL]), BOB, PI, EVENING), edit_group(OPS_SHARE, View, &[DEPLOY], None), less("bob", "ops", Some(NOON))),
            ("one more account for a group, and what was approved goes at noon whether it is given or not", approved(night_for_an_hour(hers().with_ops(View, &[PI], &[BOB]), &[SU], &[BOB]), BOB, SU, EVENING), edit_group(NIGHT_SHARE, View, &[SU, DEPLOY], None), None),
            ("one account less for it, and what was approved goes at noon either way", approved(night_for_an_hour(hers().with_ops(View, &[PI], &[BOB]), &[SU, DEPLOY], &[BOB]), BOB, SU, EVENING), edit_group(NIGHT_SHARE, View, &[SU], None), None),
            ("an end for a group, and what was approved on top of it would have lasted longer", approved(hers().with_ops(View, &[PI], &[DAVE]), DAVE, SU, EVENING), edit_group(OPS_SHARE, View, &[PI], Some(NOON)), None),
            ("a lower group, through which somebody manages whose own group lets them in", hers().with_group(OPS, None, "ops", &[BOB, CAROL]).with_share(OPS_SHARE, OPS, BOB, Admin, &[], None).with_night(View, &[PI], &[BOB]), edit_group(OPS_SHARE, View, &[PI], None), less("bob", "ops", None)),
            ("the same, for somebody the lower group still lets in", hers().with_ops(Admin, &[], &[CAROL, DAVE]).with_night(View, &[DEPLOY], &[DAVE]), edit_group(OPS_SHARE, View, &[PI], None), less("dave", "ops", None)),
            ("no account any more for a group that pauses at noon", needless_at_noon(hers().with_ops(View, &[], &[DAVE]), &[DAVE]), edit_group(TEAM_SHARE, View, &[], None), None),
            ("a lower group, while another gives the same account until it pauses at noon", in_ops_and_team(), edit_group(OPS_SHARE, View, &[], None), None),
            ("a lower group, and another one goes on giving what it gave", hers().with_ops(Edit, &[PI, SU], &[DAVE]).with_group(LEADS, None, "leads", &[DAVE]).with_share(44, LEADS, ROOT, View, &[DEPLOY], None), edit_group(OPS_SHARE, View, &[PI], None), None),
            // 自己 / yourself
            ("the group one manages it through", nas().with_ops(Admin, &[], &[ALICE, DAVE]), edit_group(OPS_SHARE, Edit, &[PI], None), yourself(false)),
            ("taking oneself out of it", nas().with_ops(Admin, &[], &[ALICE, DAVE]), members(OPS, &[], &[ALICE]), yourself(false)),
            ("settings of one's own for what a group gives", nas().with_ops(Admin, &[], &[ALICE, DAVE]), share(ALICE, View, &[PI], None), yourself(false)),
            ("one's own share", hers(), edit(ALICE, View, &[PI], None), yourself(true)),
            ("one's own share, and a group gives less", hers().with_ops(View, &[PI], &[ALICE]), end(ALICE), yourself(false)),
            ("one's own share, and a group gives more once a raise is over", nas().with_ops(Edit, &[PI], &[ALICE]).with_row(ALICE, raised(own(View, &[]), Admin, NOON)), end(ALICE), yourself(false)),
            ("one's own share, and a group that lets them in only from the evening on", night_from_evening(hers(), &[PI], &[ALICE]), end(ALICE), yourself(false)),
            // 沒說到的人 / people who weren't named
            ("somebody whose group hangs on them, taken off", hers().with_row(CAROL, own(Admin, &[])).with_night(View, &[PI], &[DAVE, ERIN]), end(CAROL), others(&["dave", "erin"])),
            ("somebody whose paused group comes back", hers().with_row(CAROL, own(Edit, &[PI])).with_night(View, &[PI], &[DAVE, ERIN]), edit(CAROL, Admin, &[], None), others(&["dave", "erin"])),
            ("the people of the group that is named", hers().with_ops(View, &[PI], &[DAVE, ERIN]), edit_group(OPS_SHARE, Edit, &[PI, SU], None), None),
            ("somebody new", hers().with_ops(View, &[PI], &[DAVE]), share(BOB, View, &[PI], Some(NEXT_WEEK)), None),
            ("somebody new in a group", hers().with_ops(View, &[PI], &[DAVE]), members(OPS, &[ERIN], &[]), None),
            ("somebody new in a group, whom it changes nothing for", hers().with_ops(View, &[PI], &[DAVE]).with_row(ERIN, own(Edit, &[PI])), members(OPS, &[ERIN], &[]), None),
        ]
    }

    /// 說了會怎樣，每個人從現在起的每一刻就要真的是那樣；不是的話，說出第一個不一樣的地方。
    /// What was said has to come out that way for everybody, at every moment from now on; if not, the first thing that doesn't is told.
    #[test]
    fn what_was_said_has_to_come_out_that_way() {
        for (what, w, change, want) in cases() {
            let said: &[(i64, &str)] = if matches!(change, Change::Members { .. }) { &[(NAS, "nas")] } else { &[] };
            assert_eq!(judged(&w.stored(), change, said), want, "{what}");
        }
    }

    /// 每一種樣子，都對齊了、像存在資料庫裡一樣。/ Every state there is here, settled as if stored.
    fn worlds() -> Vec<(&'static str, World)> {
        samples().into_iter().chain([("busy", busy())]).chain(cases().into_iter().map(|(what, w, ..)| (what, w.stored()))).collect()
    }

    /// 一起拿出來算一次，跟一個一個算的一樣：每一種樣子的每一個群組，裡面的每一個人。
    /// Taken out together, everybody comes out as one by one: every state, every group in it, and everyone in that.
    #[test]
    fn everybody_out_at_once_is_as_one_by_one() {
        for (what, w) in worlds() {
            for (id, group) in &w.groups {
                let at_once = outside(&w, *id, &group.members.iter().map(|person| (NAS, *person)).collect());
                for person in &group.members {
                    let alone = w.apply(&[members(*id, &[], &[*person])]).unwrap().timeline(NAS, *person);
                    assert_eq!(at_once.get(&(NAS, *person)).unwrap_or(&Timeline::nothing()), &alone, "{} out of {} in {what}", w.name(*person), group.label);
                }
            }
        }
    }

    /// 幾件事同時不對的，說前面的那一件：先說對方看得懂、也改得了的。/ Where several things are wrong, the earlier one is told.
    #[test]
    fn the_first_that_is_wrong_is_told() {
        let mates = |w: World| w.with_group(LEADS, None, "leads", &[ALICE, DAVE]);
        // carol 傍晚前暫時管得了，bob 靠的是她的群組；leads 只管到中午，carol 就只管到中午，bob 也是。
        // carol manages for now, until the evening, and bob is in through her group; leads manages until noon only, so carol does too, and bob is out with it.
        let carols = {
            let mut w = hers().with_ops(View, &[PI], &[CAROL]).with_group(LEADS, None, "leads", &[CAROL]).with_night(View, &[PI], &[BOB]).stored();
            let row = w.rows.remove(&(NAS, CAROL)).unwrap();
            w.rows.insert((NAS, CAROL), raised(row, Admin, EVENING));
            w
        };
        let both = hers().with_row(CAROL, raised(own(View, &[]), Admin, EVENING)).with_ops(View, &[PI], &[CAROL]).with_night(View, &[PI], &[ERIN]);
        let cases = [
            ("for a while, others, still in", both, edit(CAROL, Edit, &[PI], Some(NOON)), for_a_while("carol", &[(Thing::Level(Admin), EVENING)])),
            ("others, still in", hers().with_row(CAROL, own(Admin, &[])).with_ops(View, &[PI], &[CAROL]).with_night(View, &[PI], &[ERIN]), end(CAROL), others(&["erin"])),
            ("yourself, still in", mates(nas()).with_share(44, LEADS, ROOT, Admin, &[], None).with_ops(View, &[PI], &[DAVE]), Change::EndGroupShare { share: 44 }, yourself(false)),
            ("yourself, others", nas().with_ops(Admin, &[], &[ALICE]).with_group(LEADS, Some(ALICE), "leads", &[DAVE]).with_share(44, LEADS, ALICE, View, &[PI], None), edit_group(OPS_SHARE, Edit, &[PI], None), yourself(false)),
            ("less, others who have less too", carols, share_with(LEADS, Admin, &[], Some(NOON)), less("carol", "leads", Some(NOON))),
            ("yourself, for a while", nas().with_row(ALICE, raised(own(View, &[]), Admin, EVENING)), edit(ALICE, Edit, &[], None), yourself(true)),
            ("yourself, for a while, and it would change nothing", nas().with_row(ALICE, and_for_a_while(own(Admin, &[]), SU, EVENING)), edit(ALICE, Admin, &[SU], None), yourself(true)),
            ("yourself, less", nas().with_ops(Admin, &[], &[ALICE, CAROL, DAVE]).with_night(View, &[DEPLOY], &[DAVE]), edit_group(OPS_SHARE, View, &[PI], None), yourself(false)),
        ];
        for (what, w, change, want) in cases {
            assert_eq!(judged(&w.stored(), change, &[]), want, "{what}");
        }
    }

    /// ops 通到 `nas` 和 `router`；alice 在 router 上是這個權限。/ ops reaches `nas` and `router`; alice holds this level on router.
    fn two(on_router: Permission) -> World {
        let mut w = hers().with_ops(View, &[PI], &[BOB]);
        w.tunnels.insert(ROUTER, Tunnel { name: "router".into(), owner: ROOT, step_up: false, accounts: BTreeMap::new(), default_account: None });
        w.rows.insert((ROUTER, ALICE), own(on_router, &[]));
        w.shares.insert(44, Share { tunnel: ROUTER, group: OPS, shared_by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: None });
        w.stored()
    }

    /// 改誰在群組裡，說到的要剛好是它通到的每一條，暫停的也算；有哪一條現在不歸動手的人管，就不做，也不說是哪一條。
    /// Changing who is in a group takes naming exactly the tunnels it reaches, paused ones too; when one of them isn't managed by whoever asks, it isn't done, and which one isn't said.
    #[test]
    fn a_groups_members_reach_every_tunnel_it_is_shared_with() {
        let told = |group: &str, missing: &[&str], extra: &[&str], not_theirs| {
            let names = |all: &[&str]| all.iter().map(|n| n.to_string()).collect();
            Some(Beyond::Tunnels { group: group.into(), missing: names(missing), extra: names(extra), not_theirs })
        };
        let (nas_, router, web) = ((NAS, "nas"), (ROUTER, "router"), (12, "Web"));
        let paused = {
            // heidi 的帳號停用了，所以她的群組暫停中。/ heidi's account is off, so her group is paused.
            let mut w = hers().with_row(HEIDI, own(Admin, &[])).with_group(DAY, Some(HEIDI), "day-shift", &[]).with_share(DAY_SHARE, DAY, HEIDI, View, &[PI], None);
            w.people.get_mut(&HEIDI).unwrap().active = false;
            w.stored()
        };
        let cases: Vec<(&str, World, i64, Vec<(i64, &str)>, Option<Beyond>)> = vec![
            ("both", two(Admin), OPS, vec![nas_, router], None),
            ("one short", two(Admin), OPS, vec![nas_], told("ops", &["router"], &[], 0)),
            ("none said", two(Admin), OPS, vec![], told("ops", &["nas", "router"], &[], 0)),
            ("one too many", two(Admin), OPS, vec![nas_, router, web], told("ops", &[], &["Web"], 0)),
            ("another one", two(Admin), OPS, vec![nas_, web], told("ops", &["router"], &["Web"], 0)),
            ("one that isn't theirs to manage", two(Edit), OPS, vec![nas_], told("ops", &[], &[], 1)),
            ("one that isn't theirs to manage, though it was said", two(Edit), OPS, vec![nas_, router], told("ops", &[], &[], 1)),
            ("one that another group reaches", {
                let mut w = two(Admin).with_group(LEADS, None, "leads", &[]);
                w.shares.get_mut(&44).unwrap().group = LEADS;
                w.stored()
            }, OPS, vec![nas_], None),
            ("a paused one", paused.clone(), DAY, vec![], told("day-shift", &["nas"], &[], 0)),
            ("a paused one, said", paused, DAY, vec![nas_], None),
            ("none reached", hers().with_group(LEADS, None, "leads", &[]).stored(), LEADS, vec![], None),
            ("none reached, one said", hers().with_group(LEADS, None, "leads", &[]).stored(), LEADS, vec![nas_], told("leads", &[], &["nas"], 0)),
        ];
        for (what, w, group, said, want) in cases {
            assert_eq!(judged(&w, members(group, &[DAVE], &[]), &said), want, "{what}");
        }
    }

    /// 沒說到的人在好幾條通道上的，說一條就好，那一條上有誰就說誰。/ People who weren't named, on several tunnels: one of them is told, with whoever is on that one.
    #[test]
    fn others_are_told_one_tunnel_at_a_time() {
        let mut w = two(Admin).with_group(NIGHT, Some(CAROL), "night-shift", &[DAVE]).with_share(NIGHT_SHARE, NIGHT, CAROL, View, &[PI], None);
        w.groups.get_mut(&OPS).unwrap().members = [CAROL].into();
        for share in [OPS_SHARE, 44] {
            w.shares.get_mut(&share).unwrap().level = Admin;
        }
        w.shares.insert(45, Share { tunnel: ROUTER, group: NIGHT, shared_by: CAROL, level: View, accounts: BTreeSet::new(), expires_at: None });
        assert_eq!(judged(&w.stored(), members(OPS, &[], &[CAROL]), &[(NAS, "nas"), (ROUTER, "router")]), others(&["dave"]));
    }

    /// 群組給了什麼，看的是那一條通道上的那一筆：在 router 上給得比在 nas 上多，少掉的還是它給的。
    /// What a group gives is what it gives on that very tunnel: more on router than on nas, and what is lost there is still what it gave.
    #[test]
    fn what_a_group_gives_is_looked_at_on_each_tunnel() {
        let mut w = two(Admin).with_group(LEADS, None, "leads", &[BOB]);
        w.shares.get_mut(&44).unwrap().level = Edit;
        w.shares.insert(45, Share { tunnel: ROUTER, group: LEADS, shared_by: ROOT, level: View, accounts: BTreeSet::new(), expires_at: None });
        let want = Beyond::StillIn { person: "bob".into(), tunnel: "router".into(), group: "leads".into(), from: None };
        assert_eq!(judged(&w.stored(), members(OPS, &[], &[BOB]), &[(NAS, "nas"), (ROUTER, "router")]), Some(want));
    }

    /// 通到一條自己管不了的：別的規矩都不再說，那些話裡會有那條通道的名稱和上面的人。
    /// Reaching one they don't manage: no other rule is told, since it would name that tunnel and people on it.
    #[test]
    fn nothing_is_told_of_a_tunnel_that_is_not_theirs() {
        let mut w = two(Edit);
        w.rows.insert((ROUTER, BOB), until(own(Admin, &[]), NOON));
        w.groups.get_mut(&OPS).unwrap().members.insert(ALICE);
        let w = w.stored();
        for change in [members(OPS, &[DAVE], &[]), members(OPS, &[], &[BOB]), members(OPS, &[], &[ALICE])] {
            assert!(matches!(judged(&w, change.clone(), &[(NAS, "nas")]), Some(Beyond::Tunnels { not_theirs: 1, .. })), "{change:?}");
        }
    }

    /// 沒有說「只做這些」的（網頁、REST、CLI），這裡什麼都不擋。/ Where nothing says "only this" (the web, REST, the CLI), nothing is stopped here.
    #[test]
    fn without_a_limit_nothing_is_stopped() {
        let w = hers().with_ops(View, &[PI], &[BOB]).with_row(BOB, own(Edit, &[PI])).stored();
        let ask = Ask::new(Actor::web(ALICE, "alice"), vec![end(BOB)]);
        let after = w.apply(&ask.changes).unwrap();
        assert_eq!(beyond(&w, &after, &lines(&w, &after), &ask), None);
    }

    /// 能做的每一樣，寫成一個個的字：每一級權限、每一個登入帳號，和「之後才登記的也算」。/ Everything somebody can do, as words: each level, each login account, and "those registered later too".
    fn can(w: &World, access: &Access) -> BTreeSet<String> {
        let levels = [View, Edit, Admin].into_iter().filter(|level| access.level >= Some(*level)).map(|level| level.as_str().to_string());
        let accounts = w.tunnels[&NAS].accounts.values().map(|a| a.name.clone()).chain(["one registered later".to_string()]);
        let usable = |name: &String| match &access.accounts {
            Accounts::Every => true,
            Accounts::Named(names) => names.contains(name),
        };
        levels.chain(accounts.filter(usable)).collect()
    }

    /// 說的順序。/ The order they are told in.
    const ORDER: [&str; 6] = ["tunnels", "yourself", "for a while", "less", "others", "still in"];

    fn kind(why: &Beyond) -> &'static str {
        match why {
            Beyond::Tunnels { .. } => "tunnels",
            Beyond::Yourself { .. } => "yourself",
            Beyond::ForAWhile { .. } => "for a while",
            Beyond::Less { .. } => "less",
            Beyond::Others { .. } => "others",
            Beyond::StillIn { .. } => "still in",
            other => panic!("{other:?} isn't told here"),
        }
    }

    /// 照規矩的那幾句話，直接看會有變化的每一刻：哪裡跟說的不一樣。/ Where it differs from what was said: the rule's own words, looked up at every moment something happens.
    fn differs(me: i64, w: &World, after: &World, change: &Change) -> BTreeSet<&'static str> {
        let moments: BTreeSet<String> = w.ends(NAS).into_iter().chain(after.ends(NAS)).filter(|end| end.as_str() > NOW).chain([NOW.to_string()]).collect();
        let people = |w: &World, group: i64| w.groups.get(&group).map(|g| g.members.clone()).unwrap_or_default();
        let person = match change {
            Change::Share { person, .. } | Change::Edit { person, .. } | Change::End { person, .. } => Some(*person),
            _ => None,
        };
        let group = match change {
            Change::GroupShare { group, .. } | Change::Members { group, .. } => Some(*group),
            Change::EditGroupShare { share, .. } | Change::EndGroupShare { share } => Some(w.shares[share].group),
            _ => None,
        };
        // 說的是誰：那個人；群組的話是裡面的人，改誰在裡面的話是進出的人。/ Who is meant: that person; of a group its people, or, when it is about who is in it, those who come or go.
        let meant: BTreeSet<i64> = match (person, group) {
            (Some(person), _) => [person].into(),
            (_, Some(group)) if matches!(change, Change::Members { .. }) => people(w, group).symmetric_difference(&people(after, group)).copied().collect(),
            (_, Some(group)) => people(w, group),
            _ => panic!("{change:?} is not one of theirs"),
        };
        let lines = lines(w, after);
        let mut found = BTreeSet::new();
        // 群組通到的，要就是說的那一條（這裡一律說 nas），而且歸動手的人管 / what the group reaches has to be what was said (nas, all through here), and theirs to manage
        let reaches: Vec<i64> = w.shares.values().filter(|s| Some(s.group) == group).map(|s| s.tunnel).collect();
        if matches!(change, Change::Members { .. }) && (reaches != [NAS] || !w.manages(NAS, me)) {
            found.insert("tunnels");
        }
        if person == Some(me) || lines.iter().any(|l| l.person == me) {
            found.insert("yourself");
        }
        if let Some(row) = person.and_then(|p| w.rows.get(&(NAS, p))).filter(|_| !matches!(change, Change::End { .. })) {
            if row.raise.is_some() || row.accounts.values().any(Option::is_some) {
                found.insert("for a while");
            }
        }
        if lines.iter().any(|l| !meant.contains(&l.person)) {
            found.insert("others");
        }
        // 群組裡的人少掉的，只能是這個群組自己給的：別處也給的要還在；它沒給的（核可的）也要還在，除非整個都沒有了。
        // What people of the group lose can only be that group's alone: what is given elsewhere too has to stay, and so has what it didn't give (an approval), unless nothing at all is left.
        for l in lines.iter().filter(|l| group.is_some() && meant.contains(&l.person)) {
            let mut outside = w.clone();
            outside.groups.get_mut(&group.unwrap()).unwrap().members.remove(&l.person);
            let outside = outside.timeline(NAS, l.person);
            for at in &moments {
                let (was, will, elsewhere) = (can(w, l.was.at(at)), can(w, l.will.at(at)), can(w, outside.at(at)));
                let (then, mut by_it) = (w.at(at), BTreeSet::new());
                for (id, share) in &then.shares {
                    if Some(share.group) == group && then.active_shares().contains(id) && share.shared_by != l.person && people(&then, share.group).contains(&l.person) {
                        by_it.extend(can(w, &share.row().access(&w.tunnels[&NAS])));
                    }
                }
                if was.difference(&will).any(|what| elsewhere.contains(what) || (!will.is_empty() && !by_it.contains(what))) {
                    found.insert("less");
                }
            }
        }
        // 說到哪一刻為止的，那時候起不能有人還經由群組進來 / from the end that was said on, nobody may be in through a group
        let (over, gone) = match change {
            Change::Share { expires_at, .. } => (expires_at.clone(), meant),
            Change::Edit { person, .. } => (after.rows.get(&(NAS, *person)).and_then(|r| r.expires_at.clone()), meant),
            Change::GroupShare { expires_at, .. } => (expires_at.clone(), meant),
            Change::EditGroupShare { share, .. } => (after.shares.get(share).and_then(|s| s.expires_at.clone()), meant),
            Change::End { .. } | Change::EndGroupShare { .. } => (when(Some(NOW)), meant),
            Change::Members { group, .. } => (when(Some(NOW)), people(w, *group).difference(&people(after, *group)).copied().collect()),
            other => panic!("{other:?} is not one of theirs"),
        };
        for at in moments.iter().filter(|at| over.as_ref().is_some_and(|over| *at >= over)) {
            let then = after.at(at);
            if gone.iter().any(|person| then.rows.get(&(NAS, *person)).is_some_and(|r| r.group_share.is_some())) {
                found.insert("still in");
            }
        }
        found
    }

    /// 該擋的都擋、不該擋的不擋，說的是前面那一件。拿每一種樣子、每一種改動，跟照那幾句話直接看的比（[`differs`]）。
    /// What has to be stopped is, what hasn't isn't, and the first reason is told: every state and every kind of change, held against the rule's own words ([`differs`]).
    #[test]
    fn what_is_let_through_comes_out_as_said() {
        // MCP 做得出來的改動。/ The kinds of change the tools can make.
        let ours = |c: &Change| matches!(c, Change::Share { .. } | Change::Edit { .. } | Change::End { .. } | Change::GroupShare { .. } | Change::EditGroupShare { .. } | Change::EndGroupShare { .. } | Change::Members { .. });
        let mut changes: Vec<Change> = changes_that_give().into_iter().chain(changes_that_take()).map(|(_, c)| c).filter(ours).collect();
        for person in [ALICE, BOB, CAROL, DAVE, ERIN] {
            changes.extend([None, Some(NOON), Some(EVENING)].into_iter().flat_map(|at| [share(person, Edit, &[PI], at), edit(person, View, &[PI, SU], at)]));
            changes.extend([end(person), members(OPS, &[person], &[]), members(OPS, &[], &[person]), members(NIGHT, &[], &[person])]);
        }
        changes.extend([None, Some(NOON)].into_iter().flat_map(|at| [edit_group(OPS_SHARE, Edit, &[PI, SU], at), edit_group(NIGHT_SHARE, View, &[], at), share_with(LEADS, Edit, &[SU], at)]));
        changes.push(Change::EndGroupShare { share: NIGHT_SHARE });
        changes.extend(cases().into_iter().map(|(.., change, _)| change));
        let mut told: BTreeMap<&str, usize> = BTreeMap::new();
        for (world, w) in &worlds() {
            for change in &changes {
                let Ok(after) = w.apply(std::slice::from_ref(change)) else { continue };
                // 擁有者，和管得了它的別人（或管不了的）/ the owner, and somebody else who manages it (or doesn't)
                for me in [ROOT, ALICE] {
                    let (is, should) = (judged_for(me, w, change.clone(), &[(NAS, "nas")]).as_ref().map(kind), differs(me, w, &after, change));
                    assert_eq!(is, ORDER.into_iter().find(|why| should.contains(why)), "{change:?} by {} on {world}: {should:?}", w.name(me));
                    *told.entry(is.unwrap_or("as said")).or_default() += 1;
                }
            }
        }
        // 每一種都要有，不然這個測試什麼都沒看。/ There have to be plenty of each, or this looks at nothing.
        assert!(told.len() == 7 && told.values().all(|n| *n > 60), "{told:?}");
    }

    /// 人自己去做的話，只有網頁做得到的：要先確認是本人的通道上，有人會多了什麼。看的是說的那樣：核可的暫時帳號照字面套下去會留著自己的期限，看起來誰也沒有多，說的卻是一直有。
    /// What only the web can do, should the person do it themselves: whatever gives somebody more on a tunnel that asks for a confirmation. That goes by what was said: taken literally, the change lets an approved account keep its own end and nobody seems to get more, while what was said is that they have it for good.
    #[test]
    fn only_the_web_can_do_what_takes_a_confirmation() {
        let approved = || hers().with_row(BOB, and_for_a_while(own(View, &[PI]), SU, EVENING));
        let hidden = |at: &str| hers().with_row(BOB, raised(and_for_a_while(own(View, &[]), PI, at), Admin, NEXT_WEEK));
        let raised = || hers().with_row(BOB, raised(own(View, &[PI]), Edit, EVENING));
        let in_ops_too = || hers().with_ops(View, &[PI], &[BOB]).with_row(BOB, own(Edit, &[PI, SU]));
        for (what, w, change, on_a_tunnel_that_asks) in [
            ("an approved account that is to last like the rest", approved(), edit(BOB, View, &[PI, SU], None), true),
            ("one that is to go", approved(), edit(BOB, View, &[PI], None), false),
            ("a raise that is to last", raised(), edit(BOB, Edit, &[PI], None), true),
            ("one that is to go, by another level", raised(), edit(BOB, View, &[PI], None), false),
            // 提高的權限蓋住了：帳號要拖得更久，就要先拿掉再給一次，那時候提高的也不在了。/ A raise hides it: for the account to last longer it has to be taken away and given again, and by then the raise is gone.
            ("an approved account that is to last longer, under a raise that hides it", hidden(NOON), edit(BOB, View, &[PI], Some(EVENING)), true),
            ("an approved account that is to go sooner", hers().with_row(BOB, and_for_a_while(own(View, &[]), PI, EVENING)), edit(BOB, View, &[PI], Some(NOON)), false),
            ("the same, under a raise, and the level stays higher than what they have for good", hidden(EVENING), edit(BOB, Edit, &[PI], Some(NOON)), false),
            ("a higher level for a group, which another group outlasts", hers().with_ops(View, &[PI], &[DAVE]).with_group(LEADS, None, "leads", &[DAVE]), share_with(LEADS, Edit, &[PI], Some(NOON)), true),
            ("taking away, and a group gives less", in_ops_too(), end(BOB), false),
        ] {
            for asks in [false, true] {
                let mut w = w.clone().stored();
                w.tunnels.get_mut(&NAS).unwrap().step_up = asks;
                let ask = ask(change.clone(), &[]);
                let after = w.apply(&ask.changes).unwrap();
                assert!(beyond(&w, &after, &lines(&w, &after), &ask).is_some(), "{what}: it is stopped, so the question comes up");
                assert_eq!(web_only(&w, &ask.changes), asks && on_a_tunnel_that_asks, "{what}, asks: {asks}");
            }
        }
    }

    /// 誰建的 token 會更早失效：比的是「不再是管理」的第一刻，和它自己的期限，早的那一個。
    /// Whose token ends sooner: what counts is the earlier of the first moment they stop being ADMIN and the token's own end.
    #[test]
    fn a_token_ends_sooner() {
        let never = crate::auth::api_tokens::NEVER;
        let admin = |at: Option<&str>| Row { expires_at: when(at), ..own(Admin, &[]) };
        let tonight = || raised(own(View, &[PI]), Admin, EVENING);
        let cases = [
            ("ADMIN for good, then until this evening", admin(None), edit(BOB, Admin, &[], Some(EVENING)), never, Some(EVENING)),
            ("until this evening, then until noon", admin(Some(EVENING)), edit(BOB, Admin, &[], Some(NOON)), never, Some(NOON)),
            ("until noon, then until this evening", admin(Some(NOON)), edit(BOB, Admin, &[], Some(EVENING)), never, None),
            ("until noon, then for good", admin(Some(NOON)), edit(BOB, Admin, &[], None), never, None),
            ("a token that ends at that very moment", admin(None), edit(BOB, Admin, &[], Some(EVENING)), EVENING, None),
            ("a token that ends before", admin(None), edit(BOB, Admin, &[], Some(EVENING)), NOON, None),
            ("a token that ends later", admin(None), edit(BOB, Admin, &[], Some(EVENING)), NEXT_WEEK, Some(EVENING)),
            ("no longer ADMIN at all", admin(None), edit(BOB, Edit, &[PI], None), never, Some(NOW)),
            ("unshared", admin(None), end(BOB), NEXT_WEEK, Some(NOW)),
            ("never was", own(Edit, &[PI]), end(BOB), never, None),
            ("raised until this evening, and unshared", tonight(), end(BOB), never, Some(NOW)),
            ("made ADMIN", own(Edit, &[PI]), edit(BOB, Admin, &[], None), never, None),
        ];
        for (what, row, change, own_end, want) in cases {
            let w = hers().with_row(BOB, row).stored();
            let after = w.apply(&[change]).unwrap();
            let stopping = stops_managing(&w, &after, &lines(&w, &after));
            assert!(stopping.iter().all(|m| (m.tunnel, m.person) == (NAS, BOB)), "{what}");
            assert_eq!(stopping.iter().find(|m| sooner(m, own_end)).map(|m| m.until.as_str()), want, "{what}");
        }
    }

    /// 別人的群組停了，靠它當「管理」的人也算。/ Somebody who is ADMIN only through a group that goes counts as well.
    #[test]
    fn whoever_stops_managing_with_somebody_else_counts() {
        let w = hers().with_ops(Admin, &[], &[BOB, DAVE]).with_row(DAVE, own(Admin, &[])).stored();
        let after = w.apply(&[Change::EndGroupShare { share: OPS_SHARE }]).unwrap();
        let stopping = stops_managing(&w, &after, &lines(&w, &after));
        assert_eq!(stopping, [Managing { tunnel: NAS, person: BOB, until: NOW.into() }]);
    }
}
