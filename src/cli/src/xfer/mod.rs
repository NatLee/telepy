//! `telepy scp` 在終端機上自己傳檔：系統的 ssh 登入（`link.rs`），telepy 在它上面講 SFTP、畫一個總進度、最後才換上正式的
//! 檔名。什麼時候輪到它、什麼時候照舊交給系統的 `scp`，在 `route.rs` 與 `cmd/ssh.rs`。
//!
//! `telepy scp` copying by itself on a terminal: the system's ssh signs in (`link.rs`), telepy speaks SFTP over it, draws
//! one overall progress, and gives a file its final name only at the end. When it does and when the system's `scp` is
//! used as before: `route.rs` and `cmd/ssh.rs`.
//!
//! - `paths.rs`：路徑的意思、裝置給的名稱能不能用 / what paths mean, whether a name the device gave may be used
//! - `list.rs`：有哪些要傳 / what there is to copy
//! - `far.rs`：裝置那一側的動作 / the steps on the device's side
//! - `up.rs`、`down.rs`、`one.rs`：一個檔案怎麼傳 / how one file is copied
//! - `ledger.rs`：停下來時怎麼收拾、說什麼 / what a stop puts right and says
//! - `screen.rs`：畫面 / the picture

mod down;
mod far;
mod ledger;
pub mod link;
mod list;
mod one;
pub mod paths;
#[cfg(windows)]
mod pipes;
mod report;
pub mod route;
pub mod screen;
mod up;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use anyhow::Result;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use tokio::sync::Semaphore;

use self::far::{kind, Far, Kind, No};
use self::ledger::Ledger;
use self::link::{Ended, Flow, Life};
use self::list::{Entry, Failed, Found};
use self::one::{above, Halt, Made, One, To, Tools, Trouble, FILES, REQUESTS};
use self::report::Report;
use self::route::Way;
use self::screen::Screen;
use crate::signals::{leave, Stop, Why};
use crate::ui;
use crate::undo::{guarded, Undo};

/// 要傳的。/ What to copy.
pub struct Job {
    pub way: Way,
    pub recursive: bool,
    /// 裝置在訊息裡的寫法（`office-pi`、`pi@office-pi`）。/ How messages write the device.
    pub device: String,
    /// 來源與目的地；裝置那一側的已經拿掉 `<裝置>:`。/ Sources and target; those on the device without their `<device>:`.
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
        handle.block_on(books.halt());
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
struct PipesOnlyFail {
    #[cfg(unix)]
    before: libc::sighandler_t,
}

impl PipesOnlyFail {
    fn now() -> PipesOnlyFail {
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

fn copy(rt: &tokio::runtime::Runtime, job: &Job, ssh: Command, ledger: &Arc<Ledger>, life: &Arc<Life>) -> Result<End> {
    // 這台電腦的先數好：什麼都沒有的話不必登入。/ This computer's are counted first: with nothing to copy there is no need to sign in.
    let here = match job.way {
        Way::Up => {
            let found = ui::wait(ts!("Counting the files"), || list::here(&job.froms, job.recursive));
            if found.files.is_empty() && found.folders.is_empty() {
                report::nothing(&found.failed);
                return Ok(End::Code(1));
            }
            Some(found)
        }
        Way::Down => None,
    };
    let flow = Arc::new(Flow::default());
    let (raw, version, link) = match rt.block_on(link::connect(ssh, life, &flow)) {
        Ok(connected) => connected,
        Err(ended) => return not_connected(ended),
    };
    let far = Arc::new(rt.block_on(Far::new(raw, &version, flow.clone())));
    ledger.connected(far.clone());
    let requests = Semaphore::new(REQUESTS);
    let tools = Tools { far: &far, ledger, requests: &requests };
    let report = match here {
        Some(found) => send(rt, job, &tools, &flow, found),
        None => fetch(rt, job, &tools, &flow),
    };
    far.close_session();
    let code = rt.block_on(link.close());
    let (left, half) = ledger.leftovers();
    Ok(End::Code(report.map_or_else(Refused::code, |report| report.said(job, &left, &half, code))))
}

/// ssh 沒接通：它自己已經說過為什麼的，不再多說。/ ssh did not get through: where it said why, nothing is added.
fn not_connected(ended: Ended) -> Result<End> {
    match ended {
        Ended::NoSftp => Ok(End::NoSftp),
        // 照那個訊號結束，跟直接在 ssh 按的一樣。/ End by that signal, as when pressed at ssh itself.
        Ended::Interrupted => leave(Why::Signal(Stop::CtrlC)),
        Ended::Failed { code, silent } => {
            if silent {
                ui::say(ui::Mark::Bad, &tr!("ssh ended before the copy began (exit code {code})."));
            }
            Ok(End::Code(code))
        }
        Ended::Garbled => anyhow::bail!(ts!("The device answered with something other than SFTP.\n  A start-up file there (such as ~/.bashrc) probably prints text at every login; let it do so only in an interactive shell.")),
        Ended::CannotRun(err) => anyhow::bail!(tr!("cannot run {program}: {err} (is OpenSSH installed?)", program = "\"ssh\"")),
    }
}

/// 還沒開始傳就停下來了，話已經說了。/ It stopped before anything was copied, and that has been said.
struct Refused(i32);

impl Refused {
    fn code(self) -> i32 {
        self.0
    }

    fn because(why: &str) -> Refused {
        ui::say(ui::Mark::Bad, why);
        Refused(1)
    }

    fn lost() -> Refused {
        ui::say(ui::Mark::Bad, ts!("The connection to the device was lost before anything was copied."));
        Refused(255)
    }
}

fn send(rt: &tokio::runtime::Runtime, job: &Job, tools: &Tools<'_>, flow: &Arc<Flow>, found: Found<PathBuf>) -> Result<Report, Refused> {
    let tops = rt.block_on(async {
        let to = list::far_path(tools.far, &job.to).await.map_err(|why| Refused::because(&format!("{}: {why}", job.shown_far(&job.to))))?;
        let there = match tools.far.stat(&to).await {
            Ok(there) => there,
            Err(No::Lost) => return Err(Refused::lost()),
            Err(no) => return Err(Refused::because(&format!("{}: {}", job.shown_far(&to), list::far_why(&no, false)))),
        };
        let folder = there.as_ref().is_some_and(|attrs| kind(attrs) == Some(Kind::Folder));
        refuse_a_target(folder, &to, &found, || job.shown_far(&to))?;
        let bare = without_slashes(&to);
        Ok(found.roots.iter().map(|root| match &root.name {
            Some(name) if folder => paths::under(&to, name),
            _ => bare.to_string(),
        }).collect::<Vec<String>>())
    })?;
    let landed = if job.froms.len() == 1 { tops.first().cloned().unwrap_or_default() } else { job.to.clone() };
    let screen = Screen::new(&job.label(&found.roots), found.files.len(), found.files.iter().fold(0, |sum, f| sum.saturating_add(f.size)), flow.clone());
    tools.ledger.files(found.files.len());
    let sent = screen.during(|| {
        rt.block_on(async {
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
    });
    Ok(Report::of(job.shown_far(&landed), &screen, found, sent))
}

fn fetch(rt: &tokio::runtime::Runtime, job: &Job, tools: &Tools<'_>, flow: &Arc<Flow>) -> Result<Report, Refused> {
    let found = ui::wait(ts!("Counting the files"), || rt.block_on(list::there(tools.far, &job.froms, job.recursive, cfg!(windows)))).map_err(|_| Refused::lost())?;
    if found.files.is_empty() && found.folders.is_empty() {
        report::nothing(&found.failed);
        return Err(Refused(1));
    }
    let to = PathBuf::from(&job.to);
    let folder = to.is_dir();
    refuse_a_target(folder, &job.to, &found, || job.to.clone())?;
    let tops: Vec<PathBuf> = found.roots.iter().map(|root| match &root.name {
        Some(name) if folder => to.join(name),
        _ => to.clone(),
    }).collect();
    let landed = if found.roots.len() == 1 { tops.first().cloned().unwrap_or_default() } else { to };
    let screen = Screen::new(&job.label(&found.roots), found.files.len(), found.files.iter().fold(0, |sum, f| sum.saturating_add(f.size)), flow.clone());
    tools.ledger.files(found.files.len());
    let sent = screen.during(|| {
        rt.block_on(async {
            let made = down::folders(&found, &tops)?;
            let tops = &tops;
            let went = each(tools, &screen, &found, &made, |entry: &Entry<String>| down::target(tops, entry), |one, entry, to| async move {
                let copied = down::down(&one, &entry.from, &to).await;
                one.over(copied)
            }).await;
            down::finish(&found, tops, &made);
            Ok((made, went))
        })
    });
    Ok(Report::of(landed.display().to_string(), &screen, found, sent))
}

/// 結尾的 `/` 拿掉（只剩 `/` 就留著）。/ Without the `/` at the end (a lone `/` stays).
fn without_slashes(path: &str) -> &str {
    let bare = path.trim_end_matches('/');
    if bare.is_empty() { path } else { bare }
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
        format!("{}:{}", self.device, crate::clean::line(&paths::shown_far(path)))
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
        one(One { tools, name, size: entry.size, mode: entry.mode, tally }, entry, to)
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
