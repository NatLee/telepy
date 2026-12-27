/**
 * 「登入安全性」邏輯（偏好設定 modal、登入後的關卡、要先確認是你的通道）：passkey 新增 / 改名 / 移除、驗證器 App 設定 /
 * 關閉、復原碼重產。除了改名，都先證明是本人（useReauth 的 `run`）：有第二因素就用它，加第一個時是 Telepy 的密碼，或由登入的
 * 提供者確認；第一個因素建立時後端回傳復原碼，只顯示一次。
 * Sign-in security logic (the preferences modal, the gate after signing in, a tunnel that asks to confirm it's you).
 * All but a rename prove it's them first (`run` in useReauth): with the second factor, or, for the first one, with the
 * Telepy password or a sign-in provider's confirmation; the recovery codes that come with the first factor are shown once.
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { useToast } from "@/components/ui/Toast";
import { useReauth } from "@/hooks/useReauth";
import type { SetupPlace } from "@/lib/firstProof";
import { mfaErrorMessage, type MfaMethod } from "@/lib/mfa";
import { createPasskey, isPasskeyCancel } from "@/lib/webauthn";

export interface PasskeyInfo {
    id: number;
    name: string;
    created_at: string;
    last_used_at: string | null;
}

export interface MfaStatus {
    mfa_enabled: boolean;
    methods: MfaMethod[];
    totp_enabled: boolean;
    totp_enabled_at: string | null;
    passkeys: PasskeyInfo[];
    recovery_codes_remaining: number;
}

export interface TotpSetup {
    secret: string;
    otpauth_uri: string;
    qr_svg: string;
}

export function useSecuritySettings(place: SetupPlace = "preferences") {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const { fetchUserProfile } = useAuth();
    const { run, dialog: reauthDialog } = useReauth(place);
    const [status, setStatus] = useState<MfaStatus | null>(null);
    const [loadFailed, setLoadFailed] = useState(false);
    const [busy, setBusy] = useState(false);
    const [totpSetup, setTotpSetup] = useState<TotpSetup | null>(null);
    /** 剛產生、要顯示一次的復原碼。/ Freshly issued recovery codes, shown once. */
    const [recoveryCodes, setRecoveryCodes] = useState<string[] | null>(null);

    const reload = useCallback(async () => {
        try {
            const res = await apiFetch("/api/auth/mfa");
            const data = await readJson<MfaStatus>(res);
            if (res.ok && data) {
                setStatus(data);
                setLoadFailed(false);
            } else {
                setLoadFailed(true);
            }
        } catch {
            setLoadFailed(true);
        }
    }, []);

    useEffect(() => {
        reload();
    }, [reload]);

    const send = useCallback((method: string, url: string) => run((proof) => apiFetch(url, { method, body: JSON.stringify(proof) })), [run]);

    const finish = useCallback(
        async (ok: boolean, data: unknown, successText: string) => {
            if (!ok) {
                showError(mfaErrorMessage(t, data, t("security.failed")));
                return;
            }
            const codes = (data as { recovery_codes?: string[] | null } | null)?.recovery_codes;
            if (codes && codes.length) setRecoveryCodes(codes);
            showSuccess(successText);
            await reload();
            await fetchUserProfile();
        },
        [fetchUserProfile, reload, showError, showSuccess, t]
    );

    /** 加好了才回 true：取消或失敗時，打好的名稱要留著。/ True only once it was added: a typed name stays after a cancel or a failure. */
    const addPasskey = useCallback(
        async (name: string): Promise<boolean> => {
            setBusy(true);
            try {
                const started = await send("POST", "/api/auth/passkeys/register/options");
                if (!started) return false;
                if (!started.res.ok) {
                    showError(mfaErrorMessage(t, started.data, t("security.failed")));
                    return false;
                }
                const opts = started.data as { challenge_id: string; publicKey: Record<string, unknown> };
                const credential = await createPasskey(opts.publicKey);
                const res = await apiFetch("/api/auth/passkeys/register", {
                    method: "POST",
                    body: JSON.stringify({ challenge_id: opts.challenge_id, name: name.trim() || undefined, credential }),
                });
                const data = await readJson<{ passkey?: PasskeyInfo }>(res);
                await finish(res.ok, data, t("security.passkeyAdded", { name: data?.passkey?.name ?? name }));
                return res.ok;
            } catch (e) {
                showError(isPasskeyCancel(e) ? t("security.errCancelled") : t("security.errPasskeyFailed"));
                return false;
            } finally {
                setBusy(false);
            }
        },
        [finish, send, showError, t]
    );

    const renamePasskey = useCallback(
        async (id: number, name: string) => {
            const res = await apiFetch(`/api/auth/passkeys/${id}`, { method: "PATCH", body: JSON.stringify({ name }) });
            await finish(res.ok, await readJson(res), t("security.passkeyRenamed"));
        },
        [finish, t]
    );

    const removePasskey = useCallback(
        async (id: number) => {
            setBusy(true);
            try {
                const done = await send("DELETE", `/api/auth/passkeys/${id}`);
                if (done) await finish(done.res.ok, done.data, t("security.passkeyRemoved"));
            } finally {
                setBusy(false);
            }
        },
        [finish, send, t]
    );

    const startTotp = useCallback(async () => {
        setBusy(true);
        try {
            const done = await send("POST", "/api/auth/mfa/totp/setup");
            if (!done) return;
            if (done.res.ok) setTotpSetup(done.data as TotpSetup);
            else showError(mfaErrorMessage(t, done.data, t("security.failed")));
        } finally {
            setBusy(false);
        }
    }, [send, showError, t]);

    const enableTotp = useCallback(
        async (code: string) => {
            setBusy(true);
            try {
                const res = await apiFetch("/api/auth/mfa/totp/enable", { method: "POST", body: JSON.stringify({ code: code.trim() }) });
                const data = await readJson(res);
                if (res.ok) setTotpSetup(null);
                await finish(res.ok, data, t("security.totpEnabled"));
            } finally {
                setBusy(false);
            }
        },
        [finish, t]
    );

    const disableTotp = useCallback(async () => {
        setBusy(true);
        try {
            const done = await send("DELETE", "/api/auth/mfa/totp");
            if (done) await finish(done.res.ok, done.data, t("security.totpDisabled"));
        } finally {
            setBusy(false);
        }
    }, [finish, send, t]);

    const regenerateCodes = useCallback(async () => {
        setBusy(true);
        try {
            const done = await send("POST", "/api/auth/mfa/recovery-codes");
            if (done) await finish(done.res.ok, done.data, t("security.recoveryRegenerated"));
        } finally {
            setBusy(false);
        }
    }, [finish, send, t]);

    return {
        state: { status, loadFailed, busy, totpSetup, recoveryCodes },
        actions: {
            addPasskey,
            renamePasskey,
            removePasskey,
            startTotp,
            enableTotp,
            cancelTotp: () => setTotpSetup(null),
            disableTotp,
            regenerateCodes,
            dismissRecoveryCodes: () => setRecoveryCodes(null),
        },
        reauthDialog,
    };
}
