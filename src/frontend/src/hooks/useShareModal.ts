import { useState, useEffect, useCallback } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { ReverseServerUsername } from "@/types/tunnel";
import { useI18n } from "@/lib/i18n";
import { parseFallback, type Fallback, type Held } from "@/lib/fallback";
import { shareExpiryValue, type ShareExpiryPreset } from "@/lib/shareExpiry";
import type { MachineTokenRef } from "@/components/tunnels/KeepMachineTokens";

/** 取消分享 / 降級前要確認的人：他建的通道 token 與勾了要留的。/ Whom an unshare / downgrade asks about. */
export interface TokenConfirm {
    userId: number;
    username: string;
    tokens: MachineTokenRef[];
    keep: number[];
    /** 降級時的新權限（取消分享沒有）。/ The new permission for a downgrade (none for an unshare). */
    permission?: string;
}

/** 要取消誰的分享：現在有什麼，和取消之後還照哪個群組（null = 就沒有了）。/ Whose share to stop: what they hold now, and the group they go by afterwards (null = nothing is left). */
export interface UnshareConfirm extends TokenConfirm {
    held: Held;
    expiresAt: string | null;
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
    const [unshareConfirm, setUnshareConfirm] = useState<UnshareConfirm | null>(null);
    // 從 ADMIN 降級、而且他建過通道 token：先問要留哪些。/ A downgrade from ADMIN of someone with tunnel tokens asks first.
    const [downgradeConfirm, setDowngradeConfirm] = useState<TokenConfirm | null>(null);
    const [tunnelUsernames, setTunnelUsernames] = useState<ReverseServerUsername[]>([]);
    const [selectedAllowedIds, setSelectedAllowedIds] = useState<number[]>([]);
    const [editTargetUsersModal, setEditTargetUsersModal] = useState<{ userId: number, username: string, allowedIds: number[] } | null>(null);
    // 新分享的期限。/ How long a new share lasts.
    const [expiryPreset, setExpiryPreset] = useState<ShareExpiryPreset>("never");
    const [expiryDate, setExpiryDate] = useState("");
    const { showSuccess, showError, showToast } = useToast();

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

    const handleShare = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!selectedUser || !tunnelId) return;
        const expiresAt = shareExpiryValue(expiryPreset, expiryDate);
        if (expiresAt === undefined) return;

        try {
            const res = await apiFetch(`/tunnels/share/${tunnelId}`, {
                method: "POST",
                body: JSON.stringify({
                    shared_with_user_id: selectedUser,
                    allowed_target_username_ids: selectedAllowedIds.length > 0 ? selectedAllowedIds : undefined,
                    expires_at: expiresAt ?? undefined,
                }),
            });
            if (res.ok) {
                showSuccess(t("share.shared"));
                setSelectedUser("");
                setSelectedAllowedIds([]);
                setExpiryPreset("never");
                setExpiryDate("");
                fetchUsers();
            } else {
                const data = await readJson(res);
                showError(responseError(res, data, t("share.shareFailed")));
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.shareFailed"));
        }
    };

    /** 他建的通道 token 這次結束了幾把：說出來。/ Say how many of their tunnel tokens ended. */
    const reportRevoked = (data: unknown, username: string) => {
        const n = (data as { machine_tokens_revoked?: number } | null)?.machine_tokens_revoked ?? 0;
        if (n > 0) showToast(t("share.machineTokens.revoked", { username, count: n }), "warning");
    };

    const handleUpdatePermission = async (userId: number, newPermission: string, keep?: number[]) => {
        if (!tunnelId) return;
        const row = sharedUsers.find((u) => u.id === userId) as { username?: string; permission_type?: string; machine_tokens?: MachineTokenRef[] } | undefined;
        const tokens = row?.machine_tokens ?? [];
        if (keep === undefined && newPermission !== "admin" && row?.permission_type === "admin" && tokens.length > 0) {
            setDowngradeConfirm({ userId, username: row.username ?? "", tokens, keep: [], permission: newPermission });
            return;
        }
        try {
            const res = await apiFetch(`/tunnels/update-permission/${tunnelId}/${userId}`, {
                method: "PATCH",
                body: JSON.stringify({ permission_type: newPermission, ...(keep ? { keep_machine_tokens: keep } : {}) }),
            });
            if (res.ok) {
                // Success toast is handled by WebSocket notification
                reportRevoked(await readJson(res), row?.username ?? "");
                fetchUsers();
            } else {
                const data = await readJson(res);
                showError(responseError(res, data, t("share.updatePermissionFailed")));
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.updatePermissionFailed"));
        }
    };

    const handleUnshare = async () => {
        const asked = unshareConfirm;
        if (!asked || !tunnelId) return;
        try {
            // 確認窗說過會改照群組的，才跟伺服器說「知道」。/ The server is told "I know" only when the dialog said a group takes over.
            const query = [asked.keep.length > 0 && `keep_machine_tokens=${asked.keep.join(",")}`, asked.fallback && "back_to_group=true"].filter(Boolean).join("&");
            const res = await apiFetch(`/tunnels/unshare/${tunnelId}/${asked.userId}${query && `?${query}`}`, {
                method: "DELETE",
            });
            const data = (await readJson(res)) as { still_via_groups?: string[]; code?: string; now?: unknown } | null;
            if (res.ok) {
                // Success toast is handled by WebSocket notification
                setUnshareConfirm(null);
                reportRevoked(data, asked.username);
                // 確認窗沒說到、但還在某個被分享的群組裡（剛剛才加進去）：說出來。/ Still in a shared group, which the dialog did not know (added just now): say so.
                const groups = data?.still_via_groups ?? [];
                if (groups.length > 0 && !asked.fallback) showToast(t("share.group.stillVia", { username: asked.username, groups: groups.join(", ") }), "warning");
                fetchUsers();
                return;
            }
            // 名單打開之後才變成這樣：把新的內容拿出來再問一次，不自己重送。/ It became so after the list was read: ask again with what is true now, never resend on our own.
            const fallback = data?.code === "back_to_group" ? parseFallback(data.now) : null;
            if (fallback) {
                showToast(t("share.backToGroup.stale"), "warning");
                setUnshareConfirm({ ...asked, fallback });
                fetchUsers();
            } else {
                showError(responseError(res, data, t("share.unshareFailed")));
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.unshareFailed"));
        }
    };

    /** 改某人的期限；成功回 true（浮層才關）。/ Change when someone's access ends; true on success. */
    const handleUpdateExpiry = async (userId: number, expiresAt: string | null): Promise<boolean> => {
        if (!tunnelId) return false;
        try {
            const res = await apiFetch(`/tunnels/share/${tunnelId}/${userId}/expiry`, {
                method: "PATCH",
                body: JSON.stringify({ expires_at: expiresAt }),
            });
            if (res.ok) {
                showSuccess(t("share.expiry.updated"));
                fetchUsers();
                return true;
            }
            const data = await readJson(res);
            showError(responseError(res, data, t("share.expiry.updateFailed")));
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.expiry.updateFailed"));
        }
        return false;
    };

    /** 經由群組的分享改成他自己的：照現在的權限、帳號、期限，之後群組不再改它。
     * Turn a share through a group into their own, with today's permission, accounts and end; groups leave it after. */
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const handleOwnShare = async (row: any) => {
        if (!tunnelId) return;
        try {
            const res = await apiFetch(`/tunnels/share/${tunnelId}`, {
                method: "POST",
                body: JSON.stringify({
                    shared_with_user_id: row.id,
                    permission_type: row.base_permission || row.permission_type || "view",
                    // eslint-disable-next-line @typescript-eslint/no-explicit-any
                    allowed_target_username_ids: (row.allowed_target_usernames ?? []).filter((a: any) => !a.until).map((a: any) => a.id),
                    expires_at: row.expires_at ?? undefined,
                }),
            });
            if (res.ok) {
                showSuccess(t("share.group.ownDone", { username: row.username }));
                fetchUsers();
            } else {
                showError(responseError(res, await readJson(res), t("share.shareFailed")));
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.shareFailed"));
        }
    };

    const handleSaveAllowed = async () => {
        if (!tunnelId || !editTargetUsersModal) return;
        try {
            const res = await apiFetch(`/tunnels/share/${tunnelId}/${editTargetUsersModal.userId}/allowed-usernames`, {
                method: "PATCH",
                body: JSON.stringify({ allowed_target_username_ids: editTargetUsersModal.allowedIds }),
            });
            if (res.ok) {
                // Success toast is handled by WebSocket notification
                setEditTargetUsersModal(null);
                fetchUsers();
            } else {
                showError(responseError(res, await readJson(res), t("share.updateAllowedFailed")));
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (e: any) {
            showError(e.message || t("share.updateAllowedFailed"));
        }
    };

    return {
        state: {
            sharedUsers, setSharedUsers,
            availableUsers, setAvailableUsers,
            selectedUser, setSelectedUser,
            loading, setLoading,
            unshareConfirm, setUnshareConfirm,
            downgradeConfirm, setDowngradeConfirm,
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
        }
    };
}
