//! 要這個程式停下來的訊號：Ctrl+C、關掉終端機、被要求結束（`kill`、關機）。接管之後不再是預設的立刻死掉，由接的人收拾。
//! The signals that ask this program to stop: Ctrl+C, a closed terminal, a request to end (`kill`, a shutdown). Once
//! taken over they no longer end it at once; whoever took them cleans up.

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

/// 照 [`Stop`] 的順序；`None` = 一開始就被設成不理會的。/ In [`Stop`]'s order; `None` = ignored from the start.
#[cfg(unix)]
struct Signals([Option<tokio::signal::unix::Signal>; 3]);
#[cfg(windows)]
struct Signals(tokio::signal::windows::CtrlC, tokio::signal::windows::CtrlClose);

#[cfg(unix)]
fn listen() -> Option<Signals> {
    let one = |sig: i32| if ignored(sig) { Some(None) } else { tokio::signal::unix::signal(tokio::signal::unix::SignalKind::from_raw(sig)).ok().map(Some) };
    Some(Signals([one(libc::SIGINT)?, one(libc::SIGHUP)?, one(libc::SIGTERM)?]))
}

/// 叫起這個程式的人要它不理會這個訊號（`nohup`：關掉終端機照樣跑完；腳本裡放到背景的：Ctrl+C 是給前面那個的）。接管就等於推翻它。
/// Whoever started this wants the signal ignored (`nohup`: run on when the terminal closes; a script's background job:
/// Ctrl+C is meant for the one in front). Taking it over would overrule that.
#[cfg(unix)]
fn ignored(sig: i32) -> bool {
    // SAFETY: with no new action given, `sigaction` only fills in the current one; all-zero is a valid value for the C struct.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        libc::sigaction(sig, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN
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
    async fn next(&mut self) -> Stop {
        #[cfg(unix)]
        {
            let [int, hup, term] = &mut self.0;
            tokio::select! {
                _ = heard(int) => Stop::CtrlC,
                _ = heard(hup) => Stop::Closed,
                _ = heard(term) => Stop::Asked,
            }
        }
        #[cfg(windows)]
        tokio::select! {
            _ = self.0.recv() => Stop::CtrlC,
            _ = self.1.recv() => Stop::Closed,
        }
    }
}

/// 收拾完了，照原本那個訊號結束：叫這個程式的 shell 看得出它是被停掉的（`for …; do telepy exec …; done` 才會跟著停）。
/// 結束碼在 shell 裡是 130（Ctrl+C）、129、143，跟沒接管時一樣。
/// Cleaned up; end by the very signal: the shell that ran this sees it was stopped (so `for …; do telepy exec …; done` stops
/// too). In a shell the exit code is 130 (Ctrl+C), 129 or 143, as if the signal had never been taken over.
pub fn leave(stop: Stop) -> ! {
    crate::api::let_renewal_finish();
    #[cfg(unix)]
    {
        let sig = match stop {
            Stop::CtrlC => libc::SIGINT,
            Stop::Closed => libc::SIGHUP,
            Stop::Asked => libc::SIGTERM,
        };
        // SAFETY: plain calls; the default disposition of these three ends the process.
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
            libc::kill(libc::getpid(), sig);
        }
        // 送出去到真的結束之間。/ Between sending it and the end.
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let _ = stop;
    std::process::exit(130)
}

/// 從這時起每收到一次就叫 `on_stop`（在自己的執行緒）。訊號在回去之前就註冊好：交給執行緒之後才註冊的話，剛開始那一下還是
/// 預設的立刻死掉。
/// From now on `on_stop` is called for each (on a thread of its own). They are registered before this returns: registered
/// inside the thread, an early one would still get the default sudden death.
pub fn watch(on_stop: impl Fn(Stop) + Send + 'static) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let waiting = {
        let _inside = rt.enter();
        listen()
    };
    let Some(mut waiting) = waiting else { return };
    std::thread::spawn(move || {
        rt.block_on(async move {
            loop {
                let stop = waiting.next().await;
                on_stop(stop);
            }
        })
    });
}
