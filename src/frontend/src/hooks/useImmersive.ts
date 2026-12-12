"use client";

/**
 * 遠端畫面的版面（頁面裡 / 佔滿視窗 / 全螢幕）與全螢幕時的系統鍵；規則在 lib/immersive.ts。
 * - 全螢幕的對象是**整個頁面**（`documentElement`），畫面那一塊再用 `fixed inset-0` 蓋滿（蓋住時搬到 `body` 底下，見 CoverHost）：選單、對話框、提示都畫在
 *   `body` 底下，若只把那一塊送進全螢幕，它們就全部看不到。
 * - Chromium 有 Keyboard Lock：全螢幕時 Esc、Alt+Tab、Ctrl+W 這些原本被瀏覽器 / 系統拿走的鍵改送到頁面（也就是遠端），
 *   長按 Esc 才離開。其他瀏覽器沒有，Esc 會直接離開全螢幕。
 * - 瀏覽器不給全螢幕（iPhone 的 Safari 沒有這個 API，或拒絕了）就只佔滿視窗、收起工具列。
 * The layout of a remote picture (in the page / filling the window / full screen) and the system keys while full
 * screen; the rules are in lib/immersive.ts. Full screen is asked for the **whole page** and the picture's block
 * covers it with `fixed inset-0` (moved under `body` while it covers, see CoverHost): menus, dialogs and tooltips are drawn under `body`, so sending only that block
 * to full screen would hide all of them. Chromium's Keyboard Lock then hands Esc, Alt+Tab, Ctrl+W and the like to
 * the page (= the remote), and holding Esc leaves; other browsers leave full screen on Esc. A browser that gives
 * no full screen (iPhone Safari) only fills the window with the toolbar tucked away.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { escGoes, viewOf, type EscGoes, type FullKind, type ViewMode } from "@/lib/immersive";

interface KeyboardLock {
    lock?: (keys?: string[]) => Promise<void>;
    unlock?: () => void;
}
const keyboardLock = (): KeyboardLock | undefined => (navigator as Navigator & { keyboard?: KeyboardLock }).keyboard;

export interface Immersive {
    mode: ViewMode;
    kind: FullKind | null;
    /** 全螢幕（工具列收成連線列）。/ Full screen: the toolbar is the connection bar. */
    full: boolean;
    /** 蓋住整頁（佔滿視窗或全螢幕）。/ The picture covers the page (filling or full screen). */
    covering: boolean;
    /** 「佔滿瀏覽器視窗」的選擇。/ The "fill the browser window" choice. */
    fill: boolean;
    setFill: (on: boolean) => void;
    enterFull: () => void;
    exitFull: () => void;
    toggleFull: () => void;
    /** 系統鍵鎖住了（送到遠端）。/ The system keys are locked (they go to the remote). */
    keysLocked: boolean;
    esc: EscGoes;
}

/** `active` = 有連線中的畫面；沒有了就回到頁面。/ `active` = a picture is on screen; without one the page comes back. */
export function useImmersive(active: boolean): Immersive {
    const [fill, setFillState] = useState(false);
    const [wantFull, setWantFull] = useState(false);
    const [nativeFull, setNativeFull] = useState(false);
    const [keysLocked, setKeysLocked] = useState(false);
    const browserFull = useMediaQuery("(display-mode: fullscreen)") === true;
    // 是我們要的全螢幕（別的東西，例如影片，也可能讓頁面進全螢幕）。/ The full screen is the one we asked for.
    const ownRef = useRef(false);

    // 畫面沒了：選擇歸零（在 render 裡調整，不用 effect）。/ No picture any more: the choices reset (adjusted during render).
    const [wasActive, setWasActive] = useState(active);
    if (wasActive !== active) {
        setWasActive(active);
        if (!active) {
            setFillState(false);
            setWantFull(false);
        }
    }

    useEffect(() => {
        const onChange = () => {
            const on = ownRef.current && document.fullscreenElement === document.documentElement;
            setNativeFull(on);
            if (on) {
                const lock = keyboardLock()?.lock;
                if (lock) lock.call(keyboardLock()).then(() => setKeysLocked(true)).catch(() => setKeysLocked(false));
            } else {
                if (!document.fullscreenElement) ownRef.current = false;
                keyboardLock()?.unlock?.();
                setKeysLocked(false);
            }
        };
        document.addEventListener("fullscreenchange", onChange);
        return () => {
            document.removeEventListener("fullscreenchange", onChange);
            // 離開這一頁：把我們開的全螢幕收掉。/ Leaving the page: end the full screen we started.
            if (ownRef.current && document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
            keyboardLock()?.unlock?.();
            ownRef.current = false;
        };
    }, []);

    // 畫面沒了：離開我們開的全螢幕。/ The picture is gone: leave the full screen we started.
    useEffect(() => {
        if (!active && ownRef.current && document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
    }, [active]);

    const view = useMemo(() => viewOf({ fill: active && fill, wantFull: active && wantFull, nativeFull: active && nativeFull, browserFull }), [active, fill, wantFull, nativeFull, browserFull]);
    const covering = view.mode !== "page";

    // 蓋住整頁時頁面本身不捲動：傳統捲軸會佔掉右邊十幾個像素，畫面框就不是整個螢幕寬了。
    // While covering, the page itself does not scroll: a classic scrollbar would take pixels off the frame's width.
    useEffect(() => {
        if (!covering) return;
        const root = document.documentElement;
        const before = root.style.overflow;
        root.style.overflow = "hidden";
        return () => {
            root.style.overflow = before;
        };
    }, [covering]);

    const enterFull = useCallback(() => {
        const root = document.documentElement;
        if (typeof root.requestFullscreen !== "function") {
            setWantFull(true);
            return;
        }
        ownRef.current = true;
        root.requestFullscreen({ navigationUI: "hide" }).catch(() => {
            ownRef.current = false;
            setWantFull(true);
        });
    }, []);

    const kind = view.kind;
    const exitFull = useCallback(() => {
        setWantFull(false);
        if (ownRef.current && document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
        // 瀏覽器自己的全螢幕我們關不掉：回到頁面裡。/ The browser's own full screen is not ours to end: go back to the page.
        else if (kind === "browser") setFillState(false);
    }, [kind]);

    const full = view.mode === "full";
    const toggleFull = useCallback(() => (full ? exitFull() : enterFull()), [full, exitFull, enterFull]);
    const setFill = useCallback((on: boolean) => setFillState(on), []);

    return { mode: view.mode, kind, full, covering, fill: active && fill, setFill, enterFull, exitFull, toggleFull, keysLocked, esc: escGoes(kind, keysLocked) };
}
