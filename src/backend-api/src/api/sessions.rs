//! 即時 session：誰現在連在哪台裝置上（網頁終端機 / 檔案 / 遠端瀏覽器 / 遠端桌面 / 筆電經 gateway 的 ssh / MCP agent），
//! 以及結束其中一個。清單（`?scope=`）：`mine`（預設，管理員也一樣）= 自己的 ∪ 自己擁有或 ADMIN 的隧道上所有人的；
//! `all`（只有管理員，管理區）= 全部。結束：同樣那些，管理員任何一個都能結束。
//! Live sessions: who is connected to which device right now, and ending one. The list (`?scope=`): `mine`
//! (default, admins too) = your own plus everyone's on tunnels you own or ADMIN; `all` (admins only, the admin
//! section) = everything. Ending: the same ones, and admins may end any.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::ViewScope;
use crate::auth::extractor::Delegated;
use crate::auth::AuthUser;
use crate::db::{self, tunnels::Tunnel, users::User};
use crate::error::{ApiError, ApiResult};
use crate::permissions::{self, Permission};
use crate::presence::{Entry, Kind};
use crate::state::AppState;
use crate::util::db_to_iso_utc_z;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list)).routes(routes!(ended)).routes(routes!(end))
}

/// 這個人能管的隧道：{tunnel_id: 隧道}（管理員 = 全部）。權限檢查用這個。/ Tunnels this user manages (all for admins); for permission checks.
pub(super) async fn managed(state: &AppState, me: &User) -> ApiResult<HashMap<i64, Tunnel>> {
    managed_in(state, me, if me.is_superuser { ViewScope::All } else { ViewScope::Mine }).await
}

/// 清單用的範圍：`Mine` = 自己擁有或 ADMIN 的隧道（管理員也一樣），`All` = 全部（呼叫端已確認是管理員）。
/// The list's range: `Mine` = tunnels you own or ADMIN (admins too); `All` = every tunnel (the caller checked admin).
pub(super) async fn managed_in(state: &AppState, me: &User, scope: ViewScope) -> ApiResult<HashMap<i64, Tunnel>> {
    if scope == ViewScope::All {
        return Ok(db::tunnels::all(&state.db).await?.into_iter().map(|t| (t.id, t)).collect());
    }
    let (mine, _) = db::sharing::permission_context(&state.db, me.id).await?;
    Ok(db::tunnels::visible_to(&state.db, me.id)
        .await?
        .into_iter()
        .filter(|t| permissions::effective(me.id, t.user_id, mine.get(&t.id).map(String::as_str)).is_some_and(|e| e.satisfies(Permission::Admin)))
        .map(|t| (t.id, t))
        .collect())
}

/// 看得到、能結束這一筆嗎（純函式）：自己的，或能管那條隧道。/ Visible and endable: your own, or on a tunnel you manage.
pub fn may_end(entry_user: i64, me: i64, manages_tunnel: bool) -> bool {
    entry_user == me || manages_tunnel
}

/// 誰在看哪個 shell：{shell id: [看的人]}。/ Who watches which shell.
fn watchers_by_shell(all: &[Entry]) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for e in all {
        if let Some(w) = &e.watching {
            out.entry(w.shell.clone()).or_default().push(e.username.clone());
        }
    }
    out
}

fn session_json(state: &AppState, e: &Entry, tunnel_name: Option<&str>, me: i64, manages: bool, watchers: &HashMap<String, Vec<String>>) -> Value {
    // MCP agent 的 SSH session：開著幾個互動 shell。/ An MCP agent's SSH session: how many interactive shells are open.
    let shells = (e.kind == Kind::Ai).then(|| state.ai.list().into_iter().find(|s| s.presence_id() == e.id).map(|s| s.shell_count()).unwrap_or(0));
    // 網頁終端機：能管的人拿得到 shell 代號（「看」按鈕），也看得到誰在看。/ Web terminals: the shell id for managers, and who watches.
    let shell = if e.kind == Kind::Terminal { state.shells.by_presence(e.id) } else { None };
    let shell_id = shell.as_ref().filter(|_| manages && e.user_id != me);
    let watched_by = shell.as_ref().and_then(|s| watchers.get(s)).cloned().unwrap_or_default();
    let watching = e.watching.as_ref().map(|w| json!({ "user": { "id": w.user_id, "username": w.username }, "shell_id": w.shell }));
    json!({
        "id": e.id,
        "tunnel": { "id": e.tunnel_id, "name": tunnel_name },
        "user": { "id": e.user_id, "username": e.username },
        "kind": e.kind.as_str(),
        "ip": e.ip,
        "geo": state.geoip.json(e.ip.as_deref()),
        "since": db_to_iso_utc_z(&e.since),
        "client": e.client,
        "via": e.via,
        "shells": shells,
        "detached": super::serialize::detached_json(e),
        "mine": e.user_id == me,
        "shell_id": shell_id,
        "watched_by": watched_by,
        "watching": watching,
    })
}

/// 現在的 session（依開始時間）。/ Live sessions, oldest first.
#[utoipa::path(get, path = "/api/sessions", tag = "Sessions", security(("bearer" = [])), params(("scope" = Option<String>, Query, description = "mine (default, admins too: yours plus everyone's on tunnels you own or ADMIN) or all (admins only)")), responses((status = 200, body = super::schemas::LiveSessions), (status = 403, description = "scope=all from a non-admin (code admin_only)", body = super::schemas::ErrorBody)))]
async fn list(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let scope = ViewScope::parse(q.get("scope").map(String::as_str), me.is_superuser)?;
    // 列哪些：照範圍；能「看」哪些：照權限（管理員在自己的清單裡也能看別人在他隧道上的）。
    // Which to list follows the scope; which may be watched follows the permission.
    let listed = managed_in(&state, &me, scope).await?;
    let managed = managed(&state, &me).await?;
    let mut names: HashMap<i64, String> = managed.iter().map(|(id, t)| (*id, t.host_friendly_name.clone())).collect();
    let mut out = Vec::new();
    let all = state.presence.all();
    let watchers = watchers_by_shell(&all);
    // 「看」要能用終端機。/ Watching needs the terminal feature.
    let can_watch = state.features.allowed(&me, crate::features::Feature::Terminal).await.unwrap_or(false);
    for e in all {
        if !may_end(e.user_id, me.id, listed.contains_key(&e.tunnel_id)) || !d.allows(e.tunnel_id) {
            continue;
        }
        if !names.contains_key(&e.tunnel_id) {
            if let Some(t) = db::tunnels::by_id(&state.db, e.tunnel_id).await? {
                names.insert(t.id, t.host_friendly_name);
            }
        }
        let manages = managed.contains_key(&e.tunnel_id) && can_watch;
        out.push(session_json(&state, &e, names.get(&e.tunnel_id).map(String::as_str), me.id, manages, &watchers));
    }
    Ok(Json(json!({ "sessions": out })))
}

/// 自己最近（十分鐘內）被結束的 session，新的在前：誰結束的、為什麼（失去權限、功能被關掉；人按的沒有）、多久以前。
/// 會自己重連的用戶端（`telepy vpn`）斷線時問這個：是被結束的就停，不是才重連。只有連線型的 session
/// （終端機、檔案、遠端瀏覽器 / 桌面、筆電的 ssh、看別人的終端機）；MCP agent 的 session 有自己的結束紀錄。
/// `lived_ms` = 它從開始到被結束活了多久：用戶端拿來認「是不是我這一條」（同一個人在同一條通道上可以有好幾條
/// 同類的 session，只看結束的時間認不出來）。
/// `lived_ms` = how long it lived from its start to its end: a client uses it to tell "was that mine" (one person may
/// hold several sessions of a kind on one tunnel, and the time of the end alone cannot tell them apart).
/// Your own sessions ended in the last ten minutes, newest first: who ended each, why (access lost, a feature turned
/// off; none when a person pressed End) and how long ago. A client that reconnects by itself (`telepy vpn`) asks this
/// when its connection drops: ended = stop, otherwise reconnect. Only connection sessions (terminal, files, remote
/// browser / desktop, a laptop's ssh, watching); an MCP agent's session has its own close record.
#[utoipa::path(get, path = "/api/sessions/ended", tag = "Sessions", security(("bearer" = [])), responses((status = 200, body = super::schemas::EndedSessions)))]
async fn ended(State(state): State<AppState>, AuthUser(me): AuthUser, d: Delegated) -> ApiResult<Json<Value>> {
    let mut names: HashMap<i64, Option<String>> = HashMap::new();
    let mut out = Vec::new();
    for e in state.presence.recently_ended(me.id) {
        let tunnel_id = e.entry.tunnel_id;
        if !d.allows(tunnel_id) {
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(slot) = names.entry(tunnel_id) {
            slot.insert(db::tunnels::by_id(&state.db, tunnel_id).await?.map(|t| t.host_friendly_name));
        }
        out.push(json!({
            "id": e.entry.id,
            "tunnel": { "id": tunnel_id, "name": names.get(&tunnel_id).cloned().flatten() },
            "kind": e.entry.kind.as_str(),
            "by": e.by,
            "by_me": e.by == me.username,
            "reason": e.why,
            "ms_ago": u64::try_from(e.at.elapsed().as_millis()).unwrap_or(u64::MAX),
            "lived_ms": u64::try_from(e.at.duration_since(e.entry.started).as_millis()).unwrap_or(u64::MAX),
        }));
    }
    Ok(Json(json!({ "ended": out })))
}

/// 結束一個 session：連線收掉（WebSocket 4009，原因 = 誰），MCP agent 的照「從網頁關閉」收；通知本人、記一筆事件。
/// End a session: the connection closes (WebSocket 4009 with who as the reason); an MCP agent session closes as
/// "closed from the web". The user is told and a gateway event is written.
#[utoipa::path(delete, path = "/api/sessions/{id}", tag = "Sessions", security(("bearer" = [])), params(("id" = u64, Path, description = "Session id from GET /api/sessions")), responses((status = 204, description = "Ended"), (status = 404, body = super::schemas::ErrorBody)))]
async fn end(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<u64>) -> ApiResult<StatusCode> {
    let not_found = || ApiError::not_found("Session not found");
    let entry = state.presence.get(id).ok_or_else(not_found)?;
    let managed = managed(&state, &me).await?;
    if !may_end(entry.user_id, me.id, managed.contains_key(&entry.tunnel_id)) {
        return Err(not_found());
    }
    if !end_entry(&state, &entry, &me.username, None).await {
        return Err(not_found());
    }
    let tunnel = db::tunnels::by_id(&state.db, entry.tunnel_id).await?;
    let name = tunnel.as_ref().map(|t| t.host_friendly_name.clone()).unwrap_or_default();
    let kind = entry.kind.as_str();
    if entry.user_id != me.id {
        state.hub.notify_user(
            entry.user_id,
            &json!({ "action": "SESSION-ENDED", "tunnel_id": entry.tunnel_id, "kind": kind, "by": me.username,
                     "details": format!("{} ended your {kind} session on \"{name}\"", me.username) }),
        );
    }
    let ip = entry.ip.as_deref().unwrap_or("-");
    let port = tunnel.as_ref().and_then(|t| u16::try_from(t.reverse_port).ok());
    state
        .gateway
        .event("session_ended", None, port, Some(entry.tunnel_id), format!("{} ended {}'s {kind} session on {name} (from {ip})", me.username, entry.username))
        .await;
    Ok(StatusCode::NO_CONTENT)
}

/// 結束一個進行中的 session（MCP agent session、agent 的瀏覽器、或有 socket 迴圈在等的那些）；不在了 = false。
/// 功能權限被關掉時（`features::end_denied_sessions`）也走這裡。
/// Ends one live session (an MCP agent session, an agent browser, or one with a socket loop); false when it is gone.
/// Also used when a feature is turned off (`features::end_denied_sessions`).
/// `why`：附在結束事件上的原因（網頁終端機寫進 `terminal_close`）。/ `why`: the reason for the close event.
pub async fn end_entry(state: &AppState, entry: &crate::presence::Entry, by: &str, why: Option<&str>) -> bool {
    let id = entry.id;
    if entry.kind == Kind::Ai {
        let Some(ai) = state.ai.list().into_iter().find(|s| s.presence_id() == id) else { return false };
        crate::ai::close(state, &ai.id, crate::ai::CloseReason::ClosedByUser).await;
    } else if let Some(b) = state.ai.browsers.list().into_iter().find(|b| b.presence_id() == id) {
        // agent 開的遠端瀏覽器：沒有 WebSocket 迴圈在等，直接收掉並記下是誰。/ An agent browser has no socket loop: close it here.
        crate::ai::browser::close(state, &b.id, crate::ai::CloseReason::ClosedByUser, Some(by)).await;
    } else if match why {
        Some(why) => state.presence.end_because(id, by, why),
        None => state.presence.end(id, by),
    }
    .is_none()
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::may_end;

    #[test]
    fn who_may_end_a_session() {
        assert!(may_end(7, 7, false), "your own");
        assert!(may_end(7, 9, true), "someone else's on a tunnel you manage");
        assert!(!may_end(7, 9, false), "someone else's elsewhere");
    }
}
