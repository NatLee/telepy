"use client";

/**
 * 通道頁面的「一格一個」入口（總覽的快速前往、連到裝置的其他連法）：圖示 + 名稱 + 一行說明；有 `href` 的是真的連結
 * （Ctrl / ⌘ 點開新分頁），其餘是按鈕。
 * The tunnel page's tiles (the overview's quick access, the other ways on "Connect to it"): icon + name + one line;
 * those with an `href` are real links (Ctrl / ⌘ opens a new tab), the rest are buttons.
 */
import React from "react";
import Link from "next/link";
import type { LucideIcon } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";

export interface QuickLink {
    id: string;
    icon: LucideIcon;
    label: TranslationKey;
    hint: TranslationKey;
    href?: string;
    onClick?: () => void;
    /** 連結被點時（仍照常前往）。/ When the link is clicked (it still navigates). */
    onNavigate?: (e: React.MouseEvent) => void;
}

export function QuickTiles({ items }: { items: QuickLink[] }) {
    const { t } = useI18n();
    return (
        <div className="@container">
            <ul className="grid grid-cols-1 gap-2 @sm:grid-cols-2 @3xl:grid-cols-3">
                {items.map((q) => {
                    const Icon = q.icon;
                    const body = (
                        <>
                            <span className="grid size-8 shrink-0 place-items-center rounded-md bg-muted text-foreground" aria-hidden>
                                <Icon size={16} />
                            </span>
                            <span className="min-w-0">
                                <span className="block text-sm text-foreground">{t(q.label)}</span>
                                <span className="block text-xs leading-snug text-muted-foreground">{t(q.hint)}</span>
                            </span>
                        </>
                    );
                    const cls = cn("flex h-full min-w-0 items-start gap-2.5 rounded-lg border border-border bg-card p-2.5 text-left transition-colors hover:border-foreground/25 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60");
                    return (
                        <li key={q.id}>
                            {q.href ? (
                                <Link href={q.href} prefetch={false} className={cls} onClick={q.onNavigate}>
                                    {body}
                                </Link>
                            ) : (
                                <button type="button" onClick={q.onClick} className={cn(cls, "w-full")}>
                                    {body}
                                </button>
                            )}
                        </li>
                    );
                })}
            </ul>
        </div>
    );
}
