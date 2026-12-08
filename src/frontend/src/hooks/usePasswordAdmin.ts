/**
 * 管理員替別人處理密碼（「管理使用者」視窗）：讀狀態、發重設連結、作廢連結、設臨時密碼。後端要求再驗證時
 * （403 reauth_required）用 useReauth 問一次再送。錯誤用 lib/passwordReset 的對應顯示成提示。
 * An administrator handling someone's password (the Manage-user modal): read the state, issue a reset link, cancel
 * it, set a temporary password. When the server asks for a re-authentication (403 reauth_required), useReauth asks
 * once and the request is sent again. Errors map through lib/passwordReset.
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useToast } from "@/components/ui/Toast";
import { useReauth } from "@/hooks/useReauth";
import { mfaErrorMessage, needsReauth, type MfaProof } from "@/lib/mfa";
import { passwordErrorMessage, type IssuedLink, type PasswordErrorBody, type UserPasswordState } from "@/lib/passwordReset";

export function usePasswordAdmin(userId: number, enabled: boolean) {
    const { t } = useI18n();
    const { showError } = useToast();
    const reauth = useReauth();
    const base = `/api/user/users/${userId}`;
    const [state, setState] = useState<UserPasswordState | null>(null);
    const [failed, setFailed] = useState(false);
    const [busy, setBusy] = useState(false);

    const reload = useCallback(async () => {
        try {
            const res = await apiFetch(`${base}/password`);
            const data = await readJson<UserPasswordState>(res);
            if (res.ok && data) {
                setState(data);
                setFailed(false);
                return true;
            }
            setFailed(true);
        } catch {
            setFailed(true);
        }
        return false;
    }, [base]);

    useEffect(() => {
        if (enabled) void reload();
    }, [enabled, reload]);

    /** 送出；要再驗證就問一次再送。取消 = null。/ Send; on reauth_required ask once and send again. Cancelled = null. */
    const send = useCallback(
        async (path: string, method: string, body: Record<string, unknown>): Promise<{ res: Response; data: unknown } | null> => {
            const go = (proof?: MfaProof) => apiFetch(path, { method, body: JSON.stringify(proof ? { ...body, reauth: proof } : body) });
            let res = await go();
            let data: unknown = await readJson(res);
            const methods = needsReauth(res.status, data);
            if (methods) {
                const proof = await reauth.request(methods, t("password.admin.reauth"));
                if (!proof) return null;
                res = await go(proof);
                data = await readJson(res);
            }
            return { res, data };
        },
        [reauth, t],
    );

    const fail = useCallback(
        (res: Response, data: unknown) => {
            const code = (data as PasswordErrorBody | null)?.code ?? "";
            showError(code.startsWith("mfa_") ? mfaErrorMessage(t, data, t("password.err.failed")) : passwordErrorMessage(t, res.status, data, t("password.err.failed")));
        },
        [showError, t],
    );

    const createLink = useCallback(
        async (expiresIn: number, signOut: boolean): Promise<IssuedLink | null> => {
            setBusy(true);
            try {
                const out = await send(`${base}/password-link`, "POST", { expires_in: expiresIn, sign_out: signOut });
                if (!out) return null;
                const link = out.data as IssuedLink | null;
                if (out.res.ok && link?.path) {
                    await reload();
                    return link;
                }
                fail(out.res, out.data);
                return null;
            } catch {
                showError(t("password.err.failed"));
                return null;
            } finally {
                setBusy(false);
            }
        },
        [base, fail, reload, send, showError, t],
    );

    const cancelLink = useCallback(async (): Promise<boolean> => {
        setBusy(true);
        try {
            const res = await apiFetch(`${base}/password-link`, { method: "DELETE" });
            if (res.ok) {
                await reload();
                return true;
            }
            fail(res, await readJson(res));
            return false;
        } catch {
            showError(t("password.err.failed"));
            return false;
        } finally {
            setBusy(false);
        }
    }, [base, fail, reload, showError, t]);

    const setTemporary = useCallback(
        async (password: string): Promise<{ signed_out: number; factors_removed: boolean; expires_at: string | null } | null> => {
            setBusy(true);
            try {
                const out = await send(`${base}/temporary-password`, "POST", { password });
                if (!out) return null;
                if (out.res.ok) {
                    await reload();
                    const d = (out.data ?? {}) as { signed_out?: number; factors_removed?: boolean; expires_at?: string | null };
                    return { signed_out: d.signed_out ?? 0, factors_removed: !!d.factors_removed, expires_at: typeof d.expires_at === "string" ? d.expires_at : null };
                }
                fail(out.res, out.data);
                return null;
            } catch {
                showError(t("password.err.failed"));
                return null;
            } finally {
                setBusy(false);
            }
        },
        [base, fail, reload, send, showError, t],
    );

    return { state, failed, busy, reload, createLink, cancelLink, setTemporary, reauthDialog: reauth.dialog };
}
