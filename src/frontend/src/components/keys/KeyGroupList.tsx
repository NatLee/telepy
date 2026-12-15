"use client";

/**
 * 金鑰群組頁的清單：每個群組一張流向卡（`KeyGroupCard`：金鑰 → 授予給 → 到達的裝置與安裝進度）。
 * The Key groups page's list: one flow card per group (`KeyGroupCard`: keys → given to → devices reached, with install
 * progress).
 */
import React from "react";
import { KeyGroupCard } from "@/components/keys/KeyGroupCard";
import type { useKeyGroupActions } from "@/components/keys/KeyGroupActions";
import type { KeyGroup, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

type Actions = ReturnType<typeof useKeyGroupActions>;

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
    return (
        <ul data-refresh-list className="space-y-3">
            {groups.map((g) => (
                <KeyGroupCard
                    key={g.id}
                    group={g}
                    keys={keys}
                    devices={devices}
                    tunnelGroups={tunnelGroups}
                    onGive={(grant) => actions.grant(g, grant)}
                    onEdit={() => actions.edit(g)}
                    onDelete={() => actions.remove(g)}
                    onRevoke={(grant) => actions.revoke(g, grant)}
                    onKey={onKey}
                    onDevice={onDevice}
                />
            ))}
        </ul>
    );
}
