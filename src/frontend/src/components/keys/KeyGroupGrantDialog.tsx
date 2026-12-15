/**
 * 「把金鑰群組授予給…」：一次勾好幾個通道群組和裝置（兩個分頁，標籤帶已勾數量），右邊是已選的籤、帳號選擇（一個選擇
 * 套用到全部）與「會發生什麼」（新授予幾個、哪些已授予的帳號會改、碰到幾台裝置——去重），下面是即時預覽
 * （`KeyGroupFlow`，還沒存的標成主色）。規則在 `lib/grantPlan.ts`：對象有單數（一台裝置）也有複數（通道群組），
 * 已被通道群組帶到的裝置標「經由 X」；已授予過的對象再勾 = 改帳號，帳號一樣的不送。
 * "Give a key group to…": tick several tunnel groups and devices at once (two tabs whose labels count the ticks); on
 * the right the picked chips, one account choice for all of them and "what happens" (how many are new, which given
 * ones change their accounts, how many devices — deduplicated); below, the live preview (`KeyGroupFlow`, unsaved
 * grants in the primary colour). Rules in `lib/grantPlan.ts`: targets are singular (a device) or plural (a tunnel
 * group), a device a tunnel group already reaches says "via X"; a given target ticked again changes its accounts, and
 * one whose accounts would not change is not sent.
 */
import React, { useState } from "react";
import Link from "next/link";
import { ArrowRight, CheckSquare, FolderTree, HardDrive, Loader2, Send, Square, X } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Segmented } from "@/components/ui/segmented";
import { Chip, SectionHeading } from "@/components/ui/section";
import { StatusDot } from "@/components/tunnels/TunnelStatus";
import { GrantAccounts, KeyGroupFlow } from "@/components/keys/KeyGroupFlow";
import { DeviceFilterBar, DeviceFilterFooter, useDeviceFilter } from "@/components/keys/DeviceFilter";
import { PageHold } from "@/components/ui/page-hold";
import { GroupSearchBox, GroupSearchFooter, GroupSearchRows, useGroupSearch } from "@/components/groups/GroupSearch";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { accountChoices, groupMatches } from "@/lib/groups";
import { pickerTerms } from "@/lib/memberPicker";
import { coveringGroups, existingGrant, grantPlan, previewGrants, togglePick, togglePicks, type TargetKind, type TargetRef } from "@/lib/grantPlan";
import type { GrantTarget } from "@/hooks/useKeyGroups";
import type { KeyGroup, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

/** 上方最多列幾個已選的籤。/ Picked chips shown before "+N". */
const CHIPS = 12;

const row = "flex min-w-0 cursor-pointer items-center gap-2.5 px-2.5 py-2 transition-colors hover:bg-muted/40 has-[:checked]:bg-primary/6";

export function KeyGroupGrantDialog({
    group,
    keys,
    tunnelGroups,
    devices,
    onClose,
    onSubmit,
}: {
    group: KeyGroup;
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
    const [tab, setTab] = useState<TargetKind>(ordered.length ? "group" : "device");
    const [pickedRaw, setPicked] = useState<TargetRef[]>([]);
    // 人自己選過的帳號（null = 還沒動過）。/ The accounts the person chose (null = not touched yet).
    const [chosen, setChosen] = useState<{ accounts: string[] | null } | null>(null);
    const [showAll, setShowAll] = useState(false);
    const [saving, setSaving] = useState(false);
    const filter = useDeviceFilter(devices, { device: (d) => d });
    const groupSearch = useGroupSearch(ordered, null);
    const groupTerms = pickerTerms(groupSearch.query);
    const matchingGroups = groupTerms.length ? ordered.filter((g) => groupMatches(g, groupTerms)) : ordered;

    const groupName = (id: number) => ordered.find((g) => g.id === id)?.name ?? "?";
    const deviceName = (id: number) => devices.find((d) => d.tunnel_id === id)?.host_friendly_name ?? "?";
    const nameOf = (r: TargetRef) => (r.kind === "group" ? groupName(r.id) : deviceName(r.id));
    // 視窗開著時被刪掉的通道群組 / 不見的裝置不算（不然整批送出會被拒）。
    // A tunnel group deleted or a device gone while the dialog is open no longer counts (else the whole batch is refused).
    const picked = pickedRaw.filter((p) => (p.kind === "group" ? ordered.some((g) => g.id === p.id) : devices.some((d) => d.tunnel_id === p.id)));
    const isPicked = (kind: TargetKind, id: number) => picked.some((p) => p.kind === kind && p.id === id);
    const count = (kind: TargetKind) => picked.filter((p) => p.kind === kind).length;

    // 帳號：人沒動過時是「每個帳號」——只勾了一個、而且已經授予過的對象時帶入它的帳號（和以前一次只能選一個時一樣，
    // 按「更新」不會悄悄變成每個帳號）；人選過就照人選的。勾選清空就重來。
    // Accounts: untouched, they are "every account" — except with exactly one pick that is already given, which loads
    // its accounts (as when only one could be picked, so "Update" never silently widens it); once the person chooses,
    // their choice stays. Clearing every pick starts over.
    const only = picked.length === 1 ? picked[0] : undefined;
    const some: string[] | null = chosen ? chosen.accounts : only ? (existingGrant(group, only)?.accounts ?? null) : null;
    const setSome = (accounts: string[] | null) => setChosen({ accounts });
    const pick = (next: TargetRef[]) => {
        if (next.length === 0) setChosen(null);
        if (next.length <= CHIPS) setShowAll(false);
        setPicked(next);
    };

    const plan = grantPlan(group, picked, some, ordered);
    const choices = accountChoices(plan.devices, devices);
    const extras = previewGrants(plan, some, { group: groupName, device: deviceName });
    const invalid = plan.send.length === 0 || (some !== null && some.length === 0);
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

    /** 「全選這 N 個」：作用在符合搜尋的全部，不只這一頁。/ "Select all N": every match, not only this page. */
    const selectAll = (kind: TargetKind, ids: number[]) => {
        if (ids.length < 2) return null;
        const allOn = ids.every((id) => isPicked(kind, id));
        return (
            <div className="flex items-center justify-between gap-2 border-b border-border bg-surface px-2.5 py-1.5">
                <Button type="button" variant="ghost" size="xs" className="text-primary hover:text-primary" onClick={() => pick(togglePicks(picked, kind, ids, !allOn))}>
                    {allOn ? <Square /> : <CheckSquare />}
                    {allOn ? t("groups.picker.deselectShown", { count: ids.length }) : t("groups.picker.selectShown", { count: ids.length })}
                </Button>
            </div>
        );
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

    const groupList =
        ordered.length === 0 ? (
            <Callout tone="info">
                {t("groups.grant.noTunnelGroups")}{" "}
                <Link href="/tunnels" className="text-primary hover:underline">{t("tunnels.title")}</Link>
            </Callout>
        ) : (
            <fieldset className="min-w-0 space-y-2">
                <legend className="sr-only">{t("groups.grant.toGroup")}</legend>
                <GroupSearchBox s={groupSearch} />
                {matchingGroups.length > 0 && (
                    <div className="overflow-hidden rounded-lg ring-1 ring-border">
                        {selectAll("group", matchingGroups.map((g) => g.id))}
                        <GroupSearchRows
                            s={groupSearch}
                            className="divide-y divide-border/70"
                            item={(g) => (
                                <label key={g.id} className={row}>
                                    <input type="checkbox" checked={isPicked("group", g.id)} onChange={(e) => pick(togglePick(picked, { kind: "group", id: g.id }, e.target.checked))} className="size-4 shrink-0 accent-primary" />
                                    <FolderTree size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                                        <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                            <span className="min-w-0 max-w-full truncate text-sm text-foreground" title={g.name}>{g.name}</span>
                                            {givenChip({ kind: "group", id: g.id })}
                                        </span>
                                        {g.description && <span className="block truncate text-xs text-muted-foreground" title={g.description}>{g.description.replace(/\s+/g, " ")}</span>}
                                    </span>
                                    <span className="shrink-0 text-xs text-muted-foreground">{devicesLabel(g.tunnel_ids.length)}</span>
                                </label>
                            )}
                        />
                    </div>
                )}
                <GroupSearchFooter s={groupSearch} />
                <p className="text-xs text-muted-foreground">{t("groups.grant.groupLater")}</p>
            </fieldset>
        );

    const deviceList =
        devices.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("groups.grant.noDevices")}</p>
        ) : (
            <fieldset className="min-w-0 space-y-2">
                <legend className="sr-only">{t("groups.grant.toDevice")}</legend>
                <DeviceFilterBar filter={filter} modes={["all"]} />
                {filter.filtered.length > 0 && (
                    <div className="overflow-hidden rounded-lg ring-1 ring-border">
                        {selectAll("device", filter.filtered.map((d) => d.tunnel_id))}
                        {/* 翻頁時保留整頁高度，視窗不會在最後一頁縮小。/ Keeps a whole page's height while paging. */}
                        <PageHold pager={filter.pager} resetKey={filter.query}>
                            <div className="divide-y divide-border/70">
                                {filter.visible.map((d) => {
                                    const via = coveringGroups(d.tunnel_id, group, picked, ordered);
                                    return (
                                        <label key={d.tunnel_id} className={row}>
                                            <input type="checkbox" checked={isPicked("device", d.tunnel_id)} onChange={(e) => pick(togglePick(picked, { kind: "device", id: d.tunnel_id }, e.target.checked))} className="size-4 shrink-0 accent-primary" />
                                            <HardDrive size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                                            <StatusDot health={d.online ? "online" : "offline"} />
                                            <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1">
                                                <span className="min-w-0 max-w-full truncate text-sm text-foreground" title={d.host_friendly_name}>{d.host_friendly_name}</span>
                                                {givenChip({ kind: "device", id: d.tunnel_id })}
                                                {via.length > 0 && (
                                                    <Chip tone="success" className="max-w-full truncate" title={t("groups.grant.viaTip", { name: via.join(", ") })}>
                                                        {t("groups.flow.via", { name: via.join(", ") })}
                                                    </Chip>
                                                )}
                                                {/* 帳號靠右；放不下就換到下一行，不截成「…」。/ Accounts on the right; they wrap to a line of their own rather than being cut. */}
                                                <span className="ml-auto font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">{d.accounts.join(", ") || t("keys.status.noAccounts")}</span>
                                            </span>
                                        </label>
                                    );
                                })}
                            </div>
                        </PageHold>
                    </div>
                )}
                <DeviceFilterFooter filter={filter} />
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
            // 兩個分頁的內容高度不同：固定視窗大小，切換時才不會跳來跳去。/ The two tabs differ in height: a fixed size keeps the dialog still.
            fixedHeight
            toolbar={
                <Segmented
                    size="sm"
                    value={tab}
                    onChange={setTab}
                    aria-label={t("groups.grant.title", { name: group.name })}
                    options={[
                        { value: "group", label: `${t("groups.grant.toGroup")} (${count("group")})` },
                        { value: "device", label: `${t("groups.grant.toDevice")} (${count("device")})` },
                    ]}
                />
            }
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
                    <div className="min-w-0">{tab === "group" ? groupList : deviceList}</div>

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
                                <p className="flex flex-wrap items-center gap-1.5 text-sm text-foreground">
                                    {placesLabel(picked.length)}
                                    <ArrowRight size={14} className="text-muted-foreground" aria-hidden />
                                    {devicesLabel(plan.devices.length)}
                                </p>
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
