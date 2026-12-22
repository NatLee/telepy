"use client";

/**
 * localStorage 裡記住的一個值，這個分頁只讀一次：做到一半的畫面（指令、精靈、選好的裝置）不能因為別的分頁改了同一個值
 * 就換掉。要跟著別的分頁即時變的單選偏好（排序之類）用 `useStoredChoice`。SSR 是 null，hydration 後才是實際值。
 * One remembered value from localStorage, read once per tab: a screen that is under way (a command, the wizard, the
 * device picked) must not change because another tab stored something else. A preference that should follow other
 * tabs live (a sort order) is `useStoredChoice`. null on the server; the stored value after hydration.
 */
import { useCallback, useSyncExternalStore } from "react";

const seen = new Map<string, string | null>();
const subscribe = () => () => {};

function read(key: string): string | null {
    if (!seen.has(key)) {
        let value: string | null = null;
        try { value = localStorage.getItem(key); } catch { /* 沒有 localStorage / no storage */ }
        seen.set(key, value);
    }
    return seen.get(key) ?? null;
}

/** [進頁面時記著的值, 記下新的]。記下新的不會讓畫面重畫：呼叫的人自己留著這次選的。
 * [the value remembered when the page opened, remember a new one]. Remembering does not re-render: the caller keeps what
 * was picked this time. */
export function useStoredOnce(key: string): [string | null, (value: string) => void] {
    const stored = useSyncExternalStore(subscribe, () => read(key), () => null);
    const remember = useCallback((value: string) => {
        seen.set(key, value);
        try { localStorage.setItem(key, value); } catch { /* 沒有 localStorage 就只記在這頁 / page-only without storage */ }
    }, [key]);
    return [stored, remember];
}
