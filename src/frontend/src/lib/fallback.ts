/**
 * 一個人在一條通道上能用什麼（權限 + 哪些帳號），寫成一句話；以及伺服器說的「沒有自己的分享的話，群組會給什麼」。
 * 純函式，`fallback.test.ts` 有測試。
 * What someone holds on a tunnel (permission + which accounts) as one phrase, and what the server says a group would
 * give once their own share is gone. Pure, tested.
 */
import type { TranslationKey } from "@/locales/en";
import type { SharePermission } from "./groupShares.ts";

type Translate = (key: TranslationKey, vars?: Record<string, string | number>) => string;

export interface Held {
    /** null = 看不到這條通道。/ null = the tunnel is out of their sight. */
    permission: SharePermission | null;
    /** 「管理」：每一個帳號，之後登記的也算（`accounts` 是空的）。/ ADMIN: every account, later ones too (`accounts` is empty). */
    everyAccount: boolean;
    accounts: string[];
}

/** 從什麼變成什麼。/ From what to what. */
export interface Move {
    before: Held;
    after: Held;
    /** 某一刻起會比原本多。/ More than before from some moment on. */
    more: boolean;
    /** 從什麼時候開始不同；null = 馬上。/ From when it differs; null = at once. */
    from: string | null;
    /** 多出來的到什麼時候為止；沒有 = 一直都有，或不是多（群組的預告不說這個）。/ Until when there is more; none = for good, or it is not more (a group's preview does not tell). */
    until?: string | null;
}

/** 自己的分享結束之後，改照哪個群組、有什麼。/ Which group they go by once their own share ends, and what it gives. */
export interface Fallback extends Held {
    permission: SharePermission;
    group: string;
    groupId: number | null;
    /** 建立這個群組的人；null = 管理員維護的。/ Who made the group; null = admins keep it. */
    owner: string | null;
    expiresAt: string | null;
    /** 反而比現在多。/ More than they have now. */
    more: boolean;
    /** 不是馬上，是從那時候起。/ Not at once, but from then on. */
    from: string | null;
}

const LABEL: Record<SharePermission, TranslationKey> = { view: "share.permView", edit: "share.permEdit", admin: "share.permAdmin" };

const permissionOf = (v: unknown): SharePermission | null => (typeof v === "string" && Object.hasOwn(LABEL, v) ? (v as SharePermission) : null);
const textOf = (v: unknown): string | null => (typeof v === "string" && v !== "" ? v : null);

/** 伺服器的 `{permission_type, every_account, accounts}`。/ The server's `{permission_type, every_account, accounts}`. */
export function parseHeld(raw: unknown): Held {
    const o = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
    const accounts = Array.isArray(o.accounts) ? o.accounts.filter((a): a is string => typeof a === "string") : [];
    return { permission: permissionOf(o.permission_type), everyAccount: o.every_account === true, accounts };
}

/** `without_own` / `now` → 型別；沒有群組給東西（或看不懂）= null。/ → typed; null when no group gives anything (or it is unreadable). */
export function parseFallback(raw: unknown): Fallback | null {
    const o = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
    const held = parseHeld(raw);
    const group = textOf(o.group);
    if (group === null || held.permission === null) return null;
    return {
        ...held,
        permission: held.permission,
        group,
        groupId: typeof o.group_id === "number" ? o.group_id : null,
        owner: textOf(o.owner),
        expiresAt: textOf(o.expires_at),
        more: o.more === true,
        from: textOf(o.from),
    };
}

/**
 * 取消一個人的分享時送的參數：留下哪些通道 token，和「知道照群組的會更多」。後者只有確認窗真的那樣說過才送；打開之後才變成
 * 那樣的話，伺服器會再問一次。
 * What goes with stopping someone's share: which tunnel tokens stay, and "I know the group gives more". The latter only when
 * the dialog said so; had it become so while the dialog was open, the server asks again.
 */
export function unshareQuery(keep: number[], fallback: Fallback | null): string {
    const said = [keep.length > 0 && `keep_machine_tokens=${keep.join(",")}`, fallback?.more && "back_to_group=true"].filter(Boolean);
    return said.length > 0 ? `?${said.join("&")}` : "";
}

/** 分享名單上的一列現在有什麼。/ What a row of the shared list holds now. */
export function heldByRow(row: { permission_type?: string; allowed_target_usernames?: { id: number; username?: string }[] }): Held {
    const permission = permissionOf(row.permission_type) ?? "view";
    const everyAccount = permission === "admin";
    const names = (row.allowed_target_usernames ?? []).map((a) => a.username ?? `#${a.id}`).sort();
    return { permission, everyAccount, accounts: everyAccount ? [] : names };
}

/** 「檢視，不能登入」「編輯，帳號 pi, root」「管理，每一個帳號」。/ "View, no accounts", "View, account pi", "Edit, accounts pi, root", "Admin, every account". */
export function accessText(held: Held, t: Translate): string {
    if (held.permission === null) return t("share.access.none");
    const permission = t(LABEL[held.permission]);
    if (held.everyAccount) return t("share.access.every", { permission });
    if (held.accounts.length === 0) return t("share.access.noLogin", { permission });
    return t(held.accounts.length === 1 ? "share.access.accounts.one" : "share.access.accounts.other", { permission, accounts: held.accounts.join(", ") });
}

/**
 * 名單上的一列到什麼時候就不是這樣了：什麼都沒有的那一刻，或在那之前，好幾個群組裡先到期的那個（`after_end.from`）。
 * Until when a row of the list is so: the moment there is nothing left, or before that the first of several groups to end (`after_end.from`).
 */
export function heldUntil(expiresAt: string | null | undefined, after: Fallback | null): string | null {
    const [end, from] = [expiresAt ?? null, after?.from ?? null];
    if (end === null || from === null) return end ?? from;
    return Date.parse(from) < Date.parse(end) ? from : end;
}

/**
 * 把經由群組的一列改成對方自己的設定時送的：跟名單上寫的一樣，也只到名單上寫的那一刻（[`heldUntil`]）——之後只剩「檢視」的，不能變成一直是「管理」。
 * 核准給對方一陣子的不在裡面：寫進去就變成一直有。
 * What makes a row that comes through groups into settings of their own: as the list shows it, and until the moment the list shows ([`heldUntil`]): where
 * only VIEW is left after that, it must not become ADMIN for good. What was approved for a while is left out: written, it would be for good.
 */
export function ownShareBody(row: {
    id: number;
    permission_type?: string;
    base_permission?: string | null;
    allowed_target_usernames?: { id: number; until?: string | null }[];
    expires_at?: string | null;
    after_end?: unknown;
}): { shared_with_user_id: number; permission_type: string; allowed_target_username_ids: number[]; expires_at?: string } {
    return {
        shared_with_user_id: row.id,
        permission_type: row.base_permission || row.permission_type || "view",
        allowed_target_username_ids: (row.allowed_target_usernames ?? []).filter((a) => !a.until).map((a) => a.id),
        expires_at: heldUntil(row.expires_at, parseFallback(row.after_end)) ?? undefined,
    };
}

/**
 * 那之後照哪個群組、有什麼，寫在期限（`until`，[`heldUntil`]）下面的那一行；不是馬上接著的才說從什麼時候起。
 * The line under an end (`until`, [`heldUntil`]): which group they go by after it, and what they have; from when is said only if it doesn't follow at once.
 */
export function afterEndText(after: Fallback, until: string | null, t: Translate, locale: string): string {
    const text = t("share.backToGroup.afterEnd", { group: after.group, access: accessText(after, t) });
    return after.from === null || after.from === until ? text : `${text} · ${t("share.backToGroup.from", { when: momentText(after.from, locale) })}`;
}

/** 之後的某一刻：「12月31日 18:30」，不是今年才寫年份。/ A moment to come: "Dec 31, 6:30 PM", with the year only when it is not this one. */
export function momentText(iso: string, locale: string, now: number = Date.now()): string {
    const at = new Date(iso);
    if (Number.isNaN(at.getTime())) return iso;
    const year = at.getFullYear() === new Date(now).getFullYear() ? undefined : "numeric";
    return at.toLocaleString(locale, { year, month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}
