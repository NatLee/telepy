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
use std::sync::atomic::{AtomicBool, Ordering};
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

#[cfg(test)]
mod tests {
    use super::*;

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
