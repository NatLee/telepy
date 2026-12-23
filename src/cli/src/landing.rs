//! 下載的東西寫到這台電腦的哪裡：`telepy cp` 與 `telepy scp` 同一套規則。先寫到旁邊的暫存檔，全部到了才換成正式的檔名，
//! 中途失敗或被停掉，原本的檔案還在；有些目的地只能直接寫進去（[`Where::Direct`]）。登記「怎麼收」是呼叫端的事。
//! Where what is downloaded is written on this computer: one set of rules for `telepy cp` and `telepy scp`. Into a
//! temporary file next to the target first, which takes the final name once everything is there, so a failure or a stop
//! halfway leaves the old file as it was; some targets can only be written straight into ([`Where::Direct`]). Listing how
//! to undo it is the caller's business.

use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io;
use std::path::{Path, PathBuf};

/// 寫到哪裡。/ Where to write.
#[derive(Debug)]
pub enum Where {
    /// 旁邊的暫存檔 `part`，之後改名成 `dest`；`old` = 現在在那裡的檔案。/ Into `part` next to it, renamed onto `dest` later; `old` = the file that is there now.
    Beside { part: PathBuf, dest: PathBuf, old: Option<Metadata> },
    /// 直接寫進去：不是一般檔案（`/dev/stdout`、管線）、指到不存在的地方的連結。/ Straight in: not a regular file (`/dev/stdout`, a pipe), or a link that points nowhere.
    Direct,
}

/// 暫存檔的名字。/ A temporary file's name.
pub fn part_name() -> String {
    format!(".telepy-{:016x}.part", rand::random::<u64>())
}

/// 看目的地現在是什麼，決定寫到哪裡（還沒建立任何東西）。/ Look at what the target is now and decide where to write (nothing is made yet).
pub fn choose(dest: &Path) -> io::Result<Where> {
    let old = std::fs::metadata(dest).ok();
    // 連結指向的那個檔案才是要換的，連結本身留著；指到不存在的地方就照舊由系統決定。/ A link stays: the file it points at is replaced. One that points nowhere is left to the system, as before.
    let real = match (&old, std::fs::symlink_metadata(dest)) {
        (Some(old), _) if !old.is_file() => return Ok(Where::Direct),
        (Some(_), _) => std::fs::canonicalize(dest)?,
        (None, Ok(_)) => return Ok(Where::Direct),
        (None, Err(_)) => dest.to_path_buf(),
    };
    // 唯讀的檔案照舊不蓋：改名不看檔案本身的權限。/ A read-only file is refused as before: a rename doesn't look at the file's own permissions.
    if old.is_some() {
        OpenOptions::new().write(true).open(&real)?;
    }
    let dir = real.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Ok(Where::Beside { part: dir.join(part_name()), dest: real, old })
}

/// 建立暫存檔。`mode` = 沒有舊檔時的權限（還要過 umask）；沒說 = 系統預設。/ Make the temporary file. `mode` = its permissions when there is no old file (the umask still applies); none = the system's default.
pub fn make(part: &Path, old: Option<&Metadata>, mode: Option<u32>) -> io::Result<File> {
    let mut new = OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    // 有舊檔：權限等一下才照舊的，那之前只有自己打得開，舊的不給別人看的，新的也沒有一刻看得到。/ With an old one it gets that one's permissions in a moment; until then only we can open it, so what was private never shows.
    if let Some(mode) = if old.is_some() { Some(0o600) } else { mode } {
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, mode);
    }
    #[cfg(not(unix))]
    let _ = (old, mode);
    new.open(part)
}

/// 讓暫存檔跟舊檔同一個擁有者、群組、權限；做不到 = false：換成新檔案就變成自己的了，該直接寫進舊檔。
/// Give the temporary file the old one's owner, group and permissions; false = it can't be, and a new file would become ours: write into the old one instead.
pub fn fits(part: &Path, file: &File, old: &Metadata) -> bool {
    same_owner(part, file, old) && file.set_permissions(like(old)).is_ok()
}

/// 新檔案的擁有者、群組跟舊的一樣（不一樣就試著改成一樣）。/ The new file has the old one's owner and group (or can be given them).
fn same_owner(part: &Path, file: &File, old: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{chown, MetadataExt};
        file.metadata().is_ok_and(|new| (new.uid(), new.gid()) == (old.uid(), old.gid())) || chown(part, Some(old.uid()), Some(old.gid())).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = (part, file, old);
        true
    }
}

/// 新檔案跟舊的一樣的權限（不帶 setuid 那幾位：寫進一個檔案本來就會把它們清掉）。/ The old file's permissions for the new one
/// (without setuid and its kin, which writing into a file clears as well).
fn like(old: &Metadata) -> Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Permissions::from_mode(old.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    old.permissions()
}
