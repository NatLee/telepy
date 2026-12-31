//! `/ws/notifications/`：使用者通知群組（NotificationConsumer）。推播形狀 `{"message": {...}}`。
//!
//! 頁面上的東西靠通知保持最新，所以「從哪一刻起不會漏」和「漏了」都要說：訂閱好了送一次 `{"type":"ready"}`（在它之前讀到的
//! 可能已經舊了）；來不及送而丟掉一些時，留著的都送完再送一次 `NOTICES-MISSED`（重讀的要比留著的那些都新）。頁面都是重讀一次
//! （`lib/websocket.ts`）。
//! What a page shows is kept current by notices, so it is told from when on none is missed and when some were:
//! `{"type":"ready"}` once subscribed (what was read before it may be old by now); when some were dropped because the
//! socket could not keep up, one `NOTICES-MISSED` after the last of those that were kept (what is read then has to be
//! newer than all of them). A page reads again on either (`lib/websocket.ts`).

use axum::extract::ws::{Message, WebSocket};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

use super::{auth, close, is_ping, send_json, send_text};
use crate::state::AppState;

/// 丟過通知、還沒跟頁面說：留著的再送出幾則之後才說。數目在丟掉的那一刻就定了，之後才來的不算：通知一直來也輪得到它；說之前
/// 又丟了，也不再往後延。
/// Notices were dropped and the page has not been told: how many of those kept go out first. The number is fixed when they
/// are dropped, and what comes later is not counted: notices that keep coming do not put it off, nor does dropping more
/// before it was said.
#[derive(Default)]
struct Owed(Option<usize>);

impl Owed {
    fn dropped(&mut self, kept: usize) {
        self.0 = Some(self.0.map_or(kept, |left| left.min(kept)));
    }

    fn one_out(&mut self) {
        self.0 = self.0.map(|left| left.saturating_sub(1));
    }

    /// 現在該說了嗎；說「該」就算說過了。/ Whether to say so now; answering yes settles it.
    fn due(&mut self) -> bool {
        self.0.take_if(|left| *left == 0).is_some()
    }
}

pub async fn handle(state: AppState, mut socket: WebSocket) {
    let (user, _, mut signout) = match auth::first_message_any(&state, &mut socket).await {
        Ok(v) => v,
        Err(0) => return,
        Err(code) => {
            close(&mut socket, code).await;
            return;
        }
    };
    tracing::info!(user = %user.username, "Notification user authenticated");
    let mut rx = state.hub.subscribe_user(user.id);
    if !send_json(&mut socket, &json!({"type": "ready"})).await {
        return;
    }
    let mut owed = Owed::default();
    loop {
        if owed.due() && !send_json(&mut socket, &json!({"message": {"action": "NOTICES-MISSED"}})).await {
            break;
        }
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(t))) => {
                    if is_ping(&t) && !send_json(&mut socket, &json!({"type": "pong"})).await {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            // 這個瀏覽器的登入被撤銷了（別的裝置、管理員）。/ This browser's sign-in was revoked.
            reason = signout.ended() => {
                super::close_with(&mut socket, auth::CLOSE_SIGNED_OUT, &reason).await;
                break;
            }
            event = rx.recv() => match event {
                Ok(text) => {
                    if !send_text(&mut socket, text.to_string()).await {
                        break;
                    }
                    owed.one_out();
                }
                Err(RecvError::Lagged(n)) => {
                    tracing::warn!(user_id = user.id, dropped = n, "notification socket lagged");
                    owed.dropped(rx.len());
                }
                Err(RecvError::Closed) => break,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::broadcast::{self, error::TryRecvError};

    use super::Owed;

    /// 丟過通知：留著的都送完就說一次，通知一直來、途中又丟了也一樣。/ Notices were dropped: it is said once, after the last
    /// one kept, also while more keep coming and when more are dropped on the way.
    #[test]
    fn what_was_dropped_is_told_though_notices_keep_coming() {
        // 送出幾則之後又一次來了太多；說之前送出了哪些。/ After how many sent too many come again; what went out before it was said.
        for (again_after, before) in [(None, [7, 8, 9, 10]), (Some(2), [7, 8, 16, 17])] {
            let (tx, mut rx) = broadcast::channel(4);
            let mut last = 0;
            let mut come = |n: i32| (0..n).for_each(|_| {
                last += 1;
                tx.send(last).expect("somebody listens");
            });
            come(10);
            let (mut owed, mut sent) = (Owed::default(), Vec::new());
            while !owed.due() {
                assert!(sent.len() < 50, "never said");
                match rx.try_recv() {
                    Ok(n) => {
                        sent.push(n);
                        owed.one_out();
                        // 每送出一則就又來一則。/ One more comes for each that goes out.
                        come(if again_after == Some(sent.len()) { 8 } else { 1 });
                    }
                    Err(TryRecvError::Lagged(_)) => owed.dropped(rx.len()),
                    Err(e) => panic!("{e}"),
                }
            }
            assert_eq!(sent, before);
            assert!(!owed.due(), "said once");
        }
    }
}
