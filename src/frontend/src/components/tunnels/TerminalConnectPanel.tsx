"use client";

/**
 * 終端機頁的連線選擇器（沒帶 `serverId` 時顯示；側欄的「終端機」就進這裡）：由上往下選裝置、帳號、shell 開在哪（裝置自己
 * 或它區網裡的主機，主機另外要登入），上面一條是即時路徑（線上 / 離線、通道延遲）。骨架與遠端桌面共用
 * （components/flow/ConnectForm）。按「開啟終端機」導到帶 serverId 的終端機頁；「怎麼運作」打開同一條路徑的說明（階段 idle）。
 * The terminal page's connect picker (shown without `serverId`; the sidebar's Terminal entry lands here): pick, downwards,
 * the device, the account and where the shell opens (the device itself, or a LAN host, which also needs a login), under a
 * live path (online state, tunnel round trip). The frame is shared with the remote desktop (components/flow/ConnectForm).
 * "Open terminal" goes to the terminal page with serverId; the info button explains the same path.
 */
import React, { useState } from "react";
import Link from "next/link";
import { Info, Plus, Server, TerminalSquare, Waypoints } from "lucide-react";
import { PageHeader } from "@/components/layout/PageHeader";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Input } from "@/components/ui/input";
import { SelectBox } from "@/components/ui/select-box";
import { Field } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import { ConnectForm, ConnectGroup, DeviceFields } from "@/components/flow/ConnectForm";
import { RequestAccessDialog } from "@/components/tunnels/AccessRequests";
import { LanAuthSelect } from "@/components/tunnels/LanAuthField";
import { TerminalInfoDialog } from "@/components/tunnels/TerminalInfoDialog";
import type { TerminalFlowContext } from "@/components/tunnels/TerminalFlow";
import { useTerminalConnect } from "@/hooks/useTerminalConnect";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { hasSsh, hostName } from "@/lib/lanConnect";
import { telepyKeyLogins } from "@/lib/lanAuth";

const CARD = "rounded-xl border border-border bg-card shadow-card";

export function TerminalConnectPage() {
    const { t } = useI18n();
    const { state, actions } = useTerminalConnect();
    const { tunnels, loading, failed, tunnel, host, online, rtt, account, login, loginOk, canOpen, auth } = state;
    const [infoOpen, setInfoOpen] = useState(false);
    const [requestOpen, setRequestOpen] = useState(false);
    const noAccounts = !!tunnel && tunnel.usernames.length === 0;
    const noSsh = !!host && !!host.last_seen && !hasSsh(host);
    const target = host ? hostName(host) : tunnel ? t("connect.shellOnDevice", { device: tunnel.name }) : "—";

    const ctx: TerminalFlowContext = {
        phase: "idle",
        failure: null,
        deviceName: tunnel?.name ?? t("connect.device"),
        account,
        lanHost: host ? { name: hostName(host), address: host.address, port: host.ssh_port, login: login.trim(), auth: auth.kind } : null,
        serverToDeviceMs: rtt,
    };

    return (
        <div className="mx-auto w-full max-w-[1600px] space-y-6 px-4 py-6 animate-fade-in-up sm:px-6 sm:py-8 lg:px-8">
            <PageHeader
                icon={<TerminalSquare />}
                title={t("connect.title")}
                description={t("connect.description")}
                actions={
                    <Button variant="outline" onClick={() => setInfoOpen(true)}>
                        <Info size={16} /> {t("connect.howItWorks")}
                    </Button>
                }
            />

            {loading ? (
                <div className={cn(CARD, "p-8 text-center text-sm text-muted-foreground")}>{t("common.loading")}</div>
            ) : failed ? (
                <Callout tone="danger">{t("connect.loadFailed")}</Callout>
            ) : tunnels.length === 0 ? (
                <Callout tone="tip">
                    {t("connect.noTunnels")}{" "}
                    <Link className="text-primary underline-offset-2 hover:underline" href="/tunnels/create"><Plus size={14} className="inline align-[-2px]" /> {t("desktop.addDevice")}</Link>
                </Callout>
            ) : (
                <ConnectForm
                    path={{
                        tunnel,
                        online,
                        rtt,
                        hop: host ? t("connect.linkLan", { port: host.ssh_port }) : t("connect.linkShell"),
                        target: { icon: host ? Server : TerminalSquare, title: host ? hostName(host) : t("connect.shell") },
                        summary: host
                            ? t("connect.summaryLan", { device: tunnel?.name ?? "—", account: account || "?", target, login: login.trim() || "?" })
                            : t("connect.summaryDevice", { device: tunnel?.name ?? "—", account: account || "?" }),
                    }}
                    onSubmit={() => { if (canOpen) actions.open(); }}
                    notices={((tunnel && !online) || noAccounts || noSsh) && (
                        <div className="space-y-3">
                            {tunnel && !online && <Callout tone="warning">{t("connect.offline", { name: tunnel.name })}</Callout>}
                            {noAccounts && tunnel && (
                                <Callout tone="warning">
                                    {t("connect.noAccounts", { name: tunnel.name })}{" "}
                                    <button type="button" onClick={() => setRequestOpen(true)} className="text-primary underline-offset-2 hover:underline">{t("share.request.menu")}</button>
                                </Callout>
                            )}
                            {noSsh && <Callout tone="warning">{t("network.noSshSeen", { port: host.ssh_port })}</Callout>}
                        </div>
                    )}
                    action={
                        <Button type="submit" disabled={!canOpen} className="max-sm:w-full sm:min-w-40">
                            <TerminalSquare size={16} /> {t("connect.open")}
                        </Button>
                    }
                >
                    <div className="max-w-3xl space-y-6">
                        <ConnectGroup title={t("connect.where")}>
                            <DeviceFields tunnels={tunnels} tunnel={tunnel} onTunnel={actions.setTunnel} account={account} onAccount={actions.setAccount} accountHint={host ? t("connect.jumpAccountHint") : undefined} idPrefix="term" />
                            <Field
                                id="term-target"
                                label={t("connect.target")}
                                hint={tunnel && tunnel.hosts.length === 0 ? (
                                    <Link className="inline-flex items-center gap-1 text-primary underline-offset-2 hover:underline" href={`/tunnels/network?tunnel=${tunnel.id}`}>
                                        <Waypoints size={12} aria-hidden /> {t("connect.findLan")}
                                    </Link>
                                ) : undefined}
                            >
                                <SelectBox value={host ? String(host.id) : ""} onValueChange={(v) => actions.setHost(v ? Number(v) : null)} disabled={!tunnel} wrapValue className="h-auto min-h-9 [&>button]:min-h-9">
                                    <option value="">{t("connect.targetDevice")}</option>
                                    {tunnel?.hosts.map((h) => (
                                        <option key={h.id} value={h.id}>
                                            {hostName(h)}{hostName(h) !== h.address ? ` (${h.address})` : ""}{hasSsh(h) ? " · SSH" : ""}
                                        </option>
                                    ))}
                                </SelectBox>
                            </Field>
                        </ConnectGroup>
                        {host && tunnel && (
                            <ConnectGroup title={t("connect.signIn", { host: hostName(host) })}>
                                <div className="grid grid-cols-[minmax(0,1fr)] gap-4 @lg:grid-cols-2">
                                    <Field id="term-login" label={t("connect.login")} error={loginOk ? undefined : t("network.loginHint")}>
                                        <Input value={login} onChange={(e) => actions.setLogin(e.target.value)} placeholder="admin" autoComplete="off" autoCapitalize="off" spellCheck={false} className="font-mono" />
                                    </Field>
                                    <div className="min-w-0 space-y-1.5">
                                        <Label htmlFor="term-auth">{t("lanAuth.label")}</Label>
                                        <LanAuthSelect id="term-auth" tunnelId={tunnel.id} hostId={host.id} hostName={hostName(host)} login={login.trim()} value={auth} onChange={actions.setAuth} telepyLogins={telepyKeyLogins(tunnel)} />
                                    </div>
                                </div>
                            </ConnectGroup>
                        )}
                    </div>
                </ConnectForm>
            )}

            <TerminalInfoDialog isOpen={infoOpen} onClose={() => setInfoOpen(false)} ctx={ctx} />
            <RequestAccessDialog isOpen={requestOpen} onClose={() => setRequestOpen(false)} tunnelId={tunnel?.id ?? null} tunnelName={tunnel?.name} />
        </div>
    );
}
