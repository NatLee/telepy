//! `telepy scp` 與 `telepy sftp` 的進度：傳了幾個、多少，現在是哪一個；怎麼畫、怎麼擦在 `picture.rs`。
//! The progress of `telepy scp` and `telepy sftp`: how many files and bytes are done and which one is under way; how it is drawn and wiped is in `picture.rs`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use telepy_carrier::Locked;

use super::link::Flow;
use super::{Halter, Tool};
use crate::picture::{self, Picture, DRAW_AFTER, TWO_LINES_MIN};
use crate::{clean, color, table, ui};

/// 傳到哪裡了。/ How far the copy is.
pub struct Screen {
    tool: Tool,
    label: String,
    files: usize,
    flow: Arc<Flow>,
    /// 按了 Ctrl+C，正在收拾（`telepy scp` 停下來時不是在這裡說的）。/ Ctrl+C was pressed and things are being put right (`telepy scp` says so elsewhere).
    stop: Option<Arc<Halter>>,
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
    pub fn new(tool: Tool, label: &str, files: usize, total: u64, flow: Arc<Flow>, stop: Option<Arc<Halter>>) -> Screen {
        Screen { tool, label: clean::line(label).into_owned(), files, flow, stop, bytes: AtomicU64::new(0), total: AtomicU64::new(total), done: AtomicUsize::new(0), running: Mutex::new(BTreeMap::new()), since: Instant::now() }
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

    /// 跑 `work`，同時畫進度。/ Run `work` while the progress is drawn.
    pub fn during<T>(&self, work: impl FnOnce() -> T) -> T {
        picture::during(self, work)
    }

    fn drawn(&self, frame: usize, cols: usize, rows: usize, colour: bool) -> Vec<String> {
        // 留最後一欄不寫：寫滿一整列時有的終端機會先換行。/ Keep the last column free: a full row makes some terminals wrap.
        let room = cols.saturating_sub(1).max(1);
        let total = self.total.load(Ordering::Relaxed);
        let still = |text: &str, room: usize| color::paint(colour, color::DIM, &ui::clip(&format!("{text}…"), room.saturating_sub(2)));
        if self.stop.as_ref().is_some_and(|stop| stop.pressed()) {
            return vec![ui::headed(self.tool.name(), frame, room, colour, |room| still(ts!("Stopping"), room))];
        }
        let mut lines = vec![ui::headed(self.tool.name(), frame, room, colour, |room| {
            if total == 0 {
                return still(&self.label, room);
            }
            ui::progress_line(&self.label, self.bytes.load(Ordering::Relaxed), Some(total), self.since.elapsed(), self.flow.idle(), room, colour)
        })];
        if self.files > 1 && rows >= TWO_LINES_MIN {
            let now = self.running.locked().values().next_back().map(|name| clean::line(name).into_owned()).unwrap_or_default();
            let count = crate::lang::noun::FILE.after(&format!("{} / {}", self.done.load(Ordering::Relaxed), self.files), false);
            lines.push(color::paint(colour, color::DIM, &details(&count, &now, room)));
        }
        lines
    }
}

impl Picture for Screen {
    fn lines(&self, frame: usize, cols: usize, rows: usize, colour: bool) -> Vec<String> {
        if self.since.elapsed() < DRAW_AFTER { Vec::new() } else { self.drawn(frame, cols, rows, colour) }
    }
}

/// `  57 / 128 files · src/assets/logo.png`：放不下就從左邊截，留住檔名。/ Too long, it is cut from the left so the file's name stays.
pub fn details(count: &str, now: &str, room: usize) -> String {
    let count = format!("  {count}");
    if count.trim().is_empty() {
        return format!("  {}", clip_left(now, room.saturating_sub(2)));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(files: usize, total: u64) -> Screen {
        Screen::new(Tool::Scp, "project", files, total, Arc::new(Flow::default()), None)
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
                    for line in s.drawn(0, cols, 24, false) {
                        assert!(table::width(&line) < cols.max(4), "{cols}: {line}");
                    }
                }
            }
        }
        let s = screen(128, 84 << 20);
        let _one = s.file(0, "src/assets/logo.png", 10);
        assert_eq!(s.drawn(0, 100, 24, false).last().map(String::as_str), Some("  0 / 128 files · src/assets/logo.png"));
        assert_eq!(s.drawn(0, 34, 24, false).last().map(String::as_str), Some("  0 / 128 files · …ssets/logo.png"));
        assert_eq!((s.drawn(0, 100, 3, false).len(), screen(1, 5).drawn(0, 100, 24, false).len()), (1, 1), "one line in a flat window, and for one file");
    }
}
