/**
 * 金鑰區的「檢視視窗」：同一個視窗輪流顯示一把金鑰或一台裝置，網址說現在是哪一個（`?key=12&tab=devices` /
 * `?device=5&tab=accounts`）。每一筆瀏覽紀錄帶著自己的記號（`Stamp`）：← 與瀏覽器的上一頁退一層；✕ / Esc 回到這次
 * 操作開始的地方——從金鑰頁或通道頁打開的（起點已知）就一次退回去，貼上的連結或重新整理過的（起點不明）就只把
 * 參數拿掉、留在金鑰頁。純邏輯，`inspector.test.ts`。
 * The keys area's inspector: one dialog showing a key or a device in turn, the URL saying which (`?key=12&tab=devices`
 * / `?device=5&tab=accounts`). Each history entry carries its own stamp (`Stamp`): ← and the browser's Back go one
 * level back; ✕ / Esc return to where the flow started — at once when that is known (opened from the keys page or a
 * tunnel page), otherwise (a pasted link, a reload) by dropping the parameters and staying on the keys page. Pure,
 * tested in `inspector.test.ts`.
 */

export const KEY_TABS = ["overview", "edit", "devices"] as const;
export type KeyTab = (typeof KEY_TABS)[number];
export const DEVICE_TABS = ["keys", "accounts", "removals"] as const;
export type DeviceTab = (typeof DEVICE_TABS)[number];

export type InspectorEntry = { kind: "key"; id: number; tab: KeyTab } | { kind: "device"; id: number; tab: DeviceTab | null };

/** 網址裡屬於檢視視窗的參數。/ The URL parameters that belong to the inspector. */
const OWN = ["key", "device", "tab"] as const;

function positiveId(v: string | null): number | null {
    if (!v || !/^\d+$/.test(v)) return null;
    const n = Number(v);
    return Number.isSafeInteger(n) && n > 0 ? n : null;
}

/**
 * 網址說的是哪一個。`key` 與 `device` 都有時以 `key` 為準（不會兩個同時開）；不認得的分頁 = 預設分頁。
 * What the URL points at. With both `key` and `device`, `key` wins (never two at once); an unknown tab = the default.
 */
export function entryFromParams(params: URLSearchParams): InspectorEntry | null {
    const tab = params.get("tab");
    const key = positiveId(params.get("key"));
    if (key !== null) return { kind: "key", id: key, tab: (KEY_TABS as readonly string[]).includes(tab ?? "") ? (tab as KeyTab) : "overview" };
    const device = positiveId(params.get("device"));
    if (device !== null) return { kind: "device", id: device, tab: (DEVICE_TABS as readonly string[]).includes(tab ?? "") ? (tab as DeviceTab) : null };
    return null;
}

/** 把檢視視窗的參數換成這一個（null = 拿掉），其他參數照舊、順序不變。/ Swap the inspector's parameters; others stay. */
export function paramsWith(params: URLSearchParams, entry: InspectorEntry | null): URLSearchParams {
    const next = new URLSearchParams(params.toString());
    for (const k of OWN) next.delete(k);
    if (entry?.kind === "key") {
        next.set("key", String(entry.id));
        if (entry.tab !== "overview") next.set("tab", entry.tab);
    } else if (entry?.kind === "device") {
        next.set("device", String(entry.id));
        if (entry.tab) next.set("tab", entry.tab);
    }
    return next;
}

/** 路徑 + 參數（參數排序後比較，順序不同仍是同一個網址）。/ Path + parameters, sorted so order does not matter. */
export function urlKey(pathname: string, params: URLSearchParams): string {
    const sorted = [...params.entries()].sort(([a, av], [b, bv]) => (a === b ? av.localeCompare(bv) : a.localeCompare(b)));
    const qs = new URLSearchParams(sorted).toString();
    return qs ? `${pathname}?${qs}` : pathname;
}

/**
 * 每一筆瀏覽紀錄自己的記號（寫在 `history.state` 裡）：屬於哪一次操作（`flow`）、是第幾層（`depth`，1 = 第一個打開的）、
 * 前一層的網址（← 的名字）、起點是否已知（`known`：這個分頁自己推進來的，或別的頁面留了記號）。上一頁 / 下一頁落在哪一筆，
 * 就直接讀那一筆的記號，不用從網址猜（同一個網址可能出現在兩層）。
 * Each history entry's own stamp (kept in `history.state`): which flow it belongs to, its level (`depth`, 1 = the
 * first opened), the previous level's URL (names ←), and whether the start is known (`known`: this tab pushed it, or
 * another page left a mark). Back / Forward read the stamp of the entry they land on instead of guessing from the URL
 * (one URL may appear on two levels).
 */
export interface Stamp {
    flow: string;
    depth: number;
    prev: string | null;
    known: boolean;
}

/** 從 `history.state` 讀回來的記號（不像就當沒有）。/ A stamp read back from `history.state` (anything odd = none). */
export function parseStamp(v: unknown): Stamp | null {
    if (!v || typeof v !== "object") return null;
    const o = v as Record<string, unknown>;
    if (typeof o.flow !== "string" || typeof o.depth !== "number" || !Number.isSafeInteger(o.depth) || o.depth < 1) return null;
    if (o.prev !== null && typeof o.prev !== "string") return null;
    return { flow: o.flow, depth: o.depth, prev: o.prev, known: o.known === true };
}

/** 從現在這一筆往上推一層（還沒開著 = 新的一次操作，起點就是這一頁）。/ One level up from here (none open = a new flow starting here). */
export function stampForPush(current: Stamp | null, currentUrl: string, newFlow: string): Stamp {
    return current ? { flow: current.flow, depth: current.depth + 1, prev: currentUrl, known: current.known } : { flow: newFlow, depth: 1, prev: null, known: true };
}

/** 沒有記號就落在這裡的（直接打開、重新整理、別的頁面帶來）：新的一次操作的第一層。/ Landed here without a stamp: level one of a new flow. */
export function stampForLanding(known: boolean, newFlow: string): Stamp {
    return { flow: newFlow, depth: 1, prev: null, known };
}

/** ← 退去哪裡（沒有上一層 = 不顯示）。/ Where ← goes (no lower level = not shown). */
export function backUrl(stamp: Stamp | null): string | null {
    return stamp && stamp.depth > 1 ? stamp.prev : null;
}

/**
 * ✕ 要退幾步回到起點（瀏覽紀錄退回去，之後的上一頁不會又打開它）；null = 起點不明，改成把參數拿掉。
 * How many history steps ✕ goes back to the start (so a later Back does not reopen it); null = start unknown, drop
 * the parameters instead.
 */
export function closeSteps(stamp: Stamp | null): number | null {
    return stamp && stamp.known ? stamp.depth : null;
}

/**
 * 別的頁面（通道頁、通道清單…）帶人進來前留的記號：同一個分頁裡、它推進去的就是這個網址，起點就在上一頁。只用一次：
 * 金鑰區一讀到就清掉（不管對不對得上），所以不會留到之後另一次進來。
 * The mark another page (tunnel page, tunnel list…) leaves before sending someone here: in this tab it pushed exactly
 * this URL, so the start is one page back. Used once: the keys area clears it on reading (match or not), so it never
 * lingers into a later visit.
 */
export interface OriginMark {
    url: string;
}

export function markMatches(mark: OriginMark | null, url: string): boolean {
    return !!mark && mark.url === url;
}
