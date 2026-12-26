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
use std::time::{Duration, Instant};

use telepy_carrier::Locked;

use crate::color::{self, Stream};
use crate::lang::noun::{self, Noun};
use crate::{lang, table};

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

/// 使用者明說要給腳本的格式嗎（`--plain`、`TELEPY_PLAIN`、`TELEPY_UI=plain`）——不是因為輸出接到管線。要傳給另外啟動的
/// 那一半（`sudo telepy _vpn …`：sudo 不帶環境變數過去）時用。
/// Whether the script format was asked for outright (`--plain`, `TELEPY_PLAIN`, `TELEPY_UI=plain`) — not merely because
/// the output is a pipe. For handing the choice to a half started separately (`sudo telepy _vpn …`: sudo passes no
/// environment on).
pub fn forced_plain() -> bool {
    !decide(PLAIN.load(Ordering::Relaxed), true, |k| std::env::var(k).ok())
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

/// 一列：記號（可無）、標籤、值，底下可以有要照抄的指令與提示。/ One row: an optional mark, a label, a value, and under it commands to copy and hints.
#[derive(Debug, Clone)]
pub struct Row {
    pub mark: Option<Mark>,
    pub label: String,
    pub value: String,
    /// 值要用的樣式（健康狀態之類）；沒有 = 原樣。/ A style for the value (a health word, say); none = as it is.
    pub style: Option<anstyle::Style>,
    /// 要照抄的指令，一行一條：指令的顏色、**不折行**（折了複製下來就斷了；太長交給終端機自己折）。值是空的時候，
    /// 第一條接在標籤後面。
    /// Commands to copy, one a line: in the command colour and **never wrapped** (a wrapped command copies broken; the
    /// terminal folds one that is too long). With an empty value the first one follows the label.
    pub code: Vec<String>,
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

    // 回傳剛放進去的那一列：`at` 就是它的位置，一定在範圍內。`Vec::push_mut` 正是做這件事，但比這個 crate 要求的
    // 最低 Rust 版本新。/ Returns the row just pushed: `at` is its position, always in range. `Vec::push_mut` does
    // exactly this, but is newer than this crate's minimum Rust.
    #[allow(clippy::indexing_slicing)]
    pub fn row(&mut self, label: &str, value: impl Into<String>) -> &mut Row {
        let at = self.rows.len();
        self.rows.push(Row { mark: None, label: label.to_string(), value: value.into(), style: None, code: Vec::new(), hints: Vec::new() });
        &mut self.rows[at]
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

    pub fn code(&mut self, line: impl Into<String>) -> &mut Row {
        self.code.push(line.into());
        self
    }
}

/// 把幾組排出來：標籤在所有組裡對齊成同一欄；同一組裡連續重複的標籤只印第一次（好幾張網卡的 `lan`）；空的組不印。
/// 有任何一列帶記號時，沒記號的列留同樣的位置。不折行（寬度不限）；終端機上用 [`render_to`]。
/// Lay the groups out: labels share one column across all groups; a label repeated in a row within a group is printed
/// once (several `lan` interfaces); empty groups are skipped. When any row carries a mark, rows without one keep its place.
/// Nothing is wrapped (no width limit); a terminal gets [`render_to`].
pub fn render(groups: &[Group], colour: bool) -> String {
    render_to(groups, colour, usize::MAX)
}

/// 值那一欄至少要有這麼寬，不然值改排在標籤底下（很窄的終端機、很長的標籤）。
/// The value column needs at least this much room; otherwise values go under their labels (a very narrow terminal, very long labels).
const VALUE_MIN: usize = 16;

/// 同 [`render`]，但整份不超過 `width` 格（要照抄的指令除外：不拆開）：值與提示在自己的那一欄裡折行（接下去的行對齊
/// 那一欄），值那一欄剩不到 [`VALUE_MIN`] 格時改排在標籤底下。
/// Like [`render`], but never wider than `width` (except a command to copy, which is not broken): values and hints wrap
/// inside their own column (the following lines start in that column), and when fewer than [`VALUE_MIN`] cells are left
/// for it, values go under their labels.
pub fn render_to(groups: &[Group], colour: bool, width: usize) -> String {
    let groups: Vec<&Group> = groups.iter().filter(|g| !g.rows.is_empty()).collect();
    let label_width = groups.iter().flat_map(|g| g.rows.iter()).map(|r| table::width(&r.label)).max().unwrap_or(0);
    let marks = groups.iter().flat_map(|g| g.rows.iter()).any(|r| r.mark.is_some());
    let label_col: usize = if marks { 4 } else { 2 };
    // 沒有任何標籤（一串帶記號的句子）：值直接接在記號後面。/ No labels at all (a list of marked sentences): the value follows the mark.
    let gap = if label_width == 0 { 0 } else { 2 };
    let stacked = label_width > 0 && width < label_col.saturating_add(label_width).saturating_add(gap).saturating_add(VALUE_MIN);
    let value_col = if stacked { label_col.saturating_add(2) } else { label_col.saturating_add(label_width).saturating_add(gap) };
    let room = width.saturating_sub(value_col).max(1);
    let indent = " ".repeat(value_col);
    // 值與提示裡的網址是超連結（清掉控制字元之後才包，包的是我們自己的序列）。/ URLs in values and hints become links (added after cleaning: the sequences are our own).
    let links = colour && color::links();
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
            // 這一列在值那一欄的每一行：值（折行）、指令（不折）、提示（折行、淡色）。
            // Every line of this row in the value column: the value (wrapped), commands (never wrapped), hints (wrapped, dim).
            let mut body: Vec<String> = Vec::new();
            if !r.value.is_empty() || r.code.is_empty() {
                // 值與提示可能是別人的字：控制字元不進來（見 `crate::clean`；換行留著，折行會照它斷）。
                // A value or a hint may be someone else's text: no control characters (see `crate::clean`; newlines stay, the wrapping breaks on them).
                body.extend(wrap(&linkify(&crate::clean::text(&r.value), links), room).iter().map(|l| color::paint(colour, r.style.unwrap_or(color::PLAIN), l)));
            }
            body.extend(r.code.iter().map(|c| color::paint(colour, color::CODE, c)));
            body.extend(r.hints.iter().flat_map(|h| prose(&linkify(&crate::clean::text(h), links), room, room)).map(|l| color::paint(colour, color::DIM, &l)));
            let mut body = body.into_iter();
            if stacked {
                // 重複的標籤（第二張網卡）不再印一次標籤那一行。/ A repeated label (a second interface) gets no label line of its own.
                if !label.is_empty() {
                    out.push_str(format!("  {mark}{}", color::paint(colour, color::DIM, label)).trim_end());
                    out.push('\n');
                }
            } else {
                let pad = " ".repeat(label_width.saturating_sub(table::width(label)).saturating_add(gap));
                out.push_str(format!("  {mark}{}{pad}{}", color::paint(colour, color::DIM, label), body.next().unwrap_or_default()).trim_end());
                out.push('\n');
            }
            for l in body {
                out.push_str(format!("{indent}{l}").trim_end());
                out.push('\n');
            }
        }
    }
    out
}

/// 印到標準輸出：給人看時照終端機的寬度折行；接到管線、`--plain` 時不折（跟以前一樣，一列一行）。
/// Print to stdout: wrapped to the terminal's width for people; into a pipe or with `--plain` nothing wraps (a row
/// is a line, as it always was).
pub fn print(groups: &[Group]) {
    let width = if human() { prose_width(Stream::Out) } else { usize::MAX };
    out!("{}", render_to(groups, color::enabled(Stream::Out), width));
}

/// 同 [`print`]，印到標準錯誤。/ Like [`print`], on stderr.
pub fn eprint(groups: &[Group]) {
    let width = if human_err() { prose_width(Stream::Err) } else { usize::MAX };
    eout!("{}", render_to(groups, color::enabled(Stream::Err), width));
}

/// 散文最寬幾格：一行再長就不好讀，寬螢幕上也不拉到底。/ Prose is never wider than this: longer lines are hard to read, however wide the window.
pub const PROSE_MAX: usize = 100;
/// 再窄也只折到這裡（更窄的終端機自己會再折）。/ Never wrapped narrower than this (a narrower terminal folds the rest itself).
pub const PROSE_MIN: usize = 24;

/// 這條輸出有幾格寬（純函式）：終端機的寬度；不是終端機時（給人看的排版是強制的：測試、截圖、範例取樣）看 `COLUMNS`，
/// 再沒有就 [`PROSE_MAX`]。
/// How wide a stream is (pure): the terminal's width; when it is no terminal (the layout for people is forced: tests,
/// screenshots, sampling the examples) `COLUMNS`, else [`PROSE_MAX`].
pub fn columns_from(tty: Option<usize>, env: impl Fn(&str) -> Option<String>) -> usize {
    tty.or_else(|| env("COLUMNS").and_then(|v| v.trim().parse::<usize>().ok()).filter(|w| *w > 0)).unwrap_or(PROSE_MAX)
}

/// 這條輸出有幾格寬。/ How wide this stream is.
pub fn columns(stream: Stream) -> usize {
    let tty = crate::tapi::columns(match stream {
        Stream::Out => crate::tapi::Out::Stdout,
        Stream::Err => crate::tapi::Out::Stderr,
    });
    columns_from(tty, |k| std::env::var(k).ok())
}

/// `cols` 格寬的終端機上，散文折到幾格：留最後一格不寫（寫滿一整列時有的終端機會先換行、多出一行空白），
/// 最多 [`PROSE_MAX`]、最少 [`PROSE_MIN`]。
/// How wide prose is wrapped on a terminal of `cols` cells: the last column stays free (a full row makes some terminals
/// wrap first, leaving a blank line), at most [`PROSE_MAX`], at least [`PROSE_MIN`].
pub fn fit_prose(cols: usize) -> usize {
    cols.saturating_sub(1).clamp(PROSE_MIN, PROSE_MAX)
}

/// 這條輸出上散文折到幾格。/ How wide prose is wrapped on this stream.
pub fn prose_width(stream: Stream) -> usize {
    fit_prose(columns(stream))
}

/// 一行拆成字，每個字帶著它前面有幾個空白（同一行裡照原樣留著：`a  b` 的兩格不會變一格）。反引號裡的東西
/// （`telepy login <url>`）與雙引號裡的東西（`"my laptop"`、`"$(telepy completions zsh)"`）是一個字，不從中間折開。
/// A line as words, each with the number of blanks before it (kept as they were on the same line: the two blanks of
/// `a  b` stay two). What is inside backticks (`telepy login <url>`) or double quotes (`"my laptop"`,
/// `"$(telepy completions zsh)"`) is one word, never broken across lines.
///
/// `cjk`：中日文的句子才在字與字之間折。英文的句子只在空白折，裡面夾著中文的裝置名稱也不從中間拆開。
/// `cjk`: only a Chinese or Japanese sentence breaks between characters. An English one breaks at blanks alone, so a
/// device's Chinese name in it stays whole.
fn atoms(line: &str, cjk: bool) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let (mut gap, mut word, mut code, mut quoted) = (0usize, String::new(), false, false);
    for c in line.chars() {
        if c == '`' {
            code = !code;
        }
        if c == '"' && !code {
            quoted = !quoted;
        }
        if (c == ' ' || c == '\t') && !code && !quoted {
            if !word.is_empty() {
                out.push((gap, std::mem::take(&mut word)));
                gap = 0;
            }
            gap = gap.saturating_add(1);
        } else {
            // 中日文沒有空白：兩個字之間就能折（接在一起，前面 0 個空白）。反引號與引號裡的照舊整個留著。
            // Chinese and Japanese have no blanks: a line may break between two characters (they join with 0 blanks before
            // them). What is inside backticks or quotes still stays whole.
            let mark = c == '`' || (c == '"' && !code);
            let (opens, closes) = (mark && (code || quoted), mark && !code && !quoted);
            if cjk && !closes && (opens || (!code && !quoted)) && word.chars().next_back().is_some_and(|before| may_break(before, c)) {
                out.push((gap, std::mem::take(&mut word)));
                gap = 0;
            }
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push((gap, word));
    }
    // 兩種要黏在一起的：
    // 1. 冒號後面的指令（`Fix: telepy keys check box@pi --yes`、`Connect with: ssh box`）：整條一起留在這一行或一起到
    //    下一行。指令到這一行結尾、兩格以上的空白或左括號（後面是說明）為止；單引號裡的（`'group:ops (a)'`）不算。
    // 2. 旗標與它的值（`--probe 192.168.1.20:22`）：折在中間，下一行開頭就是一個沒頭沒尾的值。值要「看起來像值」
    //    （有數字或標點）：`--plain or …` 的 or 是句子的一部分，不黏。
    // Two things are glued:
    // 1. A command after a colon (`Fix: telepy keys check box@pi --yes`, `Connect with: ssh box`): it stays on this
    //    line whole or moves to the next whole. It ends at the end of the line, at two or more blanks, or at an
    //    opening bracket (what follows explains it); not at those inside single quotes (`'group:ops (a)'`).
    // 2. A flag and its value (`--probe 192.168.1.20:22`): broken between them, the next line would start with a
    //    value out of nowhere. The value has to look like one (a digit or a punctuation mark in it): the "or" of
    //    `--plain or …` belongs to the sentence and is left alone.
    let is_flag = |w: &str| w.strip_prefix("--").is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    let is_value = |w: &str| !w.starts_with(['(', '-']) && w.trim_end_matches(['.', ',', ';', ':', ')']).chars().any(|c| !c.is_ascii_alphabetic());
    let mut merged: Vec<(usize, String)> = Vec::with_capacity(out.len());
    // 後面還有幾個字帶著單引號：開了而沒有另一個來關的是撇號。/ How many words with a single quote are still to come: one that nothing closes is an apostrophe.
    let mut quotes = out.iter().filter(|(_, word)| word.contains('\'')).count();
    let (mut command, mut quote) = (false, false);
    for (gap, word) in out {
        quotes = quotes.saturating_sub(usize::from(word.contains('\'')));
        if let Some(last) = merged.last_mut() {
            // 前面 0 個空白的是中日文裡切開的：指令裡的中文名稱（`ssh 機房-東京`）要黏回去。
            // No blank before it = cut between Chinese or Japanese characters: a name inside the command (`ssh 機房-東京`) is put back together.
            let of_command = command && (quote || (gap <= 1 && !word.starts_with(['(', '（']) && !last.1.ends_with(['。', '，', '、', '；'])));
            if of_command || (gap == 1 && is_flag(&last.1) && is_value(&word)) {
                last.1.push_str(&" ".repeat(gap));
                last.1.push_str(&word);
                quote = of_command && quotes > 0 && in_quotes(&word, quote);
                continue;
            }
        }
        quote = false;
        command = COMMANDS.contains(&word.as_str()) && merged.last().is_some_and(|(_, prev)| prev.ends_with([':', '：']));
        merged.push((gap, word));
    }
    merged
}

/// 讀完這個字，單引號還開著沒有（shell 的規則：反斜線只在引號外面有用）。/ Whether a single quote is open after this word, by the shell's rules (a backslash counts only outside them).
fn in_quotes(word: &str, open: bool) -> bool {
    let (mut open, mut escaped) = (open, false);
    for c in word.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if !open => escaped = true,
            '\'' => open = !open,
            _ => {}
        }
    }
    open
}

/// 沒有空白的兩個字元之間能不能折行：至少一個是中日文（佔兩格的字），而且標點不會落單——句讀、右括號、小寫假名與長音
/// 不放在行首，左括號不留在行尾。兩個都不是中日文的（一個英文字、一個網址裡面）不折，跟以前一樣。
/// Whether a line may break between two characters with no blank between them: at least one is Chinese or Japanese (two
/// cells wide), and no punctuation is left alone — closing marks, small kana and the long-vowel mark never start a
/// line, opening brackets never end one. Between two others (inside an English word or a URL): no, as before.
/// 接在前一個字上的（濁點、組合用的符號、膚色、ZWJ 串起來的表情）也不拆開。
/// Nor before what belongs to the character in front of it (combining marks, skin tones, emoji joined with ZWJ).
fn may_break(before: char, after: char) -> bool {
    const NOT_FIRST: &str = "、。，．・：；！？）」』】〕》〉…‥ー〜～々ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ％,.:;!?)]}%";
    const NOT_LAST: &str = "（「『【〔《〈([{";
    let cells = |c: char| table::width(c.encode_utf8(&mut [0; 4]));
    let of_the_one_before = matches!(after, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{20d0}'..='\u{20ff}' | '\u{3099}' | '\u{309a}' | '\u{fe00}'..='\u{fe0f}' | '\u{ff9e}' | '\u{ff9f}' | '\u{1f3fb}'..='\u{1f3ff}');
    let joined = before == '\u{200d}' || of_the_one_before;
    (cells(before) == 2 || cells(after) == 2) && !joined && !NOT_FIRST.contains(after) && !NOT_LAST.contains(before)
}

/// 句子裡冒號後面接這些字，就是一條要照抄的指令。/ After a colon in a sentence, these words start a command to copy.
const COMMANDS: [&str; 7] = ["telepy", "ssh", "scp", "sftp", "rsync", "curl", "eval"];

/// 不換行空白：呼叫的人用它把「47 KB」這種不該拆開的東西黏在一起；折完行印出來的是一般的空白。
/// A no-break space: callers glue what must not be split ("47 KB") with it; what is printed after wrapping is an
/// ordinary blank.
pub const GLUE: char = '\u{a0}';

/// 超連結的開頭與結尾（OSC 8）。/ The start and end of a hyperlink (OSC 8).
const LINK_END: &str = "\x1b]8;;\x1b\\";

fn link_start(url: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\")
}

/// 一段字裡的 `http(s)://` 網址都包成終端機的超連結（OSC 8；純函式）。看得到的字一個都不變：不認得的終端機
/// 根本不會收到（[`color::links`]），認得的就算網址被折成兩行，兩段點下去都是整個網址。網址從空白、開括號或引號
/// 後面開始，到空白或不屬於網址的字元為止；結尾的標點（`.` `,` `)` 這些）不算網址的一部分。
/// Every `http(s)://` URL in a passage wrapped as a terminal hyperlink (OSC 8; pure). Not a visible character changes:
/// a terminal that doesn't take them never gets one ([`color::links`]), and in one that does, both halves of a URL
/// wrapped onto two lines open the whole URL. A URL starts after a blank, an opening bracket or a quote and ends at a
/// blank or a character URLs don't hold; punctuation at its end (`.` `,` `)` and the like) is not part of it.
pub fn linkify(text: &str, on: bool) -> String {
    if !on || !text.contains("://") {
        return text.to_string();
    }
    let ok = |c: char| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '\'' | '`' | '\\' | '{' | '}' | '|' | '^');
    let mut out = String::with_capacity(text.len().saturating_add(32));
    let mut i = 0;
    while let Some((before, rest)) = text.split_at_checked(i) {
        let Some(c) = rest.chars().next() else { break };
        let starts = rest.starts_with("https://") || rest.starts_with("http://");
        let after_boundary = before.chars().next_back().is_none_or(|p| p.is_whitespace() || matches!(p, '(' | '[' | '<' | '"' | '\'' | '`'));
        if starts && after_boundary {
            let mut url = rest.split(|c: char| !ok(c)).next().unwrap_or_default();
            let mut chars = url.chars();
            // 結尾的標點不算；括號只有沒配對時才不算（`…/wiki/Foo_(bar)` 留著）。/ Trailing punctuation is left out; a bracket only when unmatched.
            while let Some(last) = chars.next_back() {
                let unmatched = |open: char, close: char| url.matches(close).count() > url.matches(open).count();
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?') || (last == ')' && unmatched('(', ')')) || (last == ']' && unmatched('[', ']')) {
                    url = chars.as_str();
                } else {
                    break;
                }
            }
            if url.split_once("://").is_some_and(|(_, host)| !host.is_empty()) {
                out.push_str(&link_start(url));
                out.push_str(url);
                out.push_str(LINK_END);
                i = i.saturating_add(url.len());
                continue;
            }
        }
        out.push(c);
        i = i.saturating_add(c.len_utf8());
    }
    out
}

/// 從一個太長的字前面切下最多 `max` 格（至少一個字元；顏色碼與超連結不算寬度、也不從中間切）。回 (切下的, 剩下的)。
/// 從超連結中間切開時，前一段在切口關上連結、後一段重新打開同一個連結：兩行都點得到整個網址。
/// Cut at most `max` cells off the front of a word that is too long (at least one character; colour codes and
/// hyperlinks have no width and are never cut through). Returns (the cut, the rest). Cut inside a hyperlink, the
/// first part closes the link at the cut and the rest opens the same link again: both lines open the whole URL.
fn cut(word: &str, max: usize) -> (String, String) {
    let mut used: usize = 0;
    let mut i = 0;
    let mut coloured = false;
    let mut open: Option<&str> = None;
    // 可以切的地方：(位元組位置, 到那裡的寬度, 那裡開著的連結)。/ Places to cut: (byte, width so far, the link open there).
    let mut seps: Vec<(usize, usize, Option<&str>)> = Vec::new();
    let mut at_overflow = word.len();
    while let Some(rest) = word.get(i..) {
        let Some(c) = rest.chars().next() else { break };
        if let Some(csi) = rest.strip_prefix("\x1b[") {
            let n = csi.find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |k| k.saturating_add(3));
            coloured = true;
            i = i.saturating_add(n);
            continue;
        }
        if rest.starts_with("\x1b]") {
            let n = rest.find('\x07').map(|k| k.saturating_add(1)).into_iter().chain(rest.find("\x1b\\").map(|k| k.saturating_add(2))).min().unwrap_or(rest.len());
            let Some(seq) = rest.get(..n) else { break };
            open = seq.strip_prefix("\x1b]8;").and_then(|p| p.split_once(';')).and_then(|(_, u)| u.strip_suffix("\x1b\\").or_else(|| u.strip_suffix('\x07'))).filter(|u| !u.is_empty()).map(|_| seq);
            i = i.saturating_add(n);
            continue;
        }
        let w = table::width(c.encode_utf8(&mut [0; 4]));
        if used > 0 && used.saturating_add(w) > max {
            at_overflow = i;
            break;
        }
        used = used.saturating_add(w);
        i = i.saturating_add(c.len_utf8());
        if matches!(c, '/' | '\\' | ',' | ':' | ';' | '=' | '&' | '?') {
            seps.push((i, used, open));
        }
    }
    // 沒有超寬或位元組位置無效時，保留整個字。/ Keep the word intact if it fits or a byte offset is invalid.
    if at_overflow == word.len() {
        return (word.to_string(), String::new());
    }
    // 路徑、網址：後半段有分隔字元就切在它後面（`…/Library/` 而不是 `…/Library/Applica`）。
    // Paths and URLs: with a separator in the second half, cut after it (`…/Library/`, not `…/Library/Applica`).
    let (at, link) = match seps.iter().rfind(|&&(at, w, _)| !coloured && at < at_overflow && w.saturating_mul(2) >= max) {
        Some(&(at, _, link)) => (at, link),
        None => (at_overflow, open),
    };
    let Some((head, tail)) = word.split_at_checked(at) else { return (word.to_string(), String::new()) };
    match link {
        Some(start) => (format!("{head}{LINK_END}"), format!("{start}{tail}")),
        None => (head.to_string(), tail.to_string()),
    }
}

/// 把一段話折成幾行：第一行最多 `first` 格、之後每行最多 `rest` 格，只在空白處折（反引號裡的指令整個留在同一行；
/// 一個字比一整行還寬——很長的路徑、網址——才從字中間切）。`text` 裡的換行照舊；每一行開頭的縮排會留著，折下去的行也
/// 縮同樣多。寬度照終端機的格數算（中日文兩格），顏色碼不算。
/// Wrap a passage: the first line holds at most `first` cells and every later one `rest`, breaking only at blanks (a
/// command in backticks stays on one line; only a word wider than a whole line — a long path, a URL — is cut inside).
/// Line breaks in `text` are kept; a line's leading indent stays, and the lines it wraps into are indented the same.
/// Widths are terminal cells (CJK = two); colour codes count as none.
///
/// 這次說中文或日文時，字與字之間也能折（那兩種文字沒有空白）。/ While telepy speaks Chinese or Japanese, lines also break between characters (they have no blanks).
pub fn wrap_hanging(text: &str, first: usize, rest: usize) -> Vec<String> {
    lay(text, first, rest, false)
}

/// 印完就留在畫面上的話：同 [`wrap_hanging`]，但比一整行還寬的指令和網址不拆，自己一行，交給終端機折：終端機折的仍是同一行，
/// 複製得到整條、點得到整個網址。telepy 拆成兩行的指令複製下來也是兩行，貼上去會先執行沒有後半段的那一條；切成兩段的網址，
/// 不認得超連結的終端機（Apple Terminal、tmux、SSH 進去的機器）只打開前半段。會重畫的畫面不能用：那裡一行都不能超過寬度。
/// Prose that stays on the screen once it is printed: [`wrap_hanging`], except that a command or a web address wider
/// than a line is not broken but gets a line of its own, for the terminal to fold. A line the terminal folds is still
/// one line: a copy gets all of it, a click the whole address. A command that telepy breaks in two copies as two lines,
/// and pasting them runs the first without its second half; of an address cut in two, a terminal without hyperlinks
/// (Apple Terminal, tmux, a machine reached over SSH) opens the first half only. Not for pages that are drawn again:
/// there no line may be too wide.
fn prose(text: &str, first: usize, rest: usize) -> Vec<String> {
    lay(text, first, rest, true)
}

/// 一個字（[`atoms`] 的）是不是一條要照抄的指令：冒號後面的，或反引號裡的。/ Whether a word (one of [`atoms`]) is a command to copy: one after a colon, or inside backticks.
fn is_command(word: &str) -> bool {
    word.trim_start_matches(['(', '（', '「', '`']).split_once(' ').is_some_and(|(first, _)| COMMANDS.contains(&first))
}

/// 這個字裡有沒有網址（`http://`、`https://`；顏色碼與超連結不算）。純函式。
/// Whether a word holds a web address (`http://`, `https://`; colour codes and hyperlinks aside). Pure.
fn is_address(word: &str) -> bool {
    let seen = crate::tapi::strip_ansi(word);
    seen.contains("https://") || seen.contains("http://")
}

/// `whole`：比一整行還寬的指令和網址不拆（[`prose`]）。/ `whole`: a command or a web address wider than a line is not broken ([`prose`]).
fn lay(text: &str, first: usize, rest: usize, whole: bool) -> Vec<String> {
    let width = |s: &str| table::width(&crate::tapi::strip_ansi(s));
    let mut out = Vec::new();
    let mut limit = first.max(1);
    let cjk = lang::current() != lang::Lang::En;
    for line in text.split('\n') {
        let mut queue: std::collections::VecDeque<(usize, String)> = atoms(line, cjk).into();
        // 縮排最多佔一半，不然每行剩不了幾個字。/ The indent takes at most half the line, or hardly a word would fit.
        let indent = queue.front().map(|a| a.0).unwrap_or(0).min(limit.min(rest.max(1)) / 2);
        if let Some(a) = queue.front_mut() {
            a.0 = 0;
        }
        let pad = " ".repeat(indent);
        let (mut cur, mut used, mut any) = (String::new(), 0usize, false);
        while let Some((gap, word)) = queue.pop_front() {
            let w = width(&word);
            let command = whole && is_command(&word);
            if !command && w > rest.max(1).saturating_sub(indent).max(1) && word.contains([' ', GLUE]) {
                // 比一整行還寬的反引號段落或指令：還給它的字，照一般的折。/ A code span or a command wider than a whole line: back to its words, wrapped as usual.
                let parts: Vec<&str> = word.split([' ', GLUE]).filter(|p| !p.is_empty()).collect();
                for (i, part) in parts.iter().enumerate().rev() {
                    queue.push_front((if i == 0 { gap } else { 1 }, part.to_string()));
                }
                continue;
            }
            if used > 0 && used.saturating_add(gap).saturating_add(w) <= limit.saturating_sub(indent).max(1) {
                cur.push_str(&" ".repeat(gap));
                cur.push_str(&word);
                used = used.saturating_add(gap.saturating_add(w));
                continue;
            }
            if used > 0 {
                out.push(format!("{pad}{}", std::mem::take(&mut cur)).replace(GLUE, " "));
                (used, any, limit) = (0, true, rest.max(1));
            }
            // 行首已經有的只會是不佔格的（顏色碼）：帶著走。/ What a line already starts with takes no cell (a colour code): it goes along.
            let word = std::mem::take(&mut cur) + &word;
            let room = limit.saturating_sub(indent).max(1);
            if w <= room {
                (cur, used) = (word, w);
            } else if command || (whole && is_address(&word)) {
                out.push(format!("{pad}{word}").replace(GLUE, " "));
                (any, limit) = (true, rest.max(1));
            } else {
                let (head, tail) = cut(&word, room);
                out.push(format!("{pad}{head}").replace(GLUE, " "));
                (any, limit) = (true, rest.max(1));
                if !tail.is_empty() {
                    queue.push_front((0, tail));
                }
            }
        }
        if used > 0 || !any {
            out.push(format!("{pad}{cur}").trim_end().replace(GLUE, " "));
        }
        limit = rest.max(1);
    }
    out
}

/// 一排項目（圖例、一排選項）折成幾行：項目之間用 `sep` 隔開，只在項目之間折，項目本身不拆。
/// A row of items (a legend, a row of choices) as lines: items are joined by `sep` and lines break only between
/// items, never inside one.
pub fn wrap_items(items: &[&str], sep: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for item in items.iter().filter(|i| !i.is_empty()) {
        if !cur.is_empty() && table::width(&cur).saturating_add(table::width(sep)).saturating_add(table::width(item)) > width {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push_str(sep);
        }
        cur.push_str(item);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 每行最多 `width` 格的 [`wrap_hanging`]。/ [`wrap_hanging`] with every line at most `width` cells.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    wrap_hanging(text, width, width)
}

/// 一句結果排成幾行（純函式）：記號在最前面，折下去的行縮兩格、對齊那句話的開頭。
/// An outcome laid out (pure): the mark first, the lines it wraps into indented two cells, under the sentence's start.
pub fn said(mark: Mark, text: &str, width: usize, colour: bool) -> String {
    let mut out = String::new();
    let room = width.saturating_sub(2);
    for (i, line) in prose(&linkify(text, colour && color::links()), room, room).iter().enumerate() {
        if i == 0 {
            out.push_str(format!("{} {line}", mark.paint(colour)).trim_end());
        } else {
            out.push_str(format!("  {line}").trim_end());
        }
        out.push('\n');
    }
    out
}

/// 提示排成幾行（純函式）：縮兩格、淡色。/ A hint laid out (pure): indented two cells, dim.
pub fn hinted(text: &str, width: usize, colour: bool) -> String {
    let room = width.saturating_sub(2);
    prose(&linkify(text, colour && color::links()), room, room).iter().map(|l| format!("  {}\n", color::paint(colour, color::DIM, l))).collect()
}

/// 錯誤排成幾行（純函式）：`✗ telepy: 那句話`，折下去的行縮兩格；訊息裡換行之後的那幾行（建議）淡色，各自照自己的縮排折。
/// A failure laid out (pure): `✗ telepy: the sentence`, the lines it wraps into indented two cells; the lines after a
/// line break in the message (the advice) dim, each wrapped at its own indent.
pub fn failed(text: &str, width: usize, colour: bool) -> String {
    let text = linkify(text, colour && color::links());
    let (head, advice) = text.split_once('\n').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, line) in prose(head, width.saturating_sub(10), width.saturating_sub(2)).iter().enumerate() {
        if i == 0 {
            out.push_str(&format!("{} {} {line}\n", color::paint(colour, color::BAD, Mark::Bad.glyph()), color::paint(colour, color::ERROR, "telepy:")));
        } else {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if !advice.is_empty() {
        for line in prose(advice, width, width) {
            out.push_str(&format!("{}\n", color::paint(colour, color::DIM, &line)));
        }
    }
    out
}

/// 一段要直接印到標準錯誤的字，裡面的網址在認得的終端機上是超連結（只給人看時；腳本拿到的是原字）。
/// Text printed straight to stderr, its URLs hyperlinks in a terminal that takes them (for people only; scripts get the text as is).
pub fn linked_err(text: &str) -> String {
    linkify(text, color::links() && human_err() && color::enabled(Stream::Err))
}

/// 同 [`linked_err`]，印到標準輸出（`ID=$(…)` 接到的永遠是原字）。/ Like [`linked_err`], for stdout (what `URL=$(…)` captures is always the text as is).
pub fn linked_out(text: &str) -> String {
    linkify(text, color::links() && human() && color::enabled(Stream::Out))
}

/// 一句結果（stderr）：給人看時前面有記號、照終端機的寬度折行；給腳本時就是那句話，跟以前一樣。
/// One line of outcome (stderr): for people a mark in front, wrapped to the terminal's width; for scripts just the
/// sentence, as it always was.
pub fn say(mark: Mark, text: &str) {
    if human_err() {
        eout!("{}{}", apart(), said(mark, text, prose_width(Stream::Err), color::enabled(Stream::Err)));
    } else {
        eoutln!("{text}");
    }
}

/// 同 [`say`]，前面寫出是哪個工具傳的：`✓ scp  a → box:~/a (…)`。給腳本時沒有工具名稱。
/// Like [`say`], naming the tool that copied: `✓ scp  a → box:~/a (…)`. Scripts get no name.
pub fn say_by(mark: Mark, tool: &str, text: &str) {
    if human_err() {
        eout!("{}{}", apart(), said(mark, &by(tool, text, color::enabled(Stream::Err)), prose_width(Stream::Err), color::enabled(Stream::Err)));
    } else {
        eoutln!("{text}");
    }
}

/// 工具名稱與那句話，中間兩格；折行不會把它們拆開。/ The tool's name and the sentence, two cells apart; wrapping never splits them.
fn by(tool: &str, text: &str, colour: bool) -> String {
    format!("{}{GLUE}{GLUE}{text}", color::paint(colour, color::BOLD, tool))
}

/// 同 [`say`]，但印在標準輸出（那句話本身就是這個指令的結果時）。/ Like [`say`], on stdout (when the sentence itself is the command's result).
pub fn say_out(mark: Mark, text: &str) {
    if human() {
        out!("{}", said(mark, text, prose_width(Stream::Out), color::enabled(Stream::Out)));
    } else {
        outln!("{text}");
    }
}

/// 接在一句結果後面的提示（stderr）：給人看時縮排、淡色、照寬度折行；給腳本時是原本那一行。
/// A hint after an outcome (stderr): indented, dim and wrapped for people; the plain line for scripts.
pub fn hint(text: &str) {
    if human_err() {
        eout!("{}{}", apart(), hinted(text, prose_width(Stream::Err), color::enabled(Stream::Err)));
    } else {
        eoutln!("{text}");
    }
}

/// 同 [`hint`]，印在標準輸出。/ Like [`hint`], on stdout.
pub fn hint_out(text: &str) {
    if human() {
        out!("{}", hinted(text, prose_width(Stream::Out), color::enabled(Stream::Out)));
    } else {
        outln!("{text}");
    }
}

/// 帶記號的一句（stderr），記號在給腳本的格式裡也有（這幾句一直都帶著 ✓ / !，不能因為排版拿掉）：給人看時照
/// 終端機的寬度折行，折下去的行對齊那句話的開頭。
/// A marked sentence (stderr) whose mark is part of the script format too (these lines always carried their ✓ / !, so
/// the layout must not drop it): for people wrapped to the terminal's width, the lines it wraps into under its start.
pub fn flag(mark: Mark, text: &str) {
    if human_err() {
        eout!("{}", said(mark, text, prose_width(Stream::Err), color::enabled(Stream::Err)));
    } else {
        eoutln!("{} {text}", mark.paint(color::enabled(Stream::Err)));
    }
}

/// 一段說明排成幾行（純函式）：照寬度折行，每一行自己的縮排留著（折下去的行也縮同樣多），整段用 `style`。
/// A passage laid out (pure): wrapped to the width, each line keeping its own indent (and so do the lines it wraps
/// into), all of it in `style`.
pub fn told(text: &str, style: anstyle::Style, width: usize, colour: bool) -> String {
    prose(&linkify(text, colour && color::links()), width, width).iter().map(|l| format!("{}\n", color::paint(colour, style, l))).collect()
}

/// 開著時，印到 stderr 的每一句前面都有本機時間（`telepy vpn` 跑起來以後：跑久了才看得出事情是什麼時候發生的）。
/// When on, every sentence printed to stderr starts with the local time (once `telepy vpn` runs: over a long run that
/// is the only way to tell when something happened).
static STAMP: AtomicBool = AtomicBool::new(false);
/// 上一句蓋時間的日期：換日時先印一行日期，時間欄才不會在兩天之間看不出差別。
/// The date of the last stamped sentence: a new day gets a date line first, so the time column stays unambiguous.
static STAMP_DAY: std::sync::Mutex<Option<chrono::NaiveDate>> = std::sync::Mutex::new(None);

pub fn stamp_lines(on: bool) {
    STAMP.store(on, Ordering::SeqCst);
}

/// 時間欄佔幾格（給人看時 `HH:MM:SS ` = 9；沒開 = 0）：折行時從寬度裡扣掉。
/// How many cells the time column takes (`HH:MM:SS ` = 9 for people; 0 when off), taken off the width when wrapping.
pub fn stamp_width() -> usize {
    if STAMP.load(Ordering::SeqCst) && human_err() {
        9
    } else {
        0
    }
}

/// 一句（可以是折好的幾行，結尾的換行照留）蓋上現在的本機時間。沒開時原樣傳回。
/// A sentence (possibly several wrapped lines, a trailing newline kept) stamped with the local time now; as it is when off.
pub fn stamped(text: &str) -> String {
    if !STAMP.load(Ordering::SeqCst) {
        return text.to_string();
    }
    let now = chrono::Local::now();
    let day = now.date_naive();
    let human = human_err();
    let colour = color::enabled(Stream::Err);
    let mut out = String::new();
    if let Ok(mut last) = STAMP_DAY.lock() {
        if human && last.is_some_and(|d| d != day) {
            out.push_str(&format!("{}\n", color::paint(colour, color::DIM, &format!("── {} ──", day.format("%Y-%m-%d")))));
        }
        *last = Some(day);
    }
    out.push_str(&stamp_at(text, &now.format(if human { "%H:%M:%S" } else { "%Y-%m-%d %H:%M:%S" }).to_string(), human && colour));
    out
}

/// [`stamped`] 的純函式：第一行前面是時間，折下去的行對齊時間後面的字。
/// The pure part of [`stamped`]: the time before the first line, the lines it wraps into under the text after it.
pub fn stamp_at(text: &str, time: &str, colour: bool) -> String {
    let pad = " ".repeat(table::width(time).saturating_add(1));
    let mut out = String::new();
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if i == 0 {
            out.push_str(&color::paint(colour, color::DIM, time));
            out.push(' ');
        } else if line != "\n" {
            out.push_str(&pad);
        }
        out.push_str(line);
    }
    if out.is_empty() {
        out.push_str(&color::paint(colour, color::DIM, time));
    }
    out
}

/// 一段說明（stderr）：給人看時照終端機的寬度折行、用 `style`；給腳本時是原本那幾行（`style` 照舊）。
/// A passage (stderr): for people wrapped to the terminal's width, in `style`; for scripts the lines as they were
/// (in `style` as before).
pub fn tell(style: anstyle::Style, text: &str) {
    if human_err() {
        let said = stamped(&told(text, style, prose_width(Stream::Err).saturating_sub(stamp_width()), color::enabled(Stream::Err)));
        over_spinner(|| eout!("{said}"));
    } else {
        eoutln!("{}", stamped(&color::err(style, text)));
    }
}

/// 同 [`tell`]，印在標準輸出。/ Like [`tell`], on stdout.
pub fn tell_out(style: anstyle::Style, text: &str) {
    if human() {
        out!("{}", told(text, style, prose_width(Stream::Out), color::enabled(Stream::Out)));
    } else {
        outln!("{}", color::out(style, text));
    }
}

/// 表格底下的一行小結（只給人看；stdout）。/ A summary line under a table (for people only; stdout).
pub fn footer(text: &str) {
    if human() {
        outln!("{}", color::out(color::DIM, text));
    }
}

/// 多久以前 / 以後，用一個單位說（`3 hours ago`、`in 2 days`、`just now`）。`delta` = 那個時間減現在（秒）。
/// How long ago or ahead, in one unit (`3 hours ago`, `in 2 days`, `just now`). `delta` = that time minus now (seconds).
pub fn relative(delta: i64) -> String {
    let a = delta.unsigned_abs();
    let (n, unit) = match a {
        0..=59 => return if delta > 0 { ts!("in a moment").into() } else { ts!("just now").into() },
        60..=3599 => (a / 60, noun::MINUTE),
        3600..=86_399 => (a / 3600, noun::HOUR),
        _ => (a / 86_400, noun::DAY),
    };
    let time = unit.count(usize::try_from(n).unwrap_or(usize::MAX));
    if delta > 0 {
        tr!("in {time}")
    } else {
        tr!("{time} ago")
    }
}

/// 伺服器給的時間離現在多久（`3 hours ago`）；讀不懂就原樣。/ How far a server time (RFC 3339) is from now (`3 hours ago`); text that can't be read stays as it is.
pub fn since(iso: &str, now: i64) -> String {
    table::parse_iso(iso).map_or_else(|| iso.to_string(), |at| relative(at.saturating_sub(now)))
}

/// 伺服器給的時間（RFC 3339）寫成給人看的樣子：這台電腦時區的 `2026-12-03 07:59`，後面括號是相對時間。讀不懂就原樣。
/// A server time (RFC 3339) for people: `2026-12-03 07:59` in this computer's time zone, then how far that is in
/// brackets. Text that can't be read comes back as it is.
pub fn moment(iso: &str, now: i64) -> String {
    let Some(at) = table::parse_iso(iso) else { return iso.to_string() };
    match chrono::TimeZone::timestamp_opt(&chrono::Local, at, 0).single() {
        Some(local) => tr!("{day} ({far})", day = local.format("%Y-%m-%d %H:%M"), far = relative(at.saturating_sub(now))),
        None => iso.to_string(),
    }
}

/// 把太寬的表格縮到終端機的寬度：一次縮最寬的那一欄，縮到剩 `min` 格為止，被切掉的地方用「…」。回每一欄的寬度上限。
/// Fit a too-wide table into the terminal: the widest column shrinks first, down to `min` cells, with "…" where text
/// was cut. Returns each column's width limit.
pub fn fit_columns(widths: &[usize], gap: usize, max: usize, min: usize) -> Vec<usize> {
    fit_columns_min(widths, gap, max, &vec![min; widths.len()])
}

/// 同 [`fit_columns`]，但每一欄有自己的下限（`mins[i]`；不能切的欄位給它原本的寬度）。
/// Like [`fit_columns`], with a floor per column (`mins[i]`; a column that must not be cut gets its own width).
pub fn fit_columns_min(widths: &[usize], gap: usize, max: usize, mins: &[usize]) -> Vec<usize> {
    let mut w = widths.to_vec();
    let total = |w: &[usize]| w.iter().sum::<usize>().saturating_add(gap.saturating_mul(w.len().saturating_sub(1)));
    let floor = |i: usize| mins.get(i).copied().unwrap_or(0);
    while total(&w) > max {
        let Some((i, widest)) = w.iter().copied().enumerate().filter(|(i, x)| *x > floor(*i)).max_by_key(|(_, x)| *x) else { break };
        let narrower = widest.saturating_sub(total(&w).saturating_sub(max)).max(floor(i));
        if let Some(slot) = w.get_mut(i) {
            *slot = narrower;
        }
    }
    w
}

/// 把字切到 `max` 格寬，切掉的話結尾是「…」。/ Cut text to `max` cells, ending in "…" when something was cut.
pub fn clip(text: &str, max: usize) -> String {
    if table::width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used: usize = 0;
    for c in text.chars() {
        let cw = table::width(&c.to_string());
        if used.saturating_add(cw).saturating_add(1) > max {
            break;
        }
        out.push(c);
        used = used.saturating_add(cw);
    }
    out.push('…');
    out
}

/// 標題「哪個指令 › 選了什麼 › 現在問什麼」切到 `max` 格寬：放不下時從前面省，最後那一段才是這一頁在問的。
/// A title ("which command › what was picked › what is asked now") in `max` cells: without room the front goes first, the last part being what the page asks.
pub fn clip_title(title: &str, max: usize) -> String {
    const BETWEEN: &str = " › ";
    if table::width(title) <= max {
        return title.to_string();
    }
    let mut rest = title;
    while let Some((_, after)) = rest.split_once(BETWEEN) {
        rest = after;
        let shorter = format!("…{BETWEEN}{rest}");
        if table::width(&shorter) <= max {
            return shorter;
        }
    }
    clip(rest, max)
}

/// `1 host`、`3 hosts`。
pub fn count(n: usize, of: Noun) -> String {
    of.count(n)
}

/// 等待中的轉圈那幾格。/ The spinner's frames.
pub const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// 第 `frame` 格的字（循環）。/ The glyph of frame number `frame` (they cycle).
pub fn frame_glyph(frame: usize) -> &'static str {
    const COUNT: usize = FRAMES.len();
    FRAMES.get(frame % COUNT).copied().unwrap_or_default()
}

/// 會動的東西的一格，寫出去之前：字型缺字的終端機換成鍵盤上有的字（一格換一格，寬度不變），並且畫的時候關掉自動換行——
/// 有的終端機把「━」「…」畫成兩格寬（中日文環境的選項），那一行就比算的寬，折下去之後擦不乾淨，每一格都多留一行。
/// One frame of something that moves, before it is written: on a terminal whose font lacks them the characters become ones
/// every keyboard has (cell for cell, the width stays), and wrapping is off while it is drawn: some terminals draw "━" and
/// "…" two cells wide (an option of Chinese and Japanese set-ups), the line is then wider than counted, and once folded
/// it is never wiped whole, so every frame would leave a line behind.
pub fn moving(text: &str) -> String {
    static FEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    moving_on(text, *FEW.get_or_init(|| crate::lang::Terminal::here().few_glyphs()))
}

fn moving_on(text: &str, few_glyphs: bool) -> String {
    let simple = |c: char| match c {
        '⠋' | '⠼' | '⠇' => '|',
        '⠙' | '⠴' | '⠏' => '/',
        '⠹' | '⠦' => '-',
        '⠸' | '⠧' => '\\',
        '━' => '=',
        '╸' | '─' | '·' => '-',
        '…' => '.',
        c => c,
    };
    let text: String = if few_glyphs { text.chars().map(simple).collect() } else { text.to_string() };
    format!("\x1b[?7l{text}\x1b[?7h")
}

/// 多久之後才開始畫（快的事不閃一下）。/ How long before anything is drawn (quick things don't flicker).
pub const SPIN_AFTER: Duration = Duration::from_millis(350);

/// 畫的那條執行緒在兩格之間歇一下；[`end`] 會叫醒它。/ What a drawing thread does between two frames; [`end`] wakes it.
fn rest() {
    std::thread::park_timeout(Duration::from_millis(80));
}

/// 叫畫的那條執行緒停下來，等它擦乾淨。馬上叫醒它：等它歇完的話，每個等待都會多花快一格的時間。
/// Stop the drawing thread and wait until it has wiped its line. It is woken at once: left to finish its rest, every wait would cost nearly a frame more.
fn end(over: &AtomicBool, drawer: std::thread::JoinHandle<()>) {
    over.store(true, Ordering::Relaxed);
    drawer.thread().unpark();
    let _ = drawer.join();
}

/// 現在輪到我們用這個終端機嗎。`Ctrl+Z` 再 `bg` 之後不是：那裡是 shell 的提示，畫進度會一直蓋掉它。問不出來就當作是。
/// Whether the terminal is ours to draw on now. After `Ctrl+Z` and `bg` it is not: the shell's prompt is there, and a progress line would keep wiping it. Where it can't be told, it is.
pub fn in_front() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: plain calls; a stderr that is no terminal of ours is an error.
        let (now, ours) = unsafe { (libc::tcgetpgrp(libc::STDERR_FILENO), libc::getpgrp()) };
        now <= 0 || now == ours
    }
    #[cfg(not(unix))]
    true
}

/// 這個指令從背景說的話要自己佔一行（傳檔的指令）。/ What this command says from the background gets a line of its own (the commands that copy).
static APART: AtomicBool = AtomicBool::new(false);
/// 上一次從背景說話是什麼時候。/ When something was last said from the background.
static SAID_BEHIND: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// 隔這麼久沒說話，下一句就算新的一段。/ After this long without a word, the next sentence begins anew.
const APART_AFTER: Duration = Duration::from_secs(1);

/// 從現在起，在背景裡說的話先換一行：那裡游標停在 shell 的那一行（提示、打到一半的指令），不換行就會接在它後面。
/// 只給做完會說一段結果的指令用：隔一陣子說一句的，使用者沒動的話每句之間會多一行空白。把終端機借給別的程式的（ssh 問密碼），
/// 借出去的期間也「不在前景」，要等拿回來才開。
/// From now on what is said in the background begins on a new line: the cursor is on the shell's line there (its prompt, a
/// command half typed), and the words would land right behind it. Only for commands that say one outcome at their end:
/// one that says a sentence now and then would get a blank line between them while the user does nothing. One that lends
/// the terminal to another program (ssh asking for a password) is "not in front" meanwhile either, and turns this on
/// only once it has the terminal back.
pub fn speak_apart() {
    APART.store(true, Ordering::SeqCst);
}

/// 寫在一句話前面的：在背景裡、而且是一段話的第一句，就是換行；不然是空的。/ What goes in front of a sentence: a line
/// break in the background for the first sentence of a passage, else nothing.
pub fn apart() -> &'static str {
    if !APART.load(Ordering::SeqCst) || !human_err() || in_front() {
        return "";
    }
    let now = Instant::now();
    let last = SAID_BEHIND.locked().replace(now);
    if last.is_none_or(|at| now.duration_since(at) >= APART_AFTER) { "\n" } else { "" }
}

/// 能不能畫轉圈：stderr 是終端機、吃控制碼、不是 `--plain`。/ Whether a spinner may be drawn: stderr is a terminal, takes
/// control codes, and this is not `--plain`.
pub fn can_spin() -> bool {
    human_err() && color::escapes(Stream::Err)
}

/// 轉圈那一行現在畫在畫面上嗎（[`wait`]）。/ Whether the spinner's line is on screen right now ([`wait`]).
static SPINNING: AtomicBool = AtomicBool::new(false);

/// 在轉圈的時候往 stderr 印東西：先把轉圈那一行擦掉再印（不然字會接在「⠋ 說明…」後面），之後轉圈自己會在新的一行
/// 畫回來。拿著 stderr 的鎖做，畫的執行緒不會插進來。沒有在轉圈時就是直接印。
/// Print to stderr while a spinner turns: its line is wiped first (or the text would follow "⠋ label…" on the same
/// line), and the spinner draws itself again on the new line. Done holding stderr's lock, so the drawer can't cut in.
/// With no spinner on screen this just prints.
pub fn over_spinner(print: impl FnOnce()) {
    let mut err = std::io::stderr().lock();
    if SPINNING.swap(false, Ordering::SeqCst) {
        let _ = write!(err, "\r\x1b[2K");
        let _ = err.flush();
    }
    print();
}

/// 等 `work` 做完；超過一下子還沒好就在 stderr 畫「⠋ 說明…」，做完（或按了 Ctrl+C）把那一行擦掉。不是終端機時什麼都不畫。
/// Wait for `work`; when it takes more than a moment, "⠋ label…" is drawn on stderr and wiped once it is done (and on
/// Ctrl+C). Nothing is drawn when stderr is no terminal.
/// 整個指令已經有一行了（[`busy`]）就不另外畫。/ While the whole command has its line ([`busy`]) this draws none of its own.
pub fn wait<T>(label: &str, work: impl FnOnce() -> T) -> T {
    let _spinner = if BUSY.locked().is_some() { None } else { spin(label, SPIN_AFTER, None) };
    work()
}

/// [`busy`] 的那一行。/ The line of [`busy`].
static BUSY: std::sync::Mutex<Option<Spinner>> = std::sync::Mutex::new(None);

/// 從現在到回傳的東西放掉為止，一行說整個指令在忙什麼；`after` = 多久之後才畫。已經有一行的話就是那一行，先放掉的那個擦掉它。
/// 等的事散在好幾個函式裡時用，[`wait`] 包不住；中間要問人、要把畫面交給別的程式，就先 [`quiet`]。
/// From now until what this returns is dropped, one line says what the whole command is busy with; `after` = how long
/// before it is drawn. With a line already on, that one goes on, and the first of them to be dropped wipes it. For a wait
/// spread over several functions, where [`wait`] can't be put around it; what asks people something in between, or gives
/// the screen to another program, calls [`quiet`] first.
pub fn busy(label: &str, after: Duration) -> Busy {
    let mut line = BUSY.locked();
    if line.is_none() {
        *line = spin(label, after, Some(Duration::from_secs(3)));
    }
    Busy
}

#[must_use]
pub struct Busy;

impl Drop for Busy {
    fn drop(&mut self) {
        quiet();
    }
}

/// 擦掉 [`busy`] 的那一行，到下一個 [`busy`] 為止不再畫。/ Wipe [`busy`]'s line; it is drawn no more until the next [`busy`].
pub fn quiet() {
    drop(BUSY.locked().take());
}

/// 同一句話，但不會動，之後也留著：接下來畫面是別的程式的（ssh 隨時會自己印東西），還在動的話會留下擦不掉的殘影。只給人看，
/// 在背景時（[`in_front`]）也不印：那裡是 shell 的提示。
/// The same words standing still, and there to stay: the screen is another program's next (ssh prints when it likes), where
/// anything that moved would leave pieces behind. For people only, and not in the background ([`in_front`]), where the
/// shell's prompt is.
pub fn still(label: &str) {
    if human_err() && in_front() {
        eoutln!("{}", color::err(color::DIM, &format!("… {}", crate::clean::line(label))));
    }
}

/// 畫面上正在轉的那一行；丟掉就擦掉。/ The line that turns on screen; dropping it wipes it.
pub struct Spinner {
    done: Arc<AtomicBool>,
    said: Arc<std::sync::Mutex<Said>>,
    drawer: Option<std::thread::JoinHandle<()>>,
    _wiped: crate::signals::Wiping,
}

/// 那一行現在說什麼、倒數到什麼時候（有的話）。/ What the line says now, and what it counts down to, if anything.
struct Said {
    label: String,
    until: Option<std::time::Instant>,
}

impl Spinner {
    /// 換成說這個；`left` = 還有多久，會倒數。/ Say this instead; `left` = how long is left, counted down.
    pub fn say(&self, label: &str, left: Option<Duration>) {
        *self.said.locked() = Said { label: label.to_string(), until: left.and_then(|l| std::time::Instant::now().checked_add(l)) };
    }
}

/// [`wait`] 那一行本身，給頭尾不在同一個函式裡的等待用。`after` = 多久之後才畫；`count` = 多久之後把等了幾秒也寫出來。
/// 不能畫（不是終端機、`--plain`、不吃控制碼）= `None`。
/// [`wait`]'s line by itself, for a wait that begins and ends in different functions. `after` = how long before it is
/// drawn; `count` = after how long the seconds waited are written too. `None` when nothing may be drawn (no terminal,
/// `--plain`, no control codes).
pub fn spin(label: &str, after: Duration, count: Option<Duration>) -> Option<Spinner> {
    can_spin().then(|| turning(label, after, count))
}

fn turning(label: &str, after: Duration, count: Option<Duration>) -> Spinner {
    let wiped = crate::signals::wiping(&SPINNING);
    let done = Arc::new(AtomicBool::new(false));
    let said = Arc::new(std::sync::Mutex::new(Said { label: label.to_string(), until: None }));
    let (flag, saying, colour) = (done.clone(), said.clone(), color::enabled(Stream::Err));
    let drawer = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut frame = 0;
        while !flag.load(Ordering::Relaxed) {
            let waited = started.elapsed();
            // 拿著鎖問、拿著鎖畫：`telepy sftp` 被 `Ctrl+Z` 停住時不會剛好在這兩步中間。/ Asked and drawn under one lock: `Ctrl+Z` in `telepy sftp` then never stops it between the two.
            let mut err = std::io::stderr().lock();
            if !in_front() {
                SPINNING.store(false, Ordering::SeqCst);
            } else if waited >= after {
                let (label, tail) = {
                    let said = saying.locked();
                    (said.label.clone(), spin_tail(said.until, std::time::Instant::now(), waited, count))
                };
                // 留最後一格、太長就切：這一行不能被終端機折成兩列（擦的時候只擦得到一列）。
                // The last column stays free and a long label is cut: the terminal must not fold this line (only one row gets wiped).
                let room = columns(Stream::Err).saturating_sub(3).max(1);
                let line = format!("{} {}", color::paint(colour, color::CODE, frame_glyph(frame)), color::paint(colour, color::DIM, &spin_text(&label, tail.as_deref(), room)));
                let _ = err.write_all(format!("\r\x1b[2K{}", moving(&line)).as_bytes());
                let _ = err.flush();
                SPINNING.store(true, Ordering::SeqCst);
                frame = frame.saturating_add(1);
            }
            drop(err);
            rest();
        }
        let mut err = std::io::stderr().lock();
        if SPINNING.swap(false, Ordering::SeqCst) && in_front() {
            let _ = write!(err, "\r\x1b[2K");
            let _ = err.flush();
        }
    });
    Spinner { done, said, drawer: Some(drawer), _wiped: wiped }
}

/// 轉圈那一行的秒數：有倒數就寫還剩多久，沒有就寫等了多久（等滿 `count` 之後）。純函式。
/// The seconds on the spinner's line: what is left where it counts down, else how long the wait has been (once it is
/// `count` old). Pure.
fn spin_tail(until: Option<std::time::Instant>, now: std::time::Instant, waited: Duration, count: Option<Duration>) -> Option<String> {
    let left = until.map(|u| u.saturating_duration_since(now).as_millis().div_ceil(1000)).filter(|s| *s > 0);
    match left {
        Some(s) => Some(tr!("{} left", tr!("{s} s"))),
        None => count.filter(|&from| waited >= from).map(|_| tr!("{s} s", s = waited.as_secs())),
    }
}

/// 轉圈那一行的字，最多 `room` 格；秒數（`tail`）放得下才寫（說明被切掉的時候，先留說明）。
/// The spinner line's words, at most `room` cells; the seconds (`tail`) only where they fit (a label that has to be cut comes first).
fn spin_text(label: &str, tail: Option<&str>, room: usize) -> String {
    let said = format!("{}…", crate::clean::line(label));
    let counted = tail.map(|t| format!("{said} {t}"));
    counted.filter(|text| visible_width(text) <= room).unwrap_or_else(|| clip(&said, room))
}

impl Drop for Spinner {
    fn drop(&mut self) {
        if let Some(drawer) = self.drawer.take() {
            end(&self.done, drawer);
        }
    }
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
        tr!("{s:.1} s")
    } else if s < 60.0 {
        tr!("{s} s", s = s.round() as u64)
    } else {
        let s = s.round() as u64;
        tr!("{} min {} s", s / 60, s % 60)
    }
}

/// 進度條本身：`━` 是做完的，最後半格是 `╸`，其餘 `─`（淡色）。`width` 格。
/// The bar itself: `━` done, `╸` for a last half cell, `─` (dim) for the rest; `width` cells.
pub fn bar(done: u64, total: u64, width: usize, colour: bool) -> String {
    let halves = (done.min(total) as u128).saturating_mul(width as u128).saturating_mul(2).checked_div(total as u128).unwrap_or(0) as usize;
    let (full, half) = (halves / 2, halves % 2 == 1);
    let rest = width.saturating_sub(full).saturating_sub(usize::from(half));
    let mut on = "━".repeat(full);
    if half {
        on.push('╸');
    }
    format!("{}{}", color::paint(colour, color::CODE, &on), color::paint(colour, color::DIM, &"─".repeat(rest)))
}

/// 這麼久沒收到資料，就不再估速度、改說「幾秒沒有資料」。/ After this long without data the rate gives way to "no data for N s".
pub const STALLED: Duration = Duration::from_secs(3);

/// 進度那一行：`⠹ scp  …`，寫出是哪個工具在傳；`rest` 拿到剩下的寬度，畫後面的。視窗窄到連數字都快放不下時不寫工具名稱。
/// `room` = 整行最多多寬；`rest` 照 [`Shown::line`] 的算法，把轉圈那兩格也算在它的寬度裡。
/// The progress line: `⠹ scp  …`, naming the tool that copies; `rest` gets the width left and draws what follows. In a
/// window so narrow that the numbers hardly fit the name is left out. `room` = the most the whole line may take; `rest`
/// counts the spinner's two cells as its own, as [`Shown::line`] does.
pub fn headed(tool: &str, frame: usize, room: usize, colour: bool, rest: impl FnOnce(usize) -> String) -> String {
    let spin = color::paint(colour, color::CODE, frame_glyph(frame));
    let left = room.saturating_sub(table::width(tool)).saturating_sub(2);
    if tool.is_empty() || left < 16 {
        return format!("{spin} {}", rest(room));
    }
    format!("{spin} {}  {}", color::paint(colour, color::BOLD, tool), rest(left))
}

/// 做了這麼多、花了這麼久的速度；剛開始（不到半秒）不估。/ The rate of so much in so long; none is guessed in the first half second.
fn rate_of(done: u64, elapsed: Duration) -> Option<f64> {
    (elapsed >= Duration::from_millis(500)).then(|| done as f64 / elapsed.as_secs_f64()).filter(|r| *r > 0.0)
}

/// 剩下 `left` 份、每秒做 `rate` 份，還要多久；最多說到 99 分 59 秒。/ How long `left` more takes at `rate` a second; at most 99 min 59 s is said.
pub fn time_left(left: f64, rate: f64) -> Duration {
    Duration::try_from_secs_f64((left / rate).min(5999.0)).unwrap_or_default()
}

/// 進度那一行（不含開頭的轉圈）：`說明  ━━━━╸────  58%  3.5 MB / 6.0 MB · 2.1 MB/s · 2.0 s left`。/ The progress line (without the leading spinner).
#[derive(Default)]
pub struct Shown<'a> {
    pub label: &'a str,
    /// 做了多少、總共多少；`None` = 不知道，就沒有條與百分比。/ Done and all of it; `None` = not known: no bar, no percent.
    pub share: Option<(u64, u64)>,
    /// 大小那一欄，與它最長會有多長。/ The sizes, and the longest they get.
    pub size: (String, usize),
    /// 每秒幾個位元組。/ Bytes a second.
    pub rate: Option<f64>,
    pub left: Option<Duration>,
    /// 沒有動靜時說的，取代速度與剩餘時間。/ What is said when nothing moves, in place of the rate and the time left.
    pub stalled: Option<String>,
}

impl Shown<'_> {
    /// 進度條的寬度只看終端機寬度與大小那一欄最長多長：先替最長的尾巴（大小、速度、剩餘時間）留好位置，跑的時候不會一下寬
    /// 一下窄；放不下就依序不留剩餘時間、速度，條縮到最少 10 格，再不行只剩說明和百分比，整行絕不超過 `cols`。說明太長（檔名）
    /// 就先縮它：數字比完整的名字重要。
    /// The bar's width depends only on the terminal's width and the longest the sizes get: room for the longest tail (sizes,
    /// rate, time left) is reserved first, so the bar never jumps while it runs. When `cols` is too narrow the time left goes,
    /// then the rate, the bar shrinks to 10 cells, then only the label and the percent are left; the line is never wider than
    /// `cols`. A long label (a file's name) is cut before any of that: the numbers matter more than the whole name.
    pub fn line(&self, cols: usize, colour: bool) -> String {
        let Shown { label, share, size: (sizes, size_w), rate, left, stalled } = self;
        let dim = |t: &str| color::paint(colour, color::DIM, t);
        let speed = stalled.clone().or_else(|| rate.map(|r| format!("{}/s", size(r as u64))));
        // 說明最多這麼寬：留 `rest` 給後面的，但在放得下時至少 20 格。/ The label's most: leaves `rest` for what follows, but keeps 20 cells while they fit.
        let cut_to = |rest: usize, least: usize| {
            let room = cols.saturating_sub(4);
            clip(label, room.saturating_sub(rest).max(20).min(room.saturating_sub(least)))
        };
        let fit = |t: String| clip(&t, cols.saturating_sub(2));
        let Some((done, total)) = *share else {
            let parts: Vec<String> = Some(sizes.clone()).filter(|s| !s.is_empty()).into_iter().chain(speed).collect();
            let tail = parts.join(" · ");
            let label = cut_to(21, table::width(&tail));
            let plain = format!("{label}  {tail}");
            return if table::width(&plain).saturating_add(2) <= cols { format!("{label}  {}", dim(&tail)) } else { fit(plain) };
        };
        let pct = format!("{:>3}%", (done.min(total) as u128).saturating_mul(100).checked_div(total.max(1) as u128).unwrap_or(0));
        let label = &cut_to(size_w.saturating_add(pct.len()).saturating_add(16), pct.len());
        // (留給尾巴的寬度, 尾巴有什麼：3 = 大小 + 速度 + 剩餘時間、2 = 大小 + 速度、1 = 大小、0 = 沒有尾巴)；速度最長「1023.9 MB/s」，剩餘時間最長「99 min 59 s left」。
        // (room for the tail, what it holds: 3 = sizes + rate + time left, 2 = sizes + rate, 1 = sizes, 0 = no tail); the longest rate is "1023.9 MB/s", the longest time left "99 min 59 s left".
        let tiers = [(size_w.saturating_add(3).saturating_add(11).saturating_add(3).saturating_add(16), 3), (size_w.saturating_add(3).saturating_add(11), 2), (*size_w, 1), (0, 0)];
        for (reserve, extras) in tiers {
            let fixed = table::width(label).saturating_add(2).saturating_add(2).saturating_add(2).saturating_add(pct.len()).saturating_add(if extras > 0 { reserve.saturating_add(2) } else { 0 });
            if fixed.saturating_add(10) > cols {
                continue;
            }
            let bar = bar(done, total, cols.saturating_sub(fixed).min(40), colour);
            let mut tail: Vec<String> = Vec::new();
            if extras >= 1 && !sizes.is_empty() {
                tail.push(sizes.clone());
            }
            if extras >= 2 {
                tail.extend(speed.clone());
            }
            if extras == 3 && stalled.is_none() {
                tail.extend(left.map(|left| tr!("{} left", secs(left))));
            }
            return if tail.is_empty() { format!("{label}  {bar}  {pct}") } else { format!("{label}  {bar}  {pct}  {}", dim(&tail.join(" · "))) };
        }
        fit(format!("{label}  {pct}"))
    }
}

/// 已讀最長是「1023 KB」那種 7 格。/ Bytes read take up to 7 cells ("1023 KB").
pub const SIZE_WIDTH: usize = 7;

/// 知道做了幾個位元組、總共幾個（或不知道）的那種進度。`idle` = 多久沒收到資料，超過 [`STALLED`] 就說「no data for N s」。
/// The progress of so many bytes out of so many (or of an unknown total). `idle` = how long no data came; past [`STALLED`] it says "no data for N s".
pub fn progress_line(label: &str, done: u64, total: Option<u64>, elapsed: Duration, idle: Duration, cols: usize, colour: bool) -> String {
    let rate = rate_of(done, elapsed);
    let stalled = (idle >= STALLED).then(|| tr!("no data for {} s", idle.as_secs()));
    let (sizes, left) = match total {
        Some(total) => {
            let width = table::width(&size(total)).max(SIZE_WIDTH).saturating_mul(2).saturating_add(3);
            ((format!("{} / {}", size(done), size(total)), width), rate.filter(|_| done < total).map(|r| time_left(total.saturating_sub(done) as f64, r)))
        }
        None => ((size(done), SIZE_WIDTH), None),
    };
    Shown { label, share: total.map(|total| (done, total)), size: sizes, rate, left, stalled }.line(cols, colour)
}

/// 重畫前怎麼回到這一行的開頭。終端機變窄時，會把上次畫的那一行重新折成好幾列（macOS 終端機、iTerm2、Windows
/// Terminal 都這樣），游標停在最後一列：要往上移、再清到畫面底，不然折下去的那幾列會留在畫面上。
/// How to get back to the start of the line before a redraw. A terminal that got narrower reflows the line drawn last
/// into several rows (macOS Terminal, iTerm2, Windows Terminal do), with the cursor on the last one: move up and clear
/// to the end of the screen, or the wrapped rows stay behind.
pub fn back_over(last_width: usize, cols: usize) -> String {
    let rows = if cols == 0 { 1 } else { last_width.max(1).div_ceil(cols) };
    if rows > 1 {
        format!("\r\x1b[{}A\x1b[J", rows.saturating_sub(1))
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
    crate::picture::abandon();
    let mut err = std::io::stderr().lock();
    HALT.store(true, Ordering::SeqCst);
    let last = LIVE.swap(0, Ordering::SeqCst);
    if last > 0 {
        let cols = crate::tapi::columns(crate::tapi::Out::Stderr).unwrap_or(80);
        let _ = write!(err, "{}", back_over(last, cols));
        let _ = err.flush();
    }
}

/// 已讀、總共（0 = 不知道）、第一次回報與最後一次有新資料的時間（從 `origin` 算的毫秒 + 1；0 = 還沒）。`share` = 收到的跟全部不是同一種
/// 大小時（邊壓縮邊送的資料夾），另外知道的「做了多少、全部多少」。
/// Read, total (0 = unknown), the first report and the last new data (ms since `origin` + 1; 0 = none yet). `share` = "so
/// much out of so much", known separately where what arrives is not measured as the whole is (a folder compressed as it is sent).
#[derive(Debug)]
struct Reported {
    origin: std::time::Instant,
    done: AtomicU64,
    total: AtomicU64,
    share: std::sync::Mutex<Option<(u64, u64)>>,
    first: AtomicU64,
    fresh: AtomicU64,
}

/// 回報進度的把手；可以複製一份交給別的執行緒（上傳的內容是在那裡被讀走的）。/ The handle progress is reported through;
/// a copy may go to another thread (that is where an upload's body is read).
#[derive(Debug, Clone)]
pub struct Progress(Arc<Reported>);

impl Progress {
    pub fn report(&self, done: u64, total: Option<u64>) {
        let state = &self.0;
        let now = (state.origin.elapsed().as_millis() as u64).saturating_add(1);
        let _ = state.first.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
        state.total.store(total.unwrap_or(0), Ordering::Relaxed);
        if state.done.swap(done, Ordering::Relaxed) != done || state.fresh.load(Ordering::Relaxed) == 0 {
            state.fresh.store(now, Ordering::Relaxed);
        }
    }

    /// 做了全部的多少，跟收到幾個位元組分開算的那種。/ How much of the whole is done, where that is not told by the bytes received.
    pub fn share(&self, done: u64, all: u64) {
        *self.0.share.locked() = Some((done, all)).filter(|(_, all)| *all > 0);
    }
}

impl Reported {
    /// 現在那一行。`elapsed` = 從第一次回報起，`idle` = 從最後一次有新資料起。/ The line now. `elapsed` = since the first report, `idle` = since the last new data.
    fn line(&self, label: &str, elapsed: Duration, idle: Duration, room: usize, colour: bool) -> String {
        let done = self.done.load(Ordering::Relaxed);
        match *self.share.locked() {
            None => progress_line(label, done, Some(self.total.load(Ordering::Relaxed)).filter(|&t| t > 0), elapsed, idle, room, colour),
            Some((part, all)) => {
                let left = rate_of(part, elapsed).filter(|_| part < all).map(|r| time_left(all.saturating_sub(part) as f64, r));
                let stalled = (idle >= STALLED).then(|| tr!("no data for {} s", idle.as_secs()));
                Shown { label, share: Some((part, all)), size: (size(done), SIZE_WIDTH), rate: rate_of(done, elapsed), left, stalled }.line(room, colour)
            }
        }
    }
}

/// 跑 `work`，給它一個回報 (已讀, 總共) 的把手；終端機上畫一行進度條（每 80 ms 重畫：轉圈在動、速度與剩餘時間跟著算，
/// 終端機變寬變窄也跟著排），做完擦掉。還沒回報前跟 [`wait`] 一樣只轉圈。`tool` = 寫在最前面的工具名稱（空的 = 不寫）。
/// 回 (結果, 從第一次回報到做完的時間)。
/// 不是終端機時什麼都不畫。/ Run `work` with a handle that reports (read, total). On a terminal a progress line is
/// redrawn every 80 ms (the spinner turns, rate and time left are worked out, a resized terminal is followed) and wiped
/// at the end; before the first report it is a spinner as in [`wait`]. `tool` = the tool named in front (empty = none). Returns (the result, the time from the first
/// report to the end). Nothing is drawn when stderr is no terminal.
pub fn with_progress<T>(tool: &str, label: &str, work: impl FnOnce(&Progress) -> T) -> (T, Duration) {
    let origin = std::time::Instant::now();
    let state = Arc::new(Reported { origin, done: AtomicU64::new(0), total: AtomicU64::new(0), share: std::sync::Mutex::new(None), first: AtomicU64::new(0), fresh: AtomicU64::new(0) });
    let report = Progress(state.clone());
    let since = move |at: u64| if at == 0 { Duration::ZERO } else { origin.elapsed().saturating_sub(Duration::from_millis(at.saturating_sub(1))) };
    if !can_spin() {
        let out = work(&report);
        return (out, since(state.first.load(Ordering::Relaxed)));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let drawer = {
        let (stop, state, tool, label, colour) = (stop.clone(), state.clone(), tool.to_string(), label.to_string(), color::enabled(Stream::Err));
        std::thread::spawn(move || {
            let mut frame = 0;
            while !stop.load(Ordering::Relaxed) {
                if !in_front() {
                    LIVE.store(0, Ordering::SeqCst);
                } else if origin.elapsed() >= SPIN_AFTER {
                    let cols = crate::tapi::columns(crate::tapi::Out::Stderr).unwrap_or(80);
                    // 留最後一欄不寫：寫滿一整列時有的終端機會先換行。/ Keep the last column free: a full row makes some terminals wrap.
                    let room = cols.saturating_sub(1).max(1);
                    let first = state.first.load(Ordering::Relaxed);
                    let line = headed(&tool, frame, room, colour, |room| {
                        if first == 0 {
                            return color::paint(colour, color::DIM, &clip(&format!("{label}…"), room.saturating_sub(2)));
                        }
                        state.line(&label, since(first), since(state.fresh.load(Ordering::Relaxed)), room, colour)
                    });
                    let mut err = std::io::stderr().lock();
                    if HALT.load(Ordering::SeqCst) {
                        break;
                    }
                    // 一次寫完：寫到一半被停掉也不會留下「不換行」的終端機。/ In one write: stopped halfway, no terminal is left without wrapping.
                    let _ = err.write_all(format!("{}{}", back_over(LIVE.load(Ordering::SeqCst), cols), moving(&line)).as_bytes());
                    let _ = err.flush();
                    LIVE.store(visible_width(&line), Ordering::SeqCst);
                    frame = frame.saturating_add(1);
                }
                rest();
            }
            let mut err = std::io::stderr().lock();
            let last = LIVE.swap(0, Ordering::SeqCst);
            if last > 0 && in_front() {
                let cols = crate::tapi::columns(crate::tapi::Out::Stderr).unwrap_or(80);
                let _ = write!(err, "{}", back_over(last, cols));
                let _ = err.flush();
            }
        })
    };
    let out = work(&report);
    end(&stop, drawer);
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
    fn the_seconds_of_a_wait_are_shown_where_they_fit() {
        for (seconds, room, want) in [
            (None, 40, "Putting it back…"),
            (Some("4 s"), 40, "Putting it back… 4 s"),
            (Some("12 s"), 21, "Putting it back… 12 s"),
            // 放不下就先不寫秒數；再窄才切說明。/ No room: the seconds go first, the label is cut only when it has to be.
            (Some("12 s"), 20, "Putting it back…"),
            (Some("12 s"), 8, "Putting…"),
        ] {
            assert_eq!(spin_text("Putting it back", seconds, room), want, "{seconds:?} {room}");
        }
        // 打的字、別人取的名稱也會寫在上面：一行就是一行。/ Typed text and other people's names are written on it too: one line stays one line.
        assert_eq!(spin_text("Connecting to a\nb\u{1b}[2J", None, 40), "Connecting to a b[2J…");
        // 倒數跟碼錶說法不同：一個是還剩多久。/ A countdown reads differently from a stopwatch: it is what is left.
        let (now, second) = (std::time::Instant::now(), Duration::from_secs(1));
        let tail = |until: Option<std::time::Instant>, count| spin_tail(until, now, 12 * second, count);
        assert_eq!(tail(Some(now + 8 * second + second / 2), Some(second)).as_deref(), Some("9 s left"));
        assert_eq!(tail(Some(now), None), None, "counted down to the end");
        assert_eq!(tail(None, Some(10 * second)).as_deref(), Some("12 s"));
        assert_eq!(tail(None, Some(15 * second)), None);
        let _said = lang::Speaking::now(lang::Lang::ZhTw);
        assert_eq!(spin_text("正在停止", tail(None, Some(second)).as_deref(), 40), "正在停止… 12 秒");
        assert_eq!(tail(Some(now + 3 * second), None).as_deref(), Some("剩 3 秒"));
    }

    /// 挑最快的一次，機器忙的時候才不會誤判。/ The quickest of several counts, so that a busy machine can't fail it.
    #[test]
    fn a_wait_is_over_the_moment_its_work_is() {
        let quickest = (0..5).map(|_| {
            let line = turning("Putting it back", Duration::from_secs(60), None);
            std::thread::sleep(Duration::from_millis(5));
            let over = std::time::Instant::now();
            drop(line);
            over.elapsed()
        });
        let quickest = quickest.min().unwrap();
        assert!(quickest < Duration::from_millis(40), "it waited for the next frame: {quickest:?}");
    }

    #[test]
    fn a_stamp_goes_before_the_first_line_and_wrapped_lines_stay_under_the_text() {
        assert_eq!(stamp_at("VPN up on utun8.\n", "09:41:07", false), "09:41:07 VPN up on utun8.\n");
        assert_eq!(stamp_at("The SSH connection ended;\nreconnecting…\n", "09:41:07", false), "09:41:07 The SSH connection ended;\n         reconnecting…\n");
        assert_eq!(stamp_at("  rest     everything else", "2026-12-14 09:41:07", false), "2026-12-14 09:41:07   rest     everything else", "the script format: one line, the full date");
        assert_eq!(stamp_at("a\n\nb\n", "09:41:07", false), "09:41:07 a\n\n         b\n", "an empty line stays empty");
        assert_eq!(crate::tapi::strip_ansi(&stamp_at("x\n", "09:41:07", true)), "09:41:07 x\n", "colour only wraps the time");
        let stamped = stamp_at("The SSH connection to the device is\ndown; telepy is reconnecting.\n", "09:41:07", false);
        assert!(stamped.lines().all(|l| table::width(l) <= 9 + 36), "a line wrapped to the width less the time column fits: {stamped}");
    }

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
        // 很長的檔名先縮：百分比每一種寬度都在，放得下條時條也在。/ A long file name is cut first: the percent is there at every width, the bar wherever it fits.
        for cols in 16..140 {
            let line = progress_line(&format!("Downloading {}", "long-name-".repeat(9)), 3 * mb, Some(6 * mb), Duration::from_secs(2), zero, cols, false);
            assert!(line.contains(" 50%") && (cols < 40 || line.contains('━')) && 2 + table::width(&line) <= cols, "{cols}: {line:?}");
            let line = progress_line(&format!("Downloading {}", "long-name-".repeat(9)), 3 * mb, None, Duration::from_secs(3), zero, cols, false);
            assert!((cols < 24 || line.contains("3.0 MB")) && 2 + table::width(&line) <= cols, "{cols}: {line:?}");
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

    /// 只在空白處折；反引號裡的指令整個留在同一行；同一行裡原本的兩格空白照舊；比一整行還寬的字才從中間切。
    /// Breaks only at blanks; a command in backticks stays on one line; two blanks on a line stay two; only a word
    /// wider than a whole line is cut inside.
    #[test]
    fn prose_wraps_at_blanks_and_keeps_commands_whole() {
        assert_eq!(wrap("Not signed in. Run `telepy login <url>` first.", 30), ["Not signed in. Run", "`telepy login <url>` first."]);
        assert_eq!(wrap("tunnels:read  ssh:exec  ssh:files  network:scan", 30), ["tunnels:read  ssh:exec", "ssh:files  network:scan"]);
        assert_eq!(wrap("short", 30), ["short"]);
        // 一排項目只在項目之間折。/ A row of items breaks only between items.
        let legend = ["# host", "G gateway", "D this device", "x not seen this time", "- network / broadcast", ". free"];
        assert_eq!(wrap_items(&legend, "  ", 60), ["# host  G gateway  D this device  x not seen this time", "- network / broadcast  . free"]);
        assert_eq!(wrap_items(&legend, "  ", 200), [legend.join("  ")]);
        // 冒號後面的指令整條留在同一行；它的說明（三格空白後）照常折；比一整行還寬的指令才照字折。
        // A command after a colon stays on one line; its explanation (after three blanks) wraps as usual; only a
        // command wider than a whole line wraps at its words.
        assert_eq!(wrap("Wrote 2 hosts to ~/.ssh/config: office-pi, nas-box. Connect with: ssh office-pi", 74), ["Wrote 2 hosts to ~/.ssh/config: office-pi, nas-box. Connect with:", "ssh office-pi"]);
        assert_eq!(wrap("  Unless it was added another way, box will refuse it. Fix: telepy keys check box@pi --yes", 70), ["  Unless it was added another way, box will refuse it. Fix:", "  telepy keys check box@pi --yes"]);
        assert_eq!(wrap("Fix: telepy keys add   (creates ~/.ssh/id_ed25519 with ssh-keygen)", 40), ["Fix: telepy keys add   (creates", "~/.ssh/id_ed25519 with ssh-keygen)"]);
        assert_eq!(wrap("Start it: telepy vpn office-pi@pi 192.168.1.0/24 --dns-domain corp.lan", 30), ["Start it: telepy vpn", "office-pi@pi 192.168.1.0/24", "--dns-domain corp.lan"]);
        assert_eq!(wrap("The service: sudo asks once", 20), ["The service: sudo", "asks once"], "not every word after a colon is a command");
        assert_eq!(wrap(&format!("office-pi:/var/log/syslog → ./syslog (47{GLUE}KB)"), 40), ["office-pi:/var/log/syslog → ./syslog", "(47 KB)"]);
        // 一個字比較窄的第一行還寬、從中間切開時也是。/ Also in a word wider than a narrower first line, which is cut inside.
        assert_eq!(wrap_hanging(&format!("47{GLUE}KB{GLUE}sent"), 7, 20), ["47 KB s", "ent"]);
        // 雙引號裡的東西不拆開。/ What is inside double quotes stays whole.
        assert_eq!(wrap("~/.zshrc line 1: eval \"$(telepy completions zsh)\" (backed up first)", 40), ["~/.zshrc line 1:", "eval \"$(telepy completions zsh)\" (backed", "up first)"]);
        assert_eq!(wrap("Telepy hasn't put your key \"my laptop key\" on box", 30), ["Telepy hasn't put your key", "\"my laptop key\" on box"]);
        // 旗標與它的值不拆開。/ A flag and its value stay together.
        assert_eq!(wrap("Scan first or name one: --probe 192.168.1.20:22", 40), ["Scan first or name one:", "--probe 192.168.1.20:22"]);
        assert_eq!(wrap("add --carrier. Then ping works", 14), ["add --carrier.", "Then ping", "works"]);
        assert_eq!(wrap("use --all   (everything) or --yes ", 40), ["use --all   (everything) or --yes"]);
        // 旗標後面接的是句子裡的字，就不黏。/ A flag followed by a word of the sentence is not glued to it.
        assert_eq!(wrap("a wider window or --plain shows them all", 26), ["a wider window or --plain", "shows them all"]);
        assert_eq!(wrap("repeat with --every 6h or --every off", 22), ["repeat with --every 6h", "or --every off"]);
        assert_eq!(wrap("", 30), [""]);
        assert_eq!(wrap("see /a/very/long/path/that/never/ends/anywhere/at/all for it", 20), ["see", "/a/very/long/path/", "that/never/ends/", "anywhere/at/all for", "it"]);
        // 一個反引號段落比一整行還寬：照一般的字折。/ A code span wider than a whole line wraps as ordinary words.
        assert_eq!(wrap("run `telepy config install --all --via auto` now", 24), ["run `telepy config", "install --all --via", "auto` now"]);
        // 沒有一行超過寬度（中日文兩格）。/ No line is wider than asked (CJK = two cells).
        let text = "通道 office-pi 已經上線，可以用 `telepy ssh office-pi` 連進去；需要整個網段時用 telepy vpn office-pi --all。";
        assert_eq!(wrap("No example has '辦公室的樹莓派電腦' in it", 30), ["No example has", "'辦公室的樹莓派電腦' in it"], "an English sentence breaks at blanks alone, whatever a device is called");
        for width in 8..80 {
            for line in wrap(text, width) {
                assert!(table::width(&line) <= width.max(2), "{width}: {line:?}");
            }
            assert_eq!(wrap(text, width).concat().replace(' ', ""), text.replace(' ', ""), "nothing is lost at {width}");
        }
    }

    /// 中日文沒有空白：每一行都填滿，標點不落單，反引號裡的指令、英文字與冒號後面的指令不拆開。
    /// Chinese and Japanese have no blanks: every line is filled, no punctuation is left alone, and a command in backticks,
    /// an English word and a command after a colon stay whole.
    #[test]
    fn chinese_and_japanese_wrap_between_characters() {
        let _said = lang::Speaking::now(lang::Lang::ZhTw);
        assert_eq!(wrap("這台裝置目前離線，所以連不上。", 12), ["這台裝置目前", "離線，所以連", "不上。"]);
        // 句讀不放在行首：前一個字跟著下來。/ No closing mark starts a line: the character before it comes along.
        assert_eq!(wrap("這台裝置目前，離線。", 12), ["這台裝置目", "前，離線。"]);
        assert_eq!(wrap("請先開啟（或重開）它", 10), ["請先開啟", "（或重開）", "它"]);
        assert_eq!(wrap("サーバーに接続できませんでした。", 14), ["サーバーに接続", "できませんでし", "た。"]);
        assert_eq!(wrap("執行 `telepy keys check box` 看看", 26), ["執行", "`telepy keys check box` 看", "看"]);
        assert_eq!(wrap("修正方法：telepy keys check box@pi --yes", 34), ["修正方法：", "telepy keys check box@pi --yes"]);
        assert_eq!(wrap("用Telepy的CLI連線", 9), ["用Telepy", "的CLI連線"]);
        // 引號、反引號：結尾那一個不落單。冒號後面的指令：裡面的中文名稱不拆開；一句說完了，指令也就到那裡。
        // Quotes and backticks: the closing one is never alone. A command after a colon keeps a Chinese name whole; it ends where the sentence does.
        assert_eq!(wrap("找不到 \"辦公室的樹莓派\" 這台", 22), ["找不到", "\"辦公室的樹莓派\" 這台"]);
        assert_eq!(wrap("可以用`ssh 辦公室的樹莓派`連進去", 24), ["可以用", "`ssh 辦公室的樹莓派`連進", "去"]);
        assert_eq!(wrap("現在可以這樣連線：ssh 機房-東京", 26), ["現在可以這樣連線：", "ssh 機房-東京"]);
        assert_eq!(wrap("現在可以連線：ssh 機房。之後會自己接回來", 26), ["現在可以連線：ssh 機房。之", "後會自己接回來"]);
        // 接在前一個字上的不落單：分開寫的濁點、膚色、ZWJ 串起來的表情。/ What belongs to the character before it stays with it: a separate voicing mark, a skin tone, emoji joined with ZWJ.
        for whole in ["か\u{3099}", "👍\u{1f3fd}", "👩\u{200d}💻"] {
            for width in 5..12 {
                let lines = wrap(&whole.repeat(12), width);
                assert!(lines.iter().all(|l| l.replace(whole, "").is_empty()), "{whole:?} at {width}: {lines:?}");
            }
        }
        // 行首的顏色碼不會不見。/ A colour code at the start of a line is not lost.
        assert_eq!(wrap("\x1b[1m離線\x1b[0m了", 20), ["\x1b[1m離線\x1b[0m了"]);
        let texts = [
            "通道 office-pi 目前離線（最後一次上線：3 小時前），所以 `telepy ssh office-pi` 連不進去；確認裝置有開機、有網路，再執行：telepy status office-pi。",
            "このコンピューターの鍵はまだ Telepy に登録されていません。`telepy keys add ~/.ssh/id_ed25519.pub` を実行してから、もう一度お試しください（https://telepy.example.com/tunnels/keys）。",
        ];
        for text in texts {
            for width in 24..100 {
                let lines = wrap(text, width);
                for line in &lines {
                    assert!(table::width(line) <= width, "{width}: {line:?}");
                    assert!(!line.starts_with(['，', '。', '、', '；', '：', '）', 'ー', 'っ', 'ゃ']) && !line.ends_with('（'), "{width}: {line:?}");
                }
                assert_eq!(lines.concat().replace(' ', ""), text.replace(' ', ""), "nothing is lost at {width}");
            }
        }
    }

    /// 訊息裡的換行照舊；每一行自己的縮排留著，折下去的行也縮同樣多；第一行可以比較窄（前面有 `✗ telepy:`）。
    /// Line breaks stay; a line's own indent stays and so do the lines it wraps into; the first line may be narrower.
    fn osc(url: &str) -> String {
        format!("\x1b]8;;{url}\x1b\\")
    }

    #[test]
    fn urls_become_links_without_changing_a_visible_character() {
        let end = "\x1b]8;;\x1b\\";
        let u = "https://t.example.com/tunnels?prefs=security";
        assert_eq!(linkify(&format!("Preferences → Security ({u})."), true), format!("Preferences → Security ({}{u}{end}).", osc(u)));
        assert_eq!(linkify(&format!("visit {u}, then"), true), format!("visit {}{u}{end}, then", osc(u)));
        assert_eq!(linkify("http://127.0.0.1:8118", true), format!("{}http://127.0.0.1:8118{end}", osc("http://127.0.0.1:8118")));
        assert_eq!(linkify("see https://w.example/wiki/Foo_(bar) now", true), format!("see {}https://w.example/wiki/Foo_(bar){end} now", osc("https://w.example/wiki/Foo_(bar)")));
        // 不是網址開頭的、只有 scheme 的、關掉的：原字。/ Not at a word's start, a bare scheme, or switched off: as is.
        for t in ["HTTPS_PROXY=http://127.0.0.1:8118", "https:// alone", "plain words", "ftp://x.example"] {
            assert_eq!(linkify(t, true), t);
        }
        assert_eq!(linkify(&format!("visit {u}"), false), format!("visit {u}"));
        // 網址裡不會帶出控制字元或引號。/ Nothing but URL characters goes into the sequence.
        assert_eq!(linkify("https://a.example/x\x1b]8;;evil\x07y", true), format!("{}https://a.example/x{end}\x1b]8;;evil\x07y", osc("https://a.example/x")));
        assert_eq!(linkify("\"https://a.example/\"", true), format!("\"{}https://a.example/{end}\"", osc("https://a.example/")));
        // 看得到的字跟原本一樣。/ The visible text is the original.
        assert_eq!(crate::tapi::strip_ansi(&linkify(&format!("a {u} b"), true)), format!("a {u} b"));
    }

    #[test]
    fn a_url_cut_across_lines_opens_the_whole_url_from_both() {
        let end = "\x1b]8;;\x1b\\";
        let u = "https://telepy.example.com/oauth/authorize?client_id=abcdef&state=xyz";
        let lines = wrap(&linkify(&format!("Open {u} now."), true), 40);
        let plain: Vec<String> = lines.iter().map(|l| crate::tapi::strip_ansi(l)).collect();
        // 跟沒有連結時折得一模一樣。/ Wrapped exactly as without links.
        assert_eq!(plain, wrap(&format!("Open {u} now."), 40));
        assert!(lines.len() >= 2);
        for l in &lines {
            if crate::tapi::strip_ansi(l).contains("telepy.example") || crate::tapi::strip_ansi(l).contains("state=") {
                assert!(l.contains(&osc(u)), "every part links the whole URL: {l:?}");
                assert_eq!(l.matches(&osc(u)).count(), l.matches(end).count(), "every opened link is closed on its own line: {l:?}");
            }
        }
        assert!(plain.iter().all(|l| table::width(l) <= 40));
    }

    /// 印完就留著的話裡，網址不切：再長也是完整的一行（終端機自己折），前後的字照常折；有沒有超連結都一樣。會重畫的
    /// 畫面（[`wrap`]）照舊切，那裡一行都不能超過寬度。
    /// In prose that is printed and left, an address is never cut: however long, one whole line (the terminal folds
    /// it), the words around it wrapped as usual; the same with and without hyperlinks. A page that is drawn again
    /// ([`wrap`]) cuts as before: no line of it may be too wide.
    #[test]
    fn an_address_in_prose_is_never_cut() {
        let end = "\x1b]8;;\x1b\\";
        let u = "https://telepy.example.com/tunnels/keys?add=ssh-ed25519%20AAAAC3NzaC1lZDI1NTE5AAAAIACFRsjgvKF3KnuJxEpT7cJfd%2FYYqJR&name=laptop&from=cli";
        // (the passage, the first line's width, the later lines' width, the lines)
        let cases: [(String, usize, usize, Vec<String>); 6] = [
            (format!("  Open this in your browser: {u}"), 80, 80, vec!["  Open this in your browser:".into(), format!("  {u}")]),
            (format!("Open {u} now, then come back here."), 40, 40, vec!["Open".into(), u.into(), "now, then come back here.".into()]),
            (format!("See the page ({u})."), 40, 40, vec!["See the page".into(), format!("({u}).")]),
            (u.to_string(), 24, 24, vec![u.into()]),
            // 第一行比較窄（前面有 `✗ telepy:`）、後面的行放得下也一樣不切。/ A narrower first line (`✗ telepy:` in front) that the later lines would hold: not cut either.
            ("https://telepy.example.com/tunnels/keys and more".to_string(), 30, 60, vec!["https://telepy.example.com/tunnels/keys".into(), "and more".into()]),
            (format!("export HTTPS_PROXY=http://127.0.0.1:8118/{} first", "a".repeat(40)), 30, 30, vec!["export".into(), format!("HTTPS_PROXY=http://127.0.0.1:8118/{}", "a".repeat(40)), "first".into()]),
        ];
        for (text, first, rest, lines) in cases {
            assert_eq!(prose(&text, first, rest), lines, "{text:?} at {first}/{rest}");
            // 有超連結時看得到的字一樣，網址那一行只開一次、關一次。/ With hyperlinks the visible text is the same, and the address's line opens one link and closes it.
            let linked = prose(&linkify(&text, true), first, rest);
            assert_eq!(linked.iter().map(|l| crate::tapi::strip_ansi(l)).collect::<Vec<_>>(), lines, "{text:?} at {first}/{rest}, linked");
            for l in linked.iter().filter(|l| l.contains("\x1b]8;;h")) {
                assert_eq!((l.matches("\x1b]8;;h").count(), l.matches(end).count()), (1, 1), "{l:?}");
            }
        }
        // 每一種印完就留著的排版都一樣。/ The same in every layout that is printed and left.
        let whole = |out: String| out.lines().any(|l| l.trim_end().ends_with(u));
        assert!(whole(said(Mark::Ok, &format!("Open {u}"), 60, false)) && whole(hinted(&format!("Open {u}"), 60, false)) && whole(told(&format!("  Open this in your browser: {u}"), color::PLAIN, 60, false)));
        assert!(whole(failed(&format!("no key yet\n  Open {u}"), 60, false)) && whole(failed(u, 60, false)));
        // 會重畫的畫面照舊：一行都不超過寬度。很長的路徑哪裡都照舊切在分隔字元後面。
        // A page that is drawn again, as before: no line wider than asked. A long path is cut after a separator everywhere.
        assert!(wrap(&format!("Open {u} now."), 40).iter().all(|l| table::width(l) <= 40));
        assert_eq!(prose("see /a/very/long/path/that/never/ends/anywhere/at/all for it", 20, 20), wrap("see /a/very/long/path/that/never/ends/anywhere/at/all for it", 20));
    }

    #[test]
    fn wrapped_lines_keep_their_indent() {
        assert_eq!(wrap("first line\n  an indented piece of advice that is long", 24), ["first line", "  an indented piece of", "  advice that is long"]);
        assert_eq!(wrap_hanging("one two three four five six", 9, 14), ["one two", "three four", "five six"]);
        // 顏色碼不算寬度。/ Colour codes have no width.
        let painted = format!("{} and more words here", color::paint(true, color::GOOD, "online"));
        assert_eq!(wrap(&painted, 12), [format!("{} and", color::paint(true, color::GOOD, "online")), "more words".to_string(), "here".to_string()]);
    }

    #[test]
    fn outcomes_hints_and_failures_hang_under_their_text() {
        assert_eq!(said(Mark::Ok, "Wrote 2 hosts to ~/.ssh/telepy.conf: office-pi, nas-box.", 34, false), "✓ Wrote 2 hosts to\n  ~/.ssh/telepy.conf: office-pi,\n  nas-box.\n");
        assert_eq!(said(Mark::Ok, "Done.", 80, false), "✓ Done.\n");
        assert_eq!(hinted("Press Ctrl+C to stop; the forward ends with it.", 30, false), "  Press Ctrl+C to stop; the\n  forward ends with it.\n");
        assert_eq!(
            failed("Not signed in to this server. Run `telepy login <url>` first.\n  Or set TELEPY_URL and TELEPY_TOKEN.", 40, false),
            "✗ telepy: Not signed in to this server.\n  Run `telepy login <url>` first.\n  Or set TELEPY_URL and TELEPY_TOKEN.\n"
        );
        for width in 24..120 {
            for text in [said(Mark::Warn, "Kept office-pi: another Telepy server already uses these names on this computer.", width, false), failed("'nope' is neither a topic (everyday, forward, vpn, many, files) nor a command.", width, false)] {
                assert!(text.lines().all(|l| table::width(l) <= width), "{width}: {text}");
            }
        }
    }

    /// 印完就留在畫面上的話：指令比一整行還寬也不從中間換行，自己一行（交給終端機折，複製下來才是完整的一條；
    /// 斷成兩行的，貼上去會先執行前半段）。前後的話照常折。會重畫的畫面用 [`wrap`]，那裡一行都不能超過。
    /// Prose that stays on the screen: a command wider than a line gets no line break inside but a line of its own (the
    /// terminal folds it, so it copies whole; broken in two, its first half would run by itself when pasted). The words
    /// around it wrap as usual. Pages that are drawn again use [`wrap`], where no line may be too wide.
    #[test]
    fn a_command_wider_than_a_line_is_printed_unbroken() {
        let command = "telepy share add nas carol --permission edit --no-accounts --until 2026-12-31T21:37:27+08:00";
        let share = format!("To share it again: {command}");
        assert_eq!(hinted(&share, 60, false), format!("  To share it again:\n  {command}\n"));
        assert_eq!(hinted(&share, 200, false), format!("  {share}\n"), "with room for it, it stays in its sentence");
        assert_eq!(said(Mark::Warn, &share, 60, false), format!("! To share it again:\n  {command}\n"));
        assert_eq!(failed(&format!("Nope.\n  {share}"), 60, false), format!("✗ telepy: Nope.\n  To share it again:\n  {command}\n"));
        assert_eq!(failed(&share, 60, false), format!("✗ telepy: To share it again:\n  {command}\n"));
        assert_eq!(told(&share, color::PLAIN, 60, false), format!("To share it again:\n{command}\n"));
        let mut g = Group::new("");
        g.row("again", "gone").hint(&share);
        assert_eq!(render_to(&[g], false, 60), format!("  again  gone\n         To share it again:\n         {command}\n"));
        // 反引號裡的也是；後面的話從下一行接著說。/ One in backticks too; what follows it goes on in the next line.
        assert_eq!(hinted(&format!("Then run `{command}` and wait."), 60, false), format!("  Then run\n  `{command}`\n  and wait.\n"));
        assert_eq!(hinted(&format!("Again: {command}   (its end as it was)"), 60, false), format!("  Again:\n  {command}\n  (its end as it was)\n"));
        // 替 shell 加了單引號的名稱裡有括號、兩個空白或句號：還在引號裡，指令沒有結束。沒有關起來的那一個是撇號，不是引號。
        // A name quoted for the shell with a bracket, two blanks or a full stop in it: still inside the quotes, so the command isn't over. One that nothing closes is an apostrophe and no quote.
        for name in ["'group:ops (a)'", "'group:R&D  team'", "'group:it'\\''s  (ours)'", "'group:機房。東京（備用） x'"] {
            let command = format!("telepy share add nas {name} --no-accounts --until 2027-01-31T21:37:27+08:00");
            for lang in [lang::Lang::En, lang::Lang::Ja] {
                let _said = lang::Speaking::now(lang);
                assert_eq!(hinted(&format!("Again: {command}"), 60, false), format!("  Again:\n  {command}\n"), "{lang:?}");
                assert_eq!(hinted(&format!("Again: {command}   (the end of it, as it was before)"), 60, false), format!("  Again:\n  {command}\n  (the end of it, as it was before)\n"), "{lang:?}");
            }
        }
        // 引號裡的反斜線就是反斜線：名稱以它結尾，引號還是關起來了，指令到那裡為止。/ Within quotes a backslash is just that: behind a name that ends with one the quote is closed all the same, and the command ends there.
        assert_eq!(hinted("Again: telepy share rm nas 'group:R&D\\'  (it's carol's group)", 45, false), "  Again: telepy share rm nas 'group:R&D\\'\n  (it's carol's group)\n");
        assert_eq!(hinted("Look: ssh the-room-of-somebody's  (or any other)", 40, false), "  Look: ssh the-room-of-somebody's  (or\n  any other)\n");
        // 引號裡的名稱不是指令，太寬就照字折。/ A name in quotes is no command: too wide, it wraps at its words.
        assert_eq!(hinted("called \"the one in the back of the server room\"", 30, false), "  called \"the one in the back\n  of the server room\"\n");
    }

    /// 寬度：終端機的；不是終端機時看 COLUMNS，再沒有就 100。散文留最後一格、最多 100 格。
    /// The width: the terminal's; no terminal = COLUMNS, else 100. Prose keeps the last column free and stops at 100.
    #[test]
    fn the_width_comes_from_the_terminal_then_columns() {
        let none = |_: &str| None;
        assert_eq!(columns_from(Some(72), none), 72);
        assert_eq!(columns_from(None, none), 100);
        assert_eq!(columns_from(None, |k| (k == "COLUMNS").then(|| "120".to_string())), 120);
        assert_eq!(columns_from(Some(72), |k| (k == "COLUMNS").then(|| "120".to_string())), 72, "a real terminal wins");
        assert_eq!(columns_from(None, |k| (k == "COLUMNS").then(|| "wide".to_string())), 100);
        assert_eq!([fit_prose(80), fit_prose(100), fit_prose(101), fit_prose(240), fit_prose(10)], [79, 99, 100, 100, 24]);
    }

    /// 值與提示在自己的那一欄裡折行；很窄時值改排在標籤底下；不限寬度時跟以前一模一樣。
    /// Values and hints wrap inside their own column; when it is very narrow values go under the labels; without a
    /// limit it is what it always was.
    #[test]
    fn group_values_wrap_inside_their_column() {
        let mut g = Group::new("This computer");
        g.marked(Mark::Ok, "ssh config dir", "/Users/someone/Library/Application Support/telepy/ssh");
        g.marked(Mark::Warn, "ssh key", "this computer has none").hint("`telepy keys add` makes and adds one (ssh / scp / sftp need it)");
        let wide = render(std::slice::from_ref(&g), false);
        assert_eq!(render_to(std::slice::from_ref(&g), false, 200), wide);
        assert_eq!(
            render_to(std::slice::from_ref(&g), false, 50),
            "This computer\n  ✓ ssh config dir  /Users/someone/Library/\n                    Application Support/telepy/ssh\n  ! ssh key         this computer has none\n                    `telepy keys add` makes and\n                    adds one (ssh / scp / sftp\n                    need it)\n"
        );
        assert_eq!(
            render_to(std::slice::from_ref(&g), false, 30),
            "This computer\n  ✓ ssh config dir\n      /Users/someone/Library/\n      Application\n      Support/telepy/ssh\n  ! ssh key\n      this computer has none\n      `telepy keys add` makes\n      and adds one (ssh / scp\n      / sftp need it)\n"
        );
        for width in 24..120 {
            // 只有指令可以超過：它不拆開。/ Only a command may be wider: it is not broken.
            let fits = |l: &str| table::width(l) <= width || l.trim() == "`telepy keys add`";
            assert!(render_to(std::slice::from_ref(&g), false, width).lines().all(fits), "{width}");
        }
    }

    /// 指令那幾行不折（要能整行複製）；值是空的時候第一條接在標籤後面。沒有標籤的一串：值直接接在記號後面。
    /// Command lines are never wrapped (they must copy whole); with an empty value the first follows the label. A list
    /// without labels: the value follows the mark.
    #[test]
    fn commands_to_copy_and_lists_without_labels() {
        let mut g = Group::new("Use it");
        g.row("curl", "").code("curl -x http://127.0.0.1:8118 https://ifconfig.me").hint("shows the device's address");
        g.row("programs", "set these two").code("export HTTPS_PROXY=http://127.0.0.1:8118").code("export HTTP_PROXY=http://127.0.0.1:8118");
        assert_eq!(
            render_to(std::slice::from_ref(&g), false, 40),
            "Use it\n  curl      curl -x http://127.0.0.1:8118 https://ifconfig.me\n            shows the device's address\n  programs  set these two\n            export HTTPS_PROXY=http://127.0.0.1:8118\n            export HTTP_PROXY=http://127.0.0.1:8118\n"
        );
        let mut list = Group::new("What changed");
        list.marked(Mark::Off, "", "HostName, Port written once for office-pi nas-box (4 lines moved into one block)");
        list.marked(Mark::Warn, "", "line 9: Foo is not an OpenSSH option");
        assert_eq!(
            render_to(std::slice::from_ref(&list), false, 44),
            "What changed\n  - HostName, Port written once for\n    office-pi nas-box (4 lines moved into\n    one block)\n  ! line 9: Foo is not an OpenSSH option\n"
        );
        assert_eq!(told("Networks behind office-pi: 192.168.1.0/24, 10.0.0.0/8\n  The ones its own interfaces are on.", color::PLAIN, 30, false), "Networks behind office-pi:\n192.168.1.0/24, 10.0.0.0/8\n  The ones its own interfaces\n  are on.\n");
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
        // 每一欄自己的下限：不能切的欄位（時間）原樣，其他的讓位。/ A floor per column: one that must not be cut (a time) stays, the others give way.
        assert_eq!(fit_columns_min(&[19, 34, 9], 2, 50, &[19, 12, 9]), [19, 18, 9]);
        assert_eq!(fit_columns_min(&[19, 34, 9], 2, 30, &[19, 12, 9]), [19, 12, 9], "it stops at the floors");
        assert_eq!(clip("tunnels:read ssh:exec ssh:files", 14), "tunnels:read …");
        assert_eq!(clip("short", 14), "short");
        assert_eq!(table::width(&clip("通道通道通道通道", 9)), 9);
        for (max, want) in [
            (47, "telepy share add › nas › alice › Can sign in to"),
            (46, "… › nas › alice › Can sign in to"),
            (31, "… › alice › Can sign in to"),
            (20, "… › Can sign in to"),
            (17, "Can sign in to"),
            (9, "Can sign…"),
        ] {
            assert_eq!(clip_title("telepy share add › nas › alice › Can sign in to", max), want, "{max}");
        }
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
        // 字型缺字的終端機：每個字換成一格寬的 ASCII。/ Where the font lacks them, each becomes one ASCII character, one cell wide.
        let line = format!("{} {}", FRAMES.concat(), progress_line("a.iso", 30, Some(100), Duration::from_secs(3), Duration::ZERO, 100, false));
        let simple = moving_on(&line, true);
        let bare = simple.strip_prefix("\x1b[?7l").and_then(|s| s.strip_suffix("\x1b[?7h")).unwrap();
        assert!(bare.is_ascii() && bare.len() == table::width(&line), "{bare}");
        assert_eq!(moving_on("⠋ 資料…", false), "\x1b[?7l⠋ 資料…\x1b[?7h");
    }
}
