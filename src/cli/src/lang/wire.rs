//! VPN 裡有系統管理員權限的那一半（`telepy _vpn`、VPN 服務）一律說英文：它可能是別的版本（服務是以前裝的），也不知道
//! 你用什麼語言。使用者這一側收到一行英文、要印之前才在這裡換成翻譯：`locales/engine.json` 的每一句當樣板，比對出值，
//! 再填進翻譯。認不得的行（新版服務的新句子、系統的錯誤）就印英文原句。所以不必改通訊協定，舊的服務也看得懂。
//! The half of the VPN with admin rights (`telepy _vpn`, the VPN service) always speaks English: it may be another version
//! (a service installed long ago) and does not know which language you use. The user's side gets an English line and
//! replaces it here, right before printing: every sentence of `locales/engine.json` is a template, matched to get its
//! values back, which are then put into the translation. A line nothing matches (a newer service's sentence, a system's
//! error) is printed as it came. So the protocol did not change, and an old service is understood as well.
//!
//! 那一半的句子用 `wire!` / `wire_str!`（`lib.rs`）標出來。/ That half marks its sentences with `wire!` / `wire_str!` (`lib.rs`).

use std::sync::OnceLock;

use super::{current, put, table, Lang, BETWEEN};

/// 一句樣板：開頭的字，然後每個值與它後面的字。/ A template: the text it starts with, then each value and the text after it.
struct Template {
    start: &'static str,
    values: Vec<(&'static str, &'static str)>,
    said: &'static str,
}

impl Template {
    fn new(key: &'static str, said: &'static str) -> Template {
        let (start, mut rest) = key.split_once('{').unwrap_or((key, ""));
        let mut values = Vec::new();
        while let Some((name, after)) = rest.split_once('}') {
            let (text, next) = after.split_once('{').unwrap_or((after, ""));
            values.push((name, text));
            rest = next;
        }
        Template { start, values, said }
    }

    /// 字面的部分多長：長的先比，最像的那一句才會贏。/ How much of it is fixed text: longer ones are tried first, so the closest sentence wins.
    fn fixed(&self) -> usize {
        self.values.iter().map(|(_, text)| text.len()).fold(self.start.len(), usize::saturating_add)
    }

    /// 這一行是不是這一句；是就取出每個值。/ Whether the line is this sentence, and its values.
    fn read<'a>(&self, line: &'a str) -> Option<Vec<&'a str>> {
        let mut rest = line.strip_prefix(self.start)?;
        let (mut found, mut before) = (Vec::new(), self.start);
        for (i, (_, text)) in self.values.iter().enumerate() {
            let last = i.saturating_add(1) == self.values.len();
            let (value, after) = if last { (rest.strip_suffix(text)?, "") } else { rest.split_once(text)? };
            // 值裡有句子的結尾、或括號不成對 = 這一行不只這一句。原因（`: `）只在寫原因的位置（`…: {e}`、`({e})`）才是值的一部分，不然
            // `cannot run {0}` 會把後面的原因當成要跑的程式。
            // A sentence's end or an unmatched bracket inside a value: the line is more than this one sentence. A cause (`: `)
            // belongs to a value only where a cause is written (`…: {e}`, `({e})`), or `cannot run {0}` would take it for the program.
            let cause = value.contains(": ") && !(before.ends_with(": ") || before.ends_with('('));
            if value.is_empty() || value.contains(". ") || cause || !brackets_match(value) {
                return None;
            }
            found.push(value);
            (rest, before) = (after, text);
        }
        rest.is_empty().then_some(found)
    }
}

/// 括號都成對（先開後關）。/ Every bracket has its other half, the opening one first.
fn brackets_match(value: &str) -> bool {
    let depth = value.chars().try_fold(0usize, |open, c| match c {
        '(' => Some(open.saturating_add(1)),
        ')' => open.checked_sub(1),
        _ => Some(open),
    });
    depth == Some(0)
}

fn templates(lang: Lang) -> &'static [Template] {
    static ZH_TW: OnceLock<Vec<Template>> = OnceLock::new();
    static JA: OnceLock<Vec<Template>> = OnceLock::new();
    let slot = match lang {
        Lang::En => return &[],
        Lang::ZhTw => &ZH_TW,
        Lang::Ja => &JA,
    };
    slot.get_or_init(|| {
        let keys: std::collections::HashMap<&'static str, serde::de::IgnoredAny> = serde_json::from_str(include_str!("../../locales/engine.json")).unwrap_or_default();
        let mut all: Vec<Template> = table(lang).into_iter().flat_map(|t| t.iter()).filter(|(key, _)| keys.contains_key(*key)).map(|(key, said)| Template::new(key, said)).collect();
        all.sort_by_key(|t| std::cmp::Reverse(t.fixed()));
        all
    })
}

/// 那一半說的一行，用這次的語言；英文時、或認不得時是 None。開頭的空白留著。
/// A line that half said, in this run's language; None in English, or when it is not recognised. Blanks in front stay.
pub fn wire(line: &str) -> Option<String> {
    let said = line.trim_start();
    let blanks = line.get(..line.len().saturating_sub(said.len())).unwrap_or_default();
    read(said, 3).map(|t| format!("{blanks}{t}"))
}

fn read(line: &str, deep: u8) -> Option<String> {
    let deep = deep.checked_sub(1)?;
    for t in templates(current()) {
        if let Some(values) = t.read(line) {
            // 值本身也可能是一句（連不上的原因）。/ A value may be a sentence of its own (why it could not connect).
            let values: Vec<String> = values.into_iter().map(|v| read(v, deep).unwrap_or_else(|| v.to_string())).collect();
            let names: Vec<&str> = t.values.iter().map(|(name, _)| *name).collect();
            return Some(put(t.said, &names, &values.join(&BETWEEN.to_string())));
        }
    }
    // 兩句接在一起的一行，或「這個 and 那個」。/ Two sentences on one line, or "this and that".
    for (end, between) in [(". ", ""), (" and ", ts!(", "))] {
        for (at, _) in line.match_indices(end) {
            let (first, second) = line.split_at_checked(at.saturating_add(usize::from(between.is_empty())))?;
            let second = second.strip_prefix(end).unwrap_or(second).trim_start();
            if let (Some(a), Some(b)) = (read(first, deep), read(second, deep)) {
                return Some(format!("{a}{between}{b}"));
            }
        }
    }
    // 錯誤與它的原因（`a: b`）：認得哪一段就換哪一段。/ An error and its cause (`a: b`): the parts that are recognised are replaced.
    let (what, why) = line.split_once(": ")?;
    let (a, b) = (read(what, deep), read(why, deep));
    (a.is_some() || b.is_some()).then(|| format!("{}{}{}", a.as_deref().unwrap_or(what), ts!(": "), b.as_deref().unwrap_or(why)))
}

/// 同 [`wire`]，認不得就是原句。/ Like [`wire`]; what is not recognised stays as it is.
pub fn said(line: &str) -> String {
    wire(line).unwrap_or_else(|| line.to_string())
}
