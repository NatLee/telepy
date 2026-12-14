"use client";

/**
 * 金鑰頁的兩種看法：依金鑰（依群組分段的清單）或對照表（金鑰 × 裝置）。存在網址（`?view=matrix`），換的時候用瀏覽器
 * 自己的 replaceState（不多一筆瀏覽紀錄），並保留檢視視窗的記號（`useInspector`）。
 * The keys page's two views: by key (the list sectioned by key group) or the matrix (keys × devices). Kept in the URL
 * (`?view=matrix`); switching uses the browser's own replaceState (no extra history entry) and keeps the inspector's
 * stamp (`useInspector`).
 */
import { useCallback } from "react";
import { useSearchParams } from "next/navigation";

export type KeysView = "keys" | "matrix";

const STAMP_KEY = "__telepyInspector";

/** 換成這種看法的網址（其他參數照舊）。/ The URL for this view (other parameters kept). */
export function keysViewHref(pathname: string, search: string, view: KeysView): string {
    const params = new URLSearchParams(search);
    if (view === "matrix") params.set("view", "matrix");
    else params.delete("view");
    const qs = params.toString();
    return qs ? `${pathname}?${qs}` : pathname;
}

export function useKeysView(): [KeysView, (v: KeysView) => void] {
    const view: KeysView = useSearchParams().get("view") === "matrix" ? "matrix" : "keys";
    const setView = useCallback((v: KeysView) => {
        const href = keysViewHref(window.location.pathname, window.location.search, v);
        const stamp = (window.history.state as Record<string, unknown> | null)?.[STAMP_KEY];
        window.history.replaceState(stamp ? { [STAMP_KEY]: stamp } : {}, "", href);
    }, []);
    return [view, setView];
}
