//! 長請求在自己的 task 裡跑完：刪通道、盤點 / 改名 / 換連線方式都要一兩分鐘，前面的代理（Nginx 預設 60 s、
//! Nginx Proxy Manager 約 90 s、Cloudflare 100 s）會先放棄這個請求回 504。axum 在連線斷掉時直接丟掉 handler 的 future，
//! 做到一半的刪除或交接就停在半路。這裡把工作交給 `tokio::spawn`：請求斷了工作照樣做完。
//! 瀏覽器在 `X-Telepy-Request` 帶一個自己產生的代號時，做完會送 `REQUEST-FINISHED {request, what, tunnel_id, status,
//! body}` 給發出請求的人（body 就是原本的回應），前端 `lib/longRequest.ts` 在請求被切斷時等它。命令列沒有通知可收：它可以讓
//! 每一步與結果直接在回應裡送來（[`run_with_steps`]）。
//!
//! Long requests run to the end in their own task: deleting a tunnel and surveying / renaming / switching a device's
//! service take a minute or two, and a proxy in front gives up first with a 504 (Nginx 60 s by default, Nginx Proxy
//! Manager ~90 s, Cloudflare 100 s). axum drops the handler's future when the connection goes, which stopped a delete or
//! a handover halfway. The work is spawned instead, so a cut request still finishes. When the browser sent its own id in
//! `X-Telepy-Request`, the person gets `REQUEST-FINISHED {request, what, tunnel_id, status, body}` (body = the response
//! it would have had); the frontend's `lib/longRequest.ts` waits for it when its request was cut. A command line has no
//! such notifications: it can have the steps and the result in the answer itself ([`run_with_steps`]).

use std::convert::Infallible;
use std::future::Future;
use std::time::Duration;

use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::{Stream, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinHandle};

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// 瀏覽器給這個請求的代號。/ The header with the browser's id for this request.
pub const REQUEST_HEADER: &str = "x-telepy-request";

/// 代號：1–64 個英數字、`-`、`_`；其他的當沒帶。純函式。/ The request id: 1–64 of `[A-Za-z0-9_-]`, else none. Pure.
pub fn request_id(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(REQUEST_HEADER)?.to_str().ok()?.trim();
    let ok = !raw.is_empty() && raw.len() <= 64 && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| raw.to_string())
}

/// 回應本來的狀態碼與 body。/ The status and body the response would have had.
fn status_and_body(result: &ApiResult<Json<Value>>) -> (u16, Value) {
    match result {
        Ok(Json(v)) => (200, v.clone()),
        Err(e) => (e.status.as_u16(), e.body.clone()),
    }
}

/// 做完的通知：狀態碼與原本的回應 body。純函式。/ The finish notification: the status and the response body. Pure.
pub fn finished_message(request: &str, what: &str, tunnel_id: Option<i64>, result: &ApiResult<Json<Value>>) -> Value {
    let (status, body) = status_and_body(result);
    json!({ "action": "REQUEST-FINISHED", "request": request, "what": what, "tunnel_id": tunnel_id, "status": status, "body": body })
}

/// 在自己的 task 裡跑 `work`，等它做完回傳它的結果；請求被切斷時 task 照樣跑完，做完通知 `user_id`（有代號時）。
/// Run `work` in its own task and return its result; a cut request does not stop it, and `user_id` is told when it ends
/// (when the browser sent an id).
pub async fn run<F>(state: &AppState, user_id: i64, headers: &HeaderMap, what: &'static str, tunnel_id: Option<i64>, work: F) -> ApiResult<Json<Value>>
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    ended(what, begin(state, user_id, headers, what, tunnel_id, work).await)
}

/// [`run`] 的 task。/ [`run`]'s task.
fn begin<F>(state: &AppState, user_id: i64, headers: &HeaderMap, what: &'static str, tunnel_id: Option<i64>, work: F) -> JoinHandle<ApiResult<Json<Value>>>
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    let request = request_id(headers);
    let hub = state.hub.clone();
    tokio::spawn(async move {
        let result = work.await;
        if let Some(id) = request {
            hub.notify_users([user_id], &finished_message(&id, what, tunnel_id, &result));
        }
        result
    })
}

fn ended(what: &str, task: Result<ApiResult<Json<Value>>, JoinError>) -> ApiResult<Json<Value>> {
    task.unwrap_or_else(|e| {
        tracing::error!(what, error = %e, "a detached request's task failed");
        Err(ApiError::internal(format!("The work stopped unexpectedly: {e}")))
    })
}

/// 工作邊做邊說做到哪（[`run_with_steps`]）；沒有人要聽就什麼都不送。/ Lets the work say how far it is while it runs
/// ([`run_with_steps`]); with nobody listening nothing is sent.
#[derive(Default)]
pub struct Told(Option<mpsc::UnboundedSender<Value>>);

impl Told {
    pub fn say(&self, step: &Value) {
        if let Some(to) = &self.0 {
            // 請求走了：沒有人聽，工作照做。/ The request went away: nobody listens, the work goes on.
            let _ = to.send(step.clone());
        }
    }
}

/// 請求要邊做邊聽嗎：`Accept` 裡有 `text/event-stream`。/ Whether the request wants to hear the steps: `text/event-stream`
/// in its `Accept`.
fn wants_steps(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT).iter().filter_map(|v| v.to_str().ok()).any(|v| v.split(',').any(|t| t.split(';').next().is_some_and(|t| t.trim().eq_ignore_ascii_case("text/event-stream"))))
}

/// [`run`]，再加上：請求說它聽得懂事件串流（`telepy`）時，工作說的每一步馬上送過去（`event: step`），最後一則是原本的回應
/// （`event: result`，`{status, body}`）。一步都還沒說就結束的（被拒絕）照一般的回應回，狀態碼在該在的地方。不說的人
/// 收到的跟以前一樣。串流一直有東西在動，前面的代理也就不會因為等太久切斷它。`ok` = 做成了的狀態碼。
/// [`run`], and more: when the request says it takes an event stream (`telepy` does), every step the work says goes out
/// at once (`event: step`), and the last event is the response it would have had (`event: result`, `{status, body}`).
/// Work that ends before saying a step (a refusal) gets an ordinary response, with the status where it belongs. Whoever
/// does not say so gets what it always got. With something always moving, a proxy in front does not give up on it either.
/// `ok` = the status when it worked.
pub async fn run_with_steps<F>(state: &AppState, user_id: i64, headers: &HeaderMap, (what, ok): (&'static str, StatusCode), tunnel_id: Option<i64>, work: impl FnOnce(Told) -> F) -> Response
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    let plain = move |result: ApiResult<Json<Value>>| result.map(|body| (ok, body)).into_response();
    if !wants_steps(headers) {
        return plain(run(state, user_id, headers, what, tunnel_id, work(Told::default())).await);
    }
    let (to, mut steps) = mpsc::unbounded_channel();
    let task = begin(state, user_id, headers, what, tunnel_id, work(Told(Some(to))));
    let Some(first) = steps.recv().await else { return plain(ended(what, task.await)) };
    let told = futures::stream::unfold((Some(first), steps, Some(task)), move |(first, mut steps, mut task)| async move {
        let next = match first {
            Some(step) => Some(step),
            None => steps.recv().await,
        };
        let event = match next {
            Some(told) => step(&told),
            None => {
                let result = ended(what, task.take()?.await);
                let (status, body) = status_and_body(&result);
                last(if result.is_ok() { ok.as_u16() } else { status }, &body)
            }
        };
        Some((event, (None, steps, task)))
    });
    event_stream(told)
}

/// 做到哪的一則。/ One event saying how far it is.
pub fn step(told: &Value) -> Event {
    Event::default().event("step").data(told.to_string())
}

/// 最後一則：原本的回應。/ The last event: the response it would have had.
pub fn last(status: u16, body: &Value) -> Event {
    Event::default().event("result").data(json!({ "status": status, "body": body }).to_string())
}

/// 事件串流的回應（`telepy` 用 `Api::json_told` 讀）：[`step`]…，最後一則 [`last`]。
/// An event stream as a response (`telepy` reads it with `Api::json_told`): [`step`]s, then one [`last`].
pub fn event_stream(events: impl Stream<Item = Event> + Send + 'static) -> Response {
    // `X-Accel-Buffering`：Nginx（和 Nginx Proxy Manager）預設先攢再送。/ Nginx (and Nginx Proxy Manager) collects an
    // answer before passing it on unless told not to.
    let unbuffered = [(HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"))];
    (unbuffered, Sse::new(events.map(Ok::<_, Infallible>)).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))).into_response()
}

/// 在自己的 task 裡跑到完，呼叫的人（請求）走了也一樣；錯誤只有 task 本身停了（panic、runtime 關了）。[`run`] 與通道身分
/// 的變更（提交了就一定換手）都用它。/ Run in a task of its own to the end, even if the caller (a request) goes away; the
/// only error is the task itself stopping (a panic, the runtime shutting down). [`run`] and a tunnel's identity change
/// (once committed, hands always change) use it.
pub async fn to_the_end<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Result<T, tokio::task::JoinError> {
    tokio::spawn(work).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(REQUEST_HEADER, HeaderValue::from_str(v).unwrap());
        h
    }

    #[test]
    fn request_ids_are_short_safe_words() {
        assert_eq!(request_id(&headers("r-1a_B")).as_deref(), Some("r-1a_B"));
        assert_eq!(request_id(&headers(" abc ")).as_deref(), Some("abc"));
        assert_eq!(request_id(&headers("")), None);
        assert_eq!(request_id(&headers("a b")), None);
        assert_eq!(request_id(&headers("<script>")), None);
        assert_eq!(request_id(&headers(&"x".repeat(65))), None);
        assert_eq!(request_id(&HeaderMap::new()), None);
    }

    #[test]
    fn only_a_request_that_takes_an_event_stream_hears_the_steps() {
        let accept = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ACCEPT, HeaderValue::from_str(v).unwrap());
            wants_steps(&h)
        };
        assert!(accept("text/event-stream") && accept("application/json, Text/Event-Stream;q=0.9"));
        assert!(!accept("*/*") && !accept("application/json") && !accept("text/event-streams") && !wants_steps(&HeaderMap::new()));
    }

    #[test]
    fn the_finish_message_carries_the_response() {
        let ok: ApiResult<Json<Value>> = Ok(Json(json!({ "deleted": true })));
        let m = finished_message("r1", "tunnel.delete", Some(7), &ok);
        assert_eq!(m["action"], "REQUEST-FINISHED");
        assert_eq!(m["status"], 200);
        assert_eq!(m["body"]["deleted"], true);
        assert_eq!(m["tunnel_id"], 7);
        let err: ApiResult<Json<Value>> = Err(ApiError::error(StatusCode::CONFLICT, "busy"));
        let m = finished_message("r1", "device_install.rename", None, &err);
        assert_eq!(m["status"], 409);
        assert_eq!(m["body"]["error"], "busy");
        assert!(m["tunnel_id"].is_null());
    }
}
