"use client";

/**
 * 金鑰群組頁的一張卡：標題列（名稱、標籤、說明，右邊「授予給…」與「⋯」），下面是一條直線的三段流向——
 * 金鑰 → 授予給 → 到達的裝置。最後一段有安裝進度條（已裝上 / 等待中 / 離線 / 失敗 / 沒有帳號，台數），裝置名稱前的
 * 點是它的狀態。授予的收回與改帳號在每個對象自己的「⋯」，不再每個都帶一顆 ×。名稱多時先列幾個，其餘收成「+N」。
 * One card of the Key groups page: a header (name, labels, description; "Give to…" and "⋯" on the right) and one
 * straight three-step flow — keys → given to → devices reached. The last step has an install bar (installed /
 * waiting / offline / failed / no account, in devices), and a dot before each device name gives its state. Revoking
 * or changing a grant's accounts sits in that grant's own "⋯", not an × on every one. Long lists show a few and fold
 * the rest into "+N".
 */
import React, { useState } from "react";
import { FolderTree, HardDrive, KeyRound, Layers, MoreHorizontal, Plus, Send, SquarePen, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/section";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { TunnelLabels } from "@/components/tunnels/TunnelTags";
import { FlowLink } from "@/components/keys/FlowParts";
import { GroupMenu } from "@/components/keys/KeyGroupActions";
import { cn } from "@/lib/utils";
import { useI18n, type Translate } from "@/lib/i18n";
import { reachSummary, type ReachState } from "@/lib/groups";
import type { KeyGroup, KeyGroupGrant, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

/** 每段先列幾個。/ Items a step shows before "+N". */
const KEYS_SHOWN = 5;
const GRANTS_SHOWN = 4;
const DEVICES_SHOWN = 8;

/** 狀態的顏色（點與進度條）與順序。/ State colours (dot and bar) and their order. */
const STATE_ORDER: ReachState[] = ["installed", "waiting", "offline", "failed", "none"];
const STATE_BG: Record<ReachState, string> = {
    installed: "bg-success",
    waiting: "bg-warning",
    offline: "bg-muted-foreground/40",
    failed: "bg-destructive",
    none: "bg-border",
};
const STATE_TEXT: Record<ReachState, string> = {
    installed: "text-success",
    waiting: "text-warning",
    offline: "text-muted-foreground",
    failed: "text-destructive",
    none: "text-muted-foreground",
};

function stateLabel(t: Translate, s: ReachState, count: number): string {
    switch (s) {
        case "installed":
            return t("groups.card.installed", { count });
        case "waiting":
            return t("groups.card.waiting", { count });
        case "offline":
            return t("groups.card.offline", { count });
        case "failed":
            return t("groups.card.failed", { count });
        case "none":
            return t("groups.card.none", { count });
    }
}

/** 一段的標題：圖示、名稱、數量。/ A step's title: icon, name, count. */
function StepTitle({ icon: Icon, title, count }: { icon: React.ComponentType<{ size?: number; className?: string }>; title: string; count: number }) {
    return (
        <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Icon size={13} className="shrink-0 text-primary" aria-hidden />
            <span>{title}</span>
            <span className="tabular-nums text-foreground/70">{count}</span>
        </div>
    );
}

/** 「+N」/「收起」。/ "+N" / "Show fewer". */
function Fold({ hidden, open, onToggle, label }: { hidden: number; open: boolean; onToggle: () => void; label: string }) {
    const { t } = useI18n();
    if (hidden <= 0 && !open) return null;
    return (
        <button
            type="button"
            onClick={onToggle}
            aria-expanded={open}
            aria-label={`${label}: ${open ? t("groups.list.showFewer") : t("groups.list.showMore", { count: hidden })}`}
            className="self-start rounded-sm px-1 text-xs text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
        >
            {open ? t("groups.list.showFewer") : `+${hidden}`}
        </button>
    );
}

/** 一筆授予：對象、幾台、帳號（只有限定時才出現）、它自己的「⋯」。/ One grant: target, device count, accounts (only when limited), its own "⋯". */
function GrantRow({ group, grant, tunnelGroups, onChange, onRevoke }: { group: KeyGroup; grant: KeyGroupGrant; tunnelGroups: TunnelGroup[]; onChange: () => void; onRevoke: () => void }) {
    const { t } = useI18n();
    const target = grant.tunnel_group?.name ?? grant.tunnel?.name ?? "?";
    const size = grant.tunnel_group ? (tunnelGroups.find((g) => g.id === grant.tunnel_group?.id)?.tunnel_ids.length ?? 0) : null;
    return (
        <li className="group/grant flex min-w-0 items-start gap-1.5">
            {grant.tunnel_group ? <FolderTree size={13} className="mt-[0.2rem] shrink-0 text-muted-foreground" aria-hidden /> : <HardDrive size={13} className="mt-[0.2rem] shrink-0 text-muted-foreground" aria-hidden />}
            <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-1.5 gap-y-0.5">
                <span className="min-w-0 text-sm text-foreground [overflow-wrap:anywhere]">{target}</span>
                {size !== null && <span className="text-xs tabular-nums text-muted-foreground">{size === 1 ? t("groups.grant.devices.one") : t("groups.grant.devices.other", { count: size })}</span>}
                {grant.accounts !== null && (
                    <Chip tone="warning" className="max-w-full truncate" title={grant.accounts.join(", ")}>
                        {t("groups.grant.only", { accounts: grant.accounts.join(", ") })}
                    </Chip>
                )}
            </span>
            <DropdownMenu>
                <DropdownMenuTrigger asChild>
                    <Button variant="ghost" size="icon-xs" className="-my-0.5 shrink-0 text-muted-foreground data-[state=open]:bg-accent" aria-label={t("groups.card.grantMenu", { target })}>
                        <MoreHorizontal />
                    </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-56">
                    <DropdownMenuItem onClick={onChange}>
                        <SquarePen /> {t("groups.card.changeAccounts")}
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem variant="destructive" onClick={onRevoke}>
                        <X /> {t("groups.grant.remove", { group: group.name, target })}
                    </DropdownMenuItem>
                </DropdownMenuContent>
            </DropdownMenu>
        </li>
    );
}

export function KeyGroupCard({
    group: g,
    keys,
    devices,
    tunnelGroups,
    onGive,
    onEdit,
    onDelete,
    onRevoke,
    onKey,
    onDevice,
}: {
    group: KeyGroup;
    keys: UserKey[];
    devices: KeyDevice[];
    tunnelGroups: TunnelGroup[];
    /** 打開授予視窗；`grant` = 從某筆授予的「改帳號…」來，先勾好它。/ Open the grant dialog; `grant` = from a grant's "Change accounts…", pre-picked. */
    onGive: (grant?: KeyGroupGrant) => void;
    onEdit: () => void;
    onDelete: () => void;
    onRevoke: (grant: KeyGroupGrant) => void;
    onKey: (id: number) => void;
    onDevice: (tunnelId: number) => void;
}) {
    const { t } = useI18n();
    const [open, setOpen] = useState({ keys: false, grants: false, devices: false });
    const flip = (k: keyof typeof open) => setOpen((o) => ({ ...o, [k]: !o[k] }));
    const id = `key-group-${g.id}`;
    const members = keys.filter((k) => g.key_ids.includes(k.id));
    const reach = reachSummary(g, tunnelGroups, devices);
    const total = reach.rows.length;
    const lit = members.length > 0 && g.grants.length > 0;
    const shownKeys = open.keys ? members : members.slice(0, KEYS_SHOWN);
    const shownGrants = open.grants ? g.grants : g.grants.slice(0, GRANTS_SHOWN);
    const shownDevices = open.devices ? reach.rows : reach.rows.slice(0, DEVICES_SHOWN);

    return (
        <li id={id} aria-labelledby={`${id}-title`} className="scroll-mt-20 overflow-hidden rounded-xl border border-border bg-card shadow-card">
            <header className="flex flex-wrap items-start justify-between gap-x-3 gap-y-2 border-b border-border/70 bg-surface px-4 py-3">
                <div className="min-w-0 flex-[1_1_16rem] space-y-1">
                    <h3 id={`${id}-title`} className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[0.9375rem] text-foreground">
                        <Layers size={15} className="shrink-0 text-muted-foreground" aria-hidden />
                        <span className="[overflow-wrap:anywhere]">{g.name}</span>
                        <TunnelLabels labels={g.labels} />
                    </h3>
                    {g.description && (
                        <p className="line-clamp-2 text-xs text-muted-foreground" title={g.description}>
                            {g.description.replace(/\s+/g, " ")}
                        </p>
                    )}
                </div>
                <div className="ml-auto flex shrink-0 items-center gap-1">
                    <Button variant="outline" size="sm" onClick={() => onGive()}>
                        <Send /> {t("groups.grant.add")}
                    </Button>
                    <GroupMenu name={g.name} onEdit={onEdit} onDelete={onDelete} />
                </div>
            </header>

            <div className="px-4 py-4">
                {/* 不用 FlowRow：它是 role="img"，裡面的按鈕讀屏器會讀不到。/ Not FlowRow: it is role="img", which hides the buttons inside from screen readers. */}
                <div className="@container">
                <div className="flex flex-col @3xl:flex-row @3xl:items-start" aria-label={t("groups.flow.aria", { group: g.name })} role="group">
                    {/* 金鑰 / Keys */}
                    <section className="flex min-w-0 flex-col gap-2 @3xl:w-[11rem] @3xl:shrink-0">
                        <StepTitle icon={KeyRound} title={t("groups.list.keys")} count={members.length} />
                        {members.length === 0 ? (
                            <Button variant="outline" size="xs" className="self-start border-dashed" onClick={onEdit}>
                                <Plus /> {t("groups.card.addKeys")}
                            </Button>
                        ) : (
                            // 窄的時候橫排換行（省高度），寬的時候一把一行。/ Narrow: names wrap in a row (saves height); wide: one per line.
                            <ul className="flex flex-wrap gap-x-3 gap-y-1 @3xl:flex-col @3xl:flex-nowrap">
                                {shownKeys.map((k) => (
                                    <li key={k.id} className="min-w-0">
                                        <button
                                            type="button"
                                            onClick={() => onKey(k.id)}
                                            className="-mx-1 inline-flex max-w-full items-baseline gap-1.5 rounded-sm px-1 text-left text-sm text-foreground hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                                        >
                                            <span className="min-w-0 [overflow-wrap:anywhere]">{k.host_friendly_name}</span>
                                            <span className="shrink-0 font-mono text-[0.75rem] text-muted-foreground">{k.key_type ?? ""}</span>
                                        </button>
                                    </li>
                                ))}
                            </ul>
                        )}
                        <Fold hidden={members.length - shownKeys.length} open={open.keys} onToggle={() => flip("keys")} label={t("groups.list.keys")} />
                    </section>

                    <FlowLink tone={lit ? "success" : "neutral"} className="my-2 @3xl:mx-3 @3xl:my-0 @3xl:mt-[0.15rem]" />

                    {/* 授予給 / Given to */}
                    <section className="flex min-w-0 flex-col gap-2 @3xl:w-[16rem] @3xl:shrink-0">
                        <StepTitle icon={Send} title={t("groups.key.goesTo")} count={g.grants.length} />
                        {g.grants.length === 0 ? (
                            <Button variant="outline" size="xs" className="self-start border-dashed" onClick={() => onGive()}>
                                <Send /> {t("groups.grant.add")}
                            </Button>
                        ) : (
                            <ul className="flex flex-col gap-1.5">
                                {shownGrants.map((gr) => (
                                    <GrantRow key={gr.id} group={g} grant={gr} tunnelGroups={tunnelGroups} onChange={() => onGive(gr)} onRevoke={() => onRevoke(gr)} />
                                ))}
                            </ul>
                        )}
                        <Fold hidden={g.grants.length - shownGrants.length} open={open.grants} onToggle={() => flip("grants")} label={t("groups.key.goesTo")} />
                    </section>

                    <FlowLink tone={lit && total > 0 ? "success" : "neutral"} className="my-2 @3xl:mx-3 @3xl:my-0 @3xl:mt-[0.15rem]" />

                    {/* 到達的裝置 / Devices reached */}
                    <section className="flex min-w-0 flex-col gap-2 @3xl:flex-1">
                        <StepTitle icon={HardDrive} title={t("groups.list.reaches")} count={total} />
                        {total === 0 ? (
                            <span className="text-xs text-muted-foreground">{t(g.grants.length > 0 ? "groups.flow.noDevices" : "groups.key.nowhere")}</span>
                        ) : (
                            <>
                                {/* 群組還沒有金鑰：沒有東西要裝，不畫進度條（不然會說成「沒有帳號」）。/ No keys yet: nothing to install, so no bar (it would read as "no account"). */}
                                {members.length === 0 ? (
                                    <span className="text-xs text-muted-foreground">{t("groups.flow.noKeys")}</span>
                                ) : (
                                <>
                                {/* 進度條：每台一格的比例，同狀態放在一起。/ The bar: each state's share of the devices. */}
                                <div className="flex h-1.5 w-full max-w-md overflow-hidden rounded-full bg-muted" aria-hidden>
                                    {STATE_ORDER.map((s) => (reach.counts[s] > 0 ? <span key={s} className={STATE_BG[s]} style={{ width: `${(reach.counts[s] / total) * 100}%` }} /> : null))}
                                </div>
                                <p className="flex flex-wrap gap-x-3 gap-y-0.5 text-xs">
                                    {STATE_ORDER.filter((s) => reach.counts[s] > 0).map((s) => (
                                        <span key={s} className={cn("inline-flex items-center gap-1", STATE_TEXT[s])}>
                                            <span className={cn("size-1.5 rounded-full", STATE_BG[s])} aria-hidden />
                                            {stateLabel(t, s, reach.counts[s])}
                                        </span>
                                    ))}
                                </p>
                                </>
                                )}
                                <ul className="flex flex-wrap gap-x-1 gap-y-1">
                                    {shownDevices.map(({ device: d, state }) => (
                                        <li key={d.tunnel_id} className="min-w-0">
                                            <button
                                                type="button"
                                                onClick={() => onDevice(d.tunnel_id)}
                                                title={members.length > 0 ? stateLabel(t, state, 1) : undefined}
                                                className="inline-flex max-w-full items-center gap-1.5 rounded-md px-1.5 py-0.5 text-sm text-foreground/85 ring-1 ring-inset ring-border hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                                            >
                                                {members.length > 0 && <span className={cn("size-1.5 shrink-0 rounded-full", STATE_BG[state])} aria-hidden />}
                                                <span className="min-w-0 [overflow-wrap:anywhere]">{d.host_friendly_name}</span>
                                            </button>
                                        </li>
                                    ))}
                                    {(open.devices || total > shownDevices.length) && (
                                        <li className="flex items-center">
                                            <Fold hidden={total - shownDevices.length} open={open.devices} onToggle={() => flip("devices")} label={t("groups.list.reaches")} />
                                        </li>
                                    )}
                                </ul>
                            </>
                        )}
                    </section>
                </div>
                </div>
            </div>
        </li>
    );
}
