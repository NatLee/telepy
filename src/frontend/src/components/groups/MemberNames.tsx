"use client";

/**
 * 群組成員名稱：浮層裡有人數、8 個起有搜尋、一次 20 個分頁；`FoldedNames` = 列表裡只列前幾個，其餘「+N」打開同一個浮層。
 * A group's member names: the popover shows the count, a search from 8 names and pages of 20; `FoldedNames` = a row
 * lists the first few and "+N more" opens the same popover.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useState } from "react";
import { Search, Users } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Pagination } from "@/components/ui/pagination";
import { PageHold } from "@/components/ui/page-hold";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { usePagination } from "@/hooks/usePagination";
import { filterNames, foldList } from "@/lib/peopleGroups";
import { pageSlice } from "@/lib/pagination";
import { useI18n } from "@/lib/i18n";
import { AccountDisabled } from "@/components/tunnels/AccountDisabled";

const SEARCH_FROM = 8;
const PAGE = [20] as const;

function NameList({ title, names, disabled = [] }: { title: string; names: string[]; disabled?: string[] }) {
    const { t } = useI18n();
    const [query, setQuery] = useState("");
    const shown = filterNames(names, query);
    const pager = usePagination(shown.length, { storageKey: "telepy.groupMembersPageSize", resetKey: query, sizes: PAGE });
    return (
        <div className="space-y-2">
            <p className="text-xs text-muted-foreground">
                {title} · <span className="tabular-nums">{names.length}</span>
            </p>
            {names.length >= SEARCH_FROM && (
                <div className="relative">
                    <Search size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                    <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("peopleGroups.searchMembers")} aria-label={t("peopleGroups.searchMembers")} className="h-8 pl-8 text-sm" />
                </div>
            )}
            {names.length === 0 ? (
                <p className="text-sm text-muted-foreground">{t("share.group.empty")}</p>
            ) : shown.length === 0 ? (
                <NoMatch>{t("groups.noMatch")}</NoMatch>
            ) : (
                <PageHold pager={pager} resetKey={query}>
                    <ul className="space-y-1 text-sm">
                        {pageSlice(shown, pager.page, pager.size).map((n) => (
                            <li key={n} className="flex min-w-0 items-center gap-2">
                                <span className="min-w-0 truncate" title={n}>{n}</span>
                                {disabled.includes(n) && <AccountDisabled />}
                            </li>
                        ))}
                    </ul>
                </PageHold>
            )}
            <Pagination pager={pager} compact className="justify-center" />
        </div>
    );
}

/** 「成員」按鈕 + 浮層。/ The "Members" button and its popover. */
export function MemberNamesPopover({ title, names, disabled = [], trigger }: { title: string; names: string[]; disabled?: string[]; trigger?: React.ReactNode }) {
    const { t } = useI18n();
    return (
        <Popover>
            <PopoverTrigger asChild>
                {trigger ?? (
                    <Button type="button" size="sm" variant="ghost" className="text-xs">
                        <Users size={14} /> {t("share.group.members")} <span className="tabular-nums text-muted-foreground">{names.length}</span>
                    </Button>
                )}
            </PopoverTrigger>
            <PopoverContent align="end" className="w-64 p-3">
                <NameList title={title} names={names} disabled={disabled} />
            </PopoverContent>
        </Popover>
    );
}

/** 列表裡的成員名稱：前 `max` 個，其餘「+N」打開浮層。/ Member names in a row: the first `max`, "+N more" opens the popover. */
export function FoldedNames({ title, names, disabled = [], max = 5 }: { title: string; names: string[]; disabled?: string[]; max?: number }) {
    const { t } = useI18n();
    const { shown, more } = foldList(names, max);
    if (names.length === 0) return null;
    return (
        <span className="text-xs leading-snug text-muted-foreground">
            {t("personalGroups.membersList", { names: shown.join(", ") })}
            {/* 停用的成員：一句話說有幾個是誰（名單裡也標出來）。/ Disabled members: who, in one line (marked in the list too). */}
            {disabled.length > 0 && <span className="text-warning"> · {t("share.group.disabledMembers", { names: foldList(disabled, 3).shown.join(", ") + (disabled.length > 3 ? ` +${disabled.length - 3}` : "") })}</span>}
            {more > 0 && (
                <>
                    {" "}
                    <MemberNamesPopover
                        title={title}
                        names={names}
                        disabled={disabled}
                        trigger={
                            <button type="button" className="text-foreground underline-offset-2 hover:underline">
                                {t("peopleGroups.moreCount", { count: more })}
                            </button>
                        }
                    />
                </>
            )}
        </span>
    );
}
