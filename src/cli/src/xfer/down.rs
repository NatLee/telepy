//! 下載：寫到這台電腦的規則跟 `telepy cp` 同一套（[`landing`]）。
//! Downloading: written on this computer by the same rules as `telepy cp` ([`landing`]).

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use futures_util::stream::FuturesOrdered;
use futures_util::StreamExt;

use super::far::Open;
use super::list::{here_why, Entry, Failed, Found, Times};
use super::one::{above, beside, file_in_the_way, folder_in_the_way, same_but_for_case, Halt, Made, One, To, Trouble};
use crate::landing::{self, Where};

pub async fn down(one: &One<'_>, from: &str, to: &To<PathBuf>) -> Result<(), Trouble> {
    one.tools.ledger.go_on().await;
    // 放掉它就會請裝置關掉，不等回答：每個檔案省一次來回。/ Letting go of it has the device close it without waiting for the answer: one round trip less per file.
    let open = one.tools.far.open_to_read(from).await.map_err(|no| Trouble::far(no, true))?;
    fetch(one, &open, to).await
}

async fn fetch(one: &One<'_>, open: &Open, to: &To<PathBuf>) -> Result<(), Trouble> {
    let ledger = one.tools.ledger;
    let fail = |e: std::io::Error| Trouble::here(&e, false);
    let (dest, checked) = (to.path.clone(), to.fresh && to.twin);
    let (taken, found) = beside(move || {
        if checked && std::fs::symlink_metadata(&dest).is_ok() {
            return Ok((true, Where::Direct));
        }
        landing::choose(&dest).map(|w| (false, w))
    })
    .await
    .map_err(fail)?;
    if taken {
        return Err(same_but_for_case());
    }
    let Where::Beside { part, dest, old } = found else { return straight(one, open, &to.path).await };
    let key = ledger.half_here(part.clone()).await;
    let (at, was, mode) = (part.clone(), old.clone(), new_mode(one));
    let made = ledger
        .settle(None, beside(move || {
            let file = landing::make(&at, was.as_ref(), mode)?;
            // 別人的檔案、權限改不成一樣的：直接寫進舊檔。/ Someone else's file, or one whose permissions can't be matched: write into the old one.
            if was.as_ref().is_some_and(|was| !landing::fits(&at, &file, was)) {
                drop(file);
                std::fs::remove_file(&at)?;
                return Ok(None);
            }
            Ok(Some(file))
        }))
        .await;
    let file = match made {
        Ok(Some(file)) => file,
        Ok(None) => {
            ledger.undone(key);
            return straight(one, open, &dest).await;
        }
        Err(e) => {
            ledger.undone(key);
            // 資料夾不能放新檔案，但舊檔寫得進去。/ The folder takes no new files, but the old one can be written.
            return if e.kind() == std::io::ErrorKind::PermissionDenied && old.is_some() { straight(one, open, &dest).await } else { Err(fail(e)) };
        }
    };
    let got = match receive(one, open, file).await {
        Ok(()) => {
            let (from, dest) = (part.clone(), dest.clone());
            ledger
                .settle(Some(&one.name), async {
                    let placed = beside(move || std::fs::rename(from, dest)).await;
                    if placed.is_ok() {
                        ledger.placed(key);
                    }
                    placed
                })
                .await
                .map_err(fail)
        }
        Err(e) => Err(e),
    };
    if got.is_err() {
        match beside(move || std::fs::remove_file(part)).await {
            Ok(()) => ledger.undone(key),
            Err(_) => ledger.left(key),
        }
    }
    got
}

/// 新檔案的權限（還要過 umask）。自己一定寫得進去，跟 `scp` 一樣（唯讀的來源下載回來是可寫的）。
/// A new file's permissions (the umask still applies). Always writable by us, as `scp` has it (a read-only source comes back writable).
fn new_mode(one: &One<'_>) -> Option<u32> {
    one.mode.map(|m| m & 0o777 | 0o200)
}

async fn straight(one: &One<'_>, open: &Open, dest: &Path) -> Result<(), Trouble> {
    let ledger = one.tools.ledger;
    if dest.is_dir() {
        return Err(folder_in_the_way());
    }
    let key = ledger.straight(&one.name).await;
    let (path, mode) = (dest.to_path_buf(), new_mode(one));
    let file = match beside(move || {
        let mut new = std::fs::OpenOptions::new();
        new.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, mode.unwrap_or(0o666));
        #[cfg(not(unix))]
        let _ = mode;
        new.open(path)
    })
    .await
    {
        Ok(file) => file,
        Err(e) => {
            ledger.undone(key);
            return Err(Trouble::here(&e, false));
        }
    };
    match receive(one, open, file).await {
        Ok(()) => {
            ledger.placed(key);
            Ok(())
        }
        Err(Trouble::This(why)) => {
            ledger.spoiled(key);
            Err(Trouble::This(tr!("{why}; it had to be written in place and is incomplete now")))
        }
        Err(all) => Err(all),
    }
}

/// 照順序收、照順序寫。數好之後變長或變短的檔案，以讀到的為準。/ Received and written in order. A file that grew or shrank since it was counted is taken as it is read.
async fn receive(one: &One<'_>, open: &Open, mut file: File) -> Result<(), Trouble> {
    let tools = one.tools;
    let fail = |no| Trouble::far(no, true);
    let mut coming = FuturesOrdered::new();
    let mut next = 0u64;
    // 已經問過「後面還有嗎」。/ Whether "is there more?" has been asked.
    let mut asked_the_end = false;
    loop {
        while !asked_the_end {
            // 手上沒有在等的才停下來等名額，不然先收已經在路上的。/ Wait for a free place only with nothing under way; else take what is coming first.
            let permit = if coming.is_empty() {
                tools.requests.acquire().await.ok()
            } else {
                match tools.requests.try_acquire() {
                    Ok(permit) => Some(permit),
                    Err(_) => break,
                }
            };
            let left = one.size.saturating_sub(next);
            asked_the_end = left == 0;
            let most = tools.far.read_size();
            let len = if asked_the_end { most } else { most.min(u32::try_from(left).unwrap_or(u32::MAX)) };
            let at = next;
            next = next.saturating_add(u64::from(len));
            coming.push_back(async move { (at, len, tools.far.read(open, at, len).await, permit) });
        }
        let Some((at, len, data, _permit)) = coming.next().await else { break };
        tools.ledger.go_on().await;
        let data = data.map_err(fail)?;
        let got = data.len() as u64;
        if got > 0 {
            file = beside(move || {
                file.write_all(&data)?;
                Ok(file)
            })
            .await
            .map_err(|e| Trouble::here(&e, false))?;
            one.tally.add(got);
        }
        if got < u64::from(len) {
            break;
        }
        // 說好的長度之後還有東西：檔案變長了，繼續問。/ There was more after the length we were told: it grew, so keep asking.
        if asked_the_end && coming.is_empty() {
            (asked_the_end, next) = (false, at.saturating_add(got));
        }
    }
    let kept = tools.keep.then_some((one.mode, one.times));
    // Windows 上開著的檔案不能改名。/ Windows can't rename an open file.
    beside(move || {
        file.flush()?;
        if let Some((mode, times)) = kept {
            as_there(&file, mode.map(|m| m & 0o777), times);
        }
        Ok(())
    })
    .await
    .map_err(|e| Trouble::here(&e, false))
}

/// 跟裝置上的一樣：權限與時間。改不成就算了，內容已經到了。/ As it is on the device: permissions and times. It is all right when they can't be set: the content is here.
fn as_there(open: &File, mode: Option<u32>, times: Option<Times>) {
    #[cfg(unix)]
    if let Some(mode) = mode {
        let _ = open.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = mode;
    if let Some(times) = times {
        let at = |secs: u32| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(u64::from(secs))).unwrap_or(std::time::UNIX_EPOCH);
        let _ = open.set_times(std::fs::FileTimes::new().set_accessed(at(times.read)).set_modified(at(times.changed)));
    }
}

/// 建立資料夾，上面的先。/ Make the folders, parents first.
pub fn folders(found: &Found<String>, tops: &[PathBuf]) -> Result<Made, Halt> {
    let mut made = Made::default();
    for entry in &found.folders {
        if above(&entry.rel).is_some_and(|up| made.refuses(entry.root, up)) {
            continue;
        }
        let path = target(tops, entry);
        #[allow(unused_mut)]
        let mut new = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut new, entry.mode.map_or(0o777, |m| m & 0o777 | 0o700));
        let why = match new.create(&path) {
            Ok(()) => {
                made.fresh.insert((entry.root, entry.rel.clone()));
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::StorageFull => return Err(Halt::FullHere),
            Err(_) if path.is_dir() => continue,
            Err(_) if std::fs::symlink_metadata(&path).is_ok() => file_in_the_way().to_string(),
            Err(e) => here_why(&e, false),
        };
        made.failed.push(Failed::new(&found.shown(entry.root, &entry.rel), why));
        made.refused.push((entry.root, entry.rel.clone()));
    }
    Ok(made)
}

/// 傳的時候為了寫得進去而放寬的，改回來源的權限；最裡面的先。`-p`：每一個資料夾的時間照來源；權限跟系統的 `sftp` 一樣，不因為 `-p` 而不同
/// （新的照來源再過 umask，本來就在的不動）。
/// Those opened up so that we could write into them get their source's permissions back; the innermost first. With `-p` every folder gets the
/// times of its source; its permissions, as with the system's `sftp`, are the same with and without it (a new one's are the source's less the umask, one that was there keeps its own).
pub fn finish(found: &Found<String>, tops: &[PathBuf], made: &Made, keep: bool) {
    for entry in found.folders.iter().rev() {
        let mode = entry.mode.filter(|m| m & 0o700 != 0o700 && made.fresh.contains(&(entry.root, entry.rel.clone()))).map(|m| m & 0o777);
        let times = entry.times.filter(|_| keep && !made.refuses(entry.root, &entry.rel));
        if mode.is_some() || times.is_some() {
            if let Ok(folder) = open_folder(&target(tops, entry)) {
                as_there(&folder, mode, times);
            }
        }
    }
}

/// 打開資料夾本身，好改它的時間。/ Open the folder itself, to change its times.
fn open_folder(path: &Path) -> std::io::Result<File> {
    let mut open = std::fs::OpenOptions::new();
    #[cfg(not(windows))]
    open.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
        open.access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    open.open(path)
}

/// 這一個在這台電腦上的位置。/ Where this one is on this computer.
pub fn target<P>(tops: &[PathBuf], entry: &Entry<P>) -> PathBuf {
    let mut path = tops.get(entry.root).cloned().unwrap_or_default();
    path.extend(entry.rel.split('/').filter(|part| !part.is_empty()));
    path
}
