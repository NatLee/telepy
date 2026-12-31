/**
 * 分段上傳的純函式（無 I/O）：每段多大、哪些失敗值得重送、等多久、伺服器的回答代表什麼，以及拖進來 / 選進來的
 * 資料夾變成哪些目標路徑。`uploadParts.test.ts` 有測試；送出在 `uploadXhr.ts`。
 *
 * 為什麼分段：一個大檔一個請求時，前面的代理會擋（Cloudflare 一個請求最多 100 MB；Nginx 先收完整個檔案才轉給
 * Telepy，再等裝置寫完，常常超過它的逾時），而且進度只代表「代理收到了」。分段後每段 8 MiB 一個請求，進度 =
 * 裝置真的收到了，斷掉只重送那一段。
 *
 * Pure helpers for uploading in parts: the part size, which failures are worth resending and after how long, what
 * the server's answer means, and the target paths for dropped / picked folders. One request per 8 MiB part keeps
 * big files clear of proxies' body limits and timeouts, makes the progress mean "on the device", and a failure
 * resends only that part.
 */

/** 一段多大（後端最多收 32 MiB）。/ Bytes per part (the backend accepts up to 32 MiB). */
export const PART_SIZE = 8 * 1024 * 1024;
/** 一段最多重送幾次。/ Resends per part at most. */
export const MAX_RETRIES = 5;
const DELAYS = [1000, 2000, 4000, 8000, 15000];

/** 新的上傳 id（後端要 8–64 個英數字）。/ A fresh upload id (8–64 letters or digits). */
export function newUploadId(random: (n: number) => Uint8Array = (n) => crypto.getRandomValues(new Uint8Array(n))): string {
    const abc = "abcdefghijklmnopqrstuvwxyz0123456789";
    return Array.from(random(16), (b) => abc[b % abc.length]).join("");
}

/**
 * 這次失敗要不要重送、等多久（毫秒）；null = 不重送。`status` 0 = 連線斷了 / 沒有回應。
 * 502 / 504 / 520–524 是前面的代理放棄了，429 / 503 是太忙，都值得再試一次。但 `code` = `device_not_answering`（504：
 * 裝置在期限內沒回答開 session 的請求）不重送：重送只會把一次等待變成好幾次，直接把訊息給人看。`stranded`（502：原檔
 * 沒能放回去）也不重送：重送會成功，就沒人知道原檔留在另一個名字上了。
 * Whether (and after how long) to resend after a failure; null = don't. 0 = the connection dropped. A
 * `device_not_answering` 504 (the device did not answer the session open in time) is never resent: that only
 * multiplies the wait; the message is shown instead. Nor is `stranded` (502, the original could not be put back):
 * resending would succeed and nobody would learn that the original is left under another name.
 */
export function retryDelay(status: number, attempt: number, code?: string | null): number | null {
    if (attempt >= MAX_RETRIES || code === "device_not_answering" || code === "stranded") return null;
    const transient = status === 0 || status === 408 || status === 429 || status === 502 || status === 503 || status === 504 || (status >= 520 && status <= 524);
    return transient ? DELAYS[Math.min(attempt, DELAYS.length - 1)] : null;
}

export interface PartQuery {
    path: string;
    upload: string;
    offset: number;
    total: number;
    overwrite: boolean;
    parents: boolean;
    retry: boolean;
}

export function partQuery(q: PartQuery): string {
    const p = new URLSearchParams({ path: q.path, upload: q.upload, offset: String(q.offset), total: String(q.total) });
    if (q.overwrite) p.set("overwrite", "1");
    if (q.parents) p.set("parents", "1");
    if (q.retry) p.set("retry", "1");
    return p.toString();
}

export type PartOutcome =
    | { kind: "next"; offset: number }
    | { kind: "done"; path: string | null }
    | { kind: "restart" }
    /** 裝置上的暫存檔跟本機檔案對不上（被動過、或本機是另一個檔案）：從頭開新的上傳。/ Start a fresh upload. */
    | { kind: "fresh" }
    /** `kept` = 同名衝突，傳好的部分留在裝置上等使用者決定要不要取代。/ `kept` = a name clash; the upload waits. */
    | { kind: "fail"; code: string | null; error: string | null; kept?: boolean; path?: string };

interface PartBody {
    received?: number;
    done?: boolean;
    path?: string;
    code?: string;
    error?: string;
    kept?: boolean;
}

/**
 * 伺服器回答一段之後下一步：200 = 下一段（或完成）；409 `upload_offset` = 從裝置上有的地方接著傳；
 * 409 `upload_gone` = 裝置上的暫存檔不見了，從頭來；其他 = 失敗（`code` 給翻譯）。
 * What to do after a part's answer: the next offset, done, start over, or fail.
 */
export function partOutcome(status: number, body: unknown): PartOutcome {
    const b = (body && typeof body === "object" ? body : {}) as PartBody;
    if (status >= 200 && status < 300) {
        if (b.done) return { kind: "done", path: typeof b.path === "string" ? b.path : null };
        if (typeof b.received === "number") return { kind: "next", offset: b.received };
    }
    if (status === 409 && b.code === "upload_offset" && typeof b.received === "number") return { kind: "next", offset: b.received };
    if (status === 409 && b.code === "upload_gone") return { kind: "restart" };
    if (status === 409 && b.code === "upload_mismatch") return { kind: "fresh" };
    const fail = { kind: "fail" as const, code: typeof b.code === "string" ? b.code : null, error: typeof b.error === "string" ? b.error : null };
    return { ...fail, ...(b.kept && { kept: true }), ...(typeof b.path === "string" && { path: b.path }) };
}

// ---------------------------------------------------------------- resuming

/** 比一段大的檔案先問伺服器能不能續傳（只有一段的檔案沒什麼好續）。/ Files above one part ask whether to resume. */
export function resumable(size: number): boolean {
    return size > PART_SIZE;
}

/** 續傳要的本機檔案身分：名字 + 大小 + 修改時間。/ The local file's identity for resuming. */
export function localIdentity(file: { name: string; lastModified: number }): { name: string; modified: number } {
    return { name: file.name, modified: Math.trunc(file.lastModified) };
}

export interface UnfinishedUpload {
    upload: string;
    name: string;
    target: string;
    part_name: string;
    total: number;
    received: number;
    /** 開始時已經說好要取代同名的檔案。/ Replacing the file of that name was agreed to when it began. */
    overwrite: boolean;
    by: string | null;
    mine: boolean;
    updated_at: string;
    active: boolean;
    removed_in: number;
    local_name: string | null;
    local_modified: number | null;
    can_discard: boolean;
}

/** 選回來的檔案是不是當初那一個（名字、大小、修改時間都一樣）。/ Whether a picked file is the one that was being uploaded. */
export function sameLocalFile(file: { name: string; size: number; lastModified: number }, u: Pick<UnfinishedUpload, "local_name" | "local_modified" | "total">): boolean {
    return u.local_name === file.name && u.total === file.size && u.local_modified === Math.trunc(file.lastModified);
}

/** 列表裡藏起帳上有的暫存檔（顯示成「未完成的上傳」）；不在帳上的照樣列出來。
 * Hide part files the ledger knows (they show as unfinished uploads); unknown ones stay listed. */
export function hideKnownParts<T extends { name: string }>(items: readonly T[], unfinished: readonly Pick<UnfinishedUpload, "part_name">[]): T[] {
    if (!unfinished.length) return [...items];
    const known = new Set(unfinished.map((u) => u.part_name));
    return items.filter((i) => !known.has(i.name));
}

/** 還要多久會被清掉（小時，至少 1）。/ Hours until the cleanup removes it (at least 1). */
export function hoursLeft(removedInSecs: number): number {
    return Math.max(1, Math.ceil(removedInSecs / 3600));
}

/** 一段的範圍 [start, end)。空檔案也有一段（0, 0）。/ The byte range of the part starting at `offset`. */
export function partRange(offset: number, size: number, partSize = PART_SIZE): [number, number] {
    return [offset, Math.min(size, offset + partSize)];
}

// ---------------------------------------------------------------- folders

/** 拖進來 / 選進來的一個檔案與它的相對路徑（`/` 分隔）。/ A local file and its relative path. */
export interface LocalItem {
    file: File;
    rel: string;
}

/** 相對路徑整理成安全的樣子：`/` 分隔、去掉 `.`、`..`、空段與開頭的 `/`。/ A safe relative path. */
export function safeRel(rel: string): string {
    return rel
        .split(/[\\/]+/)
        .filter((p) => p.length > 0 && p !== "." && p !== "..")
        .join("/");
}

/** 最上層的名字（`photos/a.jpg` → `photos`）。/ The top-level name of a relative path. */
export function topName(rel: string): string {
    return safeRel(rel).split("/")[0] ?? "";
}

/**
 * 跟這個資料夾裡已有的東西撞名的：同名檔案（會被取代）與同名資料夾（傳進去，裡面同名的檔案會被取代）。
 * What clashes with the listing: same-name files (replaced) and same-name folders (uploaded into).
 */
/** Rust 的 `str::trim`：Unicode 的 White_Space（JS 的 `trim` 不含 U+0085，卻含 U+FEFF）。/ Rust's `str::trim`:
 * Unicode White_Space (JS's `trim` leaves U+0085 and takes U+FEFF). */
export function rustTrim(s: string): string {
    return s.replace(/^[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+|[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/g, "");
}

export function windowsNameKey(name: string): string {
    return [...name.replace(/[. ]+$/, "")].map(ntfsUpper).join("");
}

/**
 * NTFS 的大寫（後端 `ntfs_upper` 的同一套）：一對一的大寫；變成兩個字的保持原樣，帶下標 iota 的希臘字母除外
 * （`ᾀ` → `ᾈ`）。/ NTFS upper case (the backend's `ntfs_upper`): one character for one; one that would become two stays,
 * except Greek letters with ypogegrammeni (`ᾀ` → `ᾈ`).
 */
function ntfsUpper(c: string): string {
    const up = c.toUpperCase();
    if ([...up].length === 1) return up;
    const n = c.codePointAt(0) ?? 0;
    const step = (n >= 0x1f80 && n <= 0x1f87) || (n >= 0x1f90 && n <= 0x1f97) || (n >= 0x1fa0 && n <= 0x1fa7) ? 8 : n === 0x1fb3 || n === 0x1fc3 || n === 0x1ff3 ? 9 : 0;
    return step ? String.fromCodePoint(n + step) : c;
}

type Entry = { name: string; dir: boolean };

/** 要上傳的這一個會碰到那裡的哪一個：檔案對檔案，或進到同名的資料夾裡。/ What is already there that an upload meets: a file for a file, or the folder it goes into. */
function meets(existing: Entry[], ignoreCase: boolean): (rel: string) => Entry | undefined {
    // Windows 的資料夾不分大小寫、名字結尾的點與空白不算：`b.txt.` 會蓋掉 `B.txt`，列出的是裝置上那個名字（後端
    // `windows_name_key` 的同一套：一對一的大寫，`ß` 不會變成 `SS`）。/ Windows folders ignore case and trailing dots
    // and spaces: `b.txt.` replaces `B.txt`, and the name listed is the one on the device (the backend's
    // `windows_name_key`: one-to-one upper case, `ß` never becomes `SS`).
    // 裝置上的名字照它本來的寫法；要上傳的名字後端存檔時會去掉頭尾的空白（Rust 的 `trim`）。/ Names on the device as
    // they are; names to upload lose leading and trailing whitespace when the backend saves them (Rust's `trim`).
    const key = (n: string) => (ignoreCase ? windowsNameKey(n) : n);
    const byName = new Map(existing.map((e) => [key(e.name), e]));
    return (rel) => {
        const clean = safeRel(rel);
        const found = byName.get(key(rustTrim(topName(clean))));
        // 檔案 ↔ 資料夾撞名不算：上傳時會說「那是一個資料夾 / 不是資料夾」。/ File vs folder clashes fail on their own.
        return found?.dir === clean.includes("/") ? found : undefined;
    };
}

export function uploadClashes(rels: string[], existing: Entry[], ignoreCase = false): { files: string[]; folders: string[] } {
    const met = rels.map(meets(existing, ignoreCase)).filter((e) => e !== undefined);
    const names = (dir: boolean) => [...new Set(met.filter((e) => e.dir === dir).map((e) => e.name))].sort();
    return { files: names(false), folders: names(true) };
}

/**
 * 同意取代的只有問的時候說出名字的那些（檔案，或整個資料夾裡的）。一起上傳的別個，之後才有人放了同名的檔案，就不能不說一聲蓋掉。
 * Agreeing to replace covers what the question named (a file, or what goes into a folder). Another one of the same upload
 * whose name somebody takes later is not written over without a word.
 */
export function mayReplace(agreed: { files: string[]; folders: string[] }, ignoreCase = false): (rel: string) => boolean {
    const met = meets([...agreed.files.map((name) => ({ name, dir: false })), ...agreed.folders.map((name) => ({ name, dir: true }))], ignoreCase);
    return (rel) => met(rel) !== undefined;
}

/**
 * 按「繼續」之前要問能不能取代的檔案：開始時說好要取代的就不再問；沒說過、而同名的檔案現在在那裡，就問（不問就送，傳完
 * 才會停在「檔名已存在」）。/ The files "Continue" asks about first: none when replacing was agreed to at the beginning;
 * otherwise the file of that name that is there by now (unasked, the upload would stop at "already exists" once sent).
 */
export function continueAsks(u: Pick<UnfinishedUpload, "name" | "overwrite">, existing: { name: string; dir: boolean }[], ignoreCase = false): string[] {
    return u.overwrite ? [] : uploadClashes([u.name], existing, ignoreCase).files;
}

/** 空資料夾要先建（上層在前，去掉重複）。/ Empty folders to create, parents first. */
export function foldersToCreate(emptyDirs: string[]): string[] {
    const all = new Set<string>();
    for (const d of emptyDirs) {
        const parts = safeRel(d).split("/").filter(Boolean);
        for (let i = 1; i <= parts.length; i++) all.add(parts.slice(0, i).join("/"));
    }
    return [...all].sort((a, b) => a.split("/").length - b.split("/").length || a.localeCompare(b));
}
