//! 不是英文時，參數打錯了怎麼說：打錯的是什麼、要打什麼、去哪裡看說明與範例。英文照 clap 自己印的，一個字都不變；這裡
//! 沒寫到的少見情況也是。
//! Wrong arguments, in a language other than English: what is wrong, what to type, where the help and the examples are. In
//! English clap prints its own words, unchanged; so it does for the rare kinds not written here.

use std::ffi::OsString;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::Command;

/// 打的這一行是哪個指令：`telepy lan wake`，與它有沒有範例。clap 的錯誤不一定說是哪一個。前面可能有選項和它的值（`--server x ls`），所以
/// 還沒遇到指令的字跳過；遇到了，下一個不是子指令的字就是它的參數。
/// The command that was typed: `telepy lan wake`, and whether it has examples. clap's error does not always say which. An
/// option and its value may come first (`--server x ls`), so words before the first command are skipped; after it, the
/// first word that is no subcommand is an argument.
fn command(root: &Command, args: &[OsString]) -> (String, bool) {
    let (mut path, mut here): (Vec<String>, _) = (Vec::new(), root);
    for word in args.iter().skip(1).filter_map(|a| a.to_str()).filter(|w| !w.starts_with('-')) {
        match here.find_subcommand(word) {
            Some(sub) => {
                path.push(sub.get_name().to_string());
                here = sub;
            }
            None if !path.is_empty() => break,
            None => {}
        }
    }
    (path.join(" "), !path.is_empty() && !crate::examples::examples_under(root, &path).is_empty())
}

/// 值不對的原因。我們自己的檢查本來就用這次的語言說；數字的那幾種是 clap 與標準庫的英文。
/// Why a value is wrong. Our own checks already speak this run's language; the ones about numbers are clap's and the standard library's English.
fn reason(why: &str) -> String {
    match why.split_once(" is not in ").and_then(|(_, range)| range.split_once("..=")) {
        Some((least, most)) => tr!("It has to be a number from {least} to {most}."),
        None if why.starts_with("invalid digit") => ts!("It has to be a whole number.").into(),
        None if why.starts_with("number too ") => ts!("That number is out of range.").into(),
        None => why.to_string(),
    }
}

/// 這個錯誤用這次的語言說（第一行是哪裡不對，後面縮兩格的是怎麼做）；沒寫到的種類是 None。
/// The error in this run's language (what is wrong on the first line, what to do on the indented ones after it); None for a kind not written here.
pub fn said(e: &clap::Error, root: &Command, args: &[OsString]) -> Option<String> {
    let list = |kind: ContextKind| -> Vec<String> {
        match e.get(kind) {
            Some(ContextValue::String(s)) => vec![s.clone()],
            Some(ContextValue::Strings(s)) => s.clone(),
            _ => Vec::new(),
        }
    };
    let one = |kind| list(kind).into_iter().next();
    let usage = match e.get(ContextKind::Usage) {
        Some(ContextValue::StyledStr(s)) => s.to_string(),
        _ => String::new(),
    };
    let (words, examples) = command(root, args);
    let command = format!("telepy {words}").trim_end().to_string();
    let comma = ts!(", ");
    let mut near = list(ContextKind::SuggestedSubcommand);
    near.extend(list(ContextKind::SuggestedArg));
    near.extend(list(ContextKind::SuggestedValue));
    let arg = one(ContextKind::InvalidArg);
    let (head, mut advice) = match e.kind() {
        ErrorKind::InvalidSubcommand => (tr!("There is no command '{}'.", one(ContextKind::InvalidSubcommand)?), Vec::new()),
        ErrorKind::UnknownArgument => (tr!("`{command}` does not take '{}'.", arg?), Vec::new()),
        ErrorKind::MissingRequiredArgument => (tr!("`{command}` still needs: {}", list(ContextKind::InvalidArg).join(comma)), Vec::new()),
        ErrorKind::MissingSubcommand => (tr!("`{command}` needs one more word: {}", list(ContextKind::ValidSubcommand).join(comma)), Vec::new()),
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            let (arg, value) = (arg?, one(ContextKind::InvalidValue)?);
            let head = if value.is_empty() { tr!("{arg} needs a value.") } else { tr!("'{value}' does not work for {arg}.") };
            let allowed = list(ContextKind::ValidValue);
            let mut advice: Vec<String> = std::error::Error::source(e).filter(|_| !value.is_empty()).map(|why| reason(&why.to_string())).into_iter().collect();
            if !allowed.is_empty() {
                advice.push(tr!("It can be: {}", allowed.join(comma)));
            }
            (head, advice)
        }
        ErrorKind::ArgumentConflict => {
            let (arg, others) = (arg?, list(ContextKind::PriorArg));
            let twice = others.is_empty() || others == [arg.clone()];
            (if twice { tr!("{arg} can be given only once.") } else { tr!("{arg} does not go together with {}.", others.join(comma)) }, Vec::new())
        }
        _ => return None,
    };
    if !near.is_empty() {
        advice.push(tr!("Did you mean: {}", near.join(comma)));
    }
    if e.kind() == ErrorKind::InvalidSubcommand && command == "telepy" {
        advice.push(ts!("All commands: telepy --help").into());
    } else {
        if let Some(usage) = usage.trim().strip_prefix("Usage:").filter(|_| e.kind() != ErrorKind::InvalidSubcommand) {
            advice.push(tr!("How to write it: {}", usage.trim()));
        }
        advice.push(tr!("What it does and takes: {command} --help"));
        if examples {
            advice.push(tr!("Examples: telepy examples {words}"));
        }
    }
    Some(advice.iter().fold(head, |text, line| format!("{text}\n  {line}")))
}
