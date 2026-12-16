/**
 * 「草稿只是改過的部分」的 React 包裝（規則與純函式在 `lib/draft.ts`）：畫面上的值 = 已存的值加上改過的部分。沒動過的一直
 * 跟著最新的已存值；改過的值跟已存的一樣了（自己存好了，或別人存成一樣的），草稿就在 render 期間丟掉，不用 effect。
 * The React side of "a draft is only what the person changed" (the rule and the pure functions are in `lib/draft.ts`):
 * the shown value is the saved one with the changes on top. Untouched values keep following the latest saved value; a
 * change that has come to equal it (their own save landed, or someone else saved the same) is dropped during render,
 * not in an effect.
 */
import { useMemo, useState } from "react";
import { pruneDraft, rebasePicks, sameValue, withDraft } from "@/lib/draft";

/** 一個值。`set` 給跟已存的一樣的值 = 不留草稿。/ One value. `set` with the saved value keeps no draft. */
export function useDraft<T>(saved: T, equal: (a: T, b: T) => boolean = sameValue) {
    // 包一層：值本身可以是 null。/ Boxed, since the value itself may be null.
    const [draft, setDraft] = useState<{ value: T } | null>(null);
    const dirty = draft !== null && !equal(draft.value, saved);
    if (draft !== null && !dirty) setDraft(null);
    return {
        value: dirty ? draft.value : saved,
        set: (value: T) => setDraft(equal(value, saved) ? null : { value }),
        dirty,
        reset: () => setDraft(null),
    };
}

/**
 * 多個欄位的表單。`changed` = 只有改過的欄位；`value` = 已存的值加上它們（存檔就送這個）。
 * A form of several fields. `changed` holds only the changed fields; `value` is the saved values with them on top
 * (what a save sends).
 */
export function useDraftFields<T extends object>(saved: T, equal: (a: unknown, b: unknown) => boolean = sameValue) {
    const [draft, setDraft] = useState<Partial<T>>({});
    const changed = pruneDraft(saved, draft, equal);
    if (changed !== draft) setDraft(changed);
    const value = useMemo(() => withDraft(saved, changed), [saved, changed]);
    return {
        value,
        set: <K extends keyof T>(key: K, next: T[K]) => setDraft((d) => pruneDraft(saved, { ...d, [key]: next }, equal)),
        dirty: Object.keys(changed).length > 0,
        changed,
        reset: () => setDraft((d) => (Object.keys(d).length > 0 ? {} : d)),
    };
}

const sameSet = (a: readonly number[], b: readonly number[]): boolean => {
    const set = new Set(b);
    return a.length === b.length && a.every((x) => set.has(x));
};

/**
 * 「整組 id」的草稿（一把金鑰在哪些群組）：記著它是對齊哪一份已存的清單做的。已存的清單在別處變了，就把人勾的 / 取消的重放
 * 在新的清單上（`rebasePicks`）——不然改過的草稿會整組蓋回去，把別處剛拿掉的加回來、剛加的拿掉。沒動過就跟著已存的；
 * 改回跟已存的一樣，草稿就消失。
 * A draft of "a whole set of ids" (the groups a key is in) that remembers which saved list it was made against. When
 * the saved list changes elsewhere the person's ticks and unticks are replayed on the new one (`rebasePicks`) —
 * otherwise a changed draft would write the whole set back, re-adding what was just removed elsewhere and removing what
 * was just added. Untouched it follows the saved list; changed back to equal it, the draft dissolves.
 */
export function useSetDraft(saved: readonly number[]) {
    const [draft, setDraft] = useState<{ picked: number[]; base: readonly number[] } | null>(null);
    let current = draft;
    if (current && !sameSet(current.base, saved)) current = { picked: rebasePicks(current.picked, current.base, saved), base: saved };
    const dirty = current !== null && !sameSet(current.picked, saved);
    const next = dirty ? current : null;
    if (next !== draft) setDraft(next);
    const value = useMemo(() => (next ? next.picked : [...saved]), [next, saved]);
    return {
        value,
        set: (picked: number[]) => setDraft(sameSet(picked, saved) ? null : { picked, base: saved }),
        dirty,
        reset: () => setDraft(null),
    };
}
