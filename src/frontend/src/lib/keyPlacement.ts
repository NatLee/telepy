/**
 * 一把金鑰在一台裝置上「只裝到哪些帳號」的選擇（裝置面板的帳號挑選）：選了幾個、勾 / 取消一個之後的選擇。
 * 「金鑰去哪」的路徑圖在 `keyReach.ts`。
 * A key's "only these accounts" choice on one device (the device panel's account picker): how many are picked, and
 * the choice after ticking / unticking one. The "where a key goes" path map is in `keyReach.ts`.
 */
import type { DeviceAccount } from "@/types/keys";

/** 選擇的文字摘要用：選了幾個 / 共幾個；null = 全部。/ "N of M" for the picker button; null = all. */
export function chosenCount(chosen: number[] | null, allowed: DeviceAccount[]): { chosen: number; total: number; all: boolean } {
    const ids = new Set(allowed.map((a) => a.id));
    const n = chosen === null ? ids.size : chosen.filter((id) => ids.has(id)).length;
    return { chosen: n, total: ids.size, all: chosen === null };
}

/** 勾選框的下一個狀態：全選再取消一個 = 其餘；只剩一個時不能取消（用「移出清單」）；全部勾回 = null。 */
export function toggleChosen(chosen: number[] | null, allowed: DeviceAccount[], id: number, on: boolean): number[] | null {
    const all = allowed.map((a) => a.id);
    const current = chosen === null ? all : chosen.filter((x) => all.includes(x));
    const next = on ? [...new Set([...current, id])] : current.filter((x) => x !== id);
    if (next.length === 0) return current;
    return all.every((x) => next.includes(x)) ? null : all.filter((x) => next.includes(x));
}
