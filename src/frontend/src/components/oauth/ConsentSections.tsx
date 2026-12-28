"use client";

/**
 * OAuth 同意頁的各區塊：登入身分（不是你？換帳號）、重新連接同一個 app 的提示、權限、隧道範圍、送出後的結果。
 * Consent-page blocks: the signed-in account ("Not you?"), the reconnect notice, permissions, tunnel scope
 * and the result after the decision.
 */
import React from "react";
import Link from "next/link";
import { ArrowRight, CircleCheck, CircleX, CornerDownLeft, Search, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Input } from "@/components/ui/input";
import { Chip, Section } from "@/components/ui/section";
import { Segmented } from "@/components/ui/segmented";
import { SCOPE_META, ScopeCode } from "@/components/oauth/ConnectFlow";
import { DANGER_TEXT } from "@/lib/apiTokens";
import { scopeBeyond, whereNote } from "@/lib/scopeWhere";
import type { ConsentInfo, ConsentScope, ConsentTunnel } from "@/hooks/useOAuthConsent";
import { useI18n } from "@/lib/i18n";
import { TUNNEL_SEARCH_FROM, type StartingChoices } from "@/lib/oauthFlow";
import { formatRelativeTime } from "@/lib/relativeTime";
import type { TranslationKey } from "@/locales/en";
import { cn } from "@/lib/utils";

const PERMISSION_LABELS: Record<string, TranslationKey> = {
    owner: "network.permission.owner",
    admin: "network.permission.admin",
    edit: "network.permission.edit",
    view: "network.permission.view",
};

/** 目前登入的帳號 +「不是你？換帳號」。/ The signed-in account plus "Not you? Switch account". */
export function AccountRow({ username, onSwitch, disabled }: { username: string; onSwitch: () => void; disabled?: boolean }) {
    const { t } = useI18n();
    return (
        // 窄螢幕 + 放大字級時按鈕換到下一行，帳號名稱不會被擠到看不見。/ On narrow, enlarged screens the button wraps below.
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-border bg-surface px-3 py-2.5">
            <span className="grid size-9 shrink-0 place-items-center rounded-full bg-foreground text-sm text-background" aria-hidden>
                {username.slice(0, 1).toUpperCase()}
            </span>
            <div className="min-w-[5rem] flex-1">
                <p className="text-xs text-muted-foreground">{t("oauth.signedInAs")}</p>
                <p className="text-sm text-foreground [overflow-wrap:anywhere]">{username}</p>
            </div>
            <div className="ml-auto flex shrink-0 items-center gap-2">
                <span className="hidden text-xs text-muted-foreground sm:inline">{t("oauth.notYou")}</span>
                <Button type="button" variant="outline" size="sm" disabled={disabled} onClick={onSwitch} title={t("oauth.switchAccountHint")}>
                    {t("oauth.switchAccount")}
                </Button>
            </div>
        </div>
    );
}

/** 先前連接過同一個 app：說明 + 「取代舊連線」。/ The app was connected before: notice plus "replace". */
export function ExistingConnection({
    app,
    existing,
    replace,
    onReplace,
    cliHost,
}: {
    app: string;
    existing: NonNullable<ConsentInfo["existing"]>;
    replace: boolean;
    onReplace: (v: boolean) => void;
    /** `telepy` CLI：電腦名稱（說「這台電腦先前的登入」而不是「先前的連線」）。/ The CLI's computer: "earlier sign-in from it". */
    cliHost?: string | null;
}) {
    const { t, locale } = useI18n();
    const latest = existing[0];
    const date = new Date(latest.created_at).toLocaleDateString(locale, { dateStyle: "medium" });
    const used = latest.last_used_at ? formatRelativeTime(latest.last_used_at, locale) : t("oauth.existingNeverUsed");
    const cli = cliHost !== undefined && cliHost !== null;
    const host = cliHost || t("oauth.cli.thisComputer");
    const title = cli ? t("oauth.cli.existingTitle", { host }) : t("oauth.existingTitle", { app });
    const one = cli ? t("oauth.cli.replaceOne") : t("oauth.replaceOne");
    const many = cli ? t("oauth.cli.replaceMany", { count: existing.length }) : t("oauth.replaceMany", { count: existing.length });
    const hint = cli ? (replace ? t("oauth.cli.replaceOnHint") : t("oauth.cli.replaceOffHint")) : replace ? t("oauth.replaceOnHint", { app }) : t("oauth.replaceOffHint");
    return (
        <Callout tone="info" title={title}>
            <p>{existing.length === 1 ? t(cli ? "oauth.cli.existingOne" : "oauth.existingOne", { date, used }) : t(cli ? "oauth.cli.existingMany" : "oauth.existingMany", { count: existing.length, date })}</p>
            <label className="mt-2.5 flex cursor-pointer items-start gap-2.5">
                <input type="checkbox" className="mt-1 accent-primary" checked={replace} onChange={(e) => onReplace(e.target.checked)} />
                <span>
                    <span className="block text-foreground">{existing.length === 1 ? one : many}</span>
                    <span className="block text-xs text-muted-foreground">{hint}</span>
                </span>
            </label>
        </Callout>
    );
}

/** 說明預設展開的上限：超過就收起來，清單一行一項。/ Up to this many scopes the descriptions show; beyond it they fold. */
export const SCOPE_DETAILS_UP_TO = 3;

/**
 * 權限：依「唯讀 / 可以變更」分兩組的緊湊清單，每項一行、可取消；項目多時說明收在「顯示說明」後面，頁面不會被撐長。
 * Permissions as a compact list in two groups (read only / can make changes), one row each, each can be unticked;
 * with many scopes the descriptions fold behind "Show descriptions" so the page stays short.
 */
export function ScopeChoices({
    scopes,
    selected,
    onToggle,
    hint,
    needOne,
    locked = [],
    warnBeyond,
    showWhere = true,
    cli = false,
    copy,
    had = [],
}: {
    scopes: ConsentScope[];
    selected: string[];
    onToggle: (name: string) => void;
    /** 一定會有、不能取消的 scope（通道 token 的「查看通道」：沒有它什麼都做不了）。勾著、不能點。
     *  Scopes that are always granted and can't be unticked (a tunnel token's "see the tunnel": nothing works without it). */
    locked?: readonly string[];
    /** 換掉「app」的說法（API token 對話框用）。/ Replaces the app wording (the API token dialog). */
    hint?: string;
    needOne?: string;
    /** 給了 = 會從裝置再往外連的權限（`scopeBeyond`）勾了就用警告色 + 警告圖示，左邊的圖示也變色；值是滑過看的說明
     *  （通道 token）。每一列標題後面都有「在哪裡發生」的附註（`whereNote`），勾不勾都在，所以勾選不會讓清單變高。
     *  Given = a permission that goes on past the device (`scopeBeyond`) takes the warning tone and icon once ticked, and
     *  so does the row's icon; the value is its tooltip (tunnel tokens). Every row's title is followed by a note saying
     *  where it acts (`whereNote`), ticked or not, so ticking never changes the list's height. */
    warnBeyond?: string;
    /** false = 不寫「在哪裡發生」的附註（token 對話框：旁邊的權限地圖已經畫出來）。/ false = no "where it acts" note (the token dialogs' map draws it). */
    showWhere?: boolean;
    /** 給指令列的登入：有一個附註不一樣（`whereNote`）。/ A sign-in for the command line: one note differs (`whereNote`). */
    cli?: boolean;
    /** 換掉某些 scope 的名稱與說明（通道 token 不屬於人，不能寫「你的通道」）。
     *  Other names and descriptions for some scopes (a tunnel token is nobody's, so "your tunnels" would be wrong). */
    copy?: Readonly<Record<string, { label: TranslationKey; description: TranslationKey }>>;
    /** 現在就有、但每次都要自己勾的（重新登入時）：那一列說它現在有，不勾就沒了。
     *  Held now but ticked by hand each time (signing in again): the row says so, and that it goes when left unticked. */
    had?: readonly string[];
}) {
    const { t } = useI18n();
    const foldable = scopes.length > SCOPE_DETAILS_UP_TO;
    const [details, setDetails] = React.useState(!foldable);
    // 後果特別重的權限：勾之前先問一次，各問各的，答應了才勾上（取消不用問）。/ A permission with heavy consequences asks
    // before it is ticked, in its own words, and is ticked only on a yes (unticking never asks).
    // `scope` 留到下一次問：視窗關掉的那一下字還在。/ `scope` stays until the next question, so the words don't vanish while the dialog closes.
    const [asking, setAsking] = React.useState<{ scope: string; open: boolean }>({ scope: "", open: false });
    const toggle = (name: string, checked: boolean) => {
        if (!checked && DANGER_TEXT[name]) setAsking({ scope: name, open: true });
        else onToggle(name);
    };
    const question = DANGER_TEXT[asking.scope];
    const answered = () => setAsking((a) => ({ ...a, open: false }));
    const groups = [
        { changes: false, items: scopes.filter((s) => !SCOPE_META[s.name]?.changes) },
        { changes: true, items: scopes.filter((s) => SCOPE_META[s.name]?.changes) },
    ].filter((g) => g.items.length > 0);
    const action = foldable ? (
        <button type="button" className="text-xs text-primary hover:underline" aria-expanded={details} onClick={() => setDetails((v) => !v)}>
            {details ? t("oauth.scopeDetailsHide") : t("oauth.scopeDetailsShow")}
        </button>
    ) : undefined;
    return (
        <>
            <Section as="h2" title={t("oauth.permissions")} description={hint ?? t("oauth.permissionsHint")} action={action}>
                <div className="@container overflow-hidden rounded-lg border border-border">
                    {groups.map((g) => {
                        const picked = g.items.filter((s) => selected.includes(s.name)).length;
                        return (
                            <div key={String(g.changes)} className="border-b border-border last:border-b-0">
                                {/* 組標題取代每一列的晶片：唯讀 / 可以變更 + 這組勾了幾項。/ The group header replaces a chip per row. */}
                                <div className="flex items-center justify-between gap-3 border-b border-border bg-surface px-3 py-1.5 text-xs">
                                    <Chip tone={g.changes ? "warning" : "neutral"}>{t(g.changes ? "oauth.scope.canChange" : "oauth.scope.readOnly")}</Chip>
                                    <span className="text-muted-foreground tabular-nums">{t("oauth.scopeGroupCount", { count: picked, total: g.items.length })}</span>
                                </div>
                                <ul className="divide-y divide-border">
                                    {g.items.map((s) => {
                                        const meta = SCOPE_META[s.name];
                                        const Icon = meta?.Icon;
                                        const fixed = locked.includes(s.name);
                                        const checked = fixed || selected.includes(s.name);
                                        const text = copy?.[s.name] ?? meta;
                                        const description = text ? t(text.description) : s.description;
                                        const noteKey = showWhere ? whereNote(s.name, cli) : null;
                                        const beyond = scopeBeyond(s.name) !== null;
                                        const danger = DANGER_TEXT[s.name];
                                        const warn = warnBeyond !== undefined && beyond && checked;
                                        const note = noteKey ? { label: t(noteKey), detail: beyond && warnBeyond ? warnBeyond : undefined } : null;
                                        return (
                                            <li key={s.name}>
                                                <label className={cn("flex gap-3 px-3 py-2", fixed ? "cursor-default" : "cursor-pointer hover:bg-muted/40", details && description ? "items-start" : "items-center")}>
                                                    {/* data-tapi-scope：Tapi 版看到會改東西的權限被勾會提醒。/ The Tapi look warns when a scope that can change things is ticked. */}
                                                    <input
                                                        type="checkbox"
                                                        className={cn("accent-primary", details && description && "mt-1")}
                                                        checked={checked}
                                                        disabled={fixed}
                                                        onChange={() => !fixed && toggle(s.name, checked)}
                                                        data-tapi-scope={meta?.changes ? "changes" : "read"}
                                                    />
                                                    {Icon && (
                                                        <span className="shrink-0" title={note?.detail}>
                                                            <Icon size={16} className={cn(details && description && "mt-0.5", danger && checked ? "text-destructive" : warn ? "text-warning" : checked ? "text-foreground" : "text-muted-foreground")} aria-hidden />
                                                        </span>
                                                    )}
                                                    <span className="min-w-0 flex-1 text-sm">
                                                        {/* 劃掉的只有名稱；附註不劃，放不下就換到下一行。/ Only the name is struck through, never the note, which wraps below when it doesn't fit. */}
                                                        <span className="flex flex-wrap items-baseline gap-x-2">
                                                            <span className={cn(checked ? "text-foreground" : "text-muted-foreground line-through decoration-muted-foreground/50")}>{text ? t(text.label) : s.name}</span>
                                                            {fixed && <span className="text-xs text-muted-foreground">{t("oauth.scopeAlways")}</span>}
                                                            {/* 後果特別重的：勾不勾都標出來。/ Heavy consequences are marked, ticked or not. */}
                                                            {danger && (
                                                                <span className={cn("inline-flex items-center gap-1 text-xs", checked ? "text-destructive" : "text-muted-foreground")} data-testid="scope-danger">
                                                                    <TriangleAlert size={12} className="shrink-0" aria-hidden />
                                                                    {t(danger.note)}
                                                                </span>
                                                            )}
                                                            {/* 在哪裡發生；往裝置以外的帶箭頭。/ Where it acts; past the device gets an arrow. */}
                                                            {note && (
                                                                <span className={cn("inline-flex items-start gap-1 text-xs", warn ? "text-warning" : "text-muted-foreground")} title={note.detail} data-testid="scope-note" data-warn={warn || undefined} data-beyond={beyond || undefined}>
                                                                    {warn ? <TriangleAlert size={12} className="mt-0.5 shrink-0" aria-hidden /> : beyond ? <ArrowRight size={12} className="mt-0.5 shrink-0" aria-hidden /> : null}
                                                                    {note.label}
                                                                </span>
                                                            )}
                                                            {warn && note?.detail && <span className="sr-only">{note.detail}</span>}
                                                            {/* 現在就有的：兩種說法疊在同一格，勾選時清單不會變高。/ Held now: both wordings share one cell, so ticking never changes the list's height. */}
                                                            {had.includes(s.name) && (
                                                                <span className="grid text-xs" data-testid="scope-held">
                                                                    <span className={cn("col-start-1 row-start-1 text-warning", checked && "invisible")}>{t("oauth.scopeHeldGone")}</span>
                                                                    <span className={cn("col-start-1 row-start-1 text-muted-foreground", !checked && "invisible")}>{t("oauth.scopeHeld")}</span>
                                                                </span>
                                                            )}
                                                            {/* 窄的時候代號接在附註後面。/ When narrow the code follows the note. */}
                                                            <ScopeCode scope={s.name} className="@sm:hidden" />
                                                        </span>
                                                        {details && description && <span className="mt-0.5 block text-xs leading-relaxed text-muted-foreground">{description}</span>}
                                                    </span>
                                                    {/* 代號固定在最右邊一欄，名稱換行也不會把它擠到下一行。/ The code keeps its own column on the right, so a wrapping name never pushes it down. */}
                                                    <ScopeCode scope={s.name} className={cn("hidden shrink-0 @sm:inline", details && description && "mt-px")} />
                                                </label>
                                            </li>
                                        );
                                    })}
                                </ul>
                            </div>
                        );
                    })}
                </div>
                {selected.length === 0 && <p className="text-xs text-destructive">{needOne ?? t("oauth.needOneScope")}</p>}
            </Section>
            {/* 第二次確認：說清楚勾了會怎樣，答應了才勾上。/ The second check: what ticking it means, and it is ticked only on a yes. */}
            <ConfirmDialog
                isOpen={asking.open}
                onClose={answered}
                onConfirm={() => {
                    onToggle(asking.scope);
                    answered();
                }}
                title={question ? t(question.title) : ""}
                message={question ? t(question.body) : ""}
                confirmText={question ? t(question.confirm) : undefined}
                isDestructive
            />
        </>
    );
}

/**
 * 隧道範圍：全部（含之後才有的）或只限勾選的；隧道多時有搜尋與「全選 / 清除目前顯示的」。
 * Tunnel scope: all (later ones too) or only the ticked ones; search and select / clear shown for long lists.
 */
export function TunnelChoice({
    all,
    shown,
    mode,
    selected,
    query,
    onMode,
    onToggle,
    onQuery,
    onShown,
    hint,
    emptyText,
    limited = null,
}: {
    /** 換掉「app」的說法。/ Replace the app wording. */
    hint?: string;
    emptyText?: string;
    /** 重新登入時：現在只限幾條通道（還在的、不在的）。/ Signing in again: how many tunnels it is limited to now (left, gone). */
    limited?: StartingChoices["limited"];
    all: ConsentTunnel[];
    shown: ConsentTunnel[];
    mode: "all" | "some";
    selected: number[];
    query: string;
    onMode: (m: "all" | "some") => void;
    onToggle: (id: number) => void;
    onQuery: (q: string) => void;
    onShown: (on: boolean) => void;
}) {
    const { t } = useI18n();
    if (all.length === 0) {
        return (
            <Section as="h2" title={t("oauth.tunnels")}>
                <p className="text-sm text-muted-foreground">{emptyText ?? t("oauth.noTunnels")}</p>
            </Section>
        );
    }
    return (
        <Section as="h2" title={t("oauth.tunnels")} description={hint ?? t("oauth.tunnelsHint")}>
            <Segmented
                fullWidth
                size="sm"
                aria-label={t("oauth.tunnels")}
                value={mode}
                onChange={onMode}
                options={[
                    { value: "all", label: t("oauth.tunnelsAll") },
                    { value: "some", label: t("oauth.tunnelsSome") },
                ]}
            />
            <p className="text-xs leading-relaxed text-muted-foreground">
                {mode === "all" ? t("oauth.tunnelsAllHint", { count: all.length }) : t("oauth.tunnelsSomeHint", { count: selected.length, total: all.length })}
            </p>
            {limited && (
                <p className="text-xs leading-relaxed text-foreground" data-testid="tunnels-held">
                    {limited.left === 0 ? t("oauth.tunnelsHeldGone") : limited.gone > 0 ? t("oauth.tunnelsHeldSomeGone", { count: limited.left, gone: limited.gone }) : t("oauth.tunnelsHeld", { count: limited.left })}
                </p>
            )}
            {mode === "some" && (
                <div className="overflow-hidden rounded-lg border border-border">
                    {all.length >= TUNNEL_SEARCH_FROM && (
                        <div className="relative border-b border-border p-2">
                            <Search size={15} className="pointer-events-none absolute left-4.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                            <Input value={query} onChange={(e) => onQuery(e.target.value)} placeholder={t("oauth.tunnelSearch")} aria-label={t("oauth.tunnelSearch")} className="h-9 pl-8" />
                        </div>
                    )}
                    <div className="flex items-center justify-end gap-3 border-b border-border bg-surface px-3 py-1.5 text-xs">
                        <button type="button" className="text-primary hover:underline disabled:text-muted-foreground disabled:no-underline" disabled={shown.length === 0} onClick={() => onShown(true)}>
                            {query ? t("oauth.selectShown") : t("oauth.selectAll")}
                        </button>
                        <button type="button" className="text-muted-foreground hover:text-foreground disabled:opacity-50" disabled={selected.length === 0} onClick={() => onShown(false)}>
                            {t("oauth.clearSelection")}
                        </button>
                    </div>
                    {shown.length === 0 ? (
                        <p className="px-3 py-3 text-xs text-muted-foreground">{t("oauth.tunnelNoMatch", { query })}</p>
                    ) : (
                        <ul className="divide-y divide-border">
                            {shown.map((tun) => {
                                const perm = tun.permission ? PERMISSION_LABELS[tun.permission] : undefined;
                                return (
                                    <li key={tun.id}>
                                        <label className="flex cursor-pointer items-center gap-3 px-3 py-2 text-sm hover:bg-muted/40">
                                            <input type="checkbox" className="accent-primary" checked={selected.includes(tun.id)} onChange={() => onToggle(tun.id)} />
                                            {/* 名稱換行、不截斷：要選哪條就得看得到全名。/ Names wrap, never cut: you choose by the full name. */}
                                            <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{tun.name}</span>
                                            {tun.permission && <Chip>{perm ? t(perm) : tun.permission}</Chip>}
                                        </label>
                                    </li>
                                );
                            })}
                        </ul>
                    )}
                </div>
            )}
            {mode === "some" && selected.length === 0 && <p className="text-xs text-destructive">{t("oauth.needOneTunnel")}</p>}
        </Section>
    );
}

/**
 * 送出之後：已允許 / 已拒絕。http(s) 的 app 會直接換頁；自訂 scheme（桌面 app）不會，所以這裡要能再開一次、能關分頁。
 * After the decision. http(s) apps navigate away at once; custom-scheme desktop apps do not, hence "open again".
 */
export function DecisionView({ approved, app, onReopen, cli = false }: { approved: boolean; app: string; onReopen: () => void; cli?: boolean }) {
    const { t } = useI18n();
    return (
        <div className="space-y-6" role="status">
            <div className="flex items-start gap-3">
                <span
                    className={cn(
                        "grid size-11 shrink-0 place-items-center rounded-xl border",
                        approved ? "border-success/30 bg-success/10 text-success" : "border-border bg-surface text-muted-foreground"
                    )}
                >
                    {approved ? <CircleCheck size={22} aria-hidden /> : <CircleX size={22} aria-hidden />}
                </span>
                <div className="min-w-0">
                    <h1 className="text-2xl font-semibold tracking-tight text-foreground">{approved ? t("oauth.doneApprovedTitle") : t("oauth.doneDeniedTitle")}</h1>
                    <p className="mt-2 text-sm leading-relaxed text-muted-foreground">
                        {cli ? (approved ? t("oauth.cli.doneApprovedBody") : t("oauth.cli.doneDeniedBody")) : approved ? t("oauth.doneApprovedBody", { app }) : t("oauth.doneDeniedBody", { app })}
                    </p>
                </div>
            </div>
            <Button variant="outline" className="h-11 w-full" onClick={onReopen}>
                <CornerDownLeft size={16} aria-hidden />
                <span className="truncate">{cli ? t("oauth.cli.openAgain") : t("oauth.openAgain", { app })}</span>
            </Button>
            {approved && (
                <p className="text-center text-sm text-muted-foreground">
                    {t("oauth.manageLater")}{" "}
                    {/* CLI 登入在 API 頁，MCP app 在 MCP 頁。/ CLI sign-ins live on the API page, MCP apps on the MCP page. */}
                    <Link href={cli ? "/tunnels/api?tab=cli" : "/tunnels/mcp"} className="text-primary underline-offset-4 hover:underline">
                        {cli ? t("oauth.cli.manage") : t("oauth.manageApps")}
                    </Link>
                </p>
            )}
        </div>
    );
}

/** 載入中的骨架（形狀跟同意頁一樣，換頁不跳）。/ Loading skeleton shaped like the consent page. */
export function ConsentSkeleton() {
    const { t } = useI18n();
    return (
        <div aria-busy="true">
            <span className="sr-only">{t("oauth.loading")}</span>
            <div className="flex items-start gap-3">
                <span className="size-11 shrink-0 animate-pulse rounded-xl bg-muted" />
                <div className="flex-1 space-y-2 pt-1">
                    <span className="block h-6 w-40 animate-pulse rounded-sm bg-muted" />
                    <span className="block h-4 w-56 animate-pulse rounded-sm bg-muted" />
                </div>
            </div>
            <span className="mt-6 block h-14 animate-pulse rounded-lg bg-muted" />
            <div className="mt-8 space-y-2">
                {[0, 1, 2].map((i) => (
                    <span key={i} className="block h-16 animate-pulse rounded-lg bg-muted" />
                ))}
            </div>
        </div>
    );
}
