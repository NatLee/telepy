/**
 * 有一塊搬到 `<body>` 底下蓋住整頁時（CoverHost），底下的頁面 `inert`：Tab 走不到看不見的按鈕，也按不到。
 * 只動頁面自己的外框（`inside` 所在的那個 `<body>` 子元素）：蓋住的那一塊、通知、對話框與選單都在它外面，開著的對話框照常能用。
 * layout effect：收回時要先解除，CoverHost 才能在同一個 commit 把焦點放回去。
 * While a block covers the page from under `<body>` (CoverHost), the page beneath is `inert`: Tab cannot reach buttons nobody
 * sees. Only the page's own frame (the child of `<body>` that holds `inside`): the covering block, the notifications and the
 * dialogs and menus are outside it, so one that is open keeps working. A layout effect, because leaving must lift it before
 * CoverHost puts the focus back in the same commit.
 */
import { useLayoutEffect, type RefObject } from "react";

export function useInertPage(covered: boolean, inside: RefObject<HTMLElement | null>): void {
    useLayoutEffect(() => {
        const page = covered ? inside.current?.closest<HTMLElement>("body > *") : null;
        if (!page) return;
        page.inert = true;
        return () => { page.inert = false; };
    }, [covered, inside]);
}
