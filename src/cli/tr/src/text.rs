//! 一個字串常值拆成「查翻譯的鍵」與「它的值」。巨集（`lib.rs`）與 CLI 的檢查（`src/cli/src/lang/tests.rs`，用
//! `#[path]` 編進去）共用這一份，兩邊看到的鍵才不會不同。純函式。
//! A string literal taken apart into the key its translations are found by and its values. Shared by the macros
//! (`lib.rs`) and the CLI's checks (`src/cli/src/lang/tests.rs`, through `#[path]`), so both see the same keys. Pure.

/// 值與值之間的分隔（Unicode 永遠不會指派給任何字元的碼位）。/ What separates the values (a code point Unicode never gives to a character).
pub const BETWEEN: char = '\u{10FFFE}';

/// 拆好的一句。/ A sentence taken apart.
#[derive(Debug, PartialEq, Eq)]
pub struct Text {
    /// 查翻譯的鍵：英文原句，`{}` 寫成 `{0}`、`{1}`…，`{x:>5}` 寫成 `{x}`。
    /// The key: the English sentence, with `{}` as `{0}`, `{1}`… and `{x:>5}` as `{x}`.
    pub key: String,
    /// 佔位字的名字，照出現的順序（用兩次就有兩個）。/ The placeholders' names in order (one used twice is there twice).
    pub names: Vec<String>,
    /// 只剩佔位字的格式字串，中間用 [`BETWEEN`] 隔開：交給 `format!` 就得到所有的值。
    /// A format string of the placeholders alone, with [`BETWEEN`] between them: `format!` turns it into all the values.
    pub values: String,
}

/// 格式字串 → [`Text`]。/ A format string → [`Text`].
pub fn take_apart(text: &str) -> Result<Text, String> {
    let (mut key, mut names, mut values) = (String::new(), Vec::new(), String::new());
    let mut written: Vec<(String, String)> = Vec::new();
    let mut next: usize = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' if chars.peek() == Some(&c) => {
                chars.next();
                key.extend([c, c]);
            }
            '}' => return Err("a lone } in the text (write }} for the character)".into()),
            '{' => {
                let mut inside = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some('{') | None => return Err("a { without its }".into()),
                        Some(c) => inside.push(c),
                    }
                }
                let name = inside.split(':').next().unwrap_or("").trim().to_string();
                let name = if name.is_empty() {
                    let n = next.to_string();
                    next = next.saturating_add(1);
                    n
                } else {
                    name
                };
                // 翻譯照名字找值：同一個名字只能有一種寫法。/ A translation finds a value by its name: one name, one way to write it.
                let format = inside.split_once(':').map(|(_, f)| f.to_string()).unwrap_or_default();
                if written.iter().any(|(n, f)| *n == name && *f != format) {
                    return Err(format!("{{{name}}} is formatted in two ways (give one of them a name of its own)"));
                }
                written.push((name.clone(), format));
                key.push_str(&format!("{{{name}}}"));
                if !names.is_empty() {
                    values.push(BETWEEN);
                }
                values.push_str(&format!("{{{inside}}}"));
                names.push(name);
            }
            c => key.push(c),
        }
    }
    Ok(Text { key, names, values })
}

/// 原始碼裡的字串常值（連引號）→ 它的內容。/ A string literal as written in the source (quotes included) → what it says.
pub fn unquote(literal: &str) -> Result<String, String> {
    if let Some(raw) = literal.strip_prefix('r') {
        let hashes = raw.len().saturating_sub(raw.trim_start_matches('#').len());
        let fence = format!("\"{}", "#".repeat(hashes));
        return raw.trim_start_matches('#').strip_prefix('"').and_then(|r| r.strip_suffix(fence.as_str())).map(str::to_string).ok_or_else(|| "not a string literal".into());
    }
    let inside = literal.strip_prefix('"').and_then(|l| l.strip_suffix('"')).ok_or("not a string literal")?;
    let mut out = String::new();
    let mut chars = inside.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some(c @ ('\\' | '"' | '\'')) => out.push(c),
            // 行尾的 `\`：下一行開頭的空白不算。/ A `\` at the end of a line: the blanks that open the next one don't count.
            Some('\n') => while chars.next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\r')).is_some() {},
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(u8::from_str_radix(&hex, 16).map_err(|_| format!("\\x{hex}"))?.into());
            }
            Some('u') => {
                let hex: String = chars.by_ref().skip_while(|c| *c == '{').take_while(|c| *c != '}').filter(|c| *c != '_').collect();
                out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).ok_or_else(|| format!("\\u{{{hex}}}"))?);
            }
            other => return Err(format!("an escape I don't know: \\{}", other.unwrap_or(' '))),
        }
    }
    Ok(out)
}
