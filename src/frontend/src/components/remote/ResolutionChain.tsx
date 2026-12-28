"use client";

/**
 * 「遠端的解析度為什麼是這個數字」：一張照比例畫的小圖（你的螢幕、畫面框、遠端畫面實際佔的範圍）加上一條鏈
 * （螢幕 → 畫面框 → 向遠端要的 → 遠端 → 顯示比例），解析度變小的那一列標出來，底下一句說明原因與怎麼辦。
 * 規則在 lib/resolutionChain.ts；遠端桌面的「設定」面板與遠端瀏覽器共用。
 * Why the remote has the resolution it has: a small to-scale drawing (your screen, the picture frame, where the
 * remote picture really sits) and a chain (screen → frame → asked for → remote → shown at), with the row where
 * pixels were lost marked and one sentence saying why and what to do. Rules in lib/resolutionChain.ts.
 */
import React from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { resolutionChain, sizeText, type ChainInput, type ChainNote, type ChainRow, type Size } from "@/lib/resolutionChain";
import type { TranslationKey } from "@/locales/en";

/** 量到的畫面：螢幕、縮放倍率、畫面框和它在螢幕上的位置。/ What was measured: the screen, its ratio, the frame and where it sits. */
export interface ScreenFacts {
    screen: Size;
    ratio: number;
    frame: Size | null;
    /** 畫面框左上角在螢幕上的位置（CSS 像素，估計值）。/ The frame's top-left corner on the screen (CSS px, an estimate). */
    at: { x: number; y: number } | null;
}

/** 現在的螢幕與畫面框（在事件裡呼叫，不在 render 裡）。/ Measure now (call from an event, never during render). */
export function measureScreen(frame: Element | null): ScreenFacts {
    const screen = { width: window.screen.width, height: window.screen.height };
    const ratio = window.devicePixelRatio || 1;
    const box = frame?.getBoundingClientRect();
    if (!box || box.width <= 0 || box.height <= 0) return { screen, ratio, frame: null, at: null };
    // 視窗內容區在螢幕上的位置：左右邊框平均分，上面是瀏覽器自己的列。/ The viewport's place on the screen: side borders split evenly, the browser's bars on top.
    const left = (window.screenX || 0) - ((window.screen as Screen & { availLeft?: number }).availLeft ?? 0) + Math.max(0, (window.outerWidth - window.innerWidth) / 2);
    const top = (window.screenY || 0) - ((window.screen as Screen & { availTop?: number }).availTop ?? 0) + Math.max(0, window.outerHeight - window.innerHeight);
    return { screen, ratio, frame: { width: box.width, height: box.height }, at: { x: left + box.left, y: top + box.top } };
}

const NOTE_KEY: Record<ChainNote, TranslationKey> = {
    exact: "remoteView.chain.note.exact",
    matches: "remoteView.chain.note.matches",
    hidpiOff: "remoteView.chain.note.hidpiOff",
    notFull: "remoteView.chain.note.notFull",
    fixed: "remoteView.chain.note.fixed",
    siteLimit: "remoteView.chain.note.siteLimit",
    remoteKept: "remoteView.chain.note.remoteKept",
    remoteDecides: "remoteView.chain.note.remoteDecides",
    couldAsk: "remoteView.chain.note.couldAsk",
    waiting: "remoteView.chain.note.waiting",
};

interface Props {
    input: ChainInput;
    /** 畫面框在螢幕上的位置（畫圖用）。/ Where the frame sits on the screen (for the drawing). */
    at: { x: number; y: number } | null;
    /** 顯示比例（相對 1:1 的百分比）。/ The display scale in percent of 1:1. */
    percent: number;
    /** 站台上限（長邊）；null = 不知道 / 沒有。/ The site's limit on the longer side. */
    max: number | null;
    className?: string;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

export function ResolutionChain({ input, at, percent, max, className }: Props) {
    const { t } = useI18n();
    const chain = resolutionChain(input);
    const { screen, frame, asked, remote } = input;

    // 圖：螢幕是外框；畫面框照位置與大小畫；遠端畫面在框裡實際佔的範圍（等比塞進去，置中）。
    // The drawing: the screen is the outline, the frame sits where it is, and the remote picture takes the area it really covers.
    const fw = frame ? Math.min(frame.width, screen.width) : 0;
    const fh = frame ? Math.min(frame.height, screen.height) : 0;
    const fx = frame ? clamp(at?.x ?? (screen.width - fw) / 2, 0, screen.width - fw) : 0;
    const fy = frame ? clamp(at?.y ?? (screen.height - fh) / 2, 0, screen.height - fh) : 0;
    const fit = frame && remote && remote.width > 0 && remote.height > 0 ? Math.min(fw / remote.width, fh / remote.height) : 0;
    const pw = remote ? remote.width * fit : 0;
    const ph = remote ? remote.height * fit : 0;
    const stroke = Math.max(screen.width, screen.height) / 160;

    const rows: { id: ChainRow | "shown"; label: string; value: React.ReactNode }[] = [
        { id: "screen", label: t("remoteView.chain.screen"), value: sizeText(screen) },
        { id: "frame", label: t("remoteView.chain.frame"), value: sizeText(frame) },
        { id: "asked", label: t("remoteView.chain.asked"), value: asked ? sizeText(asked) : <span className="font-sans text-muted-foreground">{t("remoteView.chain.askedNone")}</span> },
        { id: "remote", label: t("remoteView.chain.remote"), value: sizeText(remote) },
        { id: "shown", label: t("remoteView.chain.shown"), value: remote ? `${Math.round(percent)}%` : "—" },
    ];
    const weakTone = chain.tone === "warning" ? "text-warning" : "text-info";

    return (
        <div className={cn("space-y-2 text-xs", className)} data-resolution-chain={chain.note}>
            {/* 圖在左、數字在右：選單才不會太高。/ Drawing on the left, numbers on the right, so the menu stays short. */}
            <div className="flex items-start gap-3">
                <svg viewBox={`${-stroke} ${-stroke} ${screen.width + stroke * 2} ${screen.height + stroke * 2}`} className="mt-0.5 max-h-20 w-16 shrink-0" role="img" aria-label={t("remoteView.chain.drawing")}>
                    <rect x={0} y={0} width={screen.width} height={screen.height} fill="none" strokeWidth={stroke} className="stroke-border" />
                    {frame && <rect x={fx} y={fy} width={fw} height={fh} strokeWidth={stroke} className="fill-muted stroke-muted-foreground/60" />}
                    {frame && remote && <rect x={fx + (fw - pw) / 2} y={fy + (fh - ph) / 2} width={pw} height={ph} className={chain.note === "exact" ? "fill-success/70" : "fill-primary/60"} />}
                </svg>
                <dl className="grid min-w-0 flex-1 grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1">
                    {rows.map((r) => {
                        const weak = chain.weak === r.id;
                        return (
                            <React.Fragment key={r.id}>
                                <dt className={cn("flex items-center gap-1.5", weak ? weakTone : "text-muted-foreground")}>
                                    <span className={cn("size-1.5 shrink-0 rounded-full", weak ? "bg-current" : "bg-border")} aria-hidden />
                                    {r.label}
                                </dt>
                                <dd className={cn("text-right font-mono tabular-nums", weak ? weakTone : "text-foreground")}>{r.value}</dd>
                                {r.id === "screen" && chain.scaled && <dd className="col-span-2 -mt-1 text-right text-muted-foreground">{t("remoteView.chain.physical", { size: sizeText(chain.physical) })}</dd>}
                            </React.Fragment>
                        );
                    })}
                </dl>
            </div>
            <p className={cn("text-pretty", chain.tone === "ok" ? "text-success" : chain.tone === "warning" ? "text-warning" : "text-muted-foreground")}>
                {t(NOTE_KEY[chain.note], { screen: sizeText(screen), physical: sizeText(chain.physical), size: sizeText(remote), max: max ?? "—" })}
            </p>
        </div>
    );
}
