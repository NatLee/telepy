//! 起 telepy 時訊號的起點：送訊號（或按 Ctrl+C）的測試檔共用。/ Where telepy's signals start from: shared by the test files that send one (or press Ctrl+C).

use std::os::unix::process::CommandExt;
use std::process::Command;

/// 停下來的訊號一律從預設開始：測試是在 `nohup` 或腳本的背景工作（`… &` 把 SIGINT 設成不理會）裡跑的也一樣，telepy
/// 才不會因為「一開始就不理會的不接管」而不理測試送的訊號。要不理會的測試在這之後自己設。
/// Every stop signal starts at its default, also when the tests run under `nohup` or as a script's background job (`… &`
/// ignores SIGINT there), so telepy, which leaves alone what was ignored from the start, still hears the test's signal. A
/// test that wants one ignored sets it after this.
pub fn from_default(c: &mut Command) -> &mut Command {
    // SAFETY: between fork and exec only `signal`, which is async-signal-safe.
    unsafe {
        c.pre_exec(|| {
            for sig in [libc::SIGINT, libc::SIGHUP, libc::SIGTERM, libc::SIGPIPE] {
                libc::signal(sig, libc::SIG_DFL);
            }
            Ok(())
        })
    }
}
