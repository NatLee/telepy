"use client";

/**
 * 「裝置」段落的「立即重新整理」= `POST /api/reverse/server/{id}/probe`（owner / ADMIN，每分鐘一次；409 離線、429 太快）。
 * 位址與基本狀況本身是整頁的資料（頁面在 `DEVICE-FACTS-UPDATED`、連線狀態改變時重抓），這裡不另外存一份。
 * "Refresh now" of the Device section posts to `/probe` (owner / ADMIN, once a minute; 409 offline, 429 too soon). The
 * addresses and facts are the page's data (it refetches on `DEVICE-FACTS-UPDATED` and on a status change); no second
 * copy is kept here.
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { refreshWait } from "@/lib/deviceFacts";
import type { TunnelEndpoint } from "@/types/tunnel";

export function useDeviceFacts(tunnelId: number | null, onChanged: () => void) {
    const { t } = useI18n();
    const { showError, showSuccess } = useToast();
    const [busy, setBusy] = useState(false);
    // 這個視窗裡上次按「立即重新整理」的時間（冷卻倒數用）。/ When Refresh was last pressed here (cool-down).
    const [lastRefresh, setLastRefresh] = useState<number | null>(null);
    const [now, setNow] = useState(() => Date.now());

    // 冷卻中每秒走一次倒數。/ Tick once a second during the cool-down.
    const wait = refreshWait(lastRefresh, now);
    useEffect(() => {
        if (wait <= 0) return;
        const id = setInterval(() => setNow(Date.now()), 1000);
        return () => clearInterval(id);
    }, [wait]);

    const refresh = useCallback(async () => {
        if (!tunnelId || busy) return;
        setBusy(true);
        const pressed = Date.now();
        try {
            const res = await apiFetch(`/api/reverse/server/${tunnelId}/probe`, { method: "POST" });
            const body = await readJson<TunnelEndpoint & { code?: string; retry_after?: number }>(res);
            if (res.ok && body) {
                onChanged();
                setLastRefresh(pressed);
                setNow(pressed);
                if (body.probe_error) showError(t("deviceFacts.refreshFailed", { error: body.probe_error }));
                else showSuccess(t("deviceFacts.refreshed"));
            } else if (body?.code === "device_offline") {
                showError(t("deviceFacts.offline"));
            } else if (body?.code === "device_changed" || body?.code === "not_stored") {
                // 這次的重新整理已經算進一分鐘的間隔：照常倒數，不讓人馬上再按、撞上 429。/ This refresh counted against the
                // one-minute spacing: count down as usual rather than invite an immediate 429.
                setLastRefresh(pressed);
                setNow(pressed);
                showError(t(body.code === "not_stored" ? "deviceFacts.notStored" : "deviceFacts.changed"));
            } else if (body?.code === "too_soon") {
                setLastRefresh(pressed - (60 - (body.retry_after ?? 60)) * 1000);
                setNow(pressed);
                showError(t("deviceFacts.tooSoon", { seconds: body.retry_after ?? 60 }));
            } else {
                showError(responseError(res, body, t("deviceFacts.refreshFailed", { error: "" })));
            }
        } catch (e) {
            showError(e instanceof Error ? e.message : t("deviceFacts.refreshFailed", { error: "" }));
        } finally {
            setBusy(false);
        }
    }, [tunnelId, busy, onChanged, showError, showSuccess, t]);

    return { busy, refresh, wait };
}
