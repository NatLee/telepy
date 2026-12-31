/**
 * 分享彈窗內的「目前已分享」列表與操作。
 * Currently shared-with list and actions inside share modal.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useState } from "react";
import { Search, Share2, Pencil, X, UserCog, Users, UserRoundCog } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SelectBox } from "@/components/ui/select-box";
import { Pagination } from "@/components/ui/pagination";
import { PageHold } from "@/components/ui/page-hold";
import { Segmented } from "@/components/ui/segmented";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { usePagination } from "@/hooks/usePagination";
import { pageSlice } from "@/lib/pagination";
import { accountsUpTo, LEVEL_LABEL, LEVELS, levelsUpTo } from "@/lib/shareLevels";
import { SHARED_CONTROLS_FROM, sharedUserActions, sharedUsersView, type SharedBucket } from "@/lib/sharedUsers";
import { ReverseServerUsername } from "@/types/tunnel";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { AccessTimeline } from "@/components/tunnels/AccessTimeline";
import { ShareExpiryControl } from "@/components/tunnels/ShareExpiry";
import { TemporaryGrantText } from "@/components/tunnels/AccessRequests";
import type { MachineTokenRef } from "@/components/tunnels/KeepMachineTokens";
import { AccountDisabled } from "@/components/tunnels/AccountDisabled";
import type { UnshareRow } from "@/hooks/useShareModal";
import type { SharePermission } from "@/types/accessRequest";
import { heldByRow, heldUntil, parseFallback } from "@/lib/fallback";
import { parseAhead, stopsOf } from "@/lib/moments";

export interface SharedUserRow {
    id: number;
    username: string;
    /** false = 帳號被停用（分享還在，但登不進來）。/ false = the account is disabled (the share stays, they cannot sign in). */
    is_active?: boolean;
    permission_type?: string;
    can_admin_tunnel?: boolean;
    can_edit_tunnel?: boolean;
    allowed_target_usernames?: { id: number; username?: string; until?: string | null }[];
    /** 存取申請暫時提升了權限：到什麼時候、之後回到哪個。/ A temporary raise: until when, and what comes after. */
    permission_until?: string | null;
    base_permission?: string | null;
    /** 分享到期時間（UTC ISO）；null = 一直有效。/ When the share ends (UTC ISO); null = never. */
    expires_at?: string | null;
    /** 經由哪個使用者群組（null = 直接分享給他）。/ The user group it comes through (null = shared directly). */
    via_group?: { group_share_id: number; group_id: number; name: string } | null;
    /** 他在這條通道建的通道 token（只有管理者看得到）。/ Tunnel tokens they made here (managers only). */
    machine_tokens?: MachineTokenRef[];
    /** 這一列不再是這樣之後，群組會給什麼（`parseFallback`；只有管理者看得到）。/ What a group gives once the row is no longer so (`parseFallback`; managers only). */
    after_end?: unknown;
    /** 這一列之後的每一次改變（`parseAhead`；只有管理者看得到）。/ Every later change of the row (`parseAhead`; managers only). */
    ahead?: unknown;
}

export interface ShareModalSharedListProps {
    loading: boolean;
    sharedUsers: SharedUserRow[];
    readOnly: boolean;
    /** 「分享通道」功能被關掉：權限、帳號、期限只能改少，也可以取消分享。/ Sharing turned off: permission, accounts and end can only become less, and unsharing works. */
    lessOnly?: boolean;
    tunnelUsernames: ReverseServerUsername[];
    onEditTargetUsers: (payload: { userId: number; username: string; allowedIds: number[] }) => void;
    onUpdatePermission: (userId: number, value: string) => void;
    onUpdateExpiry: (row: SharedUserRow, expiresAt: string | null) => Promise<boolean>;
    onUnshare: (row: UnshareRow) => void;
    /** 把經由群組的分享改成他自己的（之後照這裡的設定）。/ Turn a share through a group into their own. */
    onOwnShare?: (row: SharedUserRow) => void;
    /** 到「群組」分頁。/ Go to the Groups tab. */
    onGroups?: () => void;
}

export function ShareModalSharedList({
    loading,
    sharedUsers,
    readOnly,
    lessOnly = false,
    tunnelUsernames,
    onEditTargetUsers,
    onUpdatePermission,
    onUpdateExpiry,
    onUnshare,
    onOwnShare,
    onGroups,
}: ShareModalSharedListProps) {
    const { t } = useI18n();
    const me = useAuth().user?.id;
    const disabledCount = sharedUsers.filter((u) => u.is_active === false).length;
    // 分享給群組後可能上百人：搜尋、直接 / 經由群組分類，再分頁。/ A group share can bring in hundreds: search, buckets, pages.
    const [query, setQuery] = useState("");
    const [bucket, setBucket] = useState<SharedBucket>("all");
    const controls = sharedUsers.length >= SHARED_CONTROLS_FROM;
    const grouped = sharedUsers.some((u) => u.via_group);
    const view = sharedUsersView(sharedUsers, controls ? query : "", controls && grouped ? bucket : "all");
    const pager = usePagination(view.shown.length, { storageKey: "telepy.sharedUsersPageSize", resetKey: `${query}|${bucket}` });
    const rows = pageSlice(view.shown, pager.page, pager.size);
    const buckets: { value: SharedBucket; label: string }[] = [
        { value: "all", label: `${t("share.list.all")} (${view.counts.all})` },
        { value: "direct", label: `${t("share.list.direct")} (${view.counts.direct})` },
        { value: "group", label: `${t("share.list.group")} (${view.counts.group})` },
    ];
    // 已經在畫面上的名單，重讀時也留著：上面可能有人正在改期限。/ A list already on screen stays during a re-read: somebody may be changing an end date on it.
    if (loading && sharedUsers.length === 0) return null;
    if (sharedUsers.length === 0) {
        return (
            <div className="flex flex-col items-center rounded-xl border border-dashed border-border px-6 py-8 text-center">
                <span className="mb-3 grid size-11 place-items-center rounded-full bg-muted text-muted-foreground">
                    <Share2 size={20} />
                </span>
                <p className="text-sm text-muted-foreground">{t("share.notShared")}</p>
            </div>
        );
    }

    return (
        <section>
            <h3 className="mb-2 flex items-center gap-2 text-xs text-muted-foreground">
                {t("share.currentlySharedWith")}
                <span className="rounded-full bg-muted px-1.5 py-px tabular-nums normal-case tracking-normal">{sharedUsers.length}</span>
            </h3>
            {controls && (
                <div className="mb-2.5 flex flex-wrap items-center gap-2">
                    <div className="relative min-w-[10rem] flex-1 basis-full sm:basis-auto">
                        <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                        <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("share.list.search")} aria-label={t("share.list.search")} className="h-8 pl-8" />
                    </div>
                    {grouped && (
                        <>
                            <SelectBox value={bucket} onValueChange={(v) => setBucket(v as SharedBucket)} aria-label={t("share.list.bucketAria")} className="h-8 w-auto max-w-full text-xs sm:hidden">
                                {buckets.map((b) => (
                                    <option key={b.value} value={b.value}>{b.label}</option>
                                ))}
                            </SelectBox>
                            <Segmented size="sm" fullWidth className="hidden w-full sm:grid" value={bucket} onChange={setBucket} aria-label={t("share.list.bucketAria")} options={buckets} />
                        </>
                    )}
                </div>
            )}
            {view.shown.length === 0 && (
                <NoMatch className="rounded-xl border border-dashed border-border py-5 text-center">{t("share.list.noMatch")}</NoMatch>
            )}
            {/* 有人的帳號被停用了：名單最上面先說一聲，不用一列一列找。/ Someone's account is disabled: say so above the list, no row-by-row hunting. */}
            {disabledCount > 0 && (
                <p className="flex items-start gap-1.5 text-xs text-warning">
                    <span className="mt-1 size-1.5 shrink-0 rounded-full bg-warning" aria-hidden />
                    {t("share.accountsDisabled", { count: disabledCount })}
                </p>
            )}
            {rows.length > 0 && (
            <PageHold pager={pager} resetKey={`${query}|${bucket}`} className="overflow-hidden rounded-xl ring-1 ring-inset ring-border/80">
            <ul className="divide-y divide-border/70">
                {rows.map((sharedUser) => {
                    const allowedCount = sharedUser.allowed_target_usernames?.length ?? 0;
                    // 經由群組的分享：在群組分頁改，或改成他自己的。/ Through a group: changed on the Groups tab, or made their own.
                    const via = sharedUser.via_group ?? null;
                    const can = sharedUserActions(sharedUser, { me, readOnly, lessOnly });
                    const until = heldUntil(sharedUser.expires_at, parseFallback(sharedUser.after_end));
                    const ahead = parseAhead(sharedUser.ahead);
                    // 分享被關掉的人只能拿掉帳號：一個都沒有就沒有事要做。/ Somebody with sharing turned off can only take accounts away: with none there is nothing to do.
                    const canEditTargets = can.edit && tunnelUsernames.length > 0 && !(lessOnly && accountsUpTo(sharedUser)?.length === 0);
                    const permission = (sharedUser.permission_type || (sharedUser.can_admin_tunnel ? "admin" : sharedUser.can_edit_tunnel ? "edit" : "view")) as SharePermission;
                    const levels = lessOnly ? levelsUpTo(sharedUser) : LEVELS;
                    const stops = ahead ? stopsOf({ now: heldByRow({ ...sharedUser, permission_type: permission }), until, groupId: via?.group_id ?? null }, ahead) : [];
                    return (
                        <li key={sharedUser.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3.5 py-3 transition-colors hover:bg-surface">
                            {/* 名字與期限至少 14rem：放不下時按鈕整組換到下一行，不會把它們擠成一字一行。
                                Name and end get at least 14rem: on a phone the buttons move to the next line instead of squeezing them. */}
                            <div className="flex min-w-0 flex-1 basis-56 items-center gap-3">
                                <span className="grid size-8 shrink-0 place-items-center rounded-full bg-foreground text-sm text-background uppercase" aria-hidden>
                                    {sharedUser.username.slice(0, 1)}
                                </span>
                                <span className="flex min-w-0 flex-col items-start">
                                    <span className="flex max-w-full flex-wrap items-center gap-x-2">
                                        <span className="min-w-0 truncate text-sm text-foreground">{sharedUser.username}</span>
                                        {can.mine && <span className="text-xs text-muted-foreground">({t("settings.you")})</span>}
                                        {sharedUser.is_active === false && <AccountDisabled />}
                                    </span>
                                    {via && (
                                        <button
                                            type="button"
                                            onClick={onGroups}
                                            className="inline-flex items-center gap-1 text-xs text-info hover:underline"
                                            title={t(can.mine ? "share.group.viaHintMine" : "share.group.viaHint", { name: via.name })}
                                        >
                                            <Users size={12} aria-hidden /> {t("share.group.via", { name: via.name })}
                                        </button>
                                    )}
                                    {/* 改不了的期限，時間軸上已經有了。/ An end that can't be changed here is on the timeline already. */}
                                    {(can.edit || stops.length === 0) && (
                                        <ShareExpiryControl
                                            expiresAt={until}
                                            editable={can.edit}
                                            noLaterThan={lessOnly ? (sharedUser.expires_at ?? null) : undefined}
                                            onChange={(value) => onUpdateExpiry(sharedUser, value)}
                                        />
                                    )}
                                    {/* 之後會怎麼變沒有告訴你的話，只看得到哪些是暫時的。/ Where how it changes later isn't told to you, only what is temporary shows. */}
                                    {ahead === null && (
                                        <TemporaryGrantText
                                            accounts={(sharedUser.allowed_target_usernames ?? []).map((a) => ({ username: a.username ?? `#${a.id}`, until: a.until }))}
                                            permission={sharedUser.permission_type}
                                            permissionUntil={sharedUser.permission_until}
                                        />
                                    )}
                                </span>
                            </div>
                            {/* 手機上的日文、放大的字：三個放不成一排就換行，✕ 不會跑到畫面外。/ Japanese on a phone, or larger text: wrap, so × never ends up off the screen. */}
                            <div className="ml-auto flex max-w-full flex-wrap items-center justify-end gap-2">
                                <button
                                    type="button"
                                    disabled={!canEditTargets}
                                    onClick={() =>
                                        onEditTargetUsers({
                                            userId: sharedUser.id,
                                            username: sharedUser.username,
                                            allowedIds: sharedUser.allowed_target_usernames?.map((a) => a.id) || [],
                                        })
                                    }
                                    className="flex h-8 items-center gap-1.5 rounded-md px-2.5 text-xs text-muted-foreground ring-1 ring-inset ring-border transition-colors enabled:hover:bg-muted enabled:hover:text-foreground disabled:cursor-default"
                                    title={canEditTargets ? t("share.editAllowedUsers") : t("share.thTargetUsers")}
                                >
                                    <UserCog size={14} aria-hidden />
                                    <span>{t("share.thTargetUsers")}</span>
                                    <span className="tabular-nums text-foreground">{allowedCount}</span>
                                    {canEditTargets && <Pencil size={12} aria-hidden />}
                                </button>
                                {/* 現在的權限一定在選項裡；沒有別的可以選就不能點。/ The permission it has is always among the choices; with nothing else to choose it can't be opened. */}
                                <Select
                                    value={permission}
                                    onValueChange={(val) => onUpdatePermission(sharedUser.id, val)}
                                    disabled={!can.edit || levels.every((l) => l === permission)}
                                >
                                    <SelectTrigger size="sm" className="w-26 text-xs" aria-label={t("share.thPermission")}>
                                        <SelectValue />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {LEVELS.filter((l) => l === permission || levels.includes(l)).map((l) => (
                                            <SelectItem key={l} value={l}>{t(LEVEL_LABEL[l])}</SelectItem>
                                        ))}
                                    </SelectContent>
                                </Select>
                                {can.makeOwn && onOwnShare && (
                                    <Button
                                        variant="ghost"
                                        size="icon-sm"
                                        onClick={() => onOwnShare(sharedUser)}
                                        className="text-muted-foreground"
                                        title={t("share.group.own")}
                                        aria-label={t("share.group.own")}
                                    >
                                        <UserRoundCog />
                                    </Button>
                                )}
                                {can.stop && (
                                    <Button
                                        variant="ghost"
                                        size="icon-sm"
                                        onClick={() => onUnshare({ userId: sharedUser.id, username: sharedUser.username, tokens: sharedUser.machine_tokens ?? [] })}
                                        className="text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
                                        title={t("share.unshareTitle")}
                                        aria-label={t("share.unshareTitle")}
                                    >
                                        <X />
                                    </Button>
                                )}
                                {/* 沒有按鈕的列（自己那一列）留著一樣的位置，各列才對得齊；手機上控制項會換行，就不留。
                                    A row without a button (your own) keeps its place, so the rows line up; not on a phone, where the controls wrap. */}
                                {!readOnly && !can.makeOwn && !can.stop && <span className="hidden size-8 sm:block" aria-hidden="true" />}
                            </div>
                            {/* 之後會怎麼變：到期不等於進不來，還在群組裡的話是照群組的。/ How it changes later: the end doesn't lock them out while a group still gives. */}
                            {stops.length > 0 && <AccessTimeline name={sharedUser.username} stops={stops} className="basis-full pb-0.5 sm:pl-11" />}
                        </li>
                    );
                })}
            </ul>
            </PageHold>
            )}
            <Pagination pager={pager} className="mt-2.5" />
        </section>
    );
}
