//! 路徑的意思，照系統的 `scp`（SFTP 模式）：`~`、萬用字元、放進資料夾時叫什麼；以及裝置給的名稱能不能用。純函式。
//! What paths mean, as the system's `scp` reads them (SFTP mode): `~`, wildcards, the name inside a folder; and whether a
//! name the device gave may be used. Pure.

/// 裝置上的路徑：SFTP 從家目錄開始，所以 `~/x` 就是 `x`。`~user` 要裝置自己展開。
/// A path on the device: SFTP starts in the home folder, so `~/x` is `x`. `~user` is for the device to expand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Far {
    Is(String),
    Expand(String),
}

pub fn far(typed: &str) -> Far {
    match typed.strip_prefix('~') {
        None if typed.is_empty() => Far::Is(".".into()),
        None => Far::Is(typed.into()),
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let inside = rest.trim_start_matches('/');
            Far::Is(if inside.is_empty() { ".".into() } else { inside.into() })
        }
        Some(_) => Far::Expand(typed.into()),
    }
}

/// 放進資料夾時用的名稱；`None` = 沒有自己的名稱（`.`、`..`、`x/.`、`/`）：裡面的東西直接放進那個資料夾。
/// The name it gets inside a folder; `None` = it has none of its own (`.`, `..`, `x/.`, `/`): what is in it goes straight into that folder.
pub fn own_name(path: &str, windows: bool) -> Option<&str> {
    let slash = |c: char| c == '/' || (windows && c == '\\');
    // `C:` 是磁碟機目前的資料夾，不是一個叫 `C` 的東西。/ `C:` is that drive's current folder, not something called `C`.
    let name = path.trim_end_matches(slash).rsplit(|c| slash(c) || (windows && c == ':')).next().unwrap_or_default();
    (!matches!(name, "" | "." | "..")).then_some(name)
}

/// 接在資料夾後面。/ Under a folder.
pub fn under(folder: &str, rel: &str) -> String {
    match (folder, rel) {
        (_, "") => folder.to_string(),
        ("", _) => rel.to_string(),
        (f, _) if f.ends_with('/') => format!("{f}{rel}"),
        _ => format!("{folder}/{rel}"),
    }
}

/// 給人看的裝置上的路徑：SFTP 的相對路徑是從家目錄算的。/ A path on the device as people read it: SFTP's relative paths start at the home folder.
pub fn shown_far(path: &str) -> String {
    match path {
        "." | "" => "~".into(),
        p if p.starts_with('/') || p.starts_with('~') => p.into(),
        p => format!("~/{}", p.trim_start_matches("./")),
    }
}

/// 裝置列出來的名稱哪裡不能用。/ What is wrong with a name the device listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// 不是一個單純的名稱：寫下去會跑到別的地方。/ Not one plain name: writing it would land somewhere else.
    Elsewhere,
    /// 不是 UTF-8（函式庫把解不出來的換成 U+FFFD）。/ Not UTF-8 (the library puts U+FFFD for what it can't read).
    NotText,
    /// 這台電腦存不了這個名稱（Windows）。/ This computer can't store that name (Windows).
    NotHere,
}

/// `windows` = 這個名稱要寫在 Windows 上。/ `windows` = the name will be written on Windows.
pub fn usable(name: &str, windows: bool) -> Result<(), Unusable> {
    if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) || (windows && name.contains('\\')) {
        return Err(Unusable::Elsewhere);
    }
    if name.contains('\u{fffd}') {
        return Err(Unusable::NotText);
    }
    if windows {
        let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT");
        if device || name.ends_with(['.', ' ']) || name.contains(['<', '>', ':', '"', '|', '?', '*']) || name.chars().any(|c| c < ' ') {
            return Err(Unusable::NotHere);
        }
    }
    Ok(())
}

/// 這一段有沒有萬用字元（前面加了 `\` 的不算）。/ Whether this part has a wildcard (one with `\` before it doesn't count).
pub fn wild(part: &str) -> bool {
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => drop(chars.next()),
            '*' | '?' | '[' => return true,
            _ => {}
        }
    }
    false
}

/// 拿掉跳脫的 `\`。/ Without the escaping `\`.
pub fn literal(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next().unwrap_or('\\') } else { c });
    }
    out
}

/// 名稱合不合這個樣式：`*`、`?`、`[a-z]`、`[!x]`、`\` 跳脫；開頭的點要自己寫出來才算。
/// Whether a name fits the pattern: `*`, `?`, `[a-z]`, `[!x]`, `\` escapes; a leading dot has to be written out.
pub fn fits(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') && !literal(pattern).starts_with('.') {
        return false;
    }
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    // 遇到 `*` 記住位置，之後對不上就回來讓它多吃一個字：不會因為好幾個 `*` 就爆開。/ The last `*` is remembered and takes one more character when the rest does not fit: several of them don't blow up.
    let (mut at, mut from) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while let Some(c) = n.get(from) {
        let step = match p.get(at) {
            Some('*') => {
                star = Some((at, from));
                at = at.saturating_add(1);
                continue;
            }
            Some('?') => Some(at.saturating_add(1)),
            Some('[') => match set(p.get(at..).unwrap_or_default(), *c) {
                Some((true, len)) => Some(at.saturating_add(len)),
                Some((false, _)) => None,
                // 沒有收尾的 `[` 就是一個普通的字。/ A `[` that is never closed is a plain character.
                None => (*c == '[').then_some(at.saturating_add(1)),
            },
            Some('\\') => p.get(at.saturating_add(1)).filter(|e| *e == c).map(|_| at.saturating_add(2)),
            Some(plain) => (plain == c).then_some(at.saturating_add(1)),
            None => None,
        };
        match (step, star) {
            (Some(next), _) => {
                at = next;
                from = from.saturating_add(1);
            }
            (None, Some((s, eaten))) => {
                let eaten = eaten.saturating_add(1);
                star = Some((s, eaten));
                at = s.saturating_add(1);
                from = eaten;
            }
            (None, None) => return false,
        }
    }
    p.get(at..).unwrap_or_default().iter().all(|c| *c == '*')
}

/// `[…]` 收不收這個字，與它有多長；`None` = 沒有收尾。/ Whether `[…]` takes the character, and its length; `None` = never closed.
fn set(pattern: &[char], c: char) -> Option<(bool, usize)> {
    let mut at = 1usize;
    let not = matches!(pattern.get(at), Some('!' | '^'));
    if not {
        at = at.saturating_add(1);
    }
    let (first, mut hit) = (at, false);
    loop {
        let mut low = *pattern.get(at)?;
        if low == ']' && at > first {
            return Some((hit != not, at.saturating_add(1)));
        }
        if low == '\\' {
            at = at.saturating_add(1);
            low = *pattern.get(at)?;
        }
        at = at.saturating_add(1);
        let high = match (pattern.get(at), pattern.get(at.saturating_add(1))) {
            (Some('-'), Some(high)) if *high != ']' => {
                at = at.saturating_add(2);
                *high
            }
            _ => low,
        };
        hit |= (low..=high).contains(&c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tilde_is_the_home_sftp_starts_in() {
        for (typed, want) in [("", "."), ("~", "."), ("~/", "."), ("~/x/y", "x/y"), ("~//x", "x"), ("/etc", "/etc"), ("rel", "rel"), ("a~b", "a~b")] {
            assert_eq!(far(typed), Far::Is(want.into()), "{typed}");
        }
        assert_eq!(far("~root/x"), Far::Expand("~root/x".into()));
    }

    #[test]
    fn a_source_keeps_its_name_inside_a_folder() {
        for (path, want) in [("./project", Some("project")), ("project/", Some("project")), ("/a/b.txt", Some("b.txt")), (".", None), ("..", None), ("tree/.", None), ("/", None), ("tree/..", None), ("a\\b", Some("a\\b"))] {
            assert_eq!(own_name(path, false), want, "{path}");
        }
        for (path, want) in [("C:\\a\\b.txt", Some("b.txt")), ("C:", None), ("C:\\", None), ("a/b\\", Some("b"))] {
            assert_eq!(own_name(path, true), want, "{path}");
        }
        assert_eq!([under("/tmp", "a"), under("/tmp/", "a"), under("/", "a"), under("x", ""), under("", "a")], ["/tmp/a", "/tmp/a", "/a", "x", "a"]);
        assert_eq!(["", ".", "x/y", "./x", "/etc/x", "~root/x"].map(shown_far), ["~", "~", "~/x/y", "~/x", "/etc/x", "~root/x"]);
    }

    #[test]
    fn a_name_from_the_device_stays_inside_the_folder() {
        for name in ["", ".", "..", "../x", "a/b", "a\0b"] {
            assert_eq!(usable(name, false), Err(Unusable::Elsewhere), "{name:?}");
        }
        assert_eq!(usable("a\\..\\b", true), Err(Unusable::Elsewhere));
        assert_eq!(usable("a\u{fffd}", false), Err(Unusable::NotText));
        for name in ["CON", "con.txt", "a:b", "x?", "end.", "end ", "lpt1", "COM9.log", "a\u{1}"] {
            assert_eq!(usable(name, true), Err(Unusable::NotHere), "{name:?}");
        }
        for (name, windows) in [("a\\b", false), ("a:b", false), ("CON", false), ("資料.txt", true), ("..a", true), (".env", true), ("COM", true), ("COM10", true), ("console", true)] {
            assert_eq!(usable(name, windows), Ok(()), "{name:?}");
        }
    }

    #[test]
    fn wildcards_match_as_scp_matches_them() {
        for (pattern, name, want) in [
            ("*.log", "a.log", true),
            ("*.log", ".log", false),
            (".*", ".log", true),
            ("*", "a", true),
            ("*", ".a", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("[ab]x", "bx", true),
            ("[!ab]x", "bx", false),
            ("[^ab]x", "cx", true),
            ("[a-c]*[0-9]", "beta7", true),
            ("[]x]", "]", true),
            ("[ab", "[ab", true),
            ("a\\*b", "a*b", true),
            ("a\\*b", "axb", false),
            ("*a*b*c", "xxaxxbxxc", true),
            ("*a*b*c", "xxaxxbxx", false),
            ("a", "ab", false),
            ("資*", "資料", true),
            ("[a\\]]", "]", true),
        ] {
            assert_eq!(fits(pattern, name), want, "{pattern} {name}");
        }
        assert!(!fits(&"*a".repeat(40), &"a".repeat(39)), "many stars end quickly");
        assert_eq!([wild("a*"), wild("a\\*"), wild("[x]"), wild("a.b")], [true, false, true, false]);
        assert_eq!(literal("sp\\ ace\\[1\\]\\\\"), "sp ace[1]\\");
    }
}
