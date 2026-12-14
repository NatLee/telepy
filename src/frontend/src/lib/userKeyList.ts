/**
 * 金鑰頁「我的金鑰」在金鑰很多時的篩選與排序（純函式）。
 * Filtering and sorting for the keys page's "My keys" when there are many (pure).
 */
import type { UserKey } from "../types/keys";
import { fieldsMatch, queryTerms } from "./keyRows.ts";

/** 全部 / 在裝置上 / 不在任何裝置 / 從沒用過。/ All, on devices, on no device, never used. */
export type KeyListBucket = "all" | "placed" | "unplaced" | "unused";
export type KeyListSort = "recent" | "name" | "newest";

/** 這麼多把以上才有搜尋 / 分類 / 排序。/ Controls from this many keys on. */
export const KEY_LIST_FILTER_FROM = 7;
/** 沒選過時裝置矩陣顯示幾欄金鑰（最近用過的）。/ Key columns the device matrix shows when none were chosen (most recently used). */
export const MATRIX_COLUMNS = 4;

export function inKeyBucket(k: UserKey, bucket: KeyListBucket, devices: number): boolean {
    switch (bucket) {
        case "all":
            return true;
        case "placed":
            return devices > 0;
        case "unplaced":
            return devices === 0;
        case "unused":
            return !k.last_used_at;
    }
}

function time(s: string | null): number {
    const n = s ? Date.parse(s) : NaN;
    return Number.isNaN(n) ? -Infinity : n;
}

/** 最近用過的在前（沒用過的最後，再依新增時間）；名稱；最新新增。/ Recent use first; name; newest. */
export function sortKeys(keys: UserKey[], sort: KeyListSort, locale?: string): UserKey[] {
    const out = [...keys];
    switch (sort) {
        case "recent":
            return out.sort((a, b) => time(b.last_used_at) - time(a.last_used_at) || time(b.created_at) - time(a.created_at));
        case "name":
            return out.sort((a, b) => a.host_friendly_name.localeCompare(b.host_friendly_name, locale, { numeric: true, sensitivity: "base" }));
        case "newest":
            return out.sort((a, b) => time(b.created_at) - time(a.created_at) || b.id - a.id);
    }
}

/** `extra` = 這把金鑰另外算進搜尋的文字（它所在金鑰群組的名稱、說明、標籤）。/ `extra` = more text searched for this key
 *  (its key group's name, description and labels). */
export function keyMatches(k: UserKey, terms: string[], extra: readonly string[] = []): boolean {
    return fieldsMatch([...keyFields(k), ...extra], terms);
}

/** 一把金鑰可以被搜尋的欄位——清單、對照表、欄位挑選器都用這一份（各自一份時同一個字在兩處結果不同）。
 *  A key's searchable fields — the list, the matrix and the column picker all use this one (separate copies made the
 *  same text find a key in one place and not the other). */
export function keyFields(k: Pick<UserKey, "host_friendly_name" | "comment" | "fingerprint" | "key_type" | "bits" | "description" | "last_used_ip">) {
    return [k.host_friendly_name, k.comment, k.fingerprint, k.key_type, k.bits, k.description, k.last_used_ip];
}

/**
 * 套用搜尋、分類、排序。數量依搜尋算。`devicesOf(id)` = 這把金鑰在幾台裝置的清單上；`extraOf(id)` = 也算進搜尋的文字
 * （所在群組的名稱等：搜群組名稱就找到它的金鑰，數量與分類也照這個算——只有一種「符合」）。
 * Applies query, bucket and sort; bucket counts reflect the query. `devicesOf(id)` = on how many devices' lists the key
 * is; `extraOf(id)` = more text searched (its group's name and so on: a group's name finds its keys, and counts and
 * buckets follow — one meaning of "matches").
 */
export function filterKeys(
    keys: UserKey[],
    query: string,
    bucket: KeyListBucket,
    sort: KeyListSort,
    devicesOf: (id: number) => number,
    locale?: string,
    extraOf?: (id: number) => readonly string[]
) {
    const terms = queryTerms(query);
    const counts: Record<KeyListBucket, number> = { all: 0, placed: 0, unplaced: 0, unused: 0 };
    const matching: UserKey[] = [];
    for (const k of keys) {
        if (!keyMatches(k, terms, extraOf?.(k.id))) continue;
        const n = devicesOf(k.id);
        counts.all++;
        if (inKeyBucket(k, "placed", n)) counts.placed++;
        if (inKeyBucket(k, "unplaced", n)) counts.unplaced++;
        if (inKeyBucket(k, "unused", n)) counts.unused++;
        if (inKeyBucket(k, bucket, n)) matching.push(k);
    }
    return { keys: sortKeys(matching, sort, locale), counts };
}

/**
 * 裝置矩陣的金鑰欄：選過的（依「最近使用」排，已刪的略過）；沒選過、或選的都不在了，就是最近用過的前幾把。
 * The device matrix's key columns: the chosen ones (in recently-used order, deleted ones skipped); with no choice,
 * or none of it left, the most recently used few.
 */
export function matrixColumns(keys: UserKey[], chosen: number[] | null, fallback: number = MATRIX_COLUMNS, locale?: string): UserKey[] {
    const sorted = sortKeys(keys, "recent", locale);
    if (chosen) {
        const set = new Set(chosen);
        const picked = sorted.filter((k) => set.has(k.id));
        if (picked.length > 0) return picked;
    }
    return sorted.slice(0, fallback);
}
