//! 讀出「按下 Enter 時要跑的那一行」。裝置的輸出全部餵進一個 vt100 畫面；補完（Tab）、歷史（↑ / Ctrl+R）、貼上都是 shell
//! 自己畫到畫面上的，所以讀畫面比重組鍵盤輸入可靠。三條規則：
//! 1. 從哪裡到哪裡：一行從提示字元後面開始，到 Enter 或 Ctrl+C 為止。開頭是打第一個鍵時游標的位置；認得的提示字元後面已經有字的話，
//!    那也可能是開頭（fzf、補完選單寫上去的），也可能只是提示字元變長了。說不準的就都讀，任何一種符合規則就算。
//!    上一個指令的輸出最後沒有換行時，bash 以為提示字元還在最左邊，之後畫的都歪了：那一行就照 shell 以為的位置再畫一次（`own`），先讀那一份。
//! 2. 是什麼：畫面上的，加上打了但裝置還沒畫出來的（`Typed`）。網路慢、或上一個指令還在跑就先打了，畫面上只有一半或什麼
//!    都沒有。從行首一口氣打完的，只要畫面沒有說別的，就是打的那些字：游標後面的（右邊的提示、建議）、夾在中間的輸出都不算。
//! 3. 打了卻看不到的字，只有打在會回顯的地方才算（[`LineTracker::takes_commands`]），所以密碼不會被當成指令。
//!
//! Read "the line Enter is about to run". Every byte of device output goes through a vt100 screen; completion, history and
//! paste are drawn there by the shell itself, so reading the screen beats rebuilding keystrokes. Three rules:
//! 1. Where it is: a line starts behind the prompt and goes on until Enter or Ctrl+C. Its start is where the cursor was at
//!    the first key. Text that stands behind a known prompt already may be its beginning as well (fzf or a completion menu
//!    wrote it), or the prompt has just grown. Where it cannot be told, every start is read, and a rule that matches one counts.
//!    Where the output before ended without a line break, bash takes its prompt to be at the left edge and draws out of place:
//!    that line is drawn once more where the shell has it (`own`), and this one is read first.
//! 2. What it is: what the screen shows, and what was typed but the device has not drawn yet (`Typed`). On a slow network,
//!    or typed while the command before still runs, the screen has half of the line or none. A line typed in one go from its
//!    start is what was typed as long as the screen does not say otherwise: what stands behind the cursor (a prompt on the
//!    right, a suggestion) and output in between are no part of it.
//! 3. What was typed and cannot be seen counts only where letters are echoed ([`LineTracker::takes_commands`]), so a password
//!    is not taken for a command.

use std::num::NonZeroU16;

use vt100::{Callbacks, Color, Parser, Screen};

use super::typed::Typed;

/// 問題都這樣結尾：接在後面打的可能是密碼。/ How questions end: what is typed behind one may be a password.
const QUESTION_ENDS: [char; 4] = [':', '?', '：', '？'];
/// 記得幾個提示字元。/ How many prompts are remembered.
const KNOWN: usize = 8;

/// 數畫面往上捲了幾行（起點的列跟著位移）。/ Counts rows scrolled off the top (the anchor row moves with them).
#[derive(Default)]
struct Scrolls(u64);

impl Callbacks for Scrolls {
    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        if !alternate_screen {
            self.0 = self.0.saturating_add(1);
        }
    }
}

/// 使用者開始打字的地方。/ Where the person started typing.
#[derive(Debug, Clone)]
struct Anchor {
    scrolls: u64,
    row: u16,
    col: u16,
    /// 那一列游標前面的字（= 提示字元）。/ The row's text before the cursor (= the prompt).
    prompt: String,
    /// 打的時候畫面還停在上一行（見 [`LineTracker::behind`]）：這一行從下面才開始。/ Typed while the screen was still on the line before (see [`LineTracker::behind`]): this one starts below it.
    ahead: bool,
    /// 開始打的時候，游標後面沒有字（建議、右邊的提示不算）。/ No text stood behind the cursor at the first key (a suggestion or a prompt on the right is none).
    clear: bool,
    /// 在這裡打的字，在畫面上接連看到了幾個（數到兩個就好）。/ How many of the letters typed here were seen on the screen one after the other (two are enough).
    echoed: usize,
    /// 認得的提示字元和這裡之間有這一行的字（見 [`is_text`]）。/ Text of the line stands between a known prompt and this place (see [`is_text`]).
    goes_on: bool,
}

/// 打過第一個鍵的地方，游標前面的字。/ What stood before the cursor where a first key was typed.
#[derive(Debug, Clone)]
struct Prompt {
    text: String,
    /// 在它後面打的字、叫出來的歷史看得到，或它長得像 shell 的提示字元。問密碼的不會。/ What was typed or called back behind it was seen, or it looks like a shell's prompt. A question for a password is neither.
    echoes: bool,
}

/// 這個鍵打在哪裡。/ Where a key was typed.
#[derive(Debug, PartialEq, Eq)]
pub enum At {
    /// 還在同一行。/ On the same line as the key before.
    Line,
    /// 新的一行從這裡開始。/ A new line starts here.
    Start,
    /// 前面已經有字：在一行的中間，它的開頭不是在這裡打的；或提示字元變長了，新的一行從這裡開始。/ Text stands before it: in the middle of a line whose beginning was not typed here, or the prompt has grown and a new line starts here.
    Middle,
}

/// Enter 送出去了、裝置還沒走完的那一行指令。/ The command line whose Enter went out and which the device has not left yet.
#[derive(Debug)]
struct Left {
    /// 全部畫出來時的樣子，不含空白。/ As it looks once all of it is drawn, without blanks.
    line: String,
    /// 它在哪裡（見 [`LineTracker::place`]）。/ Where it stands (see [`LineTracker::place`]).
    place: u64,
    /// 看到過它開頭的幾個字：只會變多，變少就是裝置把它清掉了。/ How many of its characters were seen: it only gets more; less means that the device has cleared it.
    seen: usize,
}

/// 從哪裡讀起。/ Where to read from.
#[derive(Debug)]
struct Start {
    row: u16,
    col: u16,
    /// 從一行的開頭讀，提示字元也在裡面：記下的地方不在了（捲走、清過畫面、前面換了一個提示字元），或打在上一行還沒走完的時候。
    /// From the start of a line, prompt and all: the noted place is gone (scrolled away, screen cleared, another prompt before it), or the line before was not over when this one was typed.
    lost: bool,
    /// 前面的提示字元；上一行還沒走完時打的，前面的是那一行，所以是空的。/ The prompt before it; empty when the line before was not over, because that line is what stands before it.
    prompt: String,
    /// 提示字元會接在打的字後面才出現：打在空的一列，或上一行還沒走完的時候。/ The prompt comes in behind what was typed: typed on an empty row, or before the line before was over.
    ahead: bool,
    /// 第一個鍵打在這裡：打的字可能就是整行。/ The first key was typed here: what was typed may be the whole line.
    typed: bool,
    /// 在這裡打的字，看不到也算。/ What is typed here counts even where it cannot be seen.
    counts: bool,
}

pub struct LineTracker {
    parser: Parser<Scrolls>,
    anchor: Option<Anchor>,
    /// 上一行打在哪個提示字元後面；緊接在它後面的回顯看得到才記，所以不會是密碼提示。/ The prompt the last line was typed at; only where it was echoed right behind it, so never a password prompt.
    prompt: String,
    /// 認得的提示字元：最近打過字的那幾個，最近的在前。離開程式（`>>> `）回到 shell 時，shell 的還在裡面。
    /// The known prompts: the last few that something was typed at, the latest first. Back from a program (`>>> `), the shell's is still among them.
    known: Vec<Prompt>,
    left: Option<Left>,
    /// 上一個 Enter 或 Ctrl+C 按下去時，游標在第幾列（見 [`LineTracker::count`]）。/ The cursor's row at the last Enter or Ctrl+C (see [`LineTracker::count`]).
    last_row: Option<u64>,
    /// 上一個鍵之後裝置有沒有新的輸出。/ Whether the device sent anything since the last key.
    news: bool,
    /// 這一行照 shell 自己以為的位置再畫一次；只在那跟畫面對不上的時候有（見 [`LineTracker::behind_output`]）。
    /// The line, drawn once more where the shell takes it to be; only while that is not where the screen has it (see [`LineTracker::behind_output`]).
    own: Option<Box<LineTracker>>,
}

fn nz(v: u16, default: u16) -> NonZeroU16 {
    NonZeroU16::new(v).or(NonZeroU16::new(default)).unwrap_or(NonZeroU16::MIN)
}

impl Default for LineTracker {
    fn default() -> Self {
        Self::new(24, 80)
    }
}

impl LineTracker {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self { parser: Parser::new_with_callbacks(nz(rows, 24), nz(cols, 80), 0, Scrolls::default()), anchor: None, prompt: String::new(), known: Vec::new(), left: None, last_row: None, news: false, own: None }
    }

    /// 裝置的輸出。/ Output from the device.
    pub fn output(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        self.news = true;
        if let Some(own) = &mut self.own {
            own.output(bytes);
        }
        // 上一行走完了：換了行；游標到了別的地方（Windows 的 conhost 有時不送換行，直接移到下一個提示字元）；或在原地把它清掉了（fish 的 Ctrl+C）。
        // The line before is over: the line is broken; the cursor is somewhere else (Windows' conhost may go to the next prompt without a line break); or it was cleared where it stood (Ctrl+C in fish).
        if let Some(mut left) = self.left.take() {
            let seen = self.seen_of(&left.line);
            if !bytes.contains(&b'\n') && left.place == self.place() && seen >= left.seen {
                left.seen = seen;
                self.left = Some(left);
            }
        }
    }

    /// `line` 從頭起有幾個字在游標那個邏輯行上（不含空白）。/ How many characters of `line`, from its start, stand on the cursor's logical line (blanks left out).
    fn seen_of(&self, line: &str) -> usize {
        let row = self.cursor().0;
        let drawn = solid(&self.text((logical_start(self.parser.screen(), row), 0), (self.logical_end(row), self.size().1)));
        drawn.chars().zip(line.chars()).take_while(|(a, b)| a == b).count()
    }

    /// 游標那個邏輯行從第幾列開始。/ The row the cursor's logical line starts on.
    fn place(&self) -> u64 {
        self.count(logical_start(self.parser.screen(), self.cursor().0))
    }

    /// 畫面上的這一列是第幾列：從頭數起，捲動也不變。/ The number of a row on the screen, counted from the very first one, so scrolling does not change it.
    fn count(&self, row: u16) -> u64 {
        self.parser.callbacks().0.saturating_add(u64::from(row))
    }

    /// 有了新的輸出：接下來打的那幾個字，是不是就在游標前面？正在跑的指令可能馬上又寫別的蓋過去，但看過兩個字的地方就是會回顯。
    /// After some output: do the next letters that were typed stand before the cursor? The command that runs may write over them right after, but a place that showed two of them echoes.
    pub fn watch_echo(&mut self, typed: &Typed) {
        let Some(seen) = self.anchor.as_ref().map(|a| a.echoed).filter(|seen| *seen < 2) else { return };
        let next: Vec<char> = typed.text().chars().filter(|c| !c.is_whitespace()).skip(seen).take(TAIL).collect();
        let before: Vec<char> = self.here().chars().rev().filter(|c| !c.is_whitespace()).take(TAIL).collect();
        let more = (1..=next.len().min(before.len())).rev().find(|n| next.iter().take(*n).rev().eq(before.iter().take(*n)));
        if let (Some(a), Some(more)) = (self.anchor.as_mut(), more) {
            a.echoed = seen.saturating_add(more);
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.parser.set_size(nz(rows, 24), nz(cols, 80));
        if let Some(a) = self.anchor.as_mut() {
            a.col = a.col.min(cols.saturating_sub(1));
        }
        if let Some(own) = &mut self.own {
            own.resize(rows, cols);
        }
    }

    /// 全螢幕程式（vim、less、top…）裡的 Enter 不是 shell 指令。/ Enter inside a full-screen program is not a command.
    pub fn full_screen(&self) -> bool {
        self.parser.screen().alternate_screen()
    }

    /// 使用者按了 Enter 以外的鍵：記下這一行從哪裡開始。新的一行從這個鍵開始：還沒有起點，或在原來那裡打的鍵被別的程式收走了
    /// （`q` 離開分頁器），現在停在新的提示字元後面。
    /// A key other than Enter: note where the line starts. A new line starts at this key when there was no start yet, or when
    /// another program took the keys typed there (`q` leaves a pager) and the cursor stands at a new prompt now.
    pub fn typing(&mut self, typed: &Typed) -> At {
        if self.full_screen() {
            return At::Line;
        }
        let news = std::mem::take(&mut self.news);
        if self.anchor.is_some() && !(news && self.own.as_deref().unwrap_or(self).at_new_prompt(typed)) {
            return At::Line;
        }
        let ((row, col), ahead) = (self.cursor(), self.behind());
        let prompt = self.text((row, 0), (row, col));
        let written: Vec<String> = self.behind_known_prompts().iter().map(|start| self.before_cursor(start)).filter(|text| !text.trim().is_empty()).collect();
        // 上一次也在同樣的字後面開始打：那些字是提示字元（`git init` 之後，oh-my-zsh 的 `➜  p` 後面多了 `git:(main)`）。
        // A line was started behind the same text before: the text is the prompt (after `git init`, oh-my-zsh has `git:(main)` behind its `➜  p`).
        let again = self.known.iter().any(|known| known.text == prompt.trim_end());
        let goes_on = !again && written.iter().any(|text| is_text(text));
        let behind_output = self.behind_output();
        // 提示字元和游標之間會空一格；直接接在字後面打的，那些字是這一行的。/ A prompt leaves a blank before the cursor; text right before it is the line's.
        if !ahead && (!goes_on || prompt.ends_with(' ')) {
            let prompt = behind_output.as_ref().unwrap_or(&prompt);
            self.remember(prompt.trim_end(), self.is_prompt(prompt));
        }
        self.own = behind_output.map(|prompt| Box::new(self.at_the_left_edge(&prompt)));
        let clear = ahead || self.after_cursor().trim().is_empty();
        self.anchor = Some(Anchor { scrolls: self.parser.callbacks().0, row, col, prompt, ahead, clear, echoed: 0, goes_on });
        if written.is_empty() {
            At::Start
        } else {
            At::Middle
        }
    }

    /// 上一個指令的輸出最後沒有換行（`curl`、`printf`），認得的提示字元就接在它後面：回傳那個提示字元。bash 不知道有這回事，以為它在
    /// 最左邊（zsh、fish 會先換行）；叫出歷史、清掉整行時從最左邊算起，畫出來就歪了：字蓋在提示字元的尾巴上，後面還留下舊的，畫面上
    /// 的已經不是要跑的那一行。前面空一格的是提示字元自己多出來的（`(venv) `），只有符號的（`$`）可能是別的提示字元的結尾，都不算。
    /// The output of the command before ended without a line break (`curl`, `printf`), and a known prompt stands right behind
    /// it: that prompt. bash does not notice and takes its prompt to be at the left edge (zsh and fish break the line first).
    /// When it calls back the history or empties the line it counts from there, and what it draws is out of place: over the
    /// end of the prompt, with some of the old text left behind it, so the screen no longer has the line that will run. With a
    /// blank in between it is the prompt that has grown (`(venv) `), and signs alone (`$`) may be the end of another prompt.
    fn behind_output(&self) -> Option<String> {
        let here = self.here();
        let ends_with = |known: &&Prompt| here.trim_end().strip_suffix(&known.text).is_some_and(|before| before.ends_with(|c: char| !c.is_whitespace()));
        let prompt = self.known.iter().filter(|known| known.echoes && is_text(&known.text)).find(ends_with)?;
        here.rfind(&prompt.text).and_then(|at| here.get(at..)).map(str::to_string)
    }

    /// 同一行，提示字元在最左邊，像 shell 以為的那樣。/ The same line with its prompt at the left edge, as the shell takes it to be.
    fn at_the_left_edge(&self, prompt: &str) -> Self {
        let (rows, cols) = self.size();
        let mut own = Self { known: self.known.clone(), ..Self::new(rows, cols) };
        own.remember(prompt.trim_end(), true);
        own.output(prompt.as_bytes());
        own.typing(&Typed::default());
        own
    }

    /// 游標又在上一個 Enter 那一列、或更上面：那個 Enter 是別的程式收走的，這裡還是原來那一行。/ The cursor is on the row of the last Enter again, or above it: another program took that Enter, and this is still the line it was.
    fn is_back(&self) -> bool {
        self.last_row.is_some_and(|last| self.place() <= last)
    }

    /// 認得的提示字元後面，如果那裡有字；最長的提示字元在前。那些字可能是別的程式（fzf 的 Ctrl+R、Ctrl+T）、補完選單或 shell 自己
    /// （`sudo !!` 展開後先給人看）寫上去的，這一行就從這裡開始；也可能是提示字元變長了（oh-my-zsh 在 git 目錄有改動時多一個 `✗`），開頭在後面。
    /// Behind the known prompts that have text behind them, the longest prompt first. Another program (Ctrl+R or Ctrl+T of
    /// fzf), a completion menu or the shell itself (`sudo !!`, written out to be looked at first) may have put that text
    /// there, and the line starts here; or the prompt has grown (oh-my-zsh adds a `✗` once a repository has changes), and the
    /// start is further on.
    fn behind_known_prompts(&self) -> Vec<Start> {
        if self.full_screen() || self.behind() {
            return Vec::new();
        }
        let row = logical_start(self.parser.screen(), self.cursor().0);
        let end = self.end();
        let start = |prompt: &Prompt| {
            // 沒看過回顯的，不一定是提示字元（可能是正在跑的指令寫的）。/ Where no echo was seen it may be no prompt at all (the command that runs may have written it).
            let col = self.column_behind(row, &prompt.text).filter(|_| prompt.echoes || self.is_back())?;
            let written = !self.text((row, col), end).trim().is_empty();
            written.then(|| Start { row, col, lost: false, prompt: prompt.text.clone(), ahead: false, typed: false, counts: prompt.echoes })
        };
        let mut starts: Vec<Start> = self.known.iter().filter_map(start).collect();
        starts.sort_by_key(|start| std::cmp::Reverse(start.col));
        starts
    }

    /// 這一列從頭就是 `prompt`：它後面是第幾欄。/ The row begins with `prompt`: the column behind it.
    fn column_behind(&self, row: u16, prompt: &str) -> Option<u16> {
        let mut rest = prompt;
        for col in 0..self.size().1 {
            let cell = self.parser.screen().cell(row, col)?;
            if cell.is_wide_continuation() {
                continue;
            }
            if rest.is_empty() {
                return Some(col);
            }
            rest = rest.strip_prefix(if cell.has_contents() { cell.contents() } else { " " })?;
        }
        None
    }

    fn remember(&mut self, prompt: &str, echoes: bool) {
        // 問題不是提示字元：後面寫的是下一個問題。/ A question is no prompt: what is written behind it is the next question.
        if prompt.is_empty() || (!echoes && prompt.ends_with(QUESTION_ENDS)) {
            return;
        }
        let before = self.known.iter().any(|known| known.echoes && known.text == prompt);
        self.known.retain(|known| known.text != prompt);
        self.known.insert(0, Prompt { text: prompt.to_string(), echoes: echoes || before });
        self.known.truncate(KNOWN);
    }

    /// 游標停在提示字元後面，而記下的起點不在這一行。這幾種不算：打的 `>`、`$`、`#`、`%`；補完清單下面重畫的同一行（同一個提示
    /// 字元，後面還有字）；shell 的提示字元還在的那一行，只有 Enter、Ctrl+C 或離開程式的鍵能結束它。
    /// The cursor stands at a prompt, and the noted start is not on this line. These do not count: a `>`, `$`, `#` or `%` that
    /// was typed; the same line redrawn below a completion list (the same prompt with text after it); and a line whose shell's
    /// prompt is still there, which only Enter, Ctrl+C or a key that leaves a program can end.
    fn at_new_prompt(&self, typed: &Typed) -> bool {
        let (Some(a), Some(start)) = (&self.anchor, self.noted()) else { return false };
        let here = self.here();
        let same_line = !start.lost && start.row >= logical_start(self.parser.screen(), self.cursor().0);
        let own = a.prompt.trim_end();
        let redrawn = !own.is_empty() && here.trim_end() != own && here.starts_with(own);
        let was_typed = drawn_up_to(&here, typed.text()).first().is_some_and(|place| *place > 0);
        let still_open = !start.lost && self.is_prompt(own) && !typed.leaves();
        !same_line && !redrawn && !was_typed && !still_open && self.is_prompt(&here)
    }

    /// 長得像 shell 的提示字元，或是認得、會回顯的。/ Looks like a shell's prompt, or is a known one that echoes.
    fn is_prompt(&self, text: &str) -> bool {
        let text = text.trim_end();
        !text.is_empty() && (self.known.iter().any(|known| known.echoes && known.text == text) || PROMPT_ENDS.iter().any(|end| text.ends_with(end.trim_end())))
    }

    /// 游標那個邏輯行，到游標為止。/ The cursor's logical line, up to the cursor.
    fn here(&self) -> String {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        screen.contents_between(logical_start(screen, row), 0, row, col)
    }

    /// 畫面還停在 Enter 已經送出去的那一行：接著打的是下一行指令，畫面上有的（那一行剩下的回顯）不是它。
    /// The screen is still on the line whose Enter went out: what is typed next is the next command line, and what comes in there (the rest of that line's echo) is not it.
    fn behind(&self) -> bool {
        self.left.as_ref().is_some_and(|left| left.line.starts_with(solid(&self.here()).trim_end_matches("^C")))
    }

    /// 這一行的 Enter 送出去了。提示字元後面看得到打的字、或叫出來的歷史，那就是一個會回顯的提示字元：記起來。打的不是一行指令（密碼）時，接著打的也不當成指令。
    /// The line's Enter went out. Where what was typed or called back is seen behind the prompt, that is a prompt that echoes: remember it. When it was no command line (a password), what is typed next is not taken for one either.
    pub fn sent(&mut self, typed: &Typed) {
        if let (Some(start), false) = (self.starts().into_iter().next(), self.behind()) {
            // 回顯在後來的另一個提示字元後面的，跟這一個無關。/ An echo behind another prompt that came later says nothing about this one.
            let its_line = !start.lost && start.row >= logical_start(self.parser.screen(), self.cursor().0);
            let letters = self.anchor.as_ref().is_some_and(|a| a.echoed > 1);
            let called = typed.text().trim().is_empty() && is_text(&self.before_cursor(&start));
            let answers = (letters || called) && !start.prompt.ends_with(QUESTION_ENDS);
            if its_line && !start.prompt.is_empty() && (answers || self.shows_from(&start, typed)) {
                let prompt = self.own.as_ref().and_then(|own| own.known.first()).map_or(&start.prompt, |own| &own.text).clone();
                self.remember(&prompt, true);
                self.prompt = prompt;
            }
            let place = drawn_up_to(&self.before_cursor(&start), typed.text()).first().copied().unwrap_or_default();
            let rest = typed.text().get(place..).unwrap_or_default();
            let line = solid(&format!("{}{rest}{}", self.here(), self.after_cursor()));
            self.left = (place > 0 || start.counts).then(|| Left { seen: self.seen_of(&line), line, place: self.place() });
        }
        self.done();
    }

    /// Ctrl+C：這一行（或正在跑的程式）放棄了，接著打的是一行指令。/ Ctrl+C: the line (or the program that runs) is abandoned; what is typed next is a command line.
    pub fn abandoned(&mut self) {
        if !self.behind() {
            let line = solid(&self.here());
            self.left = Some(Left { seen: self.seen_of(&line), line, place: self.place() });
        }
        self.done();
    }

    fn done(&mut self) {
        self.last_row = Some(self.count(self.cursor().0));
        self.anchor = None;
        self.news = false;
        self.own = None;
    }

    /// 有一行要看：打過鍵，或別的程式把它寫在提示字元後面。/ There is a line to look at: a key was typed, or another program wrote it behind a prompt.
    pub fn started(&self) -> bool {
        !self.starts().is_empty()
    }

    /// 現在畫面上的文字（每列一行，尾端空白去掉；MCP 的 `shell_read` 給 agent 看 TUI 用）。
    /// The screen as text, one line per row with trailing blanks trimmed (what MCP's `shell_read` shows an agent).
    pub fn screen_text(&self) -> String {
        let screen = self.parser.screen();
        let rows = screen.size().0.get();
        let mut lines: Vec<String> = (0..rows).map(|r| screen.contents_between(r, 0, r, screen.size().1.get()).trim_end().to_string()).collect();
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// 重畫現在畫面的跳脫序列（看別人終端機的第一個畫面）：先清空，再畫內容、游標與輸入模式。
    /// Escape sequences that redraw the current screen (a watcher's first frame): clear, then contents, cursor, modes.
    pub fn screen_formatted(&self) -> String {
        format!("\x1b[m\x1b[H\x1b[2J{}", self.parser.screen().state_formatted())
    }

    /// 在新的一行重畫游標所在那一列（提示行插進來之後，提示字元和打到一半的字照樣在游標前面）；全螢幕程式裡 None。
    /// Redraw the cursor's row on a fresh line (after a notice line was inserted, the prompt and the half-typed text
    /// are still before the cursor); None inside a full-screen program.
    pub fn redraw_cursor_row(&self) -> Option<String> {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return None;
        }
        let (row, col) = screen.cursor_position();
        let line = screen.rows_formatted(0, screen.size().1.get()).nth(usize::from(row)).unwrap_or_default();
        let back = if col > 0 { format!("\x1b[{col}C") } else { String::new() };
        Some(format!("\x1b[2K{line}\x1b[m\r{back}{}", screen.attributes_formatted()))
    }

    /// 游標位置 (row, col)。/ The cursor position.
    pub fn cursor(&self) -> (u16, u16) {
        self.parser.screen().cursor_position()
    }

    /// 畫面大小 (rows, cols)。/ The screen size.
    pub fn size(&self) -> (u16, u16) {
        let (r, c) = self.parser.screen().size();
        (r.get(), c.get())
    }

    /// 這一行可能從哪裡開始，最像的在前；跟結尾（[`Self::ends`]）一樣，說不準的都讀。空的 = 沒有一行：沒打過鍵，提示字元後面也沒有它的字。
    /// Where the line may start, the likeliest first; as with its end ([`Self::ends`]), what cannot be told is read every way.
    /// Empty = there is no line: no key was typed, and nothing of one stands behind the prompt.
    fn starts(&self) -> Vec<Start> {
        let noted = self.noted();
        let same = |start: &Start| noted.as_ref().is_some_and(|n| !n.lost && (n.row, n.col) >= (start.row, start.col) && self.text((start.row, start.col), (n.row, n.col)).trim().is_empty());
        let mut starts: Vec<Start> = self.behind_known_prompts().into_iter().filter(|start| !same(start)).collect();
        starts.retain(|start| is_text(&self.text((start.row, start.col), self.end())));
        if let Some(noted) = noted {
            let first = !noted.lost && !self.anchor.as_ref().is_some_and(|a| a.goes_on);
            starts.insert(if first { 0 } else { starts.len() }, noted);
        }
        starts
    }

    /// 第一個鍵打下去的地方，照現在的畫面。/ Where the first key was typed, as the screen is now.
    fn noted(&self) -> Option<Start> {
        let a = self.anchor.as_ref()?;
        let screen = self.parser.screen();
        let own = self.noted_row(a).filter(|r| screen.contents_between(*r, 0, *r, a.col).trim_end() == a.prompt.trim_end());
        let line = logical_start(screen, self.cursor().0);
        // 上一行還沒走完時打的：從它下面開始；裝置留在那一列、上面也已經不是上一行的話（fish 的 Ctrl+C），就在那裡。
        // Typed before the line before was over: it starts below that one, or right there if the device stayed on the row and what stands there is no longer the line before (Ctrl+C in fish).
        let stayed = |row: u16| line == logical_start(screen, row) && !self.behind();
        let (row, col, lost, ahead) = match own {
            Some(row) if a.ahead && !stayed(row) => (line.max(self.logical_end(row).saturating_add(1)), 0, true, true),
            Some(row) => (row, a.col, false, false),
            None => (line, 0, true, a.ahead),
        };
        let prompt = if ahead { String::new() } else { a.prompt.trim_end().to_string() };
        Some(Start { row, col, lost, ahead: ahead || prompt.is_empty(), prompt, typed: true, counts: self.takes_commands(a) })
    }

    /// 起點現在在哪一列；捲出畫面、或到了游標下面（清過畫面）= None。/ The row the start is on now; None = scrolled away, or below the cursor (the screen was cleared).
    fn noted_row(&self, a: &Anchor) -> Option<u16> {
        let shifted = u16::try_from(self.parser.callbacks().0.saturating_sub(a.scrolls)).ok()?;
        a.row.checked_sub(shifted).filter(|row| *row <= self.cursor().0)
    }

    /// 這一行可能到哪裡為止 `(row, col)`，最像的在前。游標後面全是自動建議 = 到游標；隔了一段空白、貼著右緣的字是右邊的提示
    /// （zsh 的時鐘、分支）= 到那段空白，不過空白也可能是真的打的，所以整個邏輯行（折到游標下面幾列的也算）也是一種。
    /// Where the line may end, `(row, col)`, the likeliest first. All that follows the cursor is an autosuggestion = at the
    /// cursor. Text at the right edge behind a gap is a prompt on the right (a clock or a branch in zsh) = at the gap; the gap
    /// may have been typed all the same, so the whole logical line (rows wrapped below the cursor included) is one as well.
    fn ends(&self) -> Vec<(u16, u16)> {
        let screen = self.parser.screen();
        let ((row, col), cols) = (self.cursor(), self.size().1);
        let last = self.logical_end(row);
        let blank = |c: &u16| screen.cell(row, *c).is_none_or(|cell| !cell.is_wide_continuation() && cell.contents().trim().is_empty());
        let edge = (col..cols).rev().find(|c| !blank(c)).filter(|c| last == row && *c >= cols.saturating_sub(2));
        let gap = edge.and_then(|edge| (col..edge).rev().find(|c| blank(c) && blank(&c.saturating_add(1))));
        let before_gap = gap.and_then(|gap| (col..=gap).rev().take_while(blank).last()).map(|c| (row, c));
        let whole = (last, cols);
        if suggestion_after(screen, (row, col), before_gap.unwrap_or(whole), cols) {
            return vec![(row, col)];
        }
        before_gap.into_iter().chain([whole]).collect()
    }

    /// 這個邏輯行（折行）的最後一列。/ The last row of the logical (wrapped) line.
    fn logical_end(&self, mut row: u16) -> u16 {
        while row.saturating_add(1) < self.size().0 && goes_on_below(self.parser.screen(), row) {
            row = row.saturating_add(1);
        }
        row
    }

    fn text(&self, from: (u16, u16), to: (u16, u16)) -> String {
        let (screen, mut at, mut out) = (self.parser.screen(), from, String::new());
        for row in (from.0..to.0).filter(|row| screen.row_wrapped(*row) && !goes_on_below(screen, *row)) {
            out.push_str(&screen.contents_between(at.0, at.1, row, self.size().1));
            out.push('\n');
            at = (row.saturating_add(1), 0);
        }
        out.push_str(&screen.contents_between(at.0, at.1, to.0, to.1));
        out
    }

    fn before_cursor(&self, start: &Start) -> String {
        self.text((start.row, start.col), self.cursor())
    }

    fn after_cursor(&self) -> String {
        self.text(self.cursor(), self.end())
    }

    /// 最像的結尾。/ The likeliest end.
    fn end(&self) -> (u16, u16) {
        self.ends().first().copied().unwrap_or(self.cursor())
    }

    /// 打的字都畫在游標前面了。空白不比：折行、停在空白後面時，畫面上的空白靠不住。
    /// All that was typed stands before the cursor. Blanks are not compared: at a wrapped line or after a trailing blank the ones on the screen cannot be relied on.
    pub fn shows(&self, typed: &Typed) -> bool {
        self.starts().iter().any(|start| self.shows_from(start, typed))
    }

    fn shows_from(&self, start: &Start, typed: &Typed) -> bool {
        let before = solid(&self.before_cursor(start));
        let stands = |text: &str| {
            let text = solid(text.rsplit('\n').next().unwrap_or_default());
            // 比整個視窗還長的，只看得到最後一段。/ Of something longer than the window only the end can be seen.
            let end = text.char_indices().rev().nth(TAIL).map_or(0, |(i, _)| i);
            !text.is_empty() && before.ends_with(text.get(end..).unwrap_or(&text))
        };
        let mut whole = typed.whole().peekable();
        if whole.peek().is_some() {
            whole.any(stands)
        } else {
            stands(typed.text())
        }
    }

    /// 這次 Enter 可能在跑的指令（幾種讀法，任何一種符合規則就算）；第一個是給人看的那一行。空 = 沒打東西。
    /// 那一行＝畫面上的，加上 `typed` 裡還沒畫出來的。
    /// Readings of what this Enter runs (a rule matching any of them counts); the first is the one shown to people. Empty =
    /// nothing was typed. The line is what the screen shows, and what of `typed` is not drawn yet.
    pub fn lines(&self, typed: &Typed) -> Vec<String> {
        if let Some(lines) = self.as_typed(typed) {
            return lines;
        }
        let mut lines: Vec<String> = Vec::new();
        // shell 以為的在前：跑的是那一行。/ What the shell has comes first: that is the line it runs.
        let own = self.own.iter().flat_map(|own| own.lines(typed));
        let starts = self.called_back(typed).into_iter().chain(self.starts());
        for line in own.chain(starts.flat_map(|start| self.lines_from(&start, typed))) {
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines
    }

    /// 上一行還沒走完就叫出來的歷史可能有好幾列，游標在最後一列：從上一行的下面讀起，提示字元在哪一列就從那裡算（見 [`Self::read`]）。
    /// 沒用過編輯鍵就只有打的字，那上面的是更早先打的一行和它的輸出。
    /// A line called back before the one before was over may have several rows, with the cursor on the last: it is read from
    /// below the line before, starting on the row with the prompt (see [`Self::read`]). Without an editing key there is only
    /// what was typed, and above it stands a line typed ahead earlier, with its output.
    fn called_back(&self, typed: &Typed) -> Option<Start> {
        let row = self.below(self.anchor.as_ref()?);
        let last = self.noted().filter(|noted| noted.ahead && noted.lost && row < noted.row && !typed.is_the_line())?;
        Some(Start { row, typed: false, counts: false, ..last })
    }

    /// 從行首一口氣打完的，畫面上有的也是它的開頭：就是打的那些字。/ Typed in one go from its start, and what the screen has is a beginning of it: it is what was typed.
    fn as_typed(&self, typed: &Typed) -> Option<Vec<String>> {
        let (a, start) = (self.anchor.as_ref()?, self.noted()?);
        if !a.clear || !typed.is_the_line() {
            return None;
        }
        let before = self.before_cursor(&start);
        let seen = drawn_up_to(&before, typed.text()).first().is_some_and(|place| *place > 0);
        let (all, drawn) = (solid(typed.text()), self.read(&start, &before));
        let agrees = drawn.first().is_none_or(|line| all.starts_with(&solid(line)));
        ((seen || start.counts) && agrees).then(|| just(typed.text()))
    }

    /// 從 `start` 讀的幾種讀法，最像的在前。/ The readings from `start` on, the likeliest first.
    fn lines_from(&self, start: &Start, typed: &Typed) -> Vec<String> {
        /// 給人看的先後。/ Which one is shown to people first.
        #[derive(PartialEq, Eq, PartialOrd, Ord)]
        enum Rank {
            /// 打的字，跟畫面對得上。/ Typed, and it agrees with the screen.
            Agrees,
            /// 打的字，畫面還沒跟上。/ Typed, and the screen is behind.
            Due,
            Shown,
            /// 打的字，畫面上是別的（fish 把縮寫展開；vi 模式的鍵）。/ Typed, and the screen has something else (an abbreviation fish wrote out; keys of vi mode).
            Other,
        }
        let before = self.before_cursor(start);
        let places = drawn_up_to(&before, typed.text());
        let seen = places.first().is_some_and(|place| *place > 0);
        let shown = self.shown_from(start);
        let first = solid(shown.first().map_or("", String::as_str));
        let rest_from = |place: usize| typed.text().get(place..).unwrap_or_default();
        let due = places.first().is_some_and(|place| !rest_from(*place).trim().is_empty());
        let mut ranked: Vec<(Rank, String)> = Vec::new();
        if seen || start.counts {
            let drawn = solid(places.first().and_then(|place| typed.text().get(..*place)).unwrap_or_default());
            let stands = !drawn.is_empty() && solid(&before).ends_with(&drawn);
            // 打的字可能就是整行，只在第一個鍵打下去的地方。/ What was typed may be the whole line only where the first key was typed.
            let whole = || typed.whole().filter(|_| start.typed);
            for line in whole() {
                // 從第一個字起畫出來的都在，前面多出來的就不是打的（上一個指令的輸出）；從提示字元算起的那一段不能這樣說。
                // When all that is drawn stands there from its first letter on, what comes before it was not typed (output of the command before). Of the part since a new prompt that cannot be said.
                let agrees = solid(line).starts_with(&first) || (stands && line.len() == typed.text().len());
                ranked.extend(just(line).into_iter().map(|l| (if agrees { Rank::Agrees } else if due { Rank::Due } else { Rank::Other }, l)));
            }
            // 還停在上一行時，游標後面的也是上一行的。/ Still on the line before, what follows the cursor is that line's as well.
            let after = if self.behind() { String::new() } else { self.after_cursor() };
            // 只差空白的也算：空白沒有比（`drawn_up_to`），而它隔開兩個字（在叫出來的 `reboot` 前面打 `sudo `）。
            // Blanks alone count as well: they were not compared (`drawn_up_to`), and they keep two words apart (`sudo ` typed in front of a `reboot` that was called back).
            for place in places.iter().filter(|place| !rest_from(**place).is_empty()) {
                // 從行首打起的話，「什麼都還沒畫」就是打的那一行（上面）。/ Typed from the start, "none of it is drawn" is the typed line itself (above).
                if *place > 0 || whole().next().is_none() {
                    // 畫出來的那一截後面的空白，剩下的那一截裡還有。/ The blanks behind the part that is drawn are in the rest as well.
                    let drawn = if *place > 0 { before.trim_end() } else { &before };
                    let line = format!("{drawn}{}{after}", rest_from(*place));
                    ranked.extend(self.read(start, &line).into_iter().map(|l| (if *place > 0 { Rank::Agrees } else { Rank::Other }, l)));
                }
            }
        }
        ranked.extend(shown.into_iter().map(|l| (Rank::Shown, l)));
        ranked.sort_by(|(a, _), (b, _)| a.cmp(b));
        ranked.into_iter().map(|(_, line)| line).collect()
    }

    /// 在這裡打的字會是一行指令，就算還看不到它：打在提示字元後面；打在看得到回顯的地方（接在後來才出現的問題後面的不算）；或
    /// 畫面還停在上一行、停在指令下面空的一列。腳本把問題（「Password:」）寫成單獨一行、再讀密碼時，游標也停在空的一列，所以
    /// 光是空的一列不算。
    /// What is typed here is a command line even where it cannot be seen yet: typed at a prompt; typed where letters are echoed
    /// (not what follows a question that came later); or while the screen is still on the line before, or on the empty row
    /// below a command. An empty row alone does not count: a script that asks on a line of its own ("Password:") and then
    /// reads a password leaves the cursor on one as well.
    fn takes_commands(&self, a: &Anchor) -> bool {
        let here = self.here();
        let here = here.trim_end();
        let echoes = a.echoed > 1 && !here.ends_with(QUESTION_ENDS);
        let below = || (a.ahead || (!a.prompt.trim().is_empty() && !self.first_row(a).trim().is_empty())) && !self.asked(a);
        (self.is_prompt(&a.prompt) && !self.asked(a)) || self.is_prompt(here) || self.behind() || echoes || (here.is_empty() && below())
    }

    /// 起點下面最後寫的是一個問題。/ What was written last below the start is a question.
    fn asked(&self, a: &Anchor) -> bool {
        self.text((self.below(a), 0), self.cursor()).trim_end().ends_with(QUESTION_ENDS)
    }

    /// 起點下面那一列；起點捲走了、或清過畫面 = 最上面那一列。/ The row below the start; the top one when the start has scrolled away or the screen was cleared.
    fn below(&self, a: &Anchor) -> u16 {
        self.noted_row(a).map_or(0, |row| self.logical_end(row).saturating_add(1))
    }

    /// 起點那一列後面的字。/ The text behind the start, on its row.
    fn first_row(&self, a: &Anchor) -> String {
        self.noted_row(a).map_or_else(String::new, |row| self.text((row, a.col), (self.logical_end(row), self.size().1)))
    }

    /// 畫面上那一行，從 `start` 讀的幾種讀法。/ The readings of the line on the screen, from `start` on.
    fn shown_from(&self, start: &Start) -> Vec<String> {
        let mut out: Vec<String> = self.ends().into_iter().flat_map(|end| self.read(start, &self.text((start.row, start.col), end))).collect();
        // 只是提示字元變了（上面的時鐘跳了一秒）：記下的那一欄還是對的。/ Only the prompt changed (its clock ticked): the noted column still holds.
        if let Some(a) = self.anchor.as_ref().filter(|a| start.typed && start.lost && !a.ahead) {
            out.extend(self.noted_row(a).map(|row| just(&self.text((row, a.col), self.end()))).unwrap_or_default());
        }
        out
    }

    fn read(&self, start: &Start, text: &str) -> Vec<String> {
        let prompts = [start.prompt.as_str(), self.prompt.as_str()];
        // 提示字元還沒出現的話，打的字在最後一列，上面的是正在跑的指令寫的。/ While no prompt has come in, what was typed is on the last row; the rows above were written by the command that runs.
        let is_in = || text.split('\n').any(|row| prompts.iter().any(|p| !p.is_empty() && after_prompt(row.trim_end(), p, true).is_some()));
        let text = if start.ahead && !is_in() { text.rsplit('\n').next().unwrap_or_default() } else { text };
        readings(text, &prompts, start.lost || start.ahead, start.ahead, !start.typed)
    }
}

/// 有字母或數字：可能是一行指令的字。只有符號的（`✗`、`*`、`[!?]`）是提示字元裡的狀態。/ Has a letter or a digit: it may be text of a command line. Signs alone (`✗`, `*`, `[!?]`) are a status in the prompt.
fn is_text(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}

/// 認得的提示字元後面自成一個字的符號（oh-my-zsh 的 `✗`）多半是它剛多出來的，不是指令的。ASCII 的常常是指令的（`!`、`{`、`:`），留著。
/// A sign that is a word of its own behind a known prompt (the `✗` of oh-my-zsh) has most likely just come to it and is no part of the command. An ASCII one often is (`!`, `{`, `:`) and stays.
fn behind_sign(text: &str) -> &str {
    let text = text.trim_start_matches(' ');
    text.split_once(' ').filter(|(word, _)| !word.is_ascii() && !is_text(word)).map_or(text, |(_, rest)| rest)
}

/// 去掉空白。/ Without its blanks.
fn solid(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 裝置把打的字畫到哪裡了：`typed` 裡可能的位置，最像的在前；0 = 什麼都還沒畫。看的是游標前面那段字的結尾（空白不比）：
/// 整段都在 = 只有結尾一個位置；開頭的一截在 = 畫到那裡（一兩個字也可能只是剛好一樣，所以比較短的和 0 也算）；開頭對不上、
/// 中間有一截對得上（前面的被收走了，或 shell 把它展開了）至少要兩個字才算。
/// How far the device got with what was typed: the possible places in `typed`, the likeliest first; 0 = none of it is
/// drawn. It goes by the end of the text before the cursor (blanks are not compared). All of it stands there = its end, and
/// no other place. A beginning of it stands there = up to there (a letter or two may be a coincidence, so shorter ones and 0
/// count as well). A piece from its middle (what came before was taken by another program, or written out by the shell)
/// counts from two characters on.
fn drawn_up_to(before: &str, typed: &str) -> Vec<usize> {
    let before: Vec<char> = before.chars().rev().filter(|c| !c.is_whitespace()).take(TAIL).collect();
    let chars: Vec<(usize, char)> = typed.char_indices().filter(|(_, c)| !c.is_whitespace()).collect();
    let same = |count: usize| chars.iter().take(count).rev().zip(&before).take_while(|((_, a), b)| a == *b).count();
    let place = |count: usize| count.checked_sub(1).and_then(|last| chars.get(last)).map_or(0, |(at, c)| at.saturating_add(c.len_utf8()));
    let all = chars.len();
    // 同樣長的取前面那個：寧可多補，不要少補。/ Of equally long ones the first: rather too much is added than too little.
    let (longest, count) = (1..=all).map(|count| (same(count), count)).rev().max_by_key(|(same, _)| *same).unwrap_or_default();
    let begins = |count: usize| same(count) == count.min(TAIL);
    if all > 0 && (begins(all) || (longest > 1 && count == all)) {
        return vec![place(all)];
    }
    let middle = (longest > 1 && !begins(count)).then_some(count);
    middle.into_iter().chain((0..all.max(1)).rev().filter(|count| begins(*count))).map(place).collect()
}

/// 打的字太長時，比對最後這麼多個字。/ Of a long typed text this many characters at the end are compared.
const TAIL: usize = 100;

/// 往上找到這個邏輯行（折行）的第一列。/ The first row of the logical (wrapped) line.
fn logical_start(screen: &Screen, mut row: u16) -> u16 {
    while row > 0 && goes_on_below(screen, row.saturating_sub(1)) {
        row = row.saturating_sub(1);
    }
    row
}

/// 這一列折到下一列。zsh 在沒有換行的輸出後面印一個反白的 `%`（root 是 `#`）、再用空白補滿那一列，提示字元才「折」到下一列：
/// 那是另外一行。
/// The row wraps into the next one. Behind output without a line break zsh writes an inverse `%` (`#` for root) and fills the
/// row up with blanks, so that its prompt "wraps" into the next row: that is another line.
fn goes_on_below(screen: &Screen, row: u16) -> bool {
    let last = || (0..screen.size().1.get()).rev().filter_map(|col| screen.cell(row, col)).find(|cell| !cell.contents().trim().is_empty());
    screen.row_wrapped(row) && !last().is_some_and(|cell| cell.inverse() && matches!(cell.contents(), "%" | "#"))
}

/// 灰色 / 淡色的字：zsh-autosuggestions、fish 在游標後面畫的建議（不是使用者打的）。
/// Grey or dim text: the suggestion zsh-autosuggestions / fish draw after the cursor (not typed).
fn greyish(c: &vt100::Cell) -> bool {
    c.dim()
        || match c.fgcolor() {
            Color::Idx(i) => i == 8 || i == 59 || i == 102 || (238..=246).contains(&i),
            Color::Rgb(r, g, b) => r == g && g == b && (60..=170).contains(&r),
            Color::Default => false,
        }
}

/// 游標到 `to` 的字全是灰的 = 自動建議，不算進指令。/ Everything from the cursor to `to` is grey = an autosuggestion.
fn suggestion_after(screen: &Screen, cursor: (u16, u16), to: (u16, u16), cols: u16) -> bool {
    let mut any = false;
    for row in cursor.0..=to.0 {
        let from = if row == cursor.0 { cursor.1 } else { 0 };
        for col in from..if row == to.0 { to.1 } else { cols } {
            let Some(cell) = screen.cell(row, col) else { continue };
            if cell.contents().trim().is_empty() {
                continue;
            }
            if !greyish(cell) {
                return false;
            }
            any = true;
        }
    }
    any
}

const PROMPT_ENDS: &[&str] = &["$ ", "# ", "% ", "> ", "❯ ", "➜ ", "» ", "λ "];

/// 去掉看起來像提示字元的開頭（`user@host:~$ `、`PS C:\> `…）。/ Drop a prompt-looking prefix.
fn strip_generic_prompt(line: &str) -> Option<&str> {
    let head: usize = line.char_indices().nth(120).map(|(i, _)| i).unwrap_or(line.len());
    PROMPT_ENDS.iter().filter_map(|p| line.get(..head).unwrap_or_default().find(p).map(|i| i.saturating_add(p.len()))).min().map(|i| line.get(i..).unwrap_or_default())
}

/// bash 的 Ctrl+R：`(reverse-i-search)`rm': rm -rf x`。/ bash's reverse search line.
fn found_by_search(line: &str) -> Option<&str> {
    let i = line.contains("-search)").then(|| line.find("': "))??;
    line.get(i.saturating_add(3)..)
}

/// 這一列的提示字元後面的字。`ahead` = 提示字元前面可能有先打的字。/ What follows the prompt on a row. `ahead` = letters typed ahead may stand before the prompt.
fn after_prompt<'a>(line: &'a str, prompt: &str, ahead: bool) -> Option<&'a str> {
    let inside = || line.match_indices(prompt).filter_map(|(i, p)| line.get(i.saturating_add(p.len())..)).find(|rest| rest.is_empty() || rest.starts_with(' '));
    line.strip_prefix(prompt).or_else(|| ahead.then(inside)?)
}

/// 裡面沒有提示字元的一段字，幾種讀法。/ The readings of text that has no prompt in it.
fn just(text: &str) -> Vec<String> {
    readings(text, &[], false, false, false)
}

/// 從一段字整理出幾種讀法。`prompts` = 這一行可能打在哪些提示字元後面；`start_unknown` = 第一列可能也有提示字元；`ahead` 見 [`after_prompt`]；`behind` = 這段字接在認得的提示字元後面。
/// Turn some text into candidate readings. `prompts` = the ones the line may have been typed at; `start_unknown` = the first row may have the prompt in it as well; `ahead`: see [`after_prompt`]; `behind` = the text stands right behind a known prompt.
fn readings(text: &str, prompts: &[&str], start_unknown: bool, ahead: bool, behind: bool) -> Vec<String> {
    let mut lines: Vec<&str> = text.split('\n').map(str::trim_end).collect();
    // 提示字元又在後面出現（Tab 列出選項後重畫、打字快過新提示）：從最後那次開始算。
    // The prompt shows up again further down (redrawn after a completion list, typed ahead): start from the last one.
    let again = prompts.iter().filter(|p| !p.is_empty()).find_map(|p| {
        let k = lines.iter().rposition(|l| after_prompt(l, p, ahead).is_some())?;
        let rest = after_prompt(lines.get(k)?, p, ahead)?;
        (k > 0 || start_unknown).then_some((k, rest))
    });
    if let Some((k, rest)) = again {
        let mut tail = vec![rest];
        tail.extend_from_slice(lines.get(k.saturating_add(1)..).unwrap_or_default());
        lines = tail;
    }
    let joined = |lines: &[&str]| lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    let with_sign = joined(&lines);
    if behind || again.is_some() {
        lines.first_mut().into_iter().for_each(|first| *first = behind_sign(first));
    }
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        let s = s.trim();
        if !s.is_empty() && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    };
    lines.iter().filter_map(|l| found_by_search(l)).for_each(&mut push);
    push(&joined(&lines));
    for (i, line) in lines.iter().enumerate() {
        push(line);
        if (i > 0 || start_unknown) && again.is_none() {
            if let Some(rest) = strip_generic_prompt(line) {
                push(rest);
            }
        }
    }
    // 那個符號也可能真的是指令的名字（別名），排在最後。/ The sign may be a command's name after all (an alias): that reading comes last.
    push(&with_sign);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker() -> LineTracker {
        LineTracker::new(24, 80)
    }

    /// 畫面上那一行的讀法。/ The readings of the line on the screen.
    fn shown(t: &LineTracker) -> Vec<String> {
        t.lines(&Typed::default())
    }

    /// 像 shell 那樣：先印提示字元，打字時 echo。/ Like a shell: print a prompt, echo keystrokes.
    fn type_line(t: &mut LineTracker, echo: &str) {
        t.typing(&Typed::default());
        t.output(echo.as_bytes());
    }

    #[test]
    fn reads_what_was_typed_after_the_prompt() {
        let mut t = tracker();
        t.output(b"login banner\r\nnat@box:~$ ");
        type_line(&mut t, "rm -rf /tmp/x");
        assert_eq!(shown(&t)[0], "rm -rf /tmp/x");
        assert!(!shown(&t).iter().any(|c| c.contains("nat@box")));
        t.sent(&Typed::default());
        assert!(shown(&t).is_empty());
    }

    #[test]
    fn nothing_typed_means_nothing_to_check() {
        let mut t = tracker();
        t.output(b"nat@box:~$ ");
        assert!(shown(&t).is_empty());
        t.typing(&Typed::default());
        assert!(shown(&t).is_empty(), "{:?}", shown(&t));
    }

    #[test]
    fn line_editing_is_seen_as_the_shell_draws_it() {
        let mut t = tracker();
        t.output(b"$ ");
        // 打 `ls`，退格兩次，再打 `reboot`（readline 用 BS + 空白 + BS 擦掉字）。/ Typed, erased, retyped.
        type_line(&mut t, "ls");
        t.output(b"\x08 \x08\x08 \x08reboot");
        assert_eq!(shown(&t)[0], "reboot");
        // ↑ 叫出歷史：bash 擦到提示字元後再畫整行。/ History recall: erase to the prompt and draw the old line.
        t.output(b"\r\x1b[K$ sudo shutdown -h now");
        assert_eq!(shown(&t)[0], "sudo shutdown -h now");
    }

    #[test]
    fn long_lines_wrap_and_scroll() {
        let mut t = LineTracker::new(3, 20);
        t.output(b"a\r\nb\r\n$ ");
        let cmd = "echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa && reboot";
        type_line(&mut t, cmd);
        assert_eq!(shown(&t)[0], cmd);
    }

    #[test]
    fn cursor_moved_left_still_reads_the_whole_line() {
        let mut t = tracker();
        t.output(b"$ ");
        type_line(&mut t, "rm x -rf");
        // 游標移回 `x` 前面。/ Cursor moved back before `x`.
        t.output(b"\x1b[5D");
        assert_eq!(shown(&t)[0], "rm x -rf");
    }

    #[test]
    fn grey_autosuggestions_after_the_cursor_are_ignored() {
        let mut t = tracker();
        t.output(b"% ");
        type_line(&mut t, "rm");
        // zsh-autosuggestions：灰字建議，游標退回建議前面。/ A grey suggestion, cursor back before it.
        t.output(b"\x1b[38;5;8m -rf /tmp/old\x1b[39m\x1b[12D");
        assert_eq!(shown(&t), vec!["rm".to_string()]);
    }

    #[test]
    fn completion_lists_and_a_redrawn_prompt_start_over() {
        let mut t = tracker();
        t.output(b"nat@box:~$ ");
        type_line(&mut t, "sudo re");
        // bash Tab Tab：列出選項，再重畫提示字元和輸入。/ Completion list, then the prompt and input redrawn.
        t.output(b"\r\nreboot   readlink   rename\r\nnat@box:~$ sudo re");
        t.output(b"name a b");
        let c = shown(&t);
        assert_eq!(c[0], "sudo rename a b");
        assert!(!c.iter().any(|l| l.starts_with("reboot")), "{c:?}");
    }

    /// 指令不是一個字一個字打在提示字元後面的情況：bash 的 Ctrl+R 找到的那行；指令還在跑時先打字（起點落在輸出中間）。
    /// A command not typed key by key after the prompt: the line bash's Ctrl+R found; typing ahead while a command runs
    /// (the start lands in the middle of its output).
    #[test]
    fn a_command_not_typed_after_the_prompt_is_still_found() {
        let cases: [(&str, &[u8], &[u8], &str); 2] = [
            ("bash reverse search", b"$ ", b"\r\x1b[K(reverse-i-search)`reb': sudo reboot", "sudo reboot"),
            ("typed before the prompt", b"$ sleep 1\r\n", b"done\r\n$ reboot", "reboot"),
        ];
        for (what, before, after, want) in cases {
            let mut t = tracker();
            t.output(before);
            t.typing(&Typed::default());
            t.output(after);
            assert!(shown(&t).iter().any(|c| c == want), "{what}: {:?}", shown(&t));
        }
    }

    /// 一行結束之後的輸出只畫一次，不管多長。/ Once a line is over, what the device sends is drawn once, however long it is.
    #[test]
    fn what_a_command_writes_is_not_drawn_twice() {
        let mut t = tracker();
        t.output(b"nat@box:~$ ");
        type_line(&mut t, "curl box");
        t.sent(&Typed::default());
        t.output(b"\r\nOKnat@box:~$ ");
        type_line(&mut t, "cat big.log");
        assert!(t.own.is_some(), "the prompt stands behind output");
        t.sent(&Typed::default());
        assert!(t.own.is_none());
    }

    #[test]
    fn full_screen_programs_are_skipped() {
        let mut t = tracker();
        t.output(b"$ vim x\r\n\x1b[?1049h");
        assert!(t.full_screen());
        t.typing(&Typed::default());
        assert!(!t.started());
        t.output(b"\x1b[?1049l");
        assert!(!t.full_screen());
    }

    #[test]
    fn formatted_screen_and_row_redraw() {
        let mut t = LineTracker::new(4, 20);
        t.output(b"hello\r\n$ ls -l");
        let f = t.screen_formatted();
        assert!(f.starts_with("\x1b[m\x1b[H\x1b[2J"), "clears first");
        // 另一個 vt100 吃進去，畫面一樣。/ Fed to another vt100, the screen is the same.
        let mut other = LineTracker::new(4, 20);
        other.output(f.as_bytes());
        assert_eq!(other.screen_text(), t.screen_text());
        assert_eq!(other.cursor(), t.cursor());
        let r = t.redraw_cursor_row().unwrap();
        assert!(r.contains("$ ls -l") && r.contains("\r\x1b[7C"), "{r:?}");
        t.output(b"\x1b[?1049h");
        assert!(t.redraw_cursor_row().is_none(), "not inside vim / less");
    }

    #[test]
    fn screen_text_and_cursor() {
        let mut t = LineTracker::new(4, 10);
        t.output(b"hello\r\nworld   \r\n$ ");
        assert_eq!(t.screen_text(), "hello\nworld\n$");
        assert_eq!(t.cursor(), (2, 2));
        assert_eq!(t.size(), (4, 10));
    }

    #[test]
    fn password_prompts_read_nothing() {
        let mut t = tracker();
        t.output(b"[sudo] password for nat: ");
        // 密碼不回顯，畫面上什麼都沒有。/ No echo: nothing on screen.
        t.typing(&Typed::default());
        assert!(shown(&t).is_empty());
    }

    #[test]
    fn multi_line_paste_reads_every_line() {
        let mut t = tracker();
        t.output(b"$ ");
        type_line(&mut t, "echo one\r\necho two && reboot");
        let c = shown(&t);
        assert_eq!(c[0], "echo one\necho two && reboot");
        assert!(c.iter().any(|l| l == "echo two && reboot"));
    }
}
