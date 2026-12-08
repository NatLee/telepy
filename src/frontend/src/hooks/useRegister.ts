/**
 * 註冊頁（`/register`）的邏輯：先問公開的 `GET /api/auth/sign-in-page` 註冊開不開（快取可能是舊的，所以等這次的回答），
 * 關閉就不給表單；開著就是帳號名稱、密碼 + 確認、選填的 email，要核准時再加「為什麼需要帳號」，送 `POST /api/auth/register`：
 * 201 = 建好了（去登入，帶著帳號名稱）、202 = 等管理員核准；錯誤放在欄位底下（規則與對應在 lib/registration）。
 * 已登入的人直接去通道頁；伺服器還沒有任何帳號時去首次設定頁（跟登入頁一樣）。
 * The sign-up page's logic (`/register`): first the public `GET /api/auth/sign-in-page` says whether registration is
 * open (a cached answer may be stale, so this page waits for this load's answer); closed = no form. Open = account
 * name, password + confirmation, an optional email and, when an administrator approves sign-ups, an optional "why"
 * note, sent to `POST /api/auth/register`: 201 = created (on to sign in, name filled in), 202 = waiting for an
 * administrator; errors go under their fields (rules and mapping in lib/registration). Signed-in visitors go to the
 * tunnels; a server without any account yet sends them to the first-run page (as the sign-in page does).
 */
import { useEffect, useState, type FormEvent } from "react";
import { useRouter } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { refreshSignInLook, refreshSignInLookIfOlder, useAnsweredSignInLook } from "@/hooks/useSignInLook";
import { canSignUp, clipNote, signUpBody, signUpOutcome, signUpProblems, type RegistrationMode, type SignUpErrors } from "@/lib/registration";

/** 正在問 / 關閉 / 表單 / 問不到 / 建好了 / 等核准。/ Asking, closed, the form, unreachable, created, waiting. */
export type RegisterPhase = "checking" | "closed" | "form" | "unknown" | "created" | "pending";

export function useRegister() {
    const { t } = useI18n();
    const router = useRouter();
    const { isAuthenticated } = useAuth();
    const answered = useAnsweredSignInLook();
    const [username, setUsernameRaw] = useState("");
    const [password, setPasswordRaw] = useState("");
    const [confirm, setConfirm] = useState("");
    const [email, setEmailRaw] = useState("");
    const [note, setNoteRaw] = useState("");
    const [nameTouched, setNameTouched] = useState(false);
    const [emailTouched, setEmailTouched] = useState(false);
    const [busy, setBusy] = useState(false);
    const [errors, setErrors] = useState<SignUpErrors>({});
    /** 送出時後端說註冊剛被關掉。/ The backend said, on submit, that registration was just closed. */
    const [closedNow, setClosedNow] = useState(false);
    const [done, setDone] = useState<{ kind: "created" | "pending"; username: string } | null>(null);

    // 從登入頁點過來：註冊的狀態再問一次，不拿分頁剛載入時的回答決定給不給表單。
    // Arriving from the sign-in page: ask for the registration mode again instead of trusting the tab's first answer.
    useEffect(() => {
        refreshSignInLookIfOlder(5000);
    }, []);

    useEffect(() => {
        if (isAuthenticated) {
            router.replace("/tunnels");
            return;
        }
        const base = process.env.NEXT_PUBLIC_API_BASE || "";
        fetch(`${base}/api/auth/setup-status`)
            .then((res) => readJson<{ first_time_setup?: boolean }>(res))
            .then((data) => {
                if (data?.first_time_setup === true) router.replace("/first-login");
            })
            .catch(() => {});
    }, [isAuthenticated, router]);

    const mode: RegistrationMode | null = answered?.registration ?? null;
    const phase: RegisterPhase = done
        ? done.kind
        : !answered
          ? "checking"
          : closedNow || mode === "closed"
            ? "closed"
            : mode
              ? "form"
              : "unknown";

    const draft = { username, password, confirm, email, note };
    const problems = signUpProblems(draft);
    const ready = phase === "form" && !busy && canSignUp(draft, problems);

    // 改了哪一欄，那一欄（和最下面）的伺服器錯誤就拿掉。/ Editing a field clears its server error (and the general one).
    const clear = (field: keyof SignUpErrors) => setErrors((e) => (e[field] || e.general ? { ...e, [field]: undefined, general: undefined } : e));
    const setUsername = (v: string) => {
        setUsernameRaw(v);
        clear("username");
    };
    const setPassword = (v: string) => {
        setPasswordRaw(v);
        clear("password");
    };
    const setEmail = (v: string) => {
        setEmailRaw(v);
        clear("email");
    };
    const setNote = (v: string) => setNoteRaw(clipNote(v));

    const submit = async (e?: FormEvent) => {
        e?.preventDefault();
        setNameTouched(true);
        setEmailTouched(true);
        if (!ready) return;
        setBusy(true);
        setErrors({});
        const failed = t("signUp.err.failed");
        try {
            // 開放（不用核准）時說明不會被存，就不送。/ Without approval the note isn't kept, so it isn't sent.
            const body = signUpBody(mode === "approval" ? draft : { ...draft, note: "" });
            const res = await apiFetch("/api/auth/register", { method: "POST", body: JSON.stringify(body) });
            const outcome = signUpOutcome(t, res.status, await readJson(res), username, failed);
            if (outcome.kind === "created" || outcome.kind === "pending") {
                setDone(outcome);
                setPasswordRaw("");
                setConfirm("");
            } else if (outcome.kind === "closed") setClosedNow(true);
            else setErrors(outcome.errors);
        } catch {
            setErrors({ general: failed });
        } finally {
            setBusy(false);
        }
    };

    const retry = () => {
        setClosedNow(false);
        refreshSignInLook();
    };

    return {
        state: { phase, mode, username, password, confirm, email, note, nameTouched, emailTouched, problems, errors, busy, ready, done },
        actions: { setUsername, setPassword, setConfirm, setEmail, setNote, setNameTouched, setEmailTouched, submit, retry },
    };
}
