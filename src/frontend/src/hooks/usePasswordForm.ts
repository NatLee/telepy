/**
 * 自己的密碼表單（`POST /api/auth/password`）：改密碼、沒有密碼的帳號設第一個、登入後把臨時密碼換成自己的。
 * 沒有密碼時不問目前的密碼，改用再驗證（403 reauth_required → useReauth 再送一次）或「剛登入」
 * （403 recent_sign_in_required → 請對方重新登入）；由身分提供者管理的帳號（400 password_managed_elsewhere）只顯示說明。
 * Your own password form (`POST /api/auth/password`): change it, set a first one on an account without, or replace a
 * temporary one after signing in. Without a password there is no current-password field: a re-authentication
 * (403 reauth_required → useReauth, then again) or a fresh sign-in (403 recent_sign_in_required) proves it's you;
 * an account managed by an identity provider (400 password_managed_elsewhere) only gets a note.
 */
import { useCallback, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useReauth } from "@/hooks/useReauth";
import { mfaErrorMessage, needsReauth, type MfaProof } from "@/lib/mfa";
import { passwordErrorMessage, type PasswordErrorBody } from "@/lib/passwordReset";
import { passwordProblem } from "@/lib/passwordRules";

/** change = 有密碼；first = 還沒有密碼；temporary = 臨時密碼要換掉。/ change = has one; first = none yet; temporary = replace it. */
export type PasswordFormMode = "change" | "first" | "temporary";

/** 表單不能用的原因（取代表單的說明）。/ Why the form cannot be used (a note replaces it). */
export type PasswordBlock = { kind: "recent" } | { kind: "managed"; via: string; provider: string };

export function usePasswordForm({ mode, username, onDone }: { mode: PasswordFormMode; username: string; onDone: (signedOut: number) => void | Promise<void> }) {
    const { t } = useI18n();
    const reauth = useReauth();
    const [current, setCurrent] = useState("");
    const [password, setPassword] = useState("");
    const [confirm, setConfirm] = useState("");
    const [signOutOthers, setSignOutOthers] = useState(true);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    /** 打錯目前的密碼（標在那個欄位上）。/ The current password was wrong (shown on that field). */
    const [wrongCurrent, setWrongCurrent] = useState(false);
    const [blocked, setBlocked] = useState<PasswordBlock | null>(null);

    const needsCurrent = mode !== "first";
    const problem = passwordProblem(password, username, needsCurrent ? current : null);
    const canSubmit = !busy && !blocked && problem === null && password === confirm && (!needsCurrent || current.length > 0);

    const reset = useCallback(() => {
        setCurrent("");
        setPassword("");
        setConfirm("");
        setSignOutOthers(true);
        setError(null);
        setWrongCurrent(false);
        setBlocked(null);
    }, []);

    const submit = useCallback(
        async (e?: React.FormEvent) => {
            e?.preventDefault();
            if (!canSubmit) return;
            setBusy(true);
            setError(null);
            setWrongCurrent(false);
            try {
                const send = (proof?: MfaProof) =>
                    apiFetch("/api/auth/password", {
                        method: "POST",
                        body: JSON.stringify({
                            ...(needsCurrent ? { current_password: current } : {}),
                            new_password: password,
                            sign_out_others: mode === "temporary" ? true : signOutOthers,
                            ...(proof ? { reauth: proof } : {}),
                        }),
                    });
                let res = await send();
                let data = await readJson<PasswordErrorBody & { signed_out?: number }>(res);
                const methods = needsReauth(res.status, data);
                if (methods) {
                    const proof = await reauth.request(methods, t("password.reauth"));
                    if (!proof) return;
                    res = await send(proof);
                    data = await readJson(res);
                }
                if (res.ok) {
                    reset();
                    await onDone(typeof data?.signed_out === "number" ? data.signed_out : 0);
                    return;
                }
                if (data?.code === "recent_sign_in_required") setBlocked({ kind: "recent" });
                else if (data?.code === "password_managed_elsewhere") setBlocked({ kind: "managed", via: data.kind ?? "sso", provider: data.provider ?? "" });
                else if (data?.code && data.code.startsWith("mfa_")) setError(mfaErrorMessage(t, data, t("password.err.failed")));
                else {
                    if (data?.code === "wrong_password") setWrongCurrent(true);
                    setError(passwordErrorMessage(t, res.status, data, t("password.err.failed")));
                }
            } catch {
                setError(t("password.err.failed"));
            } finally {
                setBusy(false);
            }
        },
        [canSubmit, needsCurrent, current, password, mode, signOutOthers, reauth, t, reset, onDone],
    );

    return {
        state: { current, setCurrent, password, setPassword, confirm, setConfirm, signOutOthers, setSignOutOthers, busy, error, wrongCurrent, blocked, needsCurrent, canSubmit },
        submit,
        reset,
        reauthDialog: reauth.dialog,
    };
}

export type PasswordForm = ReturnType<typeof usePasswordForm>;
