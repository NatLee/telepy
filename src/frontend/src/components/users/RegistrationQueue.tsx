"use client";

/**
 * 「使用者」頁清單上方的「等待核准」：自己註冊、還在等管理員的人（名稱、帳密或 Google、email、說明、什麼時候、從哪個位址），
 * 每一列「核准」（同時選角色、群組、是否為管理員——跟「新增使用者」共用 StartingAccess）或「拒絕」（可以寫理由）。
 * 被拒絕的收在下面一行，展開看誰、什麼時候拒絕的，以及幾天後刪掉。沒有任何申請時整塊不顯示。資料在
 * hooks/useRegisterQueue（側欄的數字讀同一份），規則在 lib/registration。
 * "Waiting for approval" above the Users page's list: people who signed up and wait for an administrator (name,
 * password or Google, email, note, when, from which address); each row has Approve (choosing roles, groups and
 * administrator — the same StartingAccess as "New user") and Decline (with an optional reason). Declined requests
 * fold into one line below that opens to who declined them, when, and how many days until they are deleted. With no
 * requests at all the block isn't shown. Data in hooks/useRegisterQueue (the sidebar count reads the same copy),
 * rules in lib/registration.
 */
import React, { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, Hourglass, Search, UserCheck, UserX } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Modal } from "@/components/ui/Modal";
import { Pagination } from "@/components/ui/pagination";
import { RefreshButton } from "@/components/ui/refresh-button";
import { Chip, SectionHeading } from "@/components/ui/section";
import { LoadFailed, NoMatch } from "@/components/ui/tapi-note";
import { Textarea } from "@/components/ui/textarea";
import { StartingAccess, type MembershipChoices } from "@/components/users/MembershipPick";
import { usePagination } from "@/hooks/usePagination";
import { useNow } from "@/hooks/useNow";
import { reloadRegisterQueue, useRegisterDecisions, useRegisterQueueState } from "@/hooks/useRegisterQueue";
import { useI18n } from "@/lib/i18n";
import { pageSlice } from "@/lib/pagination";
import { DECLINED_KEEP_DAYS, NOTE_MAX, clipNote, daysUntilDeleted, noteLength, requestMatches, splitQueue, type SignUpRequest } from "@/lib/registration";
import { formatRelativeTime } from "@/lib/relativeTime";
import { cn } from "@/lib/utils";

/** 申請超過這麼多才出現搜尋。/ The search appears from this many requests. */
const SEARCH_FROM = 7;

export function RegistrationQueue({ choices, onChanged }: { choices: MembershipChoices; /** 核准 / 拒絕之後：重讀使用者清單與成員數。/ After a decision: re-read the list and member counts. */ onChanged: () => void }) {
    const { t } = useI18n();
    const { queue, loading, failed } = useRegisterQueueState(true);
    const [query, setQuery] = useState("");
    const [showDeclined, setShowDeclined] = useState(false);
    const [approving, setApproving] = useState<SignUpRequest | null>(null);
    const [declining, setDeclining] = useState<SignUpRequest | null>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const decisions = useRegisterDecisions(onChanged);
    const now = useNow(60_000);

    // 打開頁面就重讀一次：別的管理員可能已經處理過。/ Re-read on open: another administrator may have decided.
    useEffect(() => {
        void reloadRegisterQueue();
    }, []);

    const { pending, declined } = splitQueue(queue?.registrations ?? []);
    const found = pending.filter((r) => requestMatches(r, query));
    const pager = usePagination(found.length, { storageKey: "telepy.signUpsPageSize", resetKey: query });
    const shown = pageSlice(found, pager.page, pager.size);

    // 一次都沒讀到：說一聲、給重試（以前是整塊不見，有人在等也看不出來）。/ Never read: say so with a retry (the whole
    // card used to vanish, hiding that people may be waiting).
    if (!queue && failed)
        return (
            <section className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 rounded-xl border border-border/80 bg-card px-4 py-3 text-card-foreground shadow-card sm:px-6" aria-label={t("registrations.title")}>
                <LoadFailed>{t("registrations.loadFailed")}</LoadFailed>
                <RefreshButton size="sm" busy={loading} onRefresh={reloadRegisterQueue} label={t("common.refresh")} />
            </section>
        );
    if (!queue || (pending.length === 0 && declined.length === 0)) return null;

    return (
        <section className="overflow-hidden rounded-xl border border-border/80 bg-card text-card-foreground shadow-card" aria-label={t("registrations.title")}>
            <div className="p-4 sm:px-6 sm:pt-5 sm:pb-4">
                <SectionHeading
                    as="h2"
                    icon={<Hourglass />}
                    title={
                        <span className="inline-flex flex-wrap items-center gap-2">
                            {t("registrations.title")}
                            {pending.length > 0 && <Chip tone="warning">{t("registrations.count", { count: pending.length })}</Chip>}
                        </span>
                    }
                    description={t("registrations.description")}
                    action={<RefreshButton size="sm" busy={loading} onRefresh={reloadRegisterQueue} ripple={listRef} label={t("common.refresh")} />}
                />
            </div>

            <div ref={listRef} className="border-t border-border/70">
                {pending.length > SEARCH_FROM && (
                    <div className="px-4 pt-3 sm:px-6">
                        <div className="relative min-w-0 sm:w-72">
                            <Search size={15} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                            <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("registrations.search")} aria-label={t("registrations.search")} className="h-8 pl-8" />
                        </div>
                    </div>
                )}
                {pending.length === 0 ? (
                    <p className="px-4 py-3 text-sm text-muted-foreground sm:px-6">{t("registrations.none")}</p>
                ) : found.length === 0 ? (
                    <NoMatch className="px-4 py-3 sm:px-6">{t("registrations.noMatch")}</NoMatch>
                ) : (
                    <ul className="divide-y divide-border/70" data-refresh-list>
                        {shown.map((r) => (
                            <PendingRow key={r.user_id} request={r} now={now} onApprove={() => setApproving(r)} onDecline={() => setDeclining(r)} />
                        ))}
                    </ul>
                )}
                {found.length > 0 && <Pagination pager={pager} anchor={listRef} compact className="px-4 pb-3 sm:px-6" />}
            </div>

            {declined.length > 0 && (
                <div className="border-t border-border/70">
                    <button
                        type="button"
                        onClick={() => setShowDeclined((v) => !v)}
                        aria-expanded={showDeclined}
                        className="flex w-full items-center gap-2 px-4 py-2.5 text-left text-sm text-muted-foreground transition-colors hover:text-foreground sm:px-6"
                    >
                        <ChevronDown size={15} className={cn("shrink-0 transition-transform", !showDeclined && "-rotate-90")} aria-hidden />
                        <span className="min-w-0 flex-1">{t("registrations.declinedTitle", { count: declined.length, days: DECLINED_KEEP_DAYS })}</span>
                    </button>
                    {showDeclined && (
                        <ul className="divide-y divide-border/70 border-t border-border/70 bg-surface/50">
                            {declined.map((r) => (
                                <DeclinedRow key={r.user_id} request={r} now={now} />
                            ))}
                        </ul>
                    )}
                </div>
            )}

            {approving && (
                <ApproveDialog
                    request={approving}
                    choices={choices}
                    decisions={decisions}
                    onClose={() => {
                        setApproving(null);
                        decisions.clearErrors();
                    }}
                />
            )}
            {declining && (
                <DeclineDialog
                    request={declining}
                    decisions={decisions}
                    onClose={() => {
                        setDeclining(null);
                        decisions.clearErrors();
                    }}
                />
            )}
            {decisions.reauthDialog}
        </section>
    );
}

/** 申請的方式：帳密或 Google。/ How they signed up. */
function methodLabel(t: ReturnType<typeof useI18n>["t"], method: string) {
    return method === "google" ? t("registrations.methodGoogle") : t("registrations.methodPassword");
}

/** 名稱旁邊那一行小字：方式 · email · 多久以前 · 從哪個位址。/ The quiet line: method · email · when · from where. */
function RequestFacts({ request: r, now }: { request: SignUpRequest; now: number }) {
    const { t, locale } = useI18n();
    const at = Date.parse(r.requested_at);
    const facts = [
        methodLabel(t, r.method),
        r.email || null,
        Number.isNaN(at) ? null : t("registrations.requested", { when: formatRelativeTime(r.requested_at, locale, now) }),
        r.ip ? t("registrations.from", { ip: r.ip }) : null,
    ].filter((x): x is string => !!x);
    return (
        <p className="mt-0.5 text-xs leading-relaxed text-muted-foreground [overflow-wrap:anywhere]" title={Number.isNaN(at) ? undefined : new Date(at).toLocaleString(locale)}>
            {facts.join(" · ")}
        </p>
    );
}

function Avatar({ name, muted = false }: { name: string; muted?: boolean }) {
    return (
        <span className={cn("grid size-7 shrink-0 place-items-center rounded-full text-xs uppercase", muted ? "bg-muted text-muted-foreground" : "bg-foreground text-background")} aria-hidden>
            {name.slice(0, 1)}
        </span>
    );
}

function PendingRow({ request: r, now, onApprove, onDecline }: { request: SignUpRequest; now: number; onApprove: () => void; onDecline: () => void }) {
    const { t } = useI18n();
    return (
        <li className="flex flex-wrap items-start gap-x-4 gap-y-2 px-4 py-3 sm:px-6">
            <div className="flex min-w-0 flex-[1_1_16rem] items-start gap-2.5">
                <Avatar name={r.username} />
                <div className="min-w-0 flex-1">
                    <p className="text-sm text-foreground [overflow-wrap:anywhere]">{r.username}</p>
                    <RequestFacts request={r} now={now} />
                    {r.note && <p className="mt-1.5 whitespace-pre-line border-l-2 border-border pl-2.5 text-sm leading-relaxed text-foreground/85 [overflow-wrap:anywhere]">{r.note}</p>}
                </div>
            </div>
            <div className="ml-auto flex shrink-0 flex-wrap gap-1.5">
                <Button type="button" size="sm" onClick={onApprove}>
                    <Check size={14} aria-hidden />
                    {t("registrations.approve")}
                </Button>
                <Button type="button" size="sm" variant="outline" onClick={onDecline}>
                    {t("registrations.decline")}
                </Button>
            </div>
        </li>
    );
}

function DeclinedRow({ request: r, now }: { request: SignUpRequest; now: number }) {
    const { t, locale } = useI18n();
    const days = daysUntilDeleted(r.decided_at, now);
    const when = r.decided_at ? formatRelativeTime(r.decided_at, locale, now) : "";
    return (
        <li className="flex min-w-0 items-start gap-2.5 px-4 py-2.5 sm:px-6">
            <Avatar name={r.username} muted />
            <div className="min-w-0 flex-1">
                <p className="flex flex-wrap items-baseline gap-x-2 text-sm text-muted-foreground">
                    <span className="text-foreground [overflow-wrap:anywhere]">{r.username}</span>
                    <span className="inline-flex items-center gap-1 text-xs text-destructive">
                        <UserX size={12} aria-hidden />
                        {r.decided_by ? t("registrations.declinedBy", { by: r.decided_by, when }) : t("registrations.declinedAt", { when })}
                    </span>
                </p>
                <p className="mt-0.5 text-xs leading-relaxed text-muted-foreground">
                    {[methodLabel(t, r.method), r.email || null, days === null ? null : days > 0 ? t("registrations.deletedIn", { count: days }) : t("registrations.deletedSoon")]
                        .filter(Boolean)
                        .join(" · ")}
                </p>
                {r.reason && <p className="mt-1 text-xs leading-relaxed text-muted-foreground [overflow-wrap:anywhere]">{t("registrations.reasonShown", { reason: r.reason })}</p>}
            </div>
        </li>
    );
}

type Decisions = ReturnType<typeof useRegisterDecisions>;

/** 核准：這個人的申請 + 一開始的權限（管理員、角色、群組）。/ Approve: the request plus where they start. */
function ApproveDialog({ request: r, choices, decisions, onClose }: { request: SignUpRequest; choices: MembershipChoices; decisions: Decisions; onClose: () => void }) {
    const { t } = useI18n();
    const now = useNow(60_000);
    const [isSuperuser, setSuperuser] = useState(false);
    const [roles, setRoles] = useState<number[]>([]);
    const [groups, setGroups] = useState<number[]>([]);
    const { busy, errors } = decisions;

    const submit = async () => {
        if (await decisions.approve(r, { roles, groups, isSuperuser })) onClose();
    };

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("registrations.approveTitle", { user: r.username })}
            description={t("registrations.approveDescription")}
            icon={<UserCheck />}
            size="xl"
            isLoading={busy}
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>
                        {t("common.cancel")}
                    </Button>
                    <Button type="button" disabled={busy} onClick={() => void submit()}>
                        <Check size={15} aria-hidden />
                        {t("registrations.approve")}
                    </Button>
                </>
            }
        >
            <div className="space-y-5">
                <div className="rounded-lg bg-surface p-3.5">
                    <div className="flex items-start gap-2.5">
                        <Avatar name={r.username} />
                        <div className="min-w-0 flex-1">
                            <p className="text-sm text-foreground [overflow-wrap:anywhere]">{r.username}</p>
                            <RequestFacts request={r} now={now} />
                            {r.note && <p className="mt-1.5 whitespace-pre-line border-l-2 border-border pl-2.5 text-sm leading-relaxed text-foreground/85 [overflow-wrap:anywhere]">{r.note}</p>}
                        </div>
                    </div>
                </div>
                <StartingAccess
                    choices={choices}
                    isSuperuser={isSuperuser}
                    onSuperuser={setSuperuser}
                    roles={roles}
                    onRoles={setRoles}
                    groups={groups}
                    onGroups={setGroups}
                    errors={errors}
                />
                {errors.general && <Callout tone="danger">{errors.general}</Callout>}
            </div>
        </Modal>
    );
}

/** 拒絕：可以寫理由（對方輸入正確密碼時會看到），7 天後連帳號一起刪掉。/ Decline: an optional reason; deleted with the account in 7 days. */
function DeclineDialog({ request: r, decisions, onClose }: { request: SignUpRequest; decisions: Decisions; onClose: () => void }) {
    const { t } = useI18n();
    const [reason, setReason] = useState("");
    const { busy, errors } = decisions;
    const count = noteLength(reason);

    const submit = async () => {
        if (await decisions.decline(r, reason)) onClose();
    };

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("registrations.declineTitle", { user: r.username })}
            icon={<UserX />}
            tone="danger"
            size="md"
            isLoading={busy}
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>
                        {t("common.cancel")}
                    </Button>
                    <Button type="button" variant="destructive" disabled={busy} onClick={() => void submit()}>
                        {t("registrations.decline")}
                    </Button>
                </>
            }
        >
            <div className="space-y-4">
                <p className="text-sm leading-relaxed text-muted-foreground">{t("registrations.declineBody", { days: DECLINED_KEEP_DAYS })}</p>
                <Field
                    label={t("registrations.reasonLabel")}
                    addon={
                        <span className={cn("tabular-nums", count >= NOTE_MAX && "text-warning")}>
                            {t("createUser.optional")} · {count} / {NOTE_MAX}
                        </span>
                    }
                    hint={t("registrations.reasonHint")}
                >
                    <Textarea value={reason} onChange={(e) => setReason(clipNote(e.target.value))} rows={3} autoFocus />
                </Field>
                {errors.general && <Callout tone="danger">{errors.general}</Callout>}
            </div>
        </Modal>
    );
}
