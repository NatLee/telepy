/**
 * 「新增使用者」對話框的邏輯：送出 `POST /api/user/users`（後端要求再驗證時用 useReauth 問一次再送），錯誤分到各欄位
 * （lib/createUser），成功後記下要顯示的結果（設定連結 / 等 Google / 臨時密碼）。另外 `useGoogleReadiness`：這台伺服器
 * 有沒有 Google 登入（公開的登入頁設定）與 Google 允許的網域（選了 Google 才去讀網站設定）。
 * The "New user" dialog's logic: send `POST /api/user/users` (when the server asks for a re-authentication, useReauth
 * asks once and the request goes again), errors split per field (lib/createUser), and on success the result to show
 * (a setup link / waiting for Google / a temporary password). Also `useGoogleReadiness`: whether this server has
 * Google sign-in (the public sign-in page settings) and the Google domain list (read from the site settings only
 * once Google is picked).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useReauth } from "@/hooks/useReauth";
import { useSignInLook } from "@/hooks/useSignInLook";
import type { ManagedUser } from "@/hooks/useUserManagement";
import { createUserBody, createUserErrors, createdView, type CreateUserDraft, type CreateUserErrors, type CreatedView, type ErrorField } from "@/lib/createUser";
import { mfaErrorMessage, needsReauth, type MfaProof } from "@/lib/mfa";
import { parseStored } from "@/lib/registerDomains";
import { effectiveGoogleClientId } from "@/lib/signinLook";

/** 建好的帳號與要顯示的結果。/ The account just made and what to show. */
export interface CreatedUser {
    user: ManagedUser;
    /** 看不懂回應時 = null（帳號還是建好了）。/ null when the answer can't be read (the account exists anyway). */
    view: CreatedView | null;
    /** 臨時密碼（讓管理員再複製一次）。/ The temporary password, to copy once more. */
    password?: string;
    roles: number[];
    groups: number[];
}

export function useCreateUser(onCreated: (user: ManagedUser) => void) {
    const { t } = useI18n();
    const reauth = useReauth();
    const [busy, setBusy] = useState(false);
    const [errors, setErrors] = useState<CreateUserErrors>({});
    const [created, setCreated] = useState<CreatedUser | null>(null);

    const clearError = useCallback((field: ErrorField) => setErrors((e) => (e[field] || e.general ? { ...e, [field]: undefined, general: undefined } : e)), []);

    const submit = useCallback(
        async (draft: CreateUserDraft): Promise<boolean> => {
            setBusy(true);
            setErrors({});
            const body = createUserBody(draft);
            const failed = t("createUser.err.failed");
            try {
                const go = (proof?: MfaProof) => apiFetch("/api/user/users", { method: "POST", body: JSON.stringify(proof ? { ...body, reauth: proof } : body) });
                let res = await go();
                let data: unknown = await readJson(res);
                const methods = needsReauth(res.status, data);
                if (methods) {
                    const proof = await reauth.request(methods, t("createUser.reauth"));
                    if (!proof) return false;
                    res = await go(proof);
                    data = await readJson(res);
                }
                const user = (data as { user?: ManagedUser } | null)?.user;
                if (res.ok && user) {
                    setCreated({ user, view: createdView(data), password: draft.signIn === "temporary" ? draft.password : undefined, roles: draft.roles, groups: draft.groups });
                    onCreated(user);
                    return true;
                }
                const code = (data as { code?: string } | null)?.code ?? "";
                // 再驗證本身失敗（代碼錯、passkey 取消）。/ The re-authentication itself failed (wrong code, passkey cancelled).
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
        [onCreated, reauth, t],
    );

    return { busy, errors, clearError, created, submit, reauthDialog: reauth.dialog };
}

/**
 * Google 邀請要的兩件事：這台伺服器有沒有 Google 登入（`null` = 還不知道），以及 Google 允許的網域（`null` = 還沒讀到或讀
 * 不到；後端一樣會擋）。網域只在 `wanted`（選了 Google）時讀一次。
 * What a Google invite needs: whether this server has Google sign-in (`null` = not known yet) and the Google domain
 * list (`null` = not read or unreadable; the server checks anyway). The list is read once, when `wanted` (Google picked).
 */
export function useGoogleReadiness(wanted: boolean): { googleOn: boolean | null; domains: string[] | null } {
    const look = useSignInLook();
    const googleOn = look === null ? null : !!effectiveGoogleClientId(look, process.env.NEXT_PUBLIC_GOOGLE_CLIENT_ID);
    const [domains, setDomains] = useState<string[] | null>(null);
    const asked = useRef(false);
    useEffect(() => {
        if (!wanted || asked.current) return;
        asked.current = true;
        void (async () => {
            try {
                const res = await apiFetch("/api/site/settings");
                const data = await readJson<{ values?: Record<string, unknown> }>(res);
                const raw = data?.values?.valid_register_domains;
                if (res.ok && typeof raw === "string") setDomains(parseStored(raw));
            } catch {
                // 讀不到就不預先檢查，送出時後端會說。/ Unreadable: no early check, the server says so on submit.
            }
        })();
    }, [wanted]);
    return { googleOn, domains };
}
