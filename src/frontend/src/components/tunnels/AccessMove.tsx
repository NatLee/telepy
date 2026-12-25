"use client";

/**
 * 一個存取的改變：「erin 檢視，帳號 pi → 沒有存取」，之後才變的、或只給一段時間的，下一行說從什麼時候起、到什麼時候為止；
 * 箭頭說往後會不會比原本多。說「誰會變」的地方都用它（群組的預告、分享視窗）。
 * One change of access: "erin View, accounts pi → no access", and on the next line from when, if not at once, and until when, if
 * only for a while; the arrow says whether it is ever more than before. Wherever the page says who would change, it is this (a
 * group's preview, the share dialog).
 */
import React from "react";
import { ArrowDownRight, ArrowUpRight } from "lucide-react";
import { accessText, momentText, type Move } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";

export function AccessMove({ move, children }: { move: Move; children?: React.ReactNode }) {
    const { t, locale } = useI18n();
    const Icon = move.more ? ArrowUpRight : ArrowDownRight;
    const when = [move.from && t("impact.from", { when: momentText(move.from, locale) }), move.until && t("impact.until", { when: momentText(move.until, locale) })].filter(Boolean).join(" ");
    return (
        <span className="flex items-start gap-1.5">
            <Icon size={14} className={move.more ? "mt-0.5 shrink-0 text-success" : "mt-0.5 shrink-0 text-warning"} aria-hidden />
            <span className="min-w-0 text-muted-foreground [overflow-wrap:anywhere]">
                {children && <span className="text-foreground">{children} </span>}
                {accessText(move.before, t)} → <span className="text-foreground">{accessText(move.after, t)}</span>
                {when && <span className="block">{when}</span>}
            </span>
        </span>
    );
}
