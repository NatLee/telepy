"use client";

/**
 * 沿著一條直線往下走的即時步驟：左邊是圓點和連接線（做完的那段實線、綠色，還沒到的虛線），狀態是緊貼在步驟名稱後面的
 * 小標籤，不是推到整列最右邊（寬畫面上「進行中 / 完成」會跟步驟隔大半個畫面）。進行中那步的圓點外圈轉動、底下的說明
 * 換成正文顏色；待命的步驟不掛標籤（每一步都待命只是雜訊），只在圓點上寫編號。狀態由呼叫的人算（`SpotState`）。
 * Live steps down one straight rail: dots and connectors on the left (solid green past a finished step, dashed ahead),
 * and the state as a small tag right after the step's name, not pushed to the far end of the row (on a wide screen
 * "In progress / Done" sat half a screen away from its step). The step in progress gets a turning ring and its hint in
 * body colour; waiting steps carry no tag (every step waits, that is noise), only their number. The caller computes
 * the states (`SpotState`).
 */
import React from "react";
import { Check, X } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { SpotState } from "@/lib/flow";
import type { TranslationKey } from "@/locales/en";

export interface RailStep {
    id: string;
    state: SpotState;
    title: React.ReactNode;
    /** 一行：這步做什麼。/ One line: what the step does. */
    hint?: React.ReactNode;
    /** 這步出的問題（紅字）。/ What went wrong at this step (red). */
    problem?: React.ReactNode;
    /** 問題底下的下一步。/ What to do about it, under the problem. */
    next?: React.ReactNode;
}

const TAG_TEXT: Record<SpotState, TranslationKey> = {
    waiting: "steps.state.waiting",
    active: "steps.state.active",
    ok: "steps.state.done",
    failed: "steps.state.failed",
};

// 標籤只描邊、不鋪底色：底色會把小字的對比再壓低（跟其他狀態行同色字）。/ Outlined, not filled: a tint lowers the small
// text's contrast further (same text colour as every other state line).
const TAG_TONE: Record<SpotState, string> = {
    waiting: "",
    active: "border-primary/40 text-primary",
    ok: "border-success/40 text-success",
    failed: "border-destructive/40 text-destructive",
};

function Dot({ state, n }: { state: SpotState; n: number }) {
    if (state === "ok")
        return (
            <span className="grid size-6 place-items-center rounded-full bg-success text-success-foreground" aria-hidden>
                <Check size={14} strokeWidth={3} />
            </span>
        );
    if (state === "failed")
        return (
            <span className="grid size-6 place-items-center rounded-full bg-destructive text-destructive-foreground" aria-hidden>
                <X size={14} strokeWidth={3} />
            </span>
        );
    if (state === "active")
        return (
            <span className="relative grid size-6 place-items-center rounded-full bg-surface text-xs font-medium text-primary tabular-nums" aria-hidden>
                <span className="absolute inset-0 rounded-full border-2 border-primary/20 border-t-primary animate-spin motion-reduce:animate-none" />
                {n}
            </span>
        );
    return (
        <span className="grid size-6 place-items-center rounded-full border border-dashed border-muted-foreground/40 bg-surface text-xs text-muted-foreground tabular-nums" aria-hidden>
            {n}
        </span>
    );
}

export function StepRail({ steps, className, "aria-label": label }: { steps: RailStep[]; className?: string; "aria-label"?: string }) {
    const { t } = useI18n();
    return (
        <ol className={cn("min-w-0", className)} aria-label={label} aria-live="polite">
            {steps.map((s, i) => {
                const last = i === steps.length - 1;
                const waiting = s.state === "waiting";
                return (
                    <li key={s.id} className="flex min-w-0 gap-3" aria-current={s.state === "active" ? "step" : undefined}>
                        <span className="flex shrink-0 flex-col items-center">
                            <Dot state={s.state} n={i + 1} />
                            {!last && (
                                <span
                                    className={cn("my-1 min-h-3 flex-1", s.state === "ok" ? "w-0.5 rounded-full bg-success/50" : "w-0 border-l-2 border-dashed border-border")}
                                    aria-hidden
                                />
                            )}
                        </span>
                        <div className={cn("min-w-0 flex-1 pt-0.5 [overflow-wrap:anywhere]", !last && "pb-4")}>
                            <p className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                                <span className={cn("text-sm", waiting ? "text-muted-foreground" : "text-foreground", s.state === "active" && "font-medium")}>{s.title}</span>
                                {waiting ? (
                                    <span className="sr-only">{t(TAG_TEXT.waiting)}</span>
                                ) : (
                                    <span className={cn("shrink-0 whitespace-nowrap rounded-full border px-2 py-px text-xs", TAG_TONE[s.state])}>{t(TAG_TEXT[s.state])}</span>
                                )}
                            </p>
                            {s.hint && <p className={cn("mt-0.5 text-xs leading-relaxed", s.state === "active" ? "text-foreground/80" : "text-muted-foreground")}>{s.hint}</p>}
                            {s.problem && <p className="mt-1.5 rounded-md bg-destructive/5 px-2.5 py-1.5 text-xs leading-relaxed break-words text-destructive">{s.problem}</p>}
                            {s.next && <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{s.next}</p>}
                        </div>
                    </li>
                );
            })}
        </ol>
    );
}
