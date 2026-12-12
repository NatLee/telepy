"use client";

/**
 * 觸控裝置上，螢幕鍵盤蓋住了某個元素底部多少 px（0 = 沒有鍵盤，或不是觸控裝置）。
 * 鍵盤彈起時 layout viewport 不變、visualViewport 變矮（iOS、新版 Chrome 都是蓋在上面，不縮頁面），所以看得到的底邊 =
 * `visualViewport.offsetTop + height`；元素的底邊超過它的部分就是被蓋住的。只在焦點在可輸入元素上時算數
 * （網址列伸縮、頁面縮放不算）。
 * How many px of an element's bottom the on-screen keyboard covers on a touch device (0 = no keyboard, or not a touch
 * device). A keyboard leaves the layout viewport alone and shortens the visual one (iOS and current Chrome overlay
 * the page), so the visible bottom is `visualViewport.offsetTop + height` and whatever of the element lies below it
 * is covered. Only counts while an editable element has focus (not for the address bar moving or a zoomed page).
 */
import { useEffect, useState, type RefObject } from "react";

/** 比這小的不算（網址列伸縮、捲動時的誤差）。/ Smaller than this doesn't count (address bar, scroll jitter). */
const MIN_COVER_PX = 60;

function editableFocused(): boolean {
    const el = document.activeElement as HTMLElement | null;
    return !!el && (el.tagName === "TEXTAREA" || el.tagName === "INPUT" || el.isContentEditable);
}

export function useKeyboardInset(enabled: boolean, ref: RefObject<HTMLElement | null>): number {
    const [inset, setInset] = useState(0);
    useEffect(() => {
        const vv = typeof window !== "undefined" ? window.visualViewport : null;
        if (!enabled || !vv || !window.matchMedia("(pointer: coarse)").matches) return;
        const update = () => {
            const el = ref.current;
            if (!el || !editableFocused() || (vv.scale ?? 1) > 1.01) return setInset(0);
            const covered = Math.round(el.getBoundingClientRect().bottom - (vv.offsetTop + vv.height));
            setInset(covered > MIN_COVER_PX ? covered : 0);
        };
        // focusout 當下焦點還沒換走，晚一拍再看。/ On focusout the focus has not moved yet; look a tick later.
        const later = () => setTimeout(update, 0);
        vv.addEventListener("resize", update);
        vv.addEventListener("scroll", update);
        document.addEventListener("focusin", later);
        document.addEventListener("focusout", later);
        update();
        return () => {
            vv.removeEventListener("resize", update);
            vv.removeEventListener("scroll", update);
            document.removeEventListener("focusin", later);
            document.removeEventListener("focusout", later);
        };
    }, [enabled, ref]);
    return enabled ? inset : 0;
}
