"use client";

/**
 * 刪除隧道。開始前：影響圖（誰失去什麼，DeleteImpactMap）+ 「Telepy 會做的六步」，選項就放在對應的那一步裡（移除服務、
 * 哪些金鑰、每個 MCP app 怎麼處理），關掉的步驟變成「略過」。按下刪除後，同一張六步清單即時亮起來（後端每一步都送
 * `TUNNEL-DELETE-PROGRESS`，等裝置斷線那步有倒數），上面換成 Telepy ─ 裝置的進度圖；做完每一步留下一行結果，
 * 裝置上找到的東西收在第一步的「細節」裡，要 root 的指令單獨列出來。
 * Delete a tunnel. Before: the impact map plus "the six steps Telepy will do", with each option inside the step it
 * belongs to (remove the service, which keys, each MCP app); a step that is off shows as skipped. After Delete the same
 * list lights up live (the backend pushes `TUNNEL-DELETE-PROGRESS`; the waits count down) under a Telepy ─ device
 * diagram; each finished step keeps one line of result, what was found on the device sits in step 1's details and the
 * commands that need root are listed on their own.
 */
import React from "react";
import { Bot, Check, ChevronDown, CircleHelp, FastForward, Loader2, Server, ShieldCheck, SquareTerminal, Trash2 } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Segmented } from "@/components/ui/segmented";
import { Switch } from "@/components/ui/switch";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { CopyButton } from "@/components/ui/CopyButton";
import { FlowLink, FlowNode, FlowPath } from "@/components/flow/PathFlow";
import { Elapsed, ProgressSteps, StepStateLine, type ProgressStep } from "@/components/flow/ProgressSteps";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";
import { grantLabel, isCliGrant } from "@/lib/cliSignIns";
import { cn } from "@/lib/utils";
import { activeNumber } from "@/lib/progressSteps";
import type { SpotState } from "@/lib/flow";
import type { StepState } from "@/lib/progressSteps";
import { deleteSteps, flowStates, onlyWatching, stepLine, verdictSoFar, waitingOnDevice, type DeleteStepView } from "@/lib/deleteTunnel";
import { useDeleteTunnel, type DeleteCheck, type DeleteCheckGrant, type DeleteOptions, type DeleteReport, type GrantChoice, type ServiceItem, type ServiceRemoval } from "@/hooks/useDeleteTunnel";
import { DeleteImpactMap } from "./DeleteImpactMap";

interface DeleteTunnelDialogProps {
    isOpen: boolean;
    tunnelId: number | null;
    name: string;
    onClose: () => void;
    /** 刪除成功(列表要重抓)。/ Deleted; the list should reload. */
    onDeleted: () => void;
}

export function DeleteTunnelDialog({ isOpen, tunnelId, name, onClose, onDeleted }: DeleteTunnelDialogProps) {
    const { t, tn } = useI18n();
    const d = useDeleteTunnel(tunnelId, isOpen, onDeleted);
    const { check, options, report, phase } = d;
    const strong = <strong>{name}</strong>;
    const running = phase === "running";
    // 做完之後，裝置連不連著看的是刪除當下（報告說的），不是開視窗時：中間連回來的裝置，服務就還在那邊跑，不能寫成
    // 「離線」或「已在裝置上解除安裝」。/ Once done, whether the device was connected is what the report says about the
    // moment of the delete, not what the check saw when the dialog opened: a device that came back in between still
    // runs its service, and must not read "offline" or "already uninstalled on the device".
    // 最後一步（看它會不會又來）開始時伺服器先說了一次報告：那幾秒裡就照它顯示，人不必等到最後才看得到要自己動手的事。
    // The server tells the report once as the last step (does it come back) begins: those seconds already show it, so
    // nobody has to stay to the end to see what is left to do by hand.
    const known = report ?? d.soFar;
    const seen = check && known ? { ...check, online: known.online ?? check.online } : check;
    const views = seen ? deleteSteps(seen.online, options.removeService, report?.steps ?? d.events, phase) : [];
    const current = activeNumber(views);
    // 通道已經刪掉、只是在看裝置會不會又來：不必陪到最後。/ The tunnel is gone and only its device is being watched: nobody
    // has to stay for that.
    const watching = running && onlyWatching(views);
    const close = () => {
        if (watching) d.leave();
        onClose();
    };
    // 還連著才有「再看一次」可選；斷線了，計畫已經換成離線的那一份，按一次就照它做。
    // Another look is a choice only while the device is connected; once it dropped, the plan on screen is the offline one
    // and one press follows it.
    const lookAgain = d.unseen !== null && !!check?.online && !running && !report;

    return (
        <Modal
            isOpen={isOpen}
            onClose={running && !watching ? () => {} : close}
            title={report || watching ? t("deleteTunnel.doneTitle") : running ? t("deleteTunnel.runningTitle", { name }) : t("tunnels.deleteTitle")}
            description={report ? tn("deleteTunnel.doneDescription", { name: strong }) : watching ? t("deleteTunnel.watchingDescription") : running ? t("deleteTunnel.runningDescription") : tn("deleteTunnel.description", { name: strong })}
            icon={report || watching ? <Check /> : <Trash2 />}
            tone={report || watching ? "default" : "danger"}
            size="4xl"
            isLoading={d.loading}
            footer={
                report ? (
                    <Button type="button" onClick={onClose}>
                        {t("common.close")}
                    </Button>
                ) : watching ? (
                    <Button type="button" onClick={close}>
                        {t("common.close")}
                    </Button>
                ) : (
                    <>
                        {running && d.startedAt && (
                            <span className="mr-auto self-center text-xs text-muted-foreground">
                                <Elapsed since={d.startedAt} />
                            </span>
                        )}
                        {running && (waitingOnDevice(views) || d.skipping) && (
                            // 裝置卡住時不必等滿：Telepy 這邊照樣刪乾淨。/ No need to wait out a stuck device: Telepy's part still runs.
                            <Button type="button" variant="outline" onClick={d.skipDevice} disabled={d.skipping} title={t("deleteTunnel.skipDeviceHint")}>
                                {d.skipping ? <Loader2 className="animate-spin" /> : <FastForward />}
                                {d.skipping ? t("deleteTunnel.skippingDevice") : t("deleteTunnel.skipDevice")}
                            </Button>
                        )}
                        <Button type="button" variant="outline" onClick={onClose} disabled={running}>
                            {t("common.cancel")}
                        </Button>
                        {lookAgain && (
                            <Button type="button" variant="outline" onClick={() => void d.submit(true)}>
                                <Trash2 />
                                {t("deleteTunnel.deleteAnyway")}
                            </Button>
                        )}
                        <Button type="button" variant="destructive" onClick={() => void d.submit()} disabled={!check || running}>
                            {running ? <Loader2 className="animate-spin" /> : <Trash2 />}
                            {running ? (current > 0 ? t("deleteTunnel.runningStep", { n: current, total: views.length }) : t("deleteTunnel.deleting")) : phase === "failed" || lookAgain ? t("deleteTunnel.retry") : t("deleteTunnel.confirm")}
                        </Button>
                    </>
                )
            }
        >
            {phase === "idle" && check && d.unseen && (
                <Callout ref={intoView} tone="warning" className="mb-4 scroll-mt-4" title={t("deleteTunnel.unseenTitle")} role="alert">
                    {lookAgain && <p>{t("deleteTunnel.unseenBody")}</p>}
                    {d.unseen.length > 0 && (
                        <ul className="mt-1.5 space-y-0.5 text-xs">
                            {d.unseen.map((a) => (
                                <li key={a.account} className="break-words">
                                    <code>{a.account}</code> {a.error}
                                </li>
                            ))}
                        </ul>
                    )}
                </Callout>
            )}
            {phase === "idle" && check && !d.checkError && d.planChanged && (
                <Callout tone="info" className="mb-4" role="status">
                    {t("deleteTunnel.planChanged")}
                </Callout>
            )}
            {d.checkError ? (
                <Callout tone="danger">{d.checkError}</Callout>
            ) : check ? (
                phase === "idle" ? (
                    <PlanView check={check} views={views} options={options} setOption={d.setOption} choiceFor={d.choiceFor} setGrantChoice={d.setGrantChoice} />
                ) : (
                    <RunView check={seen ?? check} views={views} report={known} tunnelId={tunnelId} />
                )
            ) : (
                <div className="min-h-40" aria-hidden />
            )}
            {running && d.cut !== null && (
                <Callout tone="info" className="mt-4" title={t("deleteTunnel.cutTitle")}>
                    {d.cut > 0 ? t("deleteTunnel.cutBody", { status: d.cut }) : t("deleteTunnel.cutBodyDropped")}
                </Callout>
            )}
            {!report && d.error && <Callout tone="danger" className="mt-4">{d.error}</Callout>}
        </Modal>
    );
}

/** 剛出現時捲到看得到的地方（按下刪除時可能已經捲到底）。/ Scrolled into view as it appears (Delete is pressed from the bottom). */
function intoView(el: HTMLElement | null) {
    el?.scrollIntoView({ block: "nearest" });
}

/** 步驟的名稱 + 這一行（計畫 / 原因 / 結果）。/ A step's title and its line. */
function useStepText(check: DeleteCheck) {
    const { t } = useI18n();
    const ctx = { keys: check.device_keys.length, lanHosts: check.lan_hosts, left: !check.online && !!check.left_at };
    return (v: DeleteStepView) => {
        const line = stepLine(v, ctx);
        return {
            title: t(`deleteTunnel.step.${v.id}` as TranslationKey),
            line: t(line.key, line.vars),
        };
    };
}

/** 一個小說明按鈕(點開是一段字)。/ A small help button that opens a paragraph. */
function Help({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <Popover>
            <PopoverTrigger asChild>
                <button type="button" className="grid size-5 place-items-center rounded-sm text-muted-foreground hover:bg-muted hover:text-foreground" aria-label={label} title={label}>
                    <CircleHelp size={14} aria-hidden />
                </button>
            </PopoverTrigger>
            <PopoverContent align="start" className="w-80 space-y-2 p-3 text-xs leading-relaxed text-muted-foreground">
                {children}
            </PopoverContent>
        </Popover>
    );
}

/** 步驟裡的一列開關:開關 + 名稱 + 小字。/ A switch row inside a step. */
function OptionRow({ checked, disabled, onChange, label, note }: { checked: boolean; disabled?: boolean; onChange: (v: boolean) => void; label: React.ReactNode; note?: React.ReactNode }) {
    return (
        <div className={cn("rounded-md border border-border bg-surface px-3 py-2", disabled && "opacity-60")}>
            <Switch size="sm" checked={checked} disabled={disabled} onCheckedChange={onChange}>
                <span className="text-sm text-foreground">{label}</span>
            </Switch>
            {note && <p className="mt-1 pl-11 text-xs leading-relaxed break-words text-muted-foreground">{note}</p>}
        </div>
    );
}

function PlanView({
    check,
    views,
    options,
    setOption,
    choiceFor,
    setGrantChoice,
}: {
    check: DeleteCheck;
    views: DeleteStepView[];
    options: DeleteOptions;
    setOption: <K extends keyof DeleteOptions>(key: K, value: DeleteOptions[K]) => void;
    choiceFor: (g: DeleteCheckGrant) => GrantChoice;
    setGrantChoice: (id: number, choice: GrantChoice) => void;
}) {
    const { t } = useI18n();
    const text = useStepText(check);
    const keyCount = check.device_keys.length;
    const keyNames = check.device_keys.map((k) => `${k.name ?? t("deleteTunnel.keyUnnamed")}${k.owner ? ` (${k.owner})` : ""}${k.in_list ? "" : ` · ${t("deleteTunnel.keyPendingRemoval")}`}${k.stranded_files?.length ? ` · ${t("deleteTunnel.keyStranded")}` : ""}`).join(", ");

    const steps: ProgressStep[] = views.map((v) => {
        const base = { id: v.id, state: v.state, ...text(v) };
        switch (v.id) {
            case "service":
                return {
                    ...base,
                    aside: (
                        <Help label={t("deleteTunnel.serviceHelp")}>
                            <p>{t("deleteTunnel.removeServiceHint")}</p>
                            <p>{t("deleteTunnel.removeServiceRoot")}</p>
                        </Help>
                    ),
                    control: (
                        <Switch size="sm" checked={check.online && options.removeService} disabled={!check.online} onCheckedChange={(on) => setOption("removeService", on)} aria-label={t("deleteTunnel.removeService")} />
                    ),
                };
            case "keys":
                return {
                    ...base,
                    children: (
                        <div className="space-y-1.5">
                            {keyCount > 0 ? (
                                <OptionRow
                                    checked={check.online && options.removeDeviceKeys}
                                    disabled={!check.online}
                                    onChange={(on) => setOption("removeDeviceKeys", on)}
                                    label={t("deleteTunnel.removeKeys", { count: keyCount })}
                                    note={keyNames}
                                />
                            ) : (
                                <p className="text-xs text-muted-foreground">{t("deleteTunnel.noKeys")}</p>
                            )}
                            {check.accounts.length > 0 && check.online && (
                                <p className="flex items-center gap-1.5 px-1 text-xs text-muted-foreground">
                                    <ShieldCheck size={13} aria-hidden />
                                    {t("deleteTunnel.ownKeyRemoved")}
                                </p>
                            )}
                        </div>
                    ),
                };
            case "telepy":
                return check.grants.length > 0 ? { ...base, children: <AppChoices grants={check.grants} choiceFor={choiceFor} setGrantChoice={setGrantChoice} /> } : base;
            default:
                return base;
        }
    });

    return (
        <div className="space-y-6">
            <DeleteImpactMap check={check} options={options} choiceFor={choiceFor} />
            <section className="space-y-2">
                <h3 className="text-sm text-foreground">{t("deleteTunnel.planTitle")}</h3>
                <ProgressSteps steps={steps} planning aria-label={t("deleteTunnel.planTitle")} />
            </section>
        </div>
    );
}

/** 「從 Telepy 刪除」那一步裡每個 MCP app 與 CLI 登入的選擇，分兩份清單。/ Each MCP app's and CLI sign-in's choice, inside the step that deletes it from Telepy, in a list each. */
function AppChoices({ grants, choiceFor, setGrantChoice }: { grants: DeleteCheckGrant[]; choiceFor: (g: DeleteCheckGrant) => GrantChoice; setGrantChoice: (id: number, choice: GrantChoice) => void }) {
    const { t } = useI18n();
    // 只限這條的「撤銷 / 留著」,涵蓋多條的「只拿掉這條 / 整個撤銷」；CLI 登入的撤銷就是登出。/ Single-tunnel apps revoke /
    // keep; multi-tunnel drop this / revoke. Revoking a CLI sign-in is signing it out.
    const grantOptions = (g: DeleteCheckGrant) =>
        g.coverage === "only"
            ? [
                  { value: "revoke" as const, label: t(isCliGrant(g) ? "cliSignIns.signOut" : "deleteTunnel.choiceRevoke") },
                  { value: "keep" as const, label: t("deleteTunnel.choiceKeepEmpty") },
              ]
            : [
                  { value: "keep" as const, label: g.coverage === "shared" ? t("deleteTunnel.choiceDropThis") : t("deleteTunnel.choiceKeepOthers") },
                  { value: "revoke" as const, label: t(isCliGrant(g) ? "cliSignIns.signOut" : "deleteTunnel.choiceRevokeApp") },
              ];
    const coverageText = (g: DeleteCheckGrant) =>
        g.coverage === "only" ? t("deleteTunnel.coverOnly") : g.coverage === "shared" ? t("deleteTunnel.coverShared", { count: g.other_tunnels }) : t("deleteTunnel.coverAll");
    const list = (title: string, icon: React.ReactNode, rows: DeleteCheckGrant[]) =>
        rows.length > 0 && (
            <div className="space-y-1.5">
                <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    {icon}
                    {title}
                </p>
                <ul className="divide-y divide-border rounded-md border border-border bg-surface">
                    {rows.map((g) => {
                        const name = grantLabel(t, g, grants);
                        return (
                            <li key={g.id} className="flex flex-col gap-2 px-3 py-2 sm:flex-row sm:items-center sm:justify-between">
                                <span className="min-w-0">
                                    <span className="block break-words text-sm text-foreground">{g.mine ? name : t("deleteTunnel.grantOf", { app: name, user: g.user.username })}</span>
                                    <span className="block text-xs text-muted-foreground">{coverageText(g)}</span>
                                </span>
                                {g.can_revoke ? (
                                    <Segmented size="sm" wrap className="self-start sm:shrink-0" options={grantOptions(g)} value={choiceFor(g)} onChange={(v) => setGrantChoice(g.id, v)} aria-label={t("deleteTunnel.choiceFor", { app: name })} />
                                ) : (
                                    <span className="text-xs text-muted-foreground sm:max-w-56 sm:text-right">{t(isCliGrant(g) ? "deleteTunnel.choiceNotYoursCli" : "deleteTunnel.choiceNotYours", { user: g.user.username })}</span>
                                )}
                            </li>
                        );
                    })}
                </ul>
            </div>
        );
    return (
        <div className="space-y-3">
            {list(t("deleteTunnel.mcpTitle"), <Bot size={13} aria-hidden />, grants.filter((g) => !isCliGrant(g)))}
            {list(t("cliSignIns.title"), <SquareTerminal size={13} aria-hidden />, grants.filter(isCliGrant))}
        </div>
    );
}

const SPOT: Record<StepState, SpotState> = { waiting: "waiting", skipped: "waiting", active: "active", done: "ok", warn: "ok", failed: "failed" };

/** 刪除進行中 / 做完的圖:Telepy ─ 隧道 ─ 裝置(裡面:跑隧道的服務、authorized_keys)。/ The live diagram. */
function DeleteFlow({ check, views }: { check: DeleteCheck; views: DeleteStepView[] }) {
    const { t } = useI18n();
    const f = flowStates(views);
    const deviceState: SpotState = f.service === "failed" || f.keys === "failed" ? "failed" : f.service === "active" || f.keys === "active" ? "active" : f.link === "done" ? "ok" : "waiting";
    // 裝置說過它那邊的服務已經移除：圖上不寫「留著」，也不只是「離線」。/ The device said its service was removed
    // there: the diagram does not say "stays", nor merely "offline".
    const left = !check.online && !!check.left_at;
    // 服務那格的「失敗」有兩種：停了又連回來，或是根本沒看成。/ The service's "failed" is one of two: it came back after it
    // was stopped, or the look itself failed.
    const cameBack = views.some((v) => v.id === "watch" && v.state === "failed");
    const part = (state: StepState, prefix: "service" | "keys") => (prefix === "service" && state === "failed" && !cameBack ? t("deleteTunnel.flow.service.unseen") : left && prefix === "service" && state === "skipped" ? t("deleteTunnel.outAlreadyRemoved") : t(`deleteTunnel.flow.${prefix}.${state}` as TranslationKey));
    return (
        <FlowPath>
            <FlowNode brand title="Telepy" sub={t("deleteTunnel.flow.telepySub")} state={SPOT[f.telepy]} stateText={t(`deleteTunnel.flow.telepy.${f.telepy}` as TranslationKey)} />
            <FlowLink label={f.link === "done" ? t("deleteTunnel.flow.linkCut") : t("deleteTunnel.flow.link", { port: check.tunnel.reverse_port })} state={f.link === "done" ? "waiting" : f.link === "active" ? "active" : "ok"} />
            <FlowNode
                icon={Server}
                wide
                title={check.tunnel.name}
                state={deviceState}
                stateText={f.link === "done" ? t(check.online ? "deleteTunnel.flow.deviceDone" : "deleteTunnel.flow.deviceRefused") : check.online ? undefined : left ? t("tunnels.removed") : t("deleteTunnel.mapOffline")}
                control={
                    <ul className="space-y-1.5">
                        <li className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-surface px-2.5 py-1.5">
                            <span className="text-xs text-muted-foreground">{t("deleteTunnel.mapService")}</span>
                            <StepStateLine state={f.service} text={part(f.service, "service")} />
                        </li>
                        <li className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-surface px-2.5 py-1.5">
                            <span className="font-mono text-xs text-muted-foreground">authorized_keys</span>
                            <StepStateLine state={f.keys} text={part(f.keys, "keys")} />
                        </li>
                    </ul>
                }
            />
        </FlowPath>
    );
}

function RunView({ check, views, report, tunnelId }: { check: DeleteCheck; views: DeleteStepView[]; report: DeleteReport | null; tunnelId: number | null }) {
    const { t, tn } = useI18n();
    const text = useStepText(check);
    const script = <code>{check.uninstall_script ?? `~/.ssh/telepy-uninstall-${tunnelId ?? ""}.sh`}</code>;
    // 還在看裝置時只有已經確定的結論（`verdictSoFar`）。/ While the device is still watched, only the verdict that is certain.
    const verdict = report ? verdictSoFar(views, { left: !check.online && !!check.left_at, keys: check.device_keys.length }) : null;
    const service = report?.service ?? null;
    const roots = service ? service.accounts.flatMap((a) => a.items.filter((i) => i.kind === "needs_root").map((i) => ({ account: a.account, detail: i.detail }))) : [];
    const failedAccounts = report?.accounts.filter((a) => a.error) ?? [];

    const steps: ProgressStep[] = views.map((v) => {
        const base: ProgressStep = { id: v.id, state: v.state, event: v.event, ...text(v) };
        if (v.id === "service" && service && v.state !== "active" && v.state !== "waiting") return { ...base, children: <ServiceDetails service={service} /> };
        if (v.id === "keys" && failedAccounts.length > 0)
            return {
                ...base,
                children: (
                    <ul className="space-y-1">
                        {failedAccounts.map((a) => (
                            <li key={a.account} className="text-xs">
                                <span className="text-foreground">{tn("deleteTunnel.doneAccountFailed", { account: <code>{a.account}</code> })}</span>
                                <span className="block break-words text-muted-foreground">{a.error}</span>
                            </li>
                        ))}
                    </ul>
                ),
            };
        return base;
    });

    return (
        <div className="space-y-5">
            <DeleteFlow check={check} views={views} />
            {verdict && <Callout tone={verdict.tone}>{tn(verdict.key, { script, ...verdict.vars })}</Callout>}
            <ProgressSteps steps={steps} aria-label={t("deleteTunnel.planTitle")} />
            {roots.length > 0 && (
                <Callout ref={intoView} tone="warning" className="scroll-mt-4" title={t("deleteTunnel.svcNeedsRoot")}>
                    <ul className="mt-1 space-y-1.5">
                        {roots.map((r, i) => (
                            <li key={i} className="flex items-start gap-2">
                                <code className="min-w-0 flex-1 break-all text-xs">{r.detail}</code>
                                <CopyButton value={r.detail} />
                            </li>
                        ))}
                    </ul>
                </Callout>
            )}
        </div>
    );
}

/** 腳本回報的 `what` → 顯示名稱;沒對應的照原樣。/ Display names for the script's `what`. */
const SERVICE_WHAT: Record<string, TranslationKey> = {
    systemd: "deleteTunnel.svc.systemd",
    "systemd-user": "deleteTunnel.svc.systemdUser",
    launchd: "deleteTunnel.svc.launchd",
    cron: "deleteTunnel.svc.cron",
    loop: "deleteTunnel.svc.loop",
    process: "deleteTunnel.svc.process",
    script: "deleteTunnel.svc.script",
    docker: "deleteTunnel.svc.docker",
    task: "deleteTunnel.svc.task",
    service: "deleteTunnel.svc.service",
    "run-key": "deleteTunnel.svc.runKey",
    startup: "deleteTunnel.svc.startup",
    join: "deleteTunnel.svc.join",
    file: "deleteTunnel.svc.file",
    unit: "deleteTunnel.svc.unit",
    key: "deleteTunnel.svc.key",
    log: "deleteTunnel.svc.log",
    stop: "deleteTunnel.svc.stop",
    journal: "deleteTunnel.svc.journal",
};

/** 細節只列這幾種(要 root 的另外列在下面)。/ The kinds listed in the details (needs-root ones are listed below the steps). */
const SERVICE_KINDS: { kind: string; label: TranslationKey; state: StepState }[] = [
    { kind: "found", label: "deleteTunnel.svcFound", state: "waiting" },
    { kind: "removed", label: "deleteTunnel.svcRemoved", state: "done" },
    { kind: "scheduled", label: "deleteTunnel.svcScheduled", state: "done" },
    { kind: "failed", label: "deleteTunnel.svcFailed", state: "failed" },
    { kind: "kept", label: "deleteTunnel.svcKept", state: "skipped" },
    { kind: "note", label: "deleteTunnel.svcNote", state: "skipped" },
];

/** 第一步的細節:每個帳號找到、刪掉、留著的東西(收起來)。/ Step 1's details per account, folded. */
function ServiceDetails({ service }: { service: ServiceRemoval }) {
    const { t } = useI18n();
    const what = (i: ServiceItem) => (SERVICE_WHAT[i.what] ? t(SERVICE_WHAT[i.what]) : i.what);
    return (
        <details className="group rounded-md border border-border bg-surface">
            <summary className="flex cursor-pointer list-none items-center gap-1.5 px-3 py-1.5 text-xs text-muted-foreground hover:text-foreground">
                <ChevronDown size={13} className="transition-transform group-open:rotate-180" aria-hidden />
                {t("deleteTunnel.serviceDetails")}
            </summary>
            <div className="space-y-2 border-t border-border px-3 py-2">
                {service.accounts.map((a) => {
                    const shown = SERVICE_KINDS.map((k) => ({ ...k, items: a.items.filter((i) => i.kind === k.kind) })).filter((k) => k.items.length > 0);
                    return (
                        <div key={a.account} className="space-y-1">
                            <p className="flex items-center gap-2 text-xs">
                                <code className="text-foreground">{a.account}</code>
                                {a.os && <span className="text-muted-foreground">{a.os}</span>}
                            </p>
                            {a.error && <p className="text-xs text-destructive">{a.error}</p>}
                            {!a.error && shown.length === 0 && <p className="text-xs text-muted-foreground">{t("deleteTunnel.svcNothingHere")}</p>}
                            {shown.map((k) => (
                                <div key={k.kind}>
                                    <StepStateLine state={k.state} text={t(k.label)} />
                                    <ul className="mt-0.5 space-y-0.5 pl-4">
                                        {k.items.map((i, n) => (
                                            <li key={n} className="flex items-start gap-2 text-xs">
                                                <span className="shrink-0 text-foreground">{what(i)}</span>
                                                <span className="min-w-0 flex-1 break-all font-mono leading-5 text-muted-foreground line-clamp-2" title={i.detail}>{i.detail}</span>
                                            </li>
                                        ))}
                                    </ul>
                                </div>
                            ))}
                        </div>
                    );
                })}
            </div>
        </details>
    );
}
