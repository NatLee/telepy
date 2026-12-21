/**
 * 寫入只回一筆時，怎麼改現在的清單（`useOrderedList` 的 `change`，#734）：照 id 加上 / 更新 / 拿掉那一筆。加上一定先看
 * id 在不在——寫入自己的通知可能已經把它讀進來了，直接接在後面會多一列。純邏輯，`listItems.test.ts`。
 * How a write that answers one item changes the current list (`useOrderedList`'s `change`, #734): add / update /
 * remove that item by id. Adding always checks the id first — the write's own notification may already have read it
 * in, and appending would show it twice. Pure; `listItems.test.ts`.
 */

/** 有就換掉（位置不變），沒有就接在最後。/ Replace it in place when present, else append it. */
export function upsertById<T extends { id: number }>(list: readonly T[], item: T): T[] {
    return list.some((x) => x.id === item.id) ? list.map((x) => (x.id === item.id ? item : x)) : [...list, item];
}

/** 把改的欄位併進那一筆；不在清單上就不動（別處刪了，不要把它加回來）。/ Merge the changed fields into that item; when
 *  it is not listed nothing changes (deleted elsewhere: never bring it back). */
export function patchById<T extends { id: number }>(list: readonly T[], id: number, patch: Partial<T>): T[] {
    return list.map((x) => (x.id === id ? { ...x, ...patch } : x));
}

/** 用 `f` 換掉那一筆（例如一台裝置底下的主機）；不在清單上就不動。/ Replace that item with `f` of it (say the hosts
 *  under one device); when it is not listed nothing changes. */
export function changeById<T extends { id: number }>(list: readonly T[], id: number, f: (item: T) => T): T[] {
    return list.map((x) => (x.id === id ? f(x) : x));
}

/** 拿掉那一筆。/ Remove that item. */
export function removeById<T extends { id: number }>(list: readonly T[], id: number): T[] {
    return list.filter((x) => x.id !== id);
}
