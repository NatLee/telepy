/**
 * 隧道名稱的規則（後端 `src/backend-api/src/tunnel_name.rs` 的同一份，`tunnelName.test.ts` 會讀 Rust 檔比對）：名稱會變成 ssh 的
 * 主機名稱（產生的 ssh config 是 `HostName <名稱>`），所以照 OpenSSH 的規矩——空白在 ssh_config 裡分隔好幾個別名、在命令列
 * 會被 OpenSSH 9.6 起直接拒絕；`* ? ! ,` 是樣式符號、`%` 會被當成 `%h` 展開、`#` 是註解；`@` `:` 是 Telepy 自己的
 * `<隧道>@<帳號>`、`<隧道>:<路徑>`。所以只收英數與 `. _ -`，字母或數字開頭，最多 63 字。ssh 連線時主機名稱一律轉成
 * 小寫，所以只差大小寫的名稱算同一個。新的名稱還不能只有數字：ssh 把它當成位址（`HostName 42` 傳下去已經是 `0.0.0.42`），
 * 指令裡數字又是通道的號碼（`telepy rm 42`），叫 `42` 的通道會跟 42 號通道分不清。規則之前就有的純數字名稱不必改名：
 * 後端產生的 SSH 設定替它改用連接埠，這裡的 `sshSafeName` 不替它提示改名。
 * Tunnel name rules (the same as the backend's `tunnel_name.rs`; the test reads the Rust file): the name becomes an
 * ssh host name, so it follows OpenSSH — ASCII letters, digits, `.`, `_`, `-`, starting with a letter or digit, at
 * most 63 characters, and unique ignoring case because ssh lowercases host names when it connects. A new name may
 * also not be digits alone: ssh takes it for an address (`HostName 42` is handed on as `0.0.0.42`), and in a command
 * a number is a tunnel's number (`telepy rm 42`), so a tunnel called `42` could not be told from tunnel 42. One from
 * before the rule need not be renamed: the backend writes its SSH config by the port, and `sshSafeName` here does
 * not ask for a rename.
 */
import type { TranslationKey } from "../locales/en.ts";

export const TUNNEL_NAME_MAX = 63;

export type TunnelNameProblem = "name_empty" | "name_too_long" | "name_first_char" | "name_chars" | "name_digits";

export const NAME_PROBLEM_KEY: Record<TunnelNameProblem, TranslationKey> = {
    name_empty: "tunnelName.err.empty",
    name_too_long: "tunnelName.err.tooLong",
    name_first_char: "tunnelName.err.firstChar",
    name_chars: "tunnelName.err.chars",
    name_digits: "tunnelName.err.digits",
};

const allowed = (c: string) => /^[A-Za-z0-9._-]$/.test(c);
const alnum = (c: string) => /^[A-Za-z0-9]$/.test(c);
const digitsOnly = (name: string) => /^[0-9]+$/.test(name);
/** 只有數字的名稱前面加的字（同後端 `PREFIX`）。/ What is put in front of a name of digits alone (the backend's `PREFIX`). */
const DIGITS_PREFIX = "device-";

/** 名稱哪裡不行；`null` = 可以用。順序同後端：先看字元、再看開頭、長度，最後是不是只有數字。/ What is wrong; `null` = fine. */
export function tunnelNameProblem(name: string): TunnelNameProblem | null {
    const chars = Array.from(name);
    if (chars.length === 0) return "name_empty";
    if (!chars.every(allowed)) return "name_chars";
    if (!alnum(chars[0])) return "name_first_char";
    if (name.length > TUNNEL_NAME_MAX) return "name_too_long";
    if (digitsOnly(name)) return "name_digits";
    return null;
}

/**
 * 要不要提示擁有者改名（清單的「待確認」、設定頁的提示）：名稱裡有 ssh 主機名稱不能有的字才提示。只有數字的名稱其實也
 * 不能直接當主機名稱（後端的 `ssh_safe` 會替它改用連接埠），但擁有者決定既有的不提示，所以這裡算它可以。
 * Whether the owner is left alone about the name (the list's "to check", the settings' callout): only a name with
 * characters an ssh host name can't have is flagged. A name of digits alone can't be a host name as it is either
 * (the backend's `ssh_safe` writes its config by the port), but the owner decided that one from before the rule is
 * not asked to be renamed, so it passes here.
 */
export function sshSafeName(name: string): boolean {
    const problem = tunnelNameProblem(name);
    return problem === null || problem === "name_digits";
}

/**
 * 名稱裡不能用的字（不重複，照出現順序），給錯誤訊息列出來；空白顯示成「空白」由呼叫的人處理。
 * The characters that are not allowed (distinct, in order) for the error message.
 */
export function badChars(name: string): string[] {
    const out: string[] = [];
    for (const c of Array.from(name)) if (!allowed(c) && !out.includes(c)) out.push(c);
    return out;
}

/**
 * 改成合規的名稱（同後端 `tunnel_name::suggest`）：不合的字（連續的算一個）換成 `-`，頭尾的 `- . _` 拿掉，截到 63 字；
 * 什麼都不剩 = `device`，只剩數字 = 前面加 `device-`。/ A valid name from anything (same as the backend's `suggest`).
 */
export function suggestTunnelName(raw: string): string {
    let out = "";
    for (const c of Array.from(raw.trim())) {
        if (allowed(c)) out += c;
        else if (!out.endsWith("-")) out += "-";
    }
    const trimmed = out.replace(/^[^A-Za-z0-9]+|[^A-Za-z0-9]+$/g, "");
    const cut = trimmed.slice(0, TUNNEL_NAME_MAX).replace(/[^A-Za-z0-9]+$/, "");
    if (digitsOnly(cut)) return DIGITS_PREFIX + cut.slice(0, TUNNEL_NAME_MAX - DIGITS_PREFIX.length);
    return cut || "device";
}
