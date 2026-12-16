"use client";

/**
 * 一把 token 的詳細資訊對話框：清單每一列的 ⓘ 打開它。清單那一列只放得下摘要（權限是一排圖示、代理目的地是一項或一個
 * 數字），這裡把同一把 token 完整列出來：祕密開頭與狀態、通道 / 帳號、每一項權限與它的代號、代理連得到的每一個目的地、
 * 最後使用（時間與來源 IP）、到期、建立。目的地再多也只是這裡多幾行，清單不會被撐開。個人 token 與通道 token 共用：
 * 內容來自那一列的 `CredentialItem`（同一份文字，不會兩邊說法不同）加上 token 本身（目的地、建立時間）。
 * A token's details dialog, opened by the ⓘ on every list row. A row only has room for a summary (scopes as an icon
 * strip, proxy destinations as one entry or a count); this spells the same token out: secret prefix and state, tunnel
 * / account, every scope with its code, every destination its proxy reaches, last use (time and source IP), expiry,
 * creation. However many destinations there are, they are lines here and never widen the list. Shared by personal and
 * tunnel tokens: the content is the row's `CredentialItem` (the same words as the list) plus the token itself.
 */
import React from "react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Property, PropertyList } from "@/components/ui/section";
import { SCOPE_META, ScopeCode } from "@/components/oauth/ConnectFlow";
import { useI18n } from "@/lib/i18n";
import { formatRelativeTime } from "@/lib/relativeTime";
import { cn } from "@/lib/utils";
import { proxyReach, proxyUsable, type ApiToken } from "@/lib/apiTokens";
import type { CredentialItem } from "./CredentialList";
import { ProxyReachBlock } from "./ProxyReach";

const DOT = { success: "bg-success", warning: "bg-warning", muted: "bg-muted-foreground/50" } as const;
const NOTE = { primary: "text-primary", warning: "text-warning", muted: "text-muted-foreground" } as const;
const TONE = { warning: "text-warning", danger: "text-destructive", muted: "text-muted-foreground" } as const;

function Details({ item, token, tunnelsLabel }: { item: CredentialItem; token: ApiToken; tunnelsLabel: string }) {
    const { t, locale } = useI18n();
    const when = (iso: string) => {
        const d = new Date(iso);
        return Number.isNaN(d.getTime()) ? iso : d.toLocaleString(locale);
    };
    // 順序跟清單的圖示排一樣。/ In the icon strip's order.
    const held = [...item.slots.filter((s) => item.scopes.includes(s)), ...item.scopes.filter((s) => !item.slots.includes(s))];
    return (
        <PropertyList data-testid="token-details">
            <Property label={t("tokens.details.prefix")}>
                <span className="font-mono" title={item.prefixTitle}>
                    {item.prefix}
                </span>
            </Property>
            {item.status && (
                <Property label={t("tokens.details.state")}>
                    <span className={cn("inline-flex items-center gap-1.5", item.status.tone === "warning" && "text-warning")}>
                        <span className={cn("size-1.5 shrink-0 rounded-full", DOT[item.status.tone])} aria-hidden />
                        {item.status.text}
                    </span>
                    {/* 清單上的提醒（開著的 session、帳號被移除、太久沒用）；代理的在下面有完整的一段。
                        The row's notes (open sessions, account removed, long unused); the proxy has its own block below. */}
                    {(item.notes ?? [])
                        .filter((n) => !n.row)
                        .map((n, i) => (
                            <span key={i} className={cn("block", NOTE[n.tone])} data-testid="token-details-note">
                                {n.title ?? n.text}
                            </span>
                        ))}
                </Property>
            )}
            <Property label={tunnelsLabel}>
                <span className="[overflow-wrap:anywhere]">{item.tunnels}</span>
            </Property>
            <Property label={t("tokens.list.colScopes")}>
                {held.length === 0 ? (
                    "—"
                ) : (
                    <ul className="space-y-1">
                        {held.map((s) => (
                            <li key={s} className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                                <span>{SCOPE_META[s] ? t(SCOPE_META[s].label) : s}</span>
                                {SCOPE_META[s] && <ScopeCode scope={s} className="text-[0.75rem]" />}
                            </li>
                        ))}
                    </ul>
                )}
            </Property>
            {proxyReach(token.scopes, token.proxy_destinations) && (
                <Property label={t("tokens.dest.title")}>
                    <ProxyReachBlock token={token} live={proxyUsable(token)} bare />
                </Property>
            )}
            <Property label={t("tokens.list.colUsed")}>
                {item.lastUsedAt ? (
                    <span className="[overflow-wrap:anywhere]">
                        {when(item.lastUsedAt)}
                        <span className="text-muted-foreground"> · {formatRelativeTime(item.lastUsedAt, locale)}</span>
                        {item.lastUsedIp && <span className="block font-mono text-[0.8125rem] text-muted-foreground">{item.lastUsedIp}</span>}
                    </span>
                ) : (
                    <span className="text-muted-foreground">{item.neverUsed}</span>
                )}
            </Property>
            {item.expiry && (
                <Property label={t("tokens.list.colEnds")}>
                    <span className={item.expiry.tone ? TONE[item.expiry.tone] : undefined}>{item.expiry.text}</span>
                </Property>
            )}
            <Property label={t("tokens.details.created")}>
                {when(token.created_at)}
                {item.extra && <span className="block text-muted-foreground">{item.extra}</span>}
            </Property>
        </PropertyList>
    );
}

/** `item` / `token` 是 null 就關著。/ Closed while `item` / `token` is null. */
export function TokenDetailsDialog({ item, token, tunnelsLabel, onClose }: { item: CredentialItem | null; token: ApiToken | null; tunnelsLabel: string; onClose: () => void }) {
    const { t } = useI18n();
    const open = item !== null && token !== null;
    return (
        <Modal
            isOpen={open}
            onClose={onClose}
            title={item?.name ?? ""}
            description={t("tokens.details.description")}
            size="xl"
            footer={
                <Button type="button" variant="outline" onClick={onClose}>
                    {t("common.close")}
                </Button>
            }
        >
            {open && <Details item={item} token={token} tunnelsLabel={tunnelsLabel} />}
        </Modal>
    );
}
