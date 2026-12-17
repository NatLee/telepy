"use client";

/**
 * 遠端瀏覽器面板的「這台裝置上」：裝置現在在聽的 port。左邊一欄是種類（網頁 / 通常是 / 可能是 / 不是網頁，各帶數量；
 * 窄的時候變成上面一列），右邊是那一類的精簡列表，一個 port 一行、點了就開（還沒開瀏覽器 = 用它開始，開著 = 新分頁）；
 * 搜尋先對全部做、再分頁，所以 port 再多高度也固定。上面一條小路徑說明為什麼網址是 localhost：瀏覽器 ─SSH─ 裝置。
 * 開始畫面上它是「從這台裝置上的網頁開始」（和「直接開始」二選一）。
 * The remote browser panel's "On this device" (on the start screen: "Start from a page on this device", the other way
 * to start besides "Start right away"): the ports the device listens on right now. A left rail of kinds (web
 * pages / usually / maybe / not web pages, each with a count; a row on top when narrow) and a compact list of that kind,
 * one port per line that opens on a click (a stopped browser starts on it, a running one opens a new tab). Search runs
 * over everything, then the list pages, so the height stays put however many ports there are. A small path on top shows
 * why the address is localhost: this browser ─SSH─ localhost on the device.
 *
 * 照 port 號猜 http / https 的格子標「猜測」，Telepy 在背景從裝置確認時換成「確認中」，答案回來就原地換上（確定的
 * 樣子、真的網址和標題）；沒回應的標「沒回應」。點一個還在猜的格子會先等它的確認，不會先開錯的網址。
 * Tiles whose http / https is guessed from the port number say "guessed"; while Telepy checks them from the device they
 * say "checking", and the answer is swapped in place (sure, with the real URL and title); silence says "no answer". A
 * click on a guess waits for its check first, so the wrong address is never opened.
 */
import React, { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { Cpu, Info, Lock, MonitorPlay, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { SelectBox } from "@/components/ui/select-box";
import { Pagination } from "@/components/ui/pagination";
import { RefreshButton } from "@/components/ui/refresh-button";
import { useFeatures } from "@/hooks/useFeatures";
import { usePagination } from "@/hooks/usePagination";
import type { PortChecks } from "@/hooks/useDevicePorts";
import { applyCheck, emptyKey, groupKey, groupPorts, matchPort, portName, PORT_GROUPS, schemeState, shownGroup, type DevicePort, type DevicePortsData, type PortGroup, type SchemeState } from "@/lib/devicePorts";
import { serviceName } from "@/lib/lanConnect";
import { portGlyph } from "@/lib/portGlyph";
import { EmptyDevice, GlyphTile, GuessSwatch, KindMark, PortGlyphIcon, SureSwatch } from "@/components/tunnels/PortArt";
import { useI18n } from "@/lib/i18n";
import { pageSlice } from "@/lib/pagination";
import { cn } from "@/lib/utils";

/** port 夠多才給搜尋框。/ The search box appears once there are this many ports. */
const SEARCH_FROM = 10;
/**
 * 清單固定 4 列高：寬的時候兩欄（一頁 8 格）、窄的時候一欄（4 格）。不足的位置留空，所以切換分類、翻到最後一頁高度都不變。
 * 「寬」= 元件至少 44rem（和 `@[44rem]` 容器查詢同一條線）：每格左邊有服務小圖，窄於這條線時兩欄的格子放不下
 * 「:10443 🔒 僅限裝置」。
 * The list is always 4 rows tall: two columns when wide (8 per page), one when narrow (4). Missing cells stay empty, so
 * switching kinds or reaching the last page never changes the height. "Wide" = the component is at least 44rem (the
 * same line as the `@[44rem]` container query): with the service drawing on each tile, two columns below that can't
 * fit ":10443 🔒 Device only".
 */
const ROWS = 4;
const CELL = "3rem";
const GRID_HEIGHT = `calc(${ROWS} * ${CELL} + ${ROWS - 1} * 0.375rem)`;
const WIDE_REM = 44;

/** 元件夠不夠寬放兩欄（以 rem 算，跟著顯示比例）。/ Whether the component fits two columns (in rem, so it follows the display scale). */
function useWide(ref: React.RefObject<HTMLElement | null>): boolean {
    const [wide, setWide] = useState(true);
    useEffect(() => {
        const el = ref.current;
        if (!el) return;
        // 一掛上就先量一次（帶小數的內容寬度 = 外框寬減掉框線），免得窄的時候先畫成兩欄。
        // Measure once at mount (the fractional content width = the box minus its borders), so a narrow mount never paints two columns first.
        const cs = getComputedStyle(el);
        const rem0 = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
        setWide(el.getBoundingClientRect().width - parseFloat(cs.borderLeftWidth) - parseFloat(cs.borderRightWidth) >= WIDE_REM * rem0);
        // 用 ResizeObserver 的內容寬度（帶小數，和容器查詢量的是同一個）；`clientWidth` 會四捨五入，剛好在線上時兩邊會不一致。
        // The observer's content width (fractional, what the container query measures); `clientWidth` rounds, which
        // disagrees with the CSS right at the line.
        const ro = new ResizeObserver(([entry]) => {
            const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
            if (entry) setWide(entry.contentRect.width >= WIDE_REM * rem);
        });
        ro.observe(el);
        return () => ro.disconnect();
    }, [ref]);
    return wide;
}

export interface DevicePortsProps {
    serverId: number | string;
    username: string;
    data: DevicePortsData | null;
    loading: boolean;
    error: string | null;
    onRefresh: () => Promise<boolean>;
    onOpen: (url: string) => void;
    /** 背景確認（猜的 scheme）。沒給 = 不確認，照舊。/ Background checks of guessed schemes; absent = none, as before. */
    checks?: PortChecks;
    /** 瀏覽器已經開著：點了是開新分頁。/ The browser is running: a click opens a new tab. */
    running?: boolean;
    /** 外框已經有標題（手機的底部面板）：不畫自己的標題列，重新整理放到說明那一行。/ The container already has a title (the phone sheet): no header row of its own, refresh moves to the intro line. */
    headless?: boolean;
    className?: string;
}

export function DevicePorts({ serverId, username, data, loading, error, onRefresh, onOpen, checks, running = false, headless = false, className }: DevicePortsProps) {
    const { t } = useI18n();
    const { has } = useFeatures();
    const [query, setQuery] = useState("");
    const [chosen, setChosen] = useState<PortGroup | null>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const sectionRef = useRef<HTMLElement>(null);
    const wide = useWide(sectionRef);
    const perPage = wide ? ROWS * 2 : ROWS;
    const [opening, setOpening] = useState<number | null>(null);
    // 確認到了的格子，小圖重畫一次；畫過的記下來，翻頁回來不再畫。/ Confirmed tiles redraw their drawing once; remembered so paging back doesn't replay it.
    const [drawn, setDrawn] = useState<ReadonlySet<number>>(() => new Set());
    const markDrawn = (port: number) => setDrawn((d) => (d.has(port) ? d : new Set(d).add(port)));
    // 最後一次點擊才算：連點兩下只開一次，等確認時又點了別格就開後來那格（同步的 ref，state 要下一次 render 才看得到）。
    // Only the latest click counts: a double click opens once, and another tile clicked while one waits wins (a ref:
    // state only shows on the next render).
    const clickRef = useRef(0);
    // 點下去時瀏覽器開著沒有：等確認的時候它停了 / 斷了（或剛開好），這次點擊就作廢，免得又開一個瀏覽器。
    // Whether the browser ran at the click: if that changed while waiting (stopped, lost, just started), the click is void.
    const runningRef = useRef(running);
    useEffect(() => {
        runningRef.current = running;
    }, [running]);
    const all = data?.ports ?? [];
    // 分類照打開時的樣子（`all`），格子顯示確認後的樣子（`view`）：答案回來只換格子的內容，不在眼前搬家。
    // Kinds follow the list as it was opened (`all`); tiles show the checked state (`view`): an answer changes the tile, never its place.
    const view = (p: DevicePort): DevicePort => {
        const r = checks?.results.get(p.port);
        return r ? applyCheck(p, r) : p;
    };
    const stateOf = (p: DevicePort): SchemeState => schemeState(view(p), opening === p.port || !!checks?.pending.has(p.port));
    const named = all.map((p) => ({ p, name: portName(view(p), serviceName) }));
    const nameOf = new Map(named.map(({ p, name }) => [p.port, name]));
    // 點一個還在猜的：先等確認，再開確認到的網址（等不到或沒回應 = 照猜的開）。/ A guess: wait for its check, then open what answered.
    const open = async (p: DevicePort) => {
        const v = view(p);
        if (!v.url) return;
        // 同一格還在等：第二下不再開一次（第一下照常開）。/ The same tile already waiting: the second click adds nothing.
        if (opening === p.port && v.guess) return;
        const mine = ++clickRef.current;
        if (!v.guess || !checks || v.check === "silent") {
            setOpening(null);
            return onOpen(v.url);
        }
        const wasRunning = runningRef.current;
        setOpening(p.port);
        const r = await checks.ensure(p.port);
        if (mine !== clickRef.current) return;
        setOpening(null);
        if (r !== undefined && runningRef.current === wasRunning) onOpen(r?.url ?? v.url);
    };
    const totals = groupPorts(all);
    const found = groupPorts(named.filter(({ p, name }) => matchPort(p, query, name)).map(({ p }) => p));
    const group = shownGroup(found, chosen);
    const rows = found[group];
    const groups = PORT_GROUPS.filter((g) => totals[g].length > 0);
    const pager = usePagination(rows.length, { storageKey: "telepy.browserPortsPageSize", resetKey: `${group}|${query}|${perPage}`, sizes: [perPage] });
    const unnamed = !!data && !data.scanned && totals.maybe.length > 0;
    const guessing = rows.some((p) => view(p).guess);
    // 這一類的一句說明：不是網頁 = 瀏覽器打不開；可能是網頁 + 沒掃過 = 名稱要靠網路掃描。
    // The kind's one-line hint: not web pages = the browser can't open them; maybe + never scanned = names need a scan.
    const hint: React.ReactNode =
        group === "no" ? t("browser.ports.otherHint")
        : unnamed && group === "maybe" ? (
            <>
                {t("browser.ports.scanHint")}{" "}
                {has("network") && (
                    <Link href={`/tunnels/network?tunnel=${serverId}`} className="underline underline-offset-2 hover:text-foreground">
                        {t("browser.ports.scanLink")}
                    </Link>
                )}
            </>
        ) : null;
    // 圖例（虛線 = 猜的、實心 = 確認過）：寬的時候在分頁那一行左邊，窄的時候跟說明一起收在 ⓘ 後面。
    // The legend (dashed = guessed, filled = confirmed): left of the pager row when wide, behind ⓘ with the hint when narrow.
    const legend: React.ReactNode = guessing ? (
        <>
            <span className="flex items-center gap-1.5 whitespace-nowrap"><GuessSwatch />{t("browser.ports.legendGuess")}</span>
            <span className="flex items-center gap-1.5 whitespace-nowrap"><SureSwatch />{t("browser.ports.legendSure")}</span>
        </>
    ) : null;

    return (
        <section ref={sectionRef} className={cn("@container rounded-lg border border-border bg-background/60", className)} aria-label={t(running ? "browser.ports.title" : "browser.ports.titleStart")}>
            {!headless && (
                <header className="flex items-center gap-2 border-b border-border px-3 py-2">
                <PortGlyphIcon glyph="socket" size={16} className="text-muted-foreground" />
                <h4 className="min-w-0 flex-1 text-sm font-medium text-foreground">{t(running ? "browser.ports.title" : "browser.ports.titleStart")}</h4>
                <RefreshButton onRefresh={onRefresh} busy={loading} failed={!!error} variant="ghost" size="icon" className="h-7 w-7" iconSize={14} aria-label={t("browser.ports.refresh")} title={t("browser.ports.refresh")} />
                </header>
            )}

            {/* 為什麼是 localhost：瀏覽器 ─SSH─ 裝置。開始畫面上面的步驟已經畫了這條路，只在執行中的 popover 畫。
                Why localhost: this browser ─SSH─ the device. The start screen's steps already show that path, so only the running popover draws it. */}
            {running && <div className="flex items-center gap-2 px-3 pt-3 text-xs text-muted-foreground" aria-hidden="true">
                <span className="flex shrink-0 items-center gap-1.5 text-foreground">
                    <MonitorPlay size={14} className="text-muted-foreground" />
                    {t("browser.ports.pathBrowser")}
                </span>
                <span className="flex min-w-6 flex-1 items-center gap-2">
                    <span className="h-px flex-1 bg-border" />
                    <span className="hidden shrink-0 @sm:inline">{t("browser.ports.pathVia", { username })}</span>
                    <span className="hidden h-px flex-1 bg-border @sm:block" />
                </span>
                <span className="flex shrink-0 items-center gap-1.5 text-foreground">
                    <Cpu size={14} className="text-muted-foreground" />
                    {t("browser.ports.pathDevice")}
                </span>
            </div>}
            <div className="flex items-start gap-2 px-3 pt-2">
                <p className="min-w-0 flex-1 text-xs text-muted-foreground">{t(running ? "browser.ports.introTab" : "browser.ports.intro")}</p>
                {headless && <RefreshButton onRefresh={onRefresh} busy={loading} failed={!!error} variant="ghost" size="icon" className="h-7 w-7" iconSize={14} aria-label={t("browser.ports.refresh")} title={t("browser.ports.refresh")} />}
            </div>

            <div className="p-3">
                {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
                {/* 還在問：一格格虛線框在走（跟「確認中」同一個樣子），高度和清單一樣；沒在問（面板藏在終端機後面）就不動。
                    Still asking: marching dashed tiles (the "checking" look), as tall as the list; still when not asking (hidden behind the terminal). */}
                {!error && !data && (
                    <div role="status" className="flex flex-col gap-2">
                        <ul aria-hidden className="grid grid-cols-1 gap-1.5 @[44rem]:grid-cols-2" style={{ gridTemplateRows: `repeat(${ROWS}, ${CELL})`, height: GRID_HEIGHT }}>
                            {Array.from({ length: perPage }, (_, i) => (
                                <li key={i} className="flex items-center gap-2.5 rounded-md border border-dashed border-border px-1.5" style={{ opacity: 1 - i * (0.7 / perPage) }}>
                                    <GlyphTile glyph="page" state={loading ? "checking" : "guess"} />
                                    <span className="flex min-w-0 flex-1 flex-col gap-1.5">
                                        <span className="h-2.5 w-12 rounded-sm bg-muted" />
                                        <span className="h-2 w-20 max-w-full rounded-sm bg-muted/70" />
                                    </span>
                                </li>
                            ))}
                        </ul>
                        <p className="h-7 text-xs leading-7 text-muted-foreground">{t("browser.ports.loading")}</p>
                    </div>
                )}
                {!error && data && all.length === 0 && (
                    <div className="flex flex-col items-center justify-center gap-3 px-2 text-center" style={{ minHeight: GRID_HEIGHT }}>
                        <EmptyDevice className="text-muted-foreground" />
                        <p className="max-w-[28rem] text-sm text-muted-foreground">{t(emptyKey(data))}</p>
                    </div>
                )}

                {!error && all.length > 0 && (
                    <div className="flex flex-col gap-3 @[44rem]:flex-row @[44rem]:items-start">
                        {/* 種類：窄的時候是一行下拉選單（四個按鈕會各佔一行），寬的時候是左邊一欄。
                            Kinds: a one-line select when narrow (four buttons would take a line each), a left column when wide. */}
                        <div className="flex items-center gap-2 @[44rem]:hidden">
                        <SelectBox value={group} onValueChange={(v) => setChosen(v as PortGroup)} aria-label={t("browser.ports.groups")} className="h-8 min-w-0 flex-1 text-sm">
                            {groups.map((g) => (
                                <option key={g} value={g}>
                                    {t(groupKey(g))} ({found[g].length})
                                </option>
                            ))}
                        </SelectBox>
                            {/* 窄的時候說明收在 ⓘ 後面，清單高度才不會跟著分類變。/ When narrow the hint sits behind ⓘ, so the list's height never depends on the kind. */}
                            {(hint || legend) && (
                                <Popover>
                                    <PopoverTrigger asChild>
                                        <Button variant="outline" size="icon" className="h-8 w-8 shrink-0" aria-label={t("browser.ports.hintButton")} title={t("browser.ports.hintButton")}>
                                            <Info size={14} />
                                        </Button>
                                    </PopoverTrigger>
                                    <PopoverContent align="end" className="flex w-[min(18rem,calc(100vw-2rem))] flex-col gap-2 p-3 text-xs text-muted-foreground">
                                        {legend && <div className="flex flex-wrap gap-x-3 gap-y-1">{legend}</div>}
                                        {hint && <div>{hint}</div>}
                                    </PopoverContent>
                                </Popover>
                            )}
                        </div>
                        <div className="hidden w-52 shrink-0 flex-col gap-3 @[44rem]:flex">
                        <div role="tablist" aria-label={t("browser.ports.groups")} aria-orientation="vertical" className="flex flex-col gap-1">
                            {groups.map((g) => {
                                const active = g === group;
                                const count = found[g].length;
                                return (
                                    <button
                                        key={g}
                                        type="button"
                                        role="tab"
                                        aria-selected={active}
                                        onClick={() => setChosen(g)}
                                        className={cn(
                                            "flex items-baseline gap-1.5 rounded-md px-2.5 py-1.5 text-left text-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60",
                                            active ? "bg-card text-foreground ring-1 ring-border dark:bg-secondary" : "text-muted-foreground hover:bg-muted/70 hover:text-foreground",
                                            count === 0 && !active && "opacity-50",
                                        )}
                                    >
                                        <KindMark kind={g} className={cn("self-center", active ? "text-foreground" : "text-muted-foreground")} />
                                        <span className="min-w-0 flex-1">{t(groupKey(g))}</span>
                                        <span className={cn("shrink-0 font-mono text-xs tabular-nums", active ? "text-primary" : "text-muted-foreground", g === "seen" && !active && "text-success")}>{count}</span>
                                    </button>
                                );
                            })}
                        </div>
                        {/* 寬的時候說明放在分類下面的空位，清單那邊的高度就不會跟著分類變。/ When wide the hint sits under the kinds, so the list's height never depends on the kind. */}
                        {hint && <div className="px-1 text-xs text-muted-foreground">{hint}</div>}
                        </div>

                        <div ref={listRef} role="tabpanel" aria-label={t(groupKey(group))} className="flex min-w-0 flex-1 flex-col gap-2">
                            {all.length > SEARCH_FROM && (
                                <div className="relative">
                                    <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                                    <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("browser.ports.search")} aria-label={t("browser.ports.search")} className="h-8 pl-8" />
                                </div>
                            )}

                            {/* 固定 4 列高的格子；不足的位置留空。/ A grid that is always 4 rows tall; missing cells stay empty. */}
                            {rows.length === 0 ? (
                                <p className="grid place-items-center px-1 text-sm text-muted-foreground" style={{ height: GRID_HEIGHT }}>{t("browser.ports.noMatch", { query: query.trim() })}</p>
                            ) : (
                                <ul data-refresh-list className="grid grid-cols-1 gap-1.5 @[44rem]:grid-cols-2" style={{ gridTemplateRows: `repeat(${ROWS}, ${CELL})`, height: GRID_HEIGHT }}>
                                    {pageSlice(rows, pager.page, pager.size).map((base) => {
                                        const p = view(base);
                                        const state = stateOf(base);
                                        const name = nameOf.get(p.port) ?? null;
                                        const second = name ?? (p.url ? p.url.replace(/^https?:\/\//, "") : null);
                                        // 這次打開時還是猜的、現在確認到了：小圖畫一次。/ A guess when listed, confirmed now: draw it once.
                                        const draw = !!base.guess && state === "sure" && !drawn.has(p.port);
                                        const cell = (
                                            <>
                                            <GlyphTile key={state} glyph={portGlyph(p, name)} state={state} draw={draw} onDrawn={() => markDrawn(p.port)} />
                                            <span className="flex min-w-0 flex-1 flex-col justify-center">
                                                <span className="flex w-full min-w-0 items-center gap-1.5">
                                                    <span className="font-mono text-sm text-foreground">:{p.port}</span>
                                                    {state === "sure" && p.scheme === "https" && <Lock size={12} className="shrink-0 text-muted-foreground" aria-label="HTTPS" />}
                                                    {p.loopback_only && (
                                                        <span className="ml-auto shrink-0 text-xs text-muted-foreground" title={t("browser.ports.loopback")}>{t("browser.ports.loopbackShort")}</span>
                                                    )}
                                                </span>
                                                {/* 名稱只佔一行（格子高度固定），完整的在滑過提示。/ One line for the name (fixed cell height); the full name is in the tooltip. */}
                                                {/* 還在猜的格子沒有名稱，第二行原本只是 localhost:<port>/：換成猜測 / 確認中 / 沒回應，整行的寬度都給它。
                                                    A guessed tile has no name and its second line only repeated localhost:<port>/: the guess / checking / no-answer label takes the whole line. */}
                                                {p.url && state !== "sure" ? (
                                                    <SchemeLabel state={state} scheme={p.scheme} />
                                                ) : (
                                                    second && <span className={cn("block w-full truncate", name ? "text-sm text-foreground" : "font-mono text-xs text-muted-foreground")}>{second}</span>
                                                )}
                                            </span>
                                            </>
                                        );
                                        const box = "group flex h-full w-full min-w-0 items-center gap-2.5 rounded-md border border-border bg-card pl-1.5 pr-2.5 text-left";
                                        return (
                                            <li key={p.port} className="min-w-0">
                                                {p.url ? (
                                                    <button
                                                        type="button"
                                                        onClick={() => void open(base)}
                                                        aria-busy={state === "checking" || undefined}
                                                        title={[name, t("browser.ports.open", { url: p.url }), state === "sure" ? null : t(SCHEME_TITLE[state]), p.loopback_only ? t("browser.ports.loopback") : null].filter(Boolean).join("\n")}
                                                        className={cn(box, "transition-colors hover:border-primary/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring")}
                                                    >
                                                        {cell}
                                                    </button>
                                                ) : (
                                                    <div className={box} title={[name, p.loopback_only ? t("browser.ports.loopback") : null].filter(Boolean).join("\n") || undefined}>{cell}</div>
                                                )}
                                            </li>
                                        );
                                    })}
                                    {/* 空位畫成淡淡的槽，像一排還沒插線的孔，不是一片空白。/ Empty cells are faint slots, like jacks with nothing plugged in. */}
                                    {Array.from({ length: Math.max(0, pager.size - pageSlice(rows, pager.page, pager.size).length) }, (_, i) => (
                                        <li key={`slot-${i}`} aria-hidden className="rounded-md bg-muted/25 dark:bg-muted/15" />
                                    ))}
                                </ul>
                            )}

                            {/* 分頁列永遠佔一行，沒有第二頁時也一樣。/ The pager row always takes its line, even with a single page. */}
                            {/* 寬的時候左邊是圖例（這一類有猜的才出現），放不下的那項折到看不見的第二行，分頁永遠留著。
                                When wide, the legend on the left (only while this kind shows a guess); an item that doesn't fit wraps onto a hidden line, the pager always stays. */}
                            <div className="flex h-7 items-center gap-3">
                                <div className="hidden max-h-[1lh] min-w-0 flex-1 flex-wrap items-center gap-x-3 overflow-hidden text-xs text-muted-foreground @[44rem]:flex">{legend}</div>
                                <span className="flex-1 @[44rem]:hidden" />
                                <Pagination pager={pager} anchor={listRef} compact />
                            </div>

                        </div>
                    </div>
                )}
            </div>
        </section>
    );
}

const SCHEME_TITLE = { guess: "browser.ports.guessTitle", checking: "browser.ports.checkingTitle", silent: "browser.ports.silentTitle" } as const;

/**
 * 還在猜的格子的第二行：「猜測 https」或「沒回應」；確定的格子不用它（https 有鎖頭）。確認中由左邊小磚的虛線在走表示。
 * A guessed tile's second line: "guessed https" or "no answer"; sure tiles don't use it (https has the lock). Checking
 * is shown by the left square's marching dashes.
 */
function SchemeLabel({ state, scheme }: { state: SchemeState; scheme: DevicePort["scheme"] }) {
    const { t } = useI18n();
    if (state === "sure" || !scheme) return null;
    // 確認中的樣子在左邊的小磚（虛線在走），這裡只寫字。/ "Checking" shows in the left square (marching dashes); this is text only.
    // 「確認中…」放不下就折到看不見的第二行（只有一行高），不會把「猜測 https」截掉。
    // "checking…" that doesn't fit wraps onto a hidden second line (the box is one line tall), so "guessed https" is never cut.
    return (
        <span className="flex max-h-[1lh] w-full min-w-0 flex-wrap gap-x-1.5 overflow-hidden text-xs text-muted-foreground" role={state === "checking" ? "status" : undefined}>
            <span className="min-w-0 truncate">{t(state === "silent" ? "browser.ports.silent" : "browser.ports.guessScheme", { scheme })}</span>
            {state === "checking" && <span>{t("browser.ports.checking")}</span>}
        </span>
    );
}
