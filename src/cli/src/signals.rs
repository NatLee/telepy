//! 要這個程式停下來的訊號：Ctrl+C、關掉終端機、被要求結束（`kill`、關機）。接管之後不再是預設的立刻死掉，由接的人收拾。
//! The signals that ask this program to stop: Ctrl+C, a closed terminal, a request to end (`kill`, a shutdown). Once
//! taken over they no longer end it at once; whoever took them cleans up.
//! 第四種只有要的人拿得到（[`watch_with_reader`]）：讀輸出的那一方走了（SIGPIPE）。/ A fourth only for whoever asks for it
//! ([`watch_with_reader`]): the reader of the output left (SIGPIPE).

use std::sync::atomic::AtomicBool;
#[cfg(unix)]
use std::sync::atomic::Ordering;

/// 哪一種。/ Which one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    CtrlC,
    /// 終端機關掉了：畫面已經沒了；它叫起來的不一定也收到。/ The terminal was closed: nobody sees the output any more, and what
    /// it started was not always told.
    Closed,
    /// 有人要求結束（`kill`）：只有這個程式收到，它叫起來的沒有。/ Asked to end (`kill`): only this program was told, not
    /// what it started.
    Asked,
}

/// 為什麼停：上面三個訊號之一，或讀輸出的那一方走了（`| head -1` 讀夠了：寫進關掉的管子，SIGPIPE）。後者只有
/// [`watch_with_reader`] 給，所以不放進 [`Stop`]：只接那三個的（在這台電腦上的加入、更新）不會因為它停下來（`keeps_running_on_closed_pipes`）。
/// Why it stops: one of the three signals, or the reader of the output left (`| head -1` had enough: a write into the
/// closed pipe, SIGPIPE). Only [`watch_with_reader`] gives the latter, so it is not in [`Stop`]: those that take only the
/// three (a join on this computer, an update) do not stop for it (`keeps_running_on_closed_pipes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Signal(Stop),
    ReaderLeft,
}

/// 照 [`Stop`] 的順序；`None` = 一開始就被設成不理會的。第二個是讀的那一方走了時響的鈴（沒要就是 `None`）。
/// In [`Stop`]'s order; `None` = ignored from the start. The second is the bell rung when the reader left (`None` when
/// not asked for).
#[cfg(unix)]
struct Signals([Option<tokio::signal::unix::Signal>; 3], Option<tokio::net::UnixStream>);
#[cfg(windows)]
struct Signals(tokio::signal::windows::CtrlC, tokio::signal::windows::CtrlClose);

#[cfg(unix)]
fn listen() -> Option<Signals> {
    let one = |sig: i32| if ignored(sig) { Some(None) } else { tokio::signal::unix::signal(tokio::signal::unix::SignalKind::from_raw(sig)).ok().map(Some) };
    Some(Signals([one(libc::SIGINT)?, one(libc::SIGHUP)?, one(libc::SIGTERM)?], None))
}

/// 讀的那一方走了（只記第一次）。/ The reader left (only the first time counts).
#[cfg(unix)]
static READER_LEFT: AtomicBool = AtomicBool::new(false);
/// 鈴的另一頭：訊號處理裡寫一個位元組進去，等訊號的執行緒就醒了。-1 = 沒有。/ The bell's other end: the signal handler
/// writes one byte into it and the thread waiting for signals wakes. -1 = none.
#[cfg(unix)]
static BELL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// SIGPIPE 的處理：不結束，寫入只得到錯誤（EPIPE）；第一次響鈴，之後收拾時寫進那條管子的都不算數。
/// SIGPIPE's handler: no end, the write only gets an error (EPIPE); the first one rings the bell, and the writes into the
/// pipe while cleaning up count for nothing.
#[cfg(unix)]
extern "C" fn reader_left(_: libc::c_int) {
    if !READER_LEFT.swap(true, Ordering::SeqCst) {
        let bell = BELL.load(Ordering::SeqCst);
        if bell >= 0 {
            // SAFETY: `write` is allowed in a signal handler; one byte into a fresh socket never blocks or fails (so errno stays as it was).
            unsafe {
                libc::write(bell, b"!".as_ptr().cast(), 1);
            }
        }
    }
}

/// 讀的那一方已經走了嗎：寫進關掉的管子的那條執行緒一寫完就看得到，不必等鈴（工作最後那一次寫入也算得到）。
/// Whether the reader has left: true as soon as the write into the closed pipe returns, on that very thread, without
/// waiting for the bell (so the work's very last write counts too).
pub fn reader_left_already() -> bool {
    #[cfg(unix)]
    {
        READER_LEFT.load(Ordering::SeqCst)
    }
    #[cfg(not(unix))]
    false
}

/// 拿著 SIGPIPE 的期間；放掉就還原成預設（之後寫進關掉的管子照舊立刻結束）。/ SIGPIPE is held while this lives; dropped,
/// it goes back to the default (a write into a closed pipe ends the program at once again).
pub struct Reader {
    #[cfg(unix)]
    taken: bool,
}

#[cfg(unix)]
fn ours() -> libc::sighandler_t {
    reader_left as extern "C" fn(libc::c_int) as libc::sighandler_t
}

#[cfg(unix)]
impl Drop for Reader {
    fn drop(&mut self) {
        // 只蓋回自己的那個。/ Only over our own handler.
        if self.taken && now(libc::SIGPIPE) == Some(ours()) {
            // SAFETY: SIG_DFL is a valid disposition.
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            }
        }
    }
}

/// 鈴響了（只會響一次，之後一直等下去）。/ The bell rang (it rings once; after that this waits forever).
#[cfg(unix)]
async fn rung(bell: &mut Option<tokio::net::UnixStream>) {
    use tokio::io::AsyncReadExt;
    let mut one = [0u8; 1];
    if let Some(stream) = bell {
        if stream.read(&mut one).await.is_ok_and(|n| n > 0) {
            return;
        }
    }
    std::future::pending().await
}

/// 收拾已經開始，要做完：從現在起不理會 Ctrl+C，直到程式結束。人看到畫面沒動會再按一次；Windows 上那一下沒有人聽就直接把程式
/// 結束，Unix 上會打到正在收路由、名稱設定的小指令（同一個前景群組）。「不理會」會傳給之後叫起來的指令，所以它們也做得完。
/// The clean-up has begun and has to finish: from now on Ctrl+C is ignored until the program ends. People press it again
/// when nothing seems to happen; on Windows a press nobody listens for ends the program at once, on Unix it hits the
/// little commands that are taking routes and name settings back (same foreground group). "Ignored" is inherited by
/// commands started later, so those finish too.
pub fn finish_first() {
    // SAFETY: SIG_IGN is a valid disposition; no handler of ours is involved.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
    }
    // SAFETY: no handler + TRUE = this process (and what it starts) ignores Ctrl+C; no pointer is passed.
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1);
    }
}

/// 叫起這個程式的人要它不理會這個訊號（`nohup`：關掉終端機照樣跑完；腳本裡放到背景的：Ctrl+C 是給前面那個的）。接管就等於推翻它。
/// Whoever started this wants the signal ignored (`nohup`: run on when the terminal closes; a script's background job:
/// Ctrl+C is meant for the one in front). Taking it over would overrule that.
#[cfg(unix)]
pub(crate) fn ignored(sig: i32) -> bool {
    now(sig) == Some(libc::SIG_IGN)
}

/// 這個訊號現在怎麼處理。/ How the signal is handled now.
#[cfg(unix)]
fn now(sig: i32) -> Option<libc::sighandler_t> {
    // SAFETY: with no new action given, `sigaction` only fills in the current one; all-zero is a valid value for the C struct.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        (libc::sigaction(sig, std::ptr::null(), &mut now) == 0).then_some(now.sa_sigaction)
    }
}

#[cfg(unix)]
async fn heard(signal: &mut Option<tokio::signal::unix::Signal>) {
    match signal {
        Some(signal) => {
            signal.recv().await;
        }
        None => std::future::pending().await,
    }
}
#[cfg(windows)]
fn listen() -> Option<Signals> {
    Some(Signals(tokio::signal::windows::ctrl_c().ok()?, tokio::signal::windows::ctrl_close().ok()?))
}

impl Signals {
    async fn next(&mut self) -> Why {
        #[cfg(unix)]
        {
            let [int, hup, term] = &mut self.0;
            tokio::select! {
                _ = heard(int) => Why::Signal(Stop::CtrlC),
                _ = heard(hup) => Why::Signal(Stop::Closed),
                _ = heard(term) => Why::Signal(Stop::Asked),
                _ = rung(&mut self.1) => Why::ReaderLeft,
            }
        }
        #[cfg(windows)]
        tokio::select! {
            _ = self.0.recv() => Why::Signal(Stop::CtrlC),
            _ = self.1.recv() => Why::Signal(Stop::Closed),
        }
    }
}

/// 收拾完了，照原本那個訊號結束：叫這個程式的 shell 看得出它是被停掉的（`for …; do telepy exec …; done` 才會跟著停）。
/// 結束碼在 shell 裡是 130（Ctrl+C）、129、143、141（讀的那一方走了），跟沒接管時一樣。
/// Cleaned up; end by the very signal: the shell that ran this sees it was stopped (so `for …; do telepy exec …; done` stops
/// too). In a shell the exit code is 130 (Ctrl+C), 129, 143 or 141 (the reader left), as if the signal had never been
/// taken over.
pub fn leave(why: Why) -> ! {
    crate::api::let_renewal_finish();
    #[cfg(unix)]
    {
        let sig = match why {
            Why::Signal(Stop::CtrlC) => libc::SIGINT,
            Why::Signal(Stop::Closed) => libc::SIGHUP,
            Why::Signal(Stop::Asked) => libc::SIGTERM,
            Why::ReaderLeft => libc::SIGPIPE,
        };
        // SAFETY: plain calls; the default disposition of these four ends the process.
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
            libc::kill(libc::getpid(), sig);
        }
        // 送出去到真的結束之間。/ Between sending it and the end.
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let _ = why;
    std::process::exit(130)
}

/// 從這時起每收到一次就叫 `on_stop`（在自己的執行緒）。訊號在回去之前就註冊好：交給執行緒之後才註冊的話，剛開始那一下還是
/// 預設的立刻死掉。
/// From now on `on_stop` is called for each (on a thread of its own). They are registered before this returns: registered
/// inside the thread, an early one would still get the default sudden death.
pub fn watch(on_stop: impl Fn(Stop) + Send + 'static) {
    watching(false, move |why| {
        if let Why::Signal(stop) = why {
            on_stop(stop);
        }
    });
}

/// 跟 [`watch`] 一樣，再加上讀輸出的那一方走了（[`Why::ReaderLeft`]，SIGPIPE 只算第一次）。拿著回傳值的期間寫進關掉的
/// 管子只得到錯誤；SIGPIPE 本來不是預設的（`vpn` 那類設成不理會的）就不動它。Windows 沒有 SIGPIPE：寫不出去本來就只是錯誤。
/// As [`watch`], and the reader of the output leaving as well ([`Why::ReaderLeft`]; only the first SIGPIPE counts). While
/// the returned value lives, a write into a closed pipe only gets an error; a SIGPIPE that is not at its default (set to
/// ignore, as for `vpn`) is left alone. Windows has no SIGPIPE: a failed write is only an error there anyway.
pub fn watch_with_reader(on_stop: impl Fn(Why) + Send + 'static) -> Reader {
    watching(true, on_stop)
}

/// 鈴：一頭給等訊號的執行緒聽，另一頭（一個從不關掉的描述元）給訊號處理去寫。要在 runtime 裡叫。
/// The bell: one end for the waiting thread to hear, the other (a descriptor that is never closed) for the handler to
/// write to. Called inside the runtime.
#[cfg(unix)]
fn bell() -> Option<(tokio::net::UnixStream, std::os::fd::RawFd)> {
    let (hears, rings) = std::os::unix::net::UnixStream::pair().ok()?;
    hears.set_nonblocking(true).ok()?;
    Some((tokio::net::UnixStream::from_std(hears).ok()?, std::os::fd::IntoRawFd::into_raw_fd(rings)))
}

fn watching(reader: bool, on_stop: impl Fn(Why) + Send + 'static) -> Reader {
    let not_taken = Reader {
        #[cfg(unix)]
        taken: false,
    };
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return not_taken };
    let waiting = {
        let _inside = rt.enter();
        listen()
    };
    let Some(mut waiting) = waiting else { return not_taken };
    #[cfg(unix)]
    let taken = reader && now(libc::SIGPIPE) == Some(libc::SIG_DFL) && {
        let _inside = rt.enter();
        match bell() {
            Some((hears, rings)) => {
                waiting.1 = Some(hears);
                BELL.store(rings, Ordering::SeqCst);
                true
            }
            None => false,
        }
    };
    #[cfg(not(unix))]
    let _ = reader;
    std::thread::spawn(move || {
        rt.block_on(async move {
            loop {
                let why = waiting.next().await;
                on_stop(why);
            }
        })
    });
    #[cfg(unix)]
    // SAFETY: a handler that only calls what a signal handler may call (`reader_left`).
    let taken = taken && unsafe { libc::signal(libc::SIGPIPE, ours()) } != libc::SIG_ERR;
    Reader {
        #[cfg(unix)]
        taken,
    }
}

/// 轉圈的時候按 Ctrl+C：先擦掉那一行，再照預設死掉（沒人接管訊號時才裝；放掉就還原）。
/// Ctrl+C while a spinner turns: its line is wiped, then the default death. Only installed while nobody has taken the
/// signal over; put back when dropped.
pub struct Wiping(#[cfg(unix)] bool);

#[cfg(unix)]
static DRAWN: std::sync::atomic::AtomicPtr<AtomicBool> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

#[cfg(unix)]
extern "C" fn wipe_and_die(sig: libc::c_int) {
    const WIPE: &[u8] = b"\r\x1b[2K";
    // SAFETY: only calls that are allowed in a signal handler (`write`, `signal`, `raise`, atomics). The pointer is null or a `&'static AtomicBool` (`wiping`).
    unsafe {
        if DRAWN.load(Ordering::SeqCst).as_ref().is_some_and(|d| d.load(Ordering::SeqCst)) {
            libc::write(libc::STDERR_FILENO, WIPE.as_ptr().cast(), WIPE.len());
        }
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// `drawn` = 那一行現在在畫面上嗎。/ `drawn` = whether the line is on screen right now.
#[cfg(unix)]
pub fn wiping(drawn: &'static AtomicBool) -> Wiping {
    DRAWN.store(std::ptr::from_ref(drawn).cast_mut(), Ordering::SeqCst);
    let ours = wipe_and_die as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: reads the disposition, and replaces it only when it is the default one.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        let default = libc::sigaction(libc::SIGINT, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_DFL;
        Wiping(default && libc::signal(libc::SIGINT, ours) != libc::SIG_ERR)
    }
}

/// Windows：主控台自己收掉程式，留下的那一行不管。/ Windows: the console ends the program; the line stays.
#[cfg(not(unix))]
pub fn wiping(_: &'static AtomicBool) -> Wiping {
    Wiping()
}

#[cfg(unix)]
impl Drop for Wiping {
    fn drop(&mut self) {
        if self.0 {
            let ours = wipe_and_die as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // 這段時間裡有人接管了訊號就不動它。/ When somebody took the signal over meanwhile, theirs stays.
            // SAFETY: as in `wiping`.
            unsafe {
                let mut now: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(libc::SIGINT, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == ours {
                    libc::signal(libc::SIGINT, libc::SIG_DFL);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn ctrl_c_no_longer_stops_the_clean_up_nor_the_commands_it_runs() {
        use super::*;
        use std::os::unix::process::CommandExt;
        let pressed = |cleaning: bool| {
            let mut sh = std::process::Command::new("sh");
            sh.args(["-c", "kill -INT $$; echo finished"]);
            // SAFETY: `signal` may be called between fork and exec; it touches only the child.
            unsafe {
                sh.pre_exec(move || {
                    libc::signal(libc::SIGINT, libc::SIG_DFL);
                    if cleaning {
                        finish_first();
                    }
                    Ok(())
                });
            }
            String::from_utf8(sh.output().unwrap().stdout).unwrap()
        };
        assert_eq!(pressed(false), "", "without it the command dies half way");
        assert_eq!(pressed(true), "finished\n");
    }
}
