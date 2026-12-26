/**
 * 有東西蓋住整頁時，頁面本身不捲動：傳統捲軸會佔掉右邊十幾個像素，蓋住的那一塊就不是整個視窗寬了。
 * While something covers the page, the page itself does not scroll: a classic scrollbar would take pixels off its width.
 */
import { useEffect } from "react";

export function useScrollLock(covering: boolean): void {
    useEffect(() => {
        if (!covering) return;
        const root = document.documentElement;
        const before = root.style.overflow;
        root.style.overflow = "hidden";
        return () => {
            root.style.overflow = before;
        };
    }, [covering]);
}
