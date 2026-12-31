"use client";

/**
 * 「金鑰」分頁：工具列一排——「清單 / 對照表」、一個搜尋框（兩種看法共用，`?q=`）、金鑰群組篩選；清單 = 一把金鑰一列
 * （所在的金鑰群組寫成籤，一把可以在好幾組），整份一起搜尋 / 分類 / 排序 / 分頁；對照表 = 金鑰 × 裝置（`DeviceMatrix`）。
 * 金鑰群組本身在「金鑰群組」分頁（`groups/page.tsx`）——多對多之後依群組分段會讓同一把金鑰重複出現。到期提醒對全部金鑰；
 * 卡片 / 列表跟著帳號（`view_modes.keys`）。還沒有金鑰時只說一句——怎麼開始在上面的「開始使用」（`KeysStart`）。
 * The Keys tab: one toolbar row — "List / Matrix", one search box (shared by both views, `?q=`), a key group filter;
 * the list = one row per key (its key groups as a chip; a key may be in several), searched / bucketed / sorted / paged
 * as one; the matrix = keys × devices (`DeviceMatrix`). Key groups themselves are the Key groups tab
 * (`groups/page.tsx`) — with many-to-many, sections by group repeated keys. The expiry notice covers every key; card /
 * list follows the account (`view_modes.keys`). With no keys this part says one line (`KeysStart` is above).
 */
import React, { useCallback, useMemo, useRef, useState } from "react";
import { HardDrive, KeyRound, Search } from "lucide-react";
import { Callout } from "@/components/ui/callout";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { ViewToggle } from "@/components/ui/ViewToggle";
import { DeviceMatrix } from "@/components/keys/DeviceMatrix";
import { FILTER_FROM } from "@/components/keys/DeviceFilter";
import { KeyCards, KeyList } from "@/components/keys/KeyList";
import { Pagination } from "@/components/ui/pagination";
import { SelectBox } from "@/components/ui/select-box";
import { usePagination } from "@/hooks/usePagination";
import { CARD_PAGE_SIZES, PAGE_SIZES, pageSlice } from "@/lib/pagination";
import { KeyColumnsPicker, useKeyColumns } from "@/components/keys/KeyColumnsPicker";
import { KeyListFilterBar, KeyListNoMatch, useKeyListFilter } from "@/components/keys/KeyListFilter";
import { useKeysArea } from "@/components/keys/KeysArea";
import { useKeysQuery, useKeysView } from "@/hooks/useKeysView";
import { useViewMode } from "@/hooks/useViewMode";
import { useI18n } from "@/lib/i18n";
import { keyGroupText } from "@/lib/groups";
import { expiryState } from "@/lib/keyExpiry";
import { matrixSearch } from "@/lib/keysSearch";
import { KEY_LIST_FILTER_FROM, keyFields } from "@/lib/userKeyList";

export default function KeysPage() {
    const { t } = useI18n();
    const { page, keyGroups, tunnelGroups, openDetails, openDevice, setDeleting } = useKeysArea();
    const [view, setView] = useKeysView();
    const top = useRef<HTMLElement>(null);
    // 金鑰多時：搜尋 / 分類 / 排序（對全部金鑰），結果整份一起分頁。/ Many keys: search, buckets and sort over every key, then one pager.
    const devicesOf = useCallback((id: number) => (page.placements.get(id) ?? []).length, [page.placements]);
    // 卡片 / 列表跟著帳號（偏好設定也能改）。/ Card / list follows the account (also in Preferences).
    const [mode, setMode] = useViewMode("keys");
    // 一個搜尋框，兩種看法共用（`?q=`）；金鑰或裝置多時才出現（框不在時打過的字不生效，否則清不掉）。
    // One search box shared by both views (`?q=`); shown with many keys or devices (its text is void while the box is gone, else it could not be cleared).
    const [q, setQ] = useKeysQuery();
    const searchShown = page.keys.length >= KEY_LIST_FILTER_FROM || page.devices.length >= FILTER_FROM;
    const query = searchShown ? q : "";
    // 清單的搜尋也看金鑰所在群組的名稱、說明、標籤，以及它所在裝置的名稱（搜群組或裝置就列出那些金鑰，數量與分類照樣對）。
    // The list's search also covers the key's group name, description and labels and the names of the devices it is on
    // (a group or a device lists those keys; counts and buckets agree).
    const groupText = useMemo(() => keyGroupText(keyGroups.groups), [keyGroups.groups]);
    const listText = useCallback(
        (id: number) => [...(groupText.get(id) ?? []), ...(page.placements.get(id) ?? []).map((p) => p.device.host_friendly_name)],
        [groupText, page.placements]
    );
    // 金鑰群組篩選：全部 / 不在任何群組 / 某一組（一把可以在好幾組）。/ Key group filter: all / in none / one group (a key may be in several).
    const [groupFilter, setGroupFilter] = useState("all");
    const known = keyGroups.groups.some((g) => String(g.id) === groupFilter);
    const scope = groupFilter === "none" ? "none" : known ? groupFilter : "all";
    const scoped = useMemo(() => {
        if (scope === "all") return page.keys;
        const inAny = new Set(keyGroups.groups.flatMap((g) => g.key_ids));
        if (scope === "none") return page.keys.filter((k) => !inAny.has(k.id));
        const members = new Set(keyGroups.groups.find((g) => String(g.id) === scope)?.key_ids ?? []);
        return page.keys.filter((k) => members.has(k.id));
    }, [scope, page.keys, keyGroups.groups]);
    const keyFilter = useKeyListFilter(scoped, devicesOf, { query, setQuery: setQ, extraOf: listText, controlsFor: page.keys.length });
    // 每把金鑰所在的群組名稱（列上的籤）。/ Each key's group names (the row's chip).
    const groupsOf = useMemo(() => {
        const m = new Map<number, string[]>();
        for (const g of keyGroups.groups) for (const id of g.key_ids) m.set(id, [...(m.get(id) ?? []), g.name]);
        return m;
    }, [keyGroups.groups]);
    const cards = mode === "card";
    const pager = usePagination(keyFilter.keys.length, {
        storageKey: cards ? "telepy.keyCardsPageSize" : "telepy.keysPageSize",
        resetKey: `${keyFilter.appliedQuery}|${keyFilter.bucket}|${keyFilter.sort}|${scope}|${cards}`,
        sizes: cards ? CARD_PAGE_SIZES : PAGE_SIZES,
    });
    const shown = pageSlice(keyFilter.keys, pager.page, pager.size);
    const { columns, setChosen } = useKeyColumns(page.keys);
    // 對照表：打裝置就篩列，打金鑰（或它的群組）就把那些金鑰當欄位。/ The matrix: a device filters rows, a key (or its group) becomes the columns.
    const matrix = useMemo(() => {
        const hit = matrixSearch(
            query,
            page.devices,
            page.keys,
            (d) => [d.host_friendly_name, ...d.accounts],
            (k) => [...keyFields(k), ...(groupText.get(k.id) ?? [])]
        );
        const rows = hit.devices ? new Set(hit.devices.map((d) => d.tunnel_id)) : null;
        return {
            columns: hit.keys,
            text: { active: query.trim() !== "", key: query, matches: (d: { tunnel_id: number }) => rows === null || rows.has(d.tunnel_id) },
        };
    }, [query, page.devices, page.keys, groupText]);
    const showKeys = (ids: number[]) => setChosen([...new Set([...columns.map((k) => k.id), ...ids])]);
    // 有能用的裝置才給「放到裝置」。/ "Put on devices" only when there is a device to put it on.
    const canPlace = page.devices.length > 0;
    const expiry = useMemo(() => {
        const states = page.keys.map((k) => expiryState(k.expires_at));
        return { expired: states.filter((s) => s === "expired").length, soon: states.filter((s) => s === "soon").length };
    }, [page.keys]);
    const loadingFirst = page.loading && page.keys.length === 0;

    return (
        <section aria-label={t("keys.title")} ref={top} className="scroll-mt-20 space-y-3">
            {/* 到期提醒：已到期的被拒絕、也從裝置移除；7 天內到期的先提醒。/ Expired keys are refused and removed; warn a week ahead. */}
            {(expiry.expired > 0 || expiry.soon > 0) && (
                <Callout tone={expiry.expired > 0 ? "danger" : "warning"}>
                    {expiry.expired > 0 && t("keys.expiry.bannerExpired", { count: expiry.expired })}
                    {expiry.expired > 0 && expiry.soon > 0 && " "}
                    {expiry.soon > 0 && t("keys.expiry.bannerSoon", { count: expiry.soon })} {t("keys.expiry.bannerHow")}
                </Callout>
            )}

            {/* 看法與群組的動作：一排。/ The view and the group actions: one row. */}
            <div className="flex flex-wrap items-center gap-2">
                <Segmented
                    size="sm"
                    aria-label={t("keys.view.aria")}
                    value={view}
                    onChange={(v) => setView(v)}
                    options={[
                        { value: "keys", icon: <KeyRound size={14} />, label: t("keys.view.keys") },
                        { value: "matrix", icon: <HardDrive size={14} />, label: t("keys.view.matrix") },
                    ]}
                />
                {searchShown && (
                    <div className="relative min-w-[min(100%,14rem)] max-w-md flex-1">
                        <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                        <Input type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("keys.search.placeholder")} aria-label={t("keys.search.placeholder")} className="h-8 pl-8" />
                    </div>
                )}
                {view === "keys" && keyGroups.groups.length > 0 && page.keys.length > 0 && (
                    <SelectBox value={scope} onValueChange={setGroupFilter} aria-label={t("keys.groupFilter.aria")} className="h-8 w-auto min-w-0 max-w-[16rem]">
                        <option value="all">{t("keys.groupFilter.all")}</option>
                        <option value="none">{t("keys.groupFilter.none")}</option>
                        {keyGroups.groups.map((g) => (
                            <option key={g.id} value={String(g.id)}>{g.name}</option>
                        ))}
                    </SelectBox>
                )}
            </div>

            {loadingFirst ? (
                <div className="flex justify-center py-12 text-muted-foreground">
                    <div className="mr-3 h-8 w-8 animate-spin rounded-full border-b-2 border-primary" />
                    {t("keys.loading")}
                </div>
            ) : view === "matrix" ? (
                <div className="space-y-3">
                    <p className="max-w-3xl text-sm text-muted-foreground">{t("keys.devicesDescription")}</p>
                    <DeviceMatrix
                        devices={page.devices}
                        keys={matrix.columns ?? columns}
                        toolbar={
                            matrix.columns ? (
                                // 欄位暫時是搜尋到的金鑰；清掉搜尋就回到自己挑的。/ Columns are the keys the search found for now; clearing it restores the chosen ones.
                                <span className="text-xs text-muted-foreground">{t("keys.matrix.searchColumns", { count: matrix.columns.length })}</span>
                            ) : (
                                <KeyColumnsPicker keys={page.keys} columns={columns} onChange={setChosen} />
                            )
                        }
                        tunnelGroups={tunnelGroups.groups}
                        pending={page.pending}
                        syncing={page.syncs.waits}
                        locked={page.devicesBehind}
                        onToggle={page.toggle}
                        onSync={page.syncDevice}
                        onManage={(d) => openDevice(d.tunnel_id)}
                        text={matrix.text}
                        onShowKeys={showKeys}
                        searchColumns={matrix.columns !== null}
                    />
                </div>
            ) : page.keys.length === 0 ? (
                // 怎麼開始在上面的「開始使用」；這裡只說清單是空的。/ How to start is the block above; this only says the list is empty.
                <p className="rounded-xl border border-dashed border-border px-4 py-8 text-center text-sm text-muted-foreground">{t("keys.emptyTitle")}</p>
            ) : (
                <div className="space-y-3">
                    <KeyListFilterBar filter={keyFilter} trailing={<ViewToggle value={mode} onChange={setMode} />} />
                    {shown.length > 0 &&
                        (cards ? (
                            <KeyCards keys={shown} placements={page.placements} groupsOf={groupsOf} onDetails={(k) => openDetails(k.id)} onPlace={canPlace ? (k) => openDetails(k.id, "devices") : undefined} onDevices={(k) => openDetails(k.id, "devices")} onDelete={setDeleting} onDevice={openDevice} />
                        ) : (
                            <KeyList keys={shown} placements={page.placements} groupsOf={groupsOf} onDetails={(k) => openDetails(k.id)} onPlace={canPlace ? (k) => openDetails(k.id, "devices") : undefined} onDevices={(k) => openDetails(k.id, "devices")} onDelete={setDeleting} />
                        ))}
                    <Pagination pager={pager} anchor={top} />
                    {/* 搜尋 / 分類 / 群組篩選之後一把都沒有：說一句並給「清除」。/ Nothing after search / bucket / group: say so with "Clear". */}
                    {(keyFilter.filtering || scope !== "all") && keyFilter.keys.length === 0 && (
                        <KeyListNoMatch
                            filter={{
                                ...keyFilter,
                                reset: () => {
                                    keyFilter.reset();
                                    setGroupFilter("all");
                                },
                            }}
                        />
                    )}
                </div>
            )}
        </section>
    );
}
