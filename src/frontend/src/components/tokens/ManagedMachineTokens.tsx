"use client";

/**
 * API 頁的「通道 token」分頁：我管理的每一條通道上的通道 token 列在同一張清單（哪條通道、用哪個帳號、scope、最後使用、
 * 到期、呼叫摘要）。點名稱到那條通道的存取分頁（新增也在那裡）；呼叫紀錄 = 這一頁的「活動」只看那一把；撤銷要確認。
 * The API page's Tunnel tokens tab: the tunnel tokens on every tunnel I manage in one list (which tunnel, as which
 * account, scopes, last use, expiry, call summary). The name goes to that tunnel's Access tab (new ones are made
 * there); "calls" is this page's Activity narrowed to that token; revoking asks first.
 */
import React, { useState } from "react";
import { useRouter } from "next/navigation";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { LoadFailed } from "@/components/ui/tapi-note";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import type { MachineToken } from "@/lib/machineTokens";
import { CredentialList } from "./CredentialList";
import { TokenDetailsDialog } from "./TokenDetails";
import { useMachineTokenItem } from "./machineTokenItem";

export function ManagedMachineTokens({
    tokens,
    scopes,
    failed,
    revoke,
    onShowCalls,
}: {
    tokens: MachineToken[] | null;
    scopes: readonly string[];
    failed: boolean;
    revoke: (t: MachineToken) => Promise<boolean>;
    onShowCalls: (t: MachineToken) => void;
}) {
    const { t } = useI18n();
    const router = useRouter();
    const { showError, showSuccess } = useToast();
    const item = useMachineTokenItem();
    const [pending, setPending] = useState<MachineToken | null>(null);
    const [detailId, setDetailId] = useState<number | null>(null);

    const doRevoke = async (tok: MachineToken) => {
        setPending(null);
        if (await revoke(tok)) showSuccess(t("tokens.revoked", { name: tok.name }));
        else showError(t("tokens.revokeFailed"));
    };

    const items = (tokens ?? []).map((tok) => {
        const tunnel = tok.tunnel?.name ?? "—";
        return item(tok, {
            slots: scopes,
            where: tok.account ? `${tunnel} · ${t("machineTokens.as", { account: tok.account })}` : tunnel,
            onOpen: tok.tunnel ? () => router.push(`/tunnels/${tok.tunnel!.id}?tab=access`) : undefined,
            openLabel: t("apiPage.machines.open", { tunnel }),
            onInfo: () => setDetailId(tok.id),
            onCalls: () => onShowCalls(tok),
            onRevoke: () => setPending(tok),
        });
    });

    return (
        <div className="space-y-3" data-testid="managed-machine-tokens">
            {failed && <LoadFailed>{t("tokens.loadFailed")}</LoadFailed>}
            {tokens === null ? (
                !failed && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>
            ) : tokens.length === 0 ? (
                <p className="rounded-xl border border-border bg-card px-6 py-10 text-center text-sm text-muted-foreground">{t("apiPage.machines.empty")}</p>
            ) : (
                <CredentialList items={items} view="list" nameHeader={t("machineTokens.colToken")} tunnelsHeader={t("apiPage.machines.colWhere")} />
            )}
            <TokenDetailsDialog item={items.find((i) => i.id === detailId) ?? null} token={(tokens ?? []).find((x) => x.id === detailId) ?? null} tunnelsLabel={t("apiPage.machines.colWhere")} onClose={() => setDetailId(null)} />
            <ConfirmDialog
                isOpen={pending !== null}
                onClose={() => setPending(null)}
                onConfirm={() => pending && doRevoke(pending)}
                title={t("tokens.revoke")}
                message={t("machineTokens.revokeConfirm", { name: pending?.name ?? "" })}
                confirmText={t("tokens.revoke")}
                isDestructive
            />
        </div>
    );
}
