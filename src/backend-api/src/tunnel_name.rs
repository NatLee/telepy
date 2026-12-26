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
//! 新的名稱也不能讀起來像位址（[`NameProblem::Address`]）：上面那些 ssh 會改寫的寫法從來連不上；標準四段的 ssh 雖然不改，
//! 但名稱會變成安裝者 ssh config 裡的 `Host`，叫 `10.0.0.5` 的通道裝進去之後，`ssh 10.0.0.5` 想連那台真的機器就會連到
//! 通道的裝置（`ssh -G` 實測）。既有的一樣不必改名，[`ssh_safe`] 對它們的判斷不變。
//!
//! **新名稱就是它的 `Host`。** 產生 config 時別名會再清一次（`scripts::sanitize_host_alias` 去掉頭尾的 `-`），所以
//! `github.com-` 這個名稱寫進 config 是 `Host github.com`：名稱過了檢查，別名卻是另一個字。新的名稱因此要以字母或數字
//! 結尾（[`NameProblem::LastChar`]），這樣清過的別名一定等於名稱，其他規則與管理員的名單（[`crate::tunnel_names_refused`]）
//! 看的才是會寫進去的字。`scripts::device_aliases` 之後還可能在外面加東西，那些不問名單：個人的前綴、好幾個帳號時的
//! `-<帳號>`、同一份 config 裡別名已經有人用時的 `-2`（通道剛好跟伺服器的別名同名，或兩個舊名稱清過之後一樣）。`localhost` 是 ssh 眼中的這台電腦、也是閘道留給「照號碼找」的字，新名稱不收
//! （[`NameProblem::Localhost`]）。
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
//!
//! A new name may not read as an address either ([`NameProblem::Address`]). The forms ssh rewrites never connected by
//! name. The canonical four parts are left alone by ssh, but a name becomes the `Host` of whoever installs the
//! config, so with a tunnel called `10.0.0.5` installed, `ssh 10.0.0.5` meant for that machine reaches the tunnel's
//! device (measured with `ssh -G`). One from before the rule need not be renamed, and [`ssh_safe`] says of it what it
//! said before.
//!
//! **A new name is its own `Host`.** The alias is cleaned once more when a config is generated
//! (`scripts::sanitize_host_alias` drops `-` at either end), so a tunnel called `github.com-` is written as
//! `Host github.com`: the name passed the checks and the alias is another word. A new name therefore ends with a
//! letter or a digit ([`NameProblem::LastChar`]), which makes the cleaned alias equal to the name, so the other rules
//! and the administrators' list ([`crate::tunnel_names_refused`]) look at the text that gets written. What
//! `scripts::device_aliases` may still put around it is not asked of the list: the person's own prefix, `-<account>`
//! for several accounts, and `-2` when the alias is already used in that config (a tunnel called exactly like the
//! server's alias, or two older names that clean to the same text). `localhost` is this
//! computer to ssh and the gateway's word for "find it by its number", so no new tunnel is called that
//! ([`NameProblem::Localhost`]).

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
    /// 讀起來像位址（`10.0.0.5`、`1.2`、`0x1F`）：ssh 把它當成位址。/ Reads as an address: ssh takes it for one.
    Address,
    /// 不是字母或數字結尾（`box-`）：寫進 ssh config 的別名會少掉結尾的字，變成另一個名稱。/ Doesn't end with a
    /// letter or digit (`box-`): the alias written into an ssh config loses the ending and is another name.
    LastChar,
    /// `localhost`：ssh 眼中的這台電腦，也是閘道「照號碼找」的字。/ `localhost`: this computer to ssh, and the
    /// gateway's word for "by its number".
    Localhost,
}

impl NameProblem {
    pub fn code(self) -> &'static str {
        match self {
            NameProblem::Empty => "name_empty",
            NameProblem::TooLong => "name_too_long",
            NameProblem::FirstChar => "name_first_char",
            NameProblem::Chars => "name_chars",
            NameProblem::Digits => "name_digits",
            NameProblem::Address => "name_address",
            NameProblem::LastChar => "name_last_char",
            NameProblem::Localhost => "name_localhost",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            NameProblem::Empty => "This field is required.",
            NameProblem::TooLong => "Use at most 63 characters: the name becomes an SSH host name.",
            NameProblem::FirstChar => "Start with a letter or a digit: the name becomes an SSH host name.",
            NameProblem::Chars => "Use only letters, digits, '.', '_' and '-' (no spaces): the name becomes an SSH host name.",
            NameProblem::Digits => "Add a letter: a name of digits alone reads as a tunnel's number, and ssh takes it for an address.",
            NameProblem::Address => "Put a word in front: this name looks like an IP address (like 10.0.0.5, 1.2 or 0x1F), and a command meant for that address would go to this tunnel.",
            NameProblem::LastChar => "End with a letter or a digit: the name becomes an SSH host name.",
            NameProblem::Localhost => "Pick another name: to ssh, localhost is the computer it runs on.",
        }
    }
}

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// 名稱哪裡不行；`None` = 可以用。先看樣子（[`shape`]）與結尾，再看它會不會被讀成別的東西：`localhost`、只有數字、
/// 像位址。/ What is wrong with a name; `None` = fine. Its shape first ([`shape`]) and its ending, then whether it
/// reads as something else: `localhost`, digits alone, an address.
pub fn problem(name: &str) -> Option<NameProblem> {
    if let Some(p) = shape(name) {
        return Some(p);
    }
    if !name.chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return Some(NameProblem::LastChar);
    }
    if name.eq_ignore_ascii_case("localhost") {
        return Some(NameProblem::Localhost);
    }
    if digits_only(name) {
        return Some(NameProblem::Digits);
    }
    if reads_as_an_address(name) {
        return Some(NameProblem::Address);
    }
    None
}

/// 名稱的樣子：有字、只有能用的字、字母或數字開頭、不超過長度。ssh 主機名稱最基本的條件，[`ssh_safe`] 也從這裡開始。
/// A name's shape: not empty, only the characters a name may have, a letter or digit first, within the length. What
/// any ssh host name needs, and where [`ssh_safe`] starts too.
fn shape(name: &str) -> Option<NameProblem> {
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
///
/// 這裡問的是「連不連得上」，不是「新名稱收不收」：標準四段的位址（`10.0.0.5`）新名稱不收（[`NameProblem::Address`]），
/// 但既有的照舊用名稱連。/ This asks "does it connect", not "may a new tunnel be called so": the canonical four parts
/// (`10.0.0.5`) are refused as a new name ([`NameProblem::Address`]), yet one that has the name goes on by it.
pub fn ssh_safe(name: &str) -> bool {
    shape(name).is_none() && !rewritten_as_an_address(name) && !is_loopback(name)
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
    let canonical = |part: &str| part.parse::<u8>().is_ok_and(|n| n.to_string() == part);
    let parts: Vec<&str> = name.split('.').collect();
    reads_as_an_address(name) && !(parts.len() == 4 && parts.iter().all(|part| canonical(part)))
}

/// 名稱讀起來是不是 IPv4 位址：`inet_aton` 讀得懂的任何寫法（一到四段，每段十進位或 `0x` 十六進位的數字），標準四段的也算。
/// 只有數字的也在裡面，[`problem`] 先給它自己的原因。/ Whether a name reads as an IPv4 address: any form `inet_aton`
/// reads (one to four parts, each a decimal or `0x` hex number), the canonical four parts included. Digits alone are
/// among them; [`problem`] gives those their own reason first.
pub fn reads_as_an_address(name: &str) -> bool {
    let number = |part: &str| {
        let hex = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X"));
        match hex {
            Some(digits) => digits.chars().all(|c| c.is_ascii_hexdigit()),
            None => !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()),
        }
    };
    let parts: Vec<&str> = name.split('.').collect();
    (1..=4).contains(&parts.len()) && parts.iter().all(|part| number(part))
}

/// 把任意字串改成合規的名稱：不合的字（連續的算一個）換成 `-`，頭尾的 `- . _` 拿掉，截到 63 字；什麼都不剩 = `device`，
/// 只剩數字、像位址的或 `localhost` = 前面加 `device-`（主機名稱就叫 `42` 或 `localhost` 的機器）。一鍵加入用它把裝置的主機名稱變成隧道名稱，網頁用同一個規則
/// 提供「改成 …」。
/// Turn any string into a valid name: runs of other characters become `-`, leading / trailing `- . _` go, cut to 63;
/// nothing left = `device`, digits alone, what reads as an address, or `localhost` = `device-` put in front (a
/// machine whose hostname is `42` or `localhost`). The join uses it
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
    } else if reads_as_an_address(&cut) || cut.eq_ignore_ascii_case("localhost") {
        // 截短後結尾可能剩 `.`：再修一次。/ The cut may end in a `.`: trim once more.
        let kept: String = cut.chars().take(MAX_LEN.saturating_sub(PREFIX.len())).collect();
        format!("{PREFIX}{}", kept.trim_end_matches(|c: char| !c.is_ascii_alphanumeric()))
    } else {
        cut
    }
}

/// 只有數字、像位址或叫 `localhost` 的名稱前面加的字。/ What is put in front of a name of digits alone, one that reads
/// as an address, or `localhost`.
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
        for ok in ["42a", "4-2", "1e3", "v1.2", "1.2.3.4.5", "0xg", "10.0.0.5a", "ten.0.0.5"] {
            assert_eq!(problem(ok), None, "{ok}");
        }
        // 讀起來像位址的：ssh 會改寫的寫法，與標準四段的。/ What reads as an address: the forms ssh rewrites and the
        // canonical four parts.
        for address in ["4.2", "0x1F", "0X1f", "1.2.3", "10.0.0.5", "192.168.1.1", "255.255.255.255", "01.2.3.4", "0x.1", "300.1", "1.2.3.999"] {
            assert_eq!(problem(address), Some(NameProblem::Address), "{address}");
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
            // 連不連得上只看 ssh 有沒有改寫：標準四段的新名稱不收，既有的照樣用名稱連。/ Whether it connects is only
            // whether ssh rewrites it: the canonical four parts are refused as a new name and still connect by name.
            assert_eq!(ssh_safe(name), name == handed, "{name}");
            assert_eq!(problem(name).is_none(), name == handed && !reads_as_an_address(name), "{name}");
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
            assert!(is_loopback(name) && !ssh_safe(name), "{name}");
        }
        // 新名稱兩個都不收：`localhost` 有自己的原因，`127.0.0.1` 讀起來是位址。/ Neither is given to a new tunnel:
        // `localhost` for its own reason, `127.0.0.1` because it reads as an address.
        for name in ["localhost", "LocalHost", "LOCALHOST"] {
            assert_eq!(problem(name), Some(NameProblem::Localhost), "{name}");
        }
        assert_eq!(problem("127.0.0.1"), Some(NameProblem::Address));
        assert_eq!(problem("localhost2"), None);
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
        let codes: Vec<_> = [NameProblem::Empty, NameProblem::TooLong, NameProblem::FirstChar, NameProblem::Chars, NameProblem::Digits, NameProblem::Address, NameProblem::LastChar, NameProblem::Localhost].iter().map(|p| p.code()).collect();
        assert_eq!(codes, ["name_empty", "name_too_long", "name_first_char", "name_chars", "name_digits", "name_address", "name_last_char", "name_localhost"]);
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
        // 像位址的也是（主機名稱被設成 IP 的機器）。/ And what reads as an address (a machine whose hostname is an IP).
        assert_eq!(suggest("10.0.0.5"), "device-10.0.0.5");
        assert_eq!(suggest("0x1F"), "device-0x1F");
        assert_eq!(suggest("localhost"), "device-localhost");
        assert_eq!(suggest("LocalHost."), "device-LocalHost");
        assert_eq!(suggest(&format!("{}.1", "1".repeat(61))), format!("device-{}", "1".repeat(56)));
        for raw in ["My Box!", "  ", "-", "x".repeat(200).as_str(), "a.b_c-d", "%%%", "我的 Mac (2)", "42", "0", " 12 34 ", "9".repeat(200).as_str(), "1.2", "10.0.0.5", "0x.1", "192.168.001.001", "localhost", "box-", "github.com-.", "10.0.0.5-"] {
            assert_eq!(problem(&suggest(raw)), None, "{raw:?} → {:?}", suggest(raw));
        }
    }

    /// 新名稱寫進 ssh config 的別名就是它自己：`sanitize_host_alias` 會去掉頭尾的 `-`，所以結尾不是字母或數字的名稱
    /// （過得了其他檢查、別名卻是 `github.com`）新名稱不收；既有的照舊連得上。
    /// A new name is its own alias in an ssh config: `sanitize_host_alias` drops `-` at either end, so a name that
    /// does not end with a letter or digit (it passes the other checks and its alias is `github.com`) is refused as a
    /// new name; one that has such a name still connects.
    #[test]
    fn a_new_name_is_the_alias_an_ssh_config_gets() {
        for (name, alias) in [("github.com-", "github.com"), ("10.0.0.5-", "10.0.0.5"), ("localhost-", "localhost"), ("42-", "42"), ("box--", "box")] {
            assert_eq!(crate::scripts::sanitize_host_alias(name), alias, "{name}");
            assert_eq!(problem(name), Some(NameProblem::LastChar), "{name}");
            assert!(ssh_safe(name), "{name}: one that has the name goes on by it");
        }
        for name in ["box.", "box_", "a-", "x.-_"] {
            assert_eq!(problem(name), Some(NameProblem::LastChar), "{name}");
        }
        // 過得了規則的名稱：別名一字不差，`suggest` 也不動它。/ A name the rule takes: the alias is the same text, and
        // `suggest` leaves it alone.
        for name in ["box", "MyBox", "pi-4", "nas_01", "web.prod", "3d-printer", "a", "a.b_c-d", "v1.2", "42a", "x-1", &"x".repeat(63)] {
            assert_eq!(problem(name), None, "{name}");
            assert_eq!(crate::scripts::sanitize_host_alias(name), name, "{name}");
            assert_eq!(suggest(name), name, "{name}");
        }
    }
}
