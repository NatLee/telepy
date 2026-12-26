//! 網頁終端機的輸入分段（純邏輯）：把瀏覽器送來的按鍵切在「要決定的 Enter」前面；Enter 之前的照送，Enter 與後面的先留著。
//! 括號貼上（`ESC[200~ … ESC[201~`）裡的換行是貼上的內容，不是 Enter；全螢幕程式（vim、less）裡的 Enter 不檢查。
//! Input splitting for the web terminal (pure): cut the browser's keystrokes before an Enter that needs a decision;
//! what comes before goes out as is, the Enter and the rest wait. Newlines inside a bracketed paste are pasted text,
//! not Enter; Enter inside a full-screen program (vim, less) is not checked.

use crate::util::TimeMath;
use std::time::{Duration, Instant};

use super::line::{At, LineTracker};
use super::typed::Typed;

/// 按下 Enter 後，等回顯最多這麼久。/ How long to wait for the echo at most, from the Enter.
pub const ECHO_WAIT: Duration = Duration::from_millis(600);
/// 打的字都畫出來之後，再安靜這麼久才讀畫面（shell 可能還在上色、畫建議）。/ Quiet time once all that was typed is drawn (the shell may still colour it or draw a suggestion).
pub const ECHO_QUIET: Duration = Duration::from_millis(40);
/// 還沒看到打的字，或最後按的是編輯鍵（Tab、↑）：不知道畫完了沒有，安靜久一點。/ What was typed is not all there, or an editing key (Tab, ↑) came last: no telling whether that is all, so a longer quiet.
pub const ECHO_OTHER: Duration = Duration::from_millis(200);

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

#[derive(Default)]
pub struct TerminalGuard {
    pub tracker: LineTracker,
    typed: Typed,
    in_paste: bool,
    /// 一次送一整段的程式：沒有人在等，不確定就等滿（`ECHO_WAIT`）。/ A program that sends it all at once: nobody is waiting, so in doubt it waits to the end (`ECHO_WAIT`).
    patient: bool,
    last_key: Option<Instant>,
    last_output: Option<Instant>,
}

/// 切一段輸入的結果。/ The result of splitting some input.
#[derive(Debug, PartialEq, Eq)]
pub struct Split {
    /// 現在就送出去的。/ To send now.
    pub send: String,
    /// 有 Enter 要決定：Enter 後面剩下的輸入。/ An Enter to decide on: the input after it.
    pub enter: Option<String>,
}

impl TerminalGuard {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self { tracker: LineTracker::new(rows, cols), ..Self::default() }
    }

    /// MCP agent 的 shell：指令、Tab、Enter 常常在同一次送出。/ The shell of MCP agents: a command, Tab and Enter often come in one go.
    pub fn for_agents(rows: u16, cols: u16) -> Self {
        Self { patient: true, ..Self::new(rows, cols) }
    }

    /// 裝置的輸出。/ Output from the device.
    pub fn output(&mut self, bytes: &[u8], now: Instant) {
        self.tracker.output(bytes);
        self.tracker.watch_echo(&self.typed);
        self.last_output = Some(now);
    }

    /// 切在第一個要決定的 Enter 前面。/ Split before the first Enter that needs a decision.
    pub fn split(&mut self, input: &str, now: Instant) -> Split {
        let mut send = String::new();
        let mut i = 0;
        while i < input.len() {
            let rest = input.get(i..).unwrap_or_default();
            // 貼上的頭尾是終端機加的，不是鍵：貼上的字接在打的字後面。/ The marks around a paste are the terminal's, not keys: what is pasted follows what was typed.
            if let Some(mark) = [PASTE_START, PASTE_END].into_iter().find(|m| rest.starts_with(m)) {
                self.in_paste = mark == PASTE_START;
                self.typing();
                send.push_str(mark);
                i = i.saturating_add(mark.len());
                continue;
            }
            let Some(c) = rest.chars().next() else { break };
            if (c == '\r' || c == '\n') && !self.in_paste && !self.tracker.full_screen() {
                let mut after = rest.get(1..).unwrap_or_default();
                // `\r\n` 算一個 Enter。/ `\r\n` is one Enter.
                if c == '\r' {
                    after = after.strip_prefix('\n').unwrap_or(after);
                }
                self.sent(&send, now);
                return Split { send, enter: Some(after.to_string()) };
            }
            if c == '\x03' {
                // Ctrl+C：這一行放棄了。/ Ctrl+C abandons the line.
                self.tracker.abandoned();
                self.typed = Typed::default();
            } else if matches!(c, '\r' | '\n') && !self.in_paste && !self.tracker.started() {
                // 全螢幕程式裡的 Enter，打開它的那一行早就送出了：接著打的是新的一行。行打到一半打開的（佔滿畫面的歷史挑選、Ctrl+X Ctrl+E）會回到那一行，接著打下去。
                // An Enter inside a full-screen program whose own line was sent long ago: what is typed next is a new line. One opened in the middle of a line (a history picker that fills the screen, Ctrl+X Ctrl+E) goes back to that line.
                self.typed = Typed::default();
            } else {
                self.typing();
                self.typed.key(c, self.in_paste);
            }
            send.push(c);
            i = i.saturating_add(c.len_utf8());
        }
        self.sent(&send, now);
        Split { send, enter: None }
    }

    fn typing(&mut self) {
        match self.tracker.typing(&self.typed) {
            At::Line => {}
            At::Start => self.typed.at_new_prompt(),
            At::Middle => self.typed.may_go_on(),
        }
    }

    fn sent(&mut self, s: &str, now: Instant) {
        if !s.is_empty() {
            self.last_key = Some(now);
        }
    }

    /// 什麼時候讀那一行：打的字都畫在游標前面、又安靜了一下。還沒畫出來的由 [`Self::lines`] 補上，所以不必一直等到齊；
    /// 等這一下是為了只有 shell 知道的部分（補完、叫出來的歷史、展開的縮寫）。
    /// When to read the line: once all that was typed stands before the cursor and it stayed quiet for a moment. What is not
    /// drawn yet is added by [`Self::lines`], so there is no waiting until all of it is in; the moment is for what only the
    /// shell knows (a completion, a line called back, an abbreviation written out).
    pub fn read_at(&self, enter_at: Instant) -> Instant {
        let Some(key) = self.last_key else { return enter_at };
        let latest = enter_at.plus(ECHO_WAIT);
        // 最後一個鍵之後的輸出。/ Output since the last key.
        let Some(answer) = self.last_output.filter(|o| *o >= key) else { return latest };
        // 用過編輯鍵的那一行只有 shell 說得出來，而打的字在畫面上不代表它答了：指令還在跑的時候，終端機自己也會把字印出來。
        // Only the shell can say what an editing key made of the line, and what was typed being on the screen does not mean that it has: while a command runs, the terminal echoes by itself.
        let whole = self.typed.whole().next().is_some();
        let quiet = if self.tracker.shows(&self.typed) && (whole || !self.patient) {
            ECHO_QUIET
        } else if self.patient {
            ECHO_WAIT
        } else {
            ECHO_OTHER
        };
        answer.plus(quiet).min(latest)
    }

    /// 這次 Enter 要跑的那一行（見 [`LineTracker::lines`]）。/ The line this Enter runs (see [`LineTracker::lines`]).
    pub fn lines(&self) -> Vec<String> {
        self.tracker.lines(&self.typed)
    }

    /// 這一行送出去或取消了。/ The line went out or was abandoned.
    pub fn reset(&mut self) {
        self.tracker.sent(&self.typed);
        self.typed = Typed::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_enter_and_keeps_the_rest() {
        let mut g = TerminalGuard::new(24, 80);
        let now = Instant::now();
        assert_eq!(g.split("ls -la", now), Split { send: "ls -la".into(), enter: None });
        assert!(g.tracker.started());
        assert_eq!(g.split("\rpwd\r", now), Split { send: "".into(), enter: Some("pwd\r".into()) });
        assert_eq!(g.split("a\r\nb", now), Split { send: "a".into(), enter: Some("b".into()) });
    }

    #[test]
    fn bracketed_paste_newlines_are_text() {
        let mut g = TerminalGuard::new(24, 80);
        let now = Instant::now();
        let s = g.split("\x1b[200~echo a\recho b\x1b[201~\r", now);
        assert_eq!(s, Split { send: "\x1b[200~echo a\recho b\x1b[201~".into(), enter: Some(String::new()) });
    }

    #[test]
    fn full_screen_enter_is_not_checked() {
        let mut g = TerminalGuard::new(24, 80);
        let now = Instant::now();
        g.output(b"\x1b[?1049h", now);
        assert_eq!(g.split(":wq\r", now), Split { send: ":wq\r".into(), enter: None });
    }

    #[test]
    fn ctrl_c_abandons_the_line() {
        let mut g = TerminalGuard::new(24, 80);
        let now = Instant::now();
        g.output(b"$ ", now);
        g.split("rm", now);
        assert!(g.tracker.started());
        g.split("\x03", now);
        assert!(!g.tracker.started());
    }

    #[test]
    fn waits_for_the_echo_before_reading() {
        let mut g = TerminalGuard::new(24, 80);
        let t0 = Instant::now();
        // 沒打字：馬上讀。/ Nothing typed: read at once.
        assert_eq!(g.read_at(t0), t0);
        g.split("reboot", t0);
        // 回顯還沒到：最多等 ECHO_WAIT。/ No echo yet: wait up to ECHO_WAIT.
        assert_eq!(g.read_at(t0), t0 + ECHO_WAIT);
        let t1 = t0 + Duration::from_millis(80);
        g.output(b"reboot", t1);
        assert_eq!(g.read_at(t1), t1 + ECHO_QUIET);
    }

    /// 一件事在什麼時候發生（毫秒，從這次的 Enter 算起；負的在它之前）。/ What happens when (milliseconds from this Enter; before it if negative).
    enum Step {
        Key(i64, &'static str),
        Out(i64, &'static str),
        /// 上一行的 Enter 送出去了。/ The Enter of the line before went out.
        Sent,
    }
    use Step::{Key, Out, Sent};

    /// 照順序發生一遍：什麼時候讀、讀到哪幾行。讀的時候還沒到的輸出不算。
    /// Play it through: when the screen is read, and the lines that are read. What comes after that does not count.
    fn play(mut g: TerminalGuard, steps: &[Step]) -> (u128, Vec<String>) {
        let enter = Instant::now() + Duration::from_secs(60);
        let at = |ms: i64| (enter - Duration::from_secs(30)) + Duration::from_millis((30_000 + ms) as u64);
        let (before, after) = steps.split_at(steps.iter().position(|s| matches!(s, Out(ms, _) if *ms > 0)).unwrap_or(steps.len()));
        for step in before {
            match step {
                Sent => g.reset(),
                Key(ms, keys) => assert_eq!(g.split(keys, at(*ms)).enter, None),
                Out(ms, bytes) => g.output(bytes.as_bytes(), at(*ms)),
            }
        }
        assert!(g.split("\r", enter).enter.is_some());
        for step in after {
            match step {
                Out(ms, bytes) if at(*ms) < g.read_at(enter) => g.output(bytes.as_bytes(), at(*ms)),
                _ => break,
            }
        }
        (g.read_at(enter).saturating_duration_since(enter).as_millis(), g.lines())
    }

    /// 那一行＝畫面上的，加上打了但還沒畫出來的；第一個是給人看的那一種讀法。
    /// The line is what the screen shows and what was typed but is not drawn yet; the first reading is the one shown to people.
    #[test]
    fn a_line_is_what_is_shown_and_what_is_on_its_way() {
        type Case = (&'static str, fn(u16, u16) -> TerminalGuard, &'static [Step], u128, &'static [&'static str]);
        let (person, agent): (fn(u16, u16) -> TerminalGuard, fn(u16, u16) -> TerminalGuard) = (TerminalGuard::new, TerminalGuard::for_agents);
        let cases: [Case; 122] = [
            // 從行首打起的。/ Typed from the start of the line.
            ("all of it", person, &[Out(-9000, "$ "), Key(-1, "sudo reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot"]),
            ("half of it, the network has a hiccup", person, &[Out(-9000, "$ "), Key(-1, "sudo reboot"), Out(80, "sudo "), Out(700, "reboot")], 280, &["sudo reboot"]),
            ("nothing yet, at a shell's prompt", person, &[Out(-9000, "$ "), Key(-1, "sudo reboot")], 600, &["sudo reboot"]),
            ("erased and typed again, the erasing is on its way", person, &[Out(-9000, "$ "), Key(-1, "sudo -i\x7f\x7f\x7f reboot"), Out(80, "sudo -i")], 280, &["sudo reboot", "sudo -i"]),
            ("erased and typed again, all of it", person, &[Out(-9000, "$ "), Key(-1, "sudo -i\x7f\x7f\x7f reboot"), Out(80, "sudo -i\x08 \x08\x08 \x08\x08 \x08 reboot")], 120, &["sudo reboot"]),
            ("pasted, half of it", person, &[Out(-9000, "$ "), Key(-1, "\x1b[200~sudo reboot\x1b[201~"), Out(80, "\x1b[7msudo")], 280, &["sudo reboot"]),
            ("two pasted lines, the first is there", person, &[Out(-9000, "$ "), Key(-1, "\x1b[200~echo a\rsudo reboot\x1b[201~"), Out(80, "echo a\r\n")], 280, &["echo a\nsudo reboot", "echo a", "sudo reboot"]),
            ("two pasted lines, both are there", person, &[Out(-9000, "$ "), Key(-1, "\x1b[200~echo a\rsudo reboot\x1b[201~"), Out(80, "echo a\r\nsudo reboot")], 120, &["echo a\nsudo reboot", "echo a", "sudo reboot"]),
            ("longer than the window, half of it", person, &[Out(-9000, "$ "), Key(-1, "echo 0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789 && reboot"), Out(80, "echo 01234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567")], 280, &["echo 0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789 && reboot"]),
            ("up to the window's edge", person, &[Out(-9000, "$ "), Key(-1, "echo 6789012345678901234567890123456789012345678901234567890123456789012345678"), Out(80, "echo 6789012345678901234567890123456789012345678901234567890123456789012345678")], 120, &["echo 6789012345678901234567890123456789012345678901234567890123456789012345678"]),
            // 有些不是打的字：看畫面。/ Not all of it was typed: the screen says.
            ("the shell completed a word, the rest is on its way", person, &[Out(-9000, "$ "), Key(-1, "sys\tstop x"), Out(80, "systemctl s")], 280, &["systemctl stop x", "systemctl s", "systemctl sstop x"]),
            ("the shell completed a word, all that follows is on its way", person, &[Out(-9000, "$ "), Key(-1, "sys\tstop x"), Out(80, "systemctl ")], 280, &["systemctl", "systemctl stop x"]),
            ("Tab and Enter in a hurry: the late echo of the letters is not the answer", person, &[Out(-9000, "$ "), Key(-300, "sudo reb"), Key(-150, "\t"), Out(-100, "sudo reb"), Out(50, "oot ")], 250, &["sudo reboot"]),
            ("a line called back", person, &[Out(-9000, "$ "), Key(-1, "\x1b[A"), Out(80, "sudo reboot")], 280, &["sudo reboot"]),
            ("a letter put in the middle", person, &[Out(-9000, "$ "), Key(-1, "rm x\x1b[Dy"), Out(80, "rm x\x08yx\x08")], 120, &["rm yx"]),
            ("a word put in front of a line called back, the blank behind it is on its way", person, &[Out(-9000, "nat@box:~$ "), Key(-5000, "\x1b[A"), Out(-4850, "reboot"), Key(-3000, "\x01"), Out(-2850, "\x08\x08\x08\x08\x08\x08"), Key(-600, "s"), Key(-480, "u"), Out(-450, "\x1b[1@s"), Key(-360, "d"), Out(-330, "\x1b[1@u"), Key(-240, "o"), Out(-210, "\x1b[1@d"), Key(-120, " "), Out(-90, "\x1b[1@o"), Out(30, "\x1b[1@ ")], 0, &["sudo reboot", "sudoreboot"]),
            ("a blank put between two words is on its way", person, &[Out(-9000, "$ "), Key(-8000, "sudoreboot"), Out(-7900, "sudoreboot"), Key(-3000, "\x1bb"), Out(-2900, "\x08\x08\x08\x08\x08\x08"), Key(-1, " ")], 600, &["sudoreboot", "sudo reboot"]),
            ("the letter before the cursor is one of the letters on their way", person, &[Out(-9000, "$ "), Key(-1, "sudo \x0creboot"), Out(80, "\x1b[H\x1b[2J$ sudo ")], 280, &["sudo", "sudo reboot"]),
            ("the line emptied and typed again, half of it", person, &[Out(-9000, "$ "), Key(-1, "ls\x15sudo reboot"), Out(80, "ls\x08 \x08\x08 \x08sudo ")], 280, &["sudo reboot", "sudo", "sudo sudo reboot"]),
            ("how far the device got cannot be told: every place it may be", person, &[Out(-9000, "$ "), Key(-1, "sudo\x05oops"), Out(80, "sudo")], 280, &["sudoops", "sudo", "sudooops"]),
            ("half of an abbreviation written out", person, &[Out(-9000, "$ "), Key(-1, "gco main"), Out(80, "git checkout ma")], 280, &["git checkout main", "gco main", "git checkout ma"]),
            ("an abbreviation the shell writes out", person, &[Out(-9000, "$ "), Key(-1, "gco main"), Out(80, "gco"), Out(90, "\x08\x08\x08git checkout main")], 290, &["git checkout main", "gco main"]),
            ("keys of vi mode that draw nothing", person, &[Out(-9000, "$ "), Key(-1, "\x1bdd"), Out(80, "\x07")], 280, &["d"]),
            // 密碼不回顯，不是一行指令。/ A password is not echoed and is no command.
            ("a password", person, &[Out(-9000, "Password: "), Key(-1, "hunter2")], 600, &[]),
            ("a password shown as stars", person, &[Out(-9000, "Password: "), Key(-1, "hunter2"), Out(80, "*******")], 280, &["*******"]),
            ("a script asks on a line of its own", person, &[Out(-9000, "$ "), Key(-8800, "./ask"), Out(-8740, "./ask"), Sent, Out(-8600, "\r\nEnter your API token:\r\n"), Key(-1000, "hunter2")], 600, &[]),
            ("a question that came while something was typed ahead", person, &[Out(-9000, "$ "), Key(-8800, "./ask"), Out(-8740, "./ask"), Sent, Out(-8700, "\r\n"), Key(-3000, "ls"), Out(-2940, "ls"), Out(-2000, "\r\nPassword: "), Key(-1000, "\x15hunter2")], 600, &["Password:"]),
            // 認不得的提示字元：看得到回顯，或在那裡打過一行，才算。/ A prompt of its own look: an echo counts, or a line typed there before.
            ("a prompt that does not look like one, half of it", person, &[Out(-9000, "box ✗ "), Key(-1, "sudo reboot"), Out(80, "su")], 280, &["sudo reboot"]),
            ("a prompt that does not look like one, seen before", person, &[Out(-9000, "box ✗ "), Key(-8000, "ls"), Out(-7900, "ls"), Sent, Out(-7000, "\r\nfile\r\nbox ✗ "), Key(-1, "sudo reboot")], 600, &["sudo reboot"]),
            // 那裡打的鍵被別的程式收走了，新的提示字元後面才是這一行。/ Another program took the key; the line starts at the new prompt.
            ("q left the pager of git log", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "git log"), Out(-7900, "git log"), Sent, Out(-7000, "\r\ncommit 1\r\n:"), Key(-5000, "q"), Out(-4900, "\r\x1b[Knat@box:~$ "), Key(-1, "sudo reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot", "qsudo reboot"]),
            ("q left the pager, half of the next line is there", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "git log"), Out(-7900, "git log"), Sent, Out(-7000, "\r\ncommit 1\r\n:"), Key(-5000, "q"), Out(-4900, "\r\x1b[Knat@box:~$ "), Key(-1, "sudo reboot"), Out(80, "sudo")], 280, &["sudo reboot", "qsudo reboot", "sudo"]),
            ("q left the pager, a prompt that does not look like one", person, &[Out(-9000, "box ✗ "), Key(-8000, "git log"), Out(-7900, "git log"), Sent, Out(-7000, "\r\ncommit 1\r\n:"), Key(-5000, "q"), Out(-4900, "\r\x1b[Kbox ✗ "), Key(-1, "sudo reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot", "qsudo reboot"]),
            ("typed on while the pager closed", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "git log"), Out(-7900, "git log"), Sent, Out(-7000, "\r\ncommit 1\r\n:"), Key(-300, "qsudo "), Out(-200, "\r\x1b[Knat@box:~$ "), Key(-1, "reboot"), Out(80, "sudo")], 280, &["sudo reboot", "reboot", "qsudo reboot", "sudo"]),
            ("typed on while the pager closed, all of it", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "git log"), Out(-7900, "git log"), Sent, Out(-7000, "\r\ncommit 1\r\n:"), Key(-300, "qsudo "), Out(-200, "\r\x1b[Knat@box:~$ "), Key(-1, "reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot", "reboot", "qsudo reboot"]),
            ("typed on while a full-screen program closed", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "less x"), Out(-7900, "less x"), Sent, Out(-7000, "\r\n\x1b[?1049hline"), Key(-300, "qsudo "), Out(-200, "\x1b[?1049lnat@box:~$ "), Key(-1, "reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot", "reboot", "qsudo reboot"]),
            ("q left a full-screen program", person, &[Out(-9000, "$ "), Key(-8000, "man ls"), Out(-7900, "man ls"), Sent, Out(-7000, "\r\n\x1b[?1049hLS(1)"), Key(-5000, "q"), Out(-4900, "\x1b[?1049l$ "), Key(-1, "sudo reboot")], 600, &["sudo reboot", "qsudo reboot"]),
            ("the first letter was drawn as a full-screen program closed", person, &[Out(-9000, "nat@box:~$ "), Key(-8800, "man ls"), Out(-8740, "man ls"), Sent, Out(-8000, "\r\n\x1b[?1049hLS(1)"), Key(-5000, "q"), Key(-4900, "s"), Out(-4800, "\x1b[?1049lnat@box:~$ "), Out(-4700, "s"), Key(-4600, "udo reboot"), Out(-4400, "udo reboot")], 0, &["sudo reboot", "udo reboot"]),
            // 打的 `>`、`$`、`#`、`%` 是這一行的字，不是新的提示字元。/ A `>`, `$`, `#` or `%` that was typed is text of the line and no new prompt.
            ("a redirect behind a called-back line of two rows", person, &[Out(-9000, "nat@box ~ % "), Key(-5000, "\x1b[A"), Out(-4940, "cd /srv &&\r\n  sudo reboot"), Key(-3000, " >"), Out(-2940, " >"), Key(-2000, " log"), Out(-1940, " log")], 0, &["cd /srv &&\nsudo reboot > log", "cd /srv &&", "sudo reboot > log", "log"]),
            ("a redirect behind a line that was typed ahead and completed", person, &[Out(-9000, "nat@box:~$ "), Key(-8800, "make"), Out(-8740, "make"), Sent, Out(-8700, "\r\n"), Key(-8000, "sudo re"), Out(-7940, "sudo re"), Out(-7000, "\r\ndone\r\nnat@box:~$ sudo re"), Key(-6000, "\t"), Out(-5900, "boot "), Key(-3000, "> "), Out(-2940, "> "), Key(-2000, "log"), Out(-1940, "log")], 0, &["sudo reboot > log"]),
            ("back to right behind the redirect", person, &[Out(-9000, "nat@box ~ % "), Key(-5000, "\x1b[A"), Out(-4940, "cd /srv &&\r\n  sudo reboot > log"), Key(-4000, "\x1b[D\x1b[D\x1b[D"), Out(-3940, "\x08\x08\x08"), Key(-2000, "/"), Out(-1940, "/log\x08\x08\x08"), Key(-1000, "tmp/"), Out(-940, "tmp/log\x08\x08\x08")], 0, &["cd /srv &&\nsudo reboot > /tmp/log", "cd /srv &&", "sudo reboot > /tmp/log", "/tmp/log"]),
            ("Ctrl+D left a program with a prompt of its own", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "python3"), Out(-7900, "python3"), Sent, Out(-7000, "\r\n>>> "), Key(-5000, "\x04"), Out(-4900, "\r\nnat@box:~$ "), Key(-1, "sudo reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot"]),
            // 別的程式寫上去的那一行，從提示字元讀起。/ A line that another program wrote is read from its prompt on.
            ("fzf wrote the line, nothing was typed since", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "ls"), Out(-9740, "ls"), Sent, Out(-9600, "\r\na  b\r\nnat@box:~$ "), Key(-7000, "\x12"), Out(-6900, "\r\n  sudo reboot\r\n> "), Key(-6000, "reb"), Out(-5900, "reb"), Sent, Out(-5000, "\r\x1b[2A\x1b[Jnat@box:~$ sudo reboot")], 0, &["sudo reboot"]),
            ("fzf put a name into the middle of the line", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "ls"), Out(-9740, "ls"), Sent, Out(-9600, "\r\na  b\r\nnat@box:~$ "), Key(-5000, "sudo cat "), Out(-4940, "sudo cat "), Key(-4000, "\x14"), Out(-3900, "\r\n> \x1b[1B\r  2/2\x1b[1A\x1b[3G"), Key(-2000, "sha"), Out(-1940, "sha"), Sent, Out(-1800, "\r\x1b[1A\x1b[Jnat@box:~$ sudo cat /etc/shadow "), Key(-900, "-n"), Out(-800, "-n")], 0, &["sudo cat /etc/shadow -n", "-n"]),
            ("an entry of zsh's completion menu", person, &[Out(-9900, "nat@box ~ % "), Key(-9800, "ls"), Out(-9740, "ls"), Sent, Out(-9600, "\r\nab1  ab2\r\nnat@box ~ % "), Key(-2600, "cat a"), Out(-2540, "cat a"), Key(-1950, "\t"), Out(-1870, "\x07\r\r\n\x1b[Jab1  ab2\x1b[A\r\x1b[12Ccat a\x1b[K"), Key(-1465, "\t"), Out(-1400, "b1\r\r\n\x1b[J\x1b[7mab1\x1b[27m  ab2\x1b[A\r\x1b[12Ccat ab1\x1b[K"), Sent, Out(-900, "\r\r\n\x1b[J\x1b[A\x1b[19C\x1b[1m \x1b[0m"), Key(-490, " -rf"), Out(-420, "\x08\x1b[0m -rf")], 0, &["cat ab1 -rf", "-rf"]),
            // 提示字元會變長，也可能是別的程式在它後面寫了字：兩種開頭都讀。/ A prompt may have grown, or another program has written behind it: both starts are read.
            ("the prompt has grown", person, &[Out(-9000, "➜  p git:(main) "), Key(-8000, "touch x"), Out(-7900, "touch x"), Sent, Out(-7800, "\r\n➜  p git:(main) ✗ "), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["sudo reboot", "✗ sudo reboot"]),
            ("the prompt has grown, a line called back", person, &[Out(-9000, "➜  p git:(main) "), Key(-8000, "touch x"), Out(-7900, "touch x"), Sent, Out(-7800, "\r\n➜  p git:(main) ✗ "), Key(-1000, "\x1b[A"), Out(-900, "sudo reboot")], 0, &["sudo reboot", "✗ sudo reboot"]),
            ("a command whose name is a sign, then the screen cleared", person, &[Out(-9000, "\r\nWelcome\r\nnat@box:~$ "), Key(-8000, "🚀 now"), Out(-7900, "🚀 now"), Key(-7000, "\x0c"), Out(-6900, "\x1b[H\x1b[2Jnat@box:~$ 🚀 now")], 0, &["now", "🚀 now"]),
            ("a command whose name is a sign, called back ahead of the prompt", person, &[Out(-9900, "nat@box:~$ "), Key(-9000, "touch x"), Out(-8900, "touch x"), Sent, Key(-8800, "\x1b[A"), Out(-8700, "\r\nnat@box:~$ 🚀 now")], 0, &["now", "🚀 now"]),
            ("the prompt has grown by a sign like a command's, nothing typed but a blank", person, &[Out(-9000, "➜  p git:(main) "), Key(-8000, "touch x"), Out(-7900, "touch x"), Sent, Out(-7800, "\r\n➜  p git:(main) * "), Key(-1000, " "), Out(-900, " ")], 0, &[]),
            ("the prompt has grown, half of the line is there", person, &[Out(-9000, "➜  p git:(main) "), Key(-8000, "touch x"), Out(-7900, "touch x"), Sent, Out(-7800, "\r\n➜  p git:(main) ✗ "), Key(-1, "sudo reboot"), Out(80, "sudo ")], 280, &["sudo reboot", "sudo", "✗ sudo reboot", "✗ sudo", "sudo sudo reboot", "✗ sudo sudo reboot"]),
            ("the prompt has grown, nothing is typed", person, &[Out(-9000, "➜  p git:(main) "), Key(-8000, "touch x"), Out(-7900, "touch x"), Sent, Out(-7800, "\r\n➜  p git:(main) * ")], 0, &[]),
            ("the prompt has grown, a completed line was typed at it, then q left a pager", person, &[Out(-9900, "➜  p git:(main) "), Key(-9800, "ls"), Out(-9700, "ls"), Sent, Out(-9600, "\r\n➜  p git:(main) ✗ "), Key(-9000, "git lo"), Out(-8900, "git lo"), Key(-8800, "\t"), Out(-8700, "g "), Sent, Out(-8000, "\r\ncommit 1\r\n:"), Key(-5000, "q"), Out(-4900, "\r\x1b[K➜  p git:(main) ✗ "), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["sudo reboot", "✗ sudo reboot"]),
            ("a row that was full once still counts as wrapped", person, &[Out(-9000, "$ "), Key(-8000, ": aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa "), Out(-7900, ": aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  \r\x1b[K"), Key(-7000, "\x7f"), Out(-6900, "\x1b[K\x1b[A\x1b[79C"), Sent, Out(-6000, "\x1b[1B\r\x1b[J$ "), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["sudo reboot", ": aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa $ sudo reboot"]),
            ("fzf wrote the line at a prompt that nothing was typed at before", person, &[Out(-9900, "➜  a "), Key(-9800, "cd ../b"), Out(-9740, "cd ../b"), Sent, Out(-9600, "\r\n➜  b "), Key(-7000, "\x12"), Out(-6900, "\r\n> "), Key(-6000, "reb"), Out(-5900, "reb"), Sent, Out(-5000, "\r\x1b[K\x1b[A\r\x1b[J➜  b sudo reboot")], 0, &["sudo reboot"]),
            ("a prompt that only a line of the history was seen at, back from a program", person, &[Out(-9900, "➜  ~ "), Key(-9000, "\x1b[A"), Out(-8900, "cat"), Sent, Out(-8800, "\r\n"), Key(-5000, "\x04"), Out(-4900, "\r➜  ~ \x1b[K"), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["sudo reboot"]),
            ("the prompt gets a sign while a line is called back ahead of it", person, &[Out(-9900, "➜  p git:(main) "), Key(-9000, "touch x"), Out(-8900, "touch x"), Sent, Key(-8800, "\x1b[A"), Out(-8700, "\r\n➜  p git:(main) ✗ sudo reboot")], 0, &["sudo reboot", "✗ sudo reboot"]),
            ("the prompt gets a sign after a program was left with Ctrl+D", person, &[Out(-9900, "➜  p git:(main) "), Key(-9000, "cat > x"), Out(-8900, "cat > x"), Sent, Out(-8800, "\r\n"), Key(-8000, "abc"), Out(-7900, "abc"), Sent, Out(-7800, "\r\n"), Key(-7000, "\x04"), Out(-6900, "➜  p git:(main) ✗ "), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["sudo reboot", "✗ sudo reboot"]),
            ("a program left with Ctrl+D, then a suggestion in a colour of the theme", person, &[Out(-9900, "nat@box:~$ "), Key(-9000, "python3"), Out(-8900, "python3"), Sent, Out(-8800, "\r\n>>> "), Key(-7000, "\x04"), Out(-6900, "\r\nnat@box:~$ "), Key(-1000, "docker"), Out(-900, "docker\x1b[38;5;103m system prune -a\x1b[m\x1b[16D")], 0, &["docker"]),
            ("the prompt has grown by a word", person, &[Out(-9900, "➜  p "), Key(-9000, "git init"), Out(-8900, "git init"), Sent, Out(-8800, "\r\n➜  p git:(main) "), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["git:(main) sudo reboot", "sudo reboot"]),
            ("the second line behind the word", person, &[Out(-9900, "➜  p "), Key(-9000, "git init"), Out(-8900, "git init"), Sent, Out(-8800, "\r\n➜  p git:(main) "), Key(-7000, "ls"), Out(-6900, "ls"), Sent, Out(-6800, "\r\n➜  p git:(main) "), Key(-1000, "sudo reboot"), Out(-900, "sudo reboot")], 0, &["sudo reboot", "git:(main) sudo reboot"]),
            ("history written out and typed on, once more", person, &[Out(-9900, "➜  ~ "), Key(-9000, "sudo !!"), Out(-8900, "sudo !!"), Sent, Out(-8800, "\r\r\n➜  ~ sudo reboot"), Key(-8000, " now"), Out(-7900, " now"), Sent, Out(-7800, "\r\n➜  ~ "), Key(-7000, "sudo !!"), Out(-6900, "sudo !!"), Sent, Out(-6800, "\r\r\n➜  ~ sudo reboot"), Key(-1000, " now"), Out(-900, " now")], 0, &["sudo reboot now", "now"]),
            ("history written out to be looked at first", person, &[Out(-9900, "➜  ~ "), Key(-9000, "sudo !!"), Out(-8900, "sudo !!"), Sent, Out(-8800, "\r\r\n➜  ~ sudo reboot")], 0, &["sudo reboot"]),
            ("history written out, its first word is not ASCII", person, &[Out(-9900, "➜  ~ "), Key(-9000, "!!"), Out(-8900, "!!"), Sent, Out(-8800, "\r\r\n➜  ~ 重開 web")], 0, &["重開 web"]),
            ("history written out, then typed on", person, &[Out(-9900, "➜  ~ "), Key(-9000, "sudo !!"), Out(-8900, "sudo !!"), Sent, Out(-8800, "\r\r\n➜  ~ sudo reboot"), Key(-1000, " now"), Out(-900, " now")], 0, &["sudo reboot now", "now"]),
            // 不會回顯的地方打過字，不代表那是提示字元：正在跑的指令下次又寫一樣的字，後面的不是一行。/ Letters typed where they are not echoed make no prompt of what stands before them: when the running command writes it again, what follows is no line.
            ("a running command wrote the same words again, nothing was typed since", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "deploy"), Out(-9700, "deploy"), Sent, Out(-9600, "\r\nweb01 "), Key(-9000, "y"), Sent, Out(-8900, "\r\nweb01 sudo reboot: done")], 0, &[]),
            ("fzf took the whole of a low window, the line is a row further down", |_, _| TerminalGuard::new(5, 40), &[Out(-9900, "~/p\r\n❯ "), Key(-7000, "\x12"), Out(-6900, "\n\n\n\n\x1b[4A\r\x1b[J> \r\n  sudo reboot\x1b[A\r\x1b[2C"), Key(-6000, "reb"), Out(-5900, "reb"), Sent, Out(-5000, "\r\x1b[J\x1b[A~/p\r\n❯ sudo reboot")], 0, &["sudo reboot"]),
            ("fzf wrote a line that wraps into the next row", |_, _| TerminalGuard::new(5, 20), &[Out(-9900, "nat@box % "), Key(-7000, "\x12"), Out(-6900, "\r\x1b[J> "), Key(-6000, "re"), Out(-5900, "re"), Sent, Out(-5000, "\r\x1b[Jnat@box % rm -rf  /tmp/x")], 0, &["rm -rf  /tmp/x"]),
            // fish 的 Ctrl+C 在原地清掉那一行，不換行：接著打的就在那一列。/ Ctrl+C in fish clears the line in place, without a line break: the next one is on that row.
            ("cleared in place, then a line called back", person, &[Out(-9000, "nat@box ~> "), Key(-8000, "foo"), Out(-7900, "foo"), Key(-7000, "\x03"), Out(-6900, "\r\x1b[Knat@box ~> "), Key(-5000, "\x1b[A"), Out(-4900, "sudo reboot")], 0, &["sudo reboot"]),
            ("cleared in place, then a completed word", person, &[Out(-9000, "nat@box ~> "), Key(-8000, "foo"), Out(-7900, "foo"), Key(-7000, "\x03"), Out(-6900, "\r\x1b[Knat@box ~> "), Key(-5000, "sudo reb\t"), Out(-4900, "sudo reboot ")], 0, &["sudo reboot"]),
            ("cleared in place, then the same line called back", person, &[Out(-9000, "nat@box ~> "), Key(-8000, "sudo reboot"), Out(-7900, "sudo reboot"), Sent, Out(-6900, "\r\x1b[Knat@box ~> "), Key(-5000, "\x1b[A"), Out(-4900, "sudo reboot")], 0, &["sudo reboot"]),
            ("nothing to clear, then a line called back", person, &[Out(-9000, "box ✗ "), Key(-7000, "\x03"), Key(-5000, "\x1b[A"), Out(-4900, "sudo reboot")], 0, &["sudo reboot"]),
            // 右邊的提示不是指令的一部分。/ A prompt at the right edge is no part of the command.
            ("a line called back, with a clock at the right edge", person, &[Out(-9000, "% \x1b[70C[10:26]\x1b[77D"), Key(-1, "\x1b[A"), Out(80, "sudo reboot")], 280, &["sudo reboot", "sudo reboot                                                           [10:26]"]),
            ("a letter put in the middle, with a clock at the right edge", person, &[Out(-9000, "% \x1b[70C[10:26]\x1b[77D"), Key(-1, "rm x\x1b[Dy"), Out(80, "rm x\x08yx\x08")], 120, &["rm yx", "rm yx                                                                 [10:26]"]),
            ("a grey suggestion and a clock", person, &[Out(-9000, "% \x1b[70C[10:26]\x1b[77D"), Key(-1, "rm"), Out(80, "rm\x1b[38;5;8m -rf /tmp/old\x1b[39m\x1b[13D")], 120, &["rm"]),
            ("typed, with a branch at the right edge", person, &[Out(-9000, "% \x1b[73Cmain\x1b[77D"), Key(-500, "git push origin fix"), Out(-440, "git push origin fix")], 0, &["git push origin fix"]),
            ("the first line after an editor, with a suggestion that is not grey", person, &[Out(-9000, "$ "), Key(-8000, "vim x"), Out(-7900, "vim x"), Sent, Out(-7800, "\r\n\x1b[?1049h"), Key(-5000, "i\x1b:wq\r"), Out(-4900, "\x1b[?1049l$ "), Key(-500, "ls"), Out(-440, "ls\x1b[38;2;98;114;164m -la; sudo reboot\x1b[m\x1b[17D")], 0, &["ls"]),
            ("typed, with a suggestion that is not grey", person, &[Out(-9000, "$ "), Key(-500, "ls"), Out(-440, "ls\x1b[38;2;98;114;164m -la; sudo reboot\x1b[m\x1b[17D")], 0, &["ls"]),
            ("found with Ctrl+R", person, &[Out(-9000, "nat@box:~$ "), Key(-3000, "\x12"), Out(-2900, "\r\x1b[K(reverse-i-search)`': "), Key(-2000, "run"), Out(-1900, "\r\x1b[K(reverse-i-search)`run': docker run x\x1b[5D")], 0, &["docker run x", "(reverse-i-search)`run': docker run x", "search)`run': docker run x"]),
            ("a file name after the names were listed", person, &[Out(-9000, "$ "), Key(-3000, "sort x > \t\t"), Out(-2900, "sort x > \r\na  b\r\n$ sort x > "), Key(-1, "b"), Out(80, "b")], 120, &["sort x > b"]),
            // 搶在提示字元前面打的。/ Typed ahead of the prompt.
            ("the last command ended while it was typed", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "sleep 1"), Out(-7900, "sleep 1"), Sent, Out(-7800, "\r\n"), Key(-7500, "reb"), Out(-7400, "reb"), Out(-7000, "nat@box:~$ reb"), Key(-1000, "oot"), Out(-900, "oot")], 0, &["reboot"]),
            ("the last command ended while it was typed, the end is on its way", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "sleep 1"), Out(-7900, "sleep 1"), Sent, Out(-7800, "\r\n"), Key(-7500, "reb"), Out(-7400, "reb"), Out(-7000, "nat@box:~$ reb"), Key(-1, "oot"), Out(80, "o")], 280, &["reboot"]),
            ("the last command ended while it was typed, then Tab", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "sleep 1"), Out(-7900, "sleep 1"), Sent, Out(-7800, "\r\n"), Key(-7500, "su"), Out(-7400, "su"), Out(-7000, "nat@box:~$ su"), Key(-3000, "do sys\t"), Out(-2900, "do systemctl "), Key(-1, "stop x"), Out(80, "stop x")], 120, &["sudo systemctl stop x"]),
            ("typed ahead twice, at a prompt that does not look like one", person, &[Out(-9000, "box ✗ "), Key(-8000, "sleep 1"), Out(-7900, "sleep 1"), Sent, Out(-7800, "\r\n"), Key(-7500, "ls"), Out(-7400, "ls"), Out(-7000, "box ✗ ls"), Sent, Out(-6900, "\r\nfile\r\n"), Key(-6800, "su"), Out(-6700, "su"), Out(-6500, "box ✗ su"), Key(-3000, "do sys\t"), Out(-2900, "do systemctl "), Key(-1, "stop x"), Out(80, "stop x")], 120, &["sudo systemctl stop x"]),
            ("zsh marks output without a line break, then draws its first prompt", person, &[Key(-9500, "sleep 1"), Out(-9400, "sleep 1"), Out(-9300, "\x1b[1m\x1b[7m%\x1b[27m\x1b[0m                                                                               \r \rbox % sleep 1"), Sent, Out(-9200, "\r\r\n"), Key(-9000, "do"), Out(-8900, "do"), Out(-8000, "\x1b[1m\x1b[7m%\x1b[27m\x1b[0m                                                                               \r \rbox % do"), Key(-7000, "\x10"), Out(-6900, "\x08\x08sudo reboot")], 0, &["box % sudo reboot", "sudo reboot"]),
            ("fzf wrote the line below output without a line break", person, &[Out(-9900, "box % "), Key(-9800, "ls"), Out(-9740, "ls"), Sent, Out(-9600, "\r\r\nab\x1b[1m\x1b[7m%\x1b[27m\x1b[0m                                                                               \r \rbox % "), Key(-7000, "\x12"), Out(-6900, "\r\n  sudo reboot\r\n> "), Key(-6000, "reb"), Out(-5900, "reb"), Sent, Out(-5000, "\r\x1b[2A\x1b[Jbox % sudo reboot")], 0, &["sudo reboot"]),
            ("the first letter was typed before the prompt came", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "ls"), Out(-7900, "ls"), Sent, Key(-7850, "s"), Out(-7800, "\r\nfile\r\nnat@box:~$ "), Key(-1, "udo reboot"), Out(80, "su")], 280, &["sudo reboot", "udo reboot", "su"]),
            ("the running command breaks the line while it is typed", person, &[Out(-9000, "$ "), Key(-8800, "make"), Out(-8740, "make"), Sent, Out(-8700, "\r\n"), Key(-1500, "sudo reboo"), Out(-1440, "sudo reboo"), Out(-350, "\r\nSetting up libc6 (2.36) ...\r\n"), Key(-300, "t"), Out(-240, "t")], 0, &["sudo reboot", "t"]),
            ("the running command writes between the letters", person, &[Out(-9000, "$ "), Key(-8800, "make"), Out(-8740, "make"), Sent, Out(-8700, "\r\nWaiting"), Key(-1500, "su"), Out(-1440, "su"), Out(-1300, "."), Key(-1200, "do re"), Out(-1140, "do re"), Out(-1000, "."), Key(-900, "boot"), Out(-840, "boot"), Out(-700, ".")], 0, &["sudo reboot", "su.do re.boot."]),
            ("what the running command writes is not the line", person, &[Out(-9000, "$ "), Key(-8800, "make"), Out(-8740, "make"), Sent, Out(-8700, "\r\n"), Key(-5000, "ls"), Out(-4940, "ls"), Out(-3000, "\r\nrm -rf build\r\ncc -c a.c\r\n")], 0, &["ls"]),
            // 畫面還停在上一行：那一行剩下的回顯、它的輸出，都不是這一行。/ The screen is still on the line before: the rest of its echo and its output are not this line.
            ("the end of the line before is drawn after the next one was typed", person, &[Out(-9000, "$ "), Key(-400, "later"), Out(-300, "lat"), Sent, Key(-1, "sudo reboot"), Out(60, "er")], 260, &["sudo reboot"]),
            ("the end of the line before is drawn, then the next one is typed", person, &[Out(-9000, "$ "), Key(-400, "later"), Out(-300, "lat"), Sent, Out(-100, "er"), Key(-1, "sudo reboot")], 600, &["sudo reboot"]),
            ("the line before writes something", person, &[Out(-9000, "$ "), Key(-400, "echo reboot"), Out(-300, "echo "), Sent, Key(-1, "ls"), Out(60, "reboot\r\nreboot\r\n")], 260, &["ls"]),
            ("called back before the line before was over", person, &[Out(-9000, "nat@box:~$ "), Key(-3000, "docker"), Out(-2900, "docker"), Sent, Key(-2500, "\x1b[A\x1b[A"), Out(-2400, "\r\n"), Out(-2300, "Usage: docker\r\nnat@box:~$ "), Out(-2280, "docker system prune")], 0, &["docker system prune"]),
            ("called back before the line before was over, a line of two rows", person, &[Out(-9000, "nat@box % "), Key(-8000, "ls"), Out(-7900, "ls"), Sent, Key(-6100, "\x1b[A"), Out(-6000, "\r\nx\r\nnat@box % sudo reboot\r\r\nls -la")], 0, &["sudo reboot\nls -la", "sudo reboot", "ls -la"]),
            ("the same, and what was written in between has filled the window", |_, _| TerminalGuard::new(5, 40), &[Out(-9000, "nat@box % "), Key(-8000, "ls"), Out(-7900, "ls"), Sent, Key(-6100, "\x1b[A"), Out(-6000, "\r\na\r\nb\r\nc\r\nd\r\ne\r\nf\r\nnat@box % sudo reboot\r\r\nls -la")], 0, &["sudo reboot\nls -la", "sudo reboot", "ls -la"]),
            ("two lines typed ahead: the first one and its output are not the second, into which the running command writes", person, &[Out(-9000, "nat@box % "), Key(-8000, "sleep 1"), Out(-7900, "sleep 1"), Sent, Key(-7800, "sudo ls"), Sent, Key(-7700, "l"), Out(-7000, "\r\nnat@box % sudo ls\r\nfile\r\nl"), Out(-6000, "."), Key(-1000, "s"), Out(-900, "s")], 0, &["ls", "l.s"]),
            ("Ctrl+R before the prompt is back", person, &[Out(-9000, "nat@box % "), Key(-8000, "true"), Out(-7900, "true"), Sent, Key(-6100, "\x12"), Out(-6050, "\r\r\nnat@box % "), Out(-6000, "\r\r\nbck-i-search: _\x1b[K\x1b[A\x08\x08\x08\x08\x08"), Key(-5000, "sudo"), Out(-4900, "sudo reboot\r\r\nbck-i-search: sudo_\x1b[A\r\x1b[10C")], 0, &["sudo", "sudo reboot"]),
            ("Esc before the prompt is back, then the keys of vi mode", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "true"), Out(-7900, "true"), Sent, Key(-6100, "\x1b"), Out(-6050, "\r\nnat@box:~$ "), Key(-5000, "k"), Out(-4900, "true\x08\x08\x08\x08"), Key(-4000, "k"), Out(-3900, "sudo reboot\x08\x08\x08\x08\x08\x08\x08\x08\x08\x08\x08")], 0, &["kk", "sudo reboot"]),
            ("a question answered with one key, the next line begun before the prompt is back", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "./d.sh"), Out(-7900, "./d.sh"), Sent, Out(-7300, "\r\nAre you sure? "), Key(-6000, "y"), Out(-5900, "y\r\n"), Key(-5000, "sud"), Out(-4900, "sud"), Out(-4000, "nat@box:~$ sud"), Key(-3000, "o reboot"), Out(-2900, "o reboot")], 0, &["y\nsudnat@box:~$ sudo reboot", "y", "sudnat@box:~$ sudo reboot", "sudo reboot", "ysudo reboot"]),
            ("Ctrl+O runs the line called back, and it asks for a password", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "\x1b[A"), Out(-7900, "sudo ls"), Key(-7000, "\x0f"), Out(-6900, "\r\n[sudo] password for nat: "), Key(-1, "hunter2")], 600, &["sudo ls\n[sudo] password for nat:", "sudo ls", "[sudo] password for nat:"]),
            ("picked from a list that fills the screen, then typed on", person, &[Out(-9000, "nat@box:~$ "), Key(-8000, "\x12"), Out(-7900, "\x1b[?1049h\x1b[2J\x1b[H> "), Key(-7000, "reb"), Out(-6900, "reb"), Key(-6000, "\r"), Out(-5900, "\x1b[?1049l\r\x1b[Knat@box:~$ sudo reboot"), Key(-1000, " now"), Out(-900, " now")], 0, &["sudo reboot now"]),
            ("a console of Windows goes to the next prompt without a line break", person, &[Out(-9000, "\x1b[4;1HC:\\Users\\nat>"), Key(-8000, "mkdir x"), Out(-7900, "mkdir x"), Sent, Out(-7700, "\x1b[6;1HC:\\Users\\nat>"), Key(-5000, "\x1b[A\x1b[A"), Out(-4900, "rmdir /s /q projects")], 0, &["rmdir /s /q projects"]),
            ("Ctrl+C and a command in one go", agent, &[Out(-9000, "$ "), Key(-800, "tail -f x"), Out(-700, "tail -f x"), Sent, Out(-600, "\r\nline"), Key(-1, "\x03sudo reboot"), Out(60, "^C")], 600, &["sudo reboot"]),
            ("two passwords in one go", agent, &[Out(-9000, "Old: "), Key(-400, "hunter1"), Sent, Key(-1, "hunter2")], 600, &[]),
            ("a question on a line of its own, answered before it came", person, &[Out(-9000, "$ "), Key(-400, "./ask"), Out(-300, "./ask"), Sent, Key(-150, "hun"), Out(-100, "\r\nEnter your API token:\r\n"), Key(-1, "ter2")], 600, &[]),
            ("a password, after a letter was typed too early at the question before it", person, &[Out(-9900, "$ "), Key(-9800, "sudo a"), Out(-9700, "sudo a"), Sent, Out(-9600, "\r\nPassword: "), Key(-9000, "hunter2"), Sent, Key(-8900, "s"), Out(-8000, "\r\n$ s"), Key(-7000, "udo b"), Out(-6900, "udo b"), Sent, Out(-6800, "\r\nPassword: "), Key(-1000, "hunter2")], 600, &[]),
            ("a second password asked for on the same line", person, &[Out(-9000, "Old: "), Key(-400, "hunter1"), Sent, Out(-100, "New: "), Key(-1, "hunter2")], 600, &[]),
            // 上一個指令最後沒有換行，提示字元接在它的輸出後面：bash 不知道，照它以為的位置重畫（真的 bash 送的就是這樣）。
            // The output before ended without a line break, and the prompt stands behind it: bash does not know, and draws where it takes the line to be (this is what a real one sends).
            ("called back after a longer line, behind output without a line break", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "curl box/up"), Out(-9740, "curl box/up"), Sent, Out(-9600, "\r\nOKnat@box:~$ "), Key(-5000, "\x1b[A"), Out(-4900, "ls -la /usr /etc /var /opt | sort | wc"), Key(-1, "\x1b[A"), Out(80, "\r\x1b[11C\x1b[27Psudo reboot")], 280, &["sudo reboot", "OKnat@box:~sudo rebootwc", "do rebootwc"]),
            ("emptied and typed again, behind output without a line break", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "curl box/up"), Out(-9740, "curl box/up"), Sent, Out(-9600, "\r\nOKnat@box:~$ "), Key(-5000, "ls -la /usr /etc /var /opt | sort | wc"), Out(-4900, "ls -la /usr /etc /var /opt | sort | wc"), Key(-3000, "\x15"), Out(-2900, "\r\x1b[11C\x1b[K"), Key(-1, "sudo reboot"), Out(80, "sudo reboot")], 120, &["sudo reboot", "OKnat@box:~sudo reboot", "do reboot"]),
            ("called back behind such output, it ends like a prompt, and goes on", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "curl box/up"), Out(-9740, "curl box/up"), Sent, Out(-9600, "\r\nOKnat@box:~$ "), Key(-5000, "\x1b[A"), Out(-4900, "ls -la /usr /etc /var /opt | sort | wc"), Key(-3000, "\x1b[A"), Out(-2900, "\r\x1b[11C\x1b[25Psudo reboot >"), Key(-1, " x"), Out(80, " x")], 120, &["sudo reboot > x", "OKnat@box:~sudo reboot > x", "x", "do reboot > x"]),
            ("the window's edge goes through the prompt behind such output", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "curl box/up"), Out(-9740, "curl box/up"), Sent, Out(-9600, "\r\n012345678901234567890123456789012345678901234567890123456789012345678901nat@box:~$ "), Key(-5000, "\x1b[A"), Out(-4900, "ls -la /usr /etc /var /opt | sort | wc"), Key(-1, "\x1b[A"), Out(80, "\r\x1b[11C\x1b[27Psudo reboot")], 280, &["sudo reboot", "ls -la /sudo reboot"]),
            ("the prompt has something new in front, which is no output", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, ". v/activate"), Out(-9740, ". v/activate"), Sent, Out(-9600, "\r\n(v) nat@box:~$ "), Key(-5000, "\x1b[A"), Out(-4900, "ls -la /usr /etc /var /opt | sort | wc"), Key(-1, "\x1b[A"), Out(80, "\r\x1b[15C\x1b[27Psudo reboot")], 280, &["sudo reboot"]),
            ("the sign at the end of a prompt is a prompt elsewhere", person, &[Out(-9900, "$ "), Key(-9800, "bash"), Out(-9740, "bash"), Sent, Out(-9600, "\r\nnat@box:~$ "), Key(-5000, "\x1b[A"), Out(-4900, "ls -la /usr /etc /var /opt | sort | wc"), Key(-1, "\x1b[A"), Out(80, "\r\x1b[11C\x1b[27Psudo reboot")], 280, &["sudo reboot"]),
            ("typed ahead after a line behind output, at a prompt that does not look like one", person, &[Out(-9900, "box ✗ "), Key(-9800, "curl box/up"), Out(-9740, "curl box/up"), Sent, Out(-9600, "\r\nOKbox ✗ "), Key(-8000, "sleep 1"), Out(-7900, "sleep 1"), Sent, Out(-7800, "\r\n"), Key(-7500, "su"), Out(-7400, "su"), Out(-7000, "box ✗ su"), Key(-3000, "do sys\t"), Out(-2900, "do systemctl "), Key(-1, "stop x"), Out(80, "stop x")], 120, &["sudo systemctl stop x"]),
            ("a line behind output, written out to be looked at first", person, &[Out(-9900, "nat@box:~$ "), Key(-9800, "curl box/up"), Out(-9740, "curl box/up"), Sent, Out(-9600, "\r\nOKnat@box:~$ "), Key(-8000, "sudo !!"), Out(-7900, "sudo !!"), Sent, Out(-7800, "\r\nnat@box:~$ sudo reboot")], 0, &["sudo reboot"]),
            ("a secret, behind output and the words that asked for one before", person, &[Out(-9900, "PIN "), Key(-9000, "1234"), Sent, Out(-8900, "\r\nbadPIN "), Key(-1, "5678")], 600, &[]),
            // agent 一次送好幾行。/ An agent sends several lines at once.
            ("the line before is still running", agent, &[Out(-9000, "$ "), Key(-400, "sleep 3"), Out(-300, "sleep 3"), Sent, Key(-1, "sudo reboot"), Out(60, "\r\n")], 600, &["sudo reboot"]),
            ("nothing came back since the line before", agent, &[Out(-9000, "$ "), Key(-400, "sleep 3"), Out(-300, "sleep 3"), Sent, Key(-1, "sudo reboot")], 600, &["sudo reboot"]),
            ("the line before has ended", agent, &[Out(-9000, "$ "), Key(-400, "sleep 0.3"), Out(-300, "sleep 0.3"), Sent, Key(-1, "sudo reboot"), Out(60, "\r\n"), Out(350, "$ sudo reboot")], 390, &["sudo reboot"]),
            ("the line before asks for a password", agent, &[Out(-9000, "$ "), Key(-400, "sudo ls"), Out(-300, "sudo ls"), Sent, Key(-1, "hunter2"), Out(60, "\r\n[sudo] password for nat: ")], 600, &["[sudo] password for nat:"]),
            ("a line called back while the one before still runs", agent, &[Out(-9000, "$ "), Key(-400, "sleep 0.3"), Out(-300, "sleep 0.3"), Sent, Key(-1, "\x1b[A now"), Out(60, "\r\n^[[A now"), Out(350, "$ sudo reboot now")], 600, &["sudo reboot now"]),
            ("a completion that takes a while", agent, &[Out(-9000, "$ "), Key(-1, "sudo reb\t"), Out(50, "sudo reb"), Out(350, "oot ")], 600, &["sudo reboot"]),
        ];
        let got: Vec<_> = cases.iter().map(|(what, guard, steps, ..)| (*what, play(guard(24, 80), steps))).collect();
        let want: Vec<_> = cases.iter().map(|(what, _, _, at, lines)| (*what, (*at, lines.iter().map(ToString::to_string).collect::<Vec<_>>()))).collect();
        let wrong: Vec<_> = got.iter().zip(&want).filter(|(g, w)| g != w).collect();
        assert!(wrong.is_empty(), "got / want:\n{}", wrong.iter().map(|(g, w)| format!("{g:?}\n{w:?}\n")).collect::<String>());
    }

    /// 打一行、送出去，裝置接著回 `answer`。/ A line is typed and sent, and the device answers `answer`.
    fn run(g: &mut TerminalGuard, line: &str, answer: &str) {
        press(g, line, line);
        g.reset();
        g.output(answer.as_bytes(), Instant::now());
    }

    /// 打 `keys`，裝置畫出 `drawn`。/ `keys` are typed, and the device draws `drawn`.
    fn press(g: &mut TerminalGuard, keys: &str, drawn: &str) {
        g.split(keys, Instant::now());
        g.output(drawn.as_bytes(), Instant::now());
    }

    /// 給人看的那一行。/ The line shown to people.
    fn first(g: &TerminalGuard) -> String {
        g.lines().into_iter().next().unwrap_or_default()
    }

    /// 再多次沒有換行的輸出，也還認得提示字元，和外面那一層 shell 的。
    /// However often the output has no line break, the prompt is still known, and so is the one of the shell outside.
    #[test]
    fn a_prompt_behind_output_stays_known() {
        let mut g = TerminalGuard::new(24, 80);
        g.output("➜  box ".as_bytes(), Instant::now());
        run(&mut g, "bash", "\r\nnat@box:~$ ");
        for id in 0..12 {
            run(&mut g, "curl box", &format!("\r\n{{\"id\":{id}}}nat@box:~$ "));
        }
        press(&mut g, "\x1b[A", "ls -la /usr /etc /var /opt | sort | wc");
        press(&mut g, "\x1b[A", "\r\x1b[11C\x1b[27Psudo reboot");
        assert_eq!(first(&g), "sudo reboot");
        // Ctrl+U、Ctrl+D：回到外面那一層。/ Ctrl+U and Ctrl+D: back in the shell outside.
        press(&mut g, "\x15\x04", "\r\x1b[11C\x1b[Kexit\r\n➜  box ");
        press(&mut g, "sudo reboot", "sudo reboot");
        assert_eq!(first(&g), "sudo reboot");
    }

    /// 提示字元接在輸出後面，視窗又改了大小：shell 以為的那一行也照新的寬度折。
    /// The prompt stands behind output and the window changes its size: the line as the shell has it wraps at the new width too.
    #[test]
    fn behind_output_the_line_wraps_where_the_window_does() {
        let mut g = TerminalGuard::new(24, 80);
        g.output(b"nat@box:~$ ", Instant::now());
        run(&mut g, "curl box", "\r\nOKnat@box:~$ ");
        press(&mut g, "\x1b[A", "curl box");
        g.tracker.resize(24, 20);
        // bash 重畫提示字元；叫出來的第一筆折成三列，第二筆從第一列重寫。/ bash draws its prompt again; the first line called back takes three rows, the second is written from the first row on.
        press(&mut g, "\x1b[A", "\r\x1b[Knat@box:~$ ls -la /usr /etc /var /opt | sort | wc");
        press(&mut g, "\x1b[A", "\x1b[2A\x1b[2Csudo reboot\x1b[K\x1b[B\r\x1b[K\x1b[A\x1b[2C");
        assert_eq!(first(&g), "sudo reboot");
    }
}
