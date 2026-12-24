//! 上傳：先寫到裝置上同資料夾的暫存檔，全部到了才換成正式的檔名。
//! Uploading: into a temporary file in the same folder on the device, which takes the final name once everything is there.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use russh_sftp::protocol::FileAttributes;

use super::far::{kind, Kind, No, Open};
use super::ledger::Key;
use super::list::{far_why, Entry, Failed, Found, Times};
use super::one::{above, beside, file_in_the_way, folder_in_the_way, same_but_for_case, Halt, Made, One, To, Tools, Trouble, FOLDERS};
use super::paths;
use crate::landing;

/// 寫到哪裡。/ Where to write.
enum Spot {
    /// 旁邊的暫存檔，再換成 `dest`；`old` = 現在在那裡的。/ Into a temporary file, then onto `dest`; `old` = what is there now.
    Beside { dest: String, old: Option<FileAttributes> },
    /// 直接寫進去。/ Straight in.
    Straight(String),
}

fn folder_of(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((folder, _)) => folder,
        None => "",
    }
}

pub async fn up(one: &One<'_>, from: &Path, to: &To<String>) -> Result<(), Trouble> {
    one.tools.ledger.go_on().await;
    let path = from.to_path_buf();
    let file = beside(move || File::open(path)).await.map_err(|e| Trouble::here(&e, true))?;
    let (dest, file) = match spot(one.tools, to).await? {
        Spot::Straight(dest) => (dest, file),
        Spot::Beside { dest, old } => match by_a_temporary_file(one, file, &dest, old.as_ref()).await? {
            None => return Ok(()),
            Some(file) => (dest, file),
        },
    };
    straight(one, file, &dest).await
}

/// 看目的地現在是什麼，決定寫到哪裡。/ Look at what the target is now and decide where to write.
async fn spot(tools: &Tools<'_>, to: &To<String>) -> Result<Spot, Trouble> {
    let far = tools.far;
    let fail = |no| Trouble::far(no, false);
    let new = || Ok(Spot::Beside { dest: to.path.clone(), old: None });
    if to.fresh && !to.twin {
        return new();
    }
    let Some(now) = far.lstat(&to.path).await.map_err(fail)? else { return new() };
    if to.fresh && to.twin {
        return Err(same_but_for_case());
    }
    // 連結：換它指到的那個檔案，連結留著；指到不存在的地方就直接寫，由裝置決定。/ A link: the file it points at is replaced and the link stays; one that points nowhere is written through, as the device sees fit.
    let (dest, old) = if kind(&now) == Some(Kind::Link) {
        match far.stat(&to.path).await.map_err(fail)? {
            None => return Ok(Spot::Straight(to.path.clone())),
            Some(old) => (far.real(&to.path).await.map_err(fail)?, old),
        }
    } else {
        (to.path.clone(), now)
    };
    match kind(&old) {
        Some(Kind::File) => {}
        Some(Kind::Folder) => return Err(folder_in_the_way()),
        _ => return Ok(Spot::Straight(dest)),
    }
    if !far.replaces {
        return Ok(Spot::Straight(dest));
    }
    // 改名不看檔案本身的權限：唯讀的檔案要自己擋下來。/ A rename doesn't look at the file's own permissions: a read-only one has to be refused here.
    match far.may_write(&dest).await {
        Err(no @ (No::Denied | No::Lost)) => Err(fail(no)),
        _ => Ok(Spot::Beside { dest, old: Some(old) }),
    }
}

/// 傳好了 = `None`；`Some` = 這裡只能直接寫，檔案還給你。/ Copied = `None`; `Some` = it can only be written straight in, and the file is handed back.
async fn by_a_temporary_file(one: &One<'_>, file: File, dest: &str, old: Option<&FileAttributes>) -> Result<Option<File>, Trouble> {
    let (far, ledger) = (one.tools.far, one.tools.ledger);
    let folder = folder_of(dest);
    let part = paths::under(folder, &landing::part_name());
    let key = ledger.half_there(&part).await;
    // 有舊檔：權限等一下才照舊的，那之前只有自己打得開。/ With an old file it gets that one's permissions in a moment; until then only we can open it.
    let mode = if old.is_some() { 0o600 } else { one.mode.unwrap_or(0o666) & 0o777 };
    let opened = ledger
        .settle(None, async {
            let opened = far.make(&part, Some(mode)).await.map(Arc::new);
            if let Ok(open) = &opened {
                ledger.opened(key, open);
            }
            opened
        })
        .await;
    let open = match opened {
        Ok(open) => open,
        Err(No::Lost) => {
            ledger.left(key);
            return Err(Trouble::All(Halt::Lost));
        }
        Err(no) => {
            ledger.undone(key);
            // 資料夾不能放新檔案，但舊檔寫得進去。/ The folder takes no new files, but the old one can be written.
            return if no == No::Denied && old.is_some() { Ok(Some(file)) } else { Err(would_not_write(one, no, folder).await) };
        }
    };
    if let Some(old) = old {
        if !like(one.tools, &open, old).await {
            put_away(one.tools, key, &open, &part).await;
            return Ok(Some(file));
        }
    }
    let sent = async {
        send(one, file, &open, folder).await?;
        far.close(&open).await.map_err(|no| Trouble::far(no, false))?;
        ledger
            .settle(Some(&one.name), async {
                let placed = far.rename(&part, dest, old.is_some()).await;
                if placed.is_ok() {
                    ledger.placed(key);
                }
                placed
            })
            .await
            .map_err(|no| Trouble::far(no, false))
    }
    .await;
    if sent.is_err() {
        put_away(one.tools, key, &open, &part).await;
    }
    sent.map(|()| None)
}

/// 暫存檔跟舊檔同一個擁有者、群組、權限；做不到就要直接寫進舊檔，不然它會變成別人的。
/// The temporary file gets the old one's owner, group and permissions; when it can't, the old one has to be written into, or it would change hands.
async fn like(tools: &Tools<'_>, open: &Open, old: &FileAttributes) -> bool {
    let far = tools.far;
    let Ok(new) = far.fstat(open).await else { return false };
    if (new.uid, new.gid) != (old.uid, old.gid) && far.give_to(open, old.uid, old.gid).await.is_err() {
        return false;
    }
    match old.permissions {
        Some(mode) => far.set_open_mode(open, mode & 0o777).await.is_ok(),
        None => false,
    }
}

async fn put_away(tools: &Tools<'_>, key: Key, open: &Open, part: &str) {
    let _ = tools.far.close(open).await;
    match tools.far.remove(part).await {
        Ok(()) => tools.ledger.undone(key),
        Err(_) => tools.ledger.left(key),
    }
}

async fn straight(one: &One<'_>, file: File, dest: &str) -> Result<(), Trouble> {
    let (far, ledger) = (one.tools.far, one.tools.ledger);
    let key = ledger.straight(&one.name).await;
    let open = match far.write_over(dest, Some(one.mode.unwrap_or(0o666) & 0o777)).await {
        Ok(open) => open,
        Err(no) => {
            ledger.undone(key);
            return Err(would_not_write(one, no, folder_of(dest)).await);
        }
    };
    let sent = send(one, file, &open, folder_of(dest)).await;
    let closed = far.close(&open).await.map_err(|no| Trouble::far(no, false));
    match sent.and(closed) {
        Ok(()) => {
            ledger.placed(key);
            Ok(())
        }
        Err(Trouble::This(why)) => {
            ledger.spoiled(key);
            Err(Trouble::This(tr!("{why}; it had to be written in place and is incomplete now")))
        }
        // 整批停下來：留在帳上，最後會說它不完整。/ Everything stops: it stays on the books and is named as incomplete at the end.
        Err(all) => Err(all),
    }
}

/// 送出內容；進度以裝置確認收到的為準。/ Send the content; the progress is what the device confirmed.
async fn send(one: &One<'_>, mut file: File, open: &Open, folder: &str) -> Result<(), Trouble> {
    let tools = one.tools;
    let size = tools.far.write_size;
    let mut waiting = FuturesUnordered::new();
    let mut at = 0u64;
    loop {
        tools.ledger.go_on().await;
        let permit = loop {
            tokio::select! {
                biased;
                Some(written) = waiting.next(), if !waiting.is_empty() => match written {
                    Ok(n) => one.tally.add(n),
                    Err(no) => return Err(would_not_write(one, no, folder).await),
                },
                permit = tools.requests.acquire() => break permit,
            }
        };
        let (back, data) = beside(move || {
            let mut data = Vec::with_capacity(size);
            Read::by_ref(&mut file).take(size as u64).read_to_end(&mut data).map(|_| (file, data))
        })
        .await
        .map_err(|e| Trouble::here(&e, true))?;
        file = back;
        if data.is_empty() {
            break;
        }
        let (n, from) = (data.len() as u64, at);
        at = at.saturating_add(n);
        waiting.push(async move {
            let written = tools.far.write(open, from, data).await;
            drop(permit);
            written.map(|()| n)
        });
    }
    while let Some(written) = waiting.next().await {
        match written {
            Ok(n) => one.tally.add(n),
            Err(no) => return Err(would_not_write(one, no, folder).await),
        }
    }
    if tools.keep {
        // 不肯就算了：內容已經到了，系統的 `sftp` 也不管。/ Refused is all right: the content is there, and the system's `sftp` doesn't mind either.
        let _ = tools.far.set_open(open, as_here(one.mode, one.times, 0o777)).await;
    }
    Ok(())
}

/// 跟這台電腦上的一樣：權限（只留 `bits`）與時間。/ As it is on this computer: permissions (`bits` of them) and times.
fn as_here(mode: Option<u32>, times: Option<Times>, bits: u32) -> FileAttributes {
    FileAttributes { permissions: mode.map(|m| m & bits), atime: times.map(|t| t.read), mtime: times.map(|t| t.changed), ..FileAttributes::empty() }
}

/// 寫不進去：磁碟真的滿了的話，後面的也不必試。/ It could not be written: when the disk really is full, the rest need not be tried.
async fn would_not_write(one: &One<'_>, no: No, folder: &str) -> Trouble {
    match &no {
        No::Said(said) => {
            if one.tools.far.full(folder, one.size.saturating_sub(one.tally.moved())).await {
                return Trouble::All(Halt::FullThere);
            }
            if said.is_empty() {
                return Trouble::This(ts!("the device could not write it (is there a quota?)").into());
            }
            Trouble::far(no, false)
        }
        _ => Trouble::far(no, false),
    }
}

/// 建立資料夾，上面的先。傳的時候自己要寫得進去，正式的權限最後才給（[`finish`]）。
/// Make the folders, parents first. We have to be able to write into them during the copy; their real permissions come last ([`finish`]).
pub async fn folders(tools: &Tools<'_>, found: &Found<PathBuf>, tops: &[String]) -> Result<Made, Halt> {
    let mut made = Made::default();
    for level in levels(&found.folders) {
        let todo: Vec<&Entry<PathBuf>> = level.into_iter().filter(|e| !above(&e.rel).is_some_and(|up| made.refuses(e.root, up))).collect();
        let answers: Vec<_> = futures_util::stream::iter(todo)
            .map(|entry| async move {
                tools.ledger.go_on().await;
                let path = target(tops, entry);
                (entry, make(tools, &path, entry.mode.map(|m| m & 0o777 | 0o700)).await)
            })
            .buffer_unordered(FOLDERS)
            .collect()
            .await;
        for (entry, answer) in answers {
            match answer {
                Ok(true) => drop(made.fresh.insert((entry.root, entry.rel.clone()))),
                Ok(false) => {}
                Err(None) => return Err(Halt::Lost),
                Err(Some(why)) => {
                    made.failed.push(Failed::new(&found.shown(entry.root, &entry.rel), why));
                    made.refused.push((entry.root, entry.rel.clone()));
                }
            }
        }
    }
    Ok(made)
}

/// 建立一個；`true` = 本來沒有。`Err(None)` = 連線斷了。/ Make one; `true` = it was not there before. `Err(None)` = the connection is gone.
async fn make(tools: &Tools<'_>, path: &str, mode: Option<u32>) -> Result<bool, Option<String>> {
    let no = match tools.far.mkdir(path, Some(mode.unwrap_or(0o777))).await {
        Ok(()) => return Ok(true),
        Err(No::Lost) => return Err(None),
        Err(no) => no,
    };
    // 本來就有的話 SFTP 只說「Failure」。/ For one that is there already SFTP only says "Failure".
    match tools.far.stat(path).await {
        Ok(Some(attrs)) if kind(&attrs) == Some(Kind::Folder) => Ok(false),
        Ok(Some(_)) => Err(Some(file_in_the_way().into())),
        Err(No::Lost) => Err(None),
        _ => Err(Some(far_why(&no, false))),
    }
}

/// 我們建立的資料夾給回來源的權限，最裡面的先（外層關起來之後就進不去了）。跟 `scp` 一樣不經過 umask。`-p`：本來就在的也是，時間也照來源。
/// The folders we made get their source's permissions, the innermost first (once an outer one is shut there is no way in). Without the umask, as `scp` does. With `-p` those that were there as well, and the times too.
pub async fn finish(tools: &Tools<'_>, found: &Found<PathBuf>, tops: &[String], made: &Made) {
    for level in levels(&found.folders).into_iter().rev() {
        futures_util::stream::iter(level.into_iter().filter(|e| if tools.keep { !made.refuses(e.root, &e.rel) } else { made.fresh.contains(&(e.root, e.rel.clone())) }))
            .for_each_concurrent(FOLDERS, |entry| async move {
                let times = entry.times.filter(|_| tools.keep);
                if entry.mode.is_some() || times.is_some() {
                    let _ = tools.far.set(&target(tops, entry), as_here(entry.mode, times, 0o1777)).await;
                }
            })
            .await;
    }
}

/// 照深度分開，淺的在前面。/ Split by depth, the shallow ones first.
fn levels<P>(folders: &[Entry<P>]) -> Vec<Vec<&Entry<P>>> {
    let mut levels: Vec<Vec<&Entry<P>>> = Vec::new();
    for entry in folders {
        let depth = if entry.rel.is_empty() { 0 } else { entry.rel.matches('/').count().saturating_add(1) };
        while levels.len() <= depth {
            levels.push(Vec::new());
        }
        if let Some(level) = levels.get_mut(depth) {
            level.push(entry);
        }
    }
    levels
}

/// 這一個在裝置上的位置。/ Where this one is on the device.
pub fn target<P>(tops: &[String], entry: &Entry<P>) -> String {
    paths::under(tops.get(entry.root).map(String::as_str).unwrap_or_default(), &entry.rel)
}
