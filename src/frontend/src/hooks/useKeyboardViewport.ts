/**
 * 手機的系統鍵盤開著沒、看得到的畫面底緣在哪裡；規則在 lib/keyboardViewport.ts。只在手機寬度（<768px）計算。
 * Whether the phone's keyboard is open and where the visible bottom edge is; the rules are in
 * lib/keyboardViewport.ts. Phone widths (<768px) only.
 */
import { useEffect, useState } from "react";
import { IOS_TAB_KEYBOARD_STRIP, keyboardViewport, type KeyboardViewport } from "@/lib/keyboardViewport";
import { isIos } from "@/lib/push";

const MOBILE_MAX_WIDTH = 768;

/** 還沒量到之前是 null（不要畫在錯的地方）。/ null until the first reading (never drawn in the wrong place). */
export function useKeyboardViewport(): KeyboardViewport | null {
    const [state, setState] = useState<KeyboardViewport | null>(null);

    useEffect(() => {
        const vv = window.visualViewport;
        // 這個寬度下量過最高的可見高度（沒縮放時）；轉向時重來。iPhone 安裝版鍵盤打開時 innerHeight 也會縮，只比它會以為鍵盤收著。
        // The tallest visible height seen at this width (unzoomed), reset on rotation: in an installed iPhone app
        // innerHeight shrinks with the keyboard too, so comparing with it alone reads "closed".
        let tallest = 0;
        let tallestWidth = 0;
        // iPhone 的瀏覽器分頁：鍵盤上方那條網址列蓋進可見範圍（lib/keyboardViewport.ts）。/ An iPhone browser tab: its strip above the keyboard covers the visible area.
        const standalone = window.matchMedia("(display-mode: standalone)").matches || (navigator as Navigator & { standalone?: boolean }).standalone === true;
        const strip = isIos(navigator.userAgent, navigator.maxTouchPoints) && !standalone ? IOS_TAB_KEYBOARD_STRIP : 0;
        const update = () => {
            if (vv && Math.abs(vv.scale - 1) < 0.01) {
                if (window.innerWidth !== tallestWidth) { tallestWidth = window.innerWidth; tallest = 0; }
                tallest = Math.max(tallest, vv.height);
            }
            const next = !vv || window.innerWidth >= MOBILE_MAX_WIDTH ? { open: false, bottom: window.innerHeight, covered: 0 } : keyboardViewport(window.innerHeight, vv.height, vv.offsetTop, tallest, strip);
            setState((prev) => (prev && prev.open === next.open && prev.bottom === next.bottom && prev.covered === next.covered ? prev : next));
        };
        // 大小變了之後每一幀再量，量 600ms：iPhone 安裝版有過 resize 當下 offsetTop 還是 0 的情況（WebKit bug 237851），
        // Safari 的網址列在鍵盤打開後還會動畫一陣子，動完不一定再發事件。
        // Re-read every frame for 600ms after a resize: in an installed iPhone app offsetTop has read 0 during the resize
        // (WebKit bug 237851), and Safari's address bar keeps animating after the keyboard opens without always firing again.
        let frame = 0;
        let until = 0;
        const tick = () => {
            update();
            frame = performance.now() < until ? requestAnimationFrame(tick) : 0;
        };
        const settle = () => {
            until = performance.now() + 600;
            if (!frame) frame = requestAnimationFrame(tick);
            update();
        };
        update();
        vv?.addEventListener("resize", settle);
        vv?.addEventListener("scroll", update);
        window.addEventListener("resize", settle);
        window.addEventListener("scroll", update, { passive: true });
        return () => {
            cancelAnimationFrame(frame);
            vv?.removeEventListener("resize", settle);
            vv?.removeEventListener("scroll", update);
            window.removeEventListener("resize", settle);
            window.removeEventListener("scroll", update);
        };
    }, []);

    return state;
}
