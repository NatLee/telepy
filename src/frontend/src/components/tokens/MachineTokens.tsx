"use client";

/**
 * 通道頁「存取」分頁裡的機器 token 區塊（只有通道的 owner / ADMIN 看得到）：清單（名稱、祕密開頭、用哪個帳號、誰建立的、
 * scope、最後使用、到期、呼叫摘要）、建立、撤銷、看一把的呼叫紀錄、說明圖。要求確認身分的通道、或功能被關掉時說明為什麼
 * 不能建立（既有的照樣列出、照樣能撤銷）。
 * The machine tokens block on a tunnel page's Access tab (owner / ADMIN only): the list (name, secret prefix, the
 * account it uses, who made it, scopes, last use, expiry, call summary), create, revoke, one token's calls, and the
 * explainer. A step-up tunnel or a turned-off feature says why nothing can be created (existing ones stay listed and
 * revocable).
 */
import { LoadFailed } from "@/components/ui/tapi-note";
import React, { useState } from "react";
import { Info, Plus, Server } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Modal } from "@/components/ui/Modal";
import { Section } from "@/components/ui/section";
import { useToast } from "@/components/ui/Toast";
import { useMachineTokens, type MachineCall } from "@/hooks/useMachineTokens";
import { useI18n } from "@/lib/i18n";
import { tokenState, type TokenState } from "@/lib/apiTokens";
import type { MachineToken } from "@/lib/machineTokens";
import type { TranslationKey } from "@/locales/en";
import { CredentialList, type CredentialItem } from "./CredentialList";
import { MachineTokenCreateDialog } from "./MachineTokenCreateDialog";
import { MachineTokenInfoDialog } from "./MachineTokenFlow";

const STATE: Record<TokenState, { key: TranslationKey; tone: "success" | "warning" | "muted" }> = {
    active: { key: "tokens.state.active", tone: "success" },
    soon: { key: "tokens.state.soon", tone: "warning" },
    expired: { key: "tokens.state.expired", tone: "muted" },
    revoked: { key: "tokens.state.revoked", tone: "muted" },
};

export function MachineTokens({ tunnelId, tunnelName }: { tunnelId: number; tunnelName: string }) {
    const { t, locale } = useI18n();
    const { showError, showSuccess } = useToast();
    const { rules, failed, create, revoke, calls, reauthDialog } = useMachineTokens(tunnelId);
    const [creating, setCreating] = useState(false);
    const [createKey, setCreateKey] = useState(0);
    const [info, setInfo] = useState<{ token: MachineToken | null } | null>(null);
    const [pending, setPending] = useState<MachineToken | null>(null);
    const [shown, setShown] = useState<{ token: MachineToken; calls: MachineCall[] | null; more: boolean } | null>(null);

    const day = (iso: string) => {
        const d = new Date(iso);
        return Number.isNaN(d.getTime()) ? iso : new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(d);
    };
    const when = (iso: string | null) => {
        if (!iso) return "";
        const d = new Date(iso);
        return Number.isNaN(d.getTime()) ? iso : new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" }).format(d);
    };

    const doRevoke = async (tok: MachineToken) => {
        setPending(null);
        if (await revoke(tok)) showSuccess(t("tokens.revoked", { name: tok.name }));
        else showError(t("tokens.revokeFailed"));
    };
    const showCalls = async (tok: MachineToken) => {
        setShown({ token: tok, calls: null, more: false });
        const r = await calls(tok);
        setShown((cur) => (cur && cur.token.id === tok.id ? { token: tok, calls: r?.calls ?? [], more: r?.has_more ?? false } : cur));
    };

    const tokens = rules?.tokens ?? [];
    const items: CredentialItem[] = tokens.map((tok) => {
        const state = tokenState(tok);
        const live = state === "active" || state === "soon";
        return {
            id: tok.id,
            icon: <Server />,
            name: tok.name,
            onOpen: () => setInfo({ token: tok }),
            openLabel: t("tokens.showPath", { name: tok.name }),
            prefix: `${tok.prefix}…`,
            prefixTitle: t("tokens.list.prefixTitle"),
            status: { text: t(STATE[state].key), tone: STATE[state].tone },
            notes: [
                ...(tok.sessions > 0 ? [{ text: t("tokens.sessions", { count: tok.sessions }), tone: "primary" as const }] : []),
                ...(live && tok.account_missing ? [{ text: t("machineTokens.accountMissing", { account: tok.account ?? "" }), tone: "warning" as const }] : []),
                ...(live && tok.unused_too_long ? [{ text: t("tokens.unusedFor", { days: tok.idle_days ?? 0 }), title: t("tokens.unusedForTitle", { days: tok.idle_days ?? 0 }), tone: "warning" as const }] : []),
            ],
            dim: !live,
            scopes: tok.scopes,
            slots: rules?.scopes ?? [],
            tunnels: tok.account ? t("machineTokens.as", { account: tok.account }) : "—",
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
            onCalls: () => void showCalls(tok),
            onRemove: live ? () => setPending(tok) : undefined,
            removeLabel: t("tokens.revoke"),
        };
    });

    const blocked = rules === null ? null : rules.step_up ? t("machineTokens.stepUp") : !rules.can_create ? t("machineTokens.featureOff") : rules.accounts.length === 0 ? t("machineTokens.noAccounts") : null;

    return (
        <Section
            icon={<Server />}
            title={t("machineTokens.title")}
            description={t("machineTokens.description")}
            action={
                <div className="flex flex-wrap items-center gap-1.5">
                    <Button type="button" variant="ghost" size="sm" onClick={() => setInfo({ token: null })}>
                        <Info />
                        {t("tokens.howItWorks")}
                    </Button>
                    {rules !== null && blocked === null && (
                        <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            onClick={() => {
                                setCreateKey((k) => k + 1);
                                setCreating(true);
                            }}
                            data-testid="machine-token-new"
                        >
                            <Plus />
                            {t("machineTokens.new")}
                        </Button>
                    )}
                </div>
            }
        >
            {failed && <LoadFailed>{t("tokens.loadFailed")}</LoadFailed>}
            {blocked && <p className="text-sm text-muted-foreground">{blocked}</p>}
            {rules === null ? (
                !failed && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>
            ) : tokens.length === 0 ? (
                !blocked && <p className="text-sm text-muted-foreground">{t("machineTokens.empty")}</p>
            ) : (
                <CredentialList items={items} view="list" nameHeader={t("machineTokens.colToken")} tunnelsHeader={t("machineTokens.colAccount")} />
            )}
            {rules !== null && <MachineTokenCreateDialog key={createKey} isOpen={creating} onClose={() => setCreating(false)} onCreate={create} rules={rules} tunnelName={tunnelName} />}
            <MachineTokenInfoDialog isOpen={info !== null} onClose={() => setInfo(null)} token={info?.token} tunnelName={tunnelName} maxDays={rules?.limits.max_days} unusedDays={rules?.limits.unused_days} />
            <ConfirmDialog
                isOpen={pending !== null}
                onClose={() => setPending(null)}
                onConfirm={() => pending && doRevoke(pending)}
                title={t("tokens.revoke")}
                message={t("machineTokens.revokeConfirm", { name: pending?.name ?? "" })}
                confirmText={t("tokens.revoke")}
                isDestructive
            />
            <Modal
                isOpen={shown !== null}
                onClose={() => setShown(null)}
                title={t("machineTokens.callsTitle", { name: shown?.token.name ?? "" })}
                description={t("machineTokens.callsDescription")}
                size="2xl"
                footer={
                    <Button type="button" variant="outline" onClick={() => setShown(null)}>
                        {t("common.close")}
                    </Button>
                }
            >
                {shown?.calls === null ? (
                    <p className="text-sm text-muted-foreground">{t("common.loading")}</p>
                ) : shown && shown.calls.length === 0 ? (
                    <p className="text-sm text-muted-foreground">{t("machineTokens.callsEmpty")}</p>
                ) : (
                    <div className="min-w-0 space-y-2">
                        <ul className="divide-y divide-border rounded-lg border border-border" data-testid="machine-token-calls">
                            {(shown?.calls ?? []).map((c) => (
                                <li key={c.id} className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 px-3 py-2 text-sm">
                                    <span className={c.status >= 400 ? "text-destructive" : "text-success"}>{c.status}</span>
                                    <code className="min-w-0 flex-1 break-all font-mono text-[0.8125rem] text-foreground">
                                        {c.method} {c.route}
                                    </code>
                                    <span className="text-xs text-muted-foreground">
                                        {when(c.at)}
                                        {c.ip ? ` · ${c.ip}` : ""}
                                    </span>
                                </li>
                            ))}
                        </ul>
                        {shown?.more && <p className="text-xs text-muted-foreground">{t("machineTokens.callsMore")}</p>}
                    </div>
                )}
            </Modal>
            {reauthDialog}
        </Section>
    );
}
