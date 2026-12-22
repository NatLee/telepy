//! 終端機裡的選單：方向鍵移動、打字篩選、Enter 選、Esc / Ctrl+C 取消。前半是純函式（清單的狀態 [`List::press`]、
//! 排成幾行 [`List::frame`]），後半是跟終端機的往來（[`pick`]）。它不知道通道是什麼；什麼時候問、列出什麼在
//! `cmd/choose.rs`。
//! 畫在 stderr、就在提示的地方（不切到另一個畫面），選完擦掉。第一行就是游標所在的那一行（輸入法的候選字窗跟著它），
//! 所以重畫只要回到行首往下擦，視窗縮放時不會擦到上面別人的字。
//!
//! The menu in the terminal: arrows move, typing filters, Enter picks, Esc / Ctrl+C cancels. The first half is pure (the
//! list's state [`List::press`], its lines [`List::frame`]), the second talks to the terminal ([`pick`]). It knows
//! nothing of tunnels; when to ask and what to list is in `cmd/choose.rs`.
//! It is drawn on stderr, in place (no alternate screen), and wiped afterwards. The cursor stays on its first line
//! (an input method's candidate window follows it), so a redraw only goes to the start of that line and wipes
//! downwards: a resize never eats the text above.

use std::io::{IsTerminal, Write};

use anstyle::{Ansi256Color, Color, RgbColor, Style};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::color::{self, Stream};
use crate::mascot::{self, Paint};
use crate::{table, ui};

/// 最多一次列出幾個。/ The most rows shown at once.
const ROWS_MAX: usize = 10;
/// 欄與欄之間。/ Between columns.
const GAP: usize = 2;
/// 最後一欄（標籤）剩不到這麼寬就整欄不印。/ The last column (labels) is left out when less than this is left for it.
const TAIL_MIN: usize = 8;
/// 一列前面的記號：舊的 Windows 主控台字型沒有 `❯`。/ The mark before a row; old Windows console fonts have no `❯`.
const POINTER: &str = if cfg!(windows) { "> " } else { "❯ " };

/// 一列：名稱、後面的幾格、篩選時也比對的字（標籤）、選不選得了。
/// A row: its name, the cells after it, further words the filter looks at (labels), and whether it can be picked.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub name: String,
    pub cells: Vec<(String, Style)>,
    pub words: Vec<String>,
    pub enabled: bool,
}

/// 清單裡的東西叫什麼。/ What the things in the list are called.
#[derive(Debug, Clone, Copy)]
pub struct Words {
    /// 第一行的問題，後面接著打的字。/ The question on the first line; the typed text follows it.
    pub prompt: &'static str,
    pub one: &'static str,
    pub many: &'static str,
    /// 對得上的都選不了時說的話。/ Said when nothing that matches can be picked.
    pub none_enabled: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Char(char),
    Backspace,
    Clear,
    Enter,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Stay,
    /// 選了第幾列（原本的順序）。/ Picked this row (its place in the original order).
    Picked(usize),
    Cancelled,
}

/// 畫好的一格畫面：幾行字（沒有換行），游標在第一行的第幾格。/ A drawn frame: its lines (no line breaks) and the cursor's cell on the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub lines: Vec<String>,
    pub cursor: usize,
}

#[derive(Debug)]
pub struct List {
    words: Words,
    rows: Vec<Row>,
    filter: String,
    /// 對得上篩選的列。/ The rows the filter lets through.
    shown: Vec<usize>,
    /// 反白的是 `shown` 的第幾個；沒有選得了的就是 None。/ Which of `shown` is highlighted; None when none can be picked.
    at: Option<usize>,
    /// 畫面上第一列是 `shown` 的第幾個。/ The first of `shown` on screen.
    top: usize,
    /// 上次畫了幾列（PageUp / PageDown 用）。/ How many rows were drawn last (for PageUp / PageDown).
    page: usize,
}

/// `needle` 在 `hay` 裡的位置（第幾個字元起、幾個字元），不分大小寫。
/// Where `needle` is in `hay` (first character, how many), ignoring case.
fn find(hay: &str, needle: &str) -> Option<(usize, usize)> {
    let fold = |s: &str| s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect::<Vec<char>>();
    let (hay, needle) = (fold(hay), fold(needle));
    if needle.is_empty() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle).map(|at| (at, needle.len()))
}

/// 照原字的寬度補空白。/ Pad to `w` cells.
fn pad(text: &str, w: usize) -> String {
    " ".repeat(w.saturating_sub(table::width(text)))
}

impl List {
    pub fn new(words: Words, rows: Vec<Row>) -> Self {
        // 一列一行，控制字元不進畫面（名字是別人取的）。/ One line per row and no control characters: others choose the names.
        let rows = rows
            .into_iter()
            .map(|r| Row { name: crate::clean::line(&r.name).into_owned(), cells: r.cells.iter().map(|(t, st)| (crate::clean::line(t).into_owned(), *st)).collect(), ..r })
            .collect();
        let mut list = List { words, rows, filter: String::new(), shown: Vec::new(), at: None, top: 0, page: ROWS_MAX };
        list.apply();
        list
    }

    fn can(&self, place: usize) -> bool {
        self.shown.get(place).and_then(|i| self.rows.get(*i)).is_some_and(|r| r.enabled)
    }

    /// 重新篩選，反白第一個選得了的。每個字都要在名稱或標籤裡。/ Filter again and highlight the first that can be picked. Every word must be in the name or a label.
    fn apply(&mut self) {
        let wanted: Vec<&str> = self.filter.split_whitespace().collect();
        let hit = |r: &Row| wanted.iter().all(|w| find(&r.name, w).is_some() || r.words.iter().any(|l| find(l, w).is_some()));
        self.shown = self.rows.iter().enumerate().filter(|(_, r)| hit(r)).map(|(i, _)| i).collect();
        self.at = (0..self.shown.len()).find(|p| self.can(*p));
        self.top = 0;
    }

    /// 往下（或往上）最多 `by` 個選得了的；到底就停，不繞回去。/ Move by up to `by` rows that can be picked; stops at the ends.
    fn go(&mut self, down: bool, by: usize) {
        let Some(at) = self.at else { return };
        let next = if down { (at.saturating_add(1)..self.shown.len()).filter(|p| self.can(*p)).take(by).last() } else { (0..at).rev().filter(|p| self.can(*p)).take(by).last() };
        self.at = next.or(self.at);
    }

    pub fn press(&mut self, key: Key) -> Step {
        match key {
            Key::Up => self.go(false, 1),
            Key::Down => self.go(true, 1),
            Key::PageUp => self.go(false, self.page.max(1)),
            Key::PageDown => self.go(true, self.page.max(1)),
            Key::Home => self.go(false, usize::MAX),
            Key::End => self.go(true, usize::MAX),
            Key::Char(c) if !crate::clean::dangerous(c) && !c.is_control() => {
                self.filter.push(c);
                self.apply();
            }
            Key::Char(_) => {}
            Key::Backspace => {
                self.filter.pop();
                self.apply();
            }
            Key::Clear => {
                self.filter.clear();
                self.apply();
            }
            Key::Enter => {
                if let Some(i) = self.at.and_then(|p| self.shown.get(p)) {
                    return Step::Picked(*i);
                }
            }
            Key::Cancel => return Step::Cancelled,
        }
        Step::Stay
    }

    /// 排成 `cols` × `lines` 的終端機放得下的樣子：一行問題、最多 [`ROWS_MAX`] 列、一行說明。最後一格不寫（寫滿一整列
    /// 時有的終端機會先換行）。/ Laid out to fit a `cols` × `lines` terminal: the question, up to [`ROWS_MAX`] rows, a line
    /// of help. The last column stays free (a full row makes some terminals wrap first).
    pub fn frame(&mut self, cols: usize, lines: usize, paint: Paint) -> Frame {
        let width = cols.saturating_sub(1).max(1);
        let colour = paint != Paint::Mono;
        let on = |st: Style, t: &str| color::paint(colour, st, t);
        let (first, cursor) = self.question(width, colour);
        let mut out = vec![first];
        let room = lines.saturating_sub(2).clamp(1, ROWS_MAX);
        self.page = room;
        if let Some(at) = self.at {
            // 視窗變高時上面空出來的列也補回來。/ A taller window fills up again from above.
            self.top = self.top.min(at).max(at.saturating_add(1).saturating_sub(room)).min(self.shown.len().saturating_sub(room));
        }
        // 欄寬照全部的列算，篩選時欄位不會跳來跳去。/ Widths follow every row, so columns stay put while filtering.
        let inner = width.saturating_sub(table::width(POINTER));
        let (name_w, cell_w) = self.widths(inner);
        for (place, row) in self.shown.iter().enumerate().skip(self.top).take(room).filter_map(|(p, i)| Some((p, self.rows.get(*i)?))) {
            let here = self.at == Some(place);
            let base = if here { accent(paint) } else if row.enabled { color::PLAIN } else { color::DIM };
            let mut text = if here { on(base, POINTER) } else { pad("", table::width(POINTER)) };
            let name = ui::clip(&row.name, name_w);
            text.push_str(&self.marked(&name, base, colour));
            let mut gap = pad(&name, name_w);
            for ((cell, st), w) in row.cells.iter().zip(&cell_w) {
                let cell = ui::clip(cell, *w);
                if !cell.is_empty() {
                    text.push_str(&gap);
                    text.push_str(&" ".repeat(GAP));
                    text.push_str(&on(*st, &cell));
                    gap = pad(&cell, *w);
                } else {
                    gap.push_str(&" ".repeat(GAP.saturating_add(*w)));
                }
            }
            out.push(text);
        }
        // 只有兩行高的視窗：說明讓給清單。/ A window two lines high: the help gives way to the list.
        if lines > 2 {
            out.push(on(color::DIM, &ui::clip(&self.help(room), width)));
        }
        Frame { lines: out, cursor }
    }

    /// 第一行：問題與打的字。放不下時問題縮成 `› `，打的字留最後面那段。
    /// The first line: the question and what was typed. Without room the question becomes `› ` and the end of the text stays.
    fn question(&self, width: usize, colour: bool) -> (String, usize) {
        let full = format!("{}: ", self.words.prompt);
        let typed = table::width(&self.filter);
        let prompt = if table::width(&full).saturating_add(typed.clamp(1, 12)) <= width { full } else { "› ".to_string() };
        let room = width.saturating_sub(table::width(&prompt));
        let mut tail: Vec<char> = Vec::new();
        let mut used: usize = 0;
        for c in self.filter.chars().rev() {
            let w = table::width(&c.to_string());
            if used.saturating_add(w) > room {
                break;
            }
            used = used.saturating_add(w);
            tail.push(c);
        }
        let shown: String = tail.iter().rev().collect();
        (format!("{}{shown}", color::paint(colour, color::BOLD, &prompt)), table::width(&prompt).saturating_add(used))
    }

    /// 名稱與每一欄的寬度。放不下就從最後一欄開始縮、再不行整欄不要；名稱最後才切。
    /// The widths of the name and of each column. Without room the last column shrinks, then goes; the name is cut last.
    fn widths(&self, inner: usize) -> (usize, Vec<usize>) {
        let name = self.rows.iter().map(|r| table::width(&r.name)).max().unwrap_or(0).min(inner);
        let count = self.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let mut left = inner.saturating_sub(name);
        let mut out = Vec::new();
        for i in 0..count {
            let natural = self.rows.iter().filter_map(|r| r.cells.get(i)).map(|(t, _)| table::width(t)).max().unwrap_or(0);
            let room = left.saturating_sub(GAP);
            let last = i.saturating_add(1) == count;
            let w = if natural <= room { natural } else if last && room >= TAIL_MIN { room } else { break };
            left = left.saturating_sub(w.saturating_add(GAP));
            out.push(w);
        }
        (name, out)
    }

    /// 名稱裡對得上篩選的字加粗、加底線。/ The parts of the name the filter matched, bold and underlined.
    fn marked(&self, name: &str, base: Style, colour: bool) -> String {
        let mut hit = vec![false; name.chars().count()];
        for (from, len) in self.filter.split_whitespace().filter_map(|w| find(name, w)) {
            hit.iter_mut().skip(from).take(len).for_each(|h| *h = true);
        }
        let mut out = String::new();
        let mut run = String::new();
        let mut marked = false;
        let mut flush = |run: &mut String, marked: bool| {
            out.push_str(&color::paint(colour, if marked { base.bold().underline() } else { base }, run));
            run.clear();
        };
        for (c, h) in name.chars().zip(hit) {
            if h != marked {
                flush(&mut run, marked);
                marked = h;
            }
            run.push(c);
        }
        flush(&mut run, marked);
        out
    }

    fn help(&self, room: usize) -> String {
        let total = self.rows.len();
        let noun = if total == 1 { self.words.one } else { self.words.many };
        let shown = self.shown.len();
        if shown == 0 {
            return format!("Nothing matches · {total} {noun} · Backspace, Esc cancel");
        }
        if self.at.is_none() {
            return format!("{} · Backspace, Esc cancel", self.words.none_enabled);
        }
        let count = if shown > room {
            format!("{}-{} of {shown} {noun}", self.top.saturating_add(1), self.top.saturating_add(room).min(shown))
        } else if shown < total {
            format!("{shown} of {total} {noun}")
        } else {
            format!("{total} {noun}")
        };
        format!("{count} · ↑↓ move · type to filter · Enter choose · Esc cancel")
    }
}

/// 反白的那一列：Tapi 的柿子橘（終端機只有 256 色就用最接近的），粗體。使用者自己選的那一列只有一列，不會跟健康狀態的
/// 顏色混在一起，所以不守 `color.rs` 只用 16 色的規矩。
/// The highlighted row: Tapi's persimmon (the nearest of 256 colours when that is all there is), bold. It is one row
/// and never stands for a state, so it is exempt from `color.rs`'s sixteen colours.
fn accent(paint: Paint) -> Style {
    let rgb = mascot::color_of('S').unwrap_or([0xdc, 0x6a, 0x24]);
    let [r, g, b] = rgb;
    match paint {
        Paint::Mono => Style::new(),
        Paint::TrueColor => Style::new().fg_color(Some(Color::Rgb(RgbColor(r, g, b)))).bold(),
        Paint::Ansi256 => Style::new().fg_color(Some(Color::Ansi256(Ansi256Color(mascot::ansi256(rgb))))).bold(),
    }
}

/// 終端機的按鍵 → 選單的按鍵。Windows 放開鍵也會來一次（不算）；AltGr 打的字帶著 Ctrl+Alt。
/// A terminal's key → the menu's. Windows also reports a key's release (ignored); characters typed with AltGr carry Ctrl+Alt.
fn key_of(k: KeyEvent) -> Option<Key> {
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL) && !k.modifiers.contains(KeyModifiers::ALT);
    Some(match k.code {
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Cancel,
        KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
            'c' | 'd' | 'g' => Key::Cancel,
            'p' => Key::Up,
            'n' => Key::Down,
            'u' => Key::Clear,
            'h' => Key::Backspace,
            'j' | 'm' => Key::Enter,
            _ => return None,
        },
        KeyCode::Char(c) => Key::Char(c),
        _ => return None,
    })
}

// ---------------------------------------------------------------- 終端機 / the terminal

/// 取消了：不印錯誤，結束碼 130（跟 Ctrl+C 一樣）。/ Cancelled: no error is printed, exit 130 (like Ctrl+C).
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// 現在能不能跳出選單：真的有人在終端機前面（三條都是終端機：`telepy ssh | tee log`、`x=$(telepy status)` 都不算），
/// 沒有要給腳本的格式（`--plain`、`--json`），不在 CI，終端機吃得下游標控制碼。`--plain` 要先 `ui::set_plain`。
/// Whether a menu may come up now: someone is at the terminal (all three streams are one: neither `telepy ssh | tee log`
/// nor `x=$(telepy status)` counts), no script format was asked for (`--plain`, `--json`), this isn't CI, and the
/// terminal takes cursor codes. `ui::set_plain` comes first.
pub fn may_ask(json: bool) -> bool {
    let ci = std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    !json && !ci && !ui::forced_plain() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && std::io::stderr().is_terminal() && color::escapes(Stream::Err)
}

/// 開著選單時的終端機模式；丟掉就還原。被 `kill` 時（Unix）訊號處理先還原再照原本的樣子結束，不然 shell 會留在
/// 不回顯的狀態。/ The terminal mode while the menu is up, put back when dropped. A `kill` (Unix) restores it first and then
/// ends the program as it would have; otherwise the shell would be left without echo.
struct Raw {
    #[cfg(unix)]
    before: Vec<(libc::c_int, libc::sigaction)>,
}

#[cfg(unix)]
static COOKED: std::sync::OnceLock<libc::termios> = std::sync::OnceLock::new();

/// 只用訊號處理裡可以用的呼叫。/ Only calls that are safe in a signal handler.
#[cfg(unix)]
extern "C" fn put_back(sig: libc::c_int) {
    const WIPE: &[u8] = b"\r\x1b[J\x1b[?25h";
    // SAFETY: tcsetattr, write, signal and raise are async-signal-safe; `COOKED` is written once, before this is installed.
    unsafe {
        if let Some(t) = COOKED.get() {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, t);
        }
        libc::write(libc::STDERR_FILENO, WIPE.as_ptr().cast(), WIPE.len());
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

impl Raw {
    fn on() -> Result<Self> {
        #[cfg(unix)]
        let raw = {
            // SAFETY: both structs are plain data filled in by the calls below, which get valid pointers.
            unsafe {
                let mut t: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(libc::STDIN_FILENO, &mut t) == 0 {
                    let _ = COOKED.set(t);
                }
                let mut before = Vec::new();
                for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT] {
                    let mut new: libc::sigaction = std::mem::zeroed();
                    new.sa_sigaction = put_back as extern "C" fn(libc::c_int) as libc::sighandler_t;
                    libc::sigemptyset(&mut new.sa_mask);
                    let mut old: libc::sigaction = std::mem::zeroed();
                    if libc::sigaction(sig, &new, &mut old) == 0 {
                        before.push((sig, old));
                    }
                }
                Raw { before }
            }
        };
        #[cfg(not(unix))]
        let raw = Raw {};
        crossterm::terminal::enable_raw_mode()?;
        // 清單還在讀的時候按的鍵不算（連按兩下 Enter 不會選到第一台）。/ Keys pressed while the list was loading don't count (a double Enter must not pick the first device).
        #[cfg(unix)]
        // SAFETY: a plain call on this process's own stdin.
        unsafe {
            libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
        }
        // Windows：`poll(0)` 遇到放開按鍵之類的紀錄就說沒有了，後面的 Enter 還在；直接清掉主控台的輸入。
        // Windows: `poll(0)` says "nothing" at a record such as a key's release while an Enter waits behind it; empty the console's input itself.
        #[cfg(windows)]
        // SAFETY: plain calls on this process's own standard input handle.
        unsafe {
            use windows_sys::Win32::System::Console::{FlushConsoleInputBuffer, GetStdHandle, STD_INPUT_HANDLE};
            FlushConsoleInputBuffer(GetStdHandle(STD_INPUT_HANDLE));
        }
        while event::poll(std::time::Duration::ZERO)? {
            let _ = event::read()?;
        }
        Ok(raw)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
        #[cfg(unix)]
        for (sig, old) in &self.before {
            // SAFETY: puts back the disposition `sigaction` returned for this signal.
            unsafe {
                libc::sigaction(*sig, old, std::ptr::null_mut());
            }
        }
    }
}

/// 終端機幾欄、幾行。/ The terminal's columns and lines.
fn size() -> (usize, usize) {
    crossterm::terminal::size().map(|(w, h)| (usize::from(w), usize::from(h))).ok().filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((80, 24))
}

/// 列出來讓人選；回傳選了第幾列（`rows` 的順序）。取消 = [`Cancelled`]。先問 [`may_ask`]。
/// List the rows and let the person pick; returns the row's place in `rows`. Cancelling = [`Cancelled`]. Ask [`may_ask`] first.
pub fn pick(words: Words, rows: Vec<Row>) -> Result<usize> {
    let paint = crate::tapi::choose(true, true, color::enabled(Stream::Err), |k| std::env::var(k).ok()).unwrap_or(Paint::Mono);
    let mut list = List::new(words, rows);
    let raw = Raw::on()?;
    let picked = ask(&mut list, paint);
    // 不管怎麼離開都把選單擦掉。/ However it ended, the menu is wiped.
    let mut err = std::io::stderr().lock();
    let wiped = write!(err, "\r\x1b[J\x1b[?25h").and_then(|_| err.flush());
    drop(err);
    drop(raw);
    let picked = picked?;
    wiped?;
    picked.ok_or_else(|| Cancelled.into())
}

fn ask(list: &mut List, paint: Paint) -> Result<Option<usize>> {
    let mut cursor: usize = 0;
    loop {
        let (cols, lines) = size();
        let frame = list.frame(cols, lines, paint);
        // 視窗縮窄後，上次那一行可能被終端機折成幾列：先回到它的開頭。/ A narrower window may have folded the first line: go back to where it starts.
        let up = cursor.checked_div(cols).unwrap_or(0);
        draw(&frame, up)?;
        cursor = frame.cursor;
        let step = match event::read()? {
            Event::Key(k) => key_of(k).map_or(Step::Stay, |k| list.press(k)),
            _ => Step::Stay,
        };
        match step {
            Step::Stay => {}
            Step::Picked(i) => return Ok(Some(i)),
            Step::Cancelled => return Ok(None),
        }
    }
}

/// 一次寫完一格畫面（中途不閃），游標回到第一行打字的地方。/ Write a frame in one go (no flicker) and put the cursor back where typing goes.
fn draw(frame: &Frame, up: usize) -> std::io::Result<()> {
    let mut s = String::from("\x1b[?25l");
    if up > 0 {
        s.push_str(&format!("\x1b[{up}A"));
    }
    s.push('\r');
    s.push_str(&frame.lines.iter().map(|l| format!("{l}\x1b[K")).collect::<Vec<_>>().join("\r\n"));
    s.push_str("\x1b[J");
    let down = frame.lines.len().saturating_sub(1);
    if down > 0 {
        s.push_str(&format!("\x1b[{down}A"));
    }
    s.push('\r');
    if frame.cursor > 0 {
        s.push_str(&format!("\x1b[{}C", frame.cursor));
    }
    s.push_str("\x1b[?25h");
    let mut err = std::io::stderr().lock();
    err.write_all(s.as_bytes())?;
    err.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: Words = Words { prompt: "Choose a device for ssh", one: "device", many: "devices", none_enabled: "Only offline devices match" };

    fn row(name: &str, health: &str, more: &str, label: &str) -> Row {
        Row { name: name.into(), cells: vec![(health.into(), color::health(health)), (more.into(), color::DIM), (label.into(), color::DIM)], words: vec![label.into()], enabled: health == "online" }
    }

    fn list() -> List {
        List::new(WORDS, vec![row("natlee-rpi5", "online", "8 ms", "home"), row("hd-dev", "online", "24 ms", "office"), row("機房-東京", "online", "31 ms", "env=prod"), row("rpi-old", "offline", "3d ago", "home")])
    }

    fn text(l: &mut List, cols: usize, lines: usize) -> Vec<String> {
        l.frame(cols, lines, Paint::Mono).lines
    }

    fn typed(l: &mut List, s: &str) {
        s.chars().for_each(|c| assert_eq!(l.press(Key::Char(c)), Step::Stay));
    }

    #[test]
    fn it_is_laid_out_in_columns_with_the_first_row_highlighted() {
        assert_eq!(
            text(&mut list(), 80, 24),
            [
                "Choose a device for ssh: ",
                &format!("{POINTER}natlee-rpi5  online   8 ms    home"),
                "  hd-dev       online   24 ms   office",
                "  機房-東京    online   31 ms   env=prod",
                "  rpi-old      offline  3d ago  home",
                "4 devices · ↑↓ move · type to filter · Enter choose · Esc cancel",
            ]
        );
    }

    #[test]
    fn keys_move_filter_pick_and_cancel() {
        use Key::*;
        let cases: &[(&str, &[Key], Step)] = &[
            ("Enter picks the first", &[Enter], Step::Picked(0)),
            ("down once", &[Down, Enter], Step::Picked(1)),
            ("the end is the last that can be picked, not the offline one", &[End, Enter], Step::Picked(2)),
            ("it stops at the end", &[End, Down, Down, Enter], Step::Picked(2)),
            ("it stops at the start", &[Down, Up, Up, Enter], Step::Picked(0)),
            ("page down and home", &[PageDown, Home, Enter], Step::Picked(0)),
            ("page up from the end", &[End, PageUp, Enter], Step::Picked(0)),
            ("a filter by name, any case", &[Char('D'), Char('E'), Char('v'), Enter], Step::Picked(1)),
            ("a filter by label", &[Char('p'), Char('r'), Char('o'), Char('d'), Enter], Step::Picked(2)),
            ("a filter in Chinese", &[Char('東'), Enter], Step::Picked(2)),
            ("two words, both must match", &[Char('d'), Char('e'), Char(' '), Char('o'), Char('f'), Enter], Step::Picked(1)),
            ("backspace widens it again", &[Char('x'), Backspace, Enter], Step::Picked(0)),
            ("clear", &[Char('x'), Char('y'), Clear, Enter], Step::Picked(0)),
            ("nothing matches: Enter does nothing", &[Char('z'), Char('z'), Enter], Step::Stay),
            ("only an offline one matches: Enter does nothing", &[Char('o'), Char('l'), Char('d'), Enter], Step::Stay),
            ("moving with nothing to move to", &[Char('z'), Down, Up, PageDown, End, Enter], Step::Stay),
            ("a control character is not typed", &[Char('\u{1b}'), Char('\u{202e}'), Enter], Step::Picked(0)),
            ("cancel", &[Char('d'), Cancel], Step::Cancelled),
        ];
        for (what, keys, want) in cases {
            let mut l = list();
            let got = keys.iter().map(|k| l.press(*k)).last().unwrap();
            assert_eq!(got, *want, "{what}");
        }
    }

    #[test]
    fn the_last_line_says_what_the_filter_left() {
        for (filter, want) in [("dev", "1 of 4 devices · ↑↓ move"), ("zz", "Nothing matches · 4 devices"), ("old", "Only offline devices match")] {
            let mut l = list();
            typed(&mut l, filter);
            assert!(text(&mut l, 100, 24).last().unwrap().starts_with(want), "{filter}");
        }
    }

    #[test]
    fn a_long_list_scrolls_and_keeps_the_highlight_in_sight() {
        let mut l = List::new(WORDS, (0..25).map(|i| row(&format!("box-{i:02}"), "online", "", "")).collect());
        let first = text(&mut l, 80, 24);
        assert_eq!(first.len(), 12, "a question, ten rows, a line of help");
        assert!(first.last().unwrap().starts_with("1-10 of 25 devices"));
        (0..12).for_each(|_| assert_eq!(l.press(Key::Down), Step::Stay));
        let now = text(&mut l, 80, 24);
        assert!(now[10].starts_with(&format!("{POINTER}box-12")), "{now:?}");
        l.press(Key::PageUp);
        assert!(text(&mut l, 80, 24)[1].starts_with(&format!("{POINTER}box-02")));
        // 從矮變高：上面的列補回來。/ From short to tall: the rows above come back.
        let mut four = list();
        four.press(Key::End);
        assert_eq!(text(&mut four, 80, 3).len(), 3);
        assert_eq!(text(&mut four, 80, 12).len(), 6);
        // 矮的視窗：列數跟著少，反白的那一列還在。/ A short window: fewer rows, the highlighted one among them.
        for (lines, rows) in [(6, 4), (3, 1), (2, 1), (1, 1)] {
            let t = text(&mut l, 80, lines);
            assert_eq!(t.iter().filter(|x| x.contains("box-")).count(), rows, "{lines}");
            assert!(t.iter().any(|x| x.starts_with(&format!("{POINTER}box-02"))), "{lines}: {t:?}");
        }
    }

    #[test]
    fn no_line_is_wider_than_the_window_at_any_width() {
        for paint in [Paint::Mono, Paint::Ansi256] {
            for cols in 4..120 {
                let mut l = list();
                typed(&mut l, "o");
                let f = l.frame(cols, 24, paint);
                for line in &f.lines {
                    let plain = strip(line);
                    assert!(table::width(&plain) < cols, "{cols}: {plain:?}");
                }
                assert!(f.cursor < cols, "{cols}: the cursor is on the line");
            }
        }
        // 窄的時候先縮標籤、再整欄拿掉，名稱留到最後。/ Labels shrink, then columns go; the name stays longest.
        assert_eq!(text(&mut list(), 31, 24)[1], format!("{POINTER}natlee-rpi5  online   8 ms"));
        assert_eq!(text(&mut list(), 20, 24)[1], format!("{POINTER}natlee-rpi5"));
        assert_eq!(text(&mut list(), 10, 24)[1], format!("{POINTER}natlee…"));
    }

    fn strip(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\u{1b}' {
                it.by_ref().find(|c| c.is_ascii_alphabetic());
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn colour_marks_the_highlight_the_match_and_the_health() {
        let mut l = list();
        typed(&mut l, "rpi");
        let f = l.frame(80, 24, Paint::TrueColor);
        assert!(f.lines[1].contains("38;2;"), "{:?}", f.lines[1]);
        assert!(f.lines[1].contains("\x1b[4m") || f.lines[1].contains(";4") , "the match is underlined: {:?}", f.lines[1]);
        assert!(f.lines[1].contains("\x1b[32monline"), "{:?}", f.lines[1]);
        assert!(l.frame(80, 24, Paint::Ansi256).lines[1].contains("38;5;"));
        assert!(!l.frame(80, 24, Paint::Mono).lines.concat().contains('\x1b'));
    }

    #[test]
    fn terminal_keys() {
        let press = |code, m| key_of(KeyEvent::new(code, m));
        let none = KeyModifiers::NONE;
        for (code, m, want) in [
            (KeyCode::Char('a'), none, Some(Key::Char('a'))),
            (KeyCode::Char('Q'), KeyModifiers::SHIFT, Some(Key::Char('Q'))),
            (KeyCode::Char('c'), KeyModifiers::CONTROL, Some(Key::Cancel)),
            (KeyCode::Char('@'), KeyModifiers::CONTROL | KeyModifiers::ALT, Some(Key::Char('@'))),
            (KeyCode::Char('z'), KeyModifiers::CONTROL, None),
            (KeyCode::Esc, none, Some(Key::Cancel)),
            (KeyCode::F(1), none, None),
        ] {
            assert_eq!(press(code, m), want, "{code:?} {m:?}");
        }
        let mut up = KeyEvent::new(KeyCode::Enter, none);
        up.kind = KeyEventKind::Release;
        assert_eq!(key_of(up), None, "letting go of Enter picks nothing");
    }
}
