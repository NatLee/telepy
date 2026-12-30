//! 跟著改動失效的通道 token：建立它的人從那一刻起管不了那條通道。說給人聽的、真的留下的、因為留不住而不做的，都照這一份。
//!
//! 要留下的，由動手的人接手，從此由他負責，所以他改完之後也得管得了那條通道，不然一樣會失效。留不住就整個不做：失效的 token
//! 救不回來，而他說了要留。
//!
//! The tunnel tokens that end with a change: from then on whoever made them no longer manages the tunnel. What people are told, what is really
//! kept, and what is not done because it can't be, all go by this one list.
//!
//! Whoever makes the change takes over the ones to keep and answers for them from then on, so they have to manage the tunnel afterwards as well,
//! or the token ends all the same. When it can't be kept nothing is done at all: a token that has ended doesn't come back, and they said to keep it.

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::answers::coded;
use super::lines::Line;
use super::world::World;
use super::{Actor, Ask, Doer};
use crate::api::machine_tokens;
use crate::db;
use crate::db::api_tokens::ApiToken;
use crate::error::{ApiError, ApiResult};
use crate::gateway::event_log::LoggedChange;
use crate::state::AppState;

pub(super) struct Ending {
    token: ApiToken,
    tunnel: db::tunnels::Tunnel,
    /// 建立它的人。/ Whoever made it.
    made_by: String,
    /// 請求說要留下它。/ The request says to keep it.
    to_keep: bool,
    /// 接手的人；None = 動手的人改完就管不了那條通道了。/ Who takes it over; None = whoever makes the change no longer manages the tunnel afterwards.
    keeper: Option<i64>,
}

/// 這次會失效的，照 `lines` 的順序。/ Those that end with this change, in the order of `lines`.
pub(super) async fn ending(state: &AppState, ask: &Ask, (before, after): (&World, &World), lines: &[Line]) -> ApiResult<Vec<Ending>> {
    let mut found = Vec::new();
    for l in lines.iter().filter(|l| l.loses_admin()) {
        let Some(t) = db::tunnels::by_id(&state.db, l.tunnel).await? else { continue };
        let keeper = ask.actor.id().filter(|id| after.manages(l.tunnel, *id));
        for token in machine_tokens::made_by(state, &t, l.person).await? {
            let to_keep = ask.keep_tokens.contains(&token.id);
            found.push(Ending { token, tunnel: t.clone(), made_by: before.name(l.person), to_keep, keeper });
        }
    }
    Ok(found)
}

impl Ending {
    /// 說出來的樣子，和會不會留下。/ How it is told, and whether it is kept.
    pub fn told(&self) -> (Value, bool) {
        let token = json!({ "id": self.token.id, "name": self.token.name, "made_by": self.made_by, "tunnel_id": self.tunnel.id });
        (token, self.to_keep && self.keeper.is_some())
    }
}

/// 要留下卻留不住的：為什麼不做。/ Those that are to be kept and can't be: why it is not done.
pub(super) fn cannot_keep(ending: &[Ending]) -> Option<ApiError> {
    let lost: Vec<&Ending> = ending.iter().filter(|e| e.to_keep && e.keeper.is_none()).collect();
    let on = &lost.first()?.tunnel.host_friendly_name;
    let named: Vec<String> = lost.iter().map(|e| format!("\"{}\"", e.token.name)).collect();
    let tokens: Vec<Value> = lost.iter().map(|e| json!({ "id": e.token.id, "name": e.token.name })).collect();
    let msg = format!("Nothing was done: {} can't be kept. Whoever keeps a tunnel token has to manage \"{on}\", and after this you no longer would. Let it end, or ask somebody who stays an ADMIN to do this.", named.join(", "));
    Some(coded(StatusCode::CONFLICT, "cannot_keep", msg, vec![("tokens", json!(tokens))]))
}

/// 留下該留的，跟那個改動一起成立：沒改成的話，它們也還是原來那個人的。
/// Keeps the ones to keep, holding together with the change they are kept for: when that isn't made, they are still their maker's.
pub(super) async fn keep(state: &AppState, change: &mut LoggedChange, by: &Actor, ending: &[Ending]) -> ApiResult<()> {
    for e in ending.iter().filter(|e| e.to_keep) {
        let Some(keeper) = e.keeper else { continue };
        if let Some(keeper) = db::users::by_id(&state.db, keeper).await? {
            machine_tokens::adopt(change, &e.tunnel, &e.token, &e.made_by, &Doer(keeper, by.clone())).await?;
        }
    }
    Ok(())
}
