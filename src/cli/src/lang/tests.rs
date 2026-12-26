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
    // (給人看, TELEPY_LANG, 存過的, 終端機, 這台電腦) → 語言 / (for people, TELEPY_LANG, saved, terminal, this computer) → language
    for (why, for_people, forced, saved, terminal, os, want) in [
        ("a script reads English whatever is set", false, Some("ja"), Some("zh-TW"), &good, ZhTw, En),
        ("TELEPY_LANG wins over the saved one", true, Some("ja"), Some("zh-TW"), &good, ZhTw, Ja),
        ("and over a terminal that may not show it", true, Some("zh-TW"), None, &bare, En, ZhTw),
        ("auto is as if it were not set", true, Some("auto"), Some("ja"), &good, ZhTw, Ja),
        ("so is a value nobody knows", true, Some("klingon"), Some("ja"), &good, ZhTw, Ja),
        ("a terminal that may not show it stays in English", true, None, Some("zh-TW"), &bare, ZhTw, En),
        ("the saved one wins over the computer's", true, None, Some("en"), &good, ZhTw, En),
        ("a saved auto follows the computer", true, None, Some("auto"), &good, Ja, Ja),
        ("nothing saved follows the computer", true, None, None, &good, ZhTw, ZhTw),
        ("a damaged saved value follows the computer", true, None, Some("??"), &good, ZhTw, ZhTw),
    ] {
        assert_eq!(decide(&Facts { for_people, forced, saved, terminal, os: &|| os }), want, "{why}");
    }
}

#[test]
fn what_a_terminal_cannot_draw() {
    // (TERM, 編碼, Windows, 認得的程式) → (字型缺字, 不是 UTF-8) / (TERM, charset, Windows, a program we know) → (few glyphs, not UTF-8)
    for (term, charset, windows, known, want) in [
        (Some("xterm-256color"), Some("zh_TW.UTF-8"), false, false, (false, false)),
        (Some("xterm"), Some("en_US.utf8"), false, false, (false, false)),
        (Some("xterm"), Some("ja_JP.eucJP"), false, false, (false, true)),
        (Some("xterm"), Some("zh_TW.Big5"), false, false, (false, true)),
        (Some("xterm"), Some("en_US.ISO8859-1"), false, false, (false, true)),
        (Some("xterm"), Some("C"), false, false, (false, false)),
        (Some("xterm"), None, false, false, (false, false)),
        (Some("linux"), Some("en_US.UTF-8"), false, false, (true, false)),
        (None, None, true, false, (true, false)),
        (None, None, true, true, (false, false)),
    ] {
        let t = Terminal { term: term.map(str::to_string), charset: charset.map(str::to_string), windows, known, ..Terminal::default() };
        assert_eq!((t.few_glyphs(), t.other_charset()), want, "{t:?}");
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
    // 值的結尾是全形括號，後面不再空一格；半形的照舊。/ A value ending in a full-width bracket takes the place of the space after it; an ordinary one doesn't.
    for (who, want) in [("bob（b@x）", "bob（b@x）可以用 pi"), ("bob (b@x)", "bob (b@x) 可以用 pi")] {
        assert_eq!(put("{who} 可以用 {0}", &["0", "who"], &format!("pi{BETWEEN}{who}")), want);
    }
    assert_eq!(put("unknown {x}, lone { and }", &["0"], "3"), "unknown {x}, lone { and }");
}

#[test]
fn things_are_counted_in_english_with_a_plural() {
    assert_eq!((noun::HOST.count(1), noun::HOST.count(3), noun::HOST.count(0)), ("1 host".into(), "3 hosts".into(), "0 hosts".into()));
    assert_eq!(noun::DEVICE.after("3 of 8", false), "3 of 8 devices");
}

/// VPN 特權那一半說英文，這一側認得出來才換；值照原樣，值本身是一句時也換。
/// The VPN's privileged half speaks English; this side replaces what it recognises. Values stay, unless they are a sentence themselves.
#[test]
fn the_engines_english_is_translated_on_this_side() {
    assert_eq!(wire::wire("  The SSH connection is back."), None, "English stays as it came");
    let _said = Speaking::now(Lang::ZhTw);
    for (english, want) in [
        ("  The SSH connection is back.", Some("  SSH 連線恢復了。")),
        ("could not keep 10.0.0.1 (t.example) outside the VPN: cannot run route", Some("沒辦法讓 10.0.0.1（t.example）不經過 VPN：無法執行 route")),
        // 原因不是要跑的程式的一部分。/ The cause is not a part of the program that could not run.
        ("could not keep 10.0.0.1 outside the VPN: cannot run route: No such file or directory (os error 2)", Some("沒辦法讓 10.0.0.1 不經過 VPN：無法執行 route：No such file or directory (os error 2)")),
        ("VPN up on utun4: everything", Some("VPN 已接通（utun4）：全部流量")),
        ("could not keep 10.0.0.1 outside the VPN: File exists", Some("沒辦法讓 10.0.0.1 不經過 VPN：File exists")),
        ("DNS server 10.0.0.53 can't be asked through the device: timed out. Names asked of it won't resolve. Set a DNS server the device can reach.", Some("經過裝置問不到 DNS 伺服器 10.0.0.53：等太久沒有回應。問它的名稱查不到。請設一台裝置連得到的 DNS 伺服器。")),
        ("  An earlier telepy vpn was stopped without cleaning up; removed what it left: 2 routes and 1 name setting.", Some("  之前的 telepy vpn 沒有收拾就結束了；已移除它留下的：2 條路由、1 筆名稱設定。")),
        ("cannot create the network device (run as root / with sudo): Operation not permitted (os error 1)", Some("無法建立虛擬網路卡（請用 root 或 sudo 執行）：Operation not permitted (os error 1)")),
        ("a sentence only a newer service knows", None),
        ("", None),
    ] {
        assert_eq!(wire::wire(english).as_deref(), want, "{english}");
    }
    // 上色照英文分段，分完才翻：標籤對齊成一欄。/ The tones are read from the English and only then translated; the labels stay one column.
    let line = |text: &str| crate::cmd::vpn_line_at(text, Some(80), false);
    assert_eq!(line("VPN up on utun4: 192.168.1.0/24"), "VPN 已接通（utun4）：192.168.1.0/24");
    assert_eq!(line(&crate::vpn::up_line("kept", "the Telepy server (203.0.113.9) stays on your own network")), "  不經過   Telepy 伺服器（203.0.113.9）留在你自己的網路上");
}

// ---------------------------------------------------------------- --help

/// 每個指令的 `-h` 與 `--help`，三種寬度：沒有一行超過寬度，沒有一行從句讀開始，clap 自己的標題也翻了。短說明一行放得下。
/// Every command's `-h` and `--help` at three widths: no line past the width or starting with a full stop, clap's own
/// headings translated too. The summaries fit one line.
#[test]
fn help_fits_and_is_translated() {
    fn walk(cmd: &mut clap::Command, size: usize, path: &str) {
        for text in [cmd.render_help().ansi().to_string(), cmd.render_long_help().ansi().to_string()] {
            for line in crate::tapi::strip_ansi(&help::laid_out(&text, size)).lines() {
                let said = line.trim_start();
                assert!(width(line) <= size || said.starts_with("$ "), "{path} at {size}: {line}");
                assert!(!said.starts_with(['。', '，', '、', '）', '」', '：', '；', 'ー']), "{path} at {size}: {line}");
                assert!(!help::OWN.iter().any(|own| said.starts_with(own)), "{path}: {line}");
            }
        }
        let names: Vec<String> = cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help").map(|s| s.get_name().to_string()).collect();
        for name in names {
            let sub = cmd.find_subcommand_mut(&name).unwrap();
            let about = sub.get_about().unwrap().to_string();
            assert!(width(&about) <= crate::help::SUMMARY_MAX && !about.ends_with('。') && !about.is_ascii(), "{path} {name}: {about}");
            walk(sub, size, &format!("{path} {name}"));
        }
    }
    for lang in [Lang::ZhTw, Lang::Ja] {
        let _said = Speaking::now(lang);
        for size in [60, 80, 100] {
            let mut cmd = crate::command();
            cmd.build();
            walk(&mut cmd, size, "telepy");
        }
    }
}

/// 選項的說明折在自己那一欄；那一欄佔太多時，整欄都改排在底下。/ An option's text wraps in its own column; when that column takes too much, all of its rows go underneath.
#[test]
fn an_option_wraps_in_its_column_or_goes_under_it() {
    let _said = Speaking::now(Lang::ZhTw);
    let rows = "  -p, --port <PORT>  一二三四五六七八九十\n      --all          短";
    assert_eq!(help::laid_out(rows, 60), format!("{rows}\n"));
    assert_eq!(help::laid_out(rows, 50), format!("{rows}\n"));
    assert_eq!(help::laid_out(rows, 32), "  -p, --port <PORT>\n          一二三四五六七八九十\n      --all\n          短\n");
    assert_eq!(help::laid_out("  -p, --port <PORT>  一二三四五六七八九十一二三四五六七八九十", 56), "  -p, --port <PORT>  一二三四五六七八九十一二三四五六七\n                     八九十\n");
    // 子指令的也是。/ So does a subcommand's.
    assert_eq!(help::laid_out("  scan      一二三四五六七八九十", 30), "  scan      一二三四五六七八九\n            十\n");
    // 要照抄的指令不折；列表的一項對齊它的字。/ A command to copy is not wrapped; an item of a list lines up with its own text.
    assert_eq!(help::laid_out("  $ telepy forward box 192.168.1.10:8080", 20), "  $ telepy forward box 192.168.1.10:8080\n");
    assert_eq!(help::laid_out("  - auto: 一二三四五六", 16), "  - auto: 一二三\n    四五六\n");
}

/// 參數打錯：說是哪個指令、怎麼寫、去哪裡看。/ Wrong arguments: which command, how to write it, where to look.
#[test]
fn a_wrong_argument_says_what_to_type() {
    let _said = Speaking::now(Lang::ZhTw);
    let said = |line: &str| {
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        let e = crate::command().try_get_matches_from(args.clone()).unwrap_err();
        super::wrong_args::said(&e, &crate::command(), &args).unwrap_or_else(|| panic!("{line}: {e}"))
    };
    assert_eq!(said("telepy lss"), "沒有「lss」這個指令。\n  要打的可能是：ls\n  所有指令：telepy --help");
    assert_eq!(said("telepy --server x lan foo"), "沒有「foo」這個指令。\n  做什麼、可以加什麼：telepy lan --help\n  範例：telepy examples lan");
    assert_eq!(said("telepy ssh --via foo box"), "--via <VIA> 不能是「foo」。\n  可以是：auto、ssh、web\n  做什麼、可以加什麼：telepy ssh --help\n  範例：telepy examples ssh");
    for (line, part) in [
        ("telepy forward --opne", "要打的可能是：--open"),
        ("telepy lan wake box", "還少了：<HOST>"),
        ("telepy login --scope", "--scope <SCOPE> 後面要給一個值"),
        ("telepy ls --online --online", "--online 只能給一次"),
        ("telepy api activity --limit 0", "要是 1 到 1000 之間的數字"),
        ("telepy exec --timeout x box -- true", "要是整數"),
    ] {
        assert!(said(line).contains(part), "{line}: {}", said(line));
    }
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
    // 給隔壁檔案的測試共用的也是測試。/ Tests that the file next to it shares are tests too.
    let source = ["mod ", "pub(super) mod "].iter().fold(source, |source, tests| source.split(&format!("\n#[cfg(test)]\n{tests}")).next().unwrap());
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let (mut out, mut i, mut line) = (Vec::new(), 0, 1);
    let mut code = String::new(); // 到這裡為止的程式（沒有字串與註解）/ the code so far, without strings and comments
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
        // 空白只在兩個字之間留一個：`return tr!(` 的 tr 才認得出來。/ A blank stays only between two words, or the tr of `return tr!(` would not be seen.
        if !c.is_whitespace() {
            code.push(c);
        } else if code.ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            code.push(' ');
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

fn wire_key(l: &Literal, file: &str) -> Option<String> {
    let key = text::take_apart(&l.says).unwrap_or_else(|e| panic!("{file}:{}: {e}", l.line)).key.trim().to_string();
    key.split('}').any(|part| part.split('{').next().is_some_and(|text| text.contains(char::is_alphabetic))).then_some(key)
}

/// 特權那一半說的每一句都在 `engine.json`：別的檔裡的，`lang/wire.rs` 認不出來。
/// Every sentence of the privileged half is in `engine.json`: `lang/wire.rs` does not recognise one from another file.
#[test]
fn the_privileged_halfs_sentences_are_where_they_are_looked_for() {
    let engine: BTreeMap<String, serde::de::IgnoredAny> = serde_json::from_str(include_str!("../../locales/engine.json")).unwrap();
    let mut lost = Vec::new();
    for (file, source) in sources() {
        let said = literals(&source).into_iter().filter(|l| matches!(l.of.as_deref(), Some("wire" | "wire_str" | "say")));
        lost.extend(said.filter_map(|l| wire_key(&l, &file).filter(|key| !engine.contains_key(key)).map(|key| format!("{file}:{}: {key}", l.line))));
    }
    assert_eq!(lost, Vec::<String>::new(), "move them to locales/engine.json");
}

/// 每一句要翻的英文，與它在哪裡。/ Every English sentence that needs translating, and where it is.
fn wanted() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (file, source) in sources() {
        for l in literals(&source) {
            let key = match l.of.as_deref() {
                Some("tr") => text::take_apart(&l.says).unwrap_or_else(|e| panic!("{file}:{}: {e}", l.line)).key,
                Some("ts") => l.says,
                // VPN 特權那一半說的（`lang/wire.rs`）：前面的空白不算；只有佔位字的不用翻。
                // What the VPN's privileged half says (`lang/wire.rs`): blanks in front don't count; placeholders alone need no translation.
                Some("wire" | "wire_str" | "say") => match wire_key(&l, &file) {
                    Some(key) => key,
                    None => continue,
                },
                _ => continue,
            };
            out.entry(key).or_insert(format!("{file}:{}", l.line));
        }
    }
    for n in noun::ALL {
        out.entry(n.key()).or_insert("lang/noun.rs".into());
    }
    for t in help::OWN.iter().copied().chain(crate::help::GROUPS.iter().map(|(title, _)| *title)).chain(["Other"]) {
        out.entry(t.to_string()).or_insert("lang/help.rs, help.rs".into());
    }
    help_texts(&<crate::Cli as clap::CommandFactory>::command(), "telepy", &mut out);
    use crate::examples::{EXAMPLES, QUIET, TOPICS};
    let examples = QUIET.iter().map(|(_, t)| *t).chain(TOPICS.iter().flat_map(|t| [t.title, t.intro])).chain(EXAMPLES.iter().flat_map(|e| [e.title, e.note]));
    for t in examples.filter(|t| !t.is_empty()) {
        out.entry(t.to_string()).or_insert("examples/catalogue.rs".into());
    }
    out
}

/// 指令樹裡每一段說明（內部用的 `_…` 指令不算；像 `<tunnel>[@account]` 這種沒有字要翻的也不算）。
/// Every paragraph of help in the command tree (not the internal `_…` commands, nor one with no words, like `<tunnel>[@account]`).
fn help_texts(cmd: &clap::Command, path: &str, out: &mut BTreeMap<String, String>) {
    let mut add = |at: &str, text: Option<&clap::builder::StyledStr>| {
        for p in text.map(|t| t.to_string()).unwrap_or_default().split("\n\n").filter(|p| p.contains(' ')) {
            out.entry(p.to_string()).or_insert(format!("{path} --help{at}"));
        }
    };
    [cmd.get_about(), cmd.get_long_about()].into_iter().for_each(|t| add("", t));
    for arg in cmd.get_arguments() {
        let at = format!(", {}", arg.get_id());
        [arg.get_help(), arg.get_long_help()].into_iter().for_each(|t| add(&at, t));
        arg.get_possible_values().iter().for_each(|v| add(&at, v.get_help()));
    }
    for sub in cmd.get_subcommands().filter(|s| !s.get_name().starts_with('_')) {
        help_texts(sub, &format!("{path} {}", sub.get_name()), out);
    }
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
        let left: Vec<_> = literals(&source).into_iter().filter(|l| !matches!(l.of.as_deref(), Some("tr" | "ts" | "wire" | "wire_str" | "say")) && sentence(&l.says)).collect();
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
