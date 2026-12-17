"use client";

/**
 * 把一把通道 token 整理成 `CredentialList` 的一列（狀態、提醒、到期、誰建立的）。通道頁的「通道 token」區塊與 API 頁的
 * 「通道 token」分頁共用，兩邊只差「帳號」那一欄寫什麼、點名稱做什麼。
 * Turns one tunnel token into a `CredentialList` row (state, notes, expiry, who made it). Shared by the tunnel page's
 * block and the API page's Tunnel tokens tab; they differ only in the account column's text and what the name opens.
 */
import React from "react";
import { Server } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { proxyUsable, tokenRefusal, tokenState, type TokenState } from "@/lib/apiTokens";
import type { MachineToken } from "@/lib/machineTokens";
import type { TranslationKey } from "@/locales/en";
import type { CredentialItem } from "./CredentialList";
import { useProxyReachNote } from "./ProxyReach";

const STATE: Record<TokenState, { key: TranslationKey; tone: "success" | "warning" | "muted" }> = {
    active: { key: "tokens.state.active", tone: "success" },
    soon: { key: "tokens.state.soon", tone: "warning" },
    expired: { key: "tokens.state.expired", tone: "muted" },
    revoked: { key: "tokens.state.revoked", tone: "muted" },
};

export interface MachineItemOptions {
    slots: readonly string[];
    /** 「帳號」那一欄。/ The account column's text. */
    where: string;
    onOpen?: () => void;
    openLabel?: string;
    onInfo: () => void;
    onCalls: () => void;
    /** 還有效才會用到。/ Used only while the token is live. */
    onRevoke: () => void;
}

export function useMachineTokenItem() {
    const { t, locale } = useI18n();
    const proxyNote = useProxyReachNote();
    const day = (iso: string) => {
        const d = new Date(iso);
        return Number.isNaN(d.getTime()) ? iso : new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(d);
    };
    return (tok: MachineToken, o: MachineItemOptions): CredentialItem => {
        const state = tokenState(tok);
        const live = state === "active" || state === "soon";
        const refusal = tokenRefusal(tok);
        return {
            id: tok.id,
            icon: <Server />,
            name: tok.name,
            onOpen: o.onOpen,
            openLabel: o.openLabel,
            prefix: `${tok.prefix}…`,
            prefixTitle: t("tokens.list.prefixTitle"),
            status: { text: t(STATE[state].key), tone: STATE[state].tone },
            notes: [
                ...(tok.sessions > 0 ? [{ text: t("tokens.sessions", { count: tok.sessions }), tone: "primary" as const }] : []),
                // 代理連得到哪裡：有清單就說到哪，沒清單（哪裡都行）用警示色。/ Where the proxy reaches: the list, or a warning when there is none.
                ...proxyNote(tok, proxyUsable(tok)),
                // 還有效卻被拒絕：通道要求先確認身分，或綁的帳號被拿掉了。/ Live but refused: the tunnel asks to confirm first, or its account is gone.
                ...(live && refusal === "step_up" ? [{ text: t("machineTokens.stepUpRefused"), title: t("machineTokens.stepUpRefusedTitle"), tone: "warning" as const }] : []),
                ...(live && refusal === "account_missing" ? [{ text: t("machineTokens.accountMissing", { account: tok.account ?? "" }), tone: "warning" as const }] : []),
                ...(live && tok.unused_too_long ? [{ text: t("tokens.unusedFor", { days: tok.idle_days ?? 0 }), title: t("tokens.unusedForTitle", { days: tok.idle_days ?? 0 }), tone: "warning" as const }] : []),
            ],
            dim: !live,
            scopes: tok.scopes,
            slots: o.slots,
            tunnels: o.where,
            lastUsedAt: tok.last_used_at,
            lastUsedIp: tok.last_used_ip,
            neverUsed: t("tokens.neverUsed"),
            expiry:
                state === "revoked" && tok.revoked_at
                    ? { text: t("tokens.revokedAt", { date: day(tok.revoked_at) }), tone: "muted" }
                    : tok.expires_at === null
                      ? { text: t("tokens.neverExpires"), tone: "warning" }
                      : state === "expired"
                        ? { text: t("tokens.expired", { date: day(tok.expires_at) }), tone: "muted" }
                        : { text: t("tokens.expires", { date: day(tok.expires_at) }), tone: state === "soon" ? "warning" : undefined },
            extra: tok.created_by ? t("machineTokens.by", { user: tok.created_by.username }) : undefined,
            calls: tok.calls,
            onInfo: o.onInfo,
            onCalls: o.onCalls,
            onRemove: live ? o.onRevoke : undefined,
            removeLabel: t("tokens.revoke"),
        };
    };
}
