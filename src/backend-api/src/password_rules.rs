//! 密碼規則（純函式）：每條設定密碼的路徑都走這裡（自己改、重設連結、臨時密碼、伺服器指令）。前端 `lib/passwordRules.ts`
//! 是同一套規則，兩邊共用 `tests/data/password_rules.json` 的案例。強度只是前端的提示，不是規則。
//! Password rules (pure): every path that sets a password goes through here (change, reset link, temporary password,
//! the server command). The frontend's `lib/passwordRules.ts` is the same rule set; both read the shared cases in
//! `tests/data/password_rules.json`. Strength is only a hint in the frontend, never a rule.

/// 最少幾個字元（Unicode scalar value，不是 byte）。/ Fewest characters (Unicode scalar values, not bytes).
pub const MIN_CHARS: usize = 8;
/// 最多幾個字元：PBKDF2 對長密碼也只雜湊一次 key，這裡只是擋掉離譜的請求。/ Most characters: bounds absurd requests.
pub const MAX_CHARS: usize = 1024;

/// 不符合哪一條（照這個順序檢查）。/ Which rule a password breaks, checked in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    TooShort,
    TooLong,
    SameAsUsername,
    Unchanged,
}

impl Problem {
    pub fn code(self) -> &'static str {
        match self {
            Problem::TooShort => "too_short",
            Problem::TooLong => "too_long",
            Problem::SameAsUsername => "same_as_username",
            Problem::Unchanged => "unchanged",
        }
    }

    pub fn message(self) -> String {
        match self {
            Problem::TooShort => format!("Use at least {MIN_CHARS} characters."),
            Problem::TooLong => format!("Use at most {MAX_CHARS} characters."),
            Problem::SameAsUsername => "The password can't be the account name.".into(),
            Problem::Unchanged => "Choose a password different from the current one.".into(),
        }
    }
}

/// `current` = 要被換掉的密碼（沒有就 None）。帳號名稱去掉前後空白、只忽略 ASCII 大小寫（前端也是）。
/// `current` is the password being replaced. The username is trimmed and compared ignoring ASCII case only (as the
/// frontend does), so `À` and `à` count as different on both sides.
pub fn problem(password: &str, username: &str, current: Option<&str>) -> Option<Problem> {
    let n = password.chars().count();
    if n < MIN_CHARS {
        return Some(Problem::TooShort);
    }
    if n > MAX_CHARS {
        return Some(Problem::TooLong);
    }
    if password.eq_ignore_ascii_case(username.trim()) {
        return Some(Problem::SameAsUsername);
    }
    if current == Some(password) {
        return Some(Problem::Unchanged);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_edges() {
        assert_eq!(problem("short", "bob", Some("short")), Some(Problem::TooShort));
        assert_eq!(problem("bobbybobby", "BobbyBobby", Some("bobbybobby")), Some(Problem::SameAsUsername));
        assert_eq!(problem("12345678", "alice", None), None);
        assert_eq!(problem(&"x".repeat(MAX_CHARS + 1), "alice", None), Some(Problem::TooLong));
        // 8 個表情符號 = 8 個字元（JS 的 .length 會是 16）。/ Eight emoji are eight characters.
        assert_eq!(problem("🔑🔑🔑🔑🔑🔑🔑🔑", "alice", None), None);
        assert_eq!(problem("ÀLICEALICE", "àlicealice", None), None);
    }
}
