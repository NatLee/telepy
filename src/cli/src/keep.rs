//! `telepy ssh` 離開之後，已登入的那條連線留幾分鐘給下一次用：這裡是不碰系統的規則（留不留、留多久、叫什麼名字、群組變了沒、
//! 那一行怎麼說）。真的去開、去問、去收的在 `cmd/ssh_keep.rs`。
//! After `telepy ssh` is left, its signed-in connection stays for some minutes for the next one. Here are the rules that
//! touch nothing: whether to keep one, for how long, under which name, whether the groups changed, what the line says.
//! Starting, asking and ending one is `cmd/ssh_keep.rs`.

use std::path::Path;
use std::time::Duration;

use crate::ui;

/// 用它的視窗關掉之後留多久。/ How long after the window on it closed.
pub const DEFAULT: Duration = Duration::from_secs(300);
/// 最多留多久（`TELEPY_SSH_KEEP` 再大也是這麼多）。/ The most (`TELEPY_SSH_KEEP` may ask for more and gets this).
const MOST_MINUTES: u64 = 1440;
/// 背景登入不成之後，這麼久不再試。/ After a background sign-in that failed, not tried again for this long.
pub const NOT_AGAIN: Duration = Duration::from_secs(3600);
/// 沒回答的兩次隔不到這麼久，才算「接連兩次」：留著的最多留幾分鐘，慢的裝置會在這之內再遇到；電腦睡過的不會這麼密。
/// Two times without an answer count as "in a row" only this close together: a kept one lasts minutes, so a slow device
/// meets it again within that, and a computer that slept does not do so this often.
pub const TWICE: Duration = Duration::from_secs(600);
/// 留著的那條多久沒回答就不用它。/ A kept one that has not answered for this long is not used.
pub const ANSWER: Duration = Duration::from_secs(2);
/// 背景登入最多等多久。/ The longest a background sign-in is waited for.
pub const START: Duration = Duration::from_secs(15);
/// 搶先問到的回答，過了這麼久就再問一次：中間可能在等人回答問題，線可能已經斷了。/ An answer asked ahead is asked again once it is this old: a person may have been answering a question meanwhile, and the line may be gone.
pub const FRESH: Duration = Duration::from_secs(5);

/// `TELEPY_SSH_KEEP`：分鐘數，`0` = 不留。沒設、空的、看不懂的都是預設：打錯字不該變成「不留」或「留一整天」。
/// `TELEPY_SSH_KEEP`: minutes, `0` = keep none. Unset, empty or unreadable is the default: a typo should mean neither
/// "none" nor "all day".
pub fn keep_for(env: Option<&str>) -> Option<Duration> {
    match env.map(str::trim).filter(|v| !v.is_empty()).map(str::parse::<u64>) {
        Some(Ok(0)) => None,
        Some(Ok(minutes)) => Some(Duration::from_secs(minutes.min(MOST_MINUTES).saturating_mul(60))),
        Some(Err(_)) | None => Some(DEFAULT),
    }
}

/// 這一次 `telepy ssh` 是怎麼叫的、連到哪裡。/ How this `telepy ssh` was called, and where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    /// 要進去打字的（沒有指令、沒有 `-N`）。/ A shell (no command, no `-N`).
    pub shell: bool,
    /// 輸入、輸出、錯誤都是終端機。/ Input, output and errors are all terminals.
    pub terminals: bool,
    /// `-L` / `-R` / `-D`。
    pub forwards: bool,
    /// `--ssh-opt`：那些選項是給這一次的，留著的那條不會有。/ `--ssh-opt`: those are for this run, and a kept one would not have them.
    pub extra: bool,
    /// 金鑰的路徑是從現在這個資料夾算的（`-i ./key`）：背景那條不在這個資料夾裡，換個資料夾又是另一把。/ A key path that starts from the folder we are in (`-i ./key`): the background one is not in that folder, and from another folder it is another key.
    pub relative_key: bool,
    pub no_check: bool,
    /// 用的是這台電腦上存的登入（不是這次才給的 token）。/ The sign-in stored on this computer (not a token given for this run).
    pub stored: bool,
    /// 通道每次都要再驗證一次。/ The tunnel asks for verification every time.
    pub step_up: bool,
    /// 有一把要碰一下才能用的金鑰（`sk-…`）：背景那條沒有人看得到「請碰一下」。/ A key that has to be touched (`sk-…`): nobody would see the background one ask for it.
    pub touch_key: bool,
    /// 放連線的資料夾是執行的這個人的。/ The folder the connection lives in belongs to whoever runs this.
    pub ours: bool,
}

/// 這一次可以留、可以用留著的嗎。/ Whether this run may keep one, and use a kept one.
pub fn may_keep(a: &Asked) -> bool {
    a.shell && a.terminals && a.stored && a.ours && !(a.forwards || a.extra || a.relative_key || a.no_check || a.step_up || a.touch_key)
}

/// 連線的名字：決定它是哪一條的都算進去，任何一樣變了就是另一條。/ The connection's name: all that decides which one it is goes in, and a change in any of it makes it another.
pub fn name(parts: &[&str]) -> String {
    let all = crate::update::sha256_hex(parts.join("\n").as_bytes());
    format!("k-{}", all.get(..16).unwrap_or(&all))
}

/// 這個名字是 [`name`] 取的嗎（收掉全部的時候認）。/ Whether [`name`] made this one (how ending all of them tells).
pub fn is_name(file: &str) -> bool {
    file.strip_prefix("k-").is_some_and(|hex| hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Unix socket 的路徑最長 104 個位元組（macOS；Linux 108），ssh 建的時候先在後面加 17 個字，再留結尾的 0。
/// A Unix socket's path is 104 bytes at most (macOS; 108 on Linux); ssh adds 17 characters while it makes one, and the
/// closing NUL takes one more.
const PATH_MOST: usize = 104 - 17 - 1;

/// ssh 拿這個路徑當連線的位置行不行：從根目錄寫起（背景那條不在我們的資料夾裡）、夠短，而且沒有 ssh 會展開的字（`%h`、`${HOME}`）。
/// Whether ssh can have this path for the connection: written from the root (the background one is not in our folder),
/// short enough, and without what ssh would expand (`%h`, `${HOME}`).
pub fn fits(path: &Path) -> bool {
    path.is_absolute() && path.to_str().is_some_and(|p| p.len() <= PATH_MOST && !p.contains(['%', '$']))
}

/// 留著的那條連線上的群組，跟現在重新登入會拿到的比。/ The groups on the kept connection against what signing in now would give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Groups {
    Same,
    /// 多了或少了：要重新登入才會生效。/ One more or one less: only a new sign-in has them.
    Changed,
    /// 裝置答的看不懂（沒有 `id`、不認得這個帳號名字）。/ What the device answered can't be read (no `id`, a name it doesn't know).
    Unknown,
}

/// `id -G; id -G <帳號>` 的回答：第一行是這條連線的，第二行是現在登入會拿到的；順序不算。
/// The answer of `id -G; id -G <account>`: the first line is this connection's, the second what a sign-in now would get; order doesn't count.
pub fn groups(answer: &str) -> Groups {
    let line = |l: &str| l.split_whitespace().map(str::parse::<u64>).collect::<Result<std::collections::BTreeSet<_>, _>>().ok().filter(|ids| !ids.is_empty());
    let mut lines = answer.lines().map(str::trim).filter(|l| !l.is_empty());
    match (lines.next().and_then(line), lines.next().and_then(line), lines.next()) {
        (Some(held), Some(now), None) if held == now => Groups::Same,
        (Some(_), Some(_), None) => Groups::Changed,
        _ => Groups::Unknown,
    }
}

/// 帳號名字可以原樣放進那一句指令嗎：只有字母、數字、`.`、`_`、`-`，而且不是 `-` 開頭（那會是 `id` 的選項）。
/// Whether an account name can go into that command as it is: letters, digits, `.`, `_`, `-` only, and no `-` first (an option of `id`).
pub fn plain_account(account: &str) -> bool {
    !account.is_empty() && !account.starts_with('-') && account.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 這一行公鑰是要碰一下的那種嗎（`sk-ssh-ed25519@openssh.com …`）。/ Whether this public key line is one of the kind to be touched.
pub fn touch(line: &str) -> bool {
    line.trim_start().starts_with("sk-")
}

/// 留著的那條是多久以前登入的、群組比得出來嗎。/ How long ago the kept one signed in, and whether its groups could be compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub seconds_ago: u64,
    pub groups_known: bool,
}

/// 交給 ssh 之前留在畫面上的那一行。沿用的說出來；群組比不出來的，多說怎麼重新登入。
/// The line left on screen before ssh takes over. A kept one is said; where the groups could not be compared, so is how to sign in again.
pub fn line(tunnel: &str, account: &str, kept: Option<Kept>) -> String {
    let Some(kept) = kept else { return tr!("Connecting to {tunnel} as {account}") };
    let ago = ui::relative(i64::try_from(kept.seconds_ago).map_or(i64::MIN, |s| s.saturating_neg()));
    if kept.groups_known {
        tr!("Connecting to {tunnel} as {account} (signed in {ago})")
    } else {
        tr!("Connecting to {tunnel} as {account} (signed in {ago}; --new signs in again)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_it_is_kept() {
        for (env, want) in [(None, Some(300)), (Some(""), Some(300)), (Some(" "), Some(300)), (Some("x"), Some(300)), (Some("-1"), Some(300)), (Some("0"), None), (Some("1"), Some(60)), (Some(" 15 "), Some(900)), (Some("99999"), Some(86_400))] {
            assert_eq!(keep_for(env), want.map(Duration::from_secs), "{env:?}");
        }
    }

    #[test]
    fn only_a_plain_shell_of_a_stored_sign_in_keeps_one() {
        let good = Asked { shell: true, terminals: true, forwards: false, extra: false, relative_key: false, no_check: false, stored: true, step_up: false, touch_key: false, ours: true };
        assert!(may_keep(&good));
        for (what, other) in [
            ("a command", Asked { shell: false, ..good }),
            ("a pipe", Asked { terminals: false, ..good }),
            ("a forward", Asked { forwards: true, ..good }),
            ("--ssh-opt", Asked { extra: true, ..good }),
            ("-i ./key", Asked { relative_key: true, ..good }),
            ("--no-check", Asked { no_check: true, ..good }),
            ("a token of this run", Asked { stored: false, ..good }),
            ("step-up", Asked { step_up: true, ..good }),
            ("a key to touch", Asked { touch_key: true, ..good }),
            ("somebody else's folder", Asked { ours: false, ..good }),
        ] {
            assert!(!may_keep(&other), "{what}");
        }
    }

    #[test]
    fn a_name_is_all_that_decides_it() {
        let a = name(&["conf", "text", "hosts", "c1", "2.51.0"]);
        assert!(is_name(&a) && a.len() == 18, "{a}");
        assert_eq!(a, name(&["conf", "text", "hosts", "c1", "2.51.0"]));
        for other in [["conf2", "text", "hosts", "c1", "2.51.0"], ["conf", "text2", "hosts", "c1", "2.51.0"], ["conf", "text", "hosts2", "c1", "2.51.0"], ["conf", "text", "hosts", "c2", "2.51.0"], ["conf", "text", "hosts", "c1", "2.52.0"]] {
            assert_ne!(a, name(&other), "{other:?}");
        }
        // 兩樣接起來一樣的不算同一條。/ Two parts that read the same when joined are not the same one.
        assert_ne!(name(&["ab", "c"]), name(&["a", "bc"]));
        for other in ["k-0123", "k-0123456789abcdeg", "k-0123456789abcdef.log", "x-0123456789abcdef", "box-pi-12345678.conf"] {
            assert!(!is_name(other), "{other}");
        }
    }

    #[test]
    fn a_path_ssh_can_have() {
        let of = |len: usize| format!("/{}", "a".repeat(len.saturating_sub(1)));
        for (path, want) in [(of(86), true), (of(87), false), ("/home/me/.ssh/telepy/k-0123456789abcdef".into(), true), ("/home/50%/k-1".into(), false), ("/home/$me/k-1".into(), false), ("ssh/k-0123456789abcdef".into(), false), ("./k-1".into(), false)] {
            assert_eq!(fits(Path::new(&path)), want, "{path}");
        }
    }

    #[test]
    fn groups_are_compared_as_sets() {
        for (answer, want) in [
            ("1000 27\n27 1000\n", Groups::Same),
            ("1000\n1000\n", Groups::Same),
            ("  20 12 61 \r\n61 20 12\r\n", Groups::Same),
            ("1000\n1000 998\n", Groups::Changed),
            ("1000 998\n1000\n", Groups::Changed),
            ("1000\nid: unknown user x\n", Groups::Unknown),
            ("", Groups::Unknown),
            ("1000\n", Groups::Unknown),
            ("1000\n1000\n1000\n", Groups::Unknown),
            ("sh: id: not found\nsh: id: not found\n", Groups::Unknown),
            ("\n\n", Groups::Unknown),
        ] {
            assert_eq!(groups(answer), want, "{answer:?}");
        }
    }

    #[test]
    fn names_and_keys_that_are_told_apart() {
        for (account, want) in [("pi", true), ("nat.lee_2-x", true), ("", false), ("-n", false), ("a b", false), ("a;b", false), ("$(x)", false), ("使用者", false)] {
            assert_eq!(plain_account(account), want, "{account:?}");
        }
        assert!(touch("sk-ssh-ed25519@openssh.com AAAA me") && touch(" sk-ecdsa-sha2-nistp256@openssh.com AAAA") && !touch("ssh-ed25519 AAAA sk-me"));
    }

    #[test]
    fn the_line_says_a_kept_one() {
        let _said = crate::lang::Speaking::now(crate::lang::Lang::En);
        assert_eq!(line("box", "pi", None), "Connecting to box as pi");
        assert_eq!(line("box", "pi", Some(Kept { seconds_ago: 5, groups_known: true })), "Connecting to box as pi (signed in just now)");
        assert_eq!(line("box", "pi", Some(Kept { seconds_ago: 130, groups_known: true })), "Connecting to box as pi (signed in 2 minutes ago)");
        assert_eq!(line("box", "pi", Some(Kept { seconds_ago: 130, groups_known: false })), "Connecting to box as pi (signed in 2 minutes ago; --new signs in again)");
        assert!(line("box", "pi", Some(Kept { seconds_ago: u64::MAX, groups_known: true })).ends_with("ago)"));
        let _said = crate::lang::Speaking::now(crate::lang::Lang::ZhTw);
        assert_eq!(line("box", "pi", Some(Kept { seconds_ago: 130, groups_known: true })), "正在以 pi 連到 box（沿用 2 分鐘前的登入）");
    }
}
