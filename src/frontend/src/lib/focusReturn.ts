/**
 * 對話框關掉後焦點要回哪裡：開它的那個元素不在了（被重新排序收進「+N」、整列被拿掉）時，照順序找的 `data-focus-id`。
 * 元素自己的 `data-focus-id` 最先，再來是 `data-focus-home`——可以用空白隔開列好幾個，越後面越保險（例如先「+N」，再卡片上
 * 一定在的「授予給…」）。純邏輯，`focusReturn.test.ts`；`components/ui/Modal.tsx` 用。
 * Where focus returns once a dialog closes and the element that opened it is gone (sorted behind "+N", its row
 * removed): the `data-focus-id`s to look for, in order. The element's own `data-focus-id` first, then its
 * `data-focus-home` — which may list several ids separated by spaces, each later one a safer fallback (say "+N" first,
 * then the card's "Give to…", which is always there). Pure, tested in focusReturn.test.ts; used by
 * `components/ui/Modal.tsx`.
 */
export function focusChain(id: string | null | undefined, home: string | null | undefined): string[] {
    const out: string[] = [];
    for (const x of [id ?? "", ...(home ?? "").split(/\s+/)]) {
        if (x && !out.includes(x)) out.push(x);
    }
    return out;
}
