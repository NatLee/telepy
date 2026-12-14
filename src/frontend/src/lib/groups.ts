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

/** 說明：去頭尾空白、CRLF 變 LF（與後端一樣）。/ Trim and turn CRLF into LF, like the backend. */
export function normalizeGroupDescription(raw: string): string {
    return raw.trim().replace(/\r\n/g, "\n");
}

/** 說明與標籤有沒有改。/ Whether the description or the labels changed. */
export function sameMeta(a: GroupMeta, b: GroupMeta): boolean {
    return a.description === b.description && a.labels.length === b.labels.length && a.labels.every((l, i) => l === b.labels[i]);
}

/** 編輯後要送的 PATCH：只放有改的欄位；什麼都沒改 = null。/ The PATCH for an edit: only changed fields; null = nothing changed. */
export function groupPatch(
    g: { name: string; description?: string; labels?: string[] },
    name: string,
    meta: GroupMeta
): (Partial<GroupMeta> & { name?: string }) | null {
    const patch: Partial<GroupMeta> & { name?: string } = {};
    if (name !== g.name) patch.name = name;
    if (meta.description !== (g.description ?? "")) patch.description = meta.description;
    const old = g.labels ?? [];
    if (meta.labels.length !== old.length || meta.labels.some((l, i) => l !== old[i])) patch.labels = meta.labels;
    return Object.keys(patch).length ? patch : null;
}

/** 群組搜尋：每個詞（小寫）都要出現在名稱、說明或某個標籤裡。/ Group search: every (lower-case) term must appear in the
 *  name, the description or a label. */
export function groupMatches(g: { name: string; description?: string; labels?: string[] }, terms: string[]): boolean {
    const hay = [g.name, g.description ?? "", ...(g.labels ?? [])].map((h) => h.toLowerCase());
    return terms.every((term) => hay.some((h) => h.includes(term)));
}

/** 金鑰頁的一段：一個金鑰群組（`null` = 沒分組的）和要列出的金鑰。/ One section of the keys page: a key group
 *  (`null` = ungrouped) and the keys it lists. */
export interface KeySection<K> {
    key: string;
    group: KeyGroup | null;
    keys: K[];
}

/**
 * 金鑰頁依群組分段。`filtered` = 搜尋 / 分類 / 排序之後的金鑰（搜尋已經算進所屬群組的名稱、說明、標籤：`keyGroupText`）。
 * 一把金鑰可以在好幾組（多對多），就出現在每一組裡；不在任何一組的在最後一段，沒有就不出現。篩選中沒有符合金鑰的群組
 * 不出現——除非群組本身符合搜尋字（空的群組搜名稱也找得到）；沒篩選時空群組也留著（才看得到、才能放金鑰進去）。
 * The keys page in sections by group. `filtered` = the keys after search / bucket / sort (the search already covers
 * their groups' names, descriptions and labels: `keyGroupText`). A key may be in several groups (many-to-many) and
 * then shows in each; keys in no group come last, only when there are any. While filtering a group without matching
 * keys is left out — unless the group itself matches the text (an empty group is found by name); otherwise an empty
 * group stays (so it can be seen and filled).
 */
export function keySections<K extends { id: number }>(groups: KeyGroup[], filtered: K[], query: string, filtering: boolean): KeySection<K>[] {
    const grouped = new Set<number>();
    for (const g of groups) for (const id of g.key_ids) grouped.add(id);
    const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const out: KeySection<K>[] = [];
    for (const g of groups) {
        const members = new Set(g.key_ids);
        const keys = filtered.filter((k) => members.has(k.id));
        if (filtering && keys.length === 0 && !(terms.length > 0 && groupMatches(g, terms))) continue;
        out.push({ key: `g${g.id}`, group: g, keys });
    }
    const loose = filtered.filter((k) => !grouped.has(k.id));
    if (loose.length > 0) out.push({ key: "none", group: null, keys: loose });
    return out;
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
    return a.length === b.length && a.every((x) => b.includes(x));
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
    const out: Reach[] = [];
    for (const grant of group.grants) {
        for (const id of grantReach(grant, tunnelGroups)) {
            const r = out.find((x) => x.tunnelId === id);
            if (r) r.via.push(grant);
            else out.push({ tunnelId: id, via: [grant], accounts: null });
        }
    }
    for (const r of out) r.accounts = unionAccounts(r.via.map((g) => g.accounts));
    return out;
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
    for (const k of device?.keys ?? []) {
        if (!keyIds.includes(k.user_key_id)) continue;
        for (const t of k.targets) {
            if (t.status === "installed") p.installed++;
            else if (t.status === "error") p.error++;
            else p.pending++;
        }
    }
    return p;
}
