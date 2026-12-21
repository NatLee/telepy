/**
 * 我的通道群組（每個人自己的資料夾）：讀取、建立、編輯（名稱 / 說明 / 標籤 / 成員，一個請求）、刪除、排序、把一條通道換組。
 * 每次改動後端都回整份清單，照答案的順序套用（`useOrderedList`）；排序與換組先改畫面再送出，失敗就重讀。
 * My tunnel groups (personal folders): load, create, edit (name / description / labels / members, in one request), delete, reorder, move one tunnel.
 * Every write answers the whole list, applied in the order of the answers (`useOrderedList`); reordering and moving update the screen first.
 */
import { useCallback } from "react";
import { useOrderedList } from "@/hooks/useOrderedList";
import { fromElsewhere, tabId } from "@/lib/tabId";
import { useReconnect } from "@/hooks/useKeySourcesFollow";
import { useNotificationWsStatus } from "@/components/layout/AppLayout";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import type { GroupPatch } from "@/lib/groups";
import type { GroupMeta, GroupsReply, TunnelGroup } from "@/types/groups";

/** 寫入的結果：成功時有剛改到的群組，失敗時有錯誤訊息（`name` 欄位的錯另外給，表單顯示在欄位下）。 */
export interface GroupWrite<T> {
    ok: boolean;
    group: T | null;
    nameError?: string;
}

/** 後端的 `{field: [msg]}` 取第一句。/ First message of a `{field: [msg]}` error. */
export function fieldMessage(body: unknown, field: string): string | undefined {
    const v = (body as Record<string, unknown> | null)?.[field];
    if (Array.isArray(v) && v.length) return String(v[0]);
    return undefined;
}

export function useTunnelGroups() {
    const { t } = useI18n();
    const { showError } = useToast();
    // 清單照伺服器答案的順序（`useOrderedList`，#734）：寫入帶回的整份清單也是一個答案，晚到的不會蓋過更新的讀取；讀不到時
    // 過一下再試——不然畫面一直停在舊的分組，直到下一則通知（#661）。
    // The list follows the order of the server's answers (`useOrderedList`, #734): the whole list a write brings back is
    // one more answer, and a late one never replaces a newer read; a failed read is tried again later — otherwise the
    // screen keeps the old grouping until the next notification (#661).
    const list = useOrderedList<TunnelGroup[]>({
        initial: [],
        retry: true,
        read: async () => {
            const res = await apiFetch("/api/reverse/tunnel-groups");
            const body = await readJson<GroupsReply<TunnelGroup>>(res);
            return res.ok && Array.isArray(body?.groups) ? { ok: true, list: body.groups } : { ok: false };
        },
    });
    const { load, write: ordered, setLocal } = list;

    // 別處改了通道群組（另一個分頁、CLI），或某條通道不再分享給我（它會離開我的群組）、通知的連線斷過又接上：重讀。
    // 自己的寫入還在路上也沒關係：寫入完成時的規則會再讀一次。
    // Tunnel groups changed elsewhere (another tab, the CLI), a tunnel is no longer shared with me (it leaves my group),
    // or the notification connection came back: read again. A write of our own on its way does not matter: the rule at
    // the end of the write reads again.
    const follow = useCallback(() => void load(), [load]);
    useReconnect(useNotificationWsStatus().isConnected, follow);
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.KEY_SOURCES_CHANGED]: (msg) => {
            if (msg.scope === "tunnel-groups" && fromElsewhere(msg, tabId())) follow();
        },
        // 通道不再分享給我、或被刪掉 / 改了：它會離開我的群組。/ A tunnel no longer shared with me, deleted or changed: it leaves my group.
        [NOTIFICATION_ACTIONS.TUNNEL_UNSHARED]: follow,
        [NOTIFICATION_ACTIONS.UPDATED_TUNNELS]: follow,
    });

    const write = useCallback(
        (path: string, method: string, body?: unknown, local = false): Promise<GroupWrite<TunnelGroup>> =>
            ordered<GroupWrite<TunnelGroup>>(
                async () => {
                    try {
                        const res = await apiFetch(path, { method, body: body === undefined ? undefined : JSON.stringify(body) });
                        const reply = await readJson<GroupsReply<TunnelGroup>>(res);
                        if (res.ok && reply) return { ok: true, list: Array.isArray(reply.groups) ? reply.groups : null, value: { ok: true, group: reply.group } };
                        const nameError = fieldMessage(reply, "name");
                        if (!nameError) showError(responseError(res, reply, t("groups.saveFailed")));
                        return { ok: false, value: { ok: false, group: null, nameError } };
                    } catch (e) {
                        showError(e instanceof Error ? e.message : t("groups.saveFailed"));
                        return { ok: false, value: { ok: false, group: null } };
                    }
                },
                { local }
            ),
        [ordered, showError, t]
    );

    const create = useCallback((name: string, tunnelIds: number[] = [], meta?: GroupMeta) => write("/api/reverse/tunnel-groups", "POST", { name, tunnel_ids: tunnelIds, ...meta }), [write]);
    /** 只送有改的欄位；`tunnel_ids` = 順便把成員整組換掉（一個請求，後端全部檢查過才寫）。/ Sends only the fields that changed; `tunnel_ids` also replaces the members (one request, checked whole before it is written). */
    const update = useCallback((id: number, patch: GroupPatch<"tunnel_ids">) => write(`/api/reverse/tunnel-groups/${id}`, "PATCH", patch), [write]);
    const remove = useCallback((id: number) => write(`/api/reverse/tunnel-groups/${id}`, "DELETE"), [write]);

    // 排序與換組先改畫面再送出；沒寫成就重讀（`local`）。/ Reordering and moving change the screen first; a write that
    // fails reads again (`local`).
    const reorder = useCallback(
        (ids: number[]) => {
            setLocal((prev) => ids.flatMap((id, position) => prev.filter((g) => g.id === id).map((g) => ({ ...g, position }))));
            return write("/api/reverse/tunnel-groups/order", "PUT", { ids }, true);
        },
        [setLocal, write]
    );

    const moveTunnel = useCallback(
        (tunnelId: number, groupId: number | null) => {
            setLocal((prev) =>
                prev.map((g) => {
                    const without = g.tunnel_ids.filter((id) => id !== tunnelId);
                    return { ...g, tunnel_ids: g.id === groupId ? [...without, tunnelId] : without };
                })
            );
            return write(`/api/reverse/server/${tunnelId}/group`, "PUT", { group_id: groupId }, true);
        },
        [setLocal, write]
    );

    return { groups: list.data, loaded: list.loaded, load, create, update, remove, reorder, moveTunnel };
}
