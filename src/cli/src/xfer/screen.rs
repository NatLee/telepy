//! 傳檔的畫面：一行總進度，好幾個檔案再加一行「第幾個、現在是哪個」。畫在 stderr，傳完擦掉。
//!
//! 兩行要擦，就得往上移一行，而終端機變窄時會不會把畫好的行折起來，每種都不一樣，也問不出來（`cli-picker.md`）。所以
//! **只有確定沒有折過才往上擦**；不確定就等寬度停下來，從游標那一行往下重畫。最多留下一份舊的進度，不會擦到別人的字。
//! 在背景時（`Ctrl+Z` 再 `bg`）什麼都不畫、不擦。
//!
//! The picture of a copy: one line of overall progress and, with several files, one more saying how many are done and
//! which is under way. Drawn on stderr, wiped at the end.
//!
//! Wiping two lines means going up one, and whether a terminal that got narrower folds what is drawn differs from one to
//! the next, with no way to ask (`cli-picker.md`). So **it goes up only when nothing can have been folded**; otherwise it
//! waits until the width stays put and draws again from the cursor's line down. At most one old copy of the progress is
//! left behind, and nobody else's text is ever wiped. In the background (`Ctrl+Z`, then `bg`) nothing is drawn or wiped.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use telepy_carrier::Locked;

use super::link::Flow;
use crate::color::{self, Stream};
use crate::{clean, table, ui};

const FRAME: Duration = Duration::from_millis(80);
/// 多久之後才開始畫（快的事不閃一下）。/ How long before anything is drawn (quick things don't flicker).
const DRAW_AFTER: Duration = Duration::from_millis(350);
/// 寬度停多久才算停下來了。/ How long the width has to stay put.
const STEADY: Duration = Duration::from_millis(200);
/// 視窗比這矮就只畫一行。/ A window shorter than this gets one line.
const TWO_LINES_MIN: usize = 4;

/// 畫面上現在有什麼。/ What is on screen now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drawn {
    lines: usize,
    /// 最寬的那一行。/ The widest line.
    widest: usize,
}

static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);
/// 收工了：之後不再畫。/ Over: nothing is drawn after this.
static HALT: AtomicBool = AtomicBool::new(false);
/// 被 Ctrl+Z 停住過：游標已經不在我們畫的地方了。/ Stopped by Ctrl+Z meanwhile: the cursor is no longer where we drew.
static AWAY: AtomicBool = AtomicBool::new(false);

/// 正在畫進度嗎。/ Whether the progress is being drawn.
pub fn on() -> bool {
    ON.load(Ordering::SeqCst)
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
    let away = AWAY.swap(false, Ordering::SeqCst);
    if let Some(drawn) = drawn.filter(|_| ui::in_front()) {
        let _ = err.write_all(wipe(drawn, size().0, away).as_bytes());
    }
}

/// 往 stderr 印東西：先擦掉進度，印完它會在下面畫回來。/ Print on stderr: the progress is wiped first and drawn again below.
pub fn over(print: impl FnOnce(&mut dyn Write)) {
    ui::over_spinner(|| {
        let mut err = std::io::stderr().lock();
        wipe_now(&mut err);
        print(&mut err);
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

/// 傳到哪裡了。/ How far the copy is.
pub struct Screen {
    label: String,
    files: usize,
    flow: Arc<Flow>,
    bytes: AtomicU64,
    total: AtomicU64,
    done: AtomicUsize,
    /// 正在傳的，照開始的順序。/ Those under way, in the order they began.
    running: Mutex<BTreeMap<usize, String>>,
    since: Instant,
}

/// 一個檔案的份：傳了多少算它的；中途丟掉（沒傳成）就從總數裡拿掉。
/// One file's share: what it moved is counted for it; dropped before [`Tally::finish`] (not copied), it is taken out of the totals.
pub struct Tally<'a> {
    screen: &'a Screen,
    index: usize,
    size: AtomicU64,
    moved: AtomicU64,
    finished: AtomicBool,
}

impl Tally<'_> {
    pub fn add(&self, n: u64) {
        let moved = self.moved.fetch_add(n, Ordering::Relaxed).saturating_add(n);
        self.screen.bytes.fetch_add(n, Ordering::Relaxed);
        // 比數的時候長：總數跟著長，進度不會超過 100 %。/ Longer than it was counted: the total grows with it, never past 100 %.
        let over = moved.saturating_sub(self.size.load(Ordering::Relaxed));
        if over > 0 {
            self.size.fetch_add(over, Ordering::Relaxed);
            self.screen.total.fetch_add(over, Ordering::Relaxed);
        }
    }

    pub fn moved(&self) -> u64 {
        self.moved.load(Ordering::Relaxed)
    }

    /// 傳好了。/ Copied.
    pub fn finish(&self) {
        self.finished.store(true, Ordering::Relaxed);
        self.screen.done.fetch_add(1, Ordering::Relaxed);
        self.screen.total.fetch_sub(self.size.load(Ordering::Relaxed).saturating_sub(self.moved()), Ordering::Relaxed);
    }
}

impl Drop for Tally<'_> {
    fn drop(&mut self) {
        self.screen.running.locked().remove(&self.index);
        if !self.finished.load(Ordering::Relaxed) {
            self.screen.bytes.fetch_sub(self.moved(), Ordering::Relaxed);
            self.screen.total.fetch_sub(self.size.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }
}

impl Screen {
    pub fn new(label: &str, files: usize, total: u64, flow: Arc<Flow>) -> Screen {
        Screen { label: clean::line(label).into_owned(), files, flow, bytes: AtomicU64::new(0), total: AtomicU64::new(total), done: AtomicUsize::new(0), running: Mutex::new(BTreeMap::new()), since: Instant::now() }
    }

    pub fn file(&self, index: usize, name: &str, size: u64) -> Tally<'_> {
        self.running.locked().insert(index, name.to_string());
        Tally { screen: self, index, size: AtomicU64::new(size), moved: AtomicU64::new(0), finished: AtomicBool::new(false) }
    }

    /// 傳好的有多大。/ How much was copied.
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub fn took(&self) -> Duration {
        self.since.elapsed()
    }

    fn lines(&self, frame: usize, cols: usize, rows: usize, colour: bool) -> Vec<String> {
        // 留最後一欄不寫：寫滿一整列時有的終端機會先換行。/ Keep the last column free: a full row makes some terminals wrap.
        let room = cols.saturating_sub(1).max(1);
        let total = self.total.load(Ordering::Relaxed);
        let first = if total == 0 {
            color::paint(colour, color::DIM, &ui::clip(&format!("{}…", self.label), room.saturating_sub(2)))
        } else {
            ui::progress_line(&self.label, self.bytes.load(Ordering::Relaxed), Some(total), self.since.elapsed(), self.flow.idle(), room, colour)
        };
        let mut lines = vec![format!("{} {first}", color::paint(colour, color::CODE, ui::frame_glyph(frame)))];
        if self.files > 1 && rows >= TWO_LINES_MIN {
            let now = self.running.locked().values().next_back().map(|name| clean::line(name).into_owned()).unwrap_or_default();
            lines.push(color::paint(colour, color::DIM, &counted(self.done.load(Ordering::Relaxed), self.files, &now, room)));
        }
        lines
    }

    /// 跑 `work`，同時畫進度；不是能畫的終端機就只跑。/ Run `work` while drawing the progress; without a terminal to draw on it just runs.
    pub fn during<T>(&self, work: impl FnOnce() -> T) -> T {
        if !ui::human_err() || !color::escapes(Stream::Err) {
            return work();
        }
        let _continued = Continued::watched();
        let over = AtomicBool::new(false);
        ON.store(true, Ordering::SeqCst);
        std::thread::scope(|scope| {
            let drawer = scope.spawn(|| self.draw(&over));
            let out = work();
            over.store(true, Ordering::SeqCst);
            drawer.thread().unpark();
            let _ = drawer.join();
            ON.store(false, Ordering::SeqCst);
            out
        })
    }

    fn draw(&self, over: &AtomicBool) {
        let colour = color::enabled(Stream::Err);
        let (mut frame, mut cols, mut changed, mut last) = (0usize, size().0, None::<Instant>, Instant::now());
        while !over.load(Ordering::SeqCst) {
            // 隔這麼久才醒：可能被 Ctrl+Z 停住過，等 SIGCONT 的處理先跑。/ Awake only now: perhaps Ctrl+Z stopped us, so let the SIGCONT handler go first.
            if last.elapsed() > FRAME.saturating_mul(4) {
                std::thread::sleep(FRAME.checked_div(2).unwrap_or(FRAME));
            }
            last = Instant::now();
            if self.since.elapsed() >= DRAW_AFTER {
                let (now, rows) = size();
                if now != cols {
                    (cols, changed) = (now, Some(Instant::now()));
                }
                let mut err = std::io::stderr().lock();
                if HALT.load(Ordering::SeqCst) {
                    return;
                }
                if !ui::in_front() {
                    *DRAWN.locked() = None;
                    drop(err);
                    std::thread::park_timeout(FRAME);
                    continue;
                }
                let folded = DRAWN.locked().is_some_and(|d| d.widest >= cols);
                if !folded || changed.is_none_or(|at| at.elapsed() >= STEADY) {
                    let lines = self.lines(frame, cols, rows, colour);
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
}

/// `  57 / 128 files · src/assets/logo.png`：放不下就從左邊截，留住檔名。/ Too long, it is cut from the left so the file's name stays.
fn counted(done: usize, files: usize, now: &str, room: usize) -> String {
    let count = format!("  {}", crate::lang::noun::FILE.after(&format!("{done} / {files}"), false));
    let left = room.saturating_sub(table::width(&count)).saturating_sub(3);
    if now.is_empty() || left < 8 {
        return ui::clip(&count, room);
    }
    format!("{count} · {}", clip_left(now, left))
}

/// 留住結尾，切掉的地方是「…」。/ Keeps the end; "…" where it was cut.
pub fn clip_left(text: &str, max: usize) -> String {
    if table::width(text) <= max {
        return text.to_string();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 1usize;
    for c in text.chars().rev() {
        used = used.saturating_add(table::width(&c.to_string()));
        if used > max {
            break;
        }
        kept.push(c);
    }
    kept.push('…');
    kept.iter().rev().collect()
}

/// 被 Ctrl+Z 停住又繼續（SIGCONT）時記一筆：shell 在這中間印了東西，不能再往上擦。放掉就還原。
/// Notes when Ctrl+Z stopped us and we went on (SIGCONT): the shell printed in between, so nothing above may be wiped any more. Put back when dropped.
struct Continued {
    #[cfg(unix)]
    before: libc::sighandler_t,
}

#[cfg(unix)]
extern "C" fn went_on(_: libc::c_int) {
    AWAY.store(true, Ordering::SeqCst);
}

impl Continued {
    fn watched() -> Continued {
        Continued {
            #[cfg(unix)]
            // SAFETY: the handler only stores an atomic.
            before: unsafe { libc::signal(libc::SIGCONT, went_on as extern "C" fn(libc::c_int) as libc::sighandler_t) },
        }
    }
}

#[cfg(unix)]
impl Drop for Continued {
    fn drop(&mut self) {
        if self.before != libc::SIG_ERR {
            // SAFETY: puts back what `signal` returned.
            unsafe {
                libc::signal(libc::SIGCONT, self.before);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(files: usize, total: u64) -> Screen {
        Screen::new("project", files, total, Arc::new(Flow::default()))
    }

    #[test]
    fn the_total_follows_what_the_files_turn_out_to_be() {
        let s = screen(3, 300);
        let now = |s: &Screen| (s.bytes.load(Ordering::Relaxed), s.total.load(Ordering::Relaxed), s.done.load(Ordering::Relaxed));
        // 變長的。/ One that grew.
        let grew = s.file(0, "a", 100);
        grew.add(150);
        grew.finish();
        drop(grew);
        assert_eq!(now(&s), (150, 350, 1));
        // 變短的。/ One that shrank.
        let shrank = s.file(1, "b", 100);
        shrank.add(40);
        shrank.finish();
        drop(shrank);
        assert_eq!(now(&s), (190, 290, 2));
        // 沒傳成的不算在裡面。/ One that failed counts for nothing.
        let failed = s.file(2, "c", 100);
        failed.add(60);
        assert_eq!(s.running.locked().len(), 1);
        drop(failed);
        assert_eq!(now(&s), (190, 190, 2));
        assert!(s.running.locked().is_empty());
    }

    #[test]
    fn no_line_is_as_wide_as_the_window_whatever_its_size() {
        for name in ["src/assets/a-rather-long-name-for-a-picture.png", "資料/照片/去年夏天在北海道拍的照片.jpg", ""] {
            for total in [0, 84 << 20] {
                let s = screen(128, total);
                s.bytes.store(total / 2, Ordering::Relaxed);
                let _one = s.file(0, name, 10);
                for cols in 1..200 {
                    for line in s.lines(0, cols, 24, false) {
                        assert!(table::width(&line) < cols.max(4), "{cols}: {line}");
                    }
                }
            }
        }
        let s = screen(128, 84 << 20);
        let _one = s.file(0, "src/assets/logo.png", 10);
        assert_eq!(s.lines(0, 100, 24, false).last().map(String::as_str), Some("  0 / 128 files · src/assets/logo.png"));
        assert_eq!(s.lines(0, 34, 24, false).last().map(String::as_str), Some("  0 / 128 files · …ssets/logo.png"));
        assert_eq!((s.lines(0, 100, 3, false).len(), screen(1, 5).lines(0, 100, 24, false).len()), (1, 1), "one line in a flat window, and for one file");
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
