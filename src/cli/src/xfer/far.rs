//! 裝置那一側：SFTP 的一個個動作，錯誤換成人看得懂的原因。
//! The device's side: the single steps of SFTP, with their errors turned into reasons people understand.

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use futures_util::FutureExt;
use russh_sftp::client::error::Error;
use russh_sftp::client::RawSftpSession;
use russh_sftp::extensions::Statvfs;
use russh_sftp::protocol::{File, FileAttributes, Handle, OpenFlags, Packet, StatusCode, Version};

use super::link::Flow;
use super::paths;
use crate::clean;

/// 一次讀寫多少。裝置說得出上限就照它（OpenSSH 是 255 KB），但不超過這個；沒說就用每個伺服器都收的 32 KB。
/// How much per request: the server's own limit when it names one (OpenSSH: 255 KB) but never more than this; without one, the 32 KB every server takes.
const CHUNK_MAX: u64 = 255 * 1024;
const CHUNK_PLAIN: u64 = 32 * 1024;
const READ_MIN: u32 = 32 * 1024;

/// 裝置為什麼不肯。/ Why the device would not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum No {
    Gone,
    Denied,
    /// 連線斷了：後面的也都不會成。/ The connection is gone: nothing after it works either.
    Lost,
    /// 裝置自己的說法；空的 = 只說了「Failure」。/ In the device's own words; empty = it only said "Failure".
    Said(String),
}

impl No {
    fn of(e: Error) -> No {
        match e {
            Error::Status(s) => match s.status_code {
                StatusCode::NoSuchFile => No::Gone,
                StatusCode::PermissionDenied => No::Denied,
                StatusCode::NoConnection | StatusCode::ConnectionLost => No::Lost,
                code => {
                    let said = clean::line(s.error_message.trim()).into_owned();
                    let nothing = said.is_empty() || said.eq_ignore_ascii_case("failure") || said.eq_ignore_ascii_case("ok");
                    No::Said(match (code, nothing) {
                        (StatusCode::OpUnsupported, true) => "unsupported".into(),
                        (_, true) => String::new(),
                        (_, false) => said,
                    })
                }
            },
            Error::IO(_) | Error::Timeout | Error::UnexpectedBehavior(_) => No::Lost,
            e @ (Error::Limited(_) | Error::UnexpectedPacket) => No::Said(e.to_string()),
        }
    }
}

/// 是什麼東西。/ What it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    Link,
    Other,
}

/// `None` = 裝置沒說。/ `None` = the device did not say.
pub fn kind(attrs: &FileAttributes) -> Option<Kind> {
    Some(match attrs.permissions? & 0o170_000 {
        0o100_000 => Kind::File,
        0o040_000 => Kind::Folder,
        0o120_000 => Kind::Link,
        _ => Kind::Other,
    })
}

/// 只帶權限。/ Permissions only.
fn with_mode(mode: Option<u32>) -> FileAttributes {
    FileAttributes { permissions: mode, ..FileAttributes::empty() }
}

/// 裝置上打開著的一個檔案或資料夾。不管怎麼放掉的（傳到一半被停掉也是），都會請裝置關掉它，剛好一次：關掉的號碼裝置會再拿來用，
/// 關第二次、或再往裡面寫，碰到的就是別的檔案。
/// A file or folder open on the device. However it is let go (a copy stopped halfway as well) the device is asked to close it,
/// exactly once: a number that was closed is used again, so closing it twice, or writing to it, would hit another file.
pub struct Open {
    raw: Arc<RawSftpSession>,
    number: String,
    shut: AtomicBool,
}

impl Open {
    /// 關了就沒有號碼可用。/ Once closed there is no number to use.
    fn number(&self) -> Result<&str, No> {
        if self.shut.load(Ordering::SeqCst) { Err(No::Gone) } else { Ok(&self.number) }
    }

    /// 輪到我們去關嗎：只有第一次是。/ Whether closing it is up to us: only the first time.
    fn shutting(&self) -> bool {
        !self.shut.swap(true, Ordering::SeqCst)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if self.shutting() {
            // 問一次就排進去了，回答不等。/ Polled once it is on its way; the answer is not waited for.
            let _ = self.raw.close(self.number.as_str()).now_or_never();
        }
    }
}

pub struct Far {
    raw: Arc<RawSftpSession>,
    /// 一次讀多少；給不了那麼多的話會變小。/ How much is read per request; it shrinks when the device gives less.
    read_size: AtomicU32,
    /// 一次寫多少。/ How much is written per request.
    pub write_size: usize,
    /// 改名可以直接取代舊檔。/ A rename may take an old file's place.
    pub replaces: bool,
    pub tells_room: bool,
    expands: bool,
    /// 做得出第二個名稱（硬連結）。/ Can give a file a second name (a hard link).
    pub links: bool,
    flow: Arc<Flow>,
}

impl Far {
    pub async fn new(raw: RawSftpSession, version: &Version, flow: Arc<Flow>) -> Far {
        let has = |name: &str| version.extensions.contains_key(name);
        let limits = if has("limits@openssh.com") { flow.ask(raw.limits()).await.ok() } else { None };
        let size = |limit: Option<u64>| limit.filter(|l| *l > 0).map_or(CHUNK_PLAIN, |l| l.min(CHUNK_MAX));
        Far {
            read_size: AtomicU32::new(u32::try_from(size(limits.as_ref().map(|l| l.max_read_len))).unwrap_or(READ_MIN)),
            write_size: usize::try_from(size(limits.as_ref().map(|l| l.max_write_len))).unwrap_or(32 * 1024),
            replaces: has("posix-rename@openssh.com"),
            tells_room: has("statvfs@openssh.com"),
            expands: has("expand-path@openssh.com"),
            links: has("hardlink@openssh.com"),
            raw: Arc::new(raw),
            flow,
        }
    }

    /// 停下來了：排著還沒送的檔案內容不送了。/ Stopping: file data still waiting is not sent.
    pub fn cut_data(&self) {
        self.flow.cut_data();
    }

    /// 停掉的那一輪放掉之後：等排在前面的都走完，檔案內容才又照送。/ Once the stopped round is let go: file data is sent again when everything queued before has gone.
    pub async fn mend(&self) {
        // 裝置照順序回答：這個有了回答，前面的就都送出去（或丟掉）了。/ The device answers in order: with this answered, all before it was sent, or dropped.
        let _ = self.flow.ask(self.raw.realpath(".")).await;
        self.flow.send_data();
    }

    /// `None` = 那裡沒有東西。/ `None` = nothing is there.
    pub async fn stat(&self, path: &str) -> Result<Option<FileAttributes>, No> {
        there(self.flow.ask(self.raw.stat(path)).await.map(|a| a.attrs))
    }

    /// 連結本身，不跟過去。/ The link itself, not what it points at.
    pub async fn lstat(&self, path: &str) -> Result<Option<FileAttributes>, No> {
        there(self.flow.ask(self.raw.lstat(path)).await.map(|a| a.attrs))
    }

    /// 真正的位置，連結都解開。Windows 的 SFTP 會把打的 `/` 結尾也還回來：拿掉。/ Where it really is, with every link followed. Windows' SFTP server gives a typed `/` at the end back as well: it is taken off.
    pub async fn real(&self, path: &str) -> Result<String, No> {
        first(self.flow.ask(self.raw.realpath(path)).await).map(|real| paths::bare(&real).to_string())
    }

    /// `~user/…`；裝置不支援就是 `None`。/ `~user/…`; `None` when the device can't.
    pub async fn expand(&self, path: &str) -> Result<Option<String>, No> {
        if !self.expands {
            return Ok(None);
        }
        first(self.flow.ask(self.raw.expand_path(path)).await).map(Some)
    }

    pub async fn open_to_read(&self, path: &str) -> Result<Open, No> {
        self.open(path, OpenFlags::READ, None).await
    }

    /// 建立一個還不存在的檔案。/ Make a file that does not exist yet.
    pub async fn make(&self, path: &str, mode: Option<u32>) -> Result<Open, No> {
        self.open(path, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE, mode).await
    }

    /// 直接寫進去：有就清空，沒有就建立。/ Write straight in: emptied when it is there, made when it is not.
    pub async fn write_over(&self, path: &str, mode: Option<u32>) -> Result<Open, No> {
        self.open(path, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE, mode).await
    }

    /// 這個檔案准不准寫；打開看看，什麼都不改。/ Whether the file may be written: opened to see, nothing is changed.
    pub async fn may_write(&self, path: &str) -> Result<(), No> {
        let open = self.open(path, OpenFlags::WRITE, None).await?;
        self.close(&open).await
    }

    async fn open(&self, path: &str, flags: OpenFlags, mode: Option<u32>) -> Result<Open, No> {
        let (raw, path) = (self.raw.clone(), path.to_string());
        self.opening(async move { raw.open(path, flags, with_mode(mode)).await }).await
    }

    /// 在自己的 task 裡等回答：問的人不等了（那一輪停掉了），打開的還是有人收下、馬上又關掉。
    /// The answer is awaited in a task of its own: when whoever asked has stopped waiting (its round was stopped), what was opened is still taken, and closed again.
    async fn opening(&self, asks: impl Future<Output = Result<Handle, Error>> + Send + 'static) -> Result<Open, No> {
        let (raw, flow) = (self.raw.clone(), self.flow.clone());
        let opened = tokio::spawn(async move { flow.ask(asks).await.map_err(No::of).map(|h| Open { raw, number: h.handle, shut: AtomicBool::new(false) }) });
        opened.await.unwrap_or(Err(No::Lost))
    }

    pub async fn close(&self, open: &Open) -> Result<(), No> {
        if open.shutting() { done(self.flow.ask(self.raw.close(open.number.as_str())).await) } else { Ok(()) }
    }

    pub async fn write(&self, open: &Open, at: u64, data: Vec<u8>) -> Result<(), No> {
        done(self.flow.ask(self.raw.write(open.number()?, at, data)).await)
    }

    pub fn read_size(&self) -> u32 {
        self.read_size.load(Ordering::Relaxed)
    }

    /// 從 `at` 讀 `len` 個位元組；比較少 = 檔案到那裡就沒了。Windows 的 SFTP 伺服器說一次能讀 255 KB，其實只給 100 KB：少的那些
    /// 馬上補要，之後也照它給的大小要（OpenSSH 也這樣做）。
    /// Read `len` bytes from `at`; fewer = the file ends there. Windows' SFTP server says it reads 255 KB at a time and gives 100 KB: what is
    /// missing is asked for at once, and from then on no more than it gave (as OpenSSH does).
    pub async fn read(&self, open: &Open, at: u64, len: u32) -> Result<Vec<u8>, No> {
        let mut all = Vec::new();
        loop {
            let had = u32::try_from(all.len()).unwrap_or(u32::MAX);
            let Some(mut more) = self.read_once(open, at.saturating_add(u64::from(had)), len.saturating_sub(had)).await? else { return Ok(all) };
            if all.is_empty() {
                all = more;
            } else {
                // 前一次給得少，後面卻還有：那就是它一次給得出的。/ It gave less although there was more: that is what it gives at a time.
                self.read_size.fetch_min(had.max(READ_MIN), Ordering::Relaxed);
                all.append(&mut more);
            }
            if all.len() as u64 >= u64::from(len) {
                return Ok(all);
            }
        }
    }

    /// `None` = 到底了。/ `None` = the end.
    async fn read_once(&self, open: &Open, at: u64, len: u32) -> Result<Option<Vec<u8>>, No> {
        match self.flow.ask(self.raw.read(open.number()?, at, len)).await {
            Ok(data) => Ok(Some(data.data).filter(|d| !d.is_empty())),
            Err(Error::Status(s)) if s.status_code == StatusCode::Eof => Ok(None),
            Err(e) => Err(No::of(e)),
        }
    }

    pub async fn fstat(&self, open: &Open) -> Result<FileAttributes, No> {
        self.flow.ask(self.raw.fstat(open.number()?)).await.map(|a| a.attrs).map_err(No::of)
    }

    /// 開著的那個檔案的擁有者與群組。/ Owner and group of the open file.
    pub async fn give_to(&self, open: &Open, uid: Option<u32>, gid: Option<u32>) -> Result<(), No> {
        self.set_open(open, FileAttributes { uid, gid, ..FileAttributes::empty() }).await
    }

    pub async fn set_open_mode(&self, open: &Open, mode: u32) -> Result<(), No> {
        self.set_open(open, with_mode(Some(mode))).await
    }

    /// 開著的那個檔案：有寫的都改（權限、時間…）。/ The open file: whatever is given is changed (permissions, times…).
    pub async fn set_open(&self, open: &Open, attrs: FileAttributes) -> Result<(), No> {
        done(self.flow.ask(self.raw.fsetstat(open.number()?, attrs)).await)
    }

    pub async fn set_mode(&self, path: &str, mode: u32) -> Result<(), No> {
        self.set(path, with_mode(Some(mode))).await
    }

    pub async fn set(&self, path: &str, attrs: FileAttributes) -> Result<(), No> {
        done(self.flow.ask(self.raw.setstat(path, attrs)).await)
    }

    /// 改名；`over` = 那裡有舊檔，取代它（[`Far::replaces`] 才做得到）。/ Rename; `over` = an old file is there and is replaced (needs [`Far::replaces`]).
    pub async fn rename(&self, from: &str, to: &str, over: bool) -> Result<(), No> {
        if !over {
            return done(self.flow.ask(self.raw.rename(from, to)).await);
        }
        let mut names = Vec::new();
        for name in [from, to] {
            names.extend_from_slice(&u32::try_from(name.len()).unwrap_or(u32::MAX).to_be_bytes());
            names.extend_from_slice(name.as_bytes());
        }
        match self.flow.ask(self.raw.extended("posix-rename@openssh.com", names)).await {
            Ok(Packet::Status(s)) if s.status_code == StatusCode::Ok => Ok(()),
            Ok(Packet::Status(s)) => Err(No::of(Error::Status(s))),
            Ok(_) => Err(No::of(Error::UnexpectedPacket)),
            Err(e) => Err(No::of(e)),
        }
    }

    /// 已經不在也算刪掉了。/ Already gone counts as removed.
    pub async fn remove(&self, path: &str) -> Result<(), No> {
        match done(self.flow.ask(self.raw.remove(path)).await) {
            Err(No::Gone) => Ok(()),
            other => other,
        }
    }

    /// 不要了的暫存檔：關掉、刪掉。兩個請求一起送，不等第一個的回答：裝置卡住、我們先走一步的時候，它回神之後照樣會做完。
    /// 裝置照順序做；真的沒照順序的，Windows 上開著的刪不掉，等關好了再刪一次。
    /// A temporary file that is not wanted any more: closed and removed. Both requests go out at once, without waiting for the first answer: when the device is stuck and we go on without it, it still does both once it is itself again.
    /// Devices go in order; for one that did not, an open file can't be removed on Windows, and it is removed once more now that it is closed.
    pub async fn discard(&self, open: Option<&Open>, part: &str) -> Result<(), No> {
        let closed = async {
            match open {
                Some(open) => self.close(open).await,
                None => Ok(()),
            }
        };
        match futures_util::future::join(closed, self.remove(part)).await.1 {
            Err(No::Denied | No::Said(_)) if open.is_some() => self.remove(part).await,
            removed => removed,
        }
    }

    pub async fn mkdir(&self, path: &str, mode: Option<u32>) -> Result<(), No> {
        done(self.flow.ask(self.raw.mkdir(path, with_mode(mode))).await)
    }

    pub async fn rmdir(&self, path: &str) -> Result<(), No> {
        done(self.flow.ask(self.raw.rmdir(path)).await)
    }

    /// `link` 指到 `to`。OpenSSH 的這個請求兩個路徑跟規格相反（先是指到哪裡），大家都跟著它。
    /// `link` points at `to`. OpenSSH has this request's two paths the other way round from the specification (where it points comes first), and everybody follows it.
    pub async fn symlink(&self, link: &str, to: &str) -> Result<(), No> {
        done(self.flow.ask(self.raw.symlink(to, link)).await)
    }

    /// 同一個檔案的第二個名稱（要 [`Far::links`]）。/ A second name for the same file (needs [`Far::links`]).
    pub async fn hardlink(&self, old: &str, new: &str) -> Result<(), No> {
        done(self.flow.ask(self.raw.hardlink(old, new)).await)
    }

    /// 資料夾裡的東西（沒有 `.` 與 `..`）。/ What is in the folder (without `.` and `..`).
    pub async fn list(&self, path: &str) -> Result<Vec<(String, FileAttributes)>, No> {
        Ok(self.listed(path).await?.into_iter().filter(|f| !matches!(f.filename.as_str(), "." | "..")).map(|f| (f.filename, f.attrs)).collect())
    }

    /// 裝置列出來的每一筆，照原樣（有 `.` 與 `..`，也有它自己寫的那一行）。/ Every entry as the device lists it (`.` and `..` too, and the line it writes for each).
    pub async fn listed(&self, path: &str) -> Result<Vec<File>, No> {
        let (raw, of) = (self.raw.clone(), path.to_string());
        let folder = self.opening(async move { raw.opendir(of).await }).await?;
        let mut out = Vec::new();
        loop {
            match self.flow.ask(self.raw.readdir(folder.number()?)).await {
                Ok(names) => out.extend(names.files),
                Err(Error::Status(s)) if s.status_code == StatusCode::Eof => return Ok(out),
                Err(e) => return Err(No::of(e)),
            }
        }
    }

    /// 那裡的磁碟（要 [`Far::tells_room`]）。/ The disk there (needs [`Far::tells_room`]).
    pub async fn room(&self, path: &str) -> Result<Statvfs, No> {
        self.flow.ask(self.raw.statvfs(path)).await.map_err(No::of)
    }

    /// 那個資料夾所在的磁碟真的滿了嗎：剩下的放不下還要寫的 `needs`（SFTP 寫不進去時只說「Failure」）。
    /// Whether the disk that folder is on really is full: what is free can't take the `needs` still to be written (SFTP only says "Failure" when a write does not fit).
    pub async fn full(&self, folder: &str, needs: u64) -> bool {
        if !self.tells_room {
            return false;
        }
        self.room(if folder.is_empty() { "." } else { folder }).await.is_ok_and(|v| v.blocks_avail.saturating_mul(v.fragment_size.max(1)) < needs.max(1) || (v.inodes > 0 && v.inodes_avail == 0))
    }

    /// 傳完了：關掉 SFTP，ssh 就會自己結束。/ Done: with SFTP closed, ssh ends by itself.
    pub fn close_session(&self) {
        let _ = self.raw.close_session();
    }
}

fn done<T>(answer: Result<T, Error>) -> Result<(), No> {
    answer.map(drop).map_err(No::of)
}

fn first(answer: Result<russh_sftp::protocol::Name, Error>) -> Result<String, No> {
    answer.map_err(No::of)?.files.into_iter().next().map(|f| f.filename).ok_or(No::Gone)
}

fn there(answer: Result<FileAttributes, Error>) -> Result<Option<FileAttributes>, No> {
    match answer.map_err(No::of) {
        Ok(attrs) => Ok(Some(attrs)),
        Err(No::Gone) => Ok(None),
        Err(e) => Err(e),
    }
}
