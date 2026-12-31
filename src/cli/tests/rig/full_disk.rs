//! 寫檔案一個位元組也寫不進去的 telepy：輸出導進檔案的測試檔共用。/ A telepy that can't write a single byte to a file: shared by the test files that send its output into one.

use std::os::unix::process::CommandExt;
use std::process::Command;

/// RLIMIT_FSIZE = 0、忽略 SIGXFSZ：寫入回 EFBIG，跟導到 `/dev/full` 一樣是寫入錯誤（macOS 沒有 `/dev/full`）。
/// RLIMIT_FSIZE = 0 with SIGXFSZ ignored: writes get EFBIG, a write error like `/dev/full`'s, which macOS lacks.
pub fn no_room_left(c: &mut Command) -> &mut Command {
    // SAFETY: between fork and exec only async-signal-safe calls (setrlimit, signal) run.
    unsafe {
        c.pre_exec(|| {
            // 硬上限也設 0：只降不升，受限的機器上也設得成。/ The hard limit goes to 0 too: lowering only, so it works under a limited hard limit.
            let limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            Ok(())
        })
    }
}
