//! 做到一半被叫停（Ctrl+C、關掉終端機、`kill`、讀輸出的那一方走了）時要收拾的東西：寫到一半的暫存檔、伺服器上開著的 session。
//! 做之前先登記怎麼收（[`Undo::add`]），做完拿掉（[`Undo::done`]）；[`guarded`] 跑一段工作，被叫停就把還登記著的都收掉、
//! 說一句現在是什麼狀況（讀的那一方走了就不說：沒人在讀）、照那個訊號結束（shell 裡是 130、141）。收拾時再按一次 Ctrl+C 就直接走。
//!
//! What has to be put right when a command is stopped halfway (Ctrl+C, a closed terminal, `kill`, the reader of the
//! output leaving): a half-written temporary file, a session open on the server. Say how before doing it ([`Undo::add`])
//! and take it back when it is done ([`Undo::done`]); [`guarded`] runs the work, and when it is stopped it undoes whatever
//! is still listed, says where things stand (not when the reader left: nobody reads) and ends by that signal (130, 141 in
//! a shell). Ctrl+C again while it does so leaves at once.

use std::collections::BTreeMap;
use std::sync::{mpsc, Condvar, Mutex};
use std::time::{Duration, Instant};

use telepy_carrier::Locked;

use crate::signals::{leave, Stop, Why};
use crate::ui;

/// 等正在打開的東西有結果最多多久（開 session 要先連到裝置）。/ How long to wait for what is just being opened (a session first connects to the device).
const OPENING_MAX: Duration = Duration::from_secs(10);

type Step<'a> = Box<dyn FnOnce() + Send + 'a>;

#[derive(Default)]
struct State<'a> {
    stopping: bool,
    /// 送出去了、還不知道開成沒有的。/ Asked for, not known yet whether it opened.
    opening: usize,
    next: u64,
    steps: BTreeMap<u64, Step<'a>>,
    /// 開著的東西怎麼關；上面那些是在它裡面做的，所以最後才關。/ How to close what is open; the steps above were made inside it, so it closes last.
    closing: BTreeMap<u64, Step<'a>>,
}

#[derive(Default)]
pub struct Undo<'a> {
    state: Mutex<State<'a>>,
    changed: Condvar,
}

/// 登記的一件事。/ One listed step.
#[derive(Debug, Clone, Copy)]
pub struct Key(u64);

/// 正在打開的東西；丟掉 = 沒開成。/ Something being opened; dropped = it did not open.
pub struct Opening<'u, 'a> {
    undo: &'u Undo<'a>,
}

/// 正在停：這條執行緒不再往下做，等程式結束。/ Stopping: this thread does no more and waits for the program to end.
fn wait_for_the_end() -> ! {
    loop {
        std::thread::park();
    }
}

impl State<'_> {
    fn key(&mut self) -> u64 {
        let key = self.next;
        self.next = key.saturating_add(1);
        key
    }
}

/// 同時全部做完。/ All of them at once.
fn all_of(steps: BTreeMap<u64, Step<'_>>) {
    std::thread::scope(|scope| {
        for step in steps.into_values() {
            scope.spawn(step);
        }
    });
}

impl<'a> Undo<'a> {

    /// 還沒被叫停才往下。/ Go on only while nobody asked to stop.
    fn going(&self) -> std::sync::MutexGuard<'_, State<'a>> {
        let state = self.state.locked();
        if state.stopping {
            drop(state);
            wait_for_the_end();
        }
        state
    }

    /// 要做一件收不回來的事之前問一聲：已經被叫停就不做了（`exec` 開好 session 之後才送指令、上傳的下一段）。
    /// Asked before something that can't be taken back: once stopped it is not done (`exec` sending the command after its session opened, an upload's next part).
    pub fn go_on(&self) {
        drop(self.going());
    }

    /// 登記怎麼收。/ List how to undo what is about to be done.
    pub fn add(&self, step: impl FnOnce() + Send + 'a) -> Key {
        self.add_with(step, || ()).0
    }

    /// 登記並馬上做：兩件是同一件事，不會剛好在中間被叫停而收了還沒做的。
    /// List it and do it at once: one thing, so a stop can't fall between and undo what is only made afterwards.
    pub fn add_with<T>(&self, step: impl FnOnce() + Send + 'a, make: impl FnOnce() -> T) -> (Key, T) {
        let mut state = self.going();
        let key = state.key();
        state.steps.insert(key, Box::new(step));
        (Key(key), make())
    }

    /// 做完了，不用收。/ Done: nothing to undo.
    pub fn done(&self, key: Key) {
        self.settle(key, || ());
    }

    /// 最後一步（改名成正式的檔名）與「不用收了」是同一件事：不會剛改完名就被當成沒做完收掉。
    /// The last step (renaming onto the final name) and "nothing to undo" are one: it can't be undone just after it was made.
    pub fn settle<T>(&self, key: Key, last: impl FnOnce() -> T) -> T {
        let mut state = self.going();
        let out = last();
        state.steps.remove(&key.0);
        state.closing.remove(&key.0);
        out
    }

    /// 要去打開一樣東西了（還不知道會不會成）；沒開成就丟掉它。/ About to open something that may or may not work out; drop it when it did not.
    pub fn opening(&self) -> Opening<'_, 'a> {
        let mut state = self.going();
        state.opening = state.opening.saturating_add(1);
        Opening { undo: self }
    }

    /// 停下來：等正在打開的有結果，把做到一半的同時收掉，再關掉開著的。回傳收了幾件。/ Stop: wait for what is being opened, undo what is half done (all at once), then close what is open. Returns how many.
    fn undo(&self, opening_max: Duration) -> usize {
        let since = Instant::now();
        let mut state = self.state.locked();
        state.stopping = true;
        while state.opening > 0 {
            let left = opening_max.saturating_sub(since.elapsed());
            if left.is_zero() {
                break;
            }
            state = self.changed.wait_timeout(state, left).map_or_else(|e| e.into_inner().0, |(s, _)| s);
        }
        let (steps, closing) = (std::mem::take(&mut state.steps), std::mem::take(&mut state.closing));
        drop(state);
        let count = steps.len().saturating_add(closing.len());
        all_of(steps);
        all_of(closing);
        count
    }
}

impl<'a> Opening<'_, 'a> {
    /// 開成了，這樣收。停的時候也登記得進去：[`Undo::undo`] 等的就是它。/ It opened, and this undoes it. Taken even while stopping: that is what [`Undo::undo`] waits for.
    pub fn opened(self, step: impl FnOnce() + Send + 'a) -> Key {
        let mut state = self.undo.state.locked();
        let key = state.key();
        state.closing.insert(key, Box::new(step));
        Key(key)
    }
}

impl Drop for Opening<'_, '_> {
    fn drop(&mut self) {
        let mut state = self.undo.state.locked();
        state.opening = state.opening.saturating_sub(1);
        drop(state);
        self.undo.changed.notify_all();
    }
}

/// 不管 `work` 怎麼結束（出錯也算）都告訴等訊號的執行緒「做完了」。工作最後那一次寫入撞上關掉的管子時，這裡就說
/// 讀的那一方走了：不留給聽鈴的執行緒跟程式結束去賽跑（輸了就是照常結束，不是 SIGPIPE）。
/// Tells the thread waiting for signals that the work ended, however it did. When the work's last write met the closed
/// pipe, this says the reader left, instead of leaving it to a race between the thread hearing the bell and the end of
/// the program (lost, it would end as usual, not by SIGPIPE).
struct Ended(mpsc::Sender<Option<Why>>);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(crate::signals::reader_left_already().then_some(Why::ReaderLeft));
    }
}

/// 跑 `work`；中途被叫停就收拾 `undo` 裡登記著的，印 `said`（拿到收了幾件），照那個訊號結束。一個指令只用一次。
/// Run `work`; when it is stopped halfway, undo what `undo` lists, print `said` (given how many there were), and end by that signal. Once per command.
pub fn guarded<T>(undo: &Undo<'_>, said: impl Fn(usize) -> String + Sync, work: impl FnOnce() -> T) -> T {
    let (tell, told) = mpsc::channel();
    let ended = Ended(tell.clone());
    let asked = Mutex::new(false);
    // 放掉時 SIGPIPE 回到預設：工作做完之後（`--json` 的結果、最後的統計）寫進關掉的管子照舊立刻結束。
    // Dropped, SIGPIPE is back at its default: after the work (the `--json` result, the closing tally) a write into a closed pipe ends the program at once, as before.
    let _reader = crate::signals::watch_with_reader(move |why| {
        let again = std::mem::replace(&mut *asked.locked(), true);
        // 工作已經做完了（沒有人在聽）就直接走；再按一次 Ctrl+C 也是。終端機關掉時 HUP 常常來兩次（shell 一次、系統一次），那不是催；
        // 讀的那一方走了之後，收拾時的寫入也不是（那個鈴本來就只響一次）。
        // Leave when the work is over (nobody listens), or on Ctrl+C once more. A closed terminal often sends HUP twice (the
        // shell's and the system's): that is no hurry; nor are the writes while cleaning up after the reader left (that bell rings once anyway).
        if again {
            if why == Why::Signal(Stop::CtrlC) {
                leave(why);
            }
        } else if tell.send(Some(why)).is_err() {
            leave(why);
        }
    });
    std::thread::scope(|scope| {
        let said = &said;
        scope.spawn(move || {
            if let Ok(Some(why)) = told.recv() {
                ui::abandon_progress();
                // 讀的那一方走了：收拾跟其他的停一樣（慢的時候在終端機上看得到「Stopping」，那時再按 Ctrl+C 才是催），只是
                // 不多說那一句：管線裡每跑一次就多一行。/ The reader left: undone like any other stop (when it is slow a
                // terminal shows "Stopping", and only then is another Ctrl+C a hurry), but without the sentence: in a
                // pipeline that would be one more line on every run.
                let count = ui::wait(ts!("Stopping"), || undo.undo(OPENING_MAX));
                if why != Why::ReaderLeft {
                    ui::over_spinner(|| ui::say(ui::Mark::Off, &said(count)));
                }
                leave(why);
            }
        });
        let _ended = ended;
        work()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn stopping_undoes_what_is_listed_and_waits_for_what_is_opening() {
        let (kept, undone) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let undo = Undo::default();
        // 先開的、裡面的東西收完才關。/ Opened first, closed once what is inside it is undone.
        undo.opening().opened(|| {
            assert_eq!(undone.swap(100, Ordering::SeqCst), 1);
        });
        let finished = undo.add(|| {
            kept.fetch_add(1, Ordering::SeqCst);
        });
        undo.add(|| {
            undone.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(undo.settle(finished, || "renamed"), "renamed");
        drop(undo.opening());
        let late = undo.opening();
        let count = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                // 停下來之後才知道開成了：一樣收得到。/ It turns out open only after the stop: undone all the same.
                late.opened(|| {
                    kept.fetch_add(10, Ordering::SeqCst);
                });
            });
            undo.undo(Duration::from_secs(20))
        });
        assert_eq!((count, undone.load(Ordering::SeqCst), kept.load(Ordering::SeqCst)), (3, 100, 10));
    }

    #[test]
    fn something_that_never_opens_does_not_hold_the_stop_forever() {
        let undo = Undo::default();
        let _never = undo.opening();
        let since = Instant::now();
        assert_eq!(undo.undo(Duration::from_millis(80)), 0);
        assert!(since.elapsed() >= Duration::from_millis(80));
    }
}
