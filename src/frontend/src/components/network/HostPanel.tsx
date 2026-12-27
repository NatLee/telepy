"use client";

/**
 * 區網主機面板（就地展開，取代原本的視窗）：連線（終端機開在本頁的 dock，或跳到終端機頁）、指令（就地產生）、
 * 細節（可以編輯的人在同一頁下面編輯）。登入帳號、經過的裝置帳號與登入方式兩種開法、指令都共用。
 * 每台主機一份新狀態（key = 主機 id）。
 * The LAN host panel, shown in place of the old dialog: connect (a terminal in this page's dock, or on the
 * terminal page), commands (generated here) and details (editors edit below them on the same tab). The login,
 * device account and login method apply to both ways of opening and to the commands. Fresh state per host.
 */
import React, { useEffect, useMemo, useState } from "react";
import Link from "next/link";
import { Trash2, Save, Loader2, X, ScreenShare, ChevronRight, Cpu, FolderOpen } from "lucide-react";
import { Section } from "@/components/ui/section";
import { SplitOpen, defaultDeviceUser, lanTerminalUrl } from "@/components/network/HostOpen";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Callout } from "@/components/ui/callout";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { SelectBox } from "@/components/ui/select-box";
import { Segmented } from "@/components/ui/segmented";
import { LanCommands } from "@/components/network/LanCommands";
import { HostPorts } from "@/components/network/HostPorts";
import { sessionLabel } from "@/components/network/TerminalDock";
import { LanAuthSelect } from "@/components/tunnels/LanAuthField";
import { TELEPY_AUTH, telepyKeyLogins, type LanAuth } from "@/lib/lanAuth";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { desktopPorts } from "@/lib/desktop";
import type { ConnectTarget } from "@/lib/forwardRecipes";
import { hasSsh, hostKind, hostName, isValidLogin } from "@/lib/lanConnect";
import { hostIcon } from "@/components/network/TopologyTree";
import { HostServices } from "@/components/network/HostServices";
import { HostOtherPaths, type OtherPath } from "@/components/network/HostOtherPaths";
import { HostChangeNote } from "@/components/network/ScanChanges";
import { CheckRow, LanAlertsInfoDialog, WatchButton } from "@/components/network/HostAlerts";
import { WakeRow } from "@/components/network/HostWake";
import { OsSection, type OsResult } from "@/components/network/HostOs";
import { LanFilesDialog } from "@/components/network/LanFilesDialog";
import { useFeatures } from "@/hooks/useFeatures";
import { useDraft, useDraftFields } from "@/hooks/useDraft";
import { Textarea } from "@/components/ui/textarea";
import { parseLabels } from "@/lib/tunnelLabels";
import type { WakeResult } from "@/hooks/useNetworkPage";
import { isOwn } from "@/lib/lanChanges";
import type { FormErrors, HostInput } from "@/hooks/useNetworkPage";
import { MAX_LAN_TERMINALS, type LanTerminalSession } from "@/hooks/useLanTerminals";
import type { LanHost, TopologyTunnel } from "@/types/lan";

export type HostPanelTab = "terminal" | "commands" | "details";

function Row({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <div className="grid grid-cols-[minmax(5rem,7rem)_minmax(0,1fr)] gap-3 py-1.5 text-sm">
            <dt className="text-muted-foreground">{label}</dt>
            <dd className="min-w-0 break-words text-foreground">{children}</dd>
        </div>
    );
}

export interface OpenTerminalRequest {
    tunnel: TopologyTunnel;
    host: LanHost;
    login: string;
    deviceUser: string;
    /** 那一跳怎麼登入。/ How the hop logs in. */
    auth: LanAuth;
}

interface Props {
    host: LanHost;
    tunnel: TopologyTunnel;
    online: boolean;
    sessions: LanTerminalSession[];
    /** 一打開就在哪個分頁；`tabRequest` 一變（從列表的「指令」圖示再點）就切過去。/ The tab to show; a new `tabRequest` switches to it again. */
    initialTab?: HostPanelTab;
    tabRequest?: number;
    onClose: () => void;
    /** 跳到終端機頁之前（記到「最近用過」）。/ Before leaving for the terminal page (remembered as recently used). */
    onNavigate?: () => void;
    onOpenTerminal: (req: OpenTerminalRequest) => boolean;
    /** 在本頁 dock 的遠端瀏覽器打開這台主機的一個網頁（經 `deviceUser`）。/ Open one of its pages in the dock's remote browser. */
    onOpenWeb: (req: { tunnel: TopologyTunnel; host: LanHost; url: string; deviceUser: string }) => void;
    onShowSession: (key: number) => void;
    loadConnectTarget: (tn: TopologyTunnel, deviceUser: string | null) => Promise<ConnectTarget>;
    updateHost: (h: LanHost, input: HostInput) => Promise<FormErrors | null>;
    deleteHost: (h: LanHost) => Promise<boolean>;
    /** 現在檢查這台，經面板選的裝置帳號（回錯誤訊息或 null）。/ Check this host now through the panel's device account. */
    onCheck: (h: LanHost, deviceUser: string | null) => Promise<string | null>;
    /** 注意 / 不再注意。/ Watch or stop watching. */
    onWatch: (h: LanHost, on: boolean) => Promise<boolean>;
    /** 送 Wake-on-LAN（在裝置上以這個帳號跑）。/ Send Wake-on-LAN (run on the device as this account). */
    onWake: (h: LanHost, deviceUser: string | null) => Promise<WakeResult>;
    /** 問這台跑什麼系統（經這個帳號）。/ Ask which OS this host runs (through this account). */
    onIdentifyOs: (h: LanHost, deviceUser: string | null) => Promise<OsResult>;
    /** 點標籤 = 在頁面搜尋它。/ A label click searches the page for it. */
    onSearch?: (query: string) => void;
    /** 這台主機也可以經由哪些裝置到達，與換過去。/ The other devices that reach this host, and switching to one. */
    otherPaths?: OtherPath[];
    onOpenPath?: (p: OtherPath) => void;
}

export function HostPanel({ host, tunnel, online, sessions, initialTab = "terminal", tabRequest = 0, onClose, onNavigate, onOpenTerminal, onOpenWeb, onShowSession, loadConnectTarget, updateHost, deleteHost, onCheck, onWatch, onWake, onIdentifyOs, onSearch, otherPaths = [], onOpenPath }: Props) {
    const { t, locale } = useI18n();
    const [tab, setTab] = useState<HostPanelTab>(initialTab);
    // 同一台主機上再從列表要求別的分頁。/ Another tab requested for the same host from a list row.
    const [seenRequest, setSeenRequest] = useState(tabRequest);
    if (seenRequest !== tabRequest) {
        setSeenRequest(tabRequest);
        setTab(initialTab);
    }
    // 沒改過就跟著主機存的登入名。/ The login follows the host's saved one until it is changed here.
    const { value: login, set: setLogin, reset: resetLogin } = useDraft(host.username ?? "");
    const [auth, setAuth] = useState<LanAuth>(TELEPY_AUTH);
    // 選過的裝置帳號只在通道上還有它時算數，否則回到預設（預設也跟著通道）。
    // A picked device account counts only while the tunnel still has it; otherwise the default, which follows the tunnel.
    const [pickedUser, setDeviceUser] = useState<string | null>(null);
    const deviceUser = pickedUser !== null && tunnel.usernames.includes(pickedUser) ? pickedUser : defaultDeviceUser(tunnel);
    // 載入結果帶著它是哪個帳號的，換帳號時舊的就不顯示。/ The loaded target remembers its account.
    const [loaded, setLoaded] = useState<{ user: string | null; target: ConnectTarget } | null>(null);
    // 表單只記改過的欄位，其他的跟著主機現在存的值（別人改了、重新掃描了都跟上）；存檔送的是現在的值加上改過的。
    // The form keeps only the changed fields; the rest follow what the host has saved now (someone else's edit, a
    // rescan). A save sends today's values with the changes on top.
    const { value: form, set: setField, reset: resetForm } = useDraftFields({ label: host.label ?? "", username: host.username ?? "", ssh_port: String(host.ssh_port), notes: host.notes ?? "", labels: (host.labels ?? []).join(", ") });
    const [errors, setErrors] = useState<FormErrors>({});
    const [saving, setSaving] = useState(false);
    const [confirmDelete, setConfirmDelete] = useState(false);
    const [limitHit, setLimitHit] = useState(false);
    const [alertsInfo, setAlertsInfo] = useState(false);
    const [filesOpen, setFilesOpen] = useState(false);
    const { has } = useFeatures();

    useEffect(() => {
        let cancelled = false;
        loadConnectTarget(tunnel, deviceUser).then((x) => {
            if (!cancelled) setLoaded({ user: deviceUser, target: x });
        });
        return () => { cancelled = true; };
    }, [tunnel, deviceUser, loadConnectTarget]);
    const target = loaded && loaded.user === deviceUser ? loaded.target : null;

    const fmt = useMemo(() => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }), [locale]);
    const own = isOwn(host);
    const name = own ? t("network.own.title") : hostName(host);
    const cleanLogin = login.trim();
    const loginOk = isValidLogin(cleanLogin);
    const noDeviceUser = tunnel.usernames.length === 0;
    const mine = sessions.filter((s) => s.hostId === host.id);

    const openTerminal = () => {
        if (!deviceUser) return;
        const ok = onOpenTerminal({ tunnel, host, login: cleanLogin, deviceUser, auth });
        setLimitHit(!ok);
    };

    const save = async () => {
        const port = Number(form.ssh_port);
        if (!Number.isInteger(port) || port < 1 || port > 65535) {
            setErrors({ ssh_port: t("network.form.portInvalid") });
            return;
        }
        const username = form.username.trim();
        if (username && !isValidLogin(username)) {
            setErrors({ username: t("network.form.loginInvalid") });
            return;
        }
        const labels = parseLabels(form.labels);
        if (labels.invalid.length > 0 || labels.tooMany) {
            setErrors({ labels: labels.tooMany ? t("network.form.labelsTooMany") : t("network.form.labelsInvalid", { labels: labels.invalid.join(", ") }) });
            return;
        }
        setSaving(true);
        const res = await updateHost(host, { label: form.label.trim() || null, username: username || null, ssh_port: port, notes: form.notes.trim() || null, labels: labels.labels });
        setSaving(false);
        if (res) setErrors(res);
        else {
            setErrors({});
            // 存好了：表單與登入名回到跟著主機。/ Saved: the form and the login go back to following the host.
            resetForm();
            resetLogin();
        }
    };

    const tabs = [
        { value: "terminal" as const, label: t("network.tab.terminal") },
        { value: "commands" as const, label: t("network.tab.commands") },
        { value: "details" as const, label: t("network.tab.details") },
    ];
    const blocked = !online ? t("network.deviceOffline") : noDeviceUser ? t("network.noDeviceUser") : !loginOk ? t("network.loginHint") : undefined;

    const loginFields = (
        <div className="grid grid-cols-[minmax(0,1fr)] gap-3 @md:grid-cols-2">
            <div className="min-w-0 space-y-1.5">
                <Label htmlFor="lan-login">{t("network.loginAs")}</Label>
                <Input id="lan-login" value={login} onChange={(e) => setLogin(e.target.value)} placeholder="admin" autoComplete="off" spellCheck={false} className="font-mono" />
                {!loginOk && <p className="text-xs text-muted-foreground">{t("network.loginHint")}</p>}
            </div>
        </div>
    );

    return (
        <section aria-label={name} className="@container min-w-0 rounded-xl border border-border bg-card shadow-card">
            {/* 標題與分頁在面板內捲動時固定在上面。/ Title and tabs stay put while the panel scrolls. */}
            <div className="z-10 rounded-t-xl bg-card xl:sticky xl:top-0">
            <header className="flex items-start gap-3 border-b border-border p-4">
                <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted text-muted-foreground [&_svg]:size-[17px]" aria-hidden>{own ? <Cpu /> : hostIcon(host, hostKind(host)).icon}</span>
                <div className="min-w-0 flex-1">
                    <h2 className="text-lg leading-tight text-foreground [overflow-wrap:anywhere]">{name}</h2>
                    <p className="mt-0.5 text-sm text-muted-foreground">
                        {own ? t("network.own.subtitle", { device: tunnel.name }) : t("network.hostOn", { address: host.ssh_port === 22 ? host.address : `${host.address}:${host.ssh_port}`, device: tunnel.name })}
                        {host.gateway && ` · ${t("network.change.gateway")}`}
                    </p>
                </div>
                <WatchButton host={host} onWatch={onWatch} />
                <Button variant="ghost" size="icon" className="size-8 shrink-0" onClick={onClose} aria-label={t("common.close")} title={t("common.close")}>
                    <X size={16} />
                </Button>
            </header>
            {!own && onOpenPath && <HostOtherPaths paths={otherPaths} device={tunnel.name} online={online} onOpen={onOpenPath} />}
            <div className="border-b border-border px-4 py-2">
                <Segmented options={tabs} value={tab} onChange={setTab} kind="tabs" fullWidth size="sm" aria-label={name} />
            </div>
            {/* 經哪個裝置帳號：整個面板一個（終端機、檔案、網頁、桌面、指令、檢查、喚醒、辨識系統都經它）。
                帳號多或名字長時分段鈕會撐破面板，用下拉。
                The device account, once for the whole panel (terminal, files, pages, desktop, commands, check, wake,
                OS check all go through it). A select: segments overflow with many or long account names. */}
            {tunnel.usernames.length > 1 && (
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-border px-4 py-2">
                    <Label htmlFor="lan-jump" className="text-sm font-normal text-muted-foreground">{t("network.jumpAccount")}</Label>
                    <SelectBox id="lan-jump" value={deviceUser ?? tunnel.usernames[0]} onValueChange={(v) => setDeviceUser(v)} className="h-8 min-w-0 max-w-full font-mono" menuClassName="font-mono">
                        {tunnel.usernames.map((u) => <option key={u} value={u}>{u}</option>)}
                    </SelectBox>
                    <span className="basis-full text-xs text-muted-foreground @md:basis-auto">{t("network.jumpAccountAll")}</span>
                </div>
            )}
            </div>

            <div className="p-4">
                {tab === "terminal" && (
                    <div className="space-y-4">
                        {noDeviceUser && <Callout tone="warning">{t("network.noDeviceUser")}</Callout>}
                        <HostChangeNote host={host} />
                        <CheckRow host={host} tunnel={tunnel} online={online} onCheck={(h) => onCheck(h, deviceUser)} onInfo={() => setAlertsInfo(true)} />
                        <WakeRow host={host} tunnel={tunnel} online={online} onWake={(h) => onWake(h, deviceUser)} />
                        {/* 這台機器上的服務：每個 port 一個最直接的用法。/ The services on this machine: each port's most direct use. */}
                        <HostPorts
                            host={host}
                            tunnel={tunnel}
                            online={online}
                            deviceUser={deviceUser}
                            terminal={{
                                onOpenHere: openTerminal,
                                href: deviceUser ? lanTerminalUrl(tunnel, host, cleanLogin, deviceUser, auth) : "#",
                                reason: blocked,
                                newTab: sessions.some((x) => x.status !== "closed"),
                                onNavigate,
                                onFiles: has("files") ? () => setFilesOpen(true) : undefined,
                            }}
                            onOpenWeb={(url) => deviceUser && onOpenWeb({ tunnel, host, url, deviceUser })}
                            onNavigate={onNavigate}
                            onShowCommands={() => setTab("commands")}
                        />
                        {/* 終端機的登入設定（SSH 那一列與下面的按鈕都用它）。沒看到 SSH 的機器收成一行，要用再打開。
                            The terminal's login settings (used by the SSH row and the buttons below); folded to one line on machines without SSH. */}
                        {!own && (
                        <details open={hasSsh(host) || undefined} className="group space-y-4 border-t border-border pt-4 [&[open]>summary]:mb-4">
                        <summary className="cursor-pointer list-none text-sm text-foreground marker:hidden [&::-webkit-details-marker]:hidden">
                            <span className="inline-flex flex-wrap items-baseline gap-x-1.5">
                                <ChevronRight size={15} className="text-muted-foreground transition-transform group-open:rotate-90" aria-hidden />
                                {t("network.ports.terminalTitle")}
                                {!hasSsh(host) && <span className="basis-full pl-6 text-xs text-muted-foreground">{t("network.ports.noSshFolded")}</span>}
                            </span>
                        </summary>
                        <div className="space-y-4">
                        {/* 只有掃描過的主機才談得上「上次掃描沒看到」。/ Only scanned hosts have a "last scan". */}
                        {host.last_seen && !hasSsh(host) && <Callout tone="warning">{t("network.noSshSeen", { port: host.ssh_port })}</Callout>}
                        {loginFields}
                        <div className="space-y-1.5">
                            <Label htmlFor="lan-auth">{t("lanAuth.label")}</Label>
                            <LanAuthSelect id="lan-auth" tunnelId={tunnel.id} hostId={host.id} hostName={name} login={cleanLogin} value={auth} onChange={setAuth} telepyLogins={telepyKeyLogins(tunnel)} />
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                            <SplitOpen
                                onOpenHere={openTerminal}
                                href={deviceUser ? lanTerminalUrl(tunnel, host, cleanLogin, deviceUser, auth) : "#"}
                                disabled={!!blocked}
                                reason={blocked}
                                onNavigate={onNavigate}
                                openShells={sessions.filter((s) => s.status !== "closed").length}
                            />
                            {has("files") && (
                                <Button variant="secondary" onClick={() => setFilesOpen(true)} disabled={!!blocked} title={blocked ?? t("lanFiles.openHint")}>
                                    <FolderOpen size={16} /> {t("lanFiles.open")}
                                </Button>
                            )}
                            <Button variant={desktopPorts(host.open_ports).length > 0 ? "secondary" : "ghost"} asChild>
                                <Link href={`/tunnels/desktop?tunnel=${tunnel.id}&lanHost=${host.id}${deviceUser ? `&account=${encodeURIComponent(deviceUser)}` : ""}`} prefetch={false}>
                                    <ScreenShare size={16} /> {t("network.openDesktop")}
                                </Link>
                            </Button>
                            {!online && <span className="text-sm text-muted-foreground">{t("network.deviceOffline")}</span>}
                        </div>
                        {limitHit && <Callout tone="warning">{t("network.terminalLimit", { count: MAX_LAN_TERMINALS })}</Callout>}
                        <p className="text-xs text-muted-foreground">{t("network.open.explain")}</p>
                        </div>
                        </details>
                        )}
                        {mine.length > 0 && (
                            <div className="space-y-1.5">
                                <p className="text-sm text-foreground">{t("network.openSessions")}</p>
                                <ul className="flex flex-wrap gap-1.5">
                                    {mine.map((s) => (
                                        <li key={s.key}>
                                            <button
                                                type="button"
                                                onClick={() => onShowSession(s.key)}
                                                className="flex items-center gap-1.5 rounded-sm border border-border bg-muted px-2 py-0.5 font-mono text-[0.75rem] text-foreground/80 hover:border-foreground/30"
                                            >
                                                <span className={cn("size-1.5 rounded-full", s.status === "connected" ? "bg-success" : s.status === "connecting" ? "bg-warning" : "bg-muted-foreground/45")} aria-hidden />
                                                {sessionLabel(s)}
                                            </button>
                                        </li>
                                    ))}
                                </ul>
                            </div>
                        )}
                    </div>
                )}

                {tab === "commands" && (
                    <div className="space-y-5">
                        {noDeviceUser && <Callout tone="warning">{t("network.noDeviceUser")}</Callout>}
                        {!own && loginFields}
                        <LanCommands host={host} target={target} login={loginOk ? cleanLogin : ""} tunnelName={tunnel.name} deviceUser={deviceUser} own={own} />
                    </div>
                )}

                {tab === "details" && (
                    <div className="space-y-6">
                    <OsSection host={host} tunnel={tunnel} online={online} onIdentify={(h) => onIdentifyOs(h, deviceUser)} />
                    <dl className="divide-y divide-border">
                        <Row label={t("network.field.address")}><span className="font-mono">{host.address}</span></Row>
                        {host.hostname && <Row label={t("network.field.hostname")}><span className="font-mono">{host.hostname}</span></Row>}
                        {host.mac && (
                            <Row label={t("network.field.mac")}>
                                <span className="font-mono">{host.mac}</span>
                                {host.mac_private && <span className="ml-2 text-xs text-muted-foreground">{t("network.macPrivate")}</span>}
                            </Row>
                        )}
                        {host.vendor && <Row label={t("network.field.vendor")}>{host.vendor}</Row>}
                        <Row label={t("network.field.openPorts")}>
                            {host.open_ports.length ? (
                                <span className="flex flex-wrap gap-1">
                                    {host.open_ports.map((p) => <Badge key={p} variant="outline" className="font-mono text-[0.75rem]">{p}</Badge>)}
                                </span>
                            ) : t("network.noOpenPorts")}
                        </Row>
                        {host.ssh_banner && <Row label={t("network.field.banner")}><span className="font-mono text-xs">{host.ssh_banner}</span></Row>}
                        {(host.labels ?? []).length > 0 && (
                            <Row label={t("network.field.labels")}>
                                <span className="flex flex-wrap gap-1">
                                    {(host.labels ?? []).map((l) =>
                                        onSearch ? (
                                            <button key={l} type="button" onClick={() => onSearch(`label:${l}`)} title={t("network.labelSearch", { label: l })} className="rounded-sm border border-border bg-muted px-1.5 py-px font-mono text-[0.75rem] text-foreground/80 hover:border-foreground/30">{l}</button>
                                        ) : (
                                            <span key={l} className="rounded-sm border border-border bg-muted px-1.5 py-px font-mono text-[0.75rem] text-foreground/80">{l}</span>
                                        )
                                    )}
                                </span>
                            </Row>
                        )}
                        {host.notes && <Row label={t("network.field.notes")}><span className="whitespace-pre-wrap [overflow-wrap:anywhere]">{host.notes}</span></Row>}
                        <Row label={t("network.field.source")}>{own ? t("network.source.self") : host.source === "scan" ? t("network.source.scan") : t("network.source.manual")}</Row>
                        {host.last_seen && <Row label={t("network.field.lastSeen")}>{fmt.format(new Date(host.last_seen))}</Row>}
                        {host.first_seen && <Row label={t("network.field.firstSeen")}>{fmt.format(new Date(host.first_seen))}</Row>}
                    </dl>

                    <HostServices identity={host.identity} services={host.services} scanned={!!host.last_seen} />

                    {/* 可以編輯的人：同一頁下面編輯（原本的第四個分頁在窄面板裡被擠到看不到字）。
                        Editors edit below on the same tab (a fourth tab got squeezed past legibility in the narrow panel). */}
                    {tunnel.can_edit && !own && (
                    <Section wrapTitle title={t("network.tab.edit")} className="border-t border-border pt-5">
                    <div className="space-y-4">
                        <div className="space-y-1.5">
                            <Label htmlFor="lan-label">{t("network.field.label")}</Label>
                            <Input id="lan-label" value={form.label} maxLength={100} onChange={(e) => setField("label", e.target.value)} placeholder={host.hostname ?? host.address} />
                            {errors.label && <p className="text-xs text-destructive">{errors.label}</p>}
                        </div>
                        <div className="grid grid-cols-[minmax(0,1fr)] gap-4 @md:grid-cols-[minmax(0,1fr)_8rem]">
                            <div className="space-y-1.5">
                                <Label htmlFor="lan-user">{t("network.field.username")}</Label>
                                <Input id="lan-user" value={form.username} onChange={(e) => setField("username", e.target.value)} placeholder="admin" autoComplete="off" spellCheck={false} className="font-mono" />
                                {errors.username && <p className="text-xs text-destructive">{errors.username}</p>}
                            </div>
                            <div className="space-y-1.5">
                                <Label htmlFor="lan-port">{t("network.field.sshPort")}</Label>
                                <Input id="lan-port" inputMode="numeric" value={form.ssh_port} onChange={(e) => setField("ssh_port", e.target.value)} placeholder="22" className="font-mono" />
                                {errors.ssh_port && <p className="text-xs text-destructive">{errors.ssh_port}</p>}
                            </div>
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor="lan-labels">{t("network.field.labels")}</Label>
                            <Input id="lan-labels" value={form.labels} onChange={(e) => setField("labels", e.target.value)} placeholder="rack-2, prod" autoComplete="off" spellCheck={false} className="font-mono" />
                            <p className={cn("text-xs", errors.labels ? "text-destructive" : "text-muted-foreground")}>{errors.labels ?? t("network.form.labelsHint")}</p>
                        </div>
                        <div className="space-y-1.5">
                            <Label htmlFor="lan-notes">{t("network.field.notes")}</Label>
                            <Textarea id="lan-notes" value={form.notes} maxLength={2000} rows={3} onChange={(e) => setField("notes", e.target.value)} placeholder={t("network.form.notesPlaceholder")} />
                            {errors.notes && <p className="text-xs text-destructive">{errors.notes}</p>}
                        </div>
                        {errors._ && <p className="text-sm text-destructive">{errors._}</p>}
                        <div className="flex flex-wrap justify-between gap-2">
                            <Button variant="ghost" className="text-destructive hover:text-destructive" onClick={() => setConfirmDelete(true)}>
                                <Trash2 size={16} /> {t("network.deleteHost")}
                            </Button>
                            <Button onClick={save} disabled={saving}>
                                {saving ? <Loader2 size={16} className="animate-spin" /> : <Save size={16} />} {t("common.save")}
                            </Button>
                        </div>
                        {host.source === "scan" && <p className="text-xs text-muted-foreground">{t("network.deleteScannedHint")}</p>}
                    </div>
                    </Section>
                    )}
                    </div>
                )}
            </div>

            <LanAlertsInfoDialog isOpen={alertsInfo} onClose={() => setAlertsInfo(false)} host={host} tunnel={tunnel} onWatch={onWatch} />
            <LanFilesDialog isOpen={filesOpen} onClose={() => setFilesOpen(false)} tunnel={tunnel} host={host} name={name} login={cleanLogin} deviceUser={deviceUser} auth={auth} />
            <ConfirmDialog
                isOpen={confirmDelete}
                onClose={() => setConfirmDelete(false)}
                onConfirm={async () => {
                    setConfirmDelete(false);
                    if (await deleteHost(host)) onClose();
                }}
                title={t("network.deleteHost")}
                message={t("network.deleteConfirm", { name })}
                confirmText={t("network.deleteHost")}
                isDestructive
            />
        </section>
    );
}
