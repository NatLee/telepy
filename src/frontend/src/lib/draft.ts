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

/**
 * 「整組成員」的草稿跟上別處的變更：`picked` 是畫面上勾的，`before` 是它上次對齊的成員清單，`now` 是剛讀到的。人做的事只有
 * 兩種——勾了原本沒有的、取消了原本有的——把這兩種套在 `now` 上：別處加進來的會出現、別處拿掉的會消失，人自己的勾選照舊。
 * 沒動過的草稿就等於 `now`。順序：`now` 的順序，人新勾的接在後面。
 * A draft of "the whole member set" following a change made elsewhere: `picked` is what is ticked, `before` the member
 * list it was last aligned with, `now` the one just read. A person does two things only — ticks what was not there,
 * unticks what was — and those are replayed on `now`: what was added elsewhere appears, what was removed elsewhere
 * goes, the person's own ticks stay as they were. An untouched draft simply equals `now`. Order: `now`'s, with the
 * person's new ticks after it.
 */
export function rebasePicks<Id>(picked: readonly Id[], before: readonly Id[], now: readonly Id[]): Id[] {
    const was = new Set(before);
    const have = new Set(picked);
    const is = new Set(now);
    const unticked = new Set(before.filter((id) => !have.has(id)));
    const ticked = picked.filter((id) => !was.has(id) && !is.has(id));
    return [...now.filter((id) => !unticked.has(id)), ...ticked];
}

/**
 * 群組（照最後讀到的）裡、選項清單還沒顯示的成員：選項清單是另外讀的，可能晚一步（例如另一個分頁剛新增一把金鑰並放進群組，
 * 群組的回覆先到）。送出的成員保留它們，那一刻按下儲存也不會把它們拿掉；人只能取消看得到的，所以它們不會是人取消的。
 * 伺服器的群組回覆只列你現在還能用的成員，送回去它收。
 * Members of the group (as last read) that the options list does not show yet: that list is read separately and can
 * lag a moment (another tab adds a key and puts it in the group, and the group's answer arrives first). What is sent
 * keeps them, so a save at that moment does not drop them; a person can only untick what is shown, so none of them was
 * unticked. The server's group answer lists only members you can still use, so it accepts them back.
 */
export function keepUnseen<Id>(list: readonly Id[], members: readonly Id[], shown: Iterable<Id>): Id[] {
    const seen = new Set(shown);
    const have = new Set(list);
    return [...list, ...members.filter((id) => !seen.has(id) && !have.has(id))];
}
