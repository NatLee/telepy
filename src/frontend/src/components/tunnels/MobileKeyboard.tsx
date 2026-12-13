/**
 * 手機鍵盤容器：統一管理定位、可見性、模式切換與高度回報（--kb-offset）。
 * 依模式渲染 AccessoryBar（模式 A：原生鍵盤+特殊鍵列）或 VirtualKeyboard（模式 B：完整鍵盤）。
 *
 * 定位：浮在原生鍵盤上方（bottom = 量測到的原生鍵盤高度）；並把
 * 「原生鍵盤高度 + 本容器高度」寫入 CSS 變數 --kb-offset，供終端機容器保留底部空間。
 *
 * 螢幕最底下那一段（home 橫條、圓角）不放任何東西：
 * - iPhone 連點兩下最底緣會叫出「打字給 Siri」，網頁關不掉；空白鍵、Return、方向鍵正是會連按的鍵。
 * - 左下、右下角會被螢幕的圓角切掉，放在那裡的按鈕缺一塊。
 * - Apple 的版面準則：底部安全區留給 home 橫條，互動元件不放在螢幕最底與角落；自訂的底部列把底色延伸到螢幕邊，
 *   內容留在安全區內。終端機 App（Termius、Blink）的作法也一樣：控制放在鍵盤**上緣**那一列。
 * 所以：安裝成 App 時（頁面一路到螢幕底）鍵盤最下面是一段只有底色的空白（BUFFER）；控制都在上緣：
 * 完整鍵盤 = 把手那一列的左（收起）右（換成手機的鍵盤）；特殊鍵列 = 右端釘著「換成完整鍵盤」，「收起」排在最後一個鍵後面。
 * 兩種模式的「換鍵盤」都在鍵盤的右上角，切換時按鈕不換位置。
 * Nothing goes in the last strip of the screen (home indicator, rounded corners): a double tap on the bottom edge
 * of an iPhone opens Type to Siri and a page cannot switch that off, while space, Return and the arrows are the
 * keys tapped twice; the bottom corners are cut by the display's curve, so a button there loses a piece; and
 * Apple's layout guidance keeps the bottom safe area for the home indicator and interactive controls out of the
 * screen's bottom and corners, with a custom bar's background running to the edge and its content inside the
 * safe area. Terminal apps (Termius, Blink) do the same: controls sit in the row on the keyboard's **top** edge.
 * So in the installed app (where the page runs to the screen's edge) the keyboard ends with a blank strip of its
 * own colour (BUFFER), and the controls are on top: the full keyboard has hide left and "the phone's keyboard"
 * right of its handle; the accessory bar has "full keyboard" pinned at its right end and "hide" after its last
 * key. Both modes' switch is the keyboard's top right corner, so it does not move when you switch.
 */
import React, { useEffect, useRef } from "react";
import { ChevronDown, ChevronUp, Globe, Keyboard } from "lucide-react";
import { cn } from "@/lib/utils";
import { ACCESSORY_KEY, AccessoryBar } from "@/components/tunnels/AccessoryBar";
import { VirtualKeyboard } from "@/components/tunnels/VirtualKeyboard";
import { useKeyboardViewport } from "@/hooks/useKeyboardViewport";
import type { KeyboardController, KeyboardMode } from "@/hooks/useKeyboardController";
import { useI18n } from "@/lib/i18n";

// 安裝成 App 時鍵盤最下面的空白：home 橫條那一帶（34pt），或系統報的安全區。
// The blank at the keyboard's bottom in the installed app: the home indicator's area (34pt) or the reported inset.
const BUFFER = "hidden h-[max(env(safe-area-inset-bottom),2.125rem)] [@media(display-mode:standalone)]:block";
const CONTROL = "grid size-8 shrink-0 place-items-center rounded-md text-muted-foreground active:bg-muted/60";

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
    const { open: nativeKbOpen, offset: nativeKbHeight } = useKeyboardViewport();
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
            {/* 這一塊有底色，也是 --kb-offset 量的那一塊：最下面的空白（BUFFER）算在裡面。
                This box is painted and is what --kb-offset measures: the blank at the bottom (BUFFER) is inside it. */}
            <div ref={contentRef} className="w-full bg-background border-t border-border shadow-[0_-4px_20px_rgba(0,0,0,0.6)]">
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
                        </>
                    ) : (
                        <VirtualKeyboard
                            controller={controller}
                            isExpanded={expanded}
                            onToggleExpand={() => setExpanded(!expanded)}
                            leading={
                                <button aria-label={t("kbd.hideKeyboard")} title={t("kbd.hideKeyboard")} className={CONTROL} onPointerDown={(e) => { e.preventDefault(); collapse(); }}>
                                    <ChevronDown size={20} />
                                </button>
                            }
                            trailing={
                                <button aria-label={t("kbd.nativeAria")} title={t("kbd.nativeAria")} className={CONTROL} onPointerDown={(e) => { e.preventDefault(); triggerHaptic(); setMode("accessory"); }}>
                                    <Globe size={20} />
                                </button>
                            }
                        />
                    )
                )}
                {/* 看鍵盤開著沒，不看抬多少：捲到底時抬 0，鍵盤還是開著。/ Open or not, not the lift: scrolled to the bottom the lift is 0 with the keyboard open. */}
                {!nativeKbOpen && <div className={BUFFER} data-kbd-buffer aria-hidden />}
            </div>
        </div>
    );
}
