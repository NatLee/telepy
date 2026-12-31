"use client";

/**
 * 「只長不縮」的高度保持，三種用法：
 * - `PageHold` 包住分頁清單的那幾列：一旦有第二頁，清單就保留看過最高那一頁的高度，翻到筆數比較少的最後一頁也不縮。
 *   少了它，下面的頁碼列會在游標底下往上跳，沒有固定高度的對話框還會整個變矮（新增金鑰的「放到裝置」就是這樣）。
 *   每頁筆數、`resetKey`（搜尋 / 篩選）或容器寬度一變就重新量；只有一頁時不留高度。
 * - `HeightHold` 包住整個表單：內容變少（收起一則提醒、換到比較短的一步）時不縮，變多時照長。對話框因此不必寫死高度，
 *   放得下就不捲、不留大片空白，也不會忽高忽低。只在 `sm` 以上生效（手機上的對話框本來就佔滿螢幕、內容自己捲）。
 * - `LineHold` 包住一行會一直換句子的字（等待時做到哪）：換成要兩行的一句時慢慢長出來，換回一行的也不縮，下面的東西就不會
 *   一上一下。
 * 判斷在 `lib/pageHold.ts`。
 * A grow-only height hold, in three shapes:
 * - `PageHold` wraps the rows of a paged list: once there is a second page the list keeps the height of the tallest
 *   page seen, so the shorter last page does not shrink it. Without it the pager below jumps up from under the pointer,
 *   and a dialog without a fixed height gets shorter (the add-key dialog's device list did). Measured again when the
 *   page size, `resetKey` (search / filter) or the container's width changes; nothing is kept while there is one page.
 * - `HeightHold` wraps a whole form: it does not shrink when the content gets shorter (a notice folds away, a shorter
 *   step shows) and grows when it gets longer. A dialog then needs no hard-coded height: what fits does not scroll,
 *   no large blank is left, and the size never wobbles. Only from `sm` up (a phone's dialog fills the screen and its
 *   content scrolls anyway).
 * - `LineHold` wraps a line whose sentence keeps changing (how far something is): one that needs two lines unfolds
 *   smoothly and a shorter one after it does not shrink it, so what is below does not go up and down.
 * The decision is in `lib/pageHold.ts`.
 */
import React, { useLayoutEffect, useRef, useState } from "react";
import type { PaginationState } from "@/hooks/usePagination";
import { NO_HOLD, nextHold, type Hold } from "@/lib/pageHold";
import { cn } from "@/lib/utils";

/** 量 `rows` 的自然高度，回傳要留的高度。/ Measures the natural height of `rows` and answers the height to keep. */
function useHold(key: string) {
    const outer = useRef<HTMLDivElement>(null);
    const inner = useRef<HTMLDivElement>(null);
    const hold = useRef<Hold>(NO_HOLD);
    const [height, setHeight] = useState(0);
    useLayoutEffect(() => {
        const box = outer.current;
        const rows = inner.current;
        if (!box || !rows || typeof ResizeObserver === "undefined") return;
        const measure = () => {
            // 版面尺寸（offset*），不是畫出來的大小：對話框打開時有縮放動畫，getBoundingClientRect 量到的是縮小中的數字，
            // 動畫結束後寬度「變了」就會把留住的高度丟掉。
            // Layout sizes (offset*), not painted ones: a dialog opens with a scale animation, getBoundingClientRect then
            // reads mid-scale numbers, and the width "changing" once it ends would throw the kept height away.
            hold.current = nextHold(hold.current, key, box.offsetWidth, rows.offsetHeight);
            // 外框自己的上下邊線也要算進去：min-height 量的是含邊線的整個框（border-box），只留內容的高度會差 2 px。
            // Add the frame's own top and bottom border: min-height sizes the whole border box, so keeping only the
            // content's height would come out 2 px short on a list framed with `border`.
            const frame = box.offsetHeight - box.clientHeight;
            setHeight(hold.current.height + Math.max(0, frame));
        };
        measure();
        const ro = new ResizeObserver(measure);
        ro.observe(box);
        ro.observe(rows);
        return () => ro.disconnect();
    }, [key]);
    return { outer, inner, height };
}

export function PageHold({
    pager,
    resetKey = "",
    className,
    children,
}: {
    /** 這份清單的分頁狀態；null = 不分頁（不留高度）。/ The list's pager; null = not paged (nothing kept). */
    pager: Pick<PaginationState, "count" | "size"> | null;
    /** 搜尋 / 篩選條件：變了就重新量。/ The search / filter: a change measures again. */
    resetKey?: string;
    className?: string;
    children: React.ReactNode;
}) {
    const { outer, inner, height } = useHold(`${pager?.size ?? 0}|${resetKey}`);
    const paged = pager !== null && pager.count > 1;
    return (
        <div ref={outer} className={className} style={paged && height > 0 ? { minHeight: height } : undefined}>
            <div ref={inner}>{children}</div>
        </div>
    );
}

export function LineHold({ children }: { children: React.ReactNode }) {
    const { outer, inner, height } = useHold("");
    return (
        <div ref={outer} className="overflow-y-clip transition-[height] duration-300 ease-out motion-reduce:transition-none" style={height > 0 ? { height } : undefined}>
            <div ref={inner}>{children}</div>
        </div>
    );
}

export function HeightHold({ className, children }: { className?: string; children: React.ReactNode }) {
    const { outer, inner, height } = useHold("");
    return (
        <div ref={outer} className={cn("sm:min-h-(--held)", className)} style={height > 0 ? ({ "--held": `${height}px` } as React.CSSProperties) : undefined}>
            <div ref={inner}>{children}</div>
        </div>
    );
}
