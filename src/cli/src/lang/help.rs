//! 不是英文時的 `--help`。說明的字（clap 從 doc comment 來的）在指令樹上換成翻譯；clap 自己的字（`Usage:`、
//! `[default: …]`）換在排好的說明上。clap 只在空白處折行，中日文會整段溢出去，所以叫它不折，折行由 `ui::wrap` 來。
//! 英文不經過這裡，一個字都不變。
//! `--help` in a language other than English. The help's texts (clap's, from the doc comments) are replaced by their
//! translations in the command tree; clap's own words (`Usage:`, `[default: …]`) in the rendered help. clap wraps at
//! blanks only, so Chinese and Japanese would run off the line: it is told not to wrap, and `ui::wrap` does it.
//! English never comes through here and stays the same to the letter.

use clap::builder::StyledStr;
use clap::error::ErrorKind;
use clap::Command;

use super::look_up;
use crate::color::{self, Stream};
use crate::{help, table, tapi, ui};

/// clap 自己印的字（長的在前：短的可能是它的一部分）。/ What clap prints of its own (longer ones first: a shorter one may be part of them).
pub const OWN: &[&str] = &[
    "Print this message or the help of the given subcommand(s)",
    "Print help (see more with '--help')",
    "Print help (see a summary with '-h')",
    "Print help",
    "Print version",
    "Possible values:",
    "Global options:",
    "Arguments:",
    "Commands:",
    "Options:",
    "Usage:",
    "[possible values: ",
    "[default: ",
    "[aliases: ",
    "[alias: ",
    "[env: ",
];

/// 一段說明，一段一段查（段與段之間空一行）：短說明也是完整說明的第一段，只翻一次。/ A help text, looked up paragraph by paragraph: the summary is also the first paragraph of the full text, and is translated once.
fn said(text: &StyledStr) -> Option<String> {
    let text = text.to_string();
    let parts: Vec<&str> = text.split("\n\n").collect();
    parts.iter().any(|p| look_up(p).is_some()).then(|| parts.iter().map(|p| look_up(p).unwrap_or(p)).collect::<Vec<_>>().join("\n\n"))
}

/// 整棵指令樹的說明換成這次的語言。/ The whole command tree's texts in this run's language.
pub fn translate(mut cmd: Command) -> Command {
    if let Some(t) = cmd.get_about().and_then(said) {
        cmd = cmd.about(t);
    }
    if let Some(t) = cmd.get_long_about().and_then(said) {
        cmd = cmd.long_about(t);
    }
    // `mut_arg` 會把參數移到最後，`mut_args` 留在原地。/ `mut_arg` moves an argument to the end; `mut_args` leaves them where they are.
    cmd.mut_args(|mut arg| {
        if let Some(t) = arg.get_help().and_then(said) {
            arg = arg.help(t);
        }
        if let Some(t) = arg.get_long_help().and_then(said) {
            arg = arg.long_help(t);
        }
        arg
    })
    .mut_subcommands(translate)
}

/// clap 停下來了：要印的是說明就用我們的折行印，參數不對就用這次的語言說（[`super::wrong_args`]）。都會結束程式，代碼照 clap 的。
/// clap stopped: help is printed with our own wrapping, wrong arguments are said in this run's language
/// ([`super::wrong_args`]). Either ends the program, with clap's exit code.
pub fn leave(e: clap::Error, args: &[std::ffi::OsString]) -> ! {
    if !matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand) {
        let Some(said) = super::wrong_args::said(&e, &crate::command(), args) else { e.exit() };
        crate::print_error(&anyhow::anyhow!(said));
        std::process::exit(e.exit_code());
    }
    let stream = if e.use_stderr() { Stream::Err } else { Stream::Out };
    let rendered = e.render();
    let rendered = if color::enabled(stream) { rendered.ansi().to_string() } else { rendered.to_string() };
    let text = laid_out(&rendered, help::width());
    match stream {
        Stream::Out => out!("{text}"),
        Stream::Err => eout!("{text}"),
    }
    std::process::exit(e.exit_code())
}

/// 說明不夠寬時，選項的說明改排在它底下、縮這麼多（clap 也是）。/ When help is too narrow, an option's text goes under it, indented this much (as clap does).
const UNDER: usize = 10;

/// 沒折過的說明（純函式）→ 每行最多 `width` 格：clap 自己的字換掉，段落折行、縮排照舊，選項的說明折在自己那一欄。
/// Unwrapped help (pure) → at most `width` cells a line: clap's own words replaced, paragraphs wrapped with their indent
/// kept, an option's text wrapped inside its own column.
pub fn laid_out(rendered: &str, width: usize) -> String {
    let lines: Vec<(String, String)> = rendered.lines().map(own_words).map(|l| (tapi::strip_ansi(&l), l)).collect();
    let too_wide = |plain: &str| table::width(plain) > width && !plain.trim_start().starts_with("$ ");
    // 標籤佔掉四成以上、又有放不下的：那一欄的每一列都改排在底下，不要有的在旁邊、有的在底下。
    // Labels taking over two fifths, and a text that does not fit: every row of that column goes under its label, not some beside and some below.
    let under: Vec<usize> = lines.iter().filter(|(plain, _)| too_wide(plain)).filter_map(|(plain, _)| column(plain)).filter(|c| c.saturating_mul(5) > width.saturating_mul(2)).collect();
    let mut out = String::new();
    let mut push = |line: &str| {
        out.push_str(line.trim_end());
        out.push('\n');
    };
    for (plain, line) in &lines {
        let col = column(plain);
        if let Some((label, text)) = col.filter(|c| under.contains(c)).map(|c| cut_at(line, c)) {
            push(&label);
            ui::wrap(&text, width.saturating_sub(UNDER)).iter().for_each(|l| push(&format!("{}{l}", " ".repeat(UNDER))));
        } else if !too_wide(plain) {
            push(line);
        } else {
            // 列表的一項（`- auto: …`）折下去的行對齊 `- ` 後面。/ An item of a list (`- auto: …`): the lines after the first start past its `- `.
            let indent = plain.len().saturating_sub(plain.trim_start().len());
            let hang = col.unwrap_or(if plain.trim_start().starts_with("- ") { indent.saturating_add(2) } else { indent });
            let (head, text) = cut_at(line, hang);
            for (i, l) in ui::wrap(&text, width.saturating_sub(hang)).iter().enumerate() {
                push(&if i == 0 { format!("{head}{l}") } else { format!("{}{l}", " ".repeat(hang)) });
            }
        }
    }
    out
}

/// 一列選項、參數或子指令（`  -v, --via <WAY>  說明`、`  scan  說明`）的說明從第幾格開始。
/// Where the text of a row starts: an option, an argument, a subcommand (`  -v, --via <WAY>  text`, `  scan  text`).
fn column(plain: &str) -> Option<usize> {
    let label = plain.trim_start();
    if label.starts_with("- ") {
        return None;
    }
    let (label, rest) = label.split_once("  ")?;
    let command = plain.starts_with("  ") && label.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    if !command && !label.starts_with(['-', '<', '[']) {
        return None;
    }
    let blanks = rest.len().saturating_sub(rest.trim_start().len());
    let indent = plain.len().saturating_sub(plain.trim_start().len());
    (!rest.trim().is_empty()).then(|| indent.saturating_add(table::width(label)).saturating_add(2).saturating_add(blanks))
}

/// 在第幾格切開（顏色碼不算寬度，切口上的歸前面）。/ Cut at a cell (colour codes have no width; those at the cut go with the front).
fn cut_at(line: &str, cells: usize) -> (String, String) {
    let (mut head, mut seen) = (String::new(), 0usize);
    let mut chars = line.chars();
    loop {
        let rest = chars.as_str();
        match chars.next() {
            Some('\x1b') => {
                head.push('\x1b');
                for c in chars.by_ref() {
                    head.push(c);
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(c) if seen < cells => {
                seen = seen.saturating_add(table::width(c.encode_utf8(&mut [0; 4])));
                head.push(c);
            }
            _ => return (head, rest.to_string()),
        }
    }
}

/// 一行裡 clap 自己的字換成這次的語言；`- auto: 說明` 的說明 clap 不讓人在指令樹上換，也在這裡。
/// clap's own words in a line, in this run's language; so is the text of `- auto: text`, which clap lets nobody replace in the tree.
fn own_words(line: &str) -> String {
    let plain = tapi::strip_ansi(line);
    let plain = plain.trim();
    if plain.starts_with("$ ") {
        return line.to_string();
    }
    if let Some(text) = plain.strip_prefix("- ").and_then(|item| item.split_once(':')).map(|(_, text)| text.trim_start()) {
        if let Some(t) = look_up(text) {
            return line.replacen(text, t, 1);
        }
    }
    let mut line = line.to_string();
    for own in OWN {
        let heading = own.ends_with(':');
        let there = if heading { plain == *own || (*own == "Usage:" && plain.starts_with(own)) } else { line.contains(own) };
        if let Some(t) = look_up(own).filter(|_| there) {
            line = line.replacen(own, t, 1);
            if *own == "Usage:" {
                // 全形冒號自己就有空白。/ A full-width colon brings its own blank.
                line = line.replacen(' ', "", 1);
            }
        }
    }
    line
}
