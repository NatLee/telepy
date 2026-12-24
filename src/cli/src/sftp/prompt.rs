//! 提示那一行在終端機上：模式、按鍵、重畫、視窗大小、`Ctrl+Z`、終端機不見了。那一行的內容在 `line.rs`。
//!
//! 終端機的模式每次都從原本的那一份算出來再整個設上去（[`set`]），不靠「還原上一次的」：中間可能被 `Ctrl+Z` 停住過、
//! 被 `!command` 改過。指令在跑的時候不顯示打的字（不然會印在進度中間），但留著：回到提示就照打的順序讀到。
//! 還沒輪到的按鍵在兩個地方：終端機裡（還沒讀），與 [`Ahead`]（讀了、還沒用）。
//!
//! The prompt's line on the terminal: modes, keys, drawing, the window's size, `Ctrl+Z`, a terminal that went away. What is
//! on the line is up to `line.rs`.
//!
//! The terminal's mode is worked out from the original one each time and set as a whole ([`set`]), never "put back what
//! was there": it may have been stopped by `Ctrl+Z` or changed by a `!command` in between. While a command runs what is
//! typed is not shown (it would land in the middle of the progress) but kept: back at the prompt it is read in order.
//! Keys whose turn has not come are in two places: in the terminal (not read yet) and in [`Ahead`] (read, not used yet).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::line::{Did, Key, Line, Prompt};
use crate::color::{self, Stream};
#[cfg(unix)]
use crate::xfer::link::Background;
use crate::{picture, pick, table, ui};

/// 終端機現在照哪一種。/ Which way the terminal works now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// 原本的樣子：給這台電腦的 shell、離開的時候。/ As it was: for this computer's shell, and when leaving.
    Before,
    /// 打字：按一個鍵來一個鍵，Ctrl+C 也只是一個鍵。/ Typing: each key comes at once, and Ctrl+C is a key like any other.
    Typing,
    /// 指令在跑：打的字留著、不顯示；Ctrl+C 與 Ctrl+Z 照常是訊號。Ctrl+\ 不是：它讓程式當場死掉，暫存檔與這個模式都留在那裡。
    /// A command runs: what is typed is kept but not shown; Ctrl+C and Ctrl+Z are signals as usual. Ctrl+\ is not: it kills on the spot, leaving the temporary file and this very mode behind.
    Running,
}

static NOW: AtomicU8 = AtomicU8::new(Mode::Before as u8);
/// 被 `Ctrl+Z` 停住過：游標已經不在提示那一行了。/ Stopped by `Ctrl+Z` meanwhile: the cursor is no longer on the prompt's line.
static WENT_ON: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
static BEFORE: std::sync::OnceLock<libc::termios> = std::sync::OnceLock::new();
#[cfg(windows)]
static BEFORE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

#[cfg(unix)]
fn now() -> Mode {
    match NOW.load(Ordering::SeqCst) {
        n if n == Mode::Typing as u8 => Mode::Typing,
        n if n == Mode::Running as u8 => Mode::Running,
        _ => Mode::Before,
    }
}

pub fn set(mode: Mode) {
    NOW.store(mode as u8, Ordering::SeqCst);
    apply(mode);
}

/// 不在前景的時候終端機是別人的（shell、在問密碼的 ssh）：不碰。碰了整個程式會被停住。
/// Out of the foreground the terminal is somebody else's (the shell's, that of an ssh asking for a password) and left alone: touching it would stop the whole program.
#[cfg(unix)]
fn apply(mode: Mode) {
    let Some(before) = BEFORE.get().filter(|_| ui::in_front()) else { return };
    // 剛好在這一刻換了人也不會停住。/ Not even when it changes hands at this very moment.
    let _stays = Background::calls();
    let mut new = *before;
    if mode != Mode::Before {
        new.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ECHONL);
        for (at, value) in [(libc::VMIN, 1), (libc::VTIME, 0)] {
            if let Some(slot) = new.c_cc.get_mut(at) {
                *slot = value;
            }
        }
    }
    if mode == Mode::Running {
        if let Some(slot) = new.c_cc.get_mut(libc::VQUIT) {
            *slot = libc::_POSIX_VDISABLE;
        }
    }
    if mode == Mode::Typing {
        // 輸出不動（`\n` 照樣換行）：別的執行緒印字不必管現在是哪一種。/ Output stays as it is (`\n` still begins a line): other threads print without knowing which mode this is.
        new.c_lflag &= !(libc::ISIG | libc::IEXTEN);
        new.c_iflag &= !(libc::IXON | libc::ICRNL | libc::INLCR | libc::IGNCR | libc::ISTRIP | libc::BRKINT | libc::PARMRK | libc::INPCK);
    }
    // SAFETY: a plain call on this process's own stdin; `new` came from this same terminal.
    while unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &new) } != 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {}
}

#[cfg(windows)]
fn apply(mode: Mode) {
    use windows_sys::Win32::System::Console::{GetStdHandle, SetConsoleMode, STD_INPUT_HANDLE};
    if mode == Mode::Typing {
        let _ = crossterm::terminal::enable_raw_mode();
        return;
    }
    // 指令在跑的時候主控台本來就不顯示打的字：有人來讀才會。/ While a command runs a console shows nothing of what is typed anyway: only a read does that.
    let _ = crossterm::terminal::disable_raw_mode();
    if let Some(before) = BEFORE.get() {
        // SAFETY: a plain call; the mode was read from this same console.
        unsafe {
            SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), *before);
        }
    }
}

/// 記下終端機原本的模式；放掉就照原樣放回去。/ Keeps the terminal's own mode in mind; dropped, it is put back.
pub struct Terminal(());

impl Terminal {
    /// 在 ssh 登入之前（它問密碼時會改模式）。/ Before ssh signs in (it changes the mode to ask for a password).
    pub fn remembered() -> Terminal {
        #[cfg(unix)]
        // SAFETY: `mode` is filled in by the call; all-zero is a valid value for the C struct.
        unsafe {
            let mut mode: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut mode) == 0 {
                let _ = BEFORE.set(mode);
            }
        }
        #[cfg(windows)]
        // SAFETY: plain calls; a handle that is no console is an error, nothing more.
        unsafe {
            use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE};
            let mut mode = 0;
            if GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut mode) != 0 {
                let _ = BEFORE.set(mode);
            }
        }
        Terminal(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        set(Mode::Before);
    }
}

/// `Ctrl+Z`：先把終端機照原樣放回去才停（有的 shell 不會自己收拾），`fg` 之後再照剛才那一種；別種停法（`kill -STOP`）回來也一樣。
/// 在背景裡繼續的（`bg`），之後的 `fg` 有的 shell 不再送訊號，所以自己看什麼時候回到前景。
/// 登入之後才叫：那之前 ssh 也在前景。在一條執行緒裡做，不在訊號處理裡：那裡能做的事太少。
/// `Ctrl+Z`: the terminal goes back to its own mode before the stop (some shells don't see to it), and after `fg` to the one just left; so it does after any other stop (`kill -STOP`).
/// After it went on in the background (`bg`) some shells send no signal at the `fg`, so we look for ourselves when we are in front again.
/// Called once signed in: until then ssh is in front as well. Done on a thread, not in the signal's handler: too little is allowed there.
#[cfg(unix)]
pub fn watch_stops() {
    if crate::signals::ignored(libc::SIGTSTP) {
        return;
    }
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let inside = rt.enter();
    let listen = |sig: i32| tokio::signal::unix::signal(tokio::signal::unix::SignalKind::from_raw(sig));
    let (Ok(mut asked), Ok(mut goes_on)) = (listen(libc::SIGTSTP), listen(libc::SIGCONT)) else { return };
    drop(inside);
    let _ = std::thread::Builder::new().name("stops".into()).spawn(move || {
        rt.block_on(async {
            let mut behind = false;
            loop {
                let front = tokio::select! {
                    Some(()) = asked.recv() => stop_here(),
                    Some(()) = goes_on.recv() => went_on(),
                    () = tokio::time::sleep(IDLE), if behind => ui::in_front() && went_on(),
                    else => break,
                };
                behind = !front;
            }
        });
    });
}

#[cfg(not(unix))]
pub fn watch_stops() {}

/// 回：繼續的時候在不在前景。/ Returns whether it goes on in the foreground.
#[cfg(unix)]
fn stop_here() -> bool {
    // 停在兩格進度之間：問過「在前景嗎」才被停住的，`bg` 醒來會接著畫，而那時畫面已經是 shell 的。
    // Stopped between two frames of a progress: one that was stopped after it had asked "are we in front?" would go on drawing after `bg`, and by then the screen is the shell's.
    let between = std::io::stderr().lock();
    // 在別人（`!vim`）手上的時候模式是它的，不碰。/ While somebody else has it (`!vim`) the mode is theirs, and left alone.
    if now() != Mode::Before {
        apply(Mode::Before);
    }
    // SAFETY: the default action for this very thread, which stops the whole process here; afterwards the handler that was there is put back.
    unsafe {
        let (mut plain, mut ours): (libc::sigaction, libc::sigaction) = (std::mem::zeroed(), std::mem::zeroed());
        plain.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut plain.sa_mask);
        if libc::sigaction(libc::SIGTSTP, &plain, &mut ours) == 0 {
            libc::raise(libc::SIGTSTP);
            libc::sigaction(libc::SIGTSTP, &ours, std::ptr::null_mut());
        }
    }
    drop(between);
    went_on()
}

/// 停過之後又繼續了；回：在不在前景。/ It goes on after a stop; returns whether in the foreground.
#[cfg(unix)]
fn went_on() -> bool {
    let front = ui::in_front();
    if front && now() != Mode::Before {
        apply(now());
    }
    WENT_ON.store(true, Ordering::SeqCst);
    front
}

/// 終端機的按鍵 → 這裡的按鍵。Windows 放開鍵也會來一次（不算）；AltGr 打的字帶著 Ctrl+Alt。
/// A terminal's key → ours. Windows also reports a key's release (ignored); characters typed with AltGr carry Ctrl+Alt.
fn key_of(k: KeyEvent) -> Option<Key> {
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let (ctrl, alt) = (k.modifiers.contains(KeyModifiers::CONTROL), k.modifiers.contains(KeyModifiers::ALT));
    Some(match k.code {
        KeyCode::Left if ctrl || alt => Key::WordLeft,
        KeyCode::Right if ctrl || alt => Key::WordRight,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::Backspace if alt || ctrl => Key::ErasePart,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Tab => Key::Tab,
        KeyCode::Enter => Key::Enter,
        KeyCode::Char(c) if ctrl && !alt => match c.to_ascii_lowercase() {
            'a' => Key::Home,
            'b' => Key::Left,
            'c' => Key::Interrupt,
            'd' => Key::Ends,
            'e' => Key::End,
            'f' => Key::Right,
            'h' => Key::Backspace,
            'i' => Key::Tab,
            'j' | 'm' => Key::Enter,
            'k' => Key::EraseToEnd,
            'l' => Key::ClearScreen,
            'n' => Key::Down,
            'p' => Key::Up,
            'u' => Key::EraseToStart,
            'w' => Key::EraseWord,
            'z' => Key::Suspend,
            _ => return None,
        },
        KeyCode::Char('b') if alt && !ctrl => Key::WordLeft,
        KeyCode::Char('f') if alt && !ctrl => Key::WordRight,
        KeyCode::Char(_) if alt && !ctrl => return None,
        KeyCode::Char(c) => Key::Char(c),
        _ => return None,
    })
}

/// 視窗有幾欄。/ How many columns the window has.
fn columns() -> usize {
    terminal_size::terminal_size_of(std::io::stderr()).map(|(w, _)| usize::from(w.0)).filter(|w| *w > 0).unwrap_or(80)
}

/// 提示最多佔半列，但窄的視窗裡也留得下裝置與資料夾。/ The prompt takes half the row at most, yet a narrow window still has room for the device and the folder.
const PROMPT_MIN: usize = 24;

/// 提示本身，與它有幾格寬。/ The prompt itself, and how many cells it takes.
fn head(prompt: &Prompt, cols: usize, colour: bool) -> (String, usize) {
    let room = cols.saturating_sub(1);
    match prompt.within((room / 2).max(PROMPT_MIN).min(room)) {
        Some((device, folder)) => {
            let wide = table::width(&device).saturating_add(table::width(&folder)).saturating_add(3);
            (format!("{}:{}> ", color::paint(colour, color::BOLD, &device), color::paint(colour, color::CODE, &folder)), wide)
        }
        None => ("> ".into(), 2),
    }
}

/// 畫這一行，游標停在它該在的地方。游標靠「再印一次它前面的」來放，不靠算出來的欄數：有的字終端機畫得比我們算的寬。
/// The line drawn, with the cursor where it belongs. The cursor is placed by printing what is before it once more, not by a counted column: some characters are drawn wider than we count.
fn drawn(line: &mut Line, prompt: &Prompt, cols: usize, colour: bool) -> String {
    let (head, wide) = head(prompt, cols, colour);
    let row = line.row(cols.saturating_sub(1).saturating_sub(wide));
    let before = ui::moving(&format!("{head}{}", row.before));
    format!("\r{}\x1b[J\r{before}", ui::moving(&format!("{head}{}{}", row.before, row.after)))
}

/// 打完的那一行，整行印出來（太長就照常折行），之後的字從下一行開始。/ The finished line, printed whole (folded as usual when it is long); what follows begins on the next line.
fn finished(text: &str, prompt: &Prompt, cols: usize, colour: bool, mark: &str) -> String {
    format!("\r\x1b[J{}{text}{mark}\n", head(prompt, cols, colour).0)
}

/// Tab 找到的。/ What Tab found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Completed {
    /// 從第幾個字元到游標換成什麼。/ From which character to the cursor, and what goes there.
    pub at: usize,
    pub with: String,
    /// 補不下去時列出來的。/ Listed when nothing can be added.
    pub list: Vec<String>,
}

/// 還在找的；`None` = 還沒好。放掉它就是不找了。/ A search under way; `None` = not ready yet. Dropping it calls it off.
pub trait Looking {
    fn found(&mut self) -> Option<Completed>;
}

/// 打完了，或怎麼了。/ A finished line, or what happened instead.
#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    Line(String),
    /// Ctrl+D。
    Leave,
    /// 連線斷了。/ The connection is gone.
    Lost,
}

/// 讀了、還沒輪到的按鍵：Tab 的答案回來之前打的，與指令開始之前就打好的。/ Keys that were read and have to wait their turn: typed before Tab's answer came, or before a command began.
#[derive(Debug, Default)]
pub struct Ahead(VecDeque<Key>);

impl Ahead {
    /// 指令要開始了：到這裡為止打好的都收進來。之後打的留在終端機裡，Ctrl+C 丟得掉哪些才分得清楚（[`forget_waiting`]）。
    /// A command is about to begin: all that is typed so far is taken in. What is typed from now on stays in the terminal, which is how Ctrl+C can tell what to give up ([`forget_waiting`]).
    pub fn take_in(&mut self) -> Result<()> {
        while ui::in_front() && event::poll(Duration::ZERO)? {
            self.0.extend(key(&event::read()?));
        }
        Ok(())
    }

    pub fn forget(&mut self) {
        self.0.clear();
    }
}

/// 指令在跑時按了 Ctrl+C：終端機裡還沒讀的不要了，之後打的才算。Unix 的終端機自己就會丟，除非設了 `noflsh`。
/// Ctrl+C while a command runs: what waits unread in the terminal is given up, and what is typed from here on counts. A Unix terminal does so by itself unless `noflsh` is set.
pub fn forget_waiting() {
    if ui::in_front() {
        pick::forget_queued();
    }
}

fn key(event: &Event) -> Option<Key> {
    match event {
        Event::Key(key) => key_of(*key),
        _ => None,
    }
}

/// 沒有按鍵的時候多久看一次連線與視窗。/ How often the connection and the window are looked at while no key comes.
const IDLE: Duration = Duration::from_millis(200);
/// 在找 Tab 的答案時。/ While Tab's answer is being looked up.
const LOOKING: Duration = Duration::from_millis(15);

/// 印提示、讀一行。`look` = 按了 Tab：游標前面的字，與它後面是不是緊接著空白。/ Show the prompt and read a line. `look` = Tab was pressed: what is before the cursor, and whether a blank comes right after it.
pub fn read(line: &mut Line, ahead: &mut Ahead, prompt: &Prompt, lost: impl Fn() -> bool, look: impl Fn(&str, bool) -> Option<Box<dyn Looking>>) -> Result<Heard> {
    WENT_ON.store(false, Ordering::SeqCst);
    let _watching = pick::watch_terminal();
    let colour = color::enabled(Stream::Err);
    let done = |text: &str, mark: &str| picture::prompt(&finished(text, prompt, columns(), colour, mark), None);
    let mut looking: Option<Box<dyn Looking>> = None;
    let draw = |line: &mut Line, first: &str| picture::prompt(first, Some(drawn(line, prompt, columns(), colour)));
    // `away` = 還沒畫過，或中間離開過前景：終端機的模式與畫面都不是我們的。/ `away` = not drawn yet, or out of the foreground meanwhile: neither the terminal's mode nor what is on screen is ours.
    let (mut cols, mut resized, mut away) = (columns(), None::<Instant>, true);
    loop {
        // 背景裡什麼都不做：畫面與鍵盤都是別人的，先打好的下一行也等回到前景。/ Nothing is done in the background: the screen and the keyboard are somebody else's, and the next line typed ahead waits as well.
        // 先看停過沒有，再看在不在前景：剛好在這中間被停住，也不會拿著停住之前的答案去畫。/ First whether it was stopped, then whether we are in front: stopped right in between, it still does not draw on an answer from before the stop.
        away |= WENT_ON.swap(false, Ordering::SeqCst);
        let front = ui::in_front();
        away |= !front;
        if front && away {
            set(Mode::Typing);
            (cols, resized, away) = (columns(), None, false);
            draw(line, "");
        }
        if let Some(found) = looking.as_mut().filter(|_| front).and_then(|l| l.found()) {
            looking = None;
            let list = if line.replace(found.at, &found.with) || found.list.is_empty() { String::new() } else { listed(line, prompt, &found.list, colour) };
            draw(line, &list);
        }
        // Tab 的答案還沒回來，打的字先留著，補好了才照順序用。/ While Tab's answer is awaited what is typed waits, to be used in order once the name is in place.
        let waited = if front && looking.is_none() { ahead.0.pop_front() } else { None };
        // 背景裡不看鍵盤：一讀系統就把我們停住，`fg` 之後還卡在那次讀取裡。/ In the background the keyboard is not looked at: the read would have the system stop us, and after `fg` we would still be stuck in it.
        let ready = waited.is_some() || if front { event::poll(if looking.is_some() { LOOKING } else { IDLE })? } else { std::thread::sleep(IDLE); false };
        if !ready {
            if lost() {
                if ui::in_front() {
                    done(&line.text(), "");
                }
                return Ok(Heard::Lost);
            }
            let now = columns();
            if now != cols {
                (cols, resized) = (now, Some(Instant::now()));
            }
            // 寬度停下來才重畫：拉的時候終端機可能把畫好的行折起來，從游標那一行往下擦才不會擦到別人的字。
            // Drawn again once the width stays put: a terminal may fold what is drawn while it is pulled, and wiping from the cursor's line down never takes anybody else's text.
            if resized.is_some_and(|at| at.elapsed() >= IDLE) && ui::in_front() {
                resized = None;
                draw(line, "");
            }
            continue;
        }
        let Some(key) = (if waited.is_some() { waited } else { key(&event::read()?) }) else { continue };
        if key == Key::Interrupt {
            // 它不等，還把等的都收掉。/ It does not wait, and calls off all that does.
            looking = None;
            ahead.forget();
        } else if looking.is_some() && key != Key::Suspend {
            ahead.0.push_back(key);
            continue;
        }
        let text = line.text();
        match line.press(key) {
            Did::Nothing => {}
            Did::Changed => draw(line, ""),
            Did::Run(text) => {
                done(&text, "");
                return Ok(Heard::Line(text));
            }
            Did::Leave => {
                done("", "");
                return Ok(Heard::Leave);
            }
            Did::Complete => looking = look(&line.up_to_cursor(), line.next_is(' ')),
            Did::Dropped(empty) => {
                // 一起貼上來的後面幾行也不要了。/ The lines pasted along with it are given up as well.
                let _ = pick::forget_typed();
                done(&text, "^C");
                if empty {
                    ui::hint(ts!("`exit` or Ctrl+D leaves."));
                }
                draw(line, "");
            }
            Did::ClearScreen => draw(line, "\x1b[H\x1b[2J"),
            Did::Suspend => suspend(),
        }
    }
}

/// 跟在提示按 `Ctrl+Z` 該有的一樣：整組停下來（[`watch_stops`] 接手）。/ As `Ctrl+Z` should do at a prompt: the whole group stops ([`watch_stops`] takes it from there).
fn suspend() {
    #[cfg(unix)]
    // SAFETY: a signal to our own process group, as the terminal itself would send it.
    unsafe {
        libc::kill(0, libc::SIGTSTP);
    }
}

/// 補不下去：提示那一行留著，下面列出有哪些。/ Nothing to add: the prompt's line stays, and below it is what there is.
fn listed(line: &mut Line, prompt: &Prompt, names: &[String], colour: bool) -> String {
    let (cols, rows) = terminal_size::terminal_size_of(std::io::stderr()).map_or((80, 24), |(w, h)| (usize::from(w.0).max(1), usize::from(h.0)));
    let most = (rows / 2).max(4);
    let shown = super::says::in_columns(names, cols.saturating_sub(1));
    let mut out = drawn(line, prompt, cols, colour);
    out.push('\n');
    for row in shown.iter().take(most) {
        out.push_str(row);
        out.push('\n');
    }
    if shown.len() > most {
        out.push_str(&color::paint(colour, color::DIM, &tr!("… {} in all", names.len())));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_keys_mean_what_they_do_in_a_shell() {
        let none = KeyModifiers::NONE;
        let press = |code, modifiers| key_of(KeyEvent::new(code, modifiers));
        for (code, modifiers, want) in [
            (KeyCode::Char('a'), none, Some(Key::Char('a'))),
            (KeyCode::Char('A'), KeyModifiers::SHIFT, Some(Key::Char('A'))),
            (KeyCode::Char('c'), KeyModifiers::CONTROL, Some(Key::Interrupt)),
            (KeyCode::Char('D'), KeyModifiers::CONTROL, Some(Key::Ends)),
            (KeyCode::Char('j'), KeyModifiers::CONTROL, Some(Key::Enter)),
            (KeyCode::Char('x'), KeyModifiers::CONTROL, None),
            (KeyCode::Char('b'), KeyModifiers::ALT, Some(Key::WordLeft)),
            (KeyCode::Char('q'), KeyModifiers::ALT, None),
            (KeyCode::Char('@'), KeyModifiers::CONTROL.union(KeyModifiers::ALT), Some(Key::Char('@'))),
            (KeyCode::Left, KeyModifiers::ALT, Some(Key::WordLeft)),
            (KeyCode::Backspace, KeyModifiers::ALT, Some(Key::ErasePart)),
            (KeyCode::Esc, none, None),
            (KeyCode::F(1), none, None),
        ] {
            assert_eq!(press(code, modifiers), want, "{code:?} {modifiers:?}");
        }
        let mut release = KeyEvent::new(KeyCode::Char('a'), none);
        release.kind = KeyEventKind::Release;
        assert_eq!(key_of(release), None);
    }

    /// 畫的那一行不會佔滿一整列，不管視窗多寬。/ The drawn line never fills the row, whatever the window's width.
    #[test]
    fn the_prompt_fits_every_window() {
        let prompt = Prompt { device: "office-pi".into(), folder: "~/資料/照片/去年夏天".into() };
        let mut line = Line::default();
        "get -r 'a rather long name of a folder with blanks' ./downloads".chars().for_each(|c| drop(line.press(Key::Char(c))));
        for cols in 1..200 {
            let plain = crate::tapi::strip_ansi(&drawn(&mut line, &prompt, cols, true));
            for part in plain.split('\r') {
                assert!(table::width(part) < cols.max(3), "{cols}: {part}");
            }
        }
        assert_eq!(finished("ls", &prompt, 80, false, "^C"), "\r\x1b[Joffice-pi:~/資料/照片/去年夏天> ls^C\n");
    }
}
