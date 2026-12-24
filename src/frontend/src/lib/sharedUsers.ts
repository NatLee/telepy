/**
 * 分享對話框「人員」清單（分享給群組後可能有上百人）：搜尋 + 「全部 / 直接分享 / 經由群組」分類（附數量），之後才分頁。
 * 純函式；數量依搜尋算。
 * The share dialog's people list (a group share can bring in hundreds): search plus "all / shared directly / through a
 * group" buckets with counts, paged afterwards. Pure; the counts follow the search.
 */

export type SharedBucket = "all" | "direct" | "group";

export interface SharedUserLike {
    username: string;
    permission_type?: string;
    allowed_target_usernames?: { username?: string }[];
    via_group?: { name: string } | null;
}

/** 名單上的一列能做什麼。/ What can be done with a row of the list. */
export interface SharedUserActions {
    /** 這一列是你自己。/ The row is you. */
    mine: boolean;
    /** 改權限、帳號、期限。/ Change the permission, the accounts, the end. */
    edit: boolean;
    /** 把群組給的改成對方自己的。/ Turn what a group gives into a share of their own. */
    makeOwn: boolean;
    /** 取消分享。/ Stop sharing. */
    stop: boolean;
}

/**
 * 群組給的到群組分頁改，或改成對方自己的；功能關著（`locked`）時只能收回。自己那一列只能看：「管理」把自己改掉，下一步就
 * 改不回來了，要放手就離開通道，那裡會先說之後會怎樣。
 * What a group gives is changed on the Groups tab, or made their own; with the feature off (`locked`) only taking away is
 * left. Your own row is only to look at: an ADMIN who changes it can't change it back, and to give your access up you leave
 * the tunnel, which says first what happens then.
 */
export function sharedUserActions(row: { id: number; via_group?: unknown }, by: { me?: number; readOnly?: boolean; locked?: boolean }): SharedUserActions {
    const mine = row.id === by.me;
    const may = !mine && !by.readOnly;
    const viaGroup = !!row.via_group;
    return { mine, edit: may && !by.locked && !viaGroup, makeOwn: may && !by.locked && viaGroup, stop: may && !viaGroup };
}

/** 這麼多人以上才有搜尋與分類。/ Search and buckets from this many people on. */
export const SHARED_CONTROLS_FROM = 7;

export function sharedUsersView<T extends SharedUserLike>(rows: T[], query: string, bucket: SharedBucket): { shown: T[]; counts: Record<SharedBucket, number> } {
    const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const fields = (r: T) => [r.username, r.permission_type, r.via_group?.name, ...(r.allowed_target_usernames ?? []).map((a) => a.username)];
    const match = rows.filter((r) => terms.every((term) => fields(r).some((f) => f != null && f.toLowerCase().includes(term))));
    const viaGroup = (r: T) => !!r.via_group;
    const counts = { all: match.length, direct: match.filter((r) => !viaGroup(r)).length, group: match.filter(viaGroup).length };
    const shown = bucket === "direct" ? match.filter((r) => !viaGroup(r)) : bucket === "group" ? match.filter(viaGroup) : match;
    return { shown, counts };
}
