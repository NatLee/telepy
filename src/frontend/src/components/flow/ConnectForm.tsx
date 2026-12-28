"use client";

/**
 * 終端機與遠端桌面「連線前」共用的骨架：最上面一條只看不選的路徑（卡在哪、延遲多少），下面由上往下填：連到哪裡 →
 * 登入 → 連線；有設定的頁面（遠端桌面）把設定直排在右欄，不改也能連。容器窄時設定收成一行摘要，排在連線按鈕前面。
 * 為什麼不把選項放進路徑圖：圖由左讀到右，讀完要跳回左邊再讀一次表單，必填的登入還排在設定後面（使用者回報，2026-12-28）。
 * The frame the terminal and the remote desktop share before connecting: a path to look at on top (where it stops, how
 * slow), then a form that reads downwards: connect to → sign in → connect. A page with settings (the desktop) puts them
 * in one column on the right, all optional; in a narrow container they fold to a summary line before the button.
 * The choices are not inside the diagram because it reads left to right: the eye then had to go back to the left for the
 * form, where the required sign-in came after the optional settings (the owner, 2026-12-28).
 */
import React, { useState } from "react";
import { ChevronDown, Laptop, Server, type LucideIcon } from "lucide-react";
import { Field } from "@/components/ui/field";
import { SelectBox } from "@/components/ui/select-box";
import { StatusDot } from "@/components/tunnels/TunnelStatus";
import { tunnelOption } from "@/components/tunnels/tunnelOption";
import { FlowLink, FlowPath, FlowStop, STATE_TONE } from "@/components/flow/PathFlow";
import type { SpotState } from "@/lib/flow";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { TopologyTunnel } from "@/types/lan";

interface PathProps {
    tunnel: TopologyTunnel | null;
    online: boolean;
    rtt: number | null | undefined;
    /** 裝置到目標那一段的說明。/ The label of the device → target hop. */
    hop: string;
    target: { icon: LucideIcon; title: string };
    /** 窄的時候換成這一行。/ The one line shown instead in a narrow container. */
    summary: string;
}

/**
 * 即時路徑，沒有控制項：放得下是一列四站，放不下（容器窄，或裝置名稱很長）是一行字。圖藏起來時照樣佔著寬度，變寬才量得到。
 * The live path without controls: four stops in a row when they fit, else (a narrow container, a long device name) one line
 * of text. The hidden drawing keeps its width, so it notices when there is room again.
 */
function ConnectPath({ tunnel, online, rtt, hop, target, summary }: PathProps) {
    const { t } = useI18n();
    const [tight, setTight] = useState(false);
    const device: SpotState = tunnel ? (online ? "ok" : "failed") : "waiting";
    const ms = online && typeof rtt === "number" ? `${Math.round(rtt)} ms` : undefined;
    const sub = (state: SpotState, text: string) => <span className={STATE_TONE[state]}>{text}</span>;
    const deviceText = tunnel ? t(online ? "flow.online" : "flow.offline") : t("connect.notYet");
    return (
        <div className="border-b border-border px-4 py-3 sm:px-6">
            <div className="@container">
                <div className={cn("hidden @3xl:block", tight && "invisible h-0 overflow-hidden")}>
                    <FlowPath top onColumn={setTight}>
                        <FlowStop icon={Laptop} title={t("flow.you")} sub={sub("ok", t("flow.signedIn"))} state="ok" />
                        {/* 只留會變的字（延遲、埠）：每段都寫的話日文在 1280 寬就排不下一列；完整說明在「怎麼運作」。
                            Only what changes is written (round trip, port): with every hop named, Japanese no longer fits a row at 1280 px; the full story is in "How it works". */}
                        <FlowLink rail label="" state="ok" />
                        <FlowStop brand title="Telepy" sub={sub("ok", t("flow.ready"))} state="ok" />
                        <FlowLink rail label={ms ?? t("flow.linkTunnel")} state={device} />
                        <FlowStop icon={Server} title={tunnel?.name ?? t("connect.device")} sub={sub(device, deviceText)} state={device} />
                        <FlowLink rail label={hop} state="waiting" />
                        <FlowStop icon={target.icon} title={target.title} sub={sub("waiting", t("connect.notYet"))} state="waiting" />
                    </FlowPath>
                </div>
                <p className={cn("flex items-start gap-2 text-sm text-muted-foreground", !tight && "@3xl:hidden")}>
                    <span className="flex h-[1lh] shrink-0 items-center"><StatusDot online={online} /></span>
                    <span className="min-w-0 [overflow-wrap:anywhere]">
                        {summary}
                        <span className={cn("ml-2 whitespace-nowrap", STATE_TONE[device])}>{deviceText}{ms ? ` · ${ms}` : ""}</span>
                    </span>
                </p>
            </div>
        </div>
    );
}

interface ConnectFormProps {
    path: PathProps;
    onSubmit: () => void;
    /** 欄位上方的提示（失敗原因、離線…）。/ Notices above the fields (why it failed, offline…). */
    notices?: React.ReactNode;
    children: React.ReactNode;
    action: React.ReactNode;
    /** 連線按鈕下面的東西（長的說明）。/ What goes under the button (long instructions). */
    after?: React.ReactNode;
    /** 右欄的設定；`summary` = 收起來時的那一行。/ The settings column; `summary` = its line while folded. */
    settings?: { title: string; hint: string; summary: string; body: React.ReactNode };
}

export function ConnectForm({ path, onSubmit, notices, children, action, after, settings }: ConnectFormProps) {
    const [open, setOpen] = useState(false);
    const bodyId = React.useId();
    return (
        <form
            className="@container overflow-hidden rounded-xl border border-border bg-card shadow-card"
            onSubmit={(e) => {
                e.preventDefault();
                onSubmit();
            }}
        >
            <ConnectPath {...path} />
            {/* 設定跨三列、最後一列是 1fr：設定比左邊高時，多出來的高度不會把按鈕往下推。
                The settings span three rows and the last one is 1fr, so a tall column never pushes the button down. */}
            <div className={cn("grid grid-cols-[minmax(0,1fr)]", settings && "@4xl:grid-cols-[minmax(0,1fr)_21rem] @4xl:grid-rows-[auto_auto_1fr]")}>
                <div className="min-w-0 space-y-5 px-4 pt-5 sm:px-6">
                    {notices}
                    {children}
                </div>
                {settings && (
                    <section className="mx-4 mt-6 min-w-0 rounded-md border border-border bg-surface sm:mx-6 @4xl:col-start-2 @4xl:row-span-3 @4xl:row-start-1 @4xl:m-0 @4xl:rounded-none @4xl:border-0 @4xl:border-l @4xl:px-5 @4xl:py-5" aria-label={settings.title}>
                        <button type="button" onClick={() => setOpen((o) => !o)} aria-expanded={open} aria-controls={bodyId} className="flex w-full items-start gap-2 px-3 py-2.5 text-left @4xl:hidden">
                            <span className="min-w-0 flex-1">
                                <span className="block text-sm text-foreground">{settings.title}</span>
                                <span className="block text-xs text-muted-foreground">{settings.summary}</span>
                            </span>
                            <ChevronDown size={16} className={cn("mt-0.5 shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} aria-hidden />
                        </button>
                        <div className="hidden @4xl:block">
                            <h2 className="text-base text-foreground">{settings.title}</h2>
                            <p className="mt-0.5 text-xs text-muted-foreground">{settings.hint}</p>
                        </div>
                        <div id={bodyId} className={cn("space-y-5 border-t border-border px-3 py-4 @4xl:mt-5 @4xl:block @4xl:border-0 @4xl:p-0", !open && "hidden")}>{settings.body}</div>
                    </section>
                )}
                <div className="min-w-0 px-4 pb-6 pt-5 sm:px-6 @4xl:col-start-1">{action}</div>
                {after && <div className="min-w-0 border-t border-border px-4 py-5 sm:px-6 @4xl:col-start-1">{after}</div>}
            </div>
        </form>
    );
}

/** 表單裡的一組欄位：小標題 + 欄位。/ One group of the form: a heading and its fields. */
export function ConnectGroup({ title, children }: { title: string; children: React.ReactNode }) {
    return (
        <section className="@container space-y-3" aria-label={title}>
            <h2 className="text-base text-foreground">{title}</h2>
            {children}
        </section>
    );
}

interface DeviceFieldsProps {
    tunnels: TopologyTunnel[];
    tunnel: TopologyTunnel | null;
    onTunnel: (id: number) => void;
    account: string;
    onAccount: (account: string) => void;
    accountHint?: React.ReactNode;
    idPrefix: string;
}

/** 哪台裝置、用它的哪個帳號；沒有帳號時帳號欄關掉並說明。/ Which device and which of its accounts; disabled, with the reason, when you have none. */
export function DeviceFields({ tunnels, tunnel, onTunnel, account, onAccount, accountHint, idPrefix }: DeviceFieldsProps) {
    const { t } = useI18n();
    const noAccounts = !!tunnel && tunnel.usernames.length === 0;
    return (
        <div className="grid grid-cols-[minmax(0,1fr)] gap-4 @lg:grid-cols-2">
            <Field id={`${idPrefix}-device`} label={t("connect.device")}>
                <SelectBox value={tunnel ? String(tunnel.id) : ""} onValueChange={(v) => onTunnel(Number(v))} wrapValue className="h-auto min-h-9 [&>button]:min-h-9">
                    {!tunnel && <option value="">—</option>}
                    {tunnels.map((tn) => tunnelOption({ id: tn.id, name: tn.name, port: tn.reverse_port, online: tn.online, note: tn.online === false ? t("desktop.offlineShort") : null }))}
                </SelectBox>
            </Field>
            <Field id={`${idPrefix}-account`} label={t("connect.account")} hint={noAccounts ? t("connect.noAccountHint") : accountHint}>
                <SelectBox value={account} onValueChange={onAccount} disabled={!tunnel || noAccounts} className="font-mono" menuClassName="font-mono">
                    {(noAccounts || !tunnel) && <option value="">—</option>}
                    {tunnel?.usernames.map((u) => <option key={u} value={u}>{u}</option>)}
                </SelectBox>
            </Field>
        </div>
    );
}
