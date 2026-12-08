import { useState, useEffect } from "react";
import { useGoogleClientId } from "@/hooks/useSignInLook";
import { useRouter } from "next/navigation";
import { useAuth } from "@/lib/auth";
import { useToast } from "@/components/ui/Toast";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { passwordProblem } from "@/lib/passwordRules";

// 規則與強度搬到 lib/passwordRules（重設連結頁、改密碼也用）；這裡照舊匯出，舊的 import 不用改。
// The rules and strength moved to lib/passwordRules (the reset-link page and password changes use them too); re-exported here.
export { MIN_PASSWORD_LENGTH, passwordStrength } from "@/lib/passwordRules";

export function useFirstLogin() {
    const [username, setUsername] = useState("");
    const [password, setPassword] = useState("");
    const [confirmPassword, setConfirmPassword] = useState("");
    const [isSubmitting, setIsSubmitting] = useState(false);

    const { login, isAuthenticated } = useAuth();
    const { showSuccess, showError } = useToast();
    const { t } = useI18n();
    const router = useRouter();

    // 執行時從公開端點拿（.env > 網站設定）。/ Read at runtime from the public endpoint (.env > site setting).
    const googleClientId = useGoogleClientId();

    // 已登入 → tunnels；已經有帳號（不是首次設定）→ 登入頁，這頁只給第一位管理員用。
    // Signed in → tunnels; setup already done → the sign-in page (this page is only for the first admin).
    useEffect(() => {
        if (isAuthenticated) {
            router.replace("/tunnels");
            return;
        }
        const base = process.env.NEXT_PUBLIC_API_BASE || "";
        fetch(`${base}/api/auth/setup-status`)
            .then((res) => readJson<{ first_time_setup?: boolean }>(res))
            .then((data) => {
                if (data?.first_time_setup === false) {
                    router.replace("/login");
                }
            })
            .catch(() => {});
    }, [isAuthenticated, router]);

    useEffect(() => {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        (window as any).getTokenUsingGoogleCredential = async (response: any) => {
            try {
                const res = await apiFetch("/api/auth/google/token", {
                    method: "POST",
                    body: JSON.stringify({ credential: response.credential }),
                });
                const data = await readJson<{ access_token?: string; refresh_token?: string }>(res);
                if (res.ok && data?.access_token) {
                    login(data.access_token, data.refresh_token!);
                    showSuccess(t("login.googleSuccess"));
                    router.push("/tunnels");
                } else {
                    showError(responseError(res, data, t("login.googleFailed")));
                }
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
            } catch (err: any) {
                showError(err.message || t("login.googleFailed"));
            }
        };
    }, [login, router, showError, showSuccess, t]);

    const problem = passwordProblem(password, username);
    const passwordsMatch = confirmPassword.length > 0 && password === confirmPassword;
    const canSubmit = !isSubmitting && username.trim().length > 0 && problem === null && passwordsMatch;

    const handleSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        if (problem === "same_as_username") {
            showError(t("firstLogin.usernamePasswordSame"));
            return;
        }
        if (password !== confirmPassword) {
            showError(t("firstLogin.passwordsMismatchToast"));
            return;
        }
        if (problem) return;

        setIsSubmitting(true);
        try {
            // 1. Register User
            const regRes = await apiFetch("/api/auth/register", {
                method: "POST",
                body: JSON.stringify({ username, password }),
            });
            const regData = await readJson<{ status?: string }>(regRes);

            if (!regRes.ok || regData?.status !== "success") {
                showError(responseError(regRes, regData, t("firstLogin.registrationFailed")));
                setIsSubmitting(false);
                return;
            }

            showSuccess(t("firstLogin.adminCreated"));

            // 2. Login newly created user
            const loginRes = await apiFetch("/api/auth/token", {
                method: "POST",
                body: JSON.stringify({ username, password }),
            });
            const loginData = await readJson<{ access_token?: string; refresh_token?: string }>(loginRes);

            if (loginRes.ok && loginData?.access_token) {
                login(loginData.access_token, loginData.refresh_token!);
                router.push("/tunnels");
            } else {
                showError(t("firstLogin.autoLoginFailed"));
                router.push("/login");
            }
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (err: any) {
            showError(err.message || t("firstLogin.operationFailed"));
        } finally {
            setIsSubmitting(false);
        }
    };

    return {
        state: {
            username, setUsername,
            password, setPassword,
            confirmPassword, setConfirmPassword,
            isSubmitting,
            canSubmit,
            googleClientId
        },
        actions: {
            handleSubmit
        }
    };
}
