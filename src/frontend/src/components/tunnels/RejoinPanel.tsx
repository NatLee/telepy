"use client";

/**
 * 通道頁的「在裝置上重新加入這條通道」。跟新加入不同：通道與安裝代號都已經在，裝置上做的是「換掉服務」，所以這裡沒有
 * 雷達、沒有建立金鑰那套步驟，而是「現在 → 之後」、一行指令，和「舊服務 / 新服務」兩條線（跟改名、更新檔案同一套圖）
 * 加上四個即時步驟。被拒的原因（金鑰不是這條通道的）寫在第二步底下：指令還能用。
 * "Rejoin this tunnel on its device" on the tunnel page. Unlike a new join, the tunnel and its install id exist and
 * what happens on the device is a service being replaced: no radar and no key-making steps, but "now → after", one
 * command, and the old / new service lanes (the same picture as a rename) with four live steps. A refusal (not this
 * tunnel's key) is shown under the second step; the command still works.
 */
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, Clock, Loader2, RotateCcw, Server, ShieldCheck, Terminal, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { FlowLink, FlowNode, FlowPath, StateLine } from "@/components/flow/PathFlow";
import { CopyLine, Disclosure, Segmented } from "@/components/tunnels/CreateWizardSteps/parts";
import { useDeviceJoin } from "@/hooks/useDeviceJoin";
import { apiFetch, readJson } from "@/lib/api";
import type { DeviceInstallView } from "@/lib/deviceInstall";
import { useI18n } from "@/lib/i18n";
import { joinCommands } from "@/lib/joinScript";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import { REJOIN_STEPS, isKeyMismatch, rejoinProgress, type RejoinStep } from "@/lib/rejoin";
import type { TranslationKey } from "@/locales/en";

function formatLeft(ms: number): string {
    const s = Math.ceil(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** 「現在 / 之後」的一邊。/ One side of "now / after". */
function Side({ title, children }: { title: string; children: React.ReactNode }) {
    return (
        <div className="min-w-0 rounded-lg border border-border bg-surface px-3 py-2.5">
            <p className="text-xs text-muted-foreground">{title}</p>
            <div className="mt-1 space-y-0.5">{children}</div>
        </div>
    );
}

export function RejoinPanel({ tunnelId, name, online }: { tunnelId: number; name: string; online: boolean }) {
    const { t } = useI18n();
    const join = useDeviceJoin({ rejoinTunnelId: tunnelId });
    const { ticket, expired, msLeft, form, actions } = join;
    const [view, setView] = useState<DeviceInstallView | null>(null);
    const [sudoChoice, setSudo] = useState<"sudo" | "user" | null>(null);
    // 產生指令那一刻裝置上的服務：圖上的「舊服務」一直是它（盤點之後可能已經換了名字）。/ The service on the device when
    // the command was made: the "old service" lane keeps showing it (a later survey may already show the new name).
    const [oldName, setOldName] = useState<string | null>(null);

    // 裝置上的安裝：打開時讀，盤點 / 改名 / 重新加入之後（`DEVICE-INSTALL-UPDATED`）再讀。/ Read on open and again after
    // a survey, a rename or a rejoin.
    // 只收最後一次讀取的回應（先送的晚到時不能蓋掉新的）。/ Only the latest read's answer counts.
    const seq = useRef(0);
    const load = useCallback(() => {
        const mine = ++seq.current;
        apiFetch(`/api/reverse/server/${tunnelId}/device-install`)
            .then((r) => (r.ok ? readJson<DeviceInstallView>(r) : null))
            .then((v) => { if (v && mine === seq.current) setView(v); })
            .catch(() => undefined);
    }, [tunnelId]);
    useEffect(() => load(), [load]);
    const handlers = useMemo(
        () => ({
            [NOTIFICATION_ACTIONS.DEVICE_INSTALL_UPDATED]: (msg: NotificationPayload) => {
                if (msg.tunnel_id === tunnelId) load();
            },
        }),
        [tunnelId, load]
    );
    useNotificationHandlers(handlers);

    // 這個安裝自己的服務（多出來的那份不算；有私人名稱的優先）。/ This install's own service: an extra copy is not it,
    // the one under the private name comes first.
    const services = (view?.parts ?? []).filter((p) => (p.kind === "service" || p.kind === "container") && !p.extra);
    const service = services.find((p) => p.private) ?? services[0];
    // 摘要跟著最新的盤點；指令的預設與說明照產生指令時的層級。/ The summary follows the latest survey; the command's
    // default and note follow the level at the time it was made.
    const viewLevel = view?.level ?? null;
    const level = ticket?.level ?? viewLevel;
    const sudo = sudoChoice ?? (level === "user" ? "user" : "sudo");
    const installId = view?.install_id;

    const create = () => {
        setOldName(service?.name ?? (installId ? `telepy-${installId}` : name));
        setSudo(null);
        void actions.create();
    };

    const strip = (
        <div className="grid items-stretch gap-2 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
            <Side title={t("join.rejoin.now")}>
                {service ? (
                    <>
                        <p className="font-mono text-sm break-all">{service.name}</p>
                        {viewLevel && <p className="text-xs text-muted-foreground">{t(viewLevel === "system" ? "join.rejoin.level.system" : "join.rejoin.level.user")}</p>}
                    </>
                ) : (
                    <p className="text-sm text-muted-foreground">{t("join.rejoin.unknown")}</p>
                )}
            </Side>
            <ArrowRight size={16} className="hidden self-center text-muted-foreground sm:block" aria-hidden />
            <Side title={t("join.rejoin.after")}>
                <p className="text-sm">{installId ? t("join.rejoin.afterId", { id: installId }) : t("join.rejoin.afterSame")}</p>
                <p className="text-xs text-muted-foreground">{t("join.rejoin.afterBody")}</p>
            </Side>
        </div>
    );

    if (!ticket) {
        return (
            <div className="space-y-4">
                {strip}
                <p className="flex items-start gap-2 text-sm text-muted-foreground">
                    <ShieldCheck size={15} className="mt-0.5 shrink-0 text-primary" aria-hidden />
                    <span>{t("join.rejoin.onlyThis", { name })}</span>
                </p>
                {form.error && <Callout tone="danger">{form.error}</Callout>}
                <div>
                    <Button type="button" onClick={create} disabled={form.creating}>
                        {form.creating ? <Loader2 className="animate-spin" /> : <RotateCcw />} {t("join.rejoin.create")}
                    </Button>
                </div>
            </div>
        );
    }

    const p = rejoinProgress(ticket, online, expired);
    const waiting = ticket.phase === "waiting" && !expired;
    const finished = ticket.phase === "verified" || ticket.phase === "failed" || expired;
    const command = sudo === "sudo" ? ticket.command : ticket.command_no_sudo;
    const wget = joinCommands(ticket.install_url, ticket.token, { sudo: sudo === "sudo", transport: ticket.transport }).wget;
    const serviceName = oldName ?? service?.name ?? (installId ? `telepy-${installId}` : name);

    const oldText =
        p.old === "active" ? t("join.rejoin.lane.replacing") : p.old === "ok" ? t("deviceInstall.lane.carrying") : p.carrying === "new" ? t("join.rejoin.lane.replaced") : t("join.rejoin.lane.offline");
    const swapped = ticket.phase === "connected" || ticket.phase === "verified" || ticket.phase === "failed";
    const newText = p.fresh === "ok" ? t("deviceInstall.lane.carrying") : p.fresh === "active" ? t("deviceInstall.lane.starting") : swapped ? t("join.rejoin.lane.offline") : t("join.rejoin.lane.notYet");
    const linkLabel = p.carrying === "old" ? t("deviceInstall.flow.viaOld") : p.carrying === "new" ? t("deviceInstall.flow.viaNew") : t("join.rejoin.flow.waiting");
    const deviceUp = p.carrying !== "none";

    const stepHint = (id: RejoinStep): string => {
        if (id === "match") return t("join.rejoin.step.matchHint", { name });
        if (id === "verify") return ticket.username ? t("join.rejoin.step.verifyHint", { user: ticket.username }) : t("join.rejoin.step.verifyHintAny");
        return t(`join.rejoin.step.${id}Hint` as TranslationKey);
    };
    const stepDetail = (id: RejoinStep): string | null => {
        if (id === "match" && p.refused) return isKeyMismatch(p.refused) ? t("join.rejoin.mismatch", { name }) : p.refused;
        if (id === "verify" && ticket.phase === "failed") return ticket.detail ?? null;
        return null;
    };

    return (
        <div className="space-y-5">
            {strip}

            {waiting && (
                <div className="rounded-lg border border-border">
                    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-3 py-2">
                        <Segmented
                            value={sudo}
                            onChange={setSudo}
                            ariaLabel={t("join.sudoLabel")}
                            options={[
                                { value: "sudo", label: t("join.withSudo") },
                                { value: "user", label: t("join.withoutSudo") },
                            ]}
                        />
                        <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground tabular-nums">
                            <Clock size={13} aria-hidden /> {t("join.expiresIn", { time: formatLeft(msLeft) })}
                        </span>
                    </div>
                    <div className="space-y-2 p-3">
                        <CopyLine value={command} />
                        {/* 沒有 curl 的機器（OpenWrt 預設只有 wget / uclient-fetch）。/ For machines without curl (stock OpenWrt). */}
                        <Disclosure title={t("join.rejoin.noCurl")}>
                            <CopyLine value={wget} />
                        </Disclosure>
                        <p className="flex items-start gap-1.5 text-xs leading-relaxed text-warning">
                            <Terminal size={13} className="mt-0.5 shrink-0" aria-hidden />
                            <span>{t("join.rejoin.local")}</span>
                        </p>
                        <p className="text-xs leading-relaxed text-muted-foreground">
                            {level === "system" ? t("join.rejoin.system") : sudo === "sudo" && level === "user" ? t("join.rejoin.toSystem") : sudo === "sudo" ? t("join.withSudoHint") : t("join.withoutSudoHint")}
                        </p>
                    </div>
                </div>
            )}

            {/* 主角：舊服務交棒給新服務。/ The centrepiece: the old service handing over to the new one. */}
            <FlowPath>
                <FlowNode brand compact title="Telepy" sub={t("join.rejoin.flow.telepy")} state="ok" />
                <FlowLink compact label={linkLabel} state={ticket.phase === "registered" && !expired ? "active" : deviceUp ? "ok" : "waiting"} />
                <FlowNode
                    icon={Server}
                    wide
                    title={name}
                    state={ticket.phase === "registered" && !expired ? "active" : deviceUp ? "ok" : "waiting"}
                    stateText={deviceUp ? t("deviceInstall.flow.online") : t("join.rejoin.lane.offline")}
                    control={
                        <ul className="space-y-2">
                            <li className="rounded-lg border border-border bg-surface px-2.5 py-2">
                                <span className="flex flex-wrap items-center justify-between gap-2">
                                    <span className="text-xs text-muted-foreground">{t("deviceInstall.flow.old")}</span>
                                    <StateLine state={p.old} text={oldText} />
                                </span>
                                <span className="block font-mono text-xs break-all">{serviceName}</span>
                            </li>
                            <li className="rounded-lg border border-border bg-surface px-2.5 py-2">
                                <span className="flex flex-wrap items-center justify-between gap-2">
                                    <span className="text-xs text-muted-foreground">{t("deviceInstall.flow.new")}</span>
                                    <StateLine state={p.fresh} text={newText} />
                                </span>
                                <span className="block text-xs text-muted-foreground">{t("join.rejoin.lane.newName")}</span>
                            </li>
                        </ul>
                    }
                />
            </FlowPath>

            <ol className="space-y-1.5" aria-live="polite">
                {REJOIN_STEPS.map((id, i) => {
                    const detail = stepDetail(id);
                    return (
                        <li key={id} className="flex min-w-0 items-start gap-2.5">
                            <span className="mt-0.5 grid size-5 shrink-0 place-items-center rounded-sm bg-muted text-xs text-muted-foreground tabular-nums">{i + 1}</span>
                            <span className="min-w-0 flex-1">
                                <span className="flex flex-wrap items-center justify-between gap-x-2">
                                    <span className="text-sm">{id === "match" ? t("join.rejoin.step.match", { name }) : t(`join.rejoin.step.${id}` as TranslationKey)}</span>
                                    <StateLine state={p.steps[id]} text={p.steps[id] === "ok" ? t("deviceInstall.stepDone") : undefined} />
                                </span>
                                <span className="block text-xs leading-snug text-muted-foreground">{stepHint(id)}</span>
                                {detail && (
                                    <span className="mt-0.5 flex items-start gap-1 text-xs break-words text-destructive">
                                        <TriangleAlert size={12} className="mt-0.5 shrink-0" aria-hidden /> {detail}
                                    </span>
                                )}
                                {id === "match" && p.refused && <span className="block text-xs text-muted-foreground">{t("join.rejoin.refusedHint")}</span>}
                            </span>
                        </li>
                    );
                })}
            </ol>

            {ticket.phase === "verified" && <Callout tone="tip">{t("join.rejoin.done", { name, user: ticket.username ?? "" })}</Callout>}
            {ticket.phase === "failed" && <Callout tone="danger">{t("join.failedHint")}</Callout>}
            {expired && ticket.phase !== "verified" && ticket.phase !== "failed" && <Callout tone="warning">{t("join.expired")}</Callout>}

            <div className="flex flex-wrap gap-2">
                {waiting && (
                    <Button type="button" variant="ghost" onClick={() => void actions.cancel()}>
                        {t("join.cancel")}
                    </Button>
                )}
                {finished && (
                    <Button type="button" variant="outline" onClick={() => { actions.reset(); setSudo(null); }}>
                        <RotateCcw /> {t("join.newCommand")}
                    </Button>
                )}
            </div>
        </div>
    );
}
