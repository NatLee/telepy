"use client";

/**
 * 金鑰群組頁的一張卡：標題列（名稱、標籤、說明，右邊「授予給…」與「⋯」），下面是一條直線的三段流向——
 * 金鑰 → 授予給 → 到達的裝置。最後一段有安裝進度條（已裝上 / 等待中 / 離線 / 失敗 / 沒有帳號，台數），裝置名稱前的
 * 點是它的狀態。授予的收回與改帳號在每個對象自己的「⋯」，不再每個都帶一顆 ×。名稱多時先列幾個，其餘收成「+N」。
 * One card of the Key groups page: a header (name, labels, description; "Give to…" and "⋯" on the right) and one
 * straight three-step flow — keys → given to → devices reached. The last step has an install bar (installed /
 * waiting / offline / failed / no account, in devices), and a dot before each device name gives its state. Revoking
 * or changing a grant's accounts sits in that grant's own "⋯", not an × on every one. Long lists show a few and fold
 * the rest into "+N".
 */
import React, { useEffect, useRef, useState } from "react";
import { FolderTree, HardDrive, KeyRound, Layers, MoreHorizontal, Plus, Send, SquarePen, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/section";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { TunnelLabels } from "@/components/tunnels/TunnelTags";
import { GroupMenu } from "@/components/keys/KeyGroupActions";
import { cn } from "@/lib/utils";
import { useI18n, type Translate } from "@/lib/i18n";
import { heldOrder, keyExpired, liveKeyIds, reachSummary, type ReachState } from "@/lib/groups";
import type { KeyGroup, KeyGroupGrant, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

/** 每段先列幾個。/ Items a step shows before "+N". */
const KEYS_SHOWN = 5;
const GRANTS_SHOWN = 4;
const DEVICES_SHOWN = 8;

/** 狀態的顏色（點與進度條）與順序。/ State colours (dot and bar) and their order. */
const STATE_ORDER: ReachState[] = ["installed", "waiting", "offline", "failed", "none"];
/** 裝置清單的順序：要處理的在前。/ The device list's order: what needs attention first. */
const NEED_ORDER: ReachState[] = ["failed", "waiting", "offline", "none", "installed"];
const STATE_BG: Record<ReachState, string> = {
    installed: "bg-success",
    waiting: "bg-warning",
    offline: "bg-muted-foreground/40",
    failed: "bg-destructive",
    none: "bg-border",
};
const STATE_TEXT: Record<ReachState, string> = {
    installed: "text-success",
    waiting: "text-warning",
    offline: "text-muted-foreground",
    failed: "text-destructive",
    none: "text-muted-foreground",
};

function stateLabel(t: Translate, s: ReachState, count: number): string {
    switch (s) {
        case "installed":
            return t("groups.card.installed", { count });
        case "waiting":
            return t("groups.card.waiting", { count });
        case "offline":
            return t("groups.card.offline", { count });
        case "failed":
            return t("groups.card.failed", { count });
        case "none":
            return t("groups.card.none", { count });
    }
}

/**
 * 一段的標題：圖示、名稱、數量；寬的時候後面拉一條直線箭頭，一路接到下一段的標題（三段的標題在同一條軌道上）。
 * A step's title: icon, name, count; when wide, a straight arrowed line runs from it to the next step's title (the
 * three titles sit on one rail).
 */
function StepTitle({ icon: Icon, title, count, link }: { icon: React.ComponentType<{ size?: number; className?: string }>; title: string; count: number; link?: "success" | "neutral" }) {
    return (
        <div className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground @3xl:pr-2">
            <Icon size={13} className="shrink-0 text-primary" aria-hidden />
            <span className="shrink-0">{title}</span>
            <span className="shrink-0 tabular-nums text-foreground/70">{count}</span>
            {link && (
                <span className={cn("ml-2 hidden min-w-6 flex-1 items-center @3xl:flex", link === "success" ? "text-success" : "text-muted-foreground/40")} aria-hidden>
                    <span className="h-px flex-1 bg-current" />
                    <svg className="-ml-px h-2 w-1.5 shrink-0" viewBox="0 0 6 8" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round">
                        <path d="M1 1.5 4.5 4 1 6.5" vectorEffect="non-scaling-stroke" />
                    </svg>
                </span>
            )}
        </div>
    );
}

/** 窄的時候兩段之間往下的箭頭（寬的時候由標題的軌道連起來）。/ The downward arrow between steps when narrow (the title rail joins them when wide). */
function DownLink({ tone }: { tone: "success" | "neutral" }) {
    return (
        <span className={cn("flex justify-start pl-1 @3xl:hidden", tone === "success" ? "text-success" : "text-muted-foreground/40")} aria-hidden>
            <svg className="h-4 w-2" viewBox="0 0 8 16" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round">
                <path d="M4 1v13M1.5 11.5 4 14l2.5-2.5" vectorEffect="non-scaling-stroke" />
            </svg>
        </span>
    );
}

/**
 * 焦點所在的控制項被拿掉了（那台裝置不見了、清單縮到不必收合所以「+N」消失），瀏覽器把焦點丟回頁面：還給最近的東西——
 * 清單裡的「+N」，沒有就最後一台裝置，清單整個沒了就卡片上的「授予給…」。焦點還在別的元素上就不動。
 * The focused control was removed (its device went away, or the list shrank so "+N" is no longer needed) and the
 * browser dropped focus on the page: hand it to the nearest thing — the list's "+N", else its last device, else (the
 * whole list gone) the card's "Give to…". Focus that is on some other element is left alone.
 */
function refocus(list: HTMLElement | null, cardId: string) {
    const active = document.activeElement;
    if (active && active !== document.body) return;
    const inList = list?.isConnected ? (list.querySelector<HTMLElement>(`[data-focus-id="${cardId}-devices-fold"]`) ?? [...list.querySelectorAll<HTMLElement>("button")].at(-1)) : null;
    (inList ?? document.querySelector<HTMLElement>(`[data-focus-id="${cardId}-give"]`))?.focus({ preventScroll: true });
}

/** 「+N」/「收起」。/ "+N" / "Show fewer". */
function Fold({ hidden, open, onToggle, label, focusId }: { hidden: number; open: boolean; onToggle: () => void; label: string; focusId?: string }) {
    const { t } = useI18n();
    if (hidden <= 0 && !open) return null;
    return (
        <button
            type="button"
            onClick={onToggle}
            aria-expanded={open}
            data-focus-id={focusId}
            aria-label={`${label}: ${open ? t("groups.list.showFewer") : t("groups.list.showMore", { count: hidden })}`}
            className="self-start rounded-sm px-1 text-xs text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
        >
            {open ? t("groups.list.showFewer") : `+${hidden}`}
        </button>
    );
}

/** 一筆授予：對象、幾台、帳號（只有限定時才出現）、它自己的「⋯」。/ One grant: target, device count, accounts (only when limited), its own "⋯". */
function GrantRow({ group, grant, tunnelGroups, onChange, onRevoke }: { group: KeyGroup; grant: KeyGroupGrant; tunnelGroups: TunnelGroup[]; onChange: () => void; onRevoke: () => void }) {
    const { t } = useI18n();
    const target = grant.tunnel_group?.name ?? grant.tunnel?.name ?? "?";
    const size = grant.tunnel_group ? (tunnelGroups.find((g) => g.id === grant.tunnel_group?.id)?.tunnel_ids.length ?? 0) : null;
    return (
        <li className="group/grant flex min-w-0 items-start gap-1.5">
            {grant.tunnel_group ? <FolderTree size={13} className="mt-[0.2rem] shrink-0 text-muted-foreground" aria-hidden /> : <HardDrive size={13} className="mt-[0.2rem] shrink-0 text-muted-foreground" aria-hidden />}
            {/* 不撐滿：「⋯」緊跟在名稱後面。/ Not stretched: the "⋯" follows the name. */}
            <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5">
                <span className="min-w-0 text-sm text-foreground [overflow-wrap:anywhere]">{target}</span>
                {size !== null && <span className="text-xs tabular-nums text-muted-foreground">{size === 1 ? t("groups.grant.devices.one") : t("groups.grant.devices.other", { count: size })}</span>}
                {grant.accounts !== null && (
                    <Chip tone="warning" className="max-w-full truncate" title={grant.accounts.join(", ")}>
                        {t("groups.grant.only", { accounts: grant.accounts.join(", ") })}
                    </Chip>
                )}
            </span>
            <DropdownMenu>
                <DropdownMenuTrigger asChild>
                    <Button variant="ghost" size="icon-xs" className="-my-0.5 shrink-0 text-muted-foreground data-[state=open]:bg-accent" aria-label={t("groups.card.grantMenu", { target })}>
                        <MoreHorizontal />
                    </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-56">
                    <DropdownMenuItem onClick={onChange}>
                        <SquarePen /> {t("groups.card.changeAccounts")}
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem variant="destructive" onClick={onRevoke}>
                        <X /> {t("groups.grant.remove", { group: group.name, target })}
                    </DropdownMenuItem>
                </DropdownMenuContent>
            </DropdownMenu>
        </li>
    );
}

export function KeyGroupCard({
    group: g,
    keys,
    devices,
    tunnelGroups,
    onGive,
    onEdit,
    onDelete,
    onRevoke,
    onKey,
    onDevice,
}: {
    group: KeyGroup;
    keys: UserKey[];
    devices: KeyDevice[];
    tunnelGroups: TunnelGroup[];
    /** 打開授予視窗；`grant` = 從某筆授予的「改帳號…」來，先勾好它。/ Open the grant dialog; `grant` = from a grant's "Change accounts…", pre-picked. */
    onGive: (grant?: KeyGroupGrant) => void;
    onEdit: () => void;
    onDelete: () => void;
    onRevoke: (grant: KeyGroupGrant) => void;
    onKey: (id: number) => void;
    onDevice: (tunnelId: number) => void;
}) {
    const { t } = useI18n();
    const [open, setOpen] = useState({ keys: false, grants: false, devices: false });
    const flip = (k: keyof typeof open) => setOpen((o) => ({ ...o, [k]: !o[k] }));
    const id = `key-group-${g.id}`;
    const members = keys.filter((k) => g.key_ids.includes(k.id));
    // 過期的金鑰不會裝：只剩過期的就沒有東西要裝，不畫進度（不然每台都永遠「等待中」）。
    // Expired keys are not installed: with only expired ones left there is nothing to install, so no progress is drawn
    // (every device would read "waiting" for ever).
    const live = liveKeyIds(g, keys);
    const reach = reachSummary(g, tunnelGroups, devices, live);
    const total = reach.rows.length;
    const lit = live.length > 0 && g.grants.length > 0;
    const shownKeys = open.keys ? members : members.slice(0, KEYS_SHOWN);
    const shownGrants = open.grants ? g.grants : g.grants.slice(0, GRANTS_SHOWN);
    // 有問題的排前面（失敗 → 等待 → 離線 → 沒帳號 → 已裝上），收成「+N」時才不會把要處理的那台藏起來；同狀態維持原順序。
    // Trouble first (failed → waiting → offline → no account → installed), so folding into "+N" never hides the
    // device that needs attention; the order within a state is kept.
    const byNeed = [...reach.rows].sort((a, b) => NEED_ORDER.indexOf(a.state) - NEED_ORDER.indexOf(b.state));
    // 鍵盤焦點在裝置清單裡時凍結順序：別台的狀態變了也不重排，焦點所在的那台不會被移走或擠進「+N」而失去焦點；
    // 焦點離開清單後才照新狀態排。
    // While keyboard focus is inside the device list its order is frozen: another device's state change neither moves
    // the focused device nor pushes it behind "+N" (which lost focus); the list re-sorts once focus leaves it.
    const [held, setHeld] = useState<number[] | null>(null);
    const ordered = heldOrder(byNeed, (r) => r.device.tunnel_id, held);
    const deviceList = useRef<HTMLUListElement>(null);
    const orderKey = ordered.map((r) => r.device.tunnel_id).join(",");
    // 凍結期間新出現的裝置併進凍結的順序（之後它們之間也不會互換）。/ Devices that appear while frozen join the held order
    // (so they don't swap among themselves later either).
    // 一台都不剩時整個清單會被拿掉（下面的觀察看不到），直接解除。/ With no device left the whole list is removed (the
    // observer below can't see that): lift the freeze here.
    if (held !== null && held.join(",") !== orderKey) setHeld(total === 0 ? null : ordered.map((r) => r.device.tunnel_id));
    // 有焦點的那顆按鈕被拿掉時瀏覽器不會送 blur：看著清單的子節點，焦點已經不在裡面就解除凍結。
    // Removing the focused button fires no blur: watch the list's children and lift the freeze once focus is no
    // longer inside it.
    const hadFocus = useRef(false);
    const frozen = held !== null;
    useEffect(() => {
        const list = deviceList.current;
        if (!frozen || !list) return;
        const watch = new MutationObserver(() => {
            if (list.contains(document.activeElement)) return;
            // 焦點所在的按鈕被拿掉了：先把焦點還給清單裡最近的東西（還在清單裡就繼續凍結），真的沒地方放才解除。
            // The focused button was removed: give focus to the nearest thing in the list first (still inside = still
            // frozen), and lift the freeze only when there was nowhere to put it.
            refocus(list, id);
            if (!list.contains(document.activeElement)) {
                hadFocus.current = false;
                setHeld(null);
            }
        });
        watch.observe(list, { childList: true, subtree: true });
        return () => watch.disconnect();
    }, [frozen, id]);
    // 一台都不剩、整個清單被拿掉（上面的觀察看不到）：焦點原本在清單裡的話，還給卡片上的「授予給…」。
    // No device left and the whole list removed (the observer above cannot see that): when focus was inside the list
    // it goes to the card's "Give to…".
    useEffect(() => {
        if (total > 0 || !hadFocus.current) return;
        hadFocus.current = false;
        refocus(null, id);
    }, [total, id]);
    const shownDevices = open.devices ? ordered : ordered.slice(0, DEVICES_SHOWN);

    return (
        <li id={id} aria-labelledby={`${id}-title`} className="scroll-mt-20 overflow-hidden rounded-xl border border-border bg-card shadow-card">
            <header className="flex flex-wrap items-start justify-between gap-x-3 gap-y-2 border-b border-border/70 bg-surface px-4 py-3">
                <div className="min-w-0 flex-[1_1_16rem] space-y-1">
                    <h3 id={`${id}-title`} className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[0.9375rem] text-foreground">
                        <Layers size={15} className="shrink-0 text-muted-foreground" aria-hidden />
                        <span className="[overflow-wrap:anywhere]">{g.name}</span>
                        <TunnelLabels labels={g.labels} />
                    </h3>
                    {g.description && (
                        <p className="line-clamp-2 text-xs text-muted-foreground" title={g.description}>
                            {g.description.replace(/\s+/g, " ")}
                        </p>
                    )}
                </div>
                <div className="ml-auto flex shrink-0 items-center gap-1">
                    <Button variant="outline" size="sm" data-focus-id={`${id}-give`} onClick={() => onGive()}>
                        <Send /> {t("groups.grant.add")}
                    </Button>
                    <GroupMenu name={g.name} onEdit={onEdit} onDelete={onDelete} />
                </div>
            </header>

            <div className="px-4 py-4">
                {/* 不用 FlowRow：它是 role="img"，裡面的按鈕讀屏器會讀不到。/ Not FlowRow: it is role="img", which hides the buttons inside from screen readers. */}
                <div className="@container">
                {/* 寬的時候三段按 1 : 1 : 2 分寬度（卡片多寬都填滿），窄的時候往下排。/ Wide: the three steps share the width 1 : 1 : 2 (filling any card width); narrow: they stack. */}
                <div className="grid gap-y-2 @3xl:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,2fr)] @3xl:gap-y-0" aria-label={t("groups.flow.aria", { group: g.name })} role="group">
                    {/* 金鑰 / Keys */}
                    <section className="flex min-w-0 flex-col gap-2.5">
                        <StepTitle icon={KeyRound} title={t("groups.list.keys")} count={members.length} link={lit ? "success" : "neutral"} />
                        {members.length === 0 ? (
                            <Button variant="outline" size="xs" className="self-start border-dashed" onClick={onEdit}>
                                <Plus /> {t("groups.card.addKeys")}
                            </Button>
                        ) : (
                            // 窄的時候橫排換行（省高度），寬的時候一把一行。/ Narrow: names wrap in a row (saves height); wide: one per line.
                            <ul className="-mx-1 flex flex-wrap gap-x-3 gap-y-1 @3xl:flex-col @3xl:flex-nowrap @3xl:pr-6">
                                {shownKeys.map((k) => (
                                    // 橫排時不壓縮：放不下就整把換到下一列，不在名稱中間折斷。/ Not squeezed in the row: a key that doesn't fit moves to the next line whole.
                                    <li key={k.id} className="min-w-0 max-w-full shrink-0">
                                        {/* 名稱與類型是同一行文字，只有真的放不下才換行。/ Name and type are one line of text, wrapping only when it doesn't fit. */}
                                        <button
                                            type="button"
                                            onClick={() => onKey(k.id)}
                                            // 負邊距放在外層清單：放在按鈕上會讓它的寬度被少算 8px，名稱就在「Mac-」處折行。
                                            // The negative margin sits on the list: on the button it made its width 8px short, so names broke at "Mac-".
                                            className="max-w-full rounded-sm px-1 text-left text-sm text-foreground hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                                        >
                                            <span className="[overflow-wrap:anywhere]">{k.host_friendly_name}</span>
                                            {/* 真的空白字元：讀屏器才不會念成「WorkRSA」。/ A real space, so screen readers don't read "WorkRSA". */}
                                            {k.key_type && <> <span className="ml-0.5 font-mono text-[0.75rem] text-muted-foreground">{k.key_type}</span></>}
                                            {keyExpired(k) && <> <span className="ml-0.5 text-[0.75rem] text-destructive">{t("keys.here.expired")}</span></>}
                                        </button>
                                    </li>
                                ))}
                            </ul>
                        )}
                        <Fold hidden={members.length - shownKeys.length} open={open.keys} onToggle={() => flip("keys")} label={t("groups.list.keys")} />
                    </section>

                    <DownLink tone={lit ? "success" : "neutral"} />

                    {/* 授予給 / Given to */}
                    <section className="flex min-w-0 flex-col gap-2.5">
                        <StepTitle icon={Send} title={t("groups.key.goesTo")} count={g.grants.length} link={lit && total > 0 ? "success" : "neutral"} />
                        {g.grants.length === 0 ? (
                            // 標題列已經有「授予給…」，這裡不再放第二顆。/ The header already has "Give to…": no second button here.
                            <span className="text-xs text-muted-foreground">{t("groups.flow.noGrants")}</span>
                        ) : (
                            <ul className="flex flex-col gap-1.5 @3xl:pr-6">
                                {shownGrants.map((gr) => (
                                    <GrantRow key={gr.id} group={g} grant={gr} tunnelGroups={tunnelGroups} onChange={() => onGive(gr)} onRevoke={() => onRevoke(gr)} />
                                ))}
                            </ul>
                        )}
                        <Fold hidden={g.grants.length - shownGrants.length} open={open.grants} onToggle={() => flip("grants")} label={t("groups.key.goesTo")} />
                    </section>

                    <DownLink tone={lit && total > 0 ? "success" : "neutral"} />

                    {/* 到達的裝置 / Devices reached */}
                    <section className="flex min-w-0 flex-col gap-2.5">
                        <StepTitle icon={HardDrive} title={t("groups.list.reaches")} count={total} />
                        {total === 0 ? (
                            <span className="text-xs text-muted-foreground">{t(g.grants.length > 0 ? "groups.flow.noDevices" : "groups.key.nowhere")}</span>
                        ) : (
                            <>
                                {/* 群組還沒有金鑰、或都過期了：沒有東西要裝，不畫進度條（不然會說成「沒有帳號」）。/ No keys yet, or all expired: nothing to install, so no bar (it would read as "no account"). */}
                                {live.length === 0 ? (
                                    <span className="text-xs text-muted-foreground">{t(members.length === 0 ? "groups.flow.noKeys" : "groups.flow.allExpired")}</span>
                                ) : (
                                <>
                                {/* 進度條：每台一格的比例，同狀態放在一起。/ The bar: each state's share of the devices. */}
                                <div className="flex h-1.5 w-full overflow-hidden rounded-full bg-muted" aria-hidden>
                                    {STATE_ORDER.map((s) => (reach.counts[s] > 0 ? <span key={s} className={STATE_BG[s]} style={{ width: `${(reach.counts[s] / total) * 100}%` }} /> : null))}
                                </div>
                                <p className="flex flex-wrap gap-x-3 gap-y-0.5 text-xs">
                                    {STATE_ORDER.filter((s) => reach.counts[s] > 0).map((s) => (
                                        <span key={s} className={cn("inline-flex items-center gap-1", STATE_TEXT[s])}>
                                            <span className={cn("size-1.5 rounded-full", STATE_BG[s])} aria-hidden />
                                            {stateLabel(t, s, reach.counts[s])}
                                        </span>
                                    ))}
                                </p>
                                </>
                                )}
                                <ul
                                    ref={deviceList}
                                    className="flex flex-wrap gap-x-1 gap-y-1"
                                    onFocus={() => {
                                        hadFocus.current = true;
                                        setHeld((h) => h ?? ordered.map((r) => r.device.tunnel_id));
                                    }}
                                    onBlur={(e) => {
                                        if (e.currentTarget.contains(e.relatedTarget)) return;
                                        hadFocus.current = false;
                                        setHeld(null);
                                    }}
                                >
                                    {shownDevices.map(({ device: d, state }) => (
                                        <li key={d.tunnel_id} className="min-w-0">
                                            <button
                                                type="button"
                                                onClick={() => onDevice(d.tunnel_id)}
                                                // 開了那台的視窗後它可能被排到「+N」裡：關掉視窗時焦點回到同一台，不在了就回「+N」。
                                                // Its dialog open, the device may sort behind "+N": closing returns focus to it, or to "+N" when it is folded.
                                                data-focus-id={`${id}-device-${d.tunnel_id}`}
                                                data-focus-home={`${id}-devices-fold ${id}-give`}
                                                title={live.length > 0 ? stateLabel(t, state, 1) : undefined}
                                                className="inline-flex max-w-full items-center gap-1.5 rounded-md px-1.5 py-0.5 text-sm text-foreground/85 ring-1 ring-inset ring-border hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
                                            >
                                                {live.length > 0 && <span className={cn("size-1.5 shrink-0 rounded-full", STATE_BG[state])} aria-hidden />}
                                                <span className="min-w-0 [overflow-wrap:anywhere]">{d.host_friendly_name}</span>
                                            </button>
                                        </li>
                                    ))}
                                    {(open.devices || total > shownDevices.length) && (
                                        <li className="flex items-center">
                                            <Fold hidden={total - shownDevices.length} open={open.devices} onToggle={() => flip("devices")} label={t("groups.list.reaches")} focusId={`${id}-devices-fold`} />
                                        </li>
                                    )}
                                </ul>
                            </>
                        )}
                    </section>
                </div>
                </div>
            </div>
        </li>
    );
}
