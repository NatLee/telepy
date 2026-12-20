"use client";

/**
 * 「金鑰」分頁的兩種看法：清單（一把一列）或對照表（金鑰 × 裝置）。存在網址（`?view=matrix`），換的時候用瀏覽器
 * 自己的 replaceState（不多一筆瀏覽紀錄），並保留檢視視窗的記號（`useInspector`）。
 * The Keys tab's two views: the list (one row per key) or the matrix (keys × devices). Kept in the URL
 * (`?view=matrix`); switching uses the browser's own replaceState (no extra history entry) and keeps the inspector's
 * stamp (`useInspector`). The one search box shared by both views lives there too (`?q=`, `useKeysQuery`).
 */
import { useCallback, useEffect, useState } from "react";
import { useSearchParams } from "next/navigation";
import { urlQueryPopped, urlQuerySeen, urlQueryStart, urlQueryTyped } from "@/lib/urlQuery";

export type KeysView = "keys" | "matrix";

const STAMP_KEY = "__telepyInspector";

/** 換成這種看法的網址（其他參數照舊）。/ The URL for this view (other parameters kept). */
export function keysViewHref(pathname: string, search: string, view: KeysView): string {
    return withParam(pathname, search, "view", view === "matrix" ? "matrix" : null);
}

/** 設定（或拿掉）一個參數，其他照舊。/ Set (or drop) one parameter, keeping the rest. */
export function withParam(pathname: string, search: string, name: string, value: string | null): string {
    const params = new URLSearchParams(search);
    if (value === null || value === "") params.delete(name);
    else params.set(name, value);
    const qs = params.toString();
    return qs ? `${pathname}?${qs}` : pathname;
}

/** 用瀏覽器自己的 replaceState 換網址，保留檢視視窗的記號。/ Replace the URL with the browser's own replaceState, keeping the inspector's stamp. */
function replaceKeepingStamp(href: string) {
    const stamp = (window.history.state as Record<string, unknown> | null)?.[STAMP_KEY];
    window.history.replaceState(stamp ? { [STAMP_KEY]: stamp } : {}, "", href);
}

export function useKeysView(): [KeysView, (v: KeysView) => void] {
    const view: KeysView = useSearchParams().get("view") === "matrix" ? "matrix" : "keys";
    const setView = useCallback((v: KeysView) => {
        replaceKeepingStamp(keysViewHref(window.location.pathname, window.location.search, v));
    }, []);
    return [view, setView];
}

/**
 * 金鑰頁的搜尋字（`?q=`，兩種看法共用）。打字以這裡為準（輸入框不等網址），網址跟著取代。網址被別的方式換掉（側欄的
 * 「金鑰」、上一頁 / 下一頁、貼連結）就跟著網址——但自己剛寫、Next 還沒趕上的那幾個值不算（否則連續打字會被舊值蓋回去：
 * 寫了「d」再寫「db」，Next 才回報「d」）。
 * The keys page's search text (`?q=`, shared by both views). Typing is held here (the box never waits for the URL)
 * and the URL is replaced alongside. When the URL changes some other way (the sidebar's Keys, Back / Forward, a pasted
 * link) the text follows it — except for values written here that Next has not caught up with yet (else fast typing
 * was put back: "d" then "db" written, Next reports "d").
 */
export function useKeysQuery(): [string, (q: string) => void] {
    const fromUrl = useSearchParams().get("q") ?? "";
    const [s, setS] = useState(() => urlQueryStart(fromUrl));
    const next = urlQuerySeen(s, fromUrl);
    if (next !== s) setS(next);
    // 上一頁 / 下一頁：之前寫的都不等了，只跟那一頁（`lib/urlQuery.ts`）。/ Back / Forward: follow that entry only.
    useEffect(() => {
        const onPop = () => setS((prev) => urlQueryPopped(prev, new URLSearchParams(window.location.search).get("q") ?? ""));
        window.addEventListener("popstate", onPop);
        return () => window.removeEventListener("popstate", onPop);
    }, []);
    const setQ = useCallback((typed: string) => {
        const written = typed.trim() === "" ? "" : typed;
        setS((prev) => urlQueryTyped(prev, typed, written));
        replaceKeepingStamp(withParam(window.location.pathname, window.location.search, "q", written || null));
    }, [setS]);
    return [next.q, setQ];
}
