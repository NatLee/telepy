"use client";

/**
 * 通道頁「存取」分頁裡的通道 token 區塊（只有通道的 owner / ADMIN 看得到）：清單（名稱、祕密開頭、用哪個帳號、誰建立的、
 * scope、最後使用、到期、呼叫摘要）、建立、撤銷、看一把的呼叫紀錄、說明圖。要求確認身分的通道、或功能被關掉時說明為什麼
 * 不能建立（既有的照樣列出、照樣能撤銷）。
 * The tunnel tokens block on a tunnel page's Access tab (owner / ADMIN only): the list (name, secret prefix, the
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
import type { MachineToken } from "@/lib/machineTokens";
import { CredentialList, type CredentialItem } from "./CredentialList";
import { MachineTokenCreateDialog } from "./MachineTokenCreateDialog";
import { MachineTokenInfoDialog } from "./MachineTokenFlow";
import { TokenDetailsDialog } from "./TokenDetails";
import { useMachineTokenItem } from "./machineTokenItem";

export function MachineTokens({ tunnelId, tunnelName }: { tunnelId: number; tunnelName: string }) {
    const { t, locale } = useI18n();
    const { showError, showSuccess } = useToast();
    const item = useMachineTokenItem();
    const { rules, failed, create, revoke, calls, reauthDialog } = useMachineTokens(tunnelId);
    const [creating, setCreating] = useState(false);
    const [createKey, setCreateKey] = useState(0);
    const [info, setInfo] = useState<{ token: MachineToken | null } | null>(null);
    const [detailId, setDetailId] = useState<number | null>(null);
    const [pending, setPending] = useState<MachineToken | null>(null);
    const [shown, setShown] = useState<{ token: MachineToken; calls: MachineCall[] | null; more: boolean } | null>(null);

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
    const items: CredentialItem[] = tokens.map((tok) =>
        item(tok, {
            slots: rules?.scopes ?? [],
            where: tok.account ? t("machineTokens.as", { account: tok.account }) : "—",
            onOpen: () => setInfo({ token: tok }),
            openLabel: t("tokens.showPath", { name: tok.name }),
            onInfo: () => setDetailId(tok.id),
            onCalls: () => void showCalls(tok),
            onRevoke: () => setPending(tok),
        })
    );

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
            <TokenDetailsDialog item={items.find((i) => i.id === detailId) ?? null} token={tokens.find((x) => x.id === detailId) ?? null} tunnelsLabel={t("machineTokens.colAccount")} onClose={() => setDetailId(null)} />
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
                                    {/* 路徑至少留 14rem，放不下時時間折到下一行（手機上 flex-1 會被不換行的時間擠成一字一行）。
                                        The route keeps at least 14rem and the time wraps below it (with a bare flex-1 the unbreakable time squeezed it to one character a line on phones). */}
                                    <code className="min-w-0 flex-[1_1_14rem] font-mono text-[0.8125rem] text-foreground [overflow-wrap:anywhere]">
                                        {c.method} {c.route}
                                    </code>
                                    <span className="min-w-0 text-xs text-muted-foreground [overflow-wrap:anywhere]">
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
