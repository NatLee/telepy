/**
 * 一台裝置的金鑰視窗，分頁放在左側欄（跟偏好設定一樣），視窗固定高度、切頁不跳動。
 * - 頂端狀態列（固定不捲，每頁都在）：是否同步完成、上次檢查時間、唯一的「立即同步」（套用清單 + 重讀每個帳號），以及「金鑰去哪」的資訊按鈕。
 * - 「你的金鑰」：金鑰與金鑰群組在同一張清單（MyKeysOnDevice）——群組一段、組員在下，每把金鑰一列寫明怎麼到這台、裝到哪些帳號、每個帳號的狀態。
 * - 「裝置上的金鑰」：每個帳號一張卡，檔案裡的每把金鑰 × 清單狀態（已在裝置上 / 安裝中 / 失敗 / 移除中 / 服務金鑰 / 手動加的 / 非 Telepy），
 *   在同一列直接處理；列很多時 toolbar 多一列搜尋 / 帳號 / 分類、每張卡先顯示幾列、勾選後一次從裝置移除（KeyRowFilter）。
 * - 「最近的移除」（擁有者 / ADMIN）：7 天內的移除，每筆可還原；批次移除後頁尾也留一列「已移除 N 把 — 還原」。
 * One device's key panel with tabs in a side rail (like Preferences) and a fixed height. A status bar on every
 * tab carries the single "sync now" and the "where keys go" info button. "Your keys" lists keys and key groups
 * together (a section per group, one row per key with how it gets here, its accounts and their state); "On the
 * device" has one card per account comparing the list with the account's authorized_keys (search, buckets and
 * bulk removal for long files); "Recent removals" (owners / ADMIN) restores removals from the last 7 days.
 * Account cards name the key file (Windows admins = the shared administrators_authorized_keys).
 *
 * 這個檔是視窗本身（分頁、工具列、移除別人金鑰前的詢問）；帳號卡與每一列在 `DeviceKeyRows.tsx`，狀態列、「金鑰去哪」、
 * 還原列與「最近的移除」在 `DeviceKeysStatus.tsx`。
 * This file is the dialog itself (tabs, toolbar, the question before removing someone else's key); account cards and
 * rows are in `DeviceKeyRows.tsx`; the status bar, "where keys go", the undo bar and Recent removals are in
 * `DeviceKeysStatus.tsx`.
 */
import React, { useEffect, useMemo, useState } from "react";
import {
    FileKey,
    HardDrive,
    History,
    KeyRound,
    Layers,
    Loader2,
    Trash2,
    UserX,
    ArrowRight,
} from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { NavTabLabel, NavTabs } from "@/components/ui/nav-tabs";
import { Chip, SectionHeading } from "@/components/ui/section";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { useI18n } from "@/lib/i18n";
import { shortFingerprint } from "@/lib/sshKeys";
import { type DeviceKeysState } from "@/hooks/useDeviceKeys";
import type { ViewAccount, ViewRow } from "@/types/keys";
import { splitUnplaced } from "@/lib/keyRows";
import { uniqueGroups } from "@/lib/keySource";
import { OnlineDot, RoleBadge } from "./DeviceMatrix";
import { MyKeysOnDevice } from "./MyKeysOnDevice";
import { reachSummary } from "@/lib/myKeysHere";
import { useFeatures } from "@/hooks/useFeatures";
import { RowFilterBar, useRowFilter, useRowSelection } from "./KeyRowFilter";
import Link from "next/link";
import { PlacementDialog, RemovalsPanel, StatusBar, UndoBar, useNow } from "./DeviceKeysStatus";
import { AccountCard, KeyRowView, pathCount } from "./DeviceKeyRows";

/** 要移除的別人的金鑰（清單列或清單外那兩區）。/ Someone else's key to remove (a list row or the two areas outside the cards). */
interface OthersRemoval {
    userKeyId: number;
    owner: string;
    key: string;
    /** 他經由哪些金鑰群組也把它帶來。/ Their key groups that bring it too. */
    groups: string[];
}

const NO_ACCOUNTS: ViewAccount[] = [];

export type DeviceKeysTab = "keys" | "accounts" | "removals";

export function DeviceKeysModal({
    tunnelId,
    dk,
    onClose,
    initialTab = null,
    onTabChange,
    onOpenKey,
}: {
    tunnelId: number | null;
    /**
     * 這台的資料與寫入（`useDeviceKeys`），由一直掛著的上層持有：換到一把金鑰再退回來，還在跑的寫入和它的重讀不會被忘掉。
     * This device's data and writes (`useDeviceKeys`), held by a parent that stays mounted: switching to a key and back
     * does not forget a write in flight or its re-read.
     */
    dk: DeviceKeysState;
    onClose: () => void;
    /** 先開哪一頁（網址的 `tab`）；null = 依內容決定。/ The tab to start on (the URL's `tab`); null = decided by content. */
    initialTab?: DeviceKeysTab | null;
    /** 換頁時（檢視視窗把它寫回網址，退回來時還在同一頁）。/ On a tab change (the inspector writes it back to the URL). */
    onTabChange?: (tab: DeviceKeysTab) => void;
    /** 打開自己的一把金鑰的詳細資訊（檢視視窗會留下「← 這台」）。/ Open one of my keys' details (the inspector keeps "← this device"). */
    onOpenKey?: (keyId: number) => void;
}) {
    // 「個人 SSH 金鑰」被關掉：不能把自己的金鑰加進清單。/ Personal keys turned off: you cannot add your own keys.
    const keysOn = useFeatures().has("keys.personal");
    const { t } = useI18n();
    const [confirm, setConfirm] = useState<{ username: string; row: ViewRow } | null>(null);
    // 移除別人的金鑰前先說清楚：他的分享還在、能再加回來；要擋他請結束分享。/ Before removing someone else's key: their share stays.
    const [othersConfirm, setOthersConfirm] = useState<OthersRemoval | null>(null);
    const now = useNow(15_000);
    const d = dk.data;
    const [bulkConfirm, setBulkConfirm] = useState(false);
    const [placement, setPlacement] = useState(false);
    const accounts = d?.view.accounts ?? NO_ACCOUNTS;
    const filter = useRowFilter(accounts, !!d?.tunnel.online);
    const selection = useRowSelection(accounts);
    // 篩選時，沒有符合列的帳號收起來（「需要處理」時有錯誤的帳號照樣顯示）。
    // While filtering, accounts without matches fold away (failing accounts stay under "needs attention").
    const shownAccounts = filter.filtering ? filter.accounts.filter((a) => a.rows.length > 0 || (filter.bucket === "attention" && a.account.error)) : filter.accounts;
    const foldedAccounts = filter.accounts.length - shownAccounts.length;
    const bulkSummary = useMemo(() => [...selection.groups].map(([user, fps]) => `${user} (${fps.length})`).join(", "), [selection.groups]);

    // 在清單上、卻沒有任何帳號能裝的（擁有者還沒給帳號）。/ On the list but in no account yet.
    // 擁有者停用的另外列（灰掉）：清單留著，重新啟用就裝回去。/ Disabled owners' entries are listed apart, greyed.
    const { suspended, unplaced } = useMemo(() => splitUnplaced(d?.entries ?? []), [d]);

    // 分頁：換一台裝置就回到預設那頁。/ Tabs: back to the default tab for every device.
    const [tab, setTab] = useState<{ tunnel: number | null; value: DeviceKeysTab | null }>({ tunnel: tunnelId, value: initialTab });
    if (tab.tunnel !== tunnelId) setTab({ tunnel: tunnelId, value: null });
    // 網址的分頁變了（上一頁 / 下一頁落在這台的另一頁）：跟著它。/ The URL's tab changed (Back / Forward on this device): follow it.
    const [seenTab, setSeenTab] = useState(initialTab);
    if (initialTab !== seenTab) {
        setSeenTab(initialTab);
        setTab({ tunnel: tunnelId, value: initialTab });
    }
    // 有自己的金鑰或群組就先看「你的金鑰」，否則先看帳號。/ Start on "Your keys" when there are any, else the accounts.
    const hasMine = keysOn && !!d && (d.my_keys.length > 0 || (d.my_key_groups ?? []).length > 0);
    const showRemovals = !!d?.can_manage;
    const fallback: DeviceKeysTab = hasMine ? "keys" : "accounts";
    const active: DeviceKeysTab = tab.value === "keys" && !keysOn ? "accounts" : tab.value === "removals" && !showRemovals ? fallback : (tab.value ?? fallback);
    const bodyRef = React.useRef<HTMLDivElement>(null);
    // 從「由群組授予」過來時，「你的金鑰」要停在哪些群組。/ Where Your keys lands when coming from "Given by a group".
    const [landOn, setLandOn] = useState<{ groupIds: number[]; seq: number } | null>(null);
    const loadRemovals = dk.loadRemovals;
    useEffect(() => {
        if (active === "removals") void loadRemovals();
    }, [active, loadRemovals]);
    const pick = (value: DeviceKeysTab) => {
        setTab({ tunnel: tunnelId, value });
        onTabChange?.(value);
        // 各頁共用同一個捲動區，切頁時回到頂端。/ The pages share one scroll area; start at the top.
        const scroller = bodyRef.current?.parentElement;
        if (scroller) scroller.scrollTop = 0;
    };

    const failedAccounts = accounts.filter((a) => a.error || a.rows.some((r) => r.state === "error")).length;
    const reach = d ? reachSummary(d.my_keys) : null;
    const tabs = d
        ? [
              ...(keysOn
                  ? [{ value: "keys" as const, label: t("keys.device.tabKeys"), hint: t("keys.device.tabKeysHint", { here: reach?.here ?? 0, total: reach?.total ?? 0 }), icon: <KeyRound /> }]
                  : []),
              {
                  value: "accounts" as const,
                  label: <NavTabLabel label={t("keys.device.tabAccounts")} mark={failedAccounts > 0 ? "error" : null} />,
                  hint: t("keys.device.tabAccountsHint", { count: accounts.length }),
                  icon: <FileKey />,
              },
              ...(showRemovals ? [{ value: "removals" as const, label: t("keys.undo.recent"), hint: t("keys.device.tabRemovalsHint", { days: dk.removals?.days ?? 7 }), icon: <History /> }] : []),
          ]
        : [];

    return (
        <Modal
            isOpen={tunnelId !== null}
            onClose={onClose}
            // 身分卡：上方小字說這是一台通道裝置，大標題只放名稱，下面一行是你在這台的角色、上線狀態和它的通道頁。
            // An identity card: a small line says this is a tunnel device, the title is its name, the line below your
            // role here, whether it is online and a way to its tunnel page.
            eyebrow={d ? t("keys.device.kind") : undefined}
            title={d ? d.tunnel.host_friendly_name : t("keys.device.titleLoading")}
            description={
                d ? (
                    <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-1">
                        <RoleBadge role={d.tunnel.role} />
                        <OnlineDot online={d.tunnel.online} />
                        <Link href={`/tunnels/${d.tunnel.id}`} prefetch={false} className="inline-flex items-center gap-0.5 rounded-sm text-[0.75rem] text-primary underline-offset-4 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                            {t("keys.device.openTunnel")}
                            <ArrowRight className="size-3" aria-hidden />
                        </Link>
                    </span>
                ) : undefined
            }
            icon={<HardDrive />}
            size="5xl"
            fixedHeight
            isLoading={dk.loading && !d}
            nav={d ? <NavTabs tabs={tabs} value={active} onChange={pick} aria-label={t("keys.device.titleLoading")} /> : undefined}
            toolbar={
                d ? (
                    <div className="space-y-2.5">
                        <StatusBar d={d} syncing={dk.syncing} onSync={() => dk.sync()} now={now} onInfo={() => setPlacement(true)} />
                        {active === "accounts" && <RowFilterBar filter={filter} />}
                    </div>
                ) : undefined
            }
            footer={
                <>
                    {/* 勾選的列只在「裝置上的金鑰」那頁才有，批次移除也只在那頁出現。/ Ticked rows and bulk removal belong to the accounts tab only. */}
                    {d && dk.lastRemoval && (active !== "accounts" || selection.count === 0) && (
                        <UndoBar last={dk.lastRemoval} busy={dk.busy} online={d.tunnel.online} onUndo={() => dk.lastRemoval && dk.restore(dk.lastRemoval.ids)} onDismiss={dk.dismissRemoval} />
                    )}
                    {d?.can_manage && active === "accounts" && selection.count > 0 && (
                        <span className="mr-auto flex flex-wrap items-center gap-x-2 gap-y-1">
                            <span className="text-sm text-foreground">{t("keys.rows.selected", { count: selection.count })}</span>
                            <Button variant="ghost" size="sm" onClick={selection.clear} disabled={dk.busy === "bulk"}>
                                {t("keys.rows.clearSelection")}
                            </Button>
                        </span>
                    )}
                    <Button variant="outline" onClick={onClose}>{t("common.close")}</Button>
                    {d?.can_manage && active === "accounts" && selection.count > 0 && (
                        <Button variant="destructive" onClick={() => setBulkConfirm(true)} disabled={dk.busy === "bulk" || !d.tunnel.online}>
                            {dk.busy === "bulk" ? <Loader2 className="animate-spin" /> : <Trash2 />} {t("keys.rows.removeSelected", { count: selection.count })}
                        </Button>
                    )}
                </>
            }
        >
            <div ref={bodyRef}>
                {dk.notFound && <Callout tone="danger">{t("keys.device.notFound")}</Callout>}
                {d && (
                    <>
                        {/* 你的金鑰 + 金鑰群組：同一張清單 / Your keys and key groups in one list */}
                        {keysOn && (
                            <div role="tabpanel" hidden={active !== "keys"}>
                                <MyKeysOnDevice
                                    d={d}
                                    busy={dk.busy}
                                    locked={dk.locked}
                                    onOpenKey={onOpenKey}
                                    onToggle={dk.toggleMine}
                                    onAddAll={dk.addAllMine}
                                    onSetAccounts={dk.setAccounts}
                                    onToggleGroup={(id, on, grantId) => void dk.toggleGroup(id, on, grantId)}
                                    landOn={landOn}
                                    onNavigate={() => {
                                        /* 連結自己會換頁（金鑰頁），檢視視窗跟著網址關掉。/ The link navigates; the inspector follows the URL. */
                                    }}
                                />
                            </div>
                        )}

                        {/* 每個帳號：清單 × 裝置上實際內容 / Each account: the list × what is on the device */}
                        <div role="tabpanel" hidden={active !== "accounts"} className="space-y-6">
                            {d.platform?.error && d.can_manage && !filter.filtering && <Callout tone="warning">{t(d.platform.held ? "keys.device.platformErrorHeld" : "keys.device.platformError", { error: d.platform.error })}</Callout>}
                            <section className="space-y-3">
                                <SectionHeading title={t("keys.device.accounts")} description={d.can_manage ? t("keys.device.accountsHintManager") : t("keys.device.accountsHintSharee")} />
                                {d.view.accounts.length === 0 ? (
                                    <p className="rounded-xl border border-dashed border-border px-4 py-4 text-center text-sm text-muted-foreground">{t("keys.device.noAccounts")}</p>
                                ) : (
                                    <>
                                        {shownAccounts.map(({ account: a, rows }) => (
                                            <AccountCard
                                                key={a.username}
                                                account={a}
                                                rows={rows}
                                                d={d}
                                                now={now}
                                                filter={filter}
                                                selection={d.can_manage ? selection : undefined}
                                                people={d.people ?? []}
                                                renderRow={(r, i) => (
                                                    <KeyRowView
                                                        key={`${r.state}:${r.fingerprint ?? r.line_no ?? i}`}
                                                        row={r}
                                                        account={a.username}
                                                        accountError={a.error}
                                                        d={d}
                                                        busy={dk.busy}
                                                        locked={dk.locked}
                                                        onRemoveFromList={(row) => row.user_key_id !== null && dk.removeEntry(row.user_key_id)}
                                                        onRemoveOthers={(row) =>
                                                            row.user_key_id !== null &&
                                                            setOthersConfirm({ userKeyId: row.user_key_id, owner: row.owner ?? "", key: row.name || row.comment || shortFingerprint(row.fingerprint ?? null), groups: (row.groups ?? []).map((g) => g.name) })
                                                        }
                                                        onAddToList={(row) => row.user_key_id !== null && dk.toggleMine(row.user_key_id, true)}
                                                        onRemoveFromDevice={(username, row) => setConfirm({ username, row })}
                                                        onGoToKeys={
                                                            keysOn
                                                                ? (groupIds) => {
                                                                      setLandOn((p) => ({ groupIds, seq: (p?.seq ?? 0) + 1 }));
                                                                      pick("keys");
                                                                  }
                                                                : undefined
                                                        }
                                                        selection={d.can_manage ? selection : undefined}
                                                    />
                                                )}
                                            />
                                        ))}
                                        {filter.filtering && (shownAccounts.length === 0 || foldedAccounts > 0) && (
                                            <p className="flex flex-wrap items-center justify-center gap-x-2 rounded-xl border border-dashed border-border px-4 py-3 text-center text-sm text-muted-foreground">
                                                {shownAccounts.length === 0 ? t("keys.rows.noMatch") : t("keys.rows.otherAccounts", { count: foldedAccounts })}
                                                <Button variant="ghost" size="xs" className="text-primary hover:text-primary" onClick={filter.reset}>
                                                    {t("keys.rows.clearFilter")}
                                                </Button>
                                            </p>
                                        )}
                                    </>
                                )}
                            </section>

                            {suspended.length > 0 && !filter.filtering && (
                                <section>
                                    <SectionHeading title={t("keys.device.suspended")} description={t("keys.device.suspendedHint")} className="mb-2.5" />
                                    <ul className="divide-y divide-border/70 rounded-xl bg-surface ring-1 ring-inset ring-border">
                                        {suspended.map((e) => (
                                            <li key={e.user_key_id} className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5 text-muted-foreground">
                                                <span className="flex min-w-0 flex-wrap items-center gap-2">
                                                    <Chip title={t("keys.device.suspendedTip", { owner: e.owner.username })}>
                                                        <UserX aria-hidden /> {t("keys.device.suspendedChip")}
                                                    </Chip>
                                                    <span className="truncate text-sm">{e.name}</span>
                                                    <Chip>{e.mine ? t("keys.device.you") : e.owner.username}</Chip>
                                                    <span className="font-mono text-xs" title={e.fingerprint ?? ""}>{shortFingerprint(e.fingerprint)}</span>
                                                    {uniqueGroups(e.groups).map((g) => (
                                                        <Chip key={g.id} title={t("groups.viaGroup", { name: g.name })}>
                                                            <Layers aria-hidden /> {t("groups.viaGroupShort", { name: g.name })}
                                                        </Chip>
                                                    ))}
                                                </span>
                                                {e.direct && d.can_manage && (
                                                    <Button
                                                        variant="ghost"
                                                        size="xs"
                                                        className="text-destructive hover:bg-destructive/8 hover:text-destructive"
                                                        disabled={dk.busy === `entry:${e.user_key_id}` || dk.locked}
                                                        onClick={() =>
                                                            e.mine ? dk.removeEntry(e.user_key_id) : setOthersConfirm({ userKeyId: e.user_key_id, owner: e.owner.username, key: e.name, groups: e.groups.map((g) => g.name) })
                                                        }
                                                    >
                                                        <Trash2 /> {t("keys.row.removeFromList")}
                                                    </Button>
                                                )}
                                            </li>
                                        ))}
                                    </ul>
                                </section>
                            )}

                            {unplaced.length > 0 && !filter.filtering && (
                                <section>
                                    <SectionHeading title={t("keys.device.unplaced")} description={t("keys.device.unplacedHint")} className="mb-2.5" />
                                    <ul className="divide-y divide-border/70 rounded-xl ring-1 ring-inset ring-border">
                                        {unplaced.map((e) => (
                                            <li key={e.user_key_id} className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5">
                                                <span className="flex min-w-0 flex-wrap items-center gap-2">
                                                    <span className="truncate text-sm text-foreground">{e.name}</span>
                                                    <Chip tone={e.mine ? "primary" : "neutral"}>{e.mine ? t("keys.device.you") : e.owner.username}</Chip>
                                                    <span className="font-mono text-xs text-muted-foreground" title={e.fingerprint ?? ""}>{shortFingerprint(e.fingerprint)}</span>
                                                </span>
                                                {uniqueGroups(e.groups).map((g) => (
                                                    <Chip key={g.id} title={t("groups.viaGroup", { name: g.name })}>
                                                        <Layers aria-hidden /> {t("groups.viaGroupShort", { name: g.name })}
                                                    </Chip>
                                                ))}
                                                {e.direct && (e.mine || d.can_manage) && (
                                                    <Button
                                                        variant="ghost"
                                                        size="xs"
                                                        className="text-destructive hover:bg-destructive/8 hover:text-destructive"
                                                        disabled={dk.busy === `entry:${e.user_key_id}` || dk.locked}
                                                        onClick={() =>
                                                            e.mine ? dk.removeEntry(e.user_key_id) : setOthersConfirm({ userKeyId: e.user_key_id, owner: e.owner.username, key: e.name, groups: e.groups.map((g) => g.name) })
                                                        }
                                                    >
                                                        <Trash2 /> {t("keys.row.removeFromList")}
                                                    </Button>
                                                )}
                                            </li>
                                        ))}
                                    </ul>
                                </section>
                            )}
                        </div>

                        {showRemovals && (
                            <div role="tabpanel" hidden={active !== "removals"}>
                                <RemovalsPanel removals={dk.removals} failed={dk.removalsFailed} busy={dk.busy} online={d.tunnel.online} onRestore={(id) => dk.restore([id])} now={now} />
                            </div>
                        )}
                    </>
                )}
            </div>
            <ConfirmDialog
                isOpen={!!confirm}
                onClose={() => setConfirm(null)}
                onConfirm={async () => {
                    if (confirm?.row.fingerprint) await dk.removeLine(confirm.username, confirm.row.fingerprint);
                    setConfirm(null);
                }}
                title={t("keys.row.removeTitle")}
                message={t("keys.row.removeMessage", {
                    key: confirm?.row.name || confirm?.row.comment || shortFingerprint(confirm?.row.fingerprint ?? null),
                    account: confirm?.username ?? "",
                })}
                confirmText={t("keys.row.removeFromDevice")}
                isDestructive
            />
            {d && <PlacementDialog d={d} isOpen={placement} onClose={() => setPlacement(false)} />}
            {d && (
                <ConfirmDialog
                    isOpen={!!othersConfirm}
                    onClose={() => setOthersConfirm(null)}
                    onConfirm={async () => {
                        if (othersConfirm) await dk.removeEntry(othersConfirm.userKeyId);
                        setOthersConfirm(null);
                    }}
                    title={t("keys.people.removeTitle", { name: othersConfirm?.owner ?? "" })}
                    message={(() => {
                        if (!othersConfirm) return "";
                        const { owner: name, key } = othersConfirm;
                        const p = (d.people ?? []).find((x) => x.username === name);
                        const base =
                            p?.access === "owner"
                                ? t("keys.people.removeBodyOwner", { name, key })
                                : !p
                                  ? t("keys.people.removeBodyNoAccess", { name, key })
                                  : pathCount(p) > 1
                                    ? t("keys.people.removeBodyMany", { name, key, count: pathCount(p) })
                                    : !p.direct && (p.groups?.[0]?.group ?? p.via_group)
                                      ? t("keys.people.removeBodyGroup", { name, key, group: p.groups?.[0]?.group ?? p.via_group ?? "" })
                                      : t("keys.people.removeBody", { name, key });
                        // 他的金鑰群組也把它帶來：只拿掉直接加的那筆，金鑰還在。/ Their key group brings it too: only the direct entry goes.
                        return othersConfirm.groups.length > 0 ? `${base} ${t("keys.people.alsoViaGroup", { groups: othersConfirm.groups.join(", ") })}` : base;
                    })()}
                    confirmText={t("keys.people.removeKeyOnly")}
                    isDestructive
                >
                    <Link href={`/tunnels/${d.tunnel.id}?tab=access`} prefetch={false} className="text-sm text-primary underline-offset-4 hover:underline">
                        {t("keys.people.manageArrow")}
                    </Link>
                </ConfirmDialog>
            )}
            <ConfirmDialog
                isOpen={bulkConfirm && active === "accounts"}
                onClose={() => setBulkConfirm(false)}
                onConfirm={async () => {
                    if (await dk.removeLines(selection.groups)) selection.clear();
                    setBulkConfirm(false);
                }}
                title={t("keys.rows.removeSelectedTitle", { count: selection.count })}
                message={t("keys.rows.removeSelectedMessage", { accounts: bulkSummary })}
                confirmText={t("keys.rows.removeSelected", { count: selection.count })}
                isDestructive
            />
        </Modal>
    );
}
