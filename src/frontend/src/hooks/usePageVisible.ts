"use client";

/** 這一頁現在看得到嗎（手機鎖定、切到別的 App 或分頁 = 看不到）。/ Whether the page is on screen (a locked phone, another app or tab: no). */
import { useSyncExternalStore } from "react";

function subscribe(changed: () => void) {
    document.addEventListener("visibilitychange", changed);
    return () => document.removeEventListener("visibilitychange", changed);
}

export function usePageVisible(): boolean {
    return useSyncExternalStore(subscribe, () => document.visibilityState === "visible", () => true);
}
