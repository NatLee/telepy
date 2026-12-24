//! 打的那一行是什麼意思：切成字（引號、`\`、註解）、認出指令與它的旗標；反過來，一個名稱要怎麼寫這裡才讀得回同一個。純函式。
//! 名稱與意思照系統的 `sftp`；它默默忽略的（多出來的路徑）這裡說出來，什麼都不做。
//!
//! What a typed line means: cut into words (quotes, `\`, comments), the command and its flags recognised; and the other way
//! round, how to write a name so that it reads back as the same one. Pure. Names and meaning are those of the system's
//! `sftp`; what that one ignores without a word (a path too many) is said here, and nothing is done.

use crate::table;

/// 哪個指令。/ Which command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name {
    Ls,
    Cd,
    Pwd,
    Get,
    Put,
    Mkdir,
    Rmdir,
    Rm,
    Rename,
    Chmod,
    Chown,
    Chgrp,
    Ln,
    Symlink,
    Df,
    Lls,
    Lcd,
    Lpwd,
    Lmkdir,
    Shell,
    Help,
    Exit,
}

/// 那個位置要的是什麼（Tab 照它補）。/ What belongs in that place (Tab goes by it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    There,
    ThereFolder,
    Here,
    HereFolder,
    /// 權限，八進位。/ Permissions, in octal.
    Mode,
    /// 使用者或群組的號碼。/ The number of a user or a group.
    Id,
    Command,
}

/// 一個指令：認它、說明它、Tab 補它，都看這一筆。/ One command: recognising it, explaining it and completing it with Tab all go by this entry.
#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub name: Name,
    pub word: &'static str,
    /// 別的寫法。/ Other names for it.
    pub also: &'static [&'static str],
    pub flags: &'static str,
    pub usage: &'static str,
    pub takes: &'static [Takes],
    /// 至少要幾個。/ How many it needs at least.
    pub least: usize,
}

const fn command(name: Name, word: &'static str, also: &'static [&'static str], flags: &'static str, usage: &'static str, takes: &'static [Takes], least: usize) -> Command {
    Command { name, word, also, flags, usage, takes, least }
}

/// 照 `help` 列的順序。/ In the order `help` lists them.
pub const COMMANDS: &[Command] = &[
    command(Name::Ls, "ls", &["dir"], "1afhlnrSt", "ls [-1afhlnrSt] [<path>]", &[Takes::There], 0),
    command(Name::Cd, "cd", &["chdir"], "", "cd [<folder>]", &[Takes::ThereFolder], 0),
    command(Name::Pwd, "pwd", &[], "", "pwd", &[], 0),
    command(Name::Get, "get", &["mget"], "rRpP", "get [-r] [-p] <path> [<local path>]", &[Takes::There, Takes::Here], 1),
    command(Name::Put, "put", &["mput"], "rRpP", "put [-r] [-p] <local path> [<path>]", &[Takes::Here, Takes::There], 1),
    command(Name::Mkdir, "mkdir", &[], "", "mkdir <folder>", &[Takes::ThereFolder], 1),
    command(Name::Rmdir, "rmdir", &[], "", "rmdir <folder>", &[Takes::ThereFolder], 1),
    command(Name::Rm, "rm", &["delete"], "", "rm <path>", &[Takes::There], 1),
    command(Name::Rename, "rename", &[], "", "rename <old> <new>", &[Takes::There, Takes::There], 2),
    command(Name::Chmod, "chmod", &[], "", "chmod <number> <path>", &[Takes::Mode, Takes::There], 2),
    command(Name::Chown, "chown", &[], "", "chown <number> <path>", &[Takes::Id, Takes::There], 2),
    command(Name::Chgrp, "chgrp", &[], "", "chgrp <number> <path>", &[Takes::Id, Takes::There], 2),
    command(Name::Ln, "ln", &[], "s", "ln [-s] <old> <new>", &[Takes::There, Takes::There], 2),
    command(Name::Symlink, "symlink", &[], "", "symlink <old> <new>", &[Takes::There, Takes::There], 2),
    command(Name::Df, "df", &[], "hi", "df [-i] [<path>]", &[Takes::There], 0),
    command(Name::Lls, "lls", &[], "", "lls [<path>]", &[Takes::Here], 0),
    command(Name::Lcd, "lcd", &["lchdir"], "", "lcd [<folder>]", &[Takes::HereFolder], 0),
    command(Name::Lpwd, "lpwd", &[], "", "lpwd", &[], 0),
    command(Name::Lmkdir, "lmkdir", &[], "", "lmkdir <folder>", &[Takes::HereFolder], 1),
    command(Name::Shell, "!", &[], "", "!<command>", &[], 0),
    command(Name::Help, "help", &["?"], "", "help [<command>]", &[Takes::Command], 0),
    command(Name::Exit, "exit", &["quit", "bye"], "", "exit", &[], 0),
];

/// 系統的 `sftp` 有、這裡沒有的。/ What the system's `sftp` has and this does not.
const NOT_HERE: &[&str] = &["reget", "reput", "copy", "cp", "lumask", "progress", "version"];

/// 在別的地方叫這個名字的。/ What they are called elsewhere.
const ELSEWHERE: &[(&str, &str)] = &[
    ("mv", "rename"),
    ("move", "rename"),
    ("ren", "rename"),
    ("ll", "ls -l"),
    ("la", "ls -a"),
    ("md", "mkdir"),
    ("rd", "rmdir"),
    ("del", "rm"),
    ("download", "get"),
    ("upload", "put"),
    ("send", "put"),
    ("recv", "get"),
    ("logout", "exit"),
    ("close", "exit"),
    ("q", "exit"),
];

pub fn find(typed: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name != Name::Shell && (c.word.eq_ignore_ascii_case(typed) || c.also.iter().any(|a| a.eq_ignore_ascii_case(typed))))
}

/// 沒有這個指令：這裡刻意沒有的，或打錯了。/ No such command: one this prompt leaves out, or a slip.
fn unknown(typed: String) -> Wrong {
    match NOT_HERE.iter().find(|n| n.eq_ignore_ascii_case(&typed)) {
        Some(not_here) => Wrong::NotHere(not_here),
        None => Wrong::Unknown { meant: meant(&typed), typed },
    }
}

/// `help <指令>`：連 `!` 也查得到。/ `help <command>`: `!` is found as well.
pub fn about(typed: &str) -> Result<&'static Command, Wrong> {
    COMMANDS.iter().find(|c| c.word == typed).or_else(|| find(typed)).ok_or_else(|| unknown(typed.to_string()))
}

/// 大概想打哪個。/ Which one was probably meant.
fn meant(typed: &str) -> Option<&'static str> {
    let typed = typed.to_ascii_lowercase();
    if let Some((_, here)) = ELSEWHERE.iter().find(|(there, _)| *there == typed) {
        return Some(here);
    }
    // 短的只差一個字才算，不然什麼都像 `ls`。/ A short one may differ by one letter only, or everything looks like `ls`.
    let near = |c: &&'static Command| strsim::damerau_levenshtein(&typed, c.word);
    let far = if typed.len() > 4 { 2 } else { 1 };
    COMMANDS.iter().filter(|c| typed.len() > 1 && c.word.len() > 1 && near(c) <= far).min_by_key(near).map(|c| c.word)
}

/// 一個字；每個字元記著是不是照字面的（在引號裡，或前面有 `\`）。/ One word; each character knows whether it is meant literally (in quotes, or after a `\`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Word(Vec<(char, bool)>);

impl Word {
    pub fn chars(&self) -> &[(char, bool)] {
        &self.0
    }

    /// 就是這些字。照字面的 `~` 不是家目錄：前面加上 `./`。/ These very characters. A `~` meant literally is not the home folder: it gets `./` in front.
    pub fn text(&self) -> String {
        let text: String = self.0.iter().map(|(c, _)| *c).collect();
        if self.0.first() == Some(&('~', true)) { format!("./{text}") } else { text }
    }

    /// 當成有萬用字元的樣式（[`crate::xfer::paths::fits`]）：照字面的那些前面加上 `\`。/ As a pattern with wildcards ([`crate::xfer::paths::fits`]): what is meant literally gets a `\` in front.
    pub fn pattern(&self) -> String {
        let mut out = String::from(if self.0.first() == Some(&('~', true)) { "./" } else { "" });
        for (c, literally) in &self.0 {
            if *c == '\\' || (*literally && matches!(c, '*' | '?' | '[' | ']')) {
                out.push('\\');
            }
            out.push(*c);
        }
        out
    }

    fn is_a_flag(&self) -> bool {
        self.0.len() > 1 && self.0.first() == Some(&('-', false))
    }
}

/// 切好的一行。/ A line cut into words.
#[derive(Debug, Default)]
struct Cut {
    /// 每個字，與它從第幾個字元開始。/ Each word, and the character it begins at.
    words: Vec<(usize, Word)>,
    /// 還沒關的引號。/ A quote still open.
    open: Option<char>,
    /// 最後一個字還沒結束：這一行就停在它後面。/ The last word has not ended: the line stops right behind it.
    within: bool,
}

/// `\` 讓後面那個字元只是它自己；Windows 上它是路徑的一部分，不是這個意思。/ A `\` makes the next character only itself; on Windows it is part of paths and means nothing of the kind.
fn cut(line: &str, windows: bool) -> Cut {
    let mut out = Cut::default();
    let mut word: Option<(usize, Word)> = None;
    let mut chars = line.chars().enumerate().peekable();
    while let Some((at, c)) = chars.next() {
        if out.open.is_none() && matches!(c, ' ' | '\t') {
            out.words.extend(word.take());
            continue;
        }
        if out.open.is_none() && word.is_none() && c == '#' {
            break;
        }
        let next = chars.peek().map(|(_, c)| *c);
        let word = &mut word.get_or_insert_with(|| (at, Word::default())).1.0;
        match (out.open, c, next) {
            (Some(quote), c, _) if c == quote => out.open = None,
            (None, '\'' | '"', _) => out.open = Some(c),
            (open, '\\', Some(next)) if !windows && open.is_none_or(|quote| next == quote || next == '\\') => {
                word.push((next, true));
                chars.next();
            }
            (open, c, _) => word.push((c, open.is_some())),
        }
    }
    out.within = word.is_some();
    out.words.extend(word);
    out
}

/// 要做的事。/ What is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub name: Name,
    flags: String,
    /// 路徑（數字不在裡面）。/ The paths (a number is not among them).
    pub paths: Vec<Word>,
    /// `chmod`、`chown`、`chgrp` 的那個數字。/ The number of `chmod`, `chown`, `chgrp`.
    pub number: u32,
    /// `!` 與 `lls` 後面的字，原樣給這台電腦的 shell。/ What follows `!` and `lls`, given to this computer's shell as it is.
    pub rest: String,
}

impl Asked {
    /// 有沒有給其中一個旗標。/ Whether one of these flags was given.
    pub fn has(&self, any_of: &str) -> bool {
        self.flags.contains(|c| any_of.contains(c))
    }

    pub fn path(&self, at: usize) -> Option<&Word> {
        self.paths.get(at)
    }
}

/// 為什麼不做。/ Why it is not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    Unclosed,
    Unknown { typed: String, meant: Option<&'static str> },
    NotHere(&'static str),
    Flag(&'static Command, char),
    TooFew(&'static Command),
    TooMany(&'static Command),
    NotANumber(&'static Command),
}

/// 一行；空的、只有註解的 = `None`。/ One line; empty or only a comment = `None`.
pub fn parse(line: &str, windows: bool) -> Result<Option<Asked>, Wrong> {
    let line = line.trim_start_matches([' ', '\t']);
    let shell = |name, rest: &str| Ok(Some(Asked { name, flags: String::new(), paths: Vec::new(), number: 0, rest: rest.trim().to_string() }));
    if let Some(rest) = line.strip_prefix('!') {
        return shell(Name::Shell, rest);
    }
    let cut = cut(line, windows);
    let Some((_, first)) = cut.words.first() else { return if cut.open.is_some() { Err(Wrong::Unclosed) } else { Ok(None) } };
    let typed = first.text();
    if typed.is_empty() && cut.open.is_some() {
        return Err(Wrong::Unclosed);
    }
    let Some(command) = find(&typed) else { return Err(unknown(typed)) };
    // 引號怎麼算由那個 shell 決定。/ What its quotes mean is up to that shell.
    if command.name == Name::Lls {
        return shell(Name::Lls, line.split_once([' ', '\t']).map_or("", |(_, rest)| rest));
    }
    if cut.open.is_some() {
        return Err(Wrong::Unclosed);
    }
    let (mut flags, mut paths, mut only_paths) = (String::new(), Vec::new(), false);
    for (_, word) in cut.words.into_iter().skip(1) {
        if only_paths || !word.is_a_flag() {
            paths.push(word);
        } else if word.text() == "--" {
            only_paths = true;
        } else {
            for flag in word.text().chars().skip(1) {
                if !command.flags.contains(flag) {
                    return Err(Wrong::Flag(command, flag));
                }
                flags.push(flag);
            }
        }
    }
    if paths.len() > command.takes.len() {
        return Err(Wrong::TooMany(command));
    }
    if paths.len() < command.least {
        return Err(Wrong::TooFew(command));
    }
    let number = match command.takes.first() {
        Some(kind @ (Takes::Mode | Takes::Id)) => {
            let text = paths.remove(0).text();
            let number = if *kind == Takes::Mode { u32::from_str_radix(&text, 8).ok().filter(|m| *m <= 0o7777) } else { text.parse().ok() };
            number.ok_or(Wrong::NotANumber(command))?
        }
        _ => 0,
    };
    Ok(Some(Asked { name: command.name, flags, paths, number, rest: String::new() }))
}

impl Wrong {
    /// 說給人聽。`device` = 換成系統的 `sftp` 時要打的那一台。/ In words. `device` = the one to type when going over to the system's `sftp`.
    pub fn said(&self, device: &str) -> String {
        match self {
            Wrong::Unclosed => ts!("A quote is opened and never closed.").into(),
            Wrong::Unknown { typed, meant: Some(meant) } => tr!("There is no command `{}` here. Did you mean `{meant}`?", shown(typed)),
            Wrong::Unknown { typed, meant: None } => tr!("There is no command `{}` here. `help` lists them.", shown(typed)),
            Wrong::NotHere(command) => tr!("`{command}` is not in this prompt. The system's sftp has it: `telepy sftp --plain {device}`"),
            Wrong::Flag(command, flag) => tr!("`{}` has no -{}: {}", command.word, shown(&flag.to_string()), command.usage),
            Wrong::TooFew(command) => tr!("`{}` needs more than that: {}", command.word, command.usage),
            Wrong::TooMany(command) if command.takes.is_empty() => tr!("`{}` takes nothing after it.", command.word),
            Wrong::TooMany(command) => tr!("`{}` takes less than that: {}\nA name with blanks goes in quotes; for several files use a wildcard such as *.log.", command.word, command.usage),
            Wrong::NotANumber(command) if command.name == Name::Chmod => ts!("`chmod` takes the permissions as a number, such as 644 or 755.").into(),
            Wrong::NotANumber(command) => tr!("`{}` takes a number, not a name: names are not known over SFTP. `ls -n` shows the numbers.", command.word),
        }
    }
}

/// 打的字放進一句話裡：拿掉控制字元，太長就截。/ Typed text inside a sentence: no control characters, and cut when it is long.
fn shown(typed: &str) -> String {
    crate::ui::clip(&crate::clean::line(typed), 40)
}

// ---------------------------------------------------------------- 名稱怎麼寫 / how a name is written

/// 不加引號會被讀成別的意思嗎。`at_start` = 在一個字的開頭。/ Whether it would be read as something else without quotes. `at_start` = at the beginning of a word.
fn special(c: char, at_start: bool) -> bool {
    matches!(c, ' ' | '\t' | '\'' | '"' | '\\' | '*' | '?' | '[' | ']') || (at_start && matches!(c, '-' | '~' | '#' | '!'))
}

/// 放在引號 `quote` 裡。/ Inside the quotes `quote`.
fn within(name: &str, quote: char, windows: bool) -> String {
    let other = if quote == '"' { '\'' } else { '"' };
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            // Windows 沒有 `\` 可用：關掉引號，用另一種引號寫這一個，再打開。/ Windows has no `\` for this: close, write this one in the other quotes, open again.
            c if c == quote && windows => out.extend([quote, other, c, other, quote]),
            c if (c == quote || c == '\\') && !windows => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out
}

/// 一個名稱照這樣打，讀回來就是它。/ A name typed like this reads back as the same.
fn quoted(name: &str) -> String {
    let odd = name.is_empty() || name.chars().enumerate().any(|(i, c)| special(c, i == 0));
    if odd { format!("\"{}\"", within(name, '"', cfg!(windows))) } else { name.to_string() }
}

/// 照著打就對的一行：`command` 是指令與旗標，後面是路徑（`~/…` = 家目錄裡的）。/ A line to type as it is: `command` is the command with its flags, then come paths (`~/…` = inside the home folder).
pub fn line(command: &str, paths: &[&str]) -> String {
    let written = |path: &&str| match path.strip_prefix("~/") {
        // 在引號裡的 `~` 只是一個字元。/ A `~` inside quotes is only a character.
        Some(inside) if !inside.is_empty() => format!("~/{}", quoted(inside)),
        _ if matches!(*path, "~" | "~/") => path.to_string(),
        _ => quoted(path),
    };
    let words: Vec<String> = [command.to_string()].into_iter().chain(paths.iter().map(written)).collect();
    // 名稱是裝置給的。/ The names come from the device.
    format!("`{}`", crate::clean::line(&words.join(" ")))
}

/// 按 Tab 時游標前的那個字。/ The word before the cursor when Tab is pressed.
#[derive(Debug, PartialEq, Eq)]
pub struct Under {
    pub takes: Takes,
    /// 最後一個 `/` 為止，已經打好的資料夾；沒有就是空的。/ The folder typed so far, up to the last `/`; empty without one.
    pub folder: Word,
    /// 它後面那一段，要補的就是它。/ What follows it: the part to complete.
    pub part: String,
    /// 那一段從第幾個字元開始；補好的從這裡換掉。/ The character that part begins at; what it is completed to goes there.
    pub at: usize,
    /// 那一段在哪種引號裡。/ The quotes that part is in.
    pub quote: Option<char>,
    /// 前面還有字（`-` 開頭的名稱才不必防）。/ Something of the same word is before it (so a name beginning with `-` needs no care).
    pub inside: bool,
}

/// `None` = 這裡沒有東西可以補。/ `None` = nothing to complete here.
pub fn under(before: &str, windows: bool) -> Option<Under> {
    if before.trim_start_matches([' ', '\t']).starts_with('!') {
        return None;
    }
    let slash = |c: char, here: bool| c == '/' || (windows && here && c == '\\');
    let cut = cut(before, windows);
    let length = before.chars().count();
    let (first, last) = (cut.words.first().map(|(_, word)| word.text()), if cut.within { cut.words.last() } else { None });
    let (start, word) = last.map_or((length, Word::default()), |(start, word)| (*start, word.clone()));
    let earlier = cut.words.len().saturating_sub(usize::from(cut.within));
    let takes = if earlier == 0 {
        Takes::Command
    } else {
        let command = find(&first.unwrap_or_default())?;
        if word.is_a_flag() {
            return None;
        }
        // 註解裡面。/ Inside a comment.
        if !cut.within && !before.ends_with([' ', '\t']) {
            return None;
        }
        let place = cut.words.iter().take(earlier).skip(1).filter(|(_, w)| !w.is_a_flag()).count();
        if command.name == Name::Lls { Takes::Here } else { *command.takes.get(place)? }
    };
    let here = matches!(takes, Takes::Here | Takes::HereFolder);
    // 重走一次這個字，找最後一個 `/` 後面的位置，與那裡在不在引號裡。/ This word once more, for the place after its last `/` and whether that is inside quotes.
    let (mut at, mut quote, mut open) = (start, None, None::<char>);
    let mut chars = before.chars().enumerate().skip(start).peekable();
    let mut taken = 0usize;
    let mut kept = 0usize;
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        let after = i.saturating_add(1);
        match (open, c, next) {
            (Some(q), c, _) if c == q => {
                open = None;
                continue;
            }
            (None, '\'' | '"', _) => {
                open = Some(c);
                if i == start {
                    (at, quote) = (after, open);
                }
                continue;
            }
            (open, '\\', Some(next)) if !windows && open.is_none_or(|q| next == q || next == '\\') => {
                chars.next();
            }
            (_, c, _) if slash(c, here) && takes != Takes::Command => (at, quote, kept) = (after, open, taken.saturating_add(1)),
            _ => {}
        }
        taken = taken.saturating_add(1);
    }
    let (folder, part) = word.0.split_at_checked(kept)?;
    Some(Under { takes, folder: Word(folder.to_vec()), part: part.iter().map(|(c, _)| *c).collect(), at, quote, inside: at > start })
}

impl Under {
    /// 補好的名稱要寫進那一行的字。`whole` = 補到底了（引號要關上）；`name` 已經帶著資料夾的 `/`。
    /// What the completed name is written as. `whole` = complete (its quotes are closed); `name` carries a folder's `/` already.
    pub fn written(&self, name: &str, whole: bool, windows: bool) -> String {
        match self.quote {
            Some(quote) => format!("{}{}", within(name, quote, windows), if whole { quote.to_string() } else { String::new() }),
            None if windows => {
                // `\` 在 Windows 上只是路徑的一部分。/ On Windows a `\` is only part of a path.
                let odd = name.chars().enumerate().any(|(i, c)| c != '\\' && special(c, i == 0 && !self.inside));
                if odd { format!("\"{}{}", within(name, '"', true), if whole { "\"" } else { "" }) } else { name.to_string() }
            }
            None => name.chars().enumerate().flat_map(|(i, c)| special(c, i == 0 && !self.inside).then_some('\\').into_iter().chain([c])).collect(),
        }
    }
}

/// 一組名稱開頭相同的部分。/ What a set of names have in common at their beginning.
pub fn common<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut names = names.into_iter();
    let Some(first) = names.next() else { return String::new() };
    let end = names.fold(first.len(), |end, name| {
        let same = first.char_indices().zip(name.chars()).take_while(|((_, a), b)| a == b).last().map_or(0, |((i, c), _)| i.saturating_add(c.len_utf8()));
        end.min(same)
    });
    // 附加在前一個字上的記號不能跟它分開。/ A mark that belongs to the character before it is not cut off from it.
    let whole = |end: usize| first.get(end..).and_then(|rest| rest.chars().next()).is_none_or(|c| table::width(&c.to_string()) > 0);
    let end = (0..=end).rev().find(|e| first.is_char_boundary(*e) && whole(*e)).unwrap_or(0);
    first.get(..end).unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(line: &str) -> Asked {
        parse(line, false).unwrap_or_else(|e| panic!("{line}: {e:?}")).unwrap_or_else(|| panic!("{line}: nothing"))
    }

    #[test]
    fn a_line_is_read_as_the_systems_sftp_reads_it() {
        for (line, name, flags, paths) in [
            ("ls", Name::Ls, "", vec![]),
            ("  LS -l -a  sub ", Name::Ls, "la", vec!["sub"]),
            ("ls -lh 'my dir'", Name::Ls, "lh", vec!["my dir"]),
            ("get -r a b", Name::Get, "r", vec!["a", "b"]),
            ("mget *.log", Name::Get, "", vec!["*.log"]),
            ("put \"it's\" x\\ y", Name::Put, "", vec!["it's", "x y"]),
            ("get a # b c d", Name::Get, "", vec!["a"]),
            ("get a#b", Name::Get, "", vec!["a#b"]),
            ("get -- -x", Name::Get, "", vec!["-x"]),
            ("get '-x' -r", Name::Get, "r", vec!["-x"]),
            ("get -", Name::Get, "", vec!["-"]),
            ("cd", Name::Cd, "", vec![]),
            ("cd ~/x", Name::Cd, "", vec!["~/x"]),
            ("cd '~'", Name::Cd, "", vec!["./~"]),
            ("rm 'a''b'c", Name::Rm, "", vec!["abc"]),
            ("rm 'it\\'s' ", Name::Rm, "", vec!["it's"]),
            ("rm \"a\\\\b\\c\"", Name::Rm, "", vec!["a\\b\\c"]),
            ("mkdir \"\"", Name::Mkdir, "", vec![""]),
            ("bye", Name::Exit, "", vec![]),
            ("?", Name::Help, "", vec![]),
        ] {
            let got = asked(line);
            assert_eq!((got.name, got.flags.as_str(), got.paths.iter().map(Word::text).collect::<Vec<_>>()), (name, flags, paths.iter().map(|p| p.to_string()).collect()), "{line}");
        }
        for nothing in ["", "   ", "# ls", "  #"] {
            assert_eq!(parse(nothing, false), Ok(None), "{nothing:?}");
        }
        let numbered = asked("chmod 0755 bin/run");
        assert_eq!((numbered.number, numbered.path(0).map(Word::text)), (0o755, Some("bin/run".into())));
        assert_eq!(asked("chown 1000 x").number, 1000);
        for (line, name, rest) in [("!ls -l | wc 'a", Name::Shell, "ls -l | wc 'a"), ("! ", Name::Shell, ""), ("lls -l 'a", Name::Lls, "-l 'a"), ("lls", Name::Lls, "")] {
            let got = asked(line);
            assert_eq!((got.name, got.rest.as_str()), (name, rest), "{line}");
        }
    }

    #[test]
    fn only_what_is_not_quoted_is_a_wildcard() {
        for (line, windows, pattern) in [
            ("ls *.log", false, "*.log"),
            ("ls '*.log'", false, "\\*.log"),
            ("ls a\\*b[0-9]", false, "a\\*b[0-9]"),
            ("ls '~'/x", false, "./~/x"),
            ("ls ~/x", false, "~/x"),
            ("ls a\\b*", true, "a\\\\b*"),
            ("ls 'a\\b'", true, "a\\\\b"),
        ] {
            assert_eq!(parse(line, windows).unwrap().unwrap().paths[0].pattern(), pattern, "{line}");
        }
    }

    #[test]
    fn what_is_wrong_is_said_and_nothing_is_done() {
        for (line, said) in [
            ("get 'a", "A quote is opened and never closed."),
            ("'", "A quote is opened and never closed."),
            ("mv a b", "There is no command `mv` here. Did you mean `rename`?"),
            ("ll", "There is no command `ll` here. Did you mean `ls -l`?"),
            ("sl", "There is no command `sl` here. Did you mean `ls`?"),
            ("renmae a b", "There is no command `renmae` here. Did you mean `rename`?"),
            ("cat x", "There is no command `cat` here. `help` lists them."),
            ("x", "There is no command `x` here. `help` lists them."),
            ("a\x1b[2Jb", "There is no command `a[2Jb` here. `help` lists them."),
            ("reget x", "`reget` is not in this prompt. The system's sftp has it: `telepy sftp --plain box`"),
            ("CP a b", "`cp` is not in this prompt. The system's sftp has it: `telepy sftp --plain box`"),
            ("ls -lz", "`ls` has no -z: ls [-1afhlnrSt] [<path>]"),
            ("mkdir -p a/b", "`mkdir` has no -p: mkdir <folder>"),
            ("get", "`get` needs more than that: get [-r] [-p] <path> [<local path>]"),
            ("rename a", "`rename` needs more than that: rename <old> <new>"),
            ("pwd x", "`pwd` takes nothing after it."),
            ("rm a b", "`rm` takes less than that: rm <path>\nA name with blanks goes in quotes; for several files use a wildcard such as *.log."),
            ("chmod u+x a", "`chmod` takes the permissions as a number, such as 644 or 755."),
            ("chmod 77777 a", "`chmod` takes the permissions as a number, such as 644 or 755."),
            ("chown pi a", "`chown` takes a number, not a name: names are not known over SFTP. `ls -n` shows the numbers."),
        ] {
            assert_eq!(parse(line, false).map_err(|e| e.said("box")), Err(said.to_string()), "{line}");
        }
    }

    /// 每個指令自己的寫法都讀得回自己；別的地方的叫法指到的也都在。/ Every command reads back from its own word, and what other places call them leads to one that is here.
    #[test]
    fn the_table_of_commands_holds_together() {
        for command in COMMANDS.iter().filter(|c| c.name != Name::Shell) {
            for word in [command.word].iter().chain(command.also) {
                assert_eq!(find(word).map(|c| c.name), Some(command.name), "{word}");
                assert!(!NOT_HERE.contains(word) && ELSEWHERE.iter().all(|(there, _)| there != word), "{word}");
            }
            assert!(command.usage.starts_with(command.word) && command.least <= command.takes.len(), "{}", command.word);
        }
        for (_, here) in ELSEWHERE {
            assert!(parse(&format!("{here} a b"), false).is_ok() || matches!(parse(&format!("{here} a b"), false), Err(Wrong::TooMany(_))), "{here}");
        }
    }

    #[test]
    fn a_name_that_is_written_reads_back_as_itself() {
        for name in ["plain.txt", "my file", "it's", "say \"hi\"", "a*b?[c]", "back\\slash", "-rf", "~", "#1", "", "資料 1", "tab\there", "both ' and \""] {
            let words = |line: &str, windows: bool| cut(line, windows).words.into_iter().map(|(_, w)| w).collect::<Vec<_>>();
            let literal = |w: &Word| w.0.iter().all(|(c, l)| *l || !special(*c, false));
            let line = format!("get {}", quoted(name));
            let read = words(&line, cfg!(windows));
            assert_eq!(read.len(), 2, "{line}");
            assert_eq!((read[1].text().trim_start_matches("./"), literal(&read[1]) || cfg!(windows)), (name, true), "{line}");
            assert!(!read[1].is_a_flag(), "{line}");
            // Tab 補出來的也一樣，兩種系統、三種引號。/ What Tab writes as well, on both kinds of system, in all three quotes.
            for windows in [false, true] {
                for start in ["get ", "get \"", "get '"] {
                    if name.is_empty() || (windows && name.contains('\\')) {
                        continue;
                    }
                    let under = under(start, windows).unwrap();
                    let line = format!("{}{}", start, under.written(name, true, windows));
                    let read = words(&line, windows);
                    assert_eq!((read.len(), read[1].text().trim_start_matches("./"), read[1].is_a_flag(), cut(&line, windows).open), (2, name, false, None), "{line}");
                }
            }
        }
        assert_eq!([quoted("a.b"), quoted("my file")], ["a.b", "\"my file\""]);
    }

    /// 訊息裡教人打的那一行，照著打就是那個路徑。/ The line a message tells people to type means that very path.
    #[test]
    fn a_line_to_type_means_the_path_it_is_about() {
        let place = crate::xfer::paths::Place { folder: "/home/pi/site".into(), home: "/home/pi".into() };
        for path in ["site/a b", "site/~", "site/~/x", "site/~a", "site/-x", "site/a*b", "site/#1", "a b", "-x", "~/x", "~", "it's \"quoted\"", "logs/", "資料/照片 1.jpg"].map(|p| format!("/home/pi/{p}")).iter().map(String::as_str).chain(["/etc/my file", "/", "/home/pi", "/home/pie"]) {
            let typed = line("get -rp", &[&place.short(path), "to here"]);
            let asked = parse(typed.trim_matches('`'), cfg!(windows)).unwrap().unwrap();
            let read: Vec<String> = asked.paths.iter().map(|w| place.full(&w.text()).replace("/./", "/")).collect();
            assert_eq!((asked.has("r"), read), (true, vec![path.to_string(), "/home/pi/site/to here".into()]), "{typed}");
        }
        assert_eq!([line("rm", &["~/a b"]), line("rename", &["a", "b\u{1b}[2J"])], ["`rm ~/\"a b\"`", "`rename a \"b[2J\"`"]);
    }

    #[test]
    fn tab_knows_which_word_it_completes() {
        let at = |line: &str| under(line, false).map(|u| (u.takes, u.folder.text(), u.part, u.at, u.quote));
        for (line, want) in [
            ("", Some((Takes::Command, "", "", 0, None))),
            ("re", Some((Takes::Command, "", "re", 0, None))),
            ("get ", Some((Takes::There, "", "", 4, None))),
            ("get -r si", Some((Takes::There, "", "si", 7, None))),
            ("get a/b/si", Some((Takes::There, "a/b/", "si", 8, None))),
            ("get a ./x", Some((Takes::Here, "./", "x", 8, None))),
            ("put x y", Some((Takes::There, "", "y", 6, None))),
            ("cd \"my dir/su", Some((Takes::ThereFolder, "my dir/", "su", 11, Some('"')))),
            ("cd \"my dir/\"", Some((Takes::ThereFolder, "my dir/", "", 11, Some('"')))),
            ("cd 'my dir'/su", Some((Takes::ThereFolder, "my dir/", "su", 12, None))),
            ("cd my\\ dir/s\\ u", Some((Takes::ThereFolder, "my dir/", "s u", 11, None))),
            ("cd \"my", Some((Takes::ThereFolder, "", "my", 4, Some('"')))),
            ("lls /et", Some((Takes::Here, "/", "et", 5, None))),
            ("chmod 6", Some((Takes::Mode, "", "6", 6, None))),
            ("get a b c", None),
            ("get -", None.or(Some((Takes::There, "", "-", 4, None)))),
            ("ls -l", None),
            ("!ls ", None),
            ("nope x", None),
            ("get # x", None),
        ] {
            assert_eq!(at(line), want.map(|(t, f, p, a, q)| (t, f.to_string(), p.to_string(), a, q)), "{line}");
        }
        let windows = under("put C:\\Users\\my", true).unwrap();
        assert_eq!((windows.folder.text(), windows.part.as_str(), windows.written("my file.txt", true, true)), ("C:\\Users\\".into(), "my", "\"my file.txt\"".into()));
        assert_eq!(under("get a\\b", true).map(|u| u.part), Some("a\\b".into()), "a device's path has no \\ between folders");
    }

    #[test]
    fn names_share_their_beginning() {
        assert_eq!([common(["site", "sign"]), common(["a"]), common([]), common(["資料1", "資料2"]), common(["ab", "b"])], ["si", "a", "", "資料", ""]);
        // か + 濁點 是一個字。/ か with its mark is one character.
        assert_eq!(common(["か\u{3099}x", "か"]), "");
    }
}
