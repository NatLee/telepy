"use client";

/**
 * 詳細資訊「裝置」頁的「裝置上的安裝」：`GET …/device-install`（打開時讀；沒盤點過又在線就自動盤點一次），
 * 「重新檢查」= `POST …/survey`，「在裝置上改名」= `POST …/rename`（要跑十幾到幾十秒；步驟靠
 * `DEVICE-INSTALL-UPDATED {step, state}` 即時更新，最後以回應為準）。
 * The details dialog's "On the device": read on open (an unsurveyed online device is surveyed once automatically),
 * "Check again" posts `/survey`, "Rename on the device" posts `/rename` while `DEVICE-INSTALL-UPDATED` streams steps,
 * "Remove the extra copy" posts `/tidy` (three steps, same report shape), "Update the files" posts `/update` (the
 * rename's seven steps: an earlier-layout install moves to the settings layout, its route unchanged).
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useReads } from "@/hooks/useReads";
import { useWaits } from "@/hooks/useWaits";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { formatApiError } from "@/lib/formatApiError";
import { LongRequestLost, longFetch } from "@/lib/longFetch";
import type { TranslationKey } from "@/locales/en";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import { RENAME_STEPS, type DeviceInstallView, type RenameReport, type ReportedStep, type WayInSetup } from "@/lib/deviceInstall";
import { doneKeys } from "@/lib/wayIn";

/** `online` = 頁面知道的（`useOnlinePorts`）。/ `online` = as the page knows it (`useOnlinePorts`). */
export function useDeviceInstall(tunnelId: number | null, isOpen: boolean, enabled: boolean, online: boolean, onChanged?: () => void) {
    const { t } = useI18n();
    const { showError, showSuccess, showToast } = useToast();
    const [view, setView] = useState<{ id: number; view: DeviceInstallView } | null>(null);
    const [error, setError] = useState<string | null>(null);
    const { waits, start } = useWaits<number>();
    /** 正在盤點這一台，伺服器說它在看哪裡。/ This device is being surveyed, and where the server says it is looking. */
    const surveying = (tunnelId !== null && waits.get(tunnelId)) || null;
    const [renaming, setRenaming] = useState(false);
    const [steps, setSteps] = useState<ReportedStep[]>([]);
    const [report, setReport] = useState<RenameReport | null>(null);
    const [carrierBusy, setCarrierBusy] = useState(false);
    // 有一件事正在這台裝置上做：做完會帶回新的樣子，途中不拿讀到的換掉畫面。/ Something is being done on the device: it brings the new view back, so nothing read meanwhile replaces what is shown.
    const running = !!surveying || renaming || carrierBusy;
    const autoSurveyed = useRef<number | null>(null);

    const current = view && view.id === tunnelId ? view.view : null;

    const { read, changed, reset } = useReads();
    const load = useCallback(async (quiet = false) => {
        if (!tunnelId) return;
        await read(
            async () => {
                const res = await apiFetch(`/api/reverse/server/${tunnelId}/device-install`);
                const body = await readJson<DeviceInstallView>(res);
                if (!res.ok || !body) throw new Error(responseError(res, body, t("deviceInstall.loadFailed")));
                return body;
            },
            (body) => {
                setView({ id: tunnelId, view: body });
                setError(null);
            },
            { quiet, failed: (message) => setError(message ?? t("deviceInstall.loadFailed")) },
        );
    }, [tunnelId, read, t]);
    /** 一個動作帶回來的樣子：比正在讀的新。已經換到另一條通道時不動它。/ The view an action brought back: newer than one being read. Another tunnel shown by now is left alone. */
    const answered = useCallback((id: number, body: DeviceInstallView) => changed(() => setView((shown) => (shown && shown.id !== id ? shown : { id, view: body }))), [changed]);

    // 前面的代理切斷了請求（伺服器照樣做完）：說一聲，結果到了再顯示。盤點的那一行自己會說。
    // A proxy cut the request: say so, the result follows. The survey's own line says it itself.
    const onCut = useCallback(() => showToast(t("waits.cut"), "info"), [showToast, t]);

    const survey = useCallback(
        async (quiet = false) => {
            if (!tunnelId) return;
            const { told, end } = start(tunnelId);
            try {
                const r = await longFetch<DeviceInstallView & { code?: string; error?: string }>(`/api/reverse/server/${tunnelId}/device-install/survey`, { method: "POST" }, told);
                const body = r.body;
                if (r.ok && body) {
                    answered(tunnelId, body);
                    if (!quiet) showSuccess(t("deviceInstall.surveyed"));
                } else if (!quiet) {
                    showError(body?.code === "device_offline" ? t("deviceInstall.offline") : body?.code === "busy" ? t("deviceInstall.busy") : t("deviceInstall.surveyFailed", { error: body?.error ?? formatApiError(body, `HTTP ${r.status}`) }));
                }
            } catch (e) {
                if (!quiet) showError(e instanceof LongRequestLost ? t("api.cutNoResult") : e instanceof Error ? e.message : t("deviceInstall.surveyFailed", { error: "" }));
            } finally {
                end();
                void load(true);
            }
        },
        [tunnelId, start, load, answered, showError, showSuccess, t]
    );

    useEffect(() => {
        if (isOpen && enabled) void load();
        if (!isOpen) {
            setView(null);
            setReport(null);
            setSteps([]);
        }
        return reset;
    }, [isOpen, enabled, load, reset]);

    // 裝置連上或斷線：能不能盤點、改名要跟著變。頁面聽得到每一種說法（一台變了、或整份清單），跟讀到的不一樣就重讀。
    // The device connected or dropped: what can be done to it follows. The page hears it however it is told (one device
    // that changed, or the whole list); when that differs from what was read, read again.
    const readOnline = current?.online;
    useEffect(() => {
        if (isOpen && readOnline !== undefined && readOnline !== online && !running) void load(true);
    }, [isOpen, readOnline, online, running, load]);

    // 沒盤點過、裝置在線：打開時自動盤點一次。/ Never surveyed and online: survey once on open.
    useEffect(() => {
        if (!current || !tunnelId || !isOpen) return;
        if (current.surveyed_at || !current.online || current.busy || autoSurveyed.current === tunnelId) return;
        autoSurveyed.current = tunnelId;
        void survey(true);
    }, [current, tunnelId, isOpen, survey]);

    const handlers = useMemo(
        () => ({
            [NOTIFICATION_ACTIONS.DEVICE_INSTALL_UPDATED]: (msg: NotificationPayload) => {
                if (!isOpen || msg.tunnel_id !== tunnelId) return;
                const step = msg.step as ReportedStep["id"] | undefined;
                if (step && (RENAME_STEPS as readonly string[]).includes(step) && (msg.state === "done" || msg.state === "failed")) {
                    setSteps((prev) => (prev.some((s) => s.id === step) ? prev : [...prev, { id: step, state: msg.state as "done" | "failed" }]));
                } else if (!running) void load(true);
            },
            [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => {
                if (isOpen && !running) void load(true);
            },
        }),
        [isOpen, tunnelId, running, load]
    );
    useNotificationHandlers(handlers);

    // 改名、拿掉多的那份、換連線方式：同一份步驟 / 回報結構，交接要等一兩分鐘，所以走 longFetch。
    // Rename, remove the extra copies, switch how it connects: one steps / report shape; a handover takes a minute or two.
    const change = useCallback(
        async (path: "rename" | "tidy" | "switch" | "update", init: RequestInit, successKey: TranslationKey | ((report: RenameReport) => TranslationKey)) => {
            if (!tunnelId || renaming) return;
            setRenaming(true);
            setSteps([]);
            setReport(null);
            try {
                const r = await longFetch<{ report?: RenameReport; view?: DeviceInstallView; code?: string; error?: string }>(`/api/reverse/server/${tunnelId}/device-install/${path}`, { method: "POST", ...init }, { onCut });
                const body = r.body;
                if (r.ok && body?.report) {
                    setReport(body.report);
                    setSteps(body.report.steps);
                    if (body.view) answered(tunnelId, body.view);
                    if (body.report.ok) showSuccess(t(typeof successKey === "function" ? successKey(body.report) : successKey));
                    onChanged?.();
                } else {
                    setReport({ ok: false, steps: [], code: body?.code ?? "other", error: body?.error ?? formatApiError(body, `HTTP ${r.status}`), old: [] });
                }
            } catch (e) {
                setReport({ ok: false, steps: [], code: "other", error: e instanceof LongRequestLost ? t("api.cutNoResult") : e instanceof Error ? e.message : undefined, old: [] });
            } finally {
                setRenaming(false);
            }
        },
        [tunnelId, renaming, answered, onChanged, onCut, showSuccess, t]
    );
    const rename = useCallback(() => change("rename", {}, "deviceInstall.renamed"), [change]);
    const updateFiles = useCallback(() => change("update", {}, "deviceInstall.updated"), [change]);
    const tidy = useCallback(() => change("tidy", {}, "deviceInstall.tidied"), [change]);
    const switchTransport = useCallback(
        (transport: WayInSetup) => change("switch", { headers: { "Content-Type": "application/json" }, body: JSON.stringify({ transport }) }, (r) => doneKeys(r.transport ?? transport, !!r.no_carrier).toast),
        [change]
    );

    // 載體：現在檢查，比伺服器的舊就換上新的（送幾 MB 過隧道，走 longFetch）。/ The carrier: check now and update
    // when the server's is newer (MBs through the tunnel, so longFetch).
    const updateCarrier = useCallback(async () => {
        if (!tunnelId || carrierBusy) return;
        setCarrierBusy(true);
        try {
            const r = await longFetch<DeviceInstallView & { code?: string; error?: string }>(`/api/reverse/server/${tunnelId}/device-install/carrier`, { method: "POST" }, { onCut });
            const body = r.body;
            if (r.ok && body) {
                answered(tunnelId, body);
                const st = body.carrier?.state;
                if (st === "updated") showSuccess(t("deviceInstall.carrier.toastUpdated"));
                else if (st === "current") showSuccess(t("deviceInstall.carrier.toastCurrent"));
                else if (st === "failed") showError(t("deviceInstall.carrier.failed", { error: body.carrier?.error ?? "" }));
            } else {
                showError(body?.code === "device_offline" ? t("deviceInstall.offline") : body?.code === "busy" ? t("deviceInstall.busy") : formatApiError(body, `HTTP ${r.status}`));
            }
        } catch (e) {
            showError(e instanceof LongRequestLost ? t("api.cutNoResult") : e instanceof Error ? e.message : t("deviceInstall.carrier.failed", { error: "" }));
        } finally {
            setCarrierBusy(false);
        }
    }, [tunnelId, carrierBusy, answered, onCut, showSuccess, showError, t]);

    const resetRename = useCallback(() => {
        setReport(null);
        setSteps([]);
    }, []);

    return { view: current, error, surveying, survey, renaming, steps, report, rename, updateFiles, tidy, switchTransport, resetRename, reload: load, carrierBusy, updateCarrier };
}

export type DeviceInstallState = ReturnType<typeof useDeviceInstall>;
