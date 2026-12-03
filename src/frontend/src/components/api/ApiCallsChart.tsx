"use client";

/**
 * 活動頁上方的「呼叫量」：這段時間的合計（呼叫 / 失敗）、每格一根的長條圖（24 小時 = 每小時，7 / 30 / 90 天 = 每天，
 * 看的人當地的時間）、最常呼叫的路由。數字來自後端的每小時統計，不是下面的明細——明細每個憑證有列數上限，這裡的
 * 數字不受影響；選了一個憑證時最下面說明它的明細現在留到哪裡、是否已到上限；全站明細到上限時提醒管理員（上限都是站台設定）。
 * 圖：成功是中性灰、失敗是紅色狀態色並永遠疊在上面（兩色之間 2px 空隙）；滑過 / 聚焦後用左右鍵，圖上方固定的一行顯示那一格的精確數字；
 * 給螢幕閱讀器一張等價的表格。只用直線與直角。分格與軸上限是 `lib/apiCallStats`（有測試）。
 * "Call volume" above the activity list: the period's totals (calls / failed), one column per bucket (24 h = hours,
 * 7 / 30 / 90 days = days, in the viewer's local time) and the most-called routes. The numbers come from the
 * backend's hourly counts, not from the detail rows below, whose per-credential cap doesn't touch them; with one
 * credential picked the last line says how far its detail goes back.
 * The chart: successful calls in a neutral grey, failures in the red status colour and always on top (a 2px gap
 * between them); hover, or focus and the arrow keys, puts each bucket's exact numbers on a fixed line above the chart; an equivalent table for
 * screen readers. Straight lines only. Buckets and the axis top are `lib/apiCallStats` (tested).
 */
import React, { useEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import { Callout } from "@/components/ui/callout";
import { Segmented } from "@/components/ui/segmented";
import { Chip } from "@/components/ui/section";
import { useApiCallStats } from "@/hooks/useApiCallStats";
import { useI18n } from "@/lib/i18n";
import { formatDuration } from "@/lib/apiCalls";
import { bucketTotals, bucketize, fitBuckets, niceMax, shortCount, STAT_RANGES, type StatBucket, type StatRange } from "@/lib/apiCallStats";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";

const RANGE_LABEL: Record<StatRange, TranslationKey> = { "24h": "apiPage.stats.range24h", "7d": "apiPage.stats.range7d", "30d": "apiPage.stats.range30d", "90d": "apiPage.stats.range90d" };

function Columns({ buckets: all, label }: { buckets: StatBucket[]; label: (b: StatBucket, long?: boolean) => string }) {
    const { t, locale } = useI18n();
    const [active, setActive] = useState<number | null>(null);
    // 畫圖區多寬：太窄放不下每一格時把幾格併成一根（90 天在手機上）。/ The plot's width: too narrow for every bucket, some are joined into one bar (90 days on a phone).
    const plot = useRef<HTMLDivElement>(null);
    const [width, setWidth] = useState(0);
    useEffect(() => {
        const el = plot.current;
        if (!el) return;
        const ro = new ResizeObserver(() => setWidth(el.clientWidth));
        ro.observe(el);
        setWidth(el.clientWidth);
        return () => ro.disconnect();
    }, []);
    const buckets = useMemo(() => fitBuckets(all, width), [all, width]);
    const top = niceMax(Math.max(...buckets.map((b) => b.calls)));
    const n = (v: number) => v.toLocaleString(locale);
    const cur = active !== null ? buckets[active] : null;
    const move = (d: number) => setActive((i) => Math.min(buckets.length - 1, Math.max(0, (i ?? buckets.length - 1) + d)));
    const totals = bucketTotals(buckets);
    return (
        <div className="@container min-w-0">
            {/* 讀數固定佔一行（窄的時候兩行），不蓋住任何東西、也不讓版面跳動。/ The readout has a line of its own (two when narrow): it covers nothing and nothing jumps. */}
            <p className="mb-2 flex min-h-[2lh] flex-wrap content-start items-baseline gap-x-3 text-xs leading-5 @md:min-h-[1lh]" role="status" data-testid="api-calls-readout">
                {cur ? (
                    <>
                        <span className="text-muted-foreground">{label(cur, true)}</span>
                        <span className="tabular-nums text-foreground">{t("apiPage.stats.calls", { count: n(cur.calls) })}</span>
                        {cur.errors > 0 && <span className="tabular-nums text-destructive">{t("apiPage.stats.failed", { count: n(cur.errors) })}</span>}
                    </>
                ) : (
                    <span className="text-muted-foreground">{t("apiPage.stats.hint")}</span>
                )}
            </p>
            <div
                className="relative rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                tabIndex={0}
                role="group"
                aria-label={t("apiPage.stats.chartAria", { calls: n(totals.calls), errors: n(totals.errors) })}
                onKeyDown={(e) => {
                    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
                        e.preventDefault();
                        move(e.key === "ArrowLeft" ? -1 : 1);
                    } else if (e.key === "Escape") setActive(null);
                }}
                onBlur={() => setActive(null)}
                onPointerLeave={() => setActive(null)}
                data-testid="api-calls-chart"
            >
                {/* 縱軸：上限與一半，淡淡的格線。/ The axis: the top and half, as faint gridlines. */}
                <div className="pointer-events-none absolute inset-x-0 top-0 flex h-32 flex-col justify-between" aria-hidden>
                    {[top, top / 2].map((v) => (
                        <div key={v} className="flex items-start gap-2 border-t border-border/70">
                            <span className="-mt-px bg-card pr-1 text-[0.6875rem] leading-4 tabular-nums text-muted-foreground">{shortCount(v)}</span>
                        </div>
                    ))}
                    <div className="border-t border-border" />
                </div>
                <div className="relative h-32 pl-9">
                    <div ref={plot} className={cn("flex h-full items-end", buckets.length > 40 ? "gap-px" : "gap-0.5")}>
                    {buckets.map((b, i) => {
                        const ok = b.calls - b.errors;
                        // 有呼叫就至少 2px 高，極小的數字不會消失。/ Any call shows at least 2px, so small numbers don't vanish.
                        const h = (v: number) => (v <= 0 ? "0" : `max(2px, ${(v / top) * 100}%)`);
                        return (
                            <div key={i} className="flex h-full min-w-0 flex-1 cursor-default flex-col items-center justify-end" onPointerEnter={() => setActive(i)} onPointerDown={() => setActive(i)} data-bucket={i}>
                                <div className={cn("flex w-full max-w-6 flex-col justify-end gap-0.5", active === i && "brightness-90 dark:brightness-125")} style={{ height: "100%" }}>
                                    {b.errors > 0 && <span className={cn("block w-full bg-destructive", "rounded-t-[4px]")} style={{ height: h(b.errors) }} />}
                                    {ok > 0 && <span className={cn("block w-full bg-chart-volume", b.errors === 0 && "rounded-t-[4px]")} style={{ height: h(ok) }} />}
                                </div>
                            </div>
                        );
                    })}
                    </div>
                </div>
            </div>
            <div className="mt-1 flex justify-between pl-9 text-[0.6875rem] leading-4 tabular-nums text-muted-foreground" aria-hidden>
                <span>{label(buckets[0])}</span>
                <span>{label(buckets[Math.floor(buckets.length / 2)])}</span>
                <span>{label(buckets[buckets.length - 1])}</span>
            </div>
            {/* 表格不吃 sr-only 的寬度，所以包一層。/ A table ignores sr-only's width, hence the wrapper. */}
            <div className="sr-only">
            <table>
                <caption>{t("apiPage.stats.tableCaption")}</caption>
                <thead>
                    <tr>
                        <th scope="col">{t("apiPage.stats.colWhen")}</th>
                        <th scope="col">{t("apiPage.stats.colCalls")}</th>
                        <th scope="col">{t("apiPage.stats.colFailed")}</th>
                    </tr>
                </thead>
                <tbody>
                    {buckets.map((b, i) => (
                        <tr key={i}>
                            <th scope="row">{label(b, true)}</th>
                            <td>{n(b.calls)}</td>
                            <td>{n(b.errors)}</td>
                        </tr>
                    ))}
                </tbody>
            </table>
            </div>
        </div>
    );
}

export function ApiCallsChart({ all, credFilter, userFilter, refreshKey }: { all: boolean; credFilter: string; userFilter: string; refreshKey: number }) {
    const { t, locale } = useI18n();
    const [range, setRange] = useState<StatRange>("7d");
    const { stats, failed, fetchedAt } = useApiCallStats({ all, credFilter, userFilter, range, refreshKey });
    const buckets = useMemo(() => (stats && fetchedAt ? bucketize(stats.hours, range, fetchedAt) : null), [stats, fetchedAt, range]);
    const n = (v: number) => v.toLocaleString(locale);
    const label = (b: StatBucket, long = false): string =>
        b.span && b.span > 1 && b.last && long
            ? `${new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(b.start)} – ${new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(b.last)}`
            : b.unit === "hour"
            ? new Intl.DateTimeFormat(locale, long ? { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" } : { hour: "2-digit", minute: "2-digit" }).format(b.start)
            : new Intl.DateTimeFormat(locale, long ? { dateStyle: "full" } : { month: "numeric", day: "numeric" }).format(b.start);
    const totals = buckets ? bucketTotals(buckets) : null;
    const routes = stats?.routes ?? [];
    const busiest = routes[0]?.calls ?? 0;
    const when = (iso: string) => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(new Date(iso));

    return (
        <section className="mb-1 rounded-xl border border-border bg-card p-4 text-card-foreground shadow-card lg:p-5" aria-label={t("apiPage.stats.title")} data-testid="api-calls-stats">
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
                <h3 className="text-base text-foreground">{t("apiPage.stats.title")}</h3>
                <div className="max-w-full overflow-x-auto">
                    <Segmented size="sm" aria-label={t("apiPage.stats.rangeAria")} value={range} onChange={setRange} options={STAT_RANGES.map((r) => ({ value: r, label: t(RANGE_LABEL[r]) }))} />
                </div>
            </div>
            {failed && !stats ? (
                <p className="mt-3 text-sm text-muted-foreground">{t("apiPage.stats.loadFailed")}</p>
            ) : !buckets || !totals ? (
                <div className="mt-3 h-44" aria-busy />
            ) : (
                <>
                    {/* 合計 + 圖例：字用文字色，顏色只在旁邊的小方塊。/ Totals double as the legend: text in text colours, colour only on the swatch. */}
                    <dl className="mt-2 flex flex-wrap items-baseline gap-x-6 gap-y-1">
                        <div className="flex items-baseline gap-2">
                            <span className="size-2.5 shrink-0 translate-y-px rounded-[2px] bg-chart-volume" aria-hidden />
                            <dd className="text-2xl tabular-nums text-foreground" data-testid="api-calls-total">
                                {n(totals.calls)}
                            </dd>
                            <dt className="text-sm text-muted-foreground">{t("apiPage.stats.totalCalls")}</dt>
                        </div>
                        <div className="flex items-baseline gap-2">
                            <span className="size-2.5 shrink-0 translate-y-px rounded-[2px] bg-destructive" aria-hidden />
                            <dd className={cn("text-2xl tabular-nums", totals.errors > 0 ? "text-foreground" : "text-muted-foreground")}>{n(totals.errors)}</dd>
                            <dt className="text-sm text-muted-foreground">{t("apiPage.stats.totalFailed")}</dt>
                        </div>
                    </dl>
                    <div className="@container mt-4">
                        <div className="grid gap-x-8 gap-y-5 @3xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                            {totals.calls === 0 ? <p className="py-10 text-center text-sm text-muted-foreground @3xl:col-span-2">{t("apiPage.stats.empty")}</p> : <Columns buckets={buckets} label={label} />}
                            {routes.length > 0 && totals.calls > 0 && (
                                <div className="min-w-0">
                                    <h4 className="text-xs text-muted-foreground">{t("apiPage.stats.topRoutes")}</h4>
                                    <ol className="mt-1.5 space-y-2">
                                        {routes.slice(0, 5).map((r) => (
                                            <li key={`${r.method} ${r.route}`} className="min-w-0">
                                                <div className="flex min-w-0 items-baseline gap-2 text-xs">
                                                    <Chip mono tone={r.method === "MCP" ? "primary" : "neutral"}>
                                                        {r.method}
                                                    </Chip>
                                                    <span className="min-w-0 flex-1 font-mono text-[0.75rem] text-foreground wrap-anywhere">{r.route}</span>
                                                    <span className="shrink-0 tabular-nums text-foreground">{n(r.calls)}</span>
                                                </div>
                                                <div className="mt-1 h-1 overflow-hidden rounded-full bg-muted" aria-hidden>
                                                    <div className="h-full rounded-full bg-chart-volume" style={{ width: `${busiest > 0 ? Math.max(2, (r.calls / busiest) * 100) : 0}%` }} />
                                                </div>
                                                <p className="mt-0.5 text-[0.6875rem] leading-4 text-muted-foreground">
                                                    {t("apiPage.stats.routeTimes", { avg: formatDuration(r.avg_ms), max: formatDuration(r.max_ms) })}
                                                    {r.errors > 0 && <span className="text-destructive"> · {t("apiPage.stats.failed", { count: n(r.errors) })}</span>}
                                                </p>
                                            </li>
                                        ))}
                                    </ol>
                                </div>
                            )}
                        </div>
                    </div>
                    {/* 全站到上限：各憑證自己的上限不再保證，管理員要知道。/ The site cap is reached: the per-credential caps no longer hold, which admins need to know. */}
                    {stats?.site?.full && (
                        <Callout tone="warning" className="mt-4" data-testid="api-calls-site-full">
                            {t("apiPage.stats.siteFull", { rows: n(stats.site.rows) })}{" "}
                            <Link href="/tunnels/settings?tab=general" className="underline underline-offset-2">
                                {t("apiPage.stats.siteFullLink")}
                            </Link>
                        </Callout>
                    )}
                    {stats && (
                        <p className="mt-4 border-t border-border pt-3 text-xs leading-relaxed text-muted-foreground">
                            {t("apiPage.stats.kept", { rows: n(stats.limits.rows_per_credential), days: stats.limits.detail_days, hourly: stats.limits.hourly_days })}
                            {stats.detail && stats.detail.oldest_at && (
                                <span className={stats.detail.full ? "text-foreground" : undefined} data-testid="api-calls-kept-now">
                                    {" "}
                                    {t(stats.detail.full ? "apiPage.stats.keptFull" : "apiPage.stats.keptNow", { rows: n(stats.detail.rows), date: when(stats.detail.oldest_at) })}
                                </span>
                            )}
                        </p>
                    )}
                </>
            )}
        </section>
    );
}
