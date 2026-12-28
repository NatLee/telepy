"use client";

/**
 * 連線中的「設定」：一塊蓋在畫面上的直式面板（畫面框的大小不變：RDP 的解析度跟著框走，框一變遠端就跟著變）。
 * 由上往下：看哪個螢幕 → 縮放 → 解析度（跟不跟視窗、怎麼來的一條鏈、HiDPI）→ 鍵盤 → 下次連線才生效的（畫質、剪貼簿、聲音）。
 * 馬上生效的和下次才生效的分開寫，不用猜。RDP / VNC 與 RustDesk 共用；沒有的項目就不給（null）。
 * Settings while connected: one vertical panel laid over the picture (the picture's frame keeps its size; RDP's resolution
 * follows that frame, so a panel beside it would resize the remote). Downwards: which screen, zoom, resolution (follow the
 * window, the chain it comes from, HiDPI), keyboard, then what only the next connection takes (quality, clipboard, sound).
 * What applies now and what applies next time are kept apart. Shared by RDP / VNC and RustDesk; what a way lacks is null.
 */
import React, { useEffect, useId, useRef, useState } from "react";
import { ChevronDown, Crop, Info, Minus, Plus, RefreshCw, Settings2, XCircle } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Segmented } from "@/components/ui/segmented";
import { SelectBox } from "@/components/ui/select-box";
import { Switch } from "@/components/ui/switch";
import { SettingsButton } from "@/components/flow/SessionBar";
import { openPreferences } from "@/components/layout/UserPreferencesModal";
import { ResolutionChain } from "@/components/remote/ResolutionChain";
import { HidpiInfoDialog } from "@/components/desktop/HidpiInfo";
import { ClipboardField, QualityField, type PageActions, type PageState } from "@/components/desktop/DesktopFields";
import { sizeText, type ChainInput } from "@/lib/resolutionChain";
import type { Immersive } from "@/hooks/useImmersive";
import type { ZoomInfo } from "@/hooks/useDesktopZoom";
import type { ZoomCommands } from "@/components/desktop/DesktopViewer";

/** 解析度鏈要的東西：量到的值、畫面框在螢幕上的位置、站台上限。/ What the resolution chain needs. */
export interface ChainView {
    input: ChainInput;
    at: { x: number; y: number } | null;
    max: number | null;
}

/** 看哪個螢幕。選項是呼叫端給的 `<option>` / `<optgroup>`。/ Which screen; the options are the caller's `<option>` / `<optgroup>`. */
export interface ScreenPick {
    value: string;
    options: React.ReactNode;
    onPick: (value: string) => void;
    /** 框選自己的區域（VNC）。/ Drag out an area of your own (VNC). */
    area: { has: boolean; select: () => void; forget: () => void } | null;
    /** 重新偵測（裝置自己的桌面）。/ Detect again (the device's own desktop). */
    detect: { busy: boolean; run: () => void } | null;
    note: { text: string; bad: boolean } | null;
}

interface Props {
    state: PageState;
    actions: PageActions;
    screen: ScreenPick | null;
    info: ZoomInfo;
    /** 讀最新的 viewer（ref 在 render 之後才有）。/ Reads the current viewer's commands. */
    commands: () => ZoomCommands | null | undefined;
    /** 現在量一次、組出解析度鏈（開著時每半秒問一次：切 HiDPI / 全螢幕後遠端要一下子才跟上）。
     * Measure now and build the chain; asked every half second while open, since the remote takes a moment to follow. */
    resolution: () => ChainView | null;
    /** 「解析度跟著視窗」：目前的選擇、能不能改、下面那行說明。/ "Resolution follows the window": the choice, whether it can change, and the line under it. */
    follow: { checked: boolean; onChange?: (on: boolean) => void; note: string | null };
    /** RustDesk 的畫質連線中就生效、沒有 HiDPI 與 Ctrl 當 ⌘。/ RustDesk: quality applies live; no HiDPI, no Ctrl as ⌘. */
    rustdesk: boolean;
    /** 下次連線的聲音要不要問（RDP）。/ Whether the next connection's sound is a choice (RDP). */
    sound: boolean;
    view: Immersive;
    onOpen: () => void;
    /** 關上後把焦點還給畫面；false = 沒有給（觸控裝置：焦點就是鍵盤），焦點留在「設定」按鈕。/ Gives the focus back to the picture on closing; false = it did not (touch: focus is the keyboard), so the Settings button keeps it. */
    focusPicture: () => boolean;
    disabled?: boolean;
    className?: string;
}

/** 一個開關：名稱在左、開關在右，說明在下面。/ One switch: name left, switch right, hint below. */
function SwitchRow({ label, hint, checked, onChange, extra }: { label: string; hint?: string | null; checked: boolean; onChange?: (on: boolean) => void; extra?: React.ReactNode }) {
    return (
        <div>
            <div className="flex min-h-7 items-center gap-2">
                <span className="min-w-0 flex-1 text-sm text-foreground">
                    {label}
                    {extra}
                </span>
                <Switch size="sm" checked={checked} disabled={!onChange} onCheckedChange={(on) => onChange?.(on)} aria-label={label} />
            </div>
            {hint && <p className="pr-12 text-xs leading-relaxed text-muted-foreground">{hint}</p>}
        </div>
    );
}

const GROUP = "space-y-2.5 px-4 py-3";

export function DesktopSettingsPanel({ state, actions, screen, info, commands, resolution, follow, rustdesk, sound, view, onOpen, focusPicture, disabled, className }: Props) {
    const { t } = useI18n();
    const [open, setOpen] = useState(false);
    const [chain, setChain] = useState<ChainView | null>(null);
    const [why, setWhy] = useState(false);
    const nextId = useId();
    // 「HiDPI 是什麼」放在面板外面（面板一關，裡面的東西就卸載了）。/ The HiDPI explanation lives outside the panel, which unmounts its content on closing.
    const [hidpiInfo, setHidpiInfo] = useState(false);
    // 關上後要去的地方（對話框、框選）：等焦點先回到畫面才打開，那個對話框關上時焦點才會回到畫面，而不是掉在 body 上。
    // Where closing leads (a dialog, selecting an area). It opens once the focus is back on the picture, so that dialog in
    // turn gives the focus back to the picture and not to nothing.
    const next = useRef<(() => void) | null>(null);
    const leave = (then: () => void) => {
        next.current = then;
        setOpen(false);
    };
    // 面板關到一半就離開頁面或斷線：不用再開了。/ Left the page or disconnected while the panel was closing: nothing to open any more.
    useEffect(() => () => {
        next.current = null;
    }, []);
    useEffect(() => {
        if (!open) return;
        const id = setInterval(() => setChain(resolution()), 500);
        return () => clearInterval(id);
    }, [open, resolution]);
    const small = "grid size-7 place-items-center rounded-md text-foreground hover:bg-muted disabled:text-muted-foreground/50 disabled:hover:bg-transparent";
    return (
        <>
            <Popover modal open={open} onOpenChange={(o) => { if (o) { setChain(resolution()); onOpen(); } setOpen(o); }}>
                <PopoverTrigger asChild>
                    <SettingsButton className={className} disabled={disabled} />
                </PopoverTrigger>
                <PopoverContent
                    align="end"
                    collisionPadding={8}
                    aria-label={t("connect.settings")}
                    data-session-settings
                    className="w-[min(22rem,calc(100vw-1rem))] divide-y divide-border"
                    onCloseAutoFocus={(e) => {
                        if (focusPicture()) e.preventDefault();
                        const then = next.current;
                        next.current = null;
                        // 馬上接著開：中間有空檔的話，連點的第二下會點到遠端。/ Right away: with a gap, the second click of a double click would reach the remote.
                        then?.();
                    }}
                >
                    {screen && (
                        <div className={GROUP}>
                            <div className="flex items-center gap-3">
                                <span className="shrink-0 text-sm text-foreground">{t("desktop.screen.menu")}</span>
                                <SelectBox value={screen.value} onValueChange={screen.onPick} aria-label={t("desktop.screen.menu")} align="end" wrapValue className="h-auto min-h-8 min-w-0 flex-1 [&>button]:min-h-8">
                                    {screen.options}
                                </SelectBox>
                            </div>
                            {screen.note && <p className={cn("text-xs leading-relaxed", screen.note.bad ? "text-destructive" : "text-muted-foreground")}>{screen.note.text}</p>}
                            {(screen.area || screen.detect) && (
                                <div className="-mx-1.5 flex flex-wrap gap-x-1 gap-y-0.5">
                                    {screen.area && (
                                        <Button size="xs" variant="ghost" onClick={() => leave(screen.area!.select)}>
                                            <Crop /> {t(screen.area.has ? "desktop.screen.adjustArea" : "desktop.screen.selectArea")}
                                        </Button>
                                    )}
                                    {screen.area?.has && (
                                        <Button size="xs" variant="ghost" onClick={screen.area.forget}>
                                            <XCircle /> {t("desktop.screen.forgetArea")}
                                        </Button>
                                    )}
                                    {screen.detect && (
                                        <Button size="xs" variant="ghost" disabled={screen.detect.busy} onClick={screen.detect.run}>
                                            <RefreshCw className={screen.detect.busy ? "animate-spin" : undefined} /> {t("desktop.screen.detect")}
                                        </Button>
                                    )}
                                </div>
                            )}
                        </div>
                    )}
                    <div className={GROUP}>
                        <div className="flex items-center gap-1" role="group" aria-label={t("desktop.zoom.label")}>
                            <span className="flex-1 text-sm text-foreground">{t("desktop.zoom.label")}</span>
                            <button type="button" className={small} onClick={() => commands()?.zoomOut()} disabled={!info.canZoomOut} aria-label={t("desktop.zoom.out")} title={t("desktop.zoom.out")}>
                                <Minus size={15} aria-hidden />
                            </button>
                            <span className="min-w-[5ch] text-center font-mono text-sm tabular-nums text-foreground" aria-live="polite">{info.percent}%</span>
                            <button type="button" className={small} onClick={() => commands()?.zoomIn()} disabled={!info.canZoomIn} aria-label={t("desktop.zoom.in")} title={t("desktop.zoom.in")}>
                                <Plus size={15} aria-hidden />
                            </button>
                        </div>
                        {/* 自己放大縮小過（百分比）時三個都不亮。/ None of the three is lit once you zoomed by hand. */}
                        <Segmented<ZoomInfo["mode"]>
                            fullWidth
                            size="sm"
                            className="w-full"
                            aria-label={t("desktop.display.scale")}
                            value={info.mode}
                            onChange={(v) => { if (v !== "scale") commands()?.setMode(v); }}
                            options={[
                                { value: "fit", label: t("desktop.display.scale.fit") },
                                { value: "shrink", label: t("desktop.display.scale.shrink") },
                                { value: "actual", label: "1:1", title: t("desktop.display.scale.actual") },
                            ]}
                        />
                        <SwitchRow label={t("desktop.display.fill")} checked={view.fill} onChange={view.kind === "native" || view.kind === "window" ? undefined : (on) => { setOpen(false); view.setFill(on); }} />
                    </div>
                    <div className={GROUP}>
                        <SwitchRow label={t("remoteView.follow.label")} hint={follow.note} checked={follow.checked} onChange={follow.onChange} />
                        {chain && (
                            <div>
                                {/* 平常只有一行：遠端現在多大。點開才是整條鏈：面板一眼看得完，不用捲。/ One line as a rule, the remote's size now; the whole chain opens under it, so the panel fits without scrolling. */}
                                <button type="button" aria-expanded={why} onClick={() => setWhy((v) => !v)} className="-mx-1.5 flex w-[calc(100%+0.75rem)] items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs text-muted-foreground hover:bg-muted hover:text-foreground">
                                    <span className="font-mono tabular-nums">{chain.input.remote ? sizeText(chain.input.remote) : "—"}</span>
                                    <span className="flex-1">{t("desktop.settings.why")}</span>
                                    <ChevronDown size={14} className={cn("shrink-0 transition-transform", why && "rotate-180")} aria-hidden />
                                </button>
                                {why && <ResolutionChain input={chain.input} at={chain.at} percent={info.percent} max={chain.max} className="pt-2" />}
                            </div>
                        )}
                        {!rustdesk && (
                            <SwitchRow
                                label={t("desktop.display.hidpi")}
                                hint={t("desktop.display.hidpiMenuHint")}
                                checked={state.display.hidpi}
                                onChange={(on) => actions.setDisplay({ hidpi: on })}
                                extra={
                                    <button type="button" className="ml-1 inline-grid size-6 place-items-center rounded-md align-middle text-muted-foreground hover:bg-muted hover:text-foreground" onClick={() => leave(() => setHidpiInfo(true))} title={t("desktop.hidpi.what")} aria-label={t("desktop.hidpi.what")}>
                                        <Info size={14} aria-hidden />
                                    </button>
                                }
                            />
                        )}
                    </div>
                    {rustdesk ? (
                        <div className={GROUP}>
                            <QualityField state={state} actions={actions} hint={false} />
                        </div>
                    ) : (
                        <div className={GROUP}>
                            <SwitchRow label={t("desktop.keyboard.ctrlAsCmd")} hint={t("desktop.keyboard.ctrlAsCmdHint")} checked={state.ctrlAsCmd} onChange={(on) => actions.setCtrlMode(on ? "on" : "off")} />
                        </div>
                    )}
                    <div className={cn(GROUP, "bg-surface")} role="group" aria-labelledby={nextId}>
                        <p id={nextId} className="text-xs text-muted-foreground">{t("desktop.settings.next")}</p>
                        {!rustdesk && <QualityField state={state} actions={actions} hint={false} />}
                        <ClipboardField state={state} actions={actions} rustdesk={rustdesk} hint={false} />
                        {sound && <SwitchRow label={t("desktop.field.sound")} checked={state.audio} onChange={actions.setAudio} />}
                    </div>
                    <div className="px-4 py-2">
                        <Button size="xs" variant="ghost" className="-mx-1.5" onClick={() => leave(() => openPreferences("desktop"))}>
                            <Settings2 /> {t("desktop.display.settings")}
                        </Button>
                    </div>
                </PopoverContent>
            </Popover>
            <HidpiInfoDialog isOpen={hidpiInfo} onClose={() => setHidpiInfo(false)} max={chain?.max ?? null} />
        </>
    );
}
