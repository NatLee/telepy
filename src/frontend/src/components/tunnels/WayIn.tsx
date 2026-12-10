"use client";

/**
 * 裝置怎麼連 Telepy：一律自動（先 SSH 的 port，被擋才走網頁的 port）；只有舊的裝置可能還設定成只走其中一個。
 * - `WayInLanes`：裝置與 Telepy 之間兩條平行的路——上面直接到 SSH 的 port，下面經網頁入口（Traefik 與前面的代理）到
 *   `/ws/gateway/`——依方式與「被擋」的假設標出走哪條、哪條備著、哪條被擋。只有直線與直角；寬的時候左右排，窄的時候上下排。
 * - `WayInInfoDialog`：「怎麼連的」——開關「SSH 的 port 被擋 / 網頁的 port 被擋」看圖怎麼變、網路上看得到什麼；還不是
 *   自動的裝置，下面可以改成自動。
 * How a device reaches Telepy: always automatic (the SSH port, the web port when that is blocked); only older devices
 * may still be set up for one port. The two-lane diagram (the SSH port straight on top, the web entrance to
 * `/ws/gateway/` below) lit by the way and the "what if" blocks, and the "how it connects" dialog with the what-if
 * switches and what the network sees; a device not on automatic yet can switch from there.
 */
import React, { useState } from "react";
import { Globe, Server, XCircle } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Switch } from "@/components/ui/switch";
import { TelepyGlyph } from "@/components/brand/TelepyGlyph";
import { TransportVisibility, useHttps } from "@/components/tunnels/TransportVisibility";
import { useReducedMotion } from "@/hooks/useReducedMotion";
import { WAY_IN_KEY, type WayInSetup } from "@/lib/deviceInstall";
import { NOTHING_BLOCKED, outcome, outcomeKey, wayPicture, type Blocked, type LaneState } from "@/lib/wayIn";
import { wayInOf } from "@/lib/devicePlatforms";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";
import type { Tunnel } from "@/types/tunnel";

const LANE_TONE: Record<LaneState, string> = {
    used: "text-success",
    standby: "text-muted-foreground",
    blocked: "text-destructive",
    unused: "text-muted-foreground/35",
};

const LANE_DASH: Record<LaneState, string> = { used: "7 5", standby: "4 5", blocked: "2 6", unused: "1 6" };

const LANE_TEXT: Record<LaneState, TranslationKey> = {
    used: "wayIn.state.used",
    standby: "wayIn.state.standby",
    blocked: "wayIn.state.blocked",
    unused: "wayIn.state.unused",
};

/** 「SSH」/「SSH over WSS」（Telepy 走 http 時 WS）：跟列表上的標籤同一套字。/ The list badge's own words. */
export function viaLabelKey(way: WayInSetup, https: boolean): TranslationKey {
    if (way === "ssh") return "platforms.via.ssh";
    if (way === "websocket") return https ? "platforms.via.wss" : "platforms.via.ws";
    return https ? "wayIn.via.autoWss" : "wayIn.via.autoWs";
}

/** 一段直線；被擋時中間一個 ✗。/ One straight line; a ✗ in the middle when blocked. */
function LaneLine({ state, vertical }: { state: LaneState; vertical?: boolean }) {
    const motion = !useReducedMotion();
    const animate = motion && state === "used";
    return (
        <span className={cn("relative flex shrink-0 items-center justify-center", vertical ? "w-4 self-stretch" : "h-4 w-full")} aria-hidden>
            {/* 直的那條絕對定位：不然 SVG 會照 viewBox 的比例自己長出 200px 高，把整張圖撐長。
                The vertical line is absolutely placed: otherwise the SVG takes 200 px of height from its viewBox ratio. */}
            <svg className={cn(vertical ? "absolute inset-y-0 left-0.5 h-full w-3" : "h-3 w-full", LANE_TONE[state])} viewBox={vertical ? "0 0 6 100" : "0 0 100 6"} preserveAspectRatio="none">
                <line
                    x1={vertical ? 3 : 0}
                    y1={vertical ? 0 : 3}
                    x2={vertical ? 3 : 100}
                    y2={vertical ? 100 : 3}
                    stroke="currentColor"
                    strokeWidth={state === "used" ? 2.5 : 2}
                    strokeDasharray={LANE_DASH[state]}
                    vectorEffect="non-scaling-stroke"
                >
                    {animate && <animate attributeName="stroke-dashoffset" values="48;0" dur="2s" repeatCount="indefinite" />}
                </line>
            </svg>
            {state === "blocked" && <XCircle size={16} className="absolute rounded-full bg-card text-destructive" />}
        </span>
    );
}

/** 一條路的說明：順序（自動時）+ 名稱 + 埠，下面是狀態。/ A lane's label: order (automatic), name, port; the state below. */
function LaneText({ order, title, mono, state, center, stack }: { order?: string; title: string; mono?: string; state?: LaneState; center?: boolean; /** 窄版：port 放下一行，標題才不會被擠成一字一行。/ Narrow: the port on its own line, so the title isn't squeezed. */ stack?: boolean }) {
    const { t } = useI18n();
    return (
        <span className={cn("flex min-w-0 flex-col gap-0.5 text-xs leading-tight", center && "items-center text-center")}>
            {/* keep-all：「SSH ポート」先在空格斷，不切在片假名中間；真的放不下才隨處斷。/ Break at the space first, not inside a word; anywhere only when it can't fit. */}
            <span className="text-foreground [overflow-wrap:anywhere] [word-break:keep-all]">
                {order && <span className="mr-1 tabular-nums">{order}</span>}
                {title}
                {mono && <span className={cn("font-mono text-muted-foreground", stack ? "block" : "ml-1")}>{mono}</span>}
            </span>
            {state && <span className={cn(state === "unused" ? "text-muted-foreground/70" : LANE_TONE[state])}>{t(LANE_TEXT[state])}</span>}
        </span>
    );
}

/** 兩端：裝置 / Telepy。寬的時候直的置中，窄的時候橫的。/ The two ends; centred and upright when wide, one row when narrow. */
function EndTile({ brand, title, sub, row }: { brand?: boolean; title: string; sub: string; row?: boolean }) {
    return (
        <div className={cn("flex min-w-0 items-center gap-2 rounded-xl border border-border bg-card p-2.5", row ? "flex-row" : "h-full flex-col justify-center text-center")}>
            <span className={cn("grid size-9 shrink-0 place-items-center rounded-lg", brand ? "bg-brand-gradient text-white" : "bg-muted text-foreground")} aria-hidden>
                {brand ? <TelepyGlyph size={20} /> : <Server size={18} />}
            </span>
            <span className="min-w-0">
                <span className="block text-sm leading-tight text-foreground">{title}</span>
                <span className="block text-xs leading-snug text-muted-foreground [overflow-wrap:anywhere]">{sub}</span>
            </span>
        </div>
    );
}

/** 網頁入口（Traefik，前面可能還有代理）；不走這條時淡掉。/ The web entrance; faded when its lane is not used. */
function EntranceTile({ state }: { state: LaneState }) {
    const { t } = useI18n();
    return (
        <div className={cn("flex min-w-0 items-center gap-2 rounded-lg border bg-card px-2 py-1.5", state === "used" ? "border-success/50" : state === "blocked" ? "border-destructive/60" : "border-border", state === "unused" && "opacity-45")}>
            <Globe size={15} className="shrink-0 text-muted-foreground" aria-hidden />
            <span className="min-w-0 text-xs leading-tight">
                <span className="block text-foreground">{t("wayIn.entry")}</span>
                <span className="block text-muted-foreground [overflow-wrap:anywhere]">{t("wayIn.entrySub")}</span>
            </span>
        </div>
    );
}

interface LanesProps {
    way: WayInSetup;
    blocked?: Blocked;
    /** Telepy 的 SSH port（有的話寫在線上）。/ Telepy's SSH port, shown on the line when known. */
    sshPort?: string | null;
    className?: string;
}

/**
 * 兩條路的圖：寬（≥ 36rem 的容器）時裝置在左、Telepy 在右，兩條橫線上下並排；窄時裝置在上、Telepy 在下，兩條直線左右並排。
 * The two-lane diagram: device left / Telepy right with two horizontal lanes when the container is wide, device on top /
 * Telepy below with two vertical lanes when narrow.
 */
export function WayInLanes({ way, blocked = NOTHING_BLOCKED, sshPort, className }: LanesProps) {
    const { t } = useI18n();
    const https = useHttps();
    const o = outcome(way, blocked);
    const auto = way === "auto";
    const sshTitle = t("wayIn.lane.ssh");
    const sshMono = sshPort ? `:${sshPort}` : undefined;
    const webTitle = t(https ? "wayIn.lane.web" : "wayIn.lane.webHttp");
    const deviceSub = t(way === "ssh" ? "wayIn.deviceSsh" : "wayIn.deviceHelper");
    const device = t("deviceInstall.flow.device");
    const failed = o.via === null;
    return (
        <figure className={cn("@container space-y-3", className)} aria-label={t("wayIn.diagramAria", { way: t(WAY_IN_KEY[way]) })}>
            {/* 寬：五欄（裝置 ─ 線 ─ 入口 ─ 線 ─ Telepy），兩列。/ Wide: five columns, two rows. */}
            <div className="hidden items-center gap-y-3 @xl:grid" style={{ gridTemplateColumns: "minmax(0,8.5rem) minmax(0,1fr) minmax(0,9.5rem) minmax(0,1fr) minmax(0,8.5rem)" }}>
                <div className="self-stretch" style={{ gridColumn: 1, gridRow: "1 / span 2" }}>
                    <EndTile title={device} sub={deviceSub} />
                </div>
                <div className="flex flex-col items-center gap-1" style={{ gridColumn: "2 / 5", gridRow: 1 }}>
                    <LaneText order={auto ? "①" : undefined} title={sshTitle} mono={sshMono} center />
                    <LaneLine state={o.ssh} />
                    <LaneText title="" state={o.ssh} center />
                </div>
                <div className="flex flex-col items-center gap-1" style={{ gridColumn: 2, gridRow: 2 }}>
                    <LaneText order={auto ? "②" : undefined} title={webTitle} center />
                    <LaneLine state={o.web} />
                    <LaneText title="" state={o.web} center />
                </div>
                <div style={{ gridColumn: 3, gridRow: 2 }}>
                    <EntranceTile state={o.web} />
                </div>
                <div className="flex flex-col items-center gap-1" style={{ gridColumn: 4, gridRow: 2 }}>
                    <LaneText title="/ws/gateway/" center />
                    <LaneLine state={o.web} />
                    <span className="text-xs leading-tight">&nbsp;</span>
                </div>
                <div className="self-stretch" style={{ gridColumn: 5, gridRow: "1 / span 2" }}>
                    <EndTile brand title="Telepy" sub={t("wayIn.gateway")} />
                </div>
            </div>
            {/* 窄：兩欄（左 SSH 的 port、右網頁的 port），裝置在上、Telepy 在下。/ Narrow: two columns, device on top. */}
            <div className="grid gap-x-3 @xl:hidden" style={{ gridTemplateColumns: "minmax(0,1fr) minmax(0,1fr)" }}>
                <div style={{ gridColumn: "1 / span 2", gridRow: 1 }}>
                    <EndTile row title={device} sub={deviceSub} />
                </div>
                <div className="flex min-h-40 gap-2 pl-5" style={{ gridColumn: 1, gridRow: "2 / span 3" }}>
                    <LaneLine state={o.ssh} vertical />
                    <span className="self-center">
                        <LaneText order={auto ? "①" : undefined} title={sshTitle} mono={sshMono} state={o.ssh} stack />
                    </span>
                </div>
                <div className="flex min-h-14 gap-2 py-1.5 pl-5" style={{ gridColumn: 2, gridRow: 2 }}>
                    <LaneLine state={o.web} vertical />
                    <span className="self-center">
                        <LaneText order={auto ? "②" : undefined} title={webTitle} state={o.web} />
                    </span>
                </div>
                <div style={{ gridColumn: 2, gridRow: 3 }}>
                    <EntranceTile state={o.web} />
                </div>
                <div className="flex min-h-12 gap-2 py-1.5 pl-5" style={{ gridColumn: 2, gridRow: 4 }}>
                    <LaneLine state={o.web} vertical />
                    <span className="min-w-0 self-center font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">/ws/gateway/</span>
                </div>
                <div style={{ gridColumn: "1 / span 2", gridRow: 5 }}>
                    <EndTile row brand title="Telepy" sub={t("wayIn.gateway")} />
                </div>
            </div>
            <figcaption className={cn("rounded-md border px-3 py-2 text-sm", failed ? "border-destructive/40 bg-destructive/5 text-destructive" : "border-border bg-surface text-foreground")} role="status">
                {t(outcomeKey(way, blocked))}
            </figcaption>
        </figure>
    );
}

interface InfoProps {
    isOpen: boolean;
    onClose: () => void;
    /** 這台現在設定的方式（不知道 = null）。/ How the device is set up now (null = unknown). */
    current: WayInSetup | null | undefined;
    sshPort?: string | null;
    /** 有就在下面放「改成自動」（裝置分頁、還不是自動、可以換的時候）。/ When given, the footer offers to switch to automatic. */
    onSwitch?: () => void;
    deviceName?: string;
    /** 從列表的標籤開的：說一聲在哪裡換（只有擁有者 / Admin 能換）。/ Opened from the list badge: say where switching lives. */
    whereHint?: boolean;
    /**
     * 這台實際怎麼連（列表的 `way_in`）：有的話上面寫「設定的方式 / 現在」兩行，打開時的「如果被擋」照實際狀況（自動卻走
     * 網頁 port = SSH port 被擋），圖一打開就跟列表的標籤對得上。
     * The device's actual connection: when given, two lines "Set up as / Right now" on top, and the what-if switches start
     * from reality (automatic on the web port = the SSH port blocked), so the diagram matches the list badge.
     */
    tunnel?: Pick<Tunnel, "way_in" | "endpoint"> | null;
}

/**
 * 「裝置怎麼連 Telepy」：兩個「如果被擋」開關，圖跟著變；下面是網路上看得到什麼。圖畫的是這台設定的方式（新的裝置都是
 * 自動）；還不是自動、從裝置分頁開的話，下面可以改成自動。
 * "How a device reaches Telepy": flip the what-if blocks to watch the diagram; what the network sees below. The diagram
 * shows the way this device is set up (every new one is automatic); opened from the Device tab for a device not on
 * automatic yet, the footer switches it.
 */
export function WayInInfoDialog({ isOpen, onClose, current, sshPort, onSwitch, deviceName, whereHint, tunnel }: InfoProps) {
    const { t } = useI18n();
    const https = useHttps();
    const seen = tunnel ? wayInOf(tunnel, https) : null;
    const picture = seen ? wayPicture(current, seen) : null;
    const viaWords = seen ? t(seen.via === "ssh" ? "platforms.via.ssh" : seen.via === "wss" ? "platforms.via.wss" : "platforms.via.ws") : "";
    const viewed: WayInSetup = picture?.way ?? current ?? "auto";
    const [blocked, setBlocked] = useState<Blocked>(picture?.blocked ?? NOTHING_BLOCKED);
    // 開關是照現況預先打開、而且還沒被動過：說一聲為什麼是開的。/ Still on as preset from reality: say why it is on.
    const preset = !!picture && picture.way === viewed && (picture.blocked.ssh || picture.blocked.web) && blocked.ssh === picture.blocked.ssh && blocked.web === picture.blocked.web;
    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("wayIn.title")}
            description={deviceName ? t("wayIn.descriptionFor", { name: deviceName }) : t("wayIn.description")}
            size="4xl"
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>
                        {t("common.close")}
                    </Button>
                    {onSwitch && (
                        <Button type="button" onClick={onSwitch}>
                            {t("deviceInstall.switch.startTo", { way: t(WAY_IN_KEY.auto) })}
                        </Button>
                    )}
                </>
            }
        >
            <div className="space-y-5 text-sm">
                {picture && (
                    <dl className="space-y-1 rounded-lg border border-border bg-surface px-3 py-2">
                        <div className="flex flex-wrap gap-x-3 gap-y-0.5">
                            <dt className="text-muted-foreground">{t("wayIn.tab.setup")}</dt>
                            <dd className="text-foreground">{current ? t(WAY_IN_KEY[current]) : t("deviceInstall.switch.wayUnknown")}</dd>
                        </div>
                        <div className="flex flex-wrap gap-x-3 gap-y-0.5">
                            <dt className="text-muted-foreground">{t("wayIn.tab.now")}</dt>
                            <dd className={cn("min-w-0", picture.status === "wayIn.now.liveFallback" ? "text-warning" : picture.status === "wayIn.now.offline" ? "text-muted-foreground" : "text-foreground")}>
                                {t(picture.status, { via: viaWords })}
                            </dd>
                        </div>
                    </dl>
                )}
                <div className="space-y-3">
                    {/* 開關只是模擬：明說只改圖、不動裝置，不然會被當成「把裝置的 port 擋掉」或「現在被擋」。
                        The switches are a simulation: say they only change the picture, or they read as blocking the
                        device's port or as a live status. */}
                    <div className="space-y-1.5 rounded-lg border border-dashed border-border px-3 py-2">
                        <p className="text-xs text-muted-foreground">{t("wayIn.whatIf")}</p>
                        <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
                            {/* 可以縮、可以換行：窄的手機放大時長的標籤不會被切掉。/ May shrink and wrap, so a long label isn't cut on a zoomed phone. */}
                            <Switch size="sm" className="min-w-0 shrink" checked={blocked.ssh} onCheckedChange={(v) => setBlocked((b) => ({ ...b, ssh: v }))}>
                                <span className="min-w-0">{t("wayIn.blockSsh")}</span>
                            </Switch>
                            <Switch size="sm" className="min-w-0 shrink" checked={blocked.web} onCheckedChange={(v) => setBlocked((b) => ({ ...b, web: v }))}>
                                <span className="min-w-0">{t("wayIn.blockWeb")}</span>
                            </Switch>
                        </div>
                        {preset && <p className="text-xs text-muted-foreground">{t("wayIn.whatIfPreset")}</p>}
                    </div>
                    <WayInLanes way={viewed} blocked={blocked} sshPort={sshPort} />
                </div>
                {current && current !== "auto" && <Callout tone="warning">{t("wayIn.notAuto", { way: t(WAY_IN_KEY[current]) })}</Callout>}
                <Callout tone="info" title={t("wayIn.safeTitle")}>
                    {t("wayIn.safeBody")}
                </Callout>
                <TransportVisibility selected={viewed} />
                <p className="text-xs text-muted-foreground">
                    {whereHint && <span className="block">{t("wayIn.whereToSwitch")}</span>}
                    {t("wayIn.laptopNote")}
                </p>
            </div>
        </Modal>
    );
}
