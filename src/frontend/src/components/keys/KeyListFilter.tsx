/**
 * 「金鑰」分頁清單的篩選：搜尋字從外面來（頁面上方共用的搜尋框，`?q=`，有字就套用）；分類與排序在金鑰多時才出現（看全部金鑰
 * 的數量）。結果整份一起分頁（`page.tsx`）。金鑰少時控制項不出現、順序不變。外觀對齊 DeviceFilter。
 * The Keys tab list's filter: the search text comes from outside (the page's shared box, `?q=`; applied whenever it has
 * text); buckets and sort appear with many keys (by the whole key count). The result is paged as one (`page.tsx`).
 * With few keys nothing appears and the order is unchanged. Looks like DeviceFilter.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useCallback, useDeferredValue, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { SelectBox } from "@/components/ui/select-box";
import { Segmented } from "@/components/ui/segmented";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";
import type { UserKey } from "@/types/keys";
import { filterKeys, KEY_LIST_FILTER_FROM, type KeyListBucket, type KeyListSort } from "@/lib/userKeyList";

const BUCKETS: { value: KeyListBucket; label: TranslationKey }[] = [
    { value: "all", label: "keys.list.bucket.all" },
    { value: "placed", label: "keys.list.bucket.placed" },
    { value: "unplaced", label: "keys.list.bucket.unplaced" },
    { value: "unused", label: "keys.list.bucket.unused" },
];

const SORTS: { value: KeyListSort; label: TranslationKey }[] = [
    { value: "recent", label: "keys.list.sort.recent" },
    { value: "name", label: "keys.list.sort.name" },
    { value: "newest", label: "keys.list.sort.newest" },
];

/**
 * 金鑰清單的篩選。搜尋字從外面來（頁面上方那一個搜尋框，`?q=`，有字就套用）；分類與排序在金鑰多時才出現。
 * `extraOf(id)` = 也算進搜尋的文字（所在群組的名稱、說明、標籤，所在裝置的名稱）。
 * The key list's filter. The search text comes from outside (the page's one search box, `?q=`; applied whenever it
 * has text); buckets and sort appear with many keys. `extraOf(id)` = more text searched (the key group's name,
 * description and labels, the names of the devices it is on).
 */
export function useKeyListFilter(
    keys: UserKey[],
    devicesOf: (id: number) => number,
    opts: { query: string; setQuery: (q: string) => void; extraOf?: (id: number) => readonly string[]; controlsFor?: number }
) {
    const { locale } = useI18n();
    const { query, setQuery, extraOf } = opts;
    const deferred = useDeferredValue(query);
    const [bucket, setBucket] = useState<KeyListBucket>("all");
    const [sort, setSort] = useState<KeyListSort>("recent");
    // 分類 / 排序出不出現看全部金鑰的數量（`controlsFor`），不看群組篩選後剩幾把——不然選一組就把分類打回全部。
    // Buckets / sort show by the whole key count (`controlsFor`), not what a group filter left — else picking a group reset the bucket.
    const showControls = (opts.controlsFor ?? keys.length) >= KEY_LIST_FILTER_FROM;
    const searching = deferred.trim() !== "";

    const result = useMemo(() => {
        // 金鑰少又沒在搜尋：不篩選、不排序（維持原本的順序）。/ Few keys and no search: no filtering, original order.
        if (!showControls && !searching) return { keys, counts: { all: keys.length, placed: 0, unplaced: 0, unused: 0 }, bucket: "all" as KeyListBucket };
        // 分類只在控制項出現時算數。/ The bucket counts only while its control shows.
        const wanted: KeyListBucket = showControls ? bucket : "all";
        const r = filterKeys(keys, deferred, wanted, sort, devicesOf, locale, extraOf);
        // 選的分類變空了就退回全部。/ Fall back to "all" when the chosen bucket empties.
        if (wanted !== "all" && r.counts[wanted] === 0) return { ...filterKeys(keys, deferred, "all", sort, devicesOf, locale, extraOf), bucket: "all" as KeyListBucket };
        return { ...r, bucket: wanted };
    }, [keys, deferred, bucket, sort, devicesOf, locale, showControls, searching, extraOf]);

    const filtering = searching || result.bucket !== "all";
    const reset = useCallback(() => {
        setQuery("");
        setBucket("all");
    }, [setQuery]);

    return {
        bucket: result.bucket,
        setBucket,
        sort,
        setSort,
        counts: result.counts,
        /** 符合條件、排好序的全部金鑰（還沒分段、分頁）。/ Every matching key, sorted (not yet sectioned or paged). */
        keys: result.keys,
        /** 實際生效的搜尋字（延後一拍）。/ The search text in effect (deferred). */
        appliedQuery: deferred,
        filtering,
        reset,
        showControls,
        total: keys.length,
    };
}

export type KeyListFilterState = ReturnType<typeof useKeyListFilter>;

/** 分類與排序（搜尋框在頁面上方，兩種看法共用）。`trailing` = 這一排最右邊的東西（卡片 / 列表切換）；金鑰少時它自己靠右一排。
 *  Buckets and sort (the search box is at the top of the page, shared by both views). `trailing` = what sits at the
 *  right end of the row (the card / list toggle); with few keys it gets a row of its own, right-aligned. */
export function KeyListFilterBar({ filter, trailing }: { filter: KeyListFilterState; trailing?: React.ReactNode }) {
    const { t } = useI18n();
    if (!filter.showControls) return trailing ? <div className="mb-3 flex justify-end">{trailing}</div> : null;
    const shown = BUCKETS.filter((b) => b.value === "all" || filter.counts[b.value] > 0 || filter.bucket === b.value);
    return (
        <div className="@container mb-3">
        <div className="flex flex-wrap items-center gap-2">
            {/* 分類：這一排不夠寬時是一行下拉（分段在日文裡比畫面寬，會把整頁撐出橫向捲動）。看的是這一排的寬度而不是視窗：
                820px 的視窗扣掉側欄、再放大顯示，視窗算「桌面」但這一排放不下四段。
                Buckets: a one-line select when this row is too narrow (the segments are wider than the screen in Japanese and
                pushed the page sideways). Decided by the row's width, not the window's: an 820px window less the sidebar, at
                a larger display size, counts as desktop while the row cannot hold four segments. */}
            {shown.length > 1 && (
                <>
                    <Segmented
                        size="sm"
                        value={filter.bucket}
                        onChange={filter.setBucket}
                        aria-label={t("keys.list.bucketAria")}
                        className="hidden @3xl:inline-flex"
                        options={shown.map((b) => ({ value: b.value, label: `${t(b.label)} (${filter.counts[b.value]})` }))}
                    />
                    <SelectBox
                        value={filter.bucket}
                        onValueChange={(v) => filter.setBucket(v as KeyListBucket)}
                        aria-label={t("keys.list.bucketAria")}
                        className="w-auto min-w-0 @3xl:hidden h-8"
                    >
                        {shown.map((b) => (
                            <option key={b.value} value={b.value}>
                                {`${t(b.label)} (${filter.counts[b.value]})`}
                            </option>
                        ))}
                    </SelectBox>
                </>
            )}
            <SelectBox value={filter.sort} onValueChange={(v) => filter.setSort(v as KeyListSort)} aria-label={t("keys.list.sort")} className="w-auto h-8">
                {SORTS.map((s) => (
                    <option key={s.value} value={s.value}>
                        {t(s.label)}
                    </option>
                ))}
            </SelectBox>
            {trailing && <div className="ml-auto">{trailing}</div>}
        </div>
        </div>
    );
}

/** 搜尋 / 分類之後一個都沒有：說一句並給「清除」。/ Nothing left after search / bucket: say so, with "Clear". */
export function KeyListNoMatch({ filter }: { filter: KeyListFilterState }) {
    const { t } = useI18n();
    return (
        <p className="flex flex-wrap items-center justify-center gap-x-2 rounded-xl border border-dashed border-border px-4 py-6 text-center text-sm text-muted-foreground">
            <NoMatch as="span">{t("keys.rows.noMatch")}</NoMatch>
            <Button variant="ghost" size="xs" className="text-primary hover:text-primary" onClick={filter.reset}>
                {t("keys.rows.clearFilter")}
            </Button>
        </p>
    );
}
