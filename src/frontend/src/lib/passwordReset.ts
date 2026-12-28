/**
 * 密碼重設的純函式：管理員視窗讀的狀態型別、連結有效期的選項、完整網址、說明圖兩條路「現在走到哪」、以及
 * `/api/auth/password*`、`/api/user/users/{id}/password*` 的錯誤 code → 字典。`passwordReset.test.ts` 有測試。
 * Pure helpers for password resets: the admin view's state types, the link lifetime presets, the full URL, where
 * each lane of the explainer stands right now, and the error codes of the password endpoints → dictionary keys.
 */
import type { SpotState } from "./flow.ts";
import type { TranslationKey } from "../locales/en.ts";
import { MAX_PASSWORD_LENGTH, MIN_PASSWORD_LENGTH, PASSWORD_PROBLEM_KEY, type PasswordProblem } from "./passwordRules.ts";
import type { WaysIn } from "./waysIn.ts";

/** `GET /api/user/users/{id}/password`. */
export interface UserPasswordState {
    has_password: boolean;
    second_factor: boolean;
    managed_by: null | { kind: "scim" | "sso" | string; provider: string };
    link: null | { created_at: string; expires_at: string; created_by: string | null };
    /** `expires_at` / `expired`：臨時密碼的期限（舊後端沒有）。/ The temporary password's end (absent on an older backend). */
    pending: { password: boolean; factor: boolean; expires_at?: string | null; expired?: boolean };
    /** 現在能用哪些方式登入（舊後端沒有）。/ The ways in (absent on an older backend). */
    ways_in?: WaysIn;
}

/** `POST /api/user/users/{id}/password-link` 的回應（201）。/ The 201 answer of creating a link. */
export interface IssuedLink {
    token: string;
    path: string;
    url: string | null;
    expires_at: string;
    signed_out: number;
}

/** 連結有效期的選項（秒）；預設 3 天，同後端。/ Link lifetime presets in seconds; 3 days by default, as the backend. */
export const LINK_PRESETS: { seconds: number; key: TranslationKey }[] = [
    { seconds: 3600, key: "password.link.preset1h" },
    { seconds: 86400, key: "password.link.preset24h" },
    { seconds: 259200, key: "password.link.preset3d" },
    { seconds: 604800, key: "password.link.preset7d" },
];
export const DEFAULT_LINK_SECONDS = 259200;

/** 臨時密碼能用幾天（後端 `api::passwords::TEMPORARY_PASSWORD_DAYS`；測試會去對）。/ Days a temporary password works (the backend's constant; a test compares them). */
export const TEMPORARY_PASSWORD_DAYS = 7;

/**
 * 臨時密碼現在的情形（純函式）：沒有 / 還能用 / 過期了。過期的要管理員再設一組或發連結，視窗與說明圖用不同的字。
 * Where a temporary password stands (pure): none, still good, or run out. An expired one needs another from an
 * administrator, or a link; the window and the explainer word it differently.
 */
export function temporaryState(pending: UserPasswordState["pending"]): "none" | "live" | "expired" {
    if (!pending.password) return "none";
    return pending.expired ? "expired" : "live";
}

/**
 * 設臨時密碼會發生的事，照說的順序（字典鍵；純函式）。要不要重設兩步驟，看現在有沒有，也看上一次移除之後還欠著沒有：
 * 後端不會因為再設一組密碼就免了（`db::passwords` `set_pending_on`）。
 * What setting a temporary password does, in the order it is said (dictionary keys; pure). Whether two-step sign-in has
 * to be set up again goes by having it now, and by still owing it from the last time it was removed: the backend doesn't
 * waive that because another password is set (`db::passwords` `set_pending_on`).
 */
export function temporaryHappens(state: Pick<UserPasswordState, "second_factor" | "pending" | "link">): TranslationKey[] {
    const again = state.second_factor || state.pending.factor;
    const happens: (TranslationKey | false)[] = [
        state.second_factor && "password.temp.whatFactors",
        "password.temp.whatSignedOut",
        !!state.link && "password.temp.whatLink",
        again ? "password.temp.whatNextBoth" : "password.temp.whatNext",
        "password.temp.whatExpires",
        again ? "password.temp.whatTokensBoth" : "password.temp.whatTokens",
    ];
    return happens.filter((key): key is TranslationKey => !!key);
}

/**
 * 還沒用掉的重設連結現在的情形（純函式）：沒有 / 能用 / 等著。提供者關著時發的連結，提供者又開了就先不能用，再關掉又能用：
 * 所以它一直看得到，也作廢得了。
 * Where an unused reset link stands (pure): none, usable, or waiting. One sent while the provider was off can't be used
 * once that provider is on again, and works again when it is off: so it stays in sight, and can be cancelled.
 */
export function linkStanding(state: Pick<UserPasswordState, "link" | "managed_by">): "none" | "live" | "waits" {
    if (!state.link) return "none";
    return state.managed_by ? "waits" : "live";
}

/** 給人的完整網址：後端知道 PUBLIC_URL 就用它，否則用這個瀏覽器的網址。/ The full URL: PUBLIC_URL when known, else this origin. */
export function linkUrl(link: Pick<IssuedLink, "url" | "path">, origin: string): string {
    return link.url ?? `${origin.replace(/\/+$/, "")}${link.path}`;
}

/** 連結網址 `#` 後面的秘密（`/account-setup#<token>`）。/ The secret after `#` in a link URL. */
export function tokenFromHash(hash: string): string {
    const raw = hash.startsWith("#") ? hash.slice(1) : hash;
    try {
        return decodeURIComponent(raw).trim();
    } catch {
        return raw.trim();
    }
}

// ---------------------------------------------------------------- the explainer's lanes

export type ResetNow = "idle" | "link" | "password" | "factor";

export interface ResetLanes {
    /** 這個人現在卡在哪一條路的哪一步。/ Where this person stands right now. */
    now: ResetNow;
    /** 重設連結：你 ─ 連結 ─ 對方設密碼 ─ 對方登入。/ Link: you ─ link ─ they set a password ─ they sign in. */
    link: SpotState[];
    /** 臨時密碼：你 ─ 臨時密碼（兩步驟移除、登出）─ 對方登入 ─ 換成自己的（密碼，再設兩步驟）。跟連結那條一樣四站，兩條並排對得齊。
     *  Temporary: you ─ temporary password (two-step removed, signed out) ─ they sign in ─ their own (password, then
     *  two-step). Four stops like the link lane, so the two line up side by side. */
    temporary: SpotState[];
}

/** 前 `done` 站通了、第 `done` 站進行中、之後待命。/ The first `done` stops ok, the next one active, the rest waiting. */
function progress(length: number, done: number): SpotState[] {
    return Array.from({ length }, (_, i) => (i < done ? "ok" : i === done ? "active" : "waiting"));
}

/**
 * 說明圖兩條路的狀態，跟著這個人現在的情形走：有一條還有效的連結 → 連結那條停在「對方設密碼」；臨時密碼還沒換、或
 * 換了但兩步驟還沒設 → 停在最後一站「換成自己的」。什麼都沒有（或不知道）= 兩條都只是說明（全通）。
 * The explainer's lane states for this person right now: a live link stops the link lane at "they set a password";
 * a temporary password not yet replaced, or replaced without two-step yet, stops the temporary lane at its last
 * stop, "their own". Nothing pending (or unknown) = both lanes just explain (all ok).
 */
export function resetLanes(state: Pick<UserPasswordState, "link" | "pending"> | null): ResetLanes {
    const explain = { link: progress(4, 4), temporary: progress(4, 4) };
    if (!state) return { now: "idle", ...explain };
    // 換密碼與重設兩步驟是同一站（「換成自己的」）；上面那行字說現在是哪一半。/ Both halves are the last stop; the line on top says which.
    if (state.pending.password) return { now: "password", link: explain.link, temporary: progress(4, 3) };
    if (state.pending.factor) return { now: "factor", link: explain.link, temporary: progress(4, 3) };
    if (state.link) return { now: "link", link: progress(4, 2), temporary: explain.temporary };
    return { now: "idle", ...explain };
}

// ---------------------------------------------------------------- errors

export interface PasswordErrorBody {
    error?: string;
    detail?: string;
    code?: string;
    rule?: string;
    min?: number;
    max?: number;
    kind?: string;
    provider?: string;
    retry_after?: number;
    [field: string]: unknown;
}

type T = (key: TranslationKey, vars?: Record<string, string | number>) => string;

const CODE_KEYS: Record<string, TranslationKey> = {
    wrong_password: "password.err.wrongPassword",
    recent_sign_in_required: "password.err.recentSignIn",
    link_invalid: "password.setup.invalidBody",
    link_expired: "password.setup.expiredBody",
    link_used: "password.setup.usedBody",
    self: "password.err.self",
    bad_expiry: "password.err.badExpiry",
    // 被問「確認是你」、而人取消了：建帳號時順便加進群組，群組又分到要先確認的通道。
    // Asked to confirm it's you, and cancelled: the new account joins a group a tunnel that asks first is shared with.
    step_up_required: "stepUp.notConfirmed",
};

/** `password_managed_elsewhere` 的說明（單一登入 / SCIM，帶身分提供者名稱）。/ The managed-elsewhere note, naming the provider. */
export function managedNote(t: T, managed: { kind?: string; provider?: string }): string {
    const provider = managed.provider || "?";
    return managed.kind === "scim" ? t("password.managed.scim", { provider }) : t("password.managed.sso", { provider });
}

/**
 * 錯誤 → 給人看的一句話：已知 code 用字典（規則帶上下限、429 帶分鐘），欄位錯誤用第一個訊息，否則後端的文字或 fallback。
 * An error → one sentence: known codes use the dictionary (rules with their limits, 429 with minutes), field errors
 * their first message, else the server's text or the fallback.
 */
export function passwordErrorMessage(t: T, status: number, body: unknown, fallback: string): string {
    const b = (body ?? {}) as PasswordErrorBody;
    if (status === 429 || b.code === "too_many_attempts") {
        const minutes = Math.max(1, Math.ceil((typeof b.retry_after === "number" ? b.retry_after : 60) / 60));
        return t("login.tooManyAttempts", { minutes });
    }
    if (b.code === "password_rule" && b.rule && b.rule in PASSWORD_PROBLEM_KEY) {
        const rule = b.rule as PasswordProblem;
        const n = rule === "too_long" ? b.max ?? MAX_PASSWORD_LENGTH : b.min ?? MIN_PASSWORD_LENGTH;
        return t(PASSWORD_PROBLEM_KEY[rule], { n });
    }
    if (b.code === "password_managed_elsewhere") return managedNote(t, b);
    if (b.code && CODE_KEYS[b.code]) return t(CODE_KEYS[b.code], { minutes: 15 });
    if (typeof b.error === "string" && b.error) return b.error;
    if (typeof b.detail === "string" && b.detail) return b.detail;
    // `{new_password: ["…"]}` 這類欄位錯誤。/ Field errors such as `{new_password: ["…"]}`.
    for (const v of Object.values(b)) {
        if (Array.isArray(v) && typeof v[0] === "string") return v[0];
    }
    return fallback;
}
