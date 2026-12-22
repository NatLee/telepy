"use client";

/**
 * 通道頁的「在裝置上重新加入這條通道」。跟新加入不同：通道與安裝代號都已經在，裝置上做的是「換掉服務」，所以這裡沒有
 * 雷達、沒有建立金鑰那套步驟，而是「現在 → 之後」、一行指令，和「舊服務 / 新服務」兩條線（跟改名、更新檔案同一套圖）
 * 加上四個即時步驟（`StepRail`）。被拒的原因（金鑰不是這條通道的）寫在第二步底下：指令還能用。
 * "Rejoin this tunnel on its device" on the tunnel page. Unlike a new join, the tunnel and its install id exist and
 * what happens on the device is a service being replaced: no radar and no key-making steps, but "now → after", one
 * command, and the old / new service lanes (the same picture as a rename) with four live steps. A refusal (not this
 * tunnel's key) is shown under the second step; the command still works.
 */
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, Clock, Loader2, Play, RotateCcw, Server, ShieldCheck, Terminal } from "lucide-react";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { FlowLink, FlowNode, FlowPath, StateLine } from "@/components/flow/PathFlow";
import { StepRail } from "@/components/flow/StepRail";
import { FoldAway, CancelButton, CopyLine, Disclosure, Segmented } from "@/components/tunnels/CreateWizardSteps/parts";
import { useDeviceJoin } from "@/hooks/useDeviceJoin";
import { apiFetch, readJson } from "@/lib/api";
import type { DeviceInstallView } from "@/lib/deviceInstall";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { joinCommands, isContainer, type JoinKind } from "@/lib/joinScript";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import { REJOIN_STEPS, isKeyMismatch, rejoinProgress, runAvailability, runOver, runSettled, runStatus, type RejoinStep } from "@/lib/rejoin";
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

/** `windows`：裝置資訊說它是 Windows，預設給 PowerShell 的指令（視窗是否以系統管理員執行決定層級，不必選 sudo）；還沒讀到
 * 裝置資訊時也能自己切換。/ `windows`: the device facts say Windows, so the PowerShell command comes first (the window's
 * elevation decides the level); switchable, for a device whose facts were not read yet. */
export function RejoinPanel({ tunnelId, name, online, windows: windowsFacts = false }: { tunnelId: number; name: string; online: boolean; windows?: boolean }) {
    const { t } = useI18n();
    const join = useDeviceJoin({ rejoinTunnelId: tunnelId });
    const { ticket, expired, msLeft, form, actions } = join;
    const [view, setView] = useState<DeviceInstallView | null>(null);
    const [sudoChoice, setSudo] = useState<"sudo" | "user" | null>(null);
    const [kindChoice, setKind] = useState<JoinKind | null>(null);
    // 上次加入時是容器、或裝置是 OpenWrt，就先給那一種（伺服器說的）。/ Last joined as a container, or an OpenWrt router: that
    // kind first (the server says so).
    const surveyed = (view?.accounts ?? []).filter((a) => a.platform);
    const onWindows = windowsFacts || (surveyed.length > 0 && surveyed.every((a) => a.platform === "windows"));
    const kind = kindChoice ?? ticket?.service ?? (ticket?.openwrt ? "openwrt" : onWindows ? "windows" : "posix");
    const windows = kind === "windows";
    const openwrt = kind === "openwrt";
    const container = isContainer(kind);
    // 產生指令那一刻裝置上的服務：圖上的「舊服務」一直是它（盤點之後可能已經換了名字）。/ The service on the device when
    // the command was made: the "old service" lane keeps showing it (a later survey may already show the new name).
    const [oldName, setOldName] = useState<string | null>(null);
    // 「直接在裝置上執行」的確認視窗。/ The "run it on the device" confirmation.
    const [confirmRun, setConfirmRun] = useState(false);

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
        setKind(null);
        void actions.create();
    };
    const runNow = () => {
        setConfirmRun(false);
        setOldName(service?.name ?? (installId ? `telepy-${installId}` : name));
        void actions.runNow();
    };
    // 網頁看得出來不行的先說（離線、不是 Linux）；其他的規則（登入帳號、層級）伺服器判斷，被拒時說原因。
    // What the page can tell is said up front (offline, not Linux); the server decides the rest and says why it refused.
    // 裝置資訊說是 Windows（還沒盤點過也算）。/ The device facts say Windows (even before a survey).
    const runCan = runAvailability(online, view?.accounts ?? [], service?.kind === "container" || view?.switch?.blocker === "container", view?.switch?.blocker === "windows_sign_in" || !!view?.join?.facts.init?.startsWith("Run key"));

    const strip = (
        <div className="grid items-stretch gap-2 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
            <Side title={t("join.rejoin.now")}>
                {service ? (
                    <>
                        <p className="font-mono text-sm break-all">{service.name}</p>
                        {viewLevel && <p className="text-xs text-muted-foreground">{t(onWindows ? (viewLevel === "system" ? "join.rejoin.level.systemWindows" : "join.rejoin.level.userWindows") : viewLevel === "system" ? "join.rejoin.level.system" : "join.rejoin.level.user")}</p>}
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
                <div className="flex flex-wrap gap-2">
                    <Button type="button" onClick={create} disabled={form.creating || form.running}>
                        {form.creating ? <Loader2 className="animate-spin" /> : <RotateCcw />} {t("join.rejoin.create")}
                    </Button>
                    {/* 不必到裝置前：Telepy 透過這條通道自己在裝置上跑一次。/ No trip to the device: Telepy runs it there once,
                        through this tunnel. */}
                    <Button type="button" variant="outline" className="h-auto min-h-9 max-w-full whitespace-normal" onClick={() => setConfirmRun(true)} disabled={form.creating || form.running || runCan !== "ok"}>
                        {form.running ? <Loader2 className="animate-spin" /> : <Play />} {t("join.rejoin.run.button")}
                    </Button>
                </div>
                <p className="text-xs leading-relaxed text-muted-foreground">
                    {runCan === "offline" ? t("join.rejoin.run.offline") : runCan === "platform" ? t("join.rejoin.run.platform") : runCan === "container" ? t("join.rejoin.run.container") : runCan === "windowsSignIn" ? t("join.rejoin.run.windowsSignIn") : t("join.rejoin.run.hint")}
                </p>
                <ConfirmDialog
                    isOpen={confirmRun}
                    onClose={() => setConfirmRun(false)}
                    onConfirm={runNow}
                    title={t("join.rejoin.run.confirmTitle", { name })}
                    message={t("join.rejoin.run.confirmBody")}
                    confirmText={t("join.rejoin.run.confirm")}
                    isDestructive
                />
            </div>
        );
    }

    const p = rejoinProgress(ticket, online, expired);
    // Telepy 代跑的：沒有指令可貼、不能取消，多一行代跑的狀態。/ Run by Telepy: no command to paste, no cancel, and a
    // line with the run's state.
    const run = ticket.run ?? null;
    // 代跑的票不見了（電腦休眠到它過期）卻還沒收尾：結果不明，給回頭路，不讓面板一直轉。/ A run's ticket is gone (the
    // computer slept past its expiry) before it settled: the outcome is unknown; offer the way back instead of spinning.
    const runGone = !!run && expired && !runSettled(run);
    const status = run ? (runGone ? { key: "join.rejoin.run.code.timeout", tone: "warning" as const } : runStatus(run, ticket.phase)) : null;
    const waiting = ticket.phase === "waiting" && !expired && !run;
    // 代跑的還在收尾（Telepy 正從裝置收紀錄）就還沒結束：重設會丟掉紀錄。/ A run still being collected isn't finished:
    // a reset would lose its log.
    const finished = (ticket.phase === "verified" || ticket.phase === "failed" || expired) && (runSettled(run) || expired);
    const lastMinute = msLeft < 60_000;
    const commands = joinCommands(ticket.install_url, ticket.token, { sudo: container ? ticket.level === "system" : sudo === "sudo", transport: ticket.transport, kind });
    const command = windows ? (ticket.command_windows ?? "") : openwrt ? (ticket.command_openwrt ?? commands.pipe) : kind === "docker" ? (ticket.command_docker ?? "") : kind === "compose" ? (ticket.command_compose ?? "") : sudo === "sudo" ? ticket.command : ticket.command_no_sudo;
    const serviceName = oldName ?? service?.name ?? (installId ? `telepy-${installId}` : name);

    const oldText =
        p.old === "active" ? t("join.rejoin.lane.replacing") : p.old === "ok" ? t("deviceInstall.lane.carrying") : p.carrying === "new" ? t("join.rejoin.lane.replaced") : t("join.rejoin.lane.offline");
    // 代跑在註冊之前就失敗了：沒有新服務，也就沒有「換過」。/ A run that failed before registering: no new service, so
    // nothing was swapped.
    const failedEarly = !!run && runOver(run) && !ticket.tunnel_id;
    const swapping = ticket.phase === "registered" && !expired && run?.state !== "failed";
    const swapped = !failedEarly && (ticket.phase === "connected" || ticket.phase === "verified" || ticket.phase === "failed");
    const newText = p.fresh === "ok" ? t("deviceInstall.lane.carrying") : p.fresh === "active" ? t("deviceInstall.lane.starting") : swapped ? t("join.rejoin.lane.offline") : t("join.rejoin.lane.notYet");
    const linkLabel = p.carrying === "old" ? t("deviceInstall.flow.viaOld") : p.carrying === "new" ? t("deviceInstall.flow.viaNew") : t("join.rejoin.flow.waiting");
    const deviceUp = p.carrying !== "none";

    // 說明只給進行中那步：第 2 步不會停在進行中，第 4 步進行中時一定已經知道帳號。/ Only the step in progress has a hint:
    // step 2 is never in progress, and by step 4 the account is known.
    const stepHint = (id: RejoinStep): string | undefined => {
        if (id === "run") return run ? t("join.rejoin.run.stepHint") : t("join.rejoin.step.runHint");
        if (id === "swap") return t("join.rejoin.step.swapHint");
        if (id === "verify" && ticket.username) return t("join.rejoin.step.verifyHint", { user: ticket.username });
        return undefined;
    };
    const stepDetail = (id: RejoinStep): string | null => {
        if (id === "match" && p.refused) return isKeyMismatch(p.refused) ? t("join.rejoin.mismatch", { name }) : p.refused;
        if (id === "verify" && ticket.phase === "failed" && !failedEarly) return ticket.detail ?? null;
        return null;
    };

    return (
        <div className="space-y-5">
            {strip}

            <div>
            {/* 用掉的指令收起來，下面的圖跟著往上移，不是突然跳上去；代跑的沒有指令。/ The used command folds away and the picture
                below slides up instead of jumping; a run by Telepy has no command. */}
            {!run && (
                <FoldAway key={ticket.id} open={waiting}>
                <div className="mb-5 rounded-lg border border-border">
                    <div className="flex flex-wrap items-center gap-2 border-b border-border px-3 py-2">
                        <Segmented
                            value={kind}
                            onChange={setKind}
                            wrap
                            ariaLabel={t("join.osLabel")}
                            options={[
                                { value: "posix", label: t("join.osPosix") },
                                { value: "openwrt", label: "OpenWrt" },
                                { value: "docker", label: "Docker" },
                                { value: "compose", label: "Docker Compose" },
                                { value: "windows", label: t("join.osWindows") },
                            ]}
                        />
                        {kind === "posix" && (
                            <Segmented
                                value={sudo}
                                onChange={setSudo}
                                ariaLabel={t("join.sudoLabel")}
                                options={[
                                    { value: "sudo", label: t("join.withSudo") },
                                    { value: "user", label: t("join.withoutSudo") },
                                ]}
                            />
                        )}
                    </div>
                    <div className="space-y-2 p-3">
                        {windows && !ticket.command_windows ? <Callout tone="warning">{t("join.windowsOlderServer")}</Callout> : <CopyLine value={command} />}
                        {/* 沒有 curl 的機器；OpenWrt 的那行本來就是 wget。/ For machines without curl; OpenWrt's line is wget already. */}
                        {!windows && !openwrt && (
                            <Disclosure title={t("join.rejoin.noCurl")}>
                                <CopyLine value={commands.wget} />
                            </Disclosure>
                        )}
                        <p className="flex items-start gap-1.5 text-xs leading-relaxed text-warning">
                            <Terminal size={13} className="mt-0.5 shrink-0" aria-hidden />
                            <span>{t("join.rejoin.local")}</span>
                        </p>
                        <p className="text-xs leading-relaxed text-muted-foreground">
                            {windows ? t("join.rejoin.windows") : openwrt ? t("join.openwrtHint") : container ? t(kind === "compose" ? "join.composeHint" : "join.dockerHint") : level === "system" ? t("join.rejoin.system") : sudo === "sudo" && level === "user" ? t("join.rejoin.toSystem") : sudo === "sudo" ? t("join.withSudoHint") : t("join.withoutSudoHint")}
                        </p>
                    </div>
                </div>
                </FoldAway>
            )}

            {/* 主角：舊服務交棒給新服務。/ The centrepiece: the old service handing over to the new one. */}
            <FlowPath>
                <FlowNode brand compact title="Telepy" state="ok" />
                <FlowLink compact label={linkLabel} state={swapping ? "active" : deviceUp ? "ok" : "waiting"} />
                <FlowNode
                    icon={Server}
                    wide
                    title={name}
                    state={swapping ? "active" : deviceUp ? "ok" : "waiting"}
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
                                {/* 新服務的名稱看裝置選哪種服務（Linux `telepy-<id>.service`、Mac `com.telepy.tunnel.<id>`），網頁不猜。
                                    The new service's name depends on the kind the device picks; the page doesn't guess. */}
                                <span className="block text-xs text-muted-foreground">{t("join.rejoin.lane.newName")}</span>
                            </li>
                        </ul>
                    }
                />
            </FlowPath>
            </div>

            <StepRail
                across
                aria-label={t("join.rejoin.stepsLabel")}
                steps={REJOIN_STEPS.map((id) => ({
                    id,
                    state: p.steps[id],
                    title: t(`join.rejoin.step.${id}` as TranslationKey),
                    // 說明只給進行中那步；做完的不必再看，失敗的看原因。/ Only the step in progress gets its hint.
                    hint: p.steps[id] === "active" ? stepHint(id) : undefined,
                    problem: stepDetail(id),
                    // 「指令照樣能用」是貼指令時的話：代跑的不會再跑一次。/ "The command still works" is for a pasted command:
                    // a run is never run again.
                    next: id === "match" && p.refused && !run ? t("join.rejoin.refusedHint") : undefined,
                }))}
            />

            {status && run && (
                <div className="space-y-2">
                    <Callout tone={status.tone}>{t(status.key as TranslationKey, status.vars)}</Callout>
                    {runOver(run) && run.log_tail && (
                        <div className="space-y-1">
                            <p className="text-xs text-muted-foreground">{t("join.rejoin.run.logTitle")}</p>
                            <pre className="max-h-64 overflow-auto rounded-lg bg-muted px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap break-all">{run.log_tail}</pre>
                        </div>
                    )}
                    {(runOver(run) || runGone) && (
                        <Button type="button" variant="outline" className="h-auto min-h-9 max-w-full whitespace-normal" onClick={() => { actions.reset(); setSudo(null); create(); }}>
                            <Terminal /> {t("join.rejoin.run.paste")}
                        </Button>
                    )}
                </div>
            )}
            {ticket.phase === "verified" && <Callout tone="tip">{t("join.rejoin.done", { name, user: ticket.username ?? "" })}</Callout>}
            {/* 代跑的失敗由上面那一行說（含裝置上的紀錄），這句是貼指令時的。/ A run's failure is told by its own line
                above (with the device's log); this one is for a pasted command. */}
            {ticket.phase === "failed" && !run && <Callout tone="danger">{t("join.failedHint")}</Callout>}
            {expired && !run && ticket.phase !== "verified" && ticket.phase !== "failed" && <Callout tone="warning">{t("join.expired")}</Callout>}

            {waiting && form.error && <Callout tone="danger">{form.error}</Callout>}
            {/* 指令的去留是面板的最後一塊，不是另起的頁尾：警示色的一列，左邊紅底取消，旁邊還剩多久；最後一分鐘轉紅。
                The command's lifetime is the panel's last block, not a separate footer: an amber strip, solid red Cancel
                on the left, the time left beside it; red in the last minute. */}
            {waiting && (
                <div
                    className={cn(
                        "flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg px-3 py-2.5 ring-1 ring-inset",
                        lastMinute ? "bg-destructive/10 ring-destructive/30" : "bg-warning/10 ring-warning/30",
                    )}
                >
                    <CancelButton onClick={() => void actions.cancel()}>{t("join.cancel")}</CancelButton>
                    <span className="inline-flex min-w-0 items-center gap-2 text-sm font-medium text-foreground tabular-nums" role="timer">
                        <Clock size={16} className={cn("shrink-0", lastMinute ? "text-destructive" : "text-warning")} aria-hidden />
                        {t("join.expiresIn", { time: formatLeft(msLeft) })}
                    </span>
                </div>
            )}
            {finished && !(run && (runOver(run) || runGone)) && (
                <div className="flex flex-wrap gap-2">
                    <Button type="button" variant="outline" className="h-auto min-h-9 max-w-full whitespace-normal" onClick={() => { actions.reset(); setSudo(null); }}>
                        <RotateCcw /> {t("join.newCommand")}
                    </Button>
                </div>
            )}
        </div>
    );
}
