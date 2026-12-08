/**
 * 「草稿只是改過的部分」：表單在本地只記跟已存的值不一樣的欄位，沒動過的欄位一直跟著最新的已存值；打回跟已存的一樣，
 * 那個欄位的草稿就消失（之後別人改了也跟得上）。存檔送的是最新的已存值加上改過的部分，不是一整份舊的快照。
 * 純函式，React 的包裝在 `hooks/useDraft.ts`。
 * "A draft is only what the person changed": a form keeps just the fields that differ from the saved value, and every
 * untouched field follows the latest saved value; once a field is typed back to what is saved its draft dissolves (so
 * a later change by someone else is followed again). A save sends the latest saved values with the changes on top,
 * never a whole stale snapshot. Pure functions; the React wrappers are in `hooks/useDraft.ts`.
 */

/** 同一個值；兩個陣列逐項比（標籤是 `string[]`）。/ The same value; two arrays compare element by element (labels are `string[]`). */
export function sameValue(a: unknown, b: unknown): boolean {
    if (Object.is(a, b)) return true;
    return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((x, i) => Object.is(x, b[i]));
}

/** 已存的值加上改過的部分。/ The saved values with the changes on top. */
export function withDraft<T extends object>(saved: T, draft: Partial<T>): T {
    return { ...saved, ...draft };
}

/**
 * 拿掉已經跟已存的值一樣的欄位。沒有東西可拿就回傳同一個物件（可以放在 render 期間的狀態調整裡，不會無限重繪）。
 * The draft minus the fields that now equal the saved value. Returns the same object when nothing was dropped, so it
 * can sit in a render-time state adjustment without looping.
 */
export function pruneDraft<T extends object>(saved: T, draft: Partial<T>, equal: (a: unknown, b: unknown) => boolean = sameValue): Partial<T> {
    let out: Partial<T> | null = null;
    for (const key of Object.keys(draft) as (keyof T)[]) {
        if (!equal(draft[key], saved[key])) continue;
        out ??= { ...draft };
        delete out[key];
    }
    return out ?? draft;
}
