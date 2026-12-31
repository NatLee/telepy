//! `telepy scp` 與 `telepy sftp` 在終端機上自己傳檔：系統的 ssh 登入（`link.rs`），telepy 在它上面講 SFTP、畫一個總進度、
//! 最後才換上正式的檔名。什麼時候輪到它、什麼時候照舊交給系統的，在 `route.rs` 與 `cmd/ssh.rs`。
//!
//! 一輪（[`Round`]）是一次傳檔。`telepy scp` 只有一輪，停下來就是整個程式結束（[`guarded`]）；`telepy sftp` 一條連線
//! （[`Session`]）做很多輪，停下來只停那一輪（[`Halter`]），下一輪照樣用同一條連線。
//!
//! `telepy scp` and `telepy sftp` copying by themselves on a terminal: the system's ssh signs in (`link.rs`), telepy
//! speaks SFTP over it, draws one overall progress, and gives a file its final name only at the end. When they do and
//! when the system's own are used as before: `route.rs` and `cmd/ssh.rs`.
//!
//! A round ([`Round`]) is one copy. `telepy scp` has a single one, and a stop ends the program ([`guarded`]); `telepy
//! sftp` does many over one connection ([`Session`]), a stop ends only that round ([`Halter`]), and the next one uses the
//! same connection.
//!
//! - `paths.rs`：路徑的意思、裝置給的名稱能不能用 / what paths mean, whether a name the device gave may be used
//! - `list.rs`：有哪些要傳 / what there is to copy
//! - `far.rs`：裝置那一側的動作 / the steps on the device's side
//! - `up.rs`、`down.rs`、`one.rs`：一個檔案怎麼傳 / how one file is copied
//! - `ledger.rs`：停下來時怎麼收拾、說什麼 / what a stop puts right and says
//! - `screen.rs`：畫面 / the picture

mod down;
pub mod far;
mod ledger;
pub mod link;
pub mod list;
mod one;
pub mod paths;
#[cfg(windows)]
pub mod pipes;
pub mod report;
pub mod route;
pub mod screen;
mod up;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use telepy_carrier::Locked;
use tokio::runtime::Runtime;
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinHandle;

use self::far::{kind, Far, Kind, No};
use self::ledger::Ledger;
use self::link::{Ended, Flow, Life, Link};
use self::list::{Entry, Failed, Folders, Found};
use self::one::{above, Halt, Made, One, To, Tools, Trouble, FILES, REQUESTS};
use self::paths::Place;
use self::report::Report;
use self::route::Way;
use self::screen::Screen;
use crate::sftp::words;
use crate::signals::{leave, Stop, Why};
use crate::ui;
use crate::undo::{guarded, Undo};

/// 哪個指令在傳：寫在進度與結果的最前面。/ Which command copies: written in front of the progress and the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Scp,
    Sftp,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Scp => "scp",
            Tool::Sftp => "sftp",
        }
    }
}

/// 要傳的。/ What to copy.
pub struct Job {
    pub tool: Tool,
    pub way: Way,
    pub folders: Folders,
    /// 時間與權限照來源的（`sftp` 的 `-p`）。/ Times and permissions as the source has them (`sftp`'s `-p`).
    pub keep: bool,
    /// 裝置在訊息裡的寫法（`office-pi`、`pi@office-pi`）。/ How messages write the device.
    pub device: String,
    /// 在裝置上的哪裡：訊息裡的路徑從那裡寫起。/ Where we are on the device: messages write paths from there.
    pub place: Place,
    /// 來源與目的地；裝置那一側的已經拿掉 `<裝置>:`，`telepy sftp` 的是完整的路徑（[`Place::full`]）。/ Sources and target; those on the device without their `<device>:`, and full paths for `telepy sftp` ([`Place::full`]).
    pub froms: Vec<String>,
    pub to: String,
}

/// 結束了。/ How it ended.
pub enum End {
    Code(i32),
    /// 登入了，但裝置沒有 SFTP：什麼都還沒動。/ Signed in, but the device has no SFTP: nothing was touched.
    NoSftp,
}

/// 傳。`ssh` = 登入並打開裝置 SFTP 的那個指令，參數都給好了。/ Copy. `ssh` = the command that signs in and opens the device's SFTP, its arguments complete.
pub fn run(job: &Job, ssh: Command) -> Result<End> {
    let _quiet = PipesOnlyFail::now();
    let (ledger, life) = (Arc::new(Ledger::default()), Arc::new(Life::default()));
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let undo = Undo::default();
    let handle = rt.handle().clone();
    let (books, line) = (ledger.clone(), life.clone());
    undo.add(move || {
        books.stop();
        handle.block_on(books.put_right());
        line.end();
    });
    let end = guarded(&undo, |_| ledger.stopped(), || copy(&rt, job, ssh, &ledger, &life));
    life.end();
    // 在等的（ssh 的 stdin 之類）不等了。/ What is still waiting (ssh's stdin and the like) is not waited for.
    rt.shutdown_background();
    end
}

/// 傳檔期間，寫進關掉的管子只得到錯誤：ssh 斷線時寫它的 stdin 會收到 SIGPIPE，那不是「讀輸出的那一方走了」（[`guarded`] 會這樣認）。
/// While copying, a write into a closed pipe only gets an error: when ssh drops, writing to its stdin raises SIGPIPE, which is not "the reader of the output left" (as [`guarded`] would take it).
pub struct PipesOnlyFail {
    #[cfg(unix)]
    before: libc::sighandler_t,
}

impl PipesOnlyFail {
    pub fn now() -> PipesOnlyFail {
        PipesOnlyFail {
            #[cfg(unix)]
            // SAFETY: SIG_IGN is a valid disposition; changing it is safe at any time.
            before: unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) },
        }
    }
}

#[cfg(unix)]
impl Drop for PipesOnlyFail {
    fn drop(&mut self) {
        if self.before != libc::SIG_ERR {
            // SAFETY: puts back what `signal` returned.
            unsafe {
                libc::signal(libc::SIGPIPE, self.before);
            }
        }
    }
}

fn copy(rt: &Runtime, job: &Job, ssh: Command, ledger: &Arc<Ledger>, life: &Arc<Life>) -> Result<End> {
    // 這台電腦的先數好：什麼都沒有的話不必登入。/ This computer's are counted first: with nothing to copy there is no need to sign in.
    let here = match job.way {
        Way::Up => {
            let found = ui::wait(ts!("Counting the files"), || list::here(&job.froms, job.folders, &AtomicBool::new(false)));
            if found.nothing() {
                report::nothing(job, &found.failed);
                return Ok(End::Code(1));
            }
            Some(found)
        }
        Way::Down => None,
    };
    let flow = Arc::new(Flow::default());
    let (raw, version, link) = match rt.block_on(link::connect(ssh, life, &flow)) {
        Ok(connected) => connected,
        Err(ended) => return not_connected(ended, |code| tr!("ssh ended before the copy began (exit code {code}).")),
    };
    // 登入之後才開：登入時終端機借給 ssh，我們也「不在前景」，它說的話不該多一行空白。/ Only once signed in: while it signs in ssh is lent the terminal, we are "not in front" then either, and its words must not get a blank line.
    ui::speak_apart();
    let far = Arc::new(rt.block_on(Far::new(raw, &version, flow.clone())));
    ledger.connected(far.clone());
    let round = Round { rt, far: &far, flow: &flow, ledger, stop: None };
    let report = match here {
        Some(found) => round.send(job, found),
        None => round.fetch(job),
    };
    far.close_session();
    let code = rt.block_on(link.close());
    Ok(End::Code(report.map_or_else(Refused::code, |report| report.said(job, ledger, code))))
}

/// ssh 沒接通：它自己已經說過為什麼的，不再多說；一聲不吭就結束的，說 `silent` 那一句。/ ssh did not get through: where it said why, nothing is added; when it ended without a word, `silent` is said.
pub fn not_connected(ended: Ended, silent: impl Fn(i32) -> String) -> Result<End> {
    match ended {
        Ended::NoSftp => Ok(End::NoSftp),
        // 照那個訊號結束，跟直接在 ssh 按的一樣。/ End by that signal, as when pressed at ssh itself.
        Ended::Interrupted => leave(Why::Signal(Stop::CtrlC)),
        Ended::Failed { code, silent: said_nothing } => {
            if said_nothing {
                ui::say(ui::Mark::Bad, &silent(code));
            }
            Ok(End::Code(code))
        }
        Ended::Garbled => anyhow::bail!(ts!("The device answered with something other than SFTP.\n  A start-up file there (such as ~/.bashrc) probably prints text at every login; let it do so only in an interactive shell.")),
        Ended::CannotRun(err) => anyhow::bail!(tr!("cannot run {program}: {err} (is OpenSSH installed?)", program = "\"ssh\"")),
    }
}

// ---------------------------------------------------------------- 一條連線，很多輪 / one connection, many rounds

/// 叫一輪停下來：按了幾次。1 = 停下來收拾好，2 = 不等了。/ Stops a round: how many times it was pressed. 1 = stop and put things right, 2 = don't wait for that.
#[derive(Debug, Default)]
pub struct Halter(watch::Sender<u32>);

impl Halter {
    pub fn press(&self) {
        self.0.send_modify(|times| *times = times.saturating_add(1));
    }

    /// 新的一輪：之前按的不算。/ A new round: what was pressed before does not count.
    pub fn reset(&self) {
        self.0.send_replace(0);
    }

    pub fn pressed(&self) -> bool {
        *self.0.borrow() > 0
    }

    async fn reached(&self, times: u32) {
        let _ = self.0.subscribe().wait_for(|now| *now >= times).await;
    }
}

/// `telepy sftp` 的連線：一個指令接一個指令用它。/ `telepy sftp`'s connection: one command after the other uses it.
pub struct Session {
    rt: Runtime,
    far: Arc<Far>,
    flow: Arc<Flow>,
    link: Mutex<Option<Link>>,
    halter: Arc<Halter>,
    /// 停掉的那幾輪，還在背後收拾的。/ What the stopped rounds are still putting away behind the scenes.
    behind: Mutex<Vec<JoinHandle<()>>>,
}

/// 最多等背後的收拾多久。/ How long is waited for what is still being put away.
const BEHIND_MAX: Duration = Duration::from_secs(3);

impl Session {
    /// 登入，接上裝置的 SFTP。/ Sign in and connect the device's SFTP.
    pub fn open(ssh: Command, life: &Arc<Life>, halter: &Arc<Halter>) -> Result<Session, Ended> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(Ended::CannotRun)?;
        let flow = Arc::new(Flow::default());
        let (raw, version, link) = rt.block_on(link::connect(ssh, life, &flow))?;
        let far = Arc::new(rt.block_on(Far::new(raw, &version, flow.clone())));
        Ok(Session { rt, far, flow, link: Mutex::new(Some(link)), halter: halter.clone(), behind: Mutex::new(Vec::new()) })
    }

    pub fn far(&self) -> &Arc<Far> {
        &self.far
    }

    /// 連線斷了。/ The connection is gone.
    pub fn is_over(&self) -> bool {
        self.flow.is_over()
    }

    /// 按了 Ctrl+C 沒有。/ Whether Ctrl+C was pressed.
    pub fn stopping(&self) -> bool {
        self.halter.pressed()
    }

    /// 做一件裝置上的事；`None` = 按了 Ctrl+C，不等它了。/ Do something on the device; `None` = Ctrl+C was pressed, and it is not waited for.
    pub fn ask<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        self.until(1, work)
    }

    /// 同 [`Session::ask`]，`work` 自己會看 [`Session::stopping`] 停下來；再按一次才不等。/ As [`Session::ask`], for `work` that looks at [`Session::stopping`] and ends by itself; only pressed again it is not waited for.
    pub fn finish<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        self.until(2, work)
    }

    fn until<T>(&self, times: u32, work: impl Future<Output = T>) -> Option<T> {
        self.rt.block_on(async {
            tokio::select! {
                biased;
                out = work => Some(out),
                () = self.halter.reached(times) => None,
            }
        })
    }

    /// 在背後做的事；放掉它就是不要了。/ Something done behind the scenes; dropping it calls it off.
    pub fn beside<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static) -> Beside<T> {
        Beside(self.rt.spawn(work))
    }

    /// 傳一輪，也說好結果；回傳結束碼（255 = 連線斷了，也已經說了）。/ One round, its result said as well; returns its exit code (255 = the connection is gone, and that has been said).
    pub fn copy(&self, job: &Job) -> i32 {
        let ledger = Arc::new(Ledger::at(&job.place));
        ledger.connected(self.far.clone());
        let round = Round { rt: &self.rt, far: &self.far, flow: &self.flow, ledger: &ledger, stop: Some(self) };
        let copied = match job.way {
            Way::Up => round.count(job).and_then(|found| round.send(job, found)),
            Way::Down => round.fetch(job),
        };
        match copied {
            Ok(report) => report.said(job, &ledger, None),
            Err(Refused::Said(code)) => code,
            Err(Refused::Stopped) => {
                // 那一輪已經放掉了：前面排著的都走完，檔案內容才又照送。/ That round is let go by now: file data is sent again once all that was queued before has gone.
                let far = self.far.clone();
                self.behind(async move { far.mend().await });
                ui::say(ui::Mark::Off, &ledger.stopped());
                130
            }
        }
    }

    fn behind(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut behind = self.behind.locked();
        behind.retain(|task| !task.is_finished());
        behind.push(self.rt.spawn(work));
    }

    /// 等背後的收拾做完（最多一下下）：換這台電腦的資料夾、離開之前。/ Wait for what is still being put away (a moment at most): before this computer's folder changes, and before leaving.
    pub fn settle(&self) {
        let behind = std::mem::take(&mut *self.behind.locked());
        let _ = self.rt.block_on(async { tokio::time::timeout(BEHIND_MAX, futures_util::future::join_all(behind)).await });
    }

    /// 走了：SFTP 關掉，ssh 就會自己結束。/ Leaving: with SFTP closed ssh ends by itself.
    pub fn close(self) {
        self.settle();
        self.far.close_session();
        let link = self.link.locked().take();
        if let Some(link) = link {
            self.rt.block_on(link.close());
        }
        self.rt.shutdown_background();
    }
}

/// 在背後跑的一件事；放掉就停。/ Something running behind the scenes; dropped, it stops.
pub struct Beside<T>(JoinHandle<T>);

impl<T> Beside<T> {
    /// 做好的結果，只拿得到一次；還沒好就是 `None`。/ Its result, once; `None` while there is none.
    pub fn taken(&mut self) -> Option<T> {
        if self.0.is_finished() { (&mut self.0).now_or_never()?.ok() } else { None }
    }
}

impl<T> Drop for Beside<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// ---------------------------------------------------------------- 一輪 / one round

/// 還沒開始傳就停下來了，或中途被叫停。/ It stopped before anything was copied, or was told to stop on the way.
enum Refused {
    /// 話已經說了；結束碼。/ That has been said; the exit code.
    Said(i32),
    /// 按了 Ctrl+C，也收拾好了；帳本知道怎麼說（[`Ledger::stopped`]）。/ Ctrl+C was pressed and things are put right; the books know what to say ([`Ledger::stopped`]).
    Stopped,
}

impl Refused {
    fn code(self) -> i32 {
        match self {
            Refused::Said(code) => code,
            Refused::Stopped => 130,
        }
    }

    fn because(why: &str) -> Refused {
        ui::say(ui::Mark::Bad, why);
        Refused::Said(1)
    }

    fn lost() -> Refused {
        ui::say(ui::Mark::Bad, ts!("The connection to the device was lost before anything was copied."));
        Refused::Said(255)
    }
}

/// 傳一輪要用的。/ What one round works with.
struct Round<'a> {
    rt: &'a Runtime,
    far: &'a Arc<Far>,
    flow: &'a Arc<Flow>,
    ledger: &'a Arc<Ledger>,
    /// 停下來之後還要用的連線；沒有 = 停下來就是整個程式結束（`telepy scp`）。/ The connection that goes on after a stop; none = a stop ends the program (`telepy scp`).
    stop: Option<&'a Session>,
}

impl Round<'_> {
    /// 跑到有結果；被叫停就照帳本收拾好才回來（再按一次就不等了）。/ Run until there is a result; told to stop, it comes back once the books are put right (pressed again, without waiting for that).
    fn run<T>(&self, work: impl Future<Output = T>) -> Result<T, Refused> {
        let Some(session) = self.stop else {
            return Ok(self.rt.block_on(async {
                let out = work.await;
                // 被叫停時 ssh 是我們結束的，這裡卻只看得到「斷線」：話由收拾的那條執行緒說，它說完程式就結束。
                // Told to stop, it was us who ended ssh, which looks like a lost connection from here: the thread that puts things right does the talking, and then ends the program.
                self.ledger.go_on().await;
                out
            }));
        };
        let halter = &session.halter;
        self.rt.block_on(async {
            tokio::pin!(work);
            tokio::select! {
                biased;
                out = &mut work => return Ok(out),
                () = halter.reached(1) => {}
            }
            // 馬上就不再送檔案內容，也不開始新的。/ From this moment no more file data goes out and nothing new begins.
            self.ledger.stop();
            let (books, (tell, right)) = (self.ledger.clone(), tokio::sync::oneshot::channel());
            session.behind(async move {
                books.put_right().await;
                let _ = tell.send(());
            });
            // 要等結果的那幾步在 `work` 裡面，所以它還要跑。/ The steps whose result has to be known are inside `work`, so it goes on.
            let settles = async {
                tokio::pin!(right);
                tokio::select! {
                    _ = &mut right => {}
                    _ = &mut work => drop(right.await),
                }
            };
            tokio::select! {
                () = settles => {}
                () = halter.reached(2) => self.ledger.hurry(),
            }
            Err(Refused::Stopped)
        })
    }

    /// 數這台電腦上要傳的（`telepy scp` 在登入之前就數好了）。/ Count what is to be copied on this computer (`telepy scp` has done that before signing in).
    fn count(&self, job: &Job) -> Result<Found<PathBuf>, Refused> {
        let over = Arc::new(AtomicBool::new(false));
        let (froms, folders, flag) = (job.froms.clone(), job.folders, over.clone());
        let counted = ui::wait(ts!("Counting the files"), || self.run(self.rt.spawn_blocking(move || list::here(&froms, folders, &flag))));
        over.store(true, Ordering::Relaxed);
        let found = counted?.unwrap_or_default();
        if found.nothing() {
            report::nothing(job, &found.failed);
            return Err(Refused::Said(1));
        }
        Ok(found)
    }

    fn screen<P>(&self, job: &Job, found: &Found<P>) -> Screen {
        let bytes = found.files.iter().fold(0u64, |sum, f| sum.saturating_add(f.size));
        self.ledger.files(found.files.len());
        Screen::new(job.tool, &job.label(&found.roots), found.files.len(), bytes, self.flow.clone(), self.stop.map(|session| session.halter.clone()))
    }

    fn send(&self, job: &Job, found: Found<PathBuf>) -> Result<Report, Refused> {
        let requests = Semaphore::new(REQUESTS);
        let tools = &Tools { far: self.far, ledger: self.ledger, requests: &requests, keep: job.keep };
        let tops = self.run(async {
            let to = list::far_path(self.far, &job.to).await.map_err(|why| Refused::because(&format!("{}: {why}", job.shown_far(&job.to))))?;
            let there = match self.far.stat(&to).await {
                Ok(there) => there,
                Err(No::Lost) => return Err(Refused::lost()),
                Err(no) => return Err(Refused::because(&format!("{}: {}", job.shown_far(&to), list::far_why(&no, false)))),
            };
            let folder = there.as_ref().is_some_and(|attrs| kind(attrs) == Some(Kind::Folder));
            refuse_a_target(folder, &to, &found, || job.shown_far(&to))?;
            let bare = paths::bare(&to);
            Ok(found.roots.iter().map(|root| match &root.name {
                Some(name) if folder => paths::under(&to, name),
                _ => bare.to_string(),
            }).collect::<Vec<String>>())
        })??;
        let landed = if job.froms.len() == 1 { tops.first().cloned().unwrap_or_default() } else { job.to.clone() };
        let screen = self.screen(job, &found);
        let sent = screen.during(|| {
            self.run(async {
                // 上一輪停掉的還在收拾：等它好。/ The round stopped before is still being put away: wait for that.
                self.flow.takes_data().await;
                let made = up::folders(tools, &found, &tops).await?;
                let tops = &tops;
                let went = each(tools, &screen, &found, &made, |entry: &Entry<PathBuf>| up::target(tops, entry), |one, entry, to| async move {
                    let copied = up::up(&one, &entry.from, &to).await;
                    one.over(copied)
                }).await;
                if went.halted.is_none() {
                    up::finish(tools, &found, tops, &made).await;
                }
                Ok((made, went))
            })
        })?;
        Ok(Report::of(job.shown_far(&landed), &screen, found, sent))
    }

    fn fetch(&self, job: &Job) -> Result<Report, Refused> {
        let requests = Semaphore::new(REQUESTS);
        let tools = &Tools { far: self.far, ledger: self.ledger, requests: &requests, keep: job.keep };
        let found = ui::wait(ts!("Counting the files"), || self.run(list::there(self.far, &job.place, &job.froms, job.folders, cfg!(windows))))?.map_err(|_| Refused::lost())?;
        if found.nothing() {
            report::nothing(job, &found.failed);
            return Err(Refused::Said(1));
        }
        let to = PathBuf::from(&job.to);
        let folder = to.is_dir();
        refuse_a_target(folder, &job.to, &found, || job.to.clone())?;
        let tops: Vec<PathBuf> = found.roots.iter().map(|root| match &root.name {
            Some(name) if folder => to.join(name),
            _ => to.clone(),
        }).collect();
        let landed = if found.roots.len() == 1 { tops.first().cloned().unwrap_or_default() } else { to };
        let screen = self.screen(job, &found);
        let sent = screen.during(|| {
            self.run(async {
                let made = down::folders(&found, &tops)?;
                let tops = &tops;
                let went = each(tools, &screen, &found, &made, |entry: &Entry<String>| down::target(tops, entry), |one, entry, to| async move {
                    let copied = down::down(&one, &entry.from, &to).await;
                    one.over(copied)
                }).await;
                down::finish(&found, tops, &made, job.keep);
                Ok((made, went))
            })
        })?;
        Ok(Report::of(landed.display().to_string(), &screen, found, sent))
    }
}

/// 目的地放不下這些來源。/ The target can't take these sources.
fn refuse_a_target<P>(folder: bool, to: &str, found: &Found<P>, shown: impl Fn() -> String) -> Result<(), Refused> {
    if folder {
        return Ok(());
    }
    if found.roots.len() > 1 {
        return Err(Refused::because(&tr!("Several sources need a folder that is already there, and {} is not one.", shown())));
    }
    if to.ends_with('/') && found.roots.iter().any(|root| !root.folder) {
        return Err(Refused::because(&tr!("There is no folder {}.", shown())));
    }
    Ok(())
}

impl Job {
    /// 裝置上的路徑，照指令裡的寫法。/ A path on the device, written as in the command.
    fn shown_far(&self, path: &str) -> String {
        format!("{}:{}", self.device, crate::clean::line(&self.place.shown(path)))
    }

    /// `telepy sftp` 裡少了 `-r` 時該打的那一行：其他的照剛才打的。/ The line to type in `telepy sftp` when `-r` was missing: everything else as it was typed.
    fn with_folders(&self, from: &str) -> String {
        let (verb, to) = match self.way {
            Way::Up => ("put", self.place.short(&self.to)),
            Way::Down => ("get", self.to.clone()),
        };
        // 沒打目的地就是現在的資料夾。/ No target typed means the folder we are in.
        let paths: Vec<&str> = [from].into_iter().chain((to != ".").then_some(to.as_str())).collect();
        words::line(&format!("{verb} -r{}", if self.keep { "p" } else { "" }), &paths)
    }

    /// 進度那一行開頭的名稱。/ The name the progress line starts with.
    fn label(&self, roots: &[list::Root]) -> String {
        match roots {
            [one] => one.name.clone().unwrap_or_else(|| one.typed.clone()),
            many => ui::count(many.len(), crate::lang::noun::ITEM),
        }
    }
}

/// 傳完一輪的結果。/ How the round went.
#[derive(Debug, Default)]
pub struct Went {
    copied: usize,
    failed: Vec<Failed>,
    halted: Option<Halt>,
}

/// 一個一個傳，同時最多 [`FILES`] 個。同一個目的地的（兩個來源裡同名的）留到最後照順序來，後面的蓋掉前面的，跟 `scp` 一樣。
/// Copy them, [`FILES`] at a time. Those with the same target (the same name in two sources) are kept for the end and done in order, so the later one wins, as with `scp`.
async fn each<'a, P, Q, F>(
    tools: &'a Tools<'a>,
    screen: &'a Screen,
    found: &'a Found<P>,
    made: &Made,
    target: impl Fn(&Entry<P>) -> Q,
    one: impl Fn(One<'a>, &'a Entry<P>, To<Q>) -> F,
) -> Went
where
    Q: AsRef<std::ffi::OsStr>,
    F: std::future::Future<Output = (String, Result<(), Trouble>)>,
{
    let mut went = Went::default();
    // 只差大小寫的也留到最後：有的電腦把它們當成同一個。/ Those that differ only in case wait too: some computers take them for the same.
    let mut taken: HashMap<String, HashSet<std::ffi::OsString>> = HashMap::new();
    let (mut first, mut again) = (Vec::new(), Vec::new());
    for (index, entry) in found.files.iter().enumerate() {
        let inside = above(&entry.rel);
        if inside.is_some_and(|up| made.refuses(entry.root, up)) {
            continue;
        }
        let path = target(entry);
        let spellings = taken.entry(path.as_ref().to_string_lossy().to_lowercase()).or_default();
        let twin = !spellings.is_empty() && !spellings.contains(path.as_ref());
        let queue = if spellings.is_empty() { &mut first } else { &mut again };
        spellings.insert(path.as_ref().to_os_string());
        queue.push((index, entry, To { path, fresh: inside.is_some_and(|up| made.fresh.contains(&(entry.root, up.to_string()))), twin }));
    }
    // 同一個目的地的第二個：那裡已經有檔案了。/ The second for the same target: a file is there by now.
    for (_, _, to) in &mut again {
        to.fresh &= to.twin;
    }
    let copy = |(index, entry, to): (usize, &'a Entry<P>, To<Q>)| {
        let name = found.shown(entry.root, &entry.rel);
        let tally = screen.file(index, &name, entry.size);
        one(One { tools, name, size: entry.size, mode: entry.mode, times: entry.times, tally }, entry, to)
    };
    for (queue, at_once) in [(first, FILES), (again, 1)] {
        let mut waiting = queue.into_iter();
        let mut running = FuturesUnordered::new();
        loop {
            while running.len() < at_once && went.halted.is_none() {
                let Some(next) = waiting.next() else { break };
                running.push(copy(next));
            }
            let Some((name, copied)) = running.next().await else { break };
            match copied {
                Ok(()) => went.copied = went.copied.saturating_add(1),
                Err(Trouble::This(why)) => went.failed.push(Failed::new(&name, why)),
                Err(Trouble::All(halt)) => went.halted = went.halted.or(Some(halt)),
            }
        }
    }
    went
}
