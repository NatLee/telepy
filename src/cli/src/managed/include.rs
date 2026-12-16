//! `~/.ssh/config` 與 `Include`：`Host` 名字、引進 `telepy.d/*.conf` 的那段、ssh 讀不讀 `telepy.conf`（含 glob）。
//! `~/.ssh/config` and `Include`: `Host` names, the block that includes `telepy.d/*.conf`, whether ssh reads
//! `telepy.conf` (globs included).

use super::*;
use crate::sshcfg;

/// 加在 `~/.ssh/config` 最上面的那段（標記跟 `sshcfg::INCLUDE_BLOCK` 同一種，`uninstall` 一起收）。相對路徑從
/// `~/.ssh` 算；沒有任何檔時 ssh 直接略過，不會出錯。
/// The lines put at the very top of `~/.ssh/config` (the same kind of marker as `sshcfg::INCLUDE_BLOCK`, removed by
/// `uninstall` alike). The relative path counts from `~/.ssh`; with no file there ssh skips it without an error.
pub const INCLUDE_DIR_BLOCK: &str = "# >>> telepy include telepy.d >>>\nInclude telepy.d/*.conf\n# <<< telepy include telepy.d <<<\n";

/// `Host` 行上的名字，照 ssh 的讀法（`tidy::lex_line`：`Host a b`、`Host=a`、引號）。`marked` = 也算 Telepy 標記區塊
/// 裡的（沒有結尾標記的區塊本來就算手寫的）。/ The names on `Host` lines the way ssh reads them (`tidy::lex_line`:
/// `Host a b`, `Host=a`, quotes). `marked` = count those inside Telepy's marked blocks too (a block without its
/// closing marker counts as hand-written anyway).
pub fn host_names(text: &str, marked: bool) -> Vec<String> {
    let v = view(text);
    let mut out = v.hand;
    if marked {
        for n in v.blocks.iter().flat_map(|b| b.sections.iter()).flat_map(|s| s.names.iter()) {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
    }
    out
}

/// `~/.ssh/config` 已經會讀 `telepy.d/*.conf` 了嗎（第一個 `Host` / `Match` 之前有那一行 `Include`）。
/// Whether `~/.ssh/config` already reads `telepy.d/*.conf` (that `Include` before the first `Host` / `Match`).
pub fn has_dir_include(config: &str, home: &str) -> bool {
    let home = home.replace('\\', "/");
    let ours = |p: &str| p == "telepy.d/*.conf" || p == "~/.ssh/telepy.d/*.conf" || p == format!("{}/.ssh/telepy.d/*.conf", home.trim_end_matches('/'));
    for raw in config.lines() {
        let Some(Some((key, args))) = crate::tidy::lex_line(raw) else { continue };
        if key == "host" || key == "match" {
            return false;
        }
        if key == "include" && args.iter().any(|w| ours(&w.replace('\\', "/"))) {
            return true;
        }
    }
    false
}

/// 最簡單的 glob（`*`、`?`），跟 ssh 的 Include 一樣比對檔名。/ The simplest glob (`*`, `?`), matched against a
/// file name as ssh's Include does.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    // 回溯比對：`*` 任意長度、`?` 一個字、`[abc]` / `[a-z]` / `[!a]` 一個字集。/ Backtracking: `*` any run, `?` one
    // character, `[abc]` / `[a-z]` / `[!a]` a character class.
    fn class(p: &[char], at: usize, c: char) -> Option<(bool, usize)> {
        let mut i = at.checked_add(1)?;
        let negate = matches!(p.get(i), Some('!') | Some('^'));
        if negate {
            i = i.checked_add(1)?;
        }
        let mut hit = false;
        let mut first = true;
        while let Some(&ch) = p.get(i) {
            if ch == ']' && !first {
                return Some((hit != negate, i.checked_add(1)?));
            }
            first = false;
            // POSIX 的字元類別：`[[:digit:]]` 之類。/ POSIX classes such as `[[:digit:]]`.
            if ch == '[' && p.get(i.checked_add(1)?) == Some(&':') {
                let rest: String = p.get(i.checked_add(2)?..).unwrap_or_default().iter().collect();
                if let Some((name, _)) = rest.split_once(":]") {
                    hit |= match name {
                        "alpha" => c.is_alphabetic(),
                        "digit" => c.is_ascii_digit(),
                        "alnum" => c.is_alphanumeric(),
                        "upper" => c.is_uppercase(),
                        "lower" => c.is_lowercase(),
                        "space" => c.is_whitespace(),
                        "punct" => c.is_ascii_punctuation(),
                        "xdigit" => c.is_ascii_hexdigit(),
                        "graph" => !c.is_whitespace() && !c.is_control(),
                        "print" => !c.is_control(),
                        "blank" => c == ' ' || c == '\t',
                        "cntrl" => c.is_control(),
                        _ => false,
                    };
                    i = i.checked_add(name.chars().count().checked_add(4)?)?;
                    continue;
                }
            }
            if p.get(i.checked_add(1)?) == Some(&'-') && p.get(i.checked_add(2)?).is_some_and(|e| *e != ']') {
                let hi = *p.get(i.checked_add(2)?)?;
                hit |= ch <= c && c <= hi;
                i = i.checked_add(3)?;
            } else {
                hit |= ch == c;
                i = i.checked_add(1)?;
            }
        }
        None
    }
    fn go(p: &[char], n: &[char], pi: usize, ni: usize, budget: &mut u32) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget = budget.saturating_sub(1);
        match p.get(pi) {
            None => ni == n.len(),
            Some('*') => (ni..=n.len()).any(|k| go(p, n, pi.saturating_add(1), k, budget)),
            Some('?') => ni < n.len() && go(p, n, pi.saturating_add(1), ni.saturating_add(1), budget),
            Some('[') => match (n.get(ni), n.get(ni).and_then(|c| class(p, pi, *c))) {
                (Some(_), Some((true, next))) => go(p, n, next, ni.saturating_add(1), budget),
                (Some(c), None) => *c == '[' && go(p, n, pi.saturating_add(1), ni.saturating_add(1), budget),
                _ => false,
            },
            Some(c) => n.get(ni) == Some(c) && go(p, n, pi.saturating_add(1), ni.saturating_add(1), budget),
        }
    }
    // 跟 ssh 的 glob 一樣：`.` 開頭的名字只有樣式也以 `.` 開頭才比得到。/ As ssh's glob: a name starting with `.`
    // matches only a pattern that starts with `.` too.
    if n.first() == Some(&'.') && p.first() != Some(&'.') {
        return false;
    }
    let mut budget = 100_000;
    go(&p, &n, 0, 0, &mut budget)
}

/// ssh 讀 `~/.ssh/config` 時可能讀到 `~/.ssh/telepy.conf` 嗎：任何一行 `Include`（`Host` / `Match` 底下的也算），引號（單、雙）
/// 拿掉、`#` 之後不算，`telepy.conf`、`~/.ssh/telepy.conf`、自己的家目錄的完整路徑，或比對得到它的 glob（`*.conf`）。
/// 跟網頁一致的 `sshcfg::has_include` 只決定要不要「加」那一行；這裡回答 ssh 實際讀不讀。
/// Whether ssh reading `~/.ssh/config` may reach `~/.ssh/telepy.conf`: any `Include` line (one under `Host` / `Match` too),
/// quotes (single or double) removed, nothing after a `#`, naming `telepy.conf`, `~/.ssh/telepy.conf`, the full path
/// in this home, or a glob that matches it (`*.conf`). `sshcfg::has_include`, kept in step with the web, only decides
/// whether to add that line; this answers whether ssh actually reads the file.
pub fn reads_telepy_conf(config: &str, home: &str) -> bool {
    let home = home.replace('\\', "/");
    let full = format!("{}/.ssh/{}", home.trim_end_matches('/'), sshcfg::INCLUDED_FILE);
    let prefix = format!("{}/.ssh/", home.trim_end_matches('/'));
    config.lines().filter_map(|raw| crate::tidy::lex_line(raw).flatten()).filter(|(k, _)| k == "include").flat_map(|(_, args)| args).any(|w| {
        let p = w.replace('\\', "/");
        let p = p.strip_prefix("~/.ssh/").or_else(|| p.strip_prefix(prefix.as_str())).map(str::to_string).unwrap_or(p);
        p == full || (!p.contains('/') && glob(&p, sshcfg::INCLUDED_FILE))
    })
}

/// 還沒引進來就把 [`INCLUDE_DIR_BLOCK`] 放在最上面。/ Put [`INCLUDE_DIR_BLOCK`] at the very top unless it is there.
pub fn add_dir_include(config: &str, home: &str) -> String {
    if has_dir_include(config, home) {
        return config.to_string();
    }
    // 檔案開頭的 BOM 留在最前面，換行照檔案原本的（Windows 的 CRLF）。/ A BOM stays first, and line ends follow the
    // file's own (Windows' CRLF).
    let (bom, rest) = config.strip_prefix('\u{feff}').map_or(("", config), |r| ("\u{feff}", r));
    let nl = if rest.contains("\r\n") { "\r\n" } else { "\n" };
    let block = INCLUDE_DIR_BLOCK.replace('\n', nl);
    if rest.is_empty() {
        format!("{bom}{block}")
    } else if rest.starts_with("# >>> telepy include ") {
        format!("{bom}{block}{rest}")
    } else {
        format!("{bom}{block}{nl}{rest}")
    }
}
