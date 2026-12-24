//! 每個指令實際做的事。裝置說不行時 SFTP 常常只有一句「Failure」，所以沒做成就再看一眼，把真正的原因說出來。
//! 做成了就不說話（跟 shell 一樣）；萬用字元改了好幾個才說改了幾個。
//!
//! What each command does. When the device refuses, SFTP often says no more than "Failure", so after a refusal one more look
//! tells the real reason. What worked says nothing (as in a shell); only a wildcard that changed several says how many.

use std::future::Future;
use std::path::Path;
use std::process::Command;

use futures_util::StreamExt;
use russh_sftp::protocol::FileAttributes;

use super::prompt::{self, Mode};
use super::says::{self, Item};
use super::words::{self, line, Asked, Name, Word};
use super::{local, Now, State};
use crate::color::{self, Stream};
use crate::lang::noun;
use crate::ui::{self, Mark};
use crate::xfer::far::{kind, Far, Kind, No};
use crate::xfer::list::{far_path, far_why, here_why, unfold, Failed, Folders, Names};
use crate::xfer::paths::{self, Place, Unusable};
use crate::xfer::route::Way;
use crate::xfer::{report, Job, Session, Tool};
use crate::{clean, creds};

/// 做完一個指令之後。/ After a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    GoOn,
    Leave,
    /// 連線斷了；`said` = 已經說過了。/ The connection is gone; `said` = that has been said.
    Lost { said: bool },
}

/// 沒做成。/ It was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Not {
    Lost,
    /// 按了 Ctrl+C，沒等到回答。/ Ctrl+C was pressed before the answer came.
    Stopped,
    /// 這句話就是原因。/ This sentence says why.
    Because(String),
}

type Done<T = ()> = Result<T, Not>;

fn because<T>(name: &str, why: &str) -> Done<T> {
    Err(Not::Because(format!("{}: {why}", clean::line(name))))
}

fn not_there() -> &'static str {
    ts!("it is not there")
}

fn no_place() -> &'static str {
    ts!("the folder it should go into is not there")
}

/// 同時對裝置做幾件。/ How many things are done on the device at once.
const AT_ONCE: usize = 16;

pub struct Orders<'a> {
    pub session: &'a Session,
    pub now: &'a Now,
    /// 裝置在訊息裡的寫法。/ How messages write the device.
    pub device: &'a str,
    /// 要打它時的寫法（[`super::To::typed`]）。/ How it is typed ([`super::To::typed`]).
    pub typed: &'a str,
    pub place: Place,
}

impl Orders<'_> {
    pub fn run(&mut self, asked: &Asked) -> After {
        let done = match (asked.name, asked.path(0)) {
            (Name::Get | Name::Put, Some(from)) => return self.copy(asked, from),
            (Name::Exit, _) => return After::Leave,
            (Name::Ls, word) => self.ls(asked, word),
            (Name::Cd, word) => self.cd(word),
            (Name::Pwd, _) => {
                outln!("{}", clean::line(&self.place.folder));
                Ok(())
            }
            (Name::Mkdir, Some(folder)) => self.one(folder, asked.name, |far, path| async move { far.mkdir(&path, None).await }),
            (Name::Rmdir, Some(folder)) => self.one(folder, asked.name, |far, path| async move { far.rmdir(&path).await }),
            (Name::Rm, Some(word)) => self.each(word, asked.name, |far, path| async move { far.remove(&path).await }),
            (Name::Chmod, Some(word)) => self.each(word, asked.name, |far, path| async move { far.set_mode(&path, asked.number).await }),
            (Name::Chown | Name::Chgrp, Some(word)) => {
                let owner = asked.name == Name::Chown;
                self.each(word, asked.name, move |far, path| async move { give(far, &path, owner, asked.number).await })
            }
            (Name::Rename, Some(old)) => self.rename(old, asked.path(1).unwrap_or(old)),
            (Name::Ln | Name::Symlink, Some(old)) => self.link(old, asked.path(1).unwrap_or(old), asked.name == Name::Symlink || asked.has("s")),
            (Name::Df, word) => self.df(word, asked.has("i")),
            (Name::Lcd, word) => self.lcd(word),
            (Name::Lpwd, _) => lpwd(),
            (Name::Lmkdir, Some(folder)) => lmkdir(&local::path(folder)),
            (Name::Lls, _) => self.outside(&format!("{} {}", if cfg!(windows) { "dir" } else { "ls" }, asked.rest)),
            (Name::Shell, _) => self.outside(&asked.rest),
            (Name::Help, word) => help(word, self.typed),
            // `words::parse` 已經看過該有的都在。/ `words::parse` has seen to it that what is needed is there.
            (_, None) => Ok(()),
        };
        match done {
            Ok(()) => {}
            Err(Not::Lost) => return After::Lost { said: false },
            Err(Not::Because(why)) => ui::say(Mark::Bad, &why),
            Err(Not::Stopped) if changes(asked.name) => ui::say(Mark::Off, ts!("Stopped waiting for the answer. The device may still have done it.")),
            Err(Not::Stopped) => ui::say(Mark::Off, ts!("Stopped.")),
        }
        if self.session.is_over() { After::Lost { said: false } } else { After::GoOn }
    }

    /// 問裝置一件事；久一點才回答的話轉圈。/ Ask the device something; the spinner turns when the answer takes a while.
    fn ask<T>(&self, work: impl Future<Output = T>) -> Done<T> {
        ui::wait(ts!("Waiting for the device"), || self.session.ask(work)).ok_or(Not::Stopped)
    }

    /// 一個路徑，萬用字元不算。/ One path; wildcards mean nothing.
    async fn path(&self, word: &Word) -> Done<String> {
        self.whole(&self.place.full(&word.text()), word).await
    }

    async fn whole(&self, path: &str, word: &Word) -> Done<String> {
        match far_path(self.session.far(), path).await {
            Ok(path) => Ok(path),
            Err(_) if self.session.is_over() => Err(Not::Lost),
            Err(why) => because(&word.text(), &why),
        }
    }

    /// 那個字指的是哪些：萬用字元展開；一個都沒有就是不在那裡。/ What the word stands for, wildcards worked out; none at all means it is not there.
    async fn found(&self, word: &Word) -> Done<Vec<String>> {
        let pattern = self.whole(&self.place.full_pattern(&word.pattern()), word).await?;
        match unfold(self.session.far(), &pattern, Names::Itself).await {
            Err(_) => Err(Not::Lost),
            Ok(found) if found.is_empty() => because(&word.text(), not_there()),
            Ok(found) => Ok(found),
        }
    }

    // ------------------------------------------------------------ 看 / looking

    fn ls(&self, asked: &Asked, word: Option<&Word>) -> Done {
        let mut items = self.ask(async {
            let far = self.session.far();
            let Some(word) = word else { return self.inside(&self.place.folder, asked).await };
            let found = self.found(word).await?;
            let one = match found.as_slice() {
                [one] if !paths::wild(&word.pattern()) => one,
                many => return self.listed(many).await,
            };
            // 連結跟過去：指到資料夾就列它的內容。/ A link is followed: one to a folder shows what is in it.
            match far.stat(one).await {
                Ok(Some(attrs)) if kind(&attrs) == Some(Kind::Folder) => self.inside(one, asked).await,
                Err(No::Lost) => Err(Not::Lost),
                _ => Ok(vec![Item::of(self.place.short(one), look(far, one).await?.unwrap_or_default())]),
            }
        })??;
        says::sort(&mut items, asked);
        for line in says::listing(&items, asked, ui::columns(Stream::Out), color::enabled(Stream::Out)) {
            if self.session.stopping() {
                return Err(Not::Stopped);
            }
            outln!("{line}");
        }
        Ok(())
    }

    /// 資料夾裡的。/ What is in a folder.
    async fn inside(&self, folder: &str, asked: &Asked) -> Done<Vec<Item>> {
        match self.session.far().listed(folder).await {
            Ok(files) => Ok(files.into_iter().filter(|f| asked.has("a") || !f.filename.starts_with('.')).map(Item::from).collect()),
            Err(No::Lost) => Err(Not::Lost),
            Err(no) => because(&self.place.short(folder), &far_why(&no, true)),
        }
    }

    /// 萬用字元找到的這些各是什麼。一個一個問太慢：它們所在的資料夾各列一次。/ What each of these is that a wildcard found. Asking one by one is slow: the folders they are in are listed, once each.
    async fn listed(&self, found: &[String]) -> Done<Vec<Item>> {
        let mut folders: std::collections::HashMap<&str, std::collections::HashMap<String, Item>> = std::collections::HashMap::new();
        let mut items = Vec::new();
        for path in found {
            let (folder, name) = path.rsplit_once('/').unwrap_or((".", path));
            let folder = if folder.is_empty() { "/" } else { folder };
            if !folders.contains_key(folder) {
                let files = match self.session.far().listed(folder).await {
                    Err(No::Lost) => return Err(Not::Lost),
                    files => files.unwrap_or_default(),
                };
                folders.insert(folder, files.into_iter().map(|f| (f.filename.clone(), Item::from(f))).collect());
            }
            let known = folders.get_mut(folder).and_then(|names| names.remove(name));
            let mut item = match known {
                Some(item) => item,
                None => Item::of(String::new(), look(self.session.far(), path).await?.unwrap_or_default()),
            };
            item.shown = self.place.short(path);
            items.push(item);
        }
        Ok(items)
    }

    fn cd(&mut self, word: Option<&Word>) -> Done {
        let Some(word) = word else {
            self.place.folder = self.place.home.clone();
            return Ok(());
        };
        let folder = self.ask(async {
            let far = self.session.far();
            let folder = one_folder(word, self.found(word).await?, |path| async move { Ok(there(far.stat(&path).await)?.is_some_and(|a| kind(&a) == Some(Kind::Folder))) }, |path| self.place.short(path)).await?;
            match far.real(&folder).await {
                Ok(real) => Ok(real),
                Err(No::Lost) => Err(Not::Lost),
                Err(no) => because(&word.text(), &far_why(&no, true)),
            }
        })??;
        self.place.folder = folder;
        Ok(())
    }

    fn df(&self, word: Option<&Word>, inodes: bool) -> Done {
        let far = self.session.far();
        if !far.tells_room {
            return Err(Not::Because(ts!("This device does not tell over SFTP how full its disk is.").into()));
        }
        let room = self.ask(async {
            let path = match word {
                Some(word) => self.path(word).await?,
                None => self.place.folder.clone(),
            };
            match far.room(&path).await {
                Ok(room) => Ok(room),
                Err(No::Lost) => Err(Not::Lost),
                Err(no) => because(&self.place.short(&path), &far_why(&no, true)),
            }
        })??;
        out!("{}", says::disk(&room, inodes, color::enabled(Stream::Out)));
        Ok(())
    }

    // ------------------------------------------------------------ 改 / changing

    /// 對一個路徑做一件事（萬用字元不算）。/ One step on one path (wildcards mean nothing).
    fn one<'s, F: Future<Output = Result<(), No>>>(&'s self, word: &Word, name: Name, step: impl Fn(&'s Far, String) -> F) -> Done {
        let far: &Far = self.session.far();
        self.ask(async {
            let path = self.path(word).await?;
            match step(far, path.clone()).await {
                Ok(()) => Ok(()),
                Err(no) => because(&word.text(), &self.why(name, &path, no).await?),
            }
        })?
    }

    /// 對那個字指的每一個做同一件事。/ The same step on each that the word stands for.
    fn each<'s, F: Future<Output = Result<(), No>>>(&'s self, word: &Word, name: Name, step: impl Fn(&'s Far, String) -> F) -> Done {
        let far: &Far = self.session.far();
        let found = self.ask(self.found(word))??;
        let count = found.len();
        let step = &step;
        let tried = |path: String| async move {
            // 讀出來的不是它真正的名稱：照這個名稱去做，不是找不到就是找到別的。/ What was read is not its real name: used as one it finds nothing, or something else.
            if path.contains('\u{fffd}') {
                return Ok(Some(Failed::name(&self.place.short(&path), Unusable::NotText)));
            }
            match step(far, path.clone()).await {
                Ok(()) => Ok(None),
                Err(no) => Ok(Some(Failed::new(&self.place.short(&path), self.why(name, &path, no).await?))),
            }
        };
        if let [one] = found.as_slice() {
            return match self.ask(tried(one.clone()))?? {
                None => Ok(()),
                Some(failed) => {
                    ui::say(Mark::Bad, &format!("{}: {}", clean::line(&failed.shown), failed.why));
                    report::list(Tool::Sftp, &[failed], false);
                    Ok(())
                }
            };
        }
        // 好幾個：Ctrl+C 之後不再開始新的，做到一半的等它的回答，說的數字才是真的。/ Several: after Ctrl+C no new one begins and those under way are waited for, so the number that is said is true.
        let work = async {
            let mut steps = futures_util::stream::iter(found).take_while(|_| std::future::ready(!self.session.stopping())).map(tried).buffered(AT_ONCE);
            let (mut done, mut failed) = (0usize, Vec::new());
            while let Some(step) = steps.next().await {
                match step {
                    Ok(None) => done = done.saturating_add(1),
                    Ok(Some(one)) => failed.push(one),
                    Err(not) => return Err::<_, Not>(not),
                }
            }
            Ok((done, failed))
        };
        let (done, failed) = ui::wait(ts!("Waiting for the device"), || self.session.finish(work)).ok_or(Not::Stopped)??;
        let of = if name == Name::Rm { noun::FILE } else { noun::ITEM };
        let how_many = if done == count { ui::count(done, of) } else { of.after(&tr!("{} of {}", done, count), false) };
        let text = if name == Name::Rm { tr!("{} removed.", how_many) } else { tr!("{} changed.", how_many) };
        match (done, failed.is_empty()) {
            _ if self.session.stopping() && done < count => ui::say(Mark::Off, &tr!("Stopped. {}", text)),
            (_, true) => ui::say(Mark::Ok, &text),
            (0, false) => ui::say(Mark::Bad, &text),
            (_, false) => ui::say(Mark::Warn, &text),
        }
        report::list(Tool::Sftp, &failed, true);
        Ok(())
    }

    fn rename(&self, old: &Word, new: &Word) -> Done {
        self.ask(async {
            let far = self.session.far();
            let (from, to) = (self.path(old).await?, self.path(new).await?);
            let Err(no) = far.rename(&from, &to, far.replaces).await else { return Ok(()) };
            if no == No::Lost {
                return Err(Not::Lost);
            }
            let Some(moved) = look(far, &from).await? else { return because(&old.text(), not_there()) };
            match there(far.stat(&to).await)?.map(|attrs| kind(&attrs)) {
                Some(Some(Kind::Folder)) if kind(&moved) != Some(Kind::Folder) => {
                    let inside = paths::under(&new.text(), paths::own_name(&from, false).unwrap_or_default());
                    because(&new.text(), &tr!("a folder. To move it in there: {}", line("rename", &[&old.text(), &inside])))
                }
                Some(_) => because(&new.text(), ts!("it is already there")),
                None if no == No::Gone => because(&new.text(), no_place()),
                None => because(&old.text(), &reason(&no)),
            }
        })?
    }

    fn link(&self, old: &Word, new: &Word, symbolic: bool) -> Done {
        let far = self.session.far();
        if !symbolic && !far.links {
            return Err(Not::Because(tr!("This device can't give a file a second name over SFTP. A symbolic link does nearly the same: {}", line("ln -s", &[&old.text(), &new.text()]))));
        }
        self.ask(async {
            let link = self.path(new).await?;
            // 連結裡的路徑照打的寫，跟 `ln -s` 一樣。/ The path inside a link is what was typed, as with `ln -s`.
            let made = if symbolic { far.symlink(&link, &old.text()).await } else { far.hardlink(&self.path(old).await?, &link).await };
            let Err(no) = made else { return Ok(()) };
            if !symbolic && look(far, &self.path(old).await?).await?.is_none() {
                return because(&old.text(), not_there());
            }
            because(&new.text(), &self.why(Name::Ln, &link, no).await?)
        })?
    }

    /// 裝置說不行：再看一眼，說出原因。/ The device said no: one more look, and the reason.
    async fn why(&self, name: Name, path: &str, no: No) -> Done<String> {
        if no == No::Lost {
            return Err(Not::Lost);
        }
        let far = self.session.far();
        let is = look(far, path).await?;
        let folder = is.as_ref().is_some_and(|attrs| kind(attrs) == Some(Kind::Folder));
        let typed = self.place.short(path);
        Ok(match (name, is.is_some()) {
            (Name::Mkdir | Name::Ln, true) => ts!("it is already there").into(),
            (Name::Mkdir | Name::Ln, false) if no == No::Gone => no_place().into(),
            (Name::Rmdir, true) if !folder => tr!("not a folder. To remove it: {}", line("rm", &[&typed])),
            (Name::Rmdir, true) if far.list(path).await.is_ok_and(|inside| !inside.is_empty()) => ts!("it is not empty").into(),
            (Name::Rm, true) if folder => tr!("a folder. To remove it once it is empty: {}", line("rmdir", &[&typed])),
            _ => reason(&no),
        })
    }

    // ------------------------------------------------------------ 複製 / copying

    fn copy(&self, asked: &Asked, from: &Word) -> After {
        let up = asked.name == Name::Put;
        let there = |word: Option<&Word>| word.map_or_else(|| self.place.folder.clone(), |w| self.place.full(&w.text()));
        let here = |word: Option<&Word>| word.map(local::path).filter(|p| !p.is_empty()).unwrap_or_else(|| ".".into());
        let job = Job {
            tool: Tool::Sftp,
            way: if up { Way::Up } else { Way::Down },
            folders: if asked.has("rR") { Folders::WithoutLinks } else { Folders::No },
            keep: asked.has("pP"),
            device: self.device.into(),
            place: self.place.clone(),
            froms: if up { local::unfold(from) } else { vec![self.place.full_pattern(&from.pattern())] },
            to: if up { there(asked.path(1)) } else { here(asked.path(1)) },
        };
        let code = self.session.copy(&job);
        if self.session.is_over() { After::Lost { said: code == 255 } } else { After::GoOn }
    }

    // ------------------------------------------------------------ 這台電腦 / this computer

    fn lcd(&self, word: Option<&Word>) -> Done {
        let folder = match word {
            None => creds::home_dir().to_string_lossy().into_owned(),
            Some(word) => futures_util::FutureExt::now_or_never(one_folder(word, local::unfold(word), |path| async move { Ok(Path::new(&path).is_dir()) }, str::to_string)).unwrap_or(Err(Not::Stopped))?,
        };
        // 剛停掉的下載可能還在刪它的暫存檔，路徑是從現在這裡算的。/ A download just stopped may still be removing its temporary file, whose path starts from here.
        self.session.settle();
        std::env::set_current_dir(&folder).or_else(|e| because(&folder, &here_why(&e, true)))
    }

    /// 交給這台電腦的 shell；空的 = 開一個。/ Hand it to this computer's shell; empty = open one.
    fn outside(&self, command: &str) -> Done {
        let shell = std::env::var(if cfg!(windows) { "ComSpec" } else { "SHELL" }).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }.into());
        let mut run = Command::new(&shell);
        let command = command.trim();
        if !command.is_empty() {
            #[cfg(windows)]
            std::os::windows::process::CommandExt::raw_arg(run.arg("/c"), command);
            #[cfg(not(windows))]
            run.arg("-c").arg(command);
        }
        self.now.is(State::Outside);
        prompt::set(Mode::Before);
        let ended = run.status();
        prompt::set(Mode::Running);
        self.now.is(State::Running);
        match ended {
            Err(e) => because(&shell, &e.to_string()),
            // 終端機印的 `^C` 自己一行，跟 shell 一樣。/ The terminal's `^C` keeps a line of its own, as in a shell.
            Ok(status) if interrupted(status) => {
                eoutln!();
                Ok(())
            }
            // 自己開的 shell 結束碼是最後一個指令的，說了沒有意義。/ An opened shell ends with its last command's code, which says nothing.
            Ok(status) if !command.is_empty() && !status.success() => {
                if let Some(code) = status.code() {
                    ui::hint(&tr!("exit code {code}"));
                }
                Ok(())
            }
            Ok(_) => Ok(()),
        }
    }
}

/// 是 Ctrl+C 停掉的；有的 shell 用結束碼 130 說。/ Whether Ctrl+C ended it; some shells say so with exit code 130.
fn interrupted(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    if std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGINT) {
        return true;
    }
    status.code() == Some(130)
}

/// 做了就改變裝置上的東西。/ Whether it changes something on the device.
fn changes(name: Name) -> bool {
    matches!(name, Name::Mkdir | Name::Rmdir | Name::Rm | Name::Rename | Name::Chmod | Name::Chown | Name::Chgrp | Name::Ln | Name::Symlink)
}

/// 改東西時的「不行」。/ A "no" to a change.
fn reason(no: &No) -> String {
    if *no == No::Denied { ts!("no permission to do that").into() } else { far_why(no, false) }
}

/// 那裡有什麼，連結不跟過去；問不出來當作沒有。/ What is there, links not followed; what can't be told counts as nothing.
async fn look(far: &Far, path: &str) -> Done<Option<FileAttributes>> {
    there(far.lstat(path).await)
}

fn there(answer: Result<Option<FileAttributes>, No>) -> Done<Option<FileAttributes>> {
    match answer {
        Err(No::Lost) => Err(Not::Lost),
        answer => Ok(answer.unwrap_or_default()),
    }
}

/// 擁有者與群組要一起給：先看另一個現在是誰。/ Owner and group go together: the other one is looked up first.
async fn give(far: &Far, path: &str, owner: bool, id: u32) -> Result<(), No> {
    let now = far.stat(path).await?.ok_or(No::Gone)?;
    let (uid, gid) = if owner { (Some(id), now.gid) } else { (now.uid, Some(id)) };
    far.set(path, FileAttributes { uid, gid, ..FileAttributes::empty() }).await
}

/// `cd`、`lcd` 要的那一個：萬用字元可以，只要剛好合一個資料夾。/ The one `cd` and `lcd` want: a wildcard is fine as long as it fits exactly one folder.
async fn one_folder<F: Future<Output = Done<bool>>>(word: &Word, found: Vec<String>, is_folder: impl Fn(String) -> F, shown: impl Fn(&str) -> String) -> Done<String> {
    let many = found.len() > 1;
    let mut folders = Vec::new();
    let mut looked = futures_util::stream::iter(found).map(|path| {
        let is = is_folder(path.clone());
        async move { is.await.map(|is| is.then_some(path)) }
    }).buffered(AT_ONCE);
    while let Some(folder) = looked.next().await {
        folders.extend(folder?);
    }
    match folders.as_slice() {
        [one] => Ok(one.clone()),
        [] if many => because(&word.text(), ts!("no folder fits that")),
        [] => because(&word.text(), ts!("not a folder")),
        several => because(&word.text(), &tr!("several folders fit that: {}", ui::clip(&several.iter().map(|f| clean::line(&shown(f)).into_owned()).collect::<Vec<_>>().join(ts!(", ")), 200))),
    }
}

fn lpwd() -> Done {
    match std::env::current_dir() {
        Ok(folder) => {
            outln!("{}", clean::line(&folder.to_string_lossy()));
            Ok(())
        }
        Err(e) => because(".", &here_why(&e, true)),
    }
}

fn lmkdir(folder: &str) -> Done {
    std::fs::create_dir(folder).or_else(|e| {
        let why = match e.kind() {
            std::io::ErrorKind::AlreadyExists => ts!("it is already there").into(),
            std::io::ErrorKind::NotFound => no_place().into(),
            _ => here_why(&e, false),
        };
        because(folder, &why)
    })
}

fn help(word: Option<&Word>, device: &str) -> Done {
    let Some(word) = word else {
        ui::print(&says::help());
        ui::hint_out(ts!("Tab completes names, ↑ ↓ bring earlier commands back, and Ctrl+C stops a copy without leaving."));
        return Ok(());
    };
    match words::about(&word.text()) {
        Ok(command) => {
            says::help_about(command).iter().for_each(|group| ui::print(std::slice::from_ref(group)));
            Ok(())
        }
        Err(wrong) => Err(Not::Because(wrong.said(device))),
    }
}
