"use client";

/**
 * 建立 token 對話框裡權限地圖的 ⓘ：用圖說權限怎麼運作，字很少。
 * 1. 每個權限在哪一站作用：全部勾上的權限地圖，旁邊三行對照（Telepy / 裝置 / 過了裝置）。
 * 2. 代理的目的地清單：兩條路——清單上的通到目的地；不在清單上的停在 Telepy，碰不到裝置。瀏覽器與掃描不受清單限制。
 * 3. 這種 token 是誰：個人 token = 你本人；通道 token = 屬於通道、只用一個帳號。
 * The ⓘ on the token dialogs' permission map: how permissions work, in pictures with few words.
 * 1. Where each permission acts: the map with everything ticked, with three lines beside it (Telepy / device / past it).
 * 2. The proxy's destination list: two lanes — a listed destination gets through; anything else stops at Telepy and
 *    never reaches the device. The browser and scans are not limited by the list.
 * 3. Whose token it is: a personal token is you; a tunnel token belongs to the tunnel and uses one account.
 */
import React from "react";
import { Globe, HardDrive, Info, Laptop, Network, Server } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { FlowLink, FlowNode, FlowPath } from "@/components/flow/PathFlow";
import { TokenMap } from "@/components/tokens/TokenMap";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";

const ALL_PERSONAL = ["tunnels:read", "tunnels:manage", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use"];
// 通道 token 沒有 network:scan（掃描要 owner / ADMIN）。/ No network:scan for a tunnel token (scans need owner or ADMIN).
const ALL_MACHINE = ["tunnels:read", "ssh:exec", "ssh:files", "browser:use", "proxy:use"];

const LEGEND: { icon: React.ReactNode; title: TranslationKey; body: TranslationKey }[] = [
    { icon: <Server size={14} />, title: "tokens.guide.telepy", body: "tokens.guide.telepyBody" },
    { icon: <HardDrive size={14} />, title: "tokens.guide.device", body: "tokens.guide.deviceBody" },
    { icon: <Network size={14} />, title: "tokens.guide.beyond", body: "tokens.guide.beyondBody" },
];

export function TokenGuide({ kind, isOpen, onClose }: { kind: "personal" | "machine"; isOpen: boolean; onClose: () => void }) {
    const { t, tn } = useI18n();
    const code = (s: string) => (
        <code key={s} className="font-mono text-[0.75rem] text-foreground">
            {s}
        </code>
    );
    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("tokens.guide.title")}
            icon={<Info />}
            size="4xl"
            footer={
                <Button type="button" variant="outline" onClick={onClose}>
                    {t("common.close")}
                </Button>
            }
        >
            <div className="space-y-7">
                <section className="@container">
                    <h3 className="mb-2.5 text-sm text-foreground">{t("tokens.guide.whereTitle")}</h3>
                    <div className="grid items-start gap-4 @xl:grid-cols-[15rem_minmax(0,1fr)]">
                        <TokenMap
                            from={t(kind === "personal" ? "tokens.reach.from" : "machineTokens.lane.machineFrom")}
                            deviceTitle={t(kind === "personal" ? "tokens.guide.yourDevices" : "tokens.guide.theDevice")}
                            account={kind === "personal" ? null : "deploy"}
                            scopes={kind === "personal" ? ALL_PERSONAL : ALL_MACHINE}
                            caption={false}
                        />
                        <ul className="space-y-3">
                            {LEGEND.map((l) => (
                                <li key={l.title} className="flex gap-2.5">
                                    <span className="mt-0.5 grid size-6 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground" aria-hidden>
                                        {l.icon}
                                    </span>
                                    <span className="min-w-0 text-sm">
                                        <span className="block text-foreground">{t(l.title)}</span>
                                        <span className="block text-xs leading-relaxed text-muted-foreground">{t(l.body)}</span>
                                    </span>
                                </li>
                            ))}
                        </ul>
                    </div>
                </section>

                <section>
                    <h3 className="text-sm text-foreground">{t("tokens.guide.destTitle")}</h3>
                    <p className="mb-2.5 text-xs leading-relaxed text-muted-foreground">{tn("tokens.guide.destBody", { code: code("proxy:use") })}</p>
                    <div className="space-y-4">
                        {/* 清單上的：一路通到目的地。/ On the list: all the way through. */}
                        <FlowPath>
                            <FlowNode icon={Laptop} title={t("tokens.guide.program")} state="ok" />
                            <FlowLink label="" state="ok" />
                            <FlowNode brand title="Telepy" sub={t("tokens.guide.onList")} state="ok" />
                            <FlowLink label="SSH" state="ok" />
                            <FlowNode icon={HardDrive} title={t("tokens.guide.theDevice")} state="ok" />
                            <FlowLink label="" state="ok" />
                            <FlowNode icon={Server} title="postgres:5432" state="ok" />
                        </FlowPath>
                        {/* 不在清單上的：停在 Telepy，裝置碰不到。/ Not on the list: stops at Telepy; the device is never reached. */}
                        <FlowPath>
                            <FlowNode icon={Laptop} title={t("tokens.guide.program")} state="ok" />
                            <FlowLink label="" state="ok" />
                            <FlowNode brand title="Telepy" sub={t("tokens.guide.notOnList")} state="failed" stateText={t("tokens.guide.refused")} />
                            <FlowLink label="" state="waiting" />
                            <FlowNode icon={HardDrive} title={t("tokens.guide.theDevice")} state="waiting" stateText={t("tokens.guide.untouched")} />
                            <FlowLink label="" state="waiting" />
                            <FlowNode icon={Globe} title="google.com:443" state="waiting" stateText={t("tokens.guide.untouched")} />
                        </FlowPath>
                    </div>
                    <p className="mt-2.5 text-xs leading-relaxed text-muted-foreground">{kind === "personal" ? tn("tokens.guide.destNot", { browser: code("browser:use"), scan: code("network:scan") }) : tn("tokens.guide.destNotMachine", { browser: code("browser:use") })}</p>
                </section>

                <p className="border-t border-border pt-4 text-sm leading-relaxed text-muted-foreground">{t(kind === "personal" ? "tokens.guide.personal" : "tokens.guide.machine")}</p>
            </div>
        </Modal>
    );
}
