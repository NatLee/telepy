//! VPN 的本機 SOCKS：收工的旗標、`ssh -D` 的啟動與重連、`--carrier` 的本機轉接、裝置 sshd 的轉送限制探測。
//! The VPN's local SOCKS: the stop flags, starting and reconnecting `ssh -D`, the `--carrier` bridge, and probing the
//! device sshd's forwarding limits.

use super::*;

/// Ctrl-C / SIGTERM 之後收工（不讓 telepy 先走，等引擎把設定收回）。/ Set by Ctrl-C / SIGTERM: stop after the engine undid its setup.
pub(super) static VPN_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
pub(super) extern "C" fn vpn_on_stop(_: libc::c_int) {
    VPN_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn vpn_stopping() -> bool {
    VPN_STOP.load(std::sync::atomic::Ordering::SeqCst)
}

/// 這條 VPN 的連線在 Telepy 被結束了（即時 session 頁的「結束」、失去權限）：停下來，不重連。只有 `telepy vpn` 自己
/// 的程序會設；特權那一半在另一個程序時，它經 `VPN_STOP` 的那幾條路（關掉的管子、`vpn_link`）知道。
/// This VPN's connection was ended in Telepy (End on the Live sessions page, access lost): stop, don't reconnect. Only
/// set in `telepy vpn`'s own process; a privileged half in another process learns it the way it learns `VPN_STOP` (the
/// closed pipe, `vpn_link`).
/// 0 = 沒有；不然是要用的結束碼（`vpn::EXIT_ENDED` / `vpn::EXIT_NOT_ALLOWED`）。/ 0 = not ended; otherwise the exit code to use.
pub(super) static VPN_ENDED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub(crate) fn vpn_ended() -> bool {
    VPN_ENDED.load(std::sync::atomic::Ordering::SeqCst) != 0
}

/// 引擎要收工了：顧 SSH 的那一邊不要再重連。/ The engine is stopping: the side keeping SSH up must not reconnect.
pub(crate) fn vpn_stop_now() {
    VPN_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// 收工開始：馬上在畫面上說，並讓那一行一直動，直到都收好（Windows 上要好幾秒）。給腳本的格式不多印這一行；終端機不吃控制碼
/// 時印成普通的一行。再按 Ctrl-C 也不理，要收完。/ The stop begins: say so on screen at once and keep that line moving until everything is put back
/// (several seconds on Windows). The script format gets no extra line; a terminal that takes no control codes gets a plain one.
/// Pressing Ctrl-C again changes nothing: the clean-up has to finish.
pub(crate) fn vpn_closing() -> Option<ui::Spinner> {
    // 單元測試也會走到這裡：不讓整個測試程式從此不理 Ctrl-C。/ Unit tests come through here too: the test program itself must keep listening to Ctrl-C.
    if !cfg!(test) {
        crate::signals::finish_first();
    }
    let said = ts!("Stopping the VPN and putting this computer's network back");
    let line = ui::spin(said, std::time::Duration::ZERO, Some(std::time::Duration::from_secs(3)));
    if line.is_none() && ui::human_err() {
        ui::tell(color::DIM, &format!("{said}…"));
    }
    line
}

/// Linux：telepy 被硬停（kill -9）時這個子程序跟著結束，不留一條連到裝置的線。
/// Linux: the child ends with a killed telepy, so no line to the device is left behind.
pub(crate) fn dies_with_us(c: &mut Command) {
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::process::CommandExt;
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = c;
}

/// Windows：子程序放進一個「這個 telepy 結束就全部結束」的 job（kill-on-close）。Windows 沒有 Linux 的父程序死亡訊號，
/// 被硬殺（工作管理員、`Stop-Process -Force`）的 telepy 收不了尾，它的 `ssh -D` 以前會一直開著 SOCKS port；job 的
/// handle 是這個程序開的，程序一結束系統就關掉它，裡面的程序跟著結束。其他系統什麼都不做（Linux 見
/// [`dies_with_us`]）。/ Windows: the child goes into a job that ends everything in it when this telepy ends
/// (kill-on-close). Windows has no parent-death signal like Linux, and a hard-killed telepy (Task Manager,
/// `Stop-Process -Force`) cannot clean up, so its `ssh -D` used to keep the SOCKS port open; the job's handle belongs
/// to this process, the system closes it when the process ends, and what is in the job ends with it. A no-op
/// elsewhere (Linux: [`dies_with_us`]).
pub(super) fn tie_to_us(child: &std::process::Child) {
    #[cfg(windows)]
    tie_handle_to_us(std::os::windows::io::AsRawHandle::as_raw_handle(child));
    #[cfg(not(windows))]
    let _ = child;
}

/// 同上，給自己拿著子程序把手的（`handle` 在呼叫期間要開著）。/ The same, for who holds the child's handle itself (`handle` has to stay open during the call).
#[cfg(windows)]
pub(crate) fn tie_handle_to_us(handle: std::os::windows::io::RawHandle) {
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| {
        // SAFETY: a new unnamed job with default security; the limit struct is zeroed, its flag set, and passed with
        // its exact size. The handle is kept for the life of the process on purpose (closing it is what ends the job).
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return 0;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
            if SetInformationJobObject(h, JobObjectExtendedLimitInformation, std::ptr::from_ref(&info).cast(), size) == 0 {
                return 0;
            }
            h as usize
        }
    });
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // SAFETY: both handles are live: the job's for the whole process, the child's is the caller's to keep open.
    let tied = job != 0 && unsafe { AssignProcessToJobObject(job as windows_sys::Win32::Foundation::HANDLE, handle as windows_sys::Win32::Foundation::HANDLE) } != 0;
    if !tied && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        ui::over_spinner(|| eoutln!("{}", ui::stamped(ts!("  Could not tie ssh to telepy (Windows job object): if telepy is killed, end the ssh it started yourself."))));
    }
}

/// `--carrier` 的本機轉接：特權那一半連到 127.0.0.1 的這個 port、先送 32 位元組的通行碼（存在只有這個帳號讀得到的
/// 檔案），這裡再開一條 SSH 在裝置上找並啟動 carrier 的 agent，兩邊對接。引擎一次只用一條、斷了會再連；每條連線
/// 各有自己的 thread（[`agent_bridge_conn`]），所以一條卡住的 ssh 擋不住下一條。
/// The `--carrier` bridge: the privileged half connects to this 127.0.0.1 port and sends the 32-byte token first (kept
/// in a file only this account can read); then another SSH session finds and starts the carrier's agent on the device,
/// and the two are joined. The engine uses one at a time and reconnects when it drops; each connection has a thread of
/// its own ([`agent_bridge_conn`]), so a stuck ssh cannot hold up the next one.
pub(super) fn agent_bridge(make: impl Fn() -> Command + Send + Sync + 'static, no_tcp: bool) -> Result<(u16, PathBuf, Vec<u8>)> {
    use rand::RngCore;
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let mut token = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut token);
    let dir = creds::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("vpn-agent-{}.token", std::process::id()));
    {
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create(true).truncate(true);
        // Windows：設定目錄在使用者自己的 %APPDATA% 底下，本來就只有這個帳號（與管理員）讀得到。
        // Windows: the config directory is under the user's own %APPDATA%, readable by this account (and administrators) only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        let mut f = open.open(&path).context(ts!("writing the carrier bridge's token"))?;
        f.write_all(&token)?;
    }
    let expected = token.clone();
    if let Err(e) = std::thread::Builder::new().name("carrier-bridge".into()).spawn(move || serve_agent_bridge(listener, expected, make, no_tcp)) {
        let _ = std::fs::remove_file(&path);
        return Err(anyhow!(tr!("starting the carrier bridge: {e}")));
    }
    Ok((port, path, token))
}

/// 這個指令結束前要收尾（VPN 的路由與 DNS、代理、特權那一半、VPN 服務；在這台電腦上的加入：票要取消、放 token 的暫存
/// 資料夾要刪；更新：換到一半的檔，而且 sudo 不放行時送發行版的那條管子會被關掉）：寫進關掉的管子（`| tee` 那一頭走了）
/// 不該讓它被 SIGPIPE 結束。加入腳本自己也是這樣（`join_install.sh` 的 `put`）：沒人讀了，做到一半的照樣做完。
/// Whether this command must clean up before it ends (the VPN's routes and DNS, the proxy, the privileged half, the VPN
/// service; a join on this computer: a ticket to cancel, the temporary folder that holds the token to remove; an update:
/// a swap half done; and a sudo that said no closes the pipe the release goes through): a write into a closed pipe (the
/// far end of `| tee` left) must not end it by SIGPIPE. The join script keeps the same rule (`put` in
/// `join_install.sh`): with nobody reading, what was begun is still finished.
#[cfg(unix)]
pub(crate) fn keeps_running_on_closed_pipes(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Vpn(_) | Cmd::Proxy(_) | Cmd::VpnHelper(_) | Cmd::VpnServiceHelper(_) | Cmd::Update(_) | Cmd::UpdateHelper(_) => true,
        Cmd::Join(a) => a.here(),
        Cmd::Rejoin(a) => a.here,
        _ => false,
    }
}

/// 同時在驗通行碼的連線最多幾條；再多的直接關掉（通行碼要在 5 秒內送到，正常只有引擎那一條）。
/// At most this many connections checking their token at once; more are closed at once (the token is due within 5 s,
/// and normally only the engine's one is there).
const BRIDGE_PENDING_MAX: usize = 8;

/// 正在用的那條轉接：它的 socket、它的 ssh，以及叫它收工的鈴。下一條連線（引擎已經放棄這條）用 [`BridgeLink::end`]
/// 把它整個收掉，不靠它的 pump 自己發現：ssh 不讀 stdin 時往它寫的 pump 會一直卡在寫入，Windows 上別的 thread 關掉
/// socket 也叫不醒卡在讀取的那一個。
/// The bridge connection in use: its socket, its ssh, and the bell that ends it. The next connection (the engine gave
/// up on this one) ends it whole with [`BridgeLink::end`] instead of waiting for its pumps to notice: a pump writing to
/// an ssh that reads no stdin stays stuck in the write, and on Windows closing the socket from another thread does not
/// wake a read blocked on it.
pub(crate) struct BridgeLink {
    /// 接受的順序：較舊的不能取代較新的。/ The order of acceptance: an older one never replaces a newer one.
    pub(crate) seq: u64,
    pub(crate) sock: std::net::TcpStream,
    pub(crate) child: std::sync::Arc<std::sync::Mutex<std::process::Child>>,
    pub(crate) done: std::sync::mpsc::Sender<()>,
}

impl BridgeLink {
    fn end(&self) {
        let _ = self.child.locked().kill();
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
        let _ = self.done.send(());
    }
}

/// 轉接的各條連線共用的：正在用的那條、還在驗通行碼的條數、carrier 這次打過招呼沒有（打過的話，之後開場前就結束
/// 的都當作斷線——暫時的失敗，再試——不再替裝置說「沒有」）。
/// What the bridge's connections share: the one in use, how many are still checking their token, and whether the
/// carrier has greeted during this VPN (once it has, an ssh ending before the opening is a dropped link — a passing
/// failure, tried again — never answered for as "none").
#[derive(Default)]
pub(crate) struct BridgeShared {
    pub(crate) current: std::sync::Mutex<Option<BridgeLink>>,
    pub(crate) pending: std::sync::atomic::AtomicUsize,
    pub(crate) greeted: std::sync::atomic::AtomicBool,
}

/// 轉接的接聽迴圈：每條連線一個 thread。/ The bridge's accept loop: a thread per connection.
pub(crate) fn serve_agent_bridge(listener: std::net::TcpListener, expected: Vec<u8>, make: impl Fn() -> Command + Send + Sync + 'static, no_tcp: bool) {
    use std::sync::atomic::Ordering;
    let expected = std::sync::Arc::new(expected);
    let make = std::sync::Arc::new(make);
    let shared: std::sync::Arc<BridgeShared> = std::sync::Arc::default();
    let mut seq: u64 = 0;
    for conn in listener.incoming() {
        if vpn_stopping() {
            break;
        }
        let Ok(conn) = conn else { continue };
        if shared.pending.load(Ordering::SeqCst) >= BRIDGE_PENDING_MAX {
            continue;
        }
        shared.pending.fetch_add(1, Ordering::SeqCst);
        seq = seq.saturating_add(1);
        let order = seq;
        let (expected, make, mine) = (expected.clone(), make.clone(), shared.clone());
        // 開不出 thread（資源用完）就放掉這條，迴圈照常：不能讓整個轉接倒下。
        // A thread that cannot be started (out of resources) drops this connection and the loop goes on: the bridge must not fall over.
        let started = std::thread::Builder::new().name("carrier-bridge-conn".into()).spawn(move || agent_bridge_conn(order, conn, &expected, &mine, &*make, no_tcp));
        if started.is_err() {
            shared.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// 轉接的一條連線：驗通行碼、開 ssh、兩邊對接，任一邊結束（或被下一條取代）就把整條收掉：結束 ssh、馬上回收它、關掉
/// socket。
/// - 引擎那頭結束就結束 ssh：不靠 ssh 自己在 stdin 關掉後離開（網路卡住時它可能一直不走）。
/// - 新的一條通過通行碼、ssh 也起來了，才取代上一條（[`BridgeLink::end`]）：引擎一次只用一條，新的來了表示它已經
///   放棄舊的。ssh 起不來就只是關掉這條，引擎會再連。
/// - ssh 被結束後馬上回收，不等 pump：共用的主連線（ControlMaster）可能還握著它的 stdout。pump 的 thread 在自己的
///   管子關掉時結束。
///
/// One connection of the bridge: check the token, start ssh, join the two, and when either side ends (or the next
/// connection replaces it) end the whole of it: end ssh, reap it at once, close the socket.
/// - When the engine's side ends ssh is ended too, instead of trusting ssh to leave once its stdin closes (on a stuck
///   network it may never).
/// - A new connection replaces the previous one ([`BridgeLink::end`]) only once its token passed and its ssh started:
///   the engine uses one at a time, so a new one means it gave up on the old. An ssh that cannot start only closes this
///   connection, and the engine connects again.
/// - A killed ssh is reaped at once, not after the pumps: a shared master connection (ControlMaster) may still hold its
///   stdout. The pumps' threads end when their own pipes close.
pub(crate) fn agent_bridge_conn(seq: u64, mut conn: std::net::TcpStream, expected: &[u8], shared: &std::sync::Arc<BridgeShared>, make: &dyn Fn() -> Command, no_tcp: bool) {
    let current = &shared.current;
    use std::io::{Read, Write};
    use std::net::Shutdown;
    let mut got = [0u8; 32];
    let passed = read_within(&mut conn, &mut got, std::time::Duration::from_secs(5)) && got[..] == *expected;
    shared.pending.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if !passed {
        return;
    }
    let _ = conn.set_read_timeout(None);
    let _ = conn.set_nodelay(true);
    let mut cmd = make();
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let Ok(mut child) = cmd.spawn() else { return };
    tie_to_us(&child);
    let (Some(mut cin), Some(mut cout), Some(err), Ok(mut back), Ok(mine), Ok(ctl)) = (child.stdin.take(), child.stdout.take(), child.stderr.take(), conn.try_clone(), conn.try_clone(), conn.try_clone()) else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    let (done, finished) = std::sync::mpsc::channel::<()>();
    // 先放掉 `current` 的鎖再收上一條：`end` 還要拿那條 ssh 的鎖。/ Let `current`'s lock go before ending the previous
    // one: `end` takes that ssh's lock too.
    let link = BridgeLink { seq, sock: mine, child: child.clone(), done: done.clone() };
    let previous = {
        let mut now = current.locked();
        if now.as_ref().is_some_and(|l| l.seq > seq) {
            // 比這條新的已經在用了（這條在半路耽擱了，引擎早就放棄它）：收掉自己。
            // A newer one is already in use (this one was delayed on the way and the engine gave up on it): end this one.
            Err(link)
        } else {
            Ok(now.replace(link))
        }
    };
    match previous {
        Ok(Some(old)) => old.end(),
        Ok(None) => {}
        Err(stale) => {
            stale.end();
            let _ = child.locked().wait();
            return;
        }
    }
    let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(f).is_ok();
    // stderr 的 thread 開不出來時，管子的讀端跟著關掉：ssh 寫 stderr 會失敗，但不會卡住。
    // When the stderr thread cannot start its pipe's read end closes with it: ssh's stderr writes fail instead of blocking.
    spawn(
        "carrier-bridge-err",
        Box::new(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(err).lines().map_while(std::result::Result::ok) {
                if vpn::ssh_stderr_line(&line) == vpn::SshLine::Keep && !line.starts_with("Warning: Permanently added") && !line.starts_with("debug") {
                    ui::over_spinner(|| eoutln!("{}", ui::stamped(&tr!("  carrier: {line}"))));
                }
            }
        }),
    );
    let up_done = done.clone();
    let up = spawn(
        "carrier-bridge-up",
        Box::new(move || {
            pump(&mut conn, &mut cin);
            let _ = up_done.send(());
        }),
    );
    let down_done = done;
    let watched = child.clone();
    let mine = shared.clone();
    // 開場經 `agent::OpeningWatch` 交給引擎：雜訊一行一行馬上交出；sshd 限制了轉送時拿掉「會帶 TCP」；ssh 在開場前
    // 就結束時看結束碼替裝置回答（裝置上的指令跑完了卻沒有 agent 就說 `NONE_LINE`，引擎不再每 2 秒登入一次）。這次
    // VPN 裡 carrier 打過招呼的話，不替它回答：之後開場前就結束的是暫時的失敗，再試。
    // The opening goes to the engine through `agent::OpeningWatch`: noise a line at a time, at once; "carries TCP" taken
    // out when sshd limits forwarding; when ssh ends before the opening its exit code answers for the device (a
    // device-side command that ran to its end with no agent says `NONE_LINE`, and the engine stops logging in every
    // 2 s). Once the carrier greeted during this VPN it is not answered for: a later early end is a passing failure,
    // tried again.
    let down = up
        && spawn(
            "carrier-bridge-down",
            Box::new(move || {
                let mut watch = telepy_carrier::agent::OpeningWatch::new(no_tcp);
                let mut chunk = vec![0u8; 4096];
                let send = |back: &mut std::net::TcpStream, bytes: &[u8]| bytes.is_empty() || back.write_all(bytes).and_then(|_| back.flush()).is_ok();
                let ended = loop {
                    let n = match cout.read(&mut chunk) {
                        Ok(0) | Err(_) => break Some(true),
                        Ok(n) => n,
                    };
                    let out = watch.feed(chunk.get(..n).unwrap_or_default());
                    if watch.greeted() {
                        mine.greeted.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    if !send(&mut back, &out) {
                        break None;
                    }
                    if watch.done() {
                        break Some(false);
                    }
                };
                match ended {
                    Some(true) => {
                        let code = if mine.greeted.load(std::sync::atomic::Ordering::SeqCst) { None } else { exit_code_within(&watched, SSH_EXIT_WAIT) };
                        send(&mut back, &watch.finish(code));
                    }
                    Some(false) => pump(&mut cout, &mut back),
                    None => {}
                }
                let _ = down_done.send(());
            }),
        );
    if down {
        // 任一邊結束，或下一條取代了這條。/ Either side ended, or the next connection replaced this one.
        let _ = finished.recv();
    }
    let _ = child.locked().kill();
    let _ = child.locked().wait();
    let _ = ctl.shutdown(Shutdown::Both);
    let mut now = current.locked();
    if now.as_ref().is_some_and(|l| std::sync::Arc::ptr_eq(&l.child, &child)) {
        *now = None;
    }
}

/// 在 `limit` 之內把 `buf` 讀滿（整體的期限，不是每次讀各算一次：一個位元組一個位元組慢慢送也佔不住）。
/// Fill `buf` within `limit` (one deadline for the whole, not per read: trickling a byte at a time cannot hold on).
pub(crate) fn read_within(conn: &mut std::net::TcpStream, buf: &mut [u8], limit: std::time::Duration) -> bool {
    use std::io::Read;
    let Some(until) = std::time::Instant::now().checked_add(limit) else { return false };
    let mut have: usize = 0;
    while have < buf.len() {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || conn.set_read_timeout(Some(left)).is_err() {
            return false;
        }
        match buf.get_mut(have..).map(|rest| conn.read(rest)) {
            Some(Ok(0)) | Some(Err(_)) | None => return false,
            Some(Ok(n)) => have = have.saturating_add(n),
        }
    }
    // 最後一個位元組也要在期限內到。/ The last byte must also arrive in time.
    std::time::Instant::now() <= until
}

/// ssh 的 stdout 關了之後，等它結束、拿結束碼最多多久。/ After ssh's stdout closed, how long to wait for it to exit with its code.
const SSH_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// 等這個 ssh 結束（最多 `wait`），回它的結束碼；被訊號結束、等不到、或被別人回收了都是 `None`。不一直握著鎖：
/// 下一條連線的 [`BridgeLink::end`] 也要拿它。
/// Wait (at most `wait`) for this ssh to exit and give its exit code; ended by a signal, not exited in time or reaped by
/// someone else is `None`. The lock is not held throughout: the next connection's [`BridgeLink::end`] takes it too.
fn exit_code_within(child: &std::sync::Mutex<std::process::Child>, wait: std::time::Duration) -> Option<i32> {
    let until = std::time::Instant::now().checked_add(wait)?;
    loop {
        match child.locked().try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) => {}
            Err(_) => return None,
        }
        if std::time::Instant::now() >= until {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// 讀到多少就馬上寫多少。不用 `std::io::copy`：它在 Linux 用 splice，socket 到 pipe 會把資料留著等下一筆才送出，
/// 一個 ping 要等到下一個 ping 才到裝置。/ Write whatever was read, at once. Not `std::io::copy`: on Linux it splices, and a
/// socket-to-pipe splice holds data until more arrives, so one ping only reached the device with the next one.
fn pump(from: &mut impl std::io::Read, to: &mut impl std::io::Write) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if to.write_all(buf.get(..n).unwrap_or_default()).and_then(|_| to.flush()).is_err() {
                    return;
                }
            }
        }
    }
}

/// ssh 對轉送說過什麼：還不知道、准了、被 sshd 的設定擋了（`AllowTcpForwarding` / `PermitOpen`）。
/// What ssh said about forwarding: not known yet, allowed, or held back by sshd's settings (`AllowTcpForwarding` / `PermitOpen`).
static FORWARDING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(FORWARDING_UNKNOWN);
const FORWARDING_UNKNOWN: u8 = 0;
const FORWARDING_OPEN: u8 = 1;
const FORWARDING_LIMITED: u8 = 2;
/// 正在探測（`forwarding_limited`）。/ The probe (`forwarding_limited`) is running.
static PROBING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 裝置的 sshd 有沒有限制 TCP 轉送。經 `ssh -D` 請裝置連它自己的 127.0.0.1:1（幾乎一定沒人聽）：sshd 在連之前先看
/// 規則，所以「拒絕」= 有限制（`AllowTcpForwarding` 關了，或 `PermitOpen` 只准某些目的地），「連不上」或「連上了」=
/// 沒有限制。看不出來的時候當作有限制：那就照以前的方式，讓 sshd 管每一條。
/// carrier 開的 TCP 連線不經 sshd 的轉送，那些規則管不到；有限制時 TCP 就留在 sshd 的轉送上，尊重它。
/// Whether the device's sshd limits TCP forwarding. Through `ssh -D` the device is asked to reach its own 127.0.0.1:1
/// (almost never listened on): sshd checks its rules before connecting, so a refusal = limited (`AllowTcpForwarding`
/// off, or `PermitOpen` allowing some destinations only), and a failed or a successful connection = not limited.
/// When it can't be told it counts as limited: then everything goes as before, every connection under sshd's rules.
/// TCP connections the carrier opens do not go through sshd's forwarding and those rules can't reach them; when there
/// are limits, TCP stays on sshd's forwarding, which honours them.
/// 要收工了（`stopping`）就不等：Ctrl-C 同時也停掉了 ssh，問不到答案不代表有限制，所以是 `None`。
/// No waiting once asked to stop (`stopping`): Ctrl-C ended ssh as well, and no answer then says nothing about limits, hence `None`.
pub(super) fn forwarding_limited(socks_port: u16, stopping: impl Fn() -> bool) -> Option<bool> {
    PROBING.store(true, std::sync::atomic::Ordering::SeqCst);
    let limited = probe_forwarding(socks_port, &stopping);
    // ssh 印那一行比探測結束晚一點：等一下再把開關放掉。/ ssh prints its line a little after the probe ends: wait before letting the switch go.
    for _ in 0..6 {
        if stopping() {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    PROBING.store(false, std::sync::atomic::Ordering::SeqCst);
    Some(limited)
}

fn probe_forwarding(socks_port: u16, stopping: impl Fn() -> bool) -> bool {
    use std::io::{Read, Write};
    use std::sync::atomic::Ordering;
    let answered = (|| -> Option<bool> {
        let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], socks_port)), std::time::Duration::from_secs(5)).ok()?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(10))).ok()?;
        s.write_all(&[5, 1, 0]).ok()?;
        let mut hello = [0u8; 2];
        s.read_exact(&mut hello).ok()?;
        s.write_all(&vpn::socks5_connect(std::net::Ipv4Addr::LOCALHOST, 1)).ok()?;
        let mut head = [0u8; 4];
        // 回了成功 = 准了；關掉 = 看 ssh 說什麼。/ A success = allowed; closed = see what ssh said.
        Some(s.read_exact(&mut head).is_ok() && head.get(1) == Some(&0))
    })();
    if answered == Some(true) {
        return false;
    }
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(3) && !stopping() {
        match FORWARDING.load(Ordering::SeqCst) {
            FORWARDING_OPEN => return false,
            FORWARDING_LIMITED => return true,
            _ => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    true
}

/// 這個 `telepy vpn` 的 `ssh -D` 連續說了多久「帶滿了」（`vpn::FullSpell`）。/ For how long this `telepy vpn`'s `ssh -D` has kept saying it is full (`vpn::FullSpell`).
static SSH_FULL: std::sync::Mutex<vpn::FullSpell> = std::sync::Mutex::new(vpn::FullSpell::new());

/// 開一條 `ssh -D`，等它的 SOCKS port 能連（最多 30 秒）。/ Start one `ssh -D` and wait until its SOCKS port answers.
pub(super) fn start_socks(mut cmd: Command, port: u16) -> std::result::Result<std::process::Child, String> {
    let mut ssh = cmd.stderr(std::process::Stdio::piped()).spawn().map_err(|e| tr!("cannot run ssh (is OpenSSH installed?): {e}"))?;
    tie_to_us(&ssh);
    // ssh 每條連不上的轉送都印一行（程式已經收到「連線被拒」，VPN 也說了）；裝置不准轉送要說清楚。
    // ssh prints a line per refused forward (the program got "connection refused" and the VPN said so); a device that
    // forbids forwarding is spelled out.
    if let Some(err) = ssh.stderr.take() {
        std::thread::spawn(move || {
            use std::io::BufRead;
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            // 每次重連 ssh 都會再印一次；整個 `telepy vpn` 只說一次。/ ssh prints it again on every reconnect; one `telepy vpn` says it once.
            static SAID_PQ: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            static SAID_FULL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            static SAID_DEVICE_FULL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            for line in std::io::BufReader::new(err).lines().map_while(std::result::Result::ok) {
                // 裝置連不上目的地 = sshd 准了這個轉送（拒絕是在連之前）。/ The device failed to connect = sshd allowed the forward (a refusal comes before connecting).
                if line.contains("open failed: connect failed:") {
                    let _ = FORWARDING.compare_exchange(FORWARDING_UNKNOWN, FORWARDING_OPEN, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst);
                }
                match vpn::ssh_stderr_line(&line) {
                    // 收工時 ssh 臨終的話（`Broken pipe`…）不說：是我們要它停的。/ An ssh's last words (`Broken pipe`…) while stopping are not said: it was asked to end.
                    vpn::SshLine::Keep if vpn_stopping() => {}
                    vpn::SshLine::Keep => ui::over_spinner(|| eoutln!("{}", ui::stamped(&line))),
                    vpn::SshLine::Drop => {}
                    vpn::SshLine::NoForwarding => {
                        FORWARDING.store(FORWARDING_LIMITED, std::sync::atomic::Ordering::SeqCst);
                        // 探測自己引起的拒絕不說：那是在問規則，不是哪條連線被拒。/ Not for the refusal the probe itself caused: that was a question about the rules, not a connection refused.
                        if !PROBING.load(std::sync::atomic::Ordering::SeqCst) && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                            ui::tell(color::PLAIN, ts!("The device's sshd refused to forward a connection: AllowTcpForwarding is off for this account, or PermitOpen doesn't list that destination. Its sshd_config decides."));
                        }
                    }
                    vpn::SshLine::NoPostQuantum => {
                        if !SAID_PQ.swap(true, std::sync::atomic::Ordering::Relaxed) {
                            ui::tell(color::PLAIN, &lang::wire::said(vpn::NO_POST_QUANTUM_NOTE));
                        }
                    }
                    // ssh 帶滿時每秒印一行；一分鐘說一次就好。連續滿多久另外記著：一直不好的話 `keep_socks` 會重開它。
                    // ssh prints this every second while it is full; once a minute is enough. How long it has stayed full
                    // is kept as well: `keep_socks` starts it again when it does not recover.
                    vpn::SshLine::TooManyOpen => {
                        let now = std::time::Instant::now();
                        if let Ok(mut spell) = SSH_FULL.lock() {
                            spell.said(now);
                        }
                        let Ok(mut said) = SAID_FULL.lock() else { continue };
                        if said.is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_secs(60)) {
                            *said = Some(now);
                            ui::tell(color::PLAIN, &lang::wire::said(vpn::SSH_FULL_NOTE));
                        }
                    }
                    vpn::SshLine::DeviceFull => {
                        let now = std::time::Instant::now();
                        let Ok(mut said) = SAID_DEVICE_FULL.lock() else { continue };
                        if said.is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_secs(60)) {
                            *said = Some(now);
                            ui::tell(color::PLAIN, &lang::wire::said(vpn::DEVICE_FULL_NOTE));
                        }
                    }
                }
            }
        });
    }
    let started = std::time::Instant::now();
    loop {
        if let Ok(Some(status)) = ssh.try_wait() {
            return Err(tr!("ssh ended ({status})"));
        }
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(ssh);
        }
        if started.elapsed() > std::time::Duration::from_secs(30) || vpn_stopping() {
            let _ = ssh.kill();
            let _ = ssh.wait();
            return Err(ts!("no answer within 30 seconds").into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// 請一個 ssh 結束，等它走。先好好說（SIGTERM：它會把自己的 ProxyCommand / 跳板一起收掉），2 秒還在才硬停——直接硬停
/// 的話，那些子程序是自己發現管子斷了才走，還會各印一行 `Broken pipe`。Windows 沒有這種訊號，直接停。
/// Ask an ssh to end and wait for it. Politely first (SIGTERM: it takes its own ProxyCommand / jump with it), by
/// force only when it is still there after 2 s — killed outright, those children leave only once they find their
/// pipe broken, each printing a `Broken pipe` line. Windows has no such signal: it is stopped at once.
fn end_ssh(ssh: &mut std::process::Child) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(ssh.id()) {
        // SAFETY: 只是送訊號給我們自己啟動、還沒收回的子程序。/ A signal to a child we started and have not reaped.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        for _ in 0..20 {
            if !matches!(ssh.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    let _ = ssh.kill();
    let _ = ssh.wait();
}

/// 顧著 `ssh -D`：斷了就隔 1、2、4…最多 30 秒重連，直到收工。/ Keep `ssh -D` up: reconnect after 1, 2, 4… ≤ 30 s until stopping.
/// 斷線若是有人在 Telepy 結束了這條連線（`ended` 回傳要說的那句），就不重連：說是誰、讓整個 VPN 收工——不然「結束」
/// 按下去一秒後它又連回來，等於沒按。
/// When the drop is someone ending this connection in Telepy (`ended` returns the sentence to say) there is no
/// reconnect: say who and stop the whole VPN — otherwise it was back a second after End was pressed, as if nobody had.
/// `life` = 這條 ssh 什麼時候啟動、什麼時候連上；`ended(啟動, 連上, 發現它斷的時刻)` 去問 Telepy。問是在另一條執行緒
/// 上問的：網路卡住時 Ctrl-C 不必等它，超過 `ASK_LIMIT` 沒答案就當一般斷線。
/// `life` = when this ssh was started and when it was connected; `ended(started, connected, when its end was noticed)`
/// asks Telepy. It asks on another thread: with a stuck network Ctrl-C does not wait for it, and no answer within
/// `ASK_LIMIT` is an ordinary drop.
pub(super) type AskEnded = std::sync::Arc<dyn Fn(std::time::Instant, std::time::Instant, std::time::Instant) -> Option<vpn::EndedBy> + Send + Sync>;

pub(super) fn keep_socks(mut ssh: std::process::Child, life: (std::time::Instant, std::time::Instant), make: impl Fn() -> Command, port: u16, tunnel: &str, ended: AskEnded) {
    const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);
    let (mut spawned, mut ready) = life;
    let pause = |secs: u64| {
        for _ in 0..secs.saturating_mul(10) {
            if vpn_stopping() {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    };
    loop {
        // `None` = 是我們自己把它停掉的（帶滿了一直沒好），不是斷線。/ `None` = we stopped it ourselves (it stayed full), not a drop.
        let status = loop {
            if vpn_stopping() {
                end_ssh(&mut ssh);
                return;
            }
            match ssh.try_wait() {
                Ok(Some(s)) if s.success() => break Some(None),
                Ok(Some(s)) => break Some(Some(s.to_string())),
                Ok(None) => {}
                Err(e) => break Some(Some(e.to_string())),
            }
            // 帶滿了 30 秒還沒好：它留著的是對方一直不關的連線，只有重開才放得掉（`vpn::FullSpell`）。
            // Full for 30 seconds on end: what it holds are connections whose other end never closes, and only starting
            // it again lets them go (`vpn::FullSpell`).
            if SSH_FULL.lock().is_ok_and(|spell| spell.restart_due(std::time::Instant::now())) {
                ui::tell(color::PLAIN, &lang::wire::said(vpn::SSH_RESTART_NOTE));
                end_ssh(&mut ssh);
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        };
        if let Ok(mut spell) = SSH_FULL.lock() {
            spell.clear();
        }
        // 自己重開的不必問 Telepy「是不是被結束的」，直接再開。/ Our own restart needs no question to Telepy about an end: start it again.
        if let Some(status) = status {
            // Ctrl-C 也會讓 ssh 結束：先看是不是在收工。/ Ctrl-C ends ssh too: check for stopping first.
            let dropped = std::time::Instant::now();
            if !pause(1) {
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            {
                let ended = ended.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(ended(spawned, ready, dropped));
                });
            }
            let asked = std::time::Instant::now();
            let answer = loop {
                match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok(v) => break v,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if vpn_stopping() => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if asked.elapsed() > ASK_LIMIT => break None,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            };
            if vpn_stopping() {
                return;
            }
            if let Some(by) = answer {
                ui::tell(color::WARN, &by.note);
                ui::tell(color::DIM, &vpn::ended_hint(by.code));
                VPN_ENDED.store(by.code, std::sync::atomic::Ordering::SeqCst);
                vpn_stop_now();
                return;
            }
            ui::tell(color::PLAIN, &match status {
                Some(why) => tr!("The SSH connection to {tunnel} ended ({why}); reconnecting…"),
                None => tr!("The SSH connection to {tunnel} ended; reconnecting…"),
            });
        }
        let mut attempt = 0;
        ssh = loop {
            spawned = std::time::Instant::now();
            match start_socks(make(), port) {
                Ok(s) => {
                    ui::tell(color::PLAIN, &tr!("Reconnected to {tunnel}."));
                    ready = std::time::Instant::now();
                    break s;
                }
                Err(e) => {
                    let wait = vpn::reconnect_delay(attempt);
                    attempt = attempt.saturating_add(1);
                    if vpn_stopping() {
                        return;
                    }
                    ui::tell(color::PLAIN, &tr!("  not yet ({e}); trying again in {wait} s"));
                    if !pause(wait) {
                        return;
                    }
                }
            }
        };
    }
}

/// 等 sudo 跑的引擎結束；收工時請它收好：把它的標準輸入關掉（`--stop-stdin`），30 秒後還在就硬停。SIGTERM 也送，
/// 但只是多一層：sudo 不轉送同一個程序群組送來的訊號，所以 Ctrl-C 漏接時它以前救不了，telepy 就卡著等。
/// Wait for the engine under sudo; when stopping, ask it to finish by closing its standard input (`--stop-stdin`),
/// force after 30 s. SIGTERM is sent too, but only as an extra: sudo does not pass on a signal sent from its own
/// process group, so it never rescued a missed Ctrl-C and telepy sat waiting.
#[cfg(unix)]
pub(super) fn wait_engine(helper: &mut std::process::Child) -> Result<i32> {
    loop {
        if let Some(status) = helper.try_wait()? {
            return Ok(status.code().unwrap_or(1));
        }
        if vpn_stopping() {
            drop(helper.stdin.take());
            if let Ok(pid) = libc::pid_t::try_from(helper.id()) {
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
            for _ in 0..300 {
                if let Some(status) = helper.try_wait()? {
                    return Ok(status.code().unwrap_or(0));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = helper.kill();
            let _ = helper.wait();
            return Ok(1);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_ends_the_forwarding_probe_without_a_verdict() {
        // ssh 被 Ctrl-C 一起停掉的樣子：連得上，馬上斷。/ What an ssh ended by the same Ctrl-C looks like: it connects and drops at once.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || drop(listener.accept()));
        let started = std::time::Instant::now();
        assert_eq!(forwarding_limited(port, || true), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }
}
