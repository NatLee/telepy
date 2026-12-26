//! 隧道名稱的規則：名稱會變成 ssh 的主機名稱（產生的 ssh config 是 `HostName <名稱>`，經 `ProxyCommand ssh -W %h:%p`
//! 到閘道），所以照 OpenSSH 的規矩：
//! - OpenSSH 9.6 起，命令列上的主機名稱不能以 `-` 開頭，也不能含 `'` `` ` `` `"` `$` `\` `;` `&` `<` `>` `|` `(` `)` `{` `}`、
//!   空白與控制字元（`ssh.c` `valid_hostname`，CVE-2023-51385）；
//! - ssh_config 裡空白分隔好幾個 `Host` 樣式，`*` `?` `!` `,` 是樣式符號，`%` 在 `HostName` 會被當成 `%h` 這類記號展開，
//!   `#` 是註解；
//! - Telepy 自己的寫法：`<隧道>@<帳號>`、`<隧道>:<路徑>`、`-W <名稱>:<port>`。
//!
//! 所以只收英數與 `.` `_` `-`，字母或數字開頭，最多 63 個字（DNS 標籤的長度）。大小寫可以用來顯示，但 ssh 連線時主機名稱
//! 一律轉成小寫（`ssh.c` `lowercase(host)`），所以名稱**不分大小寫**唯一。前端 `lib/tunnelName.ts` 是同一份規則。
//!
//! 新的名稱還不能只有數字（[`NameProblem::Digits`]），兩個原因：
//! - ssh 把它當成位址：`HostName 42` 到 ProxyCommand 的 `%h` 已經是 `0.0.0.42`（`inet_aton` 的寫法，OpenSSH 10.3 實測），
//!   閘道找不到叫這個的通道，所以這種名稱從來沒辦法當主機名稱用；
//! - 指令裡通道可以寫名稱、也可以寫它的號碼（`telepy rm 42`），一條通道叫 `42`、另一條的號碼是 42 時就有兩種讀法，CLI 得
//!   拒絕、得改印號碼、三條互撞時甚至沒有寫法。
//!
//! 規則之前就有的這種名稱不必改名：[`ssh_safe`] 說它不能直接當主機名稱，產生的 config 就跟其他舊名稱一樣改用
//! `localhost:<號碼>`（這才連得上）。[`ssh_safe`] 對 ssh 會改寫的其他數字寫法也一樣（`1.2` → `1.0.0.2`、`0x1F` →
//! `0.0.0.31`）；寫成四段的位址（`10.0.0.5`）ssh 不改，照舊。
//!
//! Tunnel name rules. The name becomes an ssh host name (the generated config's `HostName <name>`, through
//! `ProxyCommand ssh -W %h:%p` to the gateway), so it follows OpenSSH: since 9.6 a command-line host name may not start
//! with `-` nor contain shell metacharacters, whitespace or control characters (`valid_hostname`, CVE-2023-51385);
//! in ssh_config whitespace separates `Host` patterns, `* ? ! ,` are pattern syntax, `%` is a token in `HostName`, `#`
//! a comment; and Telepy's own `<tunnel>@<account>` / `<tunnel>:<path>` / `-W <name>:<port>`. Hence ASCII letters,
//! digits, `.`, `_`, `-`, starting with a letter or digit, at most 63 characters (a DNS label). Case may be used for
//! display, but ssh lowercases the host name when it connects, so names are unique ignoring case. The frontend's
//! `lib/tunnelName.ts` mirrors this.
//!
//! A new name may also not be digits alone ([`NameProblem::Digits`]), for two reasons. ssh takes it for an address:
//! `HostName 42` reaches ProxyCommand's `%h` as `0.0.0.42` (the forms `inet_aton` reads; measured with OpenSSH 10.3),
//! the gateway knows no tunnel of that name, so such a name never worked as a host name. And a command names a tunnel
//! by its name or by its number (`telepy rm 42`), so with one tunnel called `42` and another whose number is 42 the
//! text reads two ways, and the CLI has to refuse it, print the number in its place, and with three such tunnels has
//! no spelling at all.
//!
//! A tunnel that had such a name before the rule need not be renamed: [`ssh_safe`] says it cannot be a host name as
//! it is, so its generated config goes by `localhost:<number>` like any other older name (which is what connects).
//! [`ssh_safe`] says the same of the other numeric forms ssh rewrites (`1.2` → `1.0.0.2`, `0x1F` → `0.0.0.31`); an
//! address written in four parts (`10.0.0.5`) is left as it is by ssh, and stays a host name.

/// 最長 63 個字（DNS 標籤的長度）。/ At most 63 characters (a DNS label).
pub const MAX_LEN: usize = 63;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    TooLong,
    /// 不是字母或數字開頭（`-` 開頭會被 ssh 當成選項）。/ Doesn't start with a letter or digit.
    FirstChar,
    /// 有英數與 `. _ -` 以外的字（空白、`@`、`:`、`%`、中文…）。/ A character other than ASCII letters, digits, `. _ -`.
    Chars,
    /// 只有數字（`42`、`007`）：會被讀成通道的號碼。/ Digits alone (`42`, `007`): it would read as a tunnel's number.
    Digits,
}

impl NameProblem {
    pub fn code(self) -> &'static str {
        match self {
            NameProblem::Empty => "name_empty",
            NameProblem::TooLong => "name_too_long",
            NameProblem::FirstChar => "name_first_char",
            NameProblem::Chars => "name_chars",
            NameProblem::Digits => "name_digits",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            NameProblem::Empty => "This field is required.",
            NameProblem::TooLong => "Use at most 63 characters: the name becomes an SSH host name.",
            NameProblem::FirstChar => "Start with a letter or a digit: the name becomes an SSH host name.",
            NameProblem::Chars => "Use only letters, digits, '.', '_' and '-' (no spaces): the name becomes an SSH host name.",
            NameProblem::Digits => "Add a letter: a name of digits alone reads as a tunnel's number, and ssh takes it for an address.",
        }
    }
}

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// 名稱哪裡不行；`None` = 可以用。/ What is wrong with a name; `None` = fine.
pub fn problem(name: &str) -> Option<NameProblem> {
    let Some(first) = name.chars().next() else { return Some(NameProblem::Empty) };
    if !name.chars().all(allowed) {
        return Some(NameProblem::Chars);
    }
    if !first.is_ascii_alphanumeric() {
        return Some(NameProblem::FirstChar);
    }
    if name.len() > MAX_LEN {
        return Some(NameProblem::TooLong);
    }
    if digits_only(name) {
        return Some(NameProblem::Digits);
    }
    None
}

fn digits_only(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_digit())
}

/// 能不能直接當 ssh 的 `HostName`（舊的名稱可能不行：產生的 config 改用 `localhost:<號碼>`）：合規則，ssh 不會把它當成
/// 位址改寫（[`rewritten_as_an_address`]），而且不是閘道留給「照號碼找」的那幾個主機名稱（[`is_loopback`]：一台主機名稱
/// 就叫 `localhost` 的機器加入後就叫這個名字）。
/// Whether the name can be an ssh `HostName` as is (older names may not; the config then uses `localhost:<number>`):
/// it follows the rule, ssh would not rewrite it as an address ([`rewritten_as_an_address`]), and it is not one of
/// the host names the gateway keeps for "find it by its number" ([`is_loopback`]: a machine whose hostname is
/// `localhost` joins under that very name).
pub fn ssh_safe(name: &str) -> bool {
    problem(name).is_none() && !rewritten_as_an_address(name) && !is_loopback(name)
}

/// 閘道把這幾個主機名稱當成「照號碼（port）找通道」，不是通道的名稱：產生的 config 用 `localhost`。ssh 會把主機名稱轉成
/// 小寫，所以不分大小寫。/ The host names the gateway takes for "find the tunnel by its number (the port)", not for a
/// tunnel's name: the generated config's `localhost`. ssh lowercases a host name, so case is ignored.
pub fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "::1")
}

/// ssh 會把這個名稱當成 IPv4 位址、改寫成別的字再往下傳嗎？位址的寫法是 `inet_aton` 的：一到四段、用 `.` 分開，每段是十進位、
/// 八進位（`0` 開頭）或十六進位（`0x` 開頭）的數字，段數不到四段時最後一段補滿（`42` → `0.0.0.42`、`1.2` → `1.0.0.2`、
/// `0x1F` → `0.0.0.31`、`010` → `0.0.0.8`）。只有寫成標準四段（每段 0–255、沒有多餘的 0）的 ssh 才原樣留著。`0x` 後面
/// 沒有數字的那一段 macOS 當成 0（`0x.1` → `0.0.0.1`），Linux 不認；超出範圍的各系統也不一（macOS 留著 `300.1`、`08`，
/// 卻把 `4294967296` 變成 `0.0.0.0`）：這些一律當成會被改寫，改用號碼的 config 永遠連得上。
/// 純函式；下面測試裡的表是用 OpenSSH 10.3 量的（`ssh -o HostName=<名稱> -o ProxyCommand='echo %h'`）。
/// Would ssh take this name for an IPv4 address and hand on other text in its place? The forms are `inet_aton`'s: one
/// to four parts separated by `.`, each a number in decimal, octal (a leading `0`) or hex (a leading `0x`), the last
/// part filling what is missing (`42` → `0.0.0.42`, `1.2` → `1.0.0.2`, `0x1F` → `0.0.0.31`, `010` → `0.0.0.8`). Only
/// the canonical four parts (each 0–255, no extra zeros) are left as they are. A part that is `0x` with no digit is 0
/// on macOS (`0x.1` → `0.0.0.1`) and no number on Linux, and what is out of range differs too (macOS leaves `300.1`
/// and `08`, yet turns `4294967296` into `0.0.0.0`): all of these count as rewritten, since a config that goes by the
/// number always connects. Pure; the table in the test below was measured with OpenSSH 10.3 on macOS
/// (`ssh -o HostName=<name> -o ProxyCommand='echo %h'`).
pub fn rewritten_as_an_address(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    let number = |part: &str| {
        let hex = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X"));
        match hex {
            Some(digits) => digits.chars().all(|c| c.is_ascii_hexdigit()),
            None => !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()),
        }
    };
    let canonical = |part: &str| part.parse::<u8>().is_ok_and(|n| n.to_string() == part);
    (1..=4).contains(&parts.len()) && parts.iter().all(|part| number(part)) && !(parts.len() == 4 && parts.iter().all(|part| canonical(part)))
}

/// 把任意字串改成合規的名稱：不合的字（連續的算一個）換成 `-`，頭尾的 `- . _` 拿掉，截到 63 字；什麼都不剩 = `device`，
/// 只剩數字 = 前面加 `device-`（主機名稱就叫 `42` 的機器）。一鍵加入用它把裝置的主機名稱變成隧道名稱，網頁用同一個規則
/// 提供「改成 …」。
/// Turn any string into a valid name: runs of other characters become `-`, leading / trailing `- . _` go, cut to 63;
/// nothing left = `device`, digits alone = `device-` put in front (a machine whose hostname is `42`). The join uses it
/// on the device's hostname; the web offers the same suggestion.
pub fn suggest(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.trim().chars() {
        if allowed(c) {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let cut: String = trimmed.chars().take(MAX_LEN).collect();
    let cut = cut.trim_end_matches(|c: char| !c.is_ascii_alphanumeric()).to_string();
    if cut.is_empty() {
        "device".to_string()
    } else if digits_only(&cut) {
        format!("{PREFIX}{}", cut.chars().take(MAX_LEN.saturating_sub(PREFIX.len())).collect::<String>())
    } else {
        cut
    }
}

/// 只有數字的名稱前面加的字。/ What is put in front of a name of digits alone.
const PREFIX: &str = "device-";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_openssh_host_names() {
        for ok in ["box", "MyBox", "pi-4", "nas_01", "web.prod", "3d-printer", "a", &"x".repeat(63)] {
            assert_eq!(problem(ok), None, "{ok}");
            assert!(ssh_safe(ok));
        }
        // 只有數字：新名稱不收，也不能當主機名稱（ssh 會把它改寫成位址）。有一個別的字就不算。
        // Digits alone: refused as a new name, and no host name either (ssh rewrites it as an address). One other
        // character and it is not that.
        for digits in ["42", "0", "007", &"9".repeat(63)] {
            assert_eq!(problem(digits), Some(NameProblem::Digits), "{digits}");
            assert!(!ssh_safe(digits), "{digits}");
        }
        for ok in ["42a", "4-2", "4.2", "0x1F", "1e3"] {
            assert_eq!(problem(ok), None, "{ok}");
        }
        assert_eq!(problem(&"9".repeat(64)), Some(NameProblem::TooLong));
    }

    /// ssh 把哪些名稱改寫成位址：OpenSSH 10.3 量出來的（`%h` 拿到什麼）。改寫的不能直接當 `HostName`；沒改寫的、合規則的
    /// 可以。超出範圍的寫法各系統不一，一律算會被改寫。
    /// Which names ssh rewrites as an address, as measured with OpenSSH 10.3 (what `%h` gets). A rewritten one cannot
    /// be a `HostName` as it is; one that is left alone and follows the rule can. Out-of-range forms differ between
    /// systems and all count as rewritten.
    #[test]
    fn a_name_ssh_would_rewrite_as_an_address_is_no_host_name() {
        // (名稱, ssh 交給 `%h` 的字) / (the name, what ssh hands to `%h`)
        for (name, handed) in [
            ("42", "0.0.0.42"),
            ("0", "0.0.0.0"),
            ("007", "0.0.0.7"),
            ("010", "0.0.0.8"),
            ("256", "0.0.1.0"),
            ("4294967295", "255.255.255.255"),
            ("0x1F", "0.0.0.31"),
            ("0x1f.2", "31.0.0.2"),
            ("1.2", "1.0.0.2"),
            ("1.2.3", "1.2.0.3"),
            ("1.300", "1.0.1.44"),
            ("1.2.65535", "1.2.255.255"),
            ("01.2.3.4", "1.2.3.4"),
            ("0x.1", "0.0.0.1"),
            ("1.0x.2", "1.0.0.2"),
            ("0x.0x1F", "0.0.0.31"),
            // 沒改寫的。/ Left as they are.
            ("1.2.3.4", "1.2.3.4"),
            ("10.0.0.5", "10.0.0.5"),
            ("1.2.3.4.5", "1.2.3.4.5"),
            ("1e3", "1e3"),
            ("42a", "42a"),
            ("4-2", "4-2"),
            ("0xg", "0xg"),
            ("0x1f.box", "0x1f.box"),
            ("box", "box"),
        ] {
            assert_eq!(rewritten_as_an_address(name), name != handed, "{name} → {handed}");
            assert_eq!(ssh_safe(name), name == handed && problem(name).is_none(), "{name}");
        }
        // 量到的機器原樣留著（`4294967296` 則變成 `0.0.0.0`）、別的系統不一定的寫法：算會被改寫。
        // Forms the machine this was measured on left as they are (and `4294967296` became `0.0.0.0`), which is not
        // so everywhere: they count as rewritten.
        for name in ["08", "300.1", "1.2.70000", "4294967296", "0x", "1.0x"] {
            assert!(rewritten_as_an_address(name) && !ssh_safe(name), "{name}");
        }
        // 閘道留給「照號碼找」的主機名稱：一台叫 localhost 的機器加入後的名稱。/ The host names the gateway keeps for
        // "by its number": what a machine called localhost joins as.
        for name in ["localhost", "LocalHost", "127.0.0.1"] {
            assert!(is_loopback(name) && problem(name).is_none() && !ssh_safe(name), "{name}");
        }
        assert!(!is_loopback("localhost2") && ssh_safe("localhost2"));
        assert_eq!(problem(""), Some(NameProblem::Empty));
        assert_eq!(problem(&"x".repeat(64)), Some(NameProblem::TooLong));
        for first in ["-box", ".box", "_box"] {
            assert_eq!(problem(first), Some(NameProblem::FirstChar), "{first}");
        }
        // 空白、ssh_config 的樣式符號與記號、shell 字元、Telepy 自己的分隔、非 ASCII。
        // Whitespace, ssh_config pattern / token syntax, shell characters, Telepy's separators, non-ASCII.
        for bad in ["My Box", "a\tb", "box*", "box?", "!box", "a,b", "100%", "a#b", "a$b", "a;b", "a|b", "a'b", "a\"b", "a`b", "a(b)", "a{b}", "a<b>", "a&b", "a\\b", "pi@box", "box:22", "a/b", "客廳NAS", "café"] {
            assert_eq!(problem(bad), Some(NameProblem::Chars), "{bad}");
            assert!(!ssh_safe(bad), "{bad}");
        }
        let codes: Vec<_> = [NameProblem::Empty, NameProblem::TooLong, NameProblem::FirstChar, NameProblem::Chars, NameProblem::Digits].iter().map(|p| p.code()).collect();
        assert_eq!(codes, ["name_empty", "name_too_long", "name_first_char", "name_chars", "name_digits"]);
    }

    #[test]
    fn suggestions_are_always_valid() {
        assert_eq!(suggest("My Box!"), "My-Box");
        assert_eq!(suggest("  Nat's MacBook Pro  "), "Nat-s-MacBook-Pro");
        assert_eq!(suggest("--box--"), "box");
        assert_eq!(suggest("客廳 NAS"), "NAS");
        assert_eq!(suggest("客廳"), "device");
        assert_eq!(suggest("a   b"), "a-b");
        assert_eq!(suggest(&format!("{}-tail", "x".repeat(62))), "x".repeat(62));
        // 只剩數字的（主機名稱就叫 42 的機器）前面加 `device-`，還是不超過 63 字。
        // What is left as digits alone (a machine whose hostname is 42) gets `device-` in front, and still fits in 63.
        assert_eq!(suggest("42"), "device-42");
        assert_eq!(suggest("(007)"), "device-007");
        assert_eq!(suggest(&"7".repeat(80)), format!("device-{}", "7".repeat(56)));
        for raw in ["My Box!", "  ", "-", "x".repeat(200).as_str(), "a.b_c-d", "%%%", "我的 Mac (2)", "42", "0", " 12 34 ", "9".repeat(200).as_str()] {
            assert_eq!(problem(&suggest(raw)), None, "{raw:?} → {:?}", suggest(raw));
        }
    }
}
