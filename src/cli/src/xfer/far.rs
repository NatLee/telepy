//! 裝置那一側：SFTP 的一個個動作，錯誤換成人看得懂的原因。
//! The device's side: the single steps of SFTP, with their errors turned into reasons people understand.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use russh_sftp::client::error::Error;
use russh_sftp::client::RawSftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, Packet, StatusCode, Version};

use super::link::Flow;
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

pub struct Far {
    raw: RawSftpSession,
    /// 一次讀多少；給不了那麼多的話會變小。/ How much is read per request; it shrinks when the device gives less.
    read_size: AtomicU32,
    /// 一次寫多少。/ How much is written per request.
    pub write_size: usize,
    /// 改名可以直接取代舊檔。/ A rename may take an old file's place.
    pub replaces: bool,
    tells_room: bool,
    expands: bool,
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
            raw,
            flow,
        }
    }

    /// 停下來了：排著還沒送的檔案內容不送了。/ Stopping: file data still waiting is not sent.
    pub fn cut_data(&self) {
        self.flow.cut_data();
    }

    /// `None` = 那裡沒有東西。/ `None` = nothing is there.
    pub async fn stat(&self, path: &str) -> Result<Option<FileAttributes>, No> {
        there(self.flow.ask(self.raw.stat(path)).await.map(|a| a.attrs))
    }

    /// 連結本身，不跟過去。/ The link itself, not what it points at.
    pub async fn lstat(&self, path: &str) -> Result<Option<FileAttributes>, No> {
        there(self.flow.ask(self.raw.lstat(path)).await.map(|a| a.attrs))
    }

    /// 真正的位置，連結都解開。/ Where it really is, with every link followed.
    pub async fn real(&self, path: &str) -> Result<String, No> {
        first(self.flow.ask(self.raw.realpath(path)).await)
    }

    /// `~user/…`；裝置不支援就是 `None`。/ `~user/…`; `None` when the device can't.
    pub async fn expand(&self, path: &str) -> Result<Option<String>, No> {
        if !self.expands {
            return Ok(None);
        }
        first(self.flow.ask(self.raw.expand_path(path)).await).map(Some)
    }

    pub async fn open_to_read(&self, path: &str) -> Result<String, No> {
        self.open(path, OpenFlags::READ, None).await
    }

    /// 建立一個還不存在的檔案。/ Make a file that does not exist yet.
    pub async fn make(&self, path: &str, mode: Option<u32>) -> Result<String, No> {
        self.open(path, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE, mode).await
    }

    /// 直接寫進去：有就清空，沒有就建立。/ Write straight in: emptied when it is there, made when it is not.
    pub async fn write_over(&self, path: &str, mode: Option<u32>) -> Result<String, No> {
        self.open(path, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE, mode).await
    }

    /// 這個檔案准不准寫；打開看看，什麼都不改。/ Whether the file may be written: opened to see, nothing is changed.
    pub async fn may_write(&self, path: &str) -> Result<(), No> {
        let handle = self.open(path, OpenFlags::WRITE, None).await?;
        self.close(&handle).await
    }

    async fn open(&self, path: &str, flags: OpenFlags, mode: Option<u32>) -> Result<String, No> {
        self.flow.ask(self.raw.open(path, flags, with_mode(mode))).await.map(|h| h.handle).map_err(No::of)
    }

    pub async fn close(&self, handle: &str) -> Result<(), No> {
        done(self.flow.ask(self.raw.close(handle)).await)
    }

    pub async fn write(&self, handle: &str, at: u64, data: Vec<u8>) -> Result<(), No> {
        done(self.flow.ask(self.raw.write(handle, at, data)).await)
    }

    pub fn read_size(&self) -> u32 {
        self.read_size.load(Ordering::Relaxed)
    }

    /// 從 `at` 讀 `len` 個位元組；比較少 = 檔案到那裡就沒了。Windows 的 SFTP 伺服器說一次能讀 255 KB，其實只給 100 KB：少的那些
    /// 馬上補要，之後也照它給的大小要（OpenSSH 也這樣做）。
    /// Read `len` bytes from `at`; fewer = the file ends there. Windows' SFTP server says it reads 255 KB at a time and gives 100 KB: what is
    /// missing is asked for at once, and from then on no more than it gave (as OpenSSH does).
    pub async fn read(&self, handle: &str, at: u64, len: u32) -> Result<Vec<u8>, No> {
        let mut all = Vec::new();
        loop {
            let had = u32::try_from(all.len()).unwrap_or(u32::MAX);
            let Some(mut more) = self.read_once(handle, at.saturating_add(u64::from(had)), len.saturating_sub(had)).await? else { return Ok(all) };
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
    async fn read_once(&self, handle: &str, at: u64, len: u32) -> Result<Option<Vec<u8>>, No> {
        match self.flow.ask(self.raw.read(handle, at, len)).await {
            Ok(data) => Ok(Some(data.data).filter(|d| !d.is_empty())),
            Err(Error::Status(s)) if s.status_code == StatusCode::Eof => Ok(None),
            Err(e) => Err(No::of(e)),
        }
    }

    pub async fn fstat(&self, handle: &str) -> Result<FileAttributes, No> {
        self.flow.ask(self.raw.fstat(handle)).await.map(|a| a.attrs).map_err(No::of)
    }

    /// 開著的那個檔案的擁有者與群組。/ Owner and group of the open file.
    pub async fn give_to(&self, handle: &str, uid: Option<u32>, gid: Option<u32>) -> Result<(), No> {
        done(self.flow.ask(self.raw.fsetstat(handle, FileAttributes { uid, gid, ..FileAttributes::empty() })).await)
    }

    pub async fn set_open_mode(&self, handle: &str, mode: u32) -> Result<(), No> {
        done(self.flow.ask(self.raw.fsetstat(handle, with_mode(Some(mode)))).await)
    }

    pub async fn set_mode(&self, path: &str, mode: u32) -> Result<(), No> {
        done(self.flow.ask(self.raw.setstat(path, with_mode(Some(mode)))).await)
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

    pub async fn mkdir(&self, path: &str, mode: Option<u32>) -> Result<(), No> {
        done(self.flow.ask(self.raw.mkdir(path, with_mode(mode))).await)
    }

    /// 資料夾裡的東西（沒有 `.` 與 `..`）。/ What is in the folder (without `.` and `..`).
    pub async fn list(&self, path: &str) -> Result<Vec<(String, FileAttributes)>, No> {
        let handle = self.flow.ask(self.raw.opendir(path)).await.map_err(No::of)?.handle;
        let mut out = Vec::new();
        let read = loop {
            match self.flow.ask(self.raw.readdir(&handle)).await {
                Ok(names) => out.extend(names.files.into_iter().filter(|f| !matches!(f.filename.as_str(), "." | "..")).map(|f| (f.filename, f.attrs))),
                Err(Error::Status(s)) if s.status_code == StatusCode::Eof => break Ok(()),
                Err(e) => break Err(No::of(e)),
            }
        };
        let _ = self.flow.ask(self.raw.close(handle)).await;
        read.map(|()| out)
    }

    /// 那個資料夾所在的磁碟真的滿了嗎：剩下的放不下還要寫的 `needs`（SFTP 寫不進去時只說「Failure」）。
    /// Whether the disk that folder is on really is full: what is free can't take the `needs` still to be written (SFTP only says "Failure" when a write does not fit).
    pub async fn full(&self, folder: &str, needs: u64) -> bool {
        if !self.tells_room {
            return false;
        }
        self.flow.ask(self.raw.statvfs(if folder.is_empty() { "." } else { folder })).await.is_ok_and(|v| v.blocks_avail.saturating_mul(v.fragment_size.max(1)) < needs.max(1) || (v.inodes > 0 && v.inodes_avail == 0))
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
