/**
 * 一次把金鑰群組授予給好幾個地方（`KeyGroupGrantDialog`）的純函式，`grantPlan.test.ts` 有測試。
 *
 * 對象有單數也有複數：一台裝置（`device`）是一條通道，一個通道群組（`group`）是好幾條。所以
 * - 「幾台裝置」要去重：同一台可能同時是勾的裝置、又在勾的（或已授予的）通道群組裡；
 * - 單獨勾一台已經被通道群組帶到的裝置不是錯：它是另一筆授予，那台離開群組後金鑰還在——只是要讓人看得出來；
 * - 已經授予過的對象再勾 = 改成這次的帳號；帳號一樣的不必送。
 *
 * Pure helpers for giving a key group to several places at once (tested in grantPlan.test.ts). Targets are singular
 * or plural: a device is one tunnel, a tunnel group is several. So the device count is deduplicated (a device can be
 * picked and also sit in a picked or already given tunnel group); picking a device a tunnel group already reaches is
 * not an error (a grant of its own, which keeps the keys there if it leaves the group) but is shown; picking a target
 * already given changes its accounts, and one whose accounts would not change is not sent.
 */
import type { KeyGroup, KeyGroupGrant, TunnelGroup } from "../types/groups";
import { groupMatches } from "./groups.ts";
import { pickerTerms } from "./memberPicker.ts";
import { clampPage, pageCount } from "./pagination.ts";

export type TargetKind = "group" | "device";

/** 勾的一個對象。/ One picked target. */
export interface TargetRef {
    kind: TargetKind;
    id: number;
}

export const sameRef = (a: TargetRef, b: TargetRef): boolean => a.kind === b.kind && a.id === b.id;

/** 一筆授予指向的對象。/ The target a grant points at. */
export function refOf(g: KeyGroupGrant): TargetRef | null {
    if (g.tunnel_group) return { kind: "group", id: g.tunnel_group.id };
    if (g.tunnel) return { kind: "device", id: g.tunnel.id };
    return null;
}

/** 這個對象現在的授予（沒有 = undefined）。/ The existing grant to this target, if any. */
export function existingGrant(group: KeyGroup, ref: TargetRef): KeyGroupGrant | undefined {
    return group.grants.find((g) => {
        const r = refOf(g);
        return r !== null && sameRef(r, ref);
    });
}

/** 兩個帳號選擇一樣嗎（null = 全部；名稱不看順序）。/ Whether two account choices are the same (null = all). */
export function sameAccounts(a: string[] | null, b: string[] | null): boolean {
    if (a === null || b === null) return a === b;
    return a.length === b.length && a.every((x) => b.includes(x));
}

/** 勾 / 取消一個對象（勾的接在最後）。/ Tick (appended) or untick one target. */
export function togglePick(picked: TargetRef[], ref: TargetRef, on: boolean): TargetRef[] {
    const rest = picked.filter((p) => !sameRef(p, ref));
    return on ? [...rest, ref] : rest;
}

/** 同一種的一批一起勾 / 取消（「全選這 N 個」）。/ Tick or untick a batch of one kind ("select all N"). */
export function togglePicks(picked: TargetRef[], kind: TargetKind, ids: number[], on: boolean): TargetRef[] {
    const set = new Set(ids);
    const rest = picked.filter((p) => !(p.kind === kind && set.has(p.id)));
    if (!on) return rest;
    const have = new Set(picked.filter((p) => p.kind === kind).map((p) => p.id));
    // 已經勾的留在原位，新的照順序接在後面。/ Ticked ones keep their place; new ones are appended in order.
    return [...picked, ...ids.filter((id) => !have.has(id)).map((id) => ({ kind, id }))];
}

/** 這些對象碰到的通道（去重，照第一次碰到的順序）。/ Tunnels these targets reach, deduplicated, first-reached order. */
export function reachOf(refs: TargetRef[], tunnelGroups: TunnelGroup[]): number[] {
    const out = new Set<number>();
    for (const r of refs) {
        const ids = r.kind === "device" ? [r.id] : (tunnelGroups.find((g) => g.id === r.id)?.tunnel_ids ?? []);
        for (const id of ids) out.add(id);
    }
    return [...out];
}

/**
 * 會把金鑰帶到這台裝置的通道群組名稱：勾的，以及這個金鑰群組已經授予的（照通道群組的順序、不重複）。
 * The tunnel groups that bring the keys to this device: the picked ones and the ones this key group is already given
 * to (in tunnel-group order, each once).
 */
export function coveringGroups(deviceId: number, group: KeyGroup, picked: TargetRef[], tunnelGroups: TunnelGroup[]): string[] {
    const ids = new Set<number>([
        ...picked.filter((p) => p.kind === "group").map((p) => p.id),
        ...group.grants.flatMap((g) => (g.tunnel_group ? [g.tunnel_group.id] : [])),
    ]);
    return tunnelGroups.filter((tg) => ids.has(tg.id) && tg.tunnel_ids.includes(deviceId)).map((tg) => tg.name);
}

export interface GrantPlan {
    /** 新的授予。/ New grants. */
    fresh: TargetRef[];
    /** 已授予、帳號會改的（`from` = 原本的帳號）。/ Already given, accounts change (`from` = the old choice). */
    changed: { ref: TargetRef; from: string[] | null }[];
    /** 已授予、帳號一樣的：不必送。/ Already given with the same accounts: nothing to send. */
    same: TargetRef[];
    /** 要送出的 = fresh + changed（照勾的順序）。/ What to send = fresh + changed, in pick order. */
    send: TargetRef[];
    /** 勾的這些碰到幾台裝置（去重）。/ Devices the picked targets reach, deduplicated. */
    devices: number[];
    /** 勾的裝置裡，同時被通道群組（勾的或已授予的）帶到的。/ Picked devices a tunnel group (picked or given) also reaches. */
    overlap: number[];
    /**
     * 送出後這個金鑰群組總共授予給幾個地方（現有的 + 新的）。超過 `MAX_KEY_GROUP_GRANTS` 後端會整批拒絕，所以視窗先擋下來；
     * 要送的（新的 + 改帳號的）不會比它多，一個數字就夠。
     * How many places the key group is given to after this (existing + new). Past `MAX_KEY_GROUP_GRANTS` the backend
     * refuses the whole batch, so the dialog stops it first; what is sent (new + changed) is never more than this, so
     * one number is enough.
     */
    after: number;
}

/** 這次勾的、選的帳號會造成什麼。/ What the picked targets and the chosen accounts would do. */
export function grantPlan(group: KeyGroup, picked: TargetRef[], accounts: string[] | null, tunnelGroups: TunnelGroup[]): GrantPlan {
    const fresh: TargetRef[] = [];
    const changed: GrantPlan["changed"] = [];
    const same: TargetRef[] = [];
    const send: TargetRef[] = [];
    for (const ref of picked) {
        const g = existingGrant(group, ref);
        if (!g) {
            fresh.push(ref);
            send.push(ref);
        } else if (!sameAccounts(g.accounts, accounts)) {
            changed.push({ ref, from: g.accounts });
            send.push(ref);
        } else same.push(ref);
    }
    const overlap = picked.filter((p) => p.kind === "device" && coveringGroups(p.id, group, picked, tunnelGroups).length > 0).map((p) => p.id);
    return { fresh, changed, same, send, devices: reachOf(picked, tunnelGroups), overlap, after: group.grants.length + fresh.length };
}

/**
 * 預覽用：把這次要送的接到群組現有的授予上（id 用負數、帳號 = 這次選的），`KeyGroupFlow` 的 `extras`。
 * For the preview: the grants to send, as unsaved grants (negative ids, this choice of accounts) for `KeyGroupFlow`.
 */
export function previewGrants(plan: GrantPlan, accounts: string[] | null, names: { group: (id: number) => string; device: (id: number) => string }): KeyGroupGrant[] {
    return plan.send.map((ref, i) => ({
        id: -1 - i,
        tunnel: ref.kind === "device" ? { id: ref.id, name: names.device(ref.id) } : null,
        tunnel_group: ref.kind === "group" ? { id: ref.id, name: names.group(ref.id) } : null,
        accounts,
        created_at: "",
    }));
}

/** 現有的授予換上預覽的那幾筆（同一個對象 = 取代）。/ The existing grants with the previewed ones put in (same target = replaced). */
export function withPreview(grants: KeyGroupGrant[], extras: KeyGroupGrant[]): KeyGroupGrant[] {
    const refs = extras.map(refOf).filter((r): r is TargetRef => r !== null);
    const kept = grants.filter((g) => {
        const r = refOf(g);
        return r === null || !refs.some((x) => sameRef(x, r));
    });
    return [...kept, ...extras];
}

/**
 * 勾一個通道群組（整組，之後加進去的也算）：裡面個別勾的裝置拿掉——群組已經包含它們。
 * Tick a tunnel group (the whole group, later members too): its individually ticked devices are dropped, since the
 * group already includes them.
 */
export function pickFolder(picked: TargetRef[], group: TunnelGroup, on: boolean): TargetRef[] {
    const inside = new Set(group.tunnel_ids);
    const rest = picked.filter((p) => !(p.kind === "device" && inside.has(p.id)));
    return togglePick(on ? rest : picked, { kind: "group", id: group.id }, on);
}

/** 樹的一列：通道群組（資料夾）、它底下的一台裝置、「沒有分組」的標題。/ One row of the tree. */
export type TreeRow =
    | { kind: "folder"; group: TunnelGroup; open: boolean; forced: boolean; matched: boolean; full: boolean }
    | { kind: "device"; id: number; parent: number | null }
    | { kind: "loose"; total: number };

/**
 * 授予視窗的樹：我的通道群組（照我排的順序）是資料夾，底下是它裡面我能用的裝置；不在任何群組的裝置放最後一段。
 * 一條通道最多只在我的一個群組裡，所以每台裝置只出現一次。搜尋：資料夾名稱 / 說明 / 標籤符合 → 整個資料夾（打開時
 * 列出全部裝置）；裝置名稱或帳號符合 → 那台，它的資料夾跟著出現並打開。
 * The grant dialog's tree: my tunnel groups (in my order) are folders holding the devices I can use in them; devices
 * in no group come last. A tunnel is in at most one of my groups, so each device shows once. Search: a folder whose
 * name / description / labels match shows whole (all its devices when open); a device whose name or accounts match
 * shows, with its folder shown and opened.
 */
export function grantTree(
    groups: TunnelGroup[],
    devices: { tunnel_id: number; host_friendly_name: string; accounts: string[] }[],
    query: string,
    open: ReadonlySet<number>
): TreeRow[] {
    const terms = pickerTerms(query);
    const deviceHit = (d: { host_friendly_name: string; accounts: string[] }) =>
        terms.every((t) => d.host_friendly_name.toLowerCase().includes(t) || d.accounts.some((a) => a.toLowerCase().includes(t)));
    const ordered = [...groups].sort((a, b) => a.position - b.position || a.id - b.id);
    const rows: TreeRow[] = [];
    const grouped = new Set<number>();
    for (const g of ordered) {
        const members = devices.filter((d) => g.tunnel_ids.includes(d.tunnel_id));
        for (const d of members) grouped.add(d.tunnel_id);
        const folderHit = terms.length === 0 || groupMatches(g, terms);
        const hits = terms.length === 0 ? [] : members.filter(deviceHit);
        if (!folderHit && hits.length === 0) continue;
        // 搜尋中有裝置符合 → 一定打開，至少列出符合的。資料夾本身也符合時，開關切換「只列符合的」與「整組」；
        // 只因裝置符合而打開的，開關這時不能用。
        // While searching, matching devices force the folder open with at least those devices listed. When the folder
        // matches too, its toggle switches between "only the matches" and "all of it"; opened only by its devices, the
        // toggle is off then.
        const forced = terms.length > 0 && hits.length > 0;
        const matched = terms.length > 0 && folderHit;
        const full = open.has(g.id) && (folderHit || !forced);
        const isOpen = forced || open.has(g.id);
        rows.push({ kind: "folder", group: g, open: isOpen, forced, matched, full });
        if (isOpen) for (const d of full ? members : hits) rows.push({ kind: "device", id: d.tunnel_id, parent: g.id });
    }
    const loose = devices.filter((d) => !grouped.has(d.tunnel_id) && (terms.length === 0 || deviceHit(d)));
    if (loose.length > 0) {
        rows.push({ kind: "loose", total: loose.length });
        for (const d of loose) rows.push({ kind: "device", id: d.tunnel_id, parent: null });
    }
    return rows;
}

/**
 * 樹的一頁：一頁從某個資料夾中間開始時，把那個資料夾（或「沒有分組」標題）放回最上面，才看得出這些裝置屬於誰。
 * One page of the tree: a page that starts inside a folder gets that folder (or the "no group" heading) back on top,
 * so the devices still show whose they are.
 */
export function treePage(rows: TreeRow[], page: number, size: number): TreeRow[] {
    const start = (clampPage(page, pageCount(rows.length, size)) - 1) * size;
    const slice = rows.slice(start, start + size);
    const first = slice[0];
    if (!first || first.kind !== "device") return slice;
    for (let i = start - 1; i >= 0; i--) {
        const r = rows[i];
        if (r && r.kind !== "device") return [r, ...slice];
    }
    return slice;
}
