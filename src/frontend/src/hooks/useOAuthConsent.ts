/**
 * OAuth 同意頁邏輯：URL 上是 MCP 客戶端送來的授權請求；用網頁登入（Bearer JWT）向後端取顯示資料，
 * 使用者核可／拒絕後把瀏覽器導到後端回的 redirect_to，並留在「已允許 / 已拒絕」的結果畫面（自訂 scheme 的 app
 * 不會換頁，舊版會跳回表單讓人以為沒成功）。沒登入 → /oauth/login；「不是你？」登出後回到同一個請求；
 * 管理員要求兩步驟而帳號還沒設好 → 先設定再繼續。
 * Consent-page logic: fetch what to show with the web login, send the browser to the backend's redirect_to
 * after approve / deny and stay on a result view (custom-scheme apps do not navigate away). Signed out →
 * /oauth/login; "Not you?" signs out and returns to the same request; required two-step setup comes first.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { sendDecision, useConsentChoices, type ConsentScope, type ConsentTunnel } from "@/hooks/useConsentChoices";
import { useReauth } from "@/hooks/useReauth";
import { mfaErrorMessage, type MfaMethod } from "@/lib/mfa";
import { loginPathFor } from "@/lib/oauthFlow";
import type { RequiredFactor } from "@/types/auth";

export type { ConsentScope, ConsentTunnel };

export interface ConsentInfo {
    client: { client_id: string; client_name: string; client_uri?: string | null; logo_uri?: string | null };
    redirect_uri: string;
    redirect_host: string;
    scopes: ConsentScope[];
    tunnels: ConsentTunnel[];
    user: { id: number; username: string };
    /** 帳號有兩步驟驗證 → 核可前要再驗證。/ Accounts with 2FA confirm the approval. */
    reauth?: { required: boolean; methods: MfaMethod[] };
    /** 這個帳號先前連接過同一個 app（仍有效的連線）。/ Earlier, still active connections of this same app. */
    existing?: { id: number; scopes: string[]; tunnel_ids?: number[] | null; created_at: string; last_used_at: string | null }[];
    /** `telepy` CLI 在要求：電腦名稱、目前幾個 CLI 登入、上限；其他 app = null（較舊的後端沒有）。
     *  The CLI asking: its computer, how many CLI sign-ins exist and the limit; null for apps (missing on older backends). */
    cli?: { host: string; signed_in: number; limit: number } | null;
}

/** 送出決定之後：導回 app 的網址，畫面停在結果。/ After a decision: where the app is, and the result view. */
export interface ConsentDecision {
    approved: boolean;
    to: string;
}

export interface ConsentError {
    error: string;
    error_description?: string;
    redirect_to?: string;
}

/** 還沒載入時的空清單（同一個陣列，選擇的 memo 不會每次重算）。/ The empty list before loading (one array, so memos hold). */
const NONE: never[] = [];

/** 授權請求的參數（原樣轉給後端）。/ The authorization request parameters, forwarded verbatim. */
const REQUEST_PARAMS = ["response_type", "client_id", "redirect_uri", "code_challenge", "code_challenge_method", "scope", "state", "resource"] as const;

export function useOAuthConsent() {
    const router = useRouter();
    const pathname = usePathname();
    const searchParams = useSearchParams();
    const { isAuthenticated, isLoading: authLoading, user, logout, fetchUserProfile } = useAuth();
    const { t } = useI18n();
    // 換語言不能重抓同意頁資料（重抓會把選擇重設，「只限勾選的」變回全部通道）：載入時的錯誤字串從 ref 讀。
    // A language change must not refetch (that reset the choices: "only selected" became every tunnel), so the
    // loading effect reads its error texts through a ref.
    const tRef = useRef(t);
    tRef.current = t;
    const reauth = useReauth();

    const [info, setInfo] = useState<ConsentInfo | null>(null);
    /** 再驗證失敗（碼錯、鎖定…）：顯示在按鈕旁，不換成錯誤頁。/ Step-up failures stay next to the buttons. */
    const [stepUpError, setStepUpError] = useState<string | null>(null);
    const [error, setError] = useState<ConsentError | null>(null);
    const [loading, setLoading] = useState(true);
    const [submitting, setSubmitting] = useState(false);
    const choices = useConsentChoices(info?.scopes ?? NONE, info?.tunnels ?? NONE);
    const { start } = choices;
    /** 目前的選擇是哪個請求的（查詢字串 + 帳號）；同一個請求重抓時保留選擇。/ Which request the choices belong to; a refetch keeps them. */
    const startedFor = useRef<string | null>(null);
    /** 重新連接同一個 app 時取代舊連線（預設勾）。/ Replace the earlier connection when reconnecting (on by default). */
    const [replace, setReplace] = useState(true);
    const [decision, setDecision] = useState<ConsentDecision | null>(null);
    /** 管理員要求兩步驟、帳號還沒設好（後端 403 mfa_enrollment_required）。/ Required two-step setup is missing. */
    const [enrollMissing, setEnrollMissing] = useState<RequiredFactor[] | null>(null);
    const [reloadKey, setReloadKey] = useState(0);

    const request = useMemo(() => {
        const out: Record<string, string> = {};
        for (const k of REQUEST_PARAMS) {
            const v = searchParams.get(k);
            if (v !== null && v !== "") out[k] = v;
        }
        return out;
    }, [searchParams]);
    const query = useMemo(() => new URLSearchParams(request).toString(), [request]);

    const here = `${pathname}?${query}`;

    // 沒登入 → OAuth 登入頁（不是一般登入頁），登入後回到這個 URL。/ Signed out → the OAuth sign-in, then back here.
    useEffect(() => {
        if (!authLoading && !isAuthenticated) {
            router.replace(loginPathFor(here));
        }
    }, [authLoading, isAuthenticated, router, here]);

    useEffect(() => {
        if (authLoading || !isAuthenticated) return;
        let cancelled = false;
        (async () => {
            setLoading(true);
            try {
                const res = await apiFetch(`/api/oauth/authorize?${query}`);
                const data = await readJson<ConsentInfo & ConsentError & { code?: string; missing?: RequiredFactor[] }>(res);
                if (cancelled) return;
                if (res.ok && data && "client" in data) {
                    setInfo(data);
                    // 新的請求（或換了帳號）才從預設開始；要明說的（加入指令）不預先勾，讓人自己決定。
                    // Only a new request (or another account) starts from the defaults; opt-in ones (join commands)
                    // start unticked: the person decides.
                    const key = `${query}#${data.user.id}`;
                    if (startedFor.current !== key) {
                        startedFor.current = key;
                        start(data.scopes, data.existing, data.tunnels);
                    }
                    setEnrollMissing(null);
                    setError(null);
                } else if (res.status === 403 && data?.code === "mfa_enrollment_required") {
                    setEnrollMissing(data.missing ?? []);
                } else {
                    setError({ error: data?.error ?? "invalid_request", error_description: data?.error_description ?? tRef.current("oauth.loadFailed"), redirect_to: data?.redirect_to });
                }
            } catch {
                if (!cancelled) setError({ error: "network", error_description: tRef.current("oauth.loadFailed") });
            } finally {
                if (!cancelled) setLoading(false);
            }
        })();
        return () => {
            cancelled = true;
        };
    }, [authLoading, isAuthenticated, query, reloadKey, start]);

    const leave = useCallback((d: ConsentDecision) => {
        setDecision(d);
        window.location.assign(d.to);
    }, []);

    /** 「不是你？」：登出後回到同一個請求（OAuth 登入頁）。/ "Not you?": sign out and come back to this request. */
    const switchAccount = useCallback(() => logout(here), [logout, here]);

    /** 兩步驟設定完成：更新 profile 再重抓同意頁資料。/ Two-step setup done: refresh the profile and reload. */
    const enrollmentDone = useCallback(() => {
        setEnrollMissing(null);
        void fetchUserProfile();
        setReloadKey((k) => k + 1);
    }, [fetchUserProfile]);

    const decide = useCallback(
        async (approve: boolean) => {
            setSubmitting(true);
            setStepUpError(null);
            try {
                const body: Record<string, unknown> = { ...request, approve };
                if (approve) {
                    Object.assign(body, choices.body());
                    if (info?.existing?.length) body.replace = replace;
                }
                const sent = await sendDecision<{ redirect_to?: string; code?: string } & ConsentError>("/api/oauth/authorize", body, approve, info?.reauth, reauth.request);
                if (!sent) return;
                const { res, data } = sent;
                if (res.ok && data?.redirect_to) {
                    leave({ approved: approve, to: data.redirect_to });
                    return;
                }
                if (data?.code) {
                    setStepUpError(mfaErrorMessage(t, data, t("oauth.decisionFailed")));
                    return;
                }
                setError({ error: data?.error ?? "server_error", error_description: data?.error_description ?? t("oauth.decisionFailed"), redirect_to: data?.redirect_to });
            } catch {
                setError({ error: "network", error_description: t("oauth.decisionFailed") });
            } finally {
                setSubmitting(false);
            }
        },
        [request, choices, replace, t, info, reauth, leave]
    );

    const canApprove = !!info && choices.ready && !submitting && !decision;
    // profile 比同意頁資料先知道還缺什麼（設定途中會更新）。/ The profile tracks what is still missing during setup.
    const missing = enrollMissing === null ? null : (user?.mfa_missing ?? enrollMissing);

    return {
        state: {
            info,
            error,
            loading: loading || authLoading,
            submitting,
            ...choices.state,
            replace,
            decision,
            enrollMissing: missing,
            canApprove,
            request,
            stepUpError,
        },
        reauthDialog: reauth.dialog,
        actions: {
            ...choices.actions,
            setReplace,
            switchAccount,
            enrollmentDone,
            reopen: () => decision && window.location.assign(decision.to),
            approve: () => decide(true),
            deny: () => decide(false),
        },
    };
}
