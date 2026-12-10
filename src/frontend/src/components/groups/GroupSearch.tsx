/**
 * 群組很多時的單選清單（「移到群組」、授予給哪個通道群組）：7 組起有搜尋，清單和成員挑選一樣分頁
 * （每頁筆數記在 `telepy.groupListPageSize`）；目前選的那組不在這一頁時也接在後面，不會看不到。
 * Single-choice group lists with many groups ("Move to group", which tunnel group to grant to): a search from 7
 * groups and pages like the member picker (page size kept in `telepy.groupListPageSize`); the current choice is
 * appended when it is on another page, so it never disappears.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useState } from "react";
import { Search } from "lucide-react";
import { Input } from "@/components/ui/input";
import { Pagination } from "@/components/ui/pagination";
import { PageHold } from "@/components/ui/page-hold";
import { usePagination, type PaginationState } from "@/hooks/usePagination";
import { useI18n } from "@/lib/i18n";
import { choicePage } from "@/lib/pagination";
import { pickerTerms } from "@/lib/memberPicker";
import { groupMatches } from "@/lib/groups";

/** 這麼多組以上才有搜尋。/ Search from this many groups on (as in the member picker). */
const SEARCH_FROM = 7;

type GroupLike = { id: number; name: string; description?: string; labels?: string[] };

export interface GroupSearchState<T extends GroupLike = GroupLike> {
    query: string;
    setQuery: (q: string) => void;
    /** 這一頁的組，選中的那組不在這頁時接在最後。/ This page's groups, plus the choice when it is on another page. */
    visible: T[];
    /** 選中的那組就在這一頁、而且有好幾頁：要留位置給它（見 `GroupSearchRows`）。/ The choice is on this page and there are several pages: keep its room (see `GroupSearchRows`). */
    ghost?: T;
    matching: number;
    pager: PaginationState;
    showSearch: boolean;
}

export function useGroupSearch<T extends GroupLike>(groups: T[], current: number | null): GroupSearchState<T> {
    const [query, setQuery] = useState("");
    const terms = pickerTerms(query);
    // 名稱、說明、標籤都搜得到。/ Name, description and labels are all searched.
    const matching = terms.length ? groups.filter((g) => groupMatches(g, terms)) : groups;
    const pager = usePagination(matching.length, { storageKey: "telepy.groupListPageSize", resetKey: query });
    const { rows, extra, ghost } = choicePage(matching, pager.page, pager.size, current);
    return {
        query,
        setQuery,
        visible: extra ? [...rows, extra] : rows,
        ghost,
        matching: matching.length,
        pager,
        showSearch: groups.length >= SEARCH_FROM,
    };
}

export function GroupSearchBox({ s }: { s: GroupSearchState }) {
    const { t } = useI18n();
    if (!s.showSearch) return null;
    return (
        <div className="relative">
            <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
            <Input type="search" value={s.query} onChange={(e) => s.setQuery(e.target.value)} placeholder={t("groups.searchGroups")} aria-label={t("groups.searchGroups")} className="h-8 pl-8" />
        </div>
    );
}

/**
 * 選項那幾列，翻頁時高度不變：
 * - 有第二頁時保留最高那一頁的高度，最後一頁不讓對話框變矮、頁碼列不往上跳（`PageHold`）。
 * - 選中的那組在別頁時會接在最後多一列；在它自己那頁就留一個看不見的同款位置（不能點、讀屏器不讀，radio 不帶 name
 *   所以不跟真的那顆搶勾選），每頁才一樣高，第一次翻頁時頁碼列不會被往下推。`item(g, ghost)` 畫一列，ghost 時別給 name。
 * The choice rows, at one height whichever page shows:
 * - with a second page they keep the tallest page's height, so the last page neither shortens the dialog nor moves
 *   the pager up (`PageHold`);
 * - the choice is appended as an extra row on other pages, so on its own page an invisible copy keeps that room
 *   (inert, hidden from screen readers, its radio without a name so it never takes the check from the real one):
 *   every page is as tall, and the first page turn does not push the pager down. `item(g, ghost)` draws one row;
 *   give a ghost no name.
 */
export function GroupSearchRows<T extends GroupLike>({ s, className, item }: { s: GroupSearchState<T>; className?: string; item: (g: T, ghost: boolean) => React.ReactNode }) {
    return (
        <PageHold pager={s.pager} resetKey={s.query}>
            <div className={className}>
                {s.visible.map((g) => item(g, false))}
                {s.ghost && (
                    <div aria-hidden inert className="invisible" data-testid="group-choice-room">
                        {item(s.ghost, true)}
                    </div>
                )}
            </div>
        </PageHold>
    );
}

/** 分頁與「沒有符合的」。/ Pages and the no-match line. */
export function GroupSearchFooter({ s }: { s: GroupSearchState }) {
    const { t } = useI18n();
    if (s.matching === 0 && s.query) return <NoMatch className="py-2 text-center">{t("groups.noMatch")}</NoMatch>;
    return <Pagination pager={s.pager} />;
}
