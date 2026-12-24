//! 收工的要求（`Stop`）：誰可以說、什麼時候說都算數，設定網路的途中也是。
//! The wish to stop (`Stop`): whoever says it, and whenever, it counts, also while the network is still being set up.

use super::*;

/// 另一個程序裡的 `telepy vpn` 說收工後，最多晚這麼久才發現。/ How late a stop said by the `telepy vpn` in another process is noticed, at most.
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// 有沒有人要收工，以及收工時畫面上轉著的那一行。設定網路時每一步之間看 [`Stop::asked`]，迴圈裡等 [`Stop::wait`]。
/// Whether someone wants to stop, and the line that turns on screen meanwhile. While the network is being set up,
/// [`Stop::asked`] is looked at between the steps; the loop waits for [`Stop::wait`].
pub(super) struct Stop {
    asked: tokio::sync::watch::Sender<bool>,
    closing: Mutex<Option<crate::ui::Spinner>>,
}

impl Stop {
    pub(super) fn new() -> Arc<Stop> {
        Arc::new(Stop { asked: tokio::sync::watch::Sender::new(false), closing: Mutex::new(None) })
    }

    /// 收工。馬上在畫面上回應（正在做的那一步與收拾都要時間，沒有字會像當掉），並讓顧 SSH 的那一邊知道這是收工、不是
    /// 斷線（Windows 上 Ctrl-C 同時也停掉了 ssh）。說第二次沒有作用。
    /// Stop. The screen answers at once (the step under way and the clean-up take time, and silence looks like a hang),
    /// and the side keeping SSH up learns that this is the end, not a drop (on Windows Ctrl-C stopped ssh too). Saying
    /// it twice does nothing more.
    pub(super) fn ask(&self) {
        self.once(|| {
            crate::vpn_stop_now();
            if told_elsewhere() { None } else { crate::vpn_closing() }
        });
    }

    /// 第一次才做 `answer`（回傳畫面上轉著的那一行），做完才算說了：看到的人知道那一行已經在了。
    /// Only the first time runs `answer` (which returns the line that turns on screen), and it counts as said after that: whoever sees it knows the line is there.
    fn once(&self, answer: impl FnOnce() -> Option<crate::ui::Spinner>) {
        let mut line = self.closing.locked();
        if !self.asked() {
            *line = answer();
            self.asked.send_replace(true);
        }
    }

    pub(super) fn asked(&self) -> bool {
        *self.asked.borrow()
    }

    /// 設定途中的錯誤：先有人要它停，就不算錯（那正是沒做完就停下來的樣子）；錯誤先來的還是錯誤，收拾時才按的 Ctrl-C 蓋不掉它。
    /// 所以要在收拾之前問。/ An error during the set-up is none when the wish to stop came first (that is what stopping
    /// half way looks like). One that came first stays an error, whatever is pressed while it is being cleaned up after:
    /// so this is asked before the clean-up.
    pub(super) fn unless_first(&self, e: anyhow::Error) -> Result<Result<()>> {
        if self.asked() {
            Ok(Ok(()))
        } else {
            Err(e)
        }
    }

    pub(super) async fn wait(&self) {
        let _ = self.asked.subscribe().wait_for(|asked| *asked).await;
    }

    /// 都收好了：擦掉那一行。/ Everything is put back: wipe the line.
    pub(super) fn done(&self) {
        drop(self.closing.locked().take());
    }

    /// 從這裡起聽所有說收工的人。動這台電腦的網路之前就要開始。
    /// Listen, from here on, to everyone who may say stop. Has to begin before this computer's network is touched.
    pub(super) fn listen(self: &Arc<Self>, o: &Options) {
        // 關掉終端機（SIGHUP）、SIGTERM；Windows：關掉視窗、Ctrl+Break（關視窗後系統只給幾秒，路由會跟著網卡一起消失）。
        // 服務或藏起來的程序沒有主控台，沒有人會按 Ctrl-C：那裡靠 `stop`，註冊不到訊號也不算錯。
        // A closed terminal (SIGHUP), SIGTERM; on Windows a closed window or Ctrl+Break (the system allows a few seconds
        // after a closed window; the routes go with the adapter anyway). A service or a hidden process has no console
        // and nobody to press Ctrl-C: `stop` ends it there, and a signal that can't be registered is not an error.
        #[cfg(unix)]
        for kind in [tokio::signal::unix::SignalKind::interrupt(), tokio::signal::unix::SignalKind::terminate(), tokio::signal::unix::SignalKind::hangup()] {
            let Ok(mut sig) = tokio::signal::unix::signal(kind) else { continue };
            let stop = self.clone();
            tokio::spawn(async move {
                sig.recv().await;
                stop.ask();
            });
        }
        #[cfg(windows)]
        if o.stop.is_none() {
            if let Ok(mut sig) = tokio::signal::windows::ctrl_c() {
                let stop = self.clone();
                tokio::spawn(async move {
                    // 一直聽著：沒有人聽的時候再按一次，Windows 就直接把程式結束，路由收到一半。
                    // Listened to for good: a press nobody listens for ends the program on Windows, half way through the clean-up.
                    while sig.recv().await.is_some() {
                        stop.ask();
                    }
                });
            }
            if let Ok(mut sig) = tokio::signal::windows::ctrl_close() {
                let stop = self.clone();
                tokio::spawn(async move {
                    sig.recv().await;
                    stop.ask();
                });
            }
            if let Ok(mut sig) = tokio::signal::windows::ctrl_break() {
                let stop = self.clone();
                tokio::spawn(async move {
                    sig.recv().await;
                    stop.ask();
                });
            }
        }
        // 不是訊號說的那幾種，隔一下看一次。`vpn_ended`：同一個程序裡顧 SSH 的那一邊說「這條連線在 Telepy 被結束了」（另一個
        // 程序時由 `stop` 或關掉的管子傳過來）。`vpn_stopping`：同一個程序裡（只有這時沒有 `stop`），引擎開始聽之前按的
        // Ctrl-C 由 `telepy vpn` 記著。服務是同一個程序跑很多次，那個記號是上一次的，不看。
        // The ways that are no signal are looked at now and then. `vpn_ended`: the side keeping SSH up, in this same
        // process, says the connection was ended in Telepy (from another process it arrives as `stop` or the closed
        // pipe). `vpn_stopping`: in this same process (the only case without a `stop`), a Ctrl-C from before the engine
        // listened is remembered by `telepy vpn`. A service runs many times in one process, where that mark is the last
        // run's: not looked at.
        let (owner, flag) = (o.owner, o.stop.clone());
        let over = move || {
            let told = flag.as_ref().map_or_else(crate::vpn_stopping, |s| s.load(Ordering::SeqCst));
            told || crate::vpn_ended() || owner.is_some_and(|pid| !alive(pid))
        };
        if over() {
            self.ask();
            return;
        }
        let stop = self.clone();
        tokio::spawn(async move {
            let mut look = tokio::time::interval(LOOK_EVERY);
            loop {
                look.tick().await;
                if over() {
                    stop.ask();
                    return;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用 `once`，不用 `ask`：那會設整個程式共用的「收工」記號，同時在跑的別的測試會以為 VPN 要停了。
    /// `once`, not `ask`, which sets the whole program's "stopping" mark: other tests running at the same time would take the VPN for ended.
    #[test]
    fn a_stop_counts_whenever_it_is_said() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        rt.block_on(async {
            // 等的人先到、後到都等得到；說兩次只回應一次。/ Whoever waits gets it, coming before or after; said twice, it is answered once.
            for early in [true, false] {
                let (stop, answered) = (Stop::new(), AtomicU32::new(0));
                // 還沒有人要停時的錯誤是真的錯誤。/ An error while nobody wants to stop is a real one.
                assert!(!stop.asked() && stop.unless_first(anyhow!("no route")).is_err());
                let waiting = stop.clone();
                let mut waiter = early.then(|| tokio::spawn(async move { waiting.wait().await }));
                tokio::task::yield_now().await;
                for _ in 0..2 {
                    stop.once(|| {
                        answered.fetch_add(1, Ordering::SeqCst);
                        None
                    });
                }
                assert!(stop.asked() && answered.load(Ordering::SeqCst) == 1);
                assert!(matches!(stop.unless_first(anyhow!("cut short")), Ok(Ok(()))));
                let limit = Duration::from_secs(10);
                tokio::time::timeout(limit, stop.wait()).await.unwrap();
                if let Some(waiter) = waiter.take() {
                    tokio::time::timeout(limit, waiter).await.unwrap().unwrap();
                }
            }
        });
    }
}
