//! 寫一個改動，每一筆在日誌裡有一行，同一個交易（[`Round::write`]）。寫好之後（[`Round::follow_up`]）：變少的人開著的連線馬上檢查，路由沒通知的人在這裡通知。
//! 都照同一份清單，所以誰也不會漏掉。通知的時候改動已經存好了，哪一步失敗都只記下來。
//! Writes a change, with a line in the log for each entry, in one transaction ([`Round::write`]). Afterwards ([`Round::follow_up`]) the connections of those who have
//! less are checked at once, and whoever the route does not tell is told here. All from the one list, so nobody is missed. The change is stored by the time people are
//! told, so a step that fails there is only logged.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::actor::{Actor, Via};
use super::apply::Change;
use super::headlines::{headlines, Headline};
use super::lines::{Line, Shift};
use super::permit::AccessTx;
use super::told::told as notice;
use super::words;
use super::world::{Row, World};
use crate::api::{access_requests, sharing};
use crate::db::access_world::{self, WriteError};
use crate::gateway::event_log::LoggedChange;
use crate::oidc::directory::rules_ended;
use crate::permissions::Permission;
use crate::state::AppState;
use crate::util::db_to_iso_utc_z;
use crate::webhooks::text::{sentence, Lang};
use crate::webhooks::{Event, Kind};
use crate::{access_recheck, db};

/// 寫好的一個改動（或時間到了的那一輪）；只有 [`Self::write`] 做得出來。/ A change that has been written (or a round of ends); only [`Self::write`] makes one.
pub(super) struct Round<'a> {
    pub before: World,
    pub after: World,
    pub lines: Vec<Line>,
    actor: &'a Actor,
    changes: &'a [Change],
}

fn own(row: &Option<Row>) -> bool {
    row.as_ref().is_some_and(|r| r.group_share.is_none())
}

impl<'a> Round<'a> {
    /// 把 `before` 到 `after` 不同的地方寫進 `change`，連同說它的每一行：提交了就都在，記不下來就什麼都沒改。`differ`：這一輪算的是哪些（`lines` 或 `overdue`）。
    /// Writes what differs between `before` and `after` into `change`, with every line that tells of it: once committed all of it is there, and when it can't be told
    /// nothing has changed. `differ`: which entries this round is about (`lines` or `overdue`).
    pub async fn write(change: &mut LoggedChange, (before, after): (World, &World), differ: fn(&World, &World) -> Vec<Line>, actor: &'a Actor, changes: &'a [Change]) -> Result<Round<'a>, WriteError> {
        let after = access_world::write(&mut AccessTx::of(change.conn()), &before, after).await?;
        let round = Round { lines: differ(&before, &after), before, after, actor, changes };
        for told in round.log() {
            change.tell_about(told.about, told.kind, told.tunnel, &told.text).await?;
        }
        // 指向一個群組的登入規則跟著它走。規則是管理員設的，所以少了幾條要說，排在刪掉它的那一行後面。
        // The sign-in rules pointing at a group go with it. Administrators made those, so how many went is told, after the line about its deletion.
        for (id, group) in round.before.groups.iter().filter(|(id, _)| !round.after.groups.contains_key(id)) {
            if let Some(line) = rules_ended(db::oidc::forget_group_on(change.conn(), *id).await?, actor, "group", &group.label) {
                change.tell("share_group", None, &line).await?;
            }
        }
        Ok(round)
    }

    /// 日誌裡的每一行。改動本身的先說；每個人一行，已經說過這個人的不再說。
    /// Every line for the log. The change itself comes first; then a line for each person, unless one above told of them already.
    fn log(&self) -> Vec<Headline> {
        let headlines = headlines(&self.before, &self.after, self.actor, self.changes);
        let told: BTreeSet<_> = headlines.iter().filter_map(|h| h.tunnel.zip(h.about)).collect();
        let each = self.lines.iter().filter_map(|line| {
            let (kind, text) = match self.ran_out(line) {
                Some((accounts, level)) => ("access_request", format!("temporary access for {} ended: {}", self.after.name(line.person), words::asked(&accounts, 0, level))),
                None if told.contains(&(line.tunnel, line.person)) => return None,
                None => ("share", words::line(line, &self.before, &self.after, self.actor, self.changes)),
            };
            Some(Headline { kind, tunnel: Some(line.tunnel), text, about: Some(line.person) })
        });
        // 不管理通道的人自己做的（退出一個群組、刪掉自己暫停中的群組）：說的是他，不然他讀不到自己做了什麼。
        // Done by somebody who doesn't manage the tunnel (leaving a group, deleting a paused one of theirs): it is about them, or they couldn't read what they did.
        let doer = |tunnel: Option<i64>| self.actor.id().filter(|me| tunnel.is_some_and(|t| !self.before.manages(t, *me)));
        headlines.into_iter().map(|h| Headline { about: h.about.or_else(|| doer(h.tunnel)), ..h }).chain(each).collect()
    }

    /// 提交之後的事。`told`：路由自己會通知的人。/ What comes after the commit. `told`: the people the route tells itself.
    pub async fn follow_up(&self, state: &AppState, told: &BTreeSet<i64>) {
        let on = |some: &dyn Fn(&Line) -> bool| self.lines.iter().filter(|l| some(l)).map(|l| l.tunnel).collect::<BTreeSet<_>>();
        for tunnel in on(&|l| l.was.now.more_than(&l.will.now)) {
            access_recheck::kick(state, Some(tunnel), None);
        }
        state.device_keys.kick_many(on(&|l| l.shift() != Shift::Later));

        let notice = notice(&self.before, &self.after, &self.lines, self.changes, self.actor);
        let tunnels = tunnels(state, on(&|_| true).into_iter().chain(notice.iter().filter_map(|n| n.tunnel)).collect()).await;
        // 一個群組可以有很多人：每條通道的擁有者只收一次重新整理。/ A group can be many people: a tunnel's owner is asked to refresh once.
        let mut owners: BTreeSet<(i64, &str)> = BTreeSet::new();
        for line in &self.lines {
            let Some(t) = tunnels.get(&line.tunnel) else { continue };
            if let Some((accounts, level)) = self.ran_out(line) {
                if let Err(e) = access_requests::tell_ended(state, t, line.person, &words::asked(&accounts, 0, level)).await {
                    tracing::warn!(error = ?e, "access: cannot tell that temporary access ended");
                }
            } else if !told.contains(&line.person) {
                owners.extend(self.tell(state, t, line).map(|action| (t.id, action)));
            }
        }
        for (tunnel, action) in owners {
            if let Some(t) = tunnels.get(&tunnel) {
                state.hub.notify_user(t.user_id, &json!({ "action": action, "tunnel_id": t.id }));
            }
        }
        if let Some(n) = notice {
            // 句子跟 webhook、推播同一份，網頁照自己的語言挑一句。/ The sentence is the webhooks' and the pushes' own; the web picks the one in its language.
            let text = |lang: Lang| sentence(Kind::ShareByCredential, lang, None, &n.data);
            let texts: BTreeMap<&str, String> = Lang::ALL.iter().map(|lang| (lang.as_str(), text(*lang))).collect();
            state.hub.notify_user(n.person, &json!({ "action": "SHARE-BY-CREDENTIAL", "details": text(Lang::En), "texts": texts, "tunnel_id": n.tunnel }));
            let event = Event::new(Kind::ShareByCredential).to([n.person], None).link(n.page).data(n.data);
            state.webhooks.emit(match n.tunnel.and_then(|t| tunnels.get(&t)) {
                Some(t) => event.tunnel(t),
                None => event,
            });
        }
    }

    /// （自己的分享, 暫時的帳號和權限）各有幾個時間到了。/ How many (shares of one's own, temporary accounts and raises) ran out.
    pub fn ended(&self) -> (usize, usize) {
        let shares = self.lines.iter().filter(|l| own(&l.row_before) && !own(&l.row_after)).count();
        let temporary = self.lines.iter().filter_map(|l| self.ran_out(l)).map(|(accounts, level)| accounts.len().saturating_add(level.iter().count())).sum();
        (shares, temporary)
    }

    /// 存取申請給的、時間到了的：哪些帳號，和提高到的權限。那一筆分享本身也結束的話不算，那是另一句話。
    /// What an access request gave and has run out: which accounts, and the level it raised to. Not when the share itself ended
    /// too; that is another sentence.
    fn ran_out(&self, line: &Line) -> Option<(Vec<String>, Option<Permission>)> {
        let (was, is) = (line.row_before.as_ref()?, line.row_after.as_ref()?);
        if self.actor.via != Via::Time || own(&line.row_before) != own(&line.row_after) {
            return None;
        }
        let over = |until: &str| until <= self.after.now.as_str();
        let accounts = &self.before.tunnels.get(&line.tunnel)?.accounts;
        let gone = was.accounts.iter().filter(|(id, until)| until.as_deref().is_some_and(over) && !is.accounts.contains_key(id));
        let gone: Vec<String> = gone.filter_map(|(id, _)| Some(accounts.get(id)?.name.clone())).collect();
        let level = was.raise.as_ref().filter(|r| over(&r.until)).map(|r| r.level);
        (!gone.is_empty() || level.is_some()).then_some((gone, level))
    }

    /// 告訴這個人；回擁有者的畫面要重新整理的話，是哪一種。/ Tells this person; the refresh the owner's page needs, if any.
    fn tell(&self, state: &AppState, t: &db::tunnels::Tunnel, line: &Line) -> Option<&'static str> {
        let (person, tunnel) = (line.person, &t.host_friendly_name);
        if self.actor.via == Via::Time && own(&line.row_before) && !own(&line.row_after) {
            sharing::tell_ended(state, t, (person, &self.after.name(person)), None, &sharing::EndReason::Expired, words::Still::of(&self.after, t.id, person));
            return None;
        }
        let label = |w: &World, row: &Option<Row>| words::giver(w, row.as_ref()).map(|(_, g)| g.label.clone()).unwrap_or_default();
        let event = |kind: Kind| Event::new(kind).tunnel(t).to([person], None).link("/tunnels");
        match (line.shift(), &line.row_before, &line.row_after) {
            (Shift::Gained, _, Some(row)) => {
                let (group, by, level) = (label(&self.after, &line.row_after), self.after.name(row.shared_by), row.level_now().as_str());
                let details = format!("Tunnel \"{tunnel}\" has been shared with you through the group \"{group}\"");
                state.hub.notify_user(person, &json!({ "action": "TUNNEL-SHARED", "details": details, "tunnel_id": t.id, "shared_by": by, "permission_type": level, "group": group }));
                let until = row.expires_at.as_deref().map(db_to_iso_utc_z);
                state.webhooks.emit(event(Kind::ShareReceived).data(json!({ "by": by, "permission": level, "group": group, "expires_at": until })));
                Some("TUNNEL-SHARED")
            }
            (Shift::Lost, ..) => {
                let group = label(&self.before, &line.row_before);
                let details = format!("Your access to tunnel \"{tunnel}\" through the group \"{group}\" has ended");
                state.hub.notify_user(person, &json!({ "action": "TUNNEL-UNSHARED", "details": details, "tunnel_id": t.id }));
                state.webhooks.emit(event(Kind::ShareEnded).data(json!({ "user": self.after.name(person), "reason": "group", "by": null, "group": group })));
                Some("TUNNEL-UNSHARED")
            }
            (_, Some(was), Some(is)) if is.group_share.is_some() && was.level_now() != is.level_now() => {
                let (group, old, new) = (label(&self.after, &line.row_after), was.level_now(), is.level_now());
                let details = format!("Your permission for tunnel \"{tunnel}\" through the group \"{group}\" is now \"{}\"", new.display());
                state.hub.notify_user(person, &json!({ "action": "TUNNEL-PERMISSION-UPDATED", "details": details, "tunnel_id": t.id, "old_permission": old.as_str(), "new_permission": new.as_str() }));
                None
            }
            _ => {
                state.hub.notify_user(person, &json!({ "action": "TUNNEL-USERNAMES-UPDATED", "tunnel_id": t.id }));
                None
            }
        }
    }
}

async fn tunnels(state: &AppState, ids: BTreeSet<i64>) -> BTreeMap<i64, db::tunnels::Tunnel> {
    let mut found = BTreeMap::new();
    for id in ids {
        match db::tunnels::by_id(&state.db, id).await {
            Ok(t) => found.extend(t.map(|t| (id, t))),
            Err(e) => tracing::warn!(error = %e, tunnel_id = id, "access: cannot read a tunnel to tell people about it"),
        }
    }
    found
}
