/**
 * 清單底下的分頁列：「第 11–20 筆，共 47 筆」、每頁筆數、上一頁 / 頁碼 / 下一頁（手機只留「2 / 5」）。
 * 資料不超過最小的每頁筆數時整列不出現。換頁時若清單頂端已捲出畫面，就捲回清單頂端。
 * The pager under a list: "11–20 of 47", page size, previous / page numbers / next ("2 / 5" on phones). Hidden
 * while everything fits on the smallest page. Changing pages scrolls back to the list's top when it is off screen.
 */
import React from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { Button } from "@/components/ui/button";
import { SelectBox } from "@/components/ui/select-box";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { pageWindow } from "@/lib/pagination";
import type { PaginationState } from "@/hooks/usePagination";

export function Pagination({
    pager,
    anchor,
    className,
    compact = false,
    label,
}: {
    pager: PaginationState;
    /** 換頁後若它已捲出畫面就捲回來（清單或段落的頂端）。/ Scrolled back into view after a page change when off screen. */
    anchor?: React.RefObject<HTMLElement | null> | (() => HTMLElement | null);
    className?: string;
    /** 只有「‹ 1–10 / 40 ›」（樹裡、卡片裡的小分頁）。/ Just "‹ 1–10 of 40 ›" (small pagers inside trees and cards). */
    compact?: boolean;
    /** 一頁裡有好幾個分頁列時，各自的名稱（螢幕報讀才分得出來）。/ Each pager's own name when a page has several (so screen readers can tell them apart). */
    label?: string;
}) {
    const { t } = useI18n();
    if (pager.total <= (compact ? pager.size : pager.sizes[0])) return null;
    const go = (p: number) => {
        pager.setPage(p);
        requestAnimationFrame(() => {
            const el = typeof anchor === "function" ? anchor() : anchor?.current;
            if (el && el.getBoundingClientRect().top < 0) el.scrollIntoView({ block: "start" });
        });
    };
    if (compact) {
        return (
            <nav aria-label={label ?? t("ui.page.aria")} className={cn("flex items-center gap-1 text-xs text-muted-foreground", className)}>
                <Button type="button" variant="ghost" size="icon-xs" disabled={pager.page <= 1} onClick={() => go(pager.page - 1)} aria-label={t("ui.page.prev")} title={t("ui.page.prev")}>
                    <ChevronLeft />
                </Button>
                <span className="tabular-nums">{t("ui.page.range", { from: pager.from, to: pager.to, total: pager.total })}</span>
                <Button type="button" variant="ghost" size="icon-xs" disabled={pager.page >= pager.count} onClick={() => go(pager.page + 1)} aria-label={t("ui.page.next")} title={t("ui.page.next")}>
                    <ChevronRight />
                </Button>
            </nav>
        );
    }
    return (
        <nav aria-label={label ?? t("ui.page.aria")} className={cn("flex flex-wrap items-center justify-between gap-x-4 gap-y-2 text-xs text-muted-foreground", className)}>
            <span className="tabular-nums">{t("ui.page.range", { from: pager.from, to: pager.to, total: pager.total })}</span>
            <div className="flex flex-wrap items-center gap-2">
                <SelectBox value={pager.size} onValueChange={(v) => pager.setSize(Number(v))} aria-label={t("ui.page.size")} className="w-auto h-8 text-xs">
                    {pager.sizes.map((n) => (
                        <option key={n} value={n}>
                            {t("ui.page.sizeOption", { size: n })}
                        </option>
                    ))}
                </SelectBox>
                {pager.count > 1 && (
                    <div className="flex items-center gap-0.5">
                        <Button type="button" variant="ghost" size="icon-sm" disabled={pager.page <= 1} onClick={() => go(pager.page - 1)} aria-label={t("ui.page.prev")} title={t("ui.page.prev")}>
                            <ChevronLeft />
                        </Button>
                        {pageWindow(pager.page, pager.count).map((p, i) =>
                            p === "gap" ? (
                                <span key={`gap-${i}`} className="hidden w-6 text-center sm:inline" aria-hidden>
                                    …
                                </span>
                            ) : (
                                <button
                                    key={p}
                                    type="button"
                                    onClick={() => go(p)}
                                    aria-label={t("ui.page.goto", { page: p })}
                                    aria-current={p === pager.page ? "page" : undefined}
                                    className={cn(
                                        "hidden h-8 min-w-8 place-items-center rounded-md px-1.5 tabular-nums transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60 sm:grid",
                                        p === pager.page ? "bg-primary/10 text-primary" : "text-muted-foreground hover:bg-muted hover:text-foreground"
                                    )}
                                >
                                    {p}
                                </button>
                            )
                        )}
                        <span className="px-1.5 tabular-nums text-foreground sm:hidden">
                            {pager.page} / {pager.count}
                        </span>
                        <Button type="button" variant="ghost" size="icon-sm" disabled={pager.page >= pager.count} onClick={() => go(pager.page + 1)} aria-label={t("ui.page.next")} title={t("ui.page.next")}>
                            <ChevronRight />
                        </Button>
                    </div>
                )}
            </div>
        </nav>
    );
}
