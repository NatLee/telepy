"use client";

/**
 * 路徑圖的積木：節點（你的瀏覽器 / Telepy / 裝置 / 目標）與直線（兩節點之間的那一段）。遠端桌面與終端機的
 * 「現在在做什麼」圖、以及兩頁的連線選擇器都用它畫：直線與直角、平面樣式、寬容器橫排、窄容器直排。
 * 節點可以放控制項（選單、輸入框）：選擇器就是把選項放進對應的節點，讓人一眼看出「這一站可以選」。
 * Building blocks for the path diagrams: nodes (your browser / Telepy / device / target) and the straight links
 * between them. Used by the live "what is happening" diagrams and by the connect pickers on the terminal and
 * desktop pages. Straight lines only, flat styling, horizontal in a wide container, vertical in a narrow one.
 * A node can hold controls (selects, inputs): the pickers put each choice inside the node it belongs to.
 */
import React from "react";
import { CheckCircle2, CircleDashed, Loader2, XCircle, type LucideIcon } from "lucide-react";
import { TelepyGlyph } from "@/components/brand/TelepyGlyph";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { useReducedMotion } from "@/hooks/useReducedMotion";
import type { SpotState } from "@/lib/flow";
import { lineCount, squeezed, words } from "@/lib/textFit";
import type { TranslationKey } from "@/locales/en";

export const STATE_TEXT: Record<SpotState, TranslationKey> = {
    waiting: "flow.state.waiting",
    active: "flow.state.active",
    ok: "flow.state.ok",
    failed: "flow.state.failed",
};

const STATE_ICON: Record<SpotState, LucideIcon> = { waiting: CircleDashed, active: Loader2, ok: CheckCircle2, failed: XCircle };

export const STATE_TONE: Record<SpotState, string> = {
    waiting: "text-muted-foreground",
    active: "text-primary",
    ok: "text-success",
    failed: "text-destructive",
};

const NODE_BORDER: Record<SpotState, string> = {
    waiting: "border-border",
    active: "border-primary/60",
    ok: "border-success/50",
    failed: "border-destructive/70",
};

/** 一行狀態：圖示 + 文字（預設文字依狀態，可換成「線上 / 離線」這類）。/ One status line; the text can be overridden. */
export function StateLine({ state, text, className }: { state: SpotState; text?: string; className?: string }) {
    const { t } = useI18n();
    const Icon = STATE_ICON[state];
    return (
        <span className={cn("inline-flex items-center gap-1 text-xs", STATE_TONE[state], className)}>
            <Icon size={13} className={state === "active" ? "animate-spin" : undefined} aria-hidden />
            {text ?? t(STATE_TEXT[state])}
        </span>
    );
}

/**
 * 橫排放得下嗎：線上的標籤換行了、名稱被從中間切斷（「tws-database」被切成「tws-」「database」）、或被擠成一行一兩個字，
 * 都算放不下。/ Whether the row fits: a link label that wraps, a name split in the middle, or text squeezed to one or
 * two characters a line means it doesn't.
 */
function rowCrowded(ol: HTMLElement): boolean {
    // 站名不折行的圖（`FlowStop`）放不下時是整列溢出。/ A diagram whose names never wrap (`FlowStop`) overflows instead.
    if (ol.querySelector("[data-flow-stop]") && ol.scrollWidth > ol.clientWidth + 1) return true;
    // 站底下的小字被擠到不到七個字寬又折行，也算放不下。/ A stop's note squeezed under seven characters wide and wrapping doesn't fit either.
    for (const el of ol.querySelectorAll<HTMLElement>("[data-flow-sub]")) {
        const r = document.createRange();
        r.selectNodeContents(el);
        if (lineCount([...r.getClientRects()]) > 1 && el.getBoundingClientRect().width < 7 * parseFloat(getComputedStyle(el).fontSize)) return true;
    }
    const boxes = (r: Range) => [...r.getClientRects()];
    for (const el of ol.querySelectorAll<HTMLElement>("[data-flow-label]")) {
        const r = document.createRange();
        r.selectNodeContents(el);
        if (lineCount(boxes(r)) > (el.querySelector(".block") ? 2 : 1)) return true;
    }
    for (const el of ol.querySelectorAll<HTMLElement>("[data-flow-text]")) {
        const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        for (let n = walker.nextNode(); n; n = walker.nextNode()) {
            const text = n.textContent ?? "";
            const all = document.createRange();
            all.selectNodeContents(n);
            if (squeezed(text, lineCount(boxes(all)))) return true;
            for (const w of words(text)) {
                const r = document.createRange();
                r.setStart(n, w.start);
                r.setEnd(n, w.end);
                if (lineCount(boxes(r)) > 1) return true;
            }
        }
    }
    return false;
}

/**
 * 橫排 / 直排的容器：容器夠寬（container query `@3xl`）時橫排；但橫排時要是標籤換行、名稱被切斷、字被擠成直排，就改成
 * 直排（把容器限制在 `@3xl` 以下），直到它再變寬才重試橫排。量的是實際排出來的字，所以每張圖、每種語言、每種字級都對。
 * The row / column container: a row once the container is wide enough (`@3xl`), but when the row makes a label wrap,
 * splits a name or squeezes text to a character a line, it goes vertical (the container is held below `@3xl`) until
 * it gets wider, when the row is tried again. It measures the text as laid out, so it holds for every diagram,
 * language and display size.
 */
export function FlowPath({
    children,
    className,
    stretch = false,
    top = false,
    forceColumn = false,
    onColumn,
}: {
    children: React.ReactNode;
    className?: string;
    stretch?: boolean;
    top?: boolean;
    /** 不管自己量到什麼都直排（同一張圖裡別條路線直排了，這條跟著，兩條才對得齊）。/ Vertical whatever this one measured
     *  (another lane of the same diagram went vertical, so this one follows and the two stay aligned). */
    forceColumn?: boolean;
    /** 回報自己量到的結果（不含 forceColumn）。/ Reports this one's own measurement (without forceColumn). */
    onColumn?: (column: boolean) => void;
}) {
    const outer = React.useRef<HTMLDivElement>(null);
    // 比這個寬度窄就直排（橫排量過放不下的寬度 + 1）。/ Vertical below this width (the width the row was measured not to fit at, + 1).
    const [columnBelow, setColumnBelow] = React.useState(0);
    const [width, setWidth] = React.useState<number | null>(null);
    const [fontsReady, setFontsReady] = React.useState(false);
    const own = width !== null && width < columnBelow;
    const column = own || forceColumn;
    React.useEffect(() => {
        onColumn?.(own);
    }, [own, onColumn]);
    React.useEffect(() => {
        const el = outer.current;
        if (!el) return;
        const ro = new ResizeObserver(() => setWidth(el.clientWidth));
        ro.observe(el);
        let alive = true;
        // 字型到了就從橫排重新量一次：用備用字型量到的「放不下」不算數。/ Once the fonts are in, the row is measured again:
        // a "doesn't fit" measured in the fallback font doesn't count.
        void document.fonts?.ready.then(() => {
            if (!alive) return;
            setColumnBelow(0);
            setFontsReady(true);
        });
        return () => {
            alive = false;
            ro.disconnect();
        };
    }, []);
    // 寬度、字型、內容變了就再量一次（畫面出來之前）。/ Measured again, before paint, when the width, the fonts or the content change.
    React.useLayoutEffect(() => {
        const el = outer.current;
        const ol = el?.querySelector("ol");
        if (!el || !ol || column || getComputedStyle(ol).flexDirection !== "row") return;
        if (rowCrowded(ol)) {
            setWidth(el.clientWidth);
            setColumnBelow(el.clientWidth + 1);
        }
    }, [column, width, fontsReady, children]);
    return (
        <div ref={outer} className={className} data-fonts={fontsReady || undefined}>
            <div className="@container" style={column ? { maxWidth: "calc(48rem - 1px)" } : undefined} data-flow-column={column || undefined}>
                <ol className={cn("flex flex-col items-stretch @3xl:flex-row", stretch ? "@3xl:items-stretch" : top ? "@3xl:items-start" : "@3xl:items-center")}>{children}</ol>
            </div>
        </div>
    );
}

interface FlowNodeProps {
    icon?: LucideIcon;
    /** Telepy 自己：品牌方塊。/ Telepy itself: the brand tile. */
    brand?: boolean;
    title: React.ReactNode;
    sub?: React.ReactNode;
    state?: SpotState;
    /** 狀態行的文字（預設依狀態）。/ The status line's text (defaults to the state). */
    stateText?: string;
    /** 放進節點的控制項（選單、輸入框）；有它時節點改成左對齊、標題在圖示旁邊。/ Controls inside the node (left-aligned layout). */
    control?: React.ReactNode;
    /** 橫排時佔兩份寬（放控制項的節點）。/ Twice the width in the row (nodes with controls). */
    wide?: boolean;
    /** 一列的矮節點（圖示在左、標題與狀態同一行）：一長串節點直排時用。/ A short row node, for long vertical paths. */
    compact?: boolean;
    /** 說明用的圖：不畫狀態行（這個節點沒有「現在的狀態」）。/ An explanatory diagram: no status line (the node has no live state). */
    plain?: boolean;
    className?: string;
}

export function FlowNode({ icon, brand, title, sub, state = "waiting", stateText, control, wide = false, compact = false, plain = false, className }: FlowNodeProps) {
    const Icon = icon;
    const tile = (size: string, iconSize: number) => (
        <span className={cn("grid shrink-0 place-items-center rounded-lg", size, brand ? "bg-brand-gradient text-white" : "bg-muted text-foreground")} aria-hidden>
            {brand ? <TelepyGlyph size={iconSize + 2} /> : Icon ? <Icon size={iconSize} /> : null}
        </span>
    );
    if (control || compact) {
        return (
            <li className={cn("flex min-w-0 flex-col gap-2.5 rounded-xl border bg-card @3xl:basis-0", compact ? "px-3 py-2" : "p-3", wide ? "@3xl:flex-[2_1_0%]" : "@3xl:flex-1", NODE_BORDER[state], className)}>
                <div className="flex items-start gap-2.5">
                    {tile("size-8", 16)}
                    <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-0.5">
                            <span className="min-w-0 text-sm text-foreground [overflow-wrap:break-word]" data-flow-text>
                                {title}
                            </span>
                            {!plain && <StateLine state={state} text={stateText} />}
                        </div>
                        {sub && (
                            <span className="block text-xs leading-snug text-muted-foreground" data-flow-text>
                                {sub}
                            </span>
                        )}
                    </div>
                </div>
                {control && <div className="min-w-0">{control}</div>}
            </li>
        );
    }
    return (
        <li className={cn("flex min-w-0 flex-col items-center gap-1.5 rounded-xl border bg-card px-3 py-3 text-center @3xl:basis-0", wide ? "@3xl:flex-[2_1_0%]" : "@3xl:flex-1", NODE_BORDER[state], className)}>
            {tile("size-10", 20)}
            <span className="max-w-full text-sm text-foreground [overflow-wrap:break-word]" data-flow-text>
                {title}
            </span>
            {sub && (
                <span className="text-xs leading-snug text-muted-foreground" data-flow-text>
                    {sub}
                </span>
            )}
            {!plain && <StateLine state={state} text={stateText} />}
        </li>
    );
}

/** 虛線的樣子與動畫（跟著狀態）。/ The dashes and their motion, by state. */
function dashOf(state: SpotState) {
    return { dash: state === "waiting" ? "4 5" : state === "failed" ? "2 6" : "7 5", animate: state === "active" || state === "ok" };
}

/** 一段橫的虛線，寬度跟著容器。/ A horizontal dashed segment as wide as its box. */
function HLine({ state, className }: { state: SpotState; className?: string }) {
    const motion = !useReducedMotion();
    const { dash, animate } = dashOf(state);
    return (
        <svg className={cn("h-3", STATE_TONE[state], className)} viewBox="0 0 100 6" preserveAspectRatio="none" aria-hidden>
            <line x1={0} y1={3} x2={100} y2={3} stroke="currentColor" strokeWidth={2} strokeDasharray={dash} vectorEffect="non-scaling-stroke">
                {motion && animate && <animate attributeName="stroke-dashoffset" values={state === "active" ? "24;0" : "48;0"} dur={state === "active" ? "0.8s" : "2s"} repeatCount="indefinite" />}
            </line>
        </svg>
    );
}

/**
 * 說明用的路徑圖的一站（沒有現在的狀態），像路線圖：橫排時圖示掛在線上、名稱與小字置中在它下面，線從上一站的圖示
 * 一路接到下一站的圖示（站裡面也畫左右兩半，第一站沒有左半、最後一站沒有右半）；直排時一站一行。配 `FlowPath top`
 * 與 `FlowLink rail`，`state` 要跟連線的一樣。
 * A stop on an explanatory path (no live state), drawn like a route map: in a row the icon sits on the line with the
 * name and note centred under it, and the line runs from one stop's icon to the next (each stop draws its own left and
 * right halves, none left of the first or right of the last); in a column one stop per line. Goes with `FlowPath top`
 * and `FlowLink rail`; `state` should match the links'.
 */
export function FlowStop({ icon, brand, title, sub, state = "ok" }: { icon?: LucideIcon; brand?: boolean; title: React.ReactNode; sub?: React.ReactNode; state?: SpotState }) {
    const Icon = icon;
    return (
        <li className="group relative flex min-w-0 items-start gap-2.5 @3xl:min-w-min @3xl:flex-[1_1_0%] @3xl:flex-col @3xl:items-center @3xl:gap-1 @3xl:text-center" data-flow-stop>
            <HLine state={state} className="absolute left-0 top-2 hidden w-1/2 group-first:!hidden @3xl:block" />
            <HLine state={state} className="absolute right-0 top-2 hidden w-1/2 group-last:!hidden @3xl:block" />
            <span className={cn("relative grid size-7 shrink-0 place-items-center rounded-lg", brand ? "bg-brand-gradient text-white" : "bg-muted text-foreground")} aria-hidden>
                {brand ? <TelepyGlyph size={16} /> : Icon ? <Icon size={15} /> : null}
            </span>
            {/* 直排：名稱與小字同一行（放不下就折到下一行）；橫排：都在圖示下面。/ In a column the note follows the name on its line (wrapping below when it must); in a row both sit under the icon. */}
            <span className="flex min-w-0 flex-wrap items-baseline gap-x-2 @3xl:block @3xl:px-2">
                <span className="text-sm leading-7 text-foreground [overflow-wrap:break-word] @3xl:block @3xl:whitespace-nowrap @3xl:leading-snug" data-flow-text>
                    {title}
                </span>
                {sub && (
                    <span className="text-xs leading-snug text-muted-foreground [text-wrap:balance] @3xl:mt-0.5 @3xl:block" data-flow-text data-flow-sub>
                        {sub}
                    </span>
                )}
            </span>
        </li>
    );
}

interface FlowLinkProps {
    label: React.ReactNode;
    state?: SpotState;
    /** 線下方的數字（往返時間）。/ A figure under the label (round trip). */
    note?: string;
    /** 這段是最慢的。/ This hop is the slow one. */
    slow?: boolean;
    /** 直排時線短一點（配 compact 節點）。/ A shorter vertical line, to go with compact nodes. */
    compact?: boolean;
    /** 配 `FlowStop`：橫排時撐滿站與站之間，線對齊圖示的中線。/ With `FlowStop`: fills the gap between stops, the line level with the icons. */
    rail?: boolean;
    className?: string;
}

/** 兩節點之間的直線：待命 = 短虛線、進行中 / 通了 = 流動的虛線、失敗 = 點線。/ The straight link between two nodes. */
export function FlowLink({ label, state = "waiting", note, slow, compact = false, rail = false, className }: FlowLinkProps) {
    const motion = !useReducedMotion();
    const { dash, animate: moving } = dashOf(state);
    const animate = motion && moving;
    const vline = (
        <svg className={cn(rail ? "h-5" : compact ? "h-6" : "h-10", "w-3 @3xl:hidden", STATE_TONE[state])} viewBox="0 0 6 100" preserveAspectRatio="none" aria-hidden>
            <line x1={3} y1={0} x2={3} y2={100} stroke="currentColor" strokeWidth={2} strokeDasharray={dash} vectorEffect="non-scaling-stroke">
                {animate && <animate attributeName="stroke-dashoffset" values={state === "active" ? "24;0" : "48;0"} dur={state === "active" ? "0.8s" : "2s"} repeatCount="indefinite" />}
            </line>
        </svg>
    );
    return (
        // 橫排時線的寬度跟著標籤（6–12rem），短標籤不必換行（「帶 proxy:use 的 token」曾經被折成兩行）。橫線本身寬度 0、
        // 最小 100%：不算進寬度，只跟著撐滿。/ In a row the link is as wide as its label (6–12rem), so a short label doesn't
        // wrap. The line itself is 0 wide with a 100 % minimum: it doesn't count towards the width, it only fills it.
        <li className={cn("flex min-w-0 flex-row items-center gap-3 px-6 @3xl:w-max @3xl:min-w-24 @3xl:max-w-48 @3xl:shrink-0 @3xl:flex-col @3xl:gap-1 @3xl:px-1.5 @3xl:self-center", rail && "gap-2.5 px-2 @3xl:min-w-16 @3xl:max-w-none @3xl:self-start @3xl:px-0 @3xl:pt-2", className)}>
            {vline}
            <HLine state={state} className="hidden w-0 min-w-full @3xl:block" />
            <span data-flow-label className={cn("text-xs leading-tight @3xl:text-center", state === "failed" ? "text-destructive" : "text-muted-foreground")}>
                {state === "failed" && <XCircle size={12} className="mr-1 inline-block align-[-2px]" aria-hidden />}
                {label}
                {note && <span className={cn("block font-mono tabular-nums", slow ? "text-warning" : "text-foreground")}>{note}</span>}
            </span>
        </li>
    );
}

/** 步驟清單：目前那一步亮起、失敗的標紅、做完的打勾。/ The numbered step list under a diagram. */
export function FlowSteps({ steps, current, done, failed }: { steps: React.ReactNode[]; current: number; done: boolean; failed: boolean }) {
    return (
        <ol className="space-y-2">
            {steps.map((text, i) => {
                const n = i + 1;
                const isCurrent = n === current;
                const isDone = current > n || done;
                const failedHere = isCurrent && failed;
                return (
                    <li
                        key={n}
                        className={cn(
                            "flex gap-3 rounded-md border px-3 py-2 text-sm leading-relaxed",
                            failedHere ? "border-destructive/50 bg-destructive/5" : isCurrent ? "border-primary/50 bg-primary/5" : "border-transparent",
                        )}
                        aria-current={isCurrent ? "step" : undefined}
                    >
                        <span
                            className={cn(
                                "mt-0.5 grid size-5 shrink-0 place-items-center rounded-full text-xs tabular-nums",
                                failedHere ? "bg-destructive text-destructive-foreground" : isDone ? "bg-success text-success-foreground" : isCurrent ? "bg-primary text-primary-foreground" : "bg-muted text-muted-foreground",
                            )}
                            aria-hidden
                        >
                            {n}
                        </span>
                        <span className={isCurrent || isDone ? "text-foreground" : "text-muted-foreground"}>{text}</span>
                    </li>
                );
            })}
        </ol>
    );
}

/** 圖上方的「現在」一行。/ The "right now" status line above a diagram. */
export function FlowNow({ failed, children }: { failed: boolean; children: React.ReactNode }) {
    return (
        <p className={cn("rounded-md border px-3 py-2 text-sm", failed ? "border-destructive/40 bg-destructive/5 text-destructive" : "border-border bg-surface text-foreground")} role="status">
            {children}
        </p>
    );
}
