//! 輸出接到已經關掉的管線（`telepy doctor | head -1` 讀完就走）：安靜結束（被 SIGPIPE 結束，跟其他命令列工具一樣），
//! 不是 Rust 的 `failed printing to stdout: Broken pipe` panic。管線的讀端在 telepy 啟動前就關掉，所以第一次寫就一定失敗。
//! Output into a pipe that is already closed (`telepy doctor | head -1` leaving early): telepy ends quietly (by
//! SIGPIPE, like other command-line tools) instead of Rust's `failed printing to stdout: Broken pipe` panic. The
//! read end is closed before telepy starts, so its very first write fails.
#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};

#[test]
fn a_closed_pipe_ends_telepy_quietly() {
    let tmp = tempfile::tempdir().unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = Command::new(env!("CARGO_BIN_EXE_telepy"))
        .arg("doctor")
        .env("HOME", tmp.path())
        .env("TELEPY_CONFIG_DIR", tmp.path().join("config"))
        .env("TELEPY_SSH_DIR", tmp.path().join("ssh"))
        .env("TELEPY_NO_KEYRING", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .stdout(Stdio::from(writer))
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked") && !stderr.contains("Broken pipe"), "no panic, nothing printed: {stderr}");
    assert_eq!(out.status.signal(), Some(libc::SIGPIPE), "ended by SIGPIPE like other tools: {:?}", out.status);
}

/// 跑 `telepy <args>`，寫的檔案一個位元組也寫不進去（RLIMIT_FSIZE = 0、忽略 SIGXFSZ：寫入回 EFBIG，跟導到
/// `/dev/full` 一樣是寫入錯誤；macOS 沒有 `/dev/full`）。`to_stderr` 決定哪一個輸出接到那個檔案，另一個接管線。
/// Run `telepy <args>` unable to write a single byte to a file (RLIMIT_FSIZE = 0 with SIGXFSZ ignored: writes get
/// EFBIG, a write error like `/dev/full`'s, which macOS lacks). `to_stderr` picks which output goes to that file; the
/// other one goes to a pipe.
fn run_with_a_full_file(args: &[&str], to_stderr: bool) -> std::process::Output {
    use std::os::unix::process::CommandExt;
    let tmp = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(tmp.path().join("full")).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_telepy"));
    cmd.args(args)
        .env("HOME", tmp.path())
        .env("TELEPY_CONFIG_DIR", tmp.path().join("config"))
        .env("TELEPY_SSH_DIR", tmp.path().join("ssh"))
        .env("TELEPY_NO_KEYRING", "1")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN");
    if to_stderr {
        cmd.stdout(Stdio::piped()).stderr(Stdio::from(file));
    } else {
        cmd.stdout(Stdio::from(file)).stderr(Stdio::piped());
    }
    // SAFETY: between fork and exec only async-signal-safe calls (setrlimit, signal) run.
    unsafe {
        cmd.pre_exec(|| {
            let limit = libc::rlimit { rlim_cur: 0, rlim_max: libc::RLIM_INFINITY };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            Ok(())
        });
    }
    cmd.output().unwrap()
}

#[test]
fn output_that_cannot_be_written_is_a_failure_not_a_panic() {
    let out = run_with_a_full_file(&["examples"], false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "no panic: {stderr}");
    assert!(stderr.contains("could not write the output"), "says why: {stderr}");
    assert_eq!(out.status.code(), Some(1), "fails instead of claiming success: {stderr}");
}

#[test]
fn an_error_that_cannot_be_written_still_ends_with_its_code() {
    // 101 = Rust 的 panic；1 = telepy 自己的失敗。/ 101 = Rust's panic; 1 = telepy's own failure.
    let out = run_with_a_full_file(&["examples", "no-such-topic"], true);
    assert_eq!(out.status.code(), Some(1), "{:?}", out.status);
}
