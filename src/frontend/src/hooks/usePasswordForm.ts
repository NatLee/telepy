/**
 * 自己的密碼表單（`POST /api/auth/password`）：改密碼、沒有密碼的帳號設第一個、登入後把臨時密碼換成自己的。
 * 沒有密碼時不問目前的密碼，改用第二因素，或由登入的提供者確認是本人（`useReauth` 的 `run` 照伺服器要的問）；由身分提供者
 * 管理的帳號（400 password_managed_elsewhere）只顯示說明。
 * Your own password form (`POST /api/auth/password`): change it, set a first one on an account without, or replace a
 * temporary one after signing in. Without a password there is no current-password field: a second factor, or the sign-in
 * provider's confirmation, proves it's you (`run` in `useReauth` asks for what the server wants); an account managed by an
 * identity provider (400 password_managed_elsewhere) only gets a note.
 */
import { useCallback, useState } from "react";
import { apiFetch } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useReauth } from "@/hooks/useReauth";
import { mfaErrorMessage } from "@/lib/mfa";
import { passwordErrorMessage, type PasswordErrorBody } from "@/lib/passwordReset";
import { passwordProblem } from "@/lib/passwordRules";

/** change = 有密碼；first = 還沒有密碼；temporary = 臨時密碼要換掉。/ change = has one; first = none yet; temporary = replace it. */
export type PasswordFormMode = "change" | "first" | "temporary";

/** 表單不能用：誰在管這個帳號（取代表單的說明）。/ The form cannot be used: who manages the account (a note replaces it). */
export interface PasswordBlock {
    kind: string;
    provider: string;
}

export function usePasswordForm({ mode, username, onDone }: { mode: PasswordFormMode; username: string; onDone: (signedOut: number) => void | Promise<void> }) {
    const { t } = useI18n();
    const { run, dialog: reauthDialog } = useReauth();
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
                const change = {
                    ...(needsCurrent ? { current_password: current } : {}),
                    new_password: password,
                    sign_out_others: mode === "temporary" ? true : signOutOthers,
                };
                const done = await run((proof) => apiFetch("/api/auth/password", { method: "POST", body: JSON.stringify({ ...change, ...proof }) }), t("password.reauth"));
                if (!done) return;
                const { res } = done;
                const data = done.data as (PasswordErrorBody & { signed_out?: number }) | null;
                if (res.ok) {
                    reset();
                    await onDone(typeof data?.signed_out === "number" ? data.signed_out : 0);
                    return;
                }
                if (data?.code === "password_managed_elsewhere") setBlocked({ kind: data.kind ?? "sso", provider: data.provider ?? "" });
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
        [canSubmit, needsCurrent, current, password, mode, signOutOthers, run, t, reset, onDone],
    );

    return {
        state: { current, setCurrent, password, setPassword, confirm, setConfirm, signOutOthers, setSignOutOthers, busy, error, wrongCurrent, blocked, needsCurrent, canSubmit },
        submit,
        reset,
        reauthDialog,
    };
}

export type PasswordForm = ReturnType<typeof usePasswordForm>;
