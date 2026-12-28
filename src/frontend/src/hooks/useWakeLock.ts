"use client";

/**
 * `on` 的時候螢幕不自動變暗、鎖定。看著遠端畫面而沒碰手機時，手機照樣會自動鎖定，iOS 接著就把這一頁的連線收掉。
 * 頁面看不到時瀏覽器自己會放掉，回來再要一次。Safari 只在點擊的當下給，所以被拒絕就等下一次碰螢幕或按鍵；
 * 省電模式下可能一直不給，那就算了（斷線後還有自動接回，見 useDesktopPage）。
 * Keeps the screen from dimming and locking while `on`. Watching a remote picture without touching the phone lets it
 * lock by itself, and iOS then drops the page's connections. The browser lets go while the page is hidden, so it is
 * asked for again on return. Safari grants it only right after a tap: refused, the next touch or key asks again. Low
 * power mode may refuse for good; then coming back connects again by itself (useDesktopPage).
 */
import { useEffect } from "react";
import { usePageVisible } from "@/hooks/usePageVisible";

export function useWakeLock(on: boolean): void {
    const visible = usePageVisible();
    useEffect(() => {
        const api = navigator.wakeLock as WakeLock | undefined;
        if (!on || !visible || !api) return;
        let lock: WakeLockSentinel | null = null;
        let asking = false;
        let done = false;
        const ask = () => {
            if (asking || done || (lock && !lock.released)) return;
            asking = true;
            api.request("screen").then((l) => {
                if (done) void l.release().catch(() => undefined);
                else lock = l;
            }).catch(() => undefined).finally(() => { asking = false; });
        };
        ask();
        window.addEventListener("pointerup", ask, true);
        window.addEventListener("keydown", ask, true);
        return () => {
            done = true;
            window.removeEventListener("pointerup", ask, true);
            window.removeEventListener("keydown", ask, true);
            void lock?.release().catch(() => undefined);
        };
    }, [on, visible]);
}
