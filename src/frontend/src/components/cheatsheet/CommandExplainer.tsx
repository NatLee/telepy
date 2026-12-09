"use client";

/**
 * 指令解說：主指令列本身就是說明書。指令的每一段各一個顏色、底下一條色線；滑鼠移過去（或 Tab 聚焦、手機點一下）
 * 那一段就亮起來，下面那一列換成「這一段是什麼 + 完整說明」；沒有指到任何一段時，那一列是每一段幾個字的圖例
 * （也能指）。點一下會釘住，再點一次放開。跟上面的填空句雙向連動：指到指令的某段，`onActive` 告訴頁面去點亮對應的
 * 空格；頁面把正在編輯的那一格對應的段落用 `lit` 傳回來，這裡就把那幾段亮起來。
 * 填空任務（`CommandExplainer`，每段有幾個字的標籤與一句完整說明）和 CLI 範例（`ExampleExplainer`，`lib/cliParts.ts`
 * 的幾個字——整句的說明是範例自己的那段文字）畫的是同一個 `CommandParts`，所以任務和範例看起來是同一種東西。
 * `TaskRun` 是底下「跑起來長這樣」的終端機：指令、真的會印的那幾行、再一句接下來會怎樣（那句不是終端機印的，所以長得不一樣）。
 * The command explainer: the main command bar is its own manual. Every part has a colour and a line under it; hover
 * (or Tab to, or tap) a part and it lights up while the row below becomes "what this part is + the full explanation";
 * with nothing pointed at, that row is a legend of a few words per part (pointable too). A click pins a part, another
 * click releases it. It is linked both ways with the fill-in sentence above: pointing at a part tells the page through
 * `onActive` to light the blanks it uses, and the page passes back, as `lit`, the parts of the blank being edited.
 * The fill-in tasks (`CommandExplainer`: a label of a few words and a full sentence per part) and the CLI examples
 * (`ExampleExplainer`: the few words of `lib/cliParts.ts` — the full story is the example's own note) draw the same
 * `CommandParts`, so a task and an example read as one kind of thing.
 * `TaskRun` is the "what a run looks like" terminal under it: the command, the lines really printed, then one
 * sentence on what happens next (not printed by the terminal, so it looks different).
 */
import React, { useMemo, useState } from "react";
import { MousePointerClick } from "lucide-react";
import { Breakable, CopyButton, PART_COLORS } from "@/components/cheatsheet/CommandView";
import { linePieces } from "@/lib/cliParts";
import { useI18n } from "@/lib/i18n";
import { SHORT_LABEL, segmentsToString, type Segment } from "@/lib/forwardRecipes";
import type { TaskOutput } from "@/lib/taskOutput";
import { cn } from "@/lib/utils";

/** 指令的一段。/ One part of a command. */
export interface ExplainPart {
    text: string;
    /** 幾個字的標籤（圖例）；沒有 = 這一段不解說。/ The label of a few words (the legend); none = this part isn't explained. */
    short?: string | null;
    /** 完整的一句（指到時顯示）；沒有就只亮起圖例。/ The full sentence shown while pointed at; without one only the legend lights. */
    detail?: string | null;
    /** 前面不空格（`ID=$(` 緊接著指令）。/ No space before it (`ID=$(` runs straight into the command). */
    glued?: boolean;
}

interface PartsProps {
    parts: ExplainPart[];
    /** 複製的字（整行原文）。/ What Copy copies (the line as written). */
    copyText: string;
    lit?: readonly number[];
    onActive?: (index: number | null) => void;
    onCopy?: () => void;
    /** 有完整說明時，圖例上面那句「把滑鼠移到…」。/ The "point at…" hint above the legend, for parts that have a full sentence. */
    hint?: boolean;
    /** 好幾行指令裡的一行：複製按鈕用小的。/ One of several lines: a small Copy button. */
    compact?: boolean;
}

export function CommandParts({ parts, copyText, lit = [], onActive, onCopy, hint = true, compact = false }: PartsProps) {
    const { t } = useI18n();
    const id = React.useId();
    const [hover, setHover] = useState<number | null>(null);
    const [pinned, setPinned] = useState<number | null>(null);
    const explained = (i: number | null) => i !== null && !!(parts[i]?.short || parts[i]?.detail);
    // 指令換了（換任務、換跑法、選項多一段）而釘住的那段不在了：當作沒釘。/ The command changed and the pinned part is gone: treat it as unpinned.
    const pin = explained(pinned) ? pinned : null;
    const active = hover ?? pin ?? (lit.length > 0 ? lit[0] : null);
    const point = (i: number | null) => {
        setHover(i);
        onActive?.(i ?? pin);
    };
    const toggle = (i: number) => {
        const next = pin === i ? null : i;
        setPinned(next);
        onActive?.(next ?? hover);
    };
    const on = (i: number) => active === i || lit.includes(i);
    const part = active !== null ? parts[active] : null;
    // 顏色只給有解說的段，照順序輪；標籤一樣的幾段（`exec` 的兩台裝置）同一個顏色，圖例只列一次。
    // Colours go to the explained parts only, in order; parts with the same label (the two devices of `exec`) share one, and the legend lists it once.
    const seen = new Map<string, number>();
    const first = parts.map((p, i) => {
        if (!p.short || p.detail) return i;
        if (!seen.has(p.short)) seen.set(p.short, i);
        return seen.get(p.short)!;
    });
    let n = 0;
    const own = parts.map((p, i) => (first[i] === i && (p.short || p.detail) ? PART_COLORS[n++ % PART_COLORS.length] : null));
    const colours = parts.map((_, i) => own[first[i]]);
    const legend = parts.some((p) => p.short);

    return (
        <div className="code-terminal min-w-0 rounded-xl border border-slate-800 bg-[#0b1020] shadow-card" onMouseLeave={() => point(null)}>
            <div className={cn("flex gap-3 p-3 pl-4", compact ? "items-start" : "flex-col sm:flex-row sm:items-start")}>
                <div className={cn("min-w-0 flex-1 py-1 font-mono leading-[2.1] text-slate-200", compact ? "text-sm" : "text-[1rem]")} role="group" aria-label={t("sheet.explainer.label")}>
                    <span className="select-none text-slate-500">$ </span>
                    {parts.map((p, i) => {
                        const color = colours[i];
                        const body = <Breakable text={p.text} />;
                        const gap = i > 0 && !p.glued ? " " : "";
                        if (!color) return <React.Fragment key={i}>{gap}<span className="text-slate-200 [overflow-wrap:anywhere]">{body}</span></React.Fragment>;
                        return (
                            <React.Fragment key={i}>
                                {gap}
                                <button
                                    type="button"
                                    aria-pressed={pin === i}
                                    aria-describedby={active === i && p.detail ? `${id}-now` : undefined}
                                    title={p.detail ? undefined : p.short ?? undefined}
                                    onMouseEnter={() => point(i)}
                                    onFocus={() => point(i)}
                                    onBlur={() => point(null)}
                                    onClick={() => toggle(i)}
                                    className={cn(
                                        "relative inline cursor-help rounded-sm px-0.5 text-left font-mono transition-colors [overflow-wrap:anywhere] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/60",
                                        color.text,
                                        on(i) ? "bg-white/15" : active !== null ? "opacity-45" : "",
                                    )}
                                    style={{ boxShadow: `inset 0 -2px 0 0 currentColor` }}
                                >
                                    {body}
                                </button>
                            </React.Fragment>
                        );
                    })}
                </div>
                <CopyButton text={copyText} big={!compact} onCopy={onCopy} />
            </div>
            {/* 說明列：圖例與說明疊在同一格（沒輪到的那個只是看不見），高度永遠是兩者較高的那個，指來指去時下面的東西不會跳。
                The explanation row: the legend and the explanation share one grid cell (the other is merely invisible), so
                the row is always as tall as the taller one and nothing below jumps while pointing around. */}
            {legend && (
                <div className={cn("grid border-t border-white/10 px-4 [&>*]:col-start-1 [&>*]:row-start-1", compact ? "py-2" : "py-2.5")}>
                    <div className={cn("space-y-1.5", part?.detail && "invisible")} aria-hidden={part?.detail ? true : undefined}>
                        {hint && (
                            <p className="flex items-center gap-1.5 text-xs text-slate-400">
                                <MousePointerClick size={13} className="shrink-0" aria-hidden /> {t("sheet.explainer.hint")}
                            </p>
                        )}
                        <ul className="flex flex-wrap gap-x-3 gap-y-1">
                            {parts.map((p, i) => {
                                const color = colours[i];
                                if (!color || !p.short || first[i] !== i) return null;
                                return (
                                    <li key={i}>
                                        <button
                                            type="button"
                                            tabIndex={-1}
                                            onMouseEnter={() => point(i)}
                                            onClick={() => toggle(i)}
                                            className={cn("inline-flex items-center gap-1.5 rounded-sm text-left text-xs transition-[color,opacity] hover:text-white", on(i) || (active !== null && first[active] === i) ? "text-white" : active !== null ? "text-slate-300 opacity-55" : "text-slate-300")}
                                        >
                                            <span className={cn("inline-block h-[3px] w-3 shrink-0 rounded-full", color.bar)} aria-hidden />
                                            {p.short}
                                        </button>
                                    </li>
                                );
                            })}
                        </ul>
                    </div>
                    {part?.detail && (
                        <p id={`${id}-now`} role="status" className="self-start text-sm leading-relaxed text-slate-300">
                            <span className={cn("mr-2 inline-flex items-center gap-1.5 font-medium", colours[active!]!.text)}>
                                <span className={cn("inline-block size-2 rounded-full", colours[active!]!.bar)} aria-hidden />
                                {part.short ?? part.text}
                            </span>
                            {part.detail}
                        </p>
                    )}
                </div>
            )}
        </div>
    );
}

interface Props {
    segments: Segment[];
    /** 頁面要亮的段落（正在編輯的空格用到的那幾段）。/ Parts the page wants lit (those the blank being edited appears in). */
    lit?: readonly number[];
    /** 指到 / 釘住了哪一段（null = 沒有）。/ The part pointed at or pinned (null = none). */
    onActive?: (index: number | null) => void;
    onCopy?: () => void;
}

/** 填空任務的指令：每段有標籤與完整說明。/ A fill-in task's command: a label and a full sentence per part. */
export function CommandExplainer({ segments, lit, onActive, onCopy }: Props) {
    const { t } = useI18n();
    const parts: ExplainPart[] = segments.map((s) => ({
        text: s.tokens.map((tk) => tk.text).join(" "),
        short: s.explain && SHORT_LABEL[s.explain.key] ? t(SHORT_LABEL[s.explain.key]!, s.explain.vars) : null,
        detail: s.explain ? t(s.explain.key, s.explain.vars) : null,
    }));
    return <CommandParts parts={parts} copyText={segmentsToString(segments)} lit={lit} onActive={onActive} onCopy={onCopy} />;
}

/** CLI 範例的一行：`lib/cliParts.ts` 的每一段配幾個字。只有指令本身的那種（`telepy doctor`）就沒有圖例。/ One line of a CLI example: a few words per part from `lib/cliParts.ts`; a bare command (`telepy doctor`) gets no legend. */
export function ExampleExplainer({ value, compact = false }: { value: string; compact?: boolean }) {
    const { t } = useI18n();
    const parts = useMemo<ExplainPart[]>(() => {
        const pieces = linePieces(value);
        // 只有指令本身有說明 = 沒有要解說的：整行照原樣。/ Only the command is labelled = nothing to explain: the line as it is.
        const explain = pieces.some((p) => p.label && !p.command);
        return pieces.map((p) => ({ text: p.text, short: explain && p.label ? t(p.label.key, p.label.vars) : null, glued: !p.space }));
    }, [value, t]);
    return <CommandParts parts={parts} copyText={value} hint={false} compact={compact} />;
}

/** 「跑起來長這樣」：指令、會印的那幾行、接下來會怎樣。/ "What a run looks like": the command, the lines printed, what happens next. */
export function TaskRun({ command, output }: { command: string; output: TaskOutput }) {
    const { t } = useI18n();
    return (
        <figure className="overflow-hidden rounded-lg bg-[oklch(0.2_0.012_260)] ring-1 ring-black/10 dark:bg-[oklch(0.14_0.01_260)] dark:ring-white/10">
            <figcaption className="px-3 pt-2 text-xs text-white/50">{t("sheet.out.title")}</figcaption>
            <pre className="overflow-x-auto px-3 pt-2 font-mono text-[0.8125rem] leading-relaxed text-white/85">
                <span className="block whitespace-pre-wrap text-white [overflow-wrap:anywhere]">$ {command}</span>
                {output.lines.map((l, i) => (
                    <span key={i} className={cn("block", /\S {2,}\S/.test(l) ? "whitespace-pre" : "whitespace-pre-wrap [overflow-wrap:anywhere]")}>{l || " "}</span>
                ))}
            </pre>
            {/* 這句不是終端機印的：換一種字、前面一條線。/ Not printed by the terminal, so another face and a rule in front. */}
            <p className="mx-3 mb-2.5 mt-2 border-l-2 border-white/25 pl-2.5 text-xs leading-relaxed text-white/65">{t(output.note, output.vars)}</p>
        </figure>
    );
}
