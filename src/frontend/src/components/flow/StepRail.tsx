"use client";

/**
 * 沿著一條直線往下走的即時步驟：左邊是圓點和連接線（做完的那段實線、綠色，還沒到的虛線），狀態是緊貼在步驟名稱後面的
 * 小標籤，不是推到整列最右邊（寬畫面上「進行中 / 完成」會跟步驟隔大半個畫面）。進行中那步的圓點外圈轉動、底下的說明
 * 換成正文顏色；只有「進行中 / 失敗」掛標籤：做完的有綠勾和實線、待命的有編號，再掛字只是雜訊（讀螢幕軟體照樣唸得到）。
 * 狀態由呼叫的人算（`SpotState`）。
 * Live steps down one straight rail: dots and connectors on the left (solid green past a finished step, dashed ahead),
 * and the state as a small tag right after the step's name, not pushed to the far end of the row (on a wide screen
 * "In progress / Done" sat half a screen away from its step). The step in progress gets a turning ring and its hint in
 * body colour; only "In progress / Failed" get a tag: a done step has its check and solid line, a waiting one its
 * number, and more words are noise (screen readers still hear the state). The caller computes the states (`SpotState`).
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

function Dot({ state, n, big = false }: { state: SpotState; n: number; big?: boolean }) {
    const box = big ? "size-8" : "size-6";
    const icon = big ? 16 : 14;
    if (state === "ok")
        return (
            <span className={cn("grid place-items-center rounded-full bg-success text-success-foreground", box)} aria-hidden>
                <Check size={icon} strokeWidth={3} />
            </span>
        );
    if (state === "failed")
        return (
            <span className={cn("grid place-items-center rounded-full bg-destructive text-destructive-foreground", box)} aria-hidden>
                <X size={icon} strokeWidth={3} />
            </span>
        );
    if (state === "active")
        return (
            <span className={cn("relative grid place-items-center rounded-full bg-surface text-xs font-medium text-primary tabular-nums", box)} aria-hidden>
                <span className="absolute inset-0 rounded-full border-2 border-primary/20 border-t-primary animate-spin motion-reduce:animate-none" />
                {n}
            </span>
        );
    return (
        <span className={cn("grid place-items-center rounded-full border border-dashed border-muted-foreground/40 bg-surface text-xs text-muted-foreground tabular-nums", box)} aria-hidden>
            {n}
        </span>
    );
}

/** 名稱旁的狀態：只有進行中 / 失敗看得到。/ The state beside a name: visible for In progress / Failed only. */
function Tag({ state }: { state: SpotState }) {
    const { t } = useI18n();
    if (state === "waiting" || state === "ok") return <span className="sr-only">{t(TAG_TEXT[state])}</span>;
    return <span className={cn("shrink-0 whitespace-nowrap rounded-full border px-2 py-px text-xs", TAG_TONE[state])}>{t(TAG_TEXT[state])}</span>;
}

/** 上到下：窄的地方。/ Top to bottom: narrow spaces. */
function Down({ steps, className, label }: { steps: RailStep[]; className?: string; label?: string }) {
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
                                <Tag state={s.state} />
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

/** 一步的說明 / 問題 / 下一步。/ A step's hint, problem and what to do next. */
function Notes({ s }: { s: RailStep }) {
    return (
        <>
            {s.hint && <p className="text-xs leading-relaxed text-foreground/80">{s.hint}</p>}
            {s.problem && <p className="rounded-md bg-destructive/5 px-2.5 py-1.5 text-xs leading-relaxed break-words text-destructive">{s.problem}</p>}
            {s.next && <p className="text-xs leading-relaxed text-muted-foreground">{s.next}</p>}
        </>
    );
}

/**
 * 左到右：一條橫線上的圓點，做完的那段填成綠色、往進行中那步的那段是主色（失敗是紅色），往前走時線條長過去；名稱在圓點
 * 底下。說明不放在每一步底下，而是線下面一個框，框上的尖角指著現在那步，換步時滑過去。
 * Left to right: dots on one line, filled green past finished steps and in the primary colour (red on a failure) up to
 * the current one, growing as the run moves on; names under the dots. Hints are not under every step but in one box
 * below the line whose notch points at the current step and slides along when the step changes.
 */
function Across({ steps, className, label }: { steps: RailStep[]; className?: string; label?: string }) {
    const n = steps.length;
    const at = (i: number) => (n > 1 ? (i / (n - 1)) * 100 : 0);
    const open = steps.findIndex((s) => s.state !== "ok");
    const doneTo = open === -1 ? n - 1 : Math.max(open - 1, 0);
    const front = open > 0 && (steps[open].state === "active" || steps[open].state === "failed") ? open : -1;
    const focus = steps.findIndex((s) => s.state === "failed" || s.state === "active");
    const shown = focus >= 0 && (steps[focus].hint || steps[focus].problem || steps[focus].next) ? focus : -1;
    const bad = shown >= 0 && steps[shown].state === "failed" && !!steps[shown].problem;
    // 線從第一個圓點的中心畫到最後一個的中心。/ The line runs from the first dot's centre to the last one's.
    const inset = `calc(100% / ${2 * n})`;
    return (
        // 說明框跟步驟在同一個即時區：「失敗」和原因一起唸。/ The box sits in the same live region: "Failed" is read with its reason.
        <div className={cn("min-w-0", className)} aria-live="polite">
            <ol className="relative grid" style={{ gridTemplateColumns: `repeat(${n}, minmax(0, 1fr))` }} aria-label={label}>
                <span className="absolute top-[calc(1rem-1px)] border-t-2 border-dashed border-border" style={{ left: inset, right: inset }} aria-hidden>
                    <span
                        className="absolute -top-0.5 left-0 h-0.5 rounded-full bg-success transition-[width] duration-700 ease-out motion-reduce:transition-none"
                        style={{ width: `${open === 0 ? 0 : at(doneTo)}%` }}
                    />
                    {front > 0 && (
                        <span
                            className={cn("absolute -top-0.5 h-0.5 rounded-full transition-[left,width] duration-700 ease-out motion-reduce:transition-none", steps[front].state === "failed" ? "bg-destructive/70" : "bg-primary/70")}
                            style={{ left: `${at(front - 1)}%`, width: `${at(front) - at(front - 1)}%` }}
                        />
                    )}
                </span>
                {steps.map((s, i) => (
                    <li key={s.id} className="relative flex min-w-0 flex-col items-center gap-1.5 px-1.5 text-center" aria-current={s.state === "active" ? "step" : undefined}>
                        <Dot state={s.state} n={i + 1} big />
                        <span className={cn("text-sm leading-snug [overflow-wrap:anywhere]", s.state === "waiting" ? "text-muted-foreground" : "text-foreground", s.state === "active" && "font-medium")}>{s.title}</span>
                        <Tag state={s.state} />
                    </li>
                ))}
            </ol>
            {shown >= 0 && (
                <div className="relative mt-4">
                    {/* 尖角：指著現在那步；失敗時整個框是紅的，問題不再套一層框。/ The notch points at the current step; on a
                        failure the whole box is red and the problem gets no box of its own. */}
                    <span
                        className={cn(
                            "absolute -top-[6px] size-3 -translate-x-1/2 rotate-45 border-t border-l transition-[left] duration-500 ease-out motion-reduce:transition-none",
                            bad ? "border-destructive/30 bg-[color-mix(in_oklab,var(--destructive)_6%,var(--card))]" : "border-border bg-surface",
                        )}
                        style={{ left: `${((shown + 0.5) / n) * 100}%` }}
                        aria-hidden
                    />
                    <div className={cn("space-y-1.5 rounded-lg border px-3.5 py-2.5 [overflow-wrap:anywhere]", bad ? "border-destructive/30 bg-[color-mix(in_oklab,var(--destructive)_6%,var(--card))]" : "border-border bg-surface")}>
                        {bad ? (
                            <>
                                {steps[shown].problem && <p className="text-xs leading-relaxed text-destructive">{steps[shown].problem}</p>}
                                {steps[shown].next && <p className="text-xs leading-relaxed text-muted-foreground">{steps[shown].next}</p>}
                            </>
                        ) : (
                            <Notes s={steps[shown]} />
                        )}
                    </div>
                </div>
            )}
        </div>
    );
}

/**
 * `across`：放得下就左到右（容器至少 36rem），放不下照樣上到下。只畫其中一種（另一種 `display: none`，讀螢幕軟體不會讀兩次）。
 * `across`: left to right where it fits (a container of 36rem or more), top to bottom otherwise. Only one is shown
 * (the other is `display: none`, so screen readers don't hear it twice).
 */
export function StepRail({ steps, across = false, className, "aria-label": label }: { steps: RailStep[]; across?: boolean; className?: string; "aria-label"?: string }) {
    if (!across) return <Down steps={steps} className={className} label={label} />;
    return (
        <div className={cn("@container min-w-0", className)}>
            <Across steps={steps} label={label} className="hidden @xl:block" />
            <Down steps={steps} label={label} className="@xl:hidden" />
        </div>
    );
}
