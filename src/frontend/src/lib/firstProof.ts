/**
 * 加第一個「以後證明是你」的東西之前怎麼證明是本人：純函式（後端 `api::first_proof`）。帳號還沒有第二因素時，加驗證器 App、
 * passkey 或連結單一登入，都要先打 Telepy 的密碼；沒有密碼、或不想打，就由 Google 或單一登入確認一次是本人，不用登出，之後
 * 15 分鐘內都算數。單一登入要整頁離開再回來，這裡是：回到哪裡、回來時網址說了什麼，還有密碼被退回時說什麼。
 * How somebody proves it's them before the first thing that proves it from then on: the pure part (the backend's
 * `api::first_proof`). An account without a second factor adds an authenticator app, a passkey or a single sign-on link
 * only after its Telepy password; without one, or instead of typing it, Google or single sign-on confirms once that it's
 * them, without signing out, and that counts for 15 minutes. For single sign-on the page leaves and comes back, so here:
 * where to, what the address says then, and what is said about a password that was refused.
 */
import { isSafePath, returnAfterSignIn } from "./oauthFlow.ts";
import { PREFS_PARAM, type PrefsTab } from "./prefsLink.ts";
import { passwordErrorMessage, type PasswordErrorBody } from "./passwordReset.ts";
import type { TranslationKey } from "../locales/en.ts";

/** 提供者確認之後幾分鐘內算數（後端 `api::first_proof::FRESH_SECS`；測試會去對）。/ For how many minutes a provider's confirmation counts (the backend's constant; a test compares them). */
export const FRESH_MINUTES = 15;

/** 設定是從哪裡開始的：偏好設定、登入後的關卡、要先確認是你的通道。/ Where the setup was started: Preferences, the gate after signing in, a tunnel that asks to confirm it's you. */
export type SetupPlace = "preferences" | "gate" | "stepUp";

/** 伺服器不收的網址換成這裡。/ Stands in for an address the server would not take. */
const FALLBACK = "/tunnels";

const addressOf = (path: string) => new URL(path, "http://same-origin.invalid");
const pathOf = (url: URL) => `${url.pathname}${url.search}${url.hash}`;

function withParam(path: string, name: string, value: string): string {
    const url = addressOf(path);
    url.searchParams.set(name, value);
    return pathOf(url);
}

/**
 * 單一登入確認完回到哪裡：偏好設定 = 同一頁再打開「安全性」；要確認的通道 = 同一頁再問一次；關卡 = 同一個網址（代碼核可頁
 * 不帶代碼）。伺服器不收的網址（太長）換成通道清單，設定照樣打開。
 * Where single sign-on sends them back to once it confirmed: Preferences = the same page with Security open; a tunnel that
 * asks to confirm = the same page, asking again; the gate = the same address (the code page without its code). An address the
 * server would not take (too long) becomes the tunnels list, and the setup still opens.
 */
export function backToSetup(place: SetupPlace, here: string): string {
    const at = (path: string) => {
        if (place === "gate") return returnAfterSignIn(path) ?? path;
        return place === "stepUp" ? withParam(path, "stepUp", "1") : withParam(path, PREFS_PARAM, "security" satisfies PrefsTab);
    };
    const back = at(isSafePath(here) ? withoutConfirmation(here) : FALLBACK);
    return isSafePath(back) ? back : at(FALLBACK);
}

/** 單一登入確認的結果：哪一家（代號，沒說 = 空的）、為什麼沒成功（null = 確認了）。/ How a confirmation went: whose (the slug; empty = not said) and why it didn't work (null = confirmed). */
export interface Confirmation {
    by: string;
    error: string | null;
}

/** 後端 `api::oidc::confirm` 寫的參數；測試會去對。/ The parameters the backend's `api::oidc::confirm` writes; a test compares them. */
const CONFIRM_PARAMS = ["confirmed", "confirm_error", "confirm_by"] as const;

/** 回來時網址說的；沒有 = null。純函式。/ What the address says on coming back; nothing = null. Pure. */
export function readConfirmation(here: string): Confirmation | null {
    const q = addressOf(here).searchParams;
    const [confirmed, error, by] = CONFIRM_PARAMS.map((name) => q.get(name) ?? "");
    if (error) return { by: by || confirmed, error };
    return confirmed ? { by: confirmed, error: null } : null;
}

/**
 * 拿掉那幾個參數之後的網址，其他一個字都不動（可能是應用程式的授權請求）；讀過就拿掉，重新整理不會再說一次。純函式。
 * The address without them, everything else untouched (it may be an app's authorization request); taken off once read, so a
 * reload doesn't say it again. Pure.
 */
export function withoutConfirmation(here: string): string {
    const url = addressOf(here);
    const mine = (part: string) => (CONFIRM_PARAMS as readonly string[]).includes(part.split("=", 1)[0]);
    const rest = url.search.slice(1).split("&").filter((part) => part && !mine(part));
    return `${url.pathname}${rest.length ? `?${rest.join("&")}` : ""}${url.hash}`;
}

/**
 * 密碼被退回時，留在密碼那一格說的話（沒送出去也是：打好的密碼不用重打）；null = 這個回答跟密碼無關（成功，或別的錯誤）。
 * What the password field says when the password was refused, or never went out (so it needn't be typed again); null = the
 * answer isn't about it (it worked, or something else went wrong).
 */
export function passwordRefusal(t: (key: TranslationKey, vars?: Record<string, string | number>) => string, status: number, body: unknown): string | null {
    const code = ((body ?? {}) as PasswordErrorBody).code;
    if (status === 0) return t("security.failed");
    if (status === 400 && code === "wrong_password") return t("security.prove.wrongPassword");
    if (code === "too_many_attempts") return passwordErrorMessage(t, status, body, "");
    return null;
}
