"use client";

/**
 * SSH 金鑰（一頁）：工具列一排——「清單 / 對照表」、說明與新增群組；清單 = 依金鑰群組分段的金鑰（每段標題就是群組，
 * `GroupedKeys`），對照表 = 金鑰 × 裝置（`DeviceMatrix`，以前的「放到裝置」）。看法存在網址（`?view=matrix`）。
 * 到期提醒、搜尋 / 分類 / 排序與分頁對全部金鑰；卡片 / 列表跟著帳號（`view_modes.keys`）。還沒有金鑰時只說一句——
 * 怎麼開始在上面的「開始使用」（`KeysStart`）。外框、資料與視窗在 `layout.tsx` / `KeysArea`。
 * SSH keys (one page): one toolbar row — "List / Matrix", the explainer and new group; the list = keys sectioned by
 * key group (each section's header is the group, `GroupedKeys`), the matrix = keys × devices (`DeviceMatrix`, the
 * former "On devices"). The view lives in the URL (`?view=matrix`). The expiry notice, search / buckets / sort and pages
 * cover every key; card / list follows the account (`view_modes.keys`). With no keys this part says one line — how to
 * start is the getting-started block above (`KeysStart`). The frame, data and dialogs live in `layout.tsx` /
 * `KeysArea`.
 */
import React, { useCallback, useMemo, useRef } from "react";
import { HardDrive, Info, KeyRound, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Segmented } from "@/components/ui/segmented";
import { ViewToggle } from "@/components/ui/ViewToggle";
import { DeviceMatrix } from "@/components/keys/DeviceMatrix";
import { GroupedKeys } from "@/components/keys/GroupedKeys";
import { KeyColumnsPicker, useKeyColumns } from "@/components/keys/KeyColumnsPicker";
import { useKeyGroupActions } from "@/components/keys/KeyGroupActions";
import { KeyListFilterBar, KeyListNoMatch, useKeyListFilter } from "@/components/keys/KeyListFilter";
import { useKeysArea } from "@/components/keys/KeysArea";
import { useKeysView } from "@/hooks/useKeysView";
import { useViewMode } from "@/hooks/useViewMode";
import { useI18n } from "@/lib/i18n";
import { keyGroupText, keySections } from "@/lib/groups";
import { expiryState } from "@/lib/keyExpiry";

export default function KeysPage() {
    const { t } = useI18n();
    const { page, keyGroups, tunnelGroups, openDetails, openDevice, setDeleting } = useKeysArea();
    const [view, setView] = useKeysView();
    const top = useRef<HTMLElement>(null);
    // 金鑰多時：搜尋 / 分類 / 排序（對全部金鑰），結果再依群組分段、每段分頁。/ Many keys: search, buckets and sort over every key, then sections and pages.
    const devicesOf = useCallback((id: number) => (page.placements.get(id) ?? []).length, [page.placements]);
    // 卡片 / 列表跟著帳號（偏好設定也能改）。/ Card / list follows the account (also in Preferences).
    const [mode, setMode] = useViewMode("keys");
    // 搜尋也看金鑰所在群組的名稱、說明、標籤（搜群組名稱就列出它的金鑰，數量與分類照樣對）。
    // The search also covers the key's group name, description and labels (a group's name lists its keys; counts and buckets agree).
    const groupText = useMemo(() => keyGroupText(keyGroups.groups), [keyGroups.groups]);
    const extraOf = useCallback((id: number) => groupText.get(id) ?? [], [groupText]);
    const keyFilter = useKeyListFilter(page.keys, devicesOf, extraOf);
    const sections = useMemo(
        () => keySections(keyGroups.groups, keyFilter.keys, keyFilter.appliedQuery, keyFilter.filtering),
        [keyGroups.groups, keyFilter.keys, keyFilter.appliedQuery, keyFilter.filtering]
    );
    const groupActions = useKeyGroupActions({ api: keyGroups, keys: page.keys, tunnelGroups: tunnelGroups.groups, devices: page.devices, onRefused: () => void page.refresh() });
    const { columns, setChosen } = useKeyColumns(page.keys);
    // 有能用的裝置才給「放到裝置」。/ "Put on devices" only when there is a device to put it on.
    const canPlace = page.devices.length > 0;
    const expiry = useMemo(() => {
        const states = page.keys.map((k) => expiryState(k.expires_at));
        return { expired: states.filter((s) => s === "expired").length, soon: states.filter((s) => s === "soon").length };
    }, [page.keys]);
    // 沒有金鑰時等群組也讀完再說「還沒有金鑰」：有群組就照樣列出（才能編輯、授予、刪除）。
    // With no keys, wait for the groups before saying "no keys yet": existing groups are still listed (to edit, give, delete).
    const loadingFirst = page.keys.length === 0 && (page.loading || !keyGroups.loaded);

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
                {view === "keys" && (
                    <span className="ml-auto flex flex-wrap items-center gap-2">
                        {/* 手機上只留圖示（名稱仍在），工具列才不會排成三行。/ Icon only on phones (the name stays), so the toolbar keeps to two rows. */}
                        <Button variant="outline" size="sm" onClick={groupActions.info} aria-label={t("groups.key.howAria")} title={t("groups.key.howAria")}>
                            <Info /> <span className="max-sm:hidden">{t("groups.key.howAria")}</span>
                        </Button>
                        <Button variant="outline" size="sm" onClick={groupActions.create}>
                            <Plus /> {t("groups.new")}
                        </Button>
                    </span>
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
                        keys={columns}
                        toolbar={<KeyColumnsPicker keys={page.keys} columns={columns} onChange={setChosen} />}
                        tunnelGroups={tunnelGroups.groups}
                        pending={page.pending}
                        syncing={page.syncing}
                        locked={page.devicesBehind}
                        onToggle={page.toggle}
                        onSync={page.syncDevice}
                        onManage={(d) => openDevice(d.tunnel_id)}
                    />
                </div>
            ) : page.keys.length === 0 && keyGroups.groups.length === 0 ? (
                // 怎麼開始在上面的「開始使用」；這裡只說清單是空的。/ How to start is the block above; this only says the list is empty.
                <p className="rounded-xl border border-dashed border-border px-4 py-8 text-center text-sm text-muted-foreground">{t("keys.emptyTitle")}</p>
            ) : (
                <div>
                    <KeyListFilterBar filter={keyFilter} trailing={<ViewToggle value={mode} onChange={setMode} />} />
                    <GroupedKeys
                        grouped={keyGroups.groups.length > 0}
                        sections={sections}
                        filtered={keyFilter.keys}
                        anchor={top}
                        resetKey={`${keyFilter.appliedQuery}|${keyFilter.bucket}|${keyFilter.sort}`}
                        cards={mode === "card"}
                        placements={page.placements}
                        tunnelGroups={tunnelGroups.groups}
                        actions={groupActions}
                        onDetails={(k) => openDetails(k.id)}
                        onPlace={canPlace ? (k) => openDetails(k.id, "devices") : undefined}
                        onDelete={setDeleting}
                        onDevice={openDevice}
                    />
                    {/* 搜尋 / 分類之後畫面上一段都沒有：說一句並給「清除」。/ Nothing on screen after search / bucket: say so with "Clear". */}
                    {keyFilter.filtering && (keyGroups.groups.length > 0 ? sections.length === 0 : keyFilter.keys.length === 0) && <KeyListNoMatch filter={keyFilter} />}
                </div>
            )}
            {groupActions.dialogs}
        </section>
    );
}
