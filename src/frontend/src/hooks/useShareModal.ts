/**
 * 分享視窗「人員」與「新增分享」兩頁的資料和動作。每一個改動都交給 `useShareChange`：先問伺服器會改到誰，要不要讓人看過
 * 清單再做由它決定。
 * The data and actions of the share dialog's people and add tabs. Every change goes through `useShareChange`: it asks the
 * server whom it would reach first, and decides whether the list has to be looked at before it is made.
 */
import { useState, useEffect, useCallback } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useReads } from "@/hooks/useReads";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { ReverseServerUsername } from "@/types/tunnel";
import { useI18n } from "@/lib/i18n";
import { goesBackTo, type GoesBack, type Look } from "@/lib/alsoReached";
import { ownShareBody, unshareQuery } from "@/lib/fallback";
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
}

/** canAdd：能新增分享（「分享隧道」功能開著）；關著就不抓可分享的人（API 會 403）。/ canAdd: may add shares; skips the available-users fetch otherwise. */
export function useShareModal(tunnelId: number | null, isOpen: boolean, canAdd = true) {
    const { t } = useI18n();
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const [sharedUsers, setSharedUsers] = useState<any[]>([]);
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const [availableUsers, setAvailableUsers] = useState<any[]>([]);
    const [selectedUser, setSelectedUser] = useState<string>("");
    const [tunnelUsernames, setTunnelUsernames] = useState<ReverseServerUsername[]>([]);
    const [selectedAllowedIds, setSelectedAllowedIds] = useState<number[]>([]);
    const [editTargetUsersModal, setEditTargetUsersModal] = useState<{ userId: number, username: string, allowedIds: number[] } | null>(null);
    // 新分享的期限。/ How long a new share lasts.
    const [expiryPreset, setExpiryPreset] = useState<ShareExpiryPreset>("never");
    const [expiryDate, setExpiryDate] = useState("");
    const { showSuccess, showError, showToast } = useToast();
    const { make, waiting, dialog, cancel } = useShareChange();

    const { waiting: loading, read, reset } = useReads();
    /** `quiet` = 背景重讀：名單留在畫面上（打到一半的期限也是），讀不到不說。/ `quiet` = a read in the background: the list stays on screen (with an end date being typed) and a failure is not said. */
    const fetchUsers = useCallback(
        async (quiet = false) => {
            if (!tunnelId) return;
            await read(
                async () => {
                    const [sharedRes, availableRes, usernamesRes] = await Promise.all([
                        apiFetch(`/tunnels/shared-users/${tunnelId}`),
                        canAdd ? apiFetch(`/tunnels/available-users/${tunnelId}`) : Promise.resolve(null),
                        apiFetch(`/api/reverse/server/${tunnelId}/usernames`),
                    ]);
                    if (!sharedRes.ok || (availableRes && !availableRes.ok)) throw new Error(t("share.fetchSharedFailed"));
                    return {
                        shared: (await sharedRes.json()).users,
                        available: availableRes ? (await availableRes.json()).users : [],
                        accounts: usernamesRes.ok ? ((await readJson<{ usernames?: ReverseServerUsername[] }>(usernamesRes))?.usernames ?? null) : null,
                    };
                },
                (answer) => {
                    setSharedUsers(answer.shared);
                    setAvailableUsers(answer.available);
                    if (answer.accounts) setTunnelUsernames(answer.accounts);
                },
                { quiet, failed: (message) => showError(message ?? t("share.fetchUsersFailed")) },
            );
        },
        [tunnelId, canAdd, read, showError, t]
    );

    // 每次打開（或換一條通道）都從頭來：上次的名單不先顯示，上次取消時選的人、勾的帳號、期限不帶到這次。關上時不動，
    // 視窗收起來的那一下還看得到。
    // Each opening (or another tunnel) starts afresh: the last list is not shown first, and the person, accounts and end
    // chosen in a cancelled attempt don't go out with this one. Closing changes nothing: the dialog is seen going away.
    const opening = isOpen ? tunnelId : null;
    const [opened, setOpened] = useState(opening);
    if (opened !== opening) {
        setOpened(opening);
        if (opening !== null) {
            setSharedUsers([]);
            setSelectedUser("");
            setSelectedAllowedIds([]);
            setExpiryPreset("never");
            setExpiryDate("");
        }
    }
    useEffect(() => {
        if (!isOpen) return;
        void fetchUsers();
        // 關掉、或換了一條通道：還在路上的不算了。/ Closed, or another tunnel: what is on its way no longer counts.
        return reset;
    }, [isOpen, fetchUsers, reset]);

    // Handle WebSocket updates for shares, permissions, and allowed usernames
    const again = (msg: { tunnel_id?: number }) => {
        if (isOpen && msg.tunnel_id === tunnelId) void fetchUsers(true);
    };
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.TUNNEL_SHARED]: again,
        [NOTIFICATION_ACTIONS.TUNNEL_UNSHARED]: again,
        [NOTIFICATION_ACTIONS.TUNNEL_PERMISSION_UPDATED]: again,
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: again,
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => {
            if (isOpen) void fetchUsers(true);
        },
    });

    const refresh = useCallback(() => fetchUsers(), [fetchUsers]);

    /** 做一個改動：成功才 `done` 並重讀名單，失敗說出原因。/ Make a change: on success `done` and a fresh list, otherwise the reason. */
    const change = async (what: ShareChange, failed: string, done?: (data: unknown) => void): Promise<boolean> => {
        try {
            const answer = await make(what);
            if (!answer) return false;
            if (!answer.res.ok) {
                showError(responseError(answer.res, answer.data, failed));
                // 別人剛改過的，不一定有通知：重讀，開著的視窗才是現在的樣子。/ Not everybody who manages a tunnel is notified of what others change: read again, so that what is open shows it as it is now.
                fetchUsers();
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

    /** 取消一個人的分享：一定先問；`ask` 寫出問句，`back` = 之後照哪個群組的什麼，看剛問到的清單。/ Stop sharing with someone: always asked first; `ask` words the question, `back` = what they go by afterwards, from the list just asked for. */
    const handleUnshare = async ({ userId, username, tokens }: UnshareRow, ask: (back: GoesBack | null) => ShareQuestion) => {
        if (!tunnelId) return;
        let said: GoesBack | null = null;
        const what: ShareChange = {
            method: "DELETE",
            always: true,
            request: (keep, look) => {
                said = look && goesBackTo(look, userId);
                return { path: `/tunnels/unshare/${tunnelId}/${userId}${unshareQuery(keep, said?.more === true)}` };
            },
            theirTokens: { username, tokens },
            question: (look) => ask(goesBackTo(look, userId)),
        };
        await change(what, t("share.unshareFailed"), (data) => {
            reportRevoked(data, username);
            // 問的時候沒說到、但還在某個被分享的群組裡：說出來。/ Still in a shared group that the question did not mention: say so.
            const groups = (data as { still_via_groups?: string[] } | null)?.still_via_groups ?? [];
            if (groups.length > 0 && !said) showToast(t("share.group.stillVia", { username, groups: groups.join(", ") }), "warning");
        });
    };

    /** 改某人的期限；成功回 true（浮層才關）。改早了、那之後群組給得更多的話先問，`ask` 寫出問句：看起來是收回，其實是給更多。
     * Change when someone's access ends; true on success. Where it ends sooner and a group gives more after that it is asked about first, worded by `ask`: it looks like taking away and gives more. */
    const handleUpdateExpiry = async (userId: number, expiresAt: string | null, ask: (back: GoesBack) => ShareQuestion): Promise<boolean> => {
        if (!tunnelId) return false;
        const more = (look: Look) => {
            const back = goesBackTo(look, userId);
            return back?.more ? back : null;
        };
        const what: ShareChange = {
            method: "PATCH",
            always: (look) => more(look) !== null,
            request: () => ({ path: `/tunnels/share/${tunnelId}/${userId}/expiry`, body: { expires_at: expiresAt } }),
            question: (look) => {
                const back = more(look);
                return back && ask(back);
            },
        };
        return change(what, t("share.expiry.updateFailed"), () => showSuccess(t("share.expiry.updated")));
    };

    /** 經由群組的分享改成他自己的：照名單上寫的權限、帳號、期限，之後群組不再改它。
     * Turn a share through a group into their own, with the permission, accounts and end the list shows; groups leave it after. */
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const handleOwnShare = async (row: any) => {
        if (!tunnelId) return;
        await change({ method: "POST", request: () => ({ path: `/tunnels/share/${tunnelId}`, body: ownShareBody(row) }) }, t("share.shareFailed"), () => showSuccess(t("share.group.ownDone", { username: row.username })));
    };

    /** 改能用哪些帳號：`allowedIds` = 視窗上勾著的。/ Change which accounts they can use: `allowedIds` = those ticked in the dialog. */
    const handleSaveAllowed = async (allowedIds: number[]) => {
        const editing = editTargetUsersModal;
        if (!tunnelId || !editing) return;
        const what: ShareChange = {
            method: "PATCH",
            request: () => ({ path: `/tunnels/share/${tunnelId}/${editing.userId}/allowed-usernames`, body: { allowed_target_username_ids: allowedIds } }),
        };
        // 成功的提示由 WebSocket 通知帶來。/ The success toast comes with the WebSocket notification.
        await change(what, t("share.updateAllowedFailed"), () => setEditTargetUsersModal(null));
    };

    return {
        state: {
            sharedUsers, setSharedUsers,
            availableUsers, setAvailableUsers,
            selectedUser, setSelectedUser,
            loading,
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
            refresh,
        },
        /** 在等伺服器說會改到誰、或在做。/ Waiting for the server to say whom it reaches, or to make it. */
        waiting,
        /** 問要不要做的那一個視窗，和把它收起來。/ The dialog that asks whether to go ahead, and putting it away. */
        dialog,
        cancel,
    };
}
