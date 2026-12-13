/**
 * 終端機頁主內容區：主視圖 tab（Terminal / Browser）+ 可選 File Manager 側欄 + 虛擬鍵盤 + Service Keys 彈窗。
 * Terminal page main content: main view tabs (Terminal / Browser) + optional File Manager side panel + virtual keyboard + service keys modal.
 */
import React, { RefObject, useEffect, useCallback, useRef } from "react";
import { usePanelRef, type GroupImperativeHandle } from "react-resizable-panels";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/ui/Modal";
import { Callout } from "@/components/ui/callout";
import { MobileKeyboard } from "@/components/tunnels/MobileKeyboard";
import { useKeyboardController, type KeyboardMode } from "@/hooks/useKeyboardController";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { FileManagerPanel } from "@/components/tunnels/FileManagerPanel";
import { RemoteBrowserPanel } from "@/components/tunnels/RemoteBrowserPanel";
import { ResizablePanelGroup, ResizablePanel, ResizableHandle } from "@/components/ui/resizable";
import { Copy, Terminal as TerminalIcon, MonitorPlay, FolderSync, RefreshCw, KeyRound, Loader2, Wrench } from "lucide-react";
import { Segmented } from "@/components/ui/segmented";
import { TerminalMainView } from "@/lib/tunnelUrls";
import { ShellTabBar } from "@/components/tunnels/ShellTabBar";
import type { ShellTab } from "@/hooks/useTerminalPage";
import type { TerminalPalette } from "@/lib/terminalAppearance";
import { useI18n } from "@/lib/i18n";

export interface TerminalContentProps {
    mainView: TerminalMainView;
    setMainView: (view: TerminalMainView) => void;
    connected: boolean;
    connecting: boolean;
    showFiles: boolean;
    setShowFiles: (show: boolean) => void;
    isBrowserActive: boolean;
    setIsBrowserActive: (isActive: boolean) => void;
    keyboardExpanded: boolean;
    setKeyboardExpanded: (v: boolean) => void;
    keyboardMode: KeyboardMode;
    setKeyboardMode: (m: KeyboardMode) => void;
    terminalRef: RefObject<HTMLDivElement | null>;
    xtermRef: RefObject<unknown>;
    wsRef: RefObject<WebSocket | null>;
    shellTabs: ShellTab[];
    activeShellTabId: number | null;
    onSelectShellTab: (id: number) => void;
    onAddShellTab: () => void;
    onCloseShellTab: (id: number) => void;
    serverId: string;
    username: string | null;
    accessToken: string | null;
    syncedPath: string | undefined;
    serviceKeyModalOpen: boolean;
    setServiceKeyModalOpen: (v: boolean) => void;
    loadingServiceKeys: boolean;
    serviceKeys: unknown[];
    /** 不是 owner / ADMIN：服務金鑰不給看，改說明找誰。/ Not owner / ADMIN: explain who can see it instead. */
    serviceKeysHidden?: boolean;
    onReconnect?: () => void;
    /** 目前的配色:終端機外框與分頁列跟著它的背景 / 前景色。/ Current scheme; the frame and tab bar follow it. */
    palette: TerminalPalette;
    /** 指令規則的提示列，疊在終端機上方。/ The command-rule banner, overlaid on top of the terminal. */
    commandBanner?: React.ReactNode;
    /** 隧道名稱（檔案管理的 info 圖用）。/ The tunnel name, for the file manager's info diagram. */
    tunnelName?: string | null;
    /** 桌機側欄顯示哪一個：檔案或工具箱。/ Which the desktop side panel shows: files or the toolbox. */
    sideTab?: SideTab;
    onSideTab?: (tab: SideTab) => void;
    /** 工具箱面板（桌機側欄裡）。/ The toolbox panel (in the desktop side panel). */
    toolbox?: React.ReactNode;
    /** 遠端瀏覽器要打開的網頁（網址帶來的）。/ The page the remote browser is asked to open (from the address). */
    browserStartUrl?: string | null;
    /** 不問就開始：只有 Telepy 自己的按鈕要的那一次（`lib/browserStartIntent.ts`）；否則面板先問。
     *  Start without asking: only when Telepy's own button asked for it; otherwise the panel asks first. */
    browserAutoStart?: boolean;
}

export type SideTab = "files" | "toolbox";

export function TerminalContent({
    browserStartUrl = null,
    browserAutoStart = false,
    mainView,
    setMainView,
    connected,
    connecting,
    showFiles,
    setShowFiles,
    isBrowserActive,
    setIsBrowserActive,
    keyboardExpanded,
    setKeyboardExpanded,
    keyboardMode,
    setKeyboardMode,
    terminalRef,
    xtermRef,
    wsRef,
    shellTabs,
    activeShellTabId,
    onSelectShellTab,
    onAddShellTab,
    onCloseShellTab,
    serverId,
    username,
    accessToken,
    syncedPath,
    serviceKeyModalOpen,
    setServiceKeyModalOpen,
    loadingServiceKeys,
    serviceKeys,
    serviceKeysHidden = false,
    onReconnect,
    palette,
    commandBanner,
    tunnelName,
    sideTab = "files",
    onSideTab,
    toolbox,
}: TerminalContentProps) {
    const { t } = useI18n();
    const groupRef = useRef<GroupImperativeHandle>(null);
    // 底部留給手機鍵盤的那一塊（MobileKeyboard 量它的底）。/ The area that keeps room for the phone keyboard (MobileKeyboard measures its bottom).
    const kbAreaRef = useRef<HTMLDivElement>(null);
    const filesPanelRef = usePanelRef();

    // File 面板只在「看得到」時掛載：桌面版右側面板打開、手機版切到檔案畫面。掛著就是一條 filemanager
    // WebSocket（會自動重連）並算「檔案使用中」，以前收起來也一直連著，沒人用卻顯示有人在用。
    // 依斷點只掛其中一邊；undefined（尚未量測）時兩邊都先不掛。
    // The File panel mounts only while it is visible (desktop side panel open, phone files view). A mounted
    // panel holds a reconnecting filemanager WebSocket and counts as "Files in use"; it used to stay connected
    // while collapsed, so tunnels showed files in use with nobody there. One breakpoint at a time; neither
    // mounts while the breakpoint is not yet measured.
    const isDesktop = useMediaQuery("(min-width: 768px)");

    // 桌面版沒有「檔案」主畫面（檔案是右側面板，主畫面只有終端機 / 瀏覽器）：從 ?mainView=files（卡片的「檔案」按鈕）
    // 進來、或手機版的檔案畫面被拉寬時，主畫面會整片空白。改成終端機並打開檔案面板。
    // Desktop has no full-screen files view (files is the side panel; the main view is terminal / browser), so
    // ?mainView=files (the card's Files button) or widening the phone files view left the main area blank.
    // Switch to the terminal and open the files panel instead.
    useEffect(() => {
        if (isDesktop && mainView === "files") {
            setMainView("terminal");
            setShowFiles(true);
        }
    }, [isDesktop, mainView, setMainView, setShowFiles]);

    // Open/close Files panel via group-level setLayout for authoritative control
    useEffect(() => {
        if (groupRef.current) {
            if (showFiles) groupRef.current.setLayout({ main: 70, files: 30 });
            else groupRef.current.setLayout({ main: 100, files: 0 });
        }
    }, [showFiles]);

    // Sync showFiles when user finishes dragging (fires only after pointer release)
    const handleLayoutChanged = useCallback(() => {
        if (!filesPanelRef.current) return;
        const collapsed = filesPanelRef.current.isCollapsed();
        if (collapsed && showFiles) setShowFiles(false);
        else if (!collapsed && !showFiles) setShowFiles(true);
    }, [showFiles, setShowFiles, filesPanelRef]);

    const sendInput = useCallback((input: string) => {
        if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
            wsRef.current.send(JSON.stringify({ action: "pty_input", payload: { input } }));
        }
        if (input === "\r" || input === "\n") {
            setTimeout(() => {
                try {
                    (xtermRef.current as { scrollToBottom?: () => void })?.scrollToBottom?.();
                } catch { /* noop */ }
            }, 80);
        }
    }, [wsRef, xtermRef]);

    // 手機虛擬鍵盤共用的修飾鍵狀態機與送出器（模式 A/B 共用）。
    const keyboardController = useKeyboardController(sendInput);

    return (
        <>
            {/* Mobile Tab Bar — 3 tabs: Terminal / Files / Browser */}
            <div className="md:hidden flex p-1 bg-muted/50 rounded-lg mb-2 border border-border/40 w-full shrink-0 relative">
                <div
                    className="absolute inset-y-1 bg-background shadow rounded-md transition-all duration-300 ease-out"
                    style={{
                        width: "calc(33.33% - 4px)",
                        left: mainView === "terminal" ? "4px" : mainView === "files" ? "calc(33.33%)" : "calc(66.66% - 4px)"
                    }}
                />
                <button
                    type="button"
                    onClick={() => setMainView("terminal")}
                    className={`flex-1 flex items-center justify-center gap-1.5 py-1.5 text-xs font-medium rounded-md transition-colors relative z-10 ${mainView === "terminal" ? "text-foreground" : "text-muted-foreground hover:text-foreground"}`}
                    title={connecting ? t("common.connecting") : connected ? t("common.connected") : t("common.disconnected")}
                >
                    <TerminalIcon size={13} /> {t("common.terminal")}
                    <span className="flex h-2 w-2 ml-0.5">
                        <span className={`relative inline-flex rounded-full h-2 w-2 ${connecting ? 'bg-warning animate-pulse' : connected ? 'bg-success' : 'bg-destructive'}`}></span>
                    </span>
                </button>
                <button
                    type="button"
                    onClick={() => setMainView("files")}
                    className={`flex-1 flex items-center justify-center gap-1.5 py-1.5 text-xs font-medium rounded-md transition-colors relative z-10 ${mainView === "files" ? "text-foreground" : "text-muted-foreground hover:text-foreground"}`}
                >
                    <FolderSync size={13} /> {t("common.files")}
                </button>
                <button
                    type="button"
                    onClick={() => setMainView("browser")}
                    className={`flex-1 flex items-center justify-center gap-1.5 py-1.5 text-xs font-medium rounded-md transition-colors relative z-10 ${mainView === "browser" ? "text-foreground" : "text-muted-foreground hover:text-foreground"}`}
                    title={isBrowserActive ? t("terminal.sessionActive") : t("terminal.noSession")}
                >
                    <MonitorPlay size={13} /> {t("common.browser")}
                    {isBrowserActive && mainView !== "browser" && (
                        <span className="flex h-2 w-2 ml-0.5">
                            <span className="animate-ping absolute inline-flex h-2 w-2 rounded-full bg-success opacity-75"></span>
                            <span className="relative inline-flex rounded-full h-2 w-2 bg-success"></span>
                        </span>
                    )}
                    {isBrowserActive && mainView === "browser" && (
                        <span className="flex h-2 w-2 ml-0.5">
                            <span className="relative inline-flex rounded-full h-2 w-2 bg-success"></span>
                        </span>
                    )}
                    {!isBrowserActive && (
                        <span className="flex h-2 w-2 ml-0.5">
                            <span className="relative inline-flex rounded-full h-2 w-2 border-2 border-muted-foreground/50"></span>
                        </span>
                    )}
                </button>
            </div>

            {/* Main Layout: Main View + Optional Files Side Panel.
                底部保留手機鍵盤佔用的空間（--kb-offset = 這一塊的底 − 特殊鍵列的頂，由 MobileKeyboard 在畫面上量，桌機為 0）。
                不加 transition：捲動時每次重量都會被動畫拖慢，變成一下空白、一下重疊。/ No transition: every re-measure while scrolling would lag behind. */}
            <div
                ref={kbAreaRef}
                data-kb-area
                className="flex-1 min-h-0 w-full relative overflow-hidden flex flex-col"
                style={{ paddingBottom: "var(--kb-offset, 0px)" }}
            >
                <ResizablePanelGroup className="flex-1 min-h-0 w-full relative overflow-hidden" groupRef={groupRef} onLayoutChanged={handleLayoutChanged}>
                    {/* ═══ Main View Panel ═══ */}
                    <ResizablePanel
                        id="main"
                        defaultSize={100}
                        minSize={30}
                        className="min-h-0 flex flex-col relative"
                    >
                        {/* Terminal — always mounted */}
                        {/* --term-bg / --term-fg = 目前配色,外框、分頁列與捲軸跟著它(淺色配色也不會被黑框包住)。
                            --term-bg / --term-fg carry the scheme so the frame, tab bar and scrollbar match it (light schemes too). */}
                        <div
                            className={`absolute inset-0 flex flex-col bg-(--term-bg) rounded-lg shadow-inner border border-border transition-[opacity,background-color] duration-200 ${mainView === "terminal" ? "opacity-100 z-10" : "opacity-0 pointer-events-none z-0"}`}
                            style={{ "--term-bg": palette.background, "--term-fg": palette.foreground } as React.CSSProperties}
                        >
                            <style dangerouslySetInnerHTML={{
                                __html: `
.terminal-container .xterm-viewport::-webkit-scrollbar { width: 14px; background: transparent; }
.terminal-container .xterm-viewport::-webkit-scrollbar-track { background: transparent; }
.terminal-container .xterm-viewport::-webkit-scrollbar-thumb { background-color: color-mix(in srgb, var(--term-fg) 22%, transparent); border: 4px solid var(--term-bg); border-radius: 8px; }
.terminal-container .xterm-viewport::-webkit-scrollbar-thumb:hover { background-color: color-mix(in srgb, var(--term-fg) 42%, transparent); }
.terminal-container .xterm-viewport::-webkit-scrollbar-corner { background: transparent; }
` }} />
                            {/* Shell 分頁列：每個分頁 = 獨立 shell（各自的 WS + PTY）。/ One tab = one independent shell. */}
                            <ShellTabBar
                                tabs={shellTabs}
                                activeTabId={activeShellTabId}
                                onSelect={onSelectShellTab}
                                onAdd={onAddShellTab}
                                onClose={onCloseShellTab}
                            />
                            <div className="flex-1 relative min-h-0 bg-(--term-bg) terminal-container">
                                <div ref={terminalRef} className="absolute inset-x-0 inset-y-1 sm:inset-y-0 pl-1" />
                                {commandBanner && (
                                    <div className="pointer-events-none absolute inset-x-2 top-2 z-30 flex justify-end">
                                        <div className="pointer-events-auto w-full max-w-md">{commandBanner}</div>
                                    </div>
                                )}
                                {!connected && !connecting && (
                                    <div className="absolute inset-0 bg-black/70 z-20 flex items-center justify-center rounded-lg">
                                        <div className="text-center space-y-3">
                                            <div className="w-3 h-3 rounded-full bg-destructive mx-auto" />
                                            <p className="text-sm text-muted-foreground">{t("common.disconnected")}</p>
                                            {onReconnect && (
                                                <Button
                                                    variant="outline"
                                                    size="sm"
                                                    onClick={onReconnect}
                                                    className="gap-1.5 text-xs"
                                                >
                                                    <RefreshCw size={13} /> {t("common.reconnect")}
                                                </Button>
                                            )}
                                        </div>
                                    </div>
                                )}
                            </div>
                        </div>

                        {/* Browser — always mounted, hidden when not active */}
                        {/* 面板佔滿視窗 / 全螢幕時不在這一層裡：它搬到 <body> 底下（CoverHost），這裡的 overflow-hidden 與 z-10 都管不到它。
                            While the panel fills the window or the screen it is not in this layer: it moves under <body>
                            (CoverHost), out of reach of the overflow-hidden boxes and the z-10 here. */}
                        <div className={`absolute inset-0 flex flex-col bg-card rounded-lg border border-border transition-opacity duration-200 ${mainView === "browser" ? "opacity-100 z-10" : "opacity-0 pointer-events-none z-0"}`}>
                            {username && (
                                <RemoteBrowserPanel
                                    serverId={serverId}
                                    username={username}
                                    onActiveChange={setIsBrowserActive}
                                    startUrl={browserStartUrl}
                                    autoStart={!!browserStartUrl && browserAutoStart}
                                    visible={mainView === "browser"}
                                />
                            )}
                        </div>
                    </ResizablePanel>

                    {/* ═══ Files Side Panel (collapsible, desktop only) ═══ */}
                    <ResizableHandle className="hidden md:flex mx-1 bg-transparent" withHandle />
                    <ResizablePanel
                        id="files"
                        panelRef={filesPanelRef}
                        defaultSize={0}
                        minSize={20}
                        collapsible
                        collapsedSize={0}
                        className="hidden md:flex min-h-0 min-w-0 bg-card rounded-lg border border-border flex-col"
                    >
                        {/* 側欄 = 檔案 | 工具箱 兩個分頁（同一塊，終端機不會被擠成三欄）。/ The side panel holds Files | Toolbox tabs. */}
                        {isDesktop === true && showFiles && toolbox && onSideTab && (
                            <div className="shrink-0 border-b border-border p-1.5">
                                <Segmented
                                    kind="tabs"
                                    size="sm"
                                    fullWidth
                                    value={sideTab}
                                    onChange={onSideTab}
                                    aria-label={t("toolbox.sideTabs")}
                                    options={[
                                        { value: "files", label: t("common.files"), icon: <FolderSync size={13} /> },
                                        { value: "toolbox", label: t("toolbox.title"), icon: <Wrench size={13} /> },
                                    ]}
                                />
                            </div>
                        )}
                        {isDesktop === true && showFiles && sideTab === "toolbox" && toolbox}
                        {isDesktop === true && showFiles && (sideTab === "files" || !toolbox) && username && accessToken && (
                            <FileManagerPanel key={username} serverId={serverId} username={username} accessToken={accessToken} initialPath={syncedPath} deviceName={tunnelName ?? undefined} />
                        )}
                    </ResizablePanel>
                </ResizablePanelGroup>

                {/* Mobile-only full-screen Files view */}
                <div className={`md:hidden absolute inset-0 bg-card rounded-lg border border-border flex flex-col transition-opacity duration-200 ${mainView === "files" ? "opacity-100 z-30 pointer-events-auto" : "opacity-0 pointer-events-none z-0"}`}>
                    {isDesktop === false && mainView === "files" && username && accessToken && (
                        <FileManagerPanel key={username} serverId={serverId} username={username} accessToken={accessToken} initialPath={syncedPath} deviceName={tunnelName ?? undefined} />
                    )}
                </div>
            </div>

            <MobileKeyboard
                controller={keyboardController}
                mode={keyboardMode}
                setMode={setKeyboardMode}
                isVisible={mainView === "terminal"}
                expanded={keyboardExpanded}
                setExpanded={setKeyboardExpanded}
                areaRef={kbAreaRef}
            />

            <Modal isOpen={serviceKeyModalOpen} onClose={() => setServiceKeyModalOpen(false)} title={t("terminal.serviceKeys")} icon={<KeyRound />} size="lg">
                {loadingServiceKeys ? (
                    <div className="flex justify-center py-8">
                        <Loader2 className="size-6 animate-spin text-primary" />
                    </div>
                ) : serviceKeysHidden ? (
                    <Callout tone="info">{t("terminal.serviceKeysManagersOnly")}</Callout>
                ) : (serviceKeys as { key?: string; public_key?: string; host_friendly_name?: string; name?: string }[]).length === 0 ? (
                    <p className="text-sm text-muted-foreground text-center py-8">{t("terminal.noServiceKeys")}</p>
                ) : (
                    <div className="space-y-3">
                        {(serviceKeys as { key?: string; public_key?: string; host_friendly_name?: string; name?: string }[]).map((sk, idx) => (
                            <div key={idx} className="min-w-0 overflow-hidden rounded-xl bg-surface p-3.5 ring-1 ring-inset ring-border/80">
                                <div className="mb-2 flex items-center justify-between gap-2">
                                    <h4 className="text-sm text-foreground">{sk.host_friendly_name || sk.name || t("terminal.serviceKeyN", { n: idx + 1 })}</h4>
                                    <Button variant="ghost" size="xs" onClick={() => navigator.clipboard.writeText(sk.key || sk.public_key || "")} className="text-primary hover:text-primary">
                                        <Copy /> {t("common.copy")}
                                    </Button>
                                </div>
                                <div className="rounded-lg bg-card p-2.5 ring-1 ring-inset ring-border/60">
                                    <code className="block max-w-full break-all whitespace-pre-wrap font-mono text-[0.75rem] leading-relaxed text-muted-foreground">{sk.key || sk.public_key || "—"}</code>
                                </div>
                            </div>
                        ))}
                    </div>
                )}
            </Modal>
        </>
    );
}
