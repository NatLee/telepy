//! 不會 panic 的輸出：`out!` / `outln!`（stdout）、`eout!` / `eoutln!`（stderr），用法跟 `print!` 那一組一樣。
//! std 的 `print!` / `println!` / `eprint!` / `eprintln!` 寫不出去就 panic：輸出導到 `/dev/full`（磁碟滿）、Windows 上
//! 管線被關掉，或任何寫入錯誤。這一組改成：stderr 寫不出去就算了（沒有別的地方能說）；stdout 寫不出去記下第一個
//! 錯誤，程式照常跑完（VPN 的路由、終端機的模式照樣收回），結束前由 `finish()` 告訴進入點要不要改回失敗。
//! clippy 的 `print_stdout` / `print_stderr` 擋住 std 那一組（測試裡照常可用）。telepy-carrier 有一份一樣的
//! （`src/carrier/src/out.rs`，CLI 也用它；backend 的 Docker build 看不到那個 crate）。
//! Output that cannot panic: `out!` / `outln!` (stdout) and `eout!` / `eoutln!` (stderr), used like the `print!`
//! family. std's `print!` / `println!` / `eprint!` / `eprintln!` panic when the write fails: output sent to
//! `/dev/full` (disk full), a closed pipe on Windows, any write error. Here a failed stderr write is dropped (there is
//! nowhere else to say it); a failed stdout write keeps its first error and the program runs on to the end (the VPN's
//! routes and the terminal's mode are still put back), and `finish()` tells the entry point whether to fail instead.
//! clippy's `print_stdout` / `print_stderr` keep std's family out (tests may still use it). telepy-carrier has the
//! same file (`src/carrier/src/out.rs`, which the CLI uses too; the backend's Docker build cannot see that crate).

use std::fmt::Arguments;
use std::io::Write;
use std::sync::OnceLock;

/// 第一次寫 stdout 失敗的原因。/ Why the first stdout write failed.
static STDOUT_LOST: OnceLock<String> = OnceLock::new();

/// `out!` / `outln!` 的實作。/ What `out!` / `outln!` call.
#[doc(hidden)]
pub fn stdout(args: Arguments<'_>) {
    if let Err(e) = std::io::stdout().lock().write_fmt(args) {
        let _ = STDOUT_LOST.set(e.to_string());
    }
}

/// `eout!` / `eoutln!` 的實作。/ What `eout!` / `eoutln!` call.
#[doc(hidden)]
pub fn stderr(args: Arguments<'_>) {
    let _ = std::io::stderr().lock().write_fmt(args);
}

/// 結束前呼叫：把 stdout 還沒送出的部分送出，回傳寫 stdout 時第一個錯誤（沒有就是 `None`）。
/// Call before exiting: flushes stdout and returns the first error a stdout write met (`None` when there was none).
pub fn finish() -> Option<String> {
    if let Err(e) = std::io::stdout().lock().flush() {
        let _ = STDOUT_LOST.set(e.to_string());
    }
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
