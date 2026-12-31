//! 檔案管理（SFTP）：列表、上傳下載、批次操作、文字檔編輯。
//! File manager (SFTP): listings, uploads and downloads, batch actions, text editing.

use super::*;

#[derive(ToSchema)]
pub struct SftpShell {
    #[schema(example = "unix")]
    pub shell: String,
}

#[derive(ToSchema)]
pub struct SftpEntry {
    #[schema(example = "file")]
    pub r#type: String,
    #[schema(value_type = Object)]
    pub permissions: serde_json::Value,
    pub links: String,
    pub owner: String,
    pub group: String,
    pub size: String,
    pub date: String,
    pub name: String,
}

#[derive(ToSchema)]
pub struct SftpListing {
    pub shell: String,
    pub total: i64,
    pub path: String,
    pub files: Vec<SftpEntry>,
}

#[derive(ToSchema)]
pub struct UploadForm {
    #[schema(value_type = String, format = Binary)]
    pub file: Vec<u8>,
}

#[derive(ToSchema)]
pub struct UploadResult {
    pub success: String,
    /// Where the file went
    pub path: Option<String>,
}

/// A one-time download link: open `url` in the browser within `expires_in` seconds (single use).
#[derive(ToSchema)]
pub struct SftpDownloadLink {
    #[schema(example = "/api/sftp/fetch/tpd_…")]
    pub url: String,
    /// The name it saves as (`.zip` for a folder or several paths)
    pub name: String,
    pub zip: bool,
    /// Bytes, for a single file; null for a zip (it is built while it streams)
    pub size: Option<u64>,
    pub expires_in: u64,
}

/// One part of an upload went in. `done` = the file is complete and was renamed onto `path`.
#[derive(ToSchema)]
pub struct SftpUploadPart {
    /// Bytes the device has so far
    pub received: u64,
    pub done: bool,
    pub path: Option<String>,
}

#[derive(ToSchema)]
pub struct SftpUploadCancel {
    pub removed: bool,
}

/// The local file an upload comes from: resuming needs the same name, size and modification time.
#[derive(ToSchema)]
pub struct SftpLocalFile {
    pub name: String,
    /// Milliseconds since the epoch (`File.lastModified`)
    pub modified: i64,
}

/// Start (or resume) an upload of `total` bytes to `path`.
#[derive(ToSchema)]
pub struct SftpUploadStart {
    pub path: String,
    pub total: u64,
    pub overwrite: Option<bool>,
    pub local: Option<SftpLocalFile>,
    /// false = never resume (the client can't verify the bytes)
    pub resume: Option<bool>,
    /// This window's lease from an earlier start of the same upload
    pub lease: Option<String>,
}

#[derive(ToSchema)]
pub struct SftpUploadStarted {
    pub upload: String,
    /// Send it with every part; another window taking over makes it stale (409 upload_taken)
    pub lease: String,
    /// Where to continue (0 = from the start)
    pub offset: u64,
    /// When resumed: hash the local bytes [check_from, offset) and send them as `check` with the first part
    pub check_from: Option<u64>,
    pub resumed: bool,
}

#[derive(ToSchema)]
pub struct SftpUnfinishedUpload {
    pub upload: String,
    pub name: String,
    pub target: String,
    /// The hidden part file's name next to the target
    pub part_name: String,
    pub total: u64,
    pub received: u64,
    pub by: Option<String>,
    pub mine: bool,
    pub updated_at: String,
    /// Written to within the last 30 s
    pub active: bool,
    /// Seconds until the cleanup removes it (counted from the last activity)
    pub removed_in: u64,
    pub local_name: Option<String>,
    pub local_modified: Option<i64>,
    /// Its uploader said to replace the file of that name: carry it on with `overwrite`
    pub overwrite: bool,
    pub can_discard: bool,
}

#[derive(ToSchema)]
pub struct SftpUnfinished {
    pub dir: String,
    pub uploads: Vec<SftpUnfinishedUpload>,
    pub retention_secs: u64,
}

/// `{error, code}`；code = path_required | invalid_name | exists | not_found | permission_denied | dir_not_writable |
/// protected | into_itself | stranded (a Windows case rename could not be put back; `path` = where it is now) | invalid_mode | is_directory | too_large | binary | not_utf8 | modified | timeout | device | failed |
/// bad_upload | bad_offset | upload_offset (with `received`) | upload_gone | interrupted
#[derive(ToSchema)]
pub struct SftpError {
    pub error: String,
    #[schema(example = "exists")]
    pub code: String,
    /// `stranded` only: where the entry is now.
    pub path: Option<String>,
}

#[derive(ToSchema)]
pub struct SftpPathRequest {
    /// Full path of the new folder / file (`~/x`, `/abs/x`, `C:\x`)
    pub path: String,
}

#[derive(ToSchema)]
pub struct SftpPathResult {
    pub path: String,
}

#[derive(ToSchema)]
pub struct SftpPathsRequest {
    /// 1–500 paths
    pub paths: Vec<String>,
}

/// A rename (`from` + `to`) or a move of several entries into `destination` (`paths` + `destination`). Never overwrites.
#[derive(ToSchema)]
pub struct SftpRenameRequest {
    pub from: Option<String>,
    pub to: Option<String>,
    pub paths: Option<Vec<String>>,
    pub destination: Option<String>,
}

#[derive(ToSchema)]
pub struct SftpMoveRequest {
    pub paths: Vec<String>,
    /// Folder the entries go into (they keep their names)
    pub destination: String,
}

#[derive(ToSchema)]
pub struct SftpChmodRequest {
    pub paths: Vec<String>,
    /// Octal, e.g. `644` / `0755`
    #[schema(example = "0644")]
    pub mode: String,
    /// Folders: everything inside too (links skipped)
    pub recursive: Option<bool>,
}

#[derive(ToSchema)]
pub struct SftpFailure {
    pub path: String,
    pub code: String,
    pub error: String,
}

/// Counters present depend on the call: moved / copied (+ method `device` | `stream`) / changed (+ mode).
#[derive(ToSchema)]
pub struct SftpBatchResult {
    pub path: Option<String>,
    pub moved: Option<u64>,
    pub copied: Option<u64>,
    pub changed: Option<u64>,
    pub method: Option<String>,
    pub mode: Option<String>,
    pub destination: Option<String>,
    pub failed: Vec<SftpFailure>,
}

/// Dry run (`?count=1`): files / dirs / links / bytes / entries / truncated; otherwise removed + failed.
#[derive(ToSchema)]
pub struct SftpDeleteResult {
    pub files: Option<u64>,
    pub dirs: Option<u64>,
    pub links: Option<u64>,
    pub bytes: Option<u64>,
    pub entries: Option<u64>,
    pub truncated: Option<bool>,
    pub removed: Option<u64>,
    pub failed: Option<Vec<SftpFailure>>,
}

#[derive(ToSchema)]
pub struct SftpStat {
    pub path: String,
    pub name: String,
    /// file | directory | symlink
    pub r#type: String,
    pub size: u64,
    #[schema(example = "0644")]
    pub mode: String,
    #[schema(example = "-rw-r--r--")]
    pub permissions: String,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub mtime: Option<String>,
    pub mtime_epoch: Option<u32>,
    pub atime: Option<String>,
    pub link_target: Option<String>,
    /// file | directory | missing (links only)
    pub target_type: Option<String>,
}

/// A text file: GET returns `content`; PUT returns the saved file's size / mtime_epoch / mode.
#[derive(ToSchema)]
pub struct SftpText {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mtime_epoch: Option<u32>,
    pub mode: String,
    pub content: Option<String>,
}

#[derive(ToSchema)]
pub struct SftpSaveRequest {
    pub path: String,
    /// UTF-8 text, ≤ 1 MiB
    pub content: String,
    /// mtime_epoch / size from when the file was opened; a mismatch answers 409 `modified`
    pub mtime: Option<u64>,
    pub size: Option<u64>,
    /// Overwrite even when the file changed meanwhile
    pub force: Option<bool>,
}
