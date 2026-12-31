/**
 * 管理員使用者管理邏輯:載入使用者列表、更新單一使用者(帳號旗標 + 個人設定)。
 * Admin user-management logic: load the user list, update one user (flags + personal settings).
 * 清單照答案的順序（`useOrderedList`，#734）：寫入的答案是「怎麼改那一個帳號」，跟讀取一起排順序。
 * The list applies answers in order (`useOrderedList`, #734): a write's answer is a change to that one account,
 * ordered with the reads.
 */
import { useState } from "react";
import { useOrderedList, type ListRead, type ListWrite } from "@/hooks/useOrderedList";
import { patchById } from "@/lib/listItems";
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
    const { showSuccess, showError } = useToast();
    const { t } = useI18n();

    // 還在路上的讀取（第一次讀到之前，「載入中」要一直亮著，失敗後的重讀也一樣）。/ Reads on their way (until a list is
    // in, "loading" stays on, also while a read after a failure runs).
    const [reading, setReading] = useState(0);
    // null = 還沒讀到過。/ null = no list read yet.
    const users = useOrderedList<ManagedUser[] | null>({
        initial: null,
        auto: enabled,
        read: async (): Promise<ListRead<ManagedUser[] | null>> => {
            setReading((n) => n + 1);
            try {
                const res = await apiFetch("/api/user/users");
                if (!res.ok) return { ok: false };
                const data = await readJson<{ users?: unknown }>(res);
                // 200 但內容壞了：讀不到，不是「沒有使用者」。/ A 200 with a broken body is a failure, not "no users".
                if (!data || !Array.isArray(data.users)) return { ok: false };
                return { ok: true, list: data.users as ManagedUser[] };
            } finally {
                setReading((n) => n - 1);
            }
        },
        // 讀不到、而且之後沒有更新的答案時才說。/ Said only while nothing newer was applied.
        onReadError: (error) => showError(error ?? t("settings.fetchUsersFailed")),
    });
    const { load: fetchUsers, write } = users;
    /** 寫入成功的答案：把改的欄位併進那個帳號（開關不會先跳回去）。/ A successful write's answer: the changed fields
     *  merged into that account (a switch never flips back first). */
    const patched = (userId: number, patch: Partial<ManagedUser>): ListWrite<ManagedUser[] | null, boolean> => ({
        ok: true,
        change: (prev) => prev && patchById(prev, userId, patch),
        value: true,
    });
    const failed: ListWrite<ManagedUser[] | null, boolean> = { ok: false, value: false };

    /** 更新單一使用者;成功時用後端回傳值改那一個。/ Update one user; on success the answer changes that one. */
    const updateUser = (userId: number, patch: ManagedUserPatch): Promise<boolean> => write<boolean>(async () => {
        try {
            const res = await apiFetch(`/api/user/users/${userId}`, {
                method: "POST",
                body: JSON.stringify(patch),
            });
            if (res.ok) {
                const body = await readJson(res) as (ManagedUser & { disabled?: unknown }) | null;
                if (body && typeof body === "object") {
                    const { disabled, ...updated } = body;
                    // 啟用一個自己註冊、還在等（或被拒絕）的帳號 = 收下申請：等待清單與側欄的數字跟著重讀。
                    // Enabling a sign-up that was waiting (or declined) accepts it: the queue and its count re-read.
                    if (patch.is_active === true) void reloadRegisterQueue();
                    // 停用了帳號：回報切掉了什麼。/ The account was disabled: report what was cut.
                    const d = parseImpact(disabled);
                    if (d) {
                        const keys = (d.device_keys.devices > 0 ? ` ${t("settings.disable.doneKeys", { devices: d.device_keys.devices })}` : "")
                            + (d.machine_tokens > 0 ? ` ${t("settings.disable.doneMachineTokens", { count: d.machine_tokens })}` : "");
                        showSuccess(t("settings.disable.done", { user: updated.username, browsers: d.web_sessions, sessions: d.live_sessions + d.agent_sessions, tokens: d.api_tokens, apps: d.connected_apps }) + keys);
                        return patched(userId, updated);
                    }
                    showSuccess(t("settings.userUpdated"));
                    return patched(userId, updated);
                }
                // 寫成了但回答看不懂：清單照規則重讀。/ Written, but the answer is unreadable: the rule reads the list again.
                showSuccess(t("settings.userUpdated"));
                return { ok: true, value: true };
            }
            const err = await readJson<{ code?: string }>(res);
            // 最後一位管理員：兩位管理員同時動手時才會遇到。/ The last administrator: met only when two of them act at the same moment.
            showError(err?.code === "last_admin" ? t("settings.lastAdmin") : responseError(res, err, t("settings.userUpdateFailed")));
            return failed;
        } catch (e: unknown) {
            showError(e instanceof Error ? e.message : t("settings.userUpdateFailed"));
            return failed;
        }
    });

    /** 清掉某使用者的所有第二因素（passkey、驗證器 App、復原碼）。/ Remove every second factor of a user. */
    const resetMfa = (userId: number, username: string): Promise<boolean> => write<boolean>(async () => {
        try {
            const res = await apiFetch(`/api/user/users/${userId}/mfa`, { method: "DELETE" });
            if (res.ok) {
                showSuccess(t("security.adminResetDone", { user: username }));
                return patched(userId, { mfa_enabled: false });
            }
            const body = await readJson<{ code?: string }>(res);
            // passkey 是唯一的登入方式：說清楚改用臨時密碼。/ Passkeys are the only way in: point at the temporary password.
            showError(body?.code === "last_sign_in_method" ? t("security.adminResetLastWay") : responseError(res, body, t("security.failed")));
            return failed;
        } catch (e: unknown) {
            showError(e instanceof Error ? e.message : t("security.failed"));
            return failed;
        }
    });

    // 還沒有清單時：第一次讀取之前、或有讀取在路上，就是「載入中」（不在重讀途中說「沒有使用者」）。/ With no list yet,
    // "loading" holds before the first read and while one is on its way (never "no users" mid-read).
    const list = users.data;
    // `failed` = 還沒有清單、最後一次讀取失敗了：頁面說讀不到，不說「沒有使用者」。/ `failed` = no list yet and the last
    // read failed: the page says it could not load, not "no users".
    return { users: list ?? [], loading: enabled && list === null && (reading > 0 || !users.loaded), failed: list === null && users.failed, fetchUsers, followUsers: users.loadQuietly, updateUser, resetMfa };
}
