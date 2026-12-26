/**
 * 隧道名稱的規則（後端 `src/backend-api/src/tunnel_name.rs` 的同一份，`tunnelName.test.ts` 會讀 Rust 檔比對）：名稱會變成 ssh 的
 * 主機名稱（產生的 ssh config 是 `HostName <名稱>`），所以照 OpenSSH 的規矩——空白在 ssh_config 裡分隔好幾個別名、在命令列
 * 會被 OpenSSH 9.6 起直接拒絕；`* ? ! ,` 是樣式符號、`%` 會被當成 `%h` 展開、`#` 是註解；`@` `:` 是 Telepy 自己的
 * `<隧道>@<帳號>`、`<隧道>:<路徑>`。所以只收英數與 `. _ -`，字母或數字開頭，最多 63 字。ssh 連線時主機名稱一律轉成
 * 小寫，所以只差大小寫的名稱算同一個。新的名稱還不能只有數字：ssh 把它當成位址（`HostName 42` 傳下去已經是 `0.0.0.42`），
 * 指令裡數字又是通道的號碼（`telepy rm 42`），叫 `42` 的通道會跟 42 號通道分不清。規則之前就有的純數字名稱不必改名：
 * 後端產生的 SSH 設定替它改用連接埠，這裡的 `sshSafeName` 不替它提示改名。新的名稱也不能讀起來像位址（`10.0.0.5`、
 * `1.2`、`0x1F`）：名稱會變成安裝者 ssh 設定裡的 `Host`，`ssh 10.0.0.5` 想連那台真的機器時就會連到通道。既有的一樣不提示。
 * Tunnel name rules (the same as the backend's `tunnel_name.rs`; the test reads the Rust file): the name becomes an
 * ssh host name, so it follows OpenSSH — ASCII letters, digits, `.`, `_`, `-`, starting with a letter or digit, at
 * most 63 characters, and unique ignoring case because ssh lowercases host names when it connects. A new name may
 * also not be digits alone: ssh takes it for an address (`HostName 42` is handed on as `0.0.0.42`), and in a command
 * a number is a tunnel's number (`telepy rm 42`), so a tunnel called `42` could not be told from tunnel 42. One from
 * before the rule need not be renamed: the backend writes its SSH config by the port, and `sshSafeName` here does
 * not ask for a rename. A new name may not read as an address either (`10.0.0.5`, `1.2`, `0x1F`): a name becomes
 * the `Host` in the ssh config of whoever installs it, so `ssh 10.0.0.5` meant for that machine would reach the
 * tunnel. One from before the rule is left alone in the same way.
 *
 * 新名稱還要以字母或數字結尾（產生 ssh 設定時別名結尾的 `-` 會被去掉，`github.com-` 就變成 `Host github.com`），也不能叫
 * `localhost`。管理員另外有一份名單（網站設定，`lib/tunnelNamesRefused.ts`）：那份只有伺服器知道，被它擋下時伺服器回
 * `name_refused` 或 `REFUSED_MESSAGE` 開頭的那句，`serverNameErrorKey` 把它換成使用者的語言。
 * A new name also ends with a letter or a digit (a trailing `-` is dropped from the alias when an ssh config is
 * generated, so `github.com-` would be `Host github.com`), and is not `localhost`. The administrators keep a list
 * besides (a site setting, `lib/tunnelNamesRefused.ts`): only the server knows it, and when it refuses a name the
 * server answers `name_refused` or the sentence that starts with `REFUSED_MESSAGE`, which `serverNameErrorKey` turns
 * into the person's language.
 */
import type { TranslationKey } from "../locales/en.ts";

export const TUNNEL_NAME_MAX = 63;

export type TunnelNameProblem = "name_empty" | "name_too_long" | "name_first_char" | "name_chars" | "name_digits" | "name_address" | "name_last_char" | "name_localhost";

export const NAME_PROBLEM_KEY: Record<TunnelNameProblem, TranslationKey> = {
    name_empty: "tunnelName.err.empty",
    name_too_long: "tunnelName.err.tooLong",
    name_first_char: "tunnelName.err.firstChar",
    name_chars: "tunnelName.err.chars",
    name_digits: "tunnelName.err.digits",
    name_address: "tunnelName.err.address",
    name_last_char: "tunnelName.err.lastChar",
    name_localhost: "tunnelName.err.localhost",
};

/** 管理員的名單擋下名稱時，伺服器訊息的開頭（後端 `tunnel_names_refused::MESSAGE`，測試比對）。/ How the server's message starts when the administrators' list refuses a name (the backend's `MESSAGE`; held by the test). */
export const REFUSED_MESSAGE = "This server does not give this name to tunnels";
/** 精靈的檢查回的代碼（後端 `tunnel_names_refused::CODE`）。/ The code the wizard's check answers with. */
export const REFUSED_CODE = "name_refused";

/**
 * 伺服器對名稱的拒絕（代碼或訊息）如果是管理員的名單，回要顯示的那句的 key；其他的回 `null`（照原本的方式處理）。
 * The key of the text to show when the server's refusal of a name (a code or a message) is the administrators' list;
 * `null` for anything else (handled as before).
 */
export function serverNameErrorKey(codeOrMessage: string | null | undefined): TranslationKey | null {
    if (!codeOrMessage) return null;
    return codeOrMessage === REFUSED_CODE || codeOrMessage.startsWith(REFUSED_MESSAGE) ? "tunnelName.err.refused" : null;
}

const allowed = (c: string) => /^[A-Za-z0-9._-]$/.test(c);
const alnum = (c: string) => /^[A-Za-z0-9]$/.test(c);
const digitsOnly = (name: string) => /^[0-9]+$/.test(name);
/**
 * 讀起來像 IPv4 位址（同後端 `reads_as_an_address`）：一到四段、用 `.` 分開，每段是十進位或 `0x` 十六進位的數字；標準
 * 四段的（`10.0.0.5`）也算。只有數字的也在裡面，`tunnelNameProblem` 先給它自己的原因。
 * Reads as an IPv4 address (the backend's `reads_as_an_address`): one to four parts separated by `.`, each a decimal
 * or `0x` hex number, the canonical four parts (`10.0.0.5`) included. Digits alone are among them and get their own
 * reason first.
 */
export function readsAsAnAddress(name: string): boolean {
    const parts = name.split(".");
    return parts.length >= 1 && parts.length <= 4 && parts.every((part) => /^(0[xX][0-9A-Fa-f]*|[0-9]+)$/.test(part));
}
/** 只有數字或像位址的名稱前面加的字（同後端 `PREFIX`）。/ What is put in front of such a name (the backend's `PREFIX`). */
const DIGITS_PREFIX = "device-";

/** 名稱哪裡不行；`null` = 可以用。順序同後端：先看字元、再看開頭、長度、結尾，然後是不是 `localhost`、只有數字、像不像位址。/ What is wrong; `null` = fine. */
export function tunnelNameProblem(name: string): TunnelNameProblem | null {
    const chars = Array.from(name);
    if (chars.length === 0) return "name_empty";
    if (!chars.every(allowed)) return "name_chars";
    if (!alnum(chars[0])) return "name_first_char";
    if (name.length > TUNNEL_NAME_MAX) return "name_too_long";
    if (!alnum(chars[chars.length - 1])) return "name_last_char";
    if (name.toLowerCase() === "localhost") return "name_localhost";
    if (digitsOnly(name)) return "name_digits";
    if (readsAsAnAddress(name)) return "name_address";
    return null;
}

/**
 * 要不要提示擁有者改名（清單的「待確認」、設定頁的提示）：名稱裡有 ssh 主機名稱不能有的字才提示。只有數字的名稱其實也
 * 不能直接當主機名稱（後端的 `ssh_safe` 會替它改用連接埠），但擁有者決定既有的不提示，所以這裡算它可以。像位址的
 * 名稱、不是字母或數字結尾的、叫 `localhost` 的也一樣：既有的不提示。
 * Whether the owner is left alone about the name (the list's "to check", the settings' callout): only a name with
 * characters an ssh host name can't have is flagged. A name of digits alone can't be a host name as it is either
 * (the backend's `ssh_safe` writes its config by the port), but the owner decided that one from before the rule is
 * not asked to be renamed, so it passes here. The same goes for one that reads as an address, one that does not
 * end with a letter or digit, and `localhost`.
 */
export function sshSafeName(name: string): boolean {
    const problem = tunnelNameProblem(name);
    return problem === null || !["name_empty", "name_too_long", "name_first_char", "name_chars"].includes(problem);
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
 * 什麼都不剩 = `device`，只剩數字或像位址的 = 前面加 `device-`。/ A valid name from anything (same as the backend's `suggest`).
 */
export function suggestTunnelName(raw: string): string {
    let out = "";
    for (const c of Array.from(raw.trim())) {
        if (allowed(c)) out += c;
        else if (!out.endsWith("-")) out += "-";
    }
    const trimmed = out.replace(/^[^A-Za-z0-9]+|[^A-Za-z0-9]+$/g, "");
    const cut = trimmed.slice(0, TUNNEL_NAME_MAX).replace(/[^A-Za-z0-9]+$/, "");
    if (readsAsAnAddress(cut) || cut.toLowerCase() === "localhost") return DIGITS_PREFIX + cut.slice(0, TUNNEL_NAME_MAX - DIGITS_PREFIX.length).replace(/[^A-Za-z0-9]+$/, "");
    return cut || "device";
}
