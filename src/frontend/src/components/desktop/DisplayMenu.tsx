"use client";

/**
 * 工具列的「顯示」選單（滑鼠也能用，guacd 和 RustDesk 的畫面共用）：− / 百分比 / +、塞進框裡 / 只縮不放 / 1:1、
 * 「解析度跟著視窗」的開關（和遠端瀏覽器同一句話；RDP 連線中就能切，其餘下次連線起生效）、
 * 這個 session 的解析度怎麼來的（一條鏈：螢幕 → 畫面框 → 向遠端要的 → 遠端，components/remote/ResolutionChain）、
 * HiDPI、全螢幕、「佔滿瀏覽器視窗」，以及前往偏好設定。
 * The toolbar's Display menu, shared by both viewers: zoom − / % / +, fit / shrink only / 1:1, where this session's
 * resolution comes from (a chain: screen → frame → asked for → remote), HiDPI, full screen, "fill the browser
 * window" and a link to the preferences.
 */
import React, { useEffect, useState } from "react";
import { ChevronDown, Info, Minus, Plus, Settings2, ZoomIn } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { Button } from "@/components/ui/button";
import {
    DropdownMenu,
    DropdownMenuCheckboxItem,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuRadioGroup,
    DropdownMenuRadioItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { openPreferences } from "@/components/layout/UserPreferencesModal";
import { ResolutionChain } from "@/components/remote/ResolutionChain";
import { HidpiInfoDialog } from "@/components/desktop/HidpiInfo";
import type { ChainInput } from "@/lib/resolutionChain";
import type { Immersive } from "@/hooks/useImmersive";
import type { ZoomInfo } from "@/hooks/useDesktopZoom";
import type { ZoomCommands } from "@/components/desktop/DesktopViewer";

/** 解析度鏈要的東西：量到的值、畫面框在螢幕上的位置、站台上限。/ What the resolution chain needs. */
export interface ChainView {
    input: ChainInput;
    at: { x: number; y: number } | null;
    max: number | null;
}

interface Props {
    info: ZoomInfo;
    /** 讀最新的 viewer（ref 在 render 之後才有）。/ Reads the current viewer's commands. */
    commands: () => ZoomCommands | null | undefined;
    /** 現在量一次、組出解析度鏈（選單開著時每半秒問一次：切 HiDPI / 全螢幕後遠端要一下子才跟上）。
     * Measure now and build the chain; asked every half second while the menu is open, since the remote takes a moment to follow. */
    resolution: () => ChainView | null;
    /** null = 這種畫面沒有 HiDPI 選項（RustDesk）。/ null = no HiDPI choice for this viewer (RustDesk). */
    hidpi: boolean | null;
    onHidpi: (on: boolean) => void;
    /** 「解析度跟著視窗」：目前的選擇、能不能改、下面那行說明。/ "Resolution follows the window": the choice, whether it can change, and the line under it. */
    follow: { checked: boolean; onChange?: (on: boolean) => void; note: string | null };
    /** 版面：頁面裡 / 佔滿視窗 / 全螢幕。/ The layout: in the page, filling the window, full screen. */
    view: Immersive;
    disabled?: boolean;
    className?: string;
}

export function DisplayMenu({ info, commands, resolution, hidpi, onHidpi, follow, view, disabled, className }: Props) {
    const { t } = useI18n();
    const [open, setOpen] = useState(false);
    const [chain, setChain] = useState<ChainView | null>(null);
    // 「HiDPI 是什麼」的說明：放在選單外面（選單一關，裡面的東西就卸載了）。/ The HiDPI explanation lives outside the menu, which unmounts its content on closing.
    const [hidpiInfo, setHidpiInfo] = useState(false);
    useEffect(() => {
        if (!open) return;
        const id = setInterval(() => setChain(resolution()), 500);
        return () => clearInterval(id);
    }, [open, resolution]);
    const mode = info.mode === "scale" ? "" : info.mode;
    const small = "grid size-8 place-items-center rounded-md text-foreground hover:bg-muted disabled:text-muted-foreground/50 disabled:hover:bg-transparent";
    return (
        <>
        <DropdownMenu open={open} onOpenChange={(o) => { if (o) setChain(resolution()); setOpen(o); }}>
            <DropdownMenuTrigger asChild>
                <Button size="sm" variant="ghost" className={className} disabled={disabled} title={t("desktop.display.menu")}>
                    <ZoomIn size={15} aria-hidden />
                    <span className="inline-block min-w-[4ch] text-right font-mono text-xs tabular-nums">{info.percent}%</span>
                    <ChevronDown size={13} className="hidden text-muted-foreground sm:block" aria-hidden />
                </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" collisionPadding={8} className="w-[min(20rem,calc(100vw-1rem))]">
                <DropdownMenuLabel>{t("desktop.display.menu")}</DropdownMenuLabel>
                {/* 放大縮小不關選單（一直按 +）。/ The zoom buttons keep the menu open. */}
                <div className="flex items-center justify-between gap-2 px-2 py-1" role="group" aria-label={t("desktop.zoom.label")}>
                    <button type="button" className={small} onClick={() => commands()?.zoomOut()} disabled={!info.canZoomOut} aria-label={t("desktop.zoom.out")} title={t("desktop.zoom.out")}>
                        <Minus size={15} aria-hidden />
                    </button>
                    <span className="min-w-14 text-center font-mono text-sm tabular-nums text-foreground" aria-live="polite">{info.percent}%</span>
                    <button type="button" className={small} onClick={() => commands()?.zoomIn()} disabled={!info.canZoomIn} aria-label={t("desktop.zoom.in")} title={t("desktop.zoom.in")}>
                        <Plus size={15} aria-hidden />
                    </button>
                </div>
                <DropdownMenuRadioGroup value={mode} onValueChange={(v) => commands()?.setMode(v as "fit" | "shrink" | "actual")}>
                    <DropdownMenuRadioItem value="fit" onSelect={(e) => e.preventDefault()}>
                        <span className="flex-1">{t("desktop.display.scale.fit")}</span>
                        <span className="font-mono text-xs text-muted-foreground">{info.fitPercent}%</span>
                    </DropdownMenuRadioItem>
                    <DropdownMenuRadioItem value="shrink" onSelect={(e) => e.preventDefault()}>
                        {t("desktop.display.scale.shrink")}
                    </DropdownMenuRadioItem>
                    <DropdownMenuRadioItem value="actual" onSelect={(e) => e.preventDefault()}>
                        <span className="flex-1">{t("desktop.display.scale.actual")}</span>
                        <span className="font-mono text-xs text-muted-foreground">100%</span>
                    </DropdownMenuRadioItem>
                </DropdownMenuRadioGroup>
                <DropdownMenuSeparator />
                <DropdownMenuCheckboxItem checked={follow.checked} disabled={!follow.onChange} onCheckedChange={follow.onChange} onSelect={(e) => e.preventDefault()}>
                    {/* 這一項就是解析度那一段的標題（下面接解析度鏈），沒有要說的就只有一行：選單在 1366×768 的螢幕上要放得下。
                        This item heads the resolution block (the chain follows) and is one line unless there is something to say: the menu has to fit a 1366×768 screen. */}
                    <span className="block">
                        <span className="block">{t("remoteView.follow.label")}</span>
                        {follow.note && <span className="block text-xs text-muted-foreground">{follow.note}</span>}
                    </span>
                </DropdownMenuCheckboxItem>
                {chain && <ResolutionChain input={chain.input} at={chain.at} percent={info.percent} max={chain.max} className="px-2 pb-1.5" />}
                {hidpi !== null && (
                    // ⓘ 疊在這一列的右上角（標題那一行），說明文字照樣用整列的寬度，選單才不會多一行。
                    // The ⓘ sits over the row's top-right corner (the label's line), so the hint keeps the full width and the menu grows no taller.
                    <div className="relative">
                        <DropdownMenuCheckboxItem checked={hidpi} onCheckedChange={onHidpi} onSelect={(e) => e.preventDefault()}>
                            <span className="block">
                                <span className="block pr-7">{t("desktop.display.hidpi")}</span>
                                <span className="block text-xs text-muted-foreground">{t("desktop.display.hidpiMenuHint")}</span>
                            </span>
                        </DropdownMenuCheckboxItem>
                        <button
                            type="button"
                            className="absolute right-1 top-1 grid size-6 place-items-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground"
                            onClick={() => { setOpen(false); setHidpiInfo(true); }}
                            title={t("desktop.hidpi.what")}
                            aria-label={t("desktop.hidpi.what")}
                        >
                            <Info size={15} aria-hidden />
                        </button>
                    </div>
                )}
                <DropdownMenuSeparator />
                <DropdownMenuCheckboxItem checked={view.full} onCheckedChange={(on) => (on ? view.enterFull() : view.exitFull())}>
                    {t("desktop.fullscreen")}
                </DropdownMenuCheckboxItem>
                <DropdownMenuCheckboxItem checked={view.fill} onCheckedChange={view.setFill} disabled={view.kind === "native" || view.kind === "window"}>
                    {t("desktop.display.fill")}
                </DropdownMenuCheckboxItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={() => openPreferences("desktop")}>
                    <Settings2 size={14} /> {t("desktop.display.settings")}
                </DropdownMenuItem>
            </DropdownMenuContent>
        </DropdownMenu>
        <HidpiInfoDialog isOpen={hidpiInfo} onClose={() => setHidpiInfo(false)} max={chain?.max ?? null} />
        </>
    );
}
