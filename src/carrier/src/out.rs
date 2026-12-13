//! 不會 panic 的輸出：`out!` / `outln!`（stdout）、`eout!` / `eoutln!`（stderr），用法跟 `print!` 那一組一樣。
//! std 的 `print!` / `println!` / `eprint!` / `eprintln!` 寫不出去就 panic：輸出導到 `/dev/full`（磁碟滿）、Windows 上
//! 管線被關掉，或任何寫入錯誤。這一組改成：stderr 寫不出去就算了（沒有別的地方能說）；stdout 寫不出去記下第一個
//! 錯誤，程式照常跑完（VPN 的路由、終端機的模式照樣收回），結束前由 `finish()` 告訴進入點要不要改回失敗。
//! clippy 的 `print_stdout` / `print_stderr` 擋住 std 那一組（測試裡照常可用）。backend 有一份一樣的
//! （`src/backend-api/src/out.rs`：它的 Docker build 看不到這個 crate）。
//! Output that cannot panic: `out!` / `outln!` (stdout) and `eout!` / `eoutln!` (stderr), used like the `print!`
//! family. std's `print!` / `println!` / `eprint!` / `eprintln!` panic when the write fails: output sent to
//! `/dev/full` (disk full), a closed pipe on Windows, any write error. Here a failed stderr write is dropped (there is
//! nowhere else to say it); a failed stdout write keeps its first error and the program runs on to the end (the VPN's
//! routes and the terminal's mode are still put back), and `finish()` tells the entry point whether to fail instead.
//! clippy's `print_stdout` / `print_stderr` keep std's family out (tests may still use it). The backend has the same
//! file (`src/backend-api/src/out.rs`: its Docker build cannot see this crate).

use std::fmt::Arguments;
use std::io::{ErrorKind, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// 第一次寫 stdout 失敗的原因（管線被關掉不算，見 [`note`]）。/ Why the first stdout write failed (a closed pipe
/// does not count, see [`note`]).
static STDOUT_LOST: OnceLock<String> = OnceLock::new();
/// 寫 stdout 失敗過（包括管線被關掉）。/ A stdout write failed (a closed pipe included).
static STDOUT_FAILED: AtomicBool = AtomicBool::new(false);

/// 記下一次寫 stdout 的失敗。管線被關掉（`| head`、PowerShell 的 `Select-Object -First`）是讀的那一方不要了，
/// 不是錯誤：不算輸出遺失、不說，只讓長的輸出停下來（[`failed`]）。其他的（`/dev/full`、磁碟滿）是遺失。
/// Note a failed stdout write. A closed pipe (`| head`, PowerShell's `Select-Object -First`) is the reader having had
/// enough, not an error: not lost output, nothing said, only long output stops ([`failed`]). Anything else
/// (`/dev/full`, a full disk) is lost output.
fn note(e: &std::io::Error) {
    STDOUT_FAILED.store(true, Ordering::Relaxed);
    if e.kind() != ErrorKind::BrokenPipe {
        let _ = STDOUT_LOST.set(e.to_string());
    }
}

/// `out!` / `outln!` 的實作。/ What `out!` / `outln!` call.
#[doc(hidden)]
pub fn stdout(args: Arguments<'_>) {
    if let Err(e) = std::io::stdout().lock().write_fmt(args) {
        note(&e);
    }
}

/// 把 stdout 還沒送出的部分送出（提示句、`--follow` 的每一行）；失敗跟寫入一樣記下。
/// Flush stdout (a prompt, each `--follow` line); a failure is noted like a write's.
pub fn flush() {
    if let Err(e) = std::io::stdout().lock().flush() {
        note(&e);
    }
}

/// 寫 stdout 失敗過（讀的那一方走了，或寫不出去）：一直印下去的輸出（`--follow`、播錄影）該停了。
/// A stdout write failed (the reader left, or it cannot be written): output that goes on (`--follow`, a playback)
/// should stop.
pub fn failed() -> bool {
    STDOUT_FAILED.load(Ordering::Relaxed)
}

/// `eout!` / `eoutln!` 的實作。/ What `eout!` / `eoutln!` call.
#[doc(hidden)]
pub fn stderr(args: Arguments<'_>) {
    let _ = std::io::stderr().lock().write_fmt(args);
}

/// 結束前呼叫：把 stdout 還沒送出的部分送出，回傳輸出遺失的原因（沒有遺失、或只是管線被關掉，就是 `None`）。
/// Call before exiting: flushes stdout and returns why output was lost (`None` when nothing was, or the pipe was only
/// closed by its reader).
pub fn finish() -> Option<String> {
    flush();
    STDOUT_LOST.get().cloned()
}

/// 跟 `print!` 一樣，但寫不出去不會 panic。/ Like `print!`, without the panic when the write fails.
#[macro_export]
macro_rules! out {
    ($($arg:tt)*) => { $crate::out::stdout(::core::format_args!($($arg)*)) };
}

/// 跟 `println!` 一樣，但寫不出去不會 panic。/ Like `println!`, without the panic when the write fails.
#[macro_export]
macro_rules! outln {
    () => { $crate::out::stdout(::core::format_args!("\n")) };
    ($($arg:tt)*) => { $crate::out::stdout(::core::format_args!("{}\n", ::core::format_args!($($arg)*))) };
}

/// 跟 `eprint!` 一樣，但寫不出去不會 panic。/ Like `eprint!`, without the panic when the write fails.
#[macro_export]
macro_rules! eout {
    ($($arg:tt)*) => { $crate::out::stderr(::core::format_args!($($arg)*)) };
}

/// 跟 `eprintln!` 一樣，但寫不出去不會 panic。/ Like `eprintln!`, without the panic when the write fails.
#[macro_export]
macro_rules! eoutln {
    () => { $crate::out::stderr(::core::format_args!("\n")) };
    ($($arg:tt)*) => { $crate::out::stderr(::core::format_args!("{}\n", ::core::format_args!($($arg)*))) };
}

#[cfg(test)]
mod tests {
    /// 註解以外的程式碼，backend 那份（`src/backend-api/src/out.rs`）跟這份一字不差。
    /// Apart from comments, the backend's copy (`src/backend-api/src/out.rs`) is the same as this one.
    #[test]
    fn the_backend_copy_matches() {
        let code = |text: &str| text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//")).map(str::to_string).collect::<Vec<_>>();
        let here = include_str!("out.rs");
        let backend = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../backend-api/src/out.rs")).unwrap();
        assert_eq!(code(here).iter().take_while(|l| !l.starts_with("#[cfg(test)]")).collect::<Vec<_>>(), code(&backend).iter().collect::<Vec<_>>());
    }
}
