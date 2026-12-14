"use client";

/**
 * SSH 金鑰 › 我的金鑰：到期提醒、搜尋 / 分類 / 排序與分頁的金鑰清單或卡片（點了看詳細資訊；還沒放到任何裝置的那把，
 * 列上直接有「放到裝置」）。卡片 / 列表跟著帳號走（`view_modes.keys`，偏好設定 → 外觀也能改），切換鈕跟搜尋列同一排。
 * 還沒有金鑰時這裡只說一句——怎麼開始在上面的「開始使用」（`KeysStart`）。外框、資料與視窗在 `layout.tsx` / `KeysArea`。
 * SSH keys › Your keys: the expiry notice and the keys as a list or cards with search / buckets / sort and pages (a
 * click opens the details; a key on no device yet has "Put on devices" right on its row). Card / list follows the
 * account (`view_modes.keys`, also in Preferences → Appearance); its toggle shares the search row. With no keys this
 * part says one line — how to start is the getting-started block above (`KeysStart`). The frame, data and dialogs
 * live in `layout.tsx` / `KeysArea`.
 */
import React, { useCallback, useMemo, useRef } from "react";
import { Callout } from "@/components/ui/callout";
import { KeyCards, KeyList } from "@/components/keys/KeyList";
import { KeyListFilterBar, KeyListFilterFooter, useKeyListFilter } from "@/components/keys/KeyListFilter";
import { useKeysArea } from "@/components/keys/KeysArea";
import { ViewToggle } from "@/components/ui/ViewToggle";
import { useViewMode } from "@/hooks/useViewMode";
import { useI18n } from "@/lib/i18n";
import { expiryState } from "@/lib/keyExpiry";

export default function YourKeysPage() {
    const { t } = useI18n();
    const { page, groupNameOf, openDetails, openDevice, setDeleting } = useKeysArea();
    const top = useRef<HTMLElement>(null);
    // 金鑰多時：搜尋 / 分類 / 排序（對全部金鑰），結果再分頁。/ Many keys: search, buckets and sort over every key, then pages.
    const devicesOf = useCallback((id: number) => (page.placements.get(id) ?? []).length, [page.placements]);
    // 卡片 / 列表跟著帳號（偏好設定也能改）。/ Card / list follows the account (also in Preferences).
    const [view, setView] = useViewMode("keys");
    const keyFilter = useKeyListFilter(page.keys, devicesOf, view === "card");
    // 有能用的裝置才給「放到裝置」。/ "Put on devices" only when there is a device to put it on.
    const canPlace = page.devices.length > 0;
    const expiry = useMemo(() => {
        const states = page.keys.map((k) => expiryState(k.expires_at));
        return { expired: states.filter((s) => s === "expired").length, soon: states.filter((s) => s === "soon").length };
    }, [page.keys]);

    return (
        <section aria-label={t("keys.mine")} ref={top} className="scroll-mt-20 space-y-3">
            {/* 到期提醒：已到期的被拒絕、也從裝置移除；7 天內到期的先提醒。/ Expired keys are refused and removed; warn a week ahead. */}
            {(expiry.expired > 0 || expiry.soon > 0) && (
                <Callout tone={expiry.expired > 0 ? "danger" : "warning"}>
                    {expiry.expired > 0 && t("keys.expiry.bannerExpired", { count: expiry.expired })}
                    {expiry.expired > 0 && expiry.soon > 0 && " "}
                    {expiry.soon > 0 && t("keys.expiry.bannerSoon", { count: expiry.soon })} {t("keys.expiry.bannerHow")}
                </Callout>
            )}

            {page.loading && page.keys.length === 0 ? (
                <div className="flex justify-center py-12 text-muted-foreground">
                    <div className="mr-3 h-8 w-8 animate-spin rounded-full border-b-2 border-primary" />
                    {t("keys.loading")}
                </div>
            ) : page.keys.length === 0 ? (
                // 怎麼開始在上面的「開始使用」；這裡只說清單是空的。/ How to start is the block above; this only says the list is empty.
                <p className="rounded-xl border border-dashed border-border px-4 py-8 text-center text-sm text-muted-foreground">{t("keys.emptyTitle")}</p>
            ) : (
                <div>
                    <KeyListFilterBar filter={keyFilter} trailing={<ViewToggle value={view} onChange={setView} />} />
                    {keyFilter.visible.length > 0 &&
                        (view === "card" ? (
                            <KeyCards
                                keys={keyFilter.visible}
                                placements={page.placements}
                                groupNameOf={groupNameOf}
                                onDetails={(k) => openDetails(k.id)}
                                onPlace={canPlace ? (k) => openDetails(k.id, "devices") : undefined}
                                onDelete={setDeleting}
                                onDevice={openDevice}
                            />
                        ) : (
                            <KeyList
                                keys={keyFilter.visible}
                                placements={page.placements}
                                groupNameOf={groupNameOf}
                                onDetails={(k) => openDetails(k.id)}
                                onPlace={canPlace ? (k) => openDetails(k.id, "devices") : undefined}
                                onDelete={setDeleting}
                            />
                        ))}
                    <KeyListFilterFooter filter={keyFilter} anchor={top} />
                </div>
            )}
        </section>
    );
}
