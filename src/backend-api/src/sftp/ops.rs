//! 檔案管理的檔案操作（建資料夾、改名 / 搬移、刪除、權限、新檔案、複製、stat、文字檔讀寫），全部走連線池共用的
//! 那條 sftp channel（`ssh::pool`）。純函式（名稱 / 路徑 / 權限 / 二進位判斷）有單元測試；I/O 在下面的 async 函式。
//! File operations for the file manager (mkdir, rename / move, delete, chmod, touch, copy, stat, text read / save),
//! all over the pool's shared SFTP channel. Pure helpers are unit-tested; the async functions do the I/O.
//!
//! - **不跟著 symlink 走**：計數、刪除、遞迴權限、串流複製都用 lstat / readdir 的屬性，symlink 當一個項目處理
//!   （刪掉的是連結本身，不是它指到的東西）。/ Never follow symlinks while walking a tree.
//! - **存檔不會留下半個檔案**：寫到同一個資料夾的暫存檔，再用 `posix-rename@openssh.com` 原子取代（見 `api::sftp`）；
//!   裝置的 sftp-server 不支援時改成「原檔改名備份 → 暫存檔改名 → 刪備份」，失敗就把備份改回去。
//!   Saves write a temp file next to the target and replace it atomically (see `api::sftp`).
//! - **複製**：SFTP 沒有伺服器端複製。有 shell 的裝置（unix）在裝置上跑 `cp -R`（一條 exec channel，資料不經過
//!   Telepy）；沒有 shell、`cp` 不存在、或 Windows，就經過後端串流（讀 → 寫，總量上限 [`STREAM_COPY_LIMIT`]）。
//!   Copy: SFTP has no server-side copy. Unix devices with a shell run `cp -R` on the device (data never leaves
//!   it); otherwise the backend streams read → write, capped at [`STREAM_COPY_LIMIT`].

use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 編輯器 / 文字預覽最大的檔案。/ Largest file the editor or the text preview opens.
pub const TEXT_LIMIT: u64 = 1024 * 1024;
/// 二進位判斷看開頭多少位元組（有 NUL 就是二進位）。/ Bytes inspected for a NUL (binary detection).
pub const SNIFF: usize = 8 * 1024;
/// 經過後端串流複製的總量上限。/ Total bytes a streamed (through-the-backend) copy may move.
pub const STREAM_COPY_LIMIT: u64 = 256 * 1024 * 1024;
/// 刪除前計數最多走多少個項目（超過就回 truncated，確認視窗寫「超過 N 個」）。
/// How many entries the pre-delete count walks before it gives up (the dialog then says "more than N").
pub const COUNT_LIMIT: u64 = 100_000;

/// 一個檔名可以用嗎：非空、不是 `.` / `..`、沒有 `/`、`\`、NUL、≤ 255 bytes。
/// Whether a single path component is acceptable.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.len() <= 255 && !name.contains(['/', '\\', '\0'])
}

/// `dir` + `name`（`/` 根目錄不重複斜線）。/ Join a directory and a name.
pub fn join(dir: &str, name: &str) -> String {
    let d = dir.trim_end_matches('/');
    format!("{d}/{name}")
}

/// 上一層（`/a/b` → `/a`、`/a` → `/`、`/C:/x` → `/C:`）。/ The parent directory.
pub fn parent(path: &str) -> String {
    let p = path.trim_end_matches('/');
    match p.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => p.get(..i).unwrap_or_default().to_string(),
    }
}

/// 一段名字在 Windows 上的身分：結尾的點與空白拿掉（Win32 會拿掉），每個字轉成大寫——只用一對一的對照，跟 NTFS 的大寫表
/// 一樣（`ß` 還是 `ß`，不會變成 `SS`）。/ A name's identity on Windows: trailing dots and spaces dropped (Win32 drops
/// them), every character upper-cased one to one, like NTFS's upper-case table (`ß` stays `ß`, never `SS`).
pub fn windows_name_key(name: &str) -> String {
    name.trim_end_matches(['.', ' ']).chars().map(ntfs_upper).collect()
}

/// NTFS 的大寫（`$UpCase`，一個字對一個字）：Unicode 的單字大寫；大寫會變成兩個字的字（`ß` → `SS`）保持原樣——
/// 除了帶下標 iota 的希臘字母，NTFS 把它們對到同一個字的標題大寫（`ᾀ` → `ᾈ`，Unicode 的簡單大寫對應）。
/// NTFS upper case (`$UpCase`, one character for one): Unicode's single-character upper case; one whose upper case is
/// two characters (`ß` → `SS`) stays as it is — except Greek letters with ypogegrammeni, which NTFS maps to the
/// title-case form of the same letter (`ᾀ` → `ᾈ`, Unicode's simple upper-case mapping).
fn ntfs_upper(c: char) -> char {
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u,
        _ => {
            let n = u32::from(c);
            let step = match n {
                0x1F80..=0x1F87 | 0x1F90..=0x1F97 | 0x1FA0..=0x1FA7 => 8,
                0x1FB3 | 0x1FC3 | 0x1FF3 => 9,
                _ => 0,
            };
            n.checked_add(step).and_then(char::from_u32).unwrap_or(c)
        }
    }
}

/// 一個路徑「是哪一個東西」，比較兩個路徑都用它。家目錄是 Windows 的（`/C:/…`）就照 Windows 的規則：`\` 也是分隔，
/// 沒寫磁碟機的路徑在家目錄那顆磁碟上，`.` / `..` 解開但退不出磁碟機，每段用 [`windows_name_key`]。其他照字比，只解開
/// `.` / `..`。純函式。/ Which entry a path names, the one form any two paths are compared in. With a Windows home
/// (`/C:/…`) Windows' rules hold: `\` separates too, a path without a drive is on the home's drive, `.` / `..` are
/// resolved but never climb out of the drive, and each part goes through [`windows_name_key`]. Elsewhere the letters
/// count and only `.` / `..` are resolved. Pure.
pub fn path_key(p: &str, home: &str) -> String {
    let windows = super::is_windows_home(home);
    let p = if windows { p.replace('\\', "/") } else { p.to_string() };
    let home = home.replace('\\', "/");
    let drive = |s: &str| s.len() == 2 && s.ends_with(':') && s.starts_with(|c: char| c.is_ascii_alphabetic());
    let mut parts: Vec<String> = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                if !(windows && parts.len() == 1) {
                    parts.pop();
                }
            }
            c if windows => {
                let key = windows_name_key(c);
                if key.is_empty() {
                    continue;
                }
                if parts.is_empty() && !drive(&key) {
                    // 沒寫磁碟機：家目錄那一顆。/ No drive given: the home's.
                    let home_drive = home.trim_start_matches('/').split('/').next().unwrap_or("C:");
                    parts.push(windows_name_key(home_drive));
                }
                parts.push(key);
            }
            c => parts.push(c.to_string()),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `to` 在 `from` 底下（或就是它）：資料夾不能搬 / 複製進自己。比的是 [`path_key`]（Windows 上 `Foo` 複製進
/// `./foo/sub` 也是進自己）。/ Whether `to` is `from` or inside it, compared by [`path_key`] (on Windows `Foo` into
/// `./foo/sub` is into itself too).
pub fn is_within(to: &str, from: &str, home: &str) -> bool {
    let (from, to) = (path_key(from, home), path_key(to, home));
    to == from || from == "/" || to.starts_with(&format!("{from}/"))
}

/// 兩個寫法是不是同一個檔案（帳本裡的未完成上傳用）：Windows 的家目錄照 [`path_key`]；其他照字比——Unix 上
/// `link/../a` 跟著連結走，跟 `a` 不一定是同一個，`..` 不能只在字面上解開。
/// Whether two spellings are the same entry (for the ledger of unfinished uploads): with a Windows home by [`path_key`];
/// elsewhere letter for letter — on Unix `link/../a` follows the link and need not be `a`, so `..` can't be resolved by
/// the letters alone.
pub fn same_entry(a: &str, b: &str, home: &str) -> bool {
    if super::is_windows_home(home) {
        path_key(a, home) == path_key(b, home)
    } else {
        a == b
    }
}

/// 這個檔案在不在這個資料夾裡（同樣的規則）。Windows 上比的是完整路徑的上一層，所以沒寫磁碟機的 `/Foo.iso`
/// 在家目錄那顆磁碟的根（`/C:`）裡。/ Whether this file is in this folder (the same rule). On Windows the full
/// path's parent is compared, so `/Foo.iso` without a drive is in the root of the home's drive (`/C:`).
pub fn in_folder(file: &str, dir: &str, home: &str) -> bool {
    if super::is_windows_home(home) {
        let key = path_key(file, home);
        let up = key.rsplit_once('/').map(|(up, _)| if up.is_empty() { "/" } else { up }).unwrap_or("/");
        up == path_key(dir, home)
    } else {
        parent(file).trim_end_matches('/') == dir.trim_end_matches('/')
    }
}

/// 同一個東西、只是名字的寫法不同（Windows 上的 `Foo` → `foo`）：改的是寫法，不是搬進自己。
/// The same entry, only its name written differently (`Foo` → `foo` on Windows): a change of spelling, not a move into
/// itself.
pub fn only_case_differs(a: &str, b: &str, home: &str) -> bool {
    let (a, b) = (a.replace('\\', "/"), b.replace('\\', "/"));
    let (a, b) = (a.trim_end_matches('/'), b.trim_end_matches('/'));
    let name = |p: &str| p.rsplit('/').next().unwrap_or("").to_string();
    let named = |p: &str| !matches!(name(p).as_str(), "" | "." | "..") && !windows_name_key(&name(p)).is_empty();
    // 整個路徑是同一個東西（`/Foo` 跟 `/C:/foo`：沒寫磁碟機 = 家目錄那一顆），只有最後一段寫法不同。
    // The whole path names the same entry (`/Foo` and `/C:/foo`: no drive = the home's), only the last part is spelt
    // differently.
    super::is_windows_home(home) && named(a) && named(b) && name(a) != name(b) && path_key(a, home) == path_key(b, home)
}

/// 八進位權限字串 → 數值（`644` / `0755` / `4755`；≤ 0o7777）。/ Parse an octal mode.
pub fn parse_mode(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() || s.len() > 5 || !s.chars().all(|c| ('0'..='7').contains(&c)) {
        return None;
    }
    let v = u32::from_str_radix(s, 8).ok()?;
    (v <= 0o7777).then_some(v)
}

/// `0644` 形式（四位、含特殊位元）。/ The mode as four octal digits.
pub fn mode_octal(mode: u32) -> String {
    format!("{:04o}", mode & 0o7777)
}

/// 開頭 [`SNIFF`] bytes 裡有 NUL 就當二進位。/ Binary = a NUL within the first [`SNIFF`] bytes.
pub fn is_binary(data: &[u8]) -> bool {
    data.iter().take(SNIFF).any(|b| *b == 0)
}

/// 存檔用的暫存檔名，在目標旁邊（同一個檔案系統，rename 才是原子的）。/ Temp file next to the target.
pub fn temp_path(path: &str, nonce: &str) -> String {
    let name = super::basename(path);
    join(&parent(path), &format!(".{name}.telepy-{nonce}.tmp"))
}

/// 原地取代失敗時的備份檔名。/ Backup name used by the non-atomic fallback.
pub fn backup_path(path: &str, nonce: &str) -> String {
    let name = super::basename(path);
    join(&parent(path), &format!(".{name}.telepy-{nonce}.bak"))
}

/// [`put_in_place`] 沒做成。/ [`put_in_place`] did not go through.
#[derive(Debug)]
pub enum NotPlaced {
    /// 跟原本一樣。/ Nothing changed.
    Unchanged(SftpError),
    /// 原本的東西沒能確定放回去：不在原位就在暫時的名字上。/ It is not certain the original is back: when it is not in its place
    /// it is under its temporary name.
    Stranded(SftpError),
}

/// SFTP 不能蓋掉已經有的名字，所以先把 `original` 移到 `aside`，再把 `from` 改名成 `to`；第二步不成就把 `original` 放回去。連線
/// 中途斷了不知道第一步做了沒：也試著放回去，暫時的名字上沒有東西 = 沒做。/ SFTP cannot rename onto a name in use, so `original`
/// moves `aside` first and then `from` becomes `to`; when that fails `original` is put back. When the connection broke it
/// is not known whether the first step happened: putting back is tried too, and nothing under the temporary name means
/// it did not.
pub async fn put_in_place<Fut>(rename: impl Fn(String, String) -> Fut, original: &str, aside: &str, from: &str, to: &str) -> Result<(), NotPlaced>
where
    Fut: std::future::Future<Output = Result<(), SftpError>>,
{
    let e = match rename(original.into(), aside.into()).await {
        Ok(()) => match rename(from.into(), to.into()).await {
            Ok(()) => return Ok(()),
            Err(e) => e,
        },
        Err(e @ SftpError::Status(_)) => return Err(NotPlaced::Unchanged(e)),
        Err(e) => e,
    };
    match rename(aside.into(), original.into()).await {
        Ok(()) => Err(NotPlaced::Unchanged(e)),
        Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Err(NotPlaced::Unchanged(e)),
        Err(_) => Err(NotPlaced::Stranded(e)),
    }
}

/// 錯誤分類 → (HTTP 狀態, code)。訊息照 sftp-server 給的。/ Classify an SFTP error into a status + code.
pub fn classify(e: &SftpError) -> (u16, &'static str) {
    match e {
        SftpError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => (404, "not_found"),
            StatusCode::PermissionDenied => (403, "permission_denied"),
            StatusCode::OpUnsupported => (400, "unsupported"),
            _ => (400, "failed"),
        },
        SftpError::Timeout => (504, "timeout"),
        _ => (502, "device"),
    }
}

/// 一棵樹的大小（刪除前的確認、串流複製前的上限檢查）。/ Size of a tree.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub bytes: u64,
    /// 超過 [`COUNT_LIMIT`]，沒數完。/ Stopped at [`COUNT_LIMIT`].
    pub truncated: bool,
}

impl Tally {
    pub fn entries(&self) -> u64 {
        self.files.saturating_add(self.dirs).saturating_add(self.links)
    }
}

fn attrs_kind(a: &FileAttributes) -> Kind {
    if a.is_symlink() {
        Kind::Link
    } else if a.is_dir() {
        Kind::Dir
    } else {
        Kind::File
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    Link,
}

/// 子項目（readdir 的屬性 = lstat，不跟 symlink）。/ Children with lstat attributes.
async fn children(sftp: &SftpSession, dir: &str) -> Result<Vec<(String, Kind, u64)>, SftpError> {
    let mut out = Vec::new();
    for e in sftp.read_dir(dir).await? {
        let name = e.file_name();
        if name == "." || name == ".." {
            continue;
        }
        let m = e.metadata();
        out.push((join(dir, &name), attrs_kind(&m), m.size.unwrap_or(0)));
    }
    Ok(out)
}

/// 數一棵樹（含根）；每一個都告訴 `far` 數到幾個了。/ Count a tree, the root included; `far` hears at each one how many there are so far.
pub async fn count_tree(sftp: &SftpSession, path: &str, far: impl Fn(u64) + Send + Sync) -> Result<Tally, SftpError> {
    let root = sftp.symlink_metadata(path).await?;
    let mut t = Tally::default();
    let mut stack = Vec::new();
    match attrs_kind(&root) {
        Kind::File => (t.files, t.bytes) = (1, root.size.unwrap_or(0)),
        Kind::Link => t.links = 1,
        Kind::Dir => {
            t.dirs = 1;
            stack.push(path.to_string());
        }
    }
    far(t.entries());
    while let Some(dir) = stack.pop() {
        for (child, kind, size) in children(sftp, &dir).await? {
            match kind {
                Kind::File => {
                    t.files = t.files.saturating_add(1);
                    t.bytes = t.bytes.saturating_add(size);
                }
                Kind::Link => t.links = t.links.saturating_add(1),
                Kind::Dir => {
                    t.dirs = t.dirs.saturating_add(1);
                    stack.push(child);
                }
            }
            if t.entries() >= COUNT_LIMIT {
                t.truncated = true;
                return Ok(t);
            }
            far(t.entries());
        }
    }
    Ok(t)
}

/// 刪掉一個檔案、連結或整個資料夾（先刪裡面再刪自己）。回傳刪了幾個項目；中途失敗時連同已刪的數量一起回。每刪一個都告訴 `far` 刪到幾個了。
/// Delete a file, a link or a whole folder (children first). Returns how many entries went; on an error, the count
/// so far comes back with it. `far` hears at each one how many went so far.
pub async fn remove_tree(sftp: &SftpSession, path: &str, far: impl Fn(u64) + Send + Sync) -> Result<u64, (SftpError, u64)> {
    let root = sftp.symlink_metadata(path).await.map_err(|e| (e, 0))?;
    if attrs_kind(&root) != Kind::Dir {
        sftp.remove_file(path).await.map_err(|e| (e, 0))?;
        far(1);
        return Ok(1);
    }
    let mut removed = 0u64;
    // (資料夾, 子項目已經處理過了)：第二次看到它時才 rmdir。/ (dir, children done): rmdir on the second visit.
    let mut stack = vec![(path.to_string(), false)];
    while let Some((dir, done)) = stack.pop() {
        if done {
            sftp.remove_dir(dir.as_str()).await.map_err(|e| (e, removed))?;
            removed = removed.saturating_add(1);
            far(removed);
            continue;
        }
        stack.push((dir.clone(), true));
        for (child, kind, _) in children(sftp, &dir).await.map_err(|e| (e, removed))? {
            if kind == Kind::Dir {
                stack.push((child, false));
            } else {
                sftp.remove_file(child.as_str()).await.map_err(|e| (e, removed))?;
                removed = removed.saturating_add(1);
                far(removed);
            }
        }
    }
    Ok(removed)
}

pub fn mode_attrs(mode: u32) -> FileAttributes {
    FileAttributes { permissions: Some(mode & 0o7777), ..FileAttributes::empty() }
}

/// 改權限；`recursive` 時連同裡面的檔案與資料夾（連結跳過；先改裡面，免得先拿掉自己的讀取權限就列不到了）。回傳改了幾個；中途失敗時連同已改的數量一起回。
/// 每改一個都告訴 `far` 改到幾個了。/ chmod, optionally recursive (links skipped; children first so removing r/x from a folder doesn't stop the walk). Returns how many entries
/// changed; on an error, the count so far comes back with it. `far` hears at each one how many so far.
pub async fn chmod_tree(sftp: &SftpSession, path: &str, mode: u32, recursive: bool, far: impl Fn(u64) + Send + Sync) -> Result<u64, (SftpError, u64)> {
    let root = sftp.symlink_metadata(path).await.map_err(|e| (e, 0))?;
    let mut changed: u64 = 0;
    if recursive && attrs_kind(&root) == Kind::Dir {
        let mut dirs = vec![path.to_string()];
        let mut order = Vec::new();
        while let Some(dir) = dirs.pop() {
            for (child, k, _) in children(sftp, &dir).await.map_err(|e| (e, changed))? {
                match k {
                    Kind::Dir => {
                        dirs.push(child.clone());
                        order.push(child);
                    }
                    Kind::File => {
                        sftp.set_metadata(child.as_str(), mode_attrs(mode)).await.map_err(|e| (e, changed))?;
                        changed = changed.saturating_add(1);
                        far(changed);
                    }
                    Kind::Link => {}
                }
            }
        }
        for dir in order.iter().rev() {
            sftp.set_metadata(dir.as_str(), mode_attrs(mode)).await.map_err(|e| (e, changed))?;
            changed = changed.saturating_add(1);
            far(changed);
        }
    }
    // 連結本身沒有權限；改它指到的東西（和 chmod 一樣）。/ Like chmod(1): a link's target changes.
    sftp.set_metadata(path, mode_attrs(mode)).await.map_err(|e| (e, changed))?;
    changed = changed.saturating_add(1);
    far(changed);
    Ok(changed)
}

/// 新的空檔案；已經存在就失敗（不會清掉別人的檔案）。/ Create an empty file; fails when it exists.
pub async fn touch(sftp: &SftpSession, path: &str) -> Result<(), SftpError> {
    let mut f = sftp.open_with_flags(path, OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE).await?;
    f.shutdown().await.map_err(SftpError::from)
}

/// 存在嗎（lstat；連到不存在目標的連結也算存在）。/ Exists (lstat: a dangling link counts).
pub async fn exists(sftp: &SftpSession, path: &str) -> Result<bool, SftpError> {
    match sftp.symlink_metadata(path).await {
        Ok(_) => Ok(true),
        Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(false),
        Err(e) => Err(e),
    }
}

/// 讀整個檔案（呼叫端先確認大小）。/ Read a whole (size-checked) file.
pub async fn read_all(sftp: &SftpSession, path: &str, limit: u64) -> Result<Vec<u8>, SftpError> {
    let f = sftp.open(path).await?;
    let mut buf = Vec::new();
    f.take(limit.saturating_add(1)).read_to_end(&mut buf).await.map_err(SftpError::from)?;
    Ok(buf)
}

/// 寫一個新檔案（暫存檔用；`EXCLUDE`：不覆蓋任何現有的東西），權限 `mode`。
/// Write a fresh file (the temp file; EXCLUDE so nothing existing is ever overwritten) with `mode`.
pub async fn write_new(sftp: &SftpSession, path: &str, data: &[u8], mode: u32) -> Result<(), SftpError> {
    let mut f = sftp
        .open_with_flags_and_attributes(path, OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE, mode_attrs(mode))
        .await?;
    f.write_all(data).await.map_err(SftpError::from)?;
    f.shutdown().await.map_err(SftpError::from)?;
    // umask 可能吃掉 open 時給的權限，補一次。/ The umask may have masked the requested mode.
    let _ = sftp.set_metadata(path, mode_attrs(mode)).await;
    Ok(())
}

/// 串流複製停在半路的原因。/ Why a streamed copy stopped half way.
#[derive(Debug)]
pub enum CopyStopped {
    Device(SftpError),
    /// 超過上限了。/ It went past the limit.
    TooLarge,
}

impl From<SftpError> for CopyStopped {
    fn from(e: SftpError) -> Self {
        Self::Device(e)
    }
}

/// 經過後端串流複製（裝置沒有 `cp` 時）。目標已存在就失敗；資料夾整棵複製，權限照抄，連結照原目標重建。
/// 總量先用 [`count_tree`] 檢查過（[`STREAM_COPY_LIMIT`]），途中超過 `limit` 個位元組也停：數過之後還在長的檔案（記錄檔）、大小說是 0 卻讀不完的（`/dev/zero`），
/// 不然永遠抄不完；寫到一半的那個刪掉。每送出一塊、每做好一個都告訴 `far` 送了幾個位元組、做好了幾個。
/// Copy through the backend (no `cp` on the device). Fails when the target exists; folders are copied whole with
/// their modes, links are recreated with the same target. The caller checks the size first, and it stops at `limit` bytes on the way too: a file that
/// goes on growing after it was counted (a log), or one that says 0 and never ends (`/dev/zero`), would be copied for ever otherwise. The one that is half written then is removed.
/// `far` hears at each block and at each entry how many bytes were sent and how many entries are done.
pub async fn stream_copy(sftp: &SftpSession, from: &str, to: &str, limit: u64, far: impl Fn(u64, u64) + Send + Sync) -> Result<u64, CopyStopped> {
    let (mut copied, mut bytes) = (0u64, 0u64);
    let mut stack = vec![(from.to_string(), to.to_string())];
    let mut buf = vec![0u8; 64 * 1024];
    while let Some((src, dst)) = stack.pop() {
        let meta = sftp.symlink_metadata(src.as_str()).await?;
        let mode = meta.permissions.unwrap_or(0o644) & 0o7777;
        match attrs_kind(&meta) {
            Kind::Link => {
                let target = sftp.read_link(src.as_str()).await?;
                sftp.symlink(dst.as_str(), target).await?;
            }
            Kind::Dir => {
                sftp.create_dir(dst.as_str()).await?;
                let _ = sftp.set_metadata(dst.as_str(), mode_attrs(mode)).await;
                for (child, _, _) in children(sftp, &src).await? {
                    let name = super::basename(&child);
                    stack.push((child, join(&dst, &name)));
                }
            }
            Kind::File => {
                let mut r = sftp.open(src.as_str()).await?;
                let mut w = sftp
                    .open_with_flags_and_attributes(dst.as_str(), OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE, mode_attrs(mode))
                    .await?;
                loop {
                    let n = r.read(&mut buf).await.map_err(SftpError::from)?;
                    if n == 0 {
                        break;
                    }
                    bytes = bytes.saturating_add(n as u64);
                    if bytes > limit {
                        // 關掉才刪得掉（Windows）。/ Closed first, or it can't be removed (Windows).
                        let _ = w.shutdown().await;
                        let _ = sftp.remove_file(dst.as_str()).await;
                        return Err(CopyStopped::TooLarge);
                    }
                    w.write_all(buf.get(..n).unwrap_or_default()).await.map_err(SftpError::from)?;
                    far(bytes, copied);
                }
                w.shutdown().await.map_err(SftpError::from)?;
            }
        }
        copied = copied.saturating_add(1);
        far(bytes, copied);
    }
    Ok(copied)
}

// ---------------------------------------------------------------- 分段上傳 / uploads in parts

/// 一段最多多大（前端 / CLI 送 8 MiB；Cloudflare 的上限是 100 MB）。/ Largest part accepted (clients send 8 MiB).
pub const MAX_PART: u64 = 32 * 1024 * 1024;

/// 上傳 id：瀏覽器 / CLI 自己產生的 8–64 個英數字。/ An upload id: 8–64 letters or digits made by the client.
pub fn valid_upload_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// 上傳中的暫存檔，在目標旁邊（隱藏檔；完成才改名成目標，失敗不會動到原本的檔案）。檔名太長就截短。
/// The part file next to the target (hidden; renamed onto the target only when complete, so a failed upload never
/// touches an existing file). A long name is shortened.
pub fn part_path(target: &str, upload: &str) -> String {
    let name = super::basename(target);
    let mut short: String = String::new();
    for c in name.chars() {
        if short.len().saturating_add(c.len_utf8()) > 180 {
            break;
        }
        short.push(c);
    }
    join(&parent(target), &format!(".{short}.telepy-upload-{upload}.part"))
}

/// 這一段要怎麼做。/ What to do with a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartStep {
    /// 第一段：建立（或重來）暫存檔。/ The first part: create (or restart) the part file.
    Start,
    /// 接在後面寫（重送同一段也可以，同一個位置再寫一次）。/ Write at the offset (a resent part rewrites the same range).
    Append,
    /// 暫存檔比 offset 短：從這裡接著傳。/ The part file is shorter than the offset: resume from here.
    Resume(u64),
    /// 暫存檔不見了（已經完成改名、或被清掉）。/ The part file is gone (already renamed, or removed).
    Gone,
}

/// `offset` + 裝置上暫存檔現在的大小（沒有 = None）→ 這一段的做法（純函式）。
/// Decide a part from its offset and the part file's current size (None = missing).
pub fn part_step(offset: u64, part_size: Option<u64>) -> PartStep {
    match (offset, part_size) {
        (0, _) => PartStep::Start,
        (_, None) => PartStep::Gone,
        (o, Some(s)) if s < o => PartStep::Resume(s),
        _ => PartStep::Append,
    }
}

fn not_a_folder(path: &str) -> SftpError {
    SftpError::Status(russh_sftp::protocol::Status {
        id: 0,
        status_code: StatusCode::Failure,
        error_message: format!("{path} is not a folder"),
        language_tag: "en".into(),
    })
}

/// `mkdir -p`：從存在的那層往下建。/ Create a folder and the missing ones above it.
pub async fn mkdir_all(sftp: &SftpSession, dir: &str) -> Result<(), SftpError> {
    let mut missing = Vec::new();
    let mut cur = dir.trim_end_matches('/').to_string();
    loop {
        if cur.is_empty() {
            break;
        }
        match sftp.metadata(cur.as_str()).await {
            Ok(m) if m.is_dir() => break,
            Ok(_) => return Err(not_a_folder(&cur)),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => {
                missing.push(cur.clone());
                let up = parent(&cur);
                if up == cur || up == "/" {
                    break;
                }
                cur = up;
            }
            Err(e) => return Err(e),
        }
    }
    for d in missing.iter().rev() {
        if let Err(e) = sftp.create_dir(d.as_str()).await {
            // 同時有別的上傳建好了也沒關係。/ Another upload may have created it meanwhile.
            if !matches!(sftp.metadata(d.as_str()).await, Ok(m) if m.is_dir()) {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// 大小（lstat；不存在 = None）。/ Size by lstat; None when missing.
pub async fn size_of(sftp: &SftpSession, path: &str) -> Result<Option<u64>, SftpError> {
    match sftp.symlink_metadata(path).await {
        Ok(m) => Ok(Some(m.size.unwrap_or(0))),
        Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(None),
        Err(e) => Err(e),
    }
}

/// `cp` 的指令列（裝置上跑；路徑一律加引號，`--` 之後才是路徑）。/ The `cp` command line run on the device.
pub fn cp_command(from: &str, to: &str) -> String {
    use crate::tunnel_service::sh_quote;
    format!("cp -R -p -- {} {}", sh_quote(from), sh_quote(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 存檔與只改大小寫的改名共用的兩步：每一步拒絕、斷線、斷線但其實做了，最後檔案在哪、怎麼說。/ The two steps saving and a
    /// case-only rename share: each step refused, cut off, or cut off after it happened; where the file ends up and what
    /// is said.
    #[tokio::test]
    async fn a_failed_swap_says_where_the_original_is() {
        #[derive(Clone, Copy, PartialEq)]
        enum Step {
            Ok,
            Refused,
            /// 連線斷了，沒做。/ The connection broke, nothing happened.
            Cut,
            /// 做了，但回答沒回來。/ It happened, but the answer never came.
            CutAfter,
        }
        use Step::*;
        let status = |code| SftpError::Status(russh_sftp::protocol::Status { id: 0, status_code: code, error_message: String::new(), language_tag: String::new() });
        // (each rename, in order; the last repeats) → what is said, and where the original is
        for (steps, said, original_at) in [
            (vec![Ok, Ok], "done", "aside"),
            (vec![Refused], "unchanged", "file"),
            (vec![Ok, Refused, Ok], "unchanged", "file"),
            (vec![Ok, Refused, Refused], "stranded", "aside"),
            (vec![Ok, Cut, Cut], "stranded", "aside"),
            (vec![CutAfter, Cut], "stranded", "aside"),
            (vec![CutAfter, Ok], "unchanged", "file"),
            (vec![Cut, Ok], "unchanged", "file"),
            (vec![Cut, Cut], "stranded", "file"),
        ] {
            let names = std::sync::Mutex::new(std::collections::BTreeMap::from([("file", "original"), ("tmp", "new")]));
            let n = std::sync::atomic::AtomicUsize::new(0);
            let step = |a: String, b: String| {
                let step = steps[n.fetch_add(1, std::sync::atomic::Ordering::SeqCst).min(steps.len() - 1)];
                let mut names = names.lock().unwrap();
                let to = ["file", "aside", "tmp"].into_iter().find(|x| *x == b).unwrap();
                match step {
                    Refused => return Err(status(StatusCode::PermissionDenied)),
                    Cut => return Err(SftpError::Timeout),
                    Ok | CutAfter => {}
                }
                let Some(what) = names.remove(a.as_str()) else { return Err(status(StatusCode::NoSuchFile)) };
                names.insert(to, what);
                if step == CutAfter { Err(SftpError::Timeout) } else { Result::Ok(()) }
            };
            let rename = |a, b| std::future::ready(step(a, b));
            let got = match put_in_place(rename, "file", "aside", "tmp", "file").await {
                Result::Ok(()) => "done",
                Err(NotPlaced::Unchanged(_)) => "unchanged",
                Err(NotPlaced::Stranded(_)) => "stranded",
            };
            let at = names.lock().unwrap().iter().find(|(_, what)| **what == "original").map(|(at, _)| *at);
            assert_eq!((got, at), (said, Some(original_at)), "{}", steps.iter().map(|s| *s as u8).fold(String::new(), |a, s| format!("{a}{s}")));
        }
    }

    #[test]
    fn ntfs_upper_case_of_greek_with_ypogegrammeni_and_of_ss() {
        for (a, b, same) in [("ᾀ", "ᾈ", true), ("ᾳ", "ᾼ", true), ("ῃ", "ῌ", true), ("ῳ", "ῼ", true), ("ᾧ", "ᾯ", true), ("ß", "SS", false), ("ß", "ẞ", false), ("ᾀ", "ἈΙ", false)] {
            assert_eq!(windows_name_key(a) == windows_name_key(b), same, "{a} {b}");
        }
    }

    #[test]
    fn unfinished_uploads_match_the_same_entry_by_the_homes_rules() {
        let (win, unix) = ("/C:/Users/ann", "/home/ann");
        for (a, b, home, want) in [
            ("/C:/Docs/a.iso", "/c:/docs/A.ISO", win, true),
            ("/Foo.iso", "/C:/foo.iso", win, true),
            ("/C:/Docs/a.iso", "/C:/Docs/b.iso", win, false),
            ("/home/ann/a.iso", "/home/ann/a.iso", unix, true),
            ("/home/ann/link/../a.iso", "/home/ann/a.iso", unix, false),
            ("/home/ann/A.iso", "/home/ann/a.iso", unix, false),
        ] {
            assert_eq!(same_entry(a, b, home), want, "{a} {b}");
        }
        for (file, dir, home, want) in [
            ("/C:/Docs/a.iso", "/c:/docs", win, true),
            ("/Foo.iso", "/C:/", win, true),
            ("/Foo.iso", "/C:", win, true),
            ("/C:/Docs/sub/a.iso", "/C:/Docs", win, false),
            ("/home/ann/a.iso", "/home/ann/", unix, true),
            ("/home/ann/x/a.iso", "/home/ann", unix, false),
        ] {
            assert_eq!(in_folder(file, dir, home), want, "{file} {dir}");
        }
    }

    #[test]
    fn a_case_rename_at_the_root_without_a_drive() {
        let home = "/C:/Users/ann";
        for (a, b, want) in [("/Foo", "/C:/foo", true), ("/C:/Foo", "/foo", true), ("/Foo", "/D:/foo", false), ("/Foo", "/Foo", false), ("/C:/Docs/a", "/c:/docs/A", true)] {
            assert_eq!(only_case_differs(a, b, home), want, "{a} {b}");
        }
    }

    #[test]
    fn names_and_paths() {
        assert!(valid_name("notes.txt") && valid_name(".bashrc") && valid_name("a b"));
        for bad in ["", ".", "..", "a/b", "a\\b", "x\0y"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert!(!valid_name(&"x".repeat(256)));
        assert_eq!(join("/home/u", "a"), "/home/u/a");
        assert_eq!(join("/home/u/", "a"), "/home/u/a");
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(parent("/home/u/a"), "/home/u");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(parent("/C:/Users/x/"), "/C:/Users");
        assert!(is_within("/a/b", "/a/b", "/home/u"));
        assert!(is_within("/a/b/c", "/a/b/", "/home/u"));
        assert!(!is_within("/a/bc", "/a/b", "/home/u"));
        assert!(!is_within("/a", "/a/b", "/home/u"));
        // Windows 不分大小寫；其他照字比。/ Windows ignores case; elsewhere the letters count.
        let (w, h) = ("/C:/Users/u", "/home/u");
        assert!(is_within("/C:/Users/u/foo/sub/Foo", "/C:/Users/u/Foo", w));
        assert!(is_within("/c:/users/U/FOO", "/C:/Users/u/Foo", w));
        assert!(is_within("/C:/Users/u/./foo/sub", "/C:/Users/u/Foo", w), "dots resolved");
        assert!(is_within("/C:/Users/u/x/../Foo./sub", "/C:/Users/u/Foo", w), "trailing dots dropped");
        assert!(is_within("/C:/Users/u/foo\\sub", "/C:/Users/u/Foo", w), "backslashes separate");
        assert!(is_within("/C:/Users/u/οσ/sub", "/C:/Users/u/ΟΣ", w), "NTFS compares upper case");
        assert!(!is_within("/C:/Users/u/Strasse/x", "/C:/Users/u/Straße", w), "ß is not SS");
        assert!(!is_within("/C:/Users/u/Foobar", "/C:/Users/u/Foo", w));
        assert!(!is_within("/home/u/foo/sub", "/home/u/Foo", h));
        assert!(is_within("/home/u/./Foo/sub", "/home/u/Foo", h));
        assert_eq!(path_key("/C:/Users/U/", w), "/C:/USERS/U");
        assert_eq!(path_key("/C:/../Users/u", w), "/C:/USERS/U", "`..` never leaves the drive");
        assert_eq!(path_key("/Users/u", w), "/C:/USERS/U", "no drive = the home's");
        assert!(only_case_differs("/C:/Users/u/Foo", "/C:/Users/u/foo", w));
        assert!(only_case_differs("/C:/Dir/Foo", "/c:/dir/foo", w), "parents compared by identity");
        assert!(!only_case_differs("/C:/Users/u/Foo", "/C:/Users/u/Foo", w));
        assert!(!only_case_differs("/C:/Users/u/Foo", "/C:/Users/u/Bar", w));
        assert!(!only_case_differs("/home/u/Foo", "/home/u/foo", h), "case counts off Windows");
        assert!(!only_case_differs("/C:/Users/u/Foo", "/C:/Users/u/Foo/...", w), "a name that normalises away");
        assert!(only_case_differs("/C:/Users/u/dir\\Foo", "/C:/Users/u/dir/foo", w), "backslashes");
        assert_eq!(path_key("/Users/u", "C:\\Users\\u"), "/C:/USERS/U", "a home written with backslashes");
    }

    #[test]
    fn modes() {
        assert_eq!(parse_mode("755"), Some(0o755));
        assert_eq!(parse_mode("0644"), Some(0o644));
        assert_eq!(parse_mode("4755"), Some(0o4755));
        assert_eq!(parse_mode(" 600 "), Some(0o600));
        for bad in ["", "8", "79", "rwx", "17777", "-1", "0x1ff"] {
            assert_eq!(parse_mode(bad), None, "{bad}");
        }
        assert_eq!(mode_octal(0o100644), "0644");
        assert_eq!(mode_octal(0o41777), "1777");
    }

    #[test]
    fn binary_sniff_and_temp_names() {
        assert!(!is_binary(b"hello\nworld"));
        assert!(is_binary(b"\x7fELF\0\0"));
        let mut late = vec![b'a'; SNIFF];
        late.push(0);
        assert!(!is_binary(&late), "only the first 8 KiB count");
        assert_eq!(temp_path("/etc/app.conf", "ab12"), "/etc/.app.conf.telepy-ab12.tmp");
        assert_eq!(backup_path("/x", "z"), "/.x.telepy-z.bak");
        assert_eq!(cp_command("/a/it's", "/b/c d"), "cp -R -p -- '/a/it'\\''s' '/b/c d'");
    }

    #[test]
    fn upload_parts() {
        assert!(valid_upload_id("abcd1234") && valid_upload_id(&"Z".repeat(64)));
        for bad in ["", "short", "has-dash1", "with space", &"x".repeat(65)] {
            assert!(!valid_upload_id(bad), "{bad:?}");
        }
        assert_eq!(part_path("/home/u/a b.iso", "k1k1k1k1"), "/home/u/.a b.iso.telepy-upload-k1k1k1k1.part");
        assert_eq!(part_path("/x", "abcdefgh"), "/.x.telepy-upload-abcdefgh.part");
        let long = format!("/d/{}", "照".repeat(80));
        let p = part_path(&long, "abcdefgh");
        assert!(super::super::basename(&p).len() <= 255, "{p}");
        assert_eq!(part_step(0, None), PartStep::Start);
        assert_eq!(part_step(0, Some(99)), PartStep::Start, "the first part restarts");
        assert_eq!(part_step(8, None), PartStep::Gone);
        assert_eq!(part_step(16, Some(8)), PartStep::Resume(8));
        assert_eq!(part_step(8, Some(8)), PartStep::Append);
        assert_eq!(part_step(8, Some(16)), PartStep::Append, "a resent part rewrites its range");
    }

    #[test]
    fn error_classes() {
        use russh_sftp::protocol::Status;
        let st = |c| SftpError::Status(Status { id: 0, status_code: c, error_message: String::new(), language_tag: String::new() });
        assert_eq!(classify(&st(StatusCode::NoSuchFile)), (404, "not_found"));
        assert_eq!(classify(&st(StatusCode::PermissionDenied)), (403, "permission_denied"));
        assert_eq!(classify(&st(StatusCode::Failure)), (400, "failed"));
        assert_eq!(classify(&SftpError::Timeout), (504, "timeout"));
    }
}
