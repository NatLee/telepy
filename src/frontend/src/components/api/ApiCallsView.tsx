"use client";

/**
 * API 呼叫紀錄（個人 API token 與 `telepy` CLI 登入〔OAuth〕打的 REST 請求，以及個人 token 的 MCP tool call）。兩頁共用：
 * `mine` = API 頁的「活動」（自己的，可依 token / CLI 登入篩選）；`all` = 管理區的全站 API 活動（可依使用者篩選，`?user=`）。
 * 每列標出是哪一種憑證：token（鑰匙）、CLI 登入（終端機 + 電腦名稱）、其他 OAuth app（機器人）。
 * 依日期分組、整頁捲動（篩選列黏在 Header 下方），狀態 / 方法 / 搜尋在前端篩選，一次多載 300 筆。
 * The API call log (REST requests made with personal tokens and OAuth app tokens, plus personal tokens' MCP tool
 * calls). Shared by the API page's Activity (`mine`, filter by token) and the admin section's All API activity
 * (`all`, filter by user). Grouped by day, the page scrolls as a whole with the filter bar stuck under the header.
 */
import { LoadFailed, NoMatch } from "@/components/ui/tapi-note";
import React, { useRef, useState } from "react";
import { Bot, ChevronDown, KeyRound, Loader2, Search, Server, SquareTerminal } from "lucide-react";
import { Button } from "@/components/ui/button";
import { RefreshButton } from "@/components/ui/refresh-button";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { Chip } from "@/components/ui/section";
import { Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Highlighted, TimelineDay } from "@/components/ui/timeline";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { formatDuration, METHOD_FILTERS, STATUS_FILTERS, statusClass, type StatusFilter } from "@/lib/apiCalls";
import type { ApiToken } from "@/lib/apiTokens";
import type { MachineToken } from "@/lib/machineTokens";
import { cliHost } from "@/lib/cliClient";
import { grantHost } from "@/lib/cliSignIns";
import type { OAuthGrant } from "@/types/oauth";
import type { ViewScope } from "@/components/layout/AdminViews";
import { ALL, useApiCalls, type ApiCallEntry } from "@/hooks/useApiCalls";
import { useStickyBar } from "@/hooks/useStickyBar";
import { ApiCallsChart } from "./ApiCallsChart";
import type { TranslationKey } from "@/locales/en";

const STATUS_LABEL: Record<StatusFilter, TranslationKey> = { all: "apiPage.calls.statusAll", ok: "apiPage.calls.statusOk", "4xx": "apiPage.calls.status4xx", "5xx": "apiPage.calls.status5xx" };
const STATUS_TONE = { ok: "text-success", "4xx": "text-warning", "5xx": "text-destructive" } as const;
const DOT_TONE = { ok: "bg-success", "4xx": "bg-warning", "5xx": "bg-destructive" } as const;

function CallLine({ c, query, showUser }: { c: ApiCallEntry; query: string; showUser: boolean }) {
    const { t } = useI18n();
    const cls = statusClass(c.status);
    // 哪一種憑證：token、CLI 登入（電腦名稱）、其他 OAuth app。/ Which credential: a token, a CLI sign-in, another app.
    const host = c.token ? null : cliHost(c.client_name);
    const who = c.token ? (c.token.name ?? `#${c.token.id}`) : host !== null ? t("apiPage.calls.cliWho", { host: host || t("cliSignIns.unnamed") }) : c.client_name;
    const WhoIcon = c.token?.machine ? Server : c.token ? KeyRound : host !== null ? SquareTerminal : Bot;
    return (
        <li className="px-4 py-2.5 lg:px-5">
            <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-xs leading-5">
                <time dateTime={c.at} title={c.full} className="font-mono tabular-nums text-muted-foreground">
                    {c.time}
                </time>
                <Chip mono tone={c.method === "MCP" ? "primary" : "neutral"}>
                    {c.method}
                </Chip>
                <span className="min-w-0 font-mono text-[0.75rem] text-foreground wrap-anywhere">
                    <Highlighted text={c.route} query={query} />
                </span>
                {c.tunnel && <span className="rounded-sm border border-border bg-muted px-1.5 font-mono text-[0.6875rem] leading-4 text-foreground/80">{c.tunnel.name ?? `#${c.tunnel.id}`}</span>}
                <span className="inline-flex min-w-0 items-center gap-1.5 text-muted-foreground">
                    {showUser && (
                        <>
                            <span className="truncate">{c.user.username ?? `#${c.user.id}`}</span>
                            <span aria-hidden>·</span>
                        </>
                    )}
                    <span className="inline-flex min-w-0 items-center gap-1" title={c.client_name}>
                        <WhoIcon size={12} className="shrink-0" aria-hidden />
                        <span className="truncate">
                            <Highlighted text={who} query={query} />
                        </span>
                    </span>
                    {c.ip && (
                        <>
                            <span aria-hidden>·</span>
                            <span className="font-mono">{c.ip}</span>
                        </>
                    )}
                </span>
                <span className="ml-auto inline-flex items-center gap-1.5 whitespace-nowrap tabular-nums text-muted-foreground">
                    <span className={cn("size-1.5 rounded-full", DOT_TONE[cls])} aria-hidden />
                    <span className={STATUS_TONE[cls]} title={t("apiPage.calls.statusTitle")}>
                        {c.status}
                    </span>
                    <span>· {formatDuration(c.duration_ms)}</span>
                </span>
            </div>
            {c.error && (
                <p className="mt-1 text-xs leading-5 text-destructive wrap-anywhere">
                    <Highlighted text={c.error} query={query} />
                </p>
            )}
        </li>
    );
}

export function ApiCallsView({ scope, tokens, signIns, machines }: { scope: ViewScope; tokens?: ApiToken[] | null; signIns?: OAuthGrant[] | null; /** 我管理的通道上的機器 token（`mine` 才有）。/ The machine tokens on tunnels I manage (`mine` only). */ machines?: MachineToken[] | null }) {
    const { t, tn } = useI18n();
    const { state, actions } = useApiCalls(scope);
    const { all, rows, filtered, groups, counts, loading, initialLoading, failed, hasMore, noOlder, loadingMore, credFilter, userFilter, users, status, method, search, filtering, dropped } = state;
    const { refresh, setCredFilter, setUserFilter, setStatus, setMethod, setSearch, loadMore } = actions;
    const { ref: barRef, style: barStyle } = useStickyBar();
    // 重新整理後畫面上的列依序淡入。/ After Refresh, the rows on screen fade back in.
    const pageRef = useRef<HTMLDivElement>(null);
    // 重新整理也重抓上面的呼叫量。/ Refresh refetches the call volume above too.
    const [refreshKey, setRefreshKey] = useState(0);
    const refreshAll = () => {
        setRefreshKey((k) => k + 1);
        return refresh();
    };
    const signInLabel = (g: OAuthGrant) => t("apiPage.calls.cliWho", { host: grantHost(g) || t("cliSignIns.unnamed") });
    // 篩選中的那一個不在清單上（被撤銷了、或是管理區看別人的）→ 從紀錄裡找名字。/ A filtered credential missing from the list: name from the rows.
    const [credKind, credId] = credFilter === ALL ? [null, null] : credFilter.split(":");
    const credName = (() => {
        if (credKind === "token") return tokens?.find((x) => String(x.id) === credId)?.name ?? machines?.find((x) => String(x.id) === credId)?.name ?? rows.find((r) => String(r.token?.id) === credId)?.token?.name ?? `#${credId}`;
        if (credKind === "grant") {
            const g = signIns?.find((x) => String(x.id) === credId);
            if (g) return signInLabel(g);
            const row = rows.find((r) => String(r.grant_id) === credId);
            const host = row ? cliHost(row.client_name) : null;
            return row ? (host !== null ? t("apiPage.calls.cliWho", { host: host || t("cliSignIns.unnamed") }) : row.client_name) : `#${credId}`;
        }
        return null;
    })();
    const credInList = credKind === "token" ? !!tokens?.some((x) => String(x.id) === credId) || !!machines?.some((x) => String(x.id) === credId) : credKind === "grant" ? !!signIns?.some((x) => String(x.id) === credId) : false;
    const hasTokens = !!tokens && tokens.length > 0;
    const hasSignIns = !!signIns && signIns.length > 0;
    const hasMachines = !!machines && machines.length > 0;

    return (
        <div ref={pageRef} className="flex flex-col" style={barStyle}>
            <ApiCallsChart all={all} credFilter={credFilter} userFilter={userFilter} refreshKey={refreshKey} />
            <div ref={barRef} className="z-20 flex flex-col gap-2 bg-background py-3 sm:sticky sm:top-16">
                <div className="flex flex-col gap-2 lg:flex-row">
                    <div className="flex gap-2">
                        {!all && (hasTokens || hasSignIns || hasMachines) && (
                            <Select value={credInList || credFilter === ALL ? credFilter : ALL} onValueChange={setCredFilter}>
                                <SelectTrigger className="h-10 min-w-0 flex-1 text-sm lg:w-56 lg:flex-none" aria-label={t("apiPage.calls.filterToken")}>
                                    <SelectValue placeholder={t("apiPage.calls.filterToken")} />
                                </SelectTrigger>
                                <SelectContent>
                                    <SelectItem value={ALL}>{t("apiPage.calls.allTokens")}</SelectItem>
                                    {hasTokens && (
                                        <SelectGroup>
                                            <SelectLabel>{t("apiPage.calls.groupTokens")}</SelectLabel>
                                            {tokens!.map((x) => (
                                                <SelectItem key={`t${x.id}`} value={`token:${x.id}`}>
                                                    {x.name}
                                                </SelectItem>
                                            ))}
                                        </SelectGroup>
                                    )}
                                    {hasMachines && (
                                        <SelectGroup>
                                            <SelectLabel>{t("apiPage.calls.groupMachines")}</SelectLabel>
                                            {machines!.map((x) => (
                                                <SelectItem key={`m${x.id}`} value={`token:${x.id}`}>
                                                    {x.tunnel ? `${x.name} · ${x.tunnel.name}` : x.name}
                                                </SelectItem>
                                            ))}
                                        </SelectGroup>
                                    )}
                                    {hasSignIns && (
                                        <SelectGroup>
                                            <SelectLabel>{t("apiPage.calls.groupSignIns")}</SelectLabel>
                                            {signIns!.map((g) => (
                                                <SelectItem key={`g${g.id}`} value={`grant:${g.id}`}>
                                                    {signInLabel(g)}
                                                </SelectItem>
                                            ))}
                                        </SelectGroup>
                                    )}
                                </SelectContent>
                            </Select>
                        )}
                        {all && (
                            <Select value={userFilter} onValueChange={setUserFilter}>
                                <SelectTrigger className="h-10 min-w-0 flex-1 text-sm lg:w-48 lg:flex-none" aria-label={t("apiPage.calls.filterUser")}>
                                    <SelectValue placeholder={t("apiPage.calls.filterUser")} />
                                </SelectTrigger>
                                <SelectContent>
                                    <SelectItem value={ALL}>{t("apiPage.calls.allUsers")}</SelectItem>
                                    {users.map((u) => (
                                        <SelectItem key={u.id} value={String(u.id)}>
                                            {u.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                        )}
                        <RefreshButton size="icon" className="size-10 shrink-0" onRefresh={refreshAll} busy={loading} ripple={pageRef} aria-label={t("common.refresh")} title={t("common.refresh")} />
                    </div>
                    <div className="relative flex-1">
                        <div className="pointer-events-none absolute inset-y-0 left-0 flex items-center pl-3">
                            <Search size={18} className="text-muted-foreground" />
                        </div>
                        <Input type="search" value={search} onChange={(e) => setSearch(e.target.value)} placeholder={t("apiPage.calls.search")} className="pl-10" aria-label={t("apiPage.calls.search")} />
                    </div>
                </div>
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                    {credName && (!credInList || all) && (
                        <span className="inline-flex items-center gap-1 rounded-sm border border-border bg-muted px-1.5 py-0.5 text-xs">
                            {t("apiPage.calls.onlyToken", { name: credName })}
                            <button type="button" onClick={() => setCredFilter(ALL)} className="text-muted-foreground underline underline-offset-2 hover:text-foreground">
                                {t("apiPage.calls.allTokens")}
                            </button>
                        </span>
                    )}
                    {/* 窄畫面 + 放大字級時可以橫向捲，不把整頁撐寬。/ Scrolls sideways on narrow, enlarged screens instead of widening the page. */}
                    <div className="max-w-full overflow-x-auto">
                        <Segmented
                            size="sm"
                            aria-label={t("apiPage.calls.filterStatus")}
                            value={status}
                            onChange={setStatus}
                            options={STATUS_FILTERS.map((s) => ({
                                value: s,
                                title: t(STATUS_LABEL[s]),
                                label: (
                                    <>
                                        {t(STATUS_LABEL[s])}
                                        <span className={cn("ml-1.5 tabular-nums", s !== "all" && s !== "ok" && counts.status[s] > 0 ? STATUS_TONE[s] : "text-muted-foreground")}>{counts.status[s]}</span>
                                    </>
                                ),
                            }))}
                        />
                    </div>
                    <div className="max-w-full overflow-x-auto">
                        <Segmented
                            size="sm"
                            aria-label={t("apiPage.calls.filterMethod")}
                            value={method}
                            onChange={setMethod}
                            options={METHOD_FILTERS.map((m) => ({
                                value: m,
                                title: m === "all" ? t("apiPage.calls.methodAll") : m,
                                label: (
                                    <>
                                        {m === "all" ? t("apiPage.calls.methodAll") : m}
                                        <span className="ml-1.5 tabular-nums text-muted-foreground">{counts.method[m]}</span>
                                    </>
                                ),
                            }))}
                        />
                    </div>
                    {!initialLoading && rows.length > 0 && (
                        <span className="ml-auto text-xs text-muted-foreground tabular-nums">{filtering ? t("apiPage.calls.count", { shown: filtered.length, total: rows.length }) : t("apiPage.calls.countAll", { total: rows.length })}</span>
                    )}
                </div>
                {all && dropped !== null && dropped > 0 && <p className="text-xs text-warning">{t("apiPage.calls.dropped", { count: dropped })}</p>}
            </div>

            <div className="overflow-clip rounded-xl border border-border bg-card text-card-foreground shadow-card">
                {initialLoading ? (
                    <div className="flex items-center justify-center py-20">
                        <Loader2 className="animate-spin text-muted-foreground" aria-label={t("common.loading")} />
                    </div>
                ) : failed && rows.length === 0 ? (
                    <LoadFailed className="px-6 py-12 text-center">{t("apiPage.calls.loadFailed")}</LoadFailed>
                ) : rows.length === 0 ? (
                    <p className="px-6 py-14 text-center text-sm text-muted-foreground">{all ? t("apiPage.calls.emptyAll") : t("apiPage.calls.empty")}</p>
                ) : filtered.length === 0 ? (
                    <NoMatch className="px-6 py-10 text-center">{t("apiPage.calls.noMatch")}</NoMatch>
                ) : (
                    <div className={loading ? "opacity-60 transition-opacity" : undefined} aria-busy={loading || loadingMore}>
                        {groups.map((group, i) => (
                            <TimelineDay key={`${group.day}:${i}`} level={3} label={group.label} count={t("apiPage.calls.dayCount", { count: group.items.length })}>
                                {group.items.map((c) => (
                                    <CallLine key={c.id} c={c} query={search} showUser={all} />
                                ))}
                            </TimelineDay>
                        ))}
                        {(hasMore || noOlder) && (
                            <div className="flex justify-center border-t border-border px-4 py-3">
                                {hasMore ? (
                                    <Button variant="ghost" size="sm" onClick={loadMore} disabled={loadingMore}>
                                        {loadingMore ? <Loader2 size={16} className="animate-spin" /> : <ChevronDown size={16} />}
                                        {t("apiPage.calls.loadMore")}
                                    </Button>
                                ) : (
                                    <span className="py-1 text-xs text-muted-foreground">{t("apiPage.calls.end")}</span>
                                )}
                            </div>
                        )}
                    </div>
                )}
            </div>
            <p className="mt-2 text-xs leading-relaxed text-muted-foreground">{t("apiPage.calls.footnote")}</p>
            <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
                {tn("apiPage.calls.cliHint", { cmd: <code className="rounded-sm bg-muted px-1 py-0.5 font-mono text-foreground">{all ? "telepy api activity --all" : "telepy api activity"}</code> })}
            </p>
        </div>
    );
}
