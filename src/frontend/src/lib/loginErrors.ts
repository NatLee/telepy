/**
 * 登入錯誤的在地化：後端（Google 登入等）回 `{detail, code, …}`，有對應 code 就用字典，否則退回後端的英文 detail。
 * Localised login errors: known backend codes map to dictionary keys; otherwise the caller falls back to `detail`.
 */
import type { Translate } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";

const CODE_KEYS: Record<string, TranslationKey> = {
    google_not_configured: "login.googleNotConfigured",
    google_unreachable: "login.googleUnreachable",
    google_expired: "login.googleExpired",
    google_client_mismatch: "login.googleClientMismatch",
    google_invalid: "login.googleInvalid",
    google_no_email: "login.googleNoEmail",
    google_domain_not_allowed: "login.googleDomainNotAllowed",
    registration_closed: "login.registrationClosed",
    google_account_conflict: "login.googleAccountConflict",
    google_account_taken: "login.googleAccountTaken",
    google_email_unverified: "login.googleEmailUnverified",
    // 確認是本人時選了別的 Google 帳號。/ Another Google account was picked to confirm it's them.
    google_other_account: "login.googleOtherAccount",
    account_disabled: "login.accountDisabled",
    too_many_attempts: "login.tooManyAttempts",
    // 自己註冊的帳號：還在等管理員 / 被拒絕了（密碼或 Google 對了才會聽到）。/ A sign-up waiting or declined (heard only after the right password or Google).
    registration_pending: "login.registrationPending",
    registration_declined: "login.registrationDeclined",
    // 臨時密碼設好太久沒換（密碼對了才會聽到）。/ A temporary password not replaced in time (heard only after the right password).
    temporary_password_expired: "login.temporaryExpired",
};

export function loginErrorMessage(t: Translate, body: unknown): string | null {
    const b = (body ?? {}) as { code?: string; domain?: string; username?: string; retry_after?: number; reason?: unknown };
    // 管理員拒絕時寫了理由：一起說。/ The administrator gave a reason: include it.
    if (b.code === "registration_declined" && typeof b.reason === "string" && b.reason.trim()) return t("login.registrationDeclinedReason", { reason: b.reason.trim() });
    const key = b.code ? CODE_KEYS[b.code] : undefined;
    // 密碼打錯太多次：還要等幾分鐘（至少 1）。/ Too many wrong passwords: the minutes left, at least 1.
    const minutes = Math.max(1, Math.ceil((typeof b.retry_after === "number" ? b.retry_after : 60) / 60));
    return key ? t(key, { domain: b.domain ?? "", username: b.username ?? "", minutes }) : null;
}
