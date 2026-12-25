"use client";

/**
 * 通道列表頁：統計兼篩選方塊、搜尋、卡片 / 清單檢視、WebSocket 即時狀態、動作選單與彈窗。
 * Tunnels list page: stat/filter tiles, search, card / list views, live WebSocket status, actions menu and modals.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useMemo, useRef, useState } from "react";
import Link from "next/link";
import { goToDeviceKeys } from "@/hooks/useInspector";
import { useRouter } from "next/navigation";
import { TunnelModals } from "@/components/tunnels/TunnelModals";
import { PageHeader } from "@/components/layout/PageHeader";
import { Plus, Network, Info, SearchX, FolderTree, FolderPlus, Laptop } from "lucide-react";
import { Button } from "@/components/ui/button";
import { RefreshButton } from "@/components/ui/refresh-button";
import {
    Tooltip,
    TooltipContent,
    TooltipProvider,
    TooltipTrigger,
} from "@/components/ui/tooltip";
import { TunnelCard } from "@/components/tunnels/TunnelCard";
import { TunnelTableRow } from "@/components/tunnels/TunnelTableRow";
import { TunnelFilterTiles, type TunnelFilter } from "@/components/tunnels/TunnelFilterTiles";
import { TunnelSearchBar } from "@/components/tunnels/TunnelSearchBar";
import { ViewToggle } from "@/components/ui/ViewToggle";
import { Segmented } from "@/components/ui/segmented";
import { EmptyGroup, GroupHeader, GroupHeaderRow, type GroupHeaderProps } from "@/components/tunnels/TunnelGroupSection";
import { TunnelGroupDialogs } from "@/components/tunnels/TunnelGroupDialogs";
import { BulkConfigModal } from "@/components/sshconfig/BulkConfigModal";
import { ConnectWaysDialog } from "@/components/connect/ConnectWaysDialog";
import { sectionKey, useTunnelGroupsUi } from "@/hooks/useTunnelGroupsUi";
import { groupOf, groupSections, TUNNEL_GROUPING_KEY, TUNNEL_GROUPINGS, type Section } from "@/lib/groups";

import { useTunnelsPage } from "@/hooks/useTunnelsPage";
import { useViewMode } from "@/hooks/useViewMode";
import { useWiderThan } from "@/hooks/useWiderThan";
import { useNow } from "@/hooks/useNow";
import { useStoredChoice } from "@/hooks/useStoredChoice";
import { liveHealth } from "@/lib/tunnelHealth";
import { compareTunnels, matchTunnel, parseQuery, pinnedFirst, TUNNEL_SORTS, type MatchContext } from "@/lib/tunnelQuery";
import { useI18n } from "@/lib/i18n";
import { useFeatures } from "@/hooks/useFeatures";
import { Tunnel, TunnelActionHandlers } from "@/types/tunnel";
import { getTerminalPageUrl } from "@/lib/tunnelUrls";
import { tunnelPageUrl } from "@/lib/tunnelPage";
import { Pagination } from "@/components/ui/pagination";
import { usePagination, useSectionPages } from "@/hooks/usePagination";
import { CARD_PAGE_SIZES, pageSlice } from "@/lib/pagination";

const TH = "px-3 py-2.5 text-left text-xs text-muted-foreground whitespace-nowrap";
/** 清單檢視要的頁面寬度（rem）：三種語言的表格在這個寬度都放得下，不必橫向捲動（量過，最寬的日文要 51.4rem）。
 *  The page width the list view needs, in rem: the table fits in all three languages without scrolling sideways (measured; Japanese, the widest, takes 51.4rem). */
const LIST_MIN_REM = 55;
/** 依群組分段或一個列表（有群組時才有這個選擇）。/ Sections by group or one list (offered once groups exist). */

export default function TunnelsPage() {
    const { t } = useI18n();
    // 「建立隧道」被管理員關掉就不放按鈕。/ No create buttons when creating tunnels is turned off.
    const canCreate = useFeatures().has("tunnels.create");
    const router = useRouter();
    const {
        tunnels,
        portsMap,
        loading,
        fetchData,
        togglePin,
        leaving,
        modals,
    } = useTunnelsPage();
    const { setConfigModal, setScriptModal, setUsersModal, setShareModal, setRequestModal, setDeleteConfirm } = modals;

    // 卡片 / 清單跟著帳號（偏好設定也能改）；頁面不到 LIST_MIN_REM 寬時表格放不下，一律卡片（不改掉選擇）。量的是頁面自己的
    // 寬度、單位是 rem：以前是視窗 ≥ 1200px，但表格的內容跟著顯示大小變大，115% / 130% 時到 1440px 都還會橫向捲動；側欄收起來
    // 的窄視窗反而放得下卻不給用。/ Card / list follows the account (also in Preferences); a page narrower than
    // LIST_MIN_REM has no room for the table, so cards (the choice stays). It is the page's own width, in rem: the old
    // rule was a 1200px viewport, but the table's content grows with the display size, so at 115% / 130% it scrolled
    // sideways up to 1440px, while a narrow window with the sidebar folded had room and was refused.
    const [preferredView, setViewMode] = useViewMode("tunnels");
    const pageRef = useRef<HTMLDivElement>(null);
    const wide = useWiderThan(pageRef, LIST_MIN_REM);
    const viewMode = wide ? preferredView : "card";
    const [filter, setFilter] = useState<TunnelFilter>("all");
    const [query, setQuery] = useState("");
    // 多台的 SSH config（標題列按鈕）。/ The bulk SSH config (header button).
    const [bulkConfigOpen, setBulkConfigOpen] = useState(false);
    // 「連到裝置」：有哪幾條路（telepy CLI、SSH config、瀏覽器），SSH config 從這裡開。/ "Connect to devices": the ways; SSH config opens from it.
    const [waysOpen, setWaysOpen] = useState(false);

    const isOnline = (tunnel: Tunnel) => portsMap[String(tunnel.reverse_port)] === true;
    // 我的通道群組（每個人自己的資料夾）。/ My tunnel groups (personal folders).
    const groupsUi = useTunnelGroupsUi(tunnels, isOnline);
    const [grouping, setGrouping] = useStoredChoice(TUNNEL_GROUPING_KEY, TUNNEL_GROUPINGS, "groups");
    const groupNames = useMemo(() => {
        const byId = new Map(groupsUi.groups.map((g) => [g.id, g]));
        const of = groupOf(groupsUi.groups);
        return (tn: Tunnel) => {
            const id = of.get(tn.id);
            return id === undefined ? null : (byId.get(id) ?? null);
        };
    }, [groupsUi.groups]);

    const counts = useMemo(() => {
        const online = tunnels.filter(tn => portsMap[String(tn.reverse_port)] === true).length;
        return {
            all: tunnels.length,
            online,
            offline: tunnels.length - online,
            shared: tunnels.filter(tn => !tn.is_owner).length,
        };
    }, [tunnels, portsMap]);

    const [sort, setSort] = useStoredChoice("telepy.tunnelSort", TUNNEL_SORTS, "name");
    const parsed = useMemo(() => parseQuery(query), [query]);

    // 每分鐘重畫一次：列上的「最後上線 3 分鐘前」、限時分享還剩多久、`lastseen:` 篩選都是相對時間，自己不會走。以前是每 5 秒
    // 一則的延遲通知順便讓整頁重畫（這一頁已經不聽它了，見 useTunnelsPage），少了它這些字就停在載入那一刻。
    // Re-render once a minute: "last seen 3 minutes ago", a timed share's time left and the `lastseen:` filter are
    // relative times and do not move by themselves. The 5-second latency messages used to re-render the page as a
    // side effect (this page no longer listens to them, see useTunnelsPage); without that these words froze at load.
    // 這個值只用來「到時間了，重算一次」；比較用的現在在下面每次重算時現讀：拿它當現在，剛離線的通道（最後上線比它新）在
    // 「最後上線」排序裡會先排到線上的通道前面，一分鐘後才掉下去。/ This value only says "time passed, work it out again";
    // the "now" that is compared is read below at each recomputation: used as now itself, a tunnel that had just gone
    // offline (last seen later than it) sorted above the online ones under "Last seen", then dropped a minute later.
    const minute = useNow(60_000);

    // 方塊篩選 AND 搜尋語法（lib/tunnelQuery），再依選的方式排序。/ Tile filter AND the query, then sorted.
    const visible = useMemo(() => {
        const now = Date.now();
        const ctx = (tn: Tunnel): MatchContext => {
            const g = groupNames(tn);
            return { health: liveHealth(tn, isOnline(tn)), now, group: g?.name ?? null, groupLabels: g?.labels };
        };
        return tunnels
            .filter((tn) => {
                const online = isOnline(tn);
                if (filter === "online" && !online) return false;
                if (filter === "offline" && online) return false;
                if (filter === "shared" && tn.is_owner) return false;
                return matchTunnel(tn, parsed, ctx(tn));
            })
            .sort((a, b) => pinnedFirst(a, b) || compareTunnels(a, b, sort, ctx));
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [tunnels, portsMap, filter, parsed, sort, groupNames, minute]);

    // 有群組時依群組分段（搜尋 / 篩選中只留有符合的段）。/ Sections by group once groups exist.
    // 彩蛋的回答（make me a sandwich）不算在篩選。/ The sandwich easter egg filters nothing.
    const filtering = filter !== "all" || (query.trim() !== "" && !parsed.reply);
    const grouped = grouping === "groups" && groupsUi.groups.length > 0;
    const sections = useMemo(() => groupSections(visible, tunnels, groupsUi.groups, filtering), [visible, tunnels, groupsUi.groups, filtering]);
    // 分頁：搜尋 / 篩選 / 排序對全部通道做完再分頁；分段時每段各自分頁（段標題都在），條件一變回第 1 頁。
    // 每頁 12 / 24 / 48 / 96 張，卡片格（1–4 欄）每頁都排滿整列；選擇記在 localStorage `telepy.tunnelsPageSize`。
    // Pages: search / filter / sort run over every tunnel first; with sections each one pages on its own (every
    // header stays), and any change goes back to page 1. 12 / 24 / 48 / 96 per page fill whole rows of the 1–4
    // column card grid; the choice is kept in localStorage `telepy.tunnelsPageSize`.
    const listTop = useRef<HTMLDivElement>(null);
    const pageKey = `${query}|${filter}|${sort}|${grouping}`;
    const pager = usePagination(visible.length, { storageKey: "telepy.tunnelsPageSize", resetKey: pageKey, sizes: CARD_PAGE_SIZES });
    const sectionPages = useSectionPages({ storageKey: "telepy.tunnelsPageSize", resetKey: pageKey, sizes: CARD_PAGE_SIZES });
    const flatItems = pageSlice(visible, pager.page, pager.size);
    const sectionPage = (s: Section<Tunnel>) => {
        const pg = sectionPages.pager(sectionKey(s.group), s.items.length);
        return { pg, items: pageSlice(s.items, pg.page, pg.size) };
    };
    // 點標籤（通道或群組的）：把 label:x 加進搜尋（已經有就不重複）。/ Clicking a label (a tunnel's or a group's) adds label:x.
    const addLabel = (label: string) => setQuery((q) => (q.split(/\s+/).includes(`label:${label}`) ? q : `${q.trim()} label:${label}`.trim()));
    const headerProps = (s: Section<Tunnel>): GroupHeaderProps => ({
        id: `tunnels-sec-${sectionKey(s.group)}`,
        group: s.group,
        shown: s.items.length,
        total: s.total,
        online: tunnels.filter((tn) => (s.group ? s.group.tunnel_ids.includes(tn.id) : !groupOf(groupsUi.groups).has(tn.id)) && isOnline(tn)).length,
        filtering,
        collapsed: groupsUi.collapsed.has(sectionKey(s.group)),
        onToggle: () => groupsUi.toggleSection(sectionKey(s.group)),
        isFirst: !!s.group && groupsUi.orderedIds[0] === s.group.id,
        isLast: !!s.group && groupsUi.orderedIds[groupsUi.orderedIds.length - 1] === s.group.id,
        onEdit: s.group ? () => groupsUi.openEdit(s.group!) : undefined,
        onMove: s.group ? (delta) => groupsUi.moveGroup(s.group!, delta) : undefined,
        onDelete: s.group ? () => void groupsUi.requestDelete(s.group!) : undefined,
        onLabel: addLabel,
    });

    const actions: TunnelActionHandlers = {
        // 通道頁面（`?tab=` 是那一頁的分頁）。/ The tunnel's page (`?tab=` picks its tab).
        onDetails: (tunnelId, tab) => router.push(tunnelPageUrl(tunnelId, tab)),
        onConfig: (tunnelId) => setConfigModal({ isOpen: true, tunnelId }),
        onScript: (tunnelId) => setScriptModal({ isOpen: true, tunnelId, sshPort: 22 }),
        onLogs: (tunnelId) => router.push(`/tunnels/logs?tunnel=${tunnelId}`),
        onKeys: (tunnelId) => goToDeviceKeys(router, tunnelId),
        onCommands: (tunnelId) => router.push(`/tunnels/cheatsheet?tunnel=${tunnelId}`),
        onNetwork: (tunnelId) => router.push(`/tunnels/network?tunnel=${tunnelId}`),
        onDesktop: (tunnelId) => router.push(`/tunnels/desktop?tunnel=${tunnelId}`),
        onUsers: (tunnelId, readOnly) => setUsersModal({ isOpen: true, tunnelId, readOnly }),
        onShare: (tunnelId) => setShareModal({ isOpen: true, tunnelId }),
        onRequestAccess: (tunnelId) => setRequestModal({ isOpen: true, tunnelId }),
        onRecordings: (tunnelId) => router.push(`/tunnels/recordings?tunnel=${tunnelId}`),
        onCommandRules: (tunnelId) => router.push(`/tunnels/commands?tunnel=${tunnelId}`),
        onToolbox: (tunnelId) => {
            const tn = tunnels.find((x) => x.id === tunnelId);
            router.push(`${tn ? getTerminalPageUrl(tn) : `/tunnels/terminal?serverId=${tunnelId}`}&toolbox=1`);
        },
        onLeave: (tunnelId) => leaving.start(tunnels.find((x) => x.id === tunnelId)),
        onDelete: (tunnelId, name) => setDeleteConfirm({ isOpen: true, tunnelId, name }),
        onTogglePin: (tunnelId, pinned) => void togglePin(tunnelId, pinned),
        onLabel: addLabel,
        onMoveToGroup: (tunnelId) => groupsUi.openMove(tunnelId),
    };

    const card = (tunnel: Tunnel) => (
        <TunnelCard
            key={tunnel.id}
            tunnel={tunnel}
            isActive={isOnline(tunnel)}
            sharedCount={tunnel.shared_with_count ?? 0}
            {...actions}
        />
    );
    const row = (tunnel: Tunnel) => (
        <TunnelTableRow
            key={tunnel.id}
            tunnel={tunnel}
            isActive={isOnline(tunnel)}
            sharedCount={tunnel.shared_with_count ?? 0}
            {...actions}
        />
    );
    // 欄數看列表區自己的寬度（`listArea` 是 @container），一張卡至少約 19rem：以前看視窗寬度，沒扣掉側欄，820px 時一張卡只剩
    // 246px（130% 時 190px，連一個 IP 都放不下）。/ Columns follow the list area's own width (`listArea` is the @container),
    // about 19rem a card at least: the viewport breakpoints ignored the sidebar, leaving 246px cards at 820px (190px at
    // 130%, too narrow for one IP).
    const CARD_GRID = "grid grid-cols-1 @[40rem]:grid-cols-2 @[60rem]:grid-cols-3 @[80rem]:grid-cols-4 gap-5";

    // 點「重新整理」：拿到新列表後，畫面上的卡片 / 列一張接一張浮回來。/ After Refresh, the cards / rows on screen fade back in.
    const listArea = useRef<HTMLDivElement>(null);

    const clearFilters = () => {
        setFilter("all");
        setQuery("");
    };

    return (
        <div ref={pageRef} className="space-y-6 animate-fade-in-up">
            {/* 標題列 / Page header */}
            <PageHeader
                icon={<Network />}
                title={t("tunnels.title")}
                titleAddon={
                    <TooltipProvider delayDuration={100}>
                        <Tooltip>
                            <TooltipTrigger asChild>
                                <button className="text-muted-foreground hover:text-primary transition-colors focus:outline-none" aria-label={t("tunnels.aboutAria")}>
                                    <Info size={18} />
                                </button>
                            </TooltipTrigger>
                            <TooltipContent side="right" className="max-w-xs text-sm" sideOffset={8}>
                                <p>{t("tunnels.aboutTooltip")}</p>
                            </TooltipContent>
                        </Tooltip>
                    </TooltipProvider>
                }
                description={t("tunnels.subtitle")}
                actions={
                    <>
                        <RefreshButton onRefresh={fetchData} busy={loading} ripple={listArea} label={t("common.refresh")} aria-label={t("tunnels.refreshAria")} />
                        {/* 新增群組放在標題列，一進來就看得到（以前只在搜尋列的「群組」裡面，新使用者找不到）。
                            New group sits in the header, visible on arrival (it used to live only inside the search row's "Groups", where new people did not find it). */}
                        {tunnels.length > 0 && (
                            <Button variant="outline" onClick={() => groupsUi.openNew()} title={t("groups.tunnel.newHint")}>
                                <FolderPlus size={16} />
                                {t("groups.new")}
                            </Button>
                        )}
                        {tunnels.length > 0 && (
                            <Button variant="outline" onClick={() => setWaysOpen(true)} title={t("reach.ways.openHint")}>
                                <Laptop size={16} />
                                {t("reach.ways.open")}
                            </Button>
                        )}
                        {canCreate && (
                            <Button asChild>
                                <Link href="/tunnels/create" prefetch={false}>
                                    <Plus size={16} />
                                    {t("tunnels.create")}
                                </Link>
                            </Button>
                        )}
                    </>
                }
            />

            {loading && tunnels.length === 0 ? (
                <div className="flex flex-col items-center justify-center p-12 text-muted-foreground">
                    <div className="mb-4 size-8 animate-spin rounded-full border-2 border-border border-t-primary" aria-hidden></div>
                    {t("tunnels.loading")}
                </div>
            ) : tunnels.length === 0 ? (
                <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-input bg-card p-16 text-center">
                    <div className="mb-5 grid size-12 place-items-center rounded-lg border border-border bg-surface text-muted-foreground" aria-hidden>
                        <Network size={22} />
                    </div>
                    <h3 className="text-lg text-foreground tracking-tight">{t("tunnels.emptyTitle")}</h3>
                    <p className="mt-2 text-sm text-muted-foreground max-w-sm">{canCreate ? t("tunnels.emptyBody") : t("access.emptyNoCreate")}</p>
                    {canCreate && (
                        <div className="mt-6">
                            <Button asChild>
                                <Link href="/tunnels/create" prefetch={false}>
                                    <Plus size={16} />
                                    {t("tunnels.new")}
                                </Link>
                            </Button>
                        </div>
                    )}
                </div>
            ) : (
                <>
                    <TunnelFilterTiles counts={counts} value={filter} onChange={setFilter} />

                    {/* 搜尋（含篩選語法）+ 排序 + 檢視切換 / Search (with filter syntax) + sort + view toggle */}
                    <TunnelSearchBar
                        query={query}
                        onQueryChange={setQuery}
                        invalid={parsed.invalid}
                        reply={parsed.reply}
                        sort={sort}
                        onSortChange={setSort}
                        shown={visible.length}
                        total={tunnels.length}
                        groupControls={
                            <>
                                <Button variant="outline" size="sm" className="h-9" onClick={groupsUi.openManage} aria-label={groupsUi.groups.length > 0 ? `${t("groups.tunnel.manageAria")} (${groupsUi.groups.length})` : t("groups.tunnel.manageAria")}>
                                    <FolderTree size={15} />
                                    {t("groups.tunnel.manage")}
                                    {/* 有幾個群組一眼看得到。/ How many groups there are, at a glance. */}
                                    {groupsUi.groups.length > 0 && <span className="tabular-nums text-muted-foreground">{groupsUi.groups.length}</span>}
                                </Button>
                                {/* 先用搜尋 / 篩選挑出一批（所有頁，不只這一頁），再一次建成群組。/ Filter first, then group every result (all pages). */}
                                {filtering && visible.length > 0 && (
                                    <Button
                                        variant="ghost"
                                        size="sm"
                                        className="h-9 text-primary hover:text-primary"
                                        onClick={() => groupsUi.openNew(visible.map((tn) => tn.id))}
                                        title={t("groups.tunnel.fromShownHint")}
                                    >
                                        <FolderPlus size={15} />
                                        {t("groups.tunnel.fromShown", { count: visible.length })}
                                    </Button>
                                )}
                                {groupsUi.groups.length > 0 && (
                                    <Segmented
                                        size="sm"
                                        value={grouping}
                                        onChange={setGrouping}
                                        aria-label={t("groups.tunnel.view")}
                                        options={[
                                            { value: "groups", label: t("groups.tunnel.viewGrouped") },
                                            { value: "flat", label: t("groups.tunnel.viewFlat") },
                                        ]}
                                    />
                                )}
                            </>
                        }
                        viewToggle={
                            wide ? (
                                <div className="flex items-center">
                                    <ViewToggle value={viewMode} onChange={setViewMode} />
                                </div>
                            ) : null
                        }
                    />

                    <div ref={listArea} className="@container">
                        {visible.length === 0 ? (
                            <div className="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-input bg-card p-12 text-center">
                                <SearchX size={32} className="text-muted-foreground/60" aria-hidden />
                                <NoMatch>{t("tunnels.noMatch")}</NoMatch>
                                <Button variant="outline" size="sm" onClick={clearFilters}>{t("tunnels.clearFilters")}</Button>
                            </div>
                        ) : grouped && viewMode === "card" ? (
                            <div className="space-y-6">
                                {sections.map((sec) => {
                                    const h = headerProps(sec);
                                    const { pg, items } = sectionPage(sec);
                                    return (
                                        <section key={sectionKey(sec.group)} className="space-y-3">
                                            <GroupHeader {...h} />
                                            {!h.collapsed &&
                                                (sec.items.length > 0 ? (
                                                    <>
                                                        <div className={CARD_GRID}>{items.map(card)}</div>
                                                        <Pagination pager={pg} anchor={() => document.getElementById(h.id!)} />
                                                    </>
                                                ) : (
                                                    <EmptyGroup />
                                                ))}
                                        </section>
                                    );
                                })}
                            </div>
                        ) : viewMode === "card" ? (
                            <div ref={listTop} className="scroll-mt-20 space-y-4">
                                <div className={CARD_GRID}>{flatItems.map(card)}</div>
                                <Pagination pager={pager} anchor={listTop} />
                            </div>
                        ) : (
                            <div ref={listTop} className="scroll-mt-20 space-y-4">
                                {/* @container：列裡的開啟按鈕依表格寬度決定要不要顯示文字。/ The rows' open buttons label themselves by the table's width. */}
                                <div className="@container overflow-x-auto rounded-xl border border-border bg-card shadow-card">
                                    <table className="min-w-full divide-y divide-border">
                                        <thead className="bg-surface">
                                            <tr>
                                                <th scope="col" className={TH}>{t("tunnels.thName")}</th>
                                                <th scope="col" className={TH}>{t("tunnels.thStatus")}</th>
                                                <th scope="col" className={TH}>{t("tunnels.thAddress")}</th>
                                                <th scope="col" className={TH}>{t("tunnels.thAccess")}</th>
                                                <th scope="col" className={`${TH} text-right`}>{t("tunnels.thActions")}</th>
                                            </tr>
                                        </thead>
                                        {grouped ? (
                                            sections.map((sec) => {
                                                const h = headerProps(sec);
                                                const { pg, items } = sectionPage(sec);
                                                return (
                                                    <tbody key={sectionKey(sec.group)} className="divide-y divide-border border-t border-border">
                                                        <GroupHeaderRow colSpan={5} {...h} />
                                                        {!h.collapsed &&
                                                            (sec.items.length > 0 ? (
                                                                <>
                                                                    {items.map(row)}
                                                                    {sec.items.length > pg.sizes[0] && (
                                                                        <tr>
                                                                            <td colSpan={5} className="px-4 py-2">
                                                                                <Pagination pager={pg} anchor={() => document.getElementById(h.id!)} />
                                                                            </td>
                                                                        </tr>
                                                                    )}
                                                                </>
                                                            ) : (
                                                                <tr>
                                                                    <td colSpan={5} className="px-4 py-3 text-center text-sm text-muted-foreground">{t("groups.tunnel.emptySection")}</td>
                                                                </tr>
                                                            ))}
                                                    </tbody>
                                                );
                                            })
                                        ) : (
                                            <tbody className="divide-y divide-border">{flatItems.map(row)}</tbody>
                                        )}
                                    </table>
                                </div>
                                {!grouped && <Pagination pager={pager} anchor={listTop} />}
                            </div>
                        )}
                    </div>
                </>
            )}

            <TunnelModals
                modals={modals}
                tunnels={tunnels}
                fetchData={fetchData}
                leaving={leaving}
                onBulkConfig={() => setBulkConfigOpen(true)}
            />
            <TunnelGroupDialogs ui={groupsUi} tunnels={tunnels} health={(tn) => liveHealth(tn, isOnline(tn))} />
            {waysOpen && (
                <ConnectWaysDialog
                    onClose={() => setWaysOpen(false)}
                    example={(() => {
                        const tn = visible.find(isOnline) ?? tunnels.find(isOnline) ?? visible[0] ?? tunnels[0];
                        return tn ? { id: tn.id, name: tn.host_friendly_name } : null;
                    })()}
                    onSshConfig={() => {
                        setWaysOpen(false);
                        setBulkConfigOpen(true);
                    }}
                />
            )}
            {bulkConfigOpen && (
                <BulkConfigModal
                    onClose={() => setBulkConfigOpen(false)}
                    tunnels={tunnels}
                    health={(tn) => liveHealth(tn, isOnline(tn))}
                    groups={groupsUi.groups}
                    shownIds={filtering ? visible.map((tn) => tn.id) : null}
                />
            )}
        </div>
    );
}
