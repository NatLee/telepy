/**
 * 等管理員核准的註冊（`GET /api/user/registrations`）：整個分頁共用一份，側欄的數字、使用者頁的清單與網站設定的
 * 「有幾個人在等」讀同一份。有人申請（hub 通知 `REGISTRATION-REQUESTED`，見 components/users/RegistrationNotice）、
 * 核准或拒絕之後重讀；使用者頁打開時也重讀一次（別的管理員可能已經處理過）。
 * Sign-ups waiting for an administrator: one copy per tab, read by the sidebar count, the Users page and the site
 * settings' "N waiting". Re-read after a request arrives (the `REGISTRATION-REQUESTED` hub notification, see
 * components/users/RegistrationNotice), after an approval or a decline, and when the Users page opens (another
 * administrator may have decided meanwhile).
 */
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { useToast } from "@/components/ui/Toast";
import { useReauth } from "@/hooks/useReauth";
import { apiFetch, readJson } from "@/lib/api";
import { createUserErrors, type CreateUserErrors } from "@/lib/createUser";
import { useI18n } from "@/lib/i18n";
import { mfaErrorMessage, needsReauth, type MfaProof } from "@/lib/mfa";
import { decisionConflict, parseSignUpQueue, type SignUpQueue, type SignUpRequest } from "@/lib/registration";

export interface RegisterQueueState {
    queue: SignUpQueue | null;
    /** 讀過一次、讀不到。/ Tried and failed. */
    failed: boolean;
    loading: boolean;
}

let state: RegisterQueueState = { queue: null, failed: false, loading: false };
let inflight: Promise<boolean> | null = null;
// 讀到一半又有人要重讀：那一份可能是之前的，讀完再讀一次。/ Asked again while one is on its way: that one may be from before, so read once more after it.
let again = false;
const listeners = new Set<() => void>();

function set(next: Partial<RegisterQueueState>) {
    state = { ...state, ...next };
    listeners.forEach((l) => l());
}

async function readQueue(): Promise<boolean> {
    let queue: SignUpQueue | null = null;
    try {
        const res = await apiFetch("/api/user/registrations");
        queue = res.ok ? parseSignUpQueue(await readJson(res)) : null;
    } catch {
        queue = null;
    }
    // 讀不到：留著上一次讀到的（清單與側欄的數字不會因為一次失敗就消失），只記下失敗。
    // A failed read keeps the last answer (the list and the sidebar count don't vanish over one failure).
    set(queue ? { queue, failed: false } : { failed: true });
    return !!queue;
}

/** 重讀；回傳有沒有讀到（給 RefreshButton）。同時只會有一個請求。/ Re-read; whether it worked. One request at a time. */
export function reloadRegisterQueue(): Promise<boolean> {
    if (inflight) {
        again = true;
        return inflight;
    }
    set({ loading: true });
    inflight = (async () => {
        let ok: boolean;
        do {
            again = false;
            ok = await readQueue();
        } while (again);
        inflight = null;
        set({ loading: false });
        return ok;
    })();
    return inflight;
}

function subscribe(listener: () => void) {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

/** 整份狀態；`enabled`（管理員）時還沒讀過就讀。/ The whole state; read once when enabled (administrators) and not read yet. */
export function useRegisterQueueState(enabled: boolean): RegisterQueueState {
    const snap = useSyncExternalStore(subscribe, () => state, () => state);
    useEffect(() => {
        if (enabled && !state.queue && !state.failed && !inflight) void reloadRegisterQueue();
    }, [enabled]);
    return snap;
}

export function useRegisterQueue(enabled: boolean): SignUpQueue | null {
    const s = useRegisterQueueState(enabled);
    return enabled ? s.queue : null;
}

/** 核准時一起決定的：角色、群組、是不是管理員。/ Decided with an approval: roles, groups, administrator. */
export interface ApprovalChoice {
    roles: number[];
    groups: number[];
    isSuperuser: boolean;
}

/**
 * 核准（`POST …/{id}/approve`，管理員有第二因素時先用 useReauth 確認一次）與拒絕（`POST …/{id}/decline`）。別的管理員
 * 先決定了（409 `not_pending`）= 說一聲、重讀；角色 / 群組剛被刪掉 = 欄位底下的字。成功或衝突之後 `onChanged`
 * （使用者清單、角色與群組的成員數重讀）。回傳 true = 對話框可以關了。
 * Approve (`POST …/{id}/approve`; an administrator with a second factor confirms first via useReauth) and decline
 * (`POST …/{id}/decline`). Another administrator decided first (409 `not_pending`) = say so and re-read; a role / group
 * just deleted = text under the field. After success or a conflict `onChanged` runs (the user list and the member
 * counts are re-read). Returns true when the dialog may close.
 */
export function useRegisterDecisions(onChanged: () => void) {
    const { t } = useI18n();
    const { showSuccess, showToast } = useToast();
    const reauth = useReauth();
    const [busy, setBusy] = useState(false);
    const [errors, setErrors] = useState<CreateUserErrors>({});

    const settle = useCallback(() => {
        void reloadRegisterQueue();
        onChanged();
    }, [onChanged]);

    const conflict = useCallback(
        (r: SignUpRequest) => {
            showToast(t("registrations.err.decided", { user: r.username }), "info");
            settle();
        },
        [settle, showToast, t],
    );

    const approve = useCallback(
        async (r: SignUpRequest, choice: ApprovalChoice): Promise<boolean> => {
            setBusy(true);
            setErrors({});
            const failed = t("registrations.err.failed");
            const body: Record<string, unknown> = { is_superuser: choice.isSuperuser };
            if (choice.roles.length) body.roles = [...new Set(choice.roles)];
            if (choice.groups.length) body.groups = [...new Set(choice.groups)];
            try {
                const go = (proof?: MfaProof) =>
                    apiFetch(`/api/user/registrations/${r.user_id}/approve`, { method: "POST", body: JSON.stringify(proof ? { ...body, reauth: proof } : body) });
                let res = await go();
                let data: unknown = await readJson(res);
                const methods = needsReauth(res.status, data);
                if (methods) {
                    const proof = await reauth.request(methods, t("registrations.reauth"));
                    if (!proof) return false;
                    res = await go(proof);
                    data = await readJson(res);
                }
                if (res.ok) {
                    showSuccess(t("registrations.approved", { user: r.username }));
                    settle();
                    return true;
                }
                if (decisionConflict(res.status, data) || res.status === 404) {
                    conflict(r);
                    return true;
                }
                const code = (data as { code?: string } | null)?.code ?? "";
                if (code.startsWith("mfa_") || code.startsWith("passkey_")) setErrors({ general: mfaErrorMessage(t, data, failed) });
                else setErrors(createUserErrors(t, res.status, data, failed));
                return false;
            } catch {
                setErrors({ general: failed });
                return false;
            } finally {
                setBusy(false);
            }
        },
        [conflict, reauth, settle, showSuccess, t],
    );

    const decline = useCallback(
        async (r: SignUpRequest, reason: string): Promise<boolean> => {
            setBusy(true);
            setErrors({});
            const failed = t("registrations.err.failed");
            try {
                const res = await apiFetch(`/api/user/registrations/${r.user_id}/decline`, { method: "POST", body: JSON.stringify(reason.trim() ? { reason: reason.trim() } : {}) });
                if (res.ok) {
                    showSuccess(t("registrations.declined", { user: r.username }));
                    settle();
                    return true;
                }
                const data = await readJson(res);
                if (decisionConflict(res.status, data) || res.status === 404) {
                    conflict(r);
                    return true;
                }
                setErrors(createUserErrors(t, res.status, data, failed));
                return false;
            } catch {
                setErrors({ general: failed });
                return false;
            } finally {
                setBusy(false);
            }
        },
        [conflict, settle, showSuccess, t],
    );

    const clearErrors = useCallback(() => setErrors({}), []);

    return { busy, errors, clearErrors, approve, decline, reauthDialog: reauth.dialog };
}
