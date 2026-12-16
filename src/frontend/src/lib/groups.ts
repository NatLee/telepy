/**
 * 群組的純函式（不依賴 React，`groups.test.ts` 有測試）：名稱檢查、通道列表分段、調整順序、金鑰群組「會到哪裡」
 * （授予 → 通道 → 帳號）與每台裝置的安裝進度。
 * Pure helpers for groups (tested in groups.test.ts): name checks, tunnel list sections, reordering, where a key
 * group reaches (grants → tunnels → accounts) and the install progress on each device.
 */
import type { GroupMeta, KeyGroup, KeyGroupGrant, TunnelGroup } from "../types/groups";

/** 群組名稱最長幾個字（與後端 `db::groups::MAX_NAME_CHARS` 相同）。/ Same as the backend limit. */
export const MAX_GROUP_NAME = 48;
/** 群組說明最長幾個字（與後端 `db::groups::MAX_DESCRIPTION_CHARS` 相同）。/ Same as the backend limit. */
export const MAX_GROUP_DESCRIPTION = 500;
/** 一個金鑰群組最多授予給幾個地方（與後端 `db::groups::MAX_GRANTS` 相同；`groups.test.ts` 對著 Rust 檢查這三個數字）。
 *  How many places one key group can be given to (the backend's `MAX_GRANTS`; groups.test.ts checks these three
 *  numbers against the Rust source). */
export const MAX_KEY_GROUP_GRANTS = 200;

/** 說明：去頭尾空白、CRLF 變 LF（與後端一樣）。/ Trim and turn CRLF into LF, like the backend. */
export function normalizeGroupDescription(raw: string): string {
    return raw.trim().replace(/\r\n/g, "\n");
}

/** 編輯群組時送的 PATCH：名稱、說明、標籤，加上成員清單（`key_ids` 或 `tunnel_ids`）。/ The PATCH an edit sends. */
export type GroupPatch<M extends "key_ids" | "tunnel_ids" = never> = Partial<GroupMeta> & { name?: string } & { [K in M]?: number[] } & {
    // 另一種群組的成員欄位不能出現：後端會忽略它，名稱存了、成員卻沒存。/ The other kind's member field may not appear:
    // the backend would ignore it, saving the name without the members.
    [K in Exclude<"key_ids" | "tunnel_ids", M>]?: never;
};

/**
 * 編輯後要送的 PATCH：只放有改的欄位；什麼都沒改 = null。`members` = 成員清單的欄位名稱、原本的與現在選的 id：有變才放
 * 進去（不看順序）。名稱、說明、標籤與成員在同一個請求裡，後端全部檢查過才寫，不會只存到一半。
 * The PATCH for an edit: only changed fields; null = nothing changed. `members` = the member list's field, its saved ids
 * and the picked ones, included only when they differ (order ignored). Name, description, labels and members go in one
 * request, which the backend checks whole before writing, so an edit is never half saved.
 */
export function groupPatch<M extends "key_ids" | "tunnel_ids" = never>(
    g: { name: string; description?: string; labels?: string[] },
    name: string,
    meta: GroupMeta,
    members?: { field: M; saved: readonly number[]; picked: readonly number[] }
): GroupPatch<M> | null {
    const patch: Partial<GroupMeta> & { name?: string } & Partial<Record<"key_ids" | "tunnel_ids", number[]>> = {};
    if (name !== g.name) patch.name = name;
    if (meta.description !== (g.description ?? "")) patch.description = meta.description;
    const old = g.labels ?? [];
    if (meta.labels.length !== old.length || meta.labels.some((l, i) => l !== old[i])) patch.labels = meta.labels;
    if (members && !sameIds(members.saved, members.picked)) patch[members.field] = [...members.picked];
    return Object.keys(patch).length ? (patch as GroupPatch<M>) : null;
}

/** 群組搜尋：每個詞（小寫）都要出現在名稱、說明或某個標籤裡。/ Group search: every (lower-case) term must appear in the
 *  name, the description or a label. */
export function groupMatches(g: { name: string; description?: string; labels?: string[] }, terms: string[]): boolean {
    const hay = [g.name, g.description ?? "", ...(g.labels ?? [])].map((h) => h.toLowerCase());
    return terms.every((term) => hay.some((h) => h.includes(term)));
}

/** 每把金鑰另外算進搜尋的文字：它所在每個金鑰群組的名稱、說明、標籤。/ More text searched per key: the name,
 *  description and labels of every key group it is in. */
export function keyGroupText(groups: KeyGroup[]): Map<number, string[]> {
    const out = new Map<number, string[]>();
    for (const g of groups) {
        const text = [g.name, g.description ?? "", ...(g.labels ?? [])];
        for (const id of g.key_ids) out.set(id, [...(out.get(id) ?? []), ...text]);
    }
    return out;
}

/** 一把金鑰在哪些群組（舊後端只有 `group_id`）。/ The groups a key is in (an older backend sends only `group_id`). */
export function groupIdsOf(k: { group_ids?: number[]; group_id?: number | null }): number[] {
    return k.group_ids ?? (k.group_id != null ? [k.group_id] : []);
}

/** 兩組 id 一樣嗎（不看順序）。/ Whether two id lists hold the same ids (order ignored). */
export function sameIds(a: readonly number[], b: readonly number[]): boolean {
    const set = new Set(b);
    return a.length === b.length && a.every((x) => set.has(x));
}

/** 去頭尾空白、連續空白變一個（與後端一樣）。/ Trim and collapse whitespace, like the backend. */
export function normalizeGroupName(raw: string): string {
    return raw.split(/\s+/).filter(Boolean).join(" ");
}

export type GroupNameProblem = "empty" | "tooLong" | "taken" | null;

/** 名稱哪裡不行（同一個人不能重名，不分大小寫）。/ What is wrong with a name (unique per person, ignoring case). */
export function groupNameProblem(raw: string, existing: { id: number; name: string }[], exceptId?: number): GroupNameProblem {
    const name = normalizeGroupName(raw);
    if (!name) return "empty";
    if ([...name].length > MAX_GROUP_NAME) return "tooLong";
    const lower = name.toLowerCase();
    if (existing.some((g) => g.id !== exceptId && g.name.toLowerCase() === lower)) return "taken";
    return null;
}

/** 通道頁的「依群組 / 單一清單」（localStorage `telepy.tunnelGrouping`）；金鑰頁的裝置矩陣跟著同一個選擇。
 *  The tunnels page's "by group / one list" choice; the keys page's device matrix follows it too. */
export const TUNNEL_GROUPING_KEY = "telepy.tunnelGrouping";
export const TUNNEL_GROUPINGS = ["groups", "flat"] as const;

/** 通道 id → 我的群組 id。/ Tunnel id → my group id. */
export function groupOf(groups: TunnelGroup[]): Map<number, number> {
    const m = new Map<number, number>();
    for (const g of groups) for (const t of g.tunnel_ids) m.set(t, g.id);
    return m;
}

/** 列表的一段：一個群組（null = 未分組）、這段要顯示的、這組總共幾條。/ One section of the list. */
export interface Section<T> {
    group: TunnelGroup | null;
    items: T[];
    total: number;
}

/**
 * 依我的群組把（已篩選、已排序的）列表分段：群組照我排的順序，未分組的在最後。`hideEmpty`（搜尋 / 篩選中）
 * 拿掉沒有符合項目的段；平常空的群組也顯示（看得到、可以放東西進去），沒東西的「未分組」才不顯示。
 * Split the (filtered, sorted) list by my groups: groups in my order, ungrouped last. While filtering
 * (`hideEmpty`) sections without matches go; otherwise empty groups stay visible and only an empty
 * "ungrouped" section is dropped.
 */
export function groupSections<T extends { id: number }>(visible: T[], all: T[], groups: TunnelGroup[], hideEmpty: boolean): Section<T>[] {
    const of = groupOf(groups);
    const ordered = [...groups].sort((a, b) => a.position - b.position || a.id - b.id);
    const out: Section<T>[] = ordered.map((g) => ({
        group: g,
        items: visible.filter((t) => of.get(t.id) === g.id),
        total: all.filter((t) => of.get(t.id) === g.id).length,
    }));
    out.push({ group: null, items: visible.filter((t) => !of.has(t.id)), total: all.filter((t) => !of.has(t.id)).length });
    return out.filter((s) => (hideEmpty ? s.items.length > 0 : s.group !== null || s.total > 0));
}

/** 把 id 往前（-1）或往後（+1）移一格；到邊界就不動。/ Move an id one step up (-1) or down (+1). */
export function moveId(ids: number[], id: number, delta: -1 | 1): number[] {
    const i = ids.indexOf(id);
    const j = i + delta;
    if (i < 0 || j < 0 || j >= ids.length) return ids;
    const out = [...ids];
    [out[i], out[j]] = [out[j], out[i]];
    return out;
}

/** 一筆授予碰到的通道。/ The tunnels a grant reaches. */
export function grantReach(grant: KeyGroupGrant, tunnelGroups: TunnelGroup[]): number[] {
    if (grant.tunnel) return [grant.tunnel.id];
    if (grant.tunnel_group) return tunnelGroups.find((g) => g.id === grant.tunnel_group!.id)?.tunnel_ids ?? [];
    return [];
}

/** 金鑰群組到得了的一台裝置：經由哪些授予、帳號名稱（聯集；null = 全部）。/ One device a key group reaches. */
export interface Reach {
    tunnelId: number;
    via: KeyGroupGrant[];
    accounts: string[] | null;
}

/** 帳號選擇的聯集：有一個是「全部」（null）就是全部。/ Union of account choices; any null means all. */
export function unionAccounts(choices: (string[] | null)[]): string[] | null {
    if (choices.some((c) => c === null)) return null;
    return [...new Set(choices.flatMap((c) => c ?? []))].sort();
}

/** 金鑰群組會到的每台裝置（照第一次碰到的順序）。/ Every device a key group reaches, in first-reached order. */
export function keyGroupReach(group: KeyGroup, tunnelGroups: TunnelGroup[]): Reach[] {
    // Map 保留第一次放進去的順序；用陣列逐一找在幾千台裝置時是平方。/ A Map keeps first-insert order; searching an array
    // for every tunnel is quadratic with thousands of devices.
    const out = new Map<number, Reach>();
    for (const grant of group.grants) {
        for (const id of grantReach(grant, tunnelGroups)) {
            const r = out.get(id);
            if (r) r.via.push(grant);
            else out.set(id, { tunnelId: id, via: [grant], accounts: null });
        }
    }
    const list = [...out.values()];
    for (const r of list) r.accounts = unionAccounts(r.via.map((g) => g.accounts));
    return list;
}

/**
 * 群組裡還沒過期的金鑰 id。過期的金鑰 Telepy 不裝（已經裝的會拿掉），所以算「裝好了沒」時不算它們：不然只剩過期金鑰的
 * 群組會永遠顯示「等待中」。`keys` 裡找不到的 id 當作沒過期。
 * The ids of a group's keys that have not expired. Telepy installs no expired key (and takes installed ones off), so
 * they don't count towards "is it in yet": a group left with only expired keys otherwise reads "waiting" for ever. Ids
 * missing from `keys` count as not expired.
 */
export function liveKeyIds(group: { key_ids: number[] }, keys: ExpiringKey[], now: number = Date.now()): number[] {
    const expired = new Set(keys.filter((k) => keyExpired(k, now)).map((k) => k.id));
    return group.key_ids.filter((id) => !expired.has(id));
}

export interface ExpiringKey {
    id: number;
    expired: boolean;
    expires_at?: string | null;
}

/**
 * 這把金鑰現在過期了嗎：後端讀取時說的 `expired`，或到期時間已經過了——頁面開著的時候金鑰到期，清單裡的 `expired` 還是舊的，
 * 裝置狀態卻已經更新（那把的帳號狀態沒了）。
 * Whether a key has expired by now: the `expired` the backend gave when it was read, or an end that has passed since —
 * a key that expires while the page is open keeps its old `expired` while the device state (no account state for it
 * any more) is already new.
 */
export function keyExpired(k: { expired: boolean; expires_at?: string | null }, now: number = Date.now()): boolean {
    if (k.expired) return true;
    const at = k.expires_at ? Date.parse(k.expires_at) : NaN;
    return Number.isFinite(at) && at <= now;
}

/** 允許的帳號 ∩ 選的（null = 全部）。/ Allowed accounts ∩ the choice (null = all). */
export function placedAccounts(allowed: string[], chosen: string[] | null): string[] {
    return chosen === null ? allowed : allowed.filter((a) => chosen.includes(a));
}

/**
 * 一把放進這些金鑰群組的新金鑰，會被它們帶到我能用的哪些裝置、哪些帳號（新增金鑰視窗用）：每組的觸及取聯集，帳號也取聯集；
 * `all` = 我在那台能用的每個帳號，`via` = 帶它去的群組。我在那台一個帳號都不能用、或群組給的帳號我都不能用的裝置不列。
 * Where a new key put in these key groups is brought: which of my devices and accounts (for the add dialog) — the union
 * of every group's reach, accounts too; `all` = every account I may use there, `via` = the groups that bring it.
 * Devices where I may use none of the accounts are left out.
 */
export function groupBringsTo<D extends { tunnel_id: number; accounts: string[] }>(
    groups: KeyGroup[],
    tunnelGroups: TunnelGroup[],
    devices: D[]
): { device: D; accounts: string[]; all: boolean; via: KeyGroup[] }[] {
    const out: { device: D; accounts: string[]; all: boolean; via: KeyGroup[] }[] = [];
    for (const group of groups) {
        for (const r of keyGroupReach(group, tunnelGroups)) {
            const device = devices.find((d) => d.tunnel_id === r.tunnelId);
            if (!device) continue;
            const accounts = placedAccounts(device.accounts, r.accounts);
            if (accounts.length === 0) continue;
            const seen = out.find((x) => x.device.tunnel_id === device.tunnel_id);
            if (seen) {
                seen.accounts = device.accounts.filter((a) => seen.accounts.includes(a) || accounts.includes(a));
                if (!seen.via.includes(group)) seen.via.push(group);
            } else out.push({ device, accounts, all: false, via: [group] });
        }
    }
    for (const x of out) x.all = x.accounts.length === x.device.accounts.length;
    return out;
}

/** 這些裝置上我能用的帳號名稱（聯集、排序）：授予時「只裝到這些帳號」的選項。/ Account names I may use on these devices. */
export function accountChoices(tunnelIds: number[], devices: { tunnel_id: number; accounts: string[] }[]): string[] {
    const set = new Set<string>();
    for (const d of devices) if (tunnelIds.includes(d.tunnel_id)) for (const a of d.accounts) set.add(a);
    return [...set].sort();
}

export interface Progress {
    installed: number;
    pending: number;
    error: number;
}

/** 一台裝置上，這些金鑰在各帳號的安裝狀態加總。/ Install states of these keys on one device, summed over accounts. */
export function deviceProgress(device: { keys: { user_key_id: number; targets: { status: string }[] }[] } | undefined, keyIds: number[]): Progress {
    const p: Progress = { installed: 0, pending: 0, error: 0 };
    const wanted = new Set(keyIds);
    for (const k of device?.keys ?? []) {
        if (!wanted.has(k.user_key_id)) continue;
        for (const t of k.targets) {
            if (t.status === "installed") p.installed++;
            else if (t.status === "error") p.error++;
            else p.pending++;
        }
    }
    return p;
}

/** 一台到得了的裝置上，這個金鑰群組的狀態。/ The state of a key group on one device it reaches. */
export type ReachState = "installed" | "waiting" | "offline" | "failed" | "none";

/**
 * 一台裝置的狀態：有失敗就是失敗；全部裝上是已裝上；還沒裝完時離線 = 離線（連上時套用），在線 = 等待中；沒有要裝的金鑰
 * （`keyIds` 是空的：群組沒有金鑰，或都過期了——傳 [`liveKeyIds`] 進來）、或這台沒有我能用（而且選了）的帳號 = none。
 * One device's state: any failure → failed; everything in → installed; not done yet → offline (applied when it
 * connects) or waiting; no key to install (`keyIds` empty: the group has none, or all have expired — pass
 * [`liveKeyIds`]), or no account I may use (and chose) there → none.
 */
export function reachState(
    device: { online: boolean; accounts: string[]; keys: { user_key_id: number; targets: { status: string }[] }[] },
    keyIds: number[],
    accounts: string[] | null
): ReachState {
    if (keyIds.length === 0 || placedAccounts(device.accounts, accounts).length === 0) return "none";
    const p = deviceProgress(device, keyIds);
    if (p.error > 0) return "failed";
    if (p.installed > 0 && p.pending === 0) return "installed";
    return device.online ? "waiting" : "offline";
}

/** 金鑰群組到得了的每台裝置與狀態，加上各狀態的台數。/ Every device a key group reaches with its state, and counts per state. */
export function reachSummary<D extends { tunnel_id: number; online: boolean; accounts: string[]; keys: { user_key_id: number; targets: { status: string }[] }[] }>(
    group: KeyGroup,
    tunnelGroups: TunnelGroup[],
    devices: D[],
    /** 要裝的金鑰（預設群組的每一把；有過期的就傳 [`liveKeyIds`]）。/ The keys to install (default: all of the group's; pass [`liveKeyIds`] when some may have expired). */
    keyIds: number[] = group.key_ids
): { rows: { device: D; state: ReachState; via: Reach }[]; counts: Record<ReachState, number> } {
    const counts: Record<ReachState, number> = { installed: 0, waiting: 0, offline: 0, failed: 0, none: 0 };
    const rows: { device: D; state: ReachState; via: Reach }[] = [];
    const byId = new Map(devices.map((d) => [d.tunnel_id, d]));
    for (const r of keyGroupReach(group, tunnelGroups)) {
        const device = byId.get(r.tunnelId);
        if (!device) continue;
        const state = reachState(device, keyIds, r.accounts);
        counts[state] += 1;
        rows.push({ device, state, via: r });
    }
    return { rows, counts };
}

/**
 * 照 `held`（之前記下的 id 順序）排：還在的維持那個順序，新出現的接在後面（照 `items` 的順序）；`held` 是 null 就是
 * `items` 原樣。鍵盤焦點在清單裡時用它凍結順序，狀態變了也不重排，焦點所在的那列才不會被移走。
 * Order by `held` (an id order remembered earlier): what is still there keeps that order, new items follow in `items`
 * order; null = `items` as is. Used to freeze a list while keyboard focus is inside it, so a state change never moves
 * the focused row away.
 */
export function heldOrder<T>(items: T[], idOf: (item: T) => number, held: readonly number[] | null): T[] {
    if (!held) return items;
    const byId = new Map(items.map((it) => [idOf(it), it]));
    const kept = held.flatMap((id) => {
        const it = byId.get(id);
        return it ? [it] : [];
    });
    const seen = new Set(held);
    return [...kept, ...items.filter((it) => !seen.has(idOf(it)))];
}
