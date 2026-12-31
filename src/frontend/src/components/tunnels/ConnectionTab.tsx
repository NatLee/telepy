"use client";

/**
 * 通道頁面的「裝置連到 Telepy」分頁（你怎麼連到裝置是另一頁「連到裝置」）：上半是這台裝置怎麼連 Telepy——現在的狀況一句話、兩條路的圖（照實際連線點亮：自動卻
 * 走網頁 port = SSH port 那條畫成被擋）、擁有者 / Admin 可以直接在這裡選三種方式之一再按「改成…」（開切換對話框跑
 * 先接上再拆舊的）；下半是「裝置上的安裝」。以前這些藏在「裝置」分頁的最下面，一般人找不到。
 * The tunnel details' "How it connects" tab: how the device reaches Telepy — one status line, the two-lane diagram lit
 * by the live connection (automatic on the web port = the SSH lane drawn blocked), and for owners / Admins the three
 * ways right here with a "Switch to …" button (the switch dialog runs make-before-break); below it "On the device".
 * These used to sit at the bottom of the Device tab, where people did not find them.
 */
import React, { useState } from "react";
import { Info, Loader2, RefreshCw, Route } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Section } from "@/components/ui/section";
import { ServerWait } from "@/components/flow/ServerWait";
import { CarrierRow } from "@/components/tunnels/CarrierRow";
import { DeviceInstallSection, SwitchDialog } from "@/components/tunnels/DeviceInstall";
import { WayInInfoDialog, WayInLanes } from "@/components/tunnels/WayIn";
import { useHttps } from "@/components/tunnels/TransportVisibility";
import { useDeviceInstall } from "@/hooks/useDeviceInstall";
import { WAY_IN_KEY, canSwitch } from "@/lib/deviceInstall";
import { wayInOf } from "@/lib/devicePlatforms";
import { switchBlockKey, wayPicture } from "@/lib/wayIn";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";
import type { Tunnel } from "@/types/tunnel";

const VIA_LABEL: Record<"ssh" | "wss" | "ws", TranslationKey> = { ssh: "platforms.via.ssh", wss: "platforms.via.wss", ws: "platforms.via.ws" };

interface Props {
    tunnel: Pick<Tunnel, "id" | "host_friendly_name" | "way_in" | "endpoint">;
    /** 裝置現在在不在線（頁面自己的）。/ Whether the device is online now (the page's own). */
    online: boolean;
    /** 這一頁正在看（打開時才讀裝置上的安裝）。/ This tab is showing (the install view is read only then). */
    active: boolean;
    /** 擁有者或 Admin：能換、看得到裝置上的安裝。/ Owner or Admin: may switch and sees the install section. */
    manager: boolean;
    onChanged?: () => void;
    /** 到「連到裝置」那一頁（這一頁是裝置連 Telepy，不是你連裝置）。/ To the "Connect to it" tab (this one is the device reaching Telepy, not you reaching the device). */
    onConnect?: () => void;
}

export function ConnectionTab({ tunnel, online, active, manager, onChanged, onConnect }: Props) {
    const { t, tn } = useI18n();
    const https = useHttps();
    // 上半的換方式與下半的「裝置上的安裝」共用一份資料，裝置只盤點一次。/ One view for both halves; one survey.
    const d = useDeviceInstall(manager ? tunnel.id : null, active, manager, online, onChanged);
    const [switchOpen, setSwitchOpen] = useState(false);
    const [compareOpen, setCompareOpen] = useState(false);

    const setup = tunnel.way_in?.setup ?? null;
    const seen = wayInOf(tunnel, https);
    const picture = wayPicture(setup, seen);
    const via = seen ? t(VIA_LABEL[seen.via]) : "";
    const v = d.view;
    const current = v?.switch?.way_in ?? setup;
    const switchable = !!v && canSwitch(v);
    const busy = d.renaming || !!d.surveying;
    const openSwitch = () => setSwitchOpen(true);
    // 一種方式：自動。還不是自動的裝置可以換過去，已經是的可以重新安裝。/ One way, automatic: switch to it, or reinstall it.
    const onAuto = current === "auto";

    return (
        <div className="space-y-6">
            <Section
                icon={<Route />}
                title={t("wayIn.tab.title")}
                wrapTitle
                description={
                    <>
                        {t("wayIn.tab.description")}
                        {onConnect && (
                            // 自己一行、連結收尾：連結後面不留標點（按鈕後面會斷行，標點會自己掉到下一行）。
                            // Its own line, ending on the link: no punctuation after it (a line may break after the button and strand it).
                            <span className="mt-1 block">
                                {tn("wayIn.tab.youInstead", {
                                    tab: (
                                        <button type="button" onClick={onConnect} className="whitespace-nowrap text-primary underline-offset-4 hover:underline">
                                            {t("tunnelPage.tab.connect")}
                                        </button>
                                    ),
                                })}
                            </span>
                        )}
                    </>
                }
                action={
                    // 手機上只留圖示，標題和說明才不會被擠成一條窄欄。/ Icon only on phones, so the title keeps its width.
                    <Button type="button" size="sm" variant="ghost" onClick={() => setCompareOpen(true)} title={t("wayIn.compareButton")} aria-label={t("wayIn.compareButton")}>
                        <Info size={14} /> <span className="hidden sm:inline">{t("wayIn.compareButton")}</span>
                    </Button>
                }
            >
                {/* 兩行「標籤 值」，窄的時候自然換行（固定兩欄在手機放大時會把值切成半個字）。
                    Two "label value" lines that wrap when narrow (fixed columns cut the value mid-word on a zoomed phone). */}
                <dl className="space-y-1.5 rounded-lg border border-border bg-surface px-4 py-3 text-sm">
                    <div className="flex flex-wrap gap-x-3 gap-y-0.5">
                        <dt className="text-muted-foreground">{t("wayIn.tab.setup")}</dt>
                        <dd className="text-foreground">{setup ? t(WAY_IN_KEY[setup]) : t("deviceInstall.switch.wayUnknown")}</dd>
                    </div>
                    <div className="flex flex-wrap gap-x-3 gap-y-0.5">
                        <dt className="text-muted-foreground">{t("wayIn.tab.now")}</dt>
                        <dd className={cn("min-w-0", picture?.status === "wayIn.now.liveFallback" ? "text-warning" : picture?.status === "wayIn.now.offline" ? "text-muted-foreground" : "text-foreground")}>
                            {t(picture?.status ?? "wayIn.now.never", { via })}
                        </dd>
                    </div>
                </dl>
                {picture?.differs && setup && <Callout tone="info">{t("wayIn.now.differs", { setup: t(WAY_IN_KEY[setup]), via })}</Callout>}
                {picture && <WayInLanes way={picture.way} blocked={picture.blocked} sshPort={v?.server_port} />}

                {/* 換：擁有者 / Admin 直接在這裡選。/ Switching: owners / Admins pick right here. */}
                {/* 卡片裡的下半段：細線拉到卡片兩邊，看得出「現在」和「改成」是兩件事。
                    The card's lower part: the hairline runs edge to edge, so "right now" and "change it" read as two things. */}
                {manager ? (
                    <div className="-mx-4 space-y-3 border-t border-border px-4 pt-4 sm:-mx-5 sm:px-5">
                        <div>
                            <p className="text-sm text-foreground">{t(onAuto ? "wayIn.tab.reinstall" : "wayIn.tab.toAuto")}</p>
                            <p className="text-xs text-muted-foreground">{t(onAuto ? "wayIn.tab.reinstallHint" : current ? "wayIn.tab.toAutoHint" : "wayIn.tab.toAutoUnknown")}</p>
                        </div>
                        {!v ? (
                            d.error ? (
                                <Callout tone="danger">{d.error}</Callout>
                            ) : (
                                <p className="flex items-center gap-2 text-sm text-muted-foreground">
                                    <Loader2 size={14} className="animate-spin" /> {t("common.loading")}
                                </p>
                            )
                        ) : switchable ? (
                            <>
                                <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                                    <Button type="button" variant={onAuto ? "outline" : "default"} onClick={openSwitch} disabled={!v.online || busy} className="h-auto min-h-9 max-w-full py-1.5 whitespace-normal">
                                        <Route size={15} />
                                        {t(onAuto ? "deviceInstall.switch.reinstall" : "deviceInstall.switch.startTo", { way: t(WAY_IN_KEY.auto) })}
                                    </Button>
                                    {!v.online && <span className="text-xs text-muted-foreground">{t("wayIn.tab.offline")}</span>}
                                </div>
                            </>
                        ) : (
                            <Callout tone="info">
                                <p>{t(switchBlockKey(v.switch?.blocker))}</p>
                                {(v.switch?.blocker === "not_surveyed" || v.switch?.blocker === "look_failed" || v.switch?.blocker === "no_process") && (
                                    <>
                                        <Button type="button" size="sm" variant="outline" className="mt-2" onClick={() => void d.survey()} disabled={!v.online || busy}>
                                            {d.surveying ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />} {t("deviceInstall.check")}
                                        </Button>
                                        {/* 按鈕旁邊也看得到做到哪；整句在下面「裝置上的安裝」那裡。/ Also beside the button that was pressed; the full one is below, in "On the device". */}
                                        <ServerWait what="survey" wait={d.surveying} brief silent className="pt-2" />
                                    </>
                                )}
                            </Callout>
                        )}
                        {v && (v.carrier || current === "auto" || current === "websocket") && <CarrierRow d={d} />}
                    </div>
                ) : (
                    <p className="text-xs text-muted-foreground">{t("wayIn.tab.managersOnly")}</p>
                )}
            </Section>

            {manager && <DeviceInstallSection d={d} tunnelId={tunnel.id} deviceName={tunnel.host_friendly_name} />}

            {v && (
                <SwitchDialog
                    isOpen={switchOpen}
                    onClose={() => {
                        setSwitchOpen(false);
                        d.resetRename();
                    }}
                    view={v}
                    steps={d.steps}
                    running={d.renaming}
                    report={d.report}
                    onStart={() => void d.switchTransport("auto")}
                    deviceName={tunnel.host_friendly_name}
                />
            )}
            {compareOpen && (
                <WayInInfoDialog
                    isOpen
                    onClose={() => setCompareOpen(false)}
                    current={current}
                    tunnel={tunnel}
                    sshPort={v?.server_port}
                    deviceName={tunnel.host_friendly_name}
                    onSwitch={
                        switchable && v?.online && !busy && !onAuto
                            ? () => {
                                  setCompareOpen(false);
                                  openSwitch();
                              }
                            : undefined
                    }
                />
            )}
        </div>
    );
}
