//! 開一個虛擬終端機：`rig/mod.rs`、`picker.rs` 與 `update.rs` 共用。/ Opens a pseudo-terminal: shared by `rig/mod.rs`, `picker.rs` and `update.rs`.

use std::ffi::{CStr, OsStr};
use std::fs::{File, OpenOptions};
use std::io::Error;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

/// 同一瞬間別的程式也在開一個時，macOS 的核心說的（`EREDRIVEOPEN`）：再開一次。/ What macOS's kernel says when another program opens one at the same moment (`EREDRIVEOPEN`): open it again.
const AGAIN: i32 = -6;

/// 回（我們這一端、程式那一端），兩端都是開的當下就不給別的程式繼承。`openpty` 開完才能設：中間別的測試剛好啟動一個程式，
/// 那個程式就會一直拿著這個終端機，「終端機不見了」就等不到。
/// Returns (our side, the program's side), both kept from other programs from the moment they are opened. With `openpty`
/// that is only possible afterwards: a program that another test starts in between holds on to the terminal, and "the
/// terminal is gone" never comes.
pub fn open(size: libc::winsize) -> (File, OwnedFd) {
    let open = |path: &Path| OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open(path);
    // 一次一個：同時開會撞在一起（見 `AGAIN`），`ptsname` 的答案也放在大家共用的緩衝區。/ One at a time: opened together they collide (see `AGAIN`), and `ptsname` answers in a buffer that all threads share.
    static OPENING: Mutex<()> = Mutex::new(());
    let _opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    let ours = loop {
        match open(Path::new("/dev/ptmx")) {
            Err(e) if e.raw_os_error() == Some(AGAIN) => std::thread::yield_now(),
            opened => break opened.unwrap_or_else(|e| panic!("/dev/ptmx: {e}")),
        }
    };
    let fd = ours.as_raw_fd();
    let name = unsafe {
        assert_eq!((libc::grantpt(fd), libc::unlockpt(fd)), (0, 0), "{}", Error::last_os_error());
        let name = libc::ptsname(fd);
        assert!(!name.is_null(), "{}", Error::last_os_error());
        CStr::from_ptr(name)
    };
    let programs = open(Path::new(OsStr::from_bytes(name.to_bytes()))).unwrap_or_else(|e| panic!("{name:?}: {e}"));
    assert_eq!(unsafe { libc::ioctl(programs.as_raw_fd(), libc::TIOCSWINSZ as _, &size) }, 0, "{}", Error::last_os_error());
    (ours, programs.into())
}
