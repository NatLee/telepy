//! 語言怎麼決定、句子怎麼填，以及翻譯有沒有漏：掃過這個 crate 的原始碼，每句 `tr!` / `ts!` 都要有繁中與日文、不能有
//! 沒人用的翻譯、佔位字與要照抄的指令要一樣、用詞要對；還沒包進巨集的句子一個檔一個數字，只能變少。
//! How the language is decided, how a sentence is filled, and whether a translation is missing: the crate's source is
//! read, and every `tr!` / `ts!` needs its zh-TW and ja, no translation may be unused, placeholders and commands to copy
//! must be the same, and the words the right ones; the sentences not in a macro yet are a number per file that only goes down.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::choose::{decide, from_env, Facts};
use super::*;
use crate::table::width;

#[path = "../../tr/src/text.rs"]
#[allow(dead_code)]
mod text;

// ---------------------------------------------------------------- which language

fn vars<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |k| set.iter().find(|(name, _)| *name == k).map(|(_, v)| v.to_string())
}

#[test]
fn the_first_rule_that_holds_decides() {
    let good = Terminal { term: Some("xterm-256color".into()), charset: Some("zh_TW.UTF-8".into()), ..Terminal::default() };
    let bare = Terminal { term: Some("linux".into()), charset: Some("zh_TW.UTF-8".into()), ..Terminal::default() };
    use Lang::*;
    // (給人看, TELEPY_LANG, 齊了, 存過的, 終端機, 這台電腦) → 語言 / (for people, TELEPY_LANG, ready, saved, terminal, this computer) → language
    for (why, for_people, forced, ready, saved, terminal, os, want) in [
        ("a script reads English whatever is set", false, Some("ja"), true, Some("zh-TW"), &good, ZhTw, En),
        ("TELEPY_LANG wins over the saved one", true, Some("ja"), true, Some("zh-TW"), &good, ZhTw, Ja),
        ("and over a terminal that may not show it", true, Some("zh-TW"), true, None, &bare, En, ZhTw),
        ("and before the translations are complete", true, Some("zh-TW"), false, None, &good, En, ZhTw),
        ("until then nothing else counts", true, None, false, Some("ja"), &good, ZhTw, En),
        ("auto is as if it were not set", true, Some("auto"), true, Some("ja"), &good, ZhTw, Ja),
        ("so is a value nobody knows", true, Some("klingon"), true, Some("ja"), &good, ZhTw, Ja),
        ("a terminal that may not show it stays in English", true, None, true, Some("zh-TW"), &bare, ZhTw, En),
        ("the saved one wins over the computer's", true, None, true, Some("en"), &good, ZhTw, En),
        ("a saved auto follows the computer", true, None, true, Some("auto"), &good, Ja, Ja),
        ("nothing saved follows the computer", true, None, true, None, &good, ZhTw, ZhTw),
        ("a damaged saved value follows the computer", true, None, true, Some("??"), &good, ZhTw, ZhTw),
    ] {
        assert_eq!(decide(&Facts { for_people, forced, ready, saved, terminal, os: &|| os }), want, "{why}");
    }
}

#[test]
fn the_environment_names_a_language_or_says_nothing() {
    use Lang::*;
    for (set, want) in [
        (&[("LANG", "zh_TW.UTF-8")][..], Some(ZhTw)),
        (&[("LANG", "zh_CN.UTF-8")], Some(ZhTw)),
        (&[("LANG", "ja_JP.eucJP")], Some(Ja)),
        (&[("LANG", "en_US.UTF-8")], Some(En)),
        (&[("LANG", "fr_FR.UTF-8")], Some(En)),
        (&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "ja_JP.UTF-8")], Some(Ja)),
        (&[("LANG", "ja_JP.UTF-8"), ("LC_ALL", "zh_TW.UTF-8")], Some(ZhTw)),
        (&[("LANG", "zh_TW.UTF-8"), ("LC_ALL", "C")], Some(En)),
        (&[("LANG", "zh_TW.UTF-8"), ("LC_ALL", "C.UTF-8")], Some(En)),
        (&[("LANG", "C.UTF-8")], None),
        (&[("LANG", "POSIX")], None),
        (&[("LANG", "C.UTF-8"), ("LC_MESSAGES", "ja_JP.UTF-8")], Some(Ja)),
        (&[("LANG", "")], None),
        (&[], None),
    ] {
        assert_eq!(from_env(vars(set)), want, "{set:?}");
    }
}

#[test]
fn a_terminal_shows_chinese_only_when_it_surely_can() {
    let unix = |term: &str, charset: Option<&str>, macos: bool| Terminal { term: Some(term.into()), charset: charset.map(str::to_string), macos, ..Terminal::default() };
    let windows = |known: bool, code_page: u32| Terminal { windows: true, known, code_page, ..Terminal::default() };
    for (what, terminal, zh, ja) in [
        ("a UTF-8 terminal", unix("xterm-256color", Some("en_US.UTF-8"), false), true, true),
        ("spelled another way", unix("xterm", Some("C.utf8"), false), true, true),
        ("a Mac that sets no charset", unix("xterm-256color", None, true), true, true),
        ("a Linux that sets none", unix("xterm-256color", None, false), false, false),
        ("an old charset", unix("xterm", Some("zh_TW.Big5"), false), false, false),
        ("the text console", unix("linux", Some("zh_TW.UTF-8"), false), false, false),
        ("a dumb terminal", unix("dumb", Some("zh_TW.UTF-8"), true), false, false),
        ("no TERM", Terminal { charset: Some("zh_TW.UTF-8".into()), ..Terminal::default() }, false, false),
        ("Windows Terminal on an English Windows", windows(true, 1252), true, true),
        ("the old console on an English Windows", windows(false, 1252), false, false),
        ("the old console on a Traditional Chinese Windows", windows(false, 950), true, false),
        ("the old console on a Japanese Windows", windows(false, 932), false, true),
    ] {
        assert_eq!((terminal.shows(Lang::ZhTw), terminal.shows(Lang::Ja), terminal.shows(Lang::En)), (zh, ja, true), "{what}");
    }
}

#[test]
fn the_menu_can_be_read_after_a_wrong_pick() {
    let text = ask::menu(Lang::ZhTw, "detected");
    assert!(text.contains("  2  繁體中文 (Traditional Chinese)   <- detected\n") && text.matches("<-").count() == 1, "{text}");
    let back = text.lines().rev().take(2).collect::<String>();
    assert!(back.is_ascii() && back.contains("telepy language") && back.contains("pick 1"), "{text}");
    for (typed, want) in [("\n", Some(Lang::ZhTw)), ("1", Some(Lang::En)), (" 3 \n", Some(Lang::Ja)), ("ja", Some(Lang::Ja)), ("zh_TW", Some(Lang::ZhTw)), ("4", None), ("y", None)] {
        assert_eq!(ask::answer(typed, Lang::ZhTw), want, "{typed:?}");
    }
}

// ---------------------------------------------------------------- filling a sentence

#[test]
fn a_sentence_is_what_format_would_print() {
    let (server, n, name) = ("https://t.example", 3, "box");
    assert_eq!(tr!("Signed in to {server} as {}.", name), format!("Signed in to {server} as {}.", name));
    assert_eq!(tr!("{n:>4}|{server:.5}|{{{name}}}|{0}-{1}-{0}", "a", "b"), format!("{n:>4}|{server:.5}|{{{name}}}|{0}-{1}-{0}", "a", "b"));
    assert!(text::take_apart("{n:>4} and {n}").is_err(), "one name has one value, so one format");
    assert_eq!(tr!("{} {x:?} {}", 1, 2, x = "q"), format!("{} {x:?} {}", 1, 2, x = "q"));
    assert_eq!(tr!("no values, {{braces}}"), "no values, {braces}");
    assert_eq!(tr!("two \
                    lines\n\u{1b}[1m"), "two lines\n\u{1b}[1m");
    assert_eq!(ts!("Not signed in."), "Not signed in.");
}

/// 值裡的 `{…}` 只是字：通道可以叫 `{server}`。/ A `{…}` inside a value is just text: a tunnel may be called `{server}`.
#[test]
fn values_are_never_filled_again() {
    let (name, server) = ("{server}", "{0}}}");
    assert_eq!(tr!("{name} on {server}"), "{server} on {0}}}");
    assert_eq!(put("在 {server} 上的 {name}", &["name", "server"], &format!("{name}{BETWEEN}{server}")), "在 {0}}} 上的 {server}");
    assert_eq!(put("{0} 條，共 {0}", &["0"], "3"), "3 條，共 3");
    assert_eq!(put("unknown {x}, lone { and }", &["0"], "3"), "unknown {x}, lone { and }");
}

#[test]
fn things_are_counted_in_english_with_a_plural() {
    assert_eq!((noun::HOST.count(1), noun::HOST.count(3), noun::HOST.count(0)), ("1 host".into(), "3 hosts".into(), "0 hosts".into()));
    assert_eq!(noun::DEVICE.after("3 of 8", false), "3 of 8 devices");
}

// ---------------------------------------------------------------- reading the source

/// 原始碼裡的一個字串常值。/ A string literal in the source.
struct Literal {
    /// 它是哪個巨集的第一個參數（`tr`、`ts`）。/ The macro whose first argument it is (`tr`, `ts`).
    of: Option<String>,
    says: String,
    line: usize,
}

/// 一個 `.rs` 檔裡的字串常值（註解、屬性、`#[cfg(test)]` 之後的不算）。/ The string literals of a `.rs` file (none from comments, attributes or after `#[cfg(test)]`).
fn literals(source: &str) -> Vec<Literal> {
    let source = source.split("\n#[cfg(test)]\nmod ").next().unwrap();
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let (mut out, mut i, mut line) = (Vec::new(), 0, 1);
    let mut code = String::new(); // 到這裡為止的程式（沒有字串、註解、空白）/ the code so far, without strings, comments and blanks
    let mut attribute = 0i32;
    while i < chars.len() {
        let c = at(i);
        if c == '\n' {
            line += 1;
        }
        if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && at(i) != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && at(i + 1) == '*' {
            while i < chars.len() && !(at(i) == '*' && at(i + 1) == '/') {
                line += usize::from(at(i) == '\n');
                i += 1;
            }
            i += 2;
            continue;
        }
        let raw = c == 'r' && !code.ends_with(|c: char| c.is_alphanumeric() || c == '_') && {
            let mut j = i + 1;
            while at(j) == '#' {
                j += 1;
            }
            at(j) == '"'
        };
        if c == '"' || raw {
            let (start, began) = (i, line);
            if raw {
                let hashes = (i + 1..).take_while(|j| at(*j) == '#').count();
                i += hashes + 2;
                while !(at(i) == '"' && (1..=hashes).all(|k| at(i + k) == '#')) {
                    line += usize::from(at(i) == '\n');
                    i += 1;
                }
                i += hashes + 1;
            } else {
                i += 1;
                while at(i) != '"' {
                    if at(i) == '\\' {
                        line += usize::from(at(i + 1) == '\n');
                        i += 1;
                    } else {
                        line += usize::from(at(i) == '\n');
                    }
                    i += 1;
                }
                i += 1;
            }
            let byte = code.ends_with('b');
            if attribute == 0 && !byte {
                let of = code.strip_suffix("!(").map(|c| c.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap().to_string());
                let written: String = chars[start..i].iter().collect();
                out.push(Literal { of, says: text::unquote(&written).unwrap_or(written), line: began });
            }
            code.push('"');
            continue;
        }
        if c == '\'' {
            // 字元常值；不然就是 lifetime。/ A character literal; otherwise a lifetime.
            if at(i + 1) == '\\' {
                i += 2;
                while at(i + 1) != '\'' {
                    i += 1;
                }
                i += 2;
                code.push('\'');
                continue;
            }
            if at(i + 2) == '\'' {
                line += usize::from(at(i + 1) == '\n');
                i += 3;
                code.push('\'');
                continue;
            }
        }
        if attribute == 0 && c == '[' && code.ends_with('#') {
            attribute = 1;
        } else if attribute > 0 {
            attribute += match c {
                '[' => 1,
                ']' => -1,
                _ => 0,
            };
        }
        if !c.is_whitespace() {
            code.push(c);
        }
        i += 1;
    }
    out
}

/// 這個 crate 的原始碼（沒有測試檔）：相對路徑 → 內容。/ This crate's source (no test files): relative path → content.
fn sources() -> BTreeMap<String, String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") && p.file_name().is_some_and(|n| n != "tests.rs") {
                out.push(p);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.into_iter().map(|p| (p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n"))).collect()
}

/// 每一句要翻的英文，與它在哪裡。/ Every English sentence that needs translating, and where it is.
fn wanted() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (file, source) in sources() {
        for l in literals(&source) {
            let key = match l.of.as_deref() {
                Some("tr") => text::take_apart(&l.says).unwrap_or_else(|e| panic!("{file}:{}: {e}", l.line)).key,
                Some("ts") => l.says,
                _ => continue,
            };
            out.entry(key).or_insert(format!("{file}:{}", l.line));
        }
    }
    for n in noun::ALL {
        out.entry(n.key()).or_insert("lang/noun.rs".into());
    }
    use crate::examples::{EXAMPLES, QUIET, TOPICS};
    let examples = QUIET.iter().map(|(_, t)| *t).chain(TOPICS.iter().flat_map(|t| [t.title, t.intro])).chain(EXAMPLES.iter().flat_map(|e| [e.title, e.note]));
    for t in examples.filter(|t| !t.is_empty()) {
        out.entry(t.to_string()).or_insert("examples/catalogue.rs".into());
    }
    out
}

fn files() -> Vec<(&'static str, BTreeMap<String, BTreeMap<String, String>>)> {
    FILES.iter().map(|(name, text)| (*name, serde_json::from_str(text).unwrap_or_else(|e| panic!("locales/{name}.json: {e}")))).collect()
}

/// 這句裡要照抄的東西：佔位字、反引號裡的、旗標、`<…>`。/ What a translation must keep as it is: placeholders, code spans, flags.
fn kept(sentence: &str) -> Vec<String> {
    let mut out: Vec<String> = sentence.split('`').skip(1).step_by(2).map(|c| format!("`{c}`")).collect();
    out.extend(sentence.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|(name, _)| format!("{{{name}}}")));
    out.extend(sentence.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').filter(|w| w.starts_with("--") && w.len() > 2).map(str::to_string));
    out.sort();
    out
}

#[test]
fn every_sentence_is_translated_and_no_translation_is_left_over() {
    let wanted = wanted();
    let mut seen: HashMap<String, &str> = HashMap::new();
    let mut wrong: Vec<String> = Vec::new();
    for (file, said) in files() {
        for (english, langs) in said {
            if let Some(other) = seen.insert(english.clone(), file) {
                wrong.push(format!("{file}.json and {other}.json both have: {english}"));
            }
            if !wanted.contains_key(&english) {
                wrong.push(format!("{file}.json: no sentence in the code says this any more: {english}"));
            }
            if langs.keys().map(String::as_str).collect::<BTreeSet<_>>() != BTreeSet::from(["ja", "zh-TW"]) {
                wrong.push(format!("{file}.json: needs exactly zh-TW and ja: {english}"));
            }
            for (lang, t) in &langs {
                if t.trim().is_empty() || kept(t) != kept(&english) {
                    wrong.push(format!("{file}.json, {lang}: a placeholder, `command` or --flag differs: {english}\n    {:?}\n    {:?}", kept(&english), kept(t)));
                }
                if lang == "zh-TW" {
                    wrong.extend(["隧道", "軟件", "設置", "默認", "服務器", "信息"].iter().filter(|w| t.contains(**w)).map(|w| format!("{file}.json: {w} in: {t}")));
                }
            }
        }
    }
    let missing: Vec<_> = wanted.iter().filter(|(k, _)| !seen.contains_key(*k)).collect();
    if let Ok(file) = std::env::var("TELEPY_MISSING_OUT") {
        std::fs::write(file, serde_json::to_string_pretty(&missing.iter().map(|(k, at)| serde_json::json!([at, k])).collect::<Vec<_>>()).unwrap()).unwrap();
    }
    wrong.extend(missing.iter().map(|(k, at)| format!("{at}: no translation in src/cli/locales for: {k}")));
    assert!(wrong.is_empty(), "{} to put right:\n{}", wrong.len(), wrong.join("\n"));
}

/// 還沒包進 `tr!` / `ts!` 的句子（三個字以上），一個檔幾句。只能變少；新的句子請用巨集。真的只給腳本或給開發者看的留在
/// 這裡。`TELEPY_UNWRAPPED=1` 會印出是哪幾句。
/// The sentences (three words or more) not in `tr!` / `ts!`, a count per file. Only ever fewer; a new sentence goes into the
/// macro. What only scripts or developers read stays here. `TELEPY_UNWRAPPED=1` prints which they are.
#[test]
fn a_new_sentence_goes_through_the_macro() {
    let sentence = |s: &str| s.split(|c: char| c.is_whitespace()).filter(|w| w.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 2 && w.chars().all(|c| c.is_ascii_alphabetic() || ".,;:!?'()".contains(c))).count() >= 3;
    let mut now: BTreeMap<String, usize> = BTreeMap::new();
    for (file, source) in sources() {
        if file == "examples/catalogue.rs" {
            continue;
        }
        let left: Vec<_> = literals(&source).into_iter().filter(|l| !matches!(l.of.as_deref(), Some("tr" | "ts")) && sentence(&l.says)).collect();
        if std::env::var("TELEPY_UNWRAPPED").is_ok() {
            left.iter().for_each(|l| println!("{file}:{}: {}", l.line, l.says.replace('\n', "⏎")));
        }
        if !left.is_empty() {
            now.insert(file, left.len());
        }
    }
    let noted: BTreeMap<String, usize> = serde_json::from_str(include_str!("../../locales/unwrapped.json")).unwrap();
    if std::env::var("TELEPY_UNWRAPPED_UPDATE").is_ok() {
        std::fs::write(Path::new(env!("CARGO_MANIFEST_DIR")).join("locales/unwrapped.json"), serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
        return;
    }
    let more: Vec<String> = now.iter().filter(|(f, n)| **n > noted.get(*f).copied().unwrap_or(0)).map(|(f, n)| format!("{f}: {n} sentences outside tr! / ts!, {} noted", noted.get(f).copied().unwrap_or(0))).collect();
    assert!(more.is_empty(), "wrap the new sentence in tr! / ts! and translate it (.claude/rules/cli-lang.md):\n{}", more.join("\n"));
    let fewer: Vec<&String> = noted.iter().filter(|(f, n)| now.get(*f).copied().unwrap_or(0) < **n).map(|(f, _)| f).collect();
    assert!(fewer.is_empty(), "fewer than noted, lower them with TELEPY_UNWRAPPED_UPDATE=1: {fewer:?}");
}

/// 數量的說法在表格與選單裡佔位子：不能太長。/ Counts take room in tables and menus: none is long.
#[test]
fn counts_stay_short() {
    for n in noun::ALL {
        for lang in [Lang::ZhTw, Lang::Ja] {
            let said = table(lang).unwrap().get(n.key().as_str()).copied().unwrap_or_default();
            assert!(!said.is_empty() && width(said) <= 32, "{said}");
        }
    }
}
