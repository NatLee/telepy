"use client";

/**
 * 指令頁右邊的一張卡片：一個 CLI 範例。跟填空任務那張卡片是同一種東西——標題與 telepy / ssh 哪個做得到、指令
 * （每一段有顏色與幾個字的說明，好幾行的範例是有順序的幾步）、跑起來長這樣（真的跑出來的輸出；沒有東西可印的那種
 * 說明會發生什麼，而不是留白）、最後才是那段文字說明。以前一個主題的範例全部攤成一長頁，讀起來像字典；現在一次一個。
 * `CiActionsCard` 是「腳本與 CI」的 GitHub Actions 範本（檔案，不是指令）。
 * The card on the right of the commands page for one CLI example. It is the same kind of thing as a fill-in task's
 * card: the title and which of telepy / ssh can do it, the command (each part coloured and labelled in a few words;
 * several lines are ordered steps), what a run looks like (output from a real run; a command with nothing to print
 * says what happens instead of leaving a blank), and only then the note. A topic's examples used to be laid out as
 * one long page that read like a dictionary; now it is one at a time.
 * `CiActionsCard` is the GitHub Actions template of "Scripts & CI" (a file, not a command).
 */
import React from "react";
import { ArrowRight } from "lucide-react";
import { ExampleExplainer } from "@/components/cheatsheet/CommandExplainer";
import { WayMarks } from "@/components/cheatsheet/WayMarks";
import { ExampleOutput, NeedChips } from "@/components/cli/CliBlocks";
import { CodeBlock } from "@/components/ui/CodeBlock";
import { FlagText } from "@/components/ui/flag-text";
import { useI18n } from "@/lib/i18n";
import { LOGIN_SCOPES, PLACEHOLDER, fillExample, githubActions, shq, type CliContext, type CliNeed } from "@/lib/cliGuide";
import type { CatalogueEntry } from "@/lib/sheetCatalogue";
import type { TranslationKey } from "@/locales/en";
import { cn } from "@/lib/utils";

const CARD = "rounded-xl border border-border bg-card shadow-card";

/**
 * 範例旁邊只標預設登入沒有的東西：要你的 SSH 金鑰（系統的 OpenSSH）、登入時要自己勾的 `tunnels:join`，或只有 API token
 * 才有的 `tunnels:manage`。
 * Next to an example, only what the default sign-in lacks: your SSH key (the system's OpenSSH), `tunnels:join` (ticked
 * by hand when signing in) or `tunnels:manage` (tokens only).
 */
const notByDefault = (needs: readonly CliNeed[]): CliNeed[] => needs.filter((n) => !LOGIN_SCOPES.includes(n));

/** 沒有輸出的範例：說會發生什麼。/ An example without output: what happens instead. */
function QuietRun({ kind }: { kind: string }) {
    const { t } = useI18n();
    return (
        <figure className="overflow-hidden rounded-lg bg-[oklch(0.2_0.012_260)] ring-1 ring-black/10 dark:bg-[oklch(0.14_0.01_260)] dark:ring-white/10">
            <figcaption className="px-3 pt-2 text-xs text-white/50">{t("sheet.out.title")}</figcaption>
            <p className="mx-3 mb-2.5 mt-2 border-l-2 border-white/25 pl-2.5 text-[0.8125rem] leading-relaxed text-white/75">{t(`cli.quiet.${kind}` as TranslationKey)}</p>
        </figure>
    );
}

export function ExampleCard({ entry, context, footer, className }: { entry: CatalogueEntry; context: CliContext; footer?: React.ReactNode; className?: string }) {
    const { t } = useI18n();
    const headId = React.useId();
    const lines = fillExample(entry.lines, context);
    const placeholder = lines.some((l) => /<[^<>\s]+>/.test(l));
    return (
        <section className={cn(CARD, "min-w-0 space-y-4 p-4 sm:p-5", className)} aria-labelledby={headId}>
            <header className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                <h2 id={headId} className="min-w-0 text-lg font-semibold tracking-tight text-foreground [overflow-wrap:anywhere]">{t(entry.title)}</h2>
                <WayMarks ways={entry.ways} />
                <NeedChips needs={notByDefault(entry.needs)} />
            </header>
            <div className="space-y-2">
                {lines.length === 1 ? (
                    <ExampleExplainer value={lines[0]} />
                ) : (
                    // 多行 = 有順序的幾步：左邊一條直線串起編號。/ Several lines are ordered steps: numbers on one straight rail.
                    <ol className="space-y-2">
                        {lines.map((l, i) => (
                            <li key={i} className="relative grid grid-cols-[1.375rem_minmax(0,1fr)] items-start gap-x-2">
                                {i < lines.length - 1 && <span className="absolute bottom-[-0.5rem] left-[0.6875rem] top-8 w-px bg-border" aria-hidden />}
                                <span className="mt-3.5 grid size-[1.375rem] place-items-center rounded-full bg-muted text-xs tabular-nums text-muted-foreground" aria-hidden>{i + 1}</span>
                                <ExampleExplainer value={l} compact />
                            </li>
                        ))}
                    </ol>
                )}
                {placeholder && <p className="text-xs text-muted-foreground">{t("sheet.search.fillHint")}</p>}
                {entry.output.length > 0 ? <ExampleOutput output={entry.output} /> : entry.quiet ? <QuietRun kind={entry.quiet} /> : null}
            </div>
            {entry.note && (
                <div className="flex gap-2 text-sm leading-relaxed text-muted-foreground">
                    <ArrowRight size={16} className="mt-1 shrink-0 text-primary" aria-hidden />
                    <p className="min-w-0 flex-1 [overflow-wrap:anywhere]"><FlagText text={t(entry.note)} /></p>
                </div>
            )}
            {footer}
        </section>
    );
}

/** 「腳本與 CI」的 GitHub Actions job：檔案範本，CLI 的範例裡沒有。/ The GitHub Actions job of "Scripts & CI": a file template the CLI's examples don't carry. */
export function CiActionsCard({ context, footer, className }: { context: CliContext; footer?: React.ReactNode; className?: string }) {
    const { t } = useI18n();
    const headId = React.useId();
    return (
        <section className={cn(CARD, "min-w-0 space-y-4 p-4 sm:p-5", className)} aria-labelledby={headId}>
            <h2 id={headId} className="text-lg font-semibold tracking-tight text-foreground">{t("cli.ex.ciActions")}</h2>
            <CodeBlock language="yaml" value={githubActions(context.base, context.label ? shq(context.label) : PLACEHOLDER.label)} />
            <div className="flex gap-2 text-sm leading-relaxed text-muted-foreground">
                <ArrowRight size={16} className="mt-1 shrink-0 text-primary" aria-hidden />
                <p className="min-w-0 flex-1">{t("cli.ex.ciActionsNote")}</p>
            </div>
            {footer}
        </section>
    );
}
