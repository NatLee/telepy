"use client";

/**
 * 這台區網主機也可以經由哪些裝置到達（後端的 `also_via`：公網 IP 相同的裝置，清單裡有同一台機器）。
 * 平常是一行不搶眼的字；目前這台裝置離線、而別台還連著時變成提示，直接帶人換一條路。
 * 點一台 = 打開那台裝置底下的同一台主機（面板換成那一列，登入設定是那一列自己的）。
 * The other devices that also reach this LAN host (the backend's `also_via`: devices with the same public IP that
 * list the same machine). Normally one quiet line; when this device is offline and another is connected it
 * becomes a notice that takes you to the other way in. A click opens that device's own row for the machine.
 */
import React from "react";
import { Waypoints } from "lucide-react";
import { Callout } from "@/components/ui/callout";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export interface OtherPath {
    tunnelId: number;
    hostId: number;
    name: string;
    online: boolean;
}

export function HostOtherPaths({ paths, device, online, onOpen }: { paths: OtherPath[]; device: string; online: boolean; onOpen: (p: OtherPath) => void }) {
    const { t } = useI18n();
    if (paths.length === 0) return null;
    const buttons = (
        <span className="flex min-w-0 flex-wrap gap-1.5">
            {paths.map((p) => (
                <button
                    key={`${p.tunnelId}-${p.hostId}`}
                    type="button"
                    onClick={() => onOpen(p)}
                    title={t("network.paths.switch", { device: p.name })}
                    className="inline-flex min-w-0 max-w-full items-baseline gap-1.5 rounded-md border border-border bg-background px-2 py-0.5 text-left text-xs text-foreground transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                    <span className={cn("size-1.5 shrink-0 -translate-y-px rounded-full", p.online ? "bg-success" : "bg-muted-foreground/50")} aria-hidden />
                    <span className="min-w-0 [overflow-wrap:anywhere]">{p.name}</span>
                    <span className="sr-only">{p.online ? t("network.online") : t("network.offline")}</span>
                </button>
            ))}
        </span>
    );
    if (!online && paths.some((p) => p.online)) {
        return (
            <div className="border-b border-border px-4 py-2.5">
                <Callout tone="info">
                    <p>{t("network.paths.offlineHint", { device })}</p>
                    <div className="mt-2">{buttons}</div>
                </Callout>
            </div>
        );
    }
    return (
        <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1.5 border-b border-border px-4 py-2 text-xs text-muted-foreground" title={t("network.paths.why")}>
            <span className="inline-flex shrink-0 items-center gap-1.5">
                <Waypoints size={13} aria-hidden />
                {t("network.paths.also")}
            </span>
            {buttons}
        </div>
    );
}
