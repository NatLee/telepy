//! 長請求在自己的 task 裡跑完：刪通道、盤點 / 改名 / 換連線方式都要一兩分鐘，前面的代理（Nginx 預設 60 s、
//! Nginx Proxy Manager 約 90 s、Cloudflare 100 s）會先放棄這個請求回 504。axum 在連線斷掉時直接丟掉 handler 的 future，
//! 做到一半的刪除或交接就停在半路。這裡把工作交給 `tokio::spawn`：請求斷了工作照樣做完。
//! 瀏覽器在 `X-Telepy-Request` 帶一個自己產生的代號時，做完會送 `REQUEST-FINISHED {request, what, tunnel_id, status,
//! body}` 給發出請求的人（body 就是原本的回應），前端 `lib/longRequest.ts` 在請求被切斷時等它。做的途中也可以一直說做到哪：網頁聽
//! `REQUEST-PROGRESS`（[`run_telling`]），請求被切斷了也還聽得到；命令列沒有通知可收，每一步與結果直接在回應裡送來
//! （[`run_with_steps`]）。這裡的每個回應都帶著請求的代號（[`signed`]）：代理自己回的 502 / 504 沒有，頁面憑它分得出來。
//!
//! Long requests run to the end in their own task: deleting a tunnel and surveying / renaming / switching a device's
//! service take a minute or two, and a proxy in front gives up first with a 504 (Nginx 60 s by default, Nginx Proxy
//! Manager ~90 s, Cloudflare 100 s). axum drops the handler's future when the connection goes, which stopped a delete or
//! a handover halfway. The work is spawned instead, so a cut request still finishes. When the browser sent its own id in
//! `X-Telepy-Request`, the person gets `REQUEST-FINISHED {request, what, tunnel_id, status, body}` (body = the response
//! it would have had); the frontend's `lib/longRequest.ts` waits for it when its request was cut. The work can also say how
//! far it is all along: a page hears `REQUEST-PROGRESS` ([`run_telling`]), and goes on hearing it once its request was cut. A
//! command line has no such notifications: it can have the steps and the result in the answer itself ([`run_with_steps`]).
//! Every answer from here carries the request's id ([`signed`]): a proxy's own 502 / 504 does not, which is how a page tells them apart.

use std::convert::Infallible;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::{Stream, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinHandle};

use crate::error::{ApiError, ApiResult};
use crate::hub::Hub;
use crate::state::AppState;
use crate::util::Locked;

/// 瀏覽器給這個請求的代號。/ The header with the browser's id for this request.
pub const REQUEST_HEADER: &str = "x-telepy-request";

/// 代號：1–64 個英數字、`-`、`_`；其他的當沒帶。純函式。/ The request id: 1–64 of `[A-Za-z0-9_-]`, else none. Pure.
pub fn request_id(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(REQUEST_HEADER)?.to_str().ok()?.trim();
    let ok = !raw.is_empty() && raw.len() <= 64 && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| raw.to_string())
}

/// 請求帶了代號，回應就帶著同一個：看到它就知道是 Telepy 回的，不是前面的代理。
/// A request with an id gets it back on its answer: whoever sees it knows that Telepy answered, not a proxy in front.
pub async fn signed(req: Request, next: Next) -> Response {
    let id = request_id(req.headers()).and_then(|id| HeaderValue::from_str(&id).ok());
    let mut answer = next.run(req).await;
    if let Some(id) = id {
        answer.headers_mut().insert(REQUEST_HEADER, id);
    }
    answer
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

/// 拿掉這些欄位，裡面每一層都是。純函式。/ Takes these fields out, at any depth. Pure.
fn leave_out(value: &mut Value, fields: &[&str]) {
    match value {
        Value::Object(map) => {
            map.retain(|field, _| !fields.contains(&field.as_str()));
            map.values_mut().for_each(|v| leave_out(v, fields));
        }
        Value::Array(all) => all.iter_mut().for_each(|v| leave_out(v, fields)),
        _ => {}
    }
}

/// 在自己的 task 裡跑 `work`，等它做完回傳它的結果；請求被切斷時 task 照樣跑完，做完通知 `user_id`（有代號時）。
/// Run `work` in its own task and return its result; a cut request does not stop it, and `user_id` is told when it ends
/// (when the browser sent an id).
pub async fn run<F>(state: &AppState, user_id: i64, headers: &HeaderMap, what: &'static str, tunnel_id: Option<i64>, work: F) -> ApiResult<Json<Value>>
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    ended(what, begin(state, user_id, headers, what, tunnel_id, &[], work).await)
}

/// [`run`] 的 task；`unsaid` 的欄位不放進做完的通知（[`run_telling_without`]）。/ [`run`]'s task; the `unsaid` fields are left out of the finish notice ([`run_telling_without`]).
fn begin<F>(state: &AppState, user_id: i64, headers: &HeaderMap, what: &'static str, tunnel_id: Option<i64>, unsaid: &'static [&'static str], work: F) -> JoinHandle<ApiResult<Json<Value>>>
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    let request = request_id(headers);
    let hub = state.hub.clone();
    tokio::spawn(async move {
        let result = work.await;
        if let Some(id) = request {
            let mut end = finished_message(&id, what, tunnel_id, &result);
            leave_out(&mut end, unsaid);
            hub.notify_user(user_id, &end);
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

/// 數字最密多久說一次（[`Told::count`]）。/ How often numbers are said at most ([`Told::count`]).
const COUNT_EVERY: Duration = Duration::from_millis(250);

/// 工作邊做邊說做到哪（[`run_telling`]、[`run_with_steps`]）；沒有人要聽就什麼都不送。說的是「現在在做什麼」：下一句蓋掉這一句，
/// 漏了一句也沒關係。/ Lets the work say how far it is while it runs ([`run_telling`], [`run_with_steps`]); with nobody listening
/// nothing is sent. What it says is what is being done now: the next takes the place of the last, and one that gets lost does no harm.
#[derive(Default)]
pub struct Told {
    to: Option<Listener>,
    /// 不說的欄位（[`Told::without`]）。/ Fields that are not said ([`Told::without`]).
    kept_back: Vec<&'static str>,
    /// 上一次說的。/ What was said last.
    said: Mutex<Value>,
    /// 上次說數字是什麼時候。/ When numbers were last said.
    counted: Mutex<Option<Instant>>,
}

enum Listener {
    /// 這個請求自己的回應。/ The request's own answer.
    Answer(mpsc::UnboundedSender<Value>),
    /// 發出請求的人的網頁，憑它給這個請求的代號認。/ The pages of whoever asked; the page that did knows it by the id it gave.
    Page { hub: Arc<Hub>, user: i64, request: String },
}

impl Told {
    fn to(listener: Listener) -> Self {
        Self { to: Some(listener), ..Self::default() }
    }

    /// 聽的人不該知道的欄位：之後的每一步都不說。/ Fields that are not for whoever listens: no step says them from here on.
    pub fn without(mut self, fields: &'static [&'static str]) -> Self {
        self.kept_back.extend(fields);
        self
    }

    /// 現在在做什麼。跟上一句一樣就不再說：拿掉名字和數目之後（[`Self::without`]），說了幾次本身就是數目。
    /// What is being done now. Not said again when it is what was said last: with the names and numbers kept back
    /// ([`Self::without`]), how often it is said would be the number.
    pub fn say(&self, step: &Value) {
        let Some(to) = &self.to else { return };
        let mut step = step.clone();
        leave_out(&mut step, &self.kept_back);
        if std::mem::replace(&mut *self.said.locked(), step.clone()) == step {
            return;
        }
        match to {
            // 請求走了：沒有人聽，工作照做。/ The request went away: nobody listens, the work goes on.
            Listener::Answer(to) => drop(to.send(step)),
            Listener::Page { hub, user, request } => hub.notify_user(*user, &json!({ "action": "REQUEST-PROGRESS", "request": request, "told": step })),
        }
    }

    /// [`Self::say`]，給一直在變的數字：剛說過就不說，免得一個大資料夾送出幾萬則；換了一步的第一個馬上說。
    /// [`Self::say`] for numbers that keep changing: not again right after the last, or a large folder would send tens of thousands. The first
    /// one of another step is said at once.
    pub fn count(&self, step: &Value) {
        if self.to.is_none() {
            return;
        }
        let another = self.said.locked().get("step") != step.get("step");
        let mut counted = self.counted.locked();
        if another || counted.is_none_or(|at| at.elapsed() >= COUNT_EVERY) {
            *counted = Some(Instant::now());
            drop(counted);
            self.say(step);
        }
    }
}

/// `far(n, of)`：做了幾個、共幾個，一直在變。/ `far(n, of)`: how many are done, of how many, changing all the time.
pub fn far(told: &Arc<Told>, step: &'static str) -> impl Fn(u64, u64) + Send + Sync + 'static {
    let told = told.clone();
    move |n, of| told.count(&json!({ "step": step, "n": n, "of": of }))
}

/// 開工的那一步：[`run_telling`] 自己先說，不管那件事多久之後才有得說。頁面聽到了就知道請求送到了，之後被切斷也等結果。
/// The step that says the work has begun. [`run_telling`] says it itself, however long it takes until the work has something to say: a page that
/// heard it knows that its request arrived, and waits for the result when it is cut after that.
pub const BEGUN: &str = "begun";

/// [`run`]，做的途中說的每一步都送給發出請求的人（`REQUEST-PROGRESS {request, told}`，請求帶了代號時），第一步是 [`BEGUN`]。會被拒絕、頁面會再問
/// 一次的事（看不看得到、確認是你、參數不對）要在呼叫它**之前**做完：在裡面拒絕，頁面拿同一個代號再送一次時會把那次拒絕當成結果。
/// [`run`], with every step the work says while it runs sent to whoever asked (`REQUEST-PROGRESS {request, told}`, when the request
/// has an id), [`BEGUN`] first. What can be refused and asked again (access, confirming it is you, a bad request) has to be settled
/// **before** this is called: refused inside, a page that sends the request again under the same id would take that refusal for the result.
pub async fn run_telling<F>(state: &AppState, user_id: i64, headers: &HeaderMap, what: &'static str, tunnel_id: Option<i64>, work: impl FnOnce(Told) -> F) -> ApiResult<Json<Value>>
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    run_telling_without(state, user_id, headers, what, tunnel_id, &[], work).await
}

/// [`run_telling`]，`unsaid` 的欄位不放進任何通知，步驟和做完的那一則都是，裡面每一層都是。通知送到這個人登入的每一個瀏覽器，回應只給發出請求的那一個：
/// 那一個才看得到的（確認過是你才開得了的檔案），就只在回應裡。
/// [`run_telling`], with the `unsaid` fields left out of every notice, the steps' and the finish's, at any depth. A notice reaches every browser this person is signed in
/// with, the answer only the one that asked: what only that one may see (files that open once you confirmed it's you) is in the answer alone.
pub async fn run_telling_without<F>(state: &AppState, user_id: i64, headers: &HeaderMap, what: &'static str, tunnel_id: Option<i64>, unsaid: &'static [&'static str], work: impl FnOnce(Told) -> F) -> ApiResult<Json<Value>>
where
    F: Future<Output = ApiResult<Json<Value>>> + Send + 'static,
{
    let told = request_id(headers).map_or_else(Told::default, |request| Told::to(Listener::Page { hub: state.hub.clone(), user: user_id, request })).without(unsaid);
    told.say(&json!({ "step": BEGUN }));
    ended(what, begin(state, user_id, headers, what, tunnel_id, unsaid, work(told)).await)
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
    let task = begin(state, user_id, headers, what, tunnel_id, &[], work(Told::to(Listener::Answer(to))));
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

    /// 一直在變的數字：每一種的第一個馬上說，剛說過的不說，隔一會兒又說；說「在做什麼」的每一句都說，除非跟上一句一樣（不說的欄位拿掉之後）。
    /// Numbers that keep changing: the first of each step is said at once, not again right after it, and again a little later; what is being done is said every
    /// time, unless it is what was said last (without the fields that are kept back).
    #[test]
    fn numbers_are_said_now_and_then_and_each_step_once() {
        let hub = Arc::new(Hub::new());
        let mut hears = hub.subscribe_user(7);
        let told = Told::to(Listener::Page { hub: hub.clone(), user: 7, request: "r1".into() });
        let mut said = || -> Vec<Value> { std::iter::from_fn(|| hears.try_recv().ok()).map(|raw| serde_json::from_str::<Value>(&raw).unwrap()["message"].clone()).collect() };
        for done in 1..=1000 {
            told.count(&json!({ "step": "delete", "done": done }));
        }
        assert_eq!(said(), [json!({ "action": "REQUEST-PROGRESS", "request": "r1", "told": { "step": "delete", "done": 1 } })]);
        told.count(&json!({ "step": "plan", "done": 1 }));
        assert_eq!(said().len(), 1, "the first number of another step isn't held back");
        told.say(&json!({ "step": "seal" }));
        told.say(&json!({ "step": "health" }));
        assert_eq!(said().iter().map(|m| m["told"]["step"].clone()).collect::<Vec<_>>(), ["seal", "health"]);
        *told.counted.locked() = Instant::now().checked_sub(COUNT_EVERY);
        told.count(&json!({ "step": "delete", "done": 1001 }));
        assert_eq!(said().len(), 1);
        let told = told.without(&["accounts", "n"]);
        for step in [json!({ "step": "write", "accounts": ["pi"], "n": 1 }), json!({ "step": "write", "accounts": ["root"], "n": 2 }), json!({ "step": "read" }), json!({ "step": "write", "n": 3 })] {
            told.say(&step);
        }
        assert_eq!(said().iter().map(|m| m["told"].clone()).collect::<Vec<_>>(), [json!({ "step": "write" }), json!({ "step": "read" }), json!({ "step": "write" })], "how many there are can't be counted");
        let counted = Arc::new(Told::to(Listener::Page { hub: hub.clone(), user: 7, request: "r2".into() }));
        far(&counted, "verify")(5, 10);
        assert_eq!(said(), [json!({ "action": "REQUEST-PROGRESS", "request": "r2", "told": { "step": "verify", "n": 5, "of": 10 } })]);
        // 沒有人聽：什麼都不送，也不會出錯。/ Nobody listens: nothing is sent, and nothing goes wrong.
        Told::default().count(&json!({}));
        assert_eq!(said(), Vec::<Value>::new());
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
