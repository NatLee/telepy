"use client";

/**
 * 「連到 Telepy」那行下面：你現在經 Telepy 的 ssh，各自從哪個 port 進來（gateway 記的，跟即時 session 同一份）。沒有
 * 開著的就說一聲會出現在這裡。只在對話框打開時掛載。
 * Under the "Reach Telepy" row: your ssh through Telepy right now and the port each came in on (what the gateway
 * recorded, the same as the live sessions). With none open it says they show up here. Mounted only while the dialog is open.
 */
import React from "react";
import Link from "next/link";
import { useLiveSessions } from "@/hooks/useLiveSessions";
import { useI18n } from "@/lib/i18n";
import { mySshWays } from "@/lib/liveSessions";

const VIA_KEY = { ssh: "sessions.viaSsh", wss: "sessions.viaWss", ws: "sessions.viaWs" } as const;

export function MySshWay() {
    const { t } = useI18n();
    const { sessions } = useLiveSessions("mine");
    if (!sessions) return null;
    const ways = mySshWays(sessions);
    return (
        <div className="text-xs leading-relaxed text-muted-foreground">
            {ways.length === 0 ? (
                <p>{t("config.now.none")}</p>
            ) : (
                <>
                    <p>{t("config.now.title")}</p>
                    <ul className="space-y-0.5">
                        {ways.slice(0, 3).map((w) => (
                            <li key={w.id}>
                                <span className="font-mono text-foreground/85">ssh {w.tunnel}</span> · {t(VIA_KEY[w.via])}
                            </li>
                        ))}
                    </ul>
                </>
            )}
            <Link href="/tunnels/sessions" prefetch={false} className="text-primary underline-offset-4 hover:underline">
                {t("config.now.all")}
            </Link>
        </div>
    );
}
