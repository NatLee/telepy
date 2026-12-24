//! 正在打的那一行：游標、這次打過的、畫成一列時看得到哪一段。不碰終端機。
//! 只畫一列：太長就左右捲，切掉的那一頭是「…」。折成好幾列的話，視窗一改大小就擦不乾淨（`cli-output.md`）。
//!
//! The line being typed: the cursor, what was typed before, which part of it is seen on one row. The terminal is not touched
//! here. It is always one row: too long, it scrolls sideways, with "…" at the end that is cut. Folded into several rows it
//! could not be wiped cleanly once the window changes size (`cli-output.md`).

use crate::xfer::screen::clip_left;
use crate::{clean, table};

/// 一個按鍵的意思。/ What a key means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
    Backspace,
    Delete,
    /// 往回刪到空白（Ctrl+W）。/ Back to the blank (Ctrl+W).
    EraseWord,
    /// 往回刪到 `/` 或空白（Alt+Backspace）。/ Back to the `/` or the blank (Alt+Backspace).
    ErasePart,
    EraseToStart,
    EraseToEnd,
    Up,
    Down,
    Tab,
    Enter,
    /// Ctrl+C。
    Interrupt,
    /// Ctrl+D。
    Ends,
    /// Ctrl+L。
    ClearScreen,
    /// Ctrl+Z。
    Suspend,
}

/// 按了之後要做的。/ What is to be done after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    /// 什麼都沒變。/ Nothing changed.
    Nothing,
    /// 重畫。/ Draw it again.
    Changed,
    /// 執行這一行。/ Run this line.
    Run(String),
    Complete,
    /// 這一行不要了；`true` = 它本來就是空的。/ This line is given up; `true` = it was empty already.
    Dropped(bool),
    Leave,
    ClearScreen,
    Suspend,
}

/// 最多記幾行。/ How many lines are remembered at most.
const REMEMBERED: usize = 500;

#[derive(Debug, Default)]
pub struct Line {
    text: Vec<char>,
    /// 游標前面有幾個字元。/ How many characters are before the cursor.
    at: usize,
    /// 這次打過的；只在記憶體裡，從不寫到磁碟。/ What was typed in this session; only in memory, never written to disk.
    before: Vec<String>,
    /// 翻到第幾筆；跟 `before` 一樣長 = 正在打的這一行。/ Which of them is shown; as long as `before` = the line being typed.
    shown: usize,
    /// 往上翻之前打到一半的。/ What was half typed before going up.
    draft: Vec<char>,
    /// 畫出來的從第幾個字元開始。/ The first character that is drawn.
    first: usize,
}

/// 畫在一列上的樣子，游標在 `before` 與 `after` 之間。/ How it looks on one row, the cursor between `before` and `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub before: String,
    pub after: String,
}

fn cells(text: &[char]) -> usize {
    text.iter().map(|c| table::width(c.encode_utf8(&mut [0; 4]))).sum()
}

/// 疊在前一個字上的。/ One that sits on the character before it.
fn attached(c: Option<&char>) -> bool {
    c.is_some_and(|c| cells(&[*c]) == 0)
}

impl Line {
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// 游標前面的。/ What is before the cursor.
    pub fn up_to_cursor(&self) -> String {
        self.text.iter().take(self.at).collect()
    }

    /// 新的一行。/ A new line.
    fn begin(&mut self) {
        self.text.clear();
        self.draft.clear();
        (self.at, self.first, self.shown) = (0, 0, self.before.len());
    }

    fn put(&mut self, text: Vec<char>) {
        self.text = text;
        (self.at, self.first) = (self.text.len(), 0);
    }

    fn remember(&mut self, line: &str) {
        if line.trim().is_empty() || self.before.last().is_some_and(|last| last == line) {
            return;
        }
        if self.before.len() >= REMEMBERED {
            self.before.remove(0);
        }
        self.before.push(line.to_string());
    }

    /// 從第 `from` 個字元到游標換成 `with`（Tab 補好的）；`true` = 真的變了。/ Everything from character `from` to the cursor becomes `with` (what Tab completed); `true` = it did change.
    pub fn replace(&mut self, from: usize, with: &str) -> bool {
        let from = from.min(self.at);
        let with: Vec<char> = with.chars().collect();
        if self.text.get(from..self.at) == Some(with.as_slice()) {
            return false;
        }
        let end = from.saturating_add(with.len());
        self.text.splice(from..self.at, with);
        self.at = end;
        true
    }

    /// 游標後面緊接著這個字元嗎。/ Whether this character comes right after the cursor.
    pub fn next_is(&self, c: char) -> bool {
        self.text.get(self.at) == Some(&c)
    }

    fn left_of(&self, at: usize) -> usize {
        let mut to = at.saturating_sub(1);
        while to > 0 && attached(self.text.get(to)) {
            to = to.saturating_sub(1);
        }
        to
    }

    fn right_of(&self, at: usize) -> usize {
        let mut to = at.saturating_add(1);
        while attached(self.text.get(to)) {
            to = to.saturating_add(1);
        }
        to.min(self.text.len())
    }

    /// 往回跳過 `stop` 的，再跳過不是的。/ Back over those that `stop` takes, then over those it does not.
    fn back_to(&self, stop: impl Fn(char) -> bool) -> usize {
        let is = |at: usize, wanted: bool| at > 0 && self.text.get(at.saturating_sub(1)).is_some_and(|c| stop(*c) == wanted);
        let mut to = self.at;
        while is(to, true) {
            to = to.saturating_sub(1);
        }
        while is(to, false) {
            to = to.saturating_sub(1);
        }
        to
    }

    fn erase(&mut self, from: usize, to: usize) -> Did {
        if from >= to {
            return Did::Nothing;
        }
        self.text.drain(from..to);
        self.at = from;
        Did::Changed
    }

    fn go(&mut self, to: usize) -> Did {
        if to == self.at {
            return Did::Nothing;
        }
        self.at = to;
        Did::Changed
    }

    fn turn(&mut self, to: usize) -> Did {
        if self.shown == self.before.len() {
            self.draft = self.text.clone();
        }
        self.shown = to;
        let text = self.before.get(to).map_or_else(|| self.draft.clone(), |line| line.chars().collect());
        self.put(text);
        Did::Changed
    }

    pub fn press(&mut self, key: Key) -> Did {
        let end = self.text.len();
        match key {
            // 控制字元與看不見的方向碼不會進到這一行裡。/ Control characters and invisible direction codes never get into the line.
            Key::Char(c) if c.is_control() || clean::dangerous(c) => Did::Nothing,
            Key::Char(c) => {
                self.text.insert(self.at.min(end), c);
                self.at = self.at.saturating_add(1);
                Did::Changed
            }
            Key::Left => self.go(self.left_of(self.at)),
            Key::Right => self.go(self.right_of(self.at)),
            Key::WordLeft => self.go(self.back_to(|c| !c.is_alphanumeric())),
            Key::WordRight => {
                let is = |at: usize, wanted: bool| self.text.get(at).is_some_and(|c| c.is_alphanumeric() == wanted);
                let mut to = self.at;
                while is(to, false) {
                    to = to.saturating_add(1);
                }
                while is(to, true) {
                    to = to.saturating_add(1);
                }
                self.go(to)
            }
            Key::Home => self.go(0),
            Key::End => self.go(end),
            Key::Backspace => self.erase(self.left_of(self.at), self.at),
            Key::Delete => {
                let to = self.right_of(self.at);
                self.erase(self.at, to)
            }
            Key::EraseWord => self.erase(self.back_to(|c| c == ' '), self.at),
            Key::ErasePart => self.erase(self.back_to(|c| c == ' ' || c == '/'), self.at),
            Key::EraseToStart => self.erase(0, self.at),
            Key::EraseToEnd => self.erase(self.at, end),
            Key::Up if self.shown > 0 => self.turn(self.shown.saturating_sub(1)),
            Key::Down if self.shown < self.before.len() => self.turn(self.shown.saturating_add(1)),
            Key::Up | Key::Down => Did::Nothing,
            Key::Tab => Did::Complete,
            Key::Enter => {
                let line = self.text();
                self.remember(&line);
                self.begin();
                Did::Run(line)
            }
            Key::Interrupt => {
                self.begin();
                Did::Dropped(end == 0)
            }
            Key::Ends if end == 0 => Did::Leave,
            Key::Ends => self.press(Key::Delete),
            Key::ClearScreen => Did::ClearScreen,
            Key::Suspend => Did::Suspend,
        }
    }

    /// 在 `room` 格裡看得到的那一段；游標一定在裡面。/ The part seen in `room` cells; the cursor is always in it.
    pub fn row(&mut self, room: usize) -> Row {
        let all = self.text.len();
        let part = |from: usize, to: usize| self.text.get(from..to).unwrap_or_default();
        let said = |from: usize, to: usize| part(from, to).iter().collect::<String>();
        if cells(&self.text) <= room {
            self.first = 0;
            return Row { before: said(0, self.at), after: said(self.at, all) };
        }
        if room < 4 {
            // 窄到只剩游標。/ So narrow that only the cursor is left.
            return Row { before: String::new(), after: String::new() };
        }
        // 兩頭的「…」各一格。/ One cell for each "…".
        let inner = room.saturating_sub(2);
        let mut first = self.first.min(all);
        if self.at <= first {
            // 往左捲出去了：露出前面一段，不要貼著邊。/ Scrolled out on the left: a stretch before it is shown, not the bare edge.
            first = self.at;
            while first > 0 && cells(part(first.saturating_sub(1), self.at)) <= inner / 3 {
                first = first.saturating_sub(1);
            }
        }
        while first < self.at && cells(part(first, self.at)) > inner {
            first = first.saturating_add(1);
        }
        while first < self.at && attached(self.text.get(first)) {
            first = first.saturating_add(1);
        }
        // 右邊有空位就把左邊的拉回來。/ With room to spare on the right, more of the left is shown.
        while first > 0 && cells(part(first.saturating_sub(1), all)) <= inner {
            first = first.saturating_sub(1);
        }
        let mut last = self.at;
        while last < all && cells(part(first, last.saturating_add(1))) <= inner {
            last = last.saturating_add(1);
        }
        let row = Row { before: format!("{}{}", if first > 0 { "…" } else { "" }, said(first, self.at)), after: format!("{}{}", said(self.at, last), if last < all { "…" } else { "" }) };
        self.first = first;
        row
    }
}

/// 提示寫的是什麼：裝置與在它上面的哪裡。/ What the prompt says: the device, and where on it we are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub device: String,
    pub folder: String,
}

impl Prompt {
    /// `(裝置, 資料夾)`，連同「:」與「> 」最多 `room` 格；路徑從左邊截，留住最裡面的資料夾。視窗很窄時只剩「> 」。
    /// `(device, folder)`, at most `room` cells together with ":" and "> "; the path is cut from the left, so the innermost folder stays. In a very narrow window only "> " is left.
    pub fn within(&self, room: usize) -> Option<(String, String)> {
        let (device, folder) = (clean::line(&self.device).into_owned(), clean::line(&self.folder).into_owned());
        let left = room.saturating_sub(3);
        let named = table::width(&device);
        if named.saturating_add(table::width(&folder)) <= left {
            return Some((device, folder));
        }
        // 先截路徑，還是太長再截裝置的名稱。/ The path is cut first, then the device's name.
        let short = clip_left(&folder, left.saturating_sub(named).max(left / 2));
        let device = crate::ui::clip(&device, left.saturating_sub(table::width(&short)));
        (left >= 8).then_some((device, short))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(line: &mut Line, text: &str) {
        text.chars().for_each(|c| drop(line.press(Key::Char(c))));
    }

    fn at(line: &Line) -> String {
        format!("{}|{}", line.up_to_cursor(), line.text().chars().skip(line.up_to_cursor().chars().count()).collect::<String>())
    }

    #[test]
    fn the_usual_keys_edit_the_line() {
        for (start, keys, want) in [
            ("get a.txt", &[Key::Left, Key::Left, Key::Char('x')][..], "get a.tx|xt"),
            ("get a.txt", &[Key::Home, Key::Delete, Key::Ends], "|t a.txt"),
            ("get a.txt", &[Key::Home, Key::Left, Key::Backspace], "|get a.txt"),
            ("get a.txt", &[Key::End, Key::Right, Key::Delete], "get a.txt|"),
            ("get site/a.txt b", &[Key::WordLeft, Key::WordLeft, Key::WordLeft], "get site/|a.txt b"),
            ("get site", &[Key::Home, Key::WordRight, Key::WordRight, Key::WordRight], "get site|"),
            ("get site/a.txt", &[Key::EraseWord], "get |"),
            ("get site/a.txt", &[Key::ErasePart], "get site/|"),
            ("get site  ", &[Key::EraseWord], "get |"),
            ("get site", &[Key::Left, Key::EraseToStart], "|e"),
            ("get site", &[Key::WordLeft, Key::EraseToEnd], "get |"),
            ("", &[Key::EraseWord, Key::EraseToEnd, Key::Left, Key::Right], "|"),
            // か + 濁點 一起走、一起刪。/ か and its mark move and go together.
            ("aか\u{3099}b", &[Key::Left, Key::Left], "a|か\u{3099}b"),
            ("aか\u{3099}b", &[Key::Left, Key::Backspace], "a|b"),
            ("aか\u{3099}b", &[Key::Home, Key::Right, Key::Delete], "a|b"),
        ] {
            let mut line = Line::default();
            typed(&mut line, start);
            keys.iter().for_each(|k| drop(line.press(*k)));
            assert_eq!(at(&line), want, "{start} {keys:?}");
        }
        let mut line = Line::default();
        typed(&mut line, "a\x1b[2J\u{202e}b");
        assert_eq!(line.text(), "a[2Jb", "no control character gets in");
        assert_eq!((line.press(Key::Interrupt), line.press(Key::Interrupt), line.press(Key::Ends)), (Did::Dropped(false), Did::Dropped(true), Did::Leave));
        assert_eq!((line.press(Key::Left), line.press(Key::Tab)), (Did::Nothing, Did::Complete));
    }

    #[test]
    fn earlier_lines_come_back_and_the_half_typed_one_waits() {
        let mut line = Line::default();
        for run in ["ls", "ls", "  ", "cd site"] {
            typed(&mut line, run);
            assert_eq!(line.press(Key::Enter), Did::Run(run.into()));
            assert_eq!(line.text(), "");
        }
        typed(&mut line, "get a");
        let mut seen = Vec::new();
        for key in [Key::Up, Key::Up, Key::Up, Key::Down, Key::Down, Key::Down] {
            line.press(key);
            seen.push(line.text());
        }
        assert_eq!(seen, ["cd site", "ls", "ls", "cd site", "get a", "get a"], "no blank lines, the same one twice counts once");
        // 翻出來改過再執行：記下的是改過的，原本那一筆不變。/ Brought back, changed and run: what was run is remembered, the old one stays as it was.
        line.press(Key::Up);
        typed(&mut line, "2");
        assert_eq!(line.press(Key::Enter), Did::Run("cd site2".into()));
        assert_eq!((line.press(Key::Up), line.text(), line.press(Key::Up), line.text()), (Did::Changed, "cd site2".into(), Did::Changed, "cd site".into()));
        for i in 0..REMEMBERED + 10 {
            typed(&mut line, &i.to_string());
            line.press(Key::Enter);
        }
        assert_eq!(line.before.len(), REMEMBERED);
    }

    #[test]
    fn tab_replaces_what_is_before_the_cursor() {
        let mut line = Line::default();
        typed(&mut line, "get si b");
        line.press(Key::Left);
        line.press(Key::Left);
        assert!(line.replace(4, "site/"));
        assert_eq!((at(&line).as_str(), line.replace(4, "site/"), line.next_is(' ')), ("get site/| b", false, true));
    }

    /// 任何寬度、游標在哪裡：一列放得下，游標看得到，內容是對的。/ At any width, wherever the cursor is: it fits one row, the cursor is seen, and what it shows is right.
    #[test]
    fn a_long_line_scrolls_and_keeps_the_cursor_in_sight() {
        let text = "get -r 資料/照片/a-long-name-of-a-folder/か\u{3099}き\u{3099} backup-2026-12-24.tar.gz";
        let length = text.chars().count();
        for room in 4..90 {
            let mut line = Line::default();
            typed(&mut line, text);
            for key in std::iter::repeat_n(Key::Left, length).chain(std::iter::repeat_n(Key::Right, length)) {
                let row = line.row(room);
                assert!(table::width(&row.before) + table::width(&row.after) <= room, "{room}: {row:?}");
                let (before, after) = (line.up_to_cursor(), line.text().chars().skip(line.at).collect::<String>());
                assert!(before.ends_with(row.before.trim_start_matches('…')) && after.starts_with(row.after.trim_end_matches('…')), "{room}: {row:?}");
                assert!(row.before.starts_with('…') || row.before == before, "{room}: {row:?}");
                assert!(row.after.ends_with('…') || row.after == after, "{room}: {row:?}");
                assert!(!attached(row.after.chars().next().as_ref()), "{room}: {row:?}");
                line.press(key);
            }
        }
        let mut line = Line::default();
        typed(&mut line, "0123456789");
        assert_eq!(line.row(8), Row { before: "…456789".into(), after: String::new() });
        (0..4).for_each(|_| drop(line.press(Key::Left)));
        assert_eq!(line.row(8), Row { before: "…45".into(), after: "6789".into() }, "it does not scroll while the cursor is in sight");
        line.press(Key::Home);
        assert_eq!(line.row(8), Row { before: String::new(), after: "012345…".into() });
        assert_eq!(line.row(3), Row { before: String::new(), after: String::new() });
    }

    #[test]
    fn the_prompt_keeps_the_innermost_folder() {
        let prompt = Prompt { device: "office-pi".into(), folder: "~/projects/website/assets".into() };
        for (room, want) in [(60, Some(("office-pi", "~/projects/website/assets"))), (30, Some(("office-pi", "…ts/website/assets"))), (20, Some(("office-pi", "…/assets"))), (16, Some(("office…", "…ssets"))), (10, None)] {
            assert_eq!(prompt.within(room), want.map(|(d, f)| (d.to_string(), f.to_string())), "{room}");
        }
        for room in 0..80 {
            if let Some((device, folder)) = prompt.within(room) {
                assert!(table::width(&device) + table::width(&folder) + 3 <= room, "{room}: {device} {folder}");
            }
        }
        let odd = Prompt { device: "box".into(), folder: "~/a\x1b[2J\nb".into() };
        assert_eq!(odd.within(60), Some(("box".into(), "~/a[2J b".into())));
    }
}
