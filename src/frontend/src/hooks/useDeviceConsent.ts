/**
 * 用代碼登入 CLI 的核可頁（`/oauth/device`，RFC 8628 device flow）：另一台電腦上的 `telepy login` 印出這個網址和代碼，
 * 人在任何裝置上登入、自己打代碼（網址上帶的代碼一律不用，免得別人寄來的連結直接把代碼填好）、看清楚是誰從哪裡要求、
 * 選權限與通道、核可或拒絕；CLI 在那邊輪詢拿到 token。三步：輸入代碼 → 請求 → 結果。沒登入 → /login?next=/oauth/device；
 * 「不是你？」登出後回到這頁；管理員要求兩步驟而帳號還沒設好 → 先設定。權限與通道的選擇跟同意頁共用 `useConsentChoices`。
 * The page that approves a CLI sign-in with a code (`/oauth/device`, RFC 8628 device flow): `telepy login` on another
 * computer prints this address and a code; the person signs in on any device, types the code (one in the URL is never
 * used, so a link someone sends can't fill it in), checks who is asking from where, picks scopes and tunnels, and
 * approves or denies; the CLI polls for its tokens. Three steps: enter the code → the request → the result. Signed
 * out → /login?next=/oauth/device; "Not you?" signs out and comes back here; required two-step setup comes first. The
 * scope and tunnel choices are the consent page's (`useConsentChoices`).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { codeChars, codeProblem, deviceDecisionBody, deviceErrorKey, typedCode, type DeviceRequest } from "@/lib/deviceCode";
import { useI18n } from "@/lib/i18n";
import { mfaErrorMessage } from "@/lib/mfa";
import { loginPathFor, OAUTH_DEVICE_PATH } from "@/lib/oauthFlow";
import { sendDecision, useConsentChoices } from "@/hooks/useConsentChoices";
import { useReauth } from "@/hooks/useReauth";
import type { RequiredFactor } from "@/types/auth";
import type { TranslationKey } from "@/locales/en";

/** 第一步要顯示的錯誤：這頁的翻譯（key），或伺服器的說明（原文）。/ A first-step error: our translation (key), or the server's text. */
export type CodeError = { key: TranslationKey } | { text: string };

interface OAuthErrorBody {
    error?: string;
    error_description?: string;
    detail?: string;
    code?: string;
    missing?: RequiredFactor[];
}

/** 還沒查到請求時的空清單（同一個陣列，選擇的 memo 不會每次重算）。/ The empty list before a lookup (one array, so memos hold). */
const NONE: never[] = [];

export function useDeviceConsent() {
    const router = useRouter();
    const { isAuthenticated, isLoading: authLoading, user, logout, fetchUserProfile } = useAuth();
    const { t } = useI18n();
    const reauth = useReauth();

    /** 輸入框顯示的樣子（`XXXX-XXXX`）。/ What the input shows (`XXXX-XXXX`). */
    const [code, setCode] = useState("");
    const [looking, setLooking] = useState(false);
    /**
     * 第一步的錯誤（代碼錯、太多次、沒開放、請求過期）：自己的翻譯存 key（畫面用 `tn` 把指令放進 `<code>`），伺服器的說明存原文。
     * The first step's error (bad code, too many, turned off, expired): our own as a key (the screen puts the command in
     * a `<code>` with `tn`), the server's text as is.
     */
    const [codeError, setCodeError] = useState<CodeError | null>(null);
    const [request, setRequest] = useState<DeviceRequest | null>(null);
    const [submitting, setSubmitting] = useState(false);
    /** 決定送不出去（再驗證失敗、沒選權限…）：顯示在按鈕旁。/ A decision that didn't go through: shown by the buttons. */
    const [stepUpError, setStepUpError] = useState<string | null>(null);
    const [result, setResult] = useState<"approved" | "denied" | null>(null);
    /** 管理員要求兩步驟、帳號還沒設好（403 mfa_enrollment_required）。/ Required two-step setup is missing. */
    const [enrollMissing, setEnrollMissing] = useState<RequiredFactor[] | null>(null);

    const choices = useConsentChoices(request?.scopes ?? NONE, request?.tunnels ?? NONE);
    const { start, keep } = choices;
    /** 這組代碼是「選的通道不見了」之後重新查的：留著原本的選擇。/ This code is being reloaded after a vanished tunnel: keep the choices. */
    const keepFor = useRef<string | null>(null);

    // 沒登入 → 一般登入頁，登入後回到這裡（不帶網址上的任何東西）。/ Signed out → /login, then back here (nothing from the URL).
    useEffect(() => {
        if (!authLoading && !isAuthenticated) router.replace(loginPathFor(OAUTH_DEVICE_PATH));
    }, [authLoading, isAuthenticated, router]);

    /**
     * 伺服器的錯誤 → 這頁的話：認得的用自己的翻譯（`deviceErrorKey`），再來是兩步驟驗證的代碼，伺服器的英文說明最後才用。
     * A server error → this page's words: a known one gets its translation (`deviceErrorKey`), then the two-step codes;
     * the server's English text is the last resort.
     */
    const errorOf = useCallback(
        (data: OAuthErrorBody | null, fallback: TranslationKey): CodeError => {
            const key = deviceErrorKey(data);
            if (key) return { key };
            if (data?.code) return { text: mfaErrorMessage(t, data, t(fallback)) };
            const text = data?.error_description ?? data?.detail;
            return text ? { text } : { key: fallback };
        },
        [t]
    );

    // 正在查的時候不能改代碼；回應回來時輸入框已經不是送出的那組（理論上不會，保險）就丟掉，不會顯示別組代碼的請求。
    // The code can't change while a lookup runs; an answer for a code that is no longer in the field is dropped anyway,
    // so a request for another code is never shown.
    const codeRef = useRef(code);
    const lookingRef = useRef(false);
    const putCode = useCallback((value: string) => {
        codeRef.current = value;
        setCode(value);
    }, []);

    const onCodeInput = useCallback(
        (raw: string, caret: number) => {
            if (lookingRef.current) return caret;
            setCodeError(null);
            const next = typedCode(raw, caret);
            putCode(next.value);
            return next.caret;
        },
        [putCode]
    );

    const chars = codeChars(code);
    const problem = codeProblem(chars);

    const lookup = useCallback(async () => {
        const submitted = codeRef.current;
        if (codeProblem(codeChars(submitted)) !== null || lookingRef.current) return;
        lookingRef.current = true;
        setLooking(true);
        setCodeError(null);
        try {
            const res = await apiFetch("/api/oauth/device/lookup", { method: "POST", body: JSON.stringify({ user_code: submitted }) });
            const data = await readJson<DeviceRequest & OAuthErrorBody>(res);
            if (codeRef.current !== submitted) return;
            if (res.ok && data && "request_id" in data) {
                // 同一組代碼重新載入只留下還有效的選擇；新的代碼從預設開始。/ A reload of the same code keeps what is
                // still valid; a new code starts from the defaults.
                if (keepFor.current !== null && codeChars(keepFor.current) === codeChars(submitted)) keep(data.scopes, data.tunnels);
                else start(data.scopes);
                keepFor.current = null;
                setStepUpError(null);
                setResult(null);
                setRequest(data);
            } else if (res.status === 403 && data?.code === "mfa_enrollment_required") {
                setEnrollMissing(data.missing ?? []);
            } else {
                setCodeError(errorOf(data, "oauth.device.lookupFailed"));
            }
        } catch {
            if (codeRef.current === submitted) setCodeError({ key: "oauth.device.lookupFailed" });
        } finally {
            lookingRef.current = false;
            setLooking(false);
        }
    }, [start, keep, errorOf]);

    /**
     * 回到第一步（另一組代碼、請求已經過期、選的通道不見了）。`keepCode` = 代碼留在欄位裡，按「繼續」就重新查。
     * Back to the first step (another code, the request expired, a picked tunnel is gone). `keepCode` = leave the code in
     * the field, so Continue looks it up again.
     */
    const startOver = useCallback(
        (error: CodeError | null = null, keepCode = false) => {
            setRequest(null);
            setResult(null);
            setStepUpError(null);
            if (!keepCode) putCode("");
            setCodeError(error);
        },
        [putCode]
    );

    const decide = useCallback(
        async (approve: boolean) => {
            if (!request) return;
            setSubmitting(true);
            setStepUpError(null);
            try {
                const body = deviceDecisionBody(request, approve, approve ? choices.body() : null);
                const sent = await sendDecision<{ status?: string } & OAuthErrorBody>("/api/oauth/device/decide", body, approve, request.reauth, reauth.request);
                if (!sent) return;
                const { res, data } = sent;
                if (res.ok && (data?.status === "approved" || data?.status === "denied")) {
                    setResult(data.status);
                    return;
                }
                // 決定的時候請求過期了 / 已經回覆過：回到第一步說明。/ Expired or already answered meanwhile: back to step one.
                if (res.status === 404 || data?.error === "invalid_code") {
                    startOver({ key: "oauth.device.expired" });
                    return;
                }
                // 查完之後管理員才要求兩步驟：先設定；這個請求作廢，設定完回到輸入代碼（要再打一次）。
                // Two-step sign-in became required after the lookup: set it up first; this request is dropped, and
                // afterwards the person types the code again.
                if (res.status === 403 && data?.code === "mfa_enrollment_required") {
                    startOver();
                    setEnrollMissing(data.missing ?? []);
                    return;
                }
                // 選的通道剛被刪掉 / 不再分享：回到第一步，代碼留著，按繼續拿目前的清單。
                // A picked tunnel was just deleted or unshared: back to step one with the code kept; Continue reloads.
                if (deviceErrorKey(data) === "oauth.device.tunnelGone") {
                    keepFor.current = codeRef.current;
                    startOver({ key: "oauth.device.tunnelGone" }, true);
                    return;
                }
                const e = errorOf(data, "oauth.decisionFailed");
                setStepUpError("key" in e ? t(e.key) : e.text);
            } catch {
                setStepUpError(t("oauth.decisionFailed"));
            } finally {
                setSubmitting(false);
            }
        },
        [request, choices, reauth, startOver, errorOf, t]
    );

    /** 「不是你？」：登出後回到這頁。/ "Not you?": sign out and come back to this page. */
    const switchAccount = useCallback(() => logout(OAUTH_DEVICE_PATH), [logout]);

    /**
     * 兩步驟設定完成：更新 profile；查代碼時被擋的話代碼還在，就再查一次；核可時被擋的話回到輸入代碼。
     * Two-step setup done: refresh the profile; when the lookup was refused the code is still there and is looked up
     * again; when the decision was, the code step comes back empty.
     */
    const enrollmentDone = useCallback(() => {
        setEnrollMissing(null);
        void fetchUserProfile();
        if (codeProblem(codeChars(codeRef.current)) === null) void lookup();
    }, [fetchUserProfile, lookup]);

    // profile 比查詢結果先知道還缺什麼（設定途中會更新）。/ The profile tracks what is still missing during setup.
    const missing = enrollMissing === null ? null : (user?.mfa_missing ?? enrollMissing);
    const step: "code" | "request" | "result" = result ? "result" : request ? "request" : "code";

    return {
        state: {
            step,
            code,
            /** 有不認得的字才提醒；還沒打完不算錯。/ Only unknown letters are pointed out while typing. */
            codeLetters: problem === "letters",
            canLookup: problem === null && !looking,
            looking,
            codeError,
            request,
            ...choices.state,
            submitting,
            canApprove: !!request && choices.ready && !submitting && !result,
            stepUpError,
            result,
            enrollMissing: missing,
        },
        reauthDialog: reauth.dialog,
        actions: {
            ...choices.actions,
            onCodeInput,
            lookup,
            startOver: () => startOver(),
            switchAccount,
            enrollmentDone,
            approve: () => decide(true),
            deny: () => decide(false),
        },
    };
}
