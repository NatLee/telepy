/**
 * 終端機頁的工具列。跟遠端桌面頁同一個順序、同一組零件（components/flow/SessionBar）：在哪台、哪個帳號、多快 →
 * 終端機 / 瀏覽器、檔案、工具箱 → 「設定」選單（外觀、斷線後保留 shell、服務金鑰、換一台）→ 說明、關閉。
 * 設定在這裡是選單、不是側欄：右邊已經有「檔案 | 工具箱」那一塊，再多一塊會把終端機擠窄。
 * The terminal page's toolbar, in the same order and from the same pieces as the remote desktop's (components/flow/
 * SessionBar): which device, account and how fast; terminal / browser, files, toolbox; the Settings menu (appearance,
 * keeping shells after a drop, service keys, another device); help and Close. Settings is a menu here, not a side panel:
 * Files | Toolbox already sit on the right, and one more would squeeze the terminal.
 */
import React from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { ChevronDown, ChevronUp, FolderOpen, FolderSync, Info, KeyRound, MonitorPlay, Palette, Route, Terminal as TerminalIcon, Unplug, Wrench, X } from "lucide-react";
import { SessionName, SettingsButton, TOOL, TOOL_LABEL } from "@/components/flow/SessionBar";
import { openPreferences } from "@/components/layout/UserPreferencesModal";
import { TerminalLatencyBadge } from "@/components/tunnels/TerminalLatencyBadge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Segmented } from "@/components/ui/segmented";
import { SelectBox } from "@/components/ui/select-box";
import type { TerminalLanHost, TerminalUsername } from "@/hooks/useTerminalPage";
import { useI18n } from "@/lib/i18n";
import type { TerminalMainView } from "@/lib/tunnelUrls";
import { cn } from "@/lib/utils";

interface TerminalHeaderProps {
    serverId: string;
    port: string | null;
    headerExpanded: boolean;
    setHeaderExpanded: (expanded: boolean) => void;
    connecting: boolean;
    connected: boolean;
    /** 還沒有 shell、也沒有人要過。/ No shell yet, and none asked for. */
    idle: boolean;
    youToServerMs: number | null;
    serverToDeviceMs: number | null;
    availableUsernames: TerminalUsername[];
    username: string | null;
    setUsername: (username: string) => void;
    syncedPath: string | null;
    mainView: TerminalMainView;
    setMainView: (view: TerminalMainView) => void;
    showFiles: boolean;
    setShowFiles: (show: boolean) => void;
    isBrowserActive: boolean;
    onLoadServiceKeys: () => void | Promise<void>;
    /** 打開終端機外觀對話框;appearanceCustomized = 這台裝置有自己的外觀。/ Opens the appearance dialog; customized = this device has its own look. */
    onOpenAppearance: () => void;
    appearanceCustomized: boolean;
    /** 殼開在裝置區網裡的機器上（帳號選單是裝置那一跳）。/ Shell on a LAN host; the user picker is the device hop. */
    lan?: { host: TerminalLanHost | null; login: string | null } | null;
    /** 裝置名稱（載入前是 null）。/ The device's name (null until loaded). */
    tunnelName?: string | null;
    /** 打開「怎麼運作」的即時路徑圖。/ Opens the live path diagram. */
    onOpenInfo: () => void;
    /** 回到選擇器換一台裝置 / 主機。/ Back to the picker to choose another device or host. */
    switchHref: string;
    /** 側欄目前的分頁（檔案 / 工具箱）。/ The side panel's current tab. */
    sideTab?: "files" | "toolbox";
    onSideTab?: (tab: "files" | "toolbox") => void;
    /** 打開 / 收起工具箱（桌機側欄、手機底部面板）。/ Toggle the toolbox (desktop side panel, phone sheet). */
    onToolbox?: () => void;
    toolboxOpen?: boolean;
    /** 「N 人在看」chip（有人在看你的 shell 時）。/ The "N watching" chip, when someone watches your shell. */
    watchers?: React.ReactNode;
}

/** 連線狀態的點：還沒有 shell 是空心的。/ The connection dot; hollow while there is no shell yet. */
function ShellDot({ idle, connecting, connected, className }: { idle: boolean; connecting: boolean; connected: boolean; className?: string }) {
    return <span aria-hidden className={cn("size-2 shrink-0 rounded-full", idle ? "border-2 border-muted-foreground/50" : connecting ? "animate-pulse bg-warning" : connected ? "bg-success" : "bg-destructive", className)} />;
}

export function TerminalHeader({
    serverId,
    port,
    headerExpanded,
    setHeaderExpanded,
    connecting,
    connected,
    idle,
    youToServerMs,
    serverToDeviceMs,
    availableUsernames,
    username,
    setUsername,
    syncedPath,
    mainView,
    setMainView,
    showFiles,
    setShowFiles,
    isBrowserActive,
    onLoadServiceKeys,
    onOpenAppearance,
    appearanceCustomized,
    lan = null,
    tunnelName = null,
    onOpenInfo,
    switchHref,
    sideTab = "files",
    onSideTab,
    onToolbox,
    toolboxOpen = false,
    watchers = null,
}: TerminalHeaderProps) {
    const router = useRouter();
    const { t } = useI18n();
    const filesOn = showFiles && sideTab === "files";
    const toggleFiles = () => {
        if (filesOn) setShowFiles(false);
        else {
            onSideTab?.("files");
            setShowFiles(true);
        }
    };

    const stateText = t(idle ? "terminal.noShellYet" : connecting ? "common.connecting" : connected ? "common.connected" : "common.disconnected");
    const device = tunnelName ?? (serverId || "").slice(0, 8);
    // 區網主機：名稱是「登入@主機」，經由哪台寫在後面。/ A LAN host: named login@host, with the device it goes through after it.
    const lanName = lan ? (lan.host ? lan.host.label || lan.host.address : t("terminal.lanHostFallback")) : null;
    const lanWhere = lan?.host ? `${lan.host.address}:${lan.host.ssh_port}` : lanName ?? "";
    const name = lan ? (lan.login ? `${lan.login}@${lanName}` : lanName!) : device;
    const via = lan ? t("connect.via", { device }) : null;
    const title = `${lan ? `${t("terminal.lanTargetTitle", { host: lanWhere })} · ${via}` : device} · ${stateText}`;
    const accountOptions = availableUsernames.map((u: TerminalUsername) => (
        <option key={u.id} value={u.username}>
            {u.username} {u.created_by ? t("common.byUserHashTag", { user: u.created_by, id: u.created_by_id ?? "" }) : ""}
        </option>
    ));
    const latency = { youToServerMs, serverToDeviceMs, connected, connecting };
    // 「設定」：外觀、斷線後保留 shell、服務金鑰、換一台。桌機與手機同一份選單。
    // Settings: appearance, keeping shells after a drop, service keys, another device. One menu on desktop and phones.
    const settingsMenu = (className?: string) => (
        <DropdownMenu>
            <DropdownMenuTrigger asChild>
                <SettingsButton marked={appearanceCustomized} className={className} />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" collisionPadding={8} className="w-[min(18rem,calc(100vw-1rem))]">
                <DropdownMenuItem onSelect={onOpenAppearance}>
                    <Palette size={14} /> {t(appearanceCustomized ? "terminal.appearanceCustomized" : "terminal.appearance")}
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => openPreferences("terminal")}>
                    <Unplug size={14} /> {t("detach.title")}
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => void onLoadServiceKeys()}>
                    <KeyRound size={14} /> {t("terminal.serviceKeys")}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem asChild title={t("terminal.switchTargetHint")}>
                    <Link href={switchHref} prefetch={false}>
                        <Route size={14} /> {t("terminal.switchTarget")}
                    </Link>
                </DropdownMenuItem>
            </DropdownMenuContent>
        </DropdownMenu>
    );
    const browserDot = <span aria-hidden className={cn("size-2 shrink-0 rounded-full", isBrowserActive ? "bg-success" : "border-2 border-muted-foreground/50", isBrowserActive && mainView !== "browser" && "animate-pulse")} />;

    return (
        <Card className="@container mb-2 shrink-0 gap-0 overflow-hidden rounded-xl border-border p-0 shadow-card md:mb-3">
            {/*
              順序和遠端桌面的工具列一樣：在哪台（帳號、延遲、目前路徑）→ 看終端機還是瀏覽器、檔案、工具箱 → 設定 → 說明、關閉。
              兩組各自是一塊，放不下就整組換到下一行；名稱可以縮短（…，全名在 title），不會被蓋住。
              The same order as the remote desktop's toolbar: which device (account, latency, current folder), then terminal or
              browser, files, toolbox, then Settings, then help and Close. Two groups; when they don't fit the second wraps as
              a whole, and a long name is cut (all of it in its title) instead of being covered.
            */}
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3 py-2">
                <div className="flex min-w-0 flex-[1_1_26rem] items-center gap-2 md:flex-wrap">
                    <h1 className="min-w-0">
                        <span className="sr-only">{t("common.terminal")}</span>
                        <SessionName dot={<ShellDot idle={idle} connecting={connecting} connected={connected} />} name={name} detail={via && <span className="hidden @7xl:inline">{via}</span>} title={title} />
                    </h1>
                    {watchers && <span className="shrink-0">{watchers}</span>}
                    {username && (
                        <span className="shrink-0 max-md:hidden" title={t(lan ? "terminal.lanDeviceUserTitle" : "common.user")}>
                            {availableUsernames.length > 1 ? (
                                <SelectBox value={username} onValueChange={setUsername} aria-label={t("common.user")} className="h-7 w-auto max-w-64 text-xs">
                                    {accountOptions}
                                </SelectBox>
                            ) : (
                                <span className="font-mono text-xs text-muted-foreground">{username}</span>
                            )}
                        </span>
                    )}
                    {/* 延遲：卡片很寬時畫整條路徑，其餘是總和加訊號格（明細在 tooltip）。/ Latency: the whole path on a very wide card, else the total with bars (the breakdown is in its tooltip). */}
                    <TerminalLatencyBadge {...latency} className="hidden shrink-0 @min-[88rem]:inline-flex" />
                    <span className="shrink-0 @max-xs:hidden @min-[88rem]:hidden">
                        <TerminalLatencyBadge {...latency} compact />
                    </span>
                    {syncedPath && (
                        <button
                            type="button"
                            onClick={() => navigator.clipboard.writeText(syncedPath)}
                            title={t("terminal.pathTitle", { path: syncedPath })}
                            aria-label={t("terminal.pathTitle", { path: syncedPath })}
                            className="hidden min-w-0 items-center gap-1.5 rounded-md px-1.5 py-1 text-xs text-muted-foreground hover:bg-muted hover:text-foreground md:flex @7xl:flex-[0_1_14rem]"
                        >
                            <FolderOpen size={14} className="shrink-0" />
                            {/* 窄的時候只剩圖示，還是能按。/ Only the icon when narrow; it still copies. */}
                            <span className="hidden truncate font-mono @7xl:inline">{syncedPath}</span>
                        </button>
                    )}
                    <span className="ml-auto flex shrink-0 items-center gap-1 md:hidden">
                        {onToolbox && (
                            <Button variant="ghost" size="icon-sm" onClick={onToolbox} title={t("toolbox.show")} aria-label={t("toolbox.show")}>
                                <Wrench />
                            </Button>
                        )}
                        <Button variant="ghost" size="icon-sm" onClick={() => setHeaderExpanded(!headerExpanded)} aria-expanded={headerExpanded} aria-label={t("desktop.more")} title={t("desktop.more")}>
                            {headerExpanded ? <ChevronUp /> : <ChevronDown />}
                        </Button>
                    </span>
                </div>

                <div className="ml-auto hidden flex-wrap items-center justify-end gap-x-1.5 gap-y-2 md:flex">
                    <Segmented
                        size="sm"
                        value={mainView === "browser" ? "browser" : "terminal"}
                        onChange={setMainView}
                        aria-label={t("terminal.viewTabs")}
                        options={[
                            { value: "terminal", icon: <TerminalIcon size={13} />, title: stateText, label: t("common.terminal") },
                            { value: "browser", icon: <MonitorPlay size={13} />, title: t(isBrowserActive ? "terminal.sessionActive" : "terminal.noSession"), label: <span className="flex items-center gap-1.5">{t("common.browser")} {browserDot}</span> },
                        ]}
                    />
                    <Button size="sm" variant={filesOn ? "secondary" : "ghost"} className={TOOL} onClick={toggleFiles} aria-pressed={filesOn} aria-label={t("common.files")} title={t(filesOn ? "terminal.hideFiles" : "terminal.showFiles")}>
                        <FolderSync size={15} /> <span className={TOOL_LABEL}>{t("common.files")}</span>
                    </Button>
                    {onToolbox && (
                        <Button size="sm" variant={toolboxOpen ? "secondary" : "ghost"} className={TOOL} onClick={onToolbox} aria-pressed={toolboxOpen} aria-label={t("toolbox.title")} title={t(toolboxOpen ? "toolbox.hide" : "toolbox.show")}>
                            <Wrench size={15} /> <span className={TOOL_LABEL}>{t("toolbox.title")}</span>
                        </Button>
                    )}
                    {settingsMenu()}
                    <Button size="sm" variant="ghost" className={TOOL} onClick={onOpenInfo} title={t("terminal.howItWorks")} aria-label={t("terminal.howItWorks")}>
                        <Info size={15} />
                    </Button>
                    <Button size="sm" variant="secondary" onClick={() => router.push("/tunnels")}>
                        <X size={15} /> {t("common.close")}
                    </Button>
                </div>
            </div>

            {/* 手機展開的內容：連線的細節與按鈕。/ What opens on phones: the connection's details and the buttons. */}
            <div inert={!headerExpanded} className={cn("grid transition-all duration-300 ease-in-out md:hidden", headerExpanded ? "grid-rows-[1fr] opacity-100" : "pointer-events-none grid-rows-[0fr] opacity-0")}>
                <div className="overflow-hidden">
                    <div className="space-y-3 border-t border-border px-3 py-3">
                        <dl className="space-y-2 text-xs text-muted-foreground">
                            <PhoneRow label={t("terminal.portLabel")}><span className="font-mono text-foreground">{port || t("common.notAvailable")}</span></PhoneRow>
                            {lan && <PhoneRow label={t("terminal.lanHostLabel")}><span className="font-mono text-foreground">{lanWhere}</span></PhoneRow>}
                            {lan && <PhoneRow label={t("connect.device")}><span className="text-foreground">{device}</span></PhoneRow>}
                            {(connected || connecting) && (
                                <>
                                    <PhoneRow label={t("latency.youToTelepy")}><span className="font-mono text-foreground">{ms(youToServerMs)}</span></PhoneRow>
                                    <PhoneRow label={t("latency.telepyToDevice")}><span className="font-mono text-foreground">{ms(serverToDeviceMs)}</span></PhoneRow>
                                </>
                            )}
                            {username && (
                                <PhoneRow label={t("common.user")}>
                                    {availableUsernames.length > 1 ? (
                                        <SelectBox value={username} onValueChange={setUsername} aria-label={t("common.user")} wrapValue className="h-auto min-h-8 w-auto max-w-full font-mono text-xs [&>button]:min-h-8" menuClassName="font-mono" align="end">
                                            {accountOptions}
                                        </SelectBox>
                                    ) : (
                                        <span className="font-mono text-foreground">{username}</span>
                                    )}
                                </PhoneRow>
                            )}
                        </dl>
                        {syncedPath && (
                            <button type="button" onClick={() => navigator.clipboard.writeText(syncedPath)} className="flex w-full items-center gap-1.5 rounded-md border border-border bg-surface px-2 py-1.5 text-left text-xs text-muted-foreground hover:bg-muted">
                                <FolderOpen size={12} className="shrink-0" />
                                <span className="truncate font-mono">{syncedPath}</span>
                            </button>
                        )}
                        <div className="flex flex-wrap gap-2 [&>*]:h-10 [&>*]:flex-auto">
                            {settingsMenu()}
                            <Button variant="outline" size="sm" onClick={onOpenInfo}>
                                <Info /> {t("terminal.howItWorks")}
                            </Button>
                            <Button variant="secondary" size="sm" onClick={() => router.push("/tunnels")}>
                                <X /> {t("common.close")}
                            </Button>
                        </div>
                    </div>
                </div>
            </div>
        </Card>
    );
}

const ms = (v: number | null) => (v != null && Number.isFinite(v) ? `${Math.round(v)} ms` : "—");

function PhoneRow({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <div className="flex min-h-6 flex-wrap items-center justify-between gap-x-3 gap-y-1">
            <dt>{label}</dt>
            <dd className="min-w-0 [overflow-wrap:anywhere]">{children}</dd>
        </div>
    );
}
