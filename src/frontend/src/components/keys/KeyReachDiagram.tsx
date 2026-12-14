"use client";

/**
 * 「金鑰去哪」路徑圖（一把金鑰 × 一台裝置）：金鑰 → 每一條把它帶來的路徑（直接加入、每一筆金鑰群組授予）→ 我在這台能用的
 * 每個帳號（金鑰檔、實際狀態）。寬的時候三欄、直角細線（`@2xl` 起；量節點位置畫在背後的 SVG），指到一條路徑或一個帳號，
 * 相關的線亮起來、其他變淡；窄的時候上下排，每個帳號寫出「經由 …」。線只是輔助：每個帳號經由哪些路徑都寫在文字裡。
 * 資料由 `lib/keyReach.ts`（純、有測試）算好。
 * The "where a key goes" path map (one key × one device): the key → every path that brings it (a direct add, each key
 * group grant) → each account I may use there (its key file, the real state). Wide (from `@2xl`): three columns with
 * right-angled hairlines (node positions measured, drawn on an SVG behind); pointing at a path or an account lights its
 * lines and dims the rest. Narrow: stacked, each account says "via …". Lines are only an aid: the text names the paths.
 */
import React, { useLayoutEffect, useRef, useState } from "react";
import { FileKey2, KeyRound, Layers, Plus } from "lucide-react";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import type { ReachMap, ReachPath, ReachState } from "@/lib/keyReach";
import { useList } from "./KeySource";

type Focus = { kind: "path" | "account"; id: string } | null;
type Box = { x: number; y: number; w: number; h: number };

const STATE_TONE: Record<ReachState, string> = {
    installed: "bg-success",
    pending: "bg-muted-foreground/50",
    error: "bg-destructive",
    removing: "bg-warning",
    present: "bg-warning",
    none: "border border-muted-foreground/50 bg-transparent",
};

function PathTitle({ p }: { p: ReachPath }) {
    const { t } = useI18n();
    return p.kind === "direct" ? (
        <span className="inline-flex items-center gap-1.5">
            <Plus size={13} className="shrink-0 text-muted-foreground" aria-hidden />
            {t("keys.reach.direct")}
        </span>
    ) : (
        <span className="inline-flex min-w-0 items-center gap-1.5">
            <Layers size={13} className="shrink-0 text-muted-foreground" aria-hidden />
            <span className="min-w-0 [overflow-wrap:anywhere]">{t("keys.reach.group", { name: p.group ?? "" })}</span>
        </span>
    );
}

export function KeyReachDiagram({ keyName, deviceName, map }: { keyName: string; deviceName: string; map: ReachMap }) {
    const { t } = useI18n();
    const list = useList();
    // 滑鼠指著的優先，離開後回到鍵盤焦點所在的那個。/ The pointer wins; leaving it falls back to what keyboard focus is on.
    const [hovered, setHovered] = useState<Focus>(null);
    const [focused, setFocused] = useState<Focus>(null);
    const focus = hovered ?? focused;
    const wrap = useRef<HTMLDivElement>(null);
    const nodes = useRef(new Map<string, HTMLElement>());
    const [geo, setGeo] = useState<{ w: number; h: number; boxes: Record<string, Box> } | null>(null);
    // 同一個群組的兩筆授予（直接、經由通道群組）分得開。/ Two grants of one group (direct, through a tunnel group) stay apart.
    const nameOf = (id: string) => {
        const p = map.paths.find((x) => x.id === id);
        if (!p) return id;
        if (p.kind === "direct") return t("keys.reach.direct");
        return p.tunnelGroup ? t("keys.reach.groupThrough", { name: p.group ?? "", via: p.tunnelGroup }) : (p.group ?? "");
    };

    // 量節點位置（大小變了再量一次）：只在寬版畫線。/ Measure the nodes (again on resize); lines are drawn only when wide.
    useLayoutEffect(() => {
        const el = wrap.current;
        if (!el) return;
        // offset* 而不是 getBoundingClientRect：視窗打開時有縮放動畫，後者會量到縮小中的位置。
        // offset* rather than getBoundingClientRect: the dialog opens with a scale animation, which the latter measures.
        const measure = () => {
            const boxes: Record<string, Box> = {};
            nodes.current.forEach((n, id) => {
                if (n.offsetParent === null) return;
                let x = 0;
                let y = 0;
                let e: HTMLElement | null = n;
                while (e && e !== el) {
                    x += e.offsetLeft;
                    y += e.offsetTop;
                    e = e.offsetParent as HTMLElement | null;
                }
                boxes[id] = { x, y, w: n.offsetWidth, h: n.offsetHeight };
            });
            setGeo({ w: el.offsetWidth, h: el.offsetHeight, boxes });
        };
        // 每個節點也看：字型晚到、名稱換行時格子高度不一定變。/ Every node too: a late font rewrapping a name may not change the grid's height.
        const ro = new ResizeObserver(measure);
        ro.observe(el);
        nodes.current.forEach((n) => ro.observe(n));
        return () => ro.disconnect();
    }, [map]);
    const ref = (id: string) => (n: HTMLElement | null) => {
        if (n) nodes.current.set(id, n);
        else nodes.current.delete(id);
    };

    // 哪些線要亮：指到路徑 = 金鑰→它、它→它涵蓋的帳號；指到帳號 = 涵蓋它的路徑那幾條。
    // Lit lines: a path = key→path and path→its accounts; an account = the paths covering it.
    const lit = (pathId: string, account?: string) => {
        if (!focus) return null;
        if (focus.kind === "path") return focus.id === pathId;
        const a = map.accounts.find((x) => x.username === focus.id);
        if (!a?.via.includes(pathId)) return false;
        return account === undefined || account === focus.id;
    };
    const edges: { d: string; on: boolean | null }[] = [];
    const key = geo?.boxes["key"];
    if (geo && key) {
        map.paths.forEach((p, i) => {
            const pb = geo.boxes[`p:${p.id}`];
            if (!pb) return;
            const x1 = key.x + key.w, y1 = key.y + key.h / 2, x2 = pb.x, y2 = pb.y + pb.h / 2, mx = (x1 + x2) / 2;
            edges.push({ d: `M${x1} ${y1}H${mx}V${y2}H${x2}`, on: lit(p.id) });
            for (const acc of p.covers) {
                const ab = geo.boxes[`a:${acc}`];
                if (!ab) continue;
                // 每條路徑有自己的轉折位置，線才分得出是哪一條的。/ Each path turns at its own x, so its lines stay apart.
                const sx = pb.x + pb.w, sy = pb.y + pb.h / 2, tx = ab.x, ty = ab.y + Math.min(ab.h / 2, 18);
                const m2 = sx + ((tx - sx) * (i + 1)) / (map.paths.length + 1);
                edges.push({ d: `M${sx} ${sy}H${m2}V${ty}H${tx}`, on: lit(p.id, acc) });
            }
        });
    }
    // 亮的線最後畫，才不會被一堆淡的線壓住。/ Lit lines last, so the dimmed ones never cover them.
    edges.sort((a, b) => Number(a.on === true) - Number(b.on === true));
    const dim = (on: boolean | null) => (on === false ? "opacity-35" : "");
    const pathLit = (id: string) => (focus === null ? null : focus.kind === "path" ? focus.id === id : !!map.accounts.find((a) => a.username === focus.id)?.via.includes(id));
    const accountLit = (u: string) => (focus === null ? null : focus.kind === "account" ? focus.id === u : !!map.paths.find((p) => p.id === focus.id)?.covers.includes(u));
    const hover = (f: Focus) => ({ onPointerEnter: () => setHovered(f), onPointerLeave: () => setHovered(null), onFocus: () => {
            // 鍵盤移過來時，停著不動的滑鼠不再蓋過它。/ A keyboard move wins over a pointer that stays put.
            setFocused(f);
            setHovered(null);
        },
        onBlur: () => setFocused(null),
    });

    return (
        <div className="space-y-3">
            <p className="text-sm text-muted-foreground [overflow-wrap:anywhere]">
                {t("keys.reach.summary", { key: keyName, reached: map.reached, total: map.accounts.length, device: deviceName, paths: map.paths.length })}
            </p>
            <div className="@container">
                <div ref={wrap} className="relative grid gap-3 @2xl:grid-cols-[minmax(7rem,auto)_minmax(0,1fr)_minmax(0,1.15fr)] @2xl:gap-x-12">
                    {/* 線：只在寬版，畫在節點後面。/ Lines: wide only, behind the nodes. */}
                    {geo && (
                        <svg className="pointer-events-none absolute inset-0 hidden @2xl:block" width={geo.w} height={geo.h} aria-hidden>
                            {edges.map((e, i) => (
                                <path
                                    key={i}
                                    d={e.d}
                                    fill="none"
                                    strokeWidth={e.on ? 1.75 : 1}
                                    className={cn("transition-[opacity,stroke] duration-150", e.on ? "stroke-primary" : "stroke-foreground/25", dim(e.on))}
                                />
                            ))}
                        </svg>
                    )}

                    {/* 金鑰 / The key */}
                    <div className="@2xl:self-center">
                        <div ref={ref("key")} className="relative inline-flex max-w-full flex-col gap-0.5 rounded-md border border-primary/35 bg-card px-3 py-2">
                            <span className="inline-flex items-center gap-1.5 text-sm text-foreground">
                                <KeyRound size={14} className="shrink-0 text-primary" aria-hidden />
                                <span className="min-w-0 [overflow-wrap:anywhere]">{keyName}</span>
                            </span>
                            <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]">{t("keys.reach.onDevice", { device: deviceName })}</span>
                        </div>
                    </div>

                    {/* 路徑 / The paths */}
                    <ul aria-label={t("keys.reach.pathsAria")} className="relative flex flex-col justify-center gap-2">
                        <li aria-hidden className="text-[0.6875rem] uppercase tracking-wide text-muted-foreground">{t("keys.reach.pathsTitle")}</li>
                        {map.paths.map((p) => (
                            <li key={p.id}>
                                <div
                                    ref={ref(`p:${p.id}`)}
                                    tabIndex={0}
                                    {...hover({ kind: "path", id: p.id })}
                                    className={cn(
                                        "rounded-md border bg-card px-3 py-2 text-sm outline-none transition-[opacity,border-color] duration-150 focus-visible:ring-2 focus-visible:ring-ring/60",
                                        pathLit(p.id) ? "border-primary/50" : "border-border",
                                        dim(pathLit(p.id))
                                    )}
                                >
                                    <div className="text-foreground">
                                        <PathTitle p={p} />
                                    </div>
                                    <div className="mt-0.5 text-xs text-muted-foreground [overflow-wrap:anywhere]">
                                        {p.kind === "group" && (p.tunnelGroup ? t("keys.reach.viaTunnelGroup", { name: p.tunnelGroup }) : t("keys.reach.toDevice"))}
                                        {p.kind === "group" && " · "}
                                        {p.covers.length === 0 ? (
                                            <span className="text-warning">{t("keys.reach.coversNone")}</span>
                                        ) : p.all ? (
                                            t("keys.reach.coversAll")
                                        ) : (
                                            <>
                                                {t("keys.reach.coversOnly")} <span className="font-mono text-foreground/80">{list(p.covers)}</span>
                                            </>
                                        )}
                                    </div>
                                </div>
                            </li>
                        ))}
                    </ul>

                    {/* 帳號 / The accounts */}
                    <ul aria-label={t("keys.reach.accountsAria")} className="relative flex flex-col justify-center gap-2">
                        <li aria-hidden className="text-[0.6875rem] uppercase tracking-wide text-muted-foreground">{t("keys.reach.accountsTitle")}</li>
                        {map.accounts.map((a) => (
                            <li key={a.username}>
                                <div
                                    ref={ref(`a:${a.username}`)}
                                    tabIndex={0}
                                    {...hover({ kind: "account", id: a.username })}
                                    className={cn(
                                        "rounded-md border bg-card px-3 py-2 outline-none transition-[opacity,border-color] duration-150 focus-visible:ring-2 focus-visible:ring-ring/60",
                                        a.state === "none" ? "border-dashed border-border bg-transparent" : accountLit(a.username) ? "border-primary/50" : "border-border",
                                        dim(accountLit(a.username))
                                    )}
                                >
                                    <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
                                        <span className={cn("min-w-0 font-mono text-sm [overflow-wrap:anywhere]", a.state === "none" ? "text-muted-foreground" : "text-foreground")}>{a.username}</span>
                                        <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                                            <span className={cn("size-2 shrink-0 rounded-full", STATE_TONE[a.state])} aria-hidden />
                                            {t(`keys.reach.state.${a.state}`)}
                                        </span>
                                    </div>
                                    {a.state !== "none" && (
                                        <div className="mt-0.5 flex min-w-0 items-start gap-1 font-mono text-[0.6875rem] text-muted-foreground">
                                            <FileKey2 size={11} className="mt-[0.1875rem] shrink-0" aria-hidden />
                                            <span className="min-w-0 [overflow-wrap:anywhere]">{a.file}</span>
                                        </div>
                                    )}
                                    {/* 經由哪些路徑：文字永遠在（窄版沒有線；寬版給螢幕報讀）。/ The covering paths, always in text. */}
                                    <div className={cn("mt-0.5 text-xs text-muted-foreground [overflow-wrap:anywhere]", "@2xl:sr-only")}>
                                        {a.via.length > 0 ? t("keys.reach.via", { paths: list(a.via.map(nameOf)) }) : t(a.state === "none" ? "keys.reach.noPath" : a.state === "removing" ? "keys.reach.noPathRemoving" : "keys.reach.noPathPresent")}
                                    </div>
                                </div>
                            </li>
                        ))}
                    </ul>
                </div>
            </div>
        </div>
    );
}
