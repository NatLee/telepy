/**
 * 呼叫量圖表的純函式：後端給的是「有呼叫的 UTC 小時」（`GET /api/auth/tokens/calls/stats`），這裡把它排進看的人當地
 * 時間的格子——24 小時 = 24 個小時格，7 / 30 / 90 天 = 當地的日格——沒有呼叫的格子補 0，並算合計與縱軸上限。
 * `apiCallStats.test.ts` 有測試。
 * Pure helpers for the call volume chart: the backend sends the UTC hours that had calls; these put them into buckets
 * in the viewer's local time (24 h = 24 hour buckets, 7 / 30 / 90 days = local days), fill the empty ones with 0, and
 * work out totals and the axis top.
 */

export interface StatHour {
    /** `2026-12-03T08:00:00Z` */
    hour: string;
    calls: number;
    errors: number;
}

export interface StatRoute {
    method: string;
    route: string;
    calls: number;
    errors: number;
    avg_ms: number;
    max_ms: number;
}

export interface ApiCallStats {
    days: number;
    hours: StatHour[];
    totals: { calls: number; errors: number };
    routes: StatRoute[];
    /** 現在生效的站台設定。/ The site settings in force. */
    limits: { rows_per_credential: number; rows_total?: number; detail_days: number; hourly_days: number };
    /** 只在選了一個憑證時有；`full` = 它已經到自己的上限。/ Only with one credential picked; `full` = it is at its own cap. */
    detail: { rows: number; oldest_at: string | null; full?: boolean } | null;
    /** 全站明細的狀況（管理員才有）；`full` = 到了全站上限。/ The site-wide detail (admins only); `full` = at the site cap. */
    site?: { rows: number; full: boolean } | null;
}

export const STAT_RANGES = ["24h", "7d", "30d", "90d"] as const;
export type StatRange = (typeof STAT_RANGES)[number];

/** 這個範圍要跟後端要幾天。/ The days to ask the backend for. */
export const RANGE_DAYS: Record<StatRange, number> = { "24h": 1, "7d": 7, "30d": 30, "90d": 90 };

export interface StatBucket {
    start: Date;
    /** 這一格是一小時還是一天。/ Whether the bucket is an hour or a day. */
    unit: "hour" | "day";
    /** 併了幾格（窄畫面把幾天併成一根）；沒併 = 1。/ How many buckets were joined (narrow screens join days into one bar); 1 = none. */
    span?: number;
    /** 併起來的最後一格的起點。/ The start of the last bucket joined. */
    last?: Date;
    calls: number;
    errors: number;
}

/** 這個範圍的空格子，舊的在前；最後一格包含 `now`。/ The range's empty buckets, oldest first; the last one holds `now`. */
export function emptyBuckets(range: StatRange, now: Date): StatBucket[] {
    if (range === "24h") {
        const end = new Date(now);
        end.setMinutes(0, 0, 0);
        return Array.from({ length: 24 }, (_, i) => ({ start: new Date(end.getTime() - (23 - i) * 3_600_000), unit: "hour" as const, calls: 0, errors: 0 }));
    }
    const n = RANGE_DAYS[range];
    // 用年月日建構，日光節約時間換日也對。/ Built from the calendar date, so daylight-saving days stay right.
    return Array.from({ length: n }, (_, i) => ({ start: new Date(now.getFullYear(), now.getMonth(), now.getDate() - (n - 1 - i)), unit: "day" as const, calls: 0, errors: 0 }));
}

/** 把每小時的數字加進對應的格子；範圍之外的丟掉。/ Add the hourly numbers to their buckets; anything outside the range is dropped. */
export function bucketize(hours: readonly StatHour[], range: StatRange, now: Date): StatBucket[] {
    const buckets = emptyBuckets(range, now);
    const starts = buckets.map((b) => b.start.getTime());
    for (const h of hours) {
        const t = Date.parse(h.hour);
        if (Number.isNaN(t) || t < starts[0] || t > now.getTime()) continue;
        // 最後一個起點 ≤ t 的格子。/ The last bucket starting at or before t.
        let i = starts.length - 1;
        while (i > 0 && starts[i] > t) i--;
        buckets[i].calls += h.calls;
        buckets[i].errors += h.errors;
    }
    return buckets;
}

/** 一根長條最窄多寬（含間隙），再窄就把格子併起來。/ The narrowest a column may be (gap included) before buckets are joined. */
export const MIN_COLUMN_PX = 5;

/** 這個寬度放得下幾格就併成幾格：每 `size` 格併成一根（從最新的往回數，所以最後一根永遠到今天）。
 *  Join buckets so they fit the width: `size` buckets per bar, counted back from the newest so the last bar always ends today. */
export function fitBuckets(buckets: readonly StatBucket[], widthPx: number): StatBucket[] {
    const fit = Math.max(1, Math.floor(widthPx / MIN_COLUMN_PX));
    const size = Math.ceil(buckets.length / fit);
    if (size <= 1 || widthPx <= 0) return [...buckets];
    const out: StatBucket[] = [];
    for (let end = buckets.length; end > 0; end -= size) {
        const part = buckets.slice(Math.max(0, end - size), end);
        out.unshift({ start: part[0].start, unit: part[0].unit, span: part.length, last: part[part.length - 1].start, calls: part.reduce((a, b) => a + b.calls, 0), errors: part.reduce((a, b) => a + b.errors, 0) });
    }
    return out;
}

export function bucketTotals(buckets: readonly StatBucket[]): { calls: number; errors: number } {
    return buckets.reduce((a, b) => ({ calls: a.calls + b.calls, errors: a.errors + b.errors }), { calls: 0, errors: 0 });
}

/** 縱軸上限：比最大值大的「好看」數字（1 / 2 / 5 × 10^n），最少 4，所以半高的格線是整數。/ The axis top: a round number (1 / 2 / 5 × 10^n) at or above the largest value, at least 4, so the half-height gridline is whole. */
export function niceMax(max: number): number {
    if (max <= 4) return 4;
    const pow = 10 ** Math.floor(Math.log10(max));
    for (const m of [1, 2, 5, 10]) if (m * pow >= max) return m * pow;
    return 10 * pow;
}

/** 大數字縮短：1,234 → 1.2K、86,400 → 86K、2,592,000 → 2.6M（軸上用；精確值在提示與表格）。/ Short big numbers for the axis; exact values are in the tooltip and the table. */
export function shortCount(n: number): string {
    if (n < 1000) return String(n);
    const [v, unit] = n < 1_000_000 ? [n / 1000, "K"] : [n / 1_000_000, "M"];
    return `${v < 10 ? Math.round(v * 10) / 10 : Math.round(v)}${unit}`;
}
