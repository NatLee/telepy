//! `/ws/remote-browser/{session_id}/`：把 kasm-browser 的 KasmVNC websocket 透明中繼到前端（RemoteBrowserConsumer）。
//! 握手順序（VNC 是 server 先說話，不能漏 greeting）：auth → 後端連上游、回 `{"type":"ready"}` → 前端把同一條
//! WS 交給 KasmVNC client、回 `{"type":"begin"}` → 後端才開始 pump 上游→前端。前端→上游不需等 begin。
//! 關閉碼：4404 session 不存在、4403 無權限、4011 上游連不上、4013 上游關閉。斷線即收整個 session。

use std::time::Duration;

use axum::extract::ws::{Message, Utf8Bytes, WebSocket};
use base64::Engine;
use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message as UpMsg;
use tokio_tungstenite::{connect_async_with_config, MaybeTlsStream, WebSocketStream};

use super::{auth, close, close_with, send, send_json, Heartbeat, CLOSE_ENDED};
use crate::client_ip::ClientMeta;
use crate::db;
use crate::permissions::{self, Permission};
use crate::state::AppState;

type Upstream = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const PATH_CANDIDATES: [&str; 4] = ["/websockify", "/", "/api/vnc", "/websocket"];

fn candidates(state: &AppState, ws_port: u16) -> Vec<String> {
    let cfg = &state.config;
    let mut paths = vec![cfg.kasm_ws_path.clone()];
    paths.extend(PATH_CANDIDATES.iter().filter(|p| **p != cfg.kasm_ws_path).map(|p| p.to_string()));
    let mut schemes = vec![cfg.kasm_ws_scheme.clone()];
    if cfg.kasm_ws_scheme != "ws" {
        schemes.push("ws".to_string());
    }
    let mut out = Vec::new();
    for s in &schemes {
        for p in &paths {
            out.push(format!("{s}://{}:{ws_port}{p}", cfg.kasm_host));
        }
    }
    out
}

async fn connect_one(state: &AppState, url: &str) -> anyhow::Result<Upstream> {
    let mut req = url.into_client_request()?;
    let headers = req.headers_mut();
    // KasmVNC 要求 legacy 的 Sec-WebSocket-Origin（缺了回 404 "failed websocket checks"）。
    headers.insert("Sec-WebSocket-Origin", format!("http://{}", state.config.kasm_host).parse()?);
    if !state.config.kasm_ws_subprotocol.is_empty() {
        headers.insert("Sec-WebSocket-Protocol", state.config.kasm_ws_subprotocol.parse()?);
    }
    if !state.config.kasm_ws_user.is_empty() {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", state.config.kasm_ws_user, state.config.kasm_ws_password));
        headers.insert("Authorization", format!("Basic {token}").parse()?);
    }
    let cfg = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
    let (ws, _) = tokio::time::timeout(Duration::from_secs(8), connect_async_with_config(req, Some(cfg), false)).await??;
    Ok(ws)
}

async fn connect_upstream(state: &AppState, ws_port: u16) -> anyhow::Result<(Upstream, String)> {
    let mut last = None;
    for url in candidates(state, ws_port) {
        match connect_one(state, &url).await {
            Ok(ws) => return Ok((ws, url)),
            Err(e) => {
                tracing::debug!(url, error = %e, "remote-browser(vnc): upstream candidate failed");
                last = Some(e);
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no upstream websocket candidate connected")))
}

pub async fn handle(state: AppState, mut socket: WebSocket, session_id: String, meta: ClientMeta) {
    let (user, _, mut signout) = match auth::first_message(&state, &mut socket).await {
        Ok(v) => v,
        Err(0) => return,
        Err(code) => {
            close(&mut socket, code).await;
            return;
        }
    };
    if let Err(code) = auth::require_feature(&state, &user, crate::features::Feature::RemoteBrowser).await {
        close_with(&mut socket, code, crate::features::Feature::RemoteBrowser.id()).await;
        return;
    }
    // 只有開這個 session 的人接得上：session id 不是通行證，別人的跟不存在的一樣。
    // Only whoever started the session may attach: its id is not a pass, and someone else's looks like a missing one.
    let Some(session) = state.remote_browser.get_own(&session_id, user.id) else {
        tracing::warn!(session_id, user = %user.username, "remote-browser(vnc): unknown session, or not this person's");
        close(&mut socket, 4404).await;
        return;
    };
    let Some(ws_port) = session.ws_port else {
        close(&mut socket, 4404).await;
        return;
    };
    let allowed = match db::tunnels::by_id(&state.db, session.server_id).await {
        Ok(Some(t)) => permissions::check_access(&state.db, user.id, &t, Permission::View).await.unwrap_or(false),
        _ => false,
    };
    if !allowed {
        tracing::warn!(user = %user.username, server_id = session.server_id, "remote-browser(vnc): access denied");
        close(&mut socket, 4403).await;
        return;
    }
    let (mut upstream, url) = match connect_upstream(&state, ws_port).await {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(session_id, ws_port, error = %e, "remote-browser(vnc): cannot connect upstream ws");
            close(&mut socket, 4011).await;
            return;
        }
    };
    if !send_json(&mut socket, &json!({"type": "ready"})).await {
        let _ = upstream.close(None).await;
        return;
    }
    tracing::info!(session_id, url, "remote-browser(vnc): bridged session");
    let mut presence = state.presence.join(crate::presence::Entry::new(session.server_id, user.id, &user.username, crate::presence::Kind::Browser, meta.ip).as_account(&session.username));
    let opened_at = session.start_target.as_deref().map(|t| format!("opened at {t}"));
    let audit = crate::session_audit::ConsoleSession::open_for_with(&state, crate::session_audit::ConsoleKind::Browser, session.server_id, (user.id, &user.username), Some(&session.username), opened_at.as_deref()).await;
    crate::session_audit::webhook_started(&state, session.server_id, user.id, &user.username, "browser", Some(&session.username)).await;
    let mut heartbeat = Heartbeat::new(&state.config);

    // VNC WS 連著 = session 在用：每 20s 續命（伺服器端計時，不受瀏覽器背景分頁節流影響）。
    let keepalive = {
        let state = state.clone();
        let sid = session_id.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(20)).await;
                state.remote_browser.ping(&state.db, &sid).await;
            }
        })
    };

    // 桌面大小的上限（網站設定）：這條連線期間固定。/ The desktop size limit (a site setting), fixed for this connection.
    let max_resolution = db::settings::get_solo(&state.db).await.map(|s| crate::remote_browser::max_resolution(&s)).unwrap_or(crate::remote_browser::DEFAULT_MAX_RESOLUTION);
    let mut begun = false;
    let mut close_code: Option<u16> = None;
    let mut ended_by: Option<String> = None;
    let mut ended_note: Option<String> = None;
    let mut signed_out: Option<String> = None;
    loop {
        tokio::select! {
            incoming = heartbeat.recv(&mut socket) => match incoming {
                Some(Ok(Message::Text(t))) => {
                    if !begun && serde_json::from_str::<serde_json::Value>(&t).ok().and_then(|v| v.get("type").and_then(|x| x.as_str()).map(|x| x == "begin")).unwrap_or(false) {
                        begun = true;
                    }
                }
                Some(Ok(Message::Binary(b))) => {
                    // 要求改桌面大小且超過上限：等比縮回來再送。/ A resize request above the limit goes on scaled down.
                    let b = match crate::remote_browser::clamp_set_desktop_size(&b, max_resolution) {
                        Some(smaller) => smaller.into(),
                        None => b,
                    };
                    if upstream.send(UpMsg::Binary(b)).await.is_err() {
                        close_code = Some(4013);
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            // 有人從即時 session 頁結束了它。/ Someone ended it from the live sessions page.
            by = presence.ended() => {
                ended_note = Some(presence.ended_note(&by));
                ended_by = Some(by);
                break;
            }
            // 這個瀏覽器的登入被撤銷了。/ This browser's sign-in was revoked.
            reason = signout.ended() => {
                signed_out = Some(reason);
                break;
            }
            up = upstream.next(), if begun => match up {
                Some(Ok(UpMsg::Binary(b))) => {
                    if !send(&mut socket, Message::Binary(b)).await { break; }
                }
                Some(Ok(UpMsg::Text(t))) => {
                    if !send(&mut socket, Message::Text(Utf8Bytes::from(t.to_string()))).await { break; }
                }
                Some(Ok(UpMsg::Ping(_))) | Some(Ok(UpMsg::Pong(_))) | Some(Ok(UpMsg::Frame(_))) => {}
                Some(Ok(UpMsg::Close(_))) | None | Some(Err(_)) => {
                    close_code = Some(4013);
                    break;
                }
            },
        }
    }
    keepalive.abort();
    // 人已經走了：先移出「使用中」再收尾（收 kasm session 要一點時間）。/ Leave presence before the teardown.
    drop(presence);
    audit.close_with(&state, ended_note.as_deref()).await;
    if let Some(by) = &ended_by {
        close_with(&mut socket, CLOSE_ENDED, by).await;
    } else if let Some(reason) = &signed_out {
        close_with(&mut socket, auth::CLOSE_SIGNED_OUT, reason).await;
    } else if let Some(code) = close_code {
        close(&mut socket, code).await;
    }
    let _ = upstream.close(None).await;
    // WS 一斷即結束整個 session（收 ssh + kasm）；idle reaper 當後備。
    state.remote_browser.stop(&state.db, &session_id).await;
}
