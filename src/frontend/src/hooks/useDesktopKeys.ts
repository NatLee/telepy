"use client";

/**
 * 補充鍵列的狀態（guacd 與 RustDesk 的畫面共用）：修飾鍵的三態（lib/desktopKeys.ts）與「送一個鍵」。
 * 兩種畫面送鍵的方式不同，所以由畫面元件給 `send`：guacd 的修飾鍵是真的按住（down 之後不放），RustDesk 的修飾鍵是
 * 每個鍵附帶的旗標（`send` 忽略修飾鍵本身，打字時讀 `flags()`）。
 * The extra keys row's state, shared by the guacd and RustDesk viewers: the modifiers' three states and "send a
 * key". The two viewers send keys differently, so each gives its own `send`: guacd really holds a modifier down,
 * RustDesk carries modifiers as flags on every key (its `send` ignores modifier keys and typing reads `flags()`).
 */
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { afterKey, heldMods, modFlags, MODS_OFF, tapMod, type DesktopKey, type ModKey, type Mods, type PlainKey } from "@/lib/desktopKeys";

export interface DesktopKeys {
    mods: Mods;
    /** 點了修飾鍵。/ A modifier was tapped. */
    mod: (key: ModKey) => void;
    /** 點了一般鍵（按下再放開，然後放開只套用一次的修飾鍵）。/ A plain key was tapped (down, up, then one-shot modifiers let go). */
    press: (key: PlainKey) => void;
    /** 用原生鍵盤打了一個鍵之後呼叫：放開只套用一次的修飾鍵。/ Call after a key typed on the native keyboard: one-shot modifiers let go. */
    typed: () => void;
    /** 全部放開（收起鍵盤、斷線）。/ Let go of everything (keyboard closed, session over). */
    releaseAll: () => void;
    /** 目前的修飾旗標（RustDesk 打字時用）。/ The modifier flags now (RustDesk's typing reads them). */
    flags: () => ReturnType<typeof modFlags>;
}

export function useDesktopKeys(send: (key: DesktopKey, down: boolean) => void): DesktopKeys {
    const [mods, setMods] = useState<Mods>(MODS_OFF);
    const modsRef = useRef<Mods>(MODS_OFF);
    const lastTap = useRef<Partial<Record<ModKey, number>>>({});
    const sendRef = useRef(send);
    useLayoutEffect(() => {
        sendRef.current = send;
    });
    const set = useCallback((next: Mods) => {
        modsRef.current = next;
        setMods(next);
    }, []);

    const mod = useCallback((key: ModKey) => {
        const now = Date.now();
        const r = tapMod(modsRef.current, key, now - (lastTap.current[key] ?? 0));
        lastTap.current[key] = now;
        if (r.send) sendRef.current(key, r.send === "down");
        set(r.mods);
    }, [set]);
    const typed = useCallback(() => {
        const r = afterKey(modsRef.current);
        if (!r.release.length) return;
        for (const k of r.release) sendRef.current(k, false);
        set(r.mods);
    }, [set]);
    const press = useCallback((key: PlainKey) => {
        sendRef.current(key, true);
        sendRef.current(key, false);
        typed();
    }, [typed]);
    const releaseAll = useCallback(() => {
        const held = heldMods(modsRef.current);
        if (!held.length) return;
        for (const k of held) sendRef.current(k, false);
        set(MODS_OFF);
    }, [set]);
    const flags = useCallback(() => modFlags(modsRef.current), []);

    return { mods, mod, press, typed, releaseAll, flags };
}
