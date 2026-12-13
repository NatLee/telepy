//! `telepy-server` 的維運指令寫不出輸出時：管線被讀的那一方關掉（`telepy-server openapi | head`）是安靜的成功；
//! 真的寫不出去（`/dev/full`、磁碟滿）是失敗並說原因。兩種都不是 Rust 的 panic。
//! When `telepy-server`'s maintenance commands cannot write their output: a pipe its reader closed
//! (`telepy-server openapi | head`) is a quiet success; output that really cannot be written (`/dev/full`, a full
//! disk) is a failure with the reason. Neither is a Rust panic.
#![cfg(unix)]

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

fn openapi() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_telepy-server"));
    cmd.arg("openapi");
    cmd
}

#[test]
fn a_pipe_closed_by_its_reader_is_a_quiet_success() {
    // 讀端在啟動前就關掉，第一次寫就一定失敗。/ The read end is closed before the start, so the first write fails.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = openapi().stdout(Stdio::from(writer)).stderr(Stdio::piped()).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr, "", "nothing said");
    assert_eq!(out.status.code(), Some(0), "{:?}", out.status);
}

#[test]
fn output_that_cannot_be_written_is_a_failure_with_the_reason() {
    // RLIMIT_FSIZE = 0、忽略 SIGXFSZ：寫檔回 EFBIG，跟 `/dev/full` 一樣是寫入錯誤（macOS 沒有 `/dev/full`）。
    // RLIMIT_FSIZE = 0 with SIGXFSZ ignored: writes get EFBIG, a write error like `/dev/full`'s (macOS lacks one).
    let tmp = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(tmp.path().join("full")).unwrap();
    let mut cmd = openapi();
    cmd.stdout(Stdio::from(file)).stderr(Stdio::piped());
    // SAFETY: between fork and exec only async-signal-safe calls (setrlimit, signal) run.
    unsafe {
        cmd.pre_exec(|| {
            // 硬上限也設 0：只降不升，受限的機器上也設得成。/ The hard limit goes to 0 too: lowering only, so it works under a limited hard limit.
            let limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            Ok(())
        });
    }
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "no panic: {stderr}");
    assert!(stderr.contains("could not write the output"), "says why: {stderr}");
    assert_eq!(out.status.code(), Some(1), "{stderr}");
}
