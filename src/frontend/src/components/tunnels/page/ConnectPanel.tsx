"use client";

/**
 * 通道頁面的「連到裝置」：從你自己的電腦連到這台裝置（跟「裝置連到 Telepy」那一頁是相反方向的另一段路）。上面選跑法
 * ——telepy CLI、~/.ssh/config、或一長行的獨立指令——就給那一行指令和現在還差幾項；中間是這種跑法要準備的東西：就緒圖
 * （每一項擺在它所在的地方）加逐項的清單，跟指令速查的設定是同一套、同一份勾選；最後是其他連法（埠轉發與搬檔案、
 * 多個帳號的 SSH config、CLI 指南、瀏覽器裡直接開）。
 * The tunnel page's "Connect to it": from your own computer to this device (the other leg, in the other direction,
 * from the "Device to Telepy" tab). Pick a way at the top — the telepy CLI, ~/.ssh/config, or a standalone one-liner —
 * and get that one command plus how many setup items are left; below, what that way needs: the readiness diagram
 * (each item where it lives) and the item-by-item checklist, the same ones (and the same ticks) as the command
 * sheet's setup; then the other ways in (port forwarding and files, SSH config for several accounts, the CLI guide,
 * straight in the browser).
 */
import React, { useState } from "react";
import { ArrowLeftRight, Compass, FileCode2, Laptop, ListChecks, Loader2, SquareTerminal } from "lucide-react";
import { Callout } from "@/components/ui/callout";
import { Section } from "@/components/ui/section";
import { Segmented } from "@/components/ui/segmented";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { MiniCommand } from "@/components/cheatsheet/CommandView";
import { ReadinessPath } from "@/components/cheatsheet/ReadinessPath";
import { SetupGuide } from "@/components/cheatsheet/SetupGuide";
import { TunnelOpenButtons } from "@/components/tunnels/TunnelOpenButtons";
import { QuickTiles, type QuickLink } from "@/components/tunnels/page/QuickTiles";
import { useTunnelConnect } from "@/hooks/useTunnelConnect";
import type { SetupStepId } from "@/hooks/useSetupChecklist";
import { CONNECT_MODES, type ConnectMode } from "@/lib/forwardRecipes";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";
import type { Tunnel, TunnelHealth } from "@/types/tunnel";

const WAY_LABEL: Record<ConnectMode, TranslationKey> = { telepy: "sheet.modeTelepy", alias: "sheet.modeAlias", direct: "sheet.modeDirect" };
const WAY_HINT: Record<ConnectMode, TranslationKey> = { telepy: "sheet.way.telepyHint", alias: "sheet.way.aliasHint", direct: "sheet.way.directHint" };
/** 指令速查的 `?way=`。/ The command sheet's `?way=`. */
const SHEET_WAY: Record<ConnectMode, string> = { telepy: "telepy", alias: "ssh", direct: "direct" };

interface Props {
    tunnel: Tunnel;
    online: boolean;
    health: TunnelHealth;
    /** 開完整的 SSH config 對話框（多個帳號、怎麼連到 Telepy）。/ Opens the full SSH config dialog. */
    onConfig: () => void;
}

export function ConnectPanel({ tunnel, online, health, onConfig }: Props) {
    const { t } = useI18n();
    const c = useTunnelConnect(tunnel, online);
    const { checklist, mode } = c;
    const [openRequest, setOpenRequest] = useState<{ id: SetupStepId; n: number } | null>(null);

    const checking = c.loading || checklist.steps.some((s) => s.state === "loading");
    const left = checklist.total - checklist.done;
    const role = tunnel.is_owner ? "owner" : tunnel.can_share ? "admin" : "sharee";
    const noAccount = !c.loading && !c.failed && c.username === null;

    const more: QuickLink[] = [
        { id: "sheet", icon: ArrowLeftRight, label: "reach.more.sheet", hint: "reach.more.sheetHint", href: `/tunnels/cheatsheet?tunnel=${tunnel.id}&way=${SHEET_WAY[mode]}` },
        { id: "config", icon: FileCode2, label: "reach.more.config", hint: "reach.more.configHint", onClick: onConfig },
        { id: "cli", icon: SquareTerminal, label: "reach.more.cli", hint: "reach.more.cliHint", href: "/tunnels/cheatsheet?guide=install" },
    ];

    return (
        <div className="space-y-6">
            <Section icon={<Laptop />} title={t("reach.title")} wrapTitle description={t("reach.description")}>
                <div className="flex flex-wrap items-end gap-x-6 gap-y-3">
                    {/* 手機上撐滿、一格一列（三個名稱並排放不進 360px，放大顯示時連英文也擠）。/ Full width, one option per row on phones (the three names don't fit 360px side by side, nor English at a larger display size). */}
                    <div className="w-full min-w-0 space-y-1 sm:w-auto">
                        <p className="text-xs text-muted-foreground">{t("sheet.way.runWith")}</p>
                        <Segmented<ConnectMode> fullWidth size="sm" className="max-sm:grid-flow-row" aria-label={t("sheet.way.title")} value={mode} onChange={c.setMode} options={CONNECT_MODES.map((m) => ({ value: m, label: t(WAY_LABEL[m]) }))} />
                    </div>
                    {c.accounts.length > 1 && (
                        <div className="min-w-0 space-y-1">
                            <p className="text-xs text-muted-foreground">{t("sheet.targetUser")}</p>
                            <Select value={c.usernameId !== null ? String(c.usernameId) : ""} onValueChange={(v) => c.setUsernameId(Number(v))}>
                                <SelectTrigger className="h-9 min-w-36 font-mono text-sm" aria-label={t("sheet.targetUser")}>
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {c.accounts.map((u) => (
                                        <SelectItem key={u.id} value={String(u.id)} className="font-mono">
                                            {u.username}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                        </div>
                    )}
                </div>
                <p className="text-xs text-muted-foreground">{t(WAY_HINT[mode])}</p>

                {c.failed ? (
                    <Callout tone="danger">{t("config.loadFailed")}</Callout>
                ) : noAccount ? (
                    <Callout tone="warning">{t(role === "sharee" ? "reach.noAccount.sharee" : "reach.noAccount.owner")}</Callout>
                ) : (
                    <div className="space-y-1.5">
                        <p className="text-sm text-foreground">{t("reach.run")}</p>
                        <MiniCommand command={c.command} />
                    </div>
                )}

                {/* 現在連得上嗎：一行。/ Would it connect right now: one line. */}
                {!c.failed && !noAccount && (
                    <p className="flex items-center gap-2 text-sm" role="status">
                        {checking ? (
                            <>
                                <Loader2 size={14} className="shrink-0 animate-spin text-muted-foreground" aria-hidden />
                                <span className="text-muted-foreground">{t("sheet.ready.checking")}</span>
                            </>
                        ) : (
                            <>
                                <span className={cn("size-2 shrink-0 rounded-full", left > 0 ? "bg-warning" : "bg-success")} aria-hidden />
                                <span className="min-w-0 text-foreground">{left > 0 ? t("reach.left", { left, total: checklist.total }) : t("reach.ready")}</span>
                            </>
                        )}
                    </p>
                )}
            </Section>

            {!c.failed && (
                <Section icon={<ListChecks />} title={t("reach.setup.title")} wrapTitle description={t("reach.setup.description")}>
                    <ReadinessPath checklist={checklist} alias={c.alias} username={c.username} online={online} mode={mode} onOpen={(id) => setOpenRequest((r) => ({ id, n: (r?.n ?? 0) + 1 }))} />
                    <SetupGuide
                        openRequest={openRequest}
                        tunnelId={tunnel.id}
                        alias={c.alias}
                        username={c.username}
                        online={online}
                        mode={mode}
                        setMode={c.setMode}
                        configText={c.config?.config ?? null}
                        configAliases={c.config ? [c.config.server.alias, ...(c.config.hosts ?? []).map((h) => h.alias)] : undefined}
                        serverAlias={c.config?.server.alias ?? null}
                        knownHosts={c.config?.known_hosts ?? null}
                        legacyAlias={c.config?.server.legacy_alias ?? null}
                        carrierUrl={c.config?.carrier_url ?? null}
                        hosts={c.config?.hosts}
                        serverHost={c.config?.server.host ?? null}
                        aliasPrefix={c.config ? { value: c.config.alias_prefix ?? "", onSave: c.savePrefix } : undefined}
                        checklist={checklist}
                    />
                </Section>
            )}

            <Section icon={<Compass />} title={t("reach.more.title")} description={t("reach.more.description")}>
                <QuickTiles items={more} />
                {/* 什麼都不用裝的那條路。/ The way that needs nothing installed. */}
                <div className="space-y-2 border-t border-border pt-3">
                    <p className="text-sm text-foreground">
                        {t("reach.browser.title")} <span className="text-muted-foreground">· {t("reach.browser.hint")}</span>
                    </p>
                    <TunnelOpenButtons tunnel={tunnel} online={online} degraded={health === "degraded"} />
                </div>
            </Section>
        </div>
    );
}
