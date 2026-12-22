"use client";

/**
 * 一行指令加入裝置（#14）：選通道在哪裡執行、名稱與金鑰清單 → 拿到那一種裝置的指令貼上 → 看著它註冊、連線、讓 Telepy 登入
 * 一次。三塊由建立頁排：表單（`JoinForm`）、還沒用掉的指令（`JoinCommandCard`）、進度（`JoinProgress`）。
 * One-command device join: pick where the tunnel runs, a name and the key list, paste that kind of device's command, then
 * watch it register, connect and let Telepy log in once. Three blocks the create page lays out: the form, the command
 * while it is unused, and the progress.
 */
import React, { useState } from "react";
import Link from "next/link";
import { ArrowLeftRight, Check, CheckCircle2, Circle, Clock, ExternalLink, KeyRound, Lightbulb, Loader2, Lock, MonitorSmartphone, RotateCcw, ScrollText, ShieldCheck, Terminal, XCircle, type LucideIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Chip } from "@/components/ui/section";
import { Input } from "@/components/ui/input";
import { TunnelNameHelp } from "@/components/tunnels/TunnelNameHelp";
import { JoinScriptFlow } from "@/components/tunnels/JoinScriptFlow";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { kindOf, usesSudo, type JoinChoice } from "@/lib/joinDevice";
import { compatNoServerAlive, factChips, isContainer, joinCommands, kindOfFacts, scriptProgress, windowsCommand, type JoinKind } from "@/lib/joinScript";
import { getTerminalPageUrl } from "@/lib/tunnelUrls";
import type { DeviceJoin, JoinPhase } from "@/hooks/useDeviceJoin";
import type { TranslationKey } from "@/locales/en";
import { CancelButton, CommandBox, CopyLine, Disclosure, FoldAway, StepFooter, StepHeading } from "./CreateWizardSteps/parts";
import { PLATFORM_NAME, PlatformIcon } from "@/components/tunnels/DevicePlatform";
import { CHOICE, JoinDevicePicker } from "@/components/tunnels/JoinDevicePicker";
import { DialInRadar, type RadarState } from "@/components/tunnels/DialIn";
import { TransportVisibility } from "@/components/tunnels/TransportVisibility";

const ORDER: JoinPhase[] = ["waiting", "registered", "connected", "verified"];

function formatLeft(ms: number): string {
    const s = Math.ceil(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** 圖示說的狀態，念給螢幕閱讀器聽。/ The state the icon shows, for screen readers. */
const ROW_STATE: Record<"done" | "active" | "todo" | "failed", TranslationKey> = {
    done: "join.row.done",
    active: "join.row.active",
    todo: "join.row.todo",
    failed: "join.row.failed",
};

/** 進度列的一行：完成 / 進行中 / 尚未 / 失敗。/ One progress row. */
function ProgressRow({ state, title, detail }: { state: "done" | "active" | "todo" | "failed"; title: string; detail?: React.ReactNode }) {
    const { t } = useI18n();
    const Icon = state === "done" ? CheckCircle2 : state === "failed" ? XCircle : state === "active" ? Loader2 : Circle;
    return (
        <li className="flex gap-3">
            <Icon
                size={18}
                className={cn(
                    "mt-0.5 shrink-0",
                    state === "done" && "text-success",
                    state === "failed" && "text-destructive",
                    state === "active" && "animate-spin text-primary",
                    state === "todo" && "text-muted-foreground/40"
                )}
                aria-hidden
            />
            <div className="min-w-0">
                <p className={cn("text-sm", state === "todo" ? "text-muted-foreground" : "text-foreground")}>
                    <span className="sr-only">{t(ROW_STATE[state])}</span>
                    {title}
                </p>
                {detail && <p className="mt-0.5 break-words text-xs leading-relaxed text-muted-foreground">{detail}</p>}
            </div>
        </li>
    );
}

/** 產生指令前的表單：在哪裡執行 → 名稱與金鑰 → 產生。/ The form before the command: where it runs, then the name and keys. */
export function JoinForm({ join, choice, onChoice }: { join: DeviceJoin; choice: JoinChoice; onChoice: (c: JoinChoice) => void }) {
    const { t } = useI18n();
    const { form, actions } = join;
    return (
        <form
            className="space-y-6"
            onSubmit={(e) => {
                e.preventDefault();
                void actions.create();
            }}
        >
            <StepHeading title={t("join.title")} subtitle={t("join.subtitle")} />
            <JoinDevicePicker choice={choice} onChange={onChoice} />
            <div className="space-y-1.5">
                <label htmlFor="join-name" className="text-sm text-foreground">{t("join.nameLabel")}</label>
                <Input id="join-name" value={form.name} onChange={(e) => form.setName(e.target.value)} placeholder={t("join.namePlaceholder")} maxLength={63} autoComplete="off" spellCheck={false} className="h-10 font-mono" aria-invalid={!!form.nameError || undefined} aria-describedby="join-name-help" />
                {/* 空 = 用裝置的主機名稱；規則同建立隧道。/ Empty = the device's hostname; the same rules as creating a tunnel. */}
                <TunnelNameHelp id="join-name-help" value={form.name} error={form.nameError} onUse={form.setName} rulesKey="tunnelName.rulesJoin" />
            </div>
            {form.myKeyCount !== null && form.myKeyCount > 0 && (
                <fieldset className="@container min-w-0 space-y-2">
                    <legend className="flex items-center gap-1.5 text-sm text-foreground">
                        <KeyRound size={14} className="text-primary" aria-hidden /> {t("wizard.device.keyListTitle")}
                    </legend>
                    <div className="grid gap-2 @md:grid-cols-2">
                        {(["mine", "empty"] as const).map((v) => (
                            <label key={v} className={cn(CHOICE, "items-start px-3 py-2.5")}>
                                <input type="radio" name="join-key-list" value={v} checked={form.keyList === v} onChange={() => form.setKeyList(v)} className="mt-0.5 size-4 shrink-0 accent-primary" />
                                <span className="min-w-0">
                                    <span className="block text-sm text-foreground">{v === "mine" ? t("wizard.device.keyListMine", { n: form.myKeyCount ?? "…" }) : t("wizard.device.keyListEmpty")}</span>
                                    <span className="block text-xs leading-relaxed text-muted-foreground">{v === "mine" ? t(choice.device === "openwrt" ? "join.keyListRootHint" : "join.keyListMineHint") : t("wizard.device.keyListEmptyHint")}</span>
                                </span>
                            </label>
                        ))}
                    </div>
                </fieldset>
            )}
            {/* 沒有東西可選：每個入口都是自動。/ Nothing to choose: every way in is automatic. */}
            <div className="space-y-2">
                <p className="text-sm text-foreground">{t("join.transportLabel")}</p>
                <p className="text-xs leading-relaxed text-muted-foreground">{t("join.transportAuto")}</p>
                <p className="text-xs leading-relaxed text-muted-foreground">{t("join.transportAutoLimit")}</p>
                <TransportVisibility selected="auto" />
            </div>
            {form.error && <Callout tone="danger">{form.error}</Callout>}
            <StepFooter start={<span className="text-xs text-muted-foreground">{t("join.onceNote")}</span>}>
                <Button type="submit" disabled={form.creating}>
                    {form.creating ? <Loader2 className="animate-spin" /> : <Terminal />} {t("join.create")}
                </Button>
            </StepFooter>
        </form>
    );
}

/** 指令是給誰跑的，跟著選擇的那幾個字（sudo、root 是指令裡的字，不翻譯）。/ Who runs the command, as the choice says (sudo
 * and root are words of the command, not translated). */
function choiceName(choice: JoinChoice, t: (k: TranslationKey) => string): string {
    const { device } = choice;
    if (device === "docker") return choice.container === "compose" ? "Docker Compose" : "Docker";
    const how = device === "openwrt" ? "root" : device === "windows" ? "PowerShell" : choice.sudo ? "sudo" : t("join.withoutSudo");
    return `${t(PLATFORM_NAME[device])} · ${how}`;
}

/** 在哪裡貼這行指令。/ Where to paste the command. */
const PASTE: Record<JoinKind, TranslationKey> = {
    posix: "join.pasteSubtitle",
    openwrt: "join.openwrtPaste",
    docker: "join.dockerNeeds",
    compose: "join.dockerNeeds",
    windows: "join.windowsHint",
};

/** 還沒用掉的指令：選好的那一種只有一行，其他跑法收在下面；「變更」換一種，同一張票。/ The command not yet used: one line,
 * the chosen kind; other ways to run it are folded below, and Change swaps the kind on the same ticket. */
export function JoinCommandCard({ join, choice, onChoice }: { join: DeviceJoin; choice: JoinChoice; onChoice: (c: JoinChoice) => void }) {
    const { t } = useI18n();
    const { ticket, expired, msLeft, actions } = join;
    const [changing, setChanging] = useState(false);
    if (!ticket) return null;
    if (expired) {
        return (
            <div className="space-y-6">
                <Callout tone="warning">{t("join.expired")}</Callout>
                <StepFooter>
                    <Button onClick={actions.reset}><RotateCcw /> {t("join.newCommand")}</Button>
                </StepFooter>
            </div>
        );
    }
    const kind = kindOf(choice);
    const windows = kind === "windows";
    const container = isContainer(kind);
    const commands = joinCommands(ticket.install_url, ticket.token, { sudo: usesSudo(choice), transport: ticket.transport, kind });
    const given = { posix: usesSudo(choice) ? ticket.command : ticket.command_no_sudo, openwrt: ticket.command_openwrt, docker: ticket.command_docker, compose: ticket.command_compose, windows: ticket.command_windows }[kind];
    const command = given ?? (windows ? "" : commands.pipe);
    const scriptUrl = windows ? (ticket.install_url_windows ?? ticket.install_url) : ticket.install_url;
    return (
        <div className="space-y-5">
            <StepHeading title={t("join.pasteTitle")} subtitle={t(PASTE[kind])} />

            <div className="space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                    <span className="flex min-w-0 items-center gap-2.5 text-sm text-foreground">
                        <PlatformIcon id={choice.device} size={28} />
                        <span className="min-w-0">
                            <span className="block">{choiceName(choice, t)}</span>
                            {ticket.name && <span className="block font-mono text-xs break-all text-muted-foreground">{ticket.name}</span>}
                        </span>
                    </span>
                    <Button type="button" variant="outline" size="sm" aria-expanded={changing} onClick={() => setChanging((v) => !v)}>
                        {changing ? <Check /> : <ArrowLeftRight />} {t(changing ? "join.where.changeDone" : "join.where.change")}
                    </Button>
                </div>
                {changing && (
                    <div className="space-y-3 rounded-xl border border-border bg-surface p-3 sm:p-4">
                        <JoinDevicePicker choice={choice} onChange={onChoice} />
                        <p className="text-xs leading-relaxed text-muted-foreground">{t("join.where.changeNote")}</p>
                    </div>
                )}
                {command ? <CommandBox value={command} /> : <Callout tone="warning">{t("join.windowsOlderServer")}</Callout>}
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs text-muted-foreground">
                    <span className="inline-flex items-center gap-1.5"><Clock size={13} aria-hidden /> {t("join.expiresIn", { time: formatLeft(msLeft) })}</span>
                    <a href={scriptUrl} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-primary underline-offset-2 hover:underline">
                        <ScrollText size={13} aria-hidden /> {t("join.viewScript")} <ExternalLink size={11} aria-hidden />
                    </a>
                </div>
                {windows && <p className="text-xs leading-relaxed text-muted-foreground">{t("join.windowsMissing")}</p>}
                {container && <p className="text-xs leading-relaxed text-muted-foreground">{t(kind === "compose" ? "join.composeHint" : "join.dockerHint")}</p>}
            </div>

            <div className="space-y-2">
                {!windows && (
                    <Disclosure title={t("join.otherWays")} icon={<Terminal size={15} />}>
                        <div className="space-y-3 text-xs leading-relaxed text-muted-foreground">
                            <div className="space-y-1.5">
                                <p className="text-sm text-foreground">{t("join.howDownload")}</p>
                                <p>{t("join.howDownloadHint")}</p>
                                <CopyLine value={commands.download} />
                            </div>
                            {kind !== "openwrt" && (
                                <div className="space-y-1.5">
                                    <p className="text-sm text-foreground">{t("join.wgetLabel")}</p>
                                    <CopyLine value={commands.wget} />
                                </div>
                            )}
                        </div>
                    </Disclosure>
                )}
                <Disclosure title={t("join.checkTitle")} icon={<ShieldCheck size={15} />}>
                    <div className="space-y-2">
                        <p className="text-xs leading-relaxed text-muted-foreground">{t(windows ? "join.checkBodyWindows" : container ? "join.checkBodyDocker" : "join.checkBody")}</p>
                        {windows ? (
                            ticket.install_url_windows && <CopyLine value={windowsCommand(ticket.install_url_windows, "-Check")} />
                        ) : (
                            <>
                                <CopyLine value={commands.check} />
                                {commands.checkWget !== commands.check && <CopyLine value={commands.checkWget} />}
                            </>
                        )}
                    </div>
                </Disclosure>
            </div>

            {join.form.error && <Callout tone="danger">{join.form.error}</Callout>}
            <StepFooter start={<CancelButton onClick={() => void actions.cancel()}>{t("join.cancel")}</CancelButton>} />
        </div>
    );
}

/** 進度：雷達與四步，腳本的七步收在下面，最後是結果與接下來能做的。/ The progress: radar and four steps, the script's
 * seven steps folded below, then the result and what comes next. */
export function JoinProgress({ join, choice, onAnother }: { join: DeviceJoin; choice: JoinChoice; onAnother: () => void }) {
    const { t } = useI18n();
    const { ticket, expired, actions } = join;
    if (!ticket) return null;
    // 裝置回報了就以它為準：貼的可能是「變更」之前複製的那一行。/ What the device reported wins: the line pasted may be the one
    // copied before Change.
    const kind = kindOfFacts(ticket.facts) ?? kindOf(choice);
    const container = isContainer(kind);
    // 裝置裝好後說的（沒有小幫手的路由器只走 SSH port）；之前照票上的。/ What the device ended up with (a router without a
    // helper uses the SSH port only); the ticket's until then.
    const transport = ticket.facts?.transport ?? ticket.transport;
    const phaseIndex = ORDER.indexOf(ticket.phase);
    const failed = ticket.phase === "failed";
    // 失敗時卡在哪一步：已註冊過就是「登入」那步。/ Where a failure happened: after registration it is the login step.
    const reached = failed ? (ticket.tunnel_id ? 2 : 0) : phaseIndex;
    const rowState = (i: number): "done" | "active" | "todo" | "failed" => {
        if (failed) return i <= reached ? "done" : i === reached + 1 ? "failed" : "todo";
        if (ticket.phase === "verified") return "done";
        // 到了的那步是完成，正在等的是下一步；一開始等的就是第一步。/ The step reached is done and the next one is awaited; at the
        // start the first is.
        if (ticket.phase === "waiting") return i === 0 && !expired ? "active" : "todo";
        return i <= phaseIndex ? "done" : i === phaseIndex + 1 && !expired ? "active" : "todo";
    };
    const device = ticket.tunnel_name ?? ticket.name ?? t("join.thisDevice");
    const hostInfo = [ticket.hostname, ticket.os].filter(Boolean).join(" · ");
    const chips = factChips(ticket.facts);
    const compat = compatNoServerAlive(ticket.facts);
    // 雷達：等裝置撥進來時掃描，連上（或驗證完）變綠。/ Radar: sweeps while waiting, turns green once connected.
    const radarState: RadarState = failed ? "failed" : ticket.phase === "connected" || ticket.phase === "verified" ? "connected" : expired ? "idle" : "waiting";
    const over = failed || ticket.phase === "verified";

    return (
        <div className="@container space-y-5">
            {/* 進度給螢幕閱讀器念：四步的狀態只畫在圖示上。/ The progress for screen readers: the four rows show their state by
                icon only. */}
            <p role="status" className="sr-only">{t(scriptProgress(ticket.phase, !!ticket.tunnel_id, expired).now)}</p>
            <div>
            <div className="flex flex-col items-center gap-5 @md:flex-row">
                <DialInRadar state={radarState} />
                <ol className="w-full min-w-0 flex-1 space-y-4">
                    <ProgressRow state={rowState(0)} title={t("join.step.waiting")} detail={phaseIndex === 0 && !expired ? t("join.step.waitingDetail") : undefined} />
                    <ProgressRow
                        state={rowState(1)}
                        title={t("join.step.registered", { name: device })}
                        detail={
                            hostInfo || chips.length > 0 ? (
                                <span className="flex flex-wrap items-center gap-1">
                                    {hostInfo && <span>{hostInfo}</span>}
                                    {chips.map((c) => (
                                        <Chip key={c.key} title={t(c.label)}>{c.text ? t(c.text.key, c.text.vars) : c.value}</Chip>
                                    ))}
                                </span>
                            ) : undefined
                        }
                    />
                    <ProgressRow state={rowState(2)} title={t("join.step.connected")} detail={ticket.reverse_port ? t("join.step.connectedDetail", { port: ticket.reverse_port }) : undefined} />
                    <ProgressRow state={rowState(3)} title={t("join.step.verified", { user: ticket.username ?? "…" })} detail={failed ? ticket.detail ?? undefined : undefined} />
                </ol>
            </div>
                {/* 展開，不是突然把下面的推下去。/ Unfolds, rather than pushing what is below down at once. */}
                <FoldAway open={ticket.phase === "verified" && !!ticket.tunnel_id && !!ticket.reverse_port}>
                    <Callout tone="tip" className="mt-5">{t("join.done", { name: device, user: ticket.username ?? "" })}</Callout>
                </FoldAway>
            </div>

            {compat && <Callout tone="warning" title={t("join.compatTitle")}>{t("join.compatBody")}</Callout>}
            {ticket.same_machine_as && ticket.phase !== "waiting" && (
                <Callout tone="warning" title={t("join.sameMachineTitle", { name: ticket.same_machine_as.name })}>{t("join.sameMachine", { name: ticket.same_machine_as.name })}</Callout>
            )}
            {failed && <Callout tone="danger">{t("join.failedHint")}</Callout>}

            {/* 指令在裝置上做什麼：七步流程圖，照階段亮起。/ What the command does on the device: seven steps, lit by the phase. */}
            <Disclosure title={t("join.whatItDoes")} icon={<ShieldCheck size={15} />}>
                <JoinScriptFlow phase={ticket.phase} hasTunnel={!!ticket.tunnel_id} expired={expired} account={ticket.username} deviceName={ticket.tunnel_name ?? ticket.name} kind={kind} />
                {kind !== "windows" && transport !== "ssh" && <p className="mt-2 text-xs leading-relaxed text-muted-foreground">{t(container ? (transport === "auto" ? "join.doesAutoDocker" : "join.doesWebDocker") : transport === "auto" ? "join.doesAuto" : "join.doesWeb")}</p>}
            </Disclosure>

            {(over || (expired && ticket.phase !== "waiting") || ticket.tunnel_id) && (
                <StepFooter>
                    {(over || expired) && (
                        <Button variant="outline" onClick={() => { if (ticket.phase === "verified") onAnother(); actions.reset(); }}>
                            <RotateCcw /> {ticket.phase === "verified" ? t("join.another") : t("join.newCommand")}
                        </Button>
                    )}
                    {ticket.tunnel_id && ticket.reverse_port && ticket.phase === "verified" && (
                        <Button asChild>
                            <Link href={getTerminalPageUrl({ id: ticket.tunnel_id, reverse_port: ticket.reverse_port })} prefetch={false}>
                                <Terminal /> {t("join.openTerminal")}
                            </Link>
                        </Button>
                    )}
                    {ticket.tunnel_id && (
                        <Button asChild variant={ticket.phase === "verified" ? "outline" : "default"}>
                            <Link href="/tunnels" prefetch={false}>{t("join.goTunnels")}</Link>
                        </Button>
                    )}
                </StepFooter>
            )}
        </div>
    );
}

const WHY_POINTS: { icon: LucideIcon; text: TranslationKey }[] = [
    { icon: Lock, text: "join.why.point1" },
    { icon: ShieldCheck, text: "join.why.point2" },
    { icon: MonitorSmartphone, text: "join.why.point3" },
];

/** 一行指令模式旁的說明卡（樣式同 WhyPanel）。/ The side card for the one-command mode (same look as WhyPanel). */
export function JoinWhy() {
    const { t } = useI18n();
    return (
        <aside className="animate-fade-in-up" aria-label={t("join.why.title")}>
            <Callout
                tone="info"
                icon={<Lightbulb size={17} className="mt-0.5 shrink-0" aria-hidden />}
                title={t("join.why.title")}
                className="p-4 sm:p-5"
            >
                <p>{t("join.why.body")}</p>
                <ul className="mt-3 space-y-2.5">
                    {WHY_POINTS.map(({ icon: Icon, text }) => (
                        <li key={text} className="flex gap-2.5 text-xs leading-relaxed text-muted-foreground">
                            <Icon size={14} className="mt-0.5 shrink-0 text-info" aria-hidden />
                            <span>{t(text)}</span>
                        </li>
                    ))}
                </ul>
            </Callout>
        </aside>
    );
}
