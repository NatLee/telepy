"use client";

/**
 * 觸控裝置上、鍵盤開著時貼在它上方的一排鍵：原生鍵盤沒有的 Esc / Tab / Ctrl / Alt / Shift / ⌘（Win）/ 方向 /
 * Home–End / PgUp–PgDn / Del，以及展開才有的 F1–F12。打字（含輸入法）還是原生鍵盤，這一排不搶焦點
 * （pointerdown 就動作並擋掉預設行為，鍵盤不會收起來）。修飾鍵：點一下只套用在下一個鍵，很快點兩下鎖住。
 * 狀態與送鍵在 hooks/useDesktopKeys.ts，鍵的清單在 lib/desktopKeys.ts。
 * The row of keys above an open keyboard on touch devices: what a phone's keyboard lacks — Esc, Tab, Ctrl, Alt,
 * Shift, ⌘ (Win), arrows, Home–End, PgUp–PgDn, Del, and F1–F12 behind a toggle. Typing (IMEs included) stays with
 * the native keyboard; the row never takes focus (it acts on pointerdown and cancels the default, so the keyboard
 * stays up). A modifier applies to the next key only after one tap and locks after a quick double tap.
 */
import React, { useState } from "react";
import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ChevronDown } from "lucide-react";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { FN_KEYS, type ModKey, type ModState, type PlainKey } from "@/lib/desktopKeys";
import type { DesktopKeys } from "@/hooks/useDesktopKeys";

const KEY = "grid h-9 min-w-9 shrink-0 place-items-center rounded-md px-2 text-sm font-medium select-none active:opacity-80";
const PLAIN = "bg-secondary text-secondary-foreground";
// 隱藏橫向捲軸。/ No horizontal scrollbar.
const ROW = "flex gap-1 overflow-x-auto px-2 py-1.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden";

function modClass(state: ModState): string {
    if (state === "locked") return "bg-primary text-primary-foreground ring-2 ring-primary/40";
    if (state === "armed") return "bg-primary/80 text-primary-foreground";
    return PLAIN;
}

interface Props {
    keys: DesktopKeys;
    /** ⌘（Mac）或 Win：遠端是什麼就寫什麼。/ ⌘ for a Mac, Win otherwise. */
    metaLabel: string;
    /** 收起鍵盤。/ Close the keyboard. */
    onClose: () => void;
    className?: string;
    style?: React.CSSProperties;
    ref?: React.Ref<HTMLDivElement>;
}

export function DesktopKeyBar({ keys, metaLabel, onClose, className, style, ref }: Props) {
    const { t } = useI18n();
    const [fn, setFn] = useState(false);
    // pointerdown 就動作、擋掉預設：焦點留在輸入框，鍵盤不會收起。/ Act on pointerdown and cancel the default: focus stays in the input, the keyboard stays up.
    const fire = (run: () => void) => (e: React.PointerEvent) => {
        e.preventDefault();
        run();
    };
    const plain = (key: PlainKey, label: React.ReactNode, name: string = key) => (
        <button key={key} type="button" className={cn(KEY, PLAIN)} aria-label={name} onPointerDown={fire(() => keys.press(key))}>{label}</button>
    );
    const mod = (key: ModKey, label: string) => (
        <button key={key} type="button" className={cn(KEY, modClass(keys.mods[key]))} aria-label={label} aria-pressed={keys.mods[key] !== "off"} onPointerDown={fire(() => keys.mod(key))}>{label}</button>
    );
    return (
        // data-pad-pass：指標模式不把這裡的觸控當成觸控板。/ data-pad-pass: pointer mode leaves touches here alone.
        <div ref={ref} data-pad-pass role="group" aria-label={t("desktop.keys.label")} className={cn("border-t border-border bg-background", className)} style={style} onMouseDown={(e) => e.preventDefault()}>
            {fn && <div className={cn(ROW, "border-b border-border/60")} style={{ touchAction: "pan-x" }}>{FN_KEYS.map((k) => plain(k, k))}</div>}
            <div className={ROW} style={{ touchAction: "pan-x" }}>
                <button type="button" className={cn(KEY, "text-muted-foreground")} aria-label={t("desktop.keyboard.hide")} title={t("desktop.keyboard.hide")} onPointerDown={fire(onClose)}>
                    <ChevronDown size={18} aria-hidden />
                </button>
                {plain("Escape", "Esc")}
                {plain("Tab", "Tab")}
                {mod("ControlLeft", "Ctrl")}
                {mod("AltLeft", "Alt")}
                {mod("ShiftLeft", "Shift")}
                {mod("MetaLeft", metaLabel)}
                {plain("ArrowLeft", <ArrowLeft size={16} aria-hidden />, "←")}
                {plain("ArrowDown", <ArrowDown size={16} aria-hidden />, "↓")}
                {plain("ArrowUp", <ArrowUp size={16} aria-hidden />, "↑")}
                {plain("ArrowRight", <ArrowRight size={16} aria-hidden />, "→")}
                <button type="button" className={cn(KEY, fn ? "bg-primary/80 text-primary-foreground" : PLAIN)} aria-label="F1–F12" aria-pressed={fn} onPointerDown={fire(() => setFn((v) => !v))}>Fn</button>
                {plain("Home", "Home")}
                {plain("End", "End")}
                {plain("PageUp", "PgUp")}
                {plain("PageDown", "PgDn")}
                {plain("Delete", "Del")}
                {plain("Insert", "Ins")}
            </div>
        </div>
    );
}
