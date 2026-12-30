"use client";

/**
 * 一個存取的改變：「erin 檢視，帳號 pi → 沒有存取」，之後才變的、或只給一段時間的，下一行說從什麼時候起、到什麼時候為止；
 * 箭頭說那時候比不改多還是少。之後還會再變的，一次一段（`AccessMoves`）。說「誰會變」的地方都用它（群組的預告、分享視窗）。
 * One change of access: "erin View, accounts pi → no access", and on the next line from when, if not at once, and until when, if
 * only for a while; the arrow says whether it is more or less than without the change. When it changes again later, each time is
 * told (`AccessMoves`). Wherever the page says who would change, it is this (a group's preview, the share dialog).
 */
import React, { useState } from "react";
import { ArrowDownRight, ArrowUpRight } from "lucide-react";
import { accessText, momentText } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";
import type { Move } from "@/lib/moments";
import { foldList } from "@/lib/peopleGroups";
import { cn } from "@/lib/utils";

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

/** 一個人（或一個群組、一條通道）從現在起的每一次改變；名字只寫在第一次前面。/ Every change of a person (or a group, or a tunnel) from now on; the name is in front of the first one only. */
export function AccessMoves({ moves, children }: { moves: Move[]; children?: React.ReactNode }) {
    return (
        <EachChange all={moves} className="ml-5">
            {(move, i) => <AccessMove move={move}>{i === 0 && children}</AccessMove>}
        </EachChange>
    );
}

/** 好幾次改變，照先後：三次以內都列；更多的先列兩次，按一下看全部。/ Several changes, in turn: up to three are all there; of more, the first two, and a click shows the rest. */
export function EachChange<T>({ all, className, children }: { all: T[]; className?: string; children: (one: T, i: number) => React.ReactNode }) {
    const { t } = useI18n();
    const [open, setOpen] = useState(false);
    const { shown, more } = foldList(all, all.length > 3 ? 2 : 3);
    return (
        <>
            {(open ? all : shown).map((one, i) => (
                <React.Fragment key={i}>{children(one, i)}</React.Fragment>
            ))}
            {more > 0 && (
                <button type="button" onClick={() => setOpen((v) => !v)} aria-expanded={open} className={cn("block text-xs text-muted-foreground underline underline-offset-2 hover:text-foreground", className)}>
                    {open ? t("peopleGroups.showLess") : t("share.ahead.more", { count: more })}
                </button>
            )}
        </>
    );
}
