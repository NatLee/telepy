"use client";

/**
 * 金鑰群組頁的清單：每個群組一張卡——名稱、幾把、標籤與說明、交給了哪裡（可直接收回）、「授予給…」與「⋯」；下面兩行：
 * 組裡的金鑰（名稱，按一下開那把的詳細資訊）與它碰到的裝置（按一下開那台的金鑰）。一把金鑰可以在好幾組，所以金鑰清單
 * 本身在「金鑰」頁，一把一列；這裡只寫名稱，不重複整列。名稱多時先列幾個、其餘收成「還有 N 個」。
 * The key groups page's list: one card per group — name, key count, labels and description, where it is given
 * (revocable in place), "Give to…" and "⋯"; below, two lines: its keys (names; a click opens that key) and the devices
 * it reaches (a click opens that device's keys). A key may be in several groups, so the key list itself is the Keys
 * page, one row per key; here only names, no repeated rows. Many names show a few and fold the rest into "N more".
 */
import React, { useState } from "react";
import { HardDrive, KeyRound, Layers, Send } from "lucide-react";
import { Button } from "@/components/ui/button";
import { TunnelLabels } from "@/components/tunnels/TunnelTags";
import { GroupGrants, GroupMenu, type useKeyGroupActions } from "@/components/keys/KeyGroupActions";
import { useI18n } from "@/lib/i18n";
import { keyGroupReach } from "@/lib/groups";
import type { KeyGroup, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

type Actions = ReturnType<typeof useKeyGroupActions>;

/** 一行名稱先列幾個。/ How many names a line shows before folding. */
const SHOWN = 8;

/** 一行可以按的名稱，多的收起來。/ A line of clickable names, the rest folded. */
function NameLine({ icon, label, items, empty, onPick }: { icon: React.ReactNode; label: string; items: { id: number; name: string }[]; empty: string; onPick: (id: number) => void }) {
    const { t } = useI18n();
    const [all, setAll] = useState(false);
    const shown = all ? items : items.slice(0, SHOWN);
    return (
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1 text-sm">
            <span className="w-full shrink-0 text-xs text-muted-foreground sm:w-24">{label}</span>
            {items.length === 0 ? (
                <span className="text-xs text-muted-foreground">{empty}</span>
            ) : (
                <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-1 gap-y-1">
                    {shown.map((it) => (
                        <button
                            key={it.id}
                            type="button"
                            onClick={() => onPick(it.id)}
                            className="inline-flex max-w-full items-center gap-1 rounded-sm px-1 py-0.5 text-foreground/85 hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                        >
                            {icon}
                            <span className="min-w-0 [overflow-wrap:anywhere]">{it.name}</span>
                        </button>
                    ))}
                    {items.length > SHOWN && (
                        <button
                            type="button"
                            onClick={() => setAll((v) => !v)}
                            aria-expanded={all}
                            aria-label={`${label}: ${all ? t("groups.list.showFewer") : t("groups.list.showMore", { count: items.length - SHOWN })}`}
                            className="rounded-sm px-1 text-xs text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                            {all ? t("groups.list.showFewer") : t("groups.list.showMore", { count: items.length - SHOWN })}
                        </button>
                    )}
                </span>
            )}
        </div>
    );
}

export function KeyGroupList({
    groups,
    keys,
    devices,
    tunnelGroups,
    actions,
    onKey,
    onDevice,
}: {
    groups: KeyGroup[];
    keys: UserKey[];
    devices: KeyDevice[];
    tunnelGroups: TunnelGroup[];
    actions: Actions;
    onKey: (id: number) => void;
    onDevice: (tunnelId: number) => void;
}) {
    const { t } = useI18n();
    return (
        <ul data-refresh-list className="space-y-3">
            {groups.map((g) => {
                const id = `key-group-${g.id}`;
                const members = keys.filter((k) => g.key_ids.includes(k.id)).map((k) => ({ id: k.id, name: k.host_friendly_name }));
                // 它碰到的、我能用的裝置。/ The devices it reaches that I can use.
                const reach = keyGroupReach(g, tunnelGroups)
                    .map((r) => devices.find((d) => d.tunnel_id === r.tunnelId))
                    .filter((d): d is KeyDevice => !!d)
                    .map((d) => ({ id: d.tunnel_id, name: d.host_friendly_name }));
                return (
                    <li key={g.id} id={id} aria-labelledby={`${id}-title`} className="scroll-mt-20 overflow-hidden rounded-xl border border-border bg-card shadow-card">
                        <header className="flex flex-wrap items-start justify-between gap-x-3 gap-y-2 border-b border-border/70 bg-surface px-4 py-3">
                            <div className="min-w-0 flex-[1_1_16rem] space-y-1.5">
                                <h3 id={`${id}-title`} className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[0.9375rem] text-foreground">
                                    <Layers size={15} className="shrink-0 text-muted-foreground" aria-hidden />
                                    <span className="[overflow-wrap:anywhere]">{g.name}</span>
                                    <span className="text-xs text-muted-foreground">{t("groups.device.keyCount", { count: g.key_ids.length })}</span>
                                </h3>
                                {(g.description || g.labels.length > 0) && (
                                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                        <TunnelLabels labels={g.labels} />
                                        {g.description && <p className="line-clamp-2 min-w-[min(100%,16rem)] flex-1 text-xs text-muted-foreground" title={g.description}>{g.description.replace(/\s+/g, " ")}</p>}
                                    </div>
                                )}
                                <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
                                    <span className="shrink-0">{t("groups.key.goesTo")}</span>
                                    <GroupGrants group={g} tunnelGroups={tunnelGroups} onRevoke={(gr) => actions.revoke(g, gr)} />
                                </div>
                            </div>
                            <div className="ml-auto flex shrink-0 items-center gap-1">
                                <Button variant="outline" size="sm" onClick={() => actions.grant(g)}>
                                    <Send /> {t("groups.grant.add")}
                                </Button>
                                <GroupMenu name={g.name} onEdit={() => actions.edit(g)} onDelete={() => actions.remove(g)} />
                            </div>
                        </header>
                        <div className="space-y-2 px-4 py-3">
                            <NameLine
                                icon={<KeyRound size={13} className="shrink-0 text-muted-foreground" aria-hidden />}
                                label={t("groups.list.keys")}
                                items={members}
                                empty={t("groups.key.noKeys")}
                                onPick={onKey}
                            />
                            <NameLine
                                icon={<HardDrive size={13} className="shrink-0 text-muted-foreground" aria-hidden />}
                                label={t("groups.list.reaches")}
                                items={reach}
                                empty={t(g.grants.length > 0 ? "groups.flow.noDevices" : "groups.key.nowhere")}
                                onPick={onDevice}
                            />
                        </div>
                    </li>
                );
            })}
        </ul>
    );
}
