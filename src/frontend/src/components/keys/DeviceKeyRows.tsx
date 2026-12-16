/**
 * 裝置金鑰視窗（`DeviceKeysModal`）「裝置上的金鑰」分頁的一張帳號卡：依「誰的」分段的標題、每把金鑰一列（狀態、來源、
 * 在同一列處理的動作），以及只由金鑰群組授予的列為什麼沒有移除鈕。
 * One account card of the device keys panel's (`DeviceKeysModal`) "On the device" tab: section headers by whose keys
 * they are, one row per key (state, source, its action in place), and why a row only a key group grants has no
 * remove button.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useMemo, useState } from "react";
import {
    CircleAlert,
    CircleCheck,
    CircleDashed,
    Clock3,
    FileWarning,
    Info,
    Laptop,
    Layers,
    Loader2,
    Lock,
    Plus,
    Server,
    ShieldCheck,
    Trash2,
    UserPen,
    UserX,
    ArrowRight,
    UserRound,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Chip } from "@/components/ui/section";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { shortFingerprint } from "@/lib/sshKeys";
import type { TranslationKey } from "@/locales/en";
import type { DeviceKeys, RowState, ViewAccount, ViewRow } from "@/types/keys";
import { isRemovable, ownerDisabledNote, rowSections } from "@/lib/keyRows";
import { AccountDisabled } from "@/components/tunnels/AccountDisabled";
import type { DevicePerson } from "@/types/keys";
import { uniqueGroups } from "@/lib/keySource";
import { RowsMore, SelectAllRemovable, useRowLimit, type RowFilterState, type RowSelection } from "./KeyRowFilter";
import Link from "next/link";
import { ago } from "./DeviceKeysStatus";

type Tone = "neutral" | "success" | "warning" | "danger" | "primary";

const ROW: Record<RowState, { label: TranslationKey; tip: TranslationKey; tone: Tone; icon: React.ComponentType<{ size?: number; className?: string }> }> = {
    service: { label: "keys.row.service", tip: "keys.row.serviceTip", tone: "neutral", icon: Lock },
    installed: { label: "keys.row.installed", tip: "keys.row.installedTip", tone: "success", icon: CircleCheck },
    pending: { label: "keys.row.pending", tip: "keys.row.pendingTip", tone: "warning", icon: Clock3 },
    error: { label: "keys.row.error", tip: "keys.row.errorTip", tone: "danger", icon: CircleAlert },
    removing: { label: "keys.row.removing", tip: "keys.row.removingTip", tone: "warning", icon: Trash2 },
    manual: { label: "keys.row.manual", tip: "keys.row.manualTip", tone: "warning", icon: UserPen },
    unknown: { label: "keys.row.unknown", tip: "keys.row.unknownTip", tone: "neutral", icon: CircleDashed },
    invalid: { label: "keys.row.invalid", tip: "keys.row.invalidTip", tone: "danger", icon: FileWarning },
};

function StateBadge({ row, online }: { row: ViewRow; online: boolean }) {
    const { t } = useI18n();
    const spec = ROW[row.state];
    const Icon = spec.icon;
    // 裝了但還沒在檔案裡看到：灰色勾。離線的「安裝中」寫成等裝置。/ Unverified installs are grey; offline pending says so.
    const unverified = row.state === "installed" && !row.verified;
    // 擁有者停用、Telepy 正在拿掉：說是為什麼。/ Owner disabled and Telepy taking it off: say why.
    const ownerOff = ownerDisabledNote(row) === "removing";
    const label = unverified ? t("keys.row.installedUnverified") : ownerOff ? t("keys.row.ownerDisabledRemoving") : row.state === "pending" && !online ? t("keys.row.waiting") : t(spec.label);
    const tip = unverified ? t("keys.row.installedUnverifiedTip") : ownerOff ? t(online ? "keys.row.ownerDisabledRemovingTip" : "keys.row.ownerDisabledOfflineTip") : row.state === "pending" && !online ? t("keys.row.waitingTip") : t(spec.tip);
    return (
        <TooltipProvider delayDuration={150}>
            <Tooltip>
                <TooltipTrigger asChild>
                    <span tabIndex={0} className="inline-flex rounded-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                        <Chip tone={unverified ? "neutral" : spec.tone}>
                            <Icon className={cn(row.state === "pending" && online && "animate-pulse")} aria-hidden />
                            {label}
                        </Chip>
                    </span>
                </TooltipTrigger>
                <TooltipContent className="max-w-xs text-xs">{tip}</TooltipContent>
            </Tooltip>
        </TooltipProvider>
    );
}

export function KeyRowView({
    row,
    account,
    accountError,
    d,
    busy,
    locked = false,
    onRemoveFromList,
    onRemoveOthers,
    onAddToList,
    onRemoveFromDevice,
    onGoToKeys,
    selection,
}: {
    row: ViewRow;
    account: string;
    /** 帳號卡已顯示的錯誤，列上就不再重複。/ Shown on the account card already; not repeated on the row. */
    accountError: string | null;
    d: DeviceKeys;
    busy: string | null;
    /** 變更或它的重讀還沒完成：按鈕先停用（轉圈只看 `busy`）。/ A change or its re-read is pending: buttons wait (the spinner follows `busy`). */
    locked?: boolean;
    onRemoveFromList: (row: ViewRow) => void;
    /** 別人的金鑰：先說明（他的分享還在、能再加回來）再移除。/ Someone else's key: explain first (their share stays, they can add it again). */
    onRemoveOthers: (row: ViewRow) => void;
    onAddToList: (row: ViewRow) => void;
    onRemoveFromDevice: (account: string, row: ViewRow) => void;
    /** 換到「你的金鑰」分頁並停在這些群組（有個人金鑰功能時）。/ Switch to the Your keys tab, landing on these groups (when personal keys are on). */
    onGoToKeys?: (groupIds: number[]) => void;
    /** 擁有者 / ADMIN 才有：勾選後一次移除。/ Owners / ADMIN only: bulk selection. */
    selection?: RowSelection;
}) {
    const { t } = useI18n();
    // 服務金鑰：標籤已寫「Telepy 服務」，標題說是這條通道的金鑰。/ Service rows: the title says it is this tunnel's key.
    const title = row.state === "service" ? t("keys.row.serviceName") : row.name ?? row.comment ?? shortFingerprint(row.fingerprint ?? null);
    // 只經由金鑰群組來的列沒有可移除的清單項目（改群組或授予）。/ Rows that only come through key groups have no list entry to remove.
    const canRemoveFromList = row.on_list && row.direct !== false && row.user_key_id !== null && (row.mine || d.can_manage);
    // 只由群組授予：沒有移除鈕，改放一個說明（為什麼、去哪裡改）。/ Granted only by a group: no remove button, an explanation instead (why, and where to change it).
    const grantedOnly = row.on_list && row.direct === false && row.user_key_id !== null && (row.groups?.length ?? 0) > 0 && (row.mine || d.can_manage);
    const canAddToList = !row.on_list && row.mine && row.user_key_id !== null && row.state === "manual";
    const canRemoveFromDevice = d.can_manage && (row.state === "manual" || row.state === "unknown") && !!row.fingerprint;
    const rowBusy = busy === `entry:${row.user_key_id}` || busy === `key:${row.user_key_id}` || busy === `line:${account}:${row.fingerprint}` || (busy === "bulk" && !!selection?.isSelected(account, row));
    const selectable = !!selection && canRemoveFromDevice && isRemovable(row);
    return (
        <li className={cn("flex flex-col gap-2 px-3.5 py-2.5 sm:flex-row sm:items-center sm:justify-between", selectable && selection.isSelected(account, row) && "bg-destructive/[0.04]")}>
            <div className="flex min-w-0 items-start gap-2.5">
                {selection && (
                    <span className="flex w-4 shrink-0 justify-center pt-1">
                        {selectable && (
                            <input
                                type="checkbox"
                                className="size-4 cursor-pointer accent-primary"
                                checked={selection.isSelected(account, row)}
                                disabled={busy === "bulk"}
                                onChange={(e) => selection.toggle(account, [row], e.target.checked)}
                                aria-label={t("keys.rows.select", { key: title })}
                            />
                        )}
                    </span>
                )}
            <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    <StateBadge row={row} online={d.tunnel.online} />
                    <span className="min-w-0 truncate text-sm text-foreground">{row.state === "invalid" ? t("keys.row.invalidLine", { line: row.line_no ?? "?" }) : title}</span>
                    {/* 別人的列在他自己那段裡（標題已寫名字），不再重複名字。/ Others' rows sit under their own section header, which names them. */}
                    {row.owner && row.state !== "service" && (row.mine || !(d.people?.length) || (row.device_of?.length ?? 0) > 0) && <Chip tone={row.mine ? "primary" : "neutral"}>{row.mine ? t("keys.device.you") : row.owner}</Chip>}
                    {/* 某條通道的裝置金鑰：說是哪台裝置（看不到的寫「另一條通道」）。/ A tunnel's device key: which device (or "another tunnel"). */}
                    {(row.device_of ?? []).length > 0 && (
                        <Chip className="max-w-full items-start bg-info/10 text-info" title={t("keys.people.deviceKeyTip", { names: (row.device_of ?? []).map((x) => x.name ?? t("keys.people.otherTunnel")).join(", ") })}>
                            <Laptop className="mt-[0.1875rem] shrink-0" aria-hidden />
                            <span className="min-w-0 whitespace-normal text-left [overflow-wrap:anywhere]">
                                {(row.device_of ?? []).length === 1
                                    ? t("keys.deviceOf.chip", { name: row.device_of?.[0]?.name ?? t("keys.people.otherTunnel") })
                                    : t("keys.deviceOf.chipMany", { count: (row.device_of ?? []).length })}
                                {/* 好幾條時名字也給螢幕報讀。/ Several: the names for screen readers too. */}
                                {(row.device_of ?? []).length > 1 && <span className="sr-only">: {(row.device_of ?? []).map((x) => x.name ?? t("keys.people.otherTunnel")).join(", ")}</span>}
                            </span>
                        </Chip>
                    )}
                    {uniqueGroups(row.groups ?? []).map((g) => (
                        <Chip key={g.id} title={row.mine ? t("groups.viaGroupTip", { name: g.name }) : t("groups.viaGroupOther", { name: g.name, owner: row.owner ?? "" })}>
                            <Layers aria-hidden /> {t("groups.viaGroupShort", { name: g.name })}
                        </Chip>
                    ))}
                    {ownerDisabledNote(row) === "manual" && (
                        <Chip tone="warning" title={t("keys.row.ownerDisabledManualTip")}>
                            <UserX aria-hidden /> {t("keys.row.ownerDisabledManual")}
                        </Chip>
                    )}
                    {row.line_count > 1 && (
                        <Chip tone="warning" title={t("keys.rows.linesTip", { count: row.line_count })}>
                            {t("keys.rows.lines", { count: row.line_count })}
                        </Chip>
                    )}
                </div>
                <div className="flex flex-wrap items-center gap-x-2 font-mono text-xs text-muted-foreground">
                    {row.state === "invalid" ? (
                        <span className="truncate" title={row.raw ?? ""}>{row.raw}</span>
                    ) : (
                        <>
                            {row.key_type && <span>{row.key_type}{row.bits ? ` · ${row.bits}` : ""}</span>}
                            {row.fingerprint && <span title={row.fingerprint}>{shortFingerprint(row.fingerprint)}</span>}
                            {row.state !== "service" && row.name && row.comment && <span className="truncate">{row.comment}</span>}
                        </>
                    )}
                </div>
                {row.options && <div className="truncate font-mono text-xs text-warning" title={row.options}>{t("keys.row.options", { options: row.options })}</div>}
                {row.error && row.error !== accountError && (row.state === "error" || row.state === "removing") && <div className="break-words text-xs text-destructive">{row.error}</div>}
            </div>
            </div>
            <div className="flex shrink-0 items-center gap-1 self-start sm:self-center">
                {rowBusy && <Loader2 size={14} className="animate-spin text-muted-foreground" aria-hidden />}
                {canAddToList && (
                    <Button variant="ghost" size="xs" className="text-primary hover:text-primary" disabled={rowBusy || locked} onClick={() => onAddToList(row)}>
                        <Plus /> {t("keys.row.addToList")}
                    </Button>
                )}
                {canRemoveFromList && (
                    <Button
                        variant="ghost"
                        size="xs"
                        className="text-destructive hover:bg-destructive/8 hover:text-destructive"
                        disabled={rowBusy || locked}
                        title={row.mine ? t("keys.row.removeFromListTip") : t("keys.people.removeTipOther", { name: row.owner ?? "" })}
                        aria-label={row.mine ? undefined : t("keys.people.removeAria", { key: title, name: row.owner ?? "" })}
                        onClick={() => (row.mine ? onRemoveFromList(row) : onRemoveOthers(row))}
                    >
                        <Trash2 /> {row.mine ? t("keys.row.removeFromList") : t("keys.people.remove")}
                    </Button>
                )}
                {grantedOnly && <GrantedNote row={row} d={d} onGoToKeys={onGoToKeys} />}
                {canRemoveFromDevice && (
                    <Button variant="ghost" size="xs" className="text-destructive hover:bg-destructive/8 hover:text-destructive" disabled={rowBusy || locked} onClick={() => onRemoveFromDevice(account, row)}>
                        <Trash2 /> {t("keys.row.removeFromDevice")}
                    </Button>
                )}
            </div>
        </li>
    );
}

/**
 * 只由金鑰群組授予的列：清單上沒有它自己的項目，所以沒有移除鈕；這顆按鈕說明為什麼，以及要去哪裡改（自己的 → 「你的金鑰」
 * 分頁取消群組的授予；別人的 → 收回他的存取；通道擁有者的 → 只有他自己能改）。用 Popover，手機點得開。
 * A row only a key group grants: the list has no entry of its own, so there is no remove button; this button says why and
 * where to change it (yours → the Your keys tab, stop giving the group here; someone else's → take back their access; the
 * tunnel owner's → only they can). A popover, so a tap opens it on phones.
 */
function GrantedNote({ row, d, onGoToKeys }: { row: ViewRow; d: DeviceKeys; onGoToKeys?: (groupIds: number[]) => void }) {
    const { t, locale } = useI18n();
    const granting = uniqueGroups(row.groups ?? []);
    const groups = granting
        .map((g) => g.name)
        .join(/^(zh|ja)/.test(locale) ? "、" : ", ");
    const owner = row.owner ?? "";
    const isTunnelOwner = !row.mine && (d.people ?? []).some((p) => p.username === owner && p.access === "owner");
    const [open, setOpen] = useState(false);
    // 「到你的金鑰調整」：先讓提示框在原地收起，收完才換分頁——先換的話，它貼著的這一列被藏起來，淡出時會跑到左上角。
    // "Adjust in Your keys": the popover closes where it is first and the tab changes once it is gone — switching first
    // hid the row it hangs on, and it flew to the top-left corner while fading out.
    const goAfterClose = React.useRef(false);
    return (
        <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
                <Button variant="ghost" size="xs" className="text-muted-foreground">
                    <Layers /> {t("keys.granted.button")}
                    <Info className="opacity-70" />
                </Button>
            </PopoverTrigger>
            <PopoverContent
                align="end"
                className="w-80 space-y-2 p-3 text-xs leading-relaxed"
                onCloseAutoFocus={(e) => {
                    if (!goAfterClose.current) return;
                    goAfterClose.current = false;
                    // 焦點交給要去的群組，不回到這顆按鈕。/ Focus goes to the group landed on, not back to this button.
                    e.preventDefault();
                    onGoToKeys?.(granting.map((g) => g.id));
                }}
            >
                <p className="text-sm text-foreground">{t("keys.granted.title")}</p>
                <p className="text-muted-foreground">
                    {row.mine ? t("keys.granted.mine", { groups }) : isTunnelOwner ? t("keys.granted.otherOwner", { owner, groups }) : t("keys.granted.other", { owner, groups })}
                </p>
                {row.mine && onGoToKeys && (
                    <Button
                        variant="outline"
                        size="xs"
                        onClick={() => {
                            goAfterClose.current = true;
                            setOpen(false);
                        }}
                    >
                        {t("keys.granted.goMine")} <ArrowRight />
                    </Button>
                )}
                {!row.mine && !isTunnelOwner && (
                    <Link href={`/tunnels/${d.tunnel.id}?tab=access`} prefetch={false} className="inline-flex items-center gap-1 text-primary underline-offset-4 hover:underline">
                        {t("keys.people.manage")} <ArrowRight className="size-3" aria-hidden />
                    </Link>
                )}
            </PopoverContent>
        </Popover>
    );
}

export function AccountCard({
    account,
    rows,
    d,
    now,
    filter,
    selection,
    renderRow,
    people = [],
}: {
    account: ViewAccount;
    /** 符合篩選的列。/ Rows matching the filter. */
    rows: ViewRow[];
    d: DeviceKeys;
    now: number;
    filter: RowFilterState;
    selection?: RowSelection;
    renderRow: (row: ViewRow, i: number) => React.ReactNode;
    /** 每個人怎麼拿到這條通道（管理者才有）。/ How each person has this tunnel (managers only). */
    people?: DevicePerson[];
}) {
    const { t, locale } = useI18n();
    const limit = useRowLimit(rows.length, filter.resetKey, filter.filtering);
    // 依「誰的」分段：Telepy 服務 → 你的 → 裝置金鑰 → 每個別人（他怎麼拿到這條通道）→ 不是 Telepy 加的；沒有別人的金鑰就照舊一張清單。
    // Sections by whose: yours → each other person (how they have this tunnel) → not added by Telepy; one plain list without others' keys.
    const { sections, sectioned } = useMemo(() => rowSections(rows, people), [rows, people]);
    const ordered = sectioned ? sections.flatMap((s) => s.rows) : rows;
    const shown = ordered.slice(0, limit.shown);
    return (
        <section className="overflow-hidden rounded-xl ring-1 ring-inset ring-border">
            <header className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 border-b border-border/70 bg-surface px-3.5 py-2">
                <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 font-mono text-sm text-foreground">
                    {account.username} <span className="text-xs text-muted-foreground">{account.file}</span>
                    {account.windows_admin && (
                        <TooltipProvider delayDuration={150}>
                            <Tooltip>
                                <TooltipTrigger asChild>
                                    <span tabIndex={0} className="inline-flex rounded-sm font-sans focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                                        <Chip tone="neutral"><ShieldCheck aria-hidden /> {t("keys.place.adminFile")}</Chip>
                                    </span>
                                </TooltipTrigger>
                                <TooltipContent className="max-w-xs text-xs">{t("keys.place.adminFileTip")}</TooltipContent>
                            </Tooltip>
                        </TooltipProvider>
                    )}
                </span>
                <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                    {selection && <SelectAllRemovable username={account.username} rows={rows} selection={selection} />}
                    <span className="text-xs text-muted-foreground">
                        {account.checked_at
                            ? t("keys.device.accountChecked", { count: account.rows.length, when: ago(account.checked_at, now, locale) })
                            : t("keys.device.accountNotChecked")}
                    </span>
                </span>
            </header>
            {account.error && (
                <div className="px-3.5 pt-2.5">
                    <Callout tone="danger">{t("keys.device.accountError", { error: account.error })}</Callout>
                </div>
            )}
            {rows.length > 0 ? (
                <>
                    {sectioned ? (
                        sections.map((s) => {
                            const here = s.rows.filter((r) => shown.includes(r));
                            if (here.length === 0) return null;
                            return (
                                <div key={s.key}>
                                    <SectionHeader section={s} tunnelId={d.tunnel.id} />
                                    <ul className="divide-y divide-border/70">{here.map((r) => renderRow(r, ordered.indexOf(r)))}</ul>
                                </div>
                            );
                        })
                    ) : (
                        <ul className="divide-y divide-border/70">{shown.map(renderRow)}</ul>
                    )}
                    <RowsMore shown={limit.shown} total={rows.length} onMore={limit.more} onAll={limit.all} />
                </>
            ) : account.rows.length > 0 ? (
                <NoMatch className="px-3.5 py-3">{t("keys.rows.noMatch")}</NoMatch>
            ) : (
                <p className="px-3.5 py-3 text-sm text-muted-foreground">
                    {account.exists === false ? t("keys.device.noFile") : account.checked_at ? (d.can_manage ? t("keys.device.emptyFile") : t("keys.device.noneOfMine")) : t("keys.device.notReadYet")}
                </p>
            )}
        </section>
    );
}

/**
 * 一段的標題：你的 / 不是 Telepy 加的；別人的寫他怎麼拿到這條通道（分享、經由群組、權限、到期、帳號停用；不在名單上 =
 * 已經沒有存取權，金鑰會被拿掉），旁邊「管理分享」。
 * A section's header: yours / not added by Telepy; another person's says how they have the tunnel (shared, through a
 * group, permission, end, disabled account; not in the list = no access any more, the key is being taken off) with
 * "Manage sharing" beside it.
 */
function SectionHeader({ section, tunnelId }: { section: ReturnType<typeof rowSections>["sections"][number]; tunnelId: number }) {
    const { t, locale } = useI18n();
    const p = section.person;
    return (
        <h4 className="flex flex-wrap items-center gap-x-2 gap-y-1 border-y border-border/70 bg-surface/60 px-3.5 py-1.5 text-xs font-normal text-muted-foreground first:border-t-0">
            {section.kind === "service" ? (
                <span className="inline-flex flex-wrap items-center gap-x-1.5">
                    <Server size={12} className="shrink-0 text-muted-foreground" aria-hidden />
                    <span className="text-foreground">{t("keys.people.service")}</span>
                    <span>· {t("keys.people.serviceHint")}</span>
                </span>
            ) : section.kind === "mine" ? (
                <span>{t("keys.people.mine")}</span>
            ) : section.kind === "device" ? (
                <span className="inline-flex flex-wrap items-center gap-x-1.5">
                    <Laptop size={12} className="shrink-0 text-muted-foreground" aria-hidden />
                    <span className="text-foreground">{t("keys.people.devices")}</span>
                    <span>· {t("keys.people.devicesHint")}</span>
                </span>
            ) : section.kind === "unmanaged" ? (
                <span>{t("keys.people.unmanaged")}</span>
            ) : (
                <>
                    <span className="inline-flex items-center gap-1.5 text-foreground">
                        <UserRound size={12} className="shrink-0 text-muted-foreground" aria-hidden />
                        {section.owner}
                    </span>
                    <span>
                        {!p
                            ? t("keys.people.noAccess")
                            : p.access === "owner"
                              ? t("keys.people.owner")
                              : sharePaths(p, t, locale)}
                        {p?.access === "share" && ` · ${t("keys.people.addedByThem")}`}
                    </span>
                    {p && !p.is_active && <AccountDisabled />}
                    {p?.access === "share" && (
                        <Link href={`/tunnels/${tunnelId}?tab=access`} prefetch={false} className="ml-auto text-primary underline-offset-4 hover:underline">
                            {t("keys.people.manage")}
                        </Link>
                    )}
                </>
            )}
        </h4>
    );
}

/**
 * 一個分享對象拿到這條通道的每一條路：直接分享、每一個群組分享（各自的權限與到期）。只有一條時就是原本那句。
 * Every way a sharee has the tunnel: a direct share and each group share (each with its permission and end). One path
 * reads as before.
 */
function sharePaths(p: DevicePerson, t: ReturnType<typeof useI18n>["t"], locale: string): string {
    const perm = (x: string | null | undefined) => (x ? t(PERM_LABEL[x] ?? "share.permView") : "");
    const end = (at: string | null | undefined) => (at ? ` · ${t("keys.people.until", { when: new Date(at).toLocaleDateString(locale) })}` : "");
    const groups = p.groups ?? [];
    // 只用還有效的路（暫停的群組分享不在 `groups` 裡，舊的 `via_group` 可能還寫著它）。/ Only live paths (a paused group share is not in `groups`; `via_group` may still name it).
    if (!p.direct && groups.length === 1) return t("keys.people.viaGroup", { group: groups[0].group, permission: perm(groups[0].permission) }) + end(groups[0].expires_at);
    if (p.direct && groups.length === 0) return t("keys.people.shared", { permission: perm(p.permission) }) + end(p.expires_at);
    if (!p.direct && groups.length === 0) {
        const line = p.via_group ? t("keys.people.viaGroup", { group: p.via_group, permission: perm(p.permission) }) : t("keys.people.shared", { permission: perm(p.permission) });
        return line + end(p.expires_at);
    }
    const parts = [
        ...(p.direct ? [t("keys.people.pathDirect", { permission: perm(p.permission) }) + end(p.expires_at)] : []),
        ...groups.map((g) => t("keys.people.pathGroup", { group: g.group, permission: perm(g.permission) }) + end(g.expires_at)),
    ];
    return t("keys.people.paths", { count: parts.length, paths: parts.join(/^(zh|ja)/.test(locale) ? "；" : "; ") });
}

/** 一個分享對象有幾條路拿到這條通道。/ How many ways a sharee has the tunnel. */
export function pathCount(p: DevicePerson): number {
    return (p.direct ? 1 : 0) + (p.groups ?? []).length;
}

const PERM_LABEL: Record<string, TranslationKey> = { view: "share.permView", edit: "share.permEdit", admin: "share.permAdmin" };
