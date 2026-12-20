//! 測試裡「等到某件事發生」的唯一一份寫法：每一種等法都有上限，逾時就失敗並說等的是什麼。沒有上限的等待在機器
//! 忙的時候不會失敗、只會卡住，`scripts/check` 就停在那裡。固定的 sleep 也不要拿來代替「等它準備好」：改成等
//! 看得到的結果（狀態、資料庫裡的一列、收到的訊息）。只有在等「時間本身」時（逾期、防抖）才用 sleep。
//!
//! The one way tests wait for something: every wait has a limit, and running out fails with what was awaited. An
//! unbounded wait never fails on a busy machine, it hangs, and `scripts/check` hangs with it. Don't use a fixed sleep
//! for "until it is ready" either: wait for what can be seen (a status, a row, a message). Sleep only when time itself
//! is the subject (an expiry, a debounce).

use std::future::Future;
use std::time::Duration;

/// 平常的上限：比任何正常情況都長得多，機器很忙也夠。/ The usual limit: far above any normal case, enough on a busy machine.
pub const LIMIT: Duration = Duration::from_secs(15);
/// 兩次檢查之間。/ Between two checks.
const STEP: Duration = Duration::from_millis(50);

/// 等到 `done()` 為真，最多 `limit`。/ Wait until `done()` holds, for at most `limit`.
pub async fn until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + limit;
    while !done() {
        pause(what, limit, deadline).await;
    }
}

/// 同 [`until`]，條件要 await（打 API、查資料庫）。一次檢查本身也算在上限裡。
/// Same as [`until`] for a condition that awaits (an API call, a query). A single check counts against the limit too.
pub async fn until_async(what: &str, limit: Duration, mut done: impl AsyncFnMut() -> bool) {
    some(what, limit, async || done().await.then_some(())).await;
}

/// 等到 `get()` 給出值，回傳那個值。/ Wait until `get()` yields a value, and return it.
pub async fn some<T>(what: &str, limit: Duration, mut get: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        match tokio::time::timeout_at(deadline, get()).await {
            Ok(Some(v)) => return v,
            Ok(None) => pause(what, limit, deadline).await,
            Err(_) => expired(what, limit),
        }
    }
}

/// 下一次檢查之前：期限到了就失敗，否則睡一步（不超過期限）。期限過後不會再檢查一次。
/// Before the next check: fail if the deadline has passed, else sleep one step (not past it). No check runs after it.
async fn pause(what: &str, limit: Duration, deadline: tokio::time::Instant) {
    let now = tokio::time::Instant::now();
    if now >= deadline {
        expired(what, limit);
    }
    tokio::time::sleep_until(deadline.min(now + STEP)).await;
    if tokio::time::Instant::now() >= deadline {
        expired(what, limit);
    }
}

fn expired(what: &str, limit: Duration) -> ! {
    panic!("timed out after {limit:?} waiting for {what}")
}

/// 給一個本來可能永遠等下去的 future 加上限（讀 socket、等子程序結束、等通知）。
/// Put a limit on a future that could otherwise wait forever (a socket read, a child's exit, a notification).
pub async fn within<T>(what: &str, limit: Duration, fut: impl Future<Output = T>) -> T {
    match tokio::time::timeout(limit, fut).await {
        Ok(v) => v,
        Err(_) => expired(what, limit),
    }
}
