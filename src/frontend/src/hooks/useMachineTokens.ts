/**
 * 一條通道的通道 token：清單 + 建立規則（可選的帳號、scope、到期規則）/ 建立（帳號有第二因素時先再驗證一次）/ 撤銷 /
 * 一把 token 的呼叫紀錄。只有通道的 owner / ADMIN 打得到這些端點。
 * A tunnel's tunnel tokens: the list plus the rules for creating one (accounts, scopes, expiry rules), create
 * (re-authenticating first once the account has a factor), revoke, and one token's calls. Owner / ADMIN only.
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch } from "@/lib/api";
import { useReauth } from "@/hooks/useReauth";
import { needsReauth } from "@/lib/mfa";
import { sortTokens } from "@/lib/apiTokens";
import type { MachineToken, MachineTokenRules } from "@/lib/machineTokens";

export interface NewMachineTokenBody {
    name: string;
    scopes: string[];
    account: string;
    expires_at: string;
    /** 只有勾了 proxy:use 才送；null = 不限。/ Sent only with proxy:use; null = anywhere. */
    proxy_destinations?: string[] | null;
}

export type MachineCreateResult = { ok: true; token: MachineToken; secret: string } | { ok: false; errors: Record<string, string>; message?: string } | { ok: false; cancelled: true };

export interface MachineCall {
    id: number;
    at: string;
    kind: string;
    method: string;
    route: string;
    status: number;
    duration_ms: number | null;
    ip: string | null;
    error: string | null;
}

async function readJson(res: Response): Promise<unknown> {
    try {
        return await res.json();
    } catch {
        return null;
    }
}

/** `{field: [msg]}` → `{field: msg}`。/ DRF field errors flattened. */
function fieldErrors(body: unknown): Record<string, string> {
    const out: Record<string, string> = {};
    if (body && typeof body === "object") {
        for (const [k, v] of Object.entries(body as Record<string, unknown>)) {
            if (Array.isArray(v) && typeof v[0] === "string") out[k] = v[0];
        }
    }
    return out;
}

export function useMachineTokens(tunnelId: number) {
    const endpoint = `/api/reverse/server/${tunnelId}/machine-tokens`;
    const [rules, setRules] = useState<MachineTokenRules | null>(null);
    const [failed, setFailed] = useState(false);
    const reauth = useReauth();

    const reload = useCallback(async () => {
        try {
            const res = await apiFetch(endpoint);
            if (!res.ok) throw new Error(String(res.status));
            const data = (await res.json()) as MachineTokenRules;
            setRules({ ...data, tokens: sortTokens(data.tokens) as MachineToken[] });
            setFailed(false);
        } catch {
            setFailed(true);
        }
    }, [endpoint]);

    useEffect(() => {
        void reload();
    }, [reload]);

    const create = useCallback(
        async (body: NewMachineTokenBody): Promise<MachineCreateResult> => {
            const send = (proof?: unknown) => apiFetch(endpoint, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(proof ? { ...body, reauth: proof } : body) });
            let res = await send();
            let data = await readJson(res);
            const methods = needsReauth(res.status, data);
            if (methods) {
                const proof = await reauth.request(methods);
                if (!proof) return { ok: false, cancelled: true };
                res = await send(proof);
                data = await readJson(res);
            }
            if (res.status === 201) {
                const d = data as { token: MachineToken; secret: string };
                await reload();
                return { ok: true, token: d.token, secret: d.secret };
            }
            const b = (data ?? {}) as { error?: string; detail?: string };
            return { ok: false, errors: fieldErrors(data), message: b.error ?? b.detail };
        },
        [endpoint, reauth, reload]
    );

    const revoke = useCallback(
        async (t: MachineToken): Promise<boolean> => {
            const res = await apiFetch(`${endpoint}/${t.id}`, { method: "DELETE" });
            if (!res.ok && res.status !== 404) return false;
            await reload();
            return true;
        },
        [endpoint, reload]
    );

    const calls = useCallback(
        async (t: MachineToken): Promise<{ calls: MachineCall[]; has_more: boolean } | null> => {
            try {
                const res = await apiFetch(`${endpoint}/${t.id}/calls?limit=100`);
                return res.ok ? ((await res.json()) as { calls: MachineCall[]; has_more: boolean }) : null;
            } catch {
                return null;
            }
        },
        [endpoint]
    );

    return { rules, failed, reload, create, revoke, calls, reauthDialog: reauth.dialog };
}
