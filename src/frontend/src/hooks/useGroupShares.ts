/**
 * 分享彈窗的「群組」分頁：通道分享給哪些使用者群組，新增、改、收回（`/api/reverse/server/{id}/group-shares`）。
 * 每一個改動都先問會改到誰（`useShareChange`）。清單照答案的順序（`useOrderedList`）：寫入帶回的整份清單也是一個答案。
 * The share dialog's Groups tab: the user groups a tunnel is shared with; add, change, remove. Every change first asks whom
 * it would reach (`useShareChange`). The list applies answers in order (`useOrderedList`): the whole list a write brings
 * back is one more answer.
 */
import { useEffect } from "react";
import { useOrderedList } from "@/hooks/useOrderedList";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { parseGroupShares, type GroupShare, type GroupShareList, type SharePermission } from "@/lib/groupShares";
import { whoLoses } from "@/lib/alsoReached";
import type { ShareChange } from "@/lib/shareChange";
import { useShareChange } from "@/components/tunnels/ShareChange";

export interface GroupSharePatch {
    permission_type?: SharePermission;
    allowed_target_username_ids?: number[];
    /** null = 一直有效。/ null = no end. */
    expires_at?: string | null;
}

export function useGroupShares(tunnelId: number | null, isOpen: boolean, onChanged?: () => void) {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const { make, busy, dialog } = useShareChange();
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
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => {
            if (isOpen) void load();
        },
    });

    /** 做一個改動：成功時的回答（整份清單）照順序放上去；回答有沒有做成。/ Make a change: on success its answer (the whole list) is applied in order; tells whether it was made. */
    const change = async (what: ShareChange, ok: string, failed: string): Promise<boolean> => {
        // 只有真正送出的那一次算一次寫入：讓人看清單的時候，別的答案照常放上去。/ Only the request that is really made counts as a write: while the list is being looked at, other answers are applied as usual.
        const sending: ShareChange["sending"] = (go) =>
            ordered(async () => {
                const done = await go();
                // 回答看不懂就不放，照規則重讀。/ An unreadable answer is not applied; the rule reads again.
                const valid = Array.isArray((done.data as { shares?: unknown } | null)?.shares);
                return { ok: done.res.ok, list: done.res.ok && valid ? parseGroupShares(done.data) : null, value: done };
            });
        try {
            const answer = await make({ ...what, sending });
            if (!answer) return false;
            if (!answer.res.ok) {
                showError(responseError(answer.res, answer.data, failed));
                // 群組可能已經不在了，或分享被別人改過（不一定有通知）：重讀。/ The group may be gone, or somebody else changed the share (not everything is notified): read again.
                void load();
                return false;
            }
            showSuccess(ok);
            onChanged?.();
            return true;
        } catch (e: unknown) {
            showError(e instanceof Error && e.message ? e.message : failed);
            return false;
        }
    };

    const share = async (groupId: number, permission: SharePermission, accounts: number[], expiresAt: string | null) => {
        if (!base) return false;
        const body = { group_id: groupId, permission_type: permission, allowed_target_username_ids: accounts, expires_at: expiresAt ?? undefined };
        return change({ method: "POST", request: () => ({ path: base, body }) }, t("share.group.shared"), t("share.group.shareFailed"));
    };

    const update = async (id: number, patch: GroupSharePatch) =>
        base !== null && change({ method: "PATCH", request: () => ({ path: `${base}/${id}`, body: patch }) }, t("share.group.updated"), t("share.group.updateFailed"));

    /** 幾個人會進不來，看剛問到的清單。/ How many are locked out, from the list just asked for. */
    const leaving = (people: number) =>
        people === 0 ? t("share.group.removeMessage.none") : people === 1 ? t("share.group.removeMessage.one") : t("share.group.removeMessage.other", { count: people });

    /** 不再分享給這個群組：一定先問。/ Stop sharing with this group: always asked first. */
    const remove = async ({ id, name }: GroupShare) =>
        base !== null &&
        change(
            {
                method: "DELETE",
                always: true,
                request: () => ({ path: `${base}/${id}` }),
                question: (look) => {
                    const { gone, nobody, rest } = whoLoses(look);
                    // 有人會進不來，但不是這個群組裡馬上的：「沒有人會失去存取」就不對了，是誰、什麼時候，下面的清單會說。
                    // Somebody is locked out, though not one of its people at once: "nobody loses access" would be wrong, and who and when is in the list below.
                    const message = gone > 0 || nobody ? leaving(gone) : look.others.length > 0 ? t("share.also.why") : "";
                    return { title: t("share.group.removeTitle", { name }), message, confirmText: t("share.group.remove"), named: rest };
                },
            },
            t("share.group.removed"),
            t("share.group.removeFailed"),
        );

    return { list: shares.data, busy, share, update, remove, reload: load, dialog };
}
