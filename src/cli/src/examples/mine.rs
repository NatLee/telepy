//! 範例裡的佔位字換成這個人自己的通道、帳號、標籤……：用 Tab 補完記在本機的名字，不連網；不知道的留著。
//! The examples' placeholders filled with the person's own tunnels, accounts, labels…: the names Tab completion keeps on
//! this computer, no network. What isn't known stays.

use crate::color;
use crate::complete::Known;

/// 佔位字 → 自己的。/ Placeholder → the person's own.
#[derive(Debug, Default)]
pub struct Mine(Vec<(&'static str, String)>);

/// 填進指令裡的字：安全的原樣，其他用單引號包起來。`-` 開頭的會被當成選項，不填；Windows 的 cmd 和 PowerShell 引號規則
/// 不同，沒有一種寫法兩邊都對，要引號的也不填。
/// A word as it goes into a command: safe ones as they are, others in single quotes. One starting with `-` would be read
/// as an option, so it isn't filled in; nor, on Windows, is one that needs quotes: cmd and PowerShell quote differently
/// and no form is right in both.
fn quoted(word: &str, windows: bool) -> Option<String> {
    let plain = |c: char| c.is_alphanumeric() || "_-./:@+=".contains(c) || (!windows && "%,".contains(c));
    if word.is_empty() || word.starts_with('-') {
        None
    } else if word.chars().all(plain) && !word.starts_with(['@', '=']) {
        Some(word.to_string())
    } else {
        (!windows).then(|| format!("'{}'", word.replace('\'', "'\\''")))
    }
}

/// 一行裡的下一個佔位字：(前面, 佔位字, 後面)。/ The next placeholder in a line: (before, it, after).
fn placeholder(line: &str) -> Option<(&str, &str, &str)> {
    let mut from = 0;
    loop {
        let open = line.get(from..)?.find('<')?.saturating_add(from);
        let close = line.get(open..)?.find('>')?.saturating_add(open);
        let word = line.get(open.saturating_add(1)..close)?;
        if !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
            return Some((line.get(..open)?, line.get(open..=close)?, line.get(close.saturating_add(1)..)?));
        }
        from = open.saturating_add(1);
    }
}

impl Mine {
    pub fn of(known: &Known) -> Self {
        Self::for_shell(known, cfg!(windows))
    }

    fn for_shell(known: &Known, windows: bool) -> Self {
        let up = |health: &str| matches!(health, "online" | "degraded");
        let mut order: Vec<_> = known.tunnels.iter().collect();
        order.sort_by_key(|t| !up(&t.health));
        let mut found: Vec<(&'static str, String)> = Vec::new();
        let mut add = |place: &'static str, value: Option<&String>| found.extend(value.and_then(|v| quoted(v, windows)).map(|v| (place, v)));
        // 名字填不進指令的通道不算：帳號要是畫面上那條的。/ A tunnel whose name can't go into a command doesn't count: the account has to be the shown one's.
        order.retain(|t| quoted(&t.name, windows).is_some());
        let first = order.first();
        add("<tunnel>", first.map(|t| &t.name));
        add("<account>", first.and_then(|t| known.accounts.get(&t.id)).and_then(|a| a.first()));
        add("<tunnel2>", order.get(1).map(|t| &t.name));
        add("<label>", order.iter().find_map(|t| t.labels.first()));
        add("<group>", known.groups.first());
        add("<snippet>", known.snippets.first());
        add("<url>", Some(&known.server));
        Self(found)
    }

    pub fn fill(&self, line: &str) -> String {
        let mut out = String::new();
        let mut rest = line;
        while let Some((before, place, after)) = placeholder(rest) {
            out.push_str(before);
            out.push_str(self.0.iter().find(|(p, _)| *p == place).map_or(place, |(_, own)| own));
            rest = after;
        }
        out + rest
    }
}

/// 這一行還有沒有要自己填的。/ Whether something in the line is still to be filled in.
pub fn unfilled(line: &str) -> bool {
    placeholder(line).is_some()
}

/// 指令上色，還沒填的佔位字淡色。/ The command coloured, what is still to be filled in dim.
pub fn painted(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some((before, place, after)) = placeholder(rest) {
        out.push_str(&color::out(color::CODE, before));
        out.push_str(&color::out(color::DIM, place));
        rest = after;
    }
    if !rest.is_empty() {
        out.push_str(&color::out(color::CODE, rest));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::complete::Tunnel;

    #[test]
    fn placeholders_become_the_persons_own_and_the_unknown_ones_stay() {
        let tunnel = |id, name: &str, health: &str, labels: &[&str]| Tunnel { id, name: name.into(), health: health.into(), labels: labels.iter().map(|l| l.to_string()).collect() };
        let known = Known {
            server: "https://t.example.com".into(),
            tunnels: vec![tunnel(1, "old", "offline", &[]), tunnel(2, "my box", "online", &["env=prod"]), tunnel(3, "機房", "degraded", &[])],
            accounts: [(1, vec!["root".into()]), (2, vec!["pi".into(), "root".into()])].into(),
            groups: vec!["it's mine".into()],
            snippets: vec![],
        };
        let mine = Mine::for_shell(&known, false);
        for (line, want) in [
            // 連得上的先；帳號是那一條的。/ A reachable one first, and the account is that one's.
            ("telepy ssh <tunnel>@<account> -- uname -a", "telepy ssh 'my box'@pi -- uname -a"),
            ("telepy exec <tunnel> <tunnel2> -- df -h /", "telepy exec 'my box' 機房 -- df -h /"),
            ("telepy exec --group <group> --label <label> -- free", "telepy exec --group 'it'\\''s mine' --label env=prod -- free"),
            ("telepy run <snippet> <tunnel>", "telepy run <snippet> 'my box'"),
            ("telepy login <url>", "telepy login https://t.example.com"),
            ("a < b <X> <", "a < b <X> <"),
        ] {
            assert_eq!(mine.fill(line), want);
            assert_eq!(Mine::default().fill(line), line, "nothing known: nothing changes");
        }
        let there = Mine::for_shell(&known, true);
        assert_eq!(there.fill("telepy ssh <tunnel>@<account>, <tunnel2>"), "telepy ssh 機房@<account>, old", "on Windows a name that needs quotes is passed over, its account too");
        for (word, unix, windows) in [("-rf", None, None), ("@all", Some("'@all'"), None), ("a%b", Some("a%b"), None), ("web-1", Some("web-1"), Some("web-1"))] {
            assert_eq!((quoted(word, false).as_deref(), quoted(word, true).as_deref()), (unix, windows), "{word}");
        }
        assert!(unfilled("telepy run <snippet> x") && !unfilled("a < b"));
    }
}
