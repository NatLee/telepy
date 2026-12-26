/**
 * 不給通道用的名稱：網站設定 `tunnel_names_refused` 的名單（後端 `src/backend-api/src/tunnel_names_refused.rs` 的同一份，
 * 測試會讀 Rust 檔比對）。一筆是一個名稱，`*` 代表任意一段字（可以是空的、也會跨過 `.`）；比對整個名稱、不分大小寫。
 * 存的樣子是逗號接起來的一行小寫字。管理員的面板用這裡整理輸入、試一個名稱；真正擋名稱的是後端。
 *
 * Names no tunnel is given: the list of the site setting `tunnel_names_refused` (the same as the backend's
 * `tunnel_names_refused.rs`; the test reads the Rust file). An entry is a name where `*` stands for any run of
 * characters (an empty one too, and across `.`); the whole name is compared, ignoring case. Stored as one line of
 * lower-case entries joined by commas. The administrators' panel tidies what is typed and tries a name with this;
 * what refuses a name is the backend.
 */
import { tunnelNameProblem, type TunnelNameProblem } from "./tunnelName.ts";

/** 整份名單存起來最多幾個字。/ The stored list's length limit. */
export const REFUSED_MAX = 2000;
/** 一筆最多幾個字。/ One entry's limit. */
export const REFUSED_ENTRY_MAX = 80;
/** 伺服器一開始的名單（面板的「放回一開始的名單」）。/ What a server starts with (the panel's "put the starting list back"). */
export const REFUSED_DEFAULT = ["github.com", "gitlab.com", "bitbucket.org"];

export type EntryProblem = "chars" | "everything" | "tooLong";

/** 一段字拆成一筆一筆：逗號、分號、空白、換行都是分隔。/ A text as its entries: commas, semicolons, spaces and line breaks all separate. */
export function splitEntries(text: string): string[] {
    return text.split(/[\s,;]+/).filter(Boolean);
}

/** 存的字串 → 一筆一筆。/ The stored text → its entries. */
export function parseStored(text: string): string[] {
    return splitEntries(text);
}

/**
 * 打的或貼上的一段字放回輸入框時的樣子：每筆之間一個空白。單行的輸入框會把換行直接拿掉，兩筆就黏成一筆了
 * （`nas.home` 換行 `bad@host` → `nas.homebad@host`）。
 * What typed or pasted text looks like when it goes back into the input: one space between entries. A single-line
 * input drops line breaks, which would glue two entries into one (`nas.home`, line break, `bad@host` →
 * `nas.homebad@host`).
 */
export function draftText(text: string): string {
    return splitEntries(text).join(" ");
}

/** 存的樣子。/ The stored form. */
export function joinEntries(list: string[]): string {
    return list.join(",");
}

export function storedLength(list: string[]): number {
    return joinEntries(list).length;
}

/** 一筆整理成存的樣子：小寫、連續的 `*` 收成一個；不行就說原因。/ One entry in its stored form: lower case, a run of `*` made one; or why not. */
export function tidyEntry(raw: string): { entry: string } | { problem: EntryProblem } {
    // 先看字、再轉小寫：有些不是 ASCII 的字轉小寫會變成 ASCII（`K`，克耳文符號 → `k`），後端不收，這裡也不能收。
    // The characters are checked before lower-casing: some non-ASCII ones lower-case into ASCII (`K`, the Kelvin
    // sign, becomes `k`); the backend refuses them, so this does too.
    if (!/^[A-Za-z0-9._*-]+$/.test(raw.trim())) return { problem: "chars" };
    const entry = raw.trim().toLowerCase().replace(/\*+/g, "*");
    if (/^\*+$/.test(entry)) return { problem: "everything" };
    if (entry.length > REFUSED_ENTRY_MAX) return { problem: "tooLong" };
    return { entry };
}

export interface AddResult {
    /** 加完之後的名單；有任何一筆不行、或加了會太長，就是原本的名單（整批不加）。/ The list afterwards; the list as it was when any entry is bad or the result would be too long (nothing of the batch is added). */
    list: string[];
    added: string[];
    rejected: { value: string; reason: EntryProblem }[];
    duplicates: string[];
    /** 加了會超過長度。/ Adding would pass the length limit. */
    full: boolean;
}

/**
 * 把打的或貼上的一串（逗號、分號、空白、換行分開）加進名單。整批一起：有一筆不行就一筆都不加，把不行的列出來讓人改
 * （只加好的那幾筆，人很容易以為全部都加了）。已經在名單上的不算錯。
 * Add what was typed or pasted (separated by commas, semicolons, spaces or line breaks). All or nothing: one bad
 * entry and none is added, with the bad ones named so they can be fixed (adding only the good ones looks like all
 * went in). One already on the list is no error.
 */
export function addEntries(list: string[], raw: string): AddResult {
    const added: string[] = [];
    const rejected: AddResult["rejected"] = [];
    const duplicates: string[] = [];
    // 邊讀邊算存起來的長度，太長就不再往下比（貼上一大段時不必每一筆都跟每一筆比過）。/ The stored length is counted
    // while reading, and past the limit nothing more is compared (a huge paste is not compared entry by entry).
    const seen = new Set(list);
    let length = storedLength(list);
    let full = false;
    for (const part of splitEntries(raw)) {
        const r = tidyEntry(part);
        if ("problem" in r) rejected.push({ value: part, reason: r.problem });
        else if (seen.has(r.entry)) duplicates.push(r.entry);
        else if (!full) {
            length += r.entry.length + (seen.size > 0 ? 1 : 0);
            if (length > REFUSED_MAX) {
                full = true;
                continue;
            }
            seen.add(r.entry);
            added.push(r.entry);
        }
    }
    if (rejected.length > 0 || full) return { list, added: [], rejected, duplicates, full: rejected.length === 0 && full };
    return { list: [...list, ...added], added, rejected, duplicates, full: false };
}

/** `*` = 任意一段字（可以是空的），其餘的字要一樣；比對整個名稱。兩邊都是小寫。/ `*` = any run (an empty one too); the whole name; both in lower case. */
function matches(pattern: string, name: string): boolean {
    let [i, j] = [0, 0];
    let star: [number, number] | null = null;
    while (j < name.length) {
        if (pattern[i] === "*") {
            star = [i, j];
            i += 1;
        } else if (i < pattern.length && pattern[i] === name[j]) {
            i += 1;
            j += 1;
        } else if (star) {
            star = [star[0], star[1] + 1];
            i = star[0] + 1;
            j = star[1];
        } else {
            return false;
        }
    }
    return /^\**$/.test(pattern.slice(i));
}

/** 這個名稱被名單的哪一筆擋下；`null` = 沒被擋。/ The entry that refuses this name; `null` = none does. */
export function refusedBy(list: string[], name: string): string | null {
    const lower = name.toLowerCase();
    return list.find((entry) => matches(entry.toLowerCase(), lower)) ?? null;
}

/**
 * 面板的「試一個名稱」：規則先說（那不是名單的事），再來是名單的哪一筆；都沒有 = 規則與名單都不擋（名稱有沒有被用掉
 * 這裡不知道）。/ The panel's "try a name": the rule speaks first (that is not the list's doing), then which entry of
 * the list; neither = not refused by the rule or the list (whether the name is taken is not known here).
 */
export type NameCheck = { kind: "rule"; problem: TunnelNameProblem } | { kind: "listed"; entry: string } | { kind: "passes" };

export function checkName(list: string[], name: string): NameCheck {
    const problem = tunnelNameProblem(name);
    if (problem) return { kind: "rule", problem };
    const entry = refusedBy(list, name);
    return entry ? { kind: "listed", entry } : { kind: "passes" };
}
