/**
 * 手機寬度（<768px）時，終端機頁整頁不會被手指拖動；規則在 lib/stillPage.ts。
 * - touchmove：從碰到的元素往外，有一層還能順著手指捲就讓它捲，否則擋下（終端機、標題列、捲到頭的列表）。
 *   xterm 自己的觸控捲動是用程式捲的，不受影響；捲到頭時它會把手勢放給整頁，這裡接住。
 * - 兩根手指（縮放）、放大後的平移、有選取文字時（拖把手）、輸入框不擋。
 * - 整頁的回彈關掉（overscroll-behavior: none）。
 * iOS 打開鍵盤時自己把畫面往上推、讓游標看得到，那一下不擋（不是手指拖的），所以終端機在鍵盤開著時比較大。
 * On phone widths (<768px) the terminal page itself cannot be dragged; the rule is in lib/stillPage.ts. A touchmove
 * is let through when a layer under the finger can still scroll that way, else stopped (the terminal, the header,
 * a list at its end); xterm scrolls itself in code, so its touch scrolling still works, and at its ends it hands
 * the gesture to the page, which is caught here. Two fingers (zoom), panning a zoomed page, a drag while text is
 * selected (the handles) and inputs pass; the page's
 * bounce is off. The push iOS makes on its own when the keyboard opens (to show the caret) is not a drag and stays.
 */
import { useEffect } from "react";
import { scrollsAlong } from "@/lib/stillPage";

const MOBILE_MAX_WIDTH = 768;
const STILL_CLASS = "page-still";

function draggableInside(target: EventTarget | null, dx: number, dy: number): boolean {
    let el = target instanceof Element ? target : null;
    while (el && el !== document.body && el !== document.documentElement) {
        if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) return true;
        const style = getComputedStyle(el);
        if (scrollsAlong({
            overflowX: style.overflowX, overflowY: style.overflowY,
            scrollTop: el.scrollTop, scrollLeft: el.scrollLeft,
            scrollHeight: el.scrollHeight, scrollWidth: el.scrollWidth,
            clientHeight: el.clientHeight, clientWidth: el.clientWidth,
        }, dx, dy)) return true;
        el = el.parentElement;
    }
    return false;
}

export function useStillPage(): void {
    useEffect(() => {
        const root = document.documentElement;
        let startX = 0;
        let startY = 0;
        const phone = () => window.innerWidth < MOBILE_MAX_WIDTH;
        const onStart = (e: TouchEvent) => {
            const t = e.touches[0];
            if (t) { startX = t.clientX; startY = t.clientY; }
        };
        const onMove = (e: TouchEvent) => {
            if (!phone() || e.touches.length !== 1 || !e.cancelable) return;
            // 放大之後的平移、拖選取文字的把手不擋。/ Panning a zoomed page and dragging selection handles pass.
            if ((window.visualViewport?.scale ?? 1) > 1.01) return;
            const sel = window.getSelection();
            if (sel && !sel.isCollapsed) return;
            const t = e.touches[0];
            // 跟上一次比，不跟起點比：來回拖的時候方向才對。/ Against the last move, not the start, so a back-and-forth drag reads the right way.
            const dx = t.clientX - startX;
            const dy = t.clientY - startY;
            startX = t.clientX;
            startY = t.clientY;
            if (!draggableInside(e.target, dx, dy)) e.preventDefault();
        };
        const mark = () => root.classList.toggle(STILL_CLASS, phone());
        mark();
        document.addEventListener("touchstart", onStart, { passive: true });
        document.addEventListener("touchmove", onMove, { passive: false });
        window.addEventListener("resize", mark);
        return () => {
            document.removeEventListener("touchstart", onStart);
            document.removeEventListener("touchmove", onMove);
            window.removeEventListener("resize", mark);
            root.classList.remove(STILL_CLASS);
        };
    }, []);
}
