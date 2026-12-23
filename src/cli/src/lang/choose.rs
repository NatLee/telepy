//! 這次執行用哪個語言：純函式。由上往下，第一個成立的決定：不是給人看的 → 英文；`TELEPY_LANG` → 照它；終端機沒把握
//! 顯示 → 英文；存過的選擇；這台電腦的語言。
//! Which language a run uses: pure functions. From the top, the first that holds decides: not for people → English;
//! `TELEPY_LANG` → as it says; a terminal that may not show it → English; the saved choice; this computer's language.

use super::Lang;

/// 決定要看的東西。/ What the decision looks at.
pub struct Facts<'a> {
    pub for_people: bool,
    /// `TELEPY_LANG`。
    pub forced: Option<&'a str>,
    /// 翻譯齊了沒有（[`super::READY`]）。/ Whether the translations are complete enough ([`super::READY`]).
    pub ready: bool,
    /// 存過的選擇（`en` / `zh-TW` / `ja` / `auto`）。/ The saved choice.
    pub saved: Option<&'a str>,
    pub terminal: &'a Terminal,
    /// 這台電腦的語言；用到才問。/ This computer's language, asked only when needed.
    pub os: &'a dyn Fn() -> Lang,
}

/// `TELEPY_LANG` 說的語言；`auto`、認不得的 = 沒說。/ The language `TELEPY_LANG` names; `auto` or anything unknown = none.
fn named(value: &str) -> Option<Lang> {
    Lang::of_tag(value)
}

/// `TELEPY_LANG` 的值看不看得懂：`Some(None)` = `auto`。/ Whether a value of `TELEPY_LANG` is understood: `Some(None)` = `auto`.
pub fn forced(value: &str) -> Option<Option<Lang>> {
    if value.trim().eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    named(value).map(Some)
}

pub fn decide(f: &Facts) -> Lang {
    if !f.for_people {
        return Lang::En;
    }
    if let Some(lang) = f.forced.and_then(named) {
        return lang;
    }
    if !f.ready {
        return Lang::En;
    }
    let wanted = wanted(f.saved, f.os);
    if f.terminal.shows(wanted) {
        wanted
    } else {
        Lang::En
    }
}

/// 不管終端機顯示得了沒有，這個人要的語言：存過的，不然是這台電腦的。/ The language this person wants, whatever the terminal can show: the saved one, else this computer's.
pub fn wanted(saved: Option<&str>, os: &dyn Fn() -> Lang) -> Lang {
    saved.and_then(named).unwrap_or_else(os)
}

/// 環境變數說的語言：`LC_ALL`、`LC_MESSAGES`、`LANG` 依序看。`Some(En)` 也可能是「不會說的語言」；`None` = 沒說。
/// `LC_ALL=C` 是明說要英文；另外兩個的 `C` / `POSIX` 只是沒設（很多 Linux 映像檔、編輯器裡的終端機都是 `LANG=C.UTF-8`）。
/// The language the environment names: `LC_ALL`, `LC_MESSAGES`, `LANG` in that order. `Some(En)` may also be one the CLI
/// does not speak; `None` = it does not say. `LC_ALL=C` asks for English outright; `C` / `POSIX` in the other two only
/// means unset (many Linux images and terminals inside editors have `LANG=C.UTF-8`).
pub fn from_env(env: impl Fn(&str) -> Option<String>) -> Option<Lang> {
    let set = |k: &str| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let neutral = |v: &str| matches!(v.split('.').next(), Some("C" | "POSIX"));
    if let Some(all) = set("LC_ALL") {
        return Some(if neutral(&all) { Lang::En } else { Lang::of_tag(&all).unwrap_or_default() });
    }
    let named = ["LC_MESSAGES", "LANG"].into_iter().filter_map(set).find(|v| !neutral(v))?;
    Some(Lang::of_tag(&named).unwrap_or_default())
}

/// 這個終端機顯示得了什麼，要看的東西。/ What tells what this terminal can show.
#[derive(Debug, Clone, Default)]
pub struct Terminal {
    pub windows: bool,
    pub macos: bool,
    /// Windows 的系統編碼頁（950 = 繁中、932 = 日文）。/ Windows' system code page (950 = Traditional Chinese, 932 = Japanese).
    pub code_page: u32,
    pub term: Option<String>,
    /// `LC_ALL`、`LC_CTYPE`、`LANG` 裡第一個有值的。/ The first of `LC_ALL`, `LC_CTYPE`, `LANG` that is set.
    pub charset: Option<String>,
    /// 認得的終端機程式（Windows Terminal、VS Code…）：字型會自己找有那個字的。/ A terminal program we know (Windows Terminal, VS Code…): it falls back to a font that has the character.
    pub known: bool,
}

impl Terminal {
    pub fn here() -> Terminal {
        Terminal::from(|k| std::env::var(k).ok(), super::os::code_page())
    }

    pub fn from(env: impl Fn(&str) -> Option<String>, code_page: u32) -> Terminal {
        let set = |k: &str| env(k).filter(|v| !v.is_empty());
        let program = set("TERM_PROGRAM").unwrap_or_default();
        Terminal {
            windows: cfg!(windows),
            macos: cfg!(target_os = "macos"),
            code_page,
            term: set("TERM"),
            charset: ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().find_map(set),
            known: ["WT_SESSION", "ALACRITTY_WINDOW_ID", "ConEmuANSI"].into_iter().any(|k| set(k).is_some()) || matches!(program.as_str(), "vscode" | "WezTerm" | "Hyper" | "zed" | "Tabby" | "rio" | "ghostty"),
        }
    }

    /// 有沒有把握顯示這個語言。沒把握就是不行：印出方框或亂碼，比印英文糟。字型缺字這裡看不出來，選單靠人用眼睛看。
    /// Whether it surely shows this language. Not sure means no: boxes or garbage are worse than English. A font without
    /// the characters cannot be told from here; the menu leaves that to the person's eyes.
    pub fn shows(&self, lang: Lang) -> bool {
        if lang == Lang::En {
            return true;
        }
        if self.windows {
            // 傳統的主控台只有一種字型：系統自己的編碼頁是那個語言時才有它的字。
            // The classic console has one font: it has the characters only when the system's own code page is that language's.
            return self.known || matches!((lang, self.code_page), (Lang::ZhTw, 950) | (Lang::Ja, 932));
        }
        // `linux` = 純文字主控台，字型最多 512 個字。/ `linux` = the text console, whose font holds 512 characters at most.
        if matches!(self.term.as_deref(), None | Some("linux" | "dumb")) {
            return false;
        }
        match &self.charset {
            Some(v) => {
                let v = v.to_ascii_lowercase();
                v.contains("utf-8") || v.contains("utf8")
            }
            // macOS 的終端機一直是 UTF-8，有的不設變數。/ macOS terminals are always UTF-8; some set no variable.
            None => self.macos,
        }
    }
}
