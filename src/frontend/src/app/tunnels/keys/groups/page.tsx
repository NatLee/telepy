"use client";

/**
 * 「金鑰群組」分頁：每個群組一張流向卡（`KeyGroupList` → `KeyGroupCard`：金鑰 → 授予給 → 到達的裝置，授予 / 編輯 / 刪除），上面一排是搜尋
 * （群組多時）、「金鑰群組怎麼運作」與「新增群組」。一把金鑰可以在好幾組（多對多），所以群組跟金鑰清單分開放：金鑰一把一列
 * 在「金鑰」分頁。還沒有群組時說它是做什麼的，並給新增與說明。
 * The Key groups tab: one flow card per group (`KeyGroupList` → `KeyGroupCard`: keys → given to → devices reached;
 * give / edit / delete), with a row above for the search (with many groups), "How key groups work" and "New group".
 * A key may be in several groups (many-to-many), so groups live apart from the key list, which is one row per key on
 * the Keys tab. With no group yet it says what groups are for and offers New group and the explainer.
 */
import React, { useMemo, useRef, useState } from "react";
import { Info, Layers, Plus, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Pagination } from "@/components/ui/pagination";
import { NoMatch } from "@/components/ui/tapi-note";
import { useKeyGroupActions } from "@/components/keys/KeyGroupActions";
import { KeyGroupList } from "@/components/keys/KeyGroupList";
import { useKeysArea } from "@/components/keys/KeysArea";
import { usePagination } from "@/hooks/usePagination";
import { useI18n } from "@/lib/i18n";
import { groupMatches } from "@/lib/groups";
import { pageSlice } from "@/lib/pagination";

/** 群組超過幾個才出現搜尋。/ How many groups before the search appears. */
const SEARCH_FROM = 7;

export default function KeyGroupsPage() {
    const { t } = useI18n();
    const { page, keyGroups, tunnelGroups, openDetails, openDevice } = useKeysArea();
    const top = useRef<HTMLElement>(null);
    const actions = useKeyGroupActions({ api: keyGroups, keys: page.keys, tunnelGroups: tunnelGroups.groups, devices: page.devices, onRefused: () => void Promise.all([page.refresh(), keyGroups.load()]) });
    const [query, setQuery] = useState("");
    const searchShown = keyGroups.groups.length >= SEARCH_FROM;
    // 搜尋框不見了就清掉打過的字（之後再出現時不會帶著舊字把新群組藏起來）。/ The box gone: its text is cleared (it never returns hiding new groups).
    if (!searchShown && query !== "") setQuery("");
    // 搜群組的名稱、說明、標籤，也搜成員金鑰的名稱。/ Searches a group's name, description and labels, and its keys' names.
    const shown = useMemo(() => {
        const terms = searchShown ? query.trim().toLowerCase().split(/\s+/).filter(Boolean) : [];
        if (terms.length === 0) return keyGroups.groups;
        const nameOf = new Map(page.keys.map((k) => [k.id, k.host_friendly_name]));
        return keyGroups.groups.filter((g) => groupMatches({ ...g, labels: [...g.labels, ...g.key_ids.map((id) => nameOf.get(id) ?? "")] }, terms));
    }, [keyGroups.groups, page.keys, query, searchShown]);
    const pager = usePagination(shown.length, { storageKey: "telepy.keyGroupsPageSize", resetKey: query });
    // 群組、金鑰、裝置都讀到了才畫（不然成員與到達的裝置會先顯示成空的）。/ Drawn once groups, keys and devices are read (else members and reach showed empty first).
    const loading = !keyGroups.loaded || !page.ready;

    return (
        <section aria-label={t("groups.key.pageTitle")} ref={top} className="scroll-mt-20 space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                {searchShown && (
                    <div className="relative min-w-[min(100%,14rem)] max-w-md flex-1">
                        <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                        <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("groups.key.search")} aria-label={t("groups.key.search")} className="h-8 pl-8" />
                    </div>
                )}
                <span className="ml-auto flex flex-wrap items-center gap-2">
                    <Button variant="outline" size="sm" onClick={actions.info} aria-label={t("groups.key.howAria")} title={t("groups.key.howAria")}>
                        <Info /> <span className="max-sm:hidden">{t("groups.key.howAria")}</span>
                    </Button>
                    <Button variant="outline" size="sm" onClick={actions.create}>
                        <Plus /> {t("groups.new")}
                    </Button>
                </span>
            </div>

            {loading ? (
                <div className="flex justify-center py-12 text-muted-foreground">
                    <div className="mr-3 h-8 w-8 animate-spin rounded-full border-b-2 border-primary" />
                    {t("keys.loading")}
                </div>
            ) : keyGroups.groups.length === 0 ? (
                // 還沒有群組：說它做什麼、給兩顆按鈕。/ No group yet: what groups do, and the two buttons.
                <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-border px-6 py-10 text-center">
                    <span className="grid size-10 place-items-center rounded-lg border border-border bg-surface text-muted-foreground" aria-hidden>
                        <Layers size={20} />
                    </span>
                    <p className="max-w-md text-sm text-muted-foreground">{t("groups.key.emptyPage")}</p>
                    <div className="flex flex-wrap justify-center gap-2">
                        <Button size="sm" onClick={actions.create}>
                            <Plus /> {t("groups.new")}
                        </Button>
                        <Button variant="outline" size="sm" onClick={actions.info}>
                            <Info /> {t("groups.key.howAria")}
                        </Button>
                    </div>
                </div>
            ) : shown.length === 0 ? (
                <NoMatch className="rounded-xl border border-dashed border-border py-6 text-center">{t("groups.key.noMatch")}</NoMatch>
            ) : (
                <>
                    <KeyGroupList
                        groups={pageSlice(shown, pager.page, pager.size)}
                        keys={page.keys}
                        devices={page.devices}
                        tunnelGroups={tunnelGroups.groups}
                        actions={actions}
                        onKey={(id) => openDetails(id)}
                        onDevice={openDevice}
                    />
                    <Pagination pager={pager} anchor={top} />
                </>
            )}
            {actions.dialogs}
        </section>
    );
}
