"use client";

/**
 * 全站對話框外殼:標題列(可選圖示與副標)、可選的工具列(分頁 / 篩選,固定不捲動)、可捲動內容、底部按鈕列。
 * 手機上變成從底部滑出的 sheet。
 * App-wide dialog shell: header (optional icon tile + description), an optional non-scrolling toolbar
 * row (tabs / filters), scrolling body, footer bar. On phones it becomes a bottom sheet.
 *
 * 工具列獨立成一列而不是放在內容裡:內容區是 flex 子項且會捲動,分頁放在裡面時會被擠扁或捲出視野
 * (「目標主機連線腳本」的分頁就是這樣消失的)。
 * The toolbar is its own row rather than part of the body: the body is a shrinking, scrolling flex
 * child, and tabs placed inside it got squashed or scrolled away (how the script dialog lost its tabs).
 *
 * 開啟時焦點放在對話框本身而不是第一個按鈕(關閉鈕):不會一打開就亮出焦點框,Tab 仍可依序進入;
 * 需要直接打字的表單在欄位上加 autoFocus 即可(Radix 看到內部已有焦點就不再搶),從另一個對話框裡打開的也是。
 * On open, focus lands on the panel itself instead of the first tabbable (the close button), so no
 * focus ring flashes on open; Tab still walks in order. Forms that want typing right away put
 * autoFocus on the field — Radix leaves an already-focused descendant alone — also in a dialog opened from another one.
 *
 * 內容區是對話框裡唯一會捲動的地方:不要在裡面再放固定高度的捲動框(看不出來能捲,內容像被切掉)。
 * 內容超出時,底部會浮出「往下還有」提示,點一下捲到底。
 * The body is the only scrolling area in a dialog: never nest a fixed-height scroll box inside it (it
 * doesn't read as scrollable and the content looks cut off). When the body overflows, a "More below"
 * cue floats at the bottom; clicking it scrolls to the end.
 *
 * 手機上固定的部分越少越好（使用者放大到 130% 時，固定的標題列與底部按鈕列曾吃掉大半個畫面）：說明文字移進內容區最上面
 * 跟著捲走、標題左邊的圖示方塊不顯示、`fixedHeight` 的對話框佔滿整個螢幕。
 * On phones the fixed parts stay as small as possible (at 130 % display size the fixed header and footer used to
 * take most of the screen): the description moves to the top of the body and scrolls away, the icon tile is hidden,
 * and `fixedHeight` dialogs fill the whole screen.
 *
 * 設定類的分頁對話框用 `nav`(桌面在內容左側的一欄、手機在內容上方的一列,不跟著內容捲)加 `fixedHeight`:
 * 切換分頁時對話框大小不變,內容多的分頁自己在內容區捲動。
 * Settings-style tabbed dialogs use `nav` (a rail left of the body from `sm` up, a row above it on phones;
 * it never scrolls with the body) plus `fixedHeight`, so switching tabs never resizes the dialog.
 */
import { focusChain } from "@/lib/focusReturn";
import React, { createContext, useContext, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowLeft, ChevronDown, Loader2, X } from "lucide-react";
import { Dialog as DialogPrimitive } from "radix-ui";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { snugPadding } from "@/lib/snugBody";
import { DialogOverlay, DialogPortal } from "./dialog";
import { SectionFlat } from "./section";

export type ModalSize = "sm" | "md" | "lg" | "xl" | "2xl" | "3xl" | "4xl" | "5xl";
export type ModalTone = "default" | "danger";

interface ModalProps {
    isOpen: boolean;
    onClose: () => void;
    title: React.ReactNode;
    /**
     * 標題上方的一行小字：這是哪一類東西（「通道裝置」「SSH 金鑰」），大標題只放名稱。放在標題元素裡，螢幕閱讀器念出的
     * 對話框名稱也帶著類別。
     * A small line above the title saying what kind of thing this is ("Tunnel device", "SSH key"), so the title is the
     * name alone. It sits inside the title element, so the dialog's accessible name carries the kind too.
     */
    eyebrow?: React.ReactNode;
    /** 標題下的一行說明。/ One-line description under the title. */
    description?: React.ReactNode;
    /** 標題左側的圖示(lucide 元件實例)。/ Icon shown in a tile left of the title (a lucide element). */
    icon?: React.ReactNode;
    tone?: ModalTone;
    /** 標題列下方、內容上方的固定列(分頁、篩選)。/ Fixed row between header and body (tabs, filters). */
    toolbar?: React.ReactNode;
    /** 側欄導覽(見 NavTabs):桌面在內容左側、手機在內容上方。/ Side navigation: left rail on desktop, a row on phones. */
    nav?: React.ReactNode;
    /**
     * 高度固定(不隨內容伸縮),分頁切換時不會跳動。`"phone"` = 只有手機上佔滿整個螢幕,桌面上高度跟著內容:給步驟不多、
     * 自己會把高度穩住的對話框(新增金鑰用 `HeightHold` 只長不縮),放得下就不捲,也不留大片空白。
     * Fixed height, so switching tabs doesn't resize the dialog. `"phone"` = full screen on phones only, the height
     * follows the content on desktop: for dialogs with a few steps that keep their own height steady (add key holds it
     * grow-only with `HeightHold`), so what fits does not scroll and no large blank is left.
     */
    fixedHeight?: boolean | "phone";
    children?: React.ReactNode;
    footer?: React.ReactNode;
    size?: ModalSize;
    isLoading?: boolean;
    /** 內容區額外 class(例如改掉預設內距)。/ Extra classes for the body (e.g. to change the padding). */
    bodyClassName?: string;
}

const SIZE_CLASS: Record<ModalSize, string> = {
    sm: "sm:max-w-sm",
    md: "sm:max-w-md",
    lg: "sm:max-w-lg",
    xl: "sm:max-w-[min(36rem,calc(100%-2rem))]",
    // 大尺寸用 min() 夾住:sm:max-w-* 會蓋掉基底的 calc(100%-2rem),不夾的話在 640px~ 的窄視窗會貼齊螢幕邊緣。
    // Large sizes keep the 1rem gutter via min() — sm:max-w-* overrides the base calc(100%-2rem) clamp.
    "2xl": "sm:max-w-[min(42rem,calc(100%-2rem))]",
    "3xl": "sm:max-w-[min(48rem,calc(100%-2rem))]",
    "4xl": "sm:max-w-[min(56rem,calc(100%-2rem))]",
    "5xl": "sm:max-w-[min(64rem,calc(100%-2rem))]",
};

/**
 * 內容區底部的哨兵:看不到它(內容還沒捲到底)時顯示淡出遮罩 + 「往下還有」。sticky 的 -bottom-5 抵銷內容區的 py-5。
 * A sentinel at the end of the body: while it is out of view, show a fade and a "More below" pill.
 * The sticky -bottom-5 offsets the body's py-5. 其他捲動區（例如浮層）用 className 改位置與底色。
 * Other scroll areas (e.g. a popover) pass `className` to change the offset and the fade colour.
 */
export function MoreBelow({ className }: { className?: string }) {
    const { t } = useI18n();
    const end = useRef<HTMLDivElement>(null);
    const [cut, setCut] = useState(false);
    useEffect(() => {
        const el = end.current;
        if (!el || typeof IntersectionObserver === "undefined") return;
        const io = new IntersectionObserver(([e]) => setCut(!e.isIntersecting));
        io.observe(el);
        return () => io.disconnect();
    }, []);
    return (
        <>
            {/* -mt-px:哨兵本身不佔高度,剛好放得下的內容才不會多出 1px 捲軸。/ -mt-px: the sentinel adds no height, so content that just fits gets no 1px scrollbar. */}
            <div ref={end} className="-mt-px h-px shrink-0" aria-hidden />
            <div
                aria-hidden
                className={cn(
                    "pointer-events-none sticky -bottom-5 z-20 -mt-16 flex h-16 shrink-0 items-end justify-center bg-gradient-to-t from-card via-card/85 to-transparent pb-1 transition-opacity duration-200",
                    cut ? "opacity-100" : "opacity-0",
                    className,
                )}
            >
                <button
                    type="button"
                    tabIndex={-1}
                    onClick={() => end.current?.scrollIntoView({ behavior: "smooth", block: "end" })}
                    className={cn(
                        "inline-flex items-center gap-1 rounded-md bg-card px-3 py-1 text-xs text-muted-foreground shadow-pop ring-1 ring-border hover:text-foreground",
                        cut && "pointer-events-auto",
                    )}
                >
                    <ChevronDown size={13} className="animate-bounce" aria-hidden />
                    {t("ui.moreBelow")}
                </button>
            </div>
        </>
    );
}

/**
 * 內容區只超出底部留白那麼一點時，留白讓出放不下的那一些（見 `lib/snugBody.ts`）：盯著內容區、它的子元素和整個對話框的大小，換分頁、
 * 資料載入、頁尾長高或縮回去都會重算。回傳底部留白該剩多少，`null` = 照平常的。
 * The body's bottom padding gives way by what doesn't fit when the body only overflows by that much (see `lib/snugBody.ts`):
 * watches the body, its children and the whole dialog, so switching tabs, data arriving and a footer that grows or
 * shrinks re-check it. Answers what is left of the padding, `null` = as usual. `el` = the body element (null until it is mounted).
 */
function useSnugBody(el: HTMLDivElement | null): number | null {
    const [left, setLeft] = useState<number | null>(null);
    useEffect(() => {
        if (!el || typeof ResizeObserver === "undefined") return;
        const check = () => {
            // 用平常的留白量，量完馬上放回去，不會畫出來。每個對話框的留白不一定一樣（`bodyClassName`）。
            // Measured with the usual padding, and put back before anything is painted. It isn't the same in every dialog (`bodyClassName`).
            const now = el.style.getPropertyValue("padding-bottom");
            el.style.removeProperty("padding-bottom");
            const next = snugPadding(el.scrollHeight - el.clientHeight, parseFloat(getComputedStyle(el).paddingBottom) || 0);
            el.style.setProperty("padding-bottom", now);
            setLeft(next);
        };
        const ro = new ResizeObserver(check);
        const observeAll = () => {
            ro.disconnect();
            ro.observe(el);
            for (const child of Array.from(el.children)) ro.observe(child);
            // 留白讓出來之後內容區剛好放得下，頁尾縮回去時變的是整個對話框。/ With the padding gone the body just fits, and what changes when the footer shrinks is the dialog.
            const dialog = el.closest('[role="dialog"]');
            if (dialog) ro.observe(dialog);
        };
        observeAll();
        const mo = new MutationObserver(() => {
            observeAll();
            check();
        });
        mo.observe(el, { childList: true });
        check();
        return () => {
            ro.disconnect();
            mo.disconnect();
        };
    }, [el]);
    return left;
}

/**
 * 檢視視窗的外框：開著的時候 Radix 的 Root / 遮罩 / 卡片一直掛著，裡面的 `<Modal>` 只畫自己的版面（標題、分頁、內容、
 * 頁尾），所以換成另一個東西（金鑰 → 裝置）時不會閃一下、焦點也不會掉；`back` = 標題上方的「← 上一個」。關掉時焦點回到
 * 打開它的那個元素。
 * An inspector's frame: while open, Radix's Root / overlay / card stay mounted and a `<Modal>` inside draws only its
 * own layout (title, tabs, body, footer), so switching to something else (key → device) neither flashes nor drops
 * focus; `back` = "← previous" above the title. On close focus returns to the element that opened it.
 */
interface ShellContext {
    back: { label: React.ReactNode; onClick: () => void } | null;
    /** 打開後換過內容：之後每個新內容的標題拿焦點。/ The content changed since opening: each new content's title gets focus. */
    switched: boolean;
    /** 現在是哪一個內容。/ Which content this is. */
    entry: string;
}
const ModalShellContext = createContext<ShellContext | null>(null);

/**
 * 輪到這個對話框管焦點、而焦點不在裡面時：給要它的欄位（`Input` / `Textarea` 的 autoFocus），沒有就給對話框本身。欄位畫出來
 * 的那一刻其實就拿過焦點了，但從另一個對話框的欄位打開時（在名稱欄按 Enter 開出「確認是你本人」），外面那個的焦點陷阱還
 * 醒著，當場又拿了回去，打字就沒反應。
 * This dialog is in charge of the focus now and it isn't inside: give it to the field that wants it (autoFocus on `Input` /
 * `Textarea`), else to the panel itself. The field did have it the moment it was drawn, but when the dialog was opened from
 * a field of another one (Enter in a name field that brings up "Confirm it's you"), that one's focus trap was still awake
 * and took it straight back, so typing did nothing.
 */
function takeFocus(content: HTMLElement | null) {
    const field = content?.querySelector<HTMLElement>("[data-autofocus]");
    field?.focus({ preventScroll: true });
    // 沒有，或拿不了（停用、藏著）。/ There is none, or it can't take it (disabled, hidden).
    if (!field || document.activeElement !== field) content?.focus({ preventScroll: true });
}

/** 元素還在、也看得見。/ The element is still there and visible. */
const visible = (el: HTMLElement | null | undefined): el is HTMLElement => !!el?.isConnected && el.getClientRects().length > 0;

/**
 * 打開對話框的是誰：現在有焦點的元素；從選單的一項打開的話，那一項會跟著選單消失，所以記選單的按鈕。
 * Who opened the dialog: the element with the focus. An item of a menu goes away with its menu, so then it is the menu's button.
 */
function openerOf(): HTMLElement | null {
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || active === document.body) return null;
    const button = active.closest('[role="menu"]')?.getAttribute("aria-labelledby");
    return (button && document.getElementById(button)) || active;
}

export function ModalShell({
    open,
    onClose,
    size = "5xl",
    fixedHeight = true,
    back = null,
    entry,
    children,
}: {
    open: boolean;
    onClose: () => void;
    size?: ModalSize;
    fixedHeight?: boolean | "phone";
    back?: ShellContext["back"];
    entry: string;
    children: React.ReactNode;
}) {
    const contentRef = useRef<HTMLDivElement>(null);
    // 打開它的元素（關掉時把焦點還回去）。/ The element that opened it (focus returns there on close).
    const opener = useRef<HTMLElement | null>(null);
    const openerId = useRef<string[]>([]);
    // 打開後換過內容沒有（換過一次之後，每次換——包括退回第一個——新標題都拿焦點）。
    // Whether the content changed since opening (after the first change every change, back to the first one included,
    // gives the new title focus).
    const [openedWith, setOpenedWith] = useState<string | null>(null);
    const [changed, setChanged] = useState(false);
    if (!open && (openedWith !== null || changed)) {
        setOpenedWith(null);
        setChanged(false);
    }
    if (open && openedWith === null) setOpenedWith(entry);
    if (open && openedWith !== null && entry !== openedWith && !changed) setChanged(true);
    const switched = open && changed;
    return (
        <DialogPrimitive.Root open={open} onOpenChange={(o) => { if (!o) onClose(); }}>
            <SectionFlat>
            <DialogPortal>
                <DialogOverlay />
                <DialogPrimitive.Content
                    ref={contentRef}
                    data-slot="dialog-content"
                    onOpenAutoFocus={(e) => {
                        e.preventDefault();
                        const active = document.activeElement;
                        opener.current = active instanceof HTMLElement && active !== document.body ? active : null;
                        openerId.current = opener.current ? focusChain(opener.current.getAttribute("data-focus-id"), opener.current.getAttribute("data-focus-home")) : [];
                        takeFocus(contentRef.current);
                    }}
                    onCloseAutoFocus={(e) => {
                        e.preventDefault();
                        // 觸發的元素還看得見就回到它；不在了或藏起來了（金鑰換了群組、搬到另一段；「放到裝置」放好後消失；
                        // 窄版 / 寬版各一份）就找看得見的同一個 `data-focus-id`，再不行就它的 `data-focus-home`（那把金鑰的名稱；可以列
                        // 好幾個，照順序找——`lib/focusReturn.ts`）。
                        // Back to the opener while it is visible; when gone or hidden (the key moved to another section, "Put
                        // on devices" vanished once placed, a narrow / wide copy) the visible element with the same
                        // `data-focus-id`, else its `data-focus-home` (the key's name; it may list several, tried in order —
                        // `lib/focusReturn.ts`).
                        if (visible(opener.current)) {
                            opener.current.focus({ preventScroll: true });
                            return;
                        }
                        for (const id of openerId.current) {
                            const el = [...document.querySelectorAll<HTMLElement>(`[data-focus-id="${CSS.escape(id)}"]`)].find(visible);
                            if (el) {
                                el.focus({ preventScroll: true });
                                return;
                            }
                        }
                    }}
                    className={contentClass(size, fixedHeight)}
                >
                    <ModalShellContext.Provider value={{ back, entry, switched }}>{children}</ModalShellContext.Provider>
                </DialogPrimitive.Content>
            </DialogPortal>
            </SectionFlat>
        </DialogPrimitive.Root>
    );
}

function contentClass(size: ModalSize, fixedHeight: boolean | "phone") {
    return cn(
        "fixed z-50 flex flex-col overflow-hidden bg-card text-card-foreground shadow-dialog outline-none",
        // 桌面:置中卡片,上下各留 2rem(不是 10% 視窗高:高視窗上那 10% 太多,內容只差一點就冒出捲軸)。
        // Desktop: centred card with 2rem above and below (not 10% of the viewport, which wasted
        // space on tall windows and left content that only just fit with a sliver of scrollbar).
        "sm:top-1/2 sm:left-1/2 sm:w-full sm:max-w-[calc(100%-2rem)] sm:max-h-[min(calc(100dvh-4rem),64rem)] sm:-translate-x-1/2 sm:-translate-y-1/2 sm:rounded-xl",
        "sm:data-[state=open]:animate-dialog-content-show sm:data-[state=closed]:animate-dialog-content-hide",
        // 手機:底部 sheet。/ Phone: bottom sheet.
        "max-sm:inset-x-0 max-sm:bottom-0 max-sm:max-h-[92dvh] max-sm:rounded-t-xl",
        "max-sm:data-[state=open]:animate-sheet-up-show max-sm:data-[state=closed]:animate-sheet-up-hide",
        SIZE_CLASS[size],
        // 桌面 54rem:分頁對話框的一般內容(通道詳細資訊、金鑰詳細資訊、偏好設定…)在 1080p 上不用捲;
        // 手機上佔滿整個螢幕（頂端讓出瀏海 / 動態島）。
        // Desktop 54rem: the usual tabs of the settings-style dialogs (tunnel / key details, preferences…)
        // fit without scrolling at 1080p. Phones: the whole screen (clear of the notch).
        fixedHeight && "max-sm:top-0 max-sm:h-dvh max-sm:max-h-dvh max-sm:rounded-none max-sm:pt-[env(safe-area-inset-top)]",
        fixedHeight === true && "sm:h-[min(calc(100dvh-4rem),54rem)]",
    );
}

export function Modal(props: ModalProps) {
    const shell = useContext(ModalShellContext);
    // 放在檢視視窗裡：外框由它負責，這裡只畫版面。/ Inside an inspector: it owns the frame; only the layout here.
    if (shell) {
        if (!props.isOpen) return null;
        // 裡面再開的對話框（確認框之類）是獨立的一層：外框的記號到這裡為止。/ Dialogs opened inside (confirms) are their own layer.
        return (
            <ModalShellContext.Provider value={null}>
                <ModalLayout {...props} back={shell.back} entry={shell.switched ? shell.entry : null} inShell />
            </ModalShellContext.Provider>
        );
    }
    const { isOpen, onClose, description, size = "md", fixedHeight = false } = props;
    return <PlainModal isOpen={isOpen} onClose={onClose} description={description} size={size} fixedHeight={fixedHeight} props={props} />;
}

/** 一般的對話框（自己一個 Radix Root）。/ An ordinary dialog (its own Radix Root). */
function PlainModal({ isOpen, onClose, description, size, fixedHeight, props }: { isOpen: boolean; onClose: () => void; description: React.ReactNode; size: ModalSize; fixedHeight: boolean | "phone"; props: ModalProps }) {
    const contentRef = useRef<HTMLDivElement>(null);
    const opener = useRef<HTMLElement | null>(null);
    // 打開的那一刻就記（Portal 晚一步才畫內容）：等 onOpenAutoFocus 的話，裡面有 autoFocus 的欄位已經拿走焦點，Radix 就不呼叫它了。
    // Taken the moment it opens (the Portal draws its content one step later): by onOpenAutoFocus a field with autoFocus
    // has the focus already, and Radix then doesn't call it at all.
    useLayoutEffect(() => {
        if (isOpen) opener.current = openerOf();
    }, [isOpen]);
    return (
        <DialogPrimitive.Root open={isOpen} onOpenChange={(open) => { if (!open) onClose(); }}>
            {/* 對話框本身就是一張卡片：從卡片頁面打開的也照舊畫平的區塊（React context 會穿過 portal）。
                A dialog is already a card: its sections stay flat even when opened from a page of cards (context crosses portals). */}
            <SectionFlat>
            <DialogPortal>
                <DialogOverlay />
                {/* Content 要是 Portal 的直接子元素：Radix 的 Presence 靠它的 ref 播關閉動畫。
                    Content must be the Portal's direct child: Radix's Presence needs its ref to play the closing animation. */}
                <DialogPrimitive.Content
                    ref={contentRef}
                    data-slot="dialog-content"
                    {...(description ? {} : { "aria-describedby": undefined })}
                    onOpenAutoFocus={(e) => {
                        e.preventDefault();
                        takeFocus(contentRef.current);
                    }}
                    onCloseAutoFocus={(e) => {
                        // Radix 只會還給 Dialog.Trigger，我們沒有用它，不自己還的話焦點就掉在 body 上。關上時已經有別的東西拿了焦點就不搶。
                        // Radix only returns the focus to a Dialog.Trigger, which we don't use: left alone it drops to body.
                        // Something else that took the focus meanwhile keeps it. 觸控裝置不還給文字欄位：那會叫出鍵盤。/ Not to a text field on a touch device: that brings up the keyboard.
                        e.preventDefault();
                        const active = document.activeElement, to = opener.current;
                        if ((active && active !== document.body) || !visible(to)) return;
                        if (to.matches('textarea, input:not([type="checkbox"], [type="radio"])') && window.matchMedia("(pointer: coarse)").matches) return;
                        to.focus({ preventScroll: true });
                    }}
                    className={contentClass(size, fixedHeight)}
                >
                    <ModalLayout {...props} back={null} entry={null} />
                </DialogPrimitive.Content>
            </DialogPortal>
            </SectionFlat>
        </DialogPrimitive.Root>
    );
}

/** 對話框裡面的版面：標題列、工具列、側欄、內容、頁尾。/ The dialog's inside: header, toolbar, rail, body, footer. */
function ModalLayout({
    title,
    eyebrow,
    description,
    icon,
    tone = "default",
    toolbar,
    nav,
    fixedHeight = false,
    children,
    footer,
    isLoading = false,
    bodyClassName,
    back,
    entry,
    inShell = false,
}: ModalProps & { back: ShellContext["back"]; entry: string | null; inShell?: boolean }) {
    const { t } = useI18n();
    const hasBody = children !== undefined && children !== null && children !== false;
    const hasToolbar = toolbar !== undefined && toolbar !== null && toolbar !== false;
    const hasNav = nav !== undefined && nav !== null && nav !== false;
    // 手機：說明放進內容區（只放一處——說明裡可能有按鈕）。/ Phones: the description goes into the body (in one place only — it may hold buttons).
    const phone = useMediaQuery("(max-width: 639.98px)") === true;
    const descriptionInBody = phone && hasBody && description !== undefined && description !== null && description !== false;
    const descriptionNode = description && (
        <DialogPrimitive.Description asChild>
            <div className={cn("text-sm leading-relaxed text-muted-foreground", descriptionInBody ? "mb-4" : "mt-0.5")}>{description}</div>
        </DialogPrimitive.Description>
    );

    // 內容區由 Radix 晚一點才掛上，用 callback ref 拿到元素再開始盯。/ Radix mounts the body later; a callback ref hands over the element.
    const [bodyEl, setBodyEl] = useState<HTMLDivElement | null>(null);
    const padding = useSnugBody(bodyEl);
    const body = hasBody && (
        <div
            ref={setBodyEl}
            className={cn("relative flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain px-5 sm:px-6 py-5", isLoading && "min-h-40", bodyClassName)}
            style={padding === null ? undefined : { paddingBottom: padding }}
        >
            {isLoading && (
                <div className="absolute inset-0 z-10 flex items-center justify-center bg-card/70">
                    <Loader2 className="size-6 animate-spin text-primary" />
                    <span className="sr-only">{t("common.loading")}</span>
                </div>
            )}
            {descriptionInBody && descriptionNode}
            {children}
            <MoreBelow />
        </div>
    );

    // 檢視視窗換了內容：焦點移到新的標題（換之前按的那個元素已經不在了）。`entry` 只在換過之後才有值。
    // New content in an inspector: focus its title (the element pressed before is gone). `entry` is set only once switched.
    const titleRef = useRef<HTMLHeadingElement>(null);
    useEffect(() => {
        if (entry !== null) titleRef.current?.focus({ preventScroll: true });
    }, [entry]);
    return (
        <>
            {!fixedHeight && <div className="sm:hidden mx-auto mt-2.5 h-1 w-10 shrink-0 rounded-full bg-border" aria-hidden />}

            <div
                className={cn(
                    "flex shrink-0 items-start gap-3.5 px-5 sm:px-6 pt-4 sm:pt-5",
                    descriptionInBody && "items-center",
                    hasToolbar || hasNav ? "pb-3" : "pb-4",
                    hasBody && !hasToolbar && !hasNav && "border-b border-border/70",
                    // 側欄:桌面上標題列和下面兩欄用細線分開;手機上導覽列自己有底線。/ Desktop: hairline above the rail + body.
                    hasNav && "sm:pb-4 sm:border-b sm:border-border/70",
                )}
            >
                {icon && (
                    <span
                        aria-hidden
                        className={cn(
                            // 圖示方塊是中性的；只有危險操作才上色，免得每個對話框都一片橘。
                            // The icon tile is neutral; only dangerous actions get colour, so dialogs aren't all orange.
                            // 手機上不顯示，標題多一點寬度；危險操作的紅色圖示是警示，留著。
                            // Hidden on phones so the title gets the width — except the red tile of a dangerous action.
                            "grid size-9 shrink-0 place-items-center rounded-md border [&_svg]:size-[18px]",
                            tone !== "danger" && "max-sm:hidden",
                            tone === "danger"
                                ? "border-destructive/20 bg-destructive/10 text-destructive"
                                : "border-border bg-surface text-foreground/70",
                        )}
                    >
                        {icon}
                    </span>
                )}
                <div className={cn("min-w-0 flex-1", icon && (tone === "danger" ? "pt-0.5" : "sm:pt-0.5"))}>
                    {/* min-w-0 + 換行:長的在地化標題(帶使用者名稱等)不會把關閉鈕擠出去，也不會被截成「…」(手機放大顯示時)。
                        min-w-0 + wrapping: long localized titles neither push out the close button nor end in "…" on phones. */}
                    {/* 「← 上一個」：跟頁面的返回一樣在左上方。/ "← previous", top left like a page's way back. */}
                    {back && (
                        <button
                            type="button"
                            onClick={back.onClick}
                            className="mb-1 inline-flex max-w-full items-center gap-1.5 rounded-sm text-sm text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                        >
                            <ArrowLeft size={15} className="shrink-0" aria-hidden /> <span className="[overflow-wrap:anywhere] text-left">{back.label}</span>
                        </button>
                    )}
                    <DialogPrimitive.Title ref={titleRef} tabIndex={-1} className="text-lg leading-snug text-foreground outline-none [overflow-wrap:anywhere]">
                        {eyebrow && <span className="mb-0.5 flex items-center gap-1.5 text-xs leading-normal text-muted-foreground">{eyebrow}</span>}
                        {eyebrow && " "}
                        {title}
                    </DialogPrimitive.Title>
                    {!descriptionInBody && descriptionNode}
                    {/* 檢視視窗的外框不知道現在的內容有沒有說明：沒有就放一個看不見的，免得卡片指向不存在的說明。
                        The inspector's frame cannot know whether this content has a description: an invisible one keeps
                        the card from pointing at a missing description. */}
                    {inShell && !description && <DialogPrimitive.Description className="sr-only">{title}</DialogPrimitive.Description>}
                </div>
                <DialogPrimitive.Close
                    className="-mr-1.5 -mt-0.5 grid size-8 shrink-0 place-items-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                >
                    <X size={18} />
                    <span className="sr-only">{t("common.close")}</span>
                </DialogPrimitive.Close>
            </div>

            {hasToolbar && (
                <div className={cn("shrink-0 px-5 sm:px-6 pb-3.5", hasBody && "border-b border-border/70")}>
                    {/* 窄視窗時分頁橫向捲動,不會被壓扁。/ Scrolls sideways when narrow instead of squashing. */}
                    <div className="-mx-1 overflow-x-auto px-1 py-0.5">{toolbar}</div>
                </div>
            )}

            {hasNav ? (
                <div className="flex min-h-0 flex-1 flex-col sm:flex-row">
                    <div className="shrink-0 border-b border-border/70 px-5 pb-3 sm:w-52 sm:overflow-y-auto sm:border-b-0 sm:border-r sm:bg-surface sm:px-3 sm:py-4">
                        {/* 手機上橫向捲動,不會被壓扁。/ Scrolls sideways on phones instead of squashing. */}
                        <div className="-mx-1 overflow-x-auto px-1 py-0.5 sm:m-0 sm:overflow-visible sm:p-0">{nav}</div>
                    </div>
                    {body}
                </div>
            ) : (
                body
            )}

            {footer && (
                <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-border/70 bg-surface px-5 sm:px-6 py-3.5 max-sm:pb-[max(0.875rem,env(safe-area-inset-bottom))]">
                    {footer}
                </div>
            )}
        </>
    );
}
