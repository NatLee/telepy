"use client";

/**
 * 會解釋自己的一行指令（CLI 範例用）：跟 `CommandLine` 同一個框，但指令的每一段各有一個顏色與底線，框的下半是圖例——
 * 一段一個色條加幾個字（`lib/cliParts.ts`）。圖例一直都在，不用滑鼠也看得到；指到某一段（或它的圖例、手機上點一下）
 * 兩邊一起亮、其他變淡。只有指令本身、沒有別的可說的那種（`telepy doctor`）就是原本的 `CommandLine`。
 * 填空任務那張深色的 `CommandExplainer` 還多一句完整說明；範例的完整說明已經是它的那段文字，這裡不重複。
 * A command line that explains itself (for the CLI examples): the same box as `CommandLine`, but every part of the
 * command has its own colour and underline, and the lower half of the box is the legend — a bar and a few words per
 * part (`lib/cliParts.ts`). The legend is always there, so it reads without a pointer; pointing at a part (or its
 * legend item, or tapping it on a phone) lights both and dims the rest. A line with nothing to say beyond the command
 * (`telepy doctor`) stays a plain `CommandLine`. The fill-in tasks' dark `CommandExplainer` adds a full sentence per
 * part; an example's full story is its note already, so it is not repeated here.
 */
import React, { useMemo, useState } from "react";
import { PART_COLORS } from "@/components/cheatsheet/CommandView";
import { CommandLine } from "@/components/cli/CliBlocks";
import { CopyButton } from "@/components/ui/CopyButton";
import { explains, lineParts, type LinePart } from "@/lib/cliParts";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** 一段裡的每個詞（引號裡的空白不斷開）：詞是 inline-block，所以 `--dns-domain` 不會從連字號斷開。/ The words of a part (spaces inside quotes don't split): each is an inline-block, so `--dns-domain` never breaks at a hyphen. */
function partWords(text: string): string[] {
    const out: string[] = [];
    let cur = "";
    let quote: string | null = null;
    for (const c of text) {
        if (quote) {
            if (c === quote) quote = null;
        } else if (c === "'" || c === '"') quote = c;
        else if (c === " ") {
            if (cur) out.push(cur);
            cur = "";
            continue;
        }
        cur += c;
    }
    if (cur) out.push(cur);
    return out;
}

export function ExplainedCommand({ value, className }: { value: string; className?: string }) {
    const { t } = useI18n();
    const parts = useMemo(() => lineParts(value), [value]);
    const [active, setActive] = useState<number | null>(null);
    if (!explains(parts)) return <CommandLine value={value} className={className} />;

    // 顏色只給有說明的段，照出現的順序輪。/ Colours go to the labelled parts only, in order of appearance.
    let n = 0;
    const colour = parts.map((p) => (p.label ? PART_COLORS[n++ % PART_COLORS.length] : null));
    const label = (p: LinePart) => t(p.label!.key, p.label!.vars);
    const toggle = (i: number) => setActive((cur) => (cur === i ? null : i));

    const pieces: React.ReactNode[] = [];
    let at = 0;
    parts.forEach((p, i) => {
        if (p.start > at) pieces.push(<span key={`g${i}`} className="whitespace-pre-wrap text-(--code-muted)">{value.slice(at, p.start)}</span>);
        const c = colour[i];
        const words = partWords(value.slice(p.start, p.end));
        pieces.push(
            c ? (
                <span
                    key={i}
                    title={label(p)}
                    onMouseEnter={() => setActive(i)}
                    onMouseLeave={() => setActive(null)}
                    onClick={() => toggle(i)}
                    className={cn("cursor-help rounded-sm transition-[opacity,background-color]", c.text, active === i ? "bg-muted" : active !== null && "opacity-50")}
                >
                    {words.map((w, k) => (
                        <span key={k} className="inline-block max-w-full whitespace-pre-wrap border-b-2 border-current pb-px [overflow-wrap:anywhere]">
                            {k < words.length - 1 ? `${w} ` : w}
                        </span>
                    ))}
                </span>
            ) : (
                <span key={i} className="[overflow-wrap:anywhere]">{value.slice(p.start, p.end)}</span>
            ),
        );
        at = p.end;
    });
    if (at < value.length) pieces.push(<span key="tail" className="whitespace-pre-wrap text-(--code-muted)">{value.slice(at)}</span>);

    return (
        <div className={cn("min-w-0 rounded-lg bg-surface ring-1 ring-inset ring-border/80", className)}>
            <div className="flex min-w-0 items-start gap-1 py-1 pl-3 pr-1">
                <code className="min-w-0 flex-1 py-1 font-mono text-sm leading-[1.9] text-foreground">{pieces}</code>
                <CopyButton value={value} />
            </div>
            <ul className="flex flex-wrap gap-x-3.5 gap-y-1 border-t border-border/70 px-3 py-1.5" aria-label={t("cli.part.legend")}>
                {parts.map((p, i) => {
                    const c = colour[i];
                    if (!c) return null;
                    return (
                        <li
                            key={i}
                            onMouseEnter={() => setActive(i)}
                            onMouseLeave={() => setActive(null)}
                            onClick={() => toggle(i)}
                            className={cn("inline-flex min-w-0 items-center gap-1.5 text-xs leading-snug transition-[opacity,color]", active === i ? "text-foreground" : "text-muted-foreground", active !== null && active !== i && "opacity-50")}
                        >
                            <span className={cn("inline-block h-[3px] w-3 shrink-0 rounded-full", c.bar)} aria-hidden />
                            <span className="sr-only">{value.slice(p.start, p.end)}: </span>
                            <span className="min-w-0">{label(p)}</span>
                        </li>
                    );
                })}
            </ul>
        </div>
    );
}
