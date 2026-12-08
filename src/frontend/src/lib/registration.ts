/**
 * 自己註冊（`/register`）與管理員的核准清單的純函式：註冊的三種狀態（關閉 / 要核准 / 開放）跟網站設定兩個欄位的對應、
 * 註冊表單的檢查與送出的 body、`POST /api/auth/register` 的回應 → 結果或欄位底下的字、`GET /api/user/registrations`
 * 的解析，以及被拒絕的申請還留幾天。規則跟後端 `api::auth::register` / `api/registrations.rs` 同一套；
 * `registration.test.ts` 有測試（也會去後端原始碼找對應的錯誤句子）。
 * Pure helpers for self-registration (`/register`) and the administrators' approval queue: the three registration
 * modes (closed / approval / open) and the two site settings behind them, the sign-up form's checks and request
 * body, the answer of `POST /api/auth/register` → a result or text under a field, parsing
 * `GET /api/user/registrations`, and how long a declined request stays. The rules are the backend's
 * (`api::auth::register`, `api/registrations.rs`); tested in `registration.test.ts`, which also looks the server's
 * error sentences up in its source.
 */
import type { TranslationKey } from "../locales/en.ts";
import { USERNAME_MAX, cleanEmail, usernameProblem, type UsernameProblem } from "./createUser.ts";
import { passwordErrorMessage } from "./passwordReset.ts";
import { passwordProblem, trimLikeRust, type PasswordProblem } from "./passwordRules.ts";

// ---------------------------------------------------------------- the mode

/** 註冊的三種狀態（公開的 `GET /api/auth/sign-in-page` 的 `registration`）。/ The three registration modes. */
export type RegistrationMode = "closed" | "approval" | "open";
export const REGISTRATION_MODES: readonly RegistrationMode[] = ["closed", "approval", "open"];

/** 看不懂 = null（舊後端沒有這個欄位）。/ Anything else = null (an older backend has no such field). */
export function parseRegistrationMode(v: unknown): RegistrationMode | null {
    return v === "closed" || v === "approval" || v === "open" ? v : null;
}

/** 登入頁要不要放「建立帳號」。/ Whether the sign-in page offers "Create an account". */
export const offersSignUp = (mode: RegistrationMode | null | undefined): boolean => mode === "approval" || mode === "open";

/**
 * 網站設定的兩個欄位 → 三種狀態（跟後端 `registration_mode` 一樣，只是不管「還沒有任何帳號」那個例外）。
 * The two site settings → the mode (as the backend's `registration_mode`, minus the no-accounts-yet exception).
 */
export function modeFromSettings(values: Record<string, unknown>): RegistrationMode {
    if (values.allow_registration === false) return "closed";
    return values.registration_approval === true ? "approval" : "open";
}

/**
 * 三選一 → 要存的兩個欄位（一起送）。關閉時把「要核准」也打開：之後不管從哪裡把註冊打開，預設都是要核准，
 * 除非管理員明白選了「開放」。
 * A choice → the two settings, sent together. Closing also turns approval on, so registration switched on later from
 * anywhere starts with approval unless an administrator explicitly picks Open.
 */
export function settingsForMode(mode: RegistrationMode): { allow_registration: boolean; registration_approval: boolean } {
    return { allow_registration: mode !== "closed", registration_approval: mode !== "open" };
}

// ---------------------------------------------------------------- the sign-up form

/** 「為什麼需要帳號」與拒絕理由最多幾個字（後端 `NOTE_MAX_CHARS` / `REASON_MAX_CHARS`）。/ The note's and the reason's limit. */
export const NOTE_MAX = 300;

/** 字數照後端算（Unicode 碼位）。/ Characters, counted like the backend (code points). */
export const noteLength = (s: string): number => [...s].length;

/** 超過上限的部分剪掉（打字或貼上時）。/ Cut what goes past the limit (typing or pasting). */
export const clipNote = (s: string): string => (noteLength(s) > NOTE_MAX ? [...s].slice(0, NOTE_MAX).join("") : s);

export interface SignUpDraft {
    username: string;
    password: string;
    confirm: string;
    email: string;
    note: string;
}

export interface SignUpProblems {
    username: UsernameProblem | null;
    email: "invalid" | null;
    password: PasswordProblem | null;
    /** 確認欄有字而且對不上。/ The confirmation has text and doesn't match. */
    mismatch: boolean;
}

const NO_NAMES: ReadonlySet<string> = new Set();

/** 每個欄位現在的問題（名稱有沒有被用走只有伺服器知道）。/ Each field's problem now (only the server knows taken names). */
export function signUpProblems(d: SignUpDraft): SignUpProblems {
    const email = trimLikeRust(d.email);
    return {
        username: usernameProblem(d.username, NO_NAMES),
        email: email && !cleanEmail(email) ? "invalid" : null,
        password: passwordProblem(d.password, trimLikeRust(d.username)),
        mismatch: d.confirm.length > 0 && d.confirm !== d.password,
    };
}

export function canSignUp(d: SignUpDraft, p: SignUpProblems = signUpProblems(d)): boolean {
    return p.username === null && p.email === null && p.password === null && d.confirm === d.password;
}

/** 送出的 body：空的 email / 說明不送。/ The request body; an empty email or note is left out. */
export function signUpBody(d: SignUpDraft): { username: string; password: string; email?: string; note?: string } {
    const body: { username: string; password: string; email?: string; note?: string } = { username: trimLikeRust(d.username), password: d.password };
    const email = trimLikeRust(d.email);
    if (email) body.email = email;
    const note = clipNote(trimLikeRust(d.note));
    if (note) body.note = note;
    return body;
}

// ---------------------------------------------------------------- the answer

type T = (key: TranslationKey, vars?: Record<string, string | number>) => string;

export interface SignUpErrors {
    username?: string;
    email?: string;
    password?: string;
    general?: string;
}

/** 送出之後：建好了（可以登入）/ 等管理員核准 / 註冊剛被關掉 / 錯誤。/ After submitting. */
export type SignUpOutcome =
    | { kind: "created"; username: string }
    | { kind: "pending"; username: string }
    | { kind: "closed" }
    | { kind: "failed"; errors: SignUpErrors };

/**
 * 後端的英文句子 → 字典（跟 `api/auth.rs` 一字不差，測試會去找）。對不上的照原文顯示。
 * The backend's sentences → dictionary keys (word for word as in `api/auth.rs`; the test looks them up). Anything
 * else shows as sent.
 */
export const SIGN_UP_MESSAGES: { field: keyof SignUpErrors; source: string; key: TranslationKey }[] = [
    { field: "username", source: "Use letters, digits and . @ + - _ only, at most 150.", key: "createUser.name.rule" },
    { field: "username", source: "This name is taken.", key: "signUp.err.taken" },
    { field: "email", source: "Enter a valid email address.", key: "createUser.err.emailInvalid" },
    { field: "general", source: "The given username must be set", key: "createUser.err.nameRequired" },
];

/** 註冊關閉時後端的那句話（`register` 回 400，沒有 code）。/ What the backend says when registration is closed. */
export const CLOSED_MESSAGE = "Registration is currently disabled.";

function known(t: T, field: keyof SignUpErrors, message: string): string {
    const hit = SIGN_UP_MESSAGES.find((m) => m.field === field && m.source === message);
    return hit ? t(hit.key, { n: USERNAME_MAX }) : message;
}

const minutesOf = (retryAfter: unknown) => Math.max(1, Math.ceil((typeof retryAfter === "number" ? retryAfter : 3600) / 60));

/**
 * `POST /api/auth/register` 的回應 → 結果。201 = 建好了（第一個帳號或註冊開放）；202 `status: pending` = 等核准；
 * 400 沒有 code 的「註冊已關閉」= 換成關閉的畫面；429 `too_many_signups`（還要等幾分鐘）/ `too_many_pending`；
 * 欄位錯誤放到欄位底下，密碼規則放在密碼欄。
 * The answer of `POST /api/auth/register` → an outcome. 201 = created (the first account, or registration is open);
 * 202 `status: pending` = waiting for approval; 400 "registration is closed" = the closed screen; 429
 * `too_many_signups` (minutes to wait) / `too_many_pending`; field errors go under their fields, password rules under
 * the password.
 */
export function signUpOutcome(t: T, status: number, body: unknown, username: string, fallback: string): SignUpOutcome {
    const b = (body ?? {}) as Record<string, unknown>;
    const name = (b.data as { user?: { username?: unknown } } | undefined)?.user?.username;
    const who = typeof name === "string" && name ? name : trimLikeRust(username);
    if (status === 202 || b.status === "pending") return { kind: "pending", username: who };
    if (status >= 200 && status < 300) return { kind: "created", username: who };
    const code = typeof b.code === "string" ? b.code : "";
    if (code === "too_many_signups") return { kind: "failed", errors: { general: t("signUp.err.tooMany", { minutes: minutesOf(b.retry_after) }) } };
    if (code === "too_many_pending") return { kind: "failed", errors: { general: t("signUp.err.queueFull") } };
    if (code === "password_rule") return { kind: "failed", errors: { password: passwordErrorMessage(t, status, b, fallback) } };
    if (status === 400 && b.error === CLOSED_MESSAGE) return { kind: "closed" };
    const errors: SignUpErrors = {};
    for (const f of ["username", "email"] as const) {
        const v = b[f];
        if (Array.isArray(v) && typeof v[0] === "string") errors[f] = known(t, f, v[0]);
    }
    if (Object.keys(errors).length > 0) return { kind: "failed", errors };
    if (typeof b.error === "string" && b.error) return { kind: "failed", errors: { general: known(t, "general", b.error) } };
    if (typeof b.detail === "string" && b.detail) return { kind: "failed", errors: { general: b.detail } };
    return { kind: "failed", errors: { general: fallback } };
}

/** 登入頁帶上帳號名稱（建好之後「去登入」）。/ The sign-in page with the name filled in. */
export const signInHref = (username: string): string => `/login?username=${encodeURIComponent(username)}`;

// ---------------------------------------------------------------- the approval queue

/** `GET /api/user/registrations` 的一筆。/ One entry of the admin list. */
export interface SignUpRequest {
    user_id: number;
    username: string;
    email: string;
    /** password | google */
    method: string;
    note: string;
    ip: string | null;
    requested_at: string;
    /** pending | declined */
    status: string;
    decided_by: string | null;
    decided_at: string | null;
    reason: string;
}

export interface SignUpQueue {
    registrations: SignUpRequest[];
    pending: number;
}

const s = (v: unknown): string => (typeof v === "string" ? v : "");
const sOrNull = (v: unknown): string | null => (typeof v === "string" && v ? v : null);

/** 看不懂 = null。/ Anything unreadable = null. */
export function parseSignUpQueue(raw: unknown): SignUpQueue | null {
    if (!raw || typeof raw !== "object") return null;
    const o = raw as Record<string, unknown>;
    if (!Array.isArray(o.registrations)) return null;
    const registrations = o.registrations
        .filter((r): r is Record<string, unknown> => !!r && typeof r === "object" && typeof (r as Record<string, unknown>).user_id === "number")
        .map((r) => ({
            user_id: r.user_id as number,
            username: s(r.username),
            email: s(r.email),
            method: s(r.method) || "password",
            note: s(r.note),
            ip: sOrNull(r.ip),
            requested_at: s(r.requested_at),
            status: s(r.status) || "pending",
            decided_by: sOrNull(r.decided_by),
            decided_at: sOrNull(r.decided_at),
            reason: s(r.reason),
        }));
    const pending = typeof o.pending === "number" ? o.pending : registrations.filter((r) => r.status === "pending").length;
    return { registrations, pending };
}

/** 等核准的與被拒絕的分開（各自照後端的順序：新的在前）。/ Waiting and declined apart, each newest first as sent. */
export function splitQueue(list: readonly SignUpRequest[]): { pending: SignUpRequest[]; declined: SignUpRequest[] } {
    return { pending: list.filter((r) => r.status === "pending"), declined: list.filter((r) => r.status !== "pending") };
}

/** 每個字都要出現在名稱、email、說明或位址裡。/ Every word must appear in the name, email, note or address. */
export function requestMatches(r: SignUpRequest, query: string): boolean {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length === 0) return true;
    const hay = `${r.username} ${r.email} ${r.note} ${r.ip ?? ""}`.toLowerCase();
    return words.every((w) => hay.includes(w));
}

/** 被拒絕的申請（與帳號）在決定後幾天刪掉（`db::retention::purge_declined`）。/ Days a declined request is kept. */
export const DECLINED_KEEP_DAYS = 7;
const DAY_MS = 86_400_000;

/** 還剩幾天刪掉（無條件進位，最少 0）；日期看不懂 = null。/ Whole days left before deletion (rounded up, ≥ 0). */
export function daysUntilDeleted(decidedAt: string | null, now: number): number | null {
    const at = decidedAt ? Date.parse(decidedAt) : NaN;
    if (Number.isNaN(at)) return null;
    return Math.max(0, Math.ceil((at + DECLINED_KEEP_DAYS * DAY_MS - now) / DAY_MS));
}

/** 核准 / 拒絕之後的錯誤：別人先決定了 = `taken`（重新整理、說一聲）。/ A decision's error; someone else decided first = `taken`. */
export function decisionConflict(status: number, body: unknown): boolean {
    return status === 409 && (body as { code?: unknown } | null)?.code === "not_pending";
}
