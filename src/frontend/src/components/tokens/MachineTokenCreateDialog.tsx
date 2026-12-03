"use client";

/**
 * 建立機器 token：名稱、裝置上的帳號（只能用這一個；帳號多時 `AccountPicker` 可搜尋、可換頁）、scope（「查看通道」一定有、
 * 不能取消；沒有「管理通道」；勾了會走出裝置的 scope 會提醒）、
 * 到期（跟個人 token 同一個欄位，規則來自這條通道的 `limits`）。建立後換成「現在就複製」的畫面：祕密只顯示這一次，
 * 下面是外部系統的三種用法（telepy 的環境變數、curl、MCP 設定）。帳號有第二因素時送出前會先確認是你（hook 處理）。
 * Create a machine token: name, the account on the device (the only one it may use), scopes (never "Manage tunnels";
 * ticking one that reaches past the device warns), expiry (the personal token's field, with this tunnel's `limits`).
 * Afterwards the one-time secret view with three ways for the external system to use it. The hook asks to confirm
 * it's you when the account has a factor.
 */
import React, { useState } from "react";
import { Server, TriangleAlert } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { CodeBlock } from "@/components/ui/CodeBlock";
import { CopyButton } from "@/components/ui/CopyButton";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Section } from "@/components/ui/section";
import { ScopeChoices } from "@/components/oauth/ConsentSections";
import type { MachineCreateResult, NewMachineTokenBody } from "@/hooks/useMachineTokens";
import { useI18n } from "@/lib/i18n";
import { BEYOND_DEVICE_SCOPES, MACHINE_DEFAULT_SCOPES, MACHINE_REQUIRED_SCOPES, firstAccount, machineExamples, toggleMachineScope, type MachineTokenRules } from "@/lib/machineTokens";
import { AccountPicker } from "./AccountPicker";
import { TokenExpiryField } from "./TokenExpiryField";

export function MachineTokenCreateDialog({
    isOpen,
    onClose,
    onCreate,
    rules,
    tunnelName,
}: {
    isOpen: boolean;
    onClose: () => void;
    onCreate: (body: NewMachineTokenBody) => Promise<MachineCreateResult>;
    rules: MachineTokenRules;
    tunnelName: string;
}) {
    const { t } = useI18n();
    const [name, setName] = useState("");
    const [account, setAccount] = useState(() => firstAccount(rules.accounts, rules.default_account));
    const [scopes, setScopes] = useState<string[]>(() => MACHINE_DEFAULT_SCOPES.filter((s) => rules.scopes.includes(s)));
    const [expiresAt, setExpiresAt] = useState<string | undefined>(undefined);
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [message, setMessage] = useState<string | null>(null);
    const [busy, setBusy] = useState(false);
    const [created, setCreated] = useState<{ name: string; secret: string; scopes: string[] } | null>(null);

    const valid = name.trim() !== "" && account !== "" && scopes.length > 0 && expiresAt !== undefined;

    const submit = async () => {
        if (!valid || !expiresAt) return;
        setBusy(true);
        setMessage(null);
        const r = await onCreate({ name: name.trim(), scopes, account, expires_at: expiresAt });
        setBusy(false);
        if (r.ok) {
            setCreated({ name: r.token.name, secret: r.secret, scopes: r.token.scopes });
        } else if (!("cancelled" in r)) {
            setErrors(r.errors);
            setMessage(Object.keys(r.errors).length === 0 ? r.message ?? t("tokens.createFailed") : null);
        }
    };

    if (created) {
        const ex = machineExamples(typeof window === "undefined" ? "" : window.location.origin, created.secret, tunnelName, created.scopes);
        return (
            <Modal isOpen={isOpen} onClose={onClose} title={t("machineTokens.secretTitle")} description={created.name} icon={<Server />} size="2xl" footer={<Button onClick={onClose}>{t("tokens.done")}</Button>}>
                <div className="min-w-0 space-y-5">
                    <Callout tone="warning" icon={<TriangleAlert />}>
                        {t("machineTokens.secretWarning")}
                    </Callout>
                    <div className="flex items-center gap-2 rounded-lg border border-border bg-surface px-3 py-2">
                        <code className="min-w-0 flex-1 break-all font-mono text-sm text-foreground" data-testid="machine-token-secret">
                            {created.secret}
                        </code>
                        <CopyButton value={created.secret} />
                    </div>
                    <Section as="h3" title={t("machineTokens.useCli")}>
                        <CodeBlock language="bash" value={ex.cli} />
                    </Section>
                    <Section as="h3" title={t("tokens.useCurl")}>
                        <CodeBlock language="bash" value={ex.curl} />
                    </Section>
                    <Section as="h3" title={t("tokens.useMcp")}>
                        <CodeBlock language="json" value={ex.mcp} />
                    </Section>
                </div>
            </Modal>
        );
    }

    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("machineTokens.createTitle")}
            description={t("machineTokens.createDescription", { tunnel: tunnelName })}
            icon={<Server />}
            size="2xl"
            footer={
                <>
                    <Button variant="outline" onClick={onClose}>
                        {t("common.cancel")}
                    </Button>
                    <Button onClick={submit} disabled={!valid || busy}>
                        {busy ? t("tokens.creating") : t("machineTokens.create")}
                    </Button>
                </>
            }
        >
            <div className="min-w-0 space-y-6">
                {message && <Callout tone="danger">{message}</Callout>}
                <Field label={t("tokens.name")} hint={t("machineTokens.nameHint")} error={errors.name} required>
                    <Input value={name} maxLength={100} onChange={(e) => setName(e.target.value)} placeholder={t("machineTokens.namePlaceholder")} autoFocus />
                </Field>
                <Field label={t("machineTokens.account")} hint={t("machineTokens.accountHint")} error={errors.account} required>
                    <AccountPicker accounts={rules.accounts} value={account} onChange={setAccount} label={t("machineTokens.account")} />
                </Field>
                <ScopeChoices
                    scopes={rules.scopes.map((s) => ({ name: s, description: "" }))}
                    selected={scopes}
                    onToggle={(s) => setScopes((prev) => toggleMachineScope(rules.scopes, prev, s))}
                    locked={MACHINE_REQUIRED_SCOPES}
                    hint={t("machineTokens.scopesHint")}
                    needOne={t("tokens.needOneScope")}
                    // 會走出裝置的 scope：勾了就在那一列標出來（說明在提示裡），對話框不會因此長高。
                    // A scope that reaches past the device is marked on its own row when ticked; the dialog doesn't grow.
                    rowWarning={(s, checked) => (checked && BEYOND_DEVICE_SCOPES.includes(s) ? { label: t("machineTokens.beyondShort"), detail: t("machineTokens.beyond") } : null)}
                />
                {errors.scopes && <p className="text-xs text-destructive">{errors.scopes}</p>}
                <TokenExpiryField limits={rules.limits} onChange={setExpiresAt} error={errors.expires_at} />
            </div>
        </Modal>
    );
}
