//! 系統的 ssh：登入、把裝置的 SFTP 接到我們這裡。登入時它是終端機的前景程式（問密碼、指紋，Ctrl+C 只到它那裡），SFTP
//! 一回答，終端機就收回來：之後的 Ctrl+C 只到 telepy，ssh 還活著，裝置上的暫存檔才清得掉。
//!
//! 不讓 ssh「不理會 SIGINT」：那樣在密碼提示按 Ctrl+C 它不會停，而是把空的密碼送出去，變成一次登入失敗（實測）。
//!
//! The system's ssh: it signs in and connects the device's SFTP to us. While signing in it is the terminal's foreground
//! program (it asks for passwords and fingerprints, and Ctrl+C reaches only it); once SFTP answers the terminal is taken
//! back: from then on Ctrl+C reaches only telepy, ssh lives, and the temporary files on the device can still be removed.
//!
//! ssh is not started with SIGINT ignored: at a password prompt Ctrl+C would not stop it, it would send an empty
//! password and count as a failed sign-in (measured).

use std::future::Future;
use std::io::Read;
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{ready, Context, Poll};
use std::time::{Duration, Instant};

use russh_sftp::client::error::Error;
use russh_sftp::client::{Config, RawSftpSession};
use russh_sftp::protocol::Version;
use telepy_carrier::Locked;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

use crate::picture;

/// 還沒開始傳就結束了：為什麼。/ It ended before the copy began: why.
#[derive(Debug)]
pub enum Ended {
    /// 登入了，但裝置沒有 SFTP。/ Signed in, but the device has no SFTP.
    NoSftp,
    /// 在 ssh 問問題的時候按了 Ctrl+C。/ Ctrl+C while ssh was asking.
    Interrupted,
    /// ssh 自己失敗（連不上、登不進去）：它已經說過為什麼；沒說的話 `silent`。/ ssh itself failed (unreachable, refused): it said why, unless `silent`.
    Failed { code: i32, silent: bool },
    /// 回答的不是 SFTP（登入時的設定檔印了字）。/ The answer was not SFTP (a start-up file that prints).
    Garbled,
    CannotRun(std::io::Error),
}

/// 沒有設定 SFTP 的裝置，ssh 說的那一句（結束碼 255，跟登入失敗一樣，只能靠它分）。/ What ssh says for a device without
/// SFTP (its exit code is 255, the same as a refused sign-in, so this is what tells them apart).
const REFUSED: &[u8] = b"subsystem request failed";

/// ssh 的 stderr：到了就印（密碼錯了那一句要在下一個提示之前），只有 [`REFUSED`] 那一行收起來。
/// ssh's stderr: printed as it comes ("Permission denied" belongs before the next prompt); only the [`REFUSED`] line is kept back.
#[derive(Default)]
struct Stderr {
    /// 還不知道是不是 [`REFUSED`] 的那幾個字，或還沒收完的一行。/ What may still become [`REFUSED`], or a line not finished yet.
    held: Vec<u8>,
    /// 這一行已經印了一部分。/ Part of this line is printed already.
    begun: bool,
    refused: bool,
    said: bool,
}

impl Stderr {
    /// 收進這些，回現在該印的。`whole` = 只印整行（進度畫在畫面上的時候）。/ Takes these in, returns what to print now. `whole` = whole lines only (while the progress is on screen).
    fn feed(&mut self, bytes: &[u8], whole: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            self.held.extend_from_slice(piece);
            let ended = self.held.ends_with(b"\n");
            let may_be = !self.begun && (self.held.starts_with(REFUSED) || REFUSED.starts_with(&self.held));
            if ended {
                if may_be && self.held.starts_with(REFUSED) {
                    self.refused = true;
                } else {
                    out.extend_from_slice(&self.held);
                }
                self.held.clear();
                self.begun = false;
            } else if !may_be && !whole {
                out.append(&mut self.held);
                self.begun = true;
            }
        }
        self.said |= !out.is_empty();
        out
    }

    /// 結束了：剩下的。/ The end: what is left.
    fn rest(&mut self) -> Vec<u8> {
        let rest = std::mem::take(&mut self.held);
        if rest.starts_with(REFUSED) {
            self.refused = true;
            return Vec::new();
        }
        self.said |= !rest.is_empty();
        rest
    }
}

/// 終端機的前景。/ Who is in front on the terminal.
#[cfg(unix)]
pub struct Front {
    tty: std::fs::File,
    ours: libc::pid_t,
    /// 借給了哪一組（ssh）。/ The group it is lent to (ssh).
    lent: Option<libc::pid_t>,
    mode: libc::termios,
}

#[cfg(unix)]
impl Front {
    /// 這個程式的終端機，而且現在是我們在前面。/ This program's terminal, and we are the one in front now.
    pub fn ours() -> Option<Front> {
        use std::os::fd::AsRawFd;
        let tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
        // SAFETY: plain calls on a descriptor we own; all-zero is a valid value for the C struct.
        unsafe {
            let ours = libc::getpgrp();
            let mut mode: libc::termios = std::mem::zeroed();
            (libc::tcgetpgrp(tty.as_raw_fd()) == ours && libc::tcgetattr(tty.as_raw_fd(), &mut mode) == 0).then_some(Front { tty, ours, lent: None, mode })
        }
    }

    fn give(&self, group: libc::pid_t) {
        use std::os::fd::AsRawFd;
        put_in_front(self.tty.as_raw_fd(), group);
    }

    fn is_ours(&self) -> bool {
        use std::os::fd::AsRawFd;
        // SAFETY: a plain call on a descriptor we own.
        unsafe { libc::tcgetpgrp(self.tty.as_raw_fd()) == self.ours }
    }

    /// 收回來；已經在別人手上（我們停住的時候 shell 拿走了）就不搶。/ Take it back, unless somebody else has it by now (the shell took it while we were stopped).
    fn take_back(&self) -> bool {
        use std::os::fd::AsRawFd;
        // SAFETY: plain calls; signal 0 only asks whether the group is there.
        let others = unsafe {
            let now = libc::tcgetpgrp(self.tty.as_raw_fd());
            let there = now > 0 && (libc::kill(now.saturating_neg(), 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM));
            there && now != self.ours && self.lent != Some(now)
        };
        if !others {
            self.give(self.ours);
        }
        !others
    }
}

/// 不管怎麼結束，終端機都交還，模式也照原樣（ssh 在問密碼時被硬停掉的話，回顯是關著的）。
/// However it ends the terminal comes back, in the mode it was in (an ssh killed at a password prompt leaves the echo off).
#[cfg(unix)]
impl Drop for Front {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        if !self.take_back() {
            return;
        }
        let _stays = Background::calls();
        // SAFETY: `mode` was read from this same terminal.
        unsafe {
            libc::tcsetattr(self.tty.as_raw_fd(), libc::TCSADRAIN, &self.mode);
        }
    }
}

/// Windows 的主控台沒有前景，只有模式：ssh 在問密碼時跟著我們一起結束的話，回顯是關著的，照原樣放回去。
/// A Windows console has no foreground, only a mode: an ssh that ends with us at a password prompt leaves the echo off, so it is put back as it was.
#[cfg(windows)]
pub struct Front {
    mode: u32,
}

#[cfg(windows)]
impl Front {
    pub fn ours() -> Option<Front> {
        use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE};
        let mut mode = 0;
        // SAFETY: plain calls; a handle that is no console is an error, nothing more.
        (unsafe { GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut mode) } != 0).then_some(Front { mode })
    }
}

#[cfg(windows)]
impl Drop for Front {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::{GetStdHandle, SetConsoleMode, STD_INPUT_HANDLE};
        // SAFETY: `mode` was read from this same console.
        unsafe {
            SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.mode);
        }
    }
}

/// 不在前景時動終端機會收到 SIGTTOU（預設整個停住）：拿著它的期間先擋著。/ Touching the terminal from the background
/// brings SIGTTOU (which stops the program by default): held off while this lives.
#[cfg(unix)]
pub struct Background(libc::sigset_t);

#[cfg(unix)]
impl Background {
    pub fn calls() -> Background {
        // SAFETY: the sets are filled in before they are read.
        unsafe {
            let (mut set, mut old): (libc::sigset_t, libc::sigset_t) = (std::mem::zeroed(), std::mem::zeroed());
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTTOU);
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
            Background(old)
        }
    }
}

#[cfg(unix)]
impl Drop for Background {
    fn drop(&mut self) {
        // SAFETY: puts back the mask `calls` read.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.0, std::ptr::null_mut());
        }
    }
}

/// 只用 fork 之後也能叫的函式。/ Only calls that are allowed after a fork as well.
#[cfg(unix)]
fn put_in_front(tty: i32, group: libc::pid_t) {
    let _stays = Background::calls();
    // SAFETY: a plain call; a descriptor or group that is gone is an error, nothing more.
    unsafe {
        libc::tcsetpgrp(tty, group);
    }
}

/// 能不能自己連：有終端機但不在前景（`telepy scp … &`）時，ssh 沒辦法借到它來問問題，就照舊交給 `scp`。
/// Whether we may connect ourselves: with a terminal we are not in front of (`telepy scp … &`) ssh could not be lent it to ask on; that is left to `scp` as before.
pub fn may_ask() -> bool {
    #[cfg(unix)]
    {
        std::fs::File::open("/dev/tty").is_err() || Front::ours().is_some()
    }
    // 別的 ssh（Git 附的）沒有地方問。/ Another ssh (Git's) has nowhere to ask.
    #[cfg(windows)]
    {
        super::pipes::windows_own()
    }
    #[cfg(not(any(unix, windows)))]
    true
}

/// ssh 那個程式：做完、被停掉，都從這裡收。/ The ssh program: ended from here, whether done or stopped.
#[derive(Default)]
pub struct Life {
    /// 它的 process group（Windows：它的 id）。/ Its process group (Windows: its id).
    group: Mutex<Option<u32>>,
    front: Mutex<Option<Front>>,
    /// 請它結束了：之後它抱怨的（ProxyCommand 先走，它道別時管子已經斷了）是我們造成的，不印。/ Asked to end: what it
    /// complains about from then on (its ProxyCommand went first, so its goodbye finds a broken pipe) is our doing, and not printed.
    ended: AtomicBool,
    /// 還沒啟動就要結束了：不必再啟動。/ The end came before the start: it is not to be started any more.
    called_off: AtomicBool,
}

impl Life {
    /// 啟動它：自己一組，有終端機的話借給它（`front`）。記好之前都鎖著：這一刻來的訊號（[`Life::end`]）會等到有東西可以結束，
    /// 不然 ssh 會被丟在那裡繼續問密碼，終端機停在不顯示打字的樣子。已經請它結束的就不啟動了（`None`）。
    /// Start it: in a group of its own, lent the terminal (`front`) if there is one. Locked until that is written down: a signal that comes
    /// at this moment ([`Life::end`]) waits until there is something to end, or ssh would be left behind asking for its password, on
    /// a terminal that no longer shows what is typed. Once asked to end it is not started at all (`None`).
    fn start(&self, mut ssh: Command, front: Option<Front>) -> std::io::Result<Option<tokio::process::Child>> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;
            let tty = front.as_ref().map(|f| f.tty.as_raw_fd());
            // SAFETY: only calls that are allowed between fork and exec.
            unsafe {
                ssh.pre_exec(move || {
                    libc::setpgid(0, 0);
                    if let Some(tty) = tty {
                        put_in_front(tty, libc::getpid());
                    }
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // 自己一組：Ctrl+C 不會到它那裡。/ A group of its own: Ctrl+C does not reach it.
            ssh.creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP);
        }
        let (mut group, mut lent) = (self.group.locked(), self.front.locked());
        if self.called_off.load(Ordering::SeqCst) {
            return Ok(None);
        }
        *lent = front;
        // `spawn` 之後那個 `Command` 就丟掉了，stderr 寫的那一頭只剩 ssh 拿著。/ The `Command` goes right after `spawn`, so only ssh holds the writing end of its stderr.
        let child = match tokio::process::Command::from(ssh).kill_on_drop(true).spawn() {
            Ok(child) => child,
            Err(e) => {
                *lent = None;
                return Err(e);
            }
        };
        *group = child.id();
        #[cfg(unix)]
        if let Some(front) = lent.as_mut() {
            front.lent = child.id().and_then(|id| i32::try_from(id).ok());
        }
        #[cfg(windows)]
        if let Some(handle) = child.raw_handle() {
            crate::cmd::tie_handle_to_us(handle);
        }
        Ok(Some(child))
    }

    /// 請它結束：先好好說（在問密碼的話它會把回顯打開），終端機收回來。/ Ask it to end: politely (at a password prompt it turns the echo back on), and take the terminal back.
    pub fn end(&self) {
        self.called_off.store(true, Ordering::SeqCst);
        #[cfg(unix)]
        if let Some(group) = self.group.locked().take().and_then(|g| i32::try_from(g).ok()) {
            self.ended.store(true, Ordering::SeqCst);
            // 被 Ctrl+Z 停住的要先叫醒，不然收不到。/ One stopped by Ctrl+Z has to go on to take the signal.
            // SAFETY: the group is the one we made for this ssh.
            unsafe {
                libc::kill(group.saturating_neg(), libc::SIGTERM);
                libc::kill(group.saturating_neg(), libc::SIGCONT);
            }
            if self.front.locked().is_some() {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        self.back_in_front();
    }

    /// 是我們請它結束的，不是它自己斷的：收到訊號的那條執行緒正要照那個訊號結束程式，別的執行緒什麼都不說。
    /// We asked it to end, it did not drop by itself: the thread that got the signal is about to end the program by it, and the others say nothing.
    pub fn was_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// 終端機收回來：登入的事做完了。/ Take the terminal back: the signing in is over.
    fn back_in_front(&self) {
        drop(self.front.locked().take());
    }

    /// 在提示按了 Ctrl+Z：ssh 停住了，我們也停（shell 才拿得回終端機）；`fg` 之後把終端機再借給它、叫它繼續。
    /// Ctrl+Z at a prompt: ssh stopped, so we stop as well (or the shell never gets its terminal back); after `fg` it is lent the terminal again and told to go on.
    #[cfg(unix)]
    fn stop_with_it(&self) {
        let Some(group) = self.group.locked().and_then(|g| i32::try_from(g).ok()) else { return };
        let front = self.front.locked();
        let Some(front) = front.as_ref() else { return };
        // SAFETY: `waitid` only looks (WNOHANG, stops only: an exit stays to be waited for); the signals go to our own group and to ssh's.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let id = libc::id_t::try_from(group).unwrap_or_default();
            if libc::waitid(libc::P_PID, id, &mut info, libc::WSTOPPED | libc::WNOHANG) != 0 || info.si_signo != libc::SIGCHLD {
                return;
            }
            front.take_back();
            libc::kill(0, libc::SIGTSTP);
            std::thread::sleep(Duration::from_millis(50));
            if front.is_ours() {
                front.give(group);
            }
            libc::kill(group.saturating_neg(), libc::SIGCONT);
        }
    }
}

/// 管子裡的動靜：什麼時候還有資料在走、斷了沒有；停下來時，還沒送出去的檔案內容就不送了。
/// What goes on in the pipe: when data last moved, and whether it is over; once stopping, the file data still waiting is not sent.
#[derive(Debug)]
pub struct Flow {
    since: Instant,
    /// 最後一次有資料進出（從 `since` 算的毫秒）。/ The last time data went either way (ms since `since`).
    moved: AtomicU64,
    cut: watch::Sender<bool>,
    over: watch::Sender<bool>,
}

impl Default for Flow {
    fn default() -> Flow {
        Flow { since: Instant::now(), moved: AtomicU64::new(0), cut: watch::Sender::new(false), over: watch::Sender::new(false) }
    }
}

impl Flow {
    fn moves(&self) {
        self.moved.store(u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// 多久沒有資料進出了。/ How long nothing has moved.
    pub fn idle(&self) -> Duration {
        self.since.elapsed().saturating_sub(Duration::from_millis(self.moved.load(Ordering::Relaxed)))
    }

    /// 從現在起不再送檔案內容：排在後面的「刪掉暫存檔」才不用等好幾 MB 先送完。/ No file data from now on: the
    /// "remove the temporary file" behind it need not wait for megabytes to go first.
    pub fn cut_data(&self) {
        self.cut.send_replace(true);
    }

    /// 檔案內容又照送。只有前面排著的都走完了才能叫（[`super::far::Far::mend`]）。/ File data is sent again. Only once all that was queued before has gone ([`super::far::Far::mend`]).
    pub fn send_data(&self) {
        self.cut.send_replace(false);
    }

    /// 等到檔案內容又送得出去：上一輪停掉的還在收拾時，新的一輪在這裡等。/ Until file data is sent again: a new round waits here while the one stopped before it is still being put away.
    pub async fn takes_data(&self) {
        let mut cut = self.cut.subscribe();
        let _ = self.ask(async { cut.wait_for(|cut| !*cut).await.map(drop).map_err(|e| Error::IO(e.to_string())) }).await;
    }

    /// 斷了：不會再有回答。/ It is over: no answer comes any more.
    pub fn is_over(&self) -> bool {
        *self.over.borrow()
    }

    /// 送一個請求、等它的回答。每一個都要從這裡走：函式庫在斷線那一刻把還在等的都叫醒，但那之後才送的永遠等不到回答，也不會逾時。
    /// Send a request and wait for its answer. Every one goes through here: the moment the connection drops the library wakes those still waiting, but one sent after that never gets an answer, nor times out.
    pub async fn ask<T>(&self, request: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        let mut over = self.over.subscribe();
        tokio::select! {
            biased;
            answer = request => answer,
            _ = over.wait_for(|over| *over) => Err(Error::IO(std::io::ErrorKind::BrokenPipe.to_string())),
        }
    }
}

/// SFTP 的「寫入」封包。/ SFTP's "write" packet.
const WRITE: u8 = 6;

/// ssh 的 stdin 與 stdout，合成函式庫要的一條。/ ssh's stdin and stdout, as the one stream the library wants.
struct Pipe<R, W> {
    from: R,
    to: W,
    /// 正在送的封包還剩多少。/ What is left of the packet being sent.
    left: usize,
    flow: Arc<Flow>,
}

/// 函式庫不再用它了（讀到看不懂的東西也會）：不會再有回答。/ The library is done with it (it is as well after something it can't read): no answer comes any more.
impl<R, W> Drop for Pipe<R, W> {
    fn drop(&mut self) {
        self.flow.over.send_replace(true);
    }
}

impl<R: AsyncRead + Unpin, W: Unpin> AsyncRead for Pipe<R, W> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let read = ready!(Pin::new(&mut self.from).poll_read(cx, buf));
        if buf.filled().len() > before {
            self.flow.moves();
        } else if buf.remaining() > 0 {
            self.flow.over.send_replace(true);
        }
        Poll::Ready(read)
    }
}

impl<R: Unpin, W: AsyncWrite + Unpin> AsyncWrite for Pipe<R, W> {
    /// 函式庫一次給一整個封包（長度 4 個位元組、種類 1 個，再來是內容），沒寫完的下次從剩下的地方給。
    /// The library hands over one whole packet at a time (four bytes of length, one of kind, then the rest), and what was not taken comes again from there.
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        if self.left == 0 {
            if *self.flow.cut.borrow() && buf.get(4) == Some(&WRITE) {
                return Poll::Ready(Ok(buf.len()));
            }
            self.left = buf.len();
        }
        let n = ready!(Pin::new(&mut self.to).poll_write(cx, buf))?;
        self.left = self.left.saturating_sub(n);
        self.flow.moves();
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.to).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.to).poll_shutdown(cx)
    }
}

/// 接通了的 ssh。/ An ssh that is connected.
pub struct Link {
    child: tokio::process::Child,
    life: Arc<Life>,
}

/// 啟動 `ssh`（參數都給好了），等裝置的 SFTP 回答。問密碼、指紋的時候什麼都不畫。
/// Start `ssh` (its arguments are complete) and wait for the device's SFTP to answer. Nothing is drawn while it may be asking.
pub async fn connect(mut ssh: Command, life: &Arc<Life>, flow: &Arc<Flow>) -> Result<(RawSftpSession, Version, Link), Ended> {
    let (words_from, words_to) = std::io::pipe().map_err(Ended::CannotRun)?;
    ssh.stderr(words_to);
    #[cfg(not(windows))]
    ssh.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    #[cfg(windows)]
    let ours = super::pipes::as_scp_does(&mut ssh).map_err(Ended::CannotRun)?;
    crate::cmd::dies_with_us(&mut ssh);
    let Some(mut child) = life.start(ssh, Front::ours()).map_err(Ended::CannotRun)? else {
        // 程式就要結束了。/ The program is about to end.
        return std::future::pending().await;
    };
    #[cfg(windows)]
    let (to, from) = (tokio::fs::File::from_std(ours.to), tokio::fs::File::from_std(ours.from));
    #[cfg(not(windows))]
    let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
        life.end();
        return Err(Ended::CannotRun(std::io::ErrorKind::BrokenPipe.into()));
    };
    let words = Arc::new(Mutex::new(Stderr::default()));
    let relayed = relay(words_from, words.clone(), life.clone());
    // 一個請求沒有時限：慢的上傳光排隊就要很久，斷線由 ssh 判斷。/ No time limit per request: on a slow upload the queue alone takes long, and ssh decides when a connection is dead.
    let raw = RawSftpSession::new_with_config(Pipe { from, to, left: 0, flow: flow.clone() }, Config { request_timeout_secs: u64::MAX, ..Config::default() });
    let answer = {
        let asked = flow.ask(raw.init());
        tokio::pin!(asked);
        let mut look = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                answer = &mut asked => break answer,
                _ = look.tick() => {
                    #[cfg(unix)]
                    life.stop_with_it();
                }
            }
        }
    };
    if let Ok(version) = answer {
        life.back_in_front();
        return Ok((raw, version, Link { child, life: life.clone() }));
    }
    drop(raw);
    let status = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    if life.was_ended() {
        // 程式就要結束了。/ The program is about to end.
        std::future::pending::<()>().await;
    }
    life.back_in_front();
    let Ok(Ok(status)) = status else {
        life.end();
        return Err(Ended::Garbled);
    };
    *life.group.locked() = None;
    let _ = tokio::time::timeout(Duration::from_secs(1), relayed).await;
    let words = words.locked();
    #[cfg(unix)]
    if std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGINT) {
        return Err(Ended::Interrupted);
    }
    Err(match status.code() {
        _ if words.refused => Ended::NoSftp,
        Some(127) => Ended::NoSftp,
        code => Ended::Failed { code: code.unwrap_or(255), silent: !words.said },
    })
}

/// 一到就轉出去：自己的執行緒擋在 read 上，醒得最快。回傳的那個 = 轉完了。/ Passed on at once: a thread of its own, waiting in `read`, wakes the soonest. What it returns resolves when it is over.
fn relay(mut from: std::io::PipeReader, words: Arc<Mutex<Stderr>>, life: Arc<Life>) -> tokio::sync::oneshot::Receiver<()> {
    let (over, relayed) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        // 登入時我們不在前景：終端機設了 tostop 的話，印字會讓整個 telepy 停住。/ While ssh signs in we are in the background: with the terminal's tostop on, printing would stop all of telepy.
        #[cfg(unix)]
        let _stays = Background::calls();
        let mut buf = [0u8; 4096];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let out = words.locked().feed(buf.get(..n).unwrap_or_default(), picture::on());
            say(&out, &life);
        }
        let out = words.locked().rest();
        say(&out, &life);
        let _ = over.send(());
    });
    relayed
}

fn say(out: &[u8], life: &Life) {
    if !out.is_empty() && !life.was_ended() {
        picture::over(|err| {
            let _ = err.write_all(crate::ui::apart().as_bytes()).and_then(|()| err.write_all(out));
        });
    }
}

impl Link {
    /// 傳完了：SFTP 關掉後 ssh 自己會走；不走就請它走。回它的結束碼。/ Done: with SFTP closed ssh leaves by itself, and is asked to when it does not. Returns its exit code.
    pub async fn close(mut self) -> Option<i32> {
        let left = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        match left {
            Ok(status) => {
                *self.life.group.locked() = None;
                status.ok().and_then(|s| s.code())
            }
            Err(_) => {
                self.life.end();
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 正在啟動的那一刻被要求結束：等它啟動好就結束它，不會丟下它。已經要求過的就不再啟動。
    /// Asked to end while it is being started: it is ended as soon as it runs, not left behind. Asked already, it is not started.
    #[cfg(unix)]
    #[tokio::test]
    async fn one_being_started_is_ended_as_well() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        let ((mut hears, tells), (waits, mut lets_go)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
        let mut slow = Command::new("sleep");
        slow.arg("30");
        // 跑起來之前說一聲，等另一條執行緒看過有沒有鎖著。/ Says so before it runs, and waits until the other thread has looked whether it is locked.
        // SAFETY: only calls that are allowed between fork and exec.
        unsafe {
            slow.pre_exec(move || {
                libc::write(tells.as_raw_fd(), b"!".as_ptr().cast(), 1);
                libc::poll(&mut libc::pollfd { fd: waits.as_raw_fd(), events: libc::POLLIN, revents: 0 }, 1, 20_000);
                Ok(())
            });
        }
        let life = Arc::new(Life::default());
        let asked = std::thread::spawn({
            let life = life.clone();
            move || {
                hears.read_exact(&mut [0]).unwrap();
                let locked = life.group.try_lock().is_err();
                lets_go.write_all(b"!").unwrap();
                life.end();
                locked
            }
        });
        let mut child = life.start(slow, None).unwrap().unwrap();
        assert!(asked.join().unwrap(), "it is started without a lock");
        let ended = tokio::time::timeout(Duration::from_secs(20), child.wait()).await.unwrap().unwrap();
        assert_eq!(ended.signal(), Some(libc::SIGTERM));
        assert!(life.start(Command::new("sleep"), None).unwrap().is_none());
    }

    /// 停下來之後：檔案內容不送了，其他的（刪暫存檔）照送；送到一半的封包還是要送完，不然後面的就讀錯位置。收拾好了，之後的又照送。
    /// Once stopping: no more file data, everything else (removing the temporary file) goes; a packet already begun is finished, or what follows would be read out of step. Put away, what comes later is sent again.
    #[tokio::test]
    async fn once_cut_only_the_file_data_is_left_out() {
        use tokio::io::AsyncWriteExt;
        let packet = |kind: u8, len: u8| {
            let mut p = vec![0, 0, 0, len, kind];
            p.resize(usize::from(len) + 4, kind);
            p
        };
        let (ours, mut theirs) = tokio::io::duplex(8);
        let flow = Arc::new(Flow::default());
        let mut pipe = Pipe { from: tokio::io::empty(), to: ours, left: 0, flow: flow.clone() };
        let again = flow.clone();
        let sends = tokio::spawn(async move {
            // 8 個位元組的管子：這一個送到一半就停住。/ An eight-byte pipe: this one stops halfway.
            pipe.write_all(&packet(WRITE, 20)).await.unwrap();
            pipe.write_all(&packet(WRITE, 30)).await.unwrap();
            pipe.write_all(&packet(13, 10)).await.unwrap();
            again.send_data();
            pipe.write_all(&packet(WRITE, 5)).await.unwrap();
            pipe.shutdown().await.unwrap();
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        flow.cut_data();
        let mut got = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut theirs, &mut got).await.unwrap();
        sends.await.unwrap();
        assert_eq!(got.iter().filter(|b| **b == WRITE).count(), 20 + 5);
        assert_eq!((got.len(), got.get(24..28), got.get(38..42)), (24 + 14 + 9, Some(&[0, 0, 0, 10][..]), Some(&[0, 0, 0, 5][..])));
    }

    /// 斷線之後才送的請求也有個結束。/ A request sent after the connection dropped ends as well.
    #[tokio::test]
    async fn nothing_waits_for_an_answer_once_it_is_over() {
        let flow = Arc::new(Flow::default());
        assert_eq!(flow.ask(async { Ok(7) }).await.ok(), Some(7));
        let (ours, theirs) = tokio::io::duplex(64);
        let mut pipe = Pipe { from: ours, to: tokio::io::sink(), left: 0, flow: flow.clone() };
        let waits = tokio::spawn({
            let flow = flow.clone();
            async move { flow.ask(std::future::pending::<Result<(), Error>>()).await.is_err() }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waits.is_finished());
        drop(theirs);
        assert_eq!(tokio::io::AsyncReadExt::read(&mut pipe, &mut [0; 8]).await.unwrap(), 0);
        assert!(waits.await.unwrap());
        assert!(flow.ask(std::future::pending::<Result<(), Error>>()).await.is_err());
        // 已經拿到的回答還是算數。/ An answer that did come still counts.
        assert_eq!(flow.ask(async { Ok(7) }).await.ok(), Some(7));
    }

    #[test]
    fn only_the_line_about_sftp_is_kept_back() {
        let run = |pieces: &[&str], whole: bool| {
            let mut s = Stderr::default();
            let mut out: Vec<String> = pieces.iter().map(|p| String::from_utf8(s.feed(p.as_bytes(), whole)).unwrap()).collect();
            out.push(String::from_utf8(s.rest()).unwrap());
            (out, s.refused, s.said)
        };
        // 一到就印，不等換行。/ Printed as it comes, without waiting for the line's end.
        assert_eq!(run(&["Permission denied, ", "please try again.\n"], false), (vec!["Permission denied, ".into(), "please try again.\n".into(), String::new()], false, true));
        // 開頭像的先留著，知道不是就補印。/ One that begins alike waits, and is printed once it turns out to be another.
        assert_eq!(run(&["sub", "marine\n"], false), (vec![String::new(), "submarine\n".into(), String::new()], false, true));
        assert_eq!(run(&["subsystem requ", "est failed on channel 0\r\n"], false), (vec![String::new(), String::new(), String::new()], true, false));
        assert_eq!(run(&["subsystem request failed on channel 0"], false), (vec![String::new(), String::new()], true, false));
        assert_eq!(run(&["a\nb", "c\n"], true), (vec!["a\n".into(), "bc\n".into(), String::new()], false, true));
        assert_eq!(run(&["x subsystem request failed\n"], false).1, false);
    }
}
