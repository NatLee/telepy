"use client";

/**
 * 網站設定 → 裝置代理：兩個上限的關係圖。一個憑證（app 授權或 API token）往下分出幾條通道（每條 = 一個 session，
 * 上限 `proxy_max_sessions`），每條通道裡一排連線格（上限 `proxy_max_connections`）；數字是目前的設定值，存檔就跟著變。
 * 只用直線與直角。閒置關閉的秒數問後端（`/api/proxy/tunnels` 的 `idle_seconds`），拿不到就不寫那一行。
 * Site settings → Device proxy: how the two limits fit together. One credential branches into tunnels (each one
 * session, up to `proxy_max_sessions`), each holding a row of connection cells (up to `proxy_max_connections`); the
 * numbers are the current values and follow every save. Straight lines and right angles only. The idle close comes
 * from the backend (`idle_seconds` of `/api/proxy/tunnels`); without it that line is left out.
 */
import React, { useEffect, useState } from "react";
import { KeyRound, Network, Waypoints } from "lucide-react";
import { SectionHeading } from "@/components/ui/section";
import { apiFetch, readJson } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { connectionCells, exampleTunnels, proxyLimits } from "@/lib/proxyLimits";
import { cn } from "@/lib/utils";

/** 每一列從左邊那條線接出來的直角：最後一列的直線只畫到自己中間（└），其他畫到底（├）。
 *  The right-angle connector of a row: the last row's line stops at its middle (└), the others run on (├). */
function Branch({ last, children }: { last: boolean; children: React.ReactNode }) {
    return (
        <li className="relative pl-7 pt-2.5">
            <span aria-hidden className={cn("absolute left-0 top-0 border-l border-border", last ? "h-[calc(0.625rem+1rem)]" : "h-full")} />
            <span aria-hidden className="absolute left-0 top-[calc(0.625rem+1rem)] w-5 border-t border-border" />
            <div className="flex min-h-8 flex-wrap items-center gap-x-3 gap-y-1.5">{children}</div>
        </li>
    );
}

export function ProxyLimitsPanel({ values }: { values: Record<string, unknown> }) {
    const { t, tn, locale } = useI18n();
    const limits = proxyLimits(values);
    const tunnels = exampleTunnels(limits.sessions);
    const { cells, more } = connectionCells(limits.connections);
    const [idle, setIdle] = useState<number | null>(null);
    const num = (n: number) => new Intl.NumberFormat(locale).format(n);

    useEffect(() => {
        let cancelled = false;
        void (async () => {
            const res = await apiFetch("/api/proxy/tunnels");
            const body = await readJson<{ idle_seconds?: number }>(res);
            if (!cancelled && res.ok && typeof body?.idle_seconds === "number") setIdle(body.idle_seconds);
        })();
        return () => {
            cancelled = true;
        };
    }, []);

    const value = (n: number) => <span className="font-medium tabular-nums text-primary">{num(n)}</span>;

    return (
        <section className="overflow-hidden rounded-xl border border-border/80 bg-card text-card-foreground shadow-card p-4 sm:p-6">
            <SectionHeading icon={<Network />} title={t("settings.proxyLimits.title")} />
            <div className={cn("mt-4 text-sm", !limits.enabled && "opacity-55")}>
                <div className="inline-flex items-center gap-2 rounded-lg border border-border bg-surface px-3 py-1.5">
                    <KeyRound size={15} className="shrink-0 text-muted-foreground" aria-hidden />
                    <span>{t("settings.proxyLimits.credential")}</span>
                </div>
                <ul className="ml-4">
                    {tunnels.map((name, i) => (
                        <Branch key={name} last={false}>
                            <span className="inline-flex items-center gap-1.5 rounded-md border border-border px-2.5 py-1">
                                <Waypoints size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                                {t("settings.proxyLimits.session", { name })}
                            </span>
                            <span className="inline-flex items-center gap-0.5" aria-hidden>
                                {Array.from({ length: cells }, (_, c) => (
                                    <span key={c} className="h-3.5 w-2 rounded-[2px] bg-primary/70" />
                                ))}
                                {more && <span className="ml-0.5 text-xs text-muted-foreground">…</span>}
                            </span>
                            {i === 0 && <span className="text-xs text-muted-foreground">{tn("settings.proxyLimits.eachTunnel", { max: value(limits.connections) })}</span>}
                        </Branch>
                    ))}
                    <Branch last>
                        <span className="inline-block rounded-md border border-dashed border-border px-2.5 py-1 text-muted-foreground">
                            {tn("settings.proxyLimits.moreTunnels", { max: value(limits.sessions) })}
                        </span>
                    </Branch>
                </ul>
            </div>
            <p className="mt-4 text-sm leading-relaxed">
                {t("settings.proxyLimits.total", { sessions: num(limits.sessions), connections: num(limits.connections), total: num(limits.total) })}
            </p>
            {idle !== null && <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("settings.proxyLimits.idle", { secs: idle })}</p>}
            {!limits.enabled && <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("settings.proxyLimits.off")}</p>}
        </section>
    );
}
