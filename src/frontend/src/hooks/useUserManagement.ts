/**
 * 管理員使用者管理邏輯:載入使用者列表、更新單一使用者(帳號旗標 + 個人設定)。
 * Admin user-management logic: load the user list, update one user (flags + personal settings).
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import type { LanguagePreference } from "@/lib/locale";
import { parseImpact } from "@/lib/accountDisable";
import { reloadRegisterQueue } from "@/hooks/useRegisterQueue";
import type { SignInPending } from "@/lib/createUser";

export interface ManagedUser {
    id: number;
    username: string;
    email: string;
    is_active: boolean;
    is_superuser: boolean;
    date_joined: string | null;
    last_login: string | null;
    language: LanguagePreference | null;
    /** 有 passkey 或驗證器 App。/ Has a passkey or an authenticator app. */
    mfa_enabled?: boolean;
    /** 用 SCIM 管理這個帳號的身分提供者（沒有 = null）。/ The provider managing this account over SCIM, if any. */
    provisioned_by?: string | null;
    /** 管理員建的帳號還在等第一次登入：Google 邀請或設定連結（舊後端沒有）。/ An admin-made account still waiting for its first sign-in. */
    sign_in_pending?: SignInPending;
    /** 自己註冊的帳號：等管理員核准 / 被拒絕（7 天後刪掉）；其他 = null（舊後端沒有）。/ A sign-up waiting or declined. */
    registration?: "pending" | "declined" | null;
}

export interface ManagedUserPatch {
    is_active?: boolean;
    is_superuser?: boolean;
    language?: LanguagePreference;
}

export function useUserManagement(enabled: boolean) {
    const [users, setUsers] = useState<ManagedUser[]>([]);
    const [loading, setLoading] = useState(false);
    const { showSuccess, showError } = useToast();
    const { t } = useI18n();

    const fetchUsers = useCallback(async () => {
        setLoading(true);
        try {
            const res = await apiFetch("/api/user/users");
            if (res.ok) {
                const data = await readJson(res);
                const list = (data && typeof data === "object" && Array.isArray((data as { users?: unknown }).users))
                    ? (data as { users: ManagedUser[] }).users
                    : [];
                setUsers(list);
            } else {
                showError(t("settings.fetchUsersFailed"));
            }
        } catch (e: unknown) {
            showError(e instanceof Error ? e.message : t("settings.fetchUsersFailed"));
        } finally {
            setLoading(false);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [t]);

    useEffect(() => {
        if (enabled) fetchUsers();
    }, [enabled, fetchUsers]);

    /** 更新單一使用者;成功時用後端回傳值同步列表。/ Update one user; sync the list from the response. */
    const updateUser = async (userId: number, patch: ManagedUserPatch): Promise<boolean> => {
        try {
            const res = await apiFetch(`/api/user/users/${userId}`, {
                method: "POST",
                body: JSON.stringify(patch),
            });
            if (res.ok) {
                const body = await readJson(res) as (ManagedUser & { disabled?: unknown }) | null;
                if (body && typeof body === "object") {
                    const { disabled, ...updated } = body;
                    setUsers((prev) => prev.map((u) => (u.id === userId ? { ...u, ...updated } : u)));
                    // 啟用一個自己註冊、還在等（或被拒絕）的帳號 = 收下申請：等待清單與側欄的數字跟著重讀。
                    // Enabling a sign-up that was waiting (or declined) accepts it: the queue and its count re-read.
                    if (patch.is_active === true) void reloadRegisterQueue();
                    // 停用了帳號：回報切掉了什麼。/ The account was disabled: report what was cut.
                    const d = parseImpact(disabled);
                    if (d) {
                        const keys = (d.device_keys.devices > 0 ? ` ${t("settings.disable.doneKeys", { devices: d.device_keys.devices })}` : "")
                            + (d.machine_tokens > 0 ? ` ${t("settings.disable.doneMachineTokens", { count: d.machine_tokens })}` : "");
                        showSuccess(t("settings.disable.done", { user: updated.username, browsers: d.web_sessions, sessions: d.live_sessions + d.agent_sessions, tokens: d.api_tokens, apps: d.connected_apps }) + keys);
                        return true;
                    }
                }
                showSuccess(t("settings.userUpdated"));
                return true;
            }
            const err = await readJson(res);
            showError(responseError(res, err, t("settings.userUpdateFailed")));
            return false;
        } catch (e: unknown) {
            showError(e instanceof Error ? e.message : t("settings.userUpdateFailed"));
            return false;
        }
    };

    /** 清掉某使用者的所有第二因素（passkey、驗證器 App、復原碼）。/ Remove every second factor of a user. */
    const resetMfa = async (userId: number, username: string): Promise<boolean> => {
        try {
            const res = await apiFetch(`/api/user/users/${userId}/mfa`, { method: "DELETE" });
            if (res.ok) {
                setUsers((prev) => prev.map((u) => (u.id === userId ? { ...u, mfa_enabled: false } : u)));
                showSuccess(t("security.adminResetDone", { user: username }));
                return true;
            }
            const body = await readJson<{ code?: string }>(res);
            // passkey 是唯一的登入方式：說清楚改用臨時密碼。/ Passkeys are the only way in: point at the temporary password.
            showError(body?.code === "last_sign_in_method" ? t("security.adminResetLastWay") : responseError(res, body, t("security.failed")));
            return false;
        } catch (e: unknown) {
            showError(e instanceof Error ? e.message : t("security.failed"));
            return false;
        }
    };

    return { users, loading, fetchUsers, updateUser, resetMfa };
}
