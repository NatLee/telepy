/**
 * 金鑰頁的一個搜尋框（清單與對照表共用，網址 `?q=`）在對照表上怎麼用（純函式，`keysSearch.test.ts` 有測試）：
 * 打的是裝置（名稱、帳號）就只留那些列；打的是金鑰（名稱、註解、指紋、所在群組……）就把那些金鑰當欄位——列不篩；
 * 兩邊都中就兩邊都用；都沒中就沒有列（「沒有符合的」）。清掉搜尋，欄位回到自己挑的。
 * How the keys page's one search box (shared by the list and the matrix, `?q=` in the URL) applies to the matrix
 * (pure, tested in `keysSearch.test.ts`): text that names devices (name, accounts) keeps only those rows; text that
 * names keys (name, comment, fingerprint, its group…) makes those keys the columns — rows unfiltered; both hit, both
 * apply; neither, no rows ("nothing matches"). Clearing the search puts the chosen columns back.
 */
import { fieldsMatch, queryTerms } from "./keyRows.ts";

type Field = string | number | null | undefined;

export interface MatrixSearch<D, K> {
    /** 要顯示的裝置（null = 不篩）。/ The devices to show (null = all). */
    devices: D[] | null;
    /** 當欄位的金鑰（null = 自己挑的欄位）。/ The keys to show as columns (null = the chosen columns). */
    keys: K[] | null;
}

export function matrixSearch<D, K>(query: string, devices: D[], keys: K[], deviceFields: (d: D) => Field[], keyFields: (k: K) => Field[]): MatrixSearch<D, K> {
    const terms = queryTerms(query);
    if (terms.length === 0) return { devices: null, keys: null };
    const deviceHits = devices.filter((d) => fieldsMatch(deviceFields(d), terms));
    const keyHits = keys.filter((k) => fieldsMatch(keyFields(k), terms));
    return {
        devices: deviceHits.length > 0 || keyHits.length === 0 ? deviceHits : null,
        keys: keyHits.length > 0 ? keyHits : null,
    };
}

/**
 * 某台裝置上「需要處理、但不是欄位」的金鑰（列上提醒，按一下加進欄位）——以前「需要處理」把它們也算進去，畫面上卻找不到。
 * The keys on a device that need attention but are not columns (flagged on the row, one click adds them) — "needs
 * attention" used to count them while nothing on screen showed them.
 */
export function hiddenProblemKeys<T extends { user_key_id: number }>(deviceKeys: T[], columnIds: ReadonlySet<number>, needsAttention: (k: T) => boolean): number[] {
    return deviceKeys.filter((k) => !columnIds.has(k.user_key_id) && needsAttention(k)).map((k) => k.user_key_id);
}
