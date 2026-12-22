"use client";

/**
 * 建立頁「通道要在哪裡執行？」的選擇：放在表單與指令兩個畫面之上，記住上次選的裝置（不記 sudo）。
 * The create page's "where will the tunnel run?": kept above both the form and the command, with the last device
 * remembered (never sudo: `forgetSudo` is for the next device on the same page).
 */
import { useCallback, useState, useSyncExternalStore } from "react";
import { parseChoice, storedChoice, type JoinChoice } from "@/lib/joinDevice";

const KEY = "telepy.joinDevice";
const subscribe = () => () => {};
// 只在第一次讀：之後每次畫面更新都會再問，別的分頁剛改的值不能換掉這裡看到的。/ Read once: React asks again on every
// render, and what another tab has just stored must not change what this page shows.
let seen: string | null | undefined;
function read(): string | null {
    if (seen === undefined) {
        try { seen = localStorage.getItem(KEY); } catch { seen = null; }
    }
    return seen;
}

export function useJoinChoice() {
    const stored = useSyncExternalStore(subscribe, read, () => null);
    const [picked, setPicked] = useState<JoinChoice | null>(null);
    const choice = picked ?? parseChoice(stored);
    const setChoice = useCallback((c: JoinChoice) => {
        setPicked(c);
        seen = storedChoice(c);
        try { localStorage.setItem(KEY, seen); } catch { /* 沒有 localStorage 就只記在這頁 / page-only without storage */ }
    }, []);
    return { choice, setChoice, forgetSudo: () => setPicked({ ...choice, sudo: true }) };
}
