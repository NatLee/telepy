/**
 * 管理員建立帳號（「使用者」頁的「新增使用者」）的純函式：帳號名稱與 email 的規則（後端 `oidc::clean_username` /
 * `users::clean_email` 的同一份）、Google 邀請能不能成立（網域清單、同一個地址已經有人在等）、送出的 body、
 * `POST /api/user/users` 的錯誤 → 欄位底下的字、以及成功後顯示哪一種結果。`createUser.test.ts` 有測試。
 * Pure helpers for an administrator creating an account (the Users page's "New user"): the account name and email
 * rules (the same as the backend's `oidc::clean_username` / `users::clean_email`), whether a Google invite can work
 * (the domain list, another account already waiting for the address), the request body, the errors of
 * `POST /api/user/users` → text under each field, and which result to show afterwards.
 */
import type { TranslationKey } from "../locales/en.ts";
import { checkAddress } from "./registerDomains.ts";
import type { IssuedLink } from "./passwordReset.ts";
import { passwordErrorMessage } from "./passwordReset.ts";
import { passwordProblem, trimLikeRust, type PasswordProblem } from "./passwordRules.ts";

/** 第一次怎麼登入。/ How the account signs in the first time. */
export type FirstSignIn = "link" | "google" | "temporary";
export const FIRST_SIGN_INS: FirstSignIn[] = ["link", "google", "temporary"];

/** 清單上「還在等第一次登入」。/ The list's "still waiting for the first sign-in". */
export type SignInPending = { kind: "google"; email: string } | { kind: "link" } | null;

/** 帳號名稱最多幾個字元（同後端）。/ Most characters in an account name (as the backend). */
export const USERNAME_MAX = 150;

export type UsernameProblem = "empty" | "space" | "chars" | "dash" | "too_long" | "taken";

// 韓文填充字算是字母，畫出來卻是一塊空白：後端不收（`util::plain_letter`）。
// The Hangul fillers are letters that draw a blank: the backend refuses them (`util::plain_letter`).
const BLANK = /^[\u115F\u1160\u3164\uFFA0]$/u;
const NAME_CHAR = /^(?![\u115F\u1160\u3164\uFFA0])[\p{Alphabetic}\p{N}.@+\-_]$/u;
const SPACE = /\p{White_Space}/u;

/** 名稱裡不能用的字（空白另外說；不重複，照出現順序）。/ Refused characters (whitespace aside), distinct, in order. */
export function badUsernameChars(name: string): string[] {
    const out: string[] = [];
    for (const c of Array.from(trimLikeRust(name))) {
        // 畫成空白的字寫成它的編號，不然訊息裡什麼都看不到。/ One that draws a blank is named by its number, or the message would show nothing.
        const shown = BLANK.test(c) ? `U+${c.codePointAt(0)?.toString(16).toUpperCase()}` : c;
        if (!NAME_CHAR.test(c) && !SPACE.test(c) && !out.includes(shown)) out.push(shown);
    }
    return out;
}

/**
 * 名稱哪裡不行；`null` = 可以用。後端把名稱丟進 `clean_username`，結果必須一字不差：字母（任何語言）、數字、`. @ + - _`，
 * 前後不能是 `-`（會被削掉），最多 150 個字元；再來不能跟現有帳號同名（大小寫不同算不同名）。
 * What is wrong with a name, `null` = fine. The backend runs it through `clean_username` and the result must be
 * unchanged: letters (any script), digits, `. @ + - _`, no `-` at either end (it would be trimmed), at most 150
 * characters; then no existing account may have exactly that name (case matters).
 */
export function usernameProblem(raw: string, taken: ReadonlySet<string>): UsernameProblem | null {
    const name = trimLikeRust(raw);
    if (!name) return "empty";
    const chars = Array.from(name);
    if (chars.some((c) => SPACE.test(c))) return "space";
    if (chars.some((c) => !NAME_CHAR.test(c))) return "chars";
    if (name.startsWith("-") || name.endsWith("-")) return "dash";
    if (chars.length > USERNAME_MAX) return "too_long";
    if (taken.has(name)) return "taken";
    return null;
}

/** 只把 A–Z 變小寫（SQLite 的 `lower()` 也只動 ASCII）。/ Lower-cases A–Z only (SQLite's `lower()` is ASCII too). */
export function foldEmail(email: string): string {
    return trimLikeRust(email).replace(/[A-Z]/g, (c) => c.toLowerCase());
}

/**
 * 後端收得下的 email（`users::clean_email`）：去掉前後空白，第一個 `@` 兩邊都有字、網域有 `.` 而且不以 `.` 開頭或結尾、
 * 沒有第二個 `@`、沒有空白，最長 254 個位元組（UTF-8）。
 * An email the backend accepts: trimmed, text on both sides of the first `@`, a domain with a `.` that neither starts
 * nor ends with one, no second `@`, no whitespace, at most 254 bytes (UTF-8).
 */
export function cleanEmail(raw: string): string | null {
    const e = trimLikeRust(raw);
    const at = e.indexOf("@");
    if (at < 0) return null;
    const local = e.slice(0, at);
    const domain = e.slice(at + 1);
    const ok =
        new TextEncoder().encode(e).length <= 254 &&
        local.length > 0 &&
        domain.includes(".") &&
        !domain.includes("@") &&
        !SPACE.test(e) &&
        !domain.startsWith(".") &&
        !domain.endsWith(".");
    return ok ? e : null;
}

export type EmailProblem = "required" | "invalid" | "domain" | "waiting";

/** 表單的內容。/ What the form holds. */
export interface CreateUserDraft {
    username: string;
    email: string;
    signIn: FirstSignIn;
    /** 設定連結的有效秒數。/ The setup link's lifetime in seconds. */
    expiresIn: number;
    /** 臨時密碼。/ The temporary password. */
    password: string;
    isSuperuser: boolean;
    roles: number[];
    groups: number[];
}

/** 檢查要的背景資料。/ What the checks need to know. */
export interface DraftContext {
    /** 現有的帳號名稱（完全相同才算重複）。/ Existing account names (an exact match is a duplicate). */
    taken: ReadonlySet<string>;
    /** 其他帳號正在等的 Google 地址（`foldEmail` 過）。/ Google addresses other accounts wait for (folded). */
    waiting: ReadonlySet<string>;
    /** Google 允許的網域；null = 還不知道（後端照樣會擋）。/ The Google domain list; null = unknown (the server still checks). */
    domains: readonly string[] | null;
    /** 這台伺服器有沒有 Google 登入；null = 還不知道。/ Whether Google sign-in is set up; null = unknown. */
    googleOn: boolean | null;
}

export interface DraftProblems {
    username: UsernameProblem | null;
    email: EmailProblem | null;
    password: PasswordProblem | null;
    /** 選了 Google 但這台伺服器沒有 Google 登入。/ Google chosen but not set up here. */
    googleOff: boolean;
}

/** 所有欄位現在的問題。/ Every field's problem right now. */
export function draftProblems(d: CreateUserDraft, ctx: DraftContext): DraftProblems {
    const email = trimLikeRust(d.email);
    let emailProblem: EmailProblem | null = null;
    if (!email) emailProblem = d.signIn === "google" ? "required" : null;
    else if (!cleanEmail(email)) emailProblem = "invalid";
    else if (d.signIn === "google") {
        if (ctx.domains && checkAddress(email, ctx.domains).kind === "blocked") emailProblem = "domain";
        else if (ctx.waiting.has(foldEmail(email))) emailProblem = "waiting";
    }
    return {
        username: usernameProblem(d.username, ctx.taken),
        email: emailProblem,
        password: d.signIn === "temporary" ? passwordProblem(d.password, trimLikeRust(d.username)) : null,
        googleOff: d.signIn === "google" && ctx.googleOn === false,
    };
}

export function canCreate(p: DraftProblems): boolean {
    return p.username === null && p.email === null && p.password === null && !p.googleOff;
}

/** 送出的 body：只放這個方式用得到的欄位。/ The request body, with only the fields this way uses. */
export function createUserBody(d: CreateUserDraft): Record<string, unknown> {
    const body: Record<string, unknown> = { username: trimLikeRust(d.username), sign_in: d.signIn, is_superuser: d.isSuperuser };
    const email = trimLikeRust(d.email);
    if (email) body.email = email;
    if (d.signIn === "link") body.expires_in = d.expiresIn;
    if (d.signIn === "temporary") body.password = d.password;
    if (d.roles.length > 0) body.roles = [...new Set(d.roles)];
    if (d.groups.length > 0) body.groups = [...new Set(d.groups)];
    return body;
}

/** 其他帳號正在等的 Google 地址。/ The Google addresses other accounts are waiting for. */
export function waitingEmails(users: readonly { sign_in_pending?: SignInPending }[]): Set<string> {
    const out = new Set<string>();
    for (const u of users) if (u.sign_in_pending?.kind === "google") out.add(foldEmail(u.sign_in_pending.email));
    return out;
}

/** email 的網域（給「這個網域不能用 Google 登入」用）。/ The email's domain (for the domain message). */
export function emailDomain(email: string): string {
    const e = trimLikeRust(email);
    return e.slice(e.indexOf("@") + 1).toLowerCase();
}

// ---------------------------------------------------------------- the answer

/** 成功的回應（201）裡這頁要的部分。/ The parts of the 201 answer this page uses. */
export interface CreatedAnswer<U> {
    user: U;
    link?: IssuedLink;
    google?: { email: string };
    temporary?: boolean;
}

export type CreatedView = { kind: "link"; link: IssuedLink } | { kind: "google"; email: string } | { kind: "temporary" };

/** 建好之後顯示哪一種結果；看不懂 = null。/ Which result to show; an answer it can't read = null. */
export function createdView(answer: unknown): CreatedView | null {
    const a = (answer ?? {}) as CreatedAnswer<unknown>;
    if (a.link && typeof a.link.path === "string") return { kind: "link", link: a.link };
    if (a.google && typeof a.google.email === "string") return { kind: "google", email: a.google.email };
    if (a.temporary) return { kind: "temporary" };
    return null;
}

// ---------------------------------------------------------------- errors

type T = (key: TranslationKey, vars?: Record<string, string | number>) => string;

/** 錯誤擺在哪：欄位底下，或對話框最下面。/ Where each error goes: under a field, or at the bottom of the dialog. */
export interface CreateUserErrors {
    username?: string;
    email?: string;
    password?: string;
    roles?: string;
    groups?: string;
    general?: string;
}

export type ErrorField = keyof CreateUserErrors;

/**
 * 後端欄位錯誤的英文句子 → 字典。句子跟 `api/users.rs` 一字不差（`createUser.test.ts` 會去那個檔案找）；
 * 對不上的就照原文顯示。
 * The backend's field messages → dictionary keys. Each pattern matches `api/users.rs` word for word (the test looks
 * them up in that file); anything else shows as sent.
 */
export const FIELD_MESSAGES: { field: ErrorField; source: string; pattern: RegExp; key: TranslationKey }[] = [
    { field: "username", source: "This field is required.", pattern: /^This field is required\.$/, key: "createUser.err.nameRequired" },
    { field: "username", source: "Use letters, digits and . @ + - _ only, at most 150.", pattern: /^Use letters, digits and/, key: "createUser.name.rule" },
    { field: "username", source: "An account with this name already exists.", pattern: /^An account with this name already exists\.$/, key: "createUser.err.taken" },
    { field: "email", source: "Enter a valid email address.", pattern: /^Enter a valid email address\.$/, key: "createUser.err.emailInvalid" },
    { field: "email", source: "Google sign-in needs the person's Google email address.", pattern: /^Google sign-in needs/, key: "createUser.err.emailForGoogle" },
    {
        field: "email",
        source: "can't sign in here. Add the domain under Site settings → Registration & keys first.",
        pattern: /^Google accounts from (\S+) can't sign in here\./,
        key: "createUser.err.domain",
    },
    { field: "email", source: "Another account is already waiting for this Google address.", pattern: /^Another account is already waiting/, key: "createUser.err.waiting" },
    { field: "roles", source: "One of these roles doesn't exist.", pattern: /^One of these roles doesn't exist\.$/, key: "createUser.err.roleGone" },
    { field: "groups", source: "One of these groups doesn't exist.", pattern: /^One of these groups doesn't exist\.$/, key: "createUser.err.groupGone" },
];

function fieldMessage(t: T, field: ErrorField, message: string): string {
    for (const m of FIELD_MESSAGES) {
        if (m.field !== field) continue;
        const hit = m.pattern.exec(message);
        if (hit) return t(m.key, { domain: hit[1] ?? "", n: USERNAME_MAX });
    }
    return message;
}

const FIELDS: ErrorField[] = ["username", "email", "roles", "groups"];

/**
 * `POST /api/user/users` 的錯誤 → 放在哪個欄位的哪句話。密碼規則用 `password.problem.*`；`bad_expiry`、
 * `google_not_configured` 與其他看不懂的放在最下面。
 * An error of `POST /api/user/users` → which field shows which sentence. Password rules use `password.problem.*`;
 * `bad_expiry`, `google_not_configured` and anything else go at the bottom.
 */
export function createUserErrors(t: T, status: number, body: unknown, fallback: string): CreateUserErrors {
    const b = (body ?? {}) as Record<string, unknown>;
    const code = typeof b.code === "string" ? b.code : "";
    if (code === "password_rule") return { password: passwordErrorMessage(t, status, b, fallback) };
    if (code === "google_not_configured") return { general: t("createUser.err.googleOff") };
    if (code === "bad_expiry") return { general: t("password.err.badExpiry") };
    const out: CreateUserErrors = {};
    for (const f of FIELDS) {
        const v = b[f];
        if (Array.isArray(v) && typeof v[0] === "string") out[f] = fieldMessage(t, f, v[0]);
    }
    if (Object.keys(out).length > 0) return out;
    // `sign_in` / `is_superuser` 這類表單不會送錯的欄位，跟其他錯誤一樣放最下面。/ Fields the form can't get wrong go at the bottom.
    return { general: passwordErrorMessage(t, status, b, fallback) };
}
