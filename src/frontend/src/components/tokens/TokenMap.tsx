"use client";

/**
 * 建立 token 對話框右邊的「權限地圖」（個人與通道 token 共用）：一條由上往下的直線——拿著 token 的程式 ─ Telepy ─
 * 裝置 ┄ 裝置的區網 ┄ 網際網路。勾的權限代號直接畫在它作用的那一站，所以表單每一列不必再寫「在哪裡發生」。
 * 沒到的站是虛線、淡色；過了裝置的站用警告色；代理有目的地清單時寫「只到 …」。標題旁的 ⓘ 打開 `TokenGuide`。
 * 狀態來自 `lib/scopeMap`（有測試）；只用直線。
 * The token dialogs' permission map (personal and tunnel tokens): one straight line from top to bottom — the program
 * holding the token ─ Telepy ─ the device ┄ the device's network ┄ the internet. Each ticked permission's code is
 * drawn at the stop where it acts, so the form's rows no longer say where. Stops not reached are dashed and muted;
 * stops past the device take the warning tone; with a proxy destination list they say "Only …". The ⓘ beside the
 * title opens `TokenGuide`. States come from `lib/scopeMap` (tested); straight lines only.
 */
import React, { useState } from "react";
import { Globe, HardDrive, Info, Network, Server, type LucideIcon } from "lucide-react";
import { TelepyGlyph } from "@/components/brand/TelepyGlyph";
import { Button } from "@/components/ui/button";
import { TokenGuide } from "@/components/tokens/TokenGuide";
import { useI18n } from "@/lib/i18n";
import { destinationsShort } from "@/lib/proxyDestinations";
import { scopeMap } from "@/lib/scopeMap";
import { cn } from "@/lib/utils";

/** always = 一定到；device = 會登入裝置；beyond = 過了裝置（警告色）；off = 沒到（虛線）。
 *  always = always reached; device = logs in to the device; beyond = past the device (warning); off = not reached (dashed). */
type Tone = "always" | "device" | "beyond" | "off";

function Codes({ codes }: { codes: readonly string[] }) {
    return (
        <>
            {codes.map((c) => (
                <code key={c} translate="no" className="whitespace-nowrap rounded-sm bg-muted px-1 font-mono text-[0.6875rem] leading-[1.125rem] text-foreground/85" data-scope-code>
                    {c}
                </code>
            ))}
        </>
    );
}

function Stop({ icon: Icon, brand, title, tone, next, testId, children }: { icon?: LucideIcon; brand?: boolean; title: string; tone: Tone; next?: Tone; testId: string; children?: React.ReactNode }) {
    // 往下一站的線，顏色跟著下一站：每一站高度不同，所以由這一站的方塊中心往下畫到下一站的方塊中心（底部再多 1.375rem）。
    // The line to the next stop, in the next stop's tone: stops differ in height, so it runs down from this tile's
    // centre to the next tile's centre (this stop's bottom plus 1.375rem).
    const line = next === "beyond" ? "border-warning" : next === "off" ? "border-dashed border-border" : "border-foreground/40";
    return (
        <li className="relative flex min-w-0 items-start gap-2.5 py-1.5" data-testid={testId} data-reach={tone}>
            {next && <span className={cn("absolute left-4 top-[1.375rem] h-full -translate-x-1/2 border-l-2", line)} aria-hidden />}
            <span
                className={cn(
                    "relative z-10 grid size-8 shrink-0 place-items-center rounded-lg",
                    brand ? "bg-brand-gradient text-white" : tone === "beyond" ? "bg-warning text-warning-foreground" : tone === "off" ? "border border-dashed border-border bg-surface text-muted-foreground" : "bg-foreground text-background",
                )}
                aria-hidden
            >
                {brand ? <TelepyGlyph size={18} /> : Icon ? <Icon size={16} /> : null}
            </span>
            <span className="min-w-0 flex-1 pt-px">
                <span className={cn("block text-sm leading-snug [overflow-wrap:anywhere]", tone === "off" ? "text-muted-foreground" : "text-foreground")}>{title}</span>
                <span className="mt-0.5 flex flex-wrap items-center gap-1 text-xs leading-snug text-muted-foreground">{children}</span>
            </span>
        </li>
    );
}

export interface TokenMapProps {
    /** 第一站：誰拿著 token。/ The first stop: who holds the token. */
    from: string;
    deviceTitle: string;
    /** 通道 token 的帳號（"" = 還沒選）；null = 個人 token（你的帳號）。/ A tunnel token's account ("" = none yet); null = a personal token (your accounts). */
    account: string | null;
    scopes: readonly string[];
    /** 代理的目的地清單（null = 不限）。/ The proxy's destination list (null = anywhere). */
    destinations?: readonly string[] | null;
    /** 標題旁的 ⓘ 打開哪一種說明；不給 = 沒有按鈕（說明對話框裡的那張）。/ Which guide the ⓘ opens; none = no button (the copy inside the guide). */
    guide?: "personal" | "machine";
    /** false = 不要標題列（說明對話框裡，上面已經有小標）。/ false = no caption (inside the guide, which has its own heading). */
    caption?: boolean;
    className?: string;
}

export function TokenMap({ from, deviceTitle, account, scopes, destinations = null, guide, caption = true, className }: TokenMapProps) {
    const { t } = useI18n();
    const [open, setOpen] = useState(false);
    const m = scopeMap(scopes, destinations !== null && destinations.length > 0);
    const short = destinationsShort(destinations ?? []);
    const deviceTone: Tone = m.device.lit ? "device" : "off";
    const lanTone: Tone = m.lan.lit ? "beyond" : "off";
    const internetTone: Tone = m.internet.lit ? "beyond" : "off";
    const only = short.more > 0 ? t("tokens.dest.reachOnlyMore", { list: short.shown, count: short.more }) : t("tokens.dest.reachOnly", { list: short.shown });
    const who = account === null ? t("tokens.map.asYou") : account ? t("tokens.map.asAccount", { account }) : t("tokens.map.pickAccount");
    const onward = (s: { codes: string[]; lit: boolean; listed: boolean }) =>
        s.lit ? (
            <>
                <Codes codes={s.codes} />
                {s.listed && <span className="basis-full text-foreground/80">{only}</span>}
            </>
        ) : (
            t("machineTokens.reach.no")
        );
    return (
        <figure className={cn("rounded-lg border border-border bg-surface p-3", className)} data-testid="token-map">
            <figcaption className={cn("mb-1 flex items-center justify-between gap-2", !caption && "sr-only")}>
                <span className="text-sm text-foreground">{t("tokens.map.title")}</span>
                {guide && (
                    <Button type="button" variant="ghost" size="icon-sm" className="-my-1 -mr-1 text-muted-foreground" onClick={() => setOpen(true)} aria-label={t("tokens.guide.title")} title={t("tokens.guide.title")}>
                        <Info />
                    </Button>
                )}
            </figcaption>
            <ol>
                <Stop testId="map-from" icon={Server} title={from} tone="always" next="always" />
                <Stop testId="map-telepy" brand title="Telepy" tone="always" next={deviceTone}>
                    <Codes codes={m.telepy.codes} />
                </Stop>
                <Stop testId="map-device" icon={HardDrive} title={deviceTitle} tone={deviceTone} next={lanTone}>
                    {m.device.lit ? (
                        <>
                            <span className="basis-full">{who}</span>
                            <Codes codes={m.device.codes} />
                            {m.device.forwardOnly && <span>{t("tokens.map.forwardOnly")}</span>}
                        </>
                    ) : (
                        t("tokens.map.noLogin")
                    )}
                </Stop>
                <Stop testId="map-lan" icon={Network} title={t("machineTokens.reach.lan")} tone={lanTone} next={internetTone}>
                    {onward(m.lan)}
                </Stop>
                <Stop testId="map-internet" icon={Globe} title={t("machineTokens.reach.internet")} tone={internetTone}>
                    {onward(m.internet)}
                </Stop>
            </ol>
            {guide && <TokenGuide kind={guide} isOpen={open} onClose={() => setOpen(false)} />}
        </figure>
    );
}
