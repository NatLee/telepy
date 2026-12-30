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
 * 群組給的到群組分頁改，或改成對方自己的。分享被關掉的人（`lessOnly`）照樣改得了，只是都只能變少（`shareLevels.ts`）；改成對方自己的
 * 是新的一筆，就不行。自己那一列只能看：「管理」把自己改掉，下一步就改不回來了，要放手就離開通道，那裡會先說之後會怎樣。
 * What a group gives is changed on the Groups tab, or made their own. Somebody with sharing turned off (`lessOnly`) can still
 * change a share, only everything can but get smaller (`shareLevels.ts`); making it their own is a new share, which they can't.
 * Your own row is only to look at: an ADMIN who changes it can't change it back, and to give your access up you leave the
 * tunnel, which says first what happens then.
 */
export function sharedUserActions(row: { id: number; via_group?: unknown }, by: { me?: number; readOnly?: boolean; lessOnly?: boolean }): SharedUserActions {
    const mine = row.id === by.me;
    const may = !mine && !by.readOnly;
    const viaGroup = !!row.via_group;
    return { mine, edit: may && !viaGroup, makeOwn: may && !by.lessOnly && viaGroup, stop: may && !viaGroup };
}

/**
 * 你自己的存取是哪一筆群組分享給的（null = 不是群組給的）。那一筆跟自己那一列一樣只能看：把它改小或收回，自己就管不了這條
 * 通道，也改不回來。
 * The group share your own access comes from (null = not from a group). Like your own row it is only to look at: lower or stop
 * it and you no longer manage the tunnel, nor can you change it back.
 */
export function ownGroupShare(rows: { id: number; via_group?: { group_share_id: number } | null }[], me?: number): number | null {
    return rows.find((row) => row.id === me)?.via_group?.group_share_id ?? null;
}

/** 只經由群組拿到的通道：是哪個群組。/ A tunnel held only through a group: which one. */
export interface ThroughGroup {
    name: string;
    /** 別人建立的群組可以自己退出；管理員維護的不行（null）。/ A group somebody made can be left by oneself; one admins keep can't (null). */
    leave: { groupId: number; owner: string } | null;
}

/** null = 自己的分享、或自己就是擁有者。/ null = a share of your own, or you are the owner. */
export function throughGroup(tunnel: { is_owner: boolean; share_group?: string | null; share_group_id?: number | null; share_group_owner?: string | null }): ThroughGroup | null {
    const { share_group: name, share_group_id: groupId, share_group_owner: owner } = tunnel;
    if (tunnel.is_owner || !name) return null;
    return { name, leave: owner && groupId != null ? { groupId, owner } : null };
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
