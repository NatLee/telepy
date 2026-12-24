//! 上傳（`up.rs`）與下載（`down.rs`）共用的：手上有什麼、一個檔案要放到哪裡、出了什麼事。
//! What uploads (`up.rs`) and downloads (`down.rs`) share: what they work with, where one file goes, what went wrong.

use std::collections::HashSet;

use tokio::sync::Semaphore;

use super::far::{Far, No};
use super::ledger::Ledger;
use super::list::{far_why, here_why, Failed, Times};
use super::screen::Tally;

/// 同時幾個資料的請求在路上，跟 OpenSSH 的 `scp` 一樣；全部的檔案合起來算。/ How many data requests are under way at once, as OpenSSH's `scp`; all files together.
pub const REQUESTS: usize = 64;
/// 同時傳幾個檔案：小檔案不必一個一個等來回。/ How many files at once: small ones need not wait for each other's round trips.
pub const FILES: usize = 32;
/// 同時建立（或收尾）幾個資料夾。/ How many folders are made (or finished) at once.
pub const FOLDERS: usize = 16;

pub struct Tools<'a> {
    pub far: &'a Far,
    pub ledger: &'a Ledger,
    pub requests: &'a Semaphore,
    /// 時間與權限照來源的（`sftp` 的 `-p`）。/ Times and permissions as the source has them (`sftp`'s `-p`).
    pub keep: bool,
}

/// 一個檔案要放到哪裡。/ Where one file goes.
#[derive(Debug, Clone)]
pub struct To<P> {
    pub path: P,
    /// 在我們剛建立的資料夾裡：那裡不會有舊檔。/ In a folder we just made: no old file can be there.
    pub fresh: bool,
    /// 這次已經有一個同名的先放在那裡了，名稱只差大小寫。/ One of this very copy is already there under a name that differs only in upper and lower case.
    pub twin: bool,
}

/// 傳到一半的一個檔案。/ One file being copied.
pub struct One<'a> {
    pub tools: &'a Tools<'a>,
    /// 給人看的名稱。/ The name people see.
    pub name: String,
    pub size: u64,
    pub mode: Option<u32>,
    pub times: Option<Times>,
    pub tally: Tally<'a>,
}

impl One<'_> {
    /// 傳完了，或沒傳成。/ Copied, or not.
    pub fn over(self, copied: Result<(), Trouble>) -> (String, Result<(), Trouble>) {
        if copied.is_ok() {
            self.tally.finish();
        }
        (self.name, copied)
    }
}

/// 整批都不必再試的事。/ What makes it pointless to go on with any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    FullThere,
    FullHere,
    Lost,
}

/// 沒傳成。/ It was not copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// 只有這一個。/ Only this one.
    This(String),
    /// 全部。/ All of them.
    All(Halt),
}

impl Trouble {
    pub fn far(no: No, reading: bool) -> Trouble {
        match no {
            No::Lost => Trouble::All(Halt::Lost),
            no => Trouble::This(far_why(&no, reading)),
        }
    }

    pub fn here(e: &std::io::Error, reading: bool) -> Trouble {
        match e.kind() {
            std::io::ErrorKind::StorageFull => Trouble::All(Halt::FullHere),
            _ => Trouble::This(here_why(e, reading)),
        }
    }
}

/// 建立資料夾的結果。/ How making the folders went.
#[derive(Debug, Default)]
pub struct Made {
    /// 我們建立的（來源、位置）；其餘的本來就在。/ Those we made (source, place); the others were there already.
    pub fresh: HashSet<(usize, String)>,
    /// 建不成的：裡面的檔案也不用試了。/ Those that could not be made: the files inside need not be tried.
    pub refused: Vec<(usize, String)>,
    pub failed: Vec<Failed>,
}

impl Made {
    /// 在建不成的資料夾裡嗎。/ Whether it is inside a folder that could not be made.
    pub fn refuses(&self, root: usize, rel: &str) -> bool {
        self.refused.iter().any(|(r, folder)| *r == root && (folder.is_empty() || rel == folder || rel.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/'))))
    }
}

/// 上一層的位置；`None` = 它就是來源本身。/ The place one level up; `None` = it is the source itself.
pub fn above(rel: &str) -> Option<&str> {
    if rel.is_empty() {
        return None;
    }
    Some(rel.rsplit_once('/').map_or("", |(up, _)| up))
}

pub fn folder_in_the_way() -> Trouble {
    Trouble::This(ts!("a folder with that name is already there").into())
}

pub fn file_in_the_way() -> &'static str {
    ts!("a file with that name is already there")
}

pub fn same_but_for_case() -> Trouble {
    Trouble::This(ts!("another file of this copy has the same name but for upper and lower case").into())
}

/// 會擋住的事（讀寫這台電腦的檔案）放到旁邊的執行緒做。/ What may block (this computer's files) goes to a thread beside.
pub async fn beside<T: Send + 'static>(work: impl FnOnce() -> std::io::Result<T> + Send + 'static) -> std::io::Result<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| Err(std::io::Error::other(e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_could_not_be_made_takes_what_is_in_it_along() {
        let made = Made { refused: vec![(0, "a/b".into())], ..Made::default() };
        assert_eq!([(0, "a/b"), (0, "a/b/c"), (0, "a/bc"), (0, "a"), (1, "a/b/c")].map(|(root, rel)| made.refuses(root, rel)), [true, true, false, false, false]);
        assert!(Made { refused: vec![(1, String::new())], ..Made::default() }.refuses(1, "x"));
        assert_eq!([above(""), above("a"), above("a/b/c")], [None, Some(""), Some("a/b")]);
    }
}
