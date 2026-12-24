//! 傳到一半的帳本：兩邊的暫存檔、正在換檔名的、直接寫進去的、已經好了幾個。被叫停時照它收拾，說的那句話也從它來。
//! The books of a copy under way: temporary files on both sides, what is taking its final name, what is written straight
//! in, how many are done. A stop is put right by it, and the sentence said then comes from it.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use telepy_carrier::Locked;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::far::{Far, Open};
use super::paths::Place;

/// 收拾最多花多久。/ How long putting things right may take.
const HALT_MAX: Duration = Duration::from_secs(10);

/// 寫到一半的暫存檔。/ A temporary file that is half written.
#[derive(Clone)]
enum Half {
    There { part: String, open: Option<Arc<Open>> },
    Here(PathBuf),
}

#[derive(Default)]
struct State {
    stopping: bool,
    /// 不等了：還在等結果的不等，能刪的先刪。/ In a hurry: what has no result yet is not waited for.
    hurried: bool,
    next: u64,
    halves: BTreeMap<u64, Half>,
    /// 送出去了、要等結果的一步；有名字的 = 正在換成正式的檔名。/ A step sent whose result has to be known; one with a name = it is taking its final name.
    settling: BTreeMap<u64, Option<String>>,
    /// 直接寫進目的地的（還沒寫完）。/ Written straight into the target (not finished).
    straight: BTreeMap<u64, String>,
    /// 直接寫到一半失敗了的：不完整。/ Written straight in and failed halfway: incomplete.
    spoiled: Vec<String>,
    /// 收不掉的暫存檔。/ Temporary files that could not be removed.
    left: Vec<String>,
    files: usize,
    done: usize,
}

#[derive(Default)]
pub struct Ledger {
    state: Mutex<State>,
    /// 要等結果的又少了一個。/ One less to wait for.
    settled: Notify,
    far: OnceLock<Arc<Far>>,
    /// 裝置上的暫存檔在訊息裡怎麼寫。/ How messages write the device's temporary files.
    place: Place,
}

/// 帳本裡的一筆。/ One entry.
#[derive(Debug, Clone, Copy)]
pub struct Key(u64);

impl State {
    fn key(&mut self) -> u64 {
        let key = self.next;
        self.next = key.saturating_add(1);
        key
    }
}

impl Ledger {
    pub fn at(place: &Place) -> Ledger {
        Ledger { place: place.clone(), ..Ledger::default() }
    }

    fn shown(&self, half: &Half) -> String {
        match half {
            Half::There { part, .. } => crate::clean::line(&self.place.shown(part)).into_owned(),
            Half::Here(part) => part.display().to_string(),
        }
    }

    /// 接通了；停下來時要靠它刪裝置上的暫存檔。/ Connected: a stop removes the device's temporary files through it.
    pub fn connected(&self, far: Arc<Far>) {
        let _ = self.far.set(far);
    }

    /// 總共幾個檔案。/ How many files there are.
    pub fn files(&self, files: usize) {
        self.state.locked().files = files;
    }

    /// 還沒被叫停才往下；停了就不再往下做，等程式結束。/ Go on only while nobody asked to stop; after that this does no more and waits for the program to end.
    async fn going<T>(&self, then: impl FnOnce(&mut State) -> T) -> T {
        let going = {
            let mut state = self.state.locked();
            (!state.stopping).then(|| then(&mut state))
        };
        match going {
            Some(out) => out,
            None => std::future::pending().await,
        }
    }

    pub async fn go_on(&self) {
        self.going(|_| ()).await;
    }

    /// 要在裝置上建立這個暫存檔了：先登記再建立。/ About to make this temporary file on the device: listed first, made after.
    pub async fn half_there(&self, part: &str) -> Key {
        self.half(Half::There { part: part.to_string(), open: None }).await
    }

    pub async fn half_here(&self, part: PathBuf) -> Key {
        self.half(Half::Here(part)).await
    }

    async fn half(&self, half: Half) -> Key {
        self.going(|state| {
            let key = state.key();
            state.halves.insert(key, half);
            Key(key)
        })
        .await
    }

    /// 打開了；Windows 上要先關掉才刪得掉。/ Open now; on Windows it has to be closed before it can be removed.
    pub fn opened(&self, key: Key, opened: &Arc<Open>) {
        if let Some(Half::There { open, .. }) = self.state.locked().halves.get_mut(&key.0) {
            *open = Some(opened.clone());
        }
    }

    /// 做一步要知道結果的事：停下來時會等它。`name` = 它是在換成正式的檔名，等不到結果就要照實說。
    /// A step whose result has to be known: a stop waits for it. `name` = it is taking its final name, and when no answer comes that is said.
    pub async fn settle<T>(&self, name: Option<&str>, step: impl Future<Output = T>) -> T {
        let key = self
            .going(|state| {
                let key = state.key();
                state.settling.insert(key, name.map(str::to_string));
                key
            })
            .await;
        let out = step.await;
        self.state.locked().settling.remove(&key);
        self.settled.notify_one();
        out
    }

    /// 換上去了（在 [`Ledger::settle`] 裡叫）。/ It is in place (called inside [`Ledger::settle`]).
    pub fn placed(&self, key: Key) {
        let mut state = self.state.locked();
        state.halves.remove(&key.0);
        state.straight.remove(&key.0);
        state.done = state.done.saturating_add(1);
    }

    /// 這一筆不用收了：暫存檔已經刪掉或根本沒建立；直接寫的那個沒有動到。
    /// Nothing to put right for this one: its temporary file is removed or was never made; the one written straight in was not touched.
    pub fn undone(&self, key: Key) {
        let mut state = self.state.locked();
        state.halves.remove(&key.0);
        state.straight.remove(&key.0);
    }

    /// 直接寫到一半失敗了：它被動過，之後停下來的那句話要算上它。/ Written straight in and failed halfway: it was touched, and what a later stop says has to count it.
    pub fn spoiled(&self, key: Key) {
        let mut state = self.state.locked();
        if let Some(name) = state.straight.remove(&key.0) {
            state.spoiled.push(name);
        }
    }

    /// 刪不掉（連線斷了）：記下來，最後說。/ It could not be removed (the connection is gone): kept, and said at the end.
    pub fn left(&self, key: Key) {
        let mut state = self.state.locked();
        if let Some(half) = state.halves.remove(&key.0) {
            state.left.push(self.shown(&half));
        }
    }

    /// 直接寫進目的地：停下來它就是不完整的。/ Written straight into the target: a stop leaves it incomplete.
    pub async fn straight(&self, name: &str) -> Key {
        self.going(|state| {
            let key = state.key();
            state.straight.insert(key, name.to_string());
            Key(key)
        })
        .await
    }

    /// 收不掉的暫存檔，與直接寫到一半的。/ Temporary files that could not be removed, and those written in place that were cut short.
    pub fn leftovers(&self) -> (Vec<String>, Vec<String>) {
        let state = self.state.locked();
        (state.left.clone(), state.straight.values().cloned().collect())
    }

    /// 停下來：從這一刻起不再開始新的，排著的檔案內容不送了。之後要 [`Ledger::put_right`]。/ Stop: from this moment nothing new begins and file data still waiting is not sent. [`Ledger::put_right`] comes next.
    pub fn stop(&self) {
        self.state.locked().stopping = true;
        if let Some(far) = self.far.get() {
            far.cut_data();
        }
    }

    /// 等正在換檔名的有結果，刪掉兩邊的暫存檔。/ What is taking its final name is waited for, the temporary files on both sides go.
    pub async fn put_right(&self) {
        let until = Instant::now().checked_add(HALT_MAX).unwrap_or_else(Instant::now);
        let waits = || {
            let state = self.state.locked();
            !state.settling.is_empty() && !state.hurried
        };
        while waits() {
            if tokio::time::timeout_at(until, self.settled.notified()).await.is_err() {
                break;
            }
        }
        let halves = self.state.locked().halves.clone();
        let far = self.far.get();
        let mut removing = FuturesUnordered::new();
        for (key, half) in halves {
            removing.push(async move { (key, gone(far, half).await) });
        }
        // 還沒有回答的留在帳上：可能還在，也可能等一下就刪掉了。/ What has no answer yet stays on the books: it may still be there, and may go in a moment.
        while let Ok(Some((key, gone))) = tokio::time::timeout_at(until, removing.next()).await {
            let mut state = self.state.locked();
            let refused = state.halves.remove(&key).filter(|_| !gone).map(|half| self.shown(&half));
            state.left.extend(refused);
        }
    }

    /// 不等了：[`Ledger::put_right`] 自己在背景做完。/ No more waiting: [`Ledger::put_right`] finishes by itself in the background.
    pub fn hurry(&self) {
        self.state.locked().hurried = true;
        self.settled.notify_one();
    }

    /// 停下來之後說的話；每一句都要是真的。/ What is said after a stop; every word of it has to be true.
    pub fn stopped(&self) -> String {
        let state = self.state.locked();
        let rest = state.files.saturating_sub(state.done);
        let straight: Vec<String> = state.spoiled.iter().chain(state.straight.values()).cloned().collect();
        // 停下來的時候還沒有結果的那幾個改名。/ The renames that had no result when it stopped.
        let unsure: Vec<String> = state.settling.values().flatten().cloned().collect();
        // 沒等它收完、或裝置還沒回答的話，暫存檔可能還在。/ When the putting right was not waited for, or the device has not answered yet, temporary files may still be there.
        let halves: Vec<String> = state.halves.values().map(|half| self.shown(half)).collect();
        let mut said = if state.files == 0 || (state.done == 0 && state.files > 1) {
            ts!("Stopped. Nothing was copied.").to_string()
        } else if rest == 0 {
            ts!("Stopped. The copy had already finished.").to_string()
        } else if state.files == 1 {
            ts!("Stopped. The file was not copied.").to_string()
        } else if !straight.is_empty() || !unsure.is_empty() {
            tr!("Stopped. {} of {} files were copied.", state.done, state.files)
        } else {
            tr!("Stopped. {} of {} files were copied; the others were not changed.", state.done, state.files)
        };
        for (names, text) in [
            (&straight, ts!("Incomplete, because it had to be written in place:")),
            (&unsure, ts!("May or may not have been replaced:")),
            (&state.left, ts!("Could not be removed (a temporary file):")),
            (&halves, ts!("A temporary file may still be there:")),
        ] {
            for name in names {
                said.push_str(&format!("\n{text} {name}"));
            }
        }
        said
    }
}

async fn gone(far: Option<&Arc<Far>>, half: Half) -> bool {
    match half {
        Half::Here(part) => match std::fs::remove_file(&part) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        },
        Half::There { part, open } => {
            let Some(far) = far else { return true };
            far.discard(open.as_deref(), &part).await.is_ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 「其他的沒有動到」只有在真的沒動到時才說。/ "The others were not changed" is only said when they were not.
    #[tokio::test]
    async fn what_a_stop_says_is_true() {
        let ledger = Ledger::default();
        ledger.files(3);
        let first = ledger.straight("a").await;
        ledger.placed(first);
        assert_eq!(ledger.stopped(), "Stopped. 1 of 3 files were copied; the others were not changed.");
        let failed = ledger.straight("b").await;
        ledger.spoiled(failed);
        assert_eq!(ledger.stopped(), "Stopped. 1 of 3 files were copied.\nIncomplete, because it had to be written in place: b");
        let _under_way = ledger.straight("c").await;
        assert!(ledger.stopped().ends_with("place: b\nIncomplete, because it had to be written in place: c"));
        // 失敗的那個已經連原因列過了，傳完的報告不再說一次。/ The failed one is listed with its reason already; the report at the end does not repeat it.
        assert_eq!(ledger.leftovers().1, ["c"]);
    }
}
