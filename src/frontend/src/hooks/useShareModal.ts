/**
 * 分享視窗「人員」與「新增分享」兩頁的資料和動作。每一個改動都交給 `useShareChange`：先問伺服器會改到誰，要不要讓人看過
 * 清單再做由它決定。
 * The data and actions of the share dialog's people and add tabs. Every change goes through `useShareChange`: it asks the
 * server whom it would reach first, and decides whether the list has to be looked at before it is made.
 */
import { useState, useEffect, useCallback } from "react";
import { apiFetch, responseError } from "@/lib/api";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { ReverseServerUsername } from "@/types/tunnel";
import { useI18n } from "@/lib/i18n";
import { goesBackTo, type Look } from "@/lib/alsoReached";
import { unshareQuery, type Fallback, type Held } from "@/lib/fallback";
import { shareExpiryValue, type ShareExpiryPreset } from "@/lib/shareExpiry";
import type { MachineTokenRef } from "@/components/tunnels/KeepMachineTokens";
import { useShareChange } from "@/components/tunnels/ShareChange";
import type { ShareChange, ShareQuestion } from "@/lib/shareChange";

/** 要取消誰的分享。/ Whose share to stop. */
export interface UnshareRow {
    userId: number;
    username: string;
    /** 對方在這條通道建的通道 token。/ The tunnel tokens they made on this tunnel. */
    tokens: MachineTokenRef[];
    /** 現在有什麼、到什麼時候。/ What they hold now, and until when. */
    held: Held;
    expiresAt: string | null;
    /** 名單上寫的：沒有自己的分享的話照哪個群組。/ What the list says: the group they would go by without their own share. */
    fallback: Fallback | null;
}

/** canAdd：能新增分享（「分享隧道」功能開著）；關著就不抓可分享的人（API 會 403）。/ canAdd: may add shares; skips the available-users fetch otherwise. */
export function useShareModal(tunnelId: number | null, isOpen: boolean, canAdd = true) {
    const { t } = useI18n();
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const [sharedUsers, setSharedUsers] = useState<any[]>([]);
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const [availableUsers, setAvailableUsers] = useState<any[]>([]);
    const [selectedUser, setSelectedUser] = useState<string>("");
    const [loading, setLoading] = useState(false);
    const [tunnelUsernames, setTunnelUsernames] = useState<ReverseServerUsername[]>([]);
    const [selectedAllowedIds, setSelectedAllowedIds] = useState<number[]>([]);
    const [editTargetUsersModal, setEditTargetUsersModal] = useState<{ userId: number, username: string, allowedIds: number[] } | null>(null);
    // 新分享的期限。/ How long a new share lasts.
    const [expiryPreset, setExpiryPreset] = useState<ShareExpiryPreset>("never");
    const [expiryDate, setExpiryDate] = useState("");
    const { showSuccess, showError, showToast } = useToast();
    const { make, waiting, dialog, cancel } = useShareChange();

    const fetchUsers = useCallback(async () => {
        if (!tunnelId) return;
        setLoading(true);
        try {
            const [sharedRes, availableRes, usernamesRes] = await Promise.all([
                apiFetch(`/tunnels/shared-users/${tunnelId}`),
                canAdd ? apiFetch(`/tunnels/available-users/${tunnelId}`) : Promise.resolve(null),
                apiFetch(`/api/reverse/server/${tunnelId}/usernames`),
            ]);

            if (sharedRes.ok && (!availableRes || availableRes.ok)) {
                setSharedUsers((await sharedRes.json()).users);
                setAvailableUsers(availableRes ? (await availableRes.json()).users : []);
            } else {
                showError(t("share.fetchSharedFailed"));
            }
            if (usernamesRes.ok) {
                const data = await usernamesRes.json();
                setTunnelUsernames(data?.usernames ?? []);
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.fetchUsersFailed"));
        } finally {
            setLoading(false);
        }
    }, [tunnelId, canAdd, showError, t]);

    useEffect(() => {
        if (isOpen) {
            fetchUsers();
            setSelectedUser("");
            // 上次取消時勾的帳號不帶到這次。/ Accounts ticked in a cancelled attempt don't go out with this one.
            setSelectedAllowedIds([]);
            setExpiryPreset("never");
            setExpiryDate("");
        }
    }, [isOpen, fetchUsers]);

    // Handle WebSocket updates for shares, permissions, and allowed usernames
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.TUNNEL_SHARED]: (msg) => {
            if (isOpen && msg.tunnel_id === tunnelId) fetchUsers();
        },
        [NOTIFICATION_ACTIONS.TUNNEL_UNSHARED]: (msg) => {
            if (isOpen && msg.tunnel_id === tunnelId) fetchUsers();
        },
        [NOTIFICATION_ACTIONS.TUNNEL_PERMISSION_UPDATED]: (msg) => {
            if (isOpen && msg.tunnel_id === tunnelId) fetchUsers();
        },
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: (msg) => {
            if (isOpen && msg.tunnel_id === tunnelId) fetchUsers();
        }
    });

    /** 做一個改動：成功才 `done` 並重讀名單，失敗說出原因。/ Make a change: on success `done` and a fresh list, otherwise the reason. */
    const change = async (what: ShareChange, failed: string, done?: (data: unknown) => void): Promise<boolean> => {
        try {
            const answer = await make(what);
            if (!answer) return false;
            if (!answer.res.ok) {
                showError(responseError(answer.res, answer.data, failed));
                return false;
            }
            done?.(answer.data);
            fetchUsers();
            return true;
        } catch (e) {
            showError(e instanceof Error && e.message ? e.message : failed);
            return false;
        }
    };

    const handleShare = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!selectedUser || !tunnelId) return;
        const expiresAt = shareExpiryValue(expiryPreset, expiryDate);
        if (expiresAt === undefined) return;
        const body = {
            shared_with_user_id: selectedUser,
            allowed_target_username_ids: selectedAllowedIds.length > 0 ? selectedAllowedIds : undefined,
            expires_at: expiresAt ?? undefined,
        };
        await change({ method: "POST", request: () => ({ path: `/tunnels/share/${tunnelId}`, body }) }, t("share.shareFailed"), () => {
            showSuccess(t("share.shared"));
            setSelectedUser("");
            setSelectedAllowedIds([]);
            setExpiryPreset("never");
            setExpiryDate("");
        });
    };

    /** 他建的通道 token 這次結束了幾把：說出來。/ Say how many of their tunnel tokens ended. */
    const reportRevoked = (data: unknown, username: string) => {
        const n = (data as { machine_tokens_revoked?: number } | null)?.machine_tokens_revoked ?? 0;
        if (n > 0) showToast(t("share.machineTokens.revoked", { username, count: n }), "warning");
    };

    const handleUpdatePermission = async (userId: number, newPermission: string) => {
        if (!tunnelId) return;
        const row = sharedUsers.find((u) => u.id === userId) as { username?: string; machine_tokens?: MachineTokenRef[] } | undefined;
        const [username, tokens] = [row?.username ?? "", row?.machine_tokens ?? []];
        const what: ShareChange = {
            method: "PATCH",
            request: (keep) => ({
                path: `/tunnels/update-permission/${tunnelId}/${userId}`,
                body: { permission_type: newPermission, ...(keep.length > 0 ? { keep_machine_tokens: keep } : {}) },
            }),
            theirTokens: { username, tokens },
            // 對方建的通道 token 會失效：問的是這件事。/ The tunnel tokens they made would end: that is what is asked about.
            question: (look) =>
                look.tokens.some((k) => tokens.some((own) => own.id === k.id))
                    ? { title: t("share.machineTokens.downgradeTitle", { username }), message: t("share.machineTokens.downgradeMessage"), confirmText: t("share.machineTokens.downgradeConfirm") }
                    : null,
        };
        // 成功的提示由 WebSocket 通知帶來。/ The success toast comes with the WebSocket notification.
        await change(what, t("share.updatePermissionFailed"), (data) => reportRevoked(data, username));
    };

    /** 取消一個人的分享：一定先問；`ask` 寫出問句，`fallback` = 之後照哪個群組。/ Stop sharing with someone: always asked first; `ask` words the question, `fallback` = the group they go by afterwards. */
    const handleUnshare = async (row: UnshareRow, ask: (fallback: Fallback | null) => ShareQuestion) => {
        if (!tunnelId) return;
        const { userId, username } = row;
        // 馬上照哪個群組的，看剛問到的清單。之後才照群組、給的又跟原本一樣，清單上不會有（那時候沒有改變），名單上才有。
        // A group they go by at once is in the list just asked for. One that takes over only later, with as much as before, is not (nothing changes then): the shared list has it.
        const after = (look: Look) => goesBackTo(look, userId) ?? (row.fallback?.from ? row.fallback : null);
        let said: Fallback | null = null;
        const what: ShareChange = {
            method: "DELETE",
            always: true,
            request: (keep, look) => {
                said = look && after(look);
                return { path: `/tunnels/unshare/${tunnelId}/${userId}${unshareQuery(keep, said)}` };
            },
            theirTokens: { username, tokens: row.tokens },
            question: (look) => ask(after(look)),
        };
        await change(what, t("share.unshareFailed"), (data) => {
            reportRevoked(data, username);
            // 問的時候沒說到、但還在某個被分享的群組裡：說出來。/ Still in a shared group that the question did not mention: say so.
            const groups = (data as { still_via_groups?: string[] } | null)?.still_via_groups ?? [];
            if (groups.length > 0 && !said) showToast(t("share.group.stillVia", { username, groups: groups.join(", ") }), "warning");
        });
    };

    /** 改某人的期限；成功回 true（浮層才關）。/ Change when someone's access ends; true on success. */
    const handleUpdateExpiry = async (userId: number, expiresAt: string | null): Promise<boolean> => {
        if (!tunnelId) return false;
        const what: ShareChange = { method: "PATCH", request: () => ({ path: `/tunnels/share/${tunnelId}/${userId}/expiry`, body: { expires_at: expiresAt } }) };
        return change(what, t("share.expiry.updateFailed"), () => showSuccess(t("share.expiry.updated")));
    };

    /** 經由群組的分享改成他自己的：照現在的權限、帳號、期限，之後群組不再改它。
     * Turn a share through a group into their own, with today's permission, accounts and end; groups leave it after. */
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const handleOwnShare = async (row: any) => {
        if (!tunnelId) return;
        const body = {
            shared_with_user_id: row.id,
            permission_type: row.base_permission || row.permission_type || "view",
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
            allowed_target_username_ids: (row.allowed_target_usernames ?? []).filter((a: any) => !a.until).map((a: any) => a.id),
            expires_at: row.expires_at ?? undefined,
        };
        await change({ method: "POST", request: () => ({ path: `/tunnels/share/${tunnelId}`, body }) }, t("share.shareFailed"), () => showSuccess(t("share.group.ownDone", { username: row.username })));
    };

    const handleSaveAllowed = async () => {
        const editing = editTargetUsersModal;
        if (!tunnelId || !editing) return;
        const what: ShareChange = {
            method: "PATCH",
            request: () => ({ path: `/tunnels/share/${tunnelId}/${editing.userId}/allowed-usernames`, body: { allowed_target_username_ids: editing.allowedIds } }),
        };
        // 成功的提示由 WebSocket 通知帶來。/ The success toast comes with the WebSocket notification.
        await change(what, t("share.updateAllowedFailed"), () => setEditTargetUsersModal(null));
    };

    return {
        state: {
            sharedUsers, setSharedUsers,
            availableUsers, setAvailableUsers,
            selectedUser, setSelectedUser,
            loading, setLoading,
            tunnelUsernames, setTunnelUsernames,
            selectedAllowedIds, setSelectedAllowedIds,
            editTargetUsersModal, setEditTargetUsersModal,
            expiryPreset, setExpiryPreset,
            expiryDate, setExpiryDate,
        },
        actions: {
            handleShare,
            handleUpdatePermission,
            handleUnshare,
            handleSaveAllowed,
            handleUpdateExpiry,
            handleOwnShare,
            refresh: fetchUsers,
        },
        /** 在等伺服器說會改到誰、或在做。/ Waiting for the server to say whom it reaches, or to make it. */
        waiting,
        /** 問要不要做的那一個視窗，和把它收起來。/ The dialog that asks whether to go ahead, and putting it away. */
        dialog,
        cancel,
    };
}
