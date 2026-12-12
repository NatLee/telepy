"use client";

/**
 * 遠端畫面的工具列（遠端桌面與遠端瀏覽器共用）。平常就是版面裡的一列；**全螢幕時離開版面**，變成貼在螢幕上緣的連線列：
 * 收起來時只留頂端中央一個小把手，滑鼠在把手上停一下或點它才滑出來，離開後收回去；可以釘住。這樣畫面框就是整個螢幕，
 * 跟著框走的遠端要到的才是螢幕的解析度（工具列留在版面裡的話，1920×1080 的螢幕只會要到 1920×1036）。
 * 把手只佔中央一小塊，不是整條上緣：遠端自己的東西（瀏覽器分頁、macOS 選單列）也在上緣，整條都會叫出連線列就沒辦法點它們。
 * The toolbar of a remote picture (remote desktop and remote browser). Normally a row in the layout; **in full
 * screen it leaves the layout** and becomes a connection bar at the screen's top edge: tucked away with only a
 * small handle at the top centre, sliding out when the pointer rests on the handle or taps it, and going back
 * once the pointer leaves; it can be pinned. That makes the picture frame the whole screen, so a remote that
 * follows the frame gets the screen's resolution (with the toolbar in the layout a 1920×1080 screen asked for
 * 1920×1036). The handle is a small spot, not the whole top edge: the remote's own things (browser tabs, the
 * macOS menu bar) live at that edge too and must stay clickable. 時機的規則在 lib/immersive.ts 的 `barStep`。
 */
import React, { useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";
import { Pin, PinOff } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { BAR_HIDDEN, barStep, type FullKind } from "@/lib/immersive";
import type { TranslationKey } from "@/locales/en";

/** 全螢幕時連線列底下那行說明：按鍵去哪、怎麼離開。/ The bar's note in full screen: where keys go and how to leave. */
export function viewNoteKey(kind: FullKind | null, keysLocked: boolean): TranslationKey | null {
    if (kind === "native") return keysLocked ? "remoteView.keys.locked" : "remoteView.keys.escLeaves";
    if (kind === "browser") return "remoteView.keys.browser";
    if (kind === "window") return "remoteView.keys.window";
    return null;
}

/** 釘住的選擇留在這台裝置上（跟螢幕大小有關：大螢幕才釘得起）。/ The pin stays on this device: it depends on its screen. */
const PIN_KEY = "telepy.remoteBarPinned";
/** 連線列裡開著的選單 / 彈出框的按鈕。/ A trigger inside the bar whose menu or popover is open. */
const OPEN_TRIGGER = '[aria-expanded="true"]';
/** 畫在 body 底下、屬於連線列的東西：選單、彈出框、對話框。/ What the bar draws under body: menus, popovers, dialogs. */
const PORTALLED = '[role="menu"], [role="dialog"], [role="listbox"], [data-radix-popper-content-wrapper]';

interface Props {
    /** 全螢幕：離開版面、貼在上緣。/ Full screen: out of the layout, at the top edge. */
    full: boolean;
    /** 工具列那一列的 class（兩種狀態共用）。/ The toolbar row's classes, in both states. */
    className?: string;
    children: React.ReactNode;
    /** 工具列下面的列（例如遠端剪貼簿）。/ Rows under the toolbar (the remote clipboard strip). */
    below?: React.ReactNode;
    /** 全螢幕時連線列底下的一行說明：按鍵去哪、怎麼離開。/ One line under the bar in full screen: where keys go, how to leave. */
    note?: React.ReactNode;
    /** 連線列收起時焦點還在它裡面：把焦點還給畫面。/ The bar hid while holding focus: give it back to the picture. */
    onHidden?: () => void;
}

export function ConnectionBar({ full, className, children, below, note, onHidden }: Props) {
    const { t } = useI18n();
    const [state, dispatch] = useReducer(barStep, BAR_HIDDEN);
    // 釘住只影響全螢幕時的畫面（一開始不會是全螢幕），所以直接從 localStorage 起始，不會和伺服器算的 HTML 不一樣。
    // The pin only matters in full screen (never the first render), so starting from localStorage cannot mismatch the server's HTML.
    const [pinned, setPinned] = useState(() => {
        try {
            return typeof window !== "undefined" && localStorage.getItem(PIN_KEY) === "1";
        } catch {
            return false;
        }
    });
    const panelRef = useRef<HTMLDivElement | null>(null);
    const handleRef = useRef<HTMLButtonElement | null>(null);
    const touchRef = useRef(false);
    const hiddenRef = useRef(onHidden);
    useLayoutEffect(() => {
        hiddenRef.current = onHidden;
    });

    const togglePin = () => {
        const next = !pinned;
        setPinned(next);
        try {
            if (next) localStorage.setItem(PIN_KEY, "1");
            else localStorage.removeItem(PIN_KEY);
        } catch {
            /* ignore */
        }
    };

    // 進全螢幕：先露出幾秒。/ Entering full screen: show for a few seconds.
    useEffect(() => {
        if (full) dispatch({ type: "enter", at: Date.now() });
    }, [full]);

    // 排定的顯示 / 收起。/ The scheduled show / hide.
    useEffect(() => {
        if (!full || state.due === null) return;
        const id = setTimeout(() => {
            const busy = !!panelRef.current?.querySelector(OPEN_TRIGGER) || !!document.querySelector('[role="dialog"]');
            dispatch({ type: "tick", at: Date.now(), busy });
        }, Math.max(0, state.due - Date.now()));
        return () => clearTimeout(id);
    }, [full, state.due, state.next]);

    // 碰了遠端畫面：收起（選單、對話框裡的點擊不算）。/ A press on the picture hides the bar (not one inside its menus or dialogs).
    useEffect(() => {
        if (!full) return;
        const onDown = (e: PointerEvent) => {
            const target = e.target as Element | null;
            if (!target || panelRef.current?.contains(target) || handleRef.current?.contains(target) || target.closest(PORTALLED)) return;
            dispatch({ type: "away", at: Date.now() });
        };
        document.addEventListener("pointerdown", onDown, true);
        return () => document.removeEventListener("pointerdown", onDown, true);
    }, [full]);

    const shown = full && (pinned || state.shown);
    // 收起時焦點還在裡面（剛按過按鈕）：還給畫面，不然接下來打的字到不了遠端。收起的那一刻面板變成 inert，
    // 瀏覽器可能已經把焦點丟回 body，所以「焦點不在任何東西上」也算。
    // Hidden while holding focus (a button was just pressed): hand it back, or what is typed next never reaches the
    // remote. The panel turns inert as it hides and the browser may already have dropped focus to body, so "focus on
    // nothing" counts too.
    const wasShown = useRef(false);
    useEffect(() => {
        const active = document.activeElement;
        if (wasShown.current && !shown && full && (!active || active === document.body || panelRef.current?.contains(active))) hiddenRef.current?.();
        wasShown.current = shown;
    }, [shown, full]);

    // 兩種狀態用同一棵樹（不在版面裡時外層是 `display: contents`）：切換全螢幕不會把工具列裡的元件重新掛載。
    // One tree for both states (`display: contents` wrappers while in the layout), so toggling never remounts the toolbar.
    return (
        <div
            data-connection-bar={full ? (shown ? "shown" : "hidden") : undefined}
            className={cn(
                full
                    ? "pointer-events-none absolute inset-x-0 top-0 z-20 flex flex-col items-center transition-transform duration-200 ease-out [--handle:0.625rem] motion-reduce:transition-none pointer-coarse:[--handle:1.25rem]"
                    : "contents",
                full && !shown && "-translate-y-[calc(100%-var(--handle))]",
            )}
        >
            <div
                ref={panelRef}
                inert={full && !shown}
                onPointerEnter={() => { if (full) dispatch({ type: "over", at: Date.now() }); }}
                onPointerLeave={(e) => { if (full && e.pointerType === "mouse") dispatch({ type: "out", at: Date.now() }); }}
                className={full ? cn("pointer-events-auto w-fit max-w-full overflow-hidden rounded-b-xl border border-t-0 border-border bg-card text-card-foreground", shown && "shadow-pop") : "contents"}
            >
                <div className={className}>
                    {children}
                    {full && (
                        <button
                            type="button"
                            onClick={togglePin}
                            aria-pressed={pinned}
                            title={t(pinned ? "remoteView.bar.unpin" : "remoteView.bar.pin")}
                            aria-label={t(pinned ? "remoteView.bar.unpin" : "remoteView.bar.pin")}
                            className={cn("grid size-8 shrink-0 place-items-center rounded-md hover:bg-muted", pinned ? "text-foreground" : "text-muted-foreground")}
                        >
                            {pinned ? <PinOff size={15} aria-hidden /> : <Pin size={15} aria-hidden />}
                        </button>
                    )}
                </div>
                {/* 全螢幕時連線列的寬度 = 工具列那一列的寬度。下面的列（遠端剪貼簿的文字可以很長）和說明都不參與決定寬度
                    （`w-0 min-w-full`：自己算 0、再撐到父層那麼寬），不然遠端一複製東西，整條就忽然變寬。
                    In full screen the bar is as wide as its toolbar row. The rows below (the remote clipboard's text can be
                    long) and the note take no part in that (`w-0 min-w-full`: nothing by themselves, then stretched to the
                    parent), or the whole bar would jump wider the moment something is copied on the remote. */}
                <div className={full ? "w-0 min-w-full" : "contents"}>{below}</div>
                {full && note && <p className="w-0 min-w-full border-t border-border bg-surface px-3 py-1.5 text-center text-xs text-balance text-muted-foreground">{note}</p>}
            </div>
            {full && <button
                ref={handleRef}
                type="button"
                aria-expanded={shown}
                aria-label={t(shown ? "remoteView.bar.hide" : "remoteView.bar.show")}
                title={t(shown ? "remoteView.bar.hide" : "remoteView.bar.show")}
                onPointerDown={(e) => { touchRef.current = e.pointerType !== "mouse"; }}
                onPointerEnter={(e) => { if (e.pointerType === "mouse") dispatch({ type: "handle", at: Date.now() }); }}
                onPointerLeave={(e) => { if (e.pointerType === "mouse") dispatch({ type: "out", at: Date.now() }); }}
                onClick={() => { if (!pinned) dispatch({ type: "tap", at: Date.now(), touch: touchRef.current }); }}
                className="pointer-events-auto grid h-(--handle) w-16 place-items-center rounded-b-md border border-t-0 border-border bg-card/85 text-muted-foreground hover:bg-card pointer-coarse:w-24"
            >
                <span className="h-0.5 w-6 rounded-full bg-current opacity-70" aria-hidden />
            </button>}
        </div>
    );
}
