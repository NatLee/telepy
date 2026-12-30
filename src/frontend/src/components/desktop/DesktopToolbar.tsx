"use client";

/**
 * 連線中的遠端桌面工具列（RDP / VNC 與 RustDesk 同一條；全螢幕時由 ConnectionBar 變成頂端的連線列）。
 * 左邊：哪一台、協定與埠、連了多久、延遲。右邊：常用的一鍵動作（貼上、送出文字、聲音、檔案）→「設定」→ 說明、全螢幕、中斷。
 * 調整的東西全在「設定」面板裡（DesktopSettingsPanel）。手機兩行：第一行是目標與中斷，第二行是按鈕，放不下的收進「更多」。
 * The remote desktop's toolbar while connected (one for RDP / VNC and RustDesk; in full screen ConnectionBar turns it into
 * the bar at the top edge). Left: which device, protocol and port, how long, how fast. Right: the one-click actions
 * (paste, type text, sound, files), then Settings, then help, full screen and disconnect. Everything adjustable is in the
 * Settings panel (DesktopSettingsPanel). Phones get two rows, target and Disconnect first, the rest behind "More".
 */
import React from "react";
import { ChevronDown, ClipboardPaste, FolderOpen, Info, Keyboard, Maximize2, Minimize2, MonitorX, MoreHorizontal, Shrink, TextCursorInput } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/section";
import { DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { ConnectionBar } from "@/components/remote/ConnectionBar";
import { SessionName, TOOL, TOOL_LABEL } from "@/components/flow/SessionBar";
import { StatusDot } from "@/components/tunnels/TunnelStatus";
import type { Immersive } from "@/hooks/useImmersive";
import { formatElapsed } from "@/lib/desktop";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/* 卡片夠寬（59rem，看的是卡片不是視窗：側欄旁、字級放大時卡片比視窗窄得多）工具列才一行：目標名稱讓位（截斷），按鈕不換行。
 * 不夠寬就維持兩行；一行模式也允許換行：真的放不下時寧可多一行，也不能把後面的按鈕（中斷連線）裁掉。
 * One row only when the card is wide enough (59rem — the card, not the window: beside the sidebar and at a large
 * display size the card is much narrower): the target name gives way (truncates). Narrower
 * cards keep two rows, and even the one-row bar may wrap: a second row beats cutting off its last button (Disconnect). */
const BAR = "flex flex-wrap items-center gap-x-1 gap-y-2 border-b border-border bg-card px-3 py-2 @min-[59rem]:gap-x-1.5";
/** 全螢幕的連線列：一律可以換行、置中（字級放大時一行放不下，連線列又不能比螢幕寬）。
 * The connection bar in full screen: always free to wrap, centred (at a large display size one row doesn't fit, and the bar can't be wider than the screen). */
const BAR_FULL = "flex flex-wrap items-center justify-center gap-x-1 gap-y-2 border-b border-border px-3 py-2 sm:gap-x-1.5";
/** 連線時間：預留到「59:59」的寬度（5 個字 + chip 的左右邊距），9s → 10s → 1:00 不會一路把旁邊的東西往右推。
 * The elapsed time keeps room for "59:59" (five characters plus the chip's padding), so 9s → 10s → 1:00 never pushes its neighbours. */
const ELAPSED = "shrink-0 min-w-[calc(5ch+0.75rem)] justify-center";
/** 手機上收進「更多」選單的按鈕。/ Buttons that move into the "More" menu on phones. */
const WIDE = `${TOOL} max-sm:hidden`;

interface Props {
    view: Immersive;
    /** 全螢幕時連線列底下那行。/ The line under the bar in full screen. */
    note: string | null;
    /** 工具列下面的列（手勢說明、遠端剪貼簿）。/ Rows under the toolbar (gesture hint, remote clipboard). */
    below: React.ReactNode;
    focusPicture: () => void;
    connected: boolean;
    /** 正在框選區域：會動到畫面的按鈕先停用。/ An area is being selected: buttons that act on the picture are off. */
    selecting: boolean;
    name: string;
    /** 名稱後面的灰字（「VNC 5901」）與滑鼠停上去的完整位址。/ The grey text after the name ("VNC 5901") and the full address on hover. */
    detail: string;
    title: string;
    elapsedMs: number | null;
    stats: React.ReactNode;
    /** 觸控裝置的鍵盤鈕與指標模式。/ The keyboard and pointer-mode buttons of touch devices. */
    touchTools: React.ReactNode;
    coarse: boolean;
    onType: () => void;
    /** null = 這種畫面不送（VNC）。/ null = not sent this way (VNC). */
    onCtrlAltDel: (() => void) | null;
    /** null = 剪貼簿關著，或兩邊自動同步（RustDesk）。/ null = the clipboard is off, or syncs by itself (RustDesk). */
    onPaste: (() => void) | null;
    sound: React.ReactNode;
    files: { open: boolean; allowed: boolean; toggle: () => void } | null;
    settings: React.ReactNode;
    onInfo: () => void;
    onEnd: () => void;
}

export function DesktopToolbar({ view, note, below, focusPicture, connected, selecting, name, detail, title, elapsedMs, stats, touchTools, coarse, onType, onCtrlAltDel, onPaste, sound, files, settings, onInfo, onEnd }: Props) {
    const { t } = useI18n();
    const off = !connected || selecting;
    // 觸控裝置多兩顆按鈕、RustDesk 多一顆「檔案」：字和埠號要更寬才放，不然擠掉的是裝置名稱。
    // Touch devices have two more buttons and RustDesk has Files: the words and the port need more room, or the device's name is what gives way.
    const tight = coarse || files !== null;
    const words = tight ? "hidden @min-[84rem]:inline" : TOOL_LABEL;
    const endButton = (className: string) => (
        <Button size="sm" variant="destructive" className={className} onClick={onEnd} title={t("desktop.disconnect")} aria-label={t("desktop.disconnect")}>
            <MonitorX size={15} /> <span className="hidden @sm:inline">{t("desktop.disconnect")}</span>
        </Button>
    );
    // 只有「送出文字」一項、又不是觸控裝置（VNC）：不必開選單，直接一顆按鈕；窄視窗仍收進選單。
    // With nothing but "Type text" in it and no touch screen (VNC) there is no menu, just the button; narrow windows keep the menu.
    const direct = !coarse && !onCtrlAltDel;
    // 觸控裝置上鍵盤圖示給了鍵盤鈕，這顆改成「更多」。/ On touch devices the keyboard icon belongs to the keyboard button, so this one reads "More".
    const menuTitle = t(coarse ? "desktop.more" : "desktop.keyboard.menu");
    const typeLabel = t("desktop.keyboard.typeText");
    const fullLabel = t(view.full ? "desktop.exitFullscreen" : "desktop.fullscreen");
    return (
        <ConnectionBar full={view.full} className={view.full ? BAR_FULL : BAR} note={note} onHidden={focusPicture} below={below}>
            {/* 一行時：起點只算 10rem（名稱太長時先截斷，不是先換行），再拿走剩下的空間直到放得下整個名稱。
                In one row it starts at 10rem (a long name truncates before anything wraps), then takes the free space until the whole name fits. */}
            <div className="flex min-w-0 basis-full items-center gap-2 @min-[59rem]:max-w-max @min-[59rem]:grow-999 @min-[59rem]:basis-40">
                <SessionName dot={<StatusDot online={connected} />} name={name} detail={<span className={tight ? "@min-[59rem]:hidden @min-[84rem]:inline" : undefined}>{detail}</span>} title={title} />
                {elapsedMs !== null && <Chip mono className={ELAPSED}>{formatElapsed(elapsedMs / 1000)}</Chip>}
                {endButton("ml-auto shrink-0 @min-[59rem]:hidden")}
            </div>
            {stats}
            <span className="flex-1" />
            {touchTools}
            {onPaste && (
                <Button size="sm" variant="ghost" className={WIDE} onClick={onPaste} disabled={off} title={t("desktop.pasteTitle")} aria-label={t("desktop.paste")}>
                    <ClipboardPaste size={15} /> <span className={words}>{t("desktop.paste")}</span>
                </Button>
            )}
            {direct && (
                <Button size="sm" variant="ghost" className={WIDE} onClick={onType} disabled={off} title={typeLabel} aria-label={typeLabel}>
                    <TextCursorInput size={15} /> <span className={words}>{typeLabel}</span>
                </Button>
            )}
            <DropdownMenu>
                <DropdownMenuTrigger asChild>
                    <Button size="sm" variant="ghost" className={cn(TOOL, direct && "sm:hidden")} disabled={off} title={menuTitle} aria-label={menuTitle}>
                        {coarse ? <MoreHorizontal size={15} /> : <Keyboard size={15} />} <span className={words}>{menuTitle}</span>
                        <ChevronDown size={13} className="hidden text-muted-foreground sm:block" aria-hidden />
                    </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" collisionPadding={8} className="w-[min(18rem,calc(100vw-1rem))]">
                    <DropdownMenuItem onSelect={onType}>
                        <TextCursorInput size={14} /> {typeLabel}
                    </DropdownMenuItem>
                    {onCtrlAltDel && (
                        <DropdownMenuItem onSelect={onCtrlAltDel}>
                            <Keyboard size={14} /> Ctrl+Alt+Del
                        </DropdownMenuItem>
                    )}
                    {/* 手機上從工具列收進來的。/ What leaves the toolbar for the menu on phones. */}
                    <div className="sm:hidden">
                        <DropdownMenuSeparator />
                        {files && (
                            <DropdownMenuCheckboxItem checked={files.open} disabled={!files.allowed} onCheckedChange={files.toggle}>
                                {t("desktop.files.button")}
                            </DropdownMenuCheckboxItem>
                        )}
                        {onPaste && (
                            <DropdownMenuItem onSelect={onPaste}>
                                <ClipboardPaste size={14} /> {t("desktop.paste")}
                            </DropdownMenuItem>
                        )}
                        <DropdownMenuItem onSelect={onInfo}>
                            <Info size={14} /> {t("desktop.howItWorks")}
                        </DropdownMenuItem>
                        <DropdownMenuItem onSelect={view.toggleFull}>
                            {view.full ? <Minimize2 size={14} /> : <Maximize2 size={14} />} {fullLabel}
                        </DropdownMenuItem>
                        {view.mode === "fill" && (
                            <DropdownMenuItem onSelect={() => view.setFill(false)}>
                                <Shrink size={14} /> {t("desktop.display.fillExit")}
                            </DropdownMenuItem>
                        )}
                    </div>
                </DropdownMenuContent>
            </DropdownMenu>
            {files && (
                <Button size="sm" variant={files.open ? "secondary" : "ghost"} className={WIDE} onClick={files.toggle} disabled={!connected || !files.allowed} aria-pressed={files.open} aria-label={t("desktop.files.button")} title={files.allowed ? t("desktop.files.button") : t("desktop.files.err.disabled")}>
                    <FolderOpen size={15} /> <span className={words}>{t("desktop.files.button")}</span>
                </Button>
            )}
            {sound}
            {settings}
            {view.mode === "fill" && (
                <Button size="sm" variant="secondary" className={WIDE} onClick={() => view.setFill(false)} title={t("desktop.display.fillExit")} aria-label={t("desktop.display.fillExit")}>
                    <Shrink size={15} /> <span className={words}>{t("desktop.display.fillExit")}</span>
                </Button>
            )}
            <Button size="sm" variant="ghost" className={WIDE} onClick={onInfo} title={t("desktop.howItWorks")} aria-label={t("desktop.howItWorks")}>
                <Info size={15} />
            </Button>
            <Button size="sm" variant={view.full ? "secondary" : "ghost"} className={view.full ? TOOL : WIDE} onClick={view.toggleFull} title={fullLabel} aria-label={fullLabel}>
                {view.full ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
                {view.full && <span className="hidden sm:inline">{fullLabel}</span>}
            </Button>
            {/* 跟上面那一顆同一個寬度換手（59rem）：用別的數字，中間那一段會兩顆一起出現，或一顆都沒有。
                It takes over from the one above at the same width (59rem): with another number, both show in between, or neither. */}
            {endButton("@max-[59rem]:hidden")}
        </ConnectionBar>
    );
}
