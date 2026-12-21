/**
 * 用代碼登入 CLI（RFC 8628 device flow，`/oauth/device`）的純函式：輸入的代碼怎麼整理與顯示、錯誤碼對應哪句話、
 * 送出決定的內容。代碼是伺服器給的 8 個子音字母（`BCDFGHJKLMNPQRSTVWXZ`，沒有母音、不會拼出字），顯示成 `XXXX-XXXX`；
 * 輸入時大小寫、空白與連字號都不算，全形字母（日文輸入法）也照收。
 * Pure helpers for signing in the CLI with a code (RFC 8628 device flow, `/oauth/device`): how a typed code is
 * cleaned up and shown, which sentence an error code gets, and what a decision sends. The code is 8 consonants from
 * `BCDFGHJKLMNPQRSTVWXZ` (no vowels, so it never spells a word), shown as `XXXX-XXXX`; case, spaces and dashes don't
 * count when typing, and full-width letters (a Japanese input method) are accepted too.
 */
import type { TranslationKey } from "@/locales/en";

export const USER_CODE_ALPHABET = "BCDFGHJKLMNPQRSTVWXZ";
export const USER_CODE_LENGTH = 8;
/** 顯示時在第幾個字後面加連字號。/ Where the dash goes when shown. */
const GROUP = 4;

/** 空白與各種連字號（不算在代碼裡）。/ Spaces and every kind of dash (not part of the code). */
const IGNORED = /[\s\p{Pd}]/gu;

/**
 * 打進來的字 → 代碼的字元：全形轉半形、轉大寫、去掉空白與連字號，最多 8 個。不認得的字元留著（讓人看到打錯了），
 * 由 `codeProblem` 說明。
 * Typed text → the code's characters: full-width to ASCII, upper case, spaces and dashes dropped, at most 8. Unknown
 * characters stay (so the person sees the typo); `codeProblem` explains them.
 */
export function codeChars(raw: string): string {
    return [...raw.normalize("NFKC").toUpperCase().replace(IGNORED, "")].slice(0, USER_CODE_LENGTH).join("");
}

/** 代碼的字元 → 顯示的樣子 `XXXX-XXXX`（還沒打完就只到打到的地方）。/ The characters → `XXXX-XXXX` (as far as typed). */
export function formatCode(chars: string): string {
    return chars.length > GROUP ? `${chars.slice(0, GROUP)}-${chars.slice(GROUP)}` : chars;
}

/**
 * 輸入框改了之後：新的顯示值，以及游標該在哪（游標前有幾個代碼字元，就放在格式化後同一個字元後面），在中間改字時
 * 游標不會跳到最後。
 * After an edit in the input: the new shown value and where the caret goes (after the same number of code characters
 * as before it), so editing in the middle doesn't throw the caret to the end.
 */
export function typedCode(raw: string, caret: number): { value: string; caret: number } {
    const value = formatCode(codeChars(raw));
    const before = codeChars(raw.slice(0, Math.max(0, caret))).length;
    return { value, caret: Math.min(value.length, before + (before > GROUP ? 1 : 0)) };
}

export type CodeProblem = "empty" | "short" | "letters";

/**
 * 代碼還不能送出的原因：空的、還不夠 8 個、有不是代碼會用的字母（先說這個，打到一半就提醒）；null = 可以送出。
 * Why the code can't be sent yet: empty, fewer than 8, or a character the codes never use (said first, so it shows
 * while typing); null = ready.
 */
export function codeProblem(chars: string): CodeProblem | null {
    if ([...chars].some((c) => !USER_CODE_ALPHABET.includes(c))) return "letters";
    if (chars.length === 0) return "empty";
    if (chars.length < USER_CODE_LENGTH) return "short";
    return null;
}

/** 查代碼的回應（`POST /api/oauth/device/lookup`）。/ The code lookup's answer. */
export interface DeviceRequest {
    request_id: string;
    user_code: string;
    client: { client_id: string; client_name: string; client_uri?: string | null; logo_uri?: string | null };
    /** 電腦名稱是對方自己報的，伺服器沒辦法確認。/ The host is self-declared; the server cannot check it. */
    cli: { host: string; signed_in: number; limit: number } | null;
    scopes: { name: string; description: string; opt_in?: boolean }[];
    tunnels: { id: number; name: string; permission: string | null }[];
    user: { id: number; username: string };
    reauth?: { required: boolean; methods: ("passkey" | "totp" | "recovery_code")[] };
    device: {
        requested_at: string;
        expires_at: string;
        from: DevicePlace;
        you: DevicePlace;
        /** true = 完全同一個 IP；false = 不同；null = 有一邊不知道（什麼都不說）。/ true = the very same IP; false = different; null = one side unknown (say nothing). */
        same_address: boolean | null;
    };
}

export interface DevicePlace {
    ip: string | null;
    place: string | null;
}

/** 核可時送出的選擇（`decisionChoices` 的結果）。/ The choices an approval sends (what `decisionChoices` returns). */
export interface DeviceChoices {
    scopes: string[];
    opt_in: string[];
    tunnel_ids: number[] | null;
}

/**
 * `POST /api/oauth/device/decide` 的內容：拒絕只帶是哪個請求；核可再帶選擇。
 * The body of `POST /api/oauth/device/decide`: a denial names only the request; an approval adds the choices.
 */
export function deviceDecisionBody(req: Pick<DeviceRequest, "request_id" | "user_code">, approve: boolean, choices: DeviceChoices | null): Record<string, unknown> {
    const base = { request_id: req.request_id, user_code: req.user_code, approve };
    return approve && choices ? { ...base, ...choices } : base;
}

/** 伺服器的錯誤碼 → 這頁的說法。/ The server's error code → this page's sentence. */
const ERROR_KEYS: Record<string, TranslationKey> = {
    invalid_code: "oauth.device.invalidCode",
    too_many_attempts: "oauth.device.tooManyAttempts",
    slow_down: "oauth.device.tooManyAttempts",
    unauthorized_client: "oauth.device.turnedOff",
    temporarily_unavailable: "oauth.device.unavailable",
    invalid_scope: "oauth.needOneScope",
};

/** 伺服器的錯誤回應（OAuth 的 `{error, error_description}`，或功能權限的 `{error: 說明, code}`）。/ A server error body. */
export interface DeviceErrorBody {
    error?: string;
    error_description?: string;
    code?: string;
}

/**
 * 錯誤回應 → 這頁的翻譯（null = 沒有對應，才退回伺服器的英文說明）。管理員替這個帳號關掉「連接應用程式」時，
 * 功能權限的 403 把說明放在 `error`、代碼放在 `code`（`features::disabled_error`），所以先看 `code`。
 * `invalid_request` 有兩種：沒選通道，或選的通道已經不在了（`Unknown tunnel: …`）。
 * An error body → this page's translation (null = none, the server's English text is the last resort). The feature
 * gate's 403 puts its message in `error` and the code in `code` (`features::disabled_error`), so `code` comes first.
 * `invalid_request` is either no tunnel picked or a picked tunnel that is gone (`Unknown tunnel: …`).
 */
export function deviceErrorKey(body: DeviceErrorBody | null | undefined): TranslationKey | null {
    if (!body) return null;
    if (body.code === "feature_disabled") return "oauth.device.featureOff";
    const error = body.error ?? "";
    if (error === "invalid_request") return /^unknown tunnel/i.test(body.error_description ?? "") ? "oauth.device.tunnelGone" : "oauth.needOneTunnel";
    return Object.hasOwn(ERROR_KEYS, error) ? ERROR_KEYS[error] : null;
}
