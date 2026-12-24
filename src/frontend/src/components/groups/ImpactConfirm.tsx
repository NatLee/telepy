"use client";

/**
 * 改群組成員或刪群組之前先問後端「這會讓誰多 / 少哪些通道、誰的權限會改變」，有影響才跳這個確認窗（名單長就分頁）；
 * 沒影響就直接存。刪除一律要確認。管理區的群組頁與分享視窗的個人群組共用。
 * Before saving members or deleting a group, ask the backend who would gain or lose which tunnels, and whose access
 * changes on one they keep; only when someone's does, show this confirmation (paged when long); otherwise save
 * straight away. Deleting always asks. Shared by the admin Groups page and the share dialog's personal groups.
 */
import React, { useState } from "react";
import { ArrowDownRight, ArrowRightLeft, ArrowUpRight, Server, User } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Chip, Section } from "@/components/ui/section";
import { Pagination } from "@/components/ui/pagination";
import { PageHold } from "@/components/ui/page-hold";
import { usePagination } from "@/hooks/usePagination";
import { pageSlice } from "@/lib/pagination";
import { useI18n } from "@/lib/i18n";
import { accessText, momentText } from "@/lib/fallback";
import { foldList, impactEmpty, impactSummary, tunnelList, type ChangedPerson, type ChangedTunnel, type Impact, type ImpactPerson } from "@/lib/peopleGroups";
import { AccountDisabled } from "@/components/tunnels/AccountDisabled";

export interface ImpactRequest {
    /** 問後端（失敗 = null，錯誤已顯示）；不給 = 不必問。/ Ask the backend (null on failure); omitted = nothing to ask. */
    preview?: () => Promise<Impact | null>;
    run: () => Promise<unknown>;
    title: string;
    confirmText: string;
    /** 沒有影響也要確認（刪除）時的說明。/ Ask even without an impact (deleting), with this message. */
    alwaysAsk?: string;
    destructive?: boolean;
}

/** 回傳 `ask`（送一個改變）、`checking`（正在問後端）與要放進畫面的 `dialog`。/ Returns `ask`, `checking` and the `dialog` to render. */
export function useImpactConfirm() {
    const [pending, setPending] = useState<(ImpactRequest & { impact: Impact | null }) | null>(null);
    const [checking, setChecking] = useState(false);
    const [running, setRunning] = useState(false);

    const ask = async (req: ImpactRequest) => {
        let impact: Impact | null = null;
        if (req.preview) {
            setChecking(true);
            try {
                impact = await req.preview();
            } finally {
                setChecking(false);
            }
            if (impact === null) return;
        }
        if ((impact === null || impactEmpty(impact)) && !req.alwaysAsk) {
            await req.run();
            return;
        }
        setPending({ ...req, impact });
    };

    const dialog = pending ? (
        <ImpactDialog
            request={pending}
            impact={pending.impact}
            busy={running}
            onClose={() => setPending(null)}
            onConfirm={async () => {
                setRunning(true);
                try {
                    await pending.run();
                } finally {
                    setRunning(false);
                    setPending(null);
                }
            }}
        />
    ) : null;

    return { ask, checking, dialog };
}

function ImpactDialog({ request, impact, busy, onClose, onConfirm }: { request: ImpactRequest; impact: Impact | null; busy: boolean; onClose: () => void; onConfirm: () => void }) {
    const { t } = useI18n();
    const sum = impact ? impactSummary(impact) : null;
    const nothing = !impact || impactEmpty(impact);
    return (
        <Modal
            isOpen
            onClose={onClose}
            title={request.title}
            tone={request.destructive ? "danger" : "default"}
            icon={<Server />}
            size="xl"
            isLoading={busy}
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>{t("common.cancel")}</Button>
                    <Button type="button" variant={request.destructive ? "destructive" : "default"} disabled={busy} onClick={onConfirm}>
                        {request.confirmText}
                    </Button>
                </>
            }
        >
            <div className="space-y-4">
                {request.alwaysAsk && <p className="text-sm leading-relaxed text-foreground">{request.alwaysAsk}</p>}
                {nothing ? (
                    <p className="text-sm text-muted-foreground">{t("impact.nothing")}</p>
                ) : (
                    sum && (
                        <Callout tone={sum.losePeople > 0 || sum.changedPeople > 0 || sum.shares > 0 ? "warning" : "info"}>
                            {[
                                sum.gainPeople > 0 && t("impact.willGain", { count: sum.gainPeople }),
                                sum.losePeople > 0 && t("impact.willLose", { count: sum.losePeople }),
                                sum.changedPeople > 0 && t("impact.willChange", { count: sum.changedPeople }),
                                sum.tunnels > 0 && t("impact.across", { count: sum.tunnels }),
                                sum.shares > 0 && t("impact.sharesEnd", { count: sum.shares }),
                            ]
                                .filter(Boolean)
                                .join(" · ")}
                        </Callout>
                    )
                )}
                {impact && impact.lose.length > 0 && <PeopleList title={t("impact.lose")} people={impact.lose} kind="lose" />}
                {impact && impact.changed.length > 0 && <ChangedList people={impact.changed} />}
                {impact && impact.gain.length > 0 && <PeopleList title={t("impact.gain")} people={impact.gain} kind="gain" />}
                {!nothing && <p className="text-xs leading-relaxed text-muted-foreground">{t("impact.othersKeep")}</p>}
            </div>
        </Modal>
    );
}

function Person({ person }: { person: ImpactPerson }) {
    return (
        <span className="flex min-w-0 items-center gap-1.5 text-foreground">
            <User size={14} className="shrink-0 text-muted-foreground" aria-hidden />
            <span className="truncate">{person.username}</span>
            {person.is_active === false && <AccountDisabled />}
        </span>
    );
}

/** 通道還在、但權限或帳號會變的人：每條通道一行「檢視 → 管理，每一個帳號」。/ People who keep a tunnel with other access: a line per tunnel, "View → Admin, every account". */
function ChangedList({ people }: { people: ChangedPerson[] }) {
    const { t } = useI18n();
    const pager = usePagination(people.length, { storageKey: "telepy.impactPageSize" });
    return (
        <Section title={`${t("impact.changed")} · ${people.length}`} icon={<ArrowRightLeft />}>
            <PageHold pager={pager} className="rounded-lg ring-1 ring-inset ring-border/80">
                <ul className="divide-y divide-border/70">
                    {pageSlice(people, pager.page, pager.size).map((p) => (
                        <li key={p.user_id} className="space-y-1 px-3 py-2 text-sm">
                            <Person person={p} />
                            <ChangedTunnels tunnels={p.tunnels} />
                        </li>
                    ))}
                </ul>
            </PageHold>
            <Pagination pager={pager} compact className="justify-center" />
        </Section>
    );
}

function ChangedTunnels({ tunnels }: { tunnels: ChangedTunnel[] }) {
    const { t, locale } = useI18n();
    const [open, setOpen] = useState(false);
    const { shown, more } = foldList(tunnels, 5);
    return (
        <>
            <ul className="space-y-1 text-xs leading-relaxed">
                {(open ? tunnels : shown).map((c) => {
                    const Icon = c.more ? ArrowUpRight : ArrowDownRight;
                    return (
                        <li key={c.id} className="flex items-start gap-1.5">
                            <Icon size={14} className={c.more ? "mt-0.5 shrink-0 text-success" : "mt-0.5 shrink-0 text-warning"} aria-hidden />
                            <span className="min-w-0 text-muted-foreground [overflow-wrap:anywhere]">
                                <span className="text-foreground">{c.name}</span> {accessText(c.before, t)} → <span className="text-foreground">{accessText(c.after, t)}</span>
                                {c.from && <> · <span className="inline-block">{t("impact.from", { when: momentText(c.from, locale) })}</span></>}
                            </span>
                        </li>
                    );
                })}
            </ul>
            {more > 0 && (
                <button type="button" onClick={() => setOpen((v) => !v)} aria-expanded={open} className="text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">
                    {open ? t("peopleGroups.showLess") : t("peopleGroups.moreCount", { count: more })}
                </button>
            )}
        </>
    );
}

function PeopleList({ title, people, kind }: { title: string; people: ImpactPerson[]; kind: "gain" | "lose" }) {
    const { t } = useI18n();
    const pager = usePagination(people.length, { storageKey: "telepy.impactPageSize" });
    const Icon = kind === "gain" ? ArrowUpRight : ArrowDownRight;
    return (
        <Section title={`${title} · ${people.length}`} icon={<Icon />}>
            <PageHold pager={pager} className="rounded-lg ring-1 ring-inset ring-border/80">
            <ul className="divide-y divide-border/70">
                {pageSlice(people, pager.page, pager.size).map((p) => {
                    const list = tunnelList(p);
                    return (
                        <li key={p.user_id} className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 text-sm">
                            <Person person={p} />
                            <span className="flex min-w-0 flex-wrap gap-1" title={p.tunnels.map((x) => x.name).join(", ")}>
                                {list.names.map((n) => (
                                    <Chip key={n} tone={kind === "gain" ? "success" : "warning"}>{n}</Chip>
                                ))}
                                {list.more > 0 && <Chip>{t("impact.more", { count: list.more })}</Chip>}
                            </span>
                        </li>
                    );
                })}
            </ul>
            </PageHold>
            <Pagination pager={pager} compact className="justify-center" />
        </Section>
    );
}
