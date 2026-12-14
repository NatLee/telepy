/**
 * 金鑰頁的清單金鑰很多時：搜尋、分類（附數量）與排序，永遠對全部金鑰做；結果再依金鑰群組分段、每段各自分頁
 * （`GroupedKeys`）。金鑰少時控制項不出現、順序不變。外觀對齊 DeviceFilter。
 * The keys list with many keys: search, buckets with counts and sort, always over every key; the result is then
 * sectioned by key group and each section paged on its own (`GroupedKeys`). With few keys nothing appears and the
 * order is unchanged. Looks like DeviceFilter.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useCallback, useDeferredValue, useMemo, useState } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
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
 * `cards` = 卡片檢視：每頁 12 / 24 / 48 / 96 張（1–3 欄剛好排滿），每頁張數另記在 `telepy.keyCardsPageSize`。
 * `cards` = the card view: 12 / 24 / 48 / 96 per page (fills 1–3 columns), kept in `telepy.keyCardsPageSize`.
 */
/** `extraOf(id)` = 也算進搜尋的文字（所在群組的名稱、說明、標籤）。/ `extraOf(id)` = more text searched (the key group's name, description, labels). */
export function useKeyListFilter(keys: UserKey[], devicesOf: (id: number) => number, extraOf?: (id: number) => readonly string[]) {
    const { locale } = useI18n();
    const [query, setQuery] = useState("");
    const deferred = useDeferredValue(query);
    const [bucket, setBucket] = useState<KeyListBucket>("all");
    const [sort, setSort] = useState<KeyListSort>("recent");
    const showControls = keys.length >= KEY_LIST_FILTER_FROM;

    const result = useMemo(() => {
        // 金鑰少：不篩選、不排序（維持原本的順序）。/ Few keys: no filtering, original order.
        if (!showControls) return { keys, counts: { all: keys.length, placed: 0, unplaced: 0, unused: 0 }, bucket: "all" as KeyListBucket };
        const r = filterKeys(keys, deferred, bucket, sort, devicesOf, locale, extraOf);
        // 選的分類變空了就退回全部。/ Fall back to "all" when the chosen bucket empties.
        if (bucket !== "all" && r.counts[bucket] === 0) return { ...filterKeys(keys, deferred, "all", sort, devicesOf, locale, extraOf), bucket: "all" as KeyListBucket };
        return { ...r, bucket };
    }, [keys, deferred, bucket, sort, devicesOf, locale, showControls, extraOf]);

    const filtering = showControls && (deferred.trim() !== "" || result.bucket !== "all");
    const reset = useCallback(() => {
        setQuery("");
        setBucket("all");
    }, []);

    return {
        query,
        setQuery,
        bucket: result.bucket,
        setBucket,
        sort,
        setSort,
        counts: result.counts,
        /** 符合條件、排好序的全部金鑰（還沒分段、分頁）。/ Every matching key, sorted (not yet sectioned or paged). */
        keys: result.keys,
        /** 實際生效的搜尋字（延後一拍）。/ The search text in effect (deferred). */
        appliedQuery: showControls ? deferred : "",
        filtering,
        reset,
        showControls,
        total: keys.length,
    };
}

export type KeyListFilterState = ReturnType<typeof useKeyListFilter>;

/** `trailing` = 這一排最右邊的東西（卡片 / 列表切換）；金鑰少、沒有搜尋列時它自己靠右一排。
 *  `trailing` = what sits at the right end of the row (the card / list toggle); with few keys and no search it gets a row of its own, right-aligned. */
export function KeyListFilterBar({ filter, trailing }: { filter: KeyListFilterState; trailing?: React.ReactNode }) {
    const { t } = useI18n();
    if (!filter.showControls) return trailing ? <div className="mb-3 flex justify-end">{trailing}</div> : null;
    const shown = BUCKETS.filter((b) => b.value === "all" || filter.counts[b.value] > 0 || filter.bucket === b.value);
    return (
        <div className="@container mb-3">
        <div className="flex flex-wrap items-center gap-2">
            <div className="relative min-w-[12rem] max-w-md flex-1">
                <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                <Input
                    type="search"
                    value={filter.query}
                    onChange={(e) => filter.setQuery(e.target.value)}
                    placeholder={t("keys.list.search")}
                    aria-label={t("keys.list.search")}
                    className="h-8 pl-8"
                />
            </div>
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
