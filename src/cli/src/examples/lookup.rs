//! 讀範例的指令行：每個 `telepy …` 的參數、碰到哪些子指令、某個子指令底下有哪些範例。
//! Reading the example lines: each `telepy …`'s arguments, the subcommands they reach, a subcommand's examples.

use super::*;

// ---------------------------------------------------------------- reading the lines

/// 一行裡每個 `telepy …` 的參數（`$(…)` 裡的也算；在 `|`、`;`、`&&`、不成對的 `)` 停）。佔位字照原樣。
/// The arguments of each `telepy …` in a line (inside `$(…)` too; stops at `|`, `;`, `&&` or an unmatched `)`).
pub fn invocations(line: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some((before, args)) = rest.split_once("telepy ") {
        if !before.is_empty() && !before.ends_with([' ', '(', '\t']) {
            rest = args;
            continue;
        }
        let (words, end) = split_words(args);
        out.push(words);
        let Some(next) = args.get(end..) else { break };
        rest = next;
    }
    out
}

/// shell 式拆字：單引號、雙引號、反斜線；遇到命令的結尾就停，回傳讀到哪。/ Shell-style words up to the end of the command.
fn split_words(s: &str) -> (Vec<String>, usize) {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some((_, n)) = chars.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                has = true;
            }
            (None, '\\') => {
                if let Some((_, n)) = chars.next() {
                    cur.push(n);
                    has = true;
                }
            }
            (None, ' ' | '\t') => {
                if has {
                    words.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (None, '|' | ';' | ')') => {
                if has {
                    words.push(cur);
                }
                return (words, i);
            }
            (None, '&') if matches!(chars.peek(), Some((_, '&'))) => {
                if has {
                    words.push(cur);
                }
                return (words, i);
            }
            (None, c) => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        words.push(cur);
    }
    (words, s.len())
}

/// 一個範例碰到的子指令路徑（`["lan", "wake"]`…），照 clap 的指令樹找。/ The subcommand paths an example invokes.
fn paths(cmd: &clap::Command, ex: &Example) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for line in ex.lines {
        for argv in invocations(line) {
            let mut cur = cmd;
            let mut path = Vec::new();
            for w in &argv {
                match cur.find_subcommand(w) {
                    Some(sub) => {
                        path.push(sub.get_name().to_string());
                        cur = sub;
                    }
                    None => break,
                }
            }
            if !path.is_empty() && !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// 某個子指令（含它下面的）的範例。/ The examples of a subcommand and the ones below it.
pub(super) fn examples_under(cmd: &clap::Command, prefix: &[String]) -> Vec<&'static Example> {
    EXAMPLES.iter().filter(|ex| paths(cmd, ex).iter().any(|p| p.starts_with(prefix))).collect()
}
