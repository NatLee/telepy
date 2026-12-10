"use client";

/**
 * 讓一個黏在畫面上的欄位（指令頁左邊的搜尋 + 清單）的底邊永遠在畫面裡：最高 = 從它現在的頂端到視窗底。以前固定是
 * 「視窗高 − 頁首」，但它還沒黏住之前（頁面頂端，上面還有標題與情境卡）頂端在畫面中間，底下那幾列就落在畫面外，
 * 要先捲整頁才看得到。往下捲時頂端往上移、欄位跟著變高，黏住之後就是視窗高。
 * Keeps the bottom edge of a sticky column (the search + tree on the commands page) on screen: its height is at most
 * from where its top is now to the bottom of the window. It used to be a fixed "window height minus the header", but
 * before it sticks (at the top of the page, under the title and the context card) its top sits mid-screen, so the
 * last rows fell below the window until the page was scrolled. Scrolling down moves the top up and the column grows;
 * once stuck it is the window's height.
 */
import { useCallback } from "react";

/** 最矮不低於這個（很矮的視窗還是要看得到幾列）。/ Never shorter than this (a short window still shows a few rows). */
const MIN_PX = 240;

/**
 * 回傳一個 callback ref：掛上去的元素就照上面那樣量高度（頁面先顯示載入中、欄位晚一點才出現也沒關係）。
 * Returns a callback ref: the element it is attached to gets its height fitted as above (fine when the page shows a
 * spinner first and the column appears later).
 */
export function useFitToViewport({ gap = 16 }: { gap?: number } = {}) {
    return useCallback(
        (el: HTMLElement | null) => {
            if (!el) return;
            let frame = 0;
            const fit = () => {
                frame = 0;
                const top = Math.max(0, el.getBoundingClientRect().top);
                el.style.maxHeight = `${Math.max(MIN_PX, Math.floor(window.innerHeight - top - gap))}px`;
            };
            const queue = () => {
                if (!frame) frame = requestAnimationFrame(fit);
            };
            fit();
            window.addEventListener("scroll", queue, { passive: true });
            window.addEventListener("resize", queue);
            // 上面的東西變高變矮（情境卡展開、提示出現）也會移動它的頂端。/ Things above it growing or shrinking move its top too.
            const ro = new ResizeObserver(queue);
            ro.observe(document.body);
            return () => {
                if (frame) cancelAnimationFrame(frame);
                window.removeEventListener("scroll", queue);
                window.removeEventListener("resize", queue);
                ro.disconnect();
                el.style.maxHeight = "";
            };
        },
        [gap],
    );
}
