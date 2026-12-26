//! rsync 邊傳邊說的話：哪些是數字、哪些是檔名、哪些照樣印，以及從這些知道傳到哪裡了。不碰畫面與 process，時間由外面給。
//!
//! 量過的（3.1.3、3.5.0、2.6.9、3.0.9、macOS 內建的 openrsync）：
//! - 3.1 起 `--info=progress2` 說的是整趟：`6,291,456  33%  3.88MB/s  0:00:01 (xfr#1, to-chk=44/46)`，用 `\r` 重寫同一行。
//!   **百分比是「傳過去的 ÷ 全部檔案有多大」**：只有一個檔案變了的話，從頭到尾都是 0 %。所以大部分東西都沒變的時候改用「檢查了幾個」。
//!   清單還在讀的時候寫 `ir-chk`，總數還會長，百分比不能信。括號裡的只有一個檔案傳完、或檢查到一段落時才有。
//! - 更早的與 openrsync 只有 `--progress`，說的是一個個檔案：`4128768  66%  3.93MB/s  0:00:00 (xfer#1, to-check=8/10)`。
//!   `to-check` 在 rsync 是還剩幾個，在 openrsync 是第幾個。它們沒有 `-v` 也會多說幾句（[`chatter`]）。
//!
//! What rsync says as it goes: which of it is numbers, which are file names, what is printed as ever, and how far that means
//! it is. It touches neither the screen nor the process, and is given the time.
//!
//! Measured (3.1.3, 3.5.0, 2.6.9, 3.0.9 and macOS' own openrsync):
//! - From 3.1 on, `--info=progress2` speaks of the whole run, rewriting one line with `\r` (above). **Its percent is what was
//!   sent out of the size of everything**: with one changed file it stays at 0 % to the end. So when most things are unchanged, how
//!   many were checked is shown instead. While the list is still being read it writes `ir-chk`; the total still grows then
//!   and the percent can't be trusted. The part in brackets comes only once a file is done or a stretch was checked.
//! - Older ones and openrsync have only `--progress`, about one file at a time (above). `to-check` is how many are left in
//!   rsync and which one it is in openrsync. They also say a few things without `-v` ([`chatter`]).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::args::Wants;
use crate::{clean, ui};

/// 我們請 rsync 寫在檔名前面的，才認得出哪些行是檔名。/ What we have rsync write in front of a file name, to tell those lines from the rest.
pub const MARK: &str = "telepy>";
/// 速度看最近這麼久。/ The rate is that of this last while.
const WINDOW: Duration = Duration::from_secs(5);
/// 至少檢查過這麼多個，才看得出大部分是不是沒變。/ This many have to be checked before it shows whether most are unchanged.
const ENOUGH: u64 = 8;

/// 哪一種 rsync。/ Which rsync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 3.1 起。/ From 3.1 on.
    New,
    Old,
    /// macOS 內建的。/ macOS' own.
    Open,
}

/// `rsync --version` 說的；認不得、太舊（沒有 `--out-format`）= `None`。/ From what `rsync --version` says; `None` for one not known, or too old for `--out-format`.
pub fn kind(version: &str) -> Option<Kind> {
    if version.starts_with("openrsync") {
        return Some(Kind::Open);
    }
    let number = version.strip_prefix("rsync")?.trim_start().strip_prefix("version ")?.trim_start().trim_start_matches('v');
    let mut parts = number.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    match (next(), next(), next()) {
        version if version >= (3, 1, 0) => Some(Kind::New),
        version if version >= (2, 6, 7) => Some(Kind::Old),
        _ => None,
    }
}

/// 加在使用者的選項前面的。/ What goes in front of the user's own options.
pub fn options(kind: Kind, wants: Wants) -> Vec<String> {
    let mut out = vec![if kind == Kind::New { "--info=progress2,flist1" } else { "--progress" }.to_string()];
    if !wants.own_format {
        out.push(format!("--out-format={MARK}%n%L"));
    }
    if !wants.names && !wants.own_format {
        // 名稱原樣給我們，不寫成 `\#346`。這個選項管的是 rsync 說的每一句，不只檔名那幾行：所以印出去的全部都過 [`tame`]。
        // Names come to us as they are, not as `\#346`. The option holds for everything rsync says, not only for the lines of names: so all that is printed goes through [`tame`].
        out.push("-8".into());
    }
    out
}

/// 一行數字。/ One line of numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Numbers {
    bytes: u64,
    percent: u64,
    at: Option<At>,
}

/// 括號裡的：傳完幾個、`to-chk=a/b` 的兩個數字、清單是不是還在讀。/ What is in brackets: how many are copied, both numbers of `to-chk=a/b`, and whether the list is still being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct At {
    copied: u64,
    a: u64,
    b: u64,
    growing: bool,
}

/// 有沒有千分位（`,` 或 `.`）、有沒有單位（`-h`：1000；`-hh`：1024）都讀得懂。/ With or without thousands separators (`,` or `.`) or a unit (`-h`: 1000, `-hh`: 1024; close enough either way).
fn amount(word: &str) -> Option<u64> {
    let unit = word.chars().next_back().filter(char::is_ascii_alphabetic);
    let Some(unit) = unit else {
        let digits: String = word.chars().filter(|c| !matches!(c, ',' | '.')).collect();
        return digits.parse().ok();
    };
    let power = ['K', 'M', 'G', 'T', 'P'].iter().position(|u| *u == unit.to_ascii_uppercase())?.saturating_add(1);
    let number: f64 = word.trim_end_matches(unit).replace(',', ".").parse().ok()?;
    Some((number * 1000f64.powi(i32::try_from(power).ok()?)) as u64)
}

fn numbers(line: &str) -> Option<Numbers> {
    let mut words = line.split_whitespace().peekable();
    let bytes = amount(words.next()?)?;
    let percent = words.next()?.strip_suffix('%')?.parse().ok()?;
    // openrsync 在快到算不出速度時，那一欄是空的。/ openrsync leaves the rate out when it was too quick to tell.
    words.next_if(|rate| rate.ends_with("/s"));
    if !words.next()?.contains(':') {
        return None;
    }
    let rest = words.collect::<Vec<_>>().join(" ");
    let at = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).and_then(|r| {
        let (copied, chk) = r.split_once(", ")?;
        let (word, chk) = chk.split_once('=')?;
        let (a, b) = chk.split_once('/')?;
        Some(At { copied: copied.split_once('#')?.1.parse().ok()?, a: a.parse().ok()?, b: b.parse().ok()?, growing: word.starts_with("ir-") })
    });
    (rest.is_empty() || at.is_some()).then_some(Numbers { bytes, percent, at })
}

/// 沒有 `-v` 的 rsync 本來不說、因為我們加的選項才說的。/ What rsync would not say without `-v`, and says only because of the options we add.
fn chatter(line: &str) -> bool {
    let line = line.trim();
    matches!(line, "" | "done" | "sending incremental file list" | "receiving incremental file list" | "1 file to consider")
        || ["building file list", "receiving file list", "sending file list", "total size is "].iter().any(|start| line.starts_with(start))
        || [" files to consider", " files..."].iter().any(|end| line.ends_with(end))
        || (line.starts_with("sent ") && line.contains(" bytes  received "))
}

/// 講到傳檔了：數字之外，檔名與清單的那幾句。登入之後才有；`-vv` 的 rsync 在連線之前就說的（`opening connection using: …`）不是。
/// It speaks of the copy: besides the numbers, a name and the words about the list. Those come only once signed in; what an rsync with `-vv` says before it has a connection (`opening connection using: …`) is not among them.
fn of_the_copy(line: &str) -> bool {
    line.starts_with(MARK) || (!line.trim().is_empty() && chatter(line))
}

/// 給終端機的。rsync 與它的 ssh 說的話裡有別人取的檔名，而終端機會照著控制字元做事（`clean.rs`）：那些字元與不成字的位元組，寫成 rsync 自己
/// 改寫時的樣子（`\#033`），看得出是哪個檔案，終端機也不會照做。量過的：GNU rsync 本來就這樣寫 C0 控制字元，但 DEL、C1（`\u{9b}` = CSI）與
/// 雙向文字的控制碼照轉；openrsync 的檔名行有改寫，「skipping non-regular file」與錯誤行連 ESC 都照轉；我們加的 `-8` 又把它本來會改寫的
/// 高位元位元組放出來。換行、tab 與行尾的 `\r\n`（ssh 的話都這樣結尾）留著。
///
/// For the terminal. What rsync and its ssh say has file names in it that somebody else chose, and a terminal acts on control
/// characters (`clean.rs`): those, and bytes that are no text, are written the way rsync itself rewrites such bytes (`\#033`),
/// so the file can still be told and the terminal does nothing. Measured: GNU rsync writes C0 controls that way already, but
/// passes DEL, C1 (`\u{9b}` = CSI) and the bidirectional controls; openrsync rewrites its lines of names, while "skipping
/// non-regular file" and its errors pass even ESC; and the `-8` we add lets out the high bytes it would have rewritten. A
/// newline, a tab and the `\r\n` a line of ssh ends with stay.
pub fn tame(said: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(said.len());
    let rewritten = |out: &mut Vec<u8>, bytes: &[u8]| bytes.iter().for_each(|byte| out.extend_from_slice(format!("\\#{byte:03o}").as_bytes()));
    for chunk in said.utf8_chunks() {
        let mut chars = chunk.valid().chars().peekable();
        while let Some(c) = chars.next() {
            let (mut buf, ends_line) = ([0u8; 4], c == '\r' && chars.peek() == Some(&'\n'));
            let bytes = c.encode_utf8(&mut buf).as_bytes();
            if clean::dangerous(c) && !ends_line {
                rewritten(&mut out, bytes);
            } else {
                out.extend_from_slice(bytes);
            }
        }
        rewritten(&mut out, chunk.invalid());
    }
    out
}

/// stderr 上的幾整行，給終端機的。傳檔開始之後的空行不印：GNU rsync 要抱怨時先換一行，為的是結束它那一行數字，而那一行是我們要它寫的，
/// 也沒有印出來。那之前的照印（登入時 ssh 的橫幅裡可以有空行）。
/// Whole lines from stderr, for the terminal. Once the copy is under way an empty line is left out: before GNU rsync
/// complains it ends its line of numbers with a line break, and that line is there only because we asked for it, and was
/// never printed. Before that they stay (a banner ssh shows while signing in may have empty lines).
pub fn complaints(lines: &[u8], copying: bool) -> Vec<u8> {
    let kept: Vec<u8> = lines.split_inclusive(|byte| *byte == b'\n').filter(|line| !(copying && matches!(*line, b"\n" | b"\r\n"))).flatten().copied().collect();
    tame(&kept)
}

/// 傳到哪裡了。/ How far it is.
#[derive(Debug)]
pub struct Far {
    kind: Kind,
    wants: Wants,
    only: Option<String>,
    /// 還沒收完的那一行。/ The line that is not complete yet.
    partial: Vec<u8>,
    /// 第一次講到傳檔（[`of_the_copy`]、數字）：從這裡起才畫，那之前它的 ssh 可能還在終端機上問密碼。
    /// When it first spoke of the copy ([`of_the_copy`], numbers): drawing begins here, for until then its ssh may still be asking for a password on the terminal.
    begun: Option<Instant>,
    /// 最後一次有動靜。/ When something last moved.
    fresh: Option<Instant>,
    bytes: u64,
    /// 一個個檔案說的那種：前面的檔案加起來多大。/ For those that speak of one file at a time: the size of the files before it.
    before: u64,
    percent: u64,
    pub copied: u64,
    /// 說過名字的有幾個（資料夾也算）。/ How many were named (folders as well).
    named: u64,
    /// 說過名字的不全是資料夾。/ Not only folders were named.
    pub more_than_folders: bool,
    /// 到了 `--stats` 的那一段。/ It has come to the figures of `--stats`.
    figures: bool,
    checked: u64,
    all: u64,
    growing: bool,
    /// 大部分沒變：算檢查了幾個。/ Most are unchanged: what counts is how many were checked.
    by_entries: bool,
    /// 從大小與百分比推出來的全部大小：至少、至多。/ The size of everything, worked out from the bytes and the percent: at least, at most.
    total: Option<(u64, u64)>,
    now: String,
    lately: VecDeque<(Instant, u64)>,
}

impl Far {
    pub fn new(kind: Kind, wants: Wants, only: Option<String>) -> Far {
        Far {
            kind, wants, only, partial: Vec::new(), begun: None, fresh: None, bytes: 0, before: 0, percent: 0, copied: 0, named: 0, more_than_folders: false, figures: false,
            checked: 0, all: 0, growing: false, by_entries: false, total: None, now: String::new(), lately: VecDeque::new(),
        }
    }

    /// 收進 rsync 說的，回該印的。/ Takes in what rsync says; returns what to print.
    pub fn heard(&mut self, bytes: &[u8], at: Instant) -> Vec<u8> {
        let mut print = Vec::new();
        for &byte in bytes {
            if !matches!(byte, b'\n' | b'\r') {
                self.partial.push(byte);
                continue;
            }
            let line = std::mem::take(&mut self.partial);
            self.line(&line, byte == b'\n', at, &mut print);
        }
        // 數字那一行要等下一次重寫才收得完，先看一眼：不然畫面總是晚一次。一個個檔案說的那種，傳完那一行馬上就換行，等它。
        // A line of numbers is complete only when it is written again, so look at it now, or the picture is always one behind.
        // For those that speak of one file at a time, the line that ends a file is complete at once: wait for that.
        if let Some(n) = numbers(&String::from_utf8_lossy(&self.partial)).filter(|n| self.kind == Kind::New || n.at.is_none()) {
            self.count(n, at);
        }
        print
    }

    /// 說完了：最後沒有換行的那一段。/ It said all it had: what is left without a line end.
    pub fn over(&mut self, at: Instant) -> Vec<u8> {
        let (line, mut print) = (std::mem::take(&mut self.partial), Vec::new());
        if !line.is_empty() {
            self.line(&line, true, at, &mut print);
        }
        print
    }

    fn line(&mut self, line: &[u8], whole: bool, at: Instant, print: &mut Vec<u8>) {
        let text = String::from_utf8_lossy(line);
        if let Some(n) = numbers(&text) {
            return self.count(n, at);
        }
        if of_the_copy(&text) {
            self.begun.get_or_insert(at);
        }
        // 用 `\r` 結束的只有數字與「幾個檔案」的計數；檔名裡的 `\r` rsync 會改寫。/ Only numbers and counts of files end in `\r`; one in a file name rsync writes differently.
        if !whole {
            return;
        }
        let mut say = |line: &[u8]| {
            print.extend_from_slice(&tame(line));
            print.push(b'\n');
        };
        if let Some(name) = text.strip_prefix(MARK) {
            self.fresh = Some(at);
            self.named = self.named.saturating_add(1);
            if !name.ends_with('/') {
                self.more_than_folders = true;
                self.now = clean::line(name).into_owned();
            }
            if self.wants.names {
                say(line.get(MARK.len()..).unwrap_or_default());
            }
        } else if self.figures {
            say(line);
        } else if self.wants.stats && !self.wants.names && text.starts_with("Number of files:") {
            // 從這裡到最後都是要來的，連空行在內（這一行前面的那個 openrsync 沒有）。/ From here to the end is what was asked for, empty lines and all (openrsync has none in front of this one).
            self.figures = true;
            if self.kind != Kind::Open {
                say(b"");
            }
            say(line);
        } else if self.wants.names || !self.unasked(&text) {
            if self.wants.own_format {
                self.named = self.named.saturating_add(1);
                self.more_than_folders = true;
            }
            say(line);
        }
    }

    /// 只因為我們加的選項才說的。要了檔名（`--out-format`）它才說刪了哪些；檔名前面有我們的記號，不會跟那個混在一起。
    /// Said only because of the options we add. It tells what it deletes only when names are asked for (`--out-format`); a file name has our mark in front, so it is never taken for that.
    fn unasked(&self, line: &str) -> bool {
        chatter(line) || (!self.wants.own_format && line.starts_with("deleting "))
    }

    fn count(&mut self, n: Numbers, at: Instant) {
        self.begun.get_or_insert(at);
        let before = (self.bytes, self.checked, self.copied);
        self.bytes = if self.kind == Kind::New { n.bytes } else { self.before.saturating_add(n.bytes) };
        self.percent = n.percent;
        if self.kind == Kind::New || self.is_only() {
            self.narrow(n);
        }
        if let Some(now) = n.at {
            (self.copied, self.all, self.growing) = (now.copied, now.b, now.growing);
            let checked = if self.kind == Kind::Open { now.a.saturating_add(1) } else { now.b.saturating_sub(now.a) };
            self.checked = self.checked.max(checked).min(self.all);
            // 第一次複製時每個東西都說得出名字，只有還沒輪到的資料夾例外（清單裡它們排在前面）：所以進去要差很多，出來只要過半。
            // On a first copy everything gets named, except folders whose turn has not come (they are listed ahead of what is in them): so it takes a lot to begin with this, and half to leave it.
            self.by_entries = self.checked >= ENOUGH && self.named.saturating_mul(if self.by_entries { 2 } else { 4 }) < self.checked;
            if self.kind != Kind::New {
                (self.before, self.percent) = (self.bytes, 0);
            }
        }
        if before != (self.bytes, self.checked, self.copied) {
            self.fresh = Some(at);
        }
        if self.bytes != before.0 {
            self.lately.push_back((at, self.bytes));
            while self.lately.get(1).is_some_and(|(then, _)| at.duration_since(*then) >= WINDOW) {
                self.lately.pop_front();
            }
        }
    }

    /// 百分比是捨去的整數，所以每一行都給全部大小一個範圍；疊起來很快就夠準，剩餘時間不會一跳一跳的。
    /// The percent is rounded down, so every line gives a range for the size of everything; together they are soon close enough for a time left that doesn't jump.
    fn narrow(&mut self, n: Numbers) {
        if n.percent == 0 || n.percent >= 100 {
            return;
        }
        let part = |percent: u64| n.bytes.saturating_mul(100).checked_div(percent).unwrap_or(0);
        let (least, most) = (part(n.percent.saturating_add(1)), part(n.percent));
        let both = self.total.map(|(l, m)| (l.max(least), m.min(most))).filter(|(l, m)| l <= m);
        self.total = Some(both.unwrap_or((least, most)));
    }

    /// 整趟就是一個檔案。/ The whole run is one file.
    pub fn is_only(&self) -> bool {
        self.only.as_deref() == Some(self.now.as_str())
    }

    /// 做了多少、總共多少；還說不準就是 `None`。/ How much of how much is done; `None` while that can't be told.
    fn share(&self) -> Option<(u64, u64)> {
        let entries = (self.all > 0 && !self.growing).then_some((self.checked, self.all));
        match self.kind {
            _ if self.is_only() => (self.bytes > 0).then_some((self.percent.max(if self.copied > 0 { 100 } else { 0 }), 100)),
            Kind::New if self.by_entries || self.bytes == 0 => entries,
            Kind::New => (!self.growing).then_some((self.percent, 100)),
            // 正在傳的那一個算它傳了幾成。/ The one under way counts for as much of it as is sent.
            _ => entries.map(|(checked, all)| {
                let all = all.saturating_mul(100);
                (checked.saturating_mul(100).saturating_add(self.percent).min(all), all)
            }),
        }
    }

    fn rate(&self, at: Instant) -> Option<f64> {
        let ((then, had), (_, has)) = (self.lately.front()?, self.lately.back()?);
        let took = at.saturating_duration_since(*then);
        (took >= Duration::from_millis(500) && has > had).then(|| has.saturating_sub(*had) as f64 / took.as_secs_f64())
    }

    /// 還要多久。看不出是不是大部分都沒變之前不說：那時「全部」裡有多少其實不必傳，還不知道。
    /// How long is left. Not said before it shows whether most are unchanged: how much of "everything" needs no sending is unknown until then.
    fn left(&self, rate: Option<f64>) -> Option<Duration> {
        let (least, most) = self.total.filter(|_| self.is_only() || (self.kind == Kind::New && self.all > 0 && !self.growing && !self.by_entries))?;
        let total = least.midpoint(most);
        (self.bytes < total).then(|| rate.map(|r| ui::time_left(total.saturating_sub(self.bytes) as f64, r)))?
    }

    /// 講到傳檔了沒。/ Whether it has spoken of the copy.
    pub fn copying(&self) -> bool {
        self.begun.is_some()
    }

    /// 從第一次講到傳檔到 `at`。/ From when it first spoke of the copy until `at`.
    pub fn since(&self, at: Instant) -> Option<Duration> {
        self.begun.map(|begun| at.saturating_duration_since(begun))
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// 進度那一行；還沒有數字 = `None`。/ The progress line; `None` while there are no numbers.
    pub fn line_for<'a>(&self, label: &'a str, at: Instant) -> Option<ui::Shown<'a>> {
        let share = self.share();
        if share.is_none() && self.bytes == 0 {
            return None;
        }
        let idle = self.fresh.map_or(Duration::ZERO, |fresh| at.saturating_duration_since(fresh));
        let rate = self.rate(at);
        let size = if self.bytes > 0 { ui::size(self.bytes) } else { String::new() };
        let stalled = (idle >= ui::STALLED).then(|| tr!("nothing new for {} s", idle.as_secs()));
        Some(ui::Shown { label, share, size: (size, ui::SIZE_WIDTH), rate, left: self.left(rate), stalled })
    }

    /// 第二行：檢查了幾個、傳了幾個，以及現在是哪一個。/ The second line: how many were checked and copied, and which one is under way.
    pub fn second(&self) -> (String, String) {
        let count = match (self.all, self.growing) {
            (0, _) => String::new(),
            (_, true) => tr!("{} checked, {} copied", self.checked, self.copied),
            (_, false) => tr!("{} / {} checked, {} copied", self.checked, self.all, self.copied),
        };
        // 說的是一個個檔案時，這一個傳了幾成也寫：大檔案傳好之前，總進度不太動。/ Where it speaks of one file at a time, how much of this one is done is written too: the overall progress hardly moves during a large file.
        let part = if self.kind != Kind::New && self.percent > 0 && !self.now.is_empty() { format!(" ({}%)", self.percent) } else { String::new() };
        (count, format!("{}{part}", self.now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Wants = Wants { names: false, own_format: false, stats: false };
    const VERBOSE: Wants = Wants { names: true, ..PLAIN };
    const OWN: Wants = Wants { own_format: true, ..PLAIN };
    const STATS: Wants = Wants { stats: true, ..PLAIN };

    #[test]
    fn it_knows_which_rsync_it_talks_to() {
        for (said, want) in [
            ("rsync  version 3.5.0  protocol version 32\nCopyright", Some(Kind::New)),
            ("rsync  version v3.2.7  protocol version 31\n", Some(Kind::New)),
            ("rsync  version 3.1.0pre1  protocol version 31\n", Some(Kind::New)),
            ("rsync  version 3.0.9  protocol version 30\n", Some(Kind::Old)),
            ("rsync  version 2.6.9  protocol version 29\n", Some(Kind::Old)),
            ("rsync  version 2.6.6  protocol version 29\n", None),
            ("openrsync: protocol version 29\nrsync version 2.6.9 compatible\n", Some(Kind::Open)),
            ("rsync, but not as we know it", None),
            ("", None),
        ] {
            assert_eq!(kind(said), want, "{said:?}");
        }
    }

    #[test]
    fn numbers_are_told_from_everything_else() {
        let n = |bytes, percent, at: Option<(u64, u64, u64, bool)>| Some(Numbers { bytes, percent, at: at.map(|(copied, a, b, growing)| At { copied, a, b, growing }) });
        for (line, want) in [
            // 3.5.0
            ("      6,291,456  33%    3.88MB/s    0:00:01 (xfr#1, to-chk=44/46)", n(6_291_456, 33, Some((1, 44, 46, false)))),
            ("         32,768   0%    0.00kB/s    0:00:00  ", n(32_768, 0, None)),
            ("     13,320,000  81%   47.76MB/s    0:00:00 (xfr#4440, ir-chk=1029/5567)", n(13_320_000, 81, Some((4440, 1029, 5567, true)))),
            // 千分位是點的地方；`-h`、`-hh`。/ Where the separator is a dot; `-h`, `-hh`.
            ("      6.291.456  33%    3.88MB/s    0:00:01  ", n(6_291_456, 33, None)),
            ("          6.29M  33%    3.88MB/s    0:00:01  ", n(6_290_000, 33, None)),
            ("          1,25G  33%    3.88MB/s    0:00:01  ", n(1_250_000_000, 33, None)),
            // 2.6.9 與 openrsync。/ 2.6.9 and openrsync.
            ("     4325376  68%    3.79MB/s    0:00:00", n(4_325_376, 68, None)),
            ("     6291456 100%    3.91MB/s    0:00:01 (xfer#1, to-check=133/135)", n(6_291_456, 100, Some((1, 133, 135, false)))),
            ("              1 100%   37.58KB/s   00:00:00 (xfer#42, to-check=43/45)", n(1, 100, Some((42, 43, 45, false)))),
            ("              1 100%   00:00:00 (xfer#1, to-check=1/5)", n(1, 100, Some((1, 1, 5, false)))),
            // 收到一半的。/ Cut short.
            ("      6,291,456  33%    3.88MB/s    0:00:01 (xfr#1, to-chk=4", None),
            ("      6,291,456  33%", None),
            ("skipping non-regular file \"pipe\"", None),
            ("100 100% sure", None),
            ("", None),
        ] {
            assert_eq!(numbers(line), want, "{line:?}");
        }
    }

    /// 印出來的跟沒有我們時一樣：數字與我們加的選項才有的話不印，其他的一字不差。
    /// What is printed is what would be without us: neither the numbers nor what is said only because of the options we add, everything else to the letter.
    #[test]
    fn only_what_was_asked_for_is_printed() {
        let new = "sending incremental file list\ncreated directory /x\ndeleting old one\ntelepy>./\ntelepy>a b\n\r  1  50%  1.00kB/s  0:00:00  \r  2 100%  1.00kB/s  0:00:00 (xfr#1, to-chk=0/2)\nskipping non-regular file \"pipe\"\n\nsent 9 bytes  received 9 bytes  36.00 bytes/sec\ntotal size is 2  speedup is 0.11\n";
        let old = "building file list ... \n 0 files...\r10 files to consider\ndeleting old one\ntelepy>deleting me\n  2 100%  0.00kB/s  0:00:00 (xfer#1, to-check=0/2)\nskipping non-regular file \"pipe\"\n\nsent 9 bytes  received 9 bytes  36.00 bytes/sec\ntotal size is 2  speedup is 0.11\n";
        let own = "sending incremental file list\n*deleting   b\ndeleting c\n<f+++++++++ a\n\r  2 100%  1.00kB/s  0:00:00 (xfr#1, to-chk=0/2)\n";
        let stats = "telepy>a\n\n  2 100%  1.00kB/s  0:00:00 (xfr#1, to-chk=0/2)\n\nNumber of files: 3\nMatched data: 0 bytes\n\nsent 9 bytes  received 9 bytes  36.00 bytes/sec\ntotal size is 2  speedup is 0.11\n";
        let summary = "\nsent 9 bytes  received 9 bytes  36.00 bytes/sec\ntotal size is 2  speedup is 0.11\n";
        for (kind, wants, said, want) in [
            (Kind::New, PLAIN, new, "created directory /x\nskipping non-regular file \"pipe\"\n".to_string()),
            (Kind::New, VERBOSE, new, format!("sending incremental file list\ncreated directory /x\ndeleting old one\n./\na b\nskipping non-regular file \"pipe\"\n{summary}")),
            (Kind::Old, PLAIN, old, "skipping non-regular file \"pipe\"\n".to_string()),
            (Kind::Old, VERBOSE, old, format!("building file list ... \n10 files to consider\ndeleting old one\ndeleting me\nskipping non-regular file \"pipe\"\n{summary}")),
            (Kind::New, OWN, own, "*deleting   b\ndeleting c\n<f+++++++++ a\n".to_string()),
            (Kind::New, STATS, stats, format!("\nNumber of files: 3\nMatched data: 0 bytes\n{summary}")),
            (Kind::Open, STATS, stats, format!("Number of files: 3\nMatched data: 0 bytes\n{summary}")),
        ] {
            // 不管在哪裡斷開都一樣。/ The same wherever it is cut into pieces.
            for piece in [1, 7, said.len()] {
                let mut far = Far::new(kind, wants, None);
                let at = Instant::now();
                let mut out: Vec<u8> = said.as_bytes().chunks(piece).flat_map(|c| far.heard(c, at)).collect();
                out.extend(far.over(at));
                assert_eq!(String::from_utf8(out).unwrap(), want, "{kind:?} {wants:?} in pieces of {piece}");
                assert_eq!((far.copied, far.bytes()), (1, 2));
            }
        }
        // 最後沒有換行的那一段。/ The last piece without a line end.
        let mut far = Far::new(Kind::New, PLAIN, None);
        assert_eq!((far.heard(b"oh no", Instant::now()), far.over(Instant::now())), (Vec::new(), b"oh no\n".to_vec()));
    }

    /// 終端機會照著做的字元都改寫成 rsync 的寫法，其他的一個位元組都不動；印出去的每一種行都過這一關。
    /// What a terminal would act upon is rewritten the way rsync does it, and not a byte of anything else; every kind of line that is printed goes through it.
    #[test]
    fn what_is_printed_cannot_drive_a_terminal() {
        for (said, want) in [
            ("skipping non-regular file \"a b\"\n".as_bytes(), "skipping non-regular file \"a b\"\n".as_bytes()),
            ("中文 🍊 café\ttab\n".as_bytes(), "中文 🍊 café\ttab\n".as_bytes()),
            (b"x\x1b[2J\x07\x08y", b"x\\#033[2J\\#007\\#010y"),
            // GNU rsync 照轉的：DEL、C1、雙向文字的控制碼。/ What GNU rsync passes: DEL, C1, the bidirectional controls.
            ("d\u{7f} c\u{9b}31m r\u{202e}l".as_bytes(), b"d\\#177 c\\#302\\#23331m r\\#342\\#200\\#256l"),
            // 不成字的位元組（`-8` 放出來的）。/ Bytes that are no text (let out by `-8`).
            (b"in\xe6\x9bvalid \xff", b"in\\#346\\#233valid \\#377"),
            // ssh 的行尾留著；行裡面的 `\r` 會蓋掉前面的字。/ The way ssh ends a line stays; a `\r` inside one would write over what came before.
            (b"Permission denied.\r\nover\rwritten\r\n\r", b"Permission denied.\r\nover\\#015written\r\n\\#015"),
            // rsync 已經改寫過的不再動。/ What rsync rewrote already is left alone.
            (b"a\\#033b", b"a\\#033b"),
            (b"", b""),
        ] {
            assert_eq!(String::from_utf8_lossy(&tame(said)), String::from_utf8_lossy(want), "{:?}", String::from_utf8_lossy(said));
        }
        for (said, copying, want) in [
            // 登入時的空行留著；傳檔開始之後的是 rsync 在結束它那一行數字。/ An empty line while signing in stays; one after the copy began is rsync ending its line of numbers.
            (&b"a banner\n\nends\r\n\r\n"[..], false, &b"a banner\n\nends\r\n\r\n"[..]),
            (b"\nrsync: failed to open \"a\x1b\"\n\r\nrsync: and \"b\"\n", true, b"rsync: failed to open \"a\\#033\"\nrsync: and \"b\"\n"),
            (b"\n", true, b""),
        ] {
            assert_eq!(String::from_utf8_lossy(&complaints(said, copying)), String::from_utf8_lossy(want), "{copying}");
        }
        for (wants, said, want) in [
            (PLAIN, "skipping non-regular file \"p\u{1b}[2J\"\ntelepy>n\u{7f}\n", "skipping non-regular file \"p\\#033[2J\"\n"),
            (VERBOSE, "telepy>n\u{7f}\n", "n\\#177\n"),
            (OWN, "<f+++++++++ n\u{9b}\n", "<f+++++++++ n\\#302\\#233\n"),
            (STATS, "\nNumber of files: 3\nodd\u{8}\n", "\nNumber of files: 3\nodd\\#010\n"),
        ] {
            let (mut far, at) = (Far::new(Kind::New, wants, None), Instant::now());
            assert_eq!(String::from_utf8(far.heard(said.as_bytes(), at)).unwrap(), want, "{wants:?}");
            assert_eq!(far.second().1, if said.contains(MARK) { "n" } else { "" }, "the name in the picture is cleaned as ever");
        }
    }

    /// `-vv` 的 rsync 連線之前就說話了（量過：每一種都說這一行），那時它的 ssh 可能還在問密碼：講到傳檔才算開始。
    /// An rsync with `-vv` speaks before it has a connection (measured: each kind says this line), while its ssh may still be asking for a password: it begins once it speaks of the copy.
    #[test]
    fn it_begins_when_rsync_speaks_of_the_copy() {
        let at = Instant::now();
        for (kind, said, begun) in [
            (Kind::New, "opening connection using: ssh -l pi box rsync --server -vvlogDtpre.iLsfxCIvu . x  (9 args)\n", false),
            (Kind::Old, "opening connection using ssh box rsync --server -vvlogDtpr . x \n", false),
            (Kind::Open, "opening connection using: ssh box rsync --server -g -l -o -p -D -r -t -v -v --dirs . x\n", false),
            (Kind::New, "\n", false),
            (Kind::New, "sending incremental file list\n", true),
            (Kind::New, "receiving incremental file list\n", true),
            (Kind::Old, "building file list ... \n", true),
            (Kind::Old, " 0 files...\r", true),
            (Kind::Open, "telepy>a\n", true),
            (Kind::Open, "              1 100%   00:00:00 (xfer#1, to-check=1/5)\n", true),
            // 還沒收完的那一行數字。/ A line of numbers that is not complete yet.
            (Kind::New, "\r         32,768   0%    0.00kB/s    0:00:00  ", true),
        ] {
            let mut far = Far::new(kind, VERBOSE, None);
            far.heard(said.as_bytes(), at);
            assert_eq!(far.since(at).is_some(), begun, "{kind:?} {said:?}");
        }
    }

    /// 一步一步餵進去，看那時說的百分比。/ Fed step by step, with the percent shown at each.
    fn percents(kind: Kind, only: Option<&str>, steps: &[(&str, Option<u64>)]) -> Far {
        let (mut far, begun) = (Far::new(kind, PLAIN, only.map(String::from)), Instant::now());
        for (i, (said, want)) in steps.iter().enumerate() {
            far.heard(said.as_bytes(), begun + Duration::from_secs(i as u64));
            assert_eq!(far.share().map(|(done, all)| done * 100 / all), *want, "{kind:?} after {said:?}");
        }
        far
    }

    #[test]
    fn the_percent_means_what_it_says() {
        // 第一次複製：照大小算。/ A first copy goes by size.
        let far = percents(Kind::New, None, &[
            ("sending incremental file list\ntelepy>src/\ntelepy>src/big\n", None),
            ("\r  4,456,448  23%    3.85MB/s    0:00:03  ", Some(23)),
            ("\r  6,291,456  33%    3.88MB/s    0:00:01 (xfr#1, to-chk=44/46)\n", Some(33)),
            ("telepy>src/two\n\r  8,847,360  46%    4.01MB/s    0:00:02  ", Some(46)),
        ]);
        let left = far.left(Some(4_000_000.0)).unwrap().as_secs_f64();
        assert!((2.4..2.7).contains(&left), "19 MB in all, 10.2 MB left at 4 MB/s: {left}");
        // 最上層資料夾很多的第一次複製，一開始像是大部分沒變；過半都說得出名字就改回來。
        // A first copy with many folders at the top looks as if most were unchanged; that ends once half of them were named.
        let named = |n: usize| (0..n).map(|i| format!("telepy>src/d/{i}\n")).collect::<String>();
        percents(Kind::New, None, &[
            ("telepy>src/\ntelepy>src/d00/\ntelepy>src/d00/a\n\r  100   1%  1.00kB/s  0:00:09 (xfr#1, to-chk=960/1000)", Some(4)),
            (&format!("\n{}\r  3,000  30%  1.00kB/s  0:00:09 (xfr#30, to-chk=920/1000)", named(40)), Some(30)),
        ]);
        // 一萬個裡只有一個變了：rsync 說的一直是 0 %，照檢查了幾個算；大小是真的，剩餘時間不猜。
        // One of ten thousand changed: rsync says 0 % all along, so it goes by how many were checked; the size is true, and no time left is guessed.
        let far = percents(Kind::New, None, &[
            ("sending incremental file list\n\r  0   0%  0.00kB/s  0:00:00 (xfr#0, to-chk=9000/10000)", Some(10)),
            ("\ntelepy>src/one\n\r  70,000   0%  1.00kB/s  0:00:09  ", Some(10)),
            ("\r  90,000   1%  1.00kB/s  0:00:09 (xfr#1, to-chk=4000/10000)", Some(60)),
        ]);
        assert_eq!((far.left(Some(1000.0)), far.bytes(), far.second()), (None, 90_000, ("6000 / 10000 checked, 1 copied".into(), "src/one".into())));
        // 清單還在讀：總數還會長，不說百分比。/ The list is still being read: the total will grow, so no percent.
        let far = percents(Kind::New, None, &[
            ("telepy>a\n\r  10,641,000  76%  44.31MB/s  0:00:00 (xfr#1, ir-chk=1082/4720)", None),
            ("\n\r  18,615,000  86%  50.01MB/s  0:00:00 (xfr#6205, to-chk=1003/7321)", Some(86)),
        ]);
        assert_eq!(far.second().0, "6318 / 7321 checked, 6205 copied");
    }

    #[test]
    fn older_ones_speak_of_one_file_at_a_time() {
        for (kind, first, second) in [(Kind::Old, "xfer#1, to-check=7/9", "xfer#2, to-check=5/9"), (Kind::Open, "xfer#1, to-check=1/9", "xfer#2, to-check=3/9")] {
            let far = percents(kind, None, &[
                ("telepy>src/\ntelepy>src/big\n", None),
                // 第一個檔案傳好之前，不知道總共幾個。/ How many there are is unknown until the first file is done.
                ("     4325376  68%    3.79MB/s    0:00:00", None),
                (&format!("\r     6291456 100%    3.91MB/s    0:00:01 ({first})\n"), Some(22)),
                ("telepy>src/two\n        500  50%    3.79MB/s    0:00:00", Some(27)),
            ]);
            assert_eq!((far.bytes(), far.second()), (6_291_956, ("2 / 9 checked, 1 copied".into(), "src/two (50%)".into())));
            let far = percents(kind, None, &[(&format!("telepy>a\n 1000 100% 1.00kB/s 0:00:00 ({first})\ntelepy>b\n 1000 100% 1.00kB/s 0:00:00 ({second})\n"), Some(44))]);
            assert_eq!((far.bytes(), far.copied), (2000, 2));
            // 只有一個檔案：它的百分比就是全部的。/ A single file: its percent is that of everything.
            let far = percents(kind, Some("big"), &[
                ("telepy>big\n     2000  20%    1.00kB/s    0:00:08", Some(20)),
                ("\r     5000  50%    1.00kB/s    0:00:05", Some(50)),
            ]);
            assert_eq!(far.left(Some(1000.0)).map(|l| l.as_secs()), Some(4));
        }
    }

    #[test]
    fn the_rate_is_the_recent_one_and_silence_is_said() {
        let (mut far, begun) = (Far::new(Kind::New, PLAIN, None), Instant::now());
        let at = |s: u64| begun + Duration::from_secs(s);
        for (s, bytes) in [(0, 0u64), (1, 100), (2, 200), (8, 260), (9, 270), (13, 310)] {
            far.heard(format!("\r  {bytes}   1%    1.00kB/s    0:00:01  ").as_bytes(), at(s));
        }
        assert_eq!(far.rate(at(13)), Some(10.0));
        assert_eq!(far.line_for("x", at(15)).unwrap().stalled, None);
        assert_eq!(far.line_for("x", at(17)).unwrap().stalled.as_deref(), Some("nothing new for 4 s"));
    }
}
