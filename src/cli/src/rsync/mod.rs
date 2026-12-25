//! `telepy rsync` 在終端機上：傳檔的還是系統的 rsync，telepy 讀它說的數字，畫一個跟 `telepy scp` 一樣的總進度。什麼時候畫、什麼時候
//! 照舊直接變成 rsync，在 `args.rs`（[`asked`]）與 `cmd/ssh.rs`。
//!
//! rsync 跟 telepy 在同一個前景群組：它的 ssh 自己在終端機上問密碼。收拾的是 rsync（沒傳完的暫存檔、它的 ssh）：telepy 被叫停就轉告它，
//! 等它走了才說話。它講到傳檔之前什麼都不畫：那之前 ssh 可能正在問密碼。它與它的 ssh 說的話過了 [`says::tame`] 才到終端機（stderr 的走 [`says::complaints`]）。結束碼一直是 rsync 的。
//!
//! `telepy rsync` on a terminal: the system's rsync still does the copying, telepy reads its numbers and draws one overall
//! progress as `telepy scp` does. When it does, and when it becomes rsync as before: `args.rs` ([`asked`]) and `cmd/ssh.rs`.
//!
//! rsync is in the same foreground group as telepy: its ssh asks for passwords on the terminal by itself. rsync is the one
//! that cleans up (the unfinished temporary file, its ssh): telepy passes on that it was told to stop, and speaks once rsync
//! is gone. Nothing is drawn before it speaks of the copy: until then its ssh may be asking for a password. What it and its
//! ssh say reaches the terminal through [`says::tame`] ([`says::complaints`] for stderr). The exit code is always rsync's.
//!
//! - `args.rs`：參數 / the arguments
//! - `says.rs`：讀 rsync 說的話 / reading what rsync says

mod args;
mod says;

use std::io::{Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use telepy_carrier::Locked;

pub use self::args::{argv, asked, remotes, Asked};
pub use self::says::Kind;
use self::says::Far;
use crate::cmd::size_and_time;
use crate::lang::noun;
use crate::picture::{self, Picture, DRAW_AFTER, TWO_LINES_MIN};
use crate::signals;
use crate::ui::{self, Mark};
use crate::xfer::link::Front;
use crate::xfer::screen::details;
use crate::color;

/// rsync 走了之後，最多再等它的輸出這麼久：它的 ssh 開了共用連線的話，那個還握著管子。
/// How long its output is waited for once rsync is gone: an ssh of its that became the master of a shared connection still holds the pipe.
const AFTER_IT: Duration = Duration::from_secs(1);
/// rsync 是被訊號叫停的（它的 `RERR_SIGNAL`；openrsync 也用這個數字）。/ rsync was stopped by a signal (its `RERR_SIGNAL`; openrsync uses the same number).
const BY_A_SIGNAL: i32 = 20;

/// 這台電腦的 rsync 是哪一種；沒有、或認不得 = `None`。/ Which rsync this computer has; `None` for none, or one not known.
pub fn installed() -> Option<Kind> {
    let said = Command::new("rsync").arg("--version").stdin(Stdio::null()).output().ok()?;
    says::kind(&String::from_utf8_lossy(&said.stdout))
}

struct Screen {
    label: String,
    far: Mutex<Far>,
}

impl Screen {
    fn drawn(&self, at: Instant, frame: usize, cols: usize, rows: usize, colour: bool) -> Vec<String> {
        let room = cols.saturating_sub(1).max(1);
        let far = self.far.locked();
        let mut lines = vec![ui::headed("rsync", frame, room, colour, |room| match far.line_for(&self.label, at) {
            Some(shown) => shown.line(room, colour),
            None => color::paint(colour, color::DIM, &ui::clip(&format!("{}…", self.label), room.saturating_sub(2))),
        })];
        let (count, now) = far.second();
        if rows >= TWO_LINES_MIN && !far.is_only() && !(count.is_empty() && now.is_empty()) {
            lines.push(color::paint(colour, color::DIM, &details(&count, &now, room)));
        }
        lines
    }
}

impl Picture for Screen {
    fn lines(&self, frame: usize, cols: usize, rows: usize, colour: bool) -> Vec<String> {
        let at = Instant::now();
        if self.far.locked().since(at).is_none_or(|since| since < DRAW_AFTER) { Vec::new() } else { self.drawn(at, frame, cols, rows, colour) }
    }
}

/// 跑 rsync，畫進度，說結果；回它的結束碼。/ Run rsync, draw the progress, say how it went; returns its exit code.
pub fn run(kind: Kind, asked: Asked, argv: &[String]) -> Result<i32> {
    ui::speak_apart();
    let mut rsync = Command::new("rsync");
    rsync.args(says::options(kind, asked.wants)).args(argv).stdout(Stdio::piped()).stderr(Stdio::piped());
    // 它的 ssh 在問密碼時跟著大家一起結束的話，不一定來得及把回顯開回來。
    // An ssh of its that ends with everybody else at a password prompt may not get to turn the echo on again.
    let _front = Front::ours();
    let screen = Arc::new(Screen { label: asked.label, far: Mutex::new(Far::new(kind, asked.wants, asked.only)) });
    let stopped = Arc::new(AtomicBool::new(false));
    // `None` = 還沒起來，或已經走了（它的號碼不能再用）。/ `None` = not started yet, or gone (and its number must not be used any more).
    let child = Arc::new(Mutex::new(None::<std::process::Child>));
    {
        let (child, stopped) = (child.clone(), stopped.clone());
        signals::watch(move |_| {
            stopped.store(true, Ordering::SeqCst);
            picture::abandon();
            // 被叫停的是 telepy；rsync 收到了沒有，從訊號看不出來：終端機的 Ctrl+C 整個前景群組都收到，`kill -INT` 只有 telepy。
            // 所以一律轉告。它已經收到的話就是再聽一次，收拾還是一次（量過：2.6.9 到 3.5.0 與 openrsync 都以 20 結束）。
            // It is telepy that was told to stop; whether rsync heard it too, the signal doesn't say: the terminal's Ctrl+C
            // reaches the whole foreground group, a `kill -INT` telepy alone. So it is always passed on. Where rsync heard it
            // already it hears it once more, and still cleans up once (measured: 2.6.9 to 3.5.0 and openrsync all end with 20).
            ask_to_end(child.locked().as_ref().map(std::process::Child::id));
        });
    }
    // 先聽訊號，再讓 rsync 起來，而且起來與記下它在同一把鎖裡：先起來的話，中間那一下來的訊號照預設讓 telepy 當場死掉，rsync 沒人管，繼續傳。
    // 鎖著的時候來的，等到記好了才轉告；在那之前就來了的，不必起來了。
    // Listening comes first, then rsync, started and recorded under one lock: started first, a signal in the moment between
    // took telepy by its default, at once, and rsync, with nobody to tell it, went on copying. One that comes while the lock
    // is held is passed on once the child is recorded; after one that came before, there is nothing to start.
    let (out, err) = {
        let mut held = child.locked();
        if stopped.load(Ordering::SeqCst) {
            ui::say(Mark::Off, &tr!("Stopped. Copied so far: {}. Run it again to go on from there.", ui::count(0, noun::FILE)));
            return Ok(BY_A_SIGNAL);
        }
        let mut started = rsync.spawn().map_err(|_| anyhow!(ts!("cannot run rsync: is it installed on this computer?")))?;
        let pipes = (started.stdout.take(), started.stderr.take());
        *held = Some(started);
        pipes
    };
    let (tell, told) = mpsc::channel::<()>();
    let hush = stopped.clone();
    let of_screen = screen.clone();
    read_all(out, tell.clone(), move |bytes| {
        let print = {
            let mut far = of_screen.far.locked();
            match bytes {
                Some(bytes) => far.heard(bytes, Instant::now()),
                None => far.over(Instant::now()),
            }
        };
        if !print.is_empty() && !hush.load(Ordering::SeqCst) {
            picture::over(|_| {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(&print).and_then(|()| out.flush());
            });
        }
    });
    let hush = stopped.clone();
    let of_screen = screen.clone();
    let mut partial = Vec::new();
    read_all(err, tell, move |bytes| {
        // 整行才印：半行會跟進度疊在一起。/ Whole lines only: half a one would mix with the progress.
        let whole = match bytes {
            Some(bytes) => {
                partial.extend_from_slice(bytes);
                partial.iter().rposition(|b| *b == b'\n').map_or(0, |at| at.saturating_add(1))
            }
            None => partial.len(),
        };
        let whole: Vec<u8> = partial.drain(..whole).collect();
        let print = says::complaints(&whole, of_screen.far.locked().copying());
        // 停下來之後它與 ssh 抱怨的，是我們要它停的。/ What it and ssh complain about after a stop is what was asked for.
        if !print.is_empty() && !hush.load(Ordering::SeqCst) {
            picture::over(|err| drop(err.write_all(ui::apart().as_bytes()).and_then(|()| err.write_all(&print))));
        }
    });
    let ended = picture::during(&*screen, || {
        let ended = wait_for(&child, &stopped);
        // 兩條都說完就關上（`Disconnected`）。/ Closed once both said all they had (`Disconnected`).
        let _ = told.recv_timeout(AFTER_IT);
        ended
    });
    let code = code_of(ended?);
    let took = screen.far.locked().since(Instant::now()).unwrap_or_default();
    let far = screen.far.locked();
    // 說的跟著 rsync 的結果走，不跟著我們被要求了什麼。它說是被訊號叫停的（20）就是停了，我們自己那一聲還沒聽到也一樣：終端機的 Ctrl+C
    // 它直接收到，openrsync 馬上就走。它以 0 結束就是做完了，叫停的那一聲來得太晚也一樣。
    // What is said follows what rsync did, not what was asked of us. Its 20 means a signal stopped it, also when our own notice
    // has not come yet: the terminal's Ctrl+C reaches it directly, and openrsync leaves at once. Its 0 means it is done, also
    // when the stop came too late for it.
    if code == BY_A_SIGNAL || (code != 0 && stopped.load(Ordering::SeqCst)) {
        ui::say(Mark::Off, &tr!("Stopped. Copied so far: {}. Run it again to go on from there.", ui::count(usize::try_from(far.copied).unwrap_or(usize::MAX), noun::FILE)));
    } else if code == 0 {
        ui::say_by(Mark::Ok, "rsync", &result(&asked.from, &asked.to, &far, took));
    }
    Ok(code)
}

/// 結果那一句；沒有檔案要傳也是一種結果。/ The sentence for how it went; no file to copy is a result as well.
fn result(from: &str, to: &str, far: &Far, took: Duration) -> String {
    match usize::try_from(far.copied).unwrap_or(usize::MAX) {
        // 有別的東西變了（連結、權限）：只說做完了。/ Something else changed (links, permissions): just that it is done.
        0 if far.more_than_folders => format!("{from} → {to}"),
        0 => tr!("{from} → {to} (nothing had to be copied)"),
        1 if far.is_only() => tr!("{from} → {to} ({size})", size = size_and_time(far.bytes(), took)),
        n => tr!("{from} → {to} ({files}, {size})", files = ui::count(n, noun::FILE), size = size_and_time(far.bytes(), took)),
    }
}

/// 在自己的執行緒讀到底，每次讀到的交給 `hears`，最後給它 `None`；`tell` 跟著結束。
/// Read to the end on a thread of its own; `hears` gets what each read brought, and `None` at the end; `tell` ends with it.
fn read_all(from: Option<impl Read + Send + 'static>, tell: mpsc::Sender<()>, mut hears: impl FnMut(Option<&[u8]>) + Send + 'static) {
    std::thread::spawn(move || {
        let _done = tell;
        let Some(mut from) = from else { return };
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match from.read(&mut buf) {
                Ok(n) if n > 0 => hears(Some(buf.get(..n).unwrap_or_default())),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => return hears(None),
            }
        }
    });
}

/// 等它走。被叫停之後它還在收拾的話，說一聲。/ Wait until it is gone; when it takes a while to clean up after a stop, say so.
fn wait_for(child: &Mutex<Option<std::process::Child>>, stopped: &AtomicBool) -> std::io::Result<ExitStatus> {
    let mut stopping = None;
    loop {
        {
            let mut held = child.locked();
            let ended = match held.as_mut() {
                Some(child) => child.try_wait().transpose(),
                None => Some(Err(std::io::ErrorKind::NotFound.into())),
            };
            if let Some(ended) = ended {
                *held = None;
                return ended;
            }
        }
        if stopping.is_none() && stopped.load(Ordering::SeqCst) {
            stopping = Some(ui::spin(ts!("Stopping"), Duration::from_millis(500), None));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 請它結束，它會收拾。/ Ask it to end; it cleans up.
fn ask_to_end(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        // SAFETY: the child is not waited for yet, so the number is still its own.
        unsafe {
            libc::kill(pid, libc::SIGTERM);
            libc::kill(pid, libc::SIGCONT);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

fn code_of(ended: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&ended) {
        return signal.saturating_add(128);
    }
    ended.code().unwrap_or(1)
}
