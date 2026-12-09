/**
 * 個人金鑰到期的小工具：這個站台能選的效期（30 / 90 / 180 / 365 天、站台上限、自選日期、不到期）、選項轉成要送的
 * `expires_at`，以及卡片上的狀態。純函式，`keyExpiry.test.ts` 有測試。
 * Personal key expiry helpers: the lifetimes this site offers (30 / 90 / 180 / 365 days, the site's limit, a date,
 * never), choice → the `expires_at` to send, and the state shown on a card.
 */
/** 本地日期 `YYYY-MM-DD`。/ A local `YYYY-MM-DD`. */
export function localDate(d: Date): string {
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** 今天加 n 天（本地日期）。/ Today plus n days, as a local date. */
export function addDays(n: number, now: Date = new Date()): string {
    const d = new Date(now);
    d.setDate(d.getDate() + n);
    return localDate(d);
}

/** 一天的毫秒數。/ A day in milliseconds. */
const DAY = 86_400_000;

/**
 * 這個站台對個人金鑰效期的規則（`GET /api/reverse/user/keys/limits`）：`max_days` 0 = 不限，可以不到期。
 * The site's rule for a personal key's lifetime: `max_days` 0 = no limit, and a key may never expire.
 */
export interface KeyLimits {
    max_days: number;
    /** 到期前幾天開始提醒。/ How many days ahead the expiry notice goes out. */
    soon_days?: number;
}

/** 到期前幾天提醒（後端 `webhooks::keys::SOON_DAYS`；讀得到 `soon_days` 就用它）。/ The notice lead time (the backend's `SOON_DAYS`). */
export const KEY_SOON_DAYS = 7;

/** 固定天數的選項。/ The fixed lifetimes. */
const FIXED = ["30", "90", "180", "365"] as const;
/** `max` = 站台的最長效期；`never` = 不到期。/ `max` = the site's longest lifetime; `never` = no expiry. */
export type KeyExpiryChoice = (typeof FIXED)[number] | "max" | "custom" | "never";

/**
 * 這個站台能選的效期：沒有上限 = 四個固定天數、自選日期、不到期；有上限 = 比上限短的固定天數、上限本身（`max`）、
 * 自選日期，沒有「不到期」。等於上限的固定天數也算 `max`：固定天數送的是「那天本地時間結束」，會超過上限幾個小時。
 * The lifetimes this site offers. No limit: the four fixed ones, a date, never. With a limit: the fixed ones shorter
 * than it, the limit itself (`max`) and a date; no "never". A fixed lifetime equal to the limit is `max` too: a fixed
 * one is sent as the end of that local day, hours past the limit.
 */
export function keyExpiryChoices(maxDays: number): KeyExpiryChoice[] {
    if (maxDays <= 0) return [...FIXED, "custom", "never"];
    return [...FIXED.filter((p) => Number(p) < maxDays), "max", "custom"];
}

/**
 * 新金鑰一開始選的：跟沒給日期時伺服器做的一樣——沒有上限就不到期，有上限就用滿。
 * What a new key starts on: what the server does when no date is given — never without a limit, the whole lifetime with one.
 */
export function defaultKeyExpiry(maxDays: number): KeyExpiryChoice {
    return maxDays > 0 ? "max" : "never";
}

/** 自選日期最晚能選哪天（那天結束仍在上限內）；沒有上限 = undefined。/ The last date a custom choice may take (its end still within the limit). */
export function lastKeyDate(maxDays: number, now: Date = new Date()): string | undefined {
    return maxDays > 0 ? addDays(maxDays - 1, now) : undefined;
}

/**
 * 選項 → 送給 API 的 `expires_at`：`null` = 不到期；固定天數與自選日期是「那天本地時間結束」的 ISO 時間（帶時區，伺服器
 * 轉成 UTC）；`max` 是現在加上限（少一分鐘，伺服器只容許幾分鐘誤差）。還不能送 = undefined：日期沒選、不是未來、超過
 * 站台上限，或站台有上限卻選了不到期。
 * Choice → the `expires_at` to send: `null` = never; a fixed lifetime or a date is the end of that local day as ISO;
 * `max` is now plus the limit (less a minute: the server allows only minutes of slack). `undefined` = cannot be sent
 * yet: no date, not in the future, past the site's limit, or "never" where the site has a limit.
 */
export function keyExpiryValue(choice: KeyExpiryChoice, customDate: string, maxDays = 0, now: Date = new Date()): string | null | undefined {
    if (choice === "never") return maxDays > 0 ? undefined : null;
    if (choice === "max") return maxDays > 0 ? new Date(now.getTime() + maxDays * DAY - 60_000).toISOString() : undefined;
    const date = choice === "custom" ? customDate : addDays(Number(choice), now);
    if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) return undefined;
    const [y, m, d] = date.split("-").map(Number);
    const end = new Date(y, m - 1, d, 23, 59, 59);
    if (end.getTime() <= now.getTime()) return undefined;
    if (maxDays > 0 && end.getTime() > now.getTime() + maxDays * DAY) return undefined;
    return end.toISOString();
}

export type ExpiryState = "none" | "ok" | "soon" | "expired";

/** 卡片上的狀態：7 天內到期是 soon。/ The card state; within 7 days is "soon". */
export function expiryState(expiresAt: string | null | undefined, now: number = Date.now()): ExpiryState {
    if (!expiresAt) return "none";
    const at = Date.parse(expiresAt);
    if (Number.isNaN(at)) return "none";
    if (at <= now) return "expired";
    return at - now <= 7 * 86_400_000 ? "soon" : "ok";
}
