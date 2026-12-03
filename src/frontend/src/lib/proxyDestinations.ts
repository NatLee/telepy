/**
 * token 的裝置代理目的地清單（`host:port` / `host:*`），跟後端 `proxy::destinations` 同一套規則：主機不分大小寫、
 * 去掉結尾的點、IPv6 要加方括號，最多 32 項，重複的只留一個。`proxyDestinations.test.ts` 有測試。
 * A token's device proxy destination list (`host:port` / `host:*`), by the backend's rule (`proxy::destinations`):
 * hosts lower-cased without a trailing dot, IPv6 in brackets, at most 32 entries, duplicates dropped. Tested in
 * `proxyDestinations.test.ts`.
 */

export const MAX_DESTINATIONS = 32;

/** 跟後端 `valid_host` 一樣。/ As the backend's `valid_host`. */
function validHost(h: string): boolean {
    return h.length > 0 && h.length <= 253 && !h.startsWith("-") && /^[A-Za-z0-9._:-]+$/.test(h);
}

/** 一項：寫法正確就回正規化後的樣子，否則 null。/ One entry: its normal form, or null when it is not valid. */
export function normalizeDestination(raw: string): string | null {
    const s = raw.trim();
    let host: string;
    let port: string;
    if (s.startsWith("[")) {
        const end = s.indexOf("]:");
        if (end < 0) return null;
        host = s.slice(1, end);
        port = s.slice(end + 2);
    } else {
        const at = s.lastIndexOf(":");
        if (at < 0) return null;
        host = s.slice(0, at);
        port = s.slice(at + 1);
        if (host.includes(":")) return null;
    }
    host = host.trim().replace(/\.+$/, "").toLowerCase();
    if (!validHost(host)) return null;
    port = port.trim();
    if (port !== "*") {
        if (!/^\d{1,5}$/.test(port)) return null;
        const n = Number(port);
        if (n < 1 || n > 65535) return null;
        port = String(n);
    }
    return `${host.includes(":") ? `[${host}]` : host}:${port}`;
}

export interface ParsedDestinations {
    /** 正規化、去重後的清單。/ The normalized list, duplicates dropped. */
    list: string[];
    /** 寫錯的原文。/ The entries that are not valid, as typed. */
    invalid: string[];
    tooMany: boolean;
}

/** 一個輸入框的內容：以換行、逗號或空白分隔。/ A text box's content, split on newlines, commas or spaces. */
export function parseDestinations(text: string): ParsedDestinations {
    const list: string[] = [];
    const invalid: string[] = [];
    for (const raw of text.split(/[\s,]+/).filter(Boolean)) {
        const d = normalizeDestination(raw);
        if (d === null) invalid.push(raw);
        else if (!list.includes(d)) list.push(d);
    }
    return { list, invalid, tooMany: list.length > MAX_DESTINATIONS };
}

/** 送出的值：不限 = null；「只准這些」= 清單（還沒寫好 = undefined，不能送）。
 *  What is sent: anywhere = null; "only these" = the list (not ready = undefined, can't be sent). */
export function destinationsValue(mode: "any" | "only", text: string): string[] | null | undefined {
    if (mode === "any") return null;
    const p = parseDestinations(text);
    return p.list.length === 0 || p.invalid.length > 0 || p.tooMany ? undefined : p.list;
}

/** 路徑圖上的寫法：前兩項 + 「還有 N 項」。/ How the diagram shows it: the first two and how many more. */
export function destinationsShort(list: readonly string[]): { shown: string; more: number } {
    return { shown: list.slice(0, 2).join(", "), more: Math.max(0, list.length - 2) };
}
