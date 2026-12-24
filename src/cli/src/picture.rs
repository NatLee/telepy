//! 傳檔的畫面怎麼畫、怎麼擦（`telepy scp`、`telepy rsync`）：一行總進度，常常再加一行細節。畫在 stderr，做完擦掉。
//!
//! 兩行要擦，就得往上移一行，而終端機變窄時會不會把畫好的行折起來，每種都不一樣，也問不出來（`cli-picker.md`）。所以
//! **只有確定沒有折過才往上擦**；不確定就等寬度停下來，從游標那一行往下重畫。最多留下一份舊的進度，不會擦到別人的字。
//! 在背景時（`Ctrl+Z` 再 `bg`）什麼都不畫、不擦。
//!
//! How the picture of a copy is drawn and wiped (`telepy scp`, `telepy rsync`): one line of overall progress, often with
//! one more of details. Drawn on stderr, wiped at the end.
//!
//! Wiping two lines means going up one, and whether a terminal that got narrower folds what is drawn differs from one to
//! the next, with no way to ask (`cli-picker.md`). So **it goes up only when nothing can have been folded**; otherwise it
//! waits until the width stays put and draws again from the cursor's line down. At most one old copy of the progress is
//! left behind, and nobody else's text is ever wiped. In the background (`Ctrl+Z`, then `bg`) nothing is drawn or wiped.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use telepy_carrier::Locked;

use crate::color::{self, Stream};
use crate::{table, ui};

const FRAME: Duration = Duration::from_millis(80);
/// 開始之後多久才畫（快的事不閃一下）；由 [`Picture::lines`] 自己看。/ How long after the beginning anything is drawn (quick things don't flicker); up to [`Picture::lines`].
pub const DRAW_AFTER: Duration = Duration::from_millis(350);
/// 寬度停多久才算停下來了。/ How long the width has to stay put.
const STEADY: Duration = Duration::from_millis(200);
/// 視窗比這矮就只畫一行。/ A window shorter than this gets one line.
pub const TWO_LINES_MIN: usize = 4;

/// 畫的是什麼。/ What is drawn.
pub trait Picture: Sync {
    /// 第 `frame` 格在 `cols`×`rows` 的視窗裡的樣子；空的 = 還沒有東西可畫。每一行都要比 `cols` 窄。
    /// Frame number `frame` in a window of `cols`×`rows`; empty = nothing to draw yet. Every line has to be narrower than `cols`.
    fn lines(&self, frame: usize, cols: usize, rows: usize, colour: bool) -> Vec<String>;
}

/// 畫面上現在有什麼。/ What is on screen now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drawn {
    lines: usize,
    /// 最寬的那一行。/ The widest line.
    widest: usize,
}

static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);
/// 等人打字的那一行（`telepy sftp`）：別的字印完之後照這樣畫回來。/ The line somebody is typing on (`telepy sftp`): drawn again like this once other text is printed.
static PROMPT: Mutex<Option<String>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);
/// 收工了：之後不再畫。/ Over: nothing is drawn after this.
static HALT: AtomicBool = AtomicBool::new(false);
/// 停住過又繼續：shell 在這中間印了東西，游標已經不在我們畫的地方，不能再往上擦。/ Stopped and gone on meanwhile: the shell printed in between, the cursor is no longer where we drew, and nothing above may be wiped any more.
static AWAY: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// 畫面上有會重畫的東西嗎（進度、等人打字的那一行）：插進去的字要一整行一整行來。/ Whether something that is drawn again is on screen (the progress, the line being typed on): what goes in between has to come in whole lines.
pub fn on() -> bool {
    ON.load(Ordering::SeqCst) || PROMPT.locked().is_some()
}

/// 畫等人打字的那一行；`None` = 打完了，之後的字照常印。`first` 印在它前面（整行整行的）。
/// Draw the line somebody types on; `None` = it is over, and what follows is printed as usual. `first` is printed before it (whole lines).
pub fn prompt(first: &str, line: Option<String>) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(first.as_bytes());
    let _ = err.write_all(line.as_deref().unwrap_or_default().as_bytes());
    let _ = err.flush();
    *PROMPT.locked() = line;
}

/// 擦掉畫好的，回到它的開頭；折過（或不確定）就只擦游標那一行以下。/ Wipe what is drawn and return to its start; folded (or not sure) means only from the cursor's line down.
fn wipe(drawn: Drawn, cols: usize, away: bool) -> String {
    match drawn.lines.saturating_sub(1) {
        up if up > 0 && drawn.widest < cols && !away => format!("\r\x1b[{up}A\x1b[J"),
        _ => "\r\x1b[J".to_string(),
    }
}

fn wipe_now(err: &mut impl Write) {
    let drawn = DRAWN.locked().take();
    let away = AWAY.get().is_some_and(|away| away.swap(false, Ordering::SeqCst));
    if let Some(drawn) = drawn.filter(|_| ui::in_front()) {
        let _ = err.write_all(wipe(drawn, size().0, away).as_bytes());
    }
}

/// 往 stderr 印東西：先擦掉進度（或等人打字的那一行），印完它會在下面畫回來。/ Print on stderr: the progress (or the line being typed on) is wiped first and drawn again below.
pub fn over(print: impl FnOnce(&mut dyn Write)) {
    ui::over_spinner(|| {
        let mut err = std::io::stderr().lock();
        wipe_now(&mut err);
        let prompt = PROMPT.locked().clone().filter(|_| ui::in_front());
        if prompt.is_some() {
            let _ = err.write_all(b"\r\x1b[J");
        }
        print(&mut err);
        let _ = err.write_all(prompt.unwrap_or_default().as_bytes());
        let _ = err.flush();
    });
}

/// 停下來了：擦掉，之後不再畫。/ Stopped: wiped, and nothing is drawn after it.
pub fn abandon() {
    let mut err = std::io::stderr().lock();
    HALT.store(true, Ordering::SeqCst);
    wipe_now(&mut err);
    let _ = err.flush();
}

/// 終端機的欄數與列數。量不到（序列埠、沒給大小的容器）就當作 80 欄、只有一列高：只畫一行，從不往上移。
/// The terminal's columns and rows. Where it can't be told (a serial line, a container given no size) it is taken as 80 columns and one row high: one line, never going up.
fn size() -> (usize, usize) {
    terminal_size::terminal_size_of(std::io::stderr()).map(|(w, h)| (usize::from(w.0), usize::from(h.0))).filter(|(w, _)| *w > 0).unwrap_or((80, 1))
}

/// 跑 `work`，同時畫 `picture`；不是能畫的終端機就只跑。/ Run `work` while `picture` is drawn; without a terminal to draw on it just runs.
pub fn during<T>(picture: &dyn Picture, work: impl FnOnce() -> T) -> T {
    if !ui::human_err() || !color::escapes(Stream::Err) {
        return work();
    }
    AWAY.get_or_init(told_when_it_goes_on).store(false, Ordering::SeqCst);
    let over = AtomicBool::new(false);
    ON.store(true, Ordering::SeqCst);
    std::thread::scope(|scope| {
        let drawer = scope.spawn(|| draw(picture, &over));
        let out = work();
        over.store(true, Ordering::SeqCst);
        drawer.thread().unpark();
        let _ = drawer.join();
        ON.store(false, Ordering::SeqCst);
        out
    })
}

fn draw(picture: &dyn Picture, over: &AtomicBool) {
    let colour = color::enabled(Stream::Err);
    let (mut frame, mut cols, mut changed, mut last) = (0usize, size().0, None::<Instant>, Instant::now());
    while !over.load(Ordering::SeqCst) {
        // 隔這麼久才醒：可能被 Ctrl+Z 停住過，等 SIGCONT 的處理先跑。/ Awake only now: perhaps Ctrl+Z stopped us, so let the SIGCONT handler go first.
        if last.elapsed() > FRAME.saturating_mul(4) {
            std::thread::sleep(FRAME.checked_div(2).unwrap_or(FRAME));
        }
        last = Instant::now();
        let (now, rows) = size();
        if now != cols {
            (cols, changed) = (now, Some(Instant::now()));
        }
        let lines = picture.lines(frame, cols, rows, colour);
        if !lines.is_empty() {
            let mut err = std::io::stderr().lock();
            if HALT.load(Ordering::SeqCst) {
                return;
            }
            let folded = DRAWN.locked().is_some_and(|d| d.widest >= cols);
            if !ui::in_front() {
                *DRAWN.locked() = None;
            } else if !folded || changed.is_none_or(|at| at.elapsed() >= STEADY) {
                wipe_now(&mut err);
                let _ = err.write_all(ui::moving(&lines.join("\r\n")).as_bytes());
                let _ = err.flush();
                let widest = lines.iter().map(|l| table::width(&crate::tapi::strip_ansi(l))).max().unwrap_or(0);
                *DRAWN.locked() = Some(Drawn { lines: lines.len(), widest });
                frame = frame.saturating_add(1);
            }
        }
        std::thread::park_timeout(FRAME);
    }
    let mut err = std::io::stderr().lock();
    wipe_now(&mut err);
    let _ = err.flush();
}

/// 從現在起，每次停住又繼續（SIGCONT）都記一筆。跟別人一起聽（`telepy sftp` 的提示也在聽），不換掉誰的處理方式。
/// From now on every time it is stopped and goes on (SIGCONT) is noted. Heard beside others (the prompt of `telepy sftp` listens as well), replacing nobody's handler.
fn told_when_it_goes_on() -> Arc<AtomicBool> {
    let told = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    let _ = signal_hook::flag::register(libc::SIGCONT, told.clone());
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 停住又繼續，兩邊都知道：這裡不再往上擦，提示那邊把終端機的模式放回去。/ Both hear that it goes on: here nothing above is wiped any more, and the prompt sets the terminal's mode again.
    #[cfg(unix)]
    #[test]
    fn everybody_hears_that_it_goes_on() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let listen = || tokio::signal::unix::signal(tokio::signal::unix::SignalKind::from_raw(libc::SIGCONT)).unwrap();
            let (mut before, told, mut after) = (listen(), told_when_it_goes_on(), listen());
            // SAFETY: SIGCONT to a program that is running does nothing but call its handlers.
            unsafe { libc::raise(libc::SIGCONT) };
            assert!(told.load(Ordering::SeqCst));
            for theirs in [&mut before, &mut after] {
                assert_eq!(tokio::time::timeout(Duration::from_secs(10), theirs.recv()).await, Ok(Some(())));
            }
        });
    }

    #[test]
    fn it_goes_up_only_when_nothing_can_have_been_folded() {
        let drawn = |lines, widest| Drawn { lines, widest };
        assert_eq!(wipe(drawn(2, 60), 80, false), "\r\x1b[1A\x1b[J");
        for (d, cols, away) in [(drawn(2, 80), 80, false), (drawn(2, 60), 40, false), (drawn(1, 60), 80, false), (drawn(2, 60), 80, true)] {
            assert_eq!(wipe(d, cols, away), "\r\x1b[J", "{d:?} {cols} {away}");
        }
    }
}
