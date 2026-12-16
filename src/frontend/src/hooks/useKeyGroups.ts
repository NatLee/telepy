/**
 * 我的金鑰群組：讀取、建立、編輯（名稱 / 說明 / 標籤 / 金鑰，一個請求）、刪除、授予（給通道與通道群組，一次可以好幾個，可只給某些帳號）、改 / 收回授予。
 * 改動會讓 Telepy 把金鑰裝上 / 移除，所以每次成功後呼叫 `onChanged`（金鑰頁重抓裝置矩陣）。
 * My key groups: load, create, edit (name / description / labels / keys, in one request), delete, grant (to tunnels and tunnel groups, several at
 * once, optionally to some accounts only), change or revoke a grant. Writes move keys on devices, so `onChanged` runs after each.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { freshness } from "@/lib/freshness";
import { sourceStore } from "@/lib/sourceVersion";
import { useSourceVersion } from "@/hooks/useSourceVersion";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { fieldMessage, type GroupWrite } from "@/hooks/useTunnelGroups";
import type { GroupPatch } from "@/lib/groups";
import type { GroupMeta, GroupsReply, KeyGroup } from "@/types/groups";

/** 授予的對象。/ What to grant to. */
export type GrantTarget = { tunnel_id: number } | { tunnel_group_id: number };

export function useKeyGroups(onChanged?: () => void) {
    const { t } = useI18n();
    const { showError } = useToast();
    const [groups, setGroups] = useState<KeyGroup[]>([]);
    const [loaded, setLoaded] = useState(false);
    const changed = useRef(onChanged);
    changed.current = onChanged;

    // 群組的讀取照出發順序；寫入成功時之前發出的讀取都不算了（晚到的舊清單不會把剛改的群組蓋回去）。
    // Group reads apply in the order they started; a successful write voids reads sent before (a late old list never
    // puts back the group just changed).
    const answers = useRef(freshness());
    const load = useCallback(async () => {
        const n = answers.current.take();
        try {
            const res = await apiFetch("/api/reverse/user/key-groups");
            const body = await readJson<GroupsReply<KeyGroup>>(res);
            if (res.ok && body && answers.current.accept(n)) setGroups(body.groups);
        } catch {
            /* keep what we have */
        } finally {
            setLoaded(true);
        }
    }, []);

    useEffect(() => {
        void load();
    }, [load]);
    // 金鑰來源換版本了（別處改了東西）：群組也重讀，免得之後用舊的成員清單整組取代掉別人剛加的。
    // A new key-source version (a change elsewhere): groups read again too, so an old member list never replaces the
    // whole set later and drops what was just added.
    const sharedVersion = useSourceVersion().version;
    useEffect(() => {
        if (sharedVersion > 0) void load();
    }, [sharedVersion, load]);

    const write = useCallback(
        async (path: string, method: string, body?: unknown): Promise<GroupWrite<KeyGroup>> => {
            // 群組的變更會改金鑰的來源：算進共用的寫入狀態。/ A group change can change key sources: counted in the shared write state.
            const end = sourceStore.begin();
            try {
                const res = await apiFetch(path, { method, body: body === undefined ? undefined : JSON.stringify(body) });
                const reply = await readJson<GroupsReply<KeyGroup>>(res);
                end(res.ok && !!reply);
                if (res.ok && reply) {
                    answers.current.reset();
                    setGroups(reply.groups);
                    changed.current?.();
                    return { ok: true, group: reply.group };
                }
                const nameError = fieldMessage(reply, "name");
                if (!nameError) showError(responseError(res, reply, t("groups.saveFailed")));
                return { ok: false, group: null, nameError };
            } catch (e) {
                end(false);
                showError(e instanceof Error ? e.message : t("groups.saveFailed"));
                return { ok: false, group: null };
            }
        },
        [showError, t]
    );

    const base = "/api/reverse/user/key-groups";
    const create = useCallback((name: string, keyIds: number[] = [], meta?: GroupMeta) => write(base, "POST", { name, key_ids: keyIds, ...meta }), [write]);
    /** 只送有改的欄位；`key_ids` = 順便把金鑰整組換掉（一個請求，後端全部檢查過才寫）。/ Sends only the fields that changed; `key_ids` also replaces the keys (one request, checked whole before it is written). */
    const update = useCallback((id: number, patch: GroupPatch<"key_ids">) => write(`${base}/${id}`, "PATCH", patch), [write]);
    const remove = useCallback((id: number) => write(`${base}/${id}`, "DELETE"), [write]);
    /** 一次授予好幾個對象（後端全部檢查過才一起寫）。/ Grant several targets at once (the backend writes all or none). */
    const grant = useCallback((id: number, targets: GrantTarget[], accounts: string[] | null) => write(`${base}/${id}/grants`, "POST", { targets, accounts }), [write]);
    const updateGrant = useCallback((id: number, grantId: number, accounts: string[] | null) => write(`${base}/${id}/grants/${grantId}`, "PATCH", { accounts }), [write]);
    const revoke = useCallback((id: number, grantId: number) => write(`${base}/${id}/grants/${grantId}`, "DELETE"), [write]);

    return { groups, loaded, load, create, update, remove, grant, updateGrant, revoke };
}
