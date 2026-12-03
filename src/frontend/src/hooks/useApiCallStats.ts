/**
 * 呼叫量圖表的資料（`GET /api/auth/tokens/calls/stats`）：範圍跟活動清單一樣（自己的 / 全站、哪一個憑證、哪個人），
 * 另外選看多久。`refreshKey` 變了就重抓（清單按重新整理時）。
 * The call volume chart's data: the same scope as the activity list (mine / everyone, one credential, one person)
 * plus how far back. A changed `refreshKey` refetches (the list's Refresh).
 */
import { useEffect, useState } from "react";
import { apiFetch } from "@/lib/api";
import { RANGE_DAYS, type ApiCallStats, type StatRange } from "@/lib/apiCallStats";

export function useApiCallStats({ all, credFilter, userFilter, range, refreshKey }: { all: boolean; credFilter: string; userFilter: string; range: StatRange; refreshKey: number }) {
    const [stats, setStats] = useState<ApiCallStats | null>(null);
    const [failed, setFailed] = useState(false);
    const [fetchedAt, setFetchedAt] = useState<Date | null>(null);

    useEffect(() => {
        let cancelled = false;
        (async () => {
            try {
                const qs = new URLSearchParams({ days: String(RANGE_DAYS[range]) });
                if (all) qs.set("scope", "all");
                const [kind, id] = credFilter.split(":");
                if (kind === "token" && id) qs.set("token_id", id);
                if (kind === "grant" && id) qs.set("grant_id", id);
                if (all && /^\d+$/.test(userFilter)) qs.set("user_id", userFilter);
                const res = await apiFetch(`/api/auth/tokens/calls/stats?${qs.toString()}`);
                if (!res.ok) throw new Error(String(res.status));
                const data = (await res.json()) as ApiCallStats;
                if (cancelled) return;
                setStats(data);
                setFetchedAt(new Date());
                setFailed(false);
            } catch {
                if (!cancelled) setFailed(true);
            }
        })();
        return () => {
            cancelled = true;
        };
    }, [all, credFilter, userFilter, range, refreshKey]);

    return { stats, failed, fetchedAt };
}
