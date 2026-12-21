/**
 * 分享彈窗的「群組」分頁：通道分享給哪些使用者群組，新增、改、收回（`/api/reverse/server/{id}/group-shares`）。
 * 清單照答案的順序（`useOrderedList`）：寫入帶回的整份清單也是一個答案。
 * The share dialog's Groups tab: the user groups a tunnel is shared with; add, change, remove. The list applies
 * answers in order (`useOrderedList`): the whole list a write brings back is one more answer.
 */
import { useEffect, useState } from "react";
import { useOrderedList } from "@/hooks/useOrderedList";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { parseGroupShares, type GroupShareList, type SharePermission } from "@/lib/groupShares";

export interface GroupSharePatch {
    permission_type?: SharePermission;
    allowed_target_username_ids?: number[];
    /** null = 一直有效。/ null = no end. */
    expires_at?: string | null;
}

export function useGroupShares(tunnelId: number | null, isOpen: boolean, onChanged?: () => void) {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const [busy, setBusy] = useState(false);
    const base = tunnelId ? `/api/reverse/server/${tunnelId}/group-shares` : null;

    // 讀不到就留著現有的，下次通知再抓。/ A failed read keeps what is shown; fetched again on the next notification.
    const shares = useOrderedList<GroupShareList | null>({
        initial: null,
        auto: false,
        read: async () => {
            if (!base) return { ok: false };
            const res = await apiFetch(base);
            if (!res.ok) return { ok: false };
            // 200 但內容壞了：讀不到，不是「沒有分享」。/ A 200 with a broken body is a failure, not "no shares".
            const data = await readJson<{ shares?: unknown }>(res);
            return data && Array.isArray(data.shares) ? { ok: true, list: parseGroupShares(data) } : { ok: false };
        },
    });
    const { load, restart, write: ordered } = shares;

    // 打開、或換了一條通道：之前的答案全部作廢（另一條通道的晚到答案不會放上來），畫面先清空（不顯示上一條的分享），重讀。
    // Opening, or another tunnel: every earlier answer is void (a late one for another tunnel never shows), the screen
    // is cleared first (never the previous tunnel's shares), read again.
    useEffect(() => {
        if (isOpen && base) restart(null);
    }, [isOpen, base, restart]);

    const refreshOn = (msg: { tunnel_id?: number }) => {
        if (isOpen && msg.tunnel_id === tunnelId) void load();
    };
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.TUNNEL_SHARED]: refreshOn,
        [NOTIFICATION_ACTIONS.TUNNEL_UNSHARED]: refreshOn,
        [NOTIFICATION_ACTIONS.TUNNEL_PERMISSION_UPDATED]: refreshOn,
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: refreshOn,
    });

    /** 寫入：成功時回答（整份清單）照順序放上去，回 true。/ A write: on success its answer (the whole list) is applied in order; returns true. */
    const write = async (url: string, method: string, body: unknown, ok: string, failed: string): Promise<boolean> => {
        setBusy(true);
        try {
            return await ordered<boolean>(async () => {
                try {
                    const res = await apiFetch(url, { method, body: body === undefined ? undefined : JSON.stringify(body) });
                    const data = await readJson(res);
                    if (!res.ok) {
                        showError(responseError(res, data, failed));
                        return { ok: false, value: false };
                    }
                    showSuccess(ok);
                    onChanged?.();
                    // 回答看不懂就不放，照規則重讀。/ An unreadable answer is not applied; the rule reads again.
                    const valid = data && typeof data === "object" && Array.isArray((data as { shares?: unknown }).shares);
                    return { ok: true, list: valid ? parseGroupShares(data) : null, value: true };
                } catch (e: unknown) {
                    showError(e instanceof Error ? e.message : failed);
                    return { ok: false, value: false };
                }
            });
        } finally {
            setBusy(false);
        }
    };

    const share = (groupId: number, permission: SharePermission, accounts: number[], expiresAt: string | null) =>
        base
            ? write(base, "POST", { group_id: groupId, permission_type: permission, allowed_target_username_ids: accounts, expires_at: expiresAt ?? undefined }, t("share.group.shared"), t("share.group.shareFailed"))
            : Promise.resolve(false);

    const update = (id: number, patch: GroupSharePatch) =>
        base ? write(`${base}/${id}`, "PATCH", patch, t("share.group.updated"), t("share.group.updateFailed")) : Promise.resolve(false);

    const remove = (id: number) => (base ? write(`${base}/${id}`, "DELETE", undefined, t("share.group.removed"), t("share.group.removeFailed")) : Promise.resolve(false));

    return { list: shares.data, busy, share, update, remove, reload: load };
}
