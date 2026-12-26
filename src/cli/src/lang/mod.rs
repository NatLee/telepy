//! 這次執行用哪個語言，以及句子的翻譯。英文留在程式裡、自己就是查翻譯的鍵（`tr!` / `ts!`，`src/cli/tr`）；翻譯在
//! `src/cli/locales/<主題>.json`。整次執行只有一種語言，由 `main` 在解析指令列之前決定（[`init`]）；沒有決定過（測試、
//! Tab 補完）就是英文。給腳本的格式（管線、`--plain`、`--json`）一律英文，所以那些輸出一個字都不會變。
//!
//! - `choose.rs`：怎麼決定（純函式）/ how it is decided (pure)
//! - `os.rs`：這台電腦的語言 / this computer's language
//! - `ask.rs`：第一次登入時問、`telepy language` / asking at the first sign-in, `telepy language`
//! - `noun.rs`：數得出來的東西 / things that are counted
//! - `wire.rs`：VPN 特權那一半說的英文，印之前才翻 / what the VPN's privileged half says in English, translated right before printing
//! - `wrong_args.rs`：不是英文時，參數打錯了怎麼說 / wrong arguments in the other languages
//! - `help.rs`：不是英文時的 `--help` / `--help` in the other languages
//!
//! Which language this run uses, and the sentences' translations. The English stays in the code and is itself the key
//! (`tr!` / `ts!`, `src/cli/tr`); the translations are in `src/cli/locales/<subject>.json`. A run has one language,
//! decided by `main` before the command line is parsed ([`init`]); undecided (tests, Tab completion) it is English. The
//! format for scripts (a pipe, `--plain`, `--json`) is always English, so not a letter of it ever changes.

mod ask;
mod choose;
pub mod help;
pub mod noun;
pub mod value;
pub mod wire;
mod wrong_args;
mod os;
#[cfg(test)]
mod tests;

pub use ask::{at_login, command, noted_after_update, Choice, LanguageArgs};
pub use choose::Terminal;

use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// CLI 會說的語言。/ The languages the CLI speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    ZhTw,
    Ja,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::ZhTw, Lang::Ja];

    /// `en` / `zh-TW` / `ja`：存的、`TELEPY_LANG` 的、`telepy language` 後面打的都是它。/ What is saved, what `TELEPY_LANG` takes and what is typed after `telepy language`.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhTw => "zh-TW",
            Lang::Ja => "ja",
        }
    }

    /// 它自己怎麼叫自己。/ What it calls itself.
    pub fn own_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhTw => "繁體中文",
            Lang::Ja => "日本語",
        }
    }

    /// 英文的名字：看不懂或顯示不出來的人也認得。/ Its name in English, for who cannot read it or whose screen cannot show it.
    pub fn english_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhTw => "Traditional Chinese",
            Lang::Ja => "Japanese",
        }
    }

    /// 語言標籤（`zh_TW.UTF-8`、`zh-Hant-TW`、`JA`、`en_US`）→ 語言；中文都是繁體（跟網頁一樣），不會說的是 `None`。
    /// A language tag (`zh_TW.UTF-8`, `zh-Hant-TW`, `JA`, `en_US`) → the language; every Chinese is the Traditional one
    /// (as on the web), one the CLI does not speak is `None`.
    pub fn of_tag(tag: &str) -> Option<Lang> {
        let tag = tag.trim().to_ascii_lowercase();
        match tag.split(['-', '_', '.', '@']).next()? {
            "zh" => Some(Lang::ZhTw),
            "ja" => Some(Lang::Ja),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    fn from_u8(n: u8) -> Lang {
        match n {
            1 => Lang::ZhTw,
            2 => Lang::Ja,
            _ => Lang::En,
        }
    }
}

static NOW: AtomicU8 = AtomicU8::new(0);

// 測試是同時跑的執行緒：各自換語言，互不影響。/ Tests are threads that run together: each switches the language for itself.
#[cfg(test)]
thread_local!(static HERE: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) });

/// 測試：說這個語言，直到它被丟掉。/ Tests: speak this language until this is dropped.
#[cfg(test)]
pub(crate) struct Speaking(Option<Lang>);

#[cfg(test)]
impl Speaking {
    #[must_use]
    pub(crate) fn now(lang: Lang) -> Speaking {
        Speaking(HERE.replace(Some(lang)))
    }
}

#[cfg(test)]
impl Drop for Speaking {
    fn drop(&mut self) {
        HERE.set(self.0);
    }
}

/// 這次執行的語言。/ This run's language.
pub fn current() -> Lang {
    #[cfg(test)]
    if let Some(lang) = HERE.get() {
        return lang;
    }
    Lang::from_u8(NOW.load(Ordering::Relaxed))
}

/// 換成這個語言（選單選完、特權那一半收到的）。/ Switch to this language (after the menu; what the privileged half was told).
pub fn set(lang: Lang) {
    #[cfg(test)]
    return HERE.set(Some(lang));
    #[cfg(not(test))]
    NOW.store(lang as u8, Ordering::Relaxed);
}

/// 決定這次執行的語言（`main` 呼叫一次）。/ Decide this run's language (called once by `main`).
pub fn init(args: &[OsString]) {
    let terminal = Terminal::here();
    let env = |k: &str| std::env::var(k).ok();
    let asked = env("TELEPY_LANG").filter(|v| !v.is_empty());
    let decided = choose::decide(&choose::Facts {
        for_people: for_people(args),
        forced: asked.as_deref(),
        saved: crate::prefs::language().as_deref(),
        terminal: &terminal,
        os: &|| os::language(env),
    });
    set(decided);
    if let Some(value) = asked.filter(|v| choose::forced(v).is_none() && for_people(args)) {
        // 打錯的值不能靜靜地沒作用；英文，因為不知道他要哪一種。/ A mistyped value must not quietly do nothing; in English, since which one was meant is unknown.
        crate::ui::say(crate::ui::Mark::Warn, &format!("TELEPY_LANG is '{}', which is none of en, zh-TW, ja, auto; it is ignored.", crate::clean::line(&value)));
    }
}

/// 這次的輸出是不是給人看的：stdout 與 stderr 都是（同一次執行不會一條中文、一條英文），而且這一行沒有要給程式讀的格式。
/// `_carrier` 的 stdout 是 ssh 的資料，只看 stderr。
/// Whether this run's output is for people: both stdout and stderr are (a run never has one in Chinese and the other in
/// English), and the line does not ask for the format a program reads. `_carrier`'s stdout is ssh's data: only its stderr counts.
fn for_people(args: &[OsString]) -> bool {
    let carrier = args.get(1).is_some_and(|a| a == "_carrier");
    crate::ui::human_err() && (carrier || crate::ui::human()) && !crate::cli_def::for_a_program(args)
}

/// 同一個英文字、兩個意思（`never`：永不過期、從未登入過）：英文照印那個字，翻譯用說得更清楚的那一句當鍵。
/// One English word with two meanings (`never`: never expires, never signed in): English prints the word, the
/// translations go by the clearer sentence.
pub fn means(english: &'static str, clearer: &'static str) -> &'static str {
    if current() == Lang::En { english } else { clearer }
}

// ---------------------------------------------------------------- the sentences

/// 翻譯檔：主題與內容。/ The translation files: subject and content.
pub(crate) const FILES: &[(&str, &str)] = &[
    ("common", include_str!("../../locales/common.json")),
    ("examples", include_str!("../../locales/examples.json")), // 從網頁的字典產生，不要手改 / generated from the web's dictionaries, not by hand
    ("help", include_str!("../../locales/help.json")),
    ("engine", include_str!("../../locales/engine.json")),
    ("errors", include_str!("../../locales/errors.json")),
    ("signin", include_str!("../../locales/signin.json")),
    ("devices", include_str!("../../locales/devices.json")),
    ("lan", include_str!("../../locales/lan.json")),
    ("account", include_str!("../../locales/account.json")),
    ("config", include_str!("../../locales/config.json")),
    ("keys", include_str!("../../locales/keys.json")),
    ("upkeep", include_str!("../../locales/upkeep.json")),
    ("join", include_str!("../../locales/join.json")),
    ("vpn", include_str!("../../locales/vpn.json")),
    ("proxy", include_str!("../../locales/proxy.json")),
    ("language", include_str!("../../locales/language.json")),
    ("menus", include_str!("../../locales/menus.json")),
    ("nouns", include_str!("../../locales/nouns.json")),
    ("scp", include_str!("../../locales/scp.json")),
    ("rsync", include_str!("../../locales/rsync.json")),
    ("sftp", include_str!("../../locales/sftp.json")),
    ("share", include_str!("../../locales/share.json")),
];

#[derive(serde::Deserialize)]
struct Said {
    #[serde(rename = "zh-TW")]
    zh_tw: String,
    ja: String,
}

type Table = HashMap<&'static str, &'static str>;

/// 一種語言的整張表；第一次用到才讀，之後一直留著（英文不讀）。/ A language's whole table, read when first needed and kept (English reads none).
fn table(lang: Lang) -> Option<&'static Table> {
    static ZH_TW: OnceLock<Table> = OnceLock::new();
    static JA: OnceLock<Table> = OnceLock::new();
    let slot = match lang {
        Lang::En => return None,
        Lang::ZhTw => &ZH_TW,
        Lang::Ja => &JA,
    };
    Some(slot.get_or_init(|| {
        let mut all = Table::new();
        for (_, text) in FILES {
            // 讀不懂的檔 = 那些句子用英文；測試保證每個檔都讀得懂。/ A file that can't be read leaves its sentences in English; a test makes sure each one can.
            let said: HashMap<String, Said> = serde_json::from_str(text).unwrap_or_default();
            all.extend(said.into_iter().map(|(en, s)| (&*en.leak(), &*(if lang == Lang::ZhTw { s.zh_tw } else { s.ja }).leak())));
        }
        all
    }))
}

/// 一句在某個語言裡怎麼說；沒有翻譯就是原句。/ How a sentence is said in a language; without a translation, the sentence itself.
pub fn get_in(lang: Lang, english: &'static str) -> &'static str {
    table(lang).and_then(|t| t.get(english)).copied().unwrap_or(english)
}

/// 沒有值的一句（`ts!`、範例與說明的字）。/ A sentence without values (`ts!`, the examples' and the help's texts).
pub fn get(english: &'static str) -> &'static str {
    get_in(current(), english)
}

/// 同 [`get`]，給執行時才拿到的字（clap 的說明）。/ Like [`get`], for text known only at run time (clap's help).
pub fn look_up(english: &str) -> Option<&'static str> {
    table(current()).and_then(|t| t.get(english)).copied()
}

/// 有值的一句（`tr!` 展開成這個）：`values` 是所有的值，照 `names` 的順序、用 [`BETWEEN`] 隔開。
/// A sentence with values (what `tr!` turns into): `values` holds them all in the order of `names`, with [`BETWEEN`] in between.
pub fn fill(english: &'static str, names: &[&str], values: String) -> String {
    put(get(english), names, &values)
}

/// 值之間的分隔，跟巨集用的是同一個。/ What separates the values: the macro's own.
pub const BETWEEN: char = '\u{10FFFE}';

/// 把值放進句子裡（純函式）。值照原樣放，裡面就算有 `{x}` 也不會再被換；結尾是全形括號的，句子裡跟在它後面的空格就不要了。
/// The values put into a sentence (pure). They go in as they are: a `{x}` inside a value is never filled again. After one that ends in a full-width bracket the sentence's own space goes.
pub fn put(sentence: &str, names: &[&str], values: &str) -> String {
    let values: Vec<&str> = values.split(BETWEEN).collect();
    let value = |name: &str| names.iter().position(|n| *n == name).and_then(|i| values.get(i)).copied();
    let mut out = String::with_capacity(sentence.len().saturating_add(values.iter().map(|v| v.len()).sum()));
    let mut rest = sentence;
    while let Some((before, after)) = rest.find(['{', '}']).and_then(|at| rest.split_at_checked(at)) {
        out.push_str(before);
        rest = if let Some(r) = after.strip_prefix("{{") {
            out.push('{');
            r
        } else if let Some(r) = after.strip_prefix("}}") {
            out.push('}');
            r
        } else if let Some((v, r)) = after.strip_prefix('{').and_then(|a| a.split_once('}')).and_then(|(name, r)| Some((value(name)?, r))) {
            out.push_str(v);
            if v.ends_with('）') { r.strip_prefix(' ').unwrap_or(r) } else { r }
        } else {
            // 不認得的佔位字原樣留著（測試不讓它發生）。/ An unknown placeholder stays as written (a test keeps it from happening).
            let mut chars = after.chars();
            out.extend(chars.next());
            chars.as_str()
        };
    }
    out.push_str(rest);
    out
}
