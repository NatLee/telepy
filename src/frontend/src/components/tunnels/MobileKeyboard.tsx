/**
 * 手機鍵盤容器：統一管理定位、可見性、模式切換與高度回報（--kb-offset）。
 * 依模式渲染 AccessoryBar（模式 A：原生鍵盤+特殊鍵列）或 VirtualKeyboard（模式 B：完整鍵盤）。
 *
 * 定位：浮在原生鍵盤上方（bottom = 量測到的原生鍵盤高度）；並把
 * 「原生鍵盤高度 + 本容器高度」寫入 CSS 變數 --kb-offset，供終端機容器保留底部空間。
 *
 * 打字的鍵不碰螢幕最底緣：iPhone 連點兩下最底緣會叫出「打字給 Siri」，網頁關不掉這個手勢，而空白鍵、Return、方向鍵
 * 正是會連按的鍵（原本離螢幕底只有 10px，打兩個空白就中）。所以：
 * - 完整鍵盤：最後一列只有兩個圖示，左下「換成手機的鍵盤」（地球）、右下「收起」，和 iPhone 自己的鍵盤一樣
 *   （它的最後一列是地球與麥克風）。沒有文字、沒有分段切換：那看起來像貼上去的工具列。
 * - 特殊鍵列（手機鍵盤開著時）：不另外佔一列。「換成完整鍵盤」釘在這一列右端，「收起」排在最後一個鍵後面。
 * - 特殊鍵列在螢幕底（手機鍵盤沒開）：安裝成 App 時頁面一路到螢幕底，下面留一段給 home 橫條的空白（BUFFER）。
 * Typing keys stay off the screen's bottom edge: on an iPhone a double tap there opens Type to Siri, a page cannot
 * switch that gesture off, and space, Return and the arrows are the keys tapped twice (they used to be 10px from
 * the bottom, so two spaces did it). So: the full keyboard ends with a row of two icons, "the phone's keyboard"
 * (globe) bottom left and "hide" bottom right, as the phone's own keyboard does (globe and microphone); no words
 * and no segmented switch, which read as a toolbar stuck on. The accessory bar takes no extra row while the
 * phone's keyboard is open: "full keyboard" is pinned at its right end and "hide" follows its last key. When the
 * bar is at the bottom of the screen (phone keyboard closed) and the app is installed, the page runs to the
 * screen's edge, so a blank strip for the home indicator goes under it (BUFFER).
 */
import React, { useEffect, useRef } from "react";
import { ChevronDown, ChevronUp, Globe, Keyboard } from "lucide-react";
import { cn } from "@/lib/utils";
import { ACCESSORY_KEY, AccessoryBar } from "@/components/tunnels/AccessoryBar";
import { VirtualKeyboard } from "@/components/tunnels/VirtualKeyboard";
import { useKeyboardViewport } from "@/hooks/useKeyboardViewport";
import type { KeyboardController, KeyboardMode } from "@/hooks/useKeyboardController";
import { useI18n } from "@/lib/i18n";

// 安裝成 App 時特殊鍵列下面的空白：home 橫條那一帶（34pt），或系統報的安全區。
// The blank under the accessory bar in the installed app: the home indicator's area (34pt) or the reported inset.
const BUFFER = "hidden h-[max(env(safe-area-inset-bottom),2.125rem)] [@media(display-mode:standalone)]:block";
const CORNER = "grid size-10 place-items-center rounded-md text-muted-foreground active:bg-muted/60";

function triggerHaptic() {
    navigator.vibrate?.(10);
}

interface MobileKeyboardProps {
    controller: KeyboardController;
    mode: KeyboardMode;
    setMode: (m: KeyboardMode) => void;
    isVisible: boolean;      // 僅在 Terminal 分頁顯示
    expanded: boolean;       // 模式 B 的 QWERTY 展開狀態
    setExpanded: (v: boolean) => void;
}

export function MobileKeyboard({ controller, mode, setMode, isVisible, expanded, setExpanded }: MobileKeyboardProps) {
    const { t } = useI18n();
    const nativeKbHeight = useKeyboardViewport();
    const contentRef = useRef<HTMLDivElement>(null);
    const lastOpenMode = useRef<KeyboardMode>(mode === "hidden" ? "accessory" : mode);

    // 記住最後一次非 hidden 的模式，供收起後還原（在 effect 內更新 ref，避免 render 期間寫入）。
    useEffect(() => {
        if (mode !== "hidden") lastOpenMode.current = mode;
    }, [mode]);

    // 回報鍵盤總佔用高度到 --kb-offset：原生鍵盤高度 + 本容器高度（僅手機、僅可見時）。
    useEffect(() => {
        const root = document.documentElement;
        const apply = () => {
            if (!isVisible || window.innerWidth >= 768) {
                root.style.setProperty("--kb-offset", "0px");
                return;
            }
            const self = contentRef.current?.offsetHeight ?? 0;
            root.style.setProperty("--kb-offset", `${nativeKbHeight + self}px`);
        };
        apply();
        const ro = new ResizeObserver(apply);
        if (contentRef.current) ro.observe(contentRef.current);
        window.addEventListener("resize", apply);
        return () => {
            ro.disconnect();
            window.removeEventListener("resize", apply);
            root.style.setProperty("--kb-offset", "0px");
        };
    }, [isVisible, nativeKbHeight, mode, expanded]);

    const collapse = () => { triggerHaptic(); setMode("hidden"); };
    const restore = () => { triggerHaptic(); setMode(lastOpenMode.current); };

    // z-40:蓋過終端機(斷線遮罩 z-20、手機檔案頁 z-30),但在對話框 / 側欄抽屜(z-50)之下;
    // 原本的 z-[100] 會蓋住底部 sheet 的下半與按鈕列。
    // z-40: above the terminal (disconnected overlay z-20, phone files view z-30) but under dialogs and the
    // nav drawer (z-50); the old z-[100] covered the bottom of every bottom sheet, footer buttons included.
    return (
        <div
            className={cn(
                "md:hidden absolute left-0 w-full z-40 transition-transform duration-300 ease-in-out",
                isVisible ? "translate-y-0" : "translate-y-full pointer-events-none"
            )}
            style={{ bottom: nativeKbHeight }}
        >
            {/* 底部安全區算在這一塊裡：有底色，也算進 --kb-offset（原本在外層，終端機少留了這一段）。
                The bottom safe area belongs to this box: painted, and counted in --kb-offset (it used to sit on the
                wrapper, so the terminal kept that much too little room). */}
            <div ref={contentRef} className="w-full bg-background border-t border-border shadow-[0_-4px_20px_rgba(0,0,0,0.6)]" style={{ paddingBottom: "env(safe-area-inset-bottom)" }}>
                {mode === "hidden" ? (
                    <button
                        aria-label={t("kbd.showKeyboard")}
                        onPointerDown={(e) => { e.preventDefault(); restore(); }}
                        className="flex items-center justify-center gap-1.5 w-full h-9 text-xs font-medium text-muted-foreground active:bg-muted/60"
                    >
                        <ChevronUp size={16} /> {t("kbd.keyboard")}
                    </button>
                ) : (
                    mode === "accessory" ? (
                        <>
                            <AccessoryBar
                                controller={controller}
                                pinned={
                                    <button aria-label={t("kbd.fullAria")} title={t("kbd.fullAria")} className={cn(ACCESSORY_KEY, "text-muted-foreground active:bg-muted/60")} onPointerDown={(e) => { e.preventDefault(); triggerHaptic(); setMode("full"); }}>
                                        <Keyboard size={20} />
                                    </button>
                                }
                                last={
                                    <button aria-label={t("kbd.hideKeyboard")} title={t("kbd.hideKeyboard")} className={cn(ACCESSORY_KEY, "text-muted-foreground active:bg-muted/60")} onPointerDown={(e) => { e.preventDefault(); collapse(); }}>
                                        <ChevronDown size={18} />
                                    </button>
                                }
                            />
                            {nativeKbHeight === 0 && <div className={BUFFER} data-kbd-buffer aria-hidden />}
                        </>
                    ) : (
                        <>
                            <VirtualKeyboard controller={controller} isExpanded={expanded} onToggleExpand={() => setExpanded(!expanded)} />
                            {/* 最後一列：只有這兩個圖示（理由見檔頭）。/ The last row: these two icons only (see the top of the file). */}
                            <div className="-mt-1 flex h-10 items-center justify-between px-2" data-kbd-controls>
                                <button aria-label={t("kbd.nativeAria")} title={t("kbd.nativeAria")} className={CORNER} onPointerDown={(e) => { e.preventDefault(); triggerHaptic(); setMode("accessory"); }}>
                                    <Globe size={22} strokeWidth={1.75} />
                                </button>
                                <button aria-label={t("kbd.hideKeyboard")} title={t("kbd.hideKeyboard")} className={CORNER} onPointerDown={(e) => { e.preventDefault(); collapse(); }}>
                                    <ChevronDown size={24} strokeWidth={1.75} />
                                </button>
                            </div>
                        </>
                    )
                )}
            </div>
        </div>
    );
}
