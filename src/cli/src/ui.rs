//! 給人看的排版（「安靜分組」）：粗體小標題、對齊成一欄的淡色標籤、上色的 ✓ ! ✗、另起一行的淡色提示、組與組之間
//! 一行空白，不加框線；等待時的轉圈。**只在終端機上**：輸出接到管線或檔案、加了 `--plain`、或設了 `TELEPY_PLAIN`
//! 時，每個指令印的是原本那種穩定的格式（給腳本讀的），一個字都不變。所以這裡的東西只管「怎麼擺」，不決定「印什麼」。
//!
//! The layout for people ("quiet grouping"): bold little headings, dim labels aligned in one column, coloured ✓ ! ✗,
//! dim hints on their own line, one blank line between groups, no boxes; and a spinner while waiting. **Only on a
//! terminal**: when the output goes to a pipe or a file, with `--plain`, or with `TELEPY_PLAIN` set, every command
//! prints its stable format (the one scripts read), unchanged to the letter. So this module only decides how things
//! are placed, never what is printed.

use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::color::{self, Stream};
use crate::table;

static PLAIN: AtomicBool = AtomicBool::new(false);

/// `--plain`：一律印給腳本讀的格式。/ `--plain`: always the format scripts read.
pub fn set_plain(plain: bool) {
    PLAIN.store(plain, Ordering::Relaxed);
}

/// 這次要不要用給人看的排版（純函式）：`--plain` / `TELEPY_PLAIN` 關掉；`TELEPY_UI=human|plain` 強制（測試、截圖用）；
/// 否則看那條輸出是不是終端機。
/// Whether the layout for people is used (pure): `--plain` / `TELEPY_PLAIN` turn it off; `TELEPY_UI=human|plain`
/// forces it (tests, screenshots); otherwise it follows whether that stream is a terminal.
pub fn decide(plain_flag: bool, tty: bool, env: impl Fn(&str) -> Option<String>) -> bool {
    let on = |k: &str| env(k).is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    match env("TELEPY_UI").as_deref() {
        Some("human") => return true,
        Some("plain") => return false,
        _ => {}
    }
    !plain_flag && !on("TELEPY_PLAIN") && tty
}

/// 標準輸出用給人看的排版嗎。/ Whether stdout gets the layout for people.
pub fn human() -> bool {
    decide(PLAIN.load(Ordering::Relaxed), std::io::stdout().is_terminal(), |k| std::env::var(k).ok())
}

/// 標準錯誤（訊息、提示）用給人看的排版嗎。/ Whether stderr (messages, hints) gets the layout for people.
pub fn human_err() -> bool {
    decide(PLAIN.load(Ordering::Relaxed), std::io::stderr().is_terminal(), |k| std::env::var(k).ok())
}

/// 一列前面的記號。/ The mark in front of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Ok,
    Warn,
    Bad,
    /// 沒有、關著、不適用。/ Absent, off, not applicable.
    Off,
}

impl Mark {
    pub fn glyph(self) -> &'static str {
        match self {
            Mark::Ok => "✓",
            Mark::Warn => "!",
            Mark::Bad => "✗",
            // ASCII：有些終端機把「–」之類的符號畫成兩格寬，欄位會歪。/ ASCII: some terminals draw "–" and its kin two cells wide, which skews columns.
            Mark::Off => "-",
        }
    }

    fn style(self) -> anstyle::Style {
        match self {
            Mark::Ok => color::GOOD,
            Mark::Warn => color::WARN,
            Mark::Bad => color::BAD,
            Mark::Off => color::DIM,
        }
    }

    /// 上好色的記號。/ The mark, coloured.
    pub fn paint(self, on: bool) -> String {
        color::paint(on, self.style(), self.glyph())
    }
}

/// 一列：記號（可無）、標籤、值，底下可以有提示。/ One row: an optional mark, a label, a value, and hints under it.
#[derive(Debug, Clone)]
pub struct Row {
    pub mark: Option<Mark>,
    pub label: String,
    pub value: String,
    /// 值要用的樣式（健康狀態之類）；沒有 = 原樣。/ A style for the value (a health word, say); none = as it is.
    pub style: Option<anstyle::Style>,
    pub hints: Vec<String>,
}

/// 一組：小標題與它底下的列。/ A group: a little heading and the rows under it.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Row>,
}

impl Group {
    pub fn new(title: &str) -> Group {
        Group { title: title.to_string(), rows: Vec::new() }
    }

    pub fn row(&mut self, label: &str, value: impl Into<String>) -> &mut Row {
        self.rows.push(Row { mark: None, label: label.to_string(), value: value.into(), style: None, hints: Vec::new() });
        self.rows.last_mut().expect("just pushed")
    }

    pub fn marked(&mut self, mark: Mark, label: &str, value: impl Into<String>) -> &mut Row {
        let row = self.row(label, value);
        row.mark = Some(mark);
        row
    }
}

impl Row {
    pub fn styled(&mut self, style: anstyle::Style) -> &mut Row {
        self.style = Some(style);
        self
    }

    pub fn hint(&mut self, text: impl Into<String>) -> &mut Row {
        self.hints.push(text.into());
        self
    }
}

/// 把幾組排出來：標籤在所有組裡對齊成同一欄；同一組裡連續重複的標籤只印第一次（好幾張網卡的 `lan`）；空的組不印。
/// 有任何一列帶記號時，沒記號的列留同樣的位置。
/// Lay the groups out: labels share one column across all groups; a label repeated in a row within a group is printed
/// once (several `lan` interfaces); empty groups are skipped. When any row carries a mark, rows without one keep its place.
pub fn render(groups: &[Group], colour: bool) -> String {
    let groups: Vec<&Group> = groups.iter().filter(|g| !g.rows.is_empty()).collect();
    let label_width = groups.iter().flat_map(|g| g.rows.iter()).map(|r| table::width(&r.label)).max().unwrap_or(0);
    let marks = groups.iter().flat_map(|g| g.rows.iter()).any(|r| r.mark.is_some());
    let mut out = String::new();
    for (i, g) in groups.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if !g.title.is_empty() {
            out.push_str(&color::paint(colour, color::BOLD, &g.title));
            out.push('\n');
        }
        let mut last = "";
        for r in &g.rows {
            let mark = match (marks, r.mark) {
                (false, _) => String::new(),
                (true, Some(m)) => format!("{} ", m.paint(colour)),
                (true, None) => "  ".to_string(),
            };
            let label = if r.label == last { "" } else { r.label.as_str() };
            last = &r.label;
            let pad = " ".repeat(label_width - table::width(label));
            let value = color::paint(colour, r.style.unwrap_or(color::PLAIN), &r.value);
            out.push_str(format!("  {mark}{}{pad}  {value}", color::paint(colour, color::DIM, label)).trim_end());
            out.push('\n');
            let indent = " ".repeat(2 + if marks { 2 } else { 0 } + label_width + 2);
            for h in &r.hints {
                out.push_str(&format!("{indent}{}\n", color::paint(colour, color::DIM, h)));
            }
        }
    }
    out
}

/// 印到標準輸出。/ Print to stdout.
pub fn print(groups: &[Group]) {
    print!("{}", render(groups, color::enabled(Stream::Out)));
}

/// 一句結果（stderr）：給人看時前面有記號；給腳本時就是那句話，跟以前一樣。
/// One line of outcome (stderr): with a mark for people; for scripts just the sentence, as it always was.
pub fn say(mark: Mark, text: &str) {
    if human_err() {
        eprintln!("{} {text}", mark.paint(color::enabled(Stream::Err)));
    } else {
        eprintln!("{text}");
    }
}

/// 同 [`say`]，但印在標準輸出（那句話本身就是這個指令的結果時）。/ Like [`say`], on stdout (when the sentence itself is the command's result).
pub fn say_out(mark: Mark, text: &str) {
    if human() {
        println!("{} {text}", mark.paint(color::enabled(Stream::Out)));
    } else {
        println!("{text}");
    }
}

/// 接在一句結果後面的提示（stderr）：給人看時縮排、淡色；給腳本時是原本那一行。
/// A hint after an outcome (stderr): indented and dim for people; the plain line for scripts.
pub fn hint(text: &str) {
    if human_err() {
        eprintln!("  {}", color::err(color::DIM, text));
    } else {
        eprintln!("{text}");
    }
}

/// 表格底下的一行小結（只給人看；stdout）。/ A summary line under a table (for people only; stdout).
pub fn footer(text: &str) {
    if human() {
        println!("{}", color::out(color::DIM, text));
    }
}

/// 多久以前 / 以後，用一個單位說（`3 hours ago`、`in 2 days`、`just now`）。`delta` = 那個時間減現在（秒）。
/// How long ago or ahead, in one unit (`3 hours ago`, `in 2 days`, `just now`). `delta` = that time minus now (seconds).
pub fn relative(delta: i64) -> String {
    let a = delta.abs();
    let (n, unit) = match a {
        0..=59 => return if delta > 0 { "in a moment".into() } else { "just now".into() },
        60..=3599 => (a / 60, "minute"),
        3600..=86_399 => (a / 3600, "hour"),
        _ => (a / 86_400, "day"),
    };
    let unit = if n == 1 { unit.to_string() } else { format!("{unit}s") };
    if delta > 0 {
        format!("in {n} {unit}")
    } else {
        format!("{n} {unit} ago")
    }
}

/// 伺服器給的時間（RFC 3339）寫成給人看的樣子：這台電腦時區的 `2026-12-03 07:59`，後面括號是相對時間。讀不懂就原樣。
/// A server time (RFC 3339) for people: `2026-12-03 07:59` in this computer's time zone, then how far that is in
/// brackets. Text that can't be read comes back as it is.
pub fn moment(iso: &str, now: i64) -> String {
    let Some(at) = table::parse_iso(iso) else { return iso.to_string() };
    match chrono::TimeZone::timestamp_opt(&chrono::Local, at, 0).single() {
        Some(local) => format!("{} ({})", local.format("%Y-%m-%d %H:%M"), relative(at - now)),
        None => iso.to_string(),
    }
}

/// 把太寬的表格縮到終端機的寬度：一次縮最寬的那一欄，縮到剩 `min` 格為止，被切掉的地方用「…」。回每一欄的寬度上限。
/// Fit a too-wide table into the terminal: the widest column shrinks first, down to `min` cells, with "…" where text
/// was cut. Returns each column's width limit.
pub fn fit_columns(widths: &[usize], gap: usize, max: usize, min: usize) -> Vec<usize> {
    let mut w = widths.to_vec();
    let total = |w: &[usize]| w.iter().sum::<usize>() + gap * w.len().saturating_sub(1);
    while total(&w) > max {
        let Some((i, widest)) = w.iter().copied().enumerate().max_by_key(|(_, x)| *x) else { break };
        if widest <= min {
            break;
        }
        w[i] = widest.saturating_sub(total(&w) - max).max(min);
    }
    w
}

/// 把字切到 `max` 格寬，切掉的話結尾是「…」。/ Cut text to `max` cells, ending in "…" when something was cut.
pub fn clip(text: &str, max: usize) -> String {
    if table::width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let cw = table::width(&c.to_string());
        if used + cw + 1 > max {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

/// 等待中的轉圈那幾格。/ The spinner's frames.
pub const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
/// 多久之後才開始畫（快的事不閃一下）。/ How long before anything is drawn (quick things don't flicker).
const SPIN_AFTER: Duration = Duration::from_millis(350);

/// 能不能畫轉圈：stderr 是終端機、吃控制碼、不是 `--plain`。/ Whether a spinner may be drawn: stderr is a terminal, takes
/// control codes, and this is not `--plain`.
fn can_spin() -> bool {
    human_err() && color::escapes(Stream::Err)
}

/// 等 `work` 做完；超過一下子還沒好就在 stderr 畫「⠋ 說明…」，做完把那一行擦掉。不是終端機時什麼都不畫。
/// Wait for `work`; when it takes more than a moment, "⠋ label…" is drawn on stderr and wiped once it is done. Nothing
/// is drawn when stderr is no terminal.
pub fn wait<T>(label: &str, work: impl FnOnce() -> T) -> T {
    if !can_spin() {
        return work();
    }
    let done = Arc::new(AtomicBool::new(false));
    let (flag, label, colour) = (done.clone(), label.to_string(), color::enabled(Stream::Err));
    let spinner = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut drawn = false;
        let mut frame = 0;
        while !flag.load(Ordering::Relaxed) {
            if started.elapsed() >= SPIN_AFTER {
                let mut err = std::io::stderr().lock();
                let _ = write!(err, "\r\x1b[2K{} {}", color::paint(colour, color::CODE, FRAMES[frame % FRAMES.len()]), color::paint(colour, color::DIM, &format!("{label}…")));
                let _ = err.flush();
                drawn = true;
                frame += 1;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        if drawn {
            let mut err = std::io::stderr().lock();
            let _ = write!(err, "\r\x1b[2K");
            let _ = err.flush();
        }
    });
    let out = work();
    done.store(true, Ordering::Relaxed);
    let _ = spinner.join();
    out
}

/// 大小給人看：`812 B`、`64 KB`、`6.0 MB`、`1.2 GB`（1024 進位）。/ A size for people (1024-based).
pub fn size(n: u64) -> String {
    const K: f64 = 1024.0;
    let f = n as f64;
    if f < K {
        format!("{n} B")
    } else if f < K * K {
        format!("{:.0} KB", f / K)
    } else if f < K * K * K {
        format!("{:.1} MB", f / K / K)
    } else {
        format!("{:.1} GB", f / K / K / K)
    }
}

/// 一段時間給人看：`0.4 s`、`12 s`、`3 min 5 s`。/ A duration for people.
pub fn secs(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 10.0 {
        format!("{s:.1} s")
    } else if s < 60.0 {
        format!("{} s", s.round() as u64)
    } else {
        let s = s.round() as u64;
        format!("{} min {} s", s / 60, s % 60)
    }
}

/// 進度條本身：`━` 是做完的，最後半格是 `╸`，其餘 `─`（淡色）。`width` 格。
/// The bar itself: `━` done, `╸` for a last half cell, `─` (dim) for the rest; `width` cells.
pub fn bar(done: u64, total: u64, width: usize, colour: bool) -> String {
    let halves = if total == 0 { 0 } else { ((done.min(total) as u128 * width as u128 * 2) / total as u128) as usize };
    let (full, half) = (halves / 2, halves % 2 == 1);
    let rest = width - full - usize::from(half);
    let mut on = "━".repeat(full);
    if half {
        on.push('╸');
    }
    format!("{}{}", color::paint(colour, color::CODE, &on), color::paint(colour, color::DIM, &"─".repeat(rest)))
}

/// 這麼久沒收到資料，就不再估速度、改說「幾秒沒有資料」。/ After this long without data the rate gives way to "no data for N s".
pub const STALLED: Duration = Duration::from_secs(3);

/// 下載中那一行（不含開頭的轉圈）：`說明  ━━━━╸────  58%  3.5 / 6.0 MB · 2.1 MB/s · 2.0 s left`。不知道總共多大時只有
/// 已讀與速度。`idle` = 多久沒收到資料，超過 [`STALLED`] 就說「no data for N s」。進度條的寬度只看終端機寬度與總共多大，
/// 先替最長的尾巴（大小、速度、剩餘時間）留好位置，下載中不會一下寬一下窄；放不下就依序不留剩餘時間、速度，條縮到最少
/// 10 格，再不行只剩說明和百分比，整行絕不超過 `cols`。剛開始（不到半秒）不估速度。
/// The download line (without the leading spinner). Without a total only the bytes read and the rate. `idle` = how long
/// no data came; past [`STALLED`] it says "no data for N s". The bar's width depends only on the terminal width and the
/// total: room for the longest tail (sizes, rate, time left) is reserved first, so the bar never jumps while it runs.
/// When `cols` is too narrow the time left goes, then the rate, the bar shrinks to 10 cells, then only the label and
/// the percent are left; the line is never wider than `cols`. No rate is guessed in the first half second.
pub fn progress_line(label: &str, done: u64, total: Option<u64>, elapsed: Duration, idle: Duration, cols: usize, colour: bool) -> String {
    let rate = (elapsed >= Duration::from_millis(500)).then(|| done as f64 / elapsed.as_secs_f64()).filter(|r| *r > 0.0);
    let stalled = (idle >= STALLED).then(|| format!("no data for {} s", idle.as_secs()));
    let dim = |t: &str| color::paint(colour, color::DIM, t);
    let fit = |t: String| clip(&t, cols.saturating_sub(2));
    let Some(total) = total else {
        let mut parts = vec![size(done)];
        parts.extend(stalled.or_else(|| rate.map(|r| format!("{}/s", size(r as u64)))));
        let plain = format!("{label}  {}", parts.join(" · "));
        return if table::width(&plain) + 2 <= cols { format!("{label}  {}", dim(&parts.join(" · "))) } else { fit(plain) };
    };
    let pct = format!("{:>3}%", (done.min(total) as u128 * 100 / total.max(1) as u128));
    // 最長會有多長：已讀最長是「1023 KB」那種 7 格；速度最長「1023.9 MB/s」；剩餘時間最長「99 min 59 s left」。
    // The longest each part gets: bytes read up to 7 cells ("1023 KB"), the rate "1023.9 MB/s", time left "99 min 59 s left".
    let size_w = table::width(&size(total)).max(7) * 2 + 3;
    // (留給尾巴的寬度, 尾巴有什麼：3 = 大小 + 速度 + 剩餘時間、2 = 大小 + 速度、1 = 大小、0 = 沒有尾巴)
    // (room for the tail, what it holds: 3 = sizes + rate + time left, 2 = sizes + rate, 1 = sizes, 0 = no tail)
    let tiers = [(size_w + 3 + 11 + 3 + 16, 3), (size_w + 3 + 11, 2), (size_w, 1), (0, 0)];
    for (reserve, extras) in tiers {
        let fixed = 2 + table::width(label) + 2 + 2 + pct.len() + if extras > 0 { 2 + reserve } else { 0 };
        if fixed + 10 > cols {
            continue;
        }
        let width = (cols - fixed).min(40);
        if extras == 0 {
            return format!("{label}  {}  {}", bar(done, total, width, colour), pct);
        }
        let mut tail = vec![format!("{} / {}", size(done), size(total))];
        if extras >= 2 {
            if let Some(s) = &stalled {
                tail.push(s.clone());
            } else if let Some(r) = rate {
                tail.push(format!("{}/s", size(r as u64)));
                if extras == 3 && done < total {
                    tail.push(format!("{} left", secs(Duration::from_secs_f64(((total - done) as f64 / r).min(5999.0)))));
                }
            }
        }
        return format!("{label}  {}  {}  {}", bar(done, total, width, colour), pct, dim(&tail.join(" · ")));
    }
    fit(format!("{label}  {pct}"))
}

/// 重畫前怎麼回到這一行的開頭。終端機變窄時，會把上次畫的那一行重新折成好幾列（macOS 終端機、iTerm2、Windows
/// Terminal 都這樣），游標停在最後一列：要往上移、再清到畫面底，不然折下去的那幾列會留在畫面上。
/// How to get back to the start of the line before a redraw. A terminal that got narrower reflows the line drawn last
/// into several rows (macOS Terminal, iTerm2, Windows Terminal do), with the cursor on the last one: move up and clear
/// to the end of the screen, or the wrapped rows stay behind.
pub fn back_over(last_width: usize, cols: usize) -> String {
    let rows = if cols == 0 { 1 } else { last_width.max(1).div_ceil(cols) };
    if rows > 1 {
        format!("\r\x1b[{}A\x1b[J", rows - 1)
    } else {
        "\r\x1b[J".to_string()
    }
}

/// 畫面上那一行進度的寬度（0 = 沒有）；Ctrl+C 的處理靠它擦掉。/ The width of the progress line on screen (0 = none); Ctrl+C wipes it.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// 收工了：之後不再畫（Ctrl+C 擦掉之後，畫的執行緒不能又畫回去）。/ Stopped: nothing is drawn after this.
static HALT: AtomicBool = AtomicBool::new(false);

/// 擦掉畫面上的進度那一行（Ctrl+C 時；之後不再畫）。拿著 stderr 的鎖做，畫的執行緒不會插進來。
/// Wipe the progress line on screen (on Ctrl+C; nothing is drawn after it). Done holding stderr's lock, so the drawer can't cut in.
pub fn abandon_progress() {
    let mut err = std::io::stderr().lock();
    HALT.store(true, Ordering::SeqCst);
    let last = LIVE.swap(0, Ordering::SeqCst);
    if last > 0 {
        let cols = crate::tapi::columns(crate::tapi::Out::Stderr).unwrap_or(80);
        let _ = write!(err, "{}", back_over(last, cols));
        let _ = err.flush();
    }
}

/// 跑 `work`，給它一個回報 (已讀, 總共) 的函式；終端機上畫一行進度條（每 80 ms 重畫：轉圈在動、速度與剩餘時間跟著算，
/// 終端機變寬變窄也跟著排），做完擦掉。還沒回報前跟 [`wait`] 一樣只轉圈。回 (結果, 從第一次回報到做完的時間)。
/// 不是終端機時什麼都不畫。/ Run `work` with a function that reports (read, total). On a terminal a progress line is
/// redrawn every 80 ms (the spinner turns, rate and time left are worked out, a resized terminal is followed) and wiped
/// at the end; before the first report it is a spinner as in [`wait`]. Returns (the result, the time from the first
/// report to the end). Nothing is drawn when stderr is no terminal.
pub fn with_progress<T>(label: &str, work: impl FnOnce(&dyn Fn(u64, Option<u64>)) -> T) -> (T, Duration) {
    // 已讀、總共（0 = 不知道）、第一次回報與最後一次有新資料的時間（從 `origin` 算的毫秒 + 1；0 = 還沒）。
    // Read, total (0 = unknown), the first report and the last new data (ms since `origin` + 1; 0 = none yet).
    struct State {
        done: AtomicU64,
        total: AtomicU64,
        first: AtomicU64,
        fresh: AtomicU64,
    }
    let origin = std::time::Instant::now();
    let stamp = move || origin.elapsed().as_millis() as u64 + 1;
    let state = Arc::new(State { done: AtomicU64::new(0), total: AtomicU64::new(0), first: AtomicU64::new(0), fresh: AtomicU64::new(0) });
    let report = {
        let state = state.clone();
        move |done: u64, total: Option<u64>| {
            let now = stamp();
            let _ = state.first.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
            state.total.store(total.unwrap_or(0), Ordering::Relaxed);
            if state.done.swap(done, Ordering::Relaxed) != done || state.fresh.load(Ordering::Relaxed) == 0 {
                state.fresh.store(now, Ordering::Relaxed);
            }
        }
    };
    let since = move |at: u64| if at == 0 { Duration::ZERO } else { origin.elapsed().saturating_sub(Duration::from_millis(at - 1)) };
    if !can_spin() {
        let out = work(&report);
        return (out, since(state.first.load(Ordering::Relaxed)));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let drawer = {
        let (stop, state, label, colour) = (stop.clone(), state.clone(), label.to_string(), color::enabled(Stream::Err));
        std::thread::spawn(move || {
            let mut frame = 0;
            while !stop.load(Ordering::Relaxed) {
                if origin.elapsed() >= SPIN_AFTER {
                    let cols = crate::tapi::columns(crate::tapi::Out::Stderr).unwrap_or(80);
                    // 留最後一欄不寫：寫滿一整列時有的終端機會先換行。/ Keep the last column free: a full row makes some terminals wrap.
                    let room = cols.saturating_sub(1).max(1);
                    let spin = color::paint(colour, color::CODE, FRAMES[frame % FRAMES.len()]);
                    let first = state.first.load(Ordering::Relaxed);
                    let line = if first == 0 {
                        color::paint(colour, color::DIM, &clip(&format!("{label}…"), room.saturating_sub(2)))
                    } else {
                        let total = Some(state.total.load(Ordering::Relaxed)).filter(|&t| t > 0);
                        progress_line(&label, state.done.load(Ordering::Relaxed), total, since(first), since(state.fresh.load(Ordering::Relaxed)), room, colour)
                    };
                    let mut err = std::io::stderr().lock();
                    if HALT.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = write!(err, "{}{spin} {line}", back_over(LIVE.load(Ordering::SeqCst), cols));
                    let _ = err.flush();
                    LIVE.store(2 + visible_width(&line), Ordering::SeqCst);
                    frame += 1;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            let mut err = std::io::stderr().lock();
            let last = LIVE.swap(0, Ordering::SeqCst);
            if last > 0 {
                let cols = crate::tapi::columns(crate::tapi::Out::Stderr).unwrap_or(80);
                let _ = write!(err, "{}", back_over(last, cols));
                let _ = err.flush();
            }
        })
    };
    let out = work(&report);
    stop.store(true, Ordering::Relaxed);
    let _ = drawer.join();
    (out, since(state.first.load(Ordering::Relaxed)))
}

/// 去掉顏色碼之後的寬度。/ The width without colour codes.
fn visible_width(text: &str) -> usize {
    table::width(&crate::tapi::strip_ansi(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_durations_read_like_people_write_them() {
        assert_eq!([size(812), size(64 * 1024), size(6_291_456), size(3 << 30)], ["812 B", "64 KB", "6.0 MB", "3.0 GB"]);
        assert_eq!([secs(Duration::from_millis(400)), secs(Duration::from_secs(12)), secs(Duration::from_secs(185))], ["0.4 s", "12 s", "3 min 5 s"]);
    }

    /// 整格、半格、空的：寬度永遠剛好；超過總數也不會畫出界。/ Full, half and empty cells: always exactly `width`; never past the end.
    #[test]
    fn the_bar_fills_by_half_cells() {
        assert_eq!(bar(0, 100, 10, false), "──────────");
        assert_eq!(bar(50, 100, 10, false), "━━━━━─────");
        assert_eq!(bar(55, 100, 10, false), "━━━━━╸────");
        assert_eq!(bar(100, 100, 10, false), "━━━━━━━━━━");
        assert_eq!(bar(500, 100, 10, false), "━━━━━━━━━━");
        assert_eq!(bar(3, 0, 4, false), "────");
        for done in 0..=100 {
            assert_eq!(table::width(&bar(done, 100, 17, false)), 17);
        }
    }

    /// 寬的時候什麼都有；變窄依序拿掉剩餘時間、速度，最後只剩說明和百分比；整行絕不超過給的寬度。
    /// Wide: everything; narrower drops the time left, then the rate, then the bar; never wider than the room given.
    #[test]
    fn the_progress_line_fits_the_terminal() {
        let mb = 1024 * 1024;
        let zero = Duration::ZERO;
        let at = |cols| progress_line("Downloading", 3 * mb, Some(6 * mb), Duration::from_secs(2), zero, cols, false);
        assert_eq!(at(120), format!("Downloading  {}{}   50%  3.0 MB / 6.0 MB · 1.5 MB/s · 2.0 s left", "━".repeat(20), "─".repeat(20)));
        let tiers: Vec<(usize, &str)> = (8..140)
            .map(|c| (c, if at(c).contains("left") { "left" } else if at(c).contains("/s") { "rate" } else if at(c).contains(" / ") { "sizes" } else if at(c).contains('━') { "bar" } else { "pct" }))
            .collect();
        let order = ["pct", "bar", "sizes", "rate", "left"];
        assert!(at(40).contains('━') && at(40).ends_with("50%") && at(50).contains(" / "), "narrow terminals still get a bar: {:?} {:?}", at(40), at(50));
        assert!(tiers.windows(2).all(|w| order.iter().position(|o| *o == w[0].1) <= order.iter().position(|o| *o == w[1].1)), "{tiers:?}");
        for cols in 2..140 {
            assert!(2 + table::width(&at(cols)) <= cols.max(3), "{cols}: {:?}", at(cols));
        }
        // 剛開始不猜速度；不知道總共多大時只有已讀與速度。/ No rate guessed at first; without a total, bytes and rate only.
        assert!(!progress_line("Downloading", 10, Some(100), Duration::from_millis(100), zero, 120, false).contains("/s"));
        assert_eq!(progress_line("Downloading", 3 * mb, None, Duration::from_secs(3), zero, 120, false), "Downloading  3.0 MB · 1.0 MB/s");
    }

    /// 進度條的寬度只看終端機寬度與總共多大：從 0% 到 100%、速度出現與否、卡住與否，都不會一下寬一下窄。
    /// The bar's width depends only on the terminal and the total: 0 → 100 %, with or without a rate, stalled or not.
    #[test]
    fn the_bar_never_jumps_while_it_runs() {
        let total = 3_774_873u64;
        for cols in [60usize, 80, 100, 200] {
            let widths: std::collections::BTreeSet<usize> = (0..=40)
                .flat_map(|step| {
                    let done = total * step / 40;
                    [(Duration::from_millis(100), Duration::ZERO), (Duration::from_secs(step + 1), Duration::ZERO), (Duration::from_secs(9), Duration::from_secs(7))]
                        .map(|(elapsed, idle)| progress_line("Downloading", done, Some(total), elapsed, idle, cols, false).chars().filter(|c| matches!(c, '━' | '╸' | '─')).count())
                })
                .collect();
            assert_eq!(widths.len(), 1, "cols {cols}: {widths:?}");
        }
    }

    #[test]
    fn a_stalled_download_says_so_instead_of_a_rate() {
        let line = progress_line("Downloading", 1000, Some(4000), Duration::from_secs(10), Duration::from_secs(5), 120, false);
        assert!(line.ends_with("· no data for 5 s") && !line.contains("/s"), "{line}");
        let line = progress_line("Downloading", 1000, None, Duration::from_secs(10), Duration::from_secs(4), 120, false);
        assert!(line.ends_with("· no data for 4 s"), "{line}");
    }

    /// 終端機變窄：上次那一行被折成幾列，就往上移幾列再清。/ A narrower terminal: move up over the rows the last line was folded into.
    #[test]
    fn redraws_climb_over_a_line_the_terminal_folded() {
        assert_eq!(back_over(0, 80), "\r\x1b[J");
        assert_eq!(back_over(79, 80), "\r\x1b[J");
        assert_eq!(back_over(79, 40), "\r\x1b[1A\x1b[J");
        assert_eq!(back_over(100, 30), "\r\x1b[3A\x1b[J");
    }

    #[test]
    fn the_layout_for_people_is_only_for_a_terminal() {
        let none = |_: &str| None;
        assert!(decide(false, true, none));
        assert!(!decide(false, false, none), "a pipe gets the stable format");
        assert!(!decide(true, true, none), "--plain");
        assert!(!decide(false, true, |k| (k == "TELEPY_PLAIN").then(|| "1".to_string())));
        assert!(decide(false, true, |k| (k == "TELEPY_PLAIN").then(|| "0".to_string())));
        assert!(decide(true, false, |k| (k == "TELEPY_UI").then(|| "human".to_string())), "forced for tests and screenshots");
        assert!(!decide(false, true, |k| (k == "TELEPY_UI").then(|| "plain".to_string())));
    }

    #[test]
    fn groups_share_one_label_column() {
        let mut signin = Group::new("Sign-in");
        signin.marked(Mark::Ok, "server", "https://telepy.example.com");
        signin.marked(Mark::Warn, "expiry", "2026-12-03 (2 days left)").hint("sign in again: telepy login <url>");
        let mut here = Group::new("This computer");
        here.marked(Mark::Ok, "ssh config dir", "~/.ssh/telepy");
        here.marked(Mark::Bad, "ssh", "not found on PATH");
        let empty = Group::new("Nothing here");
        let text = render(&[signin, empty, here], false);
        assert_eq!(
            text,
            "Sign-in\n  ✓ server          https://telepy.example.com\n  ! expiry          2026-12-03 (2 days left)\n                    sign in again: telepy login <url>\n\nThis computer\n  ✓ ssh config dir  ~/.ssh/telepy\n  ✗ ssh             not found on PATH\n"
        );
    }

    #[test]
    fn rows_without_marks_and_repeated_labels() {
        let mut g = Group::new("Addresses");
        g.row("address", "203.0.113.7 (TW, Example Net)");
        g.row("lan", "192.168.1.20/24 (eth0)");
        g.row("lan", "10.0.0.5/24 (wlan0)");
        g.row("connected", "since 2026-11-25 13:13");
        assert_eq!(render(&[g], false), "Addresses\n  address    203.0.113.7 (TW, Example Net)\n  lan        192.168.1.20/24 (eth0)\n             10.0.0.5/24 (wlan0)\n  connected  since 2026-11-25 13:13\n");
        // 顏色只包在字外面：拿掉控制碼就是同一份文字。/ Colour only wraps the text: without the codes it is the same text.
        let mut g = Group::new("Tunnel");
        g.marked(Mark::Ok, "health", "online").styled(color::GOOD);
        let coloured = render(std::slice::from_ref(&g), true);
        let stripped: String = {
            let mut out = String::new();
            let mut chars = coloured.chars();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    for d in chars.by_ref() {
                        if d == 'm' {
                            break;
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        assert_eq!(stripped, render(&[g], false));
        assert!(coloured.contains('\x1b'));
    }

    #[test]
    fn wide_tables_fit_the_terminal() {
        // 最寬的那一欄先縮。/ The widest column gives way first.
        assert_eq!(fit_columns(&[6, 11, 80, 7], 2, 60, 12), [6, 11, 30, 7]);
        // 本來就放得下：不動。/ Already fits: untouched.
        assert_eq!(fit_columns(&[6, 11, 20], 2, 80, 12), [6, 11, 20]);
        // 縮到下限就不再縮（寧可讓終端機折行，也不把每一欄都切成看不懂）。/ Nothing shrinks below the minimum.
        assert_eq!(fit_columns(&[40, 40], 2, 20, 12), [12, 12]);
        assert_eq!(clip("tunnels:read ssh:exec ssh:files", 14), "tunnels:read …");
        assert_eq!(clip("short", 14), "short");
        assert_eq!(table::width(&clip("通道通道通道通道", 9)), 9);
    }

    #[test]
    fn times_for_people() {
        assert_eq!(relative(-5), "just now");
        assert_eq!(relative(-60), "1 minute ago");
        assert_eq!(relative(-3 * 3600), "3 hours ago");
        assert_eq!(relative(2 * 86_400 + 5), "in 2 days");
        assert_eq!(relative(86_400), "in 1 day");
        assert_eq!(moment("not a time", 0), "not a time");
        let shown = moment("2026-12-02T23:59:59Z", table::parse_iso("2026-12-01T00:00:00Z").unwrap());
        assert!(shown.starts_with("2026-12-0") && shown.ends_with("(in 1 day)"), "{shown}");
    }

    #[test]
    fn the_spinner_has_one_cell_frames() {
        assert!(FRAMES.iter().all(|f| table::width(f) == 1));
    }
}
