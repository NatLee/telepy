"use client";

/**
 * 遠端瀏覽器面板「這台裝置上」的圖：每個 port 一個服務小圖（`lib/portGlyph.ts` 決定畫哪個），外面一個小框說它有多確定：
 * 實心的底 = 確認過，虛線框 = 照 port 號猜的，虛線在走 = Telepy 正在從裝置確認，確認到了小圖重畫一次。分類欄用同一套語言
 * （實線 / 長虛線 / 點線 / 網路孔），空清單是一台前面一排空網路孔的機器。只用直線，顏色全跟著文字色。
 * The drawings of the remote browser panel's "On this device": a small service drawing per port (`lib/portGlyph.ts`
 * picks it) inside a frame that says how sure it is — a filled base = confirmed, a dashed frame = guessed from the port
 * number, marching dashes = Telepy is checking from the device, and the drawing redraws itself once confirmed. The kinds
 * rail speaks the same language (solid / long dashes / dots / a network jack), and an empty list is a box with a row
 * of empty jacks. Straight lines only; every colour follows the text colour.
 */
import React, { useState } from "react";
import type { PortGlyph } from "@/lib/portGlyph";
import type { PortGroup, SchemeState } from "@/lib/devicePorts";
import { cn } from "@/lib/utils";

type Shape =
    | { r: [number, number, number, number] }
    | { p: string; open?: boolean }
    | { l: [number, number, number, number] };

/** 20×20 的線稿，每個都是直線。/ 20×20 line drawings, straight lines only. */
const FRAME: Shape = { r: [2, 3.5, 16, 13] };
const GLYPHS: Record<PortGlyph, Shape[]> = {
    page: [FRAME, { l: [2, 7, 18, 7] }, { l: [5, 10.5, 12.5, 10.5] }, { l: [5, 13, 10, 13] }],
    screen: [{ r: [2, 3, 16, 11] }, { l: [10, 14, 10, 17] }, { l: [6.5, 17, 13.5, 17] }, { p: "8,5.8 8,11.4 9.7,9.9 12,9.9" }],
    server: [{ r: [3, 3, 14, 6] }, { r: [3, 11, 14, 6] }, { l: [5.5, 6, 7, 6] }, { l: [5.5, 14, 7, 14] }, { l: [10.5, 6, 14.5, 6] }, { l: [10.5, 14, 14.5, 14] }],
    box: [{ p: "10,2.5 17,6.2 17,13.8 10,17.5 3,13.8 3,6.2" }, { p: "3,6.2 10,10 17,6.2", open: true }, { l: [10, 10, 10, 17.5] }],
    code: [FRAME, { p: "7.5,8.5 5.5,10.5 7.5,12.5", open: true }, { p: "12.5,8.5 14.5,10.5 12.5,12.5", open: true }, { l: [11, 8, 9, 13] }],
    chart: [{ p: "3,3 3,17 17,17", open: true }, { p: "5.5,13.5 9,9.5 12,12 16.5,6", open: true }],
    home: [{ p: "2.5,9.5 10,3.2 17.5,9.5", open: true }, { p: "5,7.6 5,16.5 15,16.5 15,7.6", open: true }, { r: [8.5, 11.5, 3, 5] }],
    media: [{ r: [2, 4, 16, 12] }, { p: "8.5,7.5 8.5,12.5 12.5,10" }],
    network: [{ r: [8, 2.5, 4, 4] }, { r: [2.5, 13.5, 4, 4] }, { r: [13.5, 13.5, 4, 4] }, { l: [10, 6.5, 10, 10] }, { l: [4.5, 10, 15.5, 10] }, { l: [4.5, 10, 4.5, 13.5] }, { l: [15.5, 10, 15.5, 13.5] }],
    folder: [{ p: "2.5,4.5 8,4.5 9.5,6.5 17.5,6.5 17.5,15.5 2.5,15.5" }, { l: [2.5, 9, 17.5, 9] }],
    terminal: [FRAME, { p: "5.5,8 8,10.5 5.5,13", open: true }, { l: [10, 13, 14, 13] }],
    database: [{ r: [3, 4, 14, 12] }, { l: [3, 8, 17, 8] }, { l: [3, 12, 17, 12] }, { l: [8, 8, 8, 16] }],
    printer: [{ p: "6,7 6,2.5 14,2.5 14,7", open: true }, { r: [2.5, 7, 15, 7] }, { r: [6, 11.5, 8, 6] }, { l: [14.5, 9.5, 15.5, 9.5] }],
    socket: [{ p: "3,4.5 17,4.5 17,14 13.5,14 13.5,16.5 6.5,16.5 6.5,14 3,14" }, { l: [7, 7.5, 7, 9.5] }, { l: [9, 7.5, 9, 9.5] }, { l: [11, 7.5, 11, 9.5] }, { l: [13, 7.5, 13, 9.5] }],
};

function ShapeEl({ s, draw, dash }: { s: Shape; draw?: boolean; dash?: string }) {
    // 重畫：每條線 pathLength=1、虛線長 1，從 1 畫到 0（`animate-glyph-draw`）。/ Redraw: pathLength 1, dashed 1 → 0.
    const anim = draw ? { pathLength: 1, strokeDasharray: 1, className: "animate-glyph-draw" } : dash ? { strokeDasharray: dash } : {};
    if ("r" in s) return <rect x={s.r[0]} y={s.r[1]} width={s.r[2]} height={s.r[3]} rx={1} {...anim} />;
    if ("l" in s) return <line x1={s.l[0]} y1={s.l[1]} x2={s.l[2]} y2={s.l[3]} {...anim} />;
    return s.open ? <polyline points={s.p} {...anim} /> : <polygon points={s.p} {...anim} />;
}

/** 一個服務小圖；`draw` = 一筆一筆畫出來（確認到了的那一刻），開始畫時呼叫 `onDrawn`。/ A service drawing; `draw` strokes it in (the moment it is confirmed) and calls `onDrawn` as it starts. */
export function PortGlyphIcon({ glyph, size = 18, draw = false, onDrawn, className }: { glyph: PortGlyph; size?: number; draw?: boolean; onDrawn?: () => void; className?: string }) {
    return (
        <svg viewBox="0 0 20 20" width={size} height={size} fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden className={cn("shrink-0", className)} onAnimationStart={draw ? onDrawn : undefined}>
            {GLYPHS[glyph].map((s, i) => <ShapeEl key={i} s={s} draw={draw} />)}
        </svg>
    );
}

/**
 * 格子左邊的小磚：確認過 = 實心的底；猜的 = 虛線框；確認中 = 虛線往前走；沒回應 = 虛線框、圖變淡。
 * The tile's left square: confirmed = a filled base; guessed = a dashed frame; checking = the dashes march; no answer =
 * a dashed frame with the drawing faded.
 */
export function GlyphTile({ glyph, state, draw = false, onDrawn, className }: { glyph: PortGlyph; state: SchemeState; draw?: boolean; onDrawn?: () => void; className?: string }) {
    const sure = state === "sure";
    // 要不要畫在掛上時就定了：一開始畫就告訴外面（記下來），中途翻頁走掉也不會回來再畫一次。
    // Whether to draw is fixed at mount: the parent hears as soon as it starts, so leaving mid-way never replays it.
    const [play] = useState(draw);
    return (
        <span
            className={cn(
                "relative grid size-9 shrink-0 place-items-center rounded-md transition-colors",
                sure ? "bg-muted text-foreground/75 group-hover:bg-primary/10 group-hover:text-primary" : "text-muted-foreground group-hover:text-foreground",
                className,
            )}
        >
            {!sure && (
                <svg viewBox="0 0 36 36" className="absolute inset-0 size-full" fill="none" stroke="currentColor" strokeWidth={1.25} aria-hidden>
                    <rect x={0.75} y={0.75} width={34.5} height={34.5} rx={5.5} strokeDasharray="3.2 2.6" className={cn("opacity-70", state === "checking" && "animate-dash-march motion-reduce:[stroke-dasharray:0.6_2.4] motion-reduce:[stroke-linecap:round]")} />
                </svg>
            )}
            <PortGlyphIcon glyph={glyph} draw={play} onDrawn={onDrawn} className={cn(state === "silent" && "opacity-45")} />
        </span>
    );
}

/** 分類欄的記號：網頁 = 實線、通常是 = 長虛線、可能是 = 點線、不是網頁 = 網路孔。/ The kinds rail's marks. */
const KIND_DASH: Record<Exclude<PortGroup, "no">, string | undefined> = { seen: undefined, usual: "3 1.6", maybe: "0.1 2.2" };
export function KindMark({ kind, className }: { kind: PortGroup; className?: string }) {
    if (kind === "no") return <PortGlyphIcon glyph="socket" size={16} className={className} />;
    const dash = KIND_DASH[kind];
    return (
        <svg viewBox="0 0 20 20" width={16} height={16} fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden className={cn("shrink-0", className)}>
            <ShapeEl s={FRAME} dash={dash} />
            <ShapeEl s={{ l: [2, 7, 18, 7] }} dash={dash} />
            {kind === "seen" && <ShapeEl s={{ l: [5, 11, 12, 11] }} />}
        </svg>
    );
}

/** 圖例：虛線小框 =「猜的」、實心小框 =「確認過」。/ Legend swatches: dashed = guessed, filled = confirmed. */
export function GuessSwatch({ className }: { className?: string }) {
    return (
        <svg viewBox="0 0 14 14" width={13} height={13} fill="none" stroke="currentColor" strokeWidth={1.25} aria-hidden className={cn("inline-block shrink-0 align-[-0.125em]", className)}>
            <rect x={0.75} y={0.75} width={12.5} height={12.5} rx={2.5} strokeDasharray="2.4 1.9" />
        </svg>
    );
}

export function SureSwatch({ className }: { className?: string }) {
    return <span aria-hidden className={cn("inline-block size-[13px] shrink-0 rounded-[3px] bg-muted ring-1 ring-border", className)} />;
}

/**
 * 空清單 / 列不出來的插圖：一台機器、前面一排網路孔、全空著；左邊一條線接到它（SSH 進來的路）。
 * The empty / can't-list drawing: a box with a row of jacks on its front, all empty, and a line coming in from the left
 * (the SSH way in).
 */
export function EmptyDevice({ className }: { className?: string }) {
    const jacks = [0, 1, 2, 3, 4];
    return (
        <svg viewBox="0 0 168 64" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden className={cn("h-20 w-auto", className)}>
            <line x1={2} y1={32} x2={22} y2={32} strokeDasharray="3 3" className="opacity-60" />
            <rect x={22} y={12} width={140} height={40} rx={4} />
            {/* 電源燈亮著：機器在，只是沒有東西在聽。/ The power light is on: the box is there, nothing listens. */}
            <rect x={32} y={30} width={4} height={4} rx={0.5} fill="currentColor" stroke="none" className="opacity-60" />
            {jacks.map((i) => {
                const x = 50 + i * 21;
                return <polygon key={i} points={`${x},26 ${x + 15},26 ${x + 15},36 ${x + 11},36 ${x + 11},39 ${x + 4},39 ${x + 4},36 ${x},36`} strokeWidth={1.25} className="opacity-45" />;
            })}
        </svg>
    );
}
