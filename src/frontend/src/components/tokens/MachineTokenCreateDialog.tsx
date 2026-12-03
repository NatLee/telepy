"use client";

/**
 * 建立通道 token：名稱、裝置上的帳號（只能用這一個；帳號多時 `AccountPicker` 可搜尋、可換頁）、scope（「查看通道」一定有、
 * 不能取消；沒有「管理通道」；文字是通道 token 自己的版本；會從裝置再往外連的 scope 在那一列寫明連到哪裡）、
 * 權限地圖 `TokenMap`（每個權限畫在它作用的那一站，跟著表單即時變；寬的時候在表單右邊一欄，窄的時候在權限下面；ⓘ 打開 `TokenGuide`）、
 * 到期（跟個人 token 同一個欄位，規則來自這條通道的 `limits`）。建立後換成「現在就複製」的畫面：祕密只顯示這一次，
 * 下面是外部系統的三種用法（telepy 的環境變數、curl、MCP 設定）。帳號有第二因素時送出前會先確認是你（hook 處理）。
 * Create a tunnel token: name, the account on the device (the only one it may use), scopes (never "Manage tunnels";
 * its own wording; one that goes on from the device says where on its row), the live permission map `TokenMap` (each permission drawn at the stop where it acts; its ⓘ opens `TokenGuide`)
 * (where this token can reach; beside the form when wide, under the permissions when narrow), expiry (the personal token's field, with this tunnel's `limits`).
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
import { ProxyDestinationsField } from "@/components/tokens/ProxyDestinationsField";
import { destinationsValue, parseDestinations } from "@/lib/proxyDestinations";
import type { MachineCreateResult, NewMachineTokenBody } from "@/hooks/useMachineTokens";
import { useI18n } from "@/lib/i18n";
import { MACHINE_DEFAULT_SCOPES, MACHINE_REQUIRED_SCOPES, firstAccount, machineExamples, toggleMachineScope, type MachineTokenRules } from "@/lib/machineTokens";
import type { TranslationKey } from "@/locales/en";
import { AccountPicker } from "./AccountPicker";
import { TokenMap } from "./TokenMap";
import { TokenExpiryField } from "./TokenExpiryField";

/** 通道 token 自己的 scope 文字：它不屬於人，所以不說「你的通道 / 你的裝置」。
 *  A tunnel token's own scope wording: it is nobody's, so never "your tunnels / your devices". */
const MACHINE_SCOPE_COPY: Record<string, { label: TranslationKey; description: TranslationKey }> = {
    "tunnels:read": { label: "machineTokens.scope.tunnelsRead", description: "machineTokens.scope.tunnelsReadDescription" },
    "ssh:exec": { label: "machineTokens.scope.sshExec", description: "machineTokens.scope.sshExecDescription" },
    "ssh:files": { label: "machineTokens.scope.sshFiles", description: "machineTokens.scope.sshFilesDescription" },
    "network:scan": { label: "machineTokens.scope.networkScan", description: "machineTokens.scope.networkScanDescription" },
    "browser:use": { label: "machineTokens.scope.browserUse", description: "machineTokens.scope.browserUseDescription" },
    "proxy:use": { label: "machineTokens.scope.proxyUse", description: "machineTokens.scope.proxyUseDescription" },
};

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

    // 裝置代理的目的地：勾了 proxy:use 才有。/ The device proxy's destinations: only with proxy:use.
    const [destMode, setDestMode] = useState<"any" | "only">("any");
    const [destText, setDestText] = useState("");
    const proxy = scopes.includes("proxy:use");
    const destinations = proxy ? destinationsValue(destMode, destText) : null;
    const shownDestinations = proxy && destMode === "only" ? parseDestinations(destText).list : null;
    const valid = name.trim() !== "" && account !== "" && scopes.length > 0 && expiresAt !== undefined && destinations !== undefined;

    const submit = async () => {
        if (!valid || !expiresAt) return;
        setBusy(true);
        setMessage(null);
        const r = await onCreate({ name: name.trim(), scopes, account, expires_at: expiresAt, ...(proxy ? { proxy_destinations: destinations } : {}) });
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
            size="4xl"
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
            {/* 寬：表單 + 右邊一欄的權限地圖（黏在上面，勾的時候一直看得到）；窄：地圖在權限清單下面。表單只留必要的字，說明在地圖的 ⓘ。
                Wide: the form plus the permission map in a column on the right (it sticks, so it stays in view while ticking); narrow: the map sits under the permissions. The form keeps only the words it needs; the explaining is behind the map's ⓘ. */}
            <div className="@container min-w-0">
                <div className="grid items-start gap-6 @3xl:grid-cols-[minmax(0,1fr)_15rem]">
                    <div className="min-w-0 space-y-6">
                        {message && <Callout tone="danger">{message}</Callout>}
                        <Field label={t("tokens.name")} error={errors.name} required>
                            <Input value={name} maxLength={100} onChange={(e) => setName(e.target.value)} placeholder={t("machineTokens.namePlaceholder")} autoFocus />
                        </Field>
                        <Field label={t("machineTokens.account")} error={errors.account} required>
                            <AccountPicker accounts={rules.accounts} value={account} onChange={setAccount} label={t("machineTokens.account")} />
                        </Field>
                        <ScopeChoices
                            scopes={rules.scopes.map((s) => ({ name: s, description: "" }))}
                            selected={scopes}
                            onToggle={(s) => setScopes((prev) => toggleMachineScope(rules.scopes, prev, s))}
                            locked={MACHINE_REQUIRED_SCOPES}
                            hint=""
                            needOne={t("tokens.needOneScope")}
                            copy={MACHINE_SCOPE_COPY}
                            // 在哪裡作用由右邊的地圖畫；過了裝置的權限勾了變警告色。/ The map shows where each acts; past-the-device ones turn warning-toned when ticked.
                            showWhere={false}
                            warnBeyond={t("machineTokens.beyond")}
                        />
                        {errors.scopes && <p className="text-xs text-destructive">{errors.scopes}</p>}
                        {proxy && <ProxyDestinationsField mode={destMode} text={destText} onMode={setDestMode} onText={setDestText} scopes={scopes} error={errors.proxy_destinations} />}
                        <TokenMap from={t("machineTokens.lane.machineFrom")} deviceTitle={tunnelName} account={account} scopes={scopes} destinations={shownDestinations} guide="machine" className="@3xl:hidden" />
                        <TokenExpiryField limits={rules.limits} onChange={setExpiresAt} error={errors.expires_at} />
                    </div>
                    <TokenMap from={t("machineTokens.lane.machineFrom")} deviceTitle={tunnelName} account={account} scopes={scopes} destinations={shownDestinations} guide="machine" className="sticky top-0 hidden @3xl:block" />
                </div>
            </div>
        </Modal>
    );
}
