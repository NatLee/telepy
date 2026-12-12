/**
 * 手機鍵盤容器：統一管理定位、可見性、模式切換與高度回報（--kb-offset）。
 * 依模式渲染 AccessoryBar（模式 A：原生鍵盤+特殊鍵列）或 VirtualKeyboard（模式 B：完整鍵盤）。
 *
 * 定位：浮在原生鍵盤上方（bottom = 量測到的原生鍵盤高度）；並把
 * 「原生鍵盤高度 + 本容器高度」寫入 CSS 變數 --kb-offset，供終端機容器保留底部空間。
 *
 * 控制列（收起 + 原生 / 完整）在**最下面**，打字的鍵在它上面：iPhone 連點兩下螢幕最底緣會叫出「打字給 Siri」，
 * 網頁關不掉這個手勢，而空白鍵、Return、方向鍵正是會連按的鍵（原本離螢幕底只有 10px，打兩個空白就中）。
 * iPhone 自己的鍵盤也是這樣排：最下面一列只有地球與麥克風，打字鍵離底緣很遠。控制列一次只按一下，放在那裡不會誤觸。
 * The control row (hide + Native / Full) is the **bottom** row and the typing keys sit above it: on an iPhone a
 * double tap on the screen's bottom edge opens Type to Siri, a page cannot switch that gesture off, and space,
 * Return and the arrows are exactly the keys that get tapped twice (they used to be 10px from the bottom of the
 * screen, so two spaces did it). The phone's own keyboard is laid out the same way: its last row holds only the
 * globe and the microphone. The controls are tapped once at a time, so they are safe down there.
 */
import React, { useEffect, useRef } from "react";
import { ChevronDown, ChevronUp, Keyboard, Type } from "lucide-react";
import { cn } from "@/lib/utils";
import { AccessoryBar } from "@/components/tunnels/AccessoryBar";
import { VirtualKeyboard } from "@/components/tunnels/VirtualKeyboard";
import { useKeyboardViewport } from "@/hooks/useKeyboardViewport";
import type { KeyboardController, KeyboardMode } from "@/hooks/useKeyboardController";
import { useI18n } from "@/lib/i18n";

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
                    <>
                        {mode === "accessory" ? (
                            <AccessoryBar controller={controller} />
                        ) : (
                            <VirtualKeyboard controller={controller} isExpanded={expanded} onToggleExpand={() => setExpanded(!expanded)} />
                        )}
                        {/* 控制列：收起 + 模式切換（Native / Full）；在最下面，理由見檔頭。/ The controls, last on purpose (see the top of the file). */}
                        <div className="flex items-center justify-between px-2 h-9" data-kbd-controls>
                            <button
                                aria-label={t("kbd.hideKeyboard")}
                                onPointerDown={(e) => { e.preventDefault(); collapse(); }}
                                className="h-7 w-9 flex items-center justify-center rounded text-muted-foreground active:bg-muted/60"
                            >
                                <ChevronDown size={18} />
                            </button>

                            <div className="flex items-center gap-0.5 bg-muted/60 rounded-md p-0.5">
                                <button
                                    aria-label={t("kbd.nativeAria")}
                                    aria-pressed={mode === "accessory"}
                                    onPointerDown={(e) => { e.preventDefault(); triggerHaptic(); setMode("accessory"); }}
                                    className={cn(
                                        "h-6 px-2.5 rounded flex items-center gap-1 text-[0.75rem] font-medium transition-colors",
                                        mode === "accessory" ? "bg-background shadow text-foreground" : "text-muted-foreground"
                                    )}
                                >
                                    <Type size={13} /> {t("kbd.native")}
                                </button>
                                <button
                                    aria-label={t("kbd.fullAria")}
                                    aria-pressed={mode === "full"}
                                    onPointerDown={(e) => { e.preventDefault(); triggerHaptic(); setMode("full"); }}
                                    className={cn(
                                        "h-6 px-2.5 rounded flex items-center gap-1 text-[0.75rem] font-medium transition-colors",
                                        mode === "full" ? "bg-background shadow text-foreground" : "text-muted-foreground"
                                    )}
                                >
                                    <Keyboard size={13} /> {t("kbd.full")}
                                </button>
                            </div>
                        </div>
                    </>
                )}
            </div>
        </div>
    );
}
