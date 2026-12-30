/**
 * 兩步驟驗證的共用型別與錯誤訊息：後端錯誤是 `{error, code}`，依 code 對應字典（與 remote-browser 的 code 對應相同做法）。
 * 驗證失敗是 400（不是 401），所以 apiFetch 不會把人登出。
 * Shared two-factor types and error messages: backend errors are `{error, code}`; codes map to dictionary keys.
 */
import type { TranslationKey } from "@/locales/en";

export type MfaMethod = "passkey" | "totp" | "recovery_code";

/** 用打的那兩種：驗證器 App 的代碼、一組復原碼。/ The two that are typed: a code from the authenticator app, a recovery code. */
export type CodeKind = "totp" | "recovery_code";

/** 帳號有哪幾種代碼，天天用的那一種在前。純函式。/ The kinds of code the account has, the everyday one first. Pure. */
export function codeKinds(methods: readonly MfaMethod[]): CodeKind[] {
    return (["totp", "recovery_code"] as const).filter((k) => methods.includes(k));
}

/**
 * 登入的第二步為什麼在問：帳號設了什麼。只說它有的，而且在這裡用得了的（`passkeysWork`）；一樣都沒有，就說該去哪裡、找誰。純函式。
 * Why the sign-in has a second step: what the account has set up. Names only what it has and what works here
 * (`passkeysWork`); with nothing of that, it says where to go and whom to ask. Pure.
 */
export function secondStepWhy(methods: readonly MfaMethod[], passkeysWork: boolean): TranslationKey {
    const passkey = methods.includes("passkey") && passkeysWork;
    if (methods.includes("totp")) return passkey ? "login.mfaWhyBoth" : "login.mfaWhyTotp";
    if (passkey) return "login.mfaWhyPasskey";
    return methods.includes("recovery_code") ? "login.mfaWhyNoPasskeyHere" : "login.mfaWhyNothingHere";
}

/** 再驗證 / 登入第二步的證明。/ A second-factor proof (login step or re-authentication). */
export type MfaProof =
    | { method: "totp" | "recovery_code"; code: string }
    | { method: "passkey"; challenge_id: string; credential: unknown };

export interface MfaErrorBody {
    error?: string;
    code?: string;
    methods?: MfaMethod[];
    providers?: unknown;
}

const CODE_KEYS: Record<string, TranslationKey> = {
    mfa_invalid: "security.errInvalid",
    mfa_expired: "security.errExpired",
    mfa_locked: "security.errLocked",
    passkey_failed: "security.errPasskeyFailed",
    passkey_unavailable: "security.errPasskeyUnavailable",
    last_sign_in_method: "security.lastWayPasskey",
};

/** 有對應 code 就用字典，否則用後端訊息或 fallback。/ Dictionary text for known codes, else the server text. */
export function mfaErrorMessage(t: (key: TranslationKey) => string, body: unknown, fallback: string): string {
    const b = (body ?? {}) as MfaErrorBody;
    if (b.code && CODE_KEYS[b.code]) return t(CODE_KEYS[b.code]);
    return b.error || fallback;
}

/** 403 + code=reauth_required：這個操作要再驗證。/ The action needs re-authentication. */
export function needsReauth(status: number, body: unknown): MfaMethod[] | null {
    const asked = askedFor(status, body);
    return asked?.kind === "factor" ? asked.methods : null;
}

/**
 * 伺服器要什麼才肯做：帳號的第二因素；還沒有第二因素的帳號，就是 Telepy 的密碼，或由登入的提供者（Google / 單一登入）確認
 * 是本人（規則在後端 `api::first_proof`，網頁不自己猜）。
 * What the server wants before it goes on: the account's second factor, or, for an account without one yet, its Telepy
 * password or a sign-in provider (Google / single sign-on) confirming it's them (the rule is the backend's
 * `api::first_proof`; the page never guesses).
 */
export type Asked = { kind: "factor"; methods: MfaMethod[] } | { kind: "password"; providers: Confirmer[] } | { kind: "provider"; providers: Confirmer[] };

/**
 * 此刻能確認是本人的一家，伺服器拒絕時說的：頁面自己記得的，可能是被關掉、被解除連結之前的。一家都沒有 = 要找管理員。
 * One provider that can confirm it's them at this moment, as the refusal says: what the page remembers may be from before one
 * was switched off or unlinked. None at all = an administrator has to help.
 */
export type Confirmer = { kind: "google"; name: string; client_id: string } | { kind: "sso"; id: number; name: string };

/**
 * 伺服器說的那幾家，這一頁不會用的丟掉。沒說（舊的伺服器）、或說的都不會用 = null：那不是「一家都沒有」。
 * The ones the server names, without any this page can't use. Not said (an older server), or none it can use = null: that
 * isn't "nobody".
 */
function confirmers(raw: unknown): Confirmer[] | null {
    if (!Array.isArray(raw)) return null;
    const usable = raw.filter((p): p is Confirmer => {
        if (!p || typeof p !== "object" || typeof p.name !== "string") return false;
        return p.kind === "google" ? typeof p.client_id === "string" : p.kind === "sso" && typeof p.id === "number";
    });
    return usable.length || !raw.length ? usable : null;
}

/** 403 的回答在要什麼；不是在要證明 = null。純函式。/ What a 403 answer asks for; null = it doesn't ask for a proof. Pure. */
export function askedFor(status: number, body: unknown): Asked | null {
    if (status !== 403) return null;
    const b = (body ?? {}) as MfaErrorBody;
    switch (b.code) {
        case "reauth_required":
            return { kind: "factor", methods: b.methods ?? [] };
        case "password_required":
            return { kind: "password", providers: confirmers(b.providers) ?? [] };
        case "recent_sign_in_required": {
            // 不知道誰能確認：這裡就不是在問，伺服器自己的那句話會被說出來。/ No telling who can: then it isn't a question here, and the server's own sentence gets said.
            const providers = confirmers(b.providers);
            return providers && { kind: "provider", providers };
        }
        default:
            return null;
    }
}
