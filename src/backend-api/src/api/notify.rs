//! Django signals / view 內的通知呼叫，集中成幾個 helper。
//! Notification helpers mirroring the Django signals and in-view `send_notification_to_*` calls.

use std::sync::{Arc, OnceLock};

use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::Response;
use serde_json::json;

use crate::db::{self, tunnels::Tunnel};
use crate::state::AppState;

/// 瀏覽器分頁自己取的代號（`lib/tabId.ts`，每個請求都帶）：通知裡帶回去，發出變更的那個分頁就不必再重讀一次。
/// The id a browser tab gives itself (`lib/tabId.ts`, on every request): echoed in the notification, so the tab that
/// made the change need not read again.
pub const TAB_HEADER: &str = "x-telepy-tab";

/// 這個請求驗證出來是誰：[`key_sources`] 放進請求的空位，`AuthUser` 驗證成功時填上。
/// Who a request turned out to be: a slot [`key_sources`] puts in the request and `AuthUser` fills on success.
#[derive(Clone, Default)]
pub struct Who(pub Arc<OnceLock<i64>>);

/// 回應上的標記：這次寫入其實什麼都沒改（例如再加一次已在清單上的金鑰、把群組成員寫回原樣），[`key_sources`] 就不通知。
/// 判斷的規則只有一條：這個人在那一塊看到的內容，寫入前後一樣（[`unchanged_if`]）。
/// The response's marker: this write changed nothing after all (a key re-added to a list it is on, a group's members
/// written back as they were), so [`key_sources`] sends nothing. One rule decides it: what the person sees of that
/// part is the same before and after the write ([`unchanged_if`]).
#[derive(Clone, Copy, Debug)]
pub struct SourcesUnchanged;

/// handler 回傳的第一個部分：一樣就帶上標記。/ The first part of a handler's answer: the marker when nothing changed.
pub type Unchanged = Option<axum::Extension<SourcesUnchanged>>;

pub fn unchanged_if(same: bool) -> Unchanged {
    same.then_some(axum::Extension(SourcesUnchanged))
}

/// 這條路徑的成功寫入會改變「一把金鑰怎麼到一台裝置」的哪一塊；None = 不會。
/// - `keys`：個人金鑰（新增、改、刪、換群組）
/// - `key-groups`：金鑰群組（成員、授予）
/// - `tunnel-groups`：通道群組（成員、順序、一條通道換組）
/// - `device-keys`：裝置金鑰清單上的直接加入 / 帳號 / 移除
///
/// Which part of "how a key reaches a device" a successful write to this path changes; None = none.
pub fn source_scope(path: &str) -> Option<&'static str> {
    let path = path.trim_end_matches('/');
    if path.starts_with("/api/reverse/user/key-groups") {
        return Some("key-groups");
    }
    if path.starts_with("/api/reverse/tunnel-groups") {
        return Some("tunnel-groups");
    }
    if path == "/api/reverse/user/keys" || path.strip_prefix("/api/reverse/user/keys/").is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())) {
        return Some("keys");
    }
    let rest = path.strip_prefix("/api/reverse/server/")?;
    let (id, tail) = rest.split_once('/')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match tail.split_once('/') {
        None if tail == "group" => Some("tunnel-groups"),
        None if tail == "device-keys" => Some("device-keys"),
        Some(("device-keys", key)) if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) => Some("device-keys"),
        _ => None,
    }
}

/// 同一個人在別的分頁（或 CLI、MCP）改了金鑰、金鑰群組、通道群組或裝置清單：成功之後通知這個人的每個連線
/// `KEY-SOURCES-CHANGED {scope, tab}`，開著的金鑰頁 / 通道頁就重讀——不然另一個分頁會拿舊的清單去判斷、甚至整組寫回去。
/// `tab` = 發出請求的分頁（它自己已經知道，略過）。規則只有一條、掛在整個 API 上，新的寫入路徑只要在
/// [`source_scope`] 認得就會通知，不必每個 handler 各自記得。
///
/// The same person changed keys, key groups, tunnel groups or a device's list in another tab (or the CLI, or over
/// MCP): after the write succeeded every connection of theirs gets `KEY-SOURCES-CHANGED {scope, tab}` and open keys /
/// tunnels pages read again — otherwise the other tab judges by an old list, or writes a whole set back from it.
/// `tab` = the tab that sent the request (it already knows and skips it). One rule on the whole API: a new write path
/// is covered once [`source_scope`] knows it, with nothing for each handler to remember.
pub async fn key_sources(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let reads = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let Some(scope) = (!reads).then(|| source_scope(req.uri().path())).flatten() else {
        return next.run(req).await;
    };
    let tab = req.headers().get(TAB_HEADER).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).map(str::to_string);
    let who = Who::default();
    req.extensions_mut().insert(who.clone());
    let res = next.run(req).await;
    if res.status().is_success() && res.extensions().get::<SourcesUnchanged>().is_none() {
        if let Some(user_id) = who.0.get() {
            state.hub.notify_user(*user_id, &json!({ "action": "KEY-SOURCES-CHANGED", "scope": scope, "tab": tab }));
        }
    }
    res
}

/// owner + 所有被分享者。/ Owner plus every sharee.
pub async fn tunnel_audience(state: &AppState, tunnel: &Tunnel) -> sqlx::Result<Vec<i64>> {
    let mut ids = vec![tunnel.user_id];
    ids.extend(db::sharing::sharee_ids(&state.db, tunnel.id).await?);
    Ok(ids)
}

/// `notify_reverse_server_authorized_keys_changed`（post_save / post_delete signal）。
pub async fn tunnel_updated(state: &AppState, tunnel: &Tunnel) -> sqlx::Result<()> {
    let audience = tunnel_audience(state, tunnel).await?;
    state.hub.notify_users(
        audience,
        &json!({
            "action": "UPDATED-TUNNELS",
            "details": format!("Tunnel '{}' has been updated", tunnel.host_friendly_name),
            "tunnel_id": tunnel.id,
        }),
    );
    Ok(())
}

/// `_notify_tunnel_users(tunnel, action, details)`
pub async fn tunnel_users(state: &AppState, tunnel: &Tunnel, action: &str, details: &str) -> sqlx::Result<()> {
    let audience = tunnel_audience(state, tunnel).await?;
    state.hub.notify_users(audience, &json!({ "action": action, "details": details, "tunnel_id": tunnel.id }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::source_scope;

    #[test]
    fn write_paths_that_change_key_sources_are_recognised() {
        for (path, scope) in [
            ("/api/reverse/user/keys", Some("keys")),
            ("/api/reverse/user/keys/12", Some("keys")),
            ("/api/reverse/user/keys/12/", Some("keys")),
            ("/api/reverse/user/key-groups", Some("key-groups")),
            ("/api/reverse/user/key-groups/3/grants/9", Some("key-groups")),
            ("/api/reverse/tunnel-groups/order", Some("tunnel-groups")),
            ("/api/reverse/server/7/group", Some("tunnel-groups")),
            ("/api/reverse/server/7/device-keys", Some("device-keys")),
            ("/api/reverse/server/7/device-keys/12", Some("device-keys")),
            // 讀檔 / 同步 / 稽核不是來源的變更（同步自己有 DEVICE-KEYS-UPDATED）。/ Reads, sync and audit don't change sources.
            ("/api/reverse/server/7/device-keys/sync", None),
            ("/api/reverse/server/7/authorized-keys/remove", None),
            ("/api/reverse/server/7/ssh-check", None),
            ("/api/reverse/user/keys/devices", None),
            ("/api/reverse/user/keys/limits", None),
            ("/api/reverse/server/keys/7", None),
            ("/api/reverse/server/x/group", None),
            ("/api/user/settings", None),
        ] {
            assert_eq!(source_scope(path), scope, "{path}");
        }
    }
}
