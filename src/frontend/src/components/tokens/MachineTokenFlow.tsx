"use client";

/**
 * 「個人 token 與通道 token」說明圖：兩條路各用各的鑰匙——
 *   某個人的腳本 / 筆電 ─那個人的 token─ Telepy ─ 那個人能用的每一條通道
 *   外部系統（CI、排程、agent）─這條通道的 token─ Telepy ─ 只有這條通道、一個帳號
 * 上面的切換是這張圖要說的事：「建立的人離開」只切斷個人 token 那條；「通道刪除」只切斷通道 token 那條。
 * 下面接「token 怎麼停用」（跟個人 token 的說明同一張）。狀態來自 `lib/machineTokens.machineLanes`（有測試）；只用直線。
 * "Personal tokens and tunnel tokens": two lanes, each with its own key. The switch on top is the point: the person
 * who made it leaving cuts only the personal lane; deleting the tunnel cuts only the machine lane. Below it, "How a
 * token stops working" (the personal token explainer's diagram). States come from `lib/machineTokens.machineLanes`
 * (tested); straight lines only.
 */
import React, { useState } from "react";
import { HardDrive, Laptop, Scissors, Server, Waypoints } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/segmented";
import { Chip } from "@/components/ui/section";
import { FlowLink, FlowNode, FlowPath } from "@/components/flow/PathFlow";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { machineLanes, type MachineLane, type MachineToken, type MachineView } from "@/lib/machineTokens";
import { proxyUsable } from "@/lib/apiTokens";
import type { TranslationKey } from "@/locales/en";
import { TokenLifeFlow } from "./ApiTokenFlow";
import { ProxyReachBlock } from "./ProxyReach";

const LANE: Record<MachineLane["id"], { title: TranslationKey; from: TranslationKey; fromSub: TranslationKey; link: TranslationKey; target: TranslationKey; targetSub: TranslationKey; icon: typeof Laptop; targetIcon: typeof Laptop }> = {
    personal: { title: "machineTokens.lane.personal", from: "machineTokens.lane.personalFrom", fromSub: "machineTokens.lane.personalFromSub", link: "machineTokens.lane.personalLink", target: "machineTokens.lane.personalTarget", targetSub: "machineTokens.lane.personalTargetSub", icon: Laptop, targetIcon: Waypoints },
    machine: { title: "machineTokens.lane.machine", from: "machineTokens.lane.machineFrom", fromSub: "machineTokens.lane.machineFromSub", link: "machineTokens.lane.machineLink", target: "machineTokens.lane.machineTarget", targetSub: "machineTokens.lane.machineTargetSub", icon: Server, targetIcon: HardDrive },
};

export function MachineTokenFlow({ token, tunnelName, maxDays = 0, unusedDays }: { token?: MachineToken | null; tunnelName: string; maxDays?: number; unusedDays?: number }) {
    const { t } = useI18n();
    const [view, setView] = useState<MachineView>("now");
    const lanes = machineLanes(view);
    return (
        <div className="min-w-0 space-y-4">
            <div className="@container">
                <Segmented
                    size="sm"
                    fullWidth
                    aria-label={t("machineTokens.infoTitle")}
                    value={view}
                    onChange={setView}
                    options={[
                        { value: "now", label: t("machineTokens.view.now") },
                        { value: "person", label: t("machineTokens.view.person") },
                        { value: "tunnel", label: t("machineTokens.view.tunnel") },
                    ]}
                />
            </div>
            {lanes.map((lane) => {
                const text = LANE[lane.id];
                const mine = lane.id === "machine";
                return (
                    <section key={lane.id} className={cn("space-y-2 rounded-xl border p-3", mine ? "border-primary/40" : "border-border")} aria-label={t(text.title)} data-testid={`machine-lane-${lane.id}`}>
                        <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm text-foreground">{t(text.title)}</span>
                            {view !== "now" &&
                                (lane.cut ? (
                                    <Chip tone="danger">
                                        <Scissors aria-hidden />
                                        {t("machineTokens.cut")}
                                    </Chip>
                                ) : (
                                    <Chip tone="success">{t("machineTokens.untouched")}</Chip>
                                ))}
                        </div>
                        <FlowPath>
                            <FlowNode icon={text.icon} title={t(text.from)} sub={t(text.fromSub)} state={lane.from} />
                            <FlowLink label={mine && token ? `${token.prefix}…` : t(text.link)} state={lane.credential} />
                            <FlowNode brand title="Telepy" sub={t("tokens.telepySub")} state={lane.telepy} />
                            <FlowLink label={t("tokens.devicesLink")} state={lane.target} />
                            <FlowNode
                                icon={text.targetIcon}
                                title={mine ? tunnelName : t(text.target)}
                                sub={mine && token?.account ? t("machineTokens.lane.machineTargetAccount", { account: token.account }) : t(text.targetSub)}
                                state={lane.target}
                            />
                        </FlowPath>
                        {/* 這把 token 的代理連得到哪裡（有 proxy:use 才有）。/ Where this token's proxy reaches (only with proxy:use). */}
                        {mine && token && <ProxyReachBlock token={token} live={!lane.cut && proxyUsable(token)} className="pt-1" />}
                    </section>
                );
            })}
            <TokenLifeFlow token={token} maxDays={maxDays} unusedDays={unusedDays} />
            <ul className="list-disc space-y-1 pl-5 text-sm leading-relaxed text-muted-foreground">
                <li>{t("machineTokens.point1")}</li>
                <li>{t("machineTokens.point2")}</li>
                <li>{t("machineTokens.point3")}</li>
                <li>{t("machineTokens.point4")}</li>
                <li>{t("machineTokens.point5")}</li>
            </ul>
        </div>
    );
}

export function MachineTokenInfoDialog({ isOpen, onClose, token, tunnelName, maxDays, unusedDays }: { isOpen: boolean; onClose: () => void; token?: MachineToken | null; tunnelName: string; maxDays?: number; unusedDays?: number }) {
    const { t } = useI18n();
    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("machineTokens.infoTitle")}
            description={t("machineTokens.infoDescription")}
            size="4xl"
            footer={
                <Button type="button" variant="outline" onClick={onClose}>
                    {t("common.close")}
                </Button>
            }
        >
            <MachineTokenFlow token={token} tunnelName={tunnelName} maxDays={maxDays} unusedDays={unusedDays} />
        </Modal>
    );
}
