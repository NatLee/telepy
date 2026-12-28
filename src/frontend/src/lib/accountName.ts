/**
 * 裝置帳號（target username）名稱的規則（後端 `src/backend-api/src/account_name.rs` 的同一份；`accountName.test.ts` 讀同一個
 * 案例檔 `src/backend-api/tests/data/account_names.json`）。名稱會被寫進別人筆電的 ssh config（`User <名稱>`）與裝置上的
 * 服務檔，所以照 OpenSSH 自己對使用者名稱的檢查（`ssh.c` `valid_ruser`）：不能以 `-` 開頭、空白後面不能接 `-`、不能有
 * 控制字元（換行會變成 ssh config 的新一行）、不能有 `' \` " ; & < > | ( ) { }`、不能以 `\` 結尾；Telepy 另外擋 `%`
 * （ssh config 的記號）與一般空白以外的空白 / 看不見的字元。Windows 的 `John Doe`、`網域\帳號`、`帳號@網域`、中文名稱都可以。
 * Device account name rules (the same as the backend's `account_name.rs`; the test reads the shared cases file). The
 * name is written into other people's ssh config (`User <name>`) and the device's service file, so it follows
 * OpenSSH's own user name check (`valid_ruser`), plus `%` and whitespace / invisible characters other than a plain
 * space. Windows names (`John Doe`, `DOMAIN\user`, `user@domain`, non-ASCII) are fine.
 */
import type { TranslationKey } from "../locales/en.ts";

export const ACCOUNT_NAME_MAX = 128;

/** 不能出現的可見字元（OpenSSH 的清單加 `%`）。/ The visible characters that are refused (OpenSSH's list plus `%`). */
export const ACCOUNT_NAME_FORBIDDEN = "'`\";&<>|(){}%";

export type AccountNameProblem = "account_empty" | "account_too_long" | "account_control" | "account_chars" | "account_dash" | "account_backslash";

export const ACCOUNT_PROBLEM_KEY: Record<AccountNameProblem, TranslationKey> = {
    account_empty: "accountName.err.empty",
    account_too_long: "accountName.err.tooLong",
    account_control: "accountName.err.control",
    account_chars: "accountName.err.chars",
    account_dash: "accountName.err.dash",
    account_backslash: "accountName.err.backslash",
};

// 控制字元、一般空白以外的空白、行 / 段分隔、雙向控制、零寬字元與韓文填充字（同 Rust 的 is_control / is_whitespace / invisible）。
// Control characters, whitespace other than a plain space, line / paragraph separators, bidi controls, zero-width and the
// Hangul fillers.
const CONTROL = /[\p{Cc}\p{Zl}\p{Zp}\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF\u115F\u1160\u3164\uFFA0]|(?! )\p{Zs}/u;

/** 名稱哪裡不行；`null` = 可以用。呼叫的人先 `trim()`。順序同後端。/ What is wrong; `null` = fine. Callers trim first. */
export function accountNameProblem(name: string): AccountNameProblem | null {
    if (name.length === 0) return "account_empty";
    if (CONTROL.test(name)) return "account_control";
    if (Array.from(name).some((c) => ACCOUNT_NAME_FORBIDDEN.includes(c))) return "account_chars";
    if (name.startsWith("-") || name.includes(" -")) return "account_dash";
    if (name.endsWith("\\")) return "account_backslash";
    if (Array.from(name).length > ACCOUNT_NAME_MAX) return "account_too_long";
    return null;
}

/** 能不能寫進產生的 ssh config（舊的名稱可能不行：後端就不替那個帳號產生區塊）。/ Whether a config stanza is generated for it. */
export function accountNameUsable(name: string): boolean {
    return accountNameProblem(name) === null && name === name.trim();
}

/** 名稱裡不能用的可見字元（不重複，照出現順序），給錯誤訊息列出來。/ The refused visible characters, distinct, in order. */
export function badAccountChars(name: string): string[] {
    const out: string[] = [];
    for (const c of Array.from(name)) if (ACCOUNT_NAME_FORBIDDEN.includes(c) && !out.includes(c)) out.push(c);
    return out;
}
