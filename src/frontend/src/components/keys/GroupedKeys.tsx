"use client";

/**
 * 金鑰頁的「依金鑰」看法：金鑰依金鑰群組分段，每段是一張卡——標題就是那個群組（名稱、幾把、標籤與說明、交給了哪裡，
 * 可直接收回；右邊「授予給…」與「⋯」），下面是組裡的金鑰（清單或卡片，跟著帳號的選擇）；沒分組的放最後。搜尋時只留
 * 有符合的段（群組名稱符合就整組都列）；每段各自分頁。還沒有任何群組時就是原本那張清單，不多一層。
 * The keys page's "by key" view: keys sectioned by key group, each section a card whose header is the group (name,
 * count, labels and description, where it is given — revocable in place; "Give to…" and "⋯" on the right), its keys
 * below (list or cards, following the account's choice); ungrouped keys last. While searching only sections with
 * matches stay (a group whose name matches lists all of its keys); each section pages on its own. With no group at
 * all it is the plain list as before, no extra layer.
 */
import React from "react";
import { KeyRound, Layers, Send } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Pagination } from "@/components/ui/pagination";
import { TunnelLabels } from "@/components/tunnels/TunnelTags";
import { KeyCards, KeyList, type Placements } from "@/components/keys/KeyList";
import { GroupGrants, GroupMenu, type useKeyGroupActions } from "@/components/keys/KeyGroupActions";
import { useSectionPages } from "@/hooks/usePagination";
import { useI18n } from "@/lib/i18n";
import type { KeySection } from "@/lib/groups";
import { CARD_PAGE_SIZES, PAGE_SIZES, pageSlice } from "@/lib/pagination";
import type { TunnelGroup } from "@/types/groups";
import type { UserKey } from "@/types/keys";

type Actions = ReturnType<typeof useKeyGroupActions>;

export function GroupedKeys({
    grouped,
    sections,
    filtered,
    anchor,
    resetKey,
    cards,
    placements,
    tunnelGroups,
    actions,
    onDetails,
    onPlace,
    onDevices,
    onDelete,
    onDevice,
}: {
    /** 有沒有任何金鑰群組（沒有就是一張清單）。/ Whether there is any key group (else one plain list). */
    grouped: boolean;
    /** 分好的段（`keySections`）。/ The sections (`keySections`). */
    sections: KeySection<UserKey>[];
    /** 篩選、排序後的全部金鑰（沒有群組時用）。/ Every key after filtering and sorting (used without groups). */
    filtered: UserKey[];
    /** 沒有群組時，換頁後捲回這裡。/ Without groups: scrolled back to after a page change. */
    anchor: React.RefObject<HTMLElement | null>;
    /** 搜尋 / 分類 / 排序變了：每段回到第一頁。/ Search / bucket / sort changed: every section back to page 1. */
    resetKey: string;
    cards: boolean;
    placements: Map<number, Placements>;
    tunnelGroups: TunnelGroup[];
    actions: Actions;
    onDetails: (k: UserKey) => void;
    onPlace?: (k: UserKey) => void;
    onDevices: (k: UserKey) => void;
    onDelete: (k: UserKey) => void;
    onDevice: (tunnelId: number) => void;
}) {
    const { t } = useI18n();
    const sizes = cards ? CARD_PAGE_SIZES : PAGE_SIZES;
    const pages = useSectionPages({ storageKey: cards ? "telepy.keyCardsPageSize" : "telepy.keysPageSize", resetKey: `${resetKey}|${cards}`, sizes });

    const body = (keys: UserKey[], framed: boolean) =>
        cards ? (
            <div className={framed ? undefined : "p-3"}>
                <KeyCards keys={keys} placements={placements} onDetails={onDetails} onPlace={onPlace} onDevices={onDevices} onDelete={onDelete} onDevice={onDevice} />
            </div>
        ) : (
            <KeyList keys={keys} placements={placements} onDetails={onDetails} onPlace={onPlace} onDevices={onDevices} onDelete={onDelete} bare={!framed} />
        );

    // 還沒有群組：原本那張清單。/ No group yet: the plain list.
    if (!grouped) {
        const pg = pages.pager("all", filtered.length);
        return (
            <div className="space-y-3">
                {filtered.length > 0 && body(pageSlice(filtered, pg.page, pg.size), true)}
                {filtered.length > pg.sizes[0] && <Pagination pager={pg} anchor={anchor} />}
            </div>
        );
    }

    return (
        <div data-refresh-list className="space-y-4">
            {sections.map((sec) => {
                const pg = pages.pager(sec.key, sec.keys.length);
                const shown = pageSlice(sec.keys, pg.page, pg.size);
                const g = sec.group;
                const id = `keys-sec-${sec.key}`;
                return (
                    <section key={sec.key} id={id} aria-labelledby={`${id}-title`} className="scroll-mt-20 overflow-hidden rounded-xl border border-border bg-card shadow-card">
                        <header className="flex flex-wrap items-start justify-between gap-x-3 gap-y-2 border-b border-border/70 bg-surface px-4 py-3">
                            <div className="min-w-0 flex-[1_1_16rem] space-y-1.5">
                                <h3 id={`${id}-title`} className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[0.9375rem] text-foreground">
                                    {g ? <Layers size={15} className="shrink-0 text-muted-foreground" aria-hidden /> : <KeyRound size={15} className="shrink-0 text-muted-foreground" aria-hidden />}
                                    <span className="[overflow-wrap:anywhere]">{g ? g.name : t("keys.here.ungrouped")}</span>
                                    <span className="text-xs text-muted-foreground">{t("groups.device.keyCount", { count: g ? g.key_ids.length : sec.keys.length })}</span>
                                </h3>
                                {g && (g.description || g.labels.length > 0) && (
                                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                        <TunnelLabels labels={g.labels} />
                                        {g.description && <p className="line-clamp-2 min-w-[min(100%,16rem)] flex-1 text-xs text-muted-foreground" title={g.description}>{g.description.replace(/\s+/g, " ")}</p>}
                                    </div>
                                )}
                                {g && (
                                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
                                        <span className="shrink-0">{t("groups.key.goesTo")}</span>
                                        <GroupGrants group={g} tunnelGroups={tunnelGroups} onRevoke={(gr) => actions.revoke(g, gr)} />
                                    </div>
                                )}
                            </div>
                            {g && (
                                <div className="ml-auto flex shrink-0 items-center gap-1">
                                    <Button variant="outline" size="sm" onClick={() => actions.grant(g)}>
                                        <Send /> {t("groups.grant.add")}
                                    </Button>
                                    <GroupMenu name={g.name} onEdit={() => actions.edit(g)} onDelete={() => actions.remove(g)} />
                                </div>
                            )}
                        </header>
                        {sec.keys.length === 0 ? (
                            <p className="px-4 py-4 text-sm text-muted-foreground">{t(g && g.key_ids.length > 0 ? "keys.rows.noMatch" : "groups.key.noKeys")}</p>
                        ) : (
                            body(shown, false)
                        )}
                        {sec.keys.length > pg.sizes[0] && (
                            <div className="border-t border-border/70 px-4 py-2">
                                <Pagination pager={pg} anchor={() => document.getElementById(id)} label={t("ui.page.ariaOf", { name: g ? g.name : t("keys.here.ungrouped") })} />
                            </div>
                        )}
                    </section>
                );
            })}
        </div>
    );
}
