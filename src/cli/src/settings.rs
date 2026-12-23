//! 從選單選完、真的開始之前的那一頁：這個指令會怎麼做、每一樣還能改成什麼（預設是哪一個）、整條指令長什麼樣。
//! 純函式的部分：有哪些設定由 `cmd/ready.rs` 說，要不要出現也是那裡決定（直接打完整的指令不會看到它）。
//!
//! The page between a pick from a menu and the start: how the command is about to work, what each part could be instead
//! (and which is the default), and what the whole command looks like. The pure part: `cmd/ready.rs` says which settings
//! there are and when the page shows at all (a command that was typed in full never sees it).

use anstyle::Style;
use anyhow::Result;

use crate::pick::{self, fit, Frame, Key, Look, Screen};
use crate::{color, table, ui};

/// 一個設定可以是的樣子。/ One thing a setting can be.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    pub text: String,
    /// 選了它會怎樣，一兩句。/ What it means, in a sentence or two.
    pub note: String,
    /// 在指令上怎麼寫（`--all`）；預設的那個不必寫，是空的。/ How the command says it (`--all`); empty for the default, which needs no words.
    pub words: Vec<String>,
}

impl Choice {
    /// 它在指令上的樣子；文字裡已經寫了的（單獨一個網段）不再寫一次。/ How the command says it; nothing when its text says it already (one network).
    fn said(&self) -> String {
        let words = self.words.join(" ");
        if self.text.contains(&words) { String::new() } else { words }
    }
}

/// 一個設定：第一個選擇是預設。只有一個選擇的只是說出來（別的值要打字，寫法在 `typed`）。
/// One setting; its first choice is the default. With a single choice it is only told (another value has to be typed, the
/// way `typed` says).
#[derive(Debug, Clone)]
pub struct Setting {
    pub name: &'static str,
    pub choices: Vec<Choice>,
    /// 清單以外的值在指令上怎麼寫：`--local <port>`。/ How the command says a value that is not listed: `--local <port>`.
    pub typed: &'static str,
    at: usize,
}

impl Setting {
    pub fn new(name: &'static str, choices: Vec<Choice>) -> Self {
        Self { name, choices, typed: "", at: 0 }
    }

    pub fn typed(self, how: &'static str) -> Self {
        Self { typed: how, ..self }
    }

    fn now(&self) -> Option<&Choice> {
        self.choices.get(self.at)
    }

    /// 換成下一個或上一個；繞回來。/ On to the next or previous one, round and round.
    fn turn(&mut self, forward: bool) {
        let last = self.choices.len().saturating_sub(1);
        self.at = match (forward, self.at) {
            (true, at) if at >= last => 0,
            (true, at) => at.saturating_add(1),
            (false, 0) => last,
            (false, at) => at.saturating_sub(1),
        };
    }
}

/// 整條指令的寫法，給它加上去的字；寫不出來（裝置的名稱寫不成一個參數）就是 None。
/// How the whole command is written, given the words to add; None when it can't be (a device's name that makes no argument).
type Written<'a> = Box<dyn Fn(&[String]) -> Option<String> + 'a>;

pub struct Page<'a> {
    /// `telepy vpn › nas`。
    title: String,
    /// `--help` 還有更多選項：哪個指令的。/ There are more options in `--help`: of which command.
    command: String,
    settings: Vec<Setting>,
    here: usize,
    written: Written<'a>,
}

/// 說明要寫多少。/ How much is explained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dense {
    /// 每個設定都有說明，中間空一行。/ Every setting, with a blank line between.
    Airy,
    /// 每個設定都有說明。/ Every setting.
    All,
    /// 只有反白的那個。/ Only the highlighted one.
    OnlyHere,
}

/// 怎麼離開這一頁。/ How the page was left.
#[derive(Debug, PartialEq, Eq)]
pub enum Left {
    /// 開始，照這些加上去的字。/ Start, with these words added.
    Start(Vec<String>),
    /// Esc：回到前面那張選單。/ Esc: back to the menu before it.
    Back,
    Cancelled,
}

const POINTER: &str = pick::POINTER;
/// 能換的值夾在這兩個中間。/ A value that can be changed sits between these.
const ARROWS: (&str, &str) = if cfg!(windows) { ("< ", " >") } else { ("‹ ", " ›") };

impl<'a> Page<'a> {
    pub fn new(title: String, command: String, settings: Vec<Setting>, written: impl Fn(&[String]) -> Option<String> + 'a) -> Self {
        Self { title, command, settings, here: 0, written: Box::new(written) }
    }

    /// 現在選的在指令上要加的字；都是預設就是空的。/ The words the current choices add to the command; none when all are the defaults.
    fn words(&self) -> Vec<String> {
        self.settings.iter().filter_map(Setting::now).flat_map(|c| c.words.iter().cloned()).collect()
    }

    /// 一個設定選了 `at` 時底下的字：它的意思，再來是還能選什麼、各自怎麼寫（不必按 → 才知道有 `--all`）。
    /// The lines under a setting whose choice is `at`: what it means, then what else there is and how the command says each
    /// (`--all` is in sight without pressing →).
    fn details(s: &Setting, at: usize, width: usize, on: &impl Fn(Style, &str) -> String) -> Vec<String> {
        let mut out: Vec<String> = s.choices.get(at).map(|c| ui::wrap(&c.note, width)).unwrap_or_default().iter().filter(|l| !l.is_empty()).map(|l| on(color::DIM, l)).collect();
        // 每一項：文字、寫法、寫法用什麼顏色。/ Each item: its text, how it is said, and that in which colour.
        let others = s.choices.iter().enumerate().filter(|(i, _)| *i != at).map(|(i, c)| if i == 0 { (c.text.as_str(), ts!("(default)").to_string(), color::DIM) } else { (c.text.as_str(), c.said(), color::CODE) });
        let items: Vec<(&str, String, Style)> = others.chain((!s.typed.is_empty()).then(|| (ts!("another"), s.typed.to_string(), color::CODE))).collect();
        let lead = format!("{} ", ts!("or"));
        let indent = table::width(&lead);
        // 一項一項放，放不下就換行；一項不拆開。/ Item by item, on to the next line when one doesn't fit; an item is never split.
        let (mut line, mut used) = (on(color::DIM, &lead), indent);
        for (i, (text, how, style)) in items.iter().enumerate() {
            let w = table::width(text).saturating_add(if how.is_empty() { 0 } else { table::width(how).saturating_add(1) });
            let shown = if how.is_empty() { on(color::DIM, text) } else { format!("{} {}", on(color::DIM, text), on(*style, how)) };
            if i > 0 && used.saturating_add(3).saturating_add(w) > width {
                out.push(std::mem::replace(&mut line, " ".repeat(indent)));
                used = indent;
            } else if i > 0 {
                line.push_str(&on(color::DIM, " · "));
                used = used.saturating_add(3);
            }
            line.push_str(&shown);
            used = used.saturating_add(w);
        }
        if !items.is_empty() {
            out.push(line);
        }
        out.into_iter().map(|l| fit(l, width)).collect()
    }

    /// 中間那一段：每個設定一列（名字、值、是不是預設），底下是它的意思與別的選擇。第二個 = 反白的那個設定從第幾行到第幾行。
    /// The middle part: a row per setting (its name, its value, whether that is the default), then what it means and what
    /// else there is. The second = from which line to which the highlighted setting is.
    fn body(&self, room: usize, how: Dense, look: Look) -> (Vec<String>, (usize, usize)) {
        let on = |style: Style, text: &str| color::paint(look.paint != crate::mascot::Paint::Mono, style, text);
        let lead = table::width(POINTER);
        let name_w = self.settings.iter().map(|s| table::width(s.name)).max().unwrap_or(0).min(room / 2);
        let under = lead.saturating_add(name_w).saturating_add(4);
        let (mut out, mut span) = (Vec::new(), (0, 0));
        for (i, s) in self.settings.iter().enumerate() {
            let Some(c) = s.now() else { continue };
            let here = i == self.here;
            let from = out.len();
            let (left, right) = if s.choices.len() > 1 { ARROWS } else { ("  ", "") };
            // 預設的說一聲；改過的寫出它在指令上的樣子。/ A default says so; a changed one shows how the command says it.
            let tail = if s.at == 0 { ts!("default").to_string() } else { c.said() };
            let row = format!("{}{}  {left}{}{right}", if here { POINTER } else { "  " }, table::pad(&ui::clip(s.name, name_w), name_w), c.text);
            let gap = room.saturating_sub(table::width(&row)).saturating_sub(table::width(&tail));
            let whole = if gap >= 2 { format!("{row}{}{tail}", " ".repeat(gap)) } else { row.clone() };
            out.push(if here {
                on(pick::band(look.paint, look.basic), &table::pad(&ui::clip(&whole, room), room))
            } else if gap >= 2 {
                format!("{row}{}{}", " ".repeat(gap), on(if s.at == 0 { color::DIM } else { color::CODE }, &tail))
            } else {
                fit(row, room)
            });
            let indent = if room.saturating_sub(under) >= 40 { under } else { lead };
            let width = room.saturating_sub(indent).max(12);
            if how != Dense::OnlyHere || here {
                let lines = Self::details(s, s.at, width, &on);
                let n = lines.len();
                out.extend(lines.into_iter().map(|l| fit(format!("{}{l}", " ".repeat(indent)), room)));
                // 有空間時每個設定都留它最高的那個選擇的行數：換值的時候底下的不會跳。
                // With room to spare every setting keeps the lines its tallest choice needs: nothing below jumps when a value changes.
                if how == Dense::Airy {
                    let most = (0..s.choices.len()).map(|at| Self::details(s, at, width, &on).len()).max().unwrap_or(0);
                    out.extend(std::iter::repeat_n(String::new(), most.saturating_sub(n)));
                }
            }
            if here {
                span = (from, out.len());
            }
            if how == Dense::Airy && i.saturating_add(1) < self.settings.len() {
                out.push(String::new());
            }
        }
        (out, span)
    }

    fn keys(&self, room: usize, look: Look) -> String {
        let on = |style: Style, text: &str| color::paint(look.paint != crate::mascot::Paint::Mono, style, text);
        // (排第幾、鍵、做什麼)，照放不下時留下來的先後。/ (place in the line, key, what it does), in the order they are kept when there is no room.
        let several = self.settings.len() > 1;
        let can = self.settings.get(self.here).is_some_and(|s| s.choices.len() > 1);
        let wanted = [Some((2usize, "Enter", ts!("start"))), Some((3, "Esc", ts!("back"))), can.then_some((1, "←→", ts!("change"))), several.then_some((0, "↑↓", ts!("move")))];
        let wanted: Vec<(usize, &str, &str)> = wanted.into_iter().flatten().collect();
        let width = |keys: &[(usize, &str, &str)], gap: usize| keys.iter().map(|(_, k, w)| table::width(k).saturating_add(1).saturating_add(table::width(w))).sum::<usize>().saturating_add(gap.saturating_mul(keys.len().saturating_sub(1)));
        let (n, gap) = (1..=wanted.len()).rev().flat_map(|n| [4usize, 2].map(|gap| (n, gap))).find(|(n, gap)| width(wanted.get(..*n).unwrap_or_default(), *gap) <= room).unwrap_or((1, 2));
        let mut keys: Vec<(usize, &str, &str)> = wanted.into_iter().take(n).collect();
        keys.sort_by_key(|(at, ..)| *at);
        fit(keys.iter().map(|(_, k, w)| format!("{} {}", on(color::BOLD, k), on(color::DIM, w))).collect::<Vec<_>>().join(&" ".repeat(gap)), room)
    }

    fn command(&self, words: &[String], room: usize, on: &impl Fn(Style, &str) -> String) -> Vec<String> {
        // 寫不成一行指令的（名稱讀回來會是別條）就不寫；開始之後會說為什麼。
        // One that can't be written (its name would read as another tunnel) is left out; why is said after the start.
        let Some(line) = (self.written)(words) else { return Vec::new() };
        let said = ts!("Will run:");
        // 全形的冒號自己就帶著空白。/ A full-width colon brings its own space.
        let gap = if said.ends_with(':') { " " } else { "" };
        if table::width(said).saturating_add(gap.len()).saturating_add(table::width(&line)) <= room {
            return vec![format!("{}{gap}{}", on(color::DIM, said), on(color::CODE, &line))];
        }
        // 太長就另起一行，不切掉：要看得到加了什麼。/ A long one goes on in lines of its own, never cut: what was added has to be seen.
        std::iter::once(fit(on(color::DIM, said), room)).chain(ui::wrap(&line, room.saturating_sub(2).max(12)).iter().map(|l| fit(format!("  {}", on(color::CODE, l)), room))).collect()
    }

    /// 這一頁在這個大小的視窗裡。放不下時依序：拿掉空行、只有反白的那個設定有說明、拿掉「更多選項」與標題；反白的那個
    /// 設定與按鍵留到最後。
    /// The page in a window of this size. Short of room, in this order: the blank lines go, only the highlighted setting is
    /// explained, "more options" and the title go; the highlighted setting and the keys stay to the last.
    fn frame(&self, cols: usize, lines: usize, look: Look) -> Frame {
        let on = |style: Style, text: &str| color::paint(look.paint != crate::mascot::Paint::Mono, style, text);
        let margin = if cols >= 40 { 2 } else { 0 };
        let room = cols.saturating_sub(1).saturating_sub(margin).saturating_sub(margin).max(1);
        let command = self.command(&self.words(), room, &on);
        // 標題、更多選項、按鍵各一行，加上指令。/ One line each for the title, "more options" and the keys, plus the command.
        let around = command.len().saturating_add(3);
        let fits = |how: Dense, blank: usize| self.body(room, how, look).0.len().saturating_add(around).saturating_add(blank) <= lines;
        let how = if fits(Dense::Airy, 3) { Dense::Airy } else if fits(Dense::All, 0) { Dense::All } else { Dense::OnlyHere };
        let airy = how == Dense::Airy;
        let (body, (from, to)) = self.body(room, how, look);
        let with_more = lines >= body.len().saturating_add(around);
        let titled = lines >= 5;
        let command = if lines >= 4 { command } else { Vec::new() };
        // 按鍵上面那幾行：指令、更多選項。/ The lines above the keys: the command and where more options are.
        let foot: Vec<String> = command.into_iter().chain(with_more.then(|| fit(on(color::DIM, &tr!("More options: {} --help", self.command)), room))).collect();
        let height = lines.saturating_sub(foot.len()).saturating_sub(usize::from(titled)).saturating_sub(usize::from(lines >= 2)).saturating_sub(if airy { 3 } else { 0 }).max(1);
        // 反白的設定要整個在畫面上；放不下它就從它的第一行開始。/ The highlighted setting is in sight as a whole, or from its first line when it is too tall.
        let top = if to <= height { 0 } else { to.saturating_sub(height).min(from) };
        let pad = " ".repeat(margin);
        let line = |l: String| if l.is_empty() { l } else { format!("{pad}{l}") };
        let mut out: Vec<String> = Vec::new();
        if titled {
            out.push(line(on(color::BOLD, &ui::clip(&self.title, room))));
        }
        let blank = |out: &mut Vec<String>| out.extend(airy.then(String::new));
        blank(&mut out);
        out.extend(body.into_iter().skip(top).take(height).map(line));
        blank(&mut out);
        let last = lines.saturating_sub(1);
        // 擠的時候指令貼在按鍵上面，不跟著說明的行數跳。/ In a tight window the command sits on the keys, whatever the lines above it do.
        while !airy && lines >= 2 && out.len().saturating_add(foot.len()) < last {
            out.push(String::new());
        }
        out.extend(foot.into_iter().map(line));
        if lines >= 2 {
            while out.len() < last {
                out.push(String::new());
            }
            out.truncate(last);
            out.push(line(self.keys(room, look)));
        }
        out.truncate(lines.max(1));
        let cursor = (out.len().saturating_sub(1), 0);
        Frame { lines: out, cursor, hidden: true }
    }
}

impl Screen for Page<'_> {
    type Out = Left;

    fn draw(&mut self, cols: usize, lines: usize, look: Look) -> Frame {
        self.frame(cols, lines, look)
    }

    fn key(&mut self, key: Key) -> Option<Left> {
        let last = self.settings.len().saturating_sub(1);
        match key {
            Key::Enter => return Some(Left::Start(self.words())),
            Key::Back | Key::Backspace => return Some(Left::Back),
            Key::Cancel => return Some(Left::Cancelled),
            Key::Up => self.here = self.here.saturating_sub(1),
            Key::Down => self.here = self.here.saturating_add(1).min(last),
            // Tab 走到下一個，到底了回到第一個。/ Tab goes to the next, and from the last to the first.
            Key::Complete => self.here = if self.here >= last { 0 } else { self.here.saturating_add(1) },
            Key::Home => self.here = 0,
            Key::End => self.here = last,
            // ← → 在選單裡是翻頁的鍵；空白鍵也是「換一個」。/ ← → are the menus' page keys; Space changes the value too.
            Key::PageDown | Key::Char(' ') => self.settings.get_mut(self.here).into_iter().for_each(|s| s.turn(true)),
            Key::PageUp => self.settings.get_mut(self.here).into_iter().for_each(|s| s.turn(false)),
            Key::Char(_) | Key::Clear | Key::All => {}
        }
        None
    }
}

/// 顯示這一頁：`Some` = 開始，加上這些字；None = Esc，回到前面那張選單。Ctrl+C = [`pick::Cancelled`]。先問 [`pick::may_ask`]。
/// Show the page: `Some` = start, with these words added; None = Esc, back to the menu before it. Ctrl+C =
/// [`pick::Cancelled`]. Ask [`pick::may_ask`] first.
pub fn ask(mut page: Page<'_>) -> Result<Option<Vec<String>>> {
    match pick::run(&mut page)? {
        Left::Start(words) => Ok(Some(words)),
        Left::Back => Ok(None),
        Left::Cancelled => Err(pick::Cancelled.into()),
    }
}

#[cfg(test)]
mod tests;
