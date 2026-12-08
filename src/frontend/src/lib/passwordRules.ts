/**
 * 密碼規則（後端 `src/backend-api/src/password_rules.rs` 的同一份；`passwordRules.test.ts` 讀同一個案例檔
 * `src/backend-api/tests/data/password_rules.json`）。每個設密碼的地方都用它：首次設定、自己改、重設連結頁、
 * 管理員的臨時密碼。字數算的是字元（code point），不是 UTF-16 的 `.length`；跟帳號名稱比較時只忽略 ASCII 大小寫。
 * 強度（`passwordStrength`）只是提示，不是規則。
 * Password rules (the same as the backend's `password_rules.rs`; the test reads the shared cases file). Every place
 * that sets a password uses them: first run, change your own, the reset-link page, an admin's temporary password.
 * Length counts characters (code points), never UTF-16 `.length`; the username comparison ignores ASCII case only.
 * Strength (`passwordStrength`) is a hint, never a rule.
 */
import type { TranslationKey } from "../locales/en.ts";

/** 最少幾個字元。/ Fewest characters. */
export const MIN_PASSWORD_LENGTH = 8;
/** 最多幾個字元。/ Most characters. */
export const MAX_PASSWORD_LENGTH = 1024;

export type PasswordProblem = "too_short" | "too_long" | "same_as_username" | "unchanged";

/** 每個問題對應的說明（表單下方、後端 `password_rule` 錯誤的 `rule`）。/ Text for each problem (form, server `rule`). */
export const PASSWORD_PROBLEM_KEY: Record<PasswordProblem, TranslationKey> = {
    too_short: "password.problem.too_short",
    too_long: "password.problem.too_long",
    same_as_username: "password.problem.same_as_username",
    unchanged: "password.problem.unchanged",
};

/** 字元數（code point；一個表情符號 = 1）。/ Characters (code points; one emoji = 1). */
export function charCount(s: string): number {
    return [...s].length;
}

/** 只把 A–Z 變小寫（跟 Rust 的 eq_ignore_ascii_case 一樣，`À` 不動）。/ Lower-cases A–Z only, like Rust's eq_ignore_ascii_case. */
function foldAscii(s: string): string {
    return s.replace(/[A-Z]/g, (c) => String.fromCharCode(c.charCodeAt(0) + 32));
}

/** 去掉前後的空白（Unicode White_Space，同 Rust 的 `str::trim`）。/ Trims Unicode White_Space, like Rust's `str::trim`. */
export function trimLikeRust(s: string): string {
    return s.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
}

/** 跟帳號名稱一樣（去掉前後空白、忽略 ASCII 大小寫）。/ Equal to the username (trimmed, ASCII case ignored). */
export function sameAsUsername(password: string, username: string): boolean {
    return foldAscii(password) === foldAscii(trimLikeRust(username));
}

/**
 * 不符合哪一條；`null` = 可以用。順序同後端：太短、太長、跟帳號名稱一樣、跟要換掉的密碼一樣。
 * Which rule the password breaks, `null` = fine. The backend's order: too short, too long, the username, unchanged.
 */
export function passwordProblem(password: string, username: string, current?: string | null): PasswordProblem | null {
    const n = charCount(password);
    if (n < MIN_PASSWORD_LENGTH) return "too_short";
    if (n > MAX_PASSWORD_LENGTH) return "too_long";
    if (sameAsUsername(password, username)) return "same_as_username";
    if (current != null && password === current) return "unchanged";
    return null;
}

/** 表單上的規則清單：每一條各自的狀態（`passwordProblem` 只回第一個）。/ Each rule on its own, for the form's list. */
export interface PasswordChecks {
    /** `ok`、太短或太長。/ ok, too short or too long. */
    length: "ok" | "short" | "long";
    notUsername: boolean;
    /** 跟目前的密碼不同（沒有目前的密碼時一律 true）。/ Different from the current one (true when there is none). */
    changed: boolean;
}

export function passwordChecks(password: string, username: string, current?: string | null): PasswordChecks {
    const n = charCount(password);
    return {
        length: n < MIN_PASSWORD_LENGTH ? "short" : n > MAX_PASSWORD_LENGTH ? "long" : "ok",
        notUsername: password.length > 0 && !sameAsUsername(password, username),
        changed: current == null || (password.length > 0 && password !== current),
    };
}

/**
 * 密碼強度 0–3（0 = 空）：長度為主，字元種類（小寫 / 大寫 / 數字 / 符號）為輔；夠長的通關密語也算強。
 * Password strength 0–3 (0 = empty): length first, character classes second; a long passphrase counts as strong.
 */
export function passwordStrength(password: string): 0 | 1 | 2 | 3 {
    if (!password) return 0;
    const n = charCount(password);
    if (n < MIN_PASSWORD_LENGTH) return 1;
    const classes = [/[a-z]/, /[A-Z]/, /\d/, /[^A-Za-z0-9]/].filter((re) => re.test(password)).length;
    if (n >= 20 || (n >= 12 && classes >= 3)) return 3;
    if (n >= 16 || classes >= 2) return 2;
    return 1;
}

/** 產生密碼用的字母：去掉容易看錯的 0 O o 1 l I。/ The generator's alphabet, without the look-alikes 0 O o 1 l I. */
export const GENERATED_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";

/**
 * 產生一個臨時密碼：16 個隨機字元（crypto.getRandomValues，拒絕取樣沒有偏差），四個一組用 `-` 隔開，好念也好抄。
 * 一定符合規則（跟帳號名稱一樣就重抽）。
 * A temporary password: 16 random characters (crypto.getRandomValues, rejection sampling, no bias) in groups of four
 * joined by `-`, easy to read out or copy. Always passes the rules (drawn again if it equals the username).
 */
export function generatePassword(username = ""): string {
    const size = GENERATED_ALPHABET.length;
    // 256 以下 size 的最大倍數：超過的位元組丟掉，每個字母機率一樣。/ Bytes above the largest multiple are dropped.
    const limit = 256 - (256 % size);
    for (;;) {
        const chars: string[] = [];
        while (chars.length < 16) {
            const bytes = new Uint8Array(32);
            globalThis.crypto.getRandomValues(bytes);
            for (const b of bytes) {
                if (b < limit && chars.length < 16) chars.push(GENERATED_ALPHABET[b % size]);
            }
        }
        const password = [0, 4, 8, 12].map((i) => chars.slice(i, i + 4).join("")).join("-");
        if (passwordProblem(password, username) === null) return password;
    }
}
