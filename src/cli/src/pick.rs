//! 終端機裡的選單：方向鍵移動與翻頁、打字篩選、Tab 補完、Enter 選、Esc / Ctrl+C 取消；可以選好幾個的清單（[`pick_several`]）
//! 用空白鍵勾。前半是純函式（清單的狀態 [`List::press`]、
//! 排成幾行 [`List::frame`]），後半是跟終端機的往來（[`pick`]）。它不知道通道是什麼；什麼時候問、列出什麼在
//! `cmd/choose.rs`。
//! 畫在 stderr、終端機的「另一個畫面」（`less`、`vim` 用的那個）：原本的畫面由終端機自己留著，選完就回來。畫在提示下面
//! 的話，視窗一縮窄就得猜終端機有沒有把游標那一行折成幾列，而每一家不一樣，猜錯會蓋掉上面別人的字。
//!
//! The menu in the terminal: arrows move and turn pages, typing filters, Tab completes, Enter picks, Esc / Ctrl+C cancels; a
//! list several can be picked from ([`pick_several`]) is ticked with Space. The first half is pure (the
//! list's state [`List::press`], its lines [`List::frame`]), the second talks to the terminal ([`pick`]). It knows
//! nothing of tunnels; when to ask and what to list is in `cmd/choose.rs`.
//! It is drawn on stderr, on the terminal's other screen (the one `less` and `vim` use): the terminal itself keeps what
//! was there and brings it back afterwards. Drawn below the prompt, a narrower window would leave us guessing whether the
//! terminal folded the cursor's line; they differ, and a wrong guess overwrites someone else's text above.

use std::io::{IsTerminal, Write};
#[cfg(unix)]
use std::sync::atomic::{AtomicU8, Ordering};

use anstyle::{Ansi256Color, Color, RgbColor, Style};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::color::{self, Stream};
use crate::lang::noun::Noun;
use crate::mascot::{self, Paint};
use crate::{table, ui};

/// 欄與欄之間。/ Between columns.
const GAP: usize = 2;
/// 最後一欄（標籤）剩不到這麼寬就整欄不印。/ The last column (labels) is left out when less than this is left for it.
const TAIL_MIN: usize = 8;

/// 最後一欄本來就要切的，至少還有這麼寬時，讓幾格給欄名。/ A last column that is cut anyway gives a few cells to the column names while this much of it is left.
const TAIL_READS: usize = 20;
/// 視窗夠寬時左邊留的空白。/ The left margin when the window has room for it.
const MARGIN: usize = 2;
/// 內容很短時也至少排這麼寬（標題右邊的數量不會黏在一起）；很寬的視窗也不會把一列拉到最右邊。
/// The least width a short list is laid out in (the count stays apart from the title); a wide window doesn't stretch it.
const BLOCK_MIN: usize = 60;
/// 一列前面的記號：舊的 Windows 主控台字型沒有 `❯`。/ The mark before a row; old Windows console fonts have no `❯`.
pub(crate) const POINTER: &str = if cfg!(windows) { "> " } else { "❯ " };
/// 可以選好幾個時每一列前面的格子：勾了、沒勾（一樣寬）。/ The box before each row where several can be picked: ticked, not ticked (equally wide).
const TICKED: &str = if cfg!(windows) { "[x] " } else { "[✓] " };
const UNTICKED: &str = "[ ] ";
/// 窄到放不下格子時，勾了的列在記號那兩格裡的樣子：反白的、沒反白的。
/// In a window too narrow for the boxes, a ticked row within the mark's two cells: highlighted, not highlighted.
const TICKED_HERE: &str = if cfg!(windows) { ">x" } else { "❯✓" };
const TICKED_THERE: &str = if cfg!(windows) { " x" } else { " ✓" };
/// 視窗裡至少要有這麼寬才畫格子。/ The boxes are drawn only in a window with at least this much room.
const BOXES_MIN: usize = 16;
/// 最後一行提到一列的名字時，最多寫幾格。/ The most cells of a row's name the last line gives when it speaks of one.
const NAMED: usize = 24;

/// 一列勾了沒，怎麼畫。/ Whether a row is ticked, and how that is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tick {
    /// 一次選一個的清單：沒有勾這回事。/ A list of one at a time: nothing to tick.
    No,
    /// 名稱前面的格子。/ A box before the name.
    Box(bool),
    /// 放不下格子：寫在記號那兩格裡。/ No room for a box: within the mark's two cells.
    Mark(bool),
}

/// 名稱後面的一格。/ A cell after the name.
#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub text: String,
    pub style: Style,
    /// 靠右對齊（數字）。/ Aligned right (numbers).
    pub right: bool,
}

/// 一列：名稱、後面的幾格、選不選得了，和篩選時也比對的字。`also` = 這一列還有什麼叫法（編號、email、位址），選單上看得到的：整個打出來就是它，跟名稱一樣；
/// `unseen` = 一樣是它的叫法，但列上沒有單獨寫出來（群組不加 `group:` 的名稱）：只認整個打出來的，打一部分不會讓它出現，不然看不出它為什麼在那裡；
/// `words` = 只幫忙找的字（標籤、說明、沒寫出來的名稱）：整個打出來也不代表哪一列。指令上還有別的寫法的，用 [`List::read_as`]。
/// A row: its name, the cells after it, whether it can be picked, and what else the filter looks at. `also` = what else this row
/// is known by (a number, an email, an address), which the menu shows: typed in full it means this row, as its name does. `unseen` = the same,
/// but not written on the row by itself (a group's name without `group:`): only the whole of it counts, and a part doesn't bring the row up, since nobody could tell why it is there. `words` = what
/// only helps to find it (labels, a summary, a name that isn't shown): typed in full it still means none of them in particular. What a command writes in yet another way is for [`List::read_as`].
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub name: String,
    pub cells: Vec<Cell>,
    pub also: Vec<String>,
    pub unseen: Vec<String>,
    pub words: Vec<String>,
    pub enabled: bool,
}

impl Row {
    /// 打的字整個就是這一列的名稱，或它的另一種叫法；數字小的比較像：一字不差的先，都不是才看只差大小寫的。兩種都是名稱先，再來是列上看得到的叫法，最後才是沒寫出來的。
    /// Whether the text typed is this row's whole name, or something else it is known by; the lower number is the closer one: to the letter first, and only then what differs in case.
    /// Within both, the name goes first, then what else the row shows, and last what it doesn't show.
    fn known_as(&self, typed: &str) -> Option<usize> {
        let ways = [std::slice::from_ref(&self.name), &self.also, &self.unseen];
        let to_the_letter = ways.iter().map(|texts| texts.iter().any(|text| text == typed));
        let but_for_case = ways.iter().map(|texts| texts.iter().any(|text| rest_of(text, typed).is_some_and(|rest| rest.is_empty())));
        to_the_letter.chain(but_for_case).position(|same| same).filter(|_| !typed.is_empty())
    }
}

/// 選單上的字。/ The menu's words.
#[derive(Debug, Clone)]
pub struct Words {
    /// 標題：在選什麼。/ The title: what is being picked.
    pub title: String,
    /// 還沒打字時，打字的地方淡淡寫著的。/ Shown dimmed where the filter goes while nothing is typed.
    pub hint: &'static str,
    /// Enter 會做什麼。/ What Enter does.
    pub enter: &'static str,
    /// 列的是什麼，數的時候用。/ What the rows are, for counting them.
    pub noun: Noun,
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
    /// 把打到一半的名稱補完。/ Complete the name that is being typed.
    Complete,
    Backspace,
    Clear,
    /// 對得上的全部勾起來；都勾了就全部取消。/ Tick everything that matches; untick it when all of it is ticked.
    All,
    Enter,
    /// Esc：有上一層的清單是回去（[`List::esc`]），不然就是取消。/ Esc: back in a list that has a level above ([`List::esc`]), otherwise cancel.
    Back,
    /// Ctrl+C（與 Ctrl+D、Ctrl+G）：不做了，在哪一層都一樣。/ Ctrl+C (and Ctrl+D, Ctrl+G): leave, at whatever level.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Stay,
    /// 選了第幾列（原本的順序）。/ Picked this row (its place in the original order).
    Picked(usize),
    /// 勾好了：哪幾列問 [`List::chosen`]。/ Done ticking: [`List::chosen`] says which rows.
    Chose,
    /// 回上一層（[`List::esc`] 的清單按了 Esc）。/ Back a level (Esc in a list of [`List::esc`]).
    Back,
    Cancelled,
}

/// 畫好的一格畫面：從左上角開始的幾行字（沒有換行），游標在第幾行、第幾格（從 0 算）。
/// A drawn frame: its lines from the top left (no line breaks) and the cursor's line and cell (from 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub lines: Vec<String>,
    pub cursor: (usize, usize),
    /// 不顯示游標（沒有打字的地方的一頁）。/ The cursor is not shown (a page with nowhere to type).
    pub hidden: bool,
}

/// 指令把打的字讀成什麼（[`List::read_as`]）。/ What a command reads a typed text as ([`List::read_as`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// 第幾列。/ This row.
    Row(usize),
    /// 讀得懂，但說的那一個不在這張清單裡：不拿長得像的代替。/ It is understood, but what it means isn't in this list: nothing that looks like it is taken instead.
    Elsewhere,
    /// 讀不懂：照列上的字找。/ It isn't: the text is looked for in the rows.
    Unknown,
}

impl Read {
    /// 讀得懂；`place` = 它在第幾列，不在清單裡是 None。/ Understood; `place` = its row, None when it isn't listed.
    pub fn at(place: Option<usize>) -> Read {
        place.map_or(Read::Elsewhere, Read::Row)
    }
}

/// 打的字說的那一個選不到：一列都不反白，最後一行說是怎麼回事。/ What was typed means one that can't be picked: no row is highlighted, and the last line says how it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// 是 `shown` 的這一個，而它選不了。/ It is this one of `shown`, which can't be picked.
    Here(usize),
    /// 不在這張清單裡（[`Read::Elsewhere`]）。/ It isn't in this list ([`Read::Elsewhere`]).
    Elsewhere,
}

struct Reads(Box<Reader>);

type Reader = dyn Fn(&str) -> Read;

impl std::fmt::Debug for Reads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reads")
    }
}

#[derive(Debug)]
pub struct List {
    words: Words,
    rows: Vec<Row>,
    reads: Option<Reads>,
    filter: String,
    /// 對得上篩選的列。/ The rows the filter lets through.
    shown: Vec<usize>,
    /// 反白的是 `shown` 的第幾個；沒有選得了的、或打的字說的那一個選不到（`refused`）就是 None。/ Which of `shown` is highlighted; None when none can be picked, or when the one that was typed can't be (`refused`).
    at: Option<usize>,
    /// 打出來的整個名字就是 `shown` 的這一列，而它選不了：不改拿別的，等人自己移過去。/ The name typed in full is this one of `shown`, which can't be picked: no other is taken for it until the person moves to one.
    refused: Option<Refused>,
    /// 畫面上第一列是 `shown` 的第幾個。/ The first of `shown` on screen.
    top: usize,
    /// 終端機只有 16 色：反白用反相。/ The terminal has 16 colours only: the highlight is reverse video.
    basic: bool,
    /// 上次畫了幾列（PageUp / PageDown 用）。/ How many rows were drawn last (for PageUp / PageDown).
    page: usize,
    /// 可以選好幾個時，每一列勾了沒（`rows` 的順序）；None = 一次選一個。
    /// Where several can be picked, whether each row is ticked (in the order of `rows`); None = one at a time.
    ticks: Option<Vec<bool>>,
    /// 一個都不勾也算答案（[`List::or_none`]）。/ Nothing ticked is an answer too ([`List::or_none`]).
    none_ok: bool,
    /// 什麼都沒勾就按了 Enter：說一聲要先勾，到下一次按鍵為止。/ Enter with nothing ticked: say so, until the next key.
    nudged: bool,
    /// 篩選時名稱對得上的排前面（指令清單：打 `co` 要先看到 `config`，不是說明裡剛好有這兩個字的）。
    /// While filtering, rows whose name matches come first (the command list: `co` should show `config` before a row that merely has those letters in its summary).
    ranked: bool,
    /// 分組的標題：在第幾列前面、寫什麼。只有沒在篩選時才畫（篩選時列的順序是另一回事）。
    /// Group headings: before which row, and the text. Drawn only while nothing is typed (a filtered list is in another order).
    headings: Vec<(usize, String)>,
    /// Esc 會做什麼（最後一行寫的）：平常是取消；說了別的（[`List::esc`]）就是 [`Step::Back`]，由呼叫的人決定回哪裡。
    /// What Esc does, as the last line says: cancel; with another word ([`List::esc`]) it is [`Step::Back`], and the caller decides where that leads.
    esc: &'static str,
    backs: bool,
    /// 每一欄的名字（第一個是名稱那一欄），畫在第一列上面；空的就不畫。/ The name of each column (the first is the name's), drawn above the first row; none when empty.
    columns: Vec<&'static str>,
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

/// `name` 是不是以 `typed` 開頭（不分大小寫）；是的話，後面還沒打的部分。/ What is left of `name` when it begins with `typed`, ignoring case.
fn rest_of(name: &str, typed: &str) -> Option<String> {
    match find(name, typed) {
        Some((0, len)) => Some(name.chars().skip(len).collect()),
        _ => None,
    }
}

/// 把 `text` 補到 `w` 格要幾個空白。/ The blanks that pad `text` to `w` cells.
fn pad(text: &str, w: usize) -> String {
    " ".repeat(w.saturating_sub(table::width(text)))
}

impl List {
    pub fn new(words: Words, rows: Vec<Row>) -> Self {
        // 一列一行，控制字元不進畫面（名字是別人取的）。/ One line per row and no control characters: others choose the names.
        let rows = rows
            .into_iter()
            .map(|r| Row { name: crate::clean::line(&r.name).into_owned(), cells: r.cells.iter().map(|c| Cell { text: crate::clean::line(&c.text).into_owned(), ..*c }).collect(), ..r })
            .collect();
        let words = Words { title: crate::clean::line(&words.title).into_owned(), ..words };
        let mut list = List { words, rows, reads: None, filter: String::new(), shown: Vec::new(), at: None, refused: None, top: 0, basic: false, page: 1, ticks: None, none_ok: false, nudged: false, ranked: false, headings: Vec::new(), esc: ts!("cancel"), backs: false, columns: Vec::new() };
        list.apply();
        list
    }

    /// 同一份清單，但篩選時名稱對得上的排前面：名稱裡哪個字以打的字開頭的最先，名稱裡有的其次，只有別處對得上的最後；
    /// 同一級的照原本的順序。/ The same list, but while filtering the rows whose name matches come first: a word of the
    /// name beginning with what was typed, then the name holding it, then a match elsewhere; within one rank the order stays.
    pub fn ranked(mut self) -> Self {
        self.ranked = true;
        self
    }

    /// 同一份清單，打的字先照指令的讀法認：`reads` 說它是第幾列，或它說的那一個不在這裡；它讀不懂的，才在列上找（[`Row::known_as`]）。選的東西直接打在指令上也行的選單用：
    /// 選單自己另排一份「哪一個比較像」的順序，遲早會有一個字在選單上和在指令裡說的不是同一個；只列一部分的選單不知道有別的，就會拿長得像的代替。
    /// The same list, where what is typed is first read as the command reads it: `reads` says which row it is, or that what it means isn't here, and only what it can't read is looked for in the rows
    /// ([`Row::known_as`]). For a menu of what can be typed in a command as well: with an order of its own for which is the closer one, sooner or later a text means one thing in the menu and another in the command;
    /// and a menu that lists only some of them, not knowing of the others, would take one that looks like what was meant.
    pub fn read_as(mut self, reads: impl Fn(&str) -> Read + 'static) -> Self {
        self.reads = Some(Reads(Box::new(reads)));
        self
    }

    /// 同一份清單，加上分組的標題（在第幾列前面、寫什麼）。/ The same list with group headings (before which row, the text).
    pub fn headed(mut self, headings: Vec<(usize, String)>) -> Self {
        self.headings = headings.into_iter().map(|(at, text)| (at, crate::clean::line(&text).into_owned())).collect();
        self
    }

    /// 同一份清單，每一欄上面寫著它是什麼（第一個是名稱那一欄）：欄位多、光看值猜不出是什麼的清單用。
    /// The same list with what each column is written above it (the first is the name's): for a list of several columns
    /// whose values don't say what they are.
    pub fn columns(mut self, names: &[&'static str]) -> Self {
        self.columns = names.to_vec();
        self
    }

    /// 同一份清單，Esc 不是取消而是別的事（`back`、`help`）：最後一行這樣寫，按了回 [`Step::Back`]。Ctrl+C 還是取消。
    /// The same list where Esc is not cancel but something else (`back`, `help`): the last line says so and the key gives
    /// [`Step::Back`]. Ctrl+C still cancels.
    pub fn esc(mut self, word: &'static str) -> Self {
        self.esc = word;
        self.backs = true;
        self
    }

    /// 這一列（`shown` 的第幾個）前面的標題；在篩選就沒有。/ The heading before this row (its place in `shown`); none while filtering.
    fn heading_at(&self, place: usize) -> Option<&str> {
        if !self.filter.is_empty() {
            return None;
        }
        self.headings.iter().find(|(at, _)| *at == place).map(|(_, text)| text.as_str())
    }

    /// 從第 `top` 列起，`room` 行畫得下哪些：每一列，與它前面的標題（標題也佔一行；只剩一行時給列，不給標題）。
    /// What `room` lines hold from row `top` on: each row with the heading before it (a heading takes a line too; with
    /// one line left it goes to the row, not to a heading).
    fn window(&self, top: usize, room: usize) -> Vec<(Option<&str>, usize)> {
        let mut out = Vec::new();
        let mut left = room.max(1);
        for place in top..self.shown.len() {
            let head = self.heading_at(place);
            let need = if head.is_some() { 2 } else { 1 };
            if need > left {
                if out.is_empty() {
                    out.push((None, place));
                }
                break;
            }
            left = left.saturating_sub(need);
            out.push((head, place));
        }
        out
    }

    /// 同一份清單，但可以選好幾個：空白鍵勾，Enter 送出勾的那些。/ The same list, but several can be picked: Space ticks, Enter takes the ticked ones.
    pub fn several(mut self) -> Self {
        self.ticks = Some(vec![false; self.rows.len()]);
        self
    }

    /// 同 [`Self::several`]，但這幾列一開始就勾著。/ Like [`Self::several`], with these rows ticked from the start.
    pub fn ticked(mut self, rows: &[usize]) -> Self {
        self.ticks = Some((0..self.rows.len()).map(|i| rows.contains(&i)).collect());
        self
    }

    /// 一個都不勾也是答案（「都不給」）：沒勾就按 Enter 不提醒，照樣送出。/ Nothing ticked is an answer as well ("none of them"): Enter without a tick is no slip and goes through.
    pub fn or_none(mut self) -> Self {
        self.none_ok = true;
        self
    }

    /// 勾了哪幾列（`rows` 的順序）。/ The ticked rows, in the order of `rows`.
    pub fn chosen(&self) -> Vec<usize> {
        self.ticks.iter().flatten().enumerate().filter(|(_, on)| **on).map(|(i, _)| i).collect()
    }

    /// 每一列名稱前面佔幾格：記號，放得下的話加上勾選的格子。/ The cells before each row's name: the mark, and the box when there is one and room for it.
    fn lead(&self, inner: usize) -> usize {
        table::width(POINTER).saturating_add(if self.ticks.is_some() && inner >= BOXES_MIN { table::width(UNTICKED) } else { 0 })
    }

    /// 勾或取消反白的那一列。/ Tick the highlighted row, or untick it.
    fn tick(&mut self) {
        let here = self.at.and_then(|p| self.shown.get(p)).copied();
        if let Some(on) = here.and_then(|i| self.ticks.as_mut()?.get_mut(i)) {
            *on = !*on;
        }
    }

    /// 對得上篩選、選得了的全部勾起來；已經都勾了就全部取消。/ Tick every row the filter shows that can be picked; untick them when all are ticked already.
    fn tick_all(&mut self) {
        let those: Vec<usize> = self.shown.iter().copied().filter(|i| self.rows.get(*i).is_some_and(|r| r.enabled)).collect();
        let Some(ticks) = self.ticks.as_mut() else { return };
        let all = those.iter().all(|i| ticks.get(*i).copied().unwrap_or(false));
        for i in those {
            if let Some(on) = ticks.get_mut(i) {
                *on = !all;
            }
        }
    }

    /// 有沒有選得了的。/ Whether any row can be picked at all.
    pub fn can_pick(&self) -> bool {
        self.rows.iter().any(|r| r.enabled)
    }

    fn can(&self, place: usize) -> bool {
        self.shown.get(place).and_then(|i| self.rows.get(*i)).is_some_and(|r| r.enabled)
    }

    /// 重新篩選：打的字說的就是它的那一列，和每個字都在名稱、寫在列上的別的叫法或標籤裡的。
    /// Filter again: the row that what was typed means, and those that have each word in the name, in what else they show they are known by, or in a label.
    fn apply(&mut self) {
        let wanted: Vec<&str> = self.filter.split_whitespace().collect();
        let part = |r: &Row, w: &str| [&r.name].into_iter().chain(&r.also).chain(&r.words).any(|text| find(text, w).is_some());
        let read = self.read();
        let hit = |i: usize, r: &Row| read == Read::Row(i) || r.known_as(self.filter.trim()).is_some() || wanted.iter().all(|w| part(r, w));
        self.shown = self.rows.iter().enumerate().filter(|(i, r)| hit(*i, r)).map(|(i, _)| i).collect();
        if let (true, Some(first)) = (self.ranked, wanted.first()) {
            let rank = |i: &usize| match self.rows.get(*i) {
                Some(r) if r.name.split_whitespace().any(|w| rest_of(w, first).is_some()) => 0,
                Some(r) if find(&r.name, first).is_some() => 1,
                _ => 2,
            };
            self.shown.sort_by_key(rank);
        }
        (self.at, self.refused) = self.placed();
        self.top = 0;
    }

    /// 指令把打的字讀成什麼（[`Self::read_as`]）。/ What the command reads the typed text as ([`Self::read_as`]).
    fn read(&self) -> Read {
        let typed = self.filter.trim();
        self.reads.as_ref().filter(|_| !typed.is_empty()).map_or(Read::Unknown, |reads| (reads.0)(typed))
    }

    /// 打的字自己會反白哪一列：說的就是它的那一列（指令讀成的那一列，再來是 [`Row::known_as`]；`carol` 排在 `group:carol-team` 後面也是它），沒有就是第一個選得了的。
    /// 說的那一個選不了、或不在這張清單裡，一個都不反白（第二個值說是哪一種）：Enter 不能拿到長得像的另一個。反白在別的地方，就是人自己移過去的。
    /// Which row the text highlights by itself: the one it means (what the command reads it as, then [`Row::known_as`]; `carol`, even behind `group:carol-team`), else the first that can be picked.
    /// When the one it means can't be, or isn't in this list, none is (the second value says which of the two): Enter must not take one that looks like it. A highlight anywhere else is one the person moved there.
    fn placed(&self) -> (Option<usize>, Option<Refused>) {
        // 說的就是它的那一列：最像的優先，一樣像的有好幾列就看選得了的。/ The row it means: the closest first, and of several that are as close, one that can be picked.
        let (typed, read) = (self.filter.trim(), self.read());
        let first = (0..self.shown.len()).find(|p| self.can(*p));
        let how = |i: usize| if read == Read::Row(i) { Some(0) } else { self.rows.get(i).and_then(|r| r.known_as(typed)).map(|how| how.saturating_add(1)) };
        let means = |p: usize| self.shown.get(p).and_then(|i| how(*i)).map(|how| (how, !self.can(p), p));
        let whole = (0..self.shown.len()).filter_map(means).min().map(|(_, _, p)| p);
        match whole {
            _ if read == Read::Elsewhere => (None, first.map(|_| Refused::Elsewhere)),
            Some(p) if self.can(p) => (Some(p), None),
            Some(p) => (None, first.map(|_| Refused::Here(p))),
            None => (first, None),
        }
    }

    /// 往下（或往上）最多 `by` 個選得了的；到底就停，不繞回去。/ Move by up to `by` rows that can be picked; stops at the ends.
    fn go(&mut self, down: bool, by: usize) {
        // 說的那一個選不到，還沒有反白的：往下從第一個選得了的開始，往上（和 End）從最後一個。
        // The one that was meant can't be picked and nothing is highlighted yet: down starts at the first that can be, up (and End) at the last.
        if self.refused.take().is_some() {
            let mut able = (0..self.shown.len()).filter(|p| self.can(*p));
            self.at = if down != (by == usize::MAX) { able.next() } else { able.next_back() };
            return;
        }
        let Some(at) = self.at else { return };
        let next = if down { (at.saturating_add(1)..self.shown.len()).filter(|p| self.can(*p)).take(by).last() } else { (0..at).rev().filter(|p| self.can(*p)).take(by).last() };
        self.at = next.or(self.at);
    }

    /// 翻一頁：整頁換掉，反白的留在同樣的高度；到底就停在最後一個。/ Turn a page: all rows change and the highlight keeps its height; at the end it stops on the last one.
    fn turn(&mut self, down: bool) {
        let page = self.page.max(1);
        self.go(down, page);
        // 超出去的 `frame` 會拉回來。/ `frame` pulls it back when it went too far.
        self.top = if down { self.top.saturating_add(page) } else { self.top.saturating_sub(page) };
    }

    /// 打的字是名稱的開頭時，Tab 會接上什麼：對得上的名稱共同的那一段；共同的都打完了，就是反白那一個剩下的。
    /// 只有中間或標籤對得上時沒有：接上去會變成別的字。
    /// What Tab adds when what is typed begins a name: the part the matching names share; once that is typed, the rest of
    /// the highlighted one. Nothing when only the middle of a name or a label matches: adding to it would make another word.
    fn completion(&self) -> Option<String> {
        let rows = || self.shown.iter().filter_map(|i| self.rows.get(*i));
        let rests: Vec<String> = rows().filter_map(|r| rest_of(&r.name, &self.filter)).collect();
        let first = rests.first()?;
        let shared = rests.iter().fold(first.chars().count(), |most, rest| {
            let same = |(a, b): &(char, char)| a.to_lowercase().eq(b.to_lowercase());
            first.chars().zip(rest.chars()).take_while(same).count().min(most)
        });
        let here = self.at.and_then(|p| self.shown.get(p)).and_then(|i| self.rows.get(*i)).and_then(|r| rest_of(&r.name, &self.filter));
        let rest = if shared > 0 { first.chars().take(shared).collect() } else { here.unwrap_or_else(|| first.clone()) };
        (!rest.is_empty()).then_some(rest)
    }

    /// 接上 [`Self::completion`]，跟自己打完一樣算；只有自己移過去、名稱正在補的那一列才繼續反白。
    /// Add [`Self::completion`], which then counts as if it had been typed; only a row the person moved to, whose own name is among those being completed, stays highlighted.
    fn complete(&mut self) {
        let Some(rest) = self.completion() else { return };
        let here = self.at.filter(|_| self.at != self.placed().0).and_then(|p| self.shown.get(p)).copied();
        self.filter.push_str(&rest);
        self.apply();
        if let Some(row) = here.filter(|i| self.rows.get(*i).is_some_and(|r| rest_of(&r.name, &self.filter).is_some())) {
            self.point_at(row);
        }
    }

    /// 選單畫出來之前已經打的字（清單還在讀的時候，[`leading_text`] 給的）成為篩選的字，到第一個不會進篩選的字為止
    /// （可以勾的清單裡的空白鍵是「勾」）。這裡只會改篩選：人還沒看到清單，什麼都不該被選、被勾、被取消。回傳留下來的字。
    /// What was typed before the menu was drawn (while the list was loading, as [`leading_text`] gives it) becomes the
    /// filter, up to the first character that would not go into it (Space ticks where rows are ticked). Only the filter
    /// changes here: nobody has seen the list yet, so nothing may be picked, ticked or cancelled. Returns what was kept.
    pub fn typed_ahead(&mut self, text: &str) -> String {
        let several = self.ticks.is_some();
        let kept: String = text.chars().take_while(|c| !(several && *c == ' ') && !crate::clean::dangerous(*c) && !c.is_control()).collect();
        if !kept.is_empty() {
            self.filter.push_str(&kept);
            self.apply();
        }
        kept
    }

    /// 把反白放到這一列（原本的順序）；篩選沒讓它出現、或它選不了就不動。/ Put the highlight on this row (its place in the original order); unchanged when the filter hides it or it cannot be picked.
    pub fn point_at(&mut self, row: usize) {
        if let Some(place) = self.shown.iter().position(|at| *at == row).filter(|place| self.can(*place)) {
            (self.at, self.refused) = (Some(place), None);
        }
    }

    pub fn press(&mut self, key: Key) -> Step {
        self.nudged = false;
        match key {
            Key::Up => self.go(false, 1),
            Key::Down => self.go(true, 1),
            Key::PageUp => self.turn(false),
            Key::PageDown => self.turn(true),
            Key::Home => self.go(false, usize::MAX),
            Key::End => self.go(true, usize::MAX),
            // 可以選好幾個時空白鍵是勾，不是篩選的字。/ Where several can be picked, Space ticks; it is no part of the filter.
            Key::Char(' ') if self.ticks.is_some() => self.tick(),
            Key::Char(c) if !crate::clean::dangerous(c) && !c.is_control() => {
                self.filter.push(c);
                self.apply();
            }
            Key::Char(_) => {}
            Key::Complete => self.complete(),
            Key::Backspace => {
                self.filter.pop();
                self.apply();
            }
            Key::Clear => {
                self.filter.clear();
                self.apply();
            }
            Key::All => self.tick_all(),
            Key::Enter if self.ticks.is_some() => {
                if !self.chosen().is_empty() || (self.none_ok && self.at.is_some()) {
                    return Step::Chose;
                }
                // 不拿反白的那一列當答案：沒勾就是還沒選。/ The highlighted row is no answer: nothing ticked is nothing picked.
                self.nudged = self.at.is_some();
            }
            Key::Enter => {
                if let Some(i) = self.at.and_then(|p| self.shown.get(p)) {
                    return Step::Picked(*i);
                }
            }
            Key::Back if self.backs => return Step::Back,
            Key::Back | Key::Cancel => return Step::Cancelled,
        }
        Step::Stay
    }

    /// 排成 `cols` × `lines` 的視窗放得下的樣子。夠高：標題、打字的地方、清單、按鍵說明，中間各空一行；矮一點就不空行，
    /// 再矮連標題也省掉。說明的位置照全部的列算，篩選時不會跳。最後一格不寫（寫滿一整列時有的終端機會先換行）。
    /// Laid out to fit a `cols` × `lines` window. Tall enough: title, filter, list and keys with a blank line between
    /// them; shorter ones lose the blank lines, then the title. The keys' line is placed by all the rows, so it stays put
    /// while filtering. The last column stays free (a full row makes some terminals wrap first).
    pub fn frame(&mut self, cols: usize, lines: usize, paint: Paint) -> Frame {
        let colour = paint != Paint::Mono;
        let on = |st: Style, t: &str| color::paint(colour, st, t);
        let (airy, titled) = (lines >= 11, lines >= 6);
        let margin = if cols >= 40 { MARGIN } else { 0 };
        let inner = cols.saturating_sub(1).saturating_sub(margin.saturating_mul(2)).max(1);
        // 標題、打字、說明，加上空行；只有兩行高時說明讓給清單。/ Title, filter and keys plus the blank lines; in a window two lines high the keys give way to the list.
        // 欄名那一行：有標題的高度才畫。/ The line of column names: only at a height that has the title.
        let headed = titled && !self.columns.is_empty();
        let around: usize = if airy { 7 } else if titled { 3 } else if lines > 2 { 2 } else { 1 };
        let around = around.saturating_add(usize::from(headed));
        let room = lines.saturating_sub(around).max(1);
        let meant = self.refused.and_then(|refused| if let Refused::Here(at) = refused { Some(at) } else { None });
        if let Some(at) = self.at.or(meant) {
            // 反白的那一列（或打的就是它、而它選不了的那一列）要在畫面上；視窗變高時上面空出來的列也補回來。/ The highlighted row (or the one that was typed and can't be picked) stays in sight; a taller window fills up again from above.
            let mut top = self.top.min(at);
            while at >= top.saturating_add(self.window(top, room).len().max(1)) {
                top = top.saturating_add(1);
            }
            while top > 0 && top.saturating_sub(1).saturating_add(self.window(top.saturating_sub(1), room).len()) >= self.shown.len() {
                top = top.saturating_sub(1);
            }
            self.top = top;
        }
        self.top = self.top.min(self.shown.len().saturating_sub(1));
        let page = self.window(self.top, room).len().max(1);
        self.page = page;
        // 欄寬照全部的列算，篩選時欄位不會跳來跳去。/ Widths follow every row, so columns stay put while filtering.
        let lead = self.lead(inner);
        let (name_w, cell_w) = self.widths(inner.saturating_sub(lead), headed);
        let natural = cell_w.iter().fold(lead.saturating_add(name_w), |sum, w| sum.saturating_add(GAP).saturating_add(*w));
        let block = natural.saturating_add(1).max(BLOCK_MIN).max(self.title_width()).min(inner);

        let mut out: Vec<String> = Vec::new();
        if airy {
            out.push(String::new());
        }
        if titled {
            out.push(self.title(block, page, airy, colour));
        }
        if airy {
            out.push(String::new());
        }
        let (typing, cell) = self.typing(block, colour);
        let cursor = (out.len(), margin.saturating_add(cell));
        out.push(typing);
        let more = |n: usize, arrow: &str| if n > 0 { on(color::DIM, &ui::clip(&format!("{}{arrow} {}", pad("", lead), tr!("{n} more")), block)) } else { String::new() };
        if airy {
            out.push(more(self.top, "↑"));
        }
        if headed {
            out.push(self.header(lead, (name_w, &cell_w), block, colour));
        }
        let first_row = out.len();
        for (head, place) in self.window(self.top, room) {
            if let Some(text) = head {
                out.push(on(color::DIM, &ui::clip(text, block)));
            }
            let Some((i, row)) = self.shown.get(place).and_then(|i| Some((*i, self.rows.get(*i)?))) else { continue };
            let ticked = self.ticks.as_ref().map(|t| t.get(i).copied().unwrap_or(false));
            let tick = match ticked {
                None => Tick::No,
                Some(on) if lead > table::width(POINTER) => Tick::Box(on),
                Some(on) => Tick::Mark(on),
            };
            out.push(self.row(row, self.at == Some(place), tick, (name_w, &cell_w), block, paint));
        }
        if self.shown.is_empty() {
            out.push(on(color::DIM, &ui::clip(&format!("{}{}", pad("", lead), ts!("Nothing matches")), block)));
        }
        out.resize(first_row.saturating_add(self.rows.len().saturating_add(self.headings.len()).clamp(1, room)), String::new());
        if airy {
            out.push(more(self.shown.len().saturating_sub(self.top.saturating_add(page)), "↓"));
        }
        if lines > 2 {
            out.push(self.keys(inner, if titled { None } else { self.range(page) }, self.shown.len() > page, colour));
        }
        let left = " ".repeat(margin);
        if lines <= 1 {
            // 只有一行：給反白的那列，Enter 會選到什麼要看得到。/ One line: it goes to the highlighted row; what Enter would pick has to be seen.
            return Frame { lines: out.into_iter().skip(first_row).take(1).map(|l| format!("{left}{l}")).collect(), cursor: (0, margin), hidden: false };
        }
        Frame { lines: out.into_iter().map(|l| if l.is_empty() { l } else { format!("{left}{l}") }).collect(), cursor, hidden: false }
    }

    /// 標題和右邊的數量整個寫出來要多寬；數量照最寬的那一種算，打字篩選時不會變。/ How wide the title and the count beside it are in full; the count at its widest, so typing doesn't change it.
    fn title_width(&self) -> usize {
        let total = self.rows.len();
        let (shown, n) = (total, total);
        let count = self.words.noun.after(&tr!("{shown} of {total}"), total == 1);
        let count = if self.ticks.is_some() { tr!("{count}, {n} selected") } else { count };
        table::width(&self.words.title).saturating_add(GAP).saturating_add(table::width(&count))
    }

    /// 標題，右邊是有幾個；放不下就只有標題。/ The title with the count at the right; just the title when there is no room.
    fn title(&self, block: usize, room: usize, airy: bool, colour: bool) -> String {
        let title = ui::clip_title(&self.words.title, block);
        let (total, shown) = (self.rows.len(), self.shown.len());
        let noun = self.words.noun;
        let count = if let Some(range) = self.range(room).filter(|_| !airy) {
            noun.after(&range, total == 1)
        } else if shown < total {
            noun.after(&tr!("{shown} of {total}"), total == 1)
        } else {
            noun.count(total)
        };
        let count = match self.chosen().len() {
            0 => count,
            n => tr!("{count}, {n} selected"),
        };
        let gap = block.saturating_sub(table::width(&title)).saturating_sub(table::width(&count));
        let title = color::paint(colour, color::BOLD, &title);
        if gap < GAP { title } else { format!("{title}{}{}", " ".repeat(gap), color::paint(colour, color::DIM, &count)) }
    }

    /// 看到的是第幾到第幾個；全部都看得到就是 None。沒有空行可以寫「還有幾個」時用。
    /// Which ones are in sight; None when all are. For when there is no blank line to say "n more" in.
    fn range(&self, room: usize) -> Option<String> {
        let shown = self.shown.len();
        (shown > room).then(|| tr!("{}-{} of {shown}", self.top.saturating_add(1), self.top.saturating_add(room).min(shown)))
    }

    /// 打字的那一行與游標在第幾格；放不下時留最後面那段。/ The line that is typed on and the cursor's cell; without room the end of the text stays.
    fn typing(&self, block: usize, colour: bool) -> (String, usize) {
        let lead = "› ";
        let start = table::width(lead);
        let room = block.saturating_sub(start);
        let mut line = color::paint(colour, color::BOLD, lead);
        if self.filter.is_empty() {
            line.push_str(&color::paint(colour, color::DIM, &ui::clip(self.words.hint, room)));
            return (line, start);
        }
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
        line.extend(tail.iter().rev());
        // Tab 會接上的字，淡淡寫在游標後面；沒有顏色時分不出哪些是打的，就只在按鍵說明裡提。
        // What Tab would add, dimmed after the cursor; without colour it would pass for typed text, so only the keys' line tells.
        if let Some(rest) = self.completion().filter(|_| colour) {
            line.push_str(&color::paint(true, color::DIM, &ui::clip(&rest, room.saturating_sub(used))));
        }
        (line, start.saturating_add(used))
    }

    /// 欄名那一行：跟列的欄位對齊，淡色；整欄都是空的不寫名字。/ The line of column names, aligned with the rows' columns and dim; a column that is empty in every row gets no name.
    fn header(&self, lead: usize, (name_w, cell_w): (usize, &[usize]), block: usize, colour: bool) -> String {
        let mut names = self.columns.iter();
        let mut text = format!("{}{}", pad("", lead), ui::clip(names.next().copied().unwrap_or_default(), name_w));
        let mut at = lead.saturating_add(name_w);
        for (i, (w, name)) in cell_w.iter().zip(names).enumerate() {
            at = at.saturating_add(GAP);
            let (some, right) = self.rows.iter().filter_map(|r| r.cells.get(i)).fold((false, false), |(some, right), c| (some || !c.text.is_empty(), right || c.right));
            let shown = if some { ui::clip(name, *w) } else { String::new() };
            let start = if right { at.saturating_add(w.saturating_sub(table::width(&shown))) } else { at };
            if !shown.is_empty() {
                text.push_str(&pad(&text, start));
                text.push_str(&shown);
            }
            at = at.saturating_add(*w);
        }
        color::paint(colour, color::DIM, &ui::clip(&text, block))
    }

    /// 一列。反白的那列整條上底色，補滿到 `block` 寬。/ One row. The highlighted one is a band of colour, filled up to `block`.
    fn row(&self, row: &Row, here: bool, tick: Tick, (name_w, cell_w): (usize, &[usize]), block: usize, paint: Paint) -> String {
        let colour = paint != Paint::Mono;
        let band = band(paint, self.basic);
        let base = if here { band } else if row.enabled { color::PLAIN } else { color::DIM };
        let on = |st: Style, t: &str| color::paint(colour, if here { band } else { st }, t);
        let mut text = on(
            base,
            match (here, tick) {
                (true, Tick::Mark(true)) => TICKED_HERE,
                (false, Tick::Mark(true)) => TICKED_THERE,
                (true, _) => POINTER,
                (false, _) => "  ",
            },
        );
        let mut used = table::width(POINTER);
        if let Tick::Box(on_) = tick {
            used = used.saturating_add(table::width(UNTICKED));
            match on_ {
                // 勾不了的列不畫格子：畫了像是可以勾。/ A row that can't be ticked gets no box: one would look as if it could.
                _ if !row.enabled => text.push_str(&on(base, &pad("", table::width(UNTICKED)))),
                true => text.push_str(&on(accent(paint, self.basic), TICKED)),
                false => text.push_str(&on(color::DIM, UNTICKED)),
            }
        }
        let name = ui::clip(&row.name, name_w);
        // 勾了的列名稱加粗：沒反白時也一眼看得出哪幾列勾了。/ A ticked row's name is bold: which rows are ticked shows at a glance, highlighted or not.
        let named = if matches!(tick, Tick::Box(true) | Tick::Mark(true)) { base.bold() } else { base };
        text.push_str(&self.marked(&name, named, colour));
        // 還沒寫出去的空白：後面沒東西就不寫。/ Blanks not written yet: dropped when nothing follows.
        let mut gap = pad(&name, name_w);
        used = used.saturating_add(table::width(&name));
        for (cell, w) in row.cells.iter().zip(cell_w) {
            let shown = ui::clip(&cell.text, *w);
            gap.push_str(&" ".repeat(GAP));
            let blank = pad(&shown, *w);
            if shown.is_empty() {
                gap.push_str(&blank);
                continue;
            }
            if cell.right {
                gap.push_str(&blank);
            }
            used = used.saturating_add(gap.len()).saturating_add(table::width(&shown));
            text.push_str(&on(base, &gap));
            text.push_str(&on(cell.style, &shown));
            gap = if cell.right { String::new() } else { blank };
        }
        if here && colour {
            text.push_str(&on(base, &" ".repeat(block.saturating_sub(used))));
        }
        text
    }

    /// 最後一行：現在按什麼有用。一直都有的在前面、不會因為別的出現而移動；放不下就先收緊、再從不必說的開始省。
    /// The last line: which keys do something now. The ones always there come first and don't move when others show up;
    /// without room it is set tighter, then loses what needs saying least.
    fn keys(&self, room: usize, range: Option<String>, pages: bool, colour: bool) -> String {
        // 勾了幾個寫在 Enter 後面：沒有標題的矮視窗也看得到。/ How many are ticked follows Enter, seen in a short window without a title too.
        let enter = match self.chosen().len() {
            0 => self.words.enter.to_string(),
            n => format!("{} {n}", self.words.enter),
        };
        // 沒有反白的列（對得上的都選不了）：移動與勾都沒得做；Enter 只在已經勾了東西時還有用。
        // No highlighted row (nothing that matches can be picked): nothing to move to or tick; Enter still does something only when rows are ticked already.
        // 說的那一個選不到的時候，還移得到別的列上。/ When the one that was meant can't be picked, there are others to move to.
        let here = self.at.is_some();
        let ticked = !self.chosen().is_empty();
        let refused = self.refused.and_then(|refused| match refused {
            Refused::Here(p) => self.shown.get(p).and_then(|i| self.rows.get(*i)).map(|r| tr!("{} can't be picked", ui::clip(&r.name, NAMED))),
            Refused::Elsewhere => Some(tr!("{} isn't in this list", ui::clip(self.filter.trim(), NAMED))),
        });
        let steady: Vec<(&str, &str)> = [(here || refused.is_some()).then_some(("↑↓", ts!("move"))), (here && self.ticks.is_some()).then_some(("Space", ts!("select"))), (here || ticked).then_some(("Enter", enter.as_str()))].into_iter().flatten().collect();
        let esc = [("Esc", self.esc)];
        let page = pages.then_some(("←→", ts!("page")));
        let tab = self.completion().map(|_| ("Tab", ts!("complete")));
        let all = (self.ticks.is_some() && (here || refused.is_some())).then_some(("^A", ts!("all")));
        let range = range.unwrap_or_default();
        // 提醒要先勾：放不下它與出口兩樣時，留出口。/ The reminder to tick first: when it and the way out don't both fit, the way out stays.
        let reminder = ts!("Select with Space first");
        let nudge = self.nudged && table::width(reminder).saturating_add(2).saturating_add(table::width("Esc ")).saturating_add(table::width(self.esc)) <= room;
        let (said, st) = if nudge {
            (reminder, color::WARN)
        } else if self.at.is_some() {
            (range.as_str(), color::DIM)
        } else if let Some(refused) = &refused {
            (refused.as_str(), color::WARN)
        } else if self.shown.is_empty() {
            ("", color::PLAIN)
        } else {
            (self.words.none_enabled, color::WARN)
        };
        // 留下 `from` 之後的固定按鍵，加上翻頁、補完、全選。/ The steady keys from `from` on, with the page, completion and all keys or without.
        let set = |from: usize, extra: &[Option<(&'static str, &'static str)>]| -> Vec<(&str, &str)> {
            let steady = steady.iter().skip(from);
            steady.chain(&esc).copied().chain(extra.iter().flatten().copied()).collect()
        };
        let wide = |keys: &[(&str, &str)], gap: usize| {
            let parts = keys.iter().map(|(k, v)| table::width(k).saturating_add(1).saturating_add(table::width(v))).chain((!said.is_empty()).then(|| table::width(said)));
            parts.fold(0, |sum: usize, w| sum.saturating_add(w).saturating_add(gap)).saturating_sub(gap)
        };
        let choices = [
            (set(0, &[page, tab, all]), 4),
            (set(0, &[page, tab, all]), 2),
            (set(0, &[page, tab]), 2),
            (set(0, &[tab]), 2),
            (set(0, &[]), 4),
            (set(0, &[]), 2),
            (set(1, &[]), 2),
            (set(2, &[]), 2),
            (set(3, &[]), 2),
        ];
        let (keys, gap) = choices.into_iter().find(|(k, g)| wide(k, *g) <= room).unwrap_or((Vec::new(), 2));
        let said = (!said.is_empty()).then(|| color::paint(colour, st, &ui::clip(said, room)));
        let keys = keys.iter().map(|(k, v)| format!("{k} {}", color::paint(colour, color::DIM, v)));
        said.into_iter().chain(keys).collect::<Vec<_>>().join(&" ".repeat(gap))
    }

    /// 名稱與每一欄的寬度。放不下就從最後一欄開始縮、再不行整欄不要；名稱後面的第一格切短了也留著，名稱最後才切。`named` = 欄名那一行有畫。
    /// 有畫欄名時，一欄的寬度是欄名與值裡寬的那個（跟 `telepy ls` 的表一樣，欄名不被值切短），但欄名不能讓任何一欄
    /// 因此不見或變窄：會的話就全部照值的寬度排，欄名自己切短（[`Self::header`]）。值是人要看的，欄名只是說明。最後一欄
    /// 是一段長長的話、本來就要切的，讓出幾格不算（[`TAIL_READS`]）。
    /// The widths of the name and of each column. Without room the last column shrinks, then goes; the first cell after
    /// the name stays, cut short, and the name is cut last. `named` = the line of column names is drawn. Then a column is as wide as the wider of its name and its
    /// values (as in the tables of `telepy ls`, a name is never cut to its values), unless that would cost a column
    /// or part of one: then all of them follow their values and the names are the ones cut ([`Self::header`]). The
    /// values are what the person came for; a name only explains them. A last column that is a long text and cut in
    /// any case may give up a few cells ([`TAIL_READS`]).
    fn widths(&self, inner: usize, named: bool) -> (usize, Vec<usize>) {
        let plain = self.widths_for(inner, false);
        if !named {
            return plain;
        }
        let wide = self.widths_for(inner, true);
        // 一欄都不能少，也沒有哪一欄因此變窄（最後一欄拿的是剩下的，前面的被欄名撐寬它就變短）。
        // Not a column fewer, and none narrower for it (the last one takes what is left, so wider ones before it cut it short).
        // 比自己最寬的值窄的，只會是排到的最後一欄。/ Only the last column that is laid out is ever narrower than its widest value.
        let gives = |i: usize, wide: usize, plain: usize| wide >= TAIL_READS && self.natural(i) > plain;
        let costs_nothing = wide.1.len() == plain.1.len() && wide.1.iter().zip(&plain.1).enumerate().all(|(i, (wide, plain))| wide >= plain || gives(i, *wide, *plain));
        if costs_nothing { wide } else { plain }
    }

    /// 這一欄最寬的值。/ The widest value of this column.
    fn natural(&self, i: usize) -> usize {
        self.rows.iter().filter_map(|r| r.cells.get(i)).map(|c| table::width(&c.text)).max().unwrap_or(0)
    }

    /// `titles` = 欄名算不算進寬度。/ `titles` = whether the column names count towards the widths.
    fn widths_for(&self, inner: usize, titles: bool) -> (usize, Vec<usize>) {
        // 整欄都空的還是 0。/ A column that is empty in every row stays at 0.
        let titled = |i: usize| self.columns.get(i).filter(|_| titles).map_or(0, |name| table::width(name));
        let name = self.rows.iter().map(|r| table::width(&r.name)).max().unwrap_or(0).max(titled(0)).min(inner);
        let count = self.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let mut left = inner.saturating_sub(name);
        let mut out = Vec::new();
        for i in 0..count {
            let natural = self.natural(i);
            let natural = if natural > 0 { natural.max(titled(i.saturating_add(1))) } else { natural };
            let room = left.saturating_sub(GAP);
            // 最後一格是長長的話；第一格是名稱之後最要緊的（編號後面是誰）。/ The last cell is a long text; the first is what counts most after the name (who it is, behind a number).
            let cut = i == 0 || i.saturating_add(1) == count;
            let w = if natural <= room { natural } else if cut && room >= TAIL_MIN { room } else { break };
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

}

/// 勾了的格子：柿子橘的字（跟反白那一列同一個顏色，是這張選單唯一的強調色）；只有 16 色的終端機就只加粗。
/// A ticked box: persimmon text (the colour of the highlighted row's band, the one accent of the menu); bold alone on a
/// terminal of sixteen colours.
pub(crate) fn accent(paint: Paint, basic: bool) -> Style {
    let [r, g, b] = mascot::color_of('S').unwrap_or([0xdc, 0x6a, 0x24]);
    match paint {
        Paint::Mono => Style::new(),
        _ if basic => Style::new().bold(),
        Paint::Ansi256 => Style::new().fg_color(Some(Color::Ansi256(Ansi256Color(mascot::ansi256([r, g, b]))))).bold(),
        _ => Style::new().fg_color(Some(Color::Rgb(RgbColor(r, g, b)))).bold(),
    }
}

/// 反白的那一列：Tapi 的柿子橘當底色（終端機只有 256 色就用最接近的）、深色的字，不管終端機是深是淺都讀得到。那一列
/// 自己指定字與底兩種顏色，不會跟使用者的配色撞在一起，也不代表什麼狀態，所以不守 `color.rs` 只用 16 色的規矩。
/// The highlighted row: dark text on Tapi's persimmon (the nearest of 256 colours when that is all there is), readable on
/// dark and light terminals alike. It sets both its colours, so it can't clash with the user's palette, and it stands for
/// no state: that exempts it from `color.rs`'s sixteen colours. The Linux console turns both into its own sixteen, dark on
/// dark: there (`basic`) it is reverse video. （Linux 主控台會把這兩色換成自己 16 色裡最近的，變成暗底暗字，所以用反相。）
pub(crate) fn band(paint: Paint, basic: bool) -> Style {
    const INK: [u8; 3] = [0x1a, 0x14, 0x10];
    let under = mascot::color_of('S').unwrap_or([0xdc, 0x6a, 0x24]);
    let of = |[r, g, b]: [u8; 3]| match paint {
        Paint::Ansi256 => Color::Ansi256(Ansi256Color(mascot::ansi256([r, g, b]))),
        _ => Color::Rgb(RgbColor(r, g, b)),
    };
    match paint {
        Paint::Mono => Style::new(),
        _ if basic => Style::new().invert().bold(),
        _ => Style::new().fg_color(Some(of(INK))).bg_color(Some(of(under))).bold(),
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
        KeyCode::PageUp | KeyCode::Left => Key::PageUp,
        KeyCode::PageDown | KeyCode::Right => Key::PageDown,
        KeyCode::Tab => Key::Complete,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Back,
        KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
            'c' | 'd' | 'g' => Key::Cancel,
            'p' => Key::Up,
            'n' => Key::Down,
            'u' => Key::Clear,
            'a' => Key::All,
            'h' => Key::Backspace,
            'j' | 'm' => Key::Enter,
            _ => return None,
        },
        KeyCode::Char(c) => Key::Char(c),
        _ => return None,
    })
}

// ---------------------------------------------------------------- 終端機 / the terminal

/// 這次執行有沒有出現過選單。/ Whether a menu came up in this run.
static ASKED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 這次執行有沒有出現過選單：之後問的問題（「要繼續嗎？」）據此不把先前按的鍵當回答。
/// Whether a menu came up in this run: a question asked afterwards ("Continue?") then takes no key pressed earlier for its answer.
pub fn came_up() -> bool {
    ASKED_ONCE.load(std::sync::atomic::Ordering::Relaxed)
}

/// 取消了：不印錯誤，結束碼 130（跟 Ctrl+C 一樣）。/ Cancelled: no error is printed, exit 130 (like Ctrl+C).
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// 在 [`List::esc`] 的清單按了 Esc：不是取消，呼叫的人知道要回哪裡。/ Esc in a list of [`List::esc`]: not a cancel; the caller knows where it leads.
#[derive(Debug)]
pub struct Back;

impl std::fmt::Display for Back {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("back")
    }
}

impl std::error::Error for Back {}

/// 現在能不能跳出選單：真的有人在終端機前面（三條都是終端機：`telepy ssh | tee log`、`x=$(telepy status)` 都不算），
/// 沒有要給腳本的格式（`--plain`、`--json`），不在 CI，終端機吃得下游標控制碼。`--plain` 要先 `ui::set_plain`。
/// Whether a menu may come up now: someone is at the terminal (all three streams are one: neither `telepy ssh | tee log`
/// nor `x=$(telepy status)` counts), no script format was asked for (`--plain`, `--json`), this isn't CI, and the
/// terminal takes cursor codes. `ui::set_plain` comes first.
pub fn may_ask(json: bool) -> bool {
    let ci = std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    !json && !ci && !ui::forced_plain() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && std::io::stderr().is_terminal() && color::escapes(Stream::Err)
}

/// 換到另一個畫面；不自動換行，某個字比我們算的寬（有些字型把 `●` 畫成兩格）也只是切掉，不會把下面的列擠歪。
/// To the other screen, without wrapping: a character wider than we count (`●` takes two cells in some fonts) is cut
/// off instead of pushing the rows below out of place.
const OPEN: &str = "\x1b[?1049h\x1b[?7l";
/// 擦掉選單（在另一個畫面上）；沒有另一個畫面的終端機靠它清乾淨。/ Wipe the menu, on the other screen; a terminal without one is left clean by it.
const WIPE: &str = "\x1b[H\x1b[J";
/// 回到原本的畫面。/ Back to the screen that was there.
const CLOSE: &str = "\x1b[?7h\x1b[?1049l\x1b[?25h";

/// 沒有另一個畫面、`OPEN` 會被當作沒看到的終端機：Linux 主控台、GNU screen（預設關著）。那裡先把畫面上的字往上捲進捲動
/// 紀錄，不直接擦掉。（tmux 也叫 `screen-…`，它有另一個畫面，多捲幾行沒有影響。）
/// Terminals without another screen, which ignore `OPEN`: the Linux console and GNU screen (off by default). There the
/// text on screen is scrolled up into the history first, not wiped. (tmux is called `screen-…` too; it has the other
/// screen, where scrolling changes nothing.)
fn one_screen(term: Option<&str>) -> bool {
    term.is_some_and(|t| t == "linux" || t.starts_with("linux-") || t == "screen" || t.starts_with("screen-") || t.starts_with("screen."))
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

/// 選單的畫面：0 沒開、1 正在開或關、2 開著。只有 2 能擦：其他時候擦掉的可能是原本的畫面。
/// The menu's screen: 0 not up, 1 opening or closing, 2 up. Only 2 may be wiped: at any other time it could be the screen that was there.
#[cfg(unix)]
static SHOWN: AtomicU8 = AtomicU8::new(0);

fn shown(state: u8) {
    #[cfg(unix)]
    SHOWN.store(state, Ordering::Relaxed);
    #[cfg(not(unix))]
    let _ = state;
}

/// 只用訊號處理裡可以用的呼叫。/ Only calls that are safe in a signal handler.
#[cfg(unix)]
extern "C" fn put_back(sig: libc::c_int) {
    // SAFETY: tcsetattr, write, signal and raise are async-signal-safe; `COOKED` is written once, before this is installed.
    unsafe {
        if let Some(t) = COOKED.get() {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, t);
        }
        // 拿走這件事：清到一半又來一個訊號時，後面那個不會再擦，那時可能已經回到原本的畫面。
        // Claimed: a second signal arriving halfway doesn't wipe again, by when it may be the screen that was there.
        let state = SHOWN.swap(0, Ordering::Relaxed);
        if state == 2 {
            libc::write(libc::STDERR_FILENO, WIPE.as_ptr().cast(), WIPE.len());
        }
        if state > 0 {
            libc::write(libc::STDERR_FILENO, CLOSE.as_ptr().cast(), CLOSE.len());
        }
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
        Ok(raw)
    }
}

/// 清單還在讀的時候打進來的位元組裡，最前面那段看得見的字：到第一個控制字元（Enter、Esc 與方向鍵的開頭、Tab、
/// Ctrl+…、DEL）或不是 UTF-8 的地方為止。後面的都是打給一張沒人看過的清單的，不算。
/// Of the bytes typed while the list was loading, the visible text in front: up to the first control character (Enter,
/// the Esc that also begins an arrow key, Tab, Ctrl+…, DEL) or the first byte that is not UTF-8. What follows was meant
/// for a list nobody had seen, and does not count.
#[cfg(any(unix, test))]
fn leading_text(bytes: &[u8]) -> &str {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => bytes.get(..e.valid_up_to()).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or_default(),
    };
    let end = text.char_indices().find(|(_, c)| c.is_control()).map_or(text.len(), |(at, _)| at);
    text.get(..end).unwrap_or_default()
}

/// 一次最多看這麼多位元組的預打字（名稱沒有這麼長；再多的照樣丟掉）。/ At most this many bytes of typing ahead are
/// looked at (no name is that long; the rest is thrown away all the same).
#[cfg(unix)]
const AHEAD_MAX: usize = 1024;

/// 這麼多就是貼上的，沒有人打字這麼快。/ This much was pasted: nobody types that fast.
#[cfg(unix)]
const PASTED: usize = 512;

/// 有人先打了東西時，讀完再等（沒有新的之後多久, 全部最多多久）才算完；`came` = 到目前為止來了幾個位元組。接著打的字
/// （還在打名稱）一起收進來。貼上的（[`PASTED`]）等久一點：核心的佇列放不下的部分（macOS 是 1024 個位元組）要等前面的被
/// 讀走、貼的那個程式又輪到時才進得來，電腦忙的時候不只 30 毫秒；那些也要在選單出來之前丟掉，不然裡面的 Enter 會選到
/// 沒人看過的一列。沒人先打東西就不等，平常開選單不多花時間。
/// When something was typed ahead, how long to wait before it counts as all of it: (since the last of it, altogether);
/// `came` = how many bytes came so far. What is typed right after (a name still being typed) is taken along. A paste
/// ([`PASTED`]) gets longer: what does not fit the kernel's queue (1024 bytes on macOS) only gets in once what was there
/// is read and the program that pastes has its turn again, more than 30 ms later on a busy computer. That has to be
/// thrown away before the menu is up as well, or an Enter in it picks a row nobody has seen. With nothing typed ahead
/// there is no wait, so a menu opens no later than before.
#[cfg(unix)]
fn settle(came: usize) -> (std::time::Duration, std::time::Duration) {
    let ms = std::time::Duration::from_millis;
    if came < PASTED { (ms(30), ms(300)) } else { (ms(250), ms(1500)) }
}

/// 核心的佇列裡等著幾個位元組；問不到就是 0。/ How many bytes wait in the kernel's queue; 0 when it cannot be asked.
#[cfg(unix)]
fn waiting() -> usize {
    let mut n: libc::c_int = 0;
    // SAFETY: a plain call on this process's own stdin, with a valid pointer to an int.
    if unsafe { libc::ioctl(libc::STDIN_FILENO, libc::FIONREAD as _, &mut n) } == 0 { usize::try_from(n).unwrap_or(0) } else { 0 }
}

/// 這些位元組到最後都還是看得見的字嗎（最後一個字只來了一半不算斷）：是的話後面來的還可以接上去。
/// Whether these bytes are visible text to their end (a last character that only half arrived is no break): then what
/// comes next may still be added.
#[cfg(any(unix, test))]
fn still_text(bytes: &[u8]) -> bool {
    let whole = match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => return false,
    };
    leading_text(bytes).len() == whole
}

/// 清單還在讀的時候打的東西：回 (最前面那段看得見的字, 有沒有打任何東西)。終端機的佇列在這之後是空的。
/// 直接問核心佇列裡有多少、讀那麼多（總共最多 [`AHEAD_MAX`]），不經 crossterm：它一次只讀 1024 個位元組，遇到某些
/// 回報就說沒有了，留在後面的 Enter 會在選單出來後才生效，選到沒人看過的清單裡的一列。讀到的還都是字時，接著來的
/// 繼續收（[`settle`]）；一旦出現不算數的（Enter、方向鍵…）或滿了，之後來的全部丟掉。
/// Windows 一個都不留：主控台的輸入是一筆筆紀錄，不是位元組，那裡照舊整個清掉。
/// What was typed while the list was loading: (the visible text in front of it, whether anything was typed at all).
/// The terminal's queue is empty afterwards. The kernel's queue is asked how much it holds and that much is read
/// ([`AHEAD_MAX`] in all), without crossterm: it reads 1024 bytes at a time and says "nothing" at some reports, and an
/// Enter left behind would take effect once the menu was up, picking a row of a list nobody had seen. While all that
/// was read is text, what comes next is taken too ([`settle`]); once something that does not count turned up (Enter,
/// an arrow…) or the room is used up, everything after it is thrown away. Windows keeps none: a console's input is
/// records, not bytes, so there the whole input is thrown away as before.
fn typed_before() -> Result<(String, bool)> {
    #[cfg(unix)]
    {
        let mut buf = [0u8; AHEAD_MAX];
        let (mut got, mut came, mut typed) = (0usize, 0usize, false);
        // 只有 stdin 真的是終端機才讀：不是的話這裡會吃掉別人的資料（`may_ask` 已經看過，這是第二道）。
        // Only when stdin really is a terminal: otherwise this would eat somebody's data (`may_ask` looked already; this is the second look).
        if std::io::stdin().is_terminal() && waiting() > 0 {
            typed = true;
            // 還收得下嗎：到目前為止都是字，而且還有位置。/ Whether more may be added: text so far, and room left.
            let more_fits = |buf: &[u8], got: usize| got < buf.len() && still_text(buf.get(..got).unwrap_or_default());
            let (start, mut quiet) = (std::time::Instant::now(), std::time::Instant::now());
            while quiet.elapsed() < settle(came).0 && start.elapsed() < settle(came).1 {
                let n = waiting();
                if n == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                }
                quiet = std::time::Instant::now();
                came = came.saturating_add(n);
                if !more_fits(&buf, got) {
                    forget_queued();
                    continue;
                }
                let room = buf.get_mut(got..).unwrap_or_default();
                // SAFETY: `read` gets a buffer and its length, and is asked for no more than the queue holds, so it does not wait.
                let more = unsafe { libc::read(libc::STDIN_FILENO, room.as_mut_ptr().cast(), n.min(room.len())) };
                match usize::try_from(more) {
                    Ok(more) if more > 0 => got = got.saturating_add(more),
                    _ => break,
                }
            }
            // 出現過不算數的鍵（或滿了）：之後到的也丟。都還是字的話什麼都不丟：這之後才到的留在佇列裡，選單照打的
            // 順序讀到（這裡再清一次的話，剛好這幾毫秒到的那個字就不見了）。
            // Something that does not count turned up (or the room is used up): what came after goes too. While it is
            // all text nothing is thrown away: what arrives from now on stays queued and the menu reads it in the order
            // typed (another flush here would lose the very letter that arrived in these few milliseconds).
            if !more_fits(&buf, got) {
                forget_queued();
            }
        }
        Ok((leading_text(buf.get(..got).unwrap_or_default()).to_string(), typed))
    }
    #[cfg(not(unix))]
    {
        forget_typed()?;
        Ok((String::new(), false))
    }
}

/// 終端機裡還沒人讀的丟掉（只有這個；crossterm 已經讀進去的是 [`forget_typed`] 的事，每張選單關掉時做）。哪一條執行緒都能叫。
/// Throw away what waits unread in the terminal (only that; what crossterm has already read is [`forget_typed`]'s
/// business, done when each menu closes). Any thread may call it.
pub(crate) fn forget_queued() {
    #[cfg(unix)]
    // SAFETY: a plain call on this process's own stdin.
    unsafe {
        libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
    }
    // SAFETY: plain calls on this process's own standard input handle.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{FlushConsoleInputBuffer, GetStdHandle, STD_INPUT_HANDLE};
        FlushConsoleInputBuffer(GetStdHandle(STD_INPUT_HANDLE));
    }
}

/// 終端機在清單還在讀的時候自己把打的東西印在原本的畫面上；有打的話把游標那一行擦掉，選完印的那一行才不會接在它
/// 後面。那一行只會是那些字（或它們最後一次換行之後的部分）：選單之前印的東西都以換行結尾，「Reading…」的轉圈自己
/// 也是這樣擦這一行的。
/// The terminal itself printed what was typed while the list was loading on the screen that was there; when anything
/// was typed, the cursor's line is erased, so the line printed after the pick does not follow it. That line holds
/// nothing else (those characters, or what came after their last line break): everything printed before a menu ends
/// with a line break, and the "Reading…" spinner erases this same line the same way.
fn wipe_echo(typed: bool) -> &'static str {
    if typed { "\r\x1b[K" } else { "" }
}

/// 把已經按了、還沒人讀的鍵丟掉。/ Throw away the keys that were pressed and not read yet.
pub(crate) fn forget_typed() -> Result<()> {
    // Windows 上一定要這樣清：`poll(0)` 遇到放開按鍵之類的紀錄就說沒有了，後面的 Enter 還在。
    // On Windows there is no way without it: `poll(0)` says "nothing" at a record such as a key's release while an Enter waits behind it.
    forget_queued();
    // 一次「沒有」不算數：crossterm 遇到不是給我們的回報（游標位置，有些終端機的 Shift+F3 讀起來就是）會先說沒有，
    // 排在它後面、已經讀進來的 Enter 還在。連續幾次都沒有才是真的沒有。
    // One "nothing" does not settle it: at a report that is not for us (a cursor position, which is what Shift+F3 reads
    // as in some terminals) crossterm says "nothing" first, and an Enter it has already read waits behind it. Nothing
    // several times in a row is nothing.
    let mut nothing: u8 = 0;
    while nothing < QUIET_POLLS {
        if event::poll(std::time::Duration::ZERO)? {
            let _ = event::read()?;
            nothing = 0;
        } else {
            nothing = nothing.saturating_add(1);
        }
    }
    Ok(())
}

/// [`forget_typed`] 連續幾次問不到東西才算清完。/ How many times in a row [`forget_typed`] must find nothing.
const QUIET_POLLS: u8 = 16;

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

/// 選單開著的期間看著終端機還在不在；丟掉它就不看了。/ Watches whether the terminal is still there while a menu is up; dropping it ends the watch.
pub(crate) struct Watching(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for Watching {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 多久看一次終端機還在不在。/ How often the terminal is looked at.
#[cfg(unix)]
const GONE_EVERY: std::time::Duration = std::time::Duration::from_millis(200);

/// 終端機掛斷了沒（視窗關了、連線斷了）。問「讀得到嗎」才看得出來：macOS 在什麼都不問時不會說掛斷，屬性照樣讀得到，
/// 等著的位元組數也只是 0。
/// Whether the terminal hung up (its window closed, its connection dropped). Only asking "is there something to read"
/// shows it: macOS reports no hangup when nothing is asked for, its attributes still read, and the count of bytes
/// waiting is just 0.
#[cfg(unix)]
fn hung_up() -> bool {
    let mut fd = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
    // SAFETY: one valid `pollfd`, and no waiting.
    let ready = unsafe { libc::poll(&mut fd, 1, 0) };
    // 只認掛斷：macOS 上 `< /dev/tty` 開的 stdin 問了就是 NVAL（那個裝置不能這樣問），終端機明明好好的。
    // Only a hangup counts: on macOS a stdin opened with `< /dev/tty` answers NVAL whenever asked (that device cannot be polled), with the terminal alive and well.
    ready > 0 && fd.revents & libc::POLLHUP != 0
}

/// 選單開著時終端機沒了：像收到 HUP 一樣結束。平常 HUP 會來（shell 把它轉給前景的程式），但只有工作階段的頭收得到；
/// 它接住不理、或不轉送時（一支 `trap` 了 HUP 的腳本、某些包裝），這個程式只會讀到「結束」，而 crossterm 遇到這個不會
/// 回來：它在自己的迴圈裡一直重讀，佔滿一顆 CPU，直到有人把它殺掉。所以另外一條執行緒看著，不靠等按鍵的那一條。
/// The terminal went away while a menu was up: end as if the HUP had come. It usually does (a shell passes it on to its
/// foreground program), but only the session's leader is sent it; when that one catches it or passes nothing on (a
/// script that traps HUP, some wrappers), this program only reads "end of file", and crossterm never comes back from
/// that: it rereads in a loop of its own, at a full CPU core, until someone kills the process. Hence a thread of its
/// own that watches, apart from the one waiting for keys.
pub(crate) fn watch_terminal() -> Watching {
    let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    #[cfg(unix)]
    {
        let still = open.clone();
        let look = move || {
            while still.load(std::sync::atomic::Ordering::Relaxed) {
                if hung_up() {
                    gone();
                }
                std::thread::sleep(GONE_EVERY);
            }
        };
        // 開不成執行緒就沒人看著：跟以前一樣。/ Without the thread nobody watches: as it was before.
        let _ = std::thread::Builder::new().name("terminal".into()).spawn(look);
    }
    Watching(open)
}

/// [`gone`] 送了 HUP 之後多久還沒結束就自己結束（不該發生；測試靠這段時間分辨是不是走了 HUP 那條路）。
/// How long after [`gone`] sent the HUP the process ends itself if it is still there (it should not be; the test tells
/// the HUP's path from this one by that time).
#[cfg(unix)]
const GONE_LAST_RESORT: std::time::Duration = std::time::Duration::from_secs(3);

/// 終端機沒了：給自己一個 HUP，走的就是 HUP 真的傳到時那條路（[`put_back`]：模式還原、畫面關掉、照 HUP 結束，
/// shell 看到 129）。那個處理在選單開著時一定裝著；萬一沒有結束，自己結束。
/// The terminal is gone: send ourselves the HUP, which is the very path of a HUP that did arrive ([`put_back`]: the mode
/// back, the screen closed, the end by HUP, 129 in a shell). That handler is in place for as long as a menu is up;
/// should the process still be there afterwards, it ends itself.
#[cfg(unix)]
fn gone() -> ! {
    crate::api::let_renewal_finish();
    // SAFETY: a signal to this very process.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGHUP);
    }
    std::thread::sleep(GONE_LAST_RESORT);
    std::process::exit(129)
}

/// 終端機幾欄、幾行。/ The terminal's columns and lines.
fn size() -> (usize, usize) {
    crossterm::terminal::size().map(|(w, h)| (usize::from(w), usize::from(h))).ok().filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((80, 24))
}

/// 列出來讓人選；回傳選了第幾列（`rows` 的順序）。取消 = [`Cancelled`]。先問 [`may_ask`]。
/// List the rows and let the person pick; returns the row's place in `rows`. Cancelling = [`Cancelled`]. Ask [`may_ask`] first.
pub fn pick(words: Words, rows: Vec<Row>) -> Result<usize> {
    match show(List::new(words, rows))? {
        (Step::Picked(at), _) => Ok(at),
        _ => Err(Cancelled.into()),
    }
}

/// 同 [`pick`]，用一份已經設定好的清單（[`List::ranked`]、[`List::headed`]、[`List::esc`]）。
/// Like [`pick`], with a list that was set up already ([`List::ranked`], [`List::headed`], [`List::esc`]).
pub fn pick_from(list: List) -> Result<usize> {
    match show(list)? {
        (Step::Picked(at), _) => Ok(at),
        (Step::Back, _) => Err(Back.into()),
        _ => Err(Cancelled.into()),
    }
}

/// 同 [`pick`]，但可以選好幾列（空白鍵勾、Enter 送出）；回傳勾的那幾列，至少一列。
/// Like [`pick`], but several rows can be picked (Space ticks, Enter takes them); returns the ticked rows, at least one.
pub fn pick_several(words: Words, rows: Vec<Row>) -> Result<Vec<usize>> {
    match show(List::new(words, rows).several())? {
        (Step::Chose, list) => Ok(list.chosen()),
        _ => Err(Cancelled.into()),
    }
}

/// 另一個畫面上的一頁東西：畫成一格（[`Frame`]），按鍵改變它，到它說要離開為止。清單（[`List`]）是其中一種；
/// 一頁不只一張清單的（`telepy examples`：清單 ↔ 一個範例）自己實作它，中間不必回到原本的畫面再過來。
/// Something shown on the other screen: drawn as a [`Frame`], changed by keys, until it says it is done. A [`List`] is
/// one; what is more than a single list (`telepy examples`: the list ↔ one example) implements it itself, without
/// going back to the screen that was there in between.
pub trait Screen {
    /// 離開時帶走的東西。/ What it leaves with.
    type Out;
    /// 它畫出來之前已經打的字（[`leading_text`]）；預設不管。/ The text typed before it was drawn ([`leading_text`]); ignored by default.
    fn typed_before(&mut self, _text: &str) {}
    /// 這個大小的畫面。/ The frame for a window of this size.
    fn draw(&mut self, cols: usize, lines: usize, look: Look) -> Frame;
    /// 一個鍵；`Some` = 離開。/ A key; `Some` = leave.
    fn key(&mut self, key: Key) -> Option<Self::Out>;
}

/// 怎麼上色：幾種顏色，以及終端機是不是只有 16 色（反白用反相）。
/// How to colour: how many colours, and whether the terminal has 16 only (the highlight is reverse video).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub paint: Paint,
    pub basic: bool,
}

/// 一行不比 `room` 寬：太長就切掉、補上 `…`，顏色留著（顏色碼不佔格子）。
/// A line no wider than `room`: cut when it is longer, with `…` at the end and its colours kept (colour codes take no
/// cells).
pub(crate) fn fit(line: String, room: usize) -> String {
    if table::width(&crate::tapi::strip_ansi(&line)) <= room {
        return line;
    }
    let keep = room.saturating_sub(1);
    let (mut out, mut used, mut coloured) = (String::new(), 0usize, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // 一個顏色碼：到第一個字母為止。/ One colour code: up to its first letter.
            coloured = true;
            out.push(c);
            for e in chars.by_ref() {
                out.push(e);
                if e.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let wide = table::width(c.encode_utf8(&mut [0; 4]));
        if used.saturating_add(wide) > keep {
            break;
        }
        used = used.saturating_add(wide);
        out.push(c);
    }
    if room > 0 {
        out.push('…');
    }
    if coloured {
        out.push_str("\u{1b}[0m");
    }
    out
}

impl Screen for List {
    type Out = Step;

    fn typed_before(&mut self, text: &str) {
        self.typed_ahead(text);
    }

    fn draw(&mut self, cols: usize, lines: usize, look: Look) -> Frame {
        self.basic = look.basic;
        self.frame(cols, lines, look.paint)
    }

    fn key(&mut self, key: Key) -> Option<Step> {
        Some(self.press(key)).filter(|step| *step != Step::Stay)
    }
}

/// 把清單畫出來，到選好或取消為止；回傳最後那一步。/ Show the list until something is picked or it is cancelled; returns that last step.
fn show(mut list: List) -> Result<(Step, List)> {
    let step = run(&mut list)?;
    Ok((step, list))
}

/// 在另一個畫面上顯示，到它說要離開為止。先問 [`may_ask`]。/ Show it on the other screen until it says it is done. Ask [`may_ask`] first.
pub fn run<S: Screen>(screen: &mut S) -> Result<S::Out> {
    crate::ui::quiet();
    ASKED_ONCE.store(true, std::sync::atomic::Ordering::Relaxed);
    let paint = crate::tapi::choose(true, true, color::enabled(Stream::Err), |k| std::env::var(k).ok()).unwrap_or(Paint::Mono);
    let term = std::env::var("TERM").ok();
    let look = Look { paint, basic: term.as_deref().is_some_and(|t| t.starts_with("linux")) };
    let raw = Raw::on()?;
    // 清單還在讀的時候打的字是篩選的字，Enter 之類的不算（連按兩下 Enter 不會選到第一台）。
    // What was typed while the list was loading is the filter; Enter and the like don't count (a double Enter must not pick the first device).
    let watching = watch_terminal();
    let (before, typed) = typed_before()?;
    screen.typed_before(&before);
    let echo = wipe_echo(typed);
    let lines = size().1;
    let scroll = if one_screen(term.as_deref()) { format!("\x1b[{lines};1H{}", "\n".repeat(lines)) } else { String::new() };
    shown(1);
    // 沒開成就不擦：那還是原本的畫面。/ Not opened, not wiped: it is still the screen that was there.
    let (out, closed) = match put(&format!("{echo}{OPEN}{scroll}\x1b[H\x1b[2J")) {
        Ok(()) => {
            shown(2);
            let out = ask(screen, look);
            shown(1);
            // 不管怎麼離開都回到原本的畫面。/ However it ended, back to the screen that was there.
            (out, put(&format!("{WIPE}{CLOSE}")))
        }
        Err(e) => (Err(e.into()), put(CLOSE)),
    };
    shown(0);
    // 選的那一刻已經排在後面的鍵也丟掉（貼上的字、慢的連線擠在一起送來的）：那是打給選單的，不是給接下來的東西。
    // 之後才按的鍵這裡管不到；之後問的問題自己在讀之前再丟一次（`uninstall_cmd::ask`）。
    // Keys already queued behind the pick go too (a paste, a slow connection delivering them in one piece): they were
    // meant for the menu, not for what comes next. Keys pressed later are out of reach here; a question asked afterwards
    // forgets again itself before it reads (`uninstall_cmd::ask`).
    let _ = forget_typed();
    drop(watching);
    drop(raw);
    let out = out?;
    closed?;
    Ok(out)
}

fn ask<S: Screen>(screen: &mut S, look: Look) -> Result<S::Out> {
    // crossterm 第一次問事件時才開始聽 SIGWINCH：先問一次再量大小，不然第一個畫面還在畫的時候改了視窗，要等到按了鍵才會重畫。
    // 這時已經按了的鍵留在它的佇列裡，下面照樣讀得到。
    // crossterm only listens for SIGWINCH from the first time it is asked for an event: ask before the size is read, or a
    // window changed while the first frame is being drawn would stay wrong until a key is pressed. A key that is already
    // there stays in its queue and is read below all the same.
    let _ = event::poll(std::time::Duration::ZERO)?;
    loop {
        let (cols, lines) = size();
        put(&drawn(&screen.draw(cols, lines, look)))?;
        let out = match event::read()? {
            Event::Key(k) => key_of(k).and_then(|k| screen.key(k)),
            _ => None,
        };
        if let Some(out) = out {
            return Ok(out);
        }
    }
}

/// 一格畫面的控制碼：每一行都用絕對位置，不管視窗縮放後終端機把舊的字搬到哪裡；游標最後停在打字的地方（輸入法的候選字
/// 窗跟著它）。/ A frame as control codes: every line goes to an absolute place, wherever the terminal moved the old text on
/// a resize; the cursor ends up where typing goes (an input method's window follows it).
fn drawn(frame: &Frame) -> String {
    let mut s = String::from("\x1b[?25l");
    for (i, line) in frame.lines.iter().enumerate() {
        s.push_str(&format!("\x1b[{};1H{line}\x1b[K", i.saturating_add(1)));
    }
    let (row, cell) = frame.cursor;
    s.push_str(&format!("\x1b[J\x1b[{};{}H", row.saturating_add(1), cell.saturating_add(1)));
    if !frame.hidden {
        s.push_str("\x1b[?25h");
    }
    s
}

/// 一次寫完（中途不閃）。/ Written in one go (no flicker).
fn put(s: &str) -> std::io::Result<()> {
    let mut err = std::io::stderr().lock();
    err.write_all(s.as_bytes())?;
    err.flush()
}

/// 測試用：在這張選單上打這幾個字再按 Enter，拿到的是第幾列；None = 什麼都沒選。/ For tests: which row typing this in the menu and pressing Enter takes; None = nothing is picked.
#[cfg(test)]
pub(crate) fn taken(mut list: List, typed: &str) -> Option<usize> {
    assert!(!typed.contains(char::is_control));
    for c in typed.chars() {
        list.press(Key::Char(c));
    }
    match list.press(Key::Enter) {
        Step::Picked(at) => Some(at),
        _ => None,
    }
}

/// 測試用：打這些名稱的時候，打字的地方會出現的每一段字：每一段開頭，大小寫換過的，前後有空白的。選單說的是誰，要拿它們一個一個跟指令對。
/// For tests: every text that typing these names brings up where one types: each beginning of them, in other cases, with blanks around. What a menu takes for each of them has to be held against the command.
#[cfg(test)]
pub(crate) fn every_text<S: AsRef<str>>(names: &[S]) -> std::collections::BTreeSet<String> {
    let begun = names.iter().flat_map(|name| (1..=name.as_ref().chars().count()).map(|n| name.as_ref().chars().take(n).collect::<String>()));
    begun.flat_map(|text| [text.to_lowercase(), text.to_uppercase(), format!(" {text} "), text]).filter(|text| !text.trim().is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::noun;

    fn words() -> Words {
        Words { title: "Choose a device for ssh".into(), hint: "type a name or a label", enter: "connect", noun: noun::DEVICE, none_enabled: "Only offline devices match" }
    }

    fn row(name: &str, health: &str, more: &str, label: &str) -> Row {
        let cell = |text: &str, style, right| Cell { text: text.into(), style, right };
        Row { name: name.into(), cells: vec![cell(health, color::health(health), false), cell(more, color::DIM, true), cell(label, color::DIM, false)], words: vec![label.into()], enabled: health == "online", ..Row::default() }
    }

    fn list() -> List {
        List::new(words(), vec![row("natlee-rpi5", "online", "8 ms", "home"), row("hd-dev", "online", "24 ms", "office"), row("機房-東京", "online", "31 ms", "env=prod"), row("rpi-old", "offline", "3d ago", "home")])
    }

    fn text(l: &mut List, cols: usize, lines: usize) -> Vec<String> {
        l.frame(cols, lines, Paint::Mono).lines
    }

    /// 反白的那一列。/ The highlighted row.
    fn chosen(lines: &[String]) -> &str {
        lines.iter().find_map(|l| l.trim_start().strip_prefix(POINTER)).unwrap_or("")
    }

    fn typed(l: &mut List, s: &str) {
        s.chars().for_each(|c| assert_eq!(l.press(Key::Char(c)), Step::Stay));
    }

    #[test]
    fn it_is_laid_out_for_the_height_of_the_window() {
        let title = format!("  Choose a device for ssh{}4 devices", " ".repeat(60 - 23 - 9));
        let rows = [
            format!("  {POINTER}natlee-rpi5  online     8 ms  home"),
            "    hd-dev       online    24 ms  office".into(),
            "    機房-東京    online    31 ms  env=prod".into(),
            "    rpi-old      offline  3d ago  home".into(),
        ];
        let (filter, keys) = ("  › type a name or a label".to_string(), "  ↑↓ move    Enter connect    Esc cancel".to_string());
        let airy: Vec<String> = [String::new(), title.clone(), String::new(), filter.clone(), String::new()].into_iter().chain(rows.clone()).chain([String::new(), keys.clone()]).collect();
        assert_eq!(text(&mut list(), 80, 24), airy);
        assert_eq!(list().frame(80, 24, Paint::Mono).cursor, (3, 4), "where typing goes");
        let titled: Vec<String> = [title, filter.clone()].into_iter().chain(rows.clone()).chain([keys.clone()]).collect();
        assert_eq!(text(&mut list(), 80, 10), titled);
        let short: Vec<String> = [filter.clone()].into_iter().chain(rows[..3].to_vec()).chain([format!("{}    ←→ page", keys.replacen("  ", "  1-3 of 4    ", 1))]).collect();
        assert_eq!(text(&mut list(), 80, 5), short);
        assert_eq!(text(&mut list(), 80, 2), [filter, rows[0].clone()]);
        // 很寬的視窗不會把數量拉到最右邊。/ A very wide window doesn't pull the count to its far edge.
        assert_eq!(text(&mut list(), 300, 24), airy);
        // 標題比清單寬：放得下就整個寫出來，數量在它右邊，篩選時不會擠掉；放不下就從前面省。
        // A title wider than the list: in full where there is room, with the count to its right, which typing doesn't push out; without room its front goes.
        let long = "telepy share add › nas › somebody.with.a.long.name (somebody@example.com)";
        for (cols, typing, want) in [(120, "", format!("  {long}       4 devices")), (120, "natlee", format!("  {long}  1 of 4 devices")), (80, "", format!("  {long}")), (60, "", "  … › somebody.with.a.long.name (somebody@example.com)".to_string())] {
            let mut l = list();
            l.words.title = long.into();
            typed(&mut l, typing);
            assert_eq!(text(&mut l, cols, 24)[1], want, "{cols} {typing}");
        }
        // 可以選好幾個的：勾了幾個也放得下，勾第一個時數量不會不見。/ Where several can be picked, how many are ticked fits too: the count doesn't go when the first is ticked.
        let mut l = list().ticked(&[0]);
        l.words.title = long.into();
        assert_eq!(text(&mut l, 120, 24)[1], format!("  {long}       4 devices, 1 selected"));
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
            ("Tab finishes the name, and Enter picks it", &[Char('H'), Complete, Enter], Step::Picked(1)),
            ("Tab with nothing typed, or nothing it begins, changes nothing", &[Complete, Char('d'), Char('e'), Char('v'), Complete, Enter], Step::Picked(1)),
            ("cancel", &[Char('d'), Cancel], Step::Cancelled),
            ("Esc cancels too, where it leads nowhere else", &[Char('d'), Back], Step::Cancelled),
        ];
        for (what, keys, want) in cases {
            let mut l = list();
            text(&mut l, 80, 24);
            let got = keys.iter().map(|k| l.press(*k)).last().unwrap();
            assert_eq!(got, *want, "{what}");
        }
    }

    #[test]
    fn it_says_what_the_filter_left_and_which_keys_do_something() {
        for (filter, count, said, keys) in [
            ("dev", "1 of 4 devices", "hd-dev", "  ↑↓ move    Enter connect    Esc cancel"),
            ("zz", "0 of 4 devices", "    Nothing matches", "  Esc cancel"),
            ("old", "1 of 4 devices", "    rpi-old", "  Only offline devices match    Esc cancel"),
        ] {
            let mut l = list();
            typed(&mut l, filter);
            let t = text(&mut l, 100, 24);
            assert!(t[1].ends_with(count) && t[3] == format!("  › {filter}") && t[5].contains(said), "{t:?}");
            assert_eq!(t.last().unwrap(), keys);
            assert_eq!(t.len(), 11, "{filter}: the last line stays where it was");
        }
        // 窄的時候：先收緊，再省掉 ↑↓，最後只剩放得下的。/ Narrower: tighter, then without ↑↓, then only what fits.
        for (cols, want) in [(40, "↑↓ move  Enter connect  Esc cancel"), (30, "Enter connect  Esc cancel"), (20, "Esc cancel"), (9, "")] {
            assert_eq!(text(&mut list(), cols, 24).last().unwrap().trim_start(), want, "{cols}");
        }
    }

    #[test]
    fn a_long_list_scrolls_and_keeps_the_highlight_in_sight() {
        let mut l = List::new(words(), (0..25).map(|i| row(&format!("box-{i:02}"), "online", "", "")).collect());
        let first = text(&mut l, 80, 17);
        assert_eq!(first.len(), 17, "it fills the window");
        assert_eq!((first[4].as_str(), first[15].as_str()), ("", "    ↓ 15 more"));
        (0..12).for_each(|_| assert_eq!(l.press(Key::Down), Step::Stay));
        let now = text(&mut l, 80, 17);
        assert!(chosen(&now).starts_with("box-12"), "{now:?}");
        assert_eq!((now[4].as_str(), now[15].as_str()), ("    ↑ 3 more", "    ↓ 12 more"));
        assert!(text(&mut l, 80, 8)[0].ends_with("9-13 of 25 devices"), "without blank lines the title says it");
        assert!(text(&mut l, 80, 5).last().unwrap().starts_with("  11-13 of 25    ↑↓ move"), "without a title the last line does");
        assert_eq!(text(&mut l, 36, 5).last().unwrap(), "11-13 of 25  Esc cancel", "and keeps the way out when narrow");
        assert_eq!(text(&mut l, 80, 50).len(), 25 + 7, "a tall window shows them all");
        text(&mut l, 80, 17);
        l.press(Key::PageUp);
        assert!(chosen(&text(&mut l, 80, 17)).starts_with("box-02"));
        // 從矮變高：上面的列補回來。/ From short to tall: the rows above come back.
        let mut four = list();
        four.press(Key::End);
        assert_eq!(text(&mut four, 80, 3).iter().filter(|x| x.contains("line")).count(), 1);
        assert_eq!(text(&mut four, 80, 24).iter().filter(|x| x.contains("line")).count(), 4);
        // 不管多矮，反白的那一列都在，也不會比視窗高。/ However short, the highlighted row is there and it never exceeds the window.
        for lines in 1..30 {
            let t = text(&mut l, 80, lines);
            assert!(t.len() <= lines && chosen(&t).starts_with("box-02"), "{lines}: {t:?}");
        }
    }

    #[test]
    fn no_line_is_wider_than_the_window_at_any_width() {
        for (paint, filter) in [(Paint::Mono, "o"), (Paint::Ansi256, "o"), (Paint::Ansi256, ""), (Paint::Mono, "機房機房機房機房"), (Paint::Mono, "old")] {
            for cols in 4..120 {
                let mut l = list();
                typed(&mut l, filter);
                let f = l.frame(cols, 24, paint);
                for line in &f.lines {
                    let plain = strip(line);
                    assert!(table::width(&plain) < cols, "{cols}: {plain:?}");
                }
                assert!(f.cursor.1 < cols, "{cols}: the cursor is on the line");
            }
        }
        // 窄的時候先縮標籤、再整欄拿掉，名稱留到最後。/ Labels shrink, then columns go; the name stays longest.
        for (cols, want) in [(35, "natlee-rpi5  online     8 ms"), (20, "natlee-rpi5"), (10, "natlee…")] {
            assert_eq!(chosen(&text(&mut list(), cols, 24)), want, "{cols}");
        }
    }

    /// Tab 補到共同的那一段，再按一次補完反白的那一個；灰字寫的就是它會補的。
    /// Tab completes what the names share, then the highlighted one; the dim text is exactly what it adds.
    #[test]
    fn tab_completes_a_name_from_its_beginning() {
        let list = || List::new(words(), ["Pi-lab-1", "pi-lab-10", "pi-lab-2", "nas", "機房-東京", "機房-大阪", "a b c"].map(|n| row(n, "online", "", "pi-lab")).to_vec());
        let end = |typed_: &str, keys: &[Key]| {
            let mut l = list();
            typed(&mut l, typed_);
            keys.iter().for_each(|k| assert_eq!(l.press(*k), Step::Stay));
            let line = l.frame(100, 24, Paint::Ansi256);
            let (typed_line, cursor) = (strip(&line.lines[3]), line.cursor.1);
            let ghost = l.completion().unwrap_or_default();
            assert_eq!(typed_line, format!("  › {}{ghost}", l.filter));
            assert_eq!(cursor, 4 + table::width(&l.filter), "the cursor is where typing goes, before the dim text");
            assert_eq!(strip(line.lines.last().unwrap()).contains("Tab complete"), !ghost.is_empty());
            (l.filter.clone(), ghost, l.at.map(|p| l.rows[l.shown[p]].name.clone()).unwrap_or_default())
        };
        use Key::*;
        for (typed_, keys, filter, ghost, highlighted) in [
            ("PI", &[][..], "PI", "-lab-", "Pi-lab-1"),
            ("PI", &[Complete], "PI-lab-", "1", "Pi-lab-1"),
            ("PI", &[Complete, Complete], "PI-lab-1", "", "Pi-lab-1"),
            ("pi", &[Complete, Down, Down], "pi-lab-", "2", "pi-lab-2"),
            ("pi", &[Down, Complete], "pi-lab-", "10", "pi-lab-10"),
            ("n", &[Complete], "nas", "", "nas"),
            ("機", &[Complete], "機房-", "東京", "機房-東京"),
            ("a b", &[Complete], "a b c", "", "a b c"),
            // 中間、標籤對得上：不補。/ The middle of a name, a label: nothing to complete.
            ("lab-2", &[], "lab-2", "", "pi-lab-2"),
            ("zz", &[Complete], "zz", "", ""),
            ("", &[Complete], "", "", "Pi-lab-1"),
        ] {
            if typed_.is_empty() {
                assert_eq!(list().completion(), None);
                continue;
            }
            assert_eq!(end(typed_, keys), (filter.to_string(), ghost.to_string(), highlighted.to_string()), "{typed_} {keys:?}");
        }
        let mut l = list();
        typed(&mut l, "n");
        let t = text(&mut l, 100, 24);
        assert!(t[3] == "  › n" && t.last().unwrap().ends_with("Tab complete"), "without colour it would pass for typed text: {t:?}");
    }

    /// Tab 補完的字，跟自己打完一樣算，不會因為原本反白的也對得上就留在那裡；自己移到別列、名稱正在補的那一列才留著，補幾次都是。移出去又移回來，畫面上一樣，算起來也一樣。
    /// What Tab completed counts as if it had been typed: the row that was highlighted isn't kept just because it still matches. Only one moved to by hand, whose own name is being completed, is, however often Tab is pressed. Moved away and back it looks the same and counts the same.
    #[test]
    fn what_tab_completes_means_the_same_as_when_it_is_typed() {
        use Key::*;
        let rows = [("11", "bob22"), ("22", "carol"), ("old-nas-1", ""), ("nas-1", ""), ("web-admin", ""), ("web", ""), ("pi-a", ""), ("pi-a", ""), ("pi-b", "")].map(|(name, also)| Row { also: vec![also.to_string()], ..row(name, "online", "", "") });
        for (typed_, keys, completed, picked) in [
            ("2", &[Complete][..], "22", 1),
            ("22", &[], "22", 1),
            ("2", &[Down, Up, Complete], "22", 1),
            ("na", &[Complete], "nas-1", 3),
            ("nas-1", &[], "nas-1", 3),
            ("we", &[Complete], "web", 5),
            ("web", &[], "web", 5),
            ("we", &[Down, Up, Complete], "web", 5),
            ("w", &[Down, Char('e'), Complete], "web", 5),
            ("p", &[Down, Complete], "pi-", 7),
            ("p", &[Down, Complete, Complete], "pi-a", 7),
            ("p", &[Complete, Complete], "pi-a", 6),
        ] {
            let mut l = List::new(words(), rows.to_vec());
            typed(&mut l, typed_);
            keys.iter().for_each(|k| assert_eq!(l.press(*k), Step::Stay));
            assert_eq!(l.filter, completed, "{typed_} {keys:?}");
            assert_eq!(l.press(Enter), Step::Picked(picked), "{typed_} {keys:?}");
        }
    }

    #[test]
    fn the_arrows_turn_pages() {
        let mut l = List::new(words(), (0..25).map(|i| row(&format!("box-{i:02}"), if i < 24 { "online" } else { "offline" }, "", "")).collect());
        let mut seen = |keys: &[Key]| {
            keys.iter().for_each(|k| assert_eq!(l.press(*k), Step::Stay));
            let t = text(&mut l, 90, 17);
            assert!(t.last().unwrap().ends_with("Esc cancel    ←→ page"), "{t:?}");
            (t[5].trim_start().trim_start_matches(POINTER).split(' ').next().unwrap().to_string(), chosen(&t).split(' ').next().unwrap().to_string())
        };
        let at = |top: &str, here: &str| (format!("box-{top}"), format!("box-{here}"));
        assert_eq!(seen(&[Key::Down, Key::Down]), at("00", "02"));
        assert_eq!(seen(&[Key::PageDown]), at("10", "12"), "the whole page is new and the highlight keeps its height");
        assert_eq!(seen(&[Key::PageDown]), at("15", "22"));
        assert_eq!(seen(&[Key::PageDown, Key::PageDown]), at("15", "23"), "it stops on the last that can be picked");
        assert_eq!(seen(&[Key::PageUp]), at("05", "13"));
        assert_eq!(seen(&[Key::PageUp, Key::PageUp]), at("00", "00"));
        assert!(!text(&mut list(), 90, 24).last().unwrap().contains("page"), "one page: nothing to turn");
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
        assert!(f.lines[5].contains(";48;2;") || f.lines[5].contains("\x1b[48;2;"), "a band of colour: {:?}", f.lines[5]);
        assert_eq!(table::width(&strip(&f.lines[5])), 2 + 60, "as wide as the title's line");
        assert!(f.lines[5].contains("\x1b[4m") || f.lines[5].contains(";4"), "the match is underlined: {:?}", f.lines[5]);
        assert!(!f.lines[5].contains("\x1b[32m"), "one colour on the band: {:?}", f.lines[5]);
        l.press(Key::Clear);
        assert!(l.frame(80, 24, Paint::TrueColor).lines[6].contains("\x1b[32monline"));
        assert!(l.frame(80, 24, Paint::Ansi256).lines[5].contains("48;5;"));
        assert!(!l.frame(80, 24, Paint::Mono).lines.concat().contains('\x1b'));
        l.basic = true;
        let row = l.frame(80, 24, Paint::Ansi256).lines[5].clone();
        assert!(row.contains("7m") && !row.contains("8;5;"), "sixteen colours: reverse video: {row:?}");
    }

    /// 可以選好幾個的清單：空白鍵勾、Enter 送出勾的那些；沒勾就按 Enter 不會拿反白的那一列當答案。
    /// A list several can be picked from: Space ticks, Enter takes the ticked ones; Enter with nothing ticked never takes the highlighted row.
    #[test]
    fn several_are_ticked_with_space_and_taken_with_enter() {
        use Key::*;
        let sp = Char(' ');
        let cases: &[(&str, &[Key], Step, &[usize])] = &[
            ("Enter with nothing ticked picks nothing", &[Enter], Step::Stay, &[]),
            ("one", &[sp, Enter], Step::Chose, &[0]),
            ("Space again unticks", &[sp, sp, Enter], Step::Stay, &[]),
            ("two, in the list's order whatever the order of ticking", &[Down, Down, sp, Home, sp, Enter], Step::Chose, &[0, 2]),
            ("a ticked row stays ticked while the filter hides it", &[sp, Char('d'), Char('e'), Char('v'), sp, Enter], Step::Chose, &[0, 1]),
            ("Space is no part of the filter", &[Char('d'), Char('e'), sp, Char('v'), Enter], Step::Chose, &[1]),
            ("all that can be ticked: not the offline one", &[All, Enter], Step::Chose, &[0, 1, 2]),
            ("all of what the filter shows", &[Char('r'), Char('p'), Char('i'), All, Enter], Step::Chose, &[0]),
            ("all again unticks them", &[All, All, Enter], Step::Stay, &[]),
            ("all, when some are ticked, ticks the rest", &[sp, All, Enter], Step::Chose, &[0, 1, 2]),
            ("a row that can't be picked can't be ticked", &[Char('o'), Char('l'), Char('d'), sp, All, Enter], Step::Stay, &[]),
            ("cancel forgets the ticks", &[sp, Cancel], Step::Cancelled, &[0]),
        ];
        for (what, keys, want, ticked) in cases {
            let mut l = list().several();
            text(&mut l, 80, 24);
            let got = keys.iter().map(|k| l.press(*k)).last().unwrap();
            assert_eq!((got, l.chosen().as_slice()), (*want, *ticked), "{what}");
        }
        // 一次選一個的清單不受影響：空白是篩選的字，全選不做事。/ A list of one at a time is as it was: a blank is typed, "all" does nothing.
        let mut one = list();
        assert_eq!([Char('d'), sp, Char('o'), All, Enter].map(|k| one.press(k)).last(), Some(&Step::Picked(1)));
        assert!(one.chosen().is_empty());
    }

    /// 已經勾著的從勾著開始；說了「一個都不勾也算答案」的，沒勾就按 Enter 就是都不要（還沒選的清單照舊會提醒）。
    /// A list can start with rows ticked; where nothing ticked is an answer too, Enter without a tick means none (the other lists still remind).
    #[test]
    fn nothing_ticked_can_be_an_answer() {
        use Key::*;
        let sp = Char(' ');
        let cases: &[(&str, &[usize], bool, &[Key], Step, &[usize])] = &[
            ("starts with what was ticked", &[1, 2], true, &[Enter], Step::Chose, &[1, 2]),
            ("one more", &[1, 2], true, &[sp, Enter], Step::Chose, &[0, 1, 2]),
            ("none is an answer", &[], true, &[Enter], Step::Chose, &[]),
            ("also after unticking", &[0], true, &[sp, Enter], Step::Chose, &[]),
            ("not when nothing matches what was typed", &[], true, &[Char('z'), Char('z'), Enter], Step::Stay, &[]),
            ("elsewhere it is no answer", &[0], false, &[sp, Enter], Step::Stay, &[]),
        ];
        for (what, from, none, keys, want, ticked) in cases {
            let mut l = list().ticked(from);
            if *none {
                l = l.or_none();
            }
            text(&mut l, 80, 24);
            let got = keys.iter().map(|k| l.press(*k)).last().unwrap();
            assert_eq!((got, l.chosen().as_slice()), (*want, *ticked), "{what}");
            assert!(!none || !text(&mut l, 100, 24).last().unwrap().contains("first"), "{what}");
        }
    }

    #[test]
    fn a_list_of_several_shows_its_boxes_its_count_and_its_keys() {
        let mut l = list().several();
        let rows = |t: &[String]| t[5..9].to_vec();
        let t = text(&mut l, 80, 24);
        assert_eq!(rows(&t), [format!("  {POINTER}{UNTICKED}natlee-rpi5  online     8 ms  home"), format!("    {UNTICKED}hd-dev       online    24 ms  office"), format!("    {UNTICKED}機房-東京    online    31 ms  env=prod"), "        rpi-old      offline  3d ago  home".to_string()]);
        assert!(t[1].ends_with("4 devices"), "{t:?}");
        assert_eq!(t.last().unwrap(), "  ↑↓ move    Space select    Enter connect    Esc cancel    ^A all");
        [Key::Char(' '), Key::Down, Key::Down, Key::Char(' ')].into_iter().for_each(|k| assert_eq!(l.press(k), Step::Stay));
        let t = text(&mut l, 80, 24);
        assert_eq!(rows(&t)[..3], [format!("    {TICKED}natlee-rpi5  online     8 ms  home"), format!("    {UNTICKED}hd-dev       online    24 ms  office"), format!("  {POINTER}{TICKED}機房-東京    online    31 ms  env=prod")]);
        assert!(t[1].ends_with("4 devices, 2 selected"), "{t:?}");
        assert_eq!(t.last().unwrap(), "  ↑↓ move    Space select    Enter connect 2    Esc cancel    ^A all");
        // 沒有標題的矮視窗：勾了幾個還是看得到。/ A window too short for the title still says how many are ticked.
        assert!(text(&mut l, 80, 5).last().unwrap().contains("Enter connect 2"));
        // 沒勾就按 Enter：說要先勾，下一個鍵就收起來；說明那一行的位置不變。/ Enter with nothing ticked: told to tick first, until the next key; the line stays where it is.
        let mut l = list().several();
        assert_eq!(l.press(Key::Enter), Step::Stay);
        let t = text(&mut l, 100, 24);
        assert_eq!((t.len(), t.last().unwrap().as_str()), (11, "  Select with Space first    ↑↓ move    Space select    Enter connect    Esc cancel    ^A all"));
        l.press(Key::Down);
        assert!(!text(&mut l, 100, 24).last().unwrap().contains("first"));
        // 窄的時候跟一次選一個的一樣：先收緊，再從不必說的開始省，最後只剩出口。/ Narrower, as with one at a time: tighter, then without what needs saying least, the way out last.
        let mut l = list().several();
        for (cols, want) in [(62, "↑↓ move  Space select  Enter connect  Esc cancel  ^A all"), (54, "↑↓ move  Space select  Enter connect  Esc cancel"), (44, "Space select  Enter connect  Esc cancel"), (30, "Enter connect  Esc cancel"), (20, "Esc cancel")] {
            assert_eq!(text(&mut l, cols, 24).last().unwrap().trim_start(), want, "{cols}");
        }
        for paint in [Paint::Mono, Paint::Ansi256] {
            for cols in 4..120 {
                let mut l = list().several();
                l.press(Key::Char(' '));
                let f = l.frame(cols, 24, paint);
                assert!(f.lines.iter().all(|line| table::width(&strip(line)) < cols), "{cols}: {:?}", f.lines);
            }
        }
        // 提醒放不下時留出口，不留提醒。/ Where the reminder doesn't fit, the way out stays and the reminder goes.
        for (cols, want) in [(44, "Select with Space first  Esc cancel"), (30, "Enter connect  Esc cancel")] {
            let mut l = list().several();
            assert_eq!(l.press(Key::Enter), Step::Stay);
            assert_eq!(text(&mut l, cols, 24).last().unwrap().trim_start(), want, "{cols}");
        }
        // 對得上的都勾不了，但先前勾的還在：Enter 還是會送出，說明那一行也這樣寫。
        // Nothing that matches can be ticked, but rows ticked before still are: Enter still takes them, and the keys' line says so.
        let mut l = list().several();
        l.press(Key::Char(' '));
        typed(&mut l, "old");
        assert_eq!(text(&mut l, 100, 24).last().unwrap(), "  Only offline devices match    Enter connect 1    Esc cancel");
        assert_eq!((l.press(Key::Enter), l.chosen()), (Step::Chose, vec![0]));
        // 窄到放不下格子：勾了沒寫在記號那兩格裡。/ Too narrow for the boxes: the tick goes within the mark's two cells.
        let mut l = list().several();
        [Key::Char(' '), Key::Down, Key::Down, Key::Char(' '), Key::Up].into_iter().for_each(|k| assert_eq!(l.press(k), Step::Stay));
        assert_eq!(rows(&text(&mut l, 12, 24))[..3], [format!("{TICKED_THERE}natlee-r…"), format!("{POINTER}hd-dev"), format!("{TICKED_THERE}機房-東京")]);
        l.press(Key::Up);
        assert_eq!(rows(&text(&mut l, 12, 24))[0], format!("{TICKED_HERE}natlee-r…"));
    }

    /// 指令清單那種：名稱對得上的排前面，說明裡剛好有那幾個字的排後面；沒打字時順序不變。
    /// The command list's kind: a match in the name comes first, one in the summary after; with nothing typed the order is as given.
    #[test]
    fn a_ranked_list_puts_matching_names_first() {
        let named = |name: &str, summary: &str| Row { name: name.into(), cells: vec![Cell { text: summary.into(), ..Cell::default() }], words: vec![summary.into()], enabled: true, ..Row::default() };
        let rows = || vec![named("login", "Sign in with a code"), named("ls", "List tunnels"), named("exec", "Run a command on many devices"), named("config", "Your devices in ~/.ssh/config"), named("lan scan", "Scan the device's network"), named("cp", "Copy a file")];
        let shown = |l: &List| l.shown.iter().map(|i| l.rows[*i].name.clone()).collect::<Vec<_>>();
        let mut l = List::new(words(), rows()).ranked();
        assert_eq!(shown(&l), ["login", "ls", "exec", "config", "lan scan", "cp"]);
        typed(&mut l, "co");
        // `config` 以它開頭；其他的只是說明裡有 co（code、command、Copy），照原本的順序。/ `config` begins with it; the rest only hold it in the summary (code, command, Copy), in their own order.
        assert_eq!(shown(&l), ["config", "login", "exec", "cp"]);
        assert_eq!(l.press(Key::Enter), Step::Picked(3));
        // 名稱裡的哪個字開頭對得上都算（`lan scan` 的 scan）；名稱中間對得上的其次。/ Any word of the name counts (the scan of `lan scan`); a match inside the name comes next.
        let mut l = List::new(words(), rows()).ranked();
        typed(&mut l, "s");
        assert_eq!(shown(&l)[..3], ["lan scan", "ls", "login"]);
        let mut l = List::new(words(), rows()).ranked();
        typed(&mut l, "xe");
        assert_eq!(shown(&l), ["exec"]);
        // 沒說要排的清單不排（裝置清單：連得上的在前，不因為打了字就換位置）。/ A list not asked to rank doesn't (the device list keeps the reachable ones first whatever is typed).
        let mut l = List::new(words(), rows());
        typed(&mut l, "co");
        assert_eq!(shown(&l), ["login", "exec", "config", "cp"]);
    }

    /// 名稱那一欄很短（編號）而視窗很窄：後面那一格（是誰）切短，不是整格不要：只剩編號就不知道選的是誰。放得下的時候一個字都不切。
    /// Where the name's column is short (a number) and the window narrow, the cell after it (who it is) is cut and not left out: a number alone doesn't say whom one picks. With room for it nothing is cut.
    #[test]
    fn the_cell_after_a_short_name_is_cut_rather_than_left_out() {
        let row = |number: &str, who: &str| Row { name: number.into(), cells: ["", "nas"].map(|text| Cell { text: if text.is_empty() { who.into() } else { text.into() }, ..Cell::default() }).to_vec(), enabled: true, ..Row::default() };
        let mut l = List::new(words(), vec![row("12", "a-really-long-username"), row("7", "bob")]);
        for (cols, first, second) in [(24, "12  a-really-long-us…", "7   bob"), (30, "12  a-really-long-username", "7   bob"), (60, "12  a-really-long-username  nas", "7   bob                     nas")] {
            let t = text(&mut l, cols, 12);
            assert_eq!((chosen(&t).trim_end(), t.iter().find(|line| line.trim_start().starts_with('7')).map(|line| line.trim())), (first, Some(second)), "{cols}: {t:?}");
        }
        // 太窄就真的不寫了。/ When it gets too narrow it does go.
        assert_eq!(chosen(&text(&mut l, 12, 12)).trim_end(), "12");
    }

    /// 整個名稱都打出來了，Enter 拿的就是它，就算排在前面的列裡也有這幾個字，或只有大小寫不同。
    /// With a whole name typed, that is the one Enter takes, even where a row before it has those letters too, or differs only in case.
    #[test]
    fn a_name_typed_in_full_is_the_one_highlighted() {
        let rows = ["group:carol-team", "Carol", "carol", "carolyn"].map(|name| Row { name: name.into(), enabled: true, ..Row::default() }).to_vec();
        for (keys, picked) in [("caro", 0), ("carol", 2), ("Carol", 1), ("CAROL ", 1), ("caroly", 3)] {
            let mut l = List::new(words(), rows.clone());
            typed(&mut l, keys);
            assert_eq!(l.press(Key::Enter), Step::Picked(picked), "{keys:?}");
        }
    }

    /// 一列有好幾種叫法（編號、email、位址）時，哪一種整個打出來都是它，不是剛好含有那幾個字的另一列。一字不差的先，都沒有才看只差大小寫的；兩種都是名稱在別的叫法前面。叫得一樣的有好幾列，
    /// 拿選得了的第一個；都選不了就不拿別的。空的叫法（沒有 email）不算，什麼都還沒打的時候也一樣。
    /// Where a row is known by more than its name (a number, an email, an address), any of it typed in full means that row, not another that merely holds it. What is there to the letter goes first, and only then what
    /// differs in case; of both, the name before the rest. Of several known by the same it is the first that can be picked; when none can, no other is taken for it. An empty one (no email) counts for nothing, also while nothing is typed.
    #[test]
    fn whatever_a_row_is_known_by_means_it_when_typed_in_full() {
        let row = |name: &str, also: &[&str], enabled| Row { name: name.into(), also: also.iter().map(|a| a.to_string()).collect(), enabled, ..Row::default() };
        let rows = [
            row("120", &["#120", "bobby"], true),
            row("15", &["#15", "bob"], false),
            row("12", &["#12", "bob", ""], true),
            row("3", &["#3", "12"], true),
            row("20", &["#20", "Ann"], false),
            row("21", &["#21", "annabel"], true),
            row("22", &["#22", "BOBBY"], true),
            row("31", &["#31", "zoe"], true),
            row("Zoe", &["#32"], true),
        ];
        for (keys, step) in [
            ("", Step::Picked(0)),
            ("12", Step::Picked(2)),
            ("#12", Step::Picked(2)),
            ("#1", Step::Picked(0)),
            ("bob", Step::Picked(2)),
            ("Bob", Step::Picked(2)),
            ("bobb", Step::Picked(0)),
            ("BOBBY", Step::Picked(6)),
            ("ann", Step::Stay),
            ("Ann", Step::Stay),
            ("anna", Step::Picked(5)),
            ("zoe", Step::Picked(7)),
            ("ZOE", Step::Picked(8)),
        ] {
            let mut l = List::new(words(), rows.to_vec());
            typed(&mut l, keys);
            assert_eq!(l.press(Key::Enter), step, "{keys:?}");
        }
    }

    /// 沒寫在列上的叫法：整個打出來就是它，打一部分不會讓它出現；那個編號不在這裡，也不會拿到編號長得像的。
    /// Another way to call a row that isn't written on it: typed in full it means the row, and a part of it doesn't bring it up. Nor does the number of something that isn't here take one whose number looks like it.
    #[test]
    fn what_a_row_does_not_show_counts_only_when_typed_in_full() {
        let row = |name: &str, unseen: &[&str]| Row { name: name.into(), unseen: unseen.iter().map(|a| a.to_string()).collect(), enabled: true, ..Row::default() };
        let rows = [row("group:devops", &["id:10", "devops"]), row("group:ops", &["id:1", "ops"]), row("group:Night Shift", &["id:7", "Night Shift"])];
        for (typed, want) in [("id:10", Some(0)), ("id:1", Some(1)), ("ID:1", Some(1)), ("id:", None), ("id:2", None), ("ops", Some(1)), ("op", Some(0)), ("night shift", Some(2)), ("shift night", Some(2)), (" id:1 ", Some(1))] {
            assert_eq!(taken(List::new(words(), rows.to_vec()), typed), want, "{typed:?}");
        }
        // 同樣幾個字，另一列看得到的先。/ Of the same text, the row that shows it goes first.
        let shows = Row { also: vec!["devops".into()], ..row("dana", &[]) };
        for typed in ["devops", "DevOps"] {
            assert_eq!(taken(List::new(words(), rows.iter().cloned().chain([shows.clone()]).collect()), typed), Some(3), "{typed:?}");
        }
    }

    /// 打的字先照指令的讀法認：指令說是哪一列就是那一列，就算別列的名稱一字不差，或它自己列上根本沒有這幾個字；那一列選不了，就不拿別的。指令讀不出來的，照列上的字找。什麼都還沒打的時候不問。
    /// What is typed is first read as the command reads it: the row the command says it is, even where another's name is that to the letter, or where the row itself holds none of it; when that row can't be picked,
    /// no other is taken for it. What the command can't read is looked for in the rows. While nothing is typed it isn't asked.
    #[test]
    fn what_is_typed_is_first_read_as_the_command_reads_it() {
        let named = |name: &str, enabled| Row { name: name.into(), enabled, ..Row::default() };
        let menu = || {
            let rows = vec![named("nas", true), named("web", true), named("box", false), named("office", true), named("attic", true)];
            let means = [("nas", Read::Row(4)), ("id:9", Read::Row(1)), ("off", Read::Row(2)), ("", Read::Row(3)), ("att", Read::Elsewhere), ("zoo", Read::Elsewhere)];
            List::new(words(), rows).read_as(move |typed| means.iter().find(|(text, _)| *text == typed).map_or(Read::Unknown, |(_, read)| *read))
        };
        for (typed, want) in [("nas", Some(4)), (" nas ", Some(4)), ("NAS", Some(0)), ("na", Some(0)), ("id:9", Some(1)), ("id:", None), ("off", None), ("offi", Some(3)), ("", Some(0)), ("web", Some(1)), ("at", Some(4)), ("att", None), ("atti", Some(4)), ("zoo", None)] {
            assert_eq!(taken(menu(), typed), want, "{typed:?}");
        }
        // 列上沒有這幾個字的，也看得到它。/ A row that holds none of it is shown as well.
        let mut l = menu();
        typed(&mut l, "id:9");
        assert!(text(&mut l, 80, 24).iter().any(|line| line.contains("web")));
        // 說的那一個不在清單裡：長得像的照樣看得到，一列都不反白，最後一行說它不在；自己移過去就選得了。/ What it means isn't in the list: those that look like it are still shown, none is highlighted, the last line says that it isn't there, and one the person moves to can be picked.
        let mut l = menu();
        typed(&mut l, "att");
        let t = text(&mut l, 80, 24);
        assert!(t.iter().any(|line| line.contains("attic")) && chosen(&t).is_empty() && t.last().unwrap().starts_with("  att isn't in this list") && !t.last().unwrap().contains("Enter"), "{t:?}");
        l.press(Key::Down);
        assert_eq!(l.press(Key::Enter), Step::Picked(4));
        // 可以勾好幾個的：對得上的照樣可以全部勾，最後一行就要寫。/ Where several can be picked, those that match can still all be ticked, so the last line has to say it.
        let mut l = menu().several();
        typed(&mut l, "att");
        assert!(text(&mut l, 100, 24).last().unwrap().ends_with("^A all"), "{:?}", text(&mut l, 100, 24).last());
        l.press(Key::All);
        assert_eq!(l.chosen(), [4]);
        let mut l = menu().several();
        typed(&mut l, "zoo");
        assert!(!text(&mut l, 100, 24).last().unwrap().contains("^A"));
        // 打了又刪掉，也是什麼都沒打。/ Typed and deleted again is nothing typed as well.
        let mut l = menu();
        typed(&mut l, "w");
        l.press(Key::Backspace);
        assert_eq!(l.press(Key::Enter), Step::Picked(0));
    }

    /// 打出來的那個名字選不了：Enter 不拿別的，一個都不反白，最後一行說它不能選，那一列（寫著為什麼）捲到看得到的地方。要別的那幾個，
    /// 自己移過去。多打一個字就照平常的來。
    /// The name that was typed can't be picked: Enter takes no other, nothing is highlighted, the last line says that it can't be
    /// picked, and its row (which says why) is scrolled into sight. The others are there to move to; one more letter and it is as ever.
    #[test]
    fn a_name_typed_in_full_that_cannot_be_picked_leaves_the_rest_alone() {
        let named = |name: &str, enabled| Row { name: name.into(), enabled, ..Row::default() };
        let mut rows: Vec<Row> = (0..9).map(|i| named(&format!("carol-{i}"), true)).collect();
        rows.extend([named("Carol", true), named("carol", false)]);
        let list = |keys: &str| {
            let mut l = List::new(words(), rows.clone());
            typed(&mut l, keys);
            l
        };
        for lines in [24, 12, 5] {
            let mut l = list("carol");
            let t = text(&mut l, 80, lines);
            assert!(chosen(&t).is_empty() && t.iter().any(|line| line.trim() == "carol"), "{lines}: {t:?}");
            assert!(t.last().unwrap().starts_with("  carol can't be picked") && t.last().unwrap().contains("↑↓ move") && !t.last().unwrap().contains("Enter"), "{lines}: {t:?}");
            assert_eq!(l.press(Key::Enter), Step::Stay, "{lines}");
        }
        for (key, picked) in [(Key::Down, 0), (Key::PageDown, 0), (Key::Home, 0), (Key::Up, 9), (Key::PageUp, 9), (Key::End, 9)] {
            let mut l = list("carol");
            l.press(key);
            assert!(!text(&mut l, 80, 24).last().unwrap().contains("can't be picked"), "{key:?}");
            assert_eq!(l.press(Key::Enter), Step::Picked(picked), "{key:?}");
        }
        assert_eq!(list("carol-").press(Key::Enter), Step::Picked(0));
        let mut l = list("car");
        l.press(Key::Complete);
        assert_eq!((l.press(Key::Enter), l.filter.as_str()), (Step::Stay, "carol"), "completed to that very name");
        let mut l = list("car");
        l.press(Key::Down);
        l.press(Key::Complete);
        assert_eq!((l.press(Key::Enter), l.filter.as_str()), (Step::Picked(1), "carol"), "one moved to by hand stays, its own name being completed");
        // 沒有別的可以移過去，按了方向鍵也還是沒移動。/ With nowhere else to go, an arrow has moved nothing.
        let mut l = List::new(words(), vec![named("bob", false), named("bobby", true)]);
        typed(&mut l, "bo");
        l.press(Key::Down);
        l.press(Key::Complete);
        assert_eq!((l.press(Key::Enter), l.filter.as_str()), (Step::Stay, "bob"), "the arrow had nowhere to go");
        let mut l = list("carol");
        l.press(Key::Backspace);
        assert_eq!(l.press(Key::Enter), Step::Picked(0));
        // 程式自己把反白放到一列上之後，從那一列移起。/ Once the program itself puts the highlight on a row, moving goes on from there.
        let mut l = list("carol");
        l.point_at(4);
        l.press(Key::Down);
        assert_eq!(l.press(Key::Enter), Step::Picked(5));
        // 對得上的只有它：沒有別的可以移過去，照沒得選的說。/ When it is all that matches there is nothing to move to, and it is told as when nothing can be picked.
        let mut l = List::new(words(), vec![named("carol", false), named("dave", true)]);
        typed(&mut l, "carol");
        let last = text(&mut l, 80, 24).last().unwrap().clone();
        assert!(!last.contains("move") && !last.contains("can't be picked") && last.contains(words().none_enabled), "{last}");
        // 可以勾好幾個的也一樣：空白鍵和 Enter 不動別的。/ Where several can be picked too: Space and Enter leave the others alone.
        let mut l = List::new(words(), rows.clone()).several();
        typed(&mut l, "carol");
        (l.press(Key::Char(' ')), l.press(Key::Enter));
        assert!(l.chosen().is_empty());
    }

    /// 分組的標題：畫在那一組第一列的前面，不算在數量裡、選不到；在篩選時不畫。視窗多矮，反白的那一列都在。
    /// Group headings: drawn before the first row of their group, not counted and never picked; not drawn while filtering.
    /// However short the window, the highlighted row is in it.
    #[test]
    fn headings_sit_before_their_groups_and_are_never_picked() {
        let named = |name: &str| Row { name: name.into(), enabled: true, ..Row::default() };
        let list = || List::new(words(), ["login", "logout", "ls", "ssh", "cp"].map(named).to_vec()).headed(vec![(0, "Sign-in".into()), (2, "Devices".into()), (4, "Fi\u{1b}[2Jles".into())]).esc("back");
        let t = text(&mut list(), 80, 24);
        assert_eq!(t[5..13], ["  Sign-in".to_string(), format!("  {POINTER}login"), "    logout".into(), "  Devices".into(), "    ls".into(), "    ssh".into(), "  Fi[2Jles".into(), "    cp".into()]);
        assert!(t[1].ends_with("5 devices"), "headings are not counted: {t:?}");
        assert_eq!(t.last().unwrap(), "  ↑↓ move    Enter connect    Esc back");
        // 這種清單的 Esc 是回去，Ctrl+C 還是不做了。/ In such a list Esc goes back, and Ctrl+C still leaves.
        assert_eq!((list().press(Key::Back), list().press(Key::Cancel)), (Step::Back, Step::Cancelled));
        // 往下一路走：只停在列上。/ All the way down: it stops on rows only.
        let mut l = list();
        let mut seen = Vec::new();
        for _ in 0..6 {
            seen.push(chosen(&text(&mut l, 80, 24)).to_string());
            l.press(Key::Down);
        }
        assert_eq!(seen, ["login", "logout", "ls", "ssh", "cp", "cp"]);
        assert_eq!(l.press(Key::Enter), Step::Picked(4));
        // 打了字：沒有標題，只有對得上的列；說明那一行的位置不變。/ Typing: no headings, only the rows that match; the keys' line stays where it was.
        let mut l = list();
        typed(&mut l, "l");
        let t = text(&mut l, 80, 24);
        assert_eq!((t[5..8].to_vec(), t.len()), (vec![format!("  {POINTER}login"), "    logout".to_string(), "    ls".to_string()], 15));
        assert!(!t.concat().contains("Sign-in"));
        // 矮的視窗：標題也佔一行，反白的那一列一定在，總行數不超過視窗；只有一行時給列。
        // A short window: a heading takes a line too, the highlighted row is always there, and it never exceeds the window; a single line goes to the row.
        for at in 0..5 {
            for lines in 1..24 {
                let mut l = list();
                (0..at).for_each(|_| assert_eq!(l.press(Key::Down), Step::Stay));
                let t = text(&mut l, 80, lines);
                assert!(t.len() <= lines && !chosen(&t).is_empty(), "{at} {lines}: {t:?}");
            }
        }
        let mut l = list();
        l.press(Key::End);
        assert_eq!(text(&mut l, 80, 1), [format!("  {POINTER}cp")]);
        // 翻頁照畫得下的列數算，到底再翻回來也回得到第一列與它的標題。/ Pages go by the rows that fit, and paging back from the end reaches the first row and its heading again.
        let mut l = list();
        text(&mut l, 80, 6);
        [Key::PageDown, Key::PageDown, Key::PageDown, Key::PageUp, Key::PageUp, Key::PageUp].into_iter().for_each(|k| {
            l.press(k);
            text(&mut l, 80, 6);
        });
        let t = text(&mut l, 80, 24);
        assert_eq!((t[5].as_str(), chosen(&t)), ("  Sign-in", "login"));
    }

    /// 欄名：畫在第一列上面、跟欄位對齊，靠右的欄也靠右；整欄空的不寫；太矮（沒有標題的高度）就不畫；欄被擠掉時名字跟著走。
    /// Column names: above the first row and aligned with the columns, a right-aligned column's name to the right too; none
    /// for a column that is empty in every row; not drawn in a window too short for the title; gone with a column that is squeezed out.
    #[test]
    fn column_names_sit_above_their_columns() {
        let cell = |text: &str, right: bool| Cell { text: text.into(), style: color::DIM, right };
        let row = |name: &str, user: &str, note: &str, id: &str| Row { name: name.into(), cells: vec![cell(user, false), cell(note, false), cell(id, true)], enabled: true, ..Row::default() };
        let list = || List::new(words(), vec![row("nas", "alice", "", "#12"), row("hd-dev", "bob", "", "#7")]).columns(&["TUNNEL", "USER", "NOTE", "ID"]);
        let t = text(&mut list(), 80, 24);
        assert_eq!(t[5..8], ["    TUNNEL  USER      ID".to_string(), format!("  {POINTER}nas     alice    #12"), "    hd-dev  bob       #7".to_string()]);
        assert_eq!(t.len(), 10, "one line more than without the names");
        assert_eq!(text(&mut list(), 80, 6)[2], "    TUNNEL  USER      ID", "a short window with the title still has them");
        assert!(!text(&mut list(), 80, 5).concat().contains("TUNNEL"), "one without the title has not");
        // 欄名比值寬：照欄名的寬度排，名字不會被值切短；靠右的值還是靠右。/ A name wider than its values sets the column's width and is never cut to them; a right-aligned value is still at the right.
        let short = text(&mut List::new(words(), vec![row("a", "b", "", "#1"), row("c", "d", "", "#22")]).columns(&["TUNNEL", "USER", "NOTE", "NUMBER"]), 80, 24);
        assert_eq!(short[5..8], ["    TUNNEL  USER    NUMBER".to_string(), format!("  {POINTER}a       b           #1"), "    c       d          #22".to_string()]);
        // 多窄都不會比視窗寬，欄被擠掉時名字跟著走。/ Never wider than the window however narrow, and a column that is squeezed out takes its name along.
        let narrow = text(&mut list(), 22, 24);
        assert!(narrow[5].trim_start().starts_with("TUNNEL  USER") && !narrow[5].contains("ID"), "{narrow:?}");
        for cols in 4..120 {
            for paint in [Paint::Mono, Paint::Ansi256] {
                let f = list().frame(cols, 24, paint);
                assert!(f.lines.iter().all(|l| table::width(&strip(l)) < cols), "{cols}: {:?}", f.lines);
            }
        }
        // 沒說欄名的清單跟以前一樣。/ A list without column names is as it was.
        let plain = text(&mut List::new(words(), vec![row("nas", "alice", "", "#12")]), 80, 24);
        assert_eq!((plain.len(), plain[5].as_str()), (8, format!("  {POINTER}nas  alice    #12").as_str()));
        // 顏色：欄名是淡的；勾了的格子是強調色，名稱加粗。/ Colour: the names are dim; a ticked box is in the accent and its name bold.
        let f = list().frame(80, 24, Paint::TrueColor);
        assert!(f.lines[5].starts_with("  \x1b[2m") && strip(&f.lines[5]) == t[5], "{:?}", f.lines[5]);
        let mut l = list().several();
        [Key::Down, Key::Char(' '), Key::Up].into_iter().for_each(|k| assert_eq!(l.press(k), Step::Stay));
        let f = l.frame(80, 24, Paint::TrueColor);
        assert!(f.lines[7].contains("\x1b[1m\x1b[38;2;") && f.lines[7].contains(&format!("{TICKED}\x1b[0m\x1b[1mhd-dev")), "{:?}", f.lines[7]);
        assert!(!l.frame(80, 24, Paint::Mono).lines.concat().contains('\x1b'));
    }

    /// 欄名比值寬、視窗又放不下欄名時：值放得下的欄還在（欄名切短），不會連同後面的欄整個不見；不畫欄名的高度，欄寬
    /// 也不照欄名算。有欄名的清單在任何大小都不比沒欄名的少畫一個值。
    /// A name wider than its values, in a window without room for the name: a column whose values fit stays (its name
    /// is cut), instead of going together with the columns after it; at a height that draws no names they do not set
    /// the widths either. At any size a list with names shows every value the same list shows without them.
    #[test]
    fn a_column_name_never_costs_a_column() {
        let cell = |text: &str| Cell { text: text.into(), style: color::DIM, right: false };
        let row = |name: &str, cells: [&str; 4]| Row { name: name.into(), cells: cells.into_iter().map(cell).collect(), enabled: true, ..Row::default() };
        let rows = || vec![row("nas", ["192.168.1.20", "printer", "22,80", "attic, top shelf"]), row("box", ["192.168.1.1", "router", "80", ""])];
        let named = || List::new(words(), rows()).columns(&["HOST", "ADDRESS", "WHAT", "OPEN PORTS", "NOTE"]);
        for cols in 4..100 {
            for lines in [5, 6, 24] {
                let (with, without) = (text(&mut named(), cols, lines).concat(), text(&mut List::new(words(), rows()), cols, lines).concat());
                // 最後一欄放不下時可以切短：它也不能因為欄名而被切得更短。/ The last column may be cut when it does not fit: a name must not cut it shorter either.
                let note = "attic, top shelf";
                let cut = (4..=note.len()).filter_map(|n| note.get(..n));
                for value in ["192.168.1.20", "printer", "22,80"].into_iter().chain(cut) {
                    assert!(with.contains(value) || !without.contains(value), "{cols} x {lines}: {value} went because of a name: {with:?}");
                }
            }
        }
        assert_eq!(text(&mut named(), 80, 24)[5], "    HOST  ADDRESS       WHAT     OPEN PORTS  NOTE", "with room, a column is as wide as its name");
        let cut = text(&mut named(), 60, 24);
        assert!(cut[5].contains("OPEN…") && cut[6].contains("attic, top shelf"), "a note that fits is not cut to make room for a name: {cut:?}");
        let narrow = text(&mut named(), 44, 24);
        assert!(narrow[5].contains("OPEN…") && narrow[6].contains("22,80"), "without, the name is cut and the values stay: {narrow:?}");
        // 最後一欄是長長的一段話，怎樣都要切：讓幾格出來，欄名就都是完整的；它自己只剩一點點的時候不讓。
        // The last column is a long text and cut either way: it gives up a few cells and every name is whole; not when little of it would be left.
        let why = "the disk makes noises, so it has to be swapped and mounted again before the weekend";
        let asked = || List::new(words(), vec![row("bob", ["nas", "pi", "2 hours", why])]).columns(&["WHO", "TUNNEL", "WANTS", "FOR", "WHY"]);
        assert_eq!(text(&mut asked(), 80, 24)[5..7], ["    WHO  TUNNEL  WANTS  FOR      WHY".to_string(), format!("  {POINTER}bob  nas     pi     2 hours  the disk makes noises, so it has to be swap…")]);
        // 放得下的那一段不能為了欄名切。/ One that fits isn't cut for the sake of a name.
        let short = || List::new(words(), vec![row("bob", ["nas", "pi", "2 hours", "swap a disk before the weekend"])]).columns(&["WHO", "TUNNEL", "WANTS", "FOR", "WHY"]);
        assert_eq!(text(&mut short(), 60, 24)[5..7], ["    WHO  TU…  W…  FOR      WHY".to_string(), format!("  {POINTER}bob  nas  pi  2 hours  swap a disk before the weekend")]);
        let little = text(&mut asked(), 48, 24);
        assert!(little[5].starts_with("    WHO  TU…  W…  FOR") && little[6].contains("the disk makes"), "{little:?}");
    }

    #[test]
    fn a_name_cannot_write_to_the_screen() {
        let bad = "box\x1b[2J\nx\u{202e}";
        let mut l = List::new(Words { title: format!("Choose an account on {bad}"), ..words() }, vec![row(bad, "online", bad, bad)]);
        for line in text(&mut l, 100, 24) {
            assert!(!line.contains(['\x1b', '\n', '\u{202e}']), "{line:?}");
        }
    }

    #[test]
    fn a_frame_goes_to_absolute_places() {
        let f = Frame { lines: vec!["one".into(), String::new(), "three".into()], cursor: (1, 4), hidden: false };
        assert_eq!(drawn(&f), "\x1b[?25l\x1b[1;1Hone\x1b[K\x1b[2;1H\x1b[K\x1b[3;1Hthree\x1b[K\x1b[J\x1b[2;5H\x1b[?25h");
        for (term, one) in [("linux", true), ("screen", true), ("screen.xterm-256color", true), ("xterm-256color", false), ("tmux-256color", false)] {
            assert_eq!(one_screen(Some(term)), one, "{term}");
        }
        assert!(!one_screen(None));
    }

    /// 選單畫出來之前打的東西：最前面那段看得見的字是篩選的字，從第一個控制字元起都不算；什麼都不會被選、被勾。
    /// What was typed before the menu was drawn: the visible text in front is the filter, and from the first control
    /// character on nothing counts; nothing is ever picked or ticked.
    #[test]
    fn what_was_typed_before_the_menu_is_only_ever_the_filter() {
        let cases: &[(&str, bool, &[u8], &str)] = &[
            ("nothing", false, b"", ""),
            ("the beginning of a name", false, b"hd", "hd"),
            ("Enter ends it, and what follows was meant for a list nobody saw", false, b"h\nd", "h"),
            ("the Enter of a terminal in raw mode", false, b"h\rd", "h"),
            ("a double Enter picks nothing", false, b"\n\n", ""),
            ("Enter first: the name after it is not kept either", false, b"\nhd\n", ""),
            ("an arrow", false, b"\x1b[Bhd", ""),
            ("Esc, which with a letter after it would read as Alt and the letter", false, b"h\x1bd", "h"),
            ("a key some terminals send as a report (Shift+F3), then Enter", false, b"\x1b[1;2R\r", ""),
            ("Ctrl+C", false, b"h\x03", "h"),
            ("Ctrl+A", true, b"\x01hd", ""),
            ("Tab", false, b"h\td", "h"),
            ("DEL", false, b"h\x7fd", "h"),
            ("a C1 control", false, "h\u{85}d".as_bytes(), "h"),
            ("a direction override", false, "h\u{202e}d".as_bytes(), "h"),
            ("a space is part of a name", false, b"h d", "h d"),
            ("where several are ticked a space ticks, so it ends it", true, b"h d", "h"),
            ("Chinese", false, "機房".as_bytes(), "機房"),
            ("a character cut in half at the end", false, &[b'h', 0xe6, 0xa9], "h"),
            ("a byte that is no UTF-8", false, b"h\xffd", "h"),
        ];
        for (what, several, bytes, kept) in cases {
            let mut l = if *several { list().several() } else { list() };
            assert_eq!(l.typed_ahead(leading_text(bytes)), *kept, "{what}");
            assert_eq!((l.filter.as_str(), l.chosen().len()), (*kept, 0), "{what}");
            let lines = text(&mut l, 80, 24);
            assert_eq!(lines.iter().any(|x| x.contains("1 of 4")) && chosen(&lines).starts_with("hd-dev"), *kept == "hd", "{what}: the list is filtered by what was kept: {lines:?}");
        }
        // 還可以接著收的：到最後都是字，最後一個字只來一半也算。/ What may still be added to: text to its end, a last character half arrived included.
        for (bytes, more) in [(&b"hd"[..], true), (b"", true), (&[b'h', 0xe6, 0xa9], true), (b"h\n", false), (b"h\x1b", false), (b"h\xffd", false), ("h\u{85}".as_bytes(), false)] {
            assert_eq!(still_text(bytes), more, "{bytes:?}");
        }
        // 有打東西才擦終端機印的那一行。/ The line the terminal printed is erased only when something was typed.
        assert_eq!([wipe_echo(true), wipe_echo(false)], ["\r\x1b[K", ""]);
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
            (KeyCode::Char('a'), KeyModifiers::CONTROL, Some(Key::All)),
            (KeyCode::Char(' '), none, Some(Key::Char(' '))),
            (KeyCode::Esc, none, Some(Key::Back)),
            (KeyCode::Char('d'), KeyModifiers::CONTROL, Some(Key::Cancel)),
            (KeyCode::Left, none, Some(Key::PageUp)),
            (KeyCode::Right, none, Some(Key::PageDown)),
            (KeyCode::Tab, none, Some(Key::Complete)),
            (KeyCode::F(1), none, None),
        ] {
            assert_eq!(press(code, m), want, "{code:?} {m:?}");
        }
        let mut up = KeyEvent::new(KeyCode::Enter, none);
        up.kind = KeyEventKind::Release;
        assert_eq!(key_of(up), None, "letting go of Enter picks nothing");
    }
}
