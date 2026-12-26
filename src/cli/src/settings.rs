//! 從選單選完、真的開始之前的那一頁：這個指令會怎麼做、每一樣還能改成什麼（預設是哪一個）、整條指令長什麼樣。
//! 純函式的部分：有哪些設定由 `cmd/ready.rs` 說，要不要出現也是那裡決定（直接打完整的指令不會看到它）。
//!
//! The page between a pick from a menu and the start: how the command is about to work, what each part could be instead
//! (and which is the default), and what the whole command looks like. The pure part: `cmd/ready.rs` says which settings
//! there are and when the page shows at all (a command that was typed in full never sees it).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use anstyle::Style;
use anyhow::Result;

use crate::lang::noun::Noun;
use crate::pick::{self, fit, Cell, Frame, Key, List, Look, Row, Screen, Step, Words};
use crate::{clean, color, table, ui};

/// 一個設定可以是的樣子。/ One thing a setting can be.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    pub text: String,
    /// 選了它會怎樣，一兩句。/ What it means, in a sentence or two.
    pub note: String,
    /// 在指令上怎麼寫（`--all`）；預設的那個不必寫，是空的。/ How the command says it (`--all`); empty for the default, which needs no words.
    pub words: Vec<String>,
    /// 選了這個，叫這些名字的設定就定了：讀這裡說的，不能改（能管理通道的人本來就能用每一個帳號）。
    /// While this is chosen, the settings of these names are settled: each reads this and can't be changed (whoever
    /// manages a tunnel can use every account anyway).
    pub settles: Vec<(&'static str, Choice)>,
}

/// 可以勾的一樣東西。/ One thing that can be ticked.
#[derive(Debug, Clone, Default)]
pub struct Tick {
    pub name: String,
    /// 名字後面的一句（到什麼時候為止）；沒有就空著。/ A word after the name (until when it is there); empty when there is none.
    pub note: String,
    pub on: bool,
}

impl Choice {
    /// 它在指令上的樣子；文字裡已經寫了的（單獨一個網段）不再寫一次。/ How the command says it; nothing when its text says it already (one network).
    fn said(&self) -> String {
        let words = self.words.join(" ");
        if self.text.contains(&words) { String::new() } else { words }
    }
}

/// 一個設定：從第一個選擇開始（預設），或從 [`Setting::from`] 說的那個；開始的那個不必寫在指令上。只有一個選擇的只是說
/// 出來（別的值要打字，寫法在 `typed`）。要勾的那一種見 [`Setting::ticks`]。
/// One setting. It starts from its first choice (the default), or from the one [`Setting::from`] says; the command needs no
/// words for that one. With a single choice it is only told (another value has to be typed, the way `typed` says). For
/// one that is ticked see [`Setting::ticks`].
#[derive(Debug, Clone)]
pub struct Setting {
    pub name: &'static str,
    pub choices: Vec<Choice>,
    /// 清單以外的值在指令上怎麼寫：`--local <port>`。/ How the command says a value that is not listed: `--local <port>`.
    pub typed: &'static str,
    at: usize,
    start: usize,
    ticks: Option<Ticks>,
}

/// 要勾的那一種設定。/ A setting that is ticked.
#[derive(Debug, Clone)]
struct Ticks {
    noun: Noun,
    items: Vec<Tick>,
    /// 一個在指令上怎麼寫：`--account`。/ How the command says one of them: `--account`.
    flag: &'static str,
    none: Choice,
    /// 一開始勾著哪些，照原樣就不必寫；None = 怎麼勾都要寫。/ What was ticked at the start and needs no words as it is; None = said however it is ticked.
    start: Option<Vec<bool>>,
}

impl Ticks {
    fn now(&self) -> Choice {
        let on: Vec<&Tick> = self.items.iter().filter(|t| t.on).collect();
        if on.is_empty() {
            return self.none.clone();
        }
        let said = |t: &Tick| {
            let name = clean::line(&t.name);
            if t.note.is_empty() { name.into_owned() } else { tr!("{name} ({})", t.note) }
        };
        let text = on.iter().map(|t| said(t)).collect::<Vec<_>>().join(ts!(", "));
        let words = on.iter().flat_map(|t| [self.flag.to_string(), t.name.clone()]).collect();
        Choice { text, note: self.none.note.clone(), words, ..Choice::default() }
    }

    fn unchanged(&self) -> bool {
        self.start.as_ref().is_some_and(|was| self.items.iter().map(|t| t.on).eq(was.iter().copied()))
    }

    /// 打開來勾的清單。/ The list it opens to be ticked.
    fn list(&self, title: String) -> List {
        let noted = self.items.iter().any(|t| !t.note.is_empty());
        let cells = |t: &Tick| noted.then(|| Cell { text: t.note.clone(), style: color::DIM, right: false }).into_iter().collect();
        let rows = self.items.iter().map(|t| Row { name: t.name.clone(), cells: cells(t), words: Vec::new(), enabled: true }).collect();
        let on: Vec<usize> = self.items.iter().enumerate().filter(|(_, t)| t.on).map(|(i, _)| i).collect();
        List::new(Words { title, hint: ts!("type a name"), enter: ts!("done"), noun: self.noun, none_enabled: "" }, rows).ticked(&on).or_none().esc(ts!("back"))
    }
}

impl Setting {
    pub fn new(name: &'static str, choices: Vec<Choice>) -> Self {
        Self { name, choices, typed: "", at: 0, start: 0, ticks: None }
    }

    /// 要勾的：這些裡面的幾個，或一個都不要（`none`；它的 `note` 是這個設定的說明，勾了什麼都寫著）。空白鍵打開清單。
    /// 指令上寫整份：每個一次 `flag`，都沒勾就是 `none` 的字；[`Setting::kept`] 之前怎麼勾都要寫。
    /// Several of these, or none (`none`, whose `note` explains the setting whatever is ticked). Space opens the list. The
    /// command says the whole list, `flag` once for each, or `none`'s words; always, unless [`Setting::kept`].
    pub fn ticks(name: &'static str, noun: Noun, items: Vec<Tick>, flag: &'static str, none: Choice) -> Self {
        Self { ticks: Some(Ticks { noun, items, flag, none, start: None }), ..Self::new(name, Vec::new()) }
    }

    pub fn typed(self, how: &'static str) -> Self {
        Self { typed: how, ..self }
    }

    /// 從這個選擇開始：現在就是這樣，不必寫。/ Start from this choice: it is how things are now and needs no words.
    pub fn from(self, at: usize) -> Self {
        Self { at, start: at, ..self }
    }

    /// 勾著的就是現在的樣子：沒改就不必寫。/ What is ticked is how things are now: unchanged, it needs no words.
    pub fn kept(self) -> Self {
        let ticks = self.ticks.map(|t| Ticks { start: Some(t.items.iter().map(|i| i.on).collect()), ..t });
        Self { ticks, ..self }
    }

    fn unchanged(&self) -> bool {
        self.ticks.as_ref().map_or(self.at == self.start, Ticks::unchanged)
    }

    /// 現在是什麼；跟開始的時候一樣就不必寫字。/ What it is now; what it started from needs no words.
    fn now(&self) -> Option<Choice> {
        let c = match &self.ticks {
            Some(t) => t.now(),
            None => self.choices.get(self.at)?.clone(),
        };
        Some(if self.unchanged() { Choice { words: Vec::new(), ..c } } else { c })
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
/// 這樣選會怎樣，一句一項；只給它加上去的字，說的才不會跟要執行的不一樣。
/// What the choices come to, one sentence each. It is given nothing but the words that are added, so what is said cannot
/// differ from what will run.
type Says<'a> = Box<dyn Fn(&[String]) -> Vec<String> + 'a>;

pub struct Page<'a> {
    /// `telepy vpn › nas`。
    title: String,
    /// `--help` 還有更多選項：哪個指令的。/ There are more options in `--help`: of which command.
    command: String,
    settings: Vec<Setting>,
    here: usize,
    written: Written<'a>,
    says: Option<Says<'a>>,
    /// Enter、Esc 會做什麼。/ What Enter does, and Esc.
    enter: &'static str,
    esc: &'static str,
    /// 沒動過的值叫什麼：單獨寫、寫在括號裡。/ What a value nobody changed is called: alone, and in brackets.
    start: (&'static str, &'static str),
    /// 視窗這麼寬時，結果最多用過幾行：變短了也照留，不然上面會跳。/ The most lines the result took at this width: kept free when it gets shorter, or what is above would jump.
    tallest: (usize, usize),
    /// 打開著的清單（反白的設定要勾的）。/ The open list (what the highlighted setting ticks).
    open: Option<List>,
    /// 最後一次畫的時候，結果有沒有放不下、被截掉的。/ Whether, as drawn last, part of the result had no room.
    cut: Option<&'a AtomicBool>,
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
        // 標題裡有別人取的名字。/ Others chose the names in the title.
        let title = clean::line(&title).into_owned();
        Self { title, command, settings, here: 0, written: Box::new(written), says: None, enter: ts!("start"), esc: ts!("back"), start: (ts!("default"), ts!("(default)")), tallest: (0, 0), open: None, cut: None }
    }

    /// Enter 做的事不是「開始」：分享、儲存…。/ Enter does something other than "start": share, save…
    pub fn enter(self, word: &'static str) -> Self {
        Self { enter: word, ..self }
    }

    /// 前面沒有選單可以回去時，Esc 就是不做了。/ With no menu before it to go back to, Esc leaves it at that.
    pub fn esc(self, word: &'static str) -> Self {
        Self { esc: word, ..self }
    }

    /// 這一頁從現在的樣子開始（改已經有的東西）：沒動過的值標「現在」，不是「預設」。
    /// The page starts from how things are (something that exists is changed): an untouched value is "now", not "default".
    pub fn in_force(self) -> Self {
        Self { start: (ts!("now"), ts!("(now)")), ..self }
    }

    /// 寫出這樣選的結果（[`Says`]）。/ Say what the choices come to ([`Says`]).
    pub fn result(self, says: impl Fn(&[String]) -> Vec<String> + 'a) -> Self {
        Self { says: Some(Box::new(says)), ..self }
    }

    /// 結果放不下、有沒畫出來的，就記在這裡：沒看到的不能算答應過。/ Whether part of the result was left out for want of room is noted here: nobody agreed to what they couldn't see.
    pub fn cut(self, cut: &'a AtomicBool) -> Self {
        Self { cut: Some(cut), ..self }
    }

    /// 第 `i` 個設定現在讀作什麼；第二個 = 由別的設定決定，不能改。/ What setting `i` reads now; the second = another setting decides it and it can't be changed.
    fn value(&self, i: usize) -> Option<(Choice, bool)> {
        let s = self.settings.get(i)?;
        let settled = self.settings.iter().filter_map(|o| o.choices.get(o.at)).flat_map(|c| &c.settles).find(|(name, _)| *name == s.name);
        settled.map(|(_, c)| (c.clone(), true)).or_else(|| Some((s.now()?, false)))
    }

    /// 現在選的在指令上要加的字；沒動過就是空的。/ The words the current choices add to the command; none where nothing was changed.
    fn words(&self) -> Vec<String> {
        (0..self.settings.len()).filter_map(|i| self.value(i)).flat_map(|(c, _)| c.words).collect()
    }

    /// 反白的那個設定能怎麼改：換一個值，或打開清單來勾。/ What can be done with the highlighted setting: another value, or a list to tick.
    fn can(&self) -> (bool, bool) {
        let Some(s) = self.settings.get(self.here) else { return (false, false) };
        let settled = self.value(self.here).is_some_and(|(_, settled)| settled);
        (!settled && s.choices.len() > 1, !settled && s.ticks.is_some())
    }

    /// 一個設定底下的字：它現在的意思；選的是 `at` 那個的話，再來是還能選什麼、各自怎麼寫（不必按 → 才知道有 `--all`）。
    /// The lines under a setting: what it is now means and, when that is its choice `at`, what else there is and how the
    /// command says each (`--all` is in sight without pressing →).
    fn details(&self, s: &Setting, c: &Choice, at: Option<usize>, width: usize, on: &impl Fn(Style, &str) -> String) -> Vec<String> {
        let mut out: Vec<String> = ui::wrap(&c.note, width).iter().filter(|l| !l.is_empty()).map(|l| on(color::DIM, l)).collect();
        let Some(at) = at else { return out.into_iter().map(|l| fit(l, width)).collect() };
        // 每一項：文字、寫法、寫法用什麼顏色。/ Each item: its text, how it is said, and that in which colour.
        let others = s.choices.iter().enumerate().filter(|(i, _)| *i != at).map(|(i, c)| if i == s.start { (c.text.as_str(), self.start.1.to_string(), color::DIM) } else { (c.text.as_str(), c.said(), color::CODE) });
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
            let Some((c, settled)) = self.value(i) else { continue };
            let here = i == self.here;
            let from = out.len();
            let (left, right) = if s.choices.len() > 1 && !settled { ARROWS } else { ("  ", "") };
            // 沒動過的說一聲；改過的寫出它在指令上的樣子；別的設定決定的什麼都不寫。
            // One nobody touched says so; a changed one shows how the command says it; one that is settled says nothing.
            let quiet = !settled && s.unchanged();
            let tail = if settled { String::new() } else if quiet { self.start.0.to_string() } else { c.said() };
            let row = format!("{}{}  {left}{}{right}", if here { POINTER } else { "  " }, table::pad(&ui::clip(s.name, name_w), name_w), c.text);
            let gap = room.saturating_sub(table::width(&row)).saturating_sub(table::width(&tail));
            let whole = if gap >= 2 { format!("{row}{}{tail}", " ".repeat(gap)) } else { row.clone() };
            out.push(if here {
                on(pick::band(look.paint, look.basic), &table::pad(&ui::clip(&whole, room), room))
            } else if gap >= 2 {
                format!("{row}{}{}", " ".repeat(gap), on(if quiet { color::DIM } else { color::CODE }, &tail))
            } else {
                fit(row, room)
            });
            let indent = if room.saturating_sub(under) >= 40 { under } else { lead };
            let width = room.saturating_sub(indent).max(12);
            if how != Dense::OnlyHere || here {
                let own = |at: usize| s.choices.get(at).map(|c| self.details(s, c, Some(at), width, &on));
                let lines = if settled || s.ticks.is_some() { self.details(s, &c, None, width, &on) } else { own(s.at).unwrap_or_default() };
                let n = lines.len();
                out.extend(lines.into_iter().map(|l| fit(format!("{}{l}", " ".repeat(indent)), room)));
                // 有空間時每個設定都留它最高的那個選擇的行數：換值的時候底下的不會跳。
                // With room to spare every setting keeps the lines its tallest choice needs: nothing below jumps when a value changes.
                if how == Dense::Airy {
                    let settles = self.settings.iter().flat_map(|o| &o.choices).flat_map(|c| &c.settles).filter(|(name, _)| *name == s.name);
                    let told = settles.map(|(_, c)| c).chain(s.ticks.as_ref().map(|t| &t.none)).map(|c| self.details(s, c, None, width, &on).len());
                    let most = (0..s.choices.len()).filter_map(|at| Some(own(at)?.len())).chain(told).max().unwrap_or(0);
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
        let (turns, opens) = self.can();
        let wanted = [Some((2usize, "Enter", self.enter)), Some((3, "Esc", self.esc)), turns.then_some((1, "←→", ts!("change"))), opens.then_some((1, "Space", ts!("choose"))), several.then_some((0, "↑↓", ts!("move")))];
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

    /// 這樣選的結果，排成幾行；沒有就是空的。/ What the choices come to, laid out; empty when the page doesn't say it.
    fn outcome(&self, words: &[String], room: usize, on: &impl Fn(Style, &str) -> String) -> Vec<String> {
        let Some(says) = &self.says else { return Vec::new() };
        let said = ts!("Result:");
        let lead = format!("{said}{}", if said.ends_with(':') { " " } else { "" });
        // 夠寬就對齊第一句的開頭；窄的每一格都要用。/ With room, everything lines up with the first sentence; a narrow window needs every cell.
        let indent = if room >= 36 { table::width(&lead) } else { 0 };
        let mut out = Vec::new();
        for (i, sentence) in says(words).iter().map(|s| clean::line(s)).enumerate() {
            let first = room.saturating_sub(if i == 0 { table::width(&lead) } else { indent }).max(1);
            for (n, l) in ui::wrap_hanging(&sentence, first, room.saturating_sub(indent).max(1)).iter().enumerate() {
                let before = if i == 0 && n == 0 { on(color::DIM, &lead) } else { " ".repeat(indent) };
                out.push(fit(format!("{before}{l}"), room));
            }
        }
        out
    }

    /// 這一頁在這個大小的視窗裡。放不下時依序：拿掉空行、只有反白的那個設定有說明、拿掉「更多選項」、標題與指令；反白的
    /// 那個設定、結果與按鍵留到最後（按 Enter 就是答應結果說的，所以一定要看得到）。
    /// The page in a window of this size. Short of room, in this order: the blank lines go, only the highlighted setting is
    /// explained, "more options", the title and the command go; the highlighted setting, the result and the keys stay to
    /// the last (Enter agrees to what the result says, so it has to be seen).
    fn frame(&mut self, cols: usize, lines: usize, look: Look) -> Frame {
        let on = |style: Style, text: &str| color::paint(look.paint != crate::mascot::Paint::Mono, style, text);
        let margin = if cols >= 40 { 2 } else { 0 };
        let room = cols.saturating_sub(1).saturating_sub(margin).saturating_sub(margin).max(1);
        let words = self.words();
        let command = self.command(&words, room, &on);
        let mut result = self.outcome(&words, room, &on);
        self.tallest = (room, if self.tallest.0 == room { self.tallest.1.max(result.len()) } else { result.len() });
        // 標題、更多選項、按鍵各一行，加上結果與指令。/ One line each for the title, "more options" and the keys, plus the result and the command.
        let around = command.len().saturating_add(self.tallest.1).saturating_add(3);
        let fits = |how: Dense, blank: usize| self.body(room, how, look).0.len().saturating_add(around).saturating_add(blank) <= lines;
        let how = if fits(Dense::Airy, 3) { Dense::Airy } else if fits(Dense::All, 0) { Dense::All } else { Dense::OnlyHere };
        let airy = how == Dense::Airy;
        let (body, (from, to)) = self.body(room, how, look);
        let with_more = lines >= body.len().saturating_add(around);
        // 反白的設定與按鍵各一行，其餘先給結果，再來是指令，最後是標題。/ A line each for the highlighted setting and the keys; the rest goes to the result first, then the command, then the title.
        let left = lines.saturating_sub(2);
        if let Some(cut) = self.cut {
            cut.store(result.len() > left, Relaxed);
        }
        if result.len() > left {
            result.truncate(left);
            if let Some(last) = result.last_mut() {
                *last = fit(format!("{}…", ui::clip(&crate::tapi::strip_ansi(last), room.saturating_sub(1))), room);
            }
        }
        let left = left.saturating_sub(result.len());
        let command = if lines >= 4 && (result.is_empty() || command.len() <= left) { command } else { Vec::new() };
        let titled = lines >= 5 && (result.is_empty() || command.len() < left);
        // 按鍵上面那幾行：結果、指令、更多選項。/ The lines above the keys: the result, the command and where more options are.
        let foot: Vec<String> = result.into_iter().chain(command).chain(with_more.then(|| fit(on(color::DIM, &tr!("More options: {} --help", self.command)), room))).collect();
        let height = lines.saturating_sub(foot.len()).saturating_sub(usize::from(titled)).saturating_sub(usize::from(lines >= 2)).saturating_sub(if airy { 3 } else { 0 }).max(1);
        // 反白的設定要整個在畫面上；放不下它就從它的第一行開始。/ The highlighted setting is in sight as a whole, or from its first line when it is too tall.
        let top = if to <= height { 0 } else { to.saturating_sub(height).min(from) };
        let pad = " ".repeat(margin);
        let line = |l: String| if l.is_empty() { l } else { format!("{pad}{l}") };
        let mut out: Vec<String> = Vec::new();
        if titled {
            out.push(line(on(color::BOLD, &ui::clip_title(&self.title, room))));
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

#[cfg(test)]
impl Page<'_> {
    /// 每一種選法（每個值、每一種勾法），各加上哪些字。/ Every way to choose (every value, every set of ticks), each with the words it adds.
    pub(crate) fn every_way(&mut self) -> Vec<Vec<String>> {
        let ways = |s: &Setting| s.ticks.as_ref().map_or(s.choices.len(), |t| 1 << t.items.len());
        let all: usize = self.settings.iter().map(ways).product();
        let mut out = Vec::new();
        for n in 0..all {
            let mut left = n;
            for s in &mut self.settings {
                let at = left % ways(s);
                left /= ways(s);
                match &mut s.ticks {
                    Some(t) => t.items.iter_mut().enumerate().for_each(|(i, tick)| tick.on = at >> i & 1 == 1),
                    None => s.at = at,
                }
            }
            out.push(self.words());
        }
        out
    }

    /// 這樣選的結果說什麼。/ What the page says the choices come to.
    pub(crate) fn told(&self, words: &[String]) -> Vec<String> {
        self.says.as_ref().map(|says| says(words)).unwrap_or_default()
    }

    /// 整條指令怎麼寫。/ How the whole command is written.
    pub(crate) fn line(&self, words: &[String]) -> Option<String> {
        (self.written)(words)
    }
}

impl Screen for Page<'_> {
    type Out = Left;

    fn draw(&mut self, cols: usize, lines: usize, look: Look) -> Frame {
        match self.open.as_mut() {
            Some(list) => list.draw(cols, lines, look),
            None => self.frame(cols, lines, look),
        }
    }

    fn key(&mut self, key: Key) -> Option<Left> {
        if let Some(list) = self.open.as_mut() {
            match list.press(key) {
                Step::Stay => return None,
                Step::Cancelled => return Some(Left::Cancelled),
                Step::Chose => {
                    let on = list.chosen();
                    let ticks = self.settings.get_mut(self.here).and_then(|s| s.ticks.as_mut());
                    ticks.into_iter().flat_map(|t| t.items.iter_mut().enumerate()).for_each(|(i, t)| t.on = on.contains(&i));
                }
                Step::Back | Step::Picked(_) => {}
            }
            self.open = None;
            return None;
        }
        let last = self.settings.len().saturating_sub(1);
        let (turns, opens) = self.can();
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
            Key::Char(' ') if opens => {
                let s = self.settings.get(self.here);
                self.open = s.and_then(|s| Some(s.ticks.as_ref()?.list(format!("{} › {}", self.title, s.name))));
            }
            // ← → 在選單裡是翻頁的鍵；空白鍵也是「換一個」。/ ← → are the menus' page keys; Space changes the value too.
            Key::PageDown | Key::Char(' ') if turns => self.settings.get_mut(self.here).into_iter().for_each(|s| s.turn(true)),
            Key::PageUp if turns => self.settings.get_mut(self.here).into_iter().for_each(|s| s.turn(false)),
            Key::PageDown | Key::PageUp | Key::Char(_) | Key::Clear | Key::All => {}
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
