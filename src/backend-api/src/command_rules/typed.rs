//! 一行指令的鍵盤那一邊：一口氣打了哪些字。裝置還沒畫出來的，畫面上看不到，只有這裡知道。編輯鍵（Tab、方向鍵、Ctrl+U…）
//! 做了什麼只有 shell 知道，所以在它之後重新算；退格就是少一個字。
//! The keyboard's side of a command line: what was typed in one go. What the device has not drawn yet is nowhere on the
//! screen, only here. What an editing key did (Tab, arrows, Ctrl+U…) only the shell knows, so the text starts over after
//! it; a backspace is one character less.

/// 最多記這麼多位元組。/ At most this many bytes are kept.
const MAX: usize = 4096;
/// 一個鍵的跳脫序列最長這麼多個字；再長就不是一個鍵。/ The escape sequence of a key has at most this many characters; what is longer is no key.
const MAX_ESCAPE: usize = 32;

#[derive(Debug, Default)]
pub struct Typed {
    run: String,
    /// 用過編輯鍵，或前面已經有字：這一行的開頭可能在 `run` 前面，要看畫面。/ An editing key was used, or text stood there already: the line may start before `run`, on the screen.
    edited: bool,
    /// 打到這裡時，游標停在一個新的提示字元後面：這一行可能從這裡才開始（前面的鍵被別的程式收走了，或前面的字是提示字元的一部分）。
    /// At this point the cursor stood at a new prompt: the line may start only here (another program took the keys before, or the text before is a part of the prompt).
    prompt_at: Option<usize>,
    /// 正在一串跳脫序列裡（方向鍵是 `ESC [ D`）：到目前為止的字。/ Inside an escape sequence (an arrow key is `ESC [ D`): what came so far.
    escape: Option<String>,
    /// Ctrl+R / Ctrl+S 之後打的是要找的字，不是這一行的。/ What is typed after Ctrl+R / Ctrl+S is looked for; it is not text of the line.
    search: bool,
    /// 最後一個編輯鍵會離開程式（Ctrl+D、Ctrl+Z、Ctrl+\）。/ The last editing key was one that leaves a program (Ctrl+D, Ctrl+Z, Ctrl+\).
    leaves: bool,
}

impl Typed {
    /// 一個鍵。`pasted` = 貼上的內容：裡面的換行、Tab 是字，不是鍵。/ One key. `pasted` = pasted text: its newlines and tabs are text, not keys.
    pub fn key(&mut self, c: char, pasted: bool) {
        if !pasted {
            if self.in_escape(c) {
                return;
            }
            if matches!(c, '\x7f' | '\x08') {
                self.run.pop();
                self.prompt_at = self.prompt_at.map(|at| at.min(self.run.len()));
                return;
            }
            if c.is_control() {
                let escape = (c == '\x1b').then(String::new);
                *self = Self { edited: true, search: matches!(c, '\x12' | '\x13'), leaves: matches!(c, '\x04' | '\x1a' | '\x1c'), escape, ..Self::default() };
                return;
            }
        }
        if self.search {
            return;
        }
        if self.run.len() >= MAX {
            *self = Self { edited: true, ..Self::default() };
        }
        self.run.push(if c == '\r' { '\n' } else { c });
    }

    /// 這個字屬於還沒結束的跳脫序列。/ The character belongs to an escape sequence that has not ended.
    fn in_escape(&mut self, c: char) -> bool {
        let Some(seq) = self.escape.as_mut() else { return false };
        seq.push(c);
        let more = match seq.strip_prefix('[') {
            Some(rest) => seq.len() < MAX_ESCAPE && !rest.ends_with(|c| ('\x40'..='\x7e').contains(&c)),
            None => seq == "O",
        };
        if !more {
            self.escape = None;
        }
        true
    }

    /// 接下來的鍵打在一個新的提示字元後面。在它出現之前按的編輯鍵（↑、Ctrl+R）可能這時才到 shell 那裡，所以還是要看畫面；離開程式的那個鍵
    /// （Ctrl+D）已經用掉了：這個提示字元就是它換來的。
    /// The next key is typed at a new prompt. An editing key pressed before it came (↑, Ctrl+R) may reach the shell only now, so the screen
    /// still has a say; the one that left a program (Ctrl+D) is spent: this prompt is what it brought.
    pub fn at_new_prompt(&mut self) {
        if self.run.is_empty() && (!self.edited || self.leaves) {
            *self = Self::default();
        } else {
            self.prompt_at = Some(self.run.len());
            (self.search, self.escape) = (false, None);
        }
    }

    /// 接下來的鍵前面已經有字：可能是這一行的開頭（別的程式寫的），也可能是提示字元的一部分，這一行才要從這裡開始。
    /// Text stands before the next key: it may be the beginning of the line (another program wrote it), or a part of the prompt, and the line starts only here.
    pub fn may_go_on(&mut self) {
        self.edited = true;
        self.prompt_at = Some(self.run.len());
    }

    /// 最後一個編輯鍵會離開程式（Ctrl+D、Ctrl+Z、Ctrl+\）。/ The last editing key was one that leaves a program (Ctrl+D, Ctrl+Z, Ctrl+\).
    pub fn leaves(&self) -> bool {
        self.leaves
    }

    /// 最後一個編輯鍵之後打的字。/ What was typed since the last editing key.
    pub fn text(&self) -> &str {
        &self.run
    }

    /// 從行首打起、中間沒用過編輯鍵：打的字就是整行。開頭可能有兩個地方，新的提示字元那裡在前（見 `prompt_at`）；都沒有 =
    /// 開頭要看畫面。
    /// Typed from the start of the line with no editing key in between: what was typed is the whole line. It may start in
    /// two places, the new prompt first (see `prompt_at`); none = the screen has to say how the line starts.
    pub fn whole(&self) -> impl Iterator<Item = &str> {
        let starts = [self.prompt_at, (!self.edited).then_some(0)];
        starts.into_iter().flatten().filter_map(|at| self.run.get(at..))
    }

    /// 打的字就是整行，開頭也只有一種可能。/ What was typed is the whole line, and it can start in one place only.
    pub fn is_the_line(&self) -> bool {
        !self.edited && self.prompt_at.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_in_one_go() {
        type Case = (&'static str, &'static str, &'static str, &'static [&'static str]);
        let cases: [Case; 11] = [
            ("plain", "sudo reboot", "sudo reboot", &["sudo reboot"]),
            ("erased and typed again", "sudo -i\x7f\x7f\x7f reboot", "sudo reboot", &["sudo reboot"]),
            ("more erased than typed", "a\x7f\x7f\x7fb", "b", &["b"]),
            ("an arrow key", "rm x\x1b[Dy", "y", &[]),
            ("a key in the application mode of the terminal", "rm x\x1bODy", "y", &[]),
            ("Ctrl and an arrow", "rm x\x1b[1;5Dy", "y", &[]),
            ("Alt+b", "rm x\x1bby", "y", &[]),
            ("a sequence that never ends is no key", "\x1b[1111111111111111111111111111111ls", "ls", &[]),
            ("Tab", "sys\tstop x", "stop x", &[]),
            ("looked for with Ctrl+R", "a\x12run", "", &[]),
            ("looked for, then taken to the line", "a\x12run\x05 y", " y", &[]),
        ];
        for (what, keys, text, whole) in cases {
            let mut t = Typed::default();
            keys.chars().for_each(|c| t.key(c, false));
            assert_eq!((t.text(), t.whole().collect::<Vec<_>>()), (text, whole.to_vec()), "{what}");
        }
    }

    #[test]
    fn pasted_newlines_and_tabs_are_text() {
        let mut t = Typed::default();
        "a\tb\rc\x1bd".chars().for_each(|c| t.key(c, true));
        assert_eq!(t.whole().collect::<Vec<_>>(), ["a\tb\nc\x1bd"]);
    }

    /// 新的提示字元出現時，前面打的可能被別的程式收走了，也可能還在路上：兩種都算。
    /// At a new prompt, what was typed before may have been taken by another program or still be on its way: both count.
    #[test]
    fn a_line_may_start_at_a_new_prompt() {
        let mut t = Typed::default();
        t.key('q', false);
        t.at_new_prompt();
        "ls".chars().for_each(|c| t.key(c, false));
        assert_eq!(t.whole().collect::<Vec<_>>(), ["ls", "qls"]);
        "\x7f\x7f\x7f".chars().for_each(|c| t.key(c, false));
        assert_eq!(t.whole().collect::<Vec<_>>(), ["", ""]);
        // 用過編輯鍵，再到新的提示字元：整行又都是打的。/ An editing key, then a new prompt: the whole line is typed again.
        t.key('\t', false);
        t.key('x', false);
        assert_eq!(t.whole().count(), 0);
        t.at_new_prompt();
        t.key('y', false);
        assert_eq!(t.whole().collect::<Vec<_>>(), ["y"]);
    }

    /// 前面已經有字：打的字可能是整行，也可能只是後半段（fzf 選了一行歷史指令）。
    /// Text stands before it already: what was typed may be the whole line, or only the rest of it (a line picked in fzf).
    #[test]
    fn a_line_may_go_on_from_what_is_shown() {
        let mut t = Typed::default();
        t.may_go_on();
        " now".chars().for_each(|c| t.key(c, false));
        assert_eq!((t.text(), t.whole().collect::<Vec<_>>(), t.is_the_line()), (" now", vec![" now"], false));
        t.key('\t', false);
        assert_eq!(t.whole().count(), 0);
    }

    #[test]
    fn a_key_that_leaves_a_program_is_known_until_the_next_editing_key() {
        for (keys, leaves) in [("cat\x04", true), ("\x1a", true), ("\x1c", true), ("\x04ls", true), ("\x04\x1b[A", false), ("ls\t", false), ("ls", false)] {
            let mut t = Typed::default();
            keys.chars().for_each(|c| t.key(c, false));
            assert_eq!(t.leaves(), leaves, "{keys:?}");
        }
    }

    #[test]
    fn only_so_much_is_kept() {
        let mut t = Typed::default();
        (0..MAX).for_each(|_| t.key('a', false));
        assert_eq!(t.whole().count(), 1);
        t.key('b', false);
        assert_eq!((t.text(), t.whole().count()), ("b", 0), "the start is gone, so the screen has to say it");
    }
}
