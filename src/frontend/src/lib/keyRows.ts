/**
 * 裝置金鑰面板的列篩選（純函式）：authorized_keys 可能有幾百行，要能搜尋、分類（附數量）、分批顯示、批次勾選移除。
 * Pure helpers for the device-key panel's rows: an authorized_keys file can hold hundreds of keys, so rows are
 * searched, bucketed (with counts), shown in pages and selected in bulk for removal.
 */
import type { DeviceKeyEntry, DeviceKeys, DevicePerson, ViewAccount, ViewRow } from "@/types/keys";

/** 全部 / 在清單上 / 不是 Telepy 放的 / 需要處理。/ All, on the list, not from Telepy, needs attention. */
export type RowBucket = "all" | "list" | "other" | "attention";

/** 整個面板這麼多列以上才顯示搜尋 / 分類。/ Show the filter bar from this many rows in the panel. */
export const ROW_FILTER_FROM = 8;
/** 每個帳號先顯示幾列。/ Rows shown per account before "show more". */
export const ROWS_COLLAPSED = 10;
/** 「再顯示」一次加幾列。/ Rows added per "show more". */
export const ROWS_STEP = 50;

/**
 * 金鑰擁有者的帳號停用時，這一列要說什麼：`removing` = Telepy 裝的、正在從裝置拿掉；`manual` = 有人手動貼進檔案的，
 * Telepy 不會動，管理者要自己按移除；其他 = 不用說。
 * What a row says when its key owner's account is disabled: `removing` = Telepy installed it and is taking it off;
 * `manual` = pasted into the file by hand, Telepy leaves it, a manager has to remove it; otherwise nothing.
 */
export type OwnerDisabledNote = "removing" | "manual" | null;

export function ownerDisabledNote(r: Pick<ViewRow, "state" | "owner_disabled">): OwnerDisabledNote {
    if (!r.owner_disabled) return null;
    if (r.state === "removing") return "removing";
    if (r.state === "manual") return "manual";
    return null;
}

/**
 * 清單上、但沒裝到任何帳號的：擁有者停用的（灰掉，重新啟用就回來）與其他（擁有者在這台還沒有帳號）分開。
 * Listed keys in no account, split into those whose owner is disabled (greyed, back on re-enable) and the rest.
 */
export function splitUnplaced(entries: DeviceKeyEntry[]): { suspended: DeviceKeyEntry[]; unplaced: DeviceKeyEntry[] } {
    const none = entries.filter((e) => e.targets.length === 0);
    return { suspended: none.filter((e) => e.owner_disabled), unplaced: none.filter((e) => !e.owner_disabled) };
}

export function inBucket(r: ViewRow, bucket: RowBucket, online: boolean): boolean {
    switch (bucket) {
        case "all":
            return true;
        case "list":
            return r.on_list;
        case "other":
            return r.state === "manual" || r.state === "unknown";
        case "attention":
            return r.state === "error" || r.state === "removing" || r.state === "invalid" || (r.state === "pending" && online) || ownerDisabledNote(r) === "manual";
    }
}

/** 有幾個帳號要有人看一下：上次沒有同步好、檔案讀不到，或有金鑰裝不上去。/ How many accounts somebody has to look at: not synced properly the last time, a file that can't be read, or a key that didn't get there. */
export function accountsFailed({ view, sync }: Pick<DeviceKeys, "view" | "sync">): number {
    const broken = view.accounts.filter((a) => a.error || a.rows.some((r) => r.state === "error"));
    return new Set([...sync.filter((s) => !s.ok), ...broken].map((a) => a.username)).size;
}

/** 查詢字串拆成小寫詞；每個詞都要出現（AND）。/ Lower-cased words, all of which must match. */
export function queryTerms(query: string): string[] {
    return query.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

/** 每個詞都出現在這些欄位裡嗎（不分大小寫）。/ Whether every term appears in the fields (case-insensitive). */
export function fieldsMatch(fields: (string | number | null | undefined)[], terms: string[]): boolean {
    if (terms.length === 0) return true;
    const text = fields
        .filter((f) => f !== null && f !== undefined && f !== "")
        .join("\n")
        .toLowerCase();
    return terms.every((t) => text.includes(t));
}

export function rowMatches(r: ViewRow, terms: string[]): boolean {
    return fieldsMatch([r.name, r.owner, r.comment, r.fingerprint, r.key_type, r.bits, r.options, r.raw, r.error, ...(r.device_of ?? []).map((d) => d.name)], terms);
}

/** 能從裝置移除的列：不是 Telepy 放的、有指紋（後端也會擋服務金鑰與清單上的）。 */
export function isRemovable(r: ViewRow): boolean {
    return (r.state === "manual" || r.state === "unknown") && !!r.fingerprint;
}

export type BucketCounts = Record<RowBucket, number>;

export interface FilteredAccount {
    account: ViewAccount;
    /** 符合搜尋與分類的列（保持後端順序）。/ Matching rows, in server order. */
    rows: ViewRow[];
}

/**
 * 套用搜尋與分類。數量依搜尋算（分類鈕上的數字 = 搜尋結果裡各類有幾列）。
 * Applies the query and the bucket; bucket counts reflect the query.
 */
export function filterAccounts(accounts: ViewAccount[], query: string, bucket: RowBucket, online: boolean): { accounts: FilteredAccount[]; counts: BucketCounts; total: number } {
    const terms = queryTerms(query);
    const counts: BucketCounts = { all: 0, list: 0, other: 0, attention: 0 };
    let total = 0;
    const out = accounts.map((account) => {
        const rows: ViewRow[] = [];
        for (const r of account.rows) {
            total++;
            if (!rowMatches(r, terms)) continue;
            counts.all++;
            if (inBucket(r, "list", online)) counts.list++;
            if (inBucket(r, "other", online)) counts.other++;
            if (inBucket(r, "attention", online)) counts.attention++;
            if (inBucket(r, bucket, online)) rows.push(r);
        }
        return { account, rows };
    });
    return { accounts: out, counts, total };
}

/** 先顯示幾列：只差一兩列就全部顯示，不要出現「再顯示 1 列」。/ Rows to render; never leave just one or two behind. */
export function visibleCount(total: number, limit: number): number {
    return total <= limit + 2 ? total : limit;
}

/** 「全部顯示」的上限（再多就請先搜尋）。/ "Show all" is offered up to this many rows. */
export const SHOW_ALL_MAX = 1000;

/** 選取的鍵：`帳號\n指紋`。/ Selection key. */
export function selectionKey(username: string, fingerprint: string): string {
    return `${username}\n${fingerprint}`;
}

/** 把選取依帳號分組（批次移除一個帳號一個請求）。/ Groups the selection by account (one request each). */
export function groupSelection(selected: Iterable<string>): Map<string, string[]> {
    const out = new Map<string, string[]>();
    for (const k of selected) {
        const i = k.indexOf("\n");
        if (i < 0) continue;
        const user = k.slice(0, i);
        const list = out.get(user) ?? [];
        list.push(k.slice(i + 1));
        out.set(user, list);
    }
    return out;
}

/** 選取裡還能移除的（重新整理後消失或變成清單上的就不算）。/ The selection minus rows that are gone or no longer removable. */
export function liveSelection(selected: Set<string>, accounts: ViewAccount[]): Set<string> {
    if (selected.size === 0) return selected;
    const live = new Set<string>();
    for (const a of accounts) {
        for (const r of a.rows) {
            if (isRemovable(r) && selected.has(selectionKey(a.username, r.fingerprint!))) live.add(selectionKey(a.username, r.fingerprint!));
        }
    }
    return live.size === selected.size ? selected : live;
}

/**
 * 一個帳號卡裡的列依「誰的」分段：Telepy 服務（這條通道自己的金鑰，跟任何人無關，自成一段）→ 你的 → 每個別人一段（他怎麼拿到這條通道：`person`，找不到 = 已經沒有
 * 存取權）→ 不是 Telepy 加的（沒有擁有者的列）。只有一段時畫面照舊不加段落標題（`sectioned` = false）。
 * 每段裡照原本的順序。
 * (Tunnel device keys come right after yours, in a section of their own: they stand for a computer, not a person.)
 * One account card's rows in sections by whose they are: the Telepy service (this tunnel's own key, nobody's, a section
 * of its own; user, 2026-12-15) → yours → one per other person (how
 * they have this tunnel: `person`; none = no access any more) → not added by Telepy (rows without an owner). With one
 * section only there are no headers (`sectioned` = false). Rows keep their order inside a section.
 */
export interface RowSection {
    key: string;
    kind: "service" | "mine" | "device" | "person" | "unmanaged";
    owner: string | null;
    person: DevicePerson | null;
    rows: ViewRow[];
}

export function rowSections(rows: ViewRow[], people: DevicePerson[]): { sections: RowSection[]; sectioned: boolean } {
    // 某條通道的裝置金鑰：自成一段（它代表的是那台電腦能登入，不是某個人）——就算它也登記成某人的個人金鑰。
    // A tunnel's device key: a section of its own (it means that computer can sign in, not a person) — even when it is
    // also registered as someone's personal key.
    const isDevice = (r: ViewRow) => r.state !== "service" && (r.device_of?.length ?? 0) > 0;
    const devices = rows.filter(isDevice);
    rows = rows.filter((r) => !isDevice(r));
    const service = rows.filter((r) => r.state === "service");
    const mine = rows.filter((r) => r.state !== "service" && r.mine);
    // 手動貼進檔案的（manual / unknown）就算認得是誰的，也不是經由分享加的：歸到「不是 Telepy 加的」。
    // Hand-added lines (manual / unknown) are not added through a share even when the owner is known: "not added by Telepy".
    const viaTelepy = (r: ViewRow) => r.state !== "manual" && r.state !== "unknown" && r.state !== "invalid";
    const others = rows.filter((r) => r.state !== "service" && !r.mine && r.owner && viaTelepy(r));
    const unmanaged = rows.filter((r) => r.state !== "service" && !r.mine && (!r.owner || !viaTelepy(r)));
    const owners = [...new Set(others.map((r) => r.owner as string))].sort((a, b) => a.localeCompare(b));
    const sections: RowSection[] = [];
    if (service.length) sections.push({ key: "service", kind: "service", owner: null, person: null, rows: service });
    if (mine.length) sections.push({ key: "mine", kind: "mine", owner: null, person: null, rows: mine });
    if (devices.length) sections.push({ key: "devices", kind: "device", owner: null, person: null, rows: devices });
    for (const o of owners) sections.push({ key: `p:${o}`, kind: "person", owner: o, person: people.find((p) => p.username === o) ?? null, rows: others.filter((r) => r.owner === o) });
    if (unmanaged.length) sections.push({ key: "unmanaged", kind: "unmanaged", owner: null, person: null, rows: unmanaged });
    return { sections, sectioned: sections.length > 1 };
}

/** 一次請求最多移除幾把金鑰（與後端 `api/device_keys.rs` 的 `MAX_BATCH` 相同，`keyRows.test.ts` 對著 Rust 檢查）。
 *  How many keys one removal request may carry (the backend's `MAX_BATCH`; keyRows.test.ts checks it against the Rust). */
export const MAX_REMOVE_BATCH = 10_000;

/** 把清單切成每批最多 `size` 個（照原順序）；超過上限的批次移除就分幾次送。/ Split a list into batches of at most
 *  `size`, in order; a bulk removal past the limit is sent in several requests. */
export function batches<T>(items: readonly T[], size: number): T[][] {
    const out: T[][] = [];
    const step = Math.max(1, Math.floor(size));
    for (let i = 0; i < items.length; i += step) out.push(items.slice(i, i + step));
    return out;
}
