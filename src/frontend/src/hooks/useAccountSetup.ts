/**
 * 連結頁（`/account-setup#<token>`；重設連結，或新帳號的設定連結——`check` 的 `purpose` 說是哪一種，只差在文字）的邏輯：秘密在 `#` 後面（不會進伺服器紀錄、代理或 Referer）；讀到就從網址列拿掉
 * （`history.replaceState`），存在這個分頁的 sessionStorage，重新整理也還能用、關掉分頁就沒了。先 `check`（帳號名稱與
 * 期限，或 link_invalid / link_expired / link_used，或密碼現在歸身分提供者管），設好密碼 `redeem`，再到登入頁（帶著帳號名稱與「密碼已設定」）。
 * 已登入的人也能用（可能是另一個帳號）。
 * The link page (`/account-setup#<token>`; a reset link, or a new account's setup link — `check` says which in
 * `purpose`, and only the wording differs): the secret sits after `#` (never in a server log, proxy or Referer);
 * once read it leaves the address bar (`history.replaceState`) and stays in this tab's sessionStorage, so a reload
 * still works and closing the tab forgets it. `check` first (the account name and expiry, or link_invalid /
 * link_expired / link_used, or an identity provider is in charge of the password now), `redeem` with the new password,
 * then the sign-in page (with the name and "password set"). Signed-in visitors may use it too (it may be another account).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { useToast } from "@/components/ui/Toast";
import { passwordErrorMessage, tokenFromHash, type PasswordErrorBody } from "@/lib/passwordReset";
import { passwordProblem } from "@/lib/passwordRules";

const STORE_KEY = "telepy.accountSetupToken";

export type SetupPhase = "checking" | "ready" | "invalid" | "expired" | "used" | "managed" | "error";

/** 誰在管這個帳號的密碼。/ Who is in charge of the account's password. */
type Manager = Pick<PasswordErrorBody, "kind" | "provider">;

/** 新帳號的設定連結（還沒有密碼）或重設連結；只差在頁面的文字。/ A new account's setup link (no password yet) or a reset link: wording only. */
export type LinkPurpose = "setup" | "reset";

const LINK_PHASE: Record<string, SetupPhase> = { link_invalid: "invalid", link_expired: "expired", link_used: "used" };

function readToken(): string {
    const fromHash = tokenFromHash(window.location.hash);
    if (fromHash) {
        try {
            sessionStorage.setItem(STORE_KEY, fromHash);
        } catch {
            /* storage blocked: the token lives in memory only */
        }
        window.history.replaceState(window.history.state, "", window.location.pathname + window.location.search);
        return fromHash;
    }
    try {
        return sessionStorage.getItem(STORE_KEY) ?? "";
    } catch {
        return "";
    }
}

function forgetToken() {
    try {
        sessionStorage.removeItem(STORE_KEY);
    } catch {
        /* ignore */
    }
}

export function useAccountSetup() {
    const { t } = useI18n();
    const router = useRouter();
    const { isAuthenticated } = useAuth();
    const { showSuccess } = useToast();
    const token = useRef("");
    const [phase, setPhase] = useState<SetupPhase>("checking");
    const [username, setUsername] = useState("");
    const [expiresAt, setExpiresAt] = useState<string | null>(null);
    const [purpose, setPurpose] = useState<LinkPurpose>("reset");
    const [password, setPassword] = useState("");
    const [confirm, setConfirm] = useState("");
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [manager, setManager] = useState<Manager | null>(null);

    /** 這條連結現在用不了：換到那個畫面，回 true。/ The link can't be used now: shows that view and answers true. */
    const cannotUse = useCallback((data: PasswordErrorBody | null): boolean => {
        // 祕密留著：那個提供者關掉之後，同一條連結又能用。/ The secret is kept: once that provider is switched off the same link works again.
        if (data?.code === "password_managed_elsewhere") {
            setManager(data);
            setPhase("managed");
            return true;
        }
        const linkPhase = data?.code ? LINK_PHASE[data.code] : undefined;
        if (!linkPhase) return false;
        forgetToken();
        setPhase(linkPhase);
        return true;
    }, []);

    const check = useCallback(async () => {
        if (!token.current) {
            setPhase("invalid");
            return;
        }
        setPhase("checking");
        try {
            const res = await apiFetch("/api/auth/password-link/check", { method: "POST", body: JSON.stringify({ token: token.current }) });
            const data = await readJson<PasswordErrorBody & { username?: string; expires_at?: string; purpose?: string }>(res);
            if (res.ok && data?.username) {
                setUsername(data.username);
                setExpiresAt(data.expires_at ?? null);
                // 舊後端沒有 purpose：當成重設。/ An older backend sends no purpose: treat it as a reset.
                setPurpose(data.purpose === "setup" ? "setup" : "reset");
                setPhase("ready");
                return;
            }
            if (!cannotUse(data)) setPhase("error");
        } catch {
            setPhase("error");
        }
    }, [cannotUse]);

    useEffect(() => {
        // 開發模式 effect 跑兩次：第二次網址已經沒有 #，從 sessionStorage 拿。/ Dev runs effects twice; the second reads storage.
        token.current = token.current || readToken();
        void check();
        // 在同一個分頁貼上另一條連結（例如舊的過期了、管理員給了新的）：只有 # 變了，頁面不會重新載入。照樣讀進來、
        // 從網址列拿掉（否則新的祕密會留在網址列與瀏覽紀錄），表單從頭開始。
        // Another link pasted into the same tab (the old one expired and an administrator sent a new one): only the
        // fragment changes, so nothing reloads. Read it the same way and take it out of the address bar (it would
        // otherwise stay there and in the history), and start the form over.
        const onHash = () => {
            if (!tokenFromHash(window.location.hash)) return;
            token.current = readToken();
            setPassword("");
            setConfirm("");
            setError(null);
            void check();
        };
        window.addEventListener("hashchange", onHash);
        return () => window.removeEventListener("hashchange", onHash);
    }, [check]);

    const problem = passwordProblem(password, username);
    const canSubmit = phase === "ready" && !busy && problem === null && password === confirm;

    const submit = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!canSubmit) return;
        setBusy(true);
        setError(null);
        try {
            const res = await apiFetch("/api/auth/password-link/redeem", { method: "POST", body: JSON.stringify({ token: token.current, password }) });
            const data = await readJson<PasswordErrorBody & { username?: string }>(res);
            if (res.ok) {
                forgetToken();
                const name = data?.username ?? username;
                // 已登入（可能是別的帳號）時登入頁會直接帶走，所以在這裡先說。/ Signed in, the sign-in page moves on at once: say it here.
                if (isAuthenticated) showSuccess(t("password.setup.doneToast", { user: name }));
                router.replace(`/login?username=${encodeURIComponent(name)}&password_set=1`);
                return;
            }
            if (!cannotUse(data)) setError(passwordErrorMessage(t, res.status, data, t("password.err.failed")));
        } catch {
            setError(t("password.err.failed"));
        } finally {
            setBusy(false);
        }
    };

    return {
        state: { phase, manager, purpose, username, expiresAt, password, setPassword, confirm, setConfirm, busy, error, canSubmit },
        actions: { submit, retry: check },
    };
}
