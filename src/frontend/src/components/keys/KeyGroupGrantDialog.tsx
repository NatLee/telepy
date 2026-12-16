/**
 * 「把金鑰群組授予給…」：一棵樹、一次勾好幾個。我的通道群組是資料夾（底下是它裡面我能用的裝置），不在任何群組的裝置放最後
 * 一段——一條通道最多只在我的一個群組裡，所以每台只出現一次。勾資料夾 = 整個通道群組（之後加進去的也會拿到），底下的裝置
 * 變成「已包含」；勾裝置 = 只有那一台。右邊是已選的籤、帳號選擇（一個選擇套用到全部）與「會發生什麼」（一條直線：幾個地方
 * → 幾台裝置 → 哪些帳號，下面是新授予 / 改帳號 / 不變），下面是即時預覽。規則在 `lib/grantPlan.ts`。
 * "Give a key group to…": one tree, many ticks. My tunnel groups are folders (holding the devices I can use in them),
 * devices in no group come last — a tunnel is in at most one of my groups, so each device shows once. Ticking a folder
 * gives the whole tunnel group (later members too) and its devices turn "included"; ticking a device gives just that
 * one. On the right: picked chips, one account choice for all, and "what happens" (one straight line: places →
 * devices → accounts, then new / changed / unchanged); below, the live preview. Rules in `lib/grantPlan.ts`.
 */
import React, { useState } from "react";
import { ArrowRight, ChevronDown, ChevronRight, ChevronsDownUp, ChevronsUpDown, FolderTree, HardDrive, Loader2, Search, Send, UserRound, X } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Pagination } from "@/components/ui/pagination";
import { Chip, SectionHeading } from "@/components/ui/section";
import { StatusDot } from "@/components/tunnels/TunnelStatus";
import { GrantAccounts, KeyGroupFlow } from "@/components/keys/KeyGroupFlow";
import { NoMatch } from "@/components/ui/tapi-note";
import { PageHold } from "@/components/ui/page-hold";
import { usePagination } from "@/hooks/usePagination";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { accountChoices, MAX_KEY_GROUP_GRANTS } from "@/lib/groups";
import { existingGrant, grantPlan, grantTree, pickFolder, previewGrants, sameAccounts, sameRef, togglePick, togglePicks, treePage, type TargetRef } from "@/lib/grantPlan";
import type { GrantTarget } from "@/hooks/useKeyGroups";
import type { KeyGroup, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

/** 上方最多列幾個已選的籤。/ Picked chips shown before "+N". */
const CHIPS = 12;

const row = "flex min-w-0 cursor-pointer items-center gap-2.5 px-2.5 py-2 transition-colors hover:bg-muted/40 has-[:checked]:bg-primary/6";
/** 裝置不多時資料夾一開始就打開。/ Folders start open while there are this few devices. */
const OPEN_UP_TO = 30;

export function KeyGroupGrantDialog({
    group,
    keys,
    tunnelGroups,
    devices,
    initial = [],
    onClose,
    onSubmit,
}: {
    group: KeyGroup;
    /** 打開時先勾好的（從某筆授予的「改帳號…」來）。/ Ticked on open (from a grant's "Change accounts…"). */
    initial?: TargetRef[];
    keys: UserKey[];
    tunnelGroups: TunnelGroup[];
    devices: KeyDevice[];
    onClose: () => void;
    /** 送出這些對象（全有或全無）；`places` = 勾了幾個（帳號沒變的不送，但也算在提示裡）。/ Send these targets (all or
     *  none); `places` = how many were picked (unchanged ones are not sent but still count in the notice). */
    onSubmit: (targets: GrantTarget[], accounts: string[] | null, places: number) => Promise<boolean>;
}) {
    const { t } = useI18n();
    const ordered = [...tunnelGroups].sort((a, b) => a.position - b.position || a.id - b.id);
    const [pickedRaw, setPicked] = useState<TargetRef[]>(initial);
    // 人自己選過的帳號（null = 還沒動過）。/ The accounts the person chose (null = not touched yet).
    const [chosen, setChosen] = useState<{ accounts: string[] | null } | null>(null);
    // 從「改帳號…」帶進來的那一筆：人還沒動帳號之前，帳號就是它「現在」的授予——之後多勾別的地方不會悄悄放寬它，別處
    // （另一個分頁）把它改窄了也跟著走，不會拿視窗打開時的舊帳號寫回去。
    // The grant "Change accounts…" brought in: until the person touches the accounts they are that grant's accounts as
    // they are now — ticking more places never quietly widens it, and when it is narrowed elsewhere (another tab) the
    // dialog follows instead of writing back the accounts it opened with.
    const [preset, setPreset] = useState<TargetRef | null>(() => (initial.length === 1 ? (initial[0] ?? null) : null));
    const [showAll, setShowAll] = useState(false);
    const [saving, setSaving] = useState(false);
    const [query, setQuery] = useState("");
    // 裝置少時全部打開；多時只打開帶進來的對象（群組本身，或裝置所在的群組）。/ Few devices: all open; many: only what was
    // brought in (the group itself, or the group holding the device).
    const [open, setOpen] = useState<Set<number>>(() =>
        new Set(
            devices.length <= OPEN_UP_TO
                ? ordered.map((g) => g.id)
                : initial.flatMap((r) => (r.kind === "group" ? [r.id] : ordered.filter((g) => g.tunnel_ids.includes(r.id)).map((g) => g.id)))
        )
    );
    const rows = grantTree(ordered, devices, query, open);
    const pager = usePagination(rows.length, { storageKey: "telepy.deviceListPageSize", resetKey: query });
    const pageRows = treePage(rows, pager.page, pager.size);
    const loose = rows.flatMap((r) => (r.kind === "device" && r.parent === null ? [r.id] : []));
    const toggleOpen = (id: number) => setOpen((o) => {
        const n = new Set(o);
        if (n.has(id)) n.delete(id);
        else n.add(id);
        return n;
    });
    const allOpen = ordered.length > 0 && ordered.every((g) => open.has(g.id));

    const groupName = (id: number) => ordered.find((g) => g.id === id)?.name ?? "?";
    const deviceName = (id: number) => devices.find((d) => d.tunnel_id === id)?.host_friendly_name ?? "?";
    const nameOf = (r: TargetRef) => (r.kind === "group" ? groupName(r.id) : deviceName(r.id));
    // 視窗開著時被刪掉的通道群組 / 不見的裝置不算（不然整批送出會被拒）。
    // A tunnel group deleted or a device gone while the dialog is open no longer counts (else the whole batch is refused).
    const picked = pickedRaw.filter((p) => (p.kind === "group" ? ordered.some((g) => g.id === p.id) : devices.some((d) => d.tunnel_id === p.id)));
    const isPicked = (kind: TargetRef["kind"], id: number) => picked.some((p) => p.kind === kind && p.id === id);

    // 帳號：人沒動過時是「每個帳號」——只勾了一個、而且已經授予過的對象時帶入它的帳號（和以前一次只能選一個時一樣，
    // 按「更新」不會悄悄變成每個帳號）；人選過就照人選的。勾選清空就重來。
    // Accounts: untouched, they are "every account" — except with exactly one pick that is already given, which loads
    // its accounts (as when only one could be picked, so "Update" never silently widens it); once the person chooses,
    // their choice stays. Clearing every pick starts over.
    const only = picked.length === 1 ? picked[0] : undefined;
    // 帳號跟著哪一筆授予：「改帳號…」帶進來的那筆（只要它還勾著），不然就是唯一勾著的那個。人還沒動帳號之前，帳號就是那筆
    // 授予現在的範圍。帳號範圍不會自己變寬：那筆授予在別處被收回、被取消勾選，或又多勾了別的地方，都留著最後跟到的範圍；
    // 要放寬得由人自己選。跟到另一筆已經授予的對象就換成它的；勾選清空才重來。
    // Which grant the accounts follow: the one "Change accounts…" brought in (while it stays ticked), else the single
    // pick. Until the person touches the accounts they are that grant's accounts as they are now. The accounts never
    // widen by themselves: when that grant is taken back elsewhere, unticked, or more places are ticked, the last
    // accounts followed stay, and widening takes the person's own choice. Following another target that is already
    // given switches to its accounts; clearing every pick starts over.
    const target: TargetRef | undefined = preset && picked.some((p) => sameRef(p, preset)) ? preset : only;
    const targetGrant = target ? existingGrant(group, target) : undefined;
    const [followed, setFollowed] = useState<{ target: TargetRef; accounts: string[] | null } | null>(null);
    const same = followed && target && targetGrant && sameRef(followed.target, target) && sameAccounts(followed.accounts, targetGrant.accounts);
    const nextFollowed = target && targetGrant && !same ? { target, accounts: targetGrant.accounts } : followed;
    if (nextFollowed !== followed) setFollowed(nextFollowed);
    const some: string[] | null = chosen ? chosen.accounts : nextFollowed ? nextFollowed.accounts : null;
    const setSome = (accounts: string[] | null) => setChosen({ accounts });
    const pick = (next: TargetRef[]) => {
        if (next.length === 0) {
            setChosen(null);
            setPreset(null);
            setFollowed(null);
        }
        if (next.length <= CHIPS) setShowAll(false);
        setPicked(next);
    };

    const plan = grantPlan(group, picked, some, ordered);
    const choices = accountChoices(plan.devices, devices);
    const extras = previewGrants(plan, some, { group: groupName, device: deviceName });
    // 後端的上限：超過會整批被拒（「全選 N 台」很容易超過），先在這裡說清楚。/ The backend's cap: past it the whole batch
    // is refused ("Select all N" gets there easily), so it is said here first.
    const over = plan.after > MAX_KEY_GROUP_GRANTS;
    const invalid = plan.send.length === 0 || over || (some !== null && some.length === 0);
    const submitLabel =
        plan.send.length === 0
            ? t("groups.grant.submit")
            : plan.fresh.length > 0
              ? plan.send.length === 1
                  ? t("groups.grant.submitMany.one")
                  : t("groups.grant.submitMany.other", { count: plan.send.length })
              : plan.send.length === 1
                ? t("groups.grant.updateMany.one")
                : t("groups.grant.updateMany.other", { count: plan.send.length });

    const submit = async () => {
        if (invalid) return;
        setSaving(true);
        const ok = await onSubmit(
            plan.send.map((r) => (r.kind === "group" ? { tunnel_group_id: r.id } : { tunnel_id: r.id })),
            some,
            picked.length
        );
        setSaving(false);
        if (ok) onClose();
    };

    /** 已授予的籤（列上用）。/ The "given" chip on a row. */
    const givenChip = (ref: TargetRef) => {
        const g = existingGrant(group, ref);
        if (!g) return null;
        const accounts = g.accounts === null ? t("groups.grant.allAccounts") : t("groups.grant.only", { accounts: g.accounts.join(", ") });
        return (
            <Chip className="max-w-full truncate" title={accounts}>
                {t("groups.grant.givenChip", { accounts })}
            </Chip>
        );
    };

    const devicesLabel = (n: number) => (n === 1 ? t("groups.grant.devices.one") : t("groups.grant.devices.other", { count: n }));
    const placesLabel = (n: number) => (n === 1 ? t("groups.grant.plan.places.one") : t("groups.grant.plan.places.other", { count: n }));
    const looseAllOn = loose.length > 0 && loose.every((id) => isPicked("device", id));

    const tree =
        devices.length === 0 && ordered.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("groups.grant.noDevices")}</p>
        ) : (
            <fieldset className="min-w-0 space-y-2">
                <legend className="sr-only">{t("groups.grant.tree.legend")}</legend>
                <div className="flex items-center gap-2">
                    <div className="relative min-w-0 flex-1">
                        <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                        <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("groups.grant.tree.search")} aria-label={t("groups.grant.tree.search")} className="h-8 pl-8" />
                    </div>
                    {ordered.length > 0 && (
                        <Button type="button" variant="ghost" size="sm" onClick={() => setOpen(allOpen ? new Set() : new Set(ordered.map((g) => g.id)))}>
                            {allOpen ? <ChevronsDownUp /> : <ChevronsUpDown />}
                            <span className="max-sm:sr-only">{allOpen ? t("groups.grant.tree.collapseAll") : t("groups.grant.tree.expandAll")}</span>
                        </Button>
                    )}
                </div>
                {rows.length === 0 ? (
                    <NoMatch className="rounded-lg border border-dashed border-border py-4 text-center">{t("groups.noMatch")}</NoMatch>
                ) : (
                    <PageHold pager={pager} resetKey={query}>
                        <ul className="overflow-hidden rounded-lg ring-1 ring-border">
                            {pageRows.map((r, i) => {
                                const top = i > 0 ? "border-t border-border/70" : "";
                                if (r.kind === "folder") {
                                    const g = r.group;
                                    const on = isPicked("group", g.id);
                                    const name = g.name;
                                    return (
                                        <li key={`f${g.id}`} className={cn("flex min-w-0 items-center bg-surface", top)}>
                                            <button
                                                type="button"
                                                onClick={() => toggleOpen(g.id)}
                                                // 只因裝置符合而被搜尋打開時不能收；資料夾本身也符合時，切換只列符合的 / 整組。
                                                // Opened by the search only for its devices: it can't close; when the folder matches too, it switches between the matches and all of it.
                                                disabled={r.forced && !r.matched}
                                                aria-expanded={r.forced && r.matched ? r.full : r.open}
                                                aria-label={t("groups.grant.tree.toggle", { name })}
                                                className="grid size-9 shrink-0 place-items-center text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/60 disabled:opacity-40"
                                            >
                                                {(r.forced && r.matched ? r.full : r.open) ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
                                            </button>
                                            <label className={cn(row, "flex-1 pl-0")}>
                                                <input type="checkbox" checked={on} onChange={(e) => pick(pickFolder(picked, g, e.target.checked))} className="size-4 shrink-0 accent-primary" />
                                                <FolderTree size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                                                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                                                    <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                                        <span className="min-w-0 text-sm text-foreground [overflow-wrap:anywhere]">{name}</span>
                                                        {givenChip({ kind: "group", id: g.id })}
                                                    </span>
                                                    {g.description && <span className="line-clamp-1 text-xs text-muted-foreground" title={g.description}>{g.description.replace(/\s+/g, " ")}</span>}
                                                </span>
                                                <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{devicesLabel(g.tunnel_ids.length)}</span>
                                            </label>
                                        </li>
                                    );
                                }
                                if (r.kind === "loose") {
                                    return (
                                        <li key="loose" className={cn("flex min-w-0 flex-wrap items-center justify-between gap-2 bg-surface px-3 py-1.5", top)}>
                                            <span className="text-xs text-muted-foreground">{t("groups.grant.tree.loose", { count: r.total })}</span>
                                            {loose.length > 1 && (
                                                <Button type="button" variant="ghost" size="xs" className="text-primary hover:text-primary" onClick={() => pick(togglePicks(picked, "device", loose, !looseAllOn))}>
                                                    {looseAllOn ? t("groups.picker.deselectShown", { count: loose.length }) : t("groups.picker.selectShown", { count: loose.length })}
                                                </Button>
                                            )}
                                        </li>
                                    );
                                }
                                const d = devices.find((x) => x.tunnel_id === r.id);
                                if (!d) return null;
                                const parent = r.parent !== null ? ordered.find((g) => g.id === r.parent) : undefined;
                                const included = !!parent && isPicked("group", parent.id);
                                const viaGiven = !!parent && !included && !!existingGrant(group, { kind: "group", id: parent.id });
                                return (
                                    <li key={`d${d.tunnel_id}`} className={top}>
                                        <label className={cn(row, parent && "pl-11", included && "cursor-default")}>
                                            <input
                                                type="checkbox"
                                                checked={included || isPicked("device", d.tunnel_id)}
                                                disabled={included}
                                                onChange={(e) => pick(togglePick(picked, { kind: "device", id: d.tunnel_id }, e.target.checked))}
                                                className="size-4 shrink-0 accent-primary disabled:opacity-50"
                                            />
                                            <HardDrive size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                                            <StatusDot health={d.online ? "online" : "offline"} />
                                            <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1">
                                                <span className={cn("min-w-0 text-sm [overflow-wrap:anywhere]", included ? "text-muted-foreground" : "text-foreground")}>{d.host_friendly_name}</span>
                                                {givenChip({ kind: "device", id: d.tunnel_id })}
                                                {included && <span className="min-w-0 text-xs text-muted-foreground [overflow-wrap:anywhere]">{t("groups.grant.tree.included", { name: parent.name })}</span>}
                                                {/* 資料夾那列已經有「已授予」，這裡只用小字，不再每台一個籤。/ The folder row already says "given": quiet text here, not a chip per device. */}
                                                {viaGiven && (
                                                    <span className="min-w-0 text-xs text-muted-foreground [overflow-wrap:anywhere]" title={t("groups.grant.viaTip", { name: parent.name })}>
                                                        {t("groups.flow.via", { name: parent.name })}
                                                    </span>
                                                )}
                                                {/* 帳號靠右；放不下就換行，不截成「…」。/ Accounts on the right; they wrap rather than being cut. */}
                                                <span className="ml-auto font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">{d.accounts.join(", ") || t("keys.status.noAccounts")}</span>
                                            </span>
                                        </label>
                                    </li>
                                );
                            })}
                        </ul>
                    </PageHold>
                )}
                <Pagination pager={pager} />
                <p className="text-xs text-muted-foreground">{t("groups.grant.tree.hint")}</p>
            </fieldset>
        );

    const chips = showAll ? picked : picked.slice(0, CHIPS);
    const choiceRow = cn(row, "rounded-lg py-1.5 ring-1 ring-border has-[:checked]:ring-primary/30");

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("groups.grant.title", { name: group.name })}
            description={t("groups.grant.description")}
            icon={<Send />}
            size="5xl"
            // 固定視窗大小：展開 / 收合、翻頁時視窗不會跳。/ A fixed size: opening folders or paging never resizes the dialog.
            fixedHeight
            footer={
                <>
                    <Button variant="outline" onClick={onClose} disabled={saving}>{t("common.cancel")}</Button>
                    <Button onClick={submit} disabled={saving || invalid}>
                        {saving && <Loader2 className="animate-spin" />} {submitLabel}
                    </Button>
                </>
            }
        >
            <div className="space-y-6">
                <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,21rem)]">
                    <div className="min-w-0">{tree}</div>

                    <aside className="min-w-0 space-y-4">
                        {/* 已選：兩種混在一起，一眼看到要給哪些地方，也能直接拿掉。/ Picked, both kinds together; removable in place. */}
                        <section className="space-y-2">
                            <div className="flex items-baseline justify-between gap-2">
                                <h3 className="text-sm text-foreground">{`${t("groups.grant.picked")} (${picked.length})`}</h3>
                                {picked.length > 0 && (
                                    <Button type="button" variant="ghost" size="xs" onClick={() => pick([])}>
                                        {t("groups.grant.clear")}
                                    </Button>
                                )}
                            </div>
                            <div className="flex flex-wrap items-center gap-1.5 rounded-lg bg-surface p-2 ring-1 ring-inset ring-border">
                                {picked.length === 0 ? (
                                    <span className="px-1 text-xs text-muted-foreground">{t("groups.grant.pickedNone")}</span>
                                ) : (
                                    <>
                                        {chips.map((r) => (
                                            <Chip key={`${r.kind}:${r.id}`} className="max-w-full gap-1 pr-0.5" title={nameOf(r)}>
                                                {r.kind === "group" ? <FolderTree size={12} className="shrink-0" aria-hidden /> : <HardDrive size={12} className="shrink-0" aria-hidden />}
                                                <span className="truncate">{nameOf(r)}</span>
                                                <button
                                                    type="button"
                                                    onClick={() => pick(togglePick(picked, r, false))}
                                                    aria-label={t("groups.picker.remove", { name: nameOf(r) })}
                                                    className="grid size-4 shrink-0 place-items-center rounded-sm text-muted-foreground hover:bg-background hover:text-foreground"
                                                >
                                                    <X className="size-3" />
                                                </button>
                                            </Chip>
                                        ))}
                                        {picked.length > chips.length && (
                                            <button type="button" onClick={() => setShowAll(true)} className="rounded-sm px-1.5 py-px text-xs text-primary hover:underline">
                                                {t("groups.picker.more", { count: picked.length - chips.length })}
                                            </button>
                                        )}
                                    </>
                                )}
                            </div>
                        </section>

                        {picked.length > 0 && (
                            <fieldset className="min-w-0 space-y-2">
                                <legend className="text-sm text-foreground">{t("groups.grant.accounts")}</legend>
                                <div className="flex flex-wrap gap-1.5">
                                    <label className={choiceRow}>
                                        <input type="radio" name="grant-accounts" checked={some === null} onChange={() => setSome(null)} className="size-4 accent-primary" />
                                        <span className="text-sm">{t("groups.grant.accountsAll")}</span>
                                    </label>
                                    <label className={choiceRow}>
                                        <input type="radio" name="grant-accounts" checked={some !== null} onChange={() => setSome(some ?? [])} className="size-4 accent-primary" />
                                        <span className="text-sm">{t("groups.grant.accountsSome")}</span>
                                    </label>
                                </div>
                                {some !== null && (
                                    <div className="space-y-1.5 rounded-lg bg-surface p-2.5 ring-1 ring-border">
                                        {choices.length === 0 && some.length === 0 ? (
                                            <p className="text-xs text-muted-foreground">{t("groups.grant.accountsNone")}</p>
                                        ) : (
                                            <div className="flex flex-wrap gap-1.5">
                                                {[...new Set([...choices, ...some])].sort().map((a) => (
                                                    <label key={a} className="inline-flex cursor-pointer items-center gap-1.5 rounded-md px-2 py-1 font-mono text-sm ring-1 ring-border hover:bg-muted/40 has-[:checked]:bg-primary/6 has-[:checked]:ring-primary/30">
                                                        <input
                                                            type="checkbox"
                                                            checked={some.includes(a)}
                                                            onChange={(e) => setSome(e.target.checked ? [...some, a] : some.filter((x) => x !== a))}
                                                            className="size-4 accent-primary"
                                                        />
                                                        {a}
                                                    </label>
                                                ))}
                                            </div>
                                        )}
                                        <p className="text-xs text-muted-foreground">{some.length === 0 ? t("groups.grant.pickOne") : t("groups.grant.accountsHint")}</p>
                                    </div>
                                )}
                            </fieldset>
                        )}

                        {picked.length > 0 && (
                            <section className="space-y-2 rounded-lg bg-surface p-3 ring-1 ring-inset ring-border" aria-live="polite">
                                <h3 className="text-sm text-foreground">{t("groups.grant.plan.title")}</h3>
                                {/* 一條直線：幾個地方 → 幾台裝置 → 哪些帳號。/ One straight line: places → devices → accounts. */}
                                <div className="flex items-start" role="img" aria-label={`${placesLabel(picked.length)} → ${devicesLabel(plan.devices.length)} → ${some === null ? t("groups.grant.allAccounts") : some.join(", ")}`}>
                                    {[
                                        { icon: FolderTree, big: String(picked.length), small: picked.length === 1 ? t("groups.grant.plan.placeWord.one") : t("groups.grant.plan.placeWord.other") },
                                        { icon: HardDrive, big: String(plan.devices.length), small: plan.devices.length === 1 ? t("groups.grant.plan.deviceWord.one") : t("groups.grant.plan.deviceWord.other") },
                                        { icon: UserRound, big: some === null ? t("groups.grant.plan.all") : some.length ? some.join(", ") : "—", small: t("groups.grant.accounts") },
                                    ].map((stop, i) => (
                                        <React.Fragment key={i}>
                                            {/* 一律橫向的直線箭頭（這一欄窄，FlowLink 會變成往下）。/ Always a rightward straight arrow (this column is narrow; FlowLink would turn downward). */}
                                            {i > 0 && (
                                                <svg className="mt-[0.3rem] h-2 w-6 shrink-0 text-success" viewBox="0 0 24 8" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
                                                    <path d="M1 4h21M19.5 1.5 22 4l-2.5 2.5" vectorEffect="non-scaling-stroke" />
                                                </svg>
                                            )}
                                            <span className="flex min-w-0 flex-1 flex-col items-center gap-0.5 text-center">
                                                <stop.icon size={14} className="text-primary" aria-hidden />
                                                <span className={cn("max-w-full text-sm tabular-nums text-foreground [overflow-wrap:anywhere]", i === 2 && some !== null && "font-mono text-xs")}>{stop.big}</span>
                                                <span className="text-[0.6875rem] leading-tight text-muted-foreground">{stop.small}</span>
                                            </span>
                                        </React.Fragment>
                                    ))}
                                </div>
                                <ul className="space-y-1.5 text-xs text-muted-foreground">
                                    {plan.fresh.length > 0 && <li>{t("groups.grant.plan.new", { count: plan.fresh.length })}</li>}
                                    {plan.changed.length > 0 && (
                                        <li className="space-y-1">
                                            <span>{t("groups.grant.plan.changed")}</span>
                                            <ul className="space-y-1">
                                                {plan.changed.map(({ ref, from }) => (
                                                    <li key={`${ref.kind}:${ref.id}`} className="flex min-w-0 flex-wrap items-center gap-1.5">
                                                        <span className="min-w-0 truncate text-foreground" title={nameOf(ref)}>{nameOf(ref)}</span>
                                                        <GrantAccounts accounts={from} />
                                                        <ArrowRight size={12} aria-hidden />
                                                        <GrantAccounts accounts={some} />
                                                    </li>
                                                ))}
                                            </ul>
                                        </li>
                                    )}
                                    {plan.same.length > 0 && <li>{t("groups.grant.plan.same", { count: plan.same.length })}</li>}
                                    {plan.overlap.length > 0 && (
                                        <li>{plan.overlap.length === 1 ? t("groups.grant.plan.overlap.one") : t("groups.grant.plan.overlap.other", { count: plan.overlap.length })}</li>
                                    )}
                                    {plan.send.length === 0 && <li className="text-foreground">{t("groups.grant.plan.nothing")}</li>}
                                    {over && <li className="text-destructive">{t("groups.grant.plan.over", { max: MAX_KEY_GROUP_GRANTS, count: plan.after })}</li>}
                                </ul>
                            </section>
                        )}
                    </aside>
                </div>

                <section>
                    <SectionHeading title={t("groups.grant.preview")} className="mb-2" />
                    <KeyGroupFlow group={group} keys={keys} tunnelGroups={tunnelGroups} devices={devices} extras={extras} />
                </section>
            </div>
        </Modal>
    );
}
