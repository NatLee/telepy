//! 誰能用哪條通道，只在這裡改。
//!
//! [`run`] 一次做一個改動，從頭到尾一個寫入交易：先拿到寫入的鎖，再讀出相關的通道、收掉時間到了的、算出誰從什麼變成什麼（[`lines`]）、過規矩（[`judge`]），
//! 然後跟日誌裡的每一行一起寫進去。判斷的就是寫進去那一刻的樣子，誰都插不進來；被擋下來就什麼都沒寫。提交之後，照同一份清單檢查連線、通知。
//! 要跟它一起成立的交給 [`run_with`]（在它之前：新的帳號）或 [`run_then`]（在它之後：群組的新名字）。新的改法加在 [`Change`]，規矩、紀錄和寫入就都認得它。
//! 寫那幾張表要有 [`AccessTx`]，只有這裡給得出來，所以沒有別的路可以改。
//!
//! The one place that changes who may use which tunnel.
//!
//! [`run`] makes one change at a time, all of it one write transaction: take the write lock, then read the tunnels in question, end what has run
//! out, work out who goes from what to what ([`lines`]), check the rules ([`judge`]), and write it with every line of the log. So it is judged by
//! how things are the moment it is written, with nobody in between, and when it is refused nothing was written. After the commit connections are
//! checked and people told, all from that same list. What has to hold together with it goes to [`run_with`] (ahead of it: a new account) or to
//! [`run_then`] (after it: a group's new name). A new kind of change goes into [`Change`], and the rules, the log and the write know it from there.
//! Writing those tables takes an [`AccessTx`], which only this module can give, so there is no other way round.

mod actor;
mod answers;
mod apply;
mod asked;
mod effects;
mod ending;
mod headlines;
mod held;
mod lines;
mod marks;
mod only;
mod permit;
mod rules;
#[cfg(test)]
pub(crate) mod samples;
mod steps;
mod timeline;
mod told;
pub mod words;
mod world;

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::Value;
use sqlx::SqliteConnection;
use tokio::sync::{Mutex, MutexGuard, Notify};

pub use actor::{Acting, Actor, Doer, Via};
pub use answers::{fallback, last_admin, outlook, without_own, Outlook, Stopped};
pub use apply::{Change, MemberEdit, Unfit, NEW_SHARE};
pub use asked::Asked;
pub use lines::{lines, overdue, Line, Shift};
pub use marks::marks;
pub use only::{Beyond, ForNow, Only, Thing};
pub use permit::AccessTx;
pub use rules::{judge, Refusal};
#[cfg(test)]
pub(crate) use rules::tests as rule_tests;
pub use timeline::{Access, Accounts, Timeline};
pub use world::{Account, Decision, Group, Person, Raise, Row, Share, Tunnel, World};

use crate::api::machine_tokens;
use crate::db::access_world::{self, Scope, WriteError};
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::features::Feature;
use crate::gateway::event_log::LoggedChange;
use crate::queue::Queue;
use crate::state::AppState;
use crate::util::parse_db_datetime;
use asked::Shown;
use effects::Round;
use ending::Ending;

/// 一次一個改動：前一個寫完、通知完，才輪到後到的，所以每個人聽到的順序就是發生的順序。別的東西也在寫的話，靠的是寫入的鎖（[`run`]）。
/// One change at a time: the next begins once the last is written and people were told, so what everybody hears comes in the order it happened. Against whoever writes
/// something else it is the write lock that counts ([`run`]).
#[derive(Default)]
pub struct Gate {
    turn: Mutex<()>,
    queue: Queue,
    /// 有人改過了：在等下一個期限的重新算。/ Something changed: whoever waits for the next end works it out again.
    changed: Notify,
}

impl Gate {
    /// 佔住這一輪，放掉之前沒有別的改動。改動自己會排隊；要用它的是寫別的東西、而那個東西靠現在的樣子站著的人（通道的預設帳號指著它的一個登入帳號）。先拿它再拿
    /// 寫入的鎖，跟改動自己的順序一樣。
    /// Takes the turn: no other change until it is let go. A change queues by itself; this is for whoever writes something else that stands on how things are now
    /// (a tunnel's default account is one of its login accounts). Taken before the write lock, in the order the changes themselves take them.
    pub async fn hold(&self) -> MutexGuard<'_, ()> {
        self.queue.wait_for(self.turn.lock()).await
    }

    /// 現在有幾個在排隊（[`Queue`]）。/ How many are waiting now ([`Queue`]).
    pub fn waiting(&self) -> usize {
        self.queue.waiting()
    }
}

/// 誰要改什麼。/ Who wants what changed.
#[derive(Debug, Clone)]
pub struct Ask {
    pub actor: Actor,
    pub changes: Vec<Change>,
    /// 對方照群組的反而更多，也照做。/ Go ahead even though the person's group gives them more.
    pub back_to_group: bool,
    /// 跟著失效的通道 token 要留下哪幾把；從此由動手的人負責（[`ending`]）。/ Which of the tunnel tokens that end with it to keep; whoever makes the change answers for them from then on ([`ending`]).
    pub keep_tokens: Vec<i64>,
    /// 路由自己會通知這些人和擁有者；其他被影響的人在這裡通知。/ The route tells these people and the owner itself; everyone else affected is told here.
    pub told: BTreeSet<i64>,
    /// 只問會怎樣，或看過清單才來做的。/ Only asking what it would do, or doing what a list has shown.
    pub asked: Asked,
    /// 沒辦法再問一次的人（MCP 的 app）說了什麼：做出來要就是那樣（[`only`]）。None = 沒有這個限制。/ What was said by somebody who can't be asked back (an app over MCP): it has to come out just so ([`only`]). None = no such limit.
    pub only: Option<Only>,
}

impl Ask {
    pub fn new(actor: Actor, changes: Vec<Change>) -> Ask {
        Ask { actor, changes, back_to_group: false, keep_tokens: Vec::new(), told: BTreeSet::new(), asked: Asked::default(), only: None }
    }

    /// 要讀的：改動碰得到的，加上動手的人（輪到的時候帳號還在不在用），和照哪一條通道的名單想的（現在還是不是那一份）。
    /// What to read: what the changes can reach, whoever makes them (whether their account still works by their turn), and the tunnel whose list it was worked out from (whether that is still the one).
    fn scope(&self) -> Scope {
        let mut scope = Scope::of(&self.changes);
        scope.people.extend(self.actor.id());
        scope.tunnels.extend(self.only.iter().filter_map(|only| Some(only.read.as_ref()?.0)));
        scope
    }
}

/// 改好了：前後的樣子，和誰從什麼變成什麼。/ It is done: how things stood and stand, and who went from what to what.
#[derive(Debug)]
pub struct Done {
    pub before: World,
    pub after: World,
    pub lines: Vec<Line>,
    /// 建立的人管不了那條通道了，跟著撤銷的通道 token。/ Tunnel tokens revoked because whoever made them no longer manages the tunnel.
    pub tokens_revoked: usize,
}

impl Done {
    /// 這個人在這條通道上的設定改了哪幾樣，照紀錄的說法；沒變就是空的。
    /// What changed of this person's settings on this tunnel, in the log's words; empty when nothing did.
    pub fn settings(&self, tunnel: i64, person: i64) -> String {
        fn side(w: &World, tunnel: i64, person: i64) -> Option<(&Row, &Tunnel)> {
            w.rows.get(&(tunnel, person)).zip(w.tunnels.get(&tunnel))
        }
        let sides = side(&self.before, tunnel, person).zip(side(&self.after, tunnel, person));
        sides.map(|(was, is)| words::settings(was, is)).unwrap_or_default()
    }
}

/// 時間到了，收掉了什麼。/ What was ended because its time came.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ended {
    /// 到這一刻為止的期限都處理過了。/ Every end up to this moment has been dealt with.
    pub at: String,
    /// 自己的分享。/ Shares of someone's own.
    pub shares: usize,
    /// 存取申請給的：暫時的帳號，和暫時提高的權限。/ What access requests gave: accounts and raises.
    pub temporary: usize,
}

/// 做一個改動，一定做到底：呼叫的人中途斷線，也不會改了卻沒寫紀錄。只是問問的話什麼都不做，回 [`Stopped::Told`]，路由就停在這裡。
/// Makes one change, always to the end: a caller who hangs up cannot leave it made and not logged. Only asked, it does
/// nothing and answers [`Stopped::Told`], so the route stops there.
pub async fn run(state: &AppState, ask: Ask) -> Result<Done, Stopped> {
    let state = state.clone();
    let done = tokio::spawn(async move { make(&state, ask, nothing_first, nothing_then).await }).await;
    let ((), done) = done.unwrap_or_else(|e| Err(ApiError::internal(format!("the change was cut short: {e}")).into()))?;
    Ok(done)
}

/// [`run`]，加上要跟它一起成立的（新的帳號、它的角色）：`first` 在同一個交易裡先做，說它那幾行，也可以再加改動（新帳號的編號那時候才知道）。它拒絕，或改動被擋下來，
/// 就什麼都沒發生；只是問問的時候不做它。這裡就地等，不像 [`run`] 自己跑到底：給一定做到底的路由（`app::ON_THE_RECORD`）用。
/// [`run`] with what has to hold together with it (a new account and its roles): `first` is done in the same transaction, tells its own lines, and may add changes (a new
/// account's id is known only then). When it says no, or the change is refused, nothing has happened; it isn't done when somebody only asks. Awaited in place, where [`run`]
/// goes to its end by itself: for routes that always do (`app::ON_THE_RECORD`).
pub async fn run_with<T>(state: &AppState, ask: Ask, first: impl AsyncFnOnce(&mut LoggedChange, &mut Vec<Change>) -> Result<T, Stopped>) -> Result<(T, Done), Stopped> {
    make(state, ask, first, nothing_then).await
}

/// 同 [`run_with`]，可是 `then` 在改動之後才寫（群組的新名字）：判斷、紀錄和通知用的都是大家現在認得的樣子，跟先問的人看到的是同一份。`then` 拒絕的話，改動也沒有發生。
/// Like [`run_with`], with `then` written after the change (a group's new name): what is judged, logged and told goes by what everybody knows now, which is what somebody who
/// asked first was shown. When `then` says no, the change hasn't happened either.
pub async fn run_then(state: &AppState, ask: Ask, then: impl AsyncFnOnce(&mut LoggedChange) -> Result<(), Stopped>) -> Result<Done, Stopped> {
    Ok(make(state, ask, nothing_first, then).await?.1)
}

async fn nothing_first(_: &mut LoggedChange, _: &mut Vec<Change>) -> Result<(), Stopped> {
    Ok(())
}

async fn nothing_then(_: &mut LoggedChange) -> Result<(), Stopped> {
    Ok(())
}

async fn make<T>(
    state: &AppState,
    mut ask: Ask,
    first: impl AsyncFnOnce(&mut LoggedChange, &mut Vec<Change>) -> Result<T, Stopped>,
    then: impl AsyncFnOnce(&mut LoggedChange) -> Result<(), Stopped>,
) -> Result<(T, Done), Stopped> {
    if ask.asked.only() {
        return Err(Stopped::Told(what_it_would_do(state, &ask).await?));
    }
    let turn = state.access.hold().await;
    let mut change = state.gateway.event_log().change().await?;
    let did = first(&mut change, &mut ask.changes).await?;
    let time = Actor::time();
    let over = settle(&mut change, &ask.scope(), &time).await?;
    let before = over.after.clone();
    if let Some(only) = &ask.only {
        only::as_read(state, &before, only).await?;
    }
    let after = before.apply(&ask.changes)?;
    let verdict = verdict(state, &ask, &before, &after).await?;
    if ask.asked.after_a_look() {
        let now = Shown::of(state, &ask, (&before, &after), &verdict).await?;
        ask.asked.still(&now, verdict.refused.as_ref()).map_err(Stopped::Refused)?;
    }
    if let Some(why) = as_said(state, &ask, &before, &after, &verdict.lines).await? {
        return Err(Stopped::Beyond { why, web_only: only::web_only(&before, &ask.changes) });
    }
    let ending = verdict.go_ahead()?.ending;
    ending::keep(state, &mut change, &ask.actor, &ending).await?;
    let round = Round::write(&mut change, (before, &after), lines, &ask.actor, &ask.changes).await?;
    then(&mut change).await?;
    change.commit().await?;
    over.follow_up(state, &BTreeSet::new()).await;
    round.follow_up(state, &ask.told).await;
    let Round { before, after, lines, .. } = round;
    drop(turn);
    state.access.changed.notify_waiters();
    let tokens_revoked = revoke_tokens(state, &lines, &ask.changes).await;
    Ok((did, Done { before, after, lines, tokens_revoked }))
}

/// 做出來會不會是說的那樣；None = 會，或沒有這個限制。/ Whether it comes out as said; None = it does, or there is no such limit.
async fn as_said(state: &AppState, ask: &Ask, before: &World, after: &World, lines: &[Line]) -> ApiResult<Option<Beyond>> {
    if ask.only.is_none() {
        return Ok(None);
    }
    match only::beyond(before, after, lines, ask) {
        Some(why) => Ok(Some(why)),
        None => only::tokens(state, before, after, lines).await,
    }
}

/// 只是問問：不排隊，什麼都不寫，做到檢查為止。/ Only asked: it takes no turn, writes nothing, and goes as far as the rules.
async fn what_it_would_do(state: &AppState, ask: &Ask) -> Result<Value, Stopped> {
    let (before, after) = turned(&access_world::load(&state.db, &ask.scope()).await?, &ask.changes)?;
    let verdict = verdict(state, ask, &before, &after).await?;
    Ok(Shown::of(state, ask, (&before, &after), &verdict).await?.told(verdict.refused.as_ref()))
}

/// 改了會變成怎樣（現在, 改完），什麼都不寫，也不看誰能不能改。
/// What the changes would make of it (now, after). Writes nothing, and does not ask whether anybody may.
pub async fn what_if(state: &AppState, scope: &Scope, changes: &[Change]) -> Result<(World, World), Stopped> {
    Ok(turned(&access_world::load(&state.db, scope).await?, changes)?)
}

/// 到期的收掉之後，和改完的樣子。/ What it is once whatever has run out is gone, and what the changes make of that.
fn turned(stored: &World, changes: &[Change]) -> Result<(World, World), Unfit> {
    let now = stored.apply(&[])?;
    let after = now.apply(changes)?;
    Ok((now, after))
}

/// 這樣改的話誰會多了、少了哪些通道；什麼都不寫。`me` = 問的人；None = 維護群組的網站管理員，每一刻都說（[`steps::Reader`]）。
/// Who a change would give or take which tunnels. Writes nothing. `me` = who asks; None = a site administrator who keeps the groups, told every moment ([`steps::Reader`]).
pub async fn preview(state: &AppState, change: Change, me: Option<i64>) -> ApiResult<Value> {
    let changes = [change];
    let (now, then) = what_if(state, &Scope::of(&changes), &changes).await?;
    Ok(answers::preview(&now, &then, me))
}

/// 這個範圍裡現在算數的群組分享（暫停的不在裡面）。/ The group shares in this scope that count now (paused ones are not among them).
pub async fn active_shares(state: &AppState, scope: &Scope) -> ApiResult<BTreeSet<i64>> {
    Ok(what_if(state, scope, &[]).await?.0.active_shares())
}

/// 刪掉一整條通道：排在正在做的改動後面，所以之後才輪到的改動會發現它不在了。分享跟著通道走，不一人記一行。
/// Deletes a whole tunnel, after the change being made, so one whose turn comes later finds it gone. Its shares go with it, with
/// no line for each person. `tell` and `published`: see [`db::tunnels::delete_and`].
pub async fn delete_tunnel<L, P>(state: &AppState, id: i64, tell: impl AsyncFnOnce(&mut SqliteConnection, &db::tunnels::Tunnel) -> sqlx::Result<L>, published: impl FnOnce() -> P) -> sqlx::Result<Option<(L, P)>> {
    let _turn = state.access.hold().await;
    db::tunnels::delete_and(&state.db, id, tell, published).await
}

/// 時間到了的都收掉，把群組給的對齊。日誌寫不進去也照樣收掉：時間到了就是到了。
/// Ends everything whose time has come and brings what the groups give in line. It ends even when the log can't take its line: its time is over.
pub async fn settle_due(state: &AppState) -> ApiResult<Ended> {
    let _turn = state.access.hold().await;
    let (everything, time) = (Scope { everything: true, ..Scope::default() }, Actor::time());
    let over = state.gateway.event_log().take_back(async |change| settle(change, &everything, &time).await).await.map_err(Stopped::from)?;
    over.follow_up(state, &BTreeSet::new()).await;
    let (shares, temporary) = over.ended();
    Ok(Ended { at: over.after.now.clone(), shares, temporary })
}

/// 睡到 `since` 之後最早的期限（已經過了就馬上回來）；期間有人改了什麼就重新算。最多睡 `at_most`。
/// Sleeps until the earliest end after `since` (one already past returns at once), working it out again whenever something
/// changes meanwhile. Sleeps no longer than `at_most`.
pub async fn wait_until_due(state: &AppState, since: &str, at_most: Duration) {
    let long_enough = tokio::time::sleep(at_most);
    tokio::pin!(long_enough);
    loop {
        // 先登記再讀，讀完才發生的改動也叫得醒。/ Registered before reading, so a change made right after the read wakes it too.
        let changed = state.access.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let next = access_world::next_end(&state.db, since).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "access: cannot read when the next share ends");
            None
        });
        let left = next.as_deref().and_then(parse_db_datetime).map(|end| end.and_utc().signed_duration_since(chrono::Utc::now()).to_std().unwrap_or_default());
        let due = async {
            match left {
                Some(left) => tokio::time::sleep(left).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = due => return,
            () = &mut long_enough => return,
            () = changed => {}
        }
    }
}

/// 會改到誰、哪些通道 token 跟著失效，和能不能做。/ Who it reaches, which tunnel tokens end with it, and whether it may be done.
struct Verdict {
    lines: Vec<Line>,
    ending: Vec<Ending>,
    refused: Option<ApiError>,
}

impl Verdict {
    /// 沒有被擋才往下做。/ On with it, unless it is refused.
    fn go_ahead(self) -> Result<Verdict, Stopped> {
        match self.refused {
            Some(no) => Err(Stopped::Refused(no)),
            None => Ok(self),
        }
    }
}

/// 這個人現在給不給得了別人什麼：管理員關掉他的「分享通道」，就只收得回。輪到的時候才問資料庫，所以排隊時被關掉的也算。公司帳號、時間、伺服器的指令不是哪個人，不問。
/// Whether this person can give anybody anything now: with "Share tunnels" turned off for them they can only take back. The database is asked once it is their turn, so being
/// turned off while they waited counts. The company directory, time and the server's commands are nobody in particular and aren't asked.
async fn may_give(state: &AppState, actor: &Actor) -> ApiResult<bool> {
    let Some(id) = actor.id() else { return Ok(true) };
    let Some(person) = db::users::by_id(&state.db, id).await? else { return Ok(true) };
    Ok(state.features.allowed_now(&person, Feature::TunnelsShare).await?)
}

/// 管不了這條通道、給不了別人什麼、或帳號已經停用的人，馬上擋掉：連會改到誰都不說。
/// Someone who does not manage the tunnel, can't give anybody anything, or whose account is off, is turned away at once: they are not even told who it would reach.
async fn verdict(state: &AppState, ask: &Ask, before: &World, after: &World) -> Result<Verdict, Stopped> {
    let lines = lines(before, after);
    let no = judge(before, after, &lines, &ask.actor, &ask.changes, ask.back_to_group, may_give(state, &ask.actor).await?);
    let answer = no.as_ref().map(|no| answers::refusal(no, before, after, &|path| state.webhooks.link(path)));
    let refused = match (no, answer) {
        (Some(Refusal::NotAManager { .. } | Refusal::SwitchedOff | Refusal::SharingOff), Some(answer)) => return Err(Stopped::Refused(answer)),
        (_, answer) => answer,
    };
    let ending = ending::ending(state, ask, (before, after), &lines).await?;
    let refused = refused.or_else(|| ending::cannot_keep(&ending));
    Ok(Verdict { lines, ending, refused })
}

/// 讀出這個範圍現在的樣子，時間到了的收掉、寫好、說出來：接在後面的改動才不會把它算成自己的。
/// Reads how the scope stands now, with whatever has run out ended, written and told, so the change that follows does not get the credit for it.
async fn settle<'a>(change: &mut LoggedChange, scope: &Scope, time: &'a Actor) -> Result<Round<'a>, WriteError> {
    let stored = access_world::load_on(change.conn(), scope).await?;
    let now = stored.apply(&[])?;
    Round::write(change, (stored, &now), overdue, time, &[]).await
}

/// 通道 token 跟著建立它的人：不再管得了那條通道、或帳號停用了，就撤銷。這裡沒做成的，到期那一輪會補上。
/// A tunnel token goes with whoever made it: once they no longer manage the tunnel, or their account is off, it is
/// revoked. What fails here is caught by the next round of ends.
async fn revoke_tokens(state: &AppState, lines: &[Line], changes: &[Change]) -> usize {
    let mut on: BTreeSet<Option<i64>> = lines.iter().filter(|l| l.loses_admin()).map(|l| Some(l.tunnel)).collect();
    if changes.iter().any(|c| matches!(c, Change::Active { on: false, .. })) {
        on = [None].into();
    }
    let mut n: usize = 0;
    for tunnel in on {
        match machine_tokens::sweep(state, tunnel).await {
            Ok(revoked) => n = n.saturating_add(revoked),
            Err(e) => tracing::warn!(error = ?e, "access: cannot revoke tunnel tokens"),
        }
    }
    n
}
