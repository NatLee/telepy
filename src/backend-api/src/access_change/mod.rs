//! 誰能用哪條通道，只在這裡改。
//!
//! [`run`] 一次做一個改動：讀出相關的通道 → 時間到了的先收掉 → 算出誰從什麼變成什麼（[`lines`]）→ 過規矩（[`judge`]）→ 一次寫完 →
//! 照同一份清單檢查連線、寫紀錄、通知。新的改法加在 [`Change`]，規矩、紀錄和寫入就都認得它。寫那幾張表要有 [`AccessTx`]，只有這裡
//! 開得出來，所以沒有別的路可以改。
//!
//! The one place that changes who may use which tunnel.
//!
//! [`run`] makes one change at a time: read the tunnels in question → end what has run out → work out who goes from what
//! to what ([`lines`]) → check the rules ([`judge`]) → write it in one go → check connections, log and tell people, all
//! from that same list. A new kind of change goes into [`Change`], and the rules, the log and the write know it from
//! there. Writing those tables takes an [`AccessTx`], which only this module can open, so there is no other way round.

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
use crate::db::access_world::{self, Scope};
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::parse_db_datetime;
use asked::Shown;
use effects::Round;
use ending::Ending;

/// 一次一個改動：後到的等前一個寫完、記完才讀，所以是照那時候的樣子判斷，紀錄的順序也就是發生的順序。
/// One change at a time: the next reads only once the last is written and logged, so it is judged by how things stand
/// then, and the order in the log is the order things happened in.
#[derive(Default)]
pub struct Gate {
    turn: Mutex<()>,
    /// 有人改過了：在等下一個期限的重新算。/ Something changed: whoever waits for the next end works it out again.
    changed: Notify,
}

impl Gate {
    /// 佔住這一輪，放掉之前沒有別的改動。改動自己會排隊；要用它的是寫別的東西、而那個東西靠現在的樣子站著的人（通道的預設帳號指著它的一個登入帳號）。先拿它再拿
    /// 寫入的鎖，跟改動自己的順序一樣。
    /// Takes the turn: no other change until it is let go. A change queues by itself; this is for whoever writes something else that stands on how things are now
    /// (a tunnel's default account is one of its login accounts). Taken before the write lock, in the order the changes themselves take them.
    pub async fn hold(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().await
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

    /// 這個人的帳號真的啟用或停用了，才有他的名字；本來就是那樣的沒有。/ The person's name when their account really was switched on or off; none when it already was.
    pub fn switched(&self, person: i64) -> Option<&str> {
        let (was, is) = self.before.people.get(&person).zip(self.after.people.get(&person))?;
        (was.active != is.active).then_some(is.name.as_str())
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
    let done = tokio::spawn(async move { make(&state, ask).await }).await;
    done.unwrap_or_else(|e| Err(ApiError::internal(format!("the change was cut short: {e}")).into()))
}

async fn make(state: &AppState, ask: Ask) -> Result<Done, Stopped> {
    if ask.asked.only() {
        return Err(Stopped::Told(what_it_would_do(state, &ask).await?));
    }
    let turn = state.access.turn.lock().await;
    let (before, _) = current(state, &ask.scope()).await?;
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
    ending::keep(state, &ask.actor, &verdict.go_ahead()?.ending).await?;
    let after = write(state, &before, &after).await?;
    let lines = lines(&before, &after);
    Round { before: &before, after: &after, lines: &lines, actor: &ask.actor, changes: &ask.changes, told: &ask.told }.follow_up(state).await;
    drop(turn);
    state.access.changed.notify_waiters();
    let tokens_revoked = revoke_tokens(state, &lines, &ask.changes).await;
    Ok(Done { before, after, lines, tokens_revoked })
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

/// 還沒建立的帳號用這個編號：建立之前就先 [`check`] 它要加入的群組，被擋下來才不會留下一個做到一半的帳號。
/// The number an account has before it is made: the groups it is to join go through [`check`] first, so a refusal leaves no
/// half-made account behind.
pub const NEWCOMER: i64 = 0;

/// 做到檢查為止，什麼都不寫：會改到誰。/ As far as the rules, writing nothing: who it would reach.
pub async fn check(state: &AppState, ask: &Ask) -> Result<Vec<Line>, Stopped> {
    let mut stored = access_world::load(&state.db, &ask.scope()).await?;
    stored.people.insert(NEWCOMER, Person { name: "the new account".to_string(), active: true });
    let (before, after) = turned(&stored, &ask.changes)?;
    Ok(verdict(state, ask, &before, &after).await?.go_ahead()?.lines)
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

/// 這樣改的話誰會多了、少了哪些通道；什麼都不寫。/ Who a change would give or take which tunnels. Writes nothing.
pub async fn preview(state: &AppState, change: Change) -> ApiResult<Value> {
    let changes = [change];
    let (now, then) = what_if(state, &Scope::of(&changes), &changes).await?;
    Ok(answers::preview(&now, &then))
}

/// 這個範圍裡現在算數的群組分享（暫停的不在裡面）。/ The group shares in this scope that count now (paused ones are not among them).
pub async fn active_shares(state: &AppState, scope: &Scope) -> ApiResult<BTreeSet<i64>> {
    Ok(what_if(state, scope, &[]).await?.0.active_shares())
}

/// 刪掉一整條通道：排在正在做的改動後面，所以之後才輪到的改動會發現它不在了。分享跟著通道走，不一人記一行。
/// Deletes a whole tunnel, after the change being made, so one whose turn comes later finds it gone. Its shares go with it, with
/// no line for each person. `tell` and `published`: see [`db::tunnels::delete_and`].
pub async fn delete_tunnel<L, P>(state: &AppState, id: i64, tell: impl AsyncFnOnce(&mut SqliteConnection, &db::tunnels::Tunnel) -> sqlx::Result<L>, published: impl FnOnce() -> P) -> sqlx::Result<Option<(L, P)>> {
    let _turn = state.access.turn.lock().await;
    db::tunnels::delete_and(&state.db, id, tell, published).await
}

/// 時間到了的都收掉，把群組給的對齊。/ Ends everything whose time has come and brings what the groups give in line.
pub async fn settle_due(state: &AppState) -> ApiResult<Ended> {
    let _turn = state.access.turn.lock().await;
    Ok(current(state, &Scope { everything: true, ..Scope::default() }).await?.1)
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

/// 管不了這條通道、或帳號已經停用的人，馬上擋掉：連會改到誰都不說。
/// Someone who does not manage the tunnel, or whose account is off, is turned away at once: they are not even told who it would reach.
async fn verdict(state: &AppState, ask: &Ask, before: &World, after: &World) -> Result<Verdict, Stopped> {
    let lines = lines(before, after);
    let no = judge(before, after, &lines, &ask.actor, &ask.changes, ask.back_to_group);
    let answer = no.as_ref().map(|no| answers::refusal(no, before, after, &|path| state.webhooks.link(path)));
    let refused = match (no, answer) {
        (Some(Refusal::NotAManager { .. } | Refusal::SwitchedOff), Some(answer)) => return Err(Stopped::Refused(answer)),
        (_, answer) => answer,
    };
    let ending = ending::ending(state, ask, (before, after), &lines).await?;
    let refused = refused.or_else(|| ending::cannot_keep(&ending));
    Ok(Verdict { lines, ending, refused })
}

/// 這個範圍現在的樣子。時間到了的先收掉、寫好、說出來，才不會算到接下來那個改動的頭上。
/// How the scope stands now. What has run out is ended, written and told first, so the change that follows does not get
/// the credit for it.
async fn current(state: &AppState, scope: &Scope) -> Result<(World, Ended), Stopped> {
    let stored = access_world::load(&state.db, scope).await?;
    let settled = stored.apply(&[])?;
    let mut ended = Ended { at: stored.now.clone(), ..Ended::default() };
    if settled == stored {
        return Ok((stored, ended));
    }
    let settled = write(state, &stored, &settled).await?;
    let lines = overdue(&stored, &settled);
    let round = Round { before: &stored, after: &settled, lines: &lines, actor: &Actor::time(), changes: &[], told: &BTreeSet::new() };
    round.follow_up(state).await;
    (ended.shares, ended.temporary) = round.ended();
    Ok((settled, ended))
}

async fn write(state: &AppState, before: &World, after: &World) -> Result<World, Stopped> {
    let mut tx = AccessTx::begin(&state.db).await?;
    let written = access_world::write(&mut tx, before, after).await?;
    tx.commit().await?;
    Ok(written)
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
