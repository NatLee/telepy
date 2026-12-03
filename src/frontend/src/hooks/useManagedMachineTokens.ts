/**
 * 我管理的每一條通道（擁有者或 ADMIN）上的機器 token，一次列出（`GET /api/reverse/machine-tokens`）+ 撤銷其中一把
 * （走它那條通道的端點）。API 頁的「機器 token」分頁與「活動」的篩選用。
 * The machine tokens on every tunnel I manage (owner or ADMIN) in one list, plus revoking one (through its own
 * tunnel's endpoint). Used by the API page's Machine tokens tab and its Activity filter.
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch } from "@/lib/api";
import { sortTokens } from "@/lib/apiTokens";
import type { MachineToken, ManagedMachineTokens } from "@/lib/machineTokens";

export function useManagedMachineTokens() {
    const [data, setData] = useState<ManagedMachineTokens | null>(null);
    const [failed, setFailed] = useState(false);

    const reload = useCallback(async () => {
        try {
            const res = await apiFetch("/api/reverse/machine-tokens");
            if (!res.ok) throw new Error(String(res.status));
            const d = (await res.json()) as ManagedMachineTokens;
            setData({ ...d, tokens: sortTokens(d.tokens) as MachineToken[] });
            setFailed(false);
        } catch {
            setFailed(true);
        }
    }, []);

    useEffect(() => {
        void reload();
    }, [reload]);

    const revoke = useCallback(
        async (t: MachineToken): Promise<boolean> => {
            if (!t.tunnel) return false;
            const res = await apiFetch(`/api/reverse/server/${t.tunnel.id}/machine-tokens/${t.id}`, { method: "DELETE" });
            if (!res.ok && res.status !== 404) return false;
            await reload();
            return true;
        },
        [reload]
    );

    return { tokens: data?.tokens ?? null, scopes: data?.scopes ?? [], failed, reload, revoke };
}
