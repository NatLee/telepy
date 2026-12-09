"use client";

/**
 * 通道列表右上「連到裝置」打開的對話框：從你的電腦連到裝置有哪幾條路，各自要準備什麼、從哪裡開始。以前這顆按鈕只有
 * SSH config，telepy CLI 也做得到卻沒有地方說。上面是路線圖（你的電腦 ─ Telepy ─ 裝置），下面三條路各一列：
 * telepy CLI（登入一次，每台都能連）、ssh + ~/.ssh/config（一次把好幾台加進去）、瀏覽器（什麼都不用裝）。
 * 單獨一台的步驟在那條通道的頁面「連到裝置」。
 * The dialog behind the tunnels list's "Connect to devices": the ways from your computer to a device, what each needs
 * and where to start. The button used to be SSH config only; the telepy CLI did the same and was explained nowhere.
 * A route map on top (your computer ─ Telepy ─ device), then one row per way: the telepy CLI (sign in once, every
 * device), ssh with ~/.ssh/config (add several devices at once), the browser (nothing to install). One device's own
 * steps are on its page, under "Connect to it".
 */
import React from "react";
import Link from "next/link";
import { ArrowRight, Cpu, FileCode2, Globe, Laptop, SquareTerminal, type LucideIcon } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { MiniCommand } from "@/components/cheatsheet/CommandView";
import { FlowLink, FlowPath, FlowStop } from "@/components/flow/PathFlow";
import { shq } from "@/lib/forwardRecipes";
import { sanitizeAlias } from "@/lib/connectData";
import { tunnelPageUrl } from "@/lib/tunnelPage";
import { useI18n } from "@/lib/i18n";

interface Props {
    onClose: () => void;
    /** 拿來當例子的通道（通常是第一條在線的）；沒有就用佔位字。/ The tunnel used as the example; a placeholder without one. */
    example?: { id: number; name: string } | null;
    /** 開多台的 SSH config。/ Opens the SSH config for several devices. */
    onSshConfig: () => void;
}

function Way({ icon: Icon, title, body, command, children }: { icon: LucideIcon; title: string; body: string; command?: string; children?: React.ReactNode }) {
    return (
        <li className="flex items-start gap-3 py-4 first:pt-0 last:pb-0">
            <span className="grid size-8 shrink-0 place-items-center rounded-md bg-muted text-foreground" aria-hidden>
                <Icon size={16} />
            </span>
            {/* 按鈕跟標題同一列（放不下就折到下面），指令框才會每列一樣寬。/ The action shares the title's row (wrapping below when it must), so every command box is the same width. */}
            <div className="min-w-0 flex-1 space-y-2">
                <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
                    <div className="min-w-0 flex-[1_1_16rem]">
                        <p className="text-sm text-foreground">{title}</p>
                        <p className="text-sm leading-relaxed text-muted-foreground">{body}</p>
                    </div>
                    {children && <div className="flex max-w-full shrink-0 flex-wrap gap-2">{children}</div>}
                </div>
                {command && <MiniCommand command={command} />}
            </div>
        </li>
    );
}

export function ConnectWaysDialog({ onClose, example, onSshConfig }: Props) {
    const { t } = useI18n();
    const name = example?.name ?? null;
    return (
        <Modal isOpen onClose={onClose} title={t("reach.ways.title")} description={t("reach.ways.subtitle")} icon={<Laptop />} size="4xl">
            <div className="space-y-6">
                <FlowPath top>
                    <FlowStop icon={Laptop} title={t("sheet.scene.you")} sub={t("reach.ways.youSub")} />
                    <FlowLink rail label="SSH" state="ok" />
                    <FlowStop brand title="Telepy" sub={t("sheet.ready.telepySub")} />
                    <FlowLink rail label={t("sheet.ready.tunnel")} state="ok" />
                    <FlowStop icon={Cpu} title={name ?? t("reach.ways.device")} sub={t("reach.ways.deviceSub")} />
                </FlowPath>

                <ul className="divide-y divide-border">
                    <Way icon={SquareTerminal} title={t("sheet.modeTelepy")} body={t("reach.ways.telepy")} command={`telepy ssh ${name ? shq(name) : "<tunnel>"}`}>
                        <Button asChild variant="outline" size="sm" className="h-auto min-h-8 max-w-full py-1 whitespace-normal">
                            <Link href="/tunnels/cheatsheet?guide=install" prefetch={false}>
                                {t("reach.ways.telepyAction")} <ArrowRight size={14} />
                            </Link>
                        </Button>
                    </Way>
                    <Way icon={FileCode2} title={t("reach.ways.sshTitle")} body={t("reach.ways.ssh")} command={`ssh ${name ? sanitizeAlias(name) : "<tunnel>"}`}>
                        <Button type="button" variant="outline" size="sm" className="h-auto min-h-8 max-w-full py-1 whitespace-normal" onClick={onSshConfig}>
                            <FileCode2 size={14} /> {t("reach.ways.sshAction")}
                        </Button>
                    </Way>
                    <Way icon={Globe} title={t("reach.browser.title")} body={t("reach.ways.browser")} />
                </ul>

                {/* 單獨一台：它自己的頁面有逐項的步驟。/ One device: its own page has the item-by-item steps. */}
                <p className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg bg-surface px-3 py-2.5 text-sm text-muted-foreground ring-1 ring-inset ring-border/70">
                    <span className="min-w-0 flex-[1_1_14rem]">{t("reach.ways.one")}</span>
                    {example && (
                        <Button asChild variant="ghost" size="sm" className="h-auto min-h-8 max-w-full py-1 whitespace-normal">
                            <Link href={tunnelPageUrl(example.id, "connect")} prefetch={false}>
                                {t("reach.ways.oneAction", { name: example.name })} <ArrowRight size={14} />
                            </Link>
                        </Button>
                    )}
                </p>
            </div>
        </Modal>
    );
}
