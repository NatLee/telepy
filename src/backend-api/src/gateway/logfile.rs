//! `ssh-gateway.log`：sshd 風格的文字記錄，給運維看的（Logs 頁讀的是資料庫，不是這個檔）。以前只會一直往後加，
//! 沒有上限；現在寫滿 [`MAX_BYTES`] 就把它改名成 `<檔名>.1`（蓋掉上一個），從空檔重新開始，所以最多佔兩倍的大小。
//! `ssh-gateway.log`: an sshd-style text log for operators (the Logs page reads the database, not this file). It used
//! to grow without end; now, once it holds [`MAX_BYTES`], it is renamed to `<name>.1` (replacing the previous one)
//! and a fresh file starts, so it never takes more than twice that.

use std::path::{Path, PathBuf};

use tokio::io::AsyncWriteExt;

/// 一個檔最多多大。/ The most one file holds.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// 輪替後的檔名：`ssh-gateway.log` → `ssh-gateway.log.1`。/ The rotated file's name.
pub fn rotated(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

pub struct RotatingLog {
    path: PathBuf,
    max: u64,
    open: Option<(tokio::fs::File, u64)>,
}

impl RotatingLog {
    pub fn new(path: PathBuf) -> Self {
        Self::with_limit(path, MAX_BYTES)
    }

    pub fn with_limit(path: PathBuf, max: u64) -> Self {
        Self { path, max: max.max(1), open: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    async fn open(&mut self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let file = tokio::fs::OpenOptions::new().create(true).append(true).open(&self.path).await?;
        let size = file.metadata().await.map(|m| m.len()).unwrap_or(0);
        self.open = Some((file, size));
        Ok(())
    }

    /// 加一行；滿了就先輪替。開不了檔回 `Err`（下一行會再試）。
    /// Append a line, rotating first when the file is full. `Err` when the file cannot be opened (the next line retries).
    pub async fn write(&mut self, line: &str) -> std::io::Result<()> {
        if self.open.is_none() {
            self.open().await?;
        }
        if self.open.as_ref().is_some_and(|(_, size)| *size > 0 && (*size).saturating_add(line.len() as u64) > self.max) {
            // 先關檔再改名（Windows 上開著的檔不能改名）；改名失敗就繼續寫原檔，不丟記錄。
            // Close before renaming (an open file cannot be renamed on Windows); if the rename fails, keep writing.
            self.open = None;
            if let Err(e) = tokio::fs::rename(&self.path, rotated(&self.path)).await {
                tracing::warn!(path = ?self.path, error = %e, "gateway: cannot rotate the log file");
            }
            self.open().await?;
        }
        if let Some((file, size)) = self.open.as_mut() {
            file.write_all(line.as_bytes()).await?;
            // tokio 的檔案寫入是交給背景執行緒的：flush 等它真的寫完，輪替改名與讀檔的人才看得到這一行。
            // tokio hands file writes to a background thread: flushing waits for it, so a rotation or a reader sees the line.
            file.flush().await?;
            *size = (*size).saturating_add(line.len() as u64);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_log_rotates_once_full_and_keeps_one_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs/ssh-gateway.log");
        let old = rotated(&path);
        assert_eq!(old.file_name().unwrap(), "ssh-gateway.log.1");
        let mut log = RotatingLog::with_limit(path.clone(), 100);
        let line = |i: usize| format!("{i:03} {}\n", "x".repeat(35)); // 40 bytes
        for i in 0..2 {
            log.write(&line(i)).await.unwrap();
        }
        assert!(!old.exists(), "80 bytes fit");
        // 第三行放不下：前兩行搬到 .1，新檔從第三行開始。/ The third does not fit: the first two move to .1.
        log.write(&line(2)).await.unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), format!("{}{}", line(0), line(1)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), line(2));
        // 再輪替一次：.1 被換掉，只留一個舊檔。/ Another rotation replaces .1: one previous file is kept.
        for i in 3..6 {
            log.write(&line(i)).await.unwrap();
        }
        assert_eq!(std::fs::read_to_string(&old).unwrap(), format!("{}{}", line(2), line(3)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{}{}", line(4), line(5)));
        let total: u64 = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(total <= 200, "never more than twice the limit: {total}");
        // 重新開啟（後端重啟）接著原檔的大小算。/ Reopening (a restart) counts from the file's size.
        let mut again = RotatingLog::with_limit(path.clone(), 100);
        again.write(&line(6)).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), line(6), "80 + 40 does not fit, so it rotated");
        // 一行比上限還長：照寫，不會卡住。/ A line longer than the limit is still written.
        let mut tiny = RotatingLog::with_limit(dir.path().join("t.log"), 10);
        tiny.write(&line(0)).await.unwrap();
        tiny.write(&line(1)).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("t.log")).unwrap(), line(1));
    }
}
