"use client";

/**
 * 指令頁左邊的清單：一個功能一列（圖示 + 名字 + 幾件事），打開的那個功能底下是它能做的每一件事——填空任務在前
 * （右邊是 ssh 的旗標），再來是 CLI 的範例。一次只開一個功能；點功能就開它、並顯示它的第一件事，所以右邊永遠有東西。
 * 最上面一組是 telepy CLI 的說明（安裝與登入——旁邊的點說這台電腦登入過沒——、所有指令、疑難排解），最後一列連到
 * SSH config 編輯器（那是另一頁）。清單自己捲（黏在畫面上），選到的那一列會捲進來。窄的時候沒有這份清單：
 * `SheetPicker` 是兩個下拉（功能或說明、要做的事）。
 * The list on the left of the commands page: one row per feature (icon, name, how many things), and under the open
 * feature everything it can do — fill-in tasks first (the ssh flag on the right), then the CLI's examples. One
 * feature is open at a time; clicking a feature opens it and shows its first item, so the right side is never empty.
 * Above them is the telepy CLI's guide (install and sign in — the dot beside it says whether this account's CLI has
 * signed in —, all commands, troubleshooting), and the last row leads to the SSH config editor (another page). The
 * list scrolls by itself (it sticks to the screen) and brings the current row into view. Narrow screens have no list:
 * `SheetPicker` is two selects (the feature or guide, the thing to do).
 */
import React, { useEffect, useRef } from "react";
import Link from "next/link";
import { ArrowUpRight, ChevronRight, FileCode2, Terminal } from "lucide-react";
import { TOPIC_ICON } from "@/components/cheatsheet/TopicPath";
import { Field } from "@/components/ui/field";
import { SelectBox } from "@/components/ui/select-box";
import { useI18n } from "@/lib/i18n";
import type { CliTopicId } from "@/lib/cliExamples.gen";
import { GUIDE_TITLE, guideOf, type GuideId, type SheetFeature, type SheetItem } from "@/lib/sheetTree";
import type { TranslationKey } from "@/locales/en";
import { cn } from "@/lib/utils";

const topicLabel = (id: CliTopicId) => `cli.topic.${id}` as TranslationKey;
const ROW = "flex w-full min-w-0 items-center gap-2 rounded-md text-left text-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

const EDITOR_HREF = "/tunnels/ssh-config";

interface Props {
    tree: readonly SheetFeature[];
    /** 最後看的那一件事（顯示說明時，它的功能還是開著）。/ The item shown last (its feature stays open while a guide is shown). */
    current: SheetItem;
    /** 正在看哪個說明；null = 看的是 `current`。/ The guide being shown; null = `current` is. */
    guide: GuideId | null;
    /** 可以看的說明（CLI 的功能被關掉就是空的）。/ The guides on offer (none when the CLI's features are off). */
    guides: readonly GuideId[];
    /** telepy 在這個帳號登入過沒；null = 還不知道。/ Whether telepy has signed in for this account; null = not known yet. */
    cliReady: boolean | null;
    onPick: (item: SheetItem) => void;
    onGuide: (guide: GuideId) => void;
    className?: string;
}

export function SheetRail({ tree, current, guide, guides, cliReady, onPick, onGuide, className }: Props) {
    const { t } = useI18n();
    const box = useRef<HTMLElement>(null);
    // 選到的那一列捲進清單裡（只捲清單自己，不動整頁）。/ Bring the current row into view inside the list (the list only, never the page).
    useEffect(() => {
        const el = box.current;
        const row = el?.querySelector<HTMLElement>('[aria-current="true"]');
        if (!el || !row || el.scrollHeight <= el.clientHeight) return;
        const top = row.offsetTop - el.offsetTop;
        if (top < el.scrollTop) el.scrollTop = Math.max(0, top - 48);
        else if (top + row.offsetHeight > el.scrollTop + el.clientHeight) el.scrollTop = top + row.offsetHeight - el.clientHeight + 16;
    }, [current.id, guide]);
    return (
        <nav ref={box} className={cn("relative overflow-y-auto overscroll-contain rounded-xl border border-border bg-card p-1.5 shadow-card [scrollbar-width:thin]", className)} aria-label={t("sheet.tasks.label")}>
            <ul className="space-y-0.5">
                {/* telepy CLI：想用它的人，怎麼裝、有哪些指令、出問題怎麼查，都在同一頁；跟功能一樣是一列，點了才展開；排在最上面，想用 CLI 的人從這裡開始。
                    The telepy CLI: how to install it, every command and what to check, on the same page; one row like a feature, unfolding on a click. It comes first: it is where people who want the CLI start. */}
                {guides.length > 0 && (
                    <li className="mb-1.5 border-b border-border pb-1.5">
                        <button
                            type="button"
                            aria-expanded={guide !== null}
                            onClick={() => guide === null && onGuide(guides[0])}
                            className={cn(ROW, "px-2.5 py-2", guide !== null ? "text-foreground" : "text-muted-foreground hover:bg-muted/70 hover:text-foreground")}
                        >
                            <Terminal size={16} className={cn("shrink-0", guide !== null && "text-primary")} aria-hidden />
                            <span className="min-w-0 flex-1 leading-snug">{t("sheet.modeTelepy")}</span>
                            {cliReady !== null && (
                                <span className="flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
                                    <span className={cn("size-2 rounded-full", cliReady ? "bg-success" : "bg-muted-foreground/40")} aria-hidden />
                                    {t(cliReady ? "sheet.guide.installed" : "sheet.guide.notYet")}
                                </span>
                            )}
                            <ChevronRight size={14} className={cn("shrink-0 text-muted-foreground transition-transform", guide !== null && "rotate-90")} aria-hidden />
                        </button>
                        {guide !== null && (
                            <ul className="mb-1.5 ml-[1.0625rem] space-y-px border-l border-border pl-1.5">
                                {guides.map((g) => (
                                    <li key={g}>
                                        <button type="button" aria-current={guide === g ? "true" : undefined} onClick={() => onGuide(g)} className={cn(ROW, "px-2 py-1.5", guide === g ? "bg-primary/10 text-primary" : "text-foreground hover:bg-muted/70")}>
                                            <span className="min-w-0 flex-1 leading-snug">{t(GUIDE_TITLE[g])}</span>
                                        </button>
                                    </li>
                                ))}
                            </ul>
                        )}
                    </li>
                )}
                {tree.map((f) => {
                    // 看說明的時候功能都收起來：一次只開一組。/ While a guide is shown every feature is closed: one group open at a time.
                    const open = guide === null && f.id === current.topic;
                    const Icon = TOPIC_ICON[f.id];
                    return (
                        <li key={f.id}>
                            <button
                                type="button"
                                aria-expanded={open}
                                onClick={() => !open && onPick(f.items[0])}
                                className={cn(ROW, "px-2.5 py-2", open ? "text-foreground" : "text-muted-foreground hover:bg-muted/70 hover:text-foreground")}
                            >
                                <Icon size={16} className={cn("shrink-0", open && "text-primary")} aria-hidden />
                                <span className="min-w-0 flex-1 leading-snug">{t(topicLabel(f.id))}</span>
                                <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{f.items.length}</span>
                                <ChevronRight size={14} className={cn("shrink-0 text-muted-foreground transition-transform", open && "rotate-90")} aria-hidden />
                            </button>
                            {open && (
                                <ul className="mb-1.5 ml-[1.0625rem] space-y-px border-l border-border pl-1.5">
                                    {f.items.map((i) => {
                                        const active = guide === null && i.id === current.id;
                                        return (
                                            <li key={i.id}>
                                                <button
                                                    type="button"
                                                    aria-current={active ? "true" : undefined}
                                                    onClick={() => onPick(i)}
                                                    className={cn(ROW, "px-2 py-1.5", active ? "bg-primary/10 text-primary" : "text-foreground hover:bg-muted/70")}
                                                >
                                                    <span className="min-w-0 flex-1 leading-snug">{t(i.short)}</span>
                                                    {i.flag && <code className={cn("shrink-0 font-mono text-[0.6875rem]", active ? "text-primary/80" : "text-muted-foreground")}>{i.flag}</code>}
                                                </button>
                                            </li>
                                        );
                                    })}
                                </ul>
                            )}
                        </li>
                    );
                })}
                <li className="mt-1.5 border-t border-border pt-1.5">
                    <Link href={EDITOR_HREF} prefetch={false} className={cn(ROW, "px-2.5 py-2 text-muted-foreground hover:bg-muted/70 hover:text-foreground")}>
                        <FileCode2 size={16} className="shrink-0" aria-hidden />
                        <span className="min-w-0 flex-1 leading-snug">{t("nav.sshTidy")}</span>
                        <ArrowUpRight size={14} className="shrink-0" aria-hidden />
                    </Link>
                </li>
            </ul>
        </nav>
    );
}

/** 窄螢幕：功能（或 telepy CLI 的說明）與要做的事各一個下拉。/ Narrow screens: one select for the feature (or a telepy CLI guide), one for the thing to do. */
export function SheetPicker({ tree, current, guide, guides, onPick, onGuide, className }: Omit<Props, "cliReady">) {
    const { t } = useI18n();
    const feature = tree.find((f) => f.id === current.topic) ?? tree[0];
    const choose = (v: string) => {
        const g = guideOf(v.replace(/^guide:/, ""));
        if (v.startsWith("guide:") && g) onGuide(g);
        else onPick(tree.find((f) => f.id === v)!.items[0]);
    };
    return (
        <div className={cn("grid gap-3 rounded-xl border border-border bg-card p-3.5 shadow-card @[34rem]:grid-cols-2", className)}>
            <Field label={t("sheet.pick.feature")} className={cn("min-w-0", guide !== null && "@[34rem]:col-span-2")}>
                <SelectBox wrapValue searchable={false} className="h-auto min-h-10 w-full" aria-label={t("sheet.pick.feature")} value={guide !== null ? `guide:${guide}` : feature.id} onValueChange={choose}>
                    {guides.length > 0 && (
                        <optgroup label={t("sheet.modeTelepy")}>
                            {guides.map((g) => (
                                <option key={g} value={`guide:${g}`}>{t(GUIDE_TITLE[g])}</option>
                            ))}
                        </optgroup>
                    )}
                    <optgroup label={t("sheet.pick.feature")}>
                        {tree.map((f) => (
                            <option key={f.id} value={f.id} data-hint={String(f.items.length)}>{t(topicLabel(f.id))}</option>
                        ))}
                    </optgroup>
                </SelectBox>
            </Field>
            {guide === null && (
                <Field label={t("sheet.tasks.label")} className="min-w-0">
                    <SelectBox wrapValue className="h-auto min-h-10 w-full" aria-label={t("sheet.tasks.label")} value={current.id} onValueChange={(v) => onPick(feature.items.find((i) => i.id === v)!)}>
                        {feature.items.map((i) => (
                            <option key={i.id} value={i.id} data-hint={i.flag}>{t(i.short)}</option>
                        ))}
                    </SelectBox>
                </Field>
            )}
        </div>
    );
}
