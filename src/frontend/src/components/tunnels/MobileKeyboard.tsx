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
import React, { useEffect, useRef, useSyncExternalStore, type RefObject } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, ChevronUp, Globe, Keyboard } from "lucide-react";
import { cn } from "@/lib/utils";
import { ACCESSORY_KEY, AccessoryBar } from "@/components/tunnels/AccessoryBar";
import { VirtualKeyboard } from "@/components/tunnels/VirtualKeyboard";
import { KeyboardReadout } from "@/components/tunnels/KeyboardReadout";
import { useKeyboardViewport } from "@/hooks/useKeyboardViewport";
import { useStillPage } from "@/hooks/useStillPage";
import { reserveBelow } from "@/lib/keyboardViewport";
import type { KeyboardController, KeyboardMode } from "@/hooks/useKeyboardController";
import { useI18n } from "@/lib/i18n";

// 安裝成 App 時鍵盤最下面的空白：home 橫條那一帶（34pt），或系統報的安全區。用 px 不用 rem：home 橫條不跟著「顯示大小」變。
// The blank at the keyboard's bottom in the installed app: the home indicator's area (34pt) or the reported inset.
// px, not rem: the home indicator does not grow with the display-size setting.
const BUFFER = "hidden h-[max(env(safe-area-inset-bottom),34px)] [@media(display-mode:standalone)]:block";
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
    /** 終端機那一塊（底部留空間的那個元素）。/ The terminal's area (the element that keeps room at its bottom). */
    areaRef: RefObject<HTMLElement | null>;
}

const noSubscribe = () => () => undefined;

export function MobileKeyboard({ controller, mode, setMode, isVisible, expanded, setExpanded, areaRef }: MobileKeyboardProps) {
    const { t } = useI18n();
    const viewport = useKeyboardViewport();
    // 整頁不會被手指拖動：拖得動時，鍵盤開著的可見範圍跟著移、特殊鍵列追著跳，鍵盤收著時特殊鍵列被拉出畫面。
    // The page cannot be dragged: when it could, the visible area under an open keyboard moved with the key bar chasing it, and with the keyboard closed the bar was pulled off screen.
    useStillPage();
    const nativeKbOpen = viewport?.open ?? false;
    const visibleBottom = viewport?.bottom ?? null;
    const covered = viewport?.covered ?? 0;
    // 只在瀏覽器裡畫（portal 到 body）。/ Drawn in the browser only (portalled to body).
    const inBrowser = useSyncExternalStore(noSubscribe, () => true, () => false);
    const contentRef = useRef<HTMLDivElement>(null);
    const lastOpenMode = useRef<KeyboardMode>(mode === "hidden" ? "accessory" : mode);

    // 記住最後一次非 hidden 的模式，供收起後還原（在 effect 內更新 ref，避免 render 期間寫入）。
    useEffect(() => {
        if (mode !== "hidden") lastOpenMode.current = mode;
    }, [mode]);

    // --kb-offset = 終端機底下要留的空間：它的底 − 特殊鍵列的頂，都在畫面上量（文件捲動時也重量）。
    // --kb-offset = the room under the terminal: its bottom minus the bar's top, both measured on screen (again on scroll).
    useEffect(() => {
        const root = document.documentElement;
        const apply = () => {
            const area = areaRef.current;
            const bar = contentRef.current;
            if (!isVisible || window.innerWidth >= 768 || !area || !bar || visibleBottom === null) {
                root.style.setProperty("--kb-offset", "0px");
                return;
            }
            // 特殊鍵列的頂用「底緣 − 自己的高度」算，不量它的框：滑入動畫的 transform 會讓量到的位置偏低，動畫結束後也沒有事件再量一次。
            // The bar's top is the edge minus its own height, not its measured box: the slide-in transform makes the box read low, and nothing fires again when it ends.
            const reserve = reserveBelow(area.getBoundingClientRect().bottom, visibleBottom - bar.offsetHeight);
            root.style.setProperty("--kb-offset", `${reserve}px`);
        };
        apply();
        const ro = new ResizeObserver(apply);
        if (contentRef.current) ro.observe(contentRef.current);
        if (areaRef.current) ro.observe(areaRef.current, { box: "border-box" });
        window.addEventListener("resize", apply);
        window.addEventListener("scroll", apply, { passive: true });
        return () => {
            ro.disconnect();
            window.removeEventListener("resize", apply);
            window.removeEventListener("scroll", apply);
            root.style.setProperty("--kb-offset", "0px");
        };
    }, [isVisible, visibleBottom, covered, mode, expanded, areaRef]);

    const collapse = () => { triggerHaptic(); setMode("hidden"); };
    const restore = () => { triggerHaptic(); setMode(lastOpenMode.current); };

    // z-40:蓋過終端機(斷線遮罩 z-20、手機檔案頁 z-30),但在對話框 / 側欄抽屜(z-50)之下;
    // 原本的 z-[100] 會蓋住底部 sheet 的下半與按鈕列。
    // z-40: above the terminal (disconnected overlay z-20, phone files view z-30) but under dialogs and the
    // nav drawer (z-50); the old z-[100] covered the bottom of every bottom sheet, footer buttons included.
    // 貼在看得到的底緣（fixed + visualViewport），不貼在容器底：iPhone 鍵盤開著時文件會捲、100dvh 也不一定等於 innerHeight。
    // 放在 body 底下：iPhone 的 WebKit 會把 fixed 元素裁在 overflow-hidden 的外層裡（見 CoverHost）。
    // Pinned to the visible bottom edge (fixed + visualViewport), not to the container: with the keyboard open an
    // iPhone scrolls the document and 100dvh need not equal innerHeight. Under body: iPhone WebKit clips a fixed
    // element to overflow-hidden ancestors (see CoverHost).
    if (!inBrowser || visibleBottom === null) return null;
    return createPortal(
        <>
        <KeyboardReadout />
        <div
            className={cn("md:hidden fixed left-0 top-0 w-full z-40 transition-transform duration-300 ease-in-out", !isVisible && "pointer-events-none")}
            style={{ top: visibleBottom, transform: isVisible ? "translateY(-100%)" : "translateY(0)" }}
            data-mobile-keyboard
            inert={!isVisible}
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
                {/* iPhone 瀏覽器分頁鍵盤上方那條網址列蓋住的一段：只有底色，按鍵留在它上面（lib/keyboardViewport.ts）。
                    The band the iPhone browser's strip above the keyboard covers: colour only, the keys stay above it. */}
                {covered > 0 && <div style={{ height: covered }} data-kbd-covered aria-hidden />}
            </div>
        </div>
        </>,
        document.body,
    );
}
