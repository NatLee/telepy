/**
 * 流程圖的零件（金鑰頁說明的總覽、金鑰群組怎麼運作）：一排節點（寬容器橫排、頂端對齊，窄的直排）、節點（圖示 + 標題 +
 * 內容，標題換行不截斷）、節點之間帶箭頭的直線。「金鑰去哪」本身是 `KeyReachDiagram`。
 * Flow diagram parts (the keys explainer's overview, how key groups work): a row of nodes (a top-aligned row in a wide
 * container, a column below), a node (icon + title + content; titles wrap), the arrowed link between nodes. "Where a
 * key goes" itself is `KeyReachDiagram`.
 */
import React from "react";
import { cn } from "@/lib/utils";

/** 一排節點：寬容器橫排（頂端對齊），窄容器直排。/ The row of nodes: a top-aligned row from @3xl, a column below. */
function Row({ label, stretch = false, children }: { label: string; stretch?: boolean; children: React.ReactNode }) {
    return (
        <div className="@container">
            <div className={cn("flex flex-col @3xl:flex-row", stretch ? "@3xl:items-stretch" : "@3xl:items-start")} role="img" aria-label={label}>
                {children}
            </div>
        </div>
    );
}

/** 節點：圖示 + 標題 + 內容。標題換行不截斷。/ A node tile; the title wraps instead of truncating. */
function Node({ icon: Icon, title, children, className, active = true }: { icon: React.ComponentType<{ size?: number; className?: string }>; title: string; children?: React.ReactNode; className?: string; active?: boolean }) {
    return (
        <div className={cn("flex min-w-0 flex-col gap-1.5 rounded-xl bg-card p-2.5 ring-1 ring-border", !active && "opacity-60", className)}>
            <div className="flex min-w-0 items-start gap-1.5 text-xs text-muted-foreground">
                <span className="grid h-[1.125rem] shrink-0 place-items-center" aria-hidden>
                    <Icon size={13} className="text-primary" />
                </span>
                <span className="min-w-0 [overflow-wrap:anywhere]">{title}</span>
            </div>
            {children}
        </div>
    );
}

/**
 * 節點之間帶箭頭的直線：窄容器是往下的短線，寬容器是往右的短線，高度對齊節點標題那一行
 * （預設對齊 `Node`；別的節點用 `className` 調 `@3xl:mt-*`）。
 * The arrowed link between nodes: down in a column, right in a row, level with the node titles (defaults to
 * `Node`; other tiles pass their own `@3xl:mt-*`).
 */
function Link({ tone = "neutral", className }: { tone?: "neutral" | "success"; className?: string }) {
    const color = tone === "success" ? "text-success" : "text-muted-foreground/50";
    return (
        <span className={cn("flex shrink-0 justify-center self-center @3xl:mt-[0.9375rem] @3xl:self-start", color, className)} aria-hidden>
            <svg className="h-5 w-2 @3xl:hidden" viewBox="0 0 8 20" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round">
                <path d="M4 1v17M1.5 15.5 4 18l2.5-2.5" vectorEffect="non-scaling-stroke" />
            </svg>
            <svg className="hidden h-2 w-6 @3xl:block" viewBox="0 0 24 8" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round">
                <path d="M1 4h21M19.5 1.5 22 4l-2.5 2.5" vectorEffect="non-scaling-stroke" />
            </svg>
        </span>
    );
}

export { Row as FlowRow, Node as FlowNode, Link as FlowLink };
