//! 裝置帳號（target username）名稱的規則。這個名稱會被寫進別人筆電的 ssh config（`User <名稱>`）、命令列
//! （`ssh <名稱>@…`）與裝置上的服務檔（`User=<名稱>`），而加名稱的人（擁有者、ADMIN 分享對象）不一定是用它的人，
//! 所以照 OpenSSH 自己對使用者名稱的檢查（`ssh.c` `valid_ruser`，9.6 起，CVE-2023-51385）：
//! - 不能以 `-` 開頭（會被當成選項），空白後面也不能接 `-`；
//! - 不能有控制字元——換行會在 ssh config 裡變成新的一行（`ProxyCommand`、`Match exec` 都能執行指令）；
//! - 不能有 `'` `` ` `` `"` `;` `&` `<` `>` `|` `(` `)` `{` `}`；
//! - 不能以 `\` 結尾。
//!
//! Telepy 另外加兩條：`%`（ssh config 的 `User` 會把它當記號展開）與一般空白以外的空白 / 看不見的字元（筆電端整理
//! config 時會把它們併成一個空白，名稱就變了；雙向控制字元還能讓畫面上的名稱跟實際的不一樣）。
//! Windows 的名稱可以有空白、`網域\帳號`、`帳號@網域`、非 ASCII 字，所以不是只收英數。前端 `lib/accountName.ts` 是同一份
//! 規則，兩邊都讀 `tests/data/account_names.json` 的案例。
//!
//! Rules for a device account (target username) name. The name is written into other people's laptops' ssh config
//! (`User <name>`), command lines (`ssh <name>@…`) and the device's service file (`User=<name>`), and whoever adds a
//! name (the owner, an ADMIN sharee) is not always who uses it. So it follows OpenSSH's own user name check (`ssh.c`
//! `valid_ruser`, since 9.6, CVE-2023-51385): no leading `-` and no `-` right after whitespace, no control characters
//! (a line break becomes a new ssh config line, and `ProxyCommand` / `Match exec` run commands), none of
//! `'` `` ` `` `"` `;` `&` `<` `>` `|` `(` `)` `{` `}`, no trailing `\`. Telepy adds `%` (a token in ssh config's
//! `User`) and whitespace / invisible characters other than a plain space (the laptop side folds them into one space,
//! changing the name; bidirectional controls make the shown name differ from the real one). Windows names may hold
//! spaces, `DOMAIN\user`, `user@domain` and non-ASCII letters, hence no plain alphanumeric rule. The frontend's
//! `lib/accountName.ts` mirrors this; both read the cases in `tests/data/account_names.json`.

/// 最長 128 個字（一直以來的上限）。/ At most 128 characters (the limit there has always been).
pub const MAX_LEN: usize = 128;

/// 不能出現的可見字元：OpenSSH `valid_ruser` 的清單加上 `%`。/ Visible characters that are refused: `valid_ruser`'s list plus `%`.
pub const FORBIDDEN: &str = "'`\";&<>|(){}%";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    TooLong,
    /// 換行、Tab、其他控制字元，或一般空白以外的空白 / 看不見的字元。
    /// A line break, tab or other control character, or whitespace / an invisible character other than a plain space.
    Control,
    /// [`FORBIDDEN`] 裡的字。/ A character in [`FORBIDDEN`].
    Chars,
    /// 以 `-` 開頭，或空白後面接 `-`。/ Starts with `-`, or has `-` right after a space.
    Dash,
    /// 以 `\` 結尾。/ Ends with `\`.
    Backslash,
}

impl NameProblem {
    pub fn code(self) -> &'static str {
        match self {
            NameProblem::Empty => "account_empty",
            NameProblem::TooLong => "account_too_long",
            NameProblem::Control => "account_control",
            NameProblem::Chars => "account_chars",
            NameProblem::Dash => "account_dash",
            NameProblem::Backslash => "account_backslash",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            NameProblem::Empty => "This field may not be blank.",
            NameProblem::TooLong => "Ensure this field has no more than 128 characters.",
            NameProblem::Control => "An account name can't contain line breaks, tabs or other invisible characters: it is written into people's SSH config.",
            NameProblem::Chars => "An account name can't contain any of ' ` \" ; & < > | ( ) { } %: it is written into people's SSH config, and OpenSSH refuses such names.",
            NameProblem::Dash => "An account name can't start with '-' or have '-' right after a space: ssh would read it as an option.",
            NameProblem::Backslash => "An account name can't end with '\\'.",
        }
    }
}

/// 雙向控制、零寬與其他看不見的格式字元，還有四個韓文填充字：Unicode 說是字母，畫出來是一塊空白。
/// Bidirectional controls, zero-width and other invisible format characters, and the four Hangul fillers: letters to Unicode, a
/// blank on the screen.
pub(crate) fn invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}')
}

/// 名稱哪裡不行；`None` = 可以用。呼叫的人先 `trim()`。/ What is wrong with a name; `None` = fine. Callers trim first.
pub fn problem(name: &str) -> Option<NameProblem> {
    if name.is_empty() {
        return Some(NameProblem::Empty);
    }
    if name.chars().any(|c| c.is_control() || (c.is_whitespace() && c != ' ') || invisible(c)) {
        return Some(NameProblem::Control);
    }
    if name.chars().any(|c| FORBIDDEN.contains(c)) {
        return Some(NameProblem::Chars);
    }
    if name.starts_with('-') || name.contains(" -") {
        return Some(NameProblem::Dash);
    }
    if name.ends_with('\\') {
        return Some(NameProblem::Backslash);
    }
    if name.chars().count() > MAX_LEN {
        return Some(NameProblem::TooLong);
    }
    None
}

/// 能不能寫進產生的 ssh config 與腳本（舊的名稱可能不行：那個帳號就不產生區塊）。
/// Whether the name may go into a generated ssh config or script (an older name may not: no stanza for that account).
pub fn safe(name: &str) -> bool {
    problem(name).is_none() && name == name.trim()
}

/// ssh config 的 `User` 值：有空白、`#` 或 `=` 就加雙引號。不加的話（OpenSSH 10.3 實測）：`User John Doe` 會讓 ssh 說
/// 「行尾有多餘的參數」、`User #x` 是「缺參數」——兩種都讓整份 config 讀不了，那台電腦的每個 ssh 指令都失敗；
/// `User a #b` 只剩 `a`、`User =x` 變成 `x`（登入成別的帳號）。規則已經擋掉 `"` 與結尾的 `\`，所以直接包起來就可以。
/// The `User` value for ssh config: quoted when it holds a space, `#` or `=`. Unquoted (measured on OpenSSH 10.3),
/// `User John Doe` is "extra arguments at end of line" and `User #x` is "Missing argument" — either makes ssh refuse
/// the whole file, so every ssh command on that computer fails — while `User a #b` keeps only `a` and `User =x`
/// becomes `x` (a different account). The rule already refuses `"` and a trailing `\`, so wrapping is enough.
pub fn ssh_config_user(name: &str) -> String {
    if name.contains([' ', '#', '=']) {
        format!("\"{name}\"")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 前端讀同一個檔。/ The frontend reads the same file.
    const CASES: &str = include_str!("../tests/data/account_names.json");

    #[test]
    fn names_follow_openssh_user_names() {
        let cases: serde_json::Value = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases["max_len"].as_u64(), Some(MAX_LEN as u64));
        assert_eq!(cases["forbidden"].as_str(), Some(FORBIDDEN));
        let list = cases["cases"].as_array().unwrap();
        assert!(list.len() > 40);
        for c in list {
            let (name, want) = (c["name"].as_str().unwrap(), c["problem"].as_str());
            assert_eq!(problem(name).map(NameProblem::code), want, "{name:?}");
            assert_eq!(safe(name), want.is_none(), "{name:?}");
        }
        assert_eq!(problem(&"x".repeat(MAX_LEN)), None);
        assert_eq!(problem(&"x".repeat(MAX_LEN + 1)), Some(NameProblem::TooLong));
        assert_eq!(problem(&"字".repeat(MAX_LEN)), None, "the limit counts characters");
        let codes: Vec<_> = [NameProblem::Empty, NameProblem::TooLong, NameProblem::Control, NameProblem::Chars, NameProblem::Dash, NameProblem::Backslash].iter().map(|p| p.code()).collect();
        assert_eq!(codes, cases["codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect::<Vec<_>>());
        // 每個不能用的字元都有自己的案例。/ Every refused character has a case of its own.
        for ch in FORBIDDEN.chars() {
            assert_eq!(problem(&format!("a{ch}b")), Some(NameProblem::Chars), "{ch}");
        }
        for c in (0u32..0x20).chain([0x7f, 0x85, 0xa0, 0x2028, 0x2029, 0x202e, 0x3000, 0xfeff]) {
            let ch = char::from_u32(c).unwrap();
            assert_eq!(problem(&format!("a{ch}b")), Some(NameProblem::Control), "U+{c:04X}");
        }
    }

    #[test]
    fn untrimmed_names_are_not_safe_and_spaces_get_quoted() {
        assert!(!safe(" pi") && !safe("pi ") && safe("pi"));
        assert_eq!(ssh_config_user("pi"), "pi");
        assert_eq!(ssh_config_user("John Doe"), "\"John Doe\"");
        assert_eq!(ssh_config_user("CORP\\alice"), "CORP\\alice");
        assert_eq!(ssh_config_user("#admin"), "\"#admin\"");
        assert_eq!(ssh_config_user("=x"), "\"=x\"");
        assert_eq!(ssh_config_user("alice@corp.example"), "alice@corp.example");
        assert_eq!(ssh_config_user("王小明"), "王小明");
    }
}
