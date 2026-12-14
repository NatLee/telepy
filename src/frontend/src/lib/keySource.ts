/**
 * 我的一把金鑰怎麼到某台裝置：直接加入、金鑰群組授予、兩者，或都沒有；各自涵蓋哪些帳號；以及「直接加入」
 * （所有帳號）會不會比群組多開帳號——多開時要先問過。金鑰詳細資訊的裝置清單、裝置面板的「你的金鑰」與
 * 「裝置上」矩陣共用這一份判斷（純函式，`keySource.test.ts`），三處的說法才不會各寫各的。
 * How one of my keys reaches a device: added directly, granted by a key group, both, or neither; which accounts
 * each covers; and whether adding it directly (every account) opens accounts the group does not — then the person
 * is asked first. Shared by the key details' device list, the device panel's "Your keys" and the matrix (pure,
 * tested in `keySource.test.ts`), so the three say the same thing.
 */
import type { DeviceKeys, KeyDevice } from "../types/keys";

export type SourceKind = "none" | "direct" | "group" | "both";

/** 涵蓋的帳號：`all` = 我在這台能用的每個帳號；否則帳號名稱（照裝置的帳號順序）。/ Accounts covered: every allowed one, or these names. */
export type Coverage = { all: true } | { all: false; names: string[] };

export interface SourceInput {
    /** 直接在這台的清單上。/ Listed directly on this device. */
    direct: boolean;
    /** 直接加入時選的帳號 id；null = 每個帳號。/ The direct entry's account ids; null = every account. */
    directAccounts: number[] | null;
    /**
     * 授予它的金鑰群組（`accounts` = 帳號名稱，null = 全部）。同一個群組可能出現兩次（直接授予這台，又經由含這台的
     * 通道群組），依 id 合併。
     * Key group grants (`accounts` = names, null = all). One group may come twice (granted to this device and through
     * a tunnel group holding it); merged by id.
     */
    groups: { id: number; name: string; accounts: string[] | null }[];
    /** 我在這台能用的帳號（金鑰最多裝到這些）。/ The accounts I may use here (the ceiling). */
    allowed: { id: number; username: string }[];
}

/** 一個金鑰群組在這台實際涵蓋的帳號。/ What one key group actually covers here. */
export interface GroupPart {
    id: number;
    name: string;
    coverage: Coverage;
}

export interface KeySource {
    kind: SourceKind;
    /** 直接加入涵蓋的帳號；沒有直接加入 = null。/ What the direct entry covers; null without one. */
    direct: Coverage | null;
    /** 群組授予合起來涵蓋的帳號；沒有群組 = null。/ What the group grants cover together; null without any. */
    group: Coverage | null;
    /** 每個群組（合併後）與它涵蓋的帳號。/ Each group (merged) with what it covers. */
    groups: GroupPart[];
    groupNames: string[];
    /** 兩種來源合起來實際涵蓋的帳號。/ What both sources cover together. */
    effective: Coverage;
    /**
     * 只經由群組時，直接加入（所有帳號）會多開的帳號；空 = 不會多開（或不適用）。
     * Only through groups: the accounts a direct add (every account) would open on top; empty = none (or n/a).
     */
    widens: string[];
}

/**
 * 一組帳號名稱照 `allowed` 的順序整理（`null` = 全部），只留我能用的；剛好是全部時寫成 `all`。這台沒有我能用的
 * 帳號時永遠是「沒有」，不說「所有帳號」。
 * Names in `allowed` order (`null` = every one), only the ones I may use; all of them = `all`. With no account of
 * mine here it is always "none", never "all accounts".
 */
function coverage(names: Set<string> | null, allowed: string[]): Coverage {
    const inside = names === null ? allowed : allowed.filter((a) => names.has(a));
    return allowed.length > 0 && inside.length === allowed.length ? { all: true } : { all: false, names: inside };
}

const namesOf = (c: Coverage, allowed: string[]): string[] => (c.all ? allowed : c.names);

export function keySource(input: SourceInput): KeySource {
    const allowed = input.allowed.map((a) => a.username);
    const byId = new Map(input.allowed.map((a) => [a.id, a.username]));
    const direct = input.direct
        ? coverage(input.directAccounts === null ? null : new Set(input.directAccounts.flatMap((id) => byId.get(id) ?? [])), allowed)
        : null;
    // 同一個群組合成一筆：任何一條給全部就是全部，否則帳號加起來。/ One entry per group: all if any grant is, else the union.
    const merged = new Map<number, { name: string; accounts: Set<string> | null }>();
    for (const g of input.groups) {
        const had = merged.get(g.id);
        const accounts = g.accounts === null || (had && had.accounts === null) ? null : new Set([...(had?.accounts ?? []), ...g.accounts]);
        merged.set(g.id, { name: g.name, accounts });
    }
    const groups: GroupPart[] = [...merged].map(([id, g]) => ({ id, name: g.name, coverage: coverage(g.accounts, allowed) }));
    const viaGroup = groups.length > 0;
    const group = viaGroup ? coverage(new Set(groups.flatMap((g) => namesOf(g.coverage, allowed))), allowed) : null;
    const effective = coverage(new Set([...(direct ? namesOf(direct, allowed) : []), ...(group ? namesOf(group, allowed) : [])]), allowed);
    const kind: SourceKind = input.direct ? (viaGroup ? "both" : "direct") : viaGroup ? "group" : "none";
    const covered = group ? new Set(namesOf(group, allowed)) : new Set<string>();
    const widens = kind === "group" ? allowed.filter((a) => !covered.has(a)) : [];
    return { kind, direct, group, groups, groupNames: groups.map((g) => g.name), effective, widens };
}

/** 兩個來源判斷是否一樣（確認框只在它還成立時才算數）。/ Whether two sources are the same (a confirmation only counts while it holds). */
export function sameSource(a: KeySource, b: KeySource): boolean {
    return JSON.stringify(a) === JSON.stringify(b);
}

/** 這台有沒有這把金鑰（任何一種來源）。/ Whether the key reaches this device at all. */
export function isHere(s: Pick<KeySource, "kind">): boolean {
    return s.kind !== "none";
}

/** 矩陣資料（`GET /api/reverse/user/keys/devices`）裡一把金鑰在一台裝置上的來源。/ A key's source on one device of the matrix data. */
export function sourceOnDevice(device: Pick<KeyDevice, "keys" | "account_list">, keyId: number): KeySource {
    const k = device.keys.find((x) => x.user_key_id === keyId);
    return keySource({
        direct: !!k && k.direct !== false,
        directAccounts: k?.accounts ?? null,
        groups: (k?.groups ?? []).map((g) => ({ id: g.id, name: g.name, accounts: g.accounts })),
        allowed: device.account_list,
    });
}

/** 裝置面板資料（`my_keys`）裡我的一把金鑰的來源。/ One of my keys' source in the device panel data (`my_keys`). */
export function sourceOfMyKey(k: Pick<DeviceKeys["my_keys"][number], "in_list" | "accounts" | "via_groups">, allowed: SourceInput["allowed"]): KeySource {
    return keySource({
        direct: k.in_list,
        directAccounts: k.accounts,
        groups: (k.via_groups ?? []).map((g) => ({ id: g.id, name: g.name, accounts: g.accounts })),
        allowed,
    });
}

/**
 * 兩種來源合起來涵蓋的帳號，寫成帳號 id（null = 全部），給「金鑰去哪」那張圖用。
 * What both sources cover, as account ids (null = all), for the "where the key goes" diagram.
 */
export function effectiveIds(s: Pick<KeySource, "effective">, allowed: SourceInput["allowed"]): number[] | null {
    if (s.effective.all) return null;
    const names = new Set(s.effective.names);
    return allowed.filter((a) => names.has(a.username)).map((a) => a.id);
}

/** 同一個金鑰群組經由兩條路徑來時只留一個（顯示用）。/ One per key group when it comes two ways (for display). */
export function uniqueGroups<G extends { id: number }>(groups: G[]): G[] {
    const seen = new Set<number>();
    return groups.filter((g) => !seen.has(g.id) && (seen.add(g.id), true));
}
