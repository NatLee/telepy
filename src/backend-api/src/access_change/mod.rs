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
mod headlines;
mod held;
mod lines;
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
use tokio::sync::{Mutex, MutexGuard, Notify};

pub use actor::{Acting, Actor, Via};
pub use answers::{after_end, fallback, without_own, Stopped};
pub use apply::{Change, MemberEdit, Unfit, NEW_SHARE};
pub use asked::Asked;
pub use lines::{lines, overdue, Line, Shift};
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
use crate::permissions::Permission;
use crate::state::AppState;
use crate::util::parse_db_datetime;
use asked::Shown;
use effects::Round;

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
    /// 給測試用：佔住，讓改動排隊。/ For tests: holds the turn, so changes queue up.
    #[doc(hidden)]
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
    /// 對方建的通道 token 要留下哪幾把；從此由動手的人負責。/ Which of the person's tunnel tokens to keep; whoever makes the change answers for them from then on.
    pub keep_tokens: Vec<i64>,
    /// 路由自己會通知這些人和擁有者；其他被影響的人在這裡通知。/ The route tells these people and the owner itself; everyone else affected is told here.
    pub told: BTreeSet<i64>,
    /// 只問會怎樣，或看過清單才來做的。/ Only asking what it would do, or doing what a list has shown.
    pub asked: Asked,
}

impl Ask {
    pub fn new(actor: Actor, changes: Vec<Change>) -> Ask {
        Ask { actor, changes, back_to_group: false, keep_tokens: Vec::new(), told: BTreeSet::new(), asked: Asked::default() }
    }

    /// 要讀的：改動碰得到的，加上動手的人（輪到的時候帳號還在不在用）。
    /// What to read: what the changes can reach, and whoever makes them (whether their account still works by their turn).
    fn scope(&self) -> Scope {
        let mut scope = Scope::of(&self.changes);
        scope.people.extend(self.actor.person.iter().map(|(id, _)| *id));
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
    let done = tokio::spawn(async move { make(&state, ask).await }).await;
    done.unwrap_or_else(|e| Err(ApiError::internal(format!("the change was cut short: {e}")).into()))
}

async fn make(state: &AppState, ask: Ask) -> Result<Done, Stopped> {
    if ask.asked.only() {
        return Err(Stopped::Told(what_it_would_do(state, &ask).await?));
    }
    let turn = state.access.turn.lock().await;
    let (before, _) = current(state, &ask.scope()).await?;
    let after = before.apply(&ask.changes)?;
    let verdict = verdict(state, &ask, &before, &after)?;
    if ask.asked.after_a_look() {
        let now = Shown::of(state, &ask, &before, &after, &verdict.lines).await?;
        ask.asked.still(&now, verdict.refused.as_ref()).map_err(Stopped::Refused)?;
    }
    verdict.go_ahead()?;
    // 要在寫之前：寫完到留下之間，別處的清理可能就把它們撤銷了。/ Before the write: between it and this, a clean-up elsewhere could revoke them.
    keep_tokens(state, &ask, &after).await?;
    let after = write(state, &before, &after).await?;
    let lines = lines(&before, &after);
    Round { before: &before, after: &after, lines: &lines, actor: &ask.actor, changes: &ask.changes, told: &ask.told }.follow_up(state).await;
    drop(turn);
    state.access.changed.notify_waiters();
    let tokens_revoked = revoke_tokens(state, &lines, &ask.changes).await;
    Ok(Done { before, after, lines, tokens_revoked })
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
    verdict(state, ask, &before, &after)?.go_ahead()
}

/// 只是問問：不排隊，什麼都不寫，做到檢查為止。/ Only asked: it takes no turn, writes nothing, and goes as far as the rules.
async fn what_it_would_do(state: &AppState, ask: &Ask) -> Result<Value, Stopped> {
    let (before, after) = turned(&access_world::load(&state.db, &ask.scope()).await?, &ask.changes)?;
    let verdict = verdict(state, ask, &before, &after)?;
    Ok(Shown::of(state, ask, &before, &after, &verdict.lines).await?.told(verdict.refused.as_ref()))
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
/// no line for each person. `published`: see [`db::tunnels::delete_and`].
pub async fn delete_tunnel<P>(state: &AppState, id: i64, published: impl FnOnce() -> P) -> sqlx::Result<P> {
    let _turn = state.access.turn.lock().await;
    db::tunnels::delete_and(&state.db, id, published).await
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

/// 會改到誰，和規矩怎麼說。/ Who it reaches, and what the rules say.
struct Verdict {
    lines: Vec<Line>,
    refused: Option<ApiError>,
}

impl Verdict {
    /// 規矩不擋的話回清單。/ The list, unless the rules say no.
    fn go_ahead(self) -> Result<Vec<Line>, Stopped> {
        self.refused.map_or(Ok(self.lines), |no| Err(Stopped::Refused(no)))
    }
}

/// 管不了這條通道、或帳號已經停用的人，馬上擋掉：連會改到誰都不說。
/// Someone who does not manage the tunnel, or whose account is off, is turned away at once: they are not even told who it would reach.
fn verdict(state: &AppState, ask: &Ask, before: &World, after: &World) -> Result<Verdict, Stopped> {
    let lines = lines(before, after);
    let Some(no) = judge(before, after, &lines, &ask.actor, &ask.changes, ask.back_to_group) else { return Ok(Verdict { lines, refused: None }) };
    let answer = answers::refusal(&no, before, after, &|path| state.webhooks.link(path));
    match no {
        Refusal::NotAManager { .. } | Refusal::SwitchedOff => Err(Stopped::Refused(answer)),
        _ => Ok(Verdict { lines, refused: Some(answer) }),
    }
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

/// 動手的人說要留下的通道 token。改完還是靠自己的設定當「管理」的人，本來就不會失去。
/// The tunnel tokens whoever makes the change says to keep. Someone still ADMIN by their own share loses none anyway.
async fn keep_tokens(state: &AppState, ask: &Ask, after: &World) -> ApiResult<()> {
    let Some((keeper, _)) = ask.actor.person.as_ref().filter(|_| !ask.keep_tokens.is_empty()) else { return Ok(()) };
    let Some(keeper) = db::users::by_id(&state.db, *keeper).await? else { return Ok(()) };
    for change in &ask.changes {
        let Some((tunnel, person)) = change.own_share() else { continue };
        let still = after.rows.get(&(tunnel, person)).is_some_and(|r| r.group_share.is_none() && r.level_now() == Permission::Admin);
        let Some(t) = db::tunnels::by_id(&state.db, tunnel).await?.filter(|_| !still) else { continue };
        machine_tokens::adopt(state, &t, person, &ask.keep_tokens, &keeper).await?;
    }
    Ok(())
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
