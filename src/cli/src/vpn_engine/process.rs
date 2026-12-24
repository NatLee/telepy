//! 跑指令（`run_cmd`）、看程序在不在（`alive` / `pid_alive`，各平台一份）、找出並結束本機 SOCKS port 上留下的 `ssh -D`。
//! Running commands (`run_cmd`), whether a process lives (`alive` / `pid_alive`, one per platform), finding and ending a leftover `ssh -D` on the local SOCKS port.

use super::*;

/// 這個程序還在不在（root 對誰都能 `kill(pid, 0)`）。/ Whether a process still exists.
#[cfg(not(unix))]
pub(super) fn alive(_: u32) -> bool {
    // Windows 上引擎就在 `telepy vpn` 自己裡面，沒有另一個要顧的程序。/ On Windows the engine runs inside `telepy vpn` itself.
    true
}

#[cfg(unix)]
pub(super) fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    let found = unsafe { libc::kill(pid, 0) } == 0;
    found || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// 啟動這個 VPN 的 `ssh -D` 如果還在（`telepy vpn` 被硬砍了），把它結束：不然它一直佔著 port、裝置那邊也一直看到
/// 一個 SSH 連線。只動在那個 127.0.0.1 port 上聽、而且是 ssh 的程序。
/// End the `ssh -D` this VPN used if it is still there (`telepy vpn` was killed): it would hold the port and keep an SSH
/// session open on the device. Only a process that is ssh and listens on that 127.0.0.1 port.
pub(super) fn end_socks_ssh(socks: SocketAddr) {
    let Some((pid, name)) = socks_owner(socks) else { return };
    if name != "ssh" {
        return;
    }
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    #[cfg(windows)]
    let _ = run_cmd(&["taskkill".into(), "/PID".into(), pid.to_string(), "/F".into()]);
}

/// 誰在本機的 SOCKS port 上聽：(pid, 程式名稱)。查不到（Linux 不查、指令失敗）= `None`。
/// Who listens on the local SOCKS port: (pid, program name). `None` when it can't be told (never looked up on Linux, or the command failed).
pub(super) fn socks_owner(socks: SocketAddr) -> Option<(u32, String)> {
    if !socks.ip().is_loopback() {
        return None;
    }
    let cmd = vpn::socks_owner_command(os(), socks.port())?;
    let out = command_of(&cmd)?.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    vpn::parse_socks_owner(os(), &String::from_utf8_lossy(&out.stdout))
}

/// 這個 pid 的程序還在不在（記錄檔是不是還有人在用、啟動引擎的 `telepy vpn` 走了沒）。
/// Whether the process with this pid still runs (is a record still in use, is the `telepy vpn` that started the engine gone).
#[cfg(unix)]
pub(super) fn pid_alive(pid: u32) -> bool {
    alive(pid)
}

#[cfg(windows)]
pub(super) fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// argv → 可以跑的指令；空的 argv = None。它自成一組，終端機上按的 Ctrl-C 打不到它：設定或收回網路的指令要做完，要不要停
/// 由引擎決定（[`Stop`]）。以前那一下會把它打死，當成「加路由失敗」，路由其實可能已經加上了，卻沒有人記得要收。
/// An argv as a command that can be run; None for an empty one. It is a group of its own, out of reach of a Ctrl-C on the
/// terminal: a command that sets the network up or puts it back has to finish, and stopping is the engine's decision
/// ([`Stop`]). That key used to kill it, which read as "the route could not be added" while the route could well be
/// there, with nobody left to take it back.
pub(super) fn command_of<S: AsRef<std::ffi::OsStr>>(argv: &[S]) -> Option<std::process::Command> {
    let (program, args) = argv.split_first()?;
    let mut command = std::process::Command::new(program);
    command.args(args);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP);
    Some(command)
}

pub(super) fn run_cmd(cmd: &[String]) -> Result<()> {
    let mut command = command_of(cmd).context(wire_str!("there is no command to run"))?;
    let out = command.output().with_context(|| wire!("cannot run {}", cmd.first().map_or("", String::as_str)))?;
    if !out.status.success() {
        // netsh 把錯誤印在 stdout（而且是系統語言的編碼）。/ netsh prints its errors on stdout (in the system's own encoding).
        let said = if out.stderr.iter().any(|b| !b.is_ascii_whitespace()) { &out.stderr } else { &out.stdout };
        bail!("{}", String::from_utf8_lossy(said).trim());
    }
    Ok(())
}

/// 加路由。Windows 上網卡剛建好的頭一兩秒系統可能還沒認得它，所以失敗就再試幾次（要收工了就不試）。
/// Add a route. On Windows the system may not know a brand-new adapter for a second or two, so a failure is retried a few times (not once asked to stop).
pub(super) fn run_cmd_settled(cmd: &[String], stop: &Stop) -> Result<()> {
    let tries = if cfg!(windows) { 10 } else { 1 };
    let mut last = run_cmd(cmd);
    for _ in 1..tries {
        if last.is_ok() || stop.asked() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
        last = run_cmd(cmd);
    }
    last
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_ctrl_c_on_the_terminal_does_not_reach_our_commands() {
        // 終端機把 Ctrl-C 送給前景那一組；自成一組的收不到。/ The terminal sends Ctrl-C to the group in front; one of its own is out of reach.
        let mut child = command_of(&["sleep", "30"]).unwrap().spawn().unwrap();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let group = unsafe { libc::getpgid(pid) };
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(group, pid);
    }
}
