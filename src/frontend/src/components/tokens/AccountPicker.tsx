"use client";

/**
 * 選「裝置上的帳號」（單選）。帳號少（≤ 4）= 一排分段鈕。多的時候不把整張清單攤在表單裡（對話框會太高）：
 * 選好之後收成一行「帳號 + 更換」；還沒選、或按「更換」才展開搜尋框 + 單選清單 + 換頁（每頁 5 筆起），選了就收回去。
 * 搜尋是純函式 `filterAccounts`（有測試）；每頁筆數記在這個瀏覽器。
 * Pick the account on the device (one). Few accounts (≤ 4) = a row of segments. With many, the whole list does not sit
 * in the form (the dialog gets too tall): once picked it folds to one line, "account + Change"; only with nothing
 * picked, or after Change, do the search box, the radio list and its pages (5 a page to start) open, and picking
 * folds them again. The search is the pure `filterAccounts` (tested); the page size is remembered in this browser.
 */
import { NoMatch } from "@/components/ui/tapi-note";
import React, { useState } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Pagination } from "@/components/ui/pagination";
import { PageHold } from "@/components/ui/page-hold";
import { Segmented } from "@/components/ui/segmented";
import { usePagination } from "@/hooks/usePagination";
import { useI18n } from "@/lib/i18n";
import { ACCOUNT_SEGMENTS_UP_TO, filterAccounts } from "@/lib/machineTokens";
import { cn } from "@/lib/utils";

const PAGE_SIZES = [5, 10, 20];

export function AccountPicker({ accounts, value, onChange, label }: { accounts: string[]; value: string; onChange: (account: string) => void; label: string }) {
    const { t } = useI18n();
    const [query, setQuery] = useState("");
    // 還沒選 = 展開；選了就收起來。/ Open while nothing is picked; picking folds it.
    const [open, setOpen] = useState(value === "");
    const found = filterAccounts(accounts, query);
    const pager = usePagination(found.length, { storageKey: "telepy.machineAccountsPageSize", resetKey: query, sizes: PAGE_SIZES });
    if (accounts.length <= ACCOUNT_SEGMENTS_UP_TO) {
        return (
            <div className="@container">
                <Segmented fullWidth size="sm" aria-label={label} value={value} onChange={onChange} options={accounts.map((a) => ({ value: a, label: a }))} className="font-mono" />
            </div>
        );
    }
    const shown = found.slice(pager.from - 1, pager.to);
    const pick = (a: string) => {
        onChange(a);
        setOpen(false);
        setQuery("");
    };
    if (!open && value) {
        return (
            <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-surface px-3 py-2" data-testid="account-picker">
                <code className="min-w-0 break-all font-mono text-sm text-foreground" data-testid="account-picked">
                    {value}
                </code>
                <Button type="button" variant="outline" size="sm" onClick={() => setOpen(true)} data-testid="account-change">
                    {t("machineTokens.accountChange")}
                </Button>
            </div>
        );
    }
    return (
        <div className="min-w-0 space-y-2" data-testid="account-picker">
            <div className="relative">
                <Search size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                <Input
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder={t("machineTokens.accountSearch", { count: accounts.length })}
                    aria-label={t("machineTokens.accountSearch", { count: accounts.length })}
                    className="pl-8"
                    data-testid="account-search"
                />
            </div>
            {found.length === 0 ? (
                <NoMatch className="rounded-lg border border-dashed border-border px-3 py-3">{t("machineTokens.accountNoMatch", { query: query.trim() })}</NoMatch>
            ) : (
                <PageHold pager={pager} resetKey={query} className="overflow-hidden rounded-lg border border-border">
                <ul role="radiogroup" aria-label={label} className="divide-y divide-border">
                    {shown.map((a) => (
                        <li key={a}>
                            <label className={cn("flex cursor-pointer items-center gap-3 px-3 py-1.5 hover:bg-muted/40", a === value && "bg-muted/40")}>
                                <input type="radio" name="machine-token-account" className="accent-primary" checked={a === value} onChange={() => pick(a)} onClick={() => a === value && pick(a)} />
                                <span className={cn("min-w-0 break-all font-mono text-sm", a === value ? "text-foreground" : "text-muted-foreground")}>{a}</span>
                            </label>
                        </li>
                    ))}
                </ul>
                </PageHold>
            )}
            <Pagination pager={pager} compact />
        </div>
    );
}
