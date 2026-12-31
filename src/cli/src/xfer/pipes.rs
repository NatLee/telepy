//! Windows 自己的 `ssh.exe` 的 stdin 與 stdout，照 `scp.exe` 給它的方式接。
//!
//! 別的程式接上去的管子，它當作不能非同步讀寫：每讀一小塊就開一條執行緒，上傳 100 MB 要 8.5 秒，`scp.exe` 只要 0.9 秒
//! （Windows Server 2025 實測）。`scp.exe` 不會這樣，因為它用非同步模式開管子，再用一個環境變數告訴 `ssh.exe`；這裡做一樣的事。
//! 不是 Windows 的 `ssh`（Git 附的）三條輸出入都接了管子就找不到主控台問密碼，所以那時整件事交給系統的 `scp`（[`windows_own`]）。
//!
//! The stdin and stdout of Windows' own `ssh.exe`, connected the way `scp.exe` does it.
//!
//! Pipes that another program connects it takes for ones without asynchronous reads and writes, and starts a thread for
//! every small piece it reads: 100 MB up took 8.5 s, against 0.9 s by `scp.exe` (measured on Windows Server 2025).
//! `scp.exe` is spared because it opens its pipes for asynchronous use and says so to `ssh.exe` in an environment
//! variable; this does the same. An `ssh` that is not Windows' own (Git's) finds no console to ask for a password on once
//! all three of its streams are pipes, so then the whole copy is left to the system's `scp` ([`windows_own`]).

use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::process::{Command, Stdio};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND};
use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};

/// `scp.exe` 告訴 `ssh.exe` 接上的管子是哪一種（PowerShell/openssh-portable `w32fd.c` 的 `fd_encode_state`，7.7 到 10 都一樣）：base64
/// 的八個位元組，前四個是另外帶過去的有幾個（0），再來是 stdin、stdout、stderr 各是哪一種：2 = 可以非同步，3 = 不行。
/// How `scp.exe` tells `ssh.exe` what its pipes are (`fd_encode_state` in PowerShell/openssh-portable's `w32fd.c`, the same from 7.7 to 10): eight
/// bytes in base64, four for how many more are handed on (0), then the kind of stdin, stdout and stderr: 2 = asynchronous, 3 = not.
const KINDS: (&str, &str) = ("c28fc6f98a2c44abbbd89d6a3037d0d9_POSIX_FD_STATE", "AAAAAAICAwA=");
const BUFFER: u32 = 256 * 1024;

/// 拿掉從上面繼承來的那個變數；最先做，那時還沒有別的執行緒。沒有終端機的 SSH 登入裡，Windows 的 sshd 也用它說它自己開的
/// 那幾條管子，留在環境裡。我們開的 `ssh.exe` 信了，就把我們接的管子當成那一種，從此不動，一個字也不說（`telepy vpn`
/// 就這樣卡住；Windows Server 2025 與 Windows 11 都量過，拿掉之後不管怎麼接都正常）。它說的不是我們的管子。
/// Takes out the variable that came from above; done first, before there is any other thread. In an SSH login without a
/// terminal Windows' sshd says with it, too, what its own pipes are, and leaves it in the environment. An `ssh.exe` of
/// ours believed it, took the pipes we connected for those, and stood still without a word (`telepy vpn` hung that way;
/// measured on Windows Server 2025 and Windows 11, where without it every way of connecting works). It is not about our pipes.
pub fn forget_sshds() {
    std::env::remove_var(KINDS.0);
}

/// 我們這一頭。/ Our ends.
pub struct Ours {
    pub to: File,
    pub from: File,
}

/// PATH 上的 `ssh` 是不是 Windows 自己的。/ Whether the `ssh` on PATH is Windows' own.
pub fn windows_own() -> bool {
    Command::new("ssh").arg("-V").stdin(Stdio::null()).output().is_ok_and(|said| String::from_utf8_lossy(&said.stderr).contains("for_Windows"))
}

/// 接上它的 stdin 與 stdout。/ Connect its stdin and stdout.
pub fn as_scp_does(ssh: &mut Command) -> io::Result<Ours> {
    let ((to, stdin), (from, stdout)) = (pipe(PIPE_ACCESS_OUTBOUND)?, pipe(PIPE_ACCESS_INBOUND)?);
    ssh.stdin(stdin).stdout(stdout).env(KINDS.0, KINDS.1);
    Ok(Ours { to, from })
}

/// 我們這一頭（一般的讀寫）與它那一頭（非同步的）。標準函式庫的管子也是這樣開的，只是反過來。
/// Our end (plain reads and writes) and its end (asynchronous). The standard library makes its pipes like this, the other way round.
fn pipe(ours: u32) -> io::Result<(File, File)> {
    let name = format!(r"\\.\pipe\telepy-{}-{:016x}", std::process::id(), rand::random::<u64>());
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: `wide` ends in a zero and lives through the call; no security attributes are passed.
    let handle = unsafe { CreateNamedPipeW(wide.as_ptr(), ours | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, BUFFER, BUFFER, 0, std::ptr::null()) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just made and nobody else has it.
    let mine = unsafe { File::from_raw_handle(handle.cast()) };
    let theirs = std::fs::OpenOptions::new().read(ours == PIPE_ACCESS_OUTBOUND).write(ours == PIPE_ACCESS_INBOUND).custom_flags(FILE_FLAG_OVERLAPPED).open(name)?;
    Ok((mine, theirs))
}
