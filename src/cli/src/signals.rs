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

#[cfg(unix)]
struct Signals(tokio::signal::unix::Signal, tokio::signal::unix::Signal, tokio::signal::unix::Signal);
#[cfg(windows)]
struct Signals(tokio::signal::windows::CtrlC, tokio::signal::windows::CtrlClose);

#[cfg(unix)]
fn listen() -> Option<Signals> {
    use tokio::signal::unix::{signal, SignalKind};
    Some(Signals(signal(SignalKind::interrupt()).ok()?, signal(SignalKind::hangup()).ok()?, signal(SignalKind::terminate()).ok()?))
}
#[cfg(windows)]
fn listen() -> Option<Signals> {
    Some(Signals(tokio::signal::windows::ctrl_c().ok()?, tokio::signal::windows::ctrl_close().ok()?))
}

impl Signals {
    async fn next(&mut self) -> Stop {
        #[cfg(unix)]
        tokio::select! {
            _ = self.0.recv() => Stop::CtrlC,
            _ = self.1.recv() => Stop::Closed,
            _ = self.2.recv() => Stop::Asked,
        }
        #[cfg(windows)]
        tokio::select! {
            _ = self.0.recv() => Stop::CtrlC,
            _ = self.1.recv() => Stop::Closed,
        }
    }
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
