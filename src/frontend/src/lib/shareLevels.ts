/**
 * 分享的權限：由小到大、叫什麼、還選得到哪些。純函式。
 * The permissions of a share: smallest first, what they are called, which can still be chosen. Pure.
 */
import type { TranslationKey } from "@/locales/en";
import type { SharePermission } from "@/types/accessRequest";

/** 由小到大。/ Smallest first. */
export const LEVELS: readonly SharePermission[] = ["view", "edit", "admin"];

export const LEVEL_LABEL: Record<SharePermission, TranslationKey> = { view: "share.permView", edit: "share.permEdit", admin: "share.permAdmin" };

/** 一筆分享寫著的權限和期限：現在的；暫時的話，之後回到哪個、什麼時候；整份到什麼時候。/ The permission and ends a share has: the one now, with a raise what it goes back to and when, and when all of it ends. */
interface Held {
    permission_type?: string;
    base_permission?: string | null;
    permission_until?: string | null;
    expires_at?: string | null;
}

/**
 * 暫時提高的權限之後回到哪個；undefined = 沒有那一天：不是暫時的，或整份在那之前（或同時）就結束了。
 * What a raise goes back to; undefined = it never does: it is no raise, or all of it ends before that (or at the same moment).
 */
function backTo(row: Held): string | undefined {
    const overFirst = row.permission_until && row.expires_at && Date.parse(row.expires_at) <= Date.parse(row.permission_until);
    return overFirst ? undefined : (row.base_permission ?? undefined);
}

/**
 * 「分享通道」被管理員關掉的人，一筆分享只能改少或拿掉，所以權限只選得到現在的為止。暫時提高的，到之後回去的那一個為止（`backTo`）：提高的時間過了之後，留下來的
 * 不能比原來多。擋的是伺服器（`access_change/rules.rs`），這裡只是不讓人選了才被拒絕；帳號是 `accountsUpTo`，期限是 `shareExpiry.ts` 的 `endsBy`。
 * With "Share tunnels" turned off by an administrator a share can only be made smaller, or go, so the permissions to choose from end at what it is now. For a raise they
 * end at what it goes back to (`backTo`): what is left once the raise is over must not be more than it would have been. It is the server that refuses
 * (`access_change/rules.rs`); this only keeps people from choosing what would be refused. For the accounts there is `accountsUpTo`, for the end `endsBy` in `shareExpiry.ts`.
 */
export function levelsUpTo(row: Held): SharePermission[] {
    const most = LEVELS.indexOf((backTo(row) ?? row.permission_type) as SharePermission);
    return LEVELS.slice(0, Math.max(most, 0) + 1);
}

/**
 * 同樣的人選得到哪些帳號（編號）；undefined = 每一個都可以。到最後都是「管理」的本來就每個帳號都能用，留下哪幾個都不會變多；其他的只能從現在有的拿掉。
 * Which accounts the same people can choose (their ids); undefined = any of them. An ADMIN to the end can use every account already, so whichever are left is never more; for all
 * others the ones held now can only be taken away.
 */
export function accountsUpTo(row?: Held & { allowed_target_usernames?: { id: number }[] }): number[] | undefined {
    const every = row?.permission_type === "admin" && !backTo(row);
    return every ? undefined : (row?.allowed_target_usernames ?? []).map((account) => account.id);
}

/**
 * 勾著的帳號裡還留得住的；`held` = `accountsUpTo`。視窗開著的時候被別人拿掉的那一個，再送就是重新給，伺服器會因為它整個不收：所以不送，也不畫成勾著。
 * Of the ticked accounts, those that can still be kept; `held` = `accountsUpTo`. One that somebody else took away while the dialog is open would be given anew by sending it, and
 * the server refuses the whole change for that: so it isn't sent, and isn't drawn as ticked.
 */
export function stillHeld(ticked: number[], held?: number[]): number[] {
    return held ? ticked.filter((id) => held.includes(id)) : ticked;
}
