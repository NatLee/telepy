"use client";

/**
 * 建立個人 API token：名稱、scope（跟 OAuth 同意頁同一張勾選清單，多一項「管理隧道」）、隧道（全部 / 只限勾選）、
 * 到期（7 / 30 / 90 天 / 1 年 / 自選 / 不會到期；站台設了最長效期就只剩範圍內的選項）。選「不會到期」要先讀風險說明
 * 並勾選確認才能建立。建立後換成「現在就複製」的畫面：祕密只顯示這一次，
 * 下面是 CLI 登入、curl、MCP 設定三種用法。帳號有第二因素時送出前會先確認是你（hook 處理）。
 * Create a personal API token: name, scopes (the consent page's checklist plus "Manage tunnels"), tunnels (all or
 * picked), expiry (7 / 30 / 90 days / 1 year / a date / never; with a site lifetime only the choices inside it).
 * "Never" shows what that risks and needs a tick before the token can be made. Afterwards the one-time secret view with copy
 * and three ways to use it (CLI login, curl, MCP config). The hook asks to confirm it's you when the account has a factor.
 */
import React, { useEffect, useMemo, useState } from "react";
import { KeyRound, TriangleAlert } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { CodeBlock } from "@/components/ui/CodeBlock";
import { CopyButton } from "@/components/ui/CopyButton";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Section } from "@/components/ui/section";
import { ScopeChoices, TunnelChoice } from "@/components/oauth/ConsentSections";
import type { ConsentTunnel } from "@/hooks/useOAuthConsent";
import type { CreateResult, NewTokenBody } from "@/hooks/useApiTokens";
import { apiFetch } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { matchesTunnel } from "@/lib/oauthFlow";
import { DEFAULT_SCOPES, TOKEN_SCOPES, tokenExamples, type TokenLimits } from "@/lib/apiTokens";
import { TokenExpiryField } from "@/components/tokens/TokenExpiryField";
import { TokenMap } from "@/components/tokens/TokenMap";
import { ProxyDestinationsField } from "@/components/tokens/ProxyDestinationsField";
import { destinationsValue, parseDestinations } from "@/lib/proxyDestinations";


export function ApiTokenCreateDialog({ isOpen, onClose, onCreate }: { isOpen: boolean; onClose: () => void; onCreate: (body: NewTokenBody) => Promise<CreateResult> }) {
    const { t } = useI18n();
    const [name, setName] = useState("");
    const [scopes, setScopes] = useState<string[]>(DEFAULT_SCOPES);
    const [mode, setMode] = useState<"all" | "some">("all");
    const [picked, setPicked] = useState<number[]>([]);
    const [query, setQuery] = useState("");
    // 到期欄位（`TokenExpiryField`）回報的值；undefined = 還不能送。/ What the expiry field reports; undefined = not ready.
    const [expiresAt, setExpiresAt] = useState<string | undefined>(undefined);
    // 站台的 token 規則；還沒載到之前不給「不會到期」（寧可晚一點出現，也不要給了又收回）。
    // The site's token rules; until they load "never" is not offered (better late than offered and taken back).
    const [limits, setLimits] = useState<TokenLimits | null>(null);
    const [tunnels, setTunnels] = useState<ConsentTunnel[]>([]);
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [message, setMessage] = useState<string | null>(null);
    const [busy, setBusy] = useState(false);
    const [created, setCreated] = useState<{ name: string; secret: string } | null>(null);

    // 每次打開都是新的元件（呼叫端換 `key`），所以這裡只載入隧道清單。/ Each open is a fresh instance (the caller changes `key`).
    useEffect(() => {
        if (!isOpen) return;
        let cancelled = false;
        (async () => {
            try {
                const res = await apiFetch("/api/reverse/server/keys");
                const data = res.ok ? ((await res.json()) as { id: number; host_friendly_name: string }[]) : [];
                if (!cancelled) setTunnels(data.map((x) => ({ id: x.id, name: x.host_friendly_name, permission: null })));
            } catch {
                if (!cancelled) setTunnels([]);
            }
        })();
        (async () => {
            try {
                const res = await apiFetch("/api/auth/tokens/routes");
                const data = res.ok ? ((await res.json()) as { limits?: TokenLimits }) : null;
                if (!cancelled && data?.limits) setLimits(data.limits);
            } catch {
                // 載不到就照最保守的選項；後端仍會檢查。/ Without it the cautious choices stay; the backend checks anyway.
            }
        })();
        return () => {
            cancelled = true;
        };
    }, [isOpen]);

    const shown = useMemo(() => tunnels.filter((x) => matchesTunnel(x.name, query)), [tunnels, query]);
    // 裝置代理的目的地：勾了 proxy:use 才有。/ The device proxy's destinations: only with proxy:use.
    const [destMode, setDestMode] = useState<"any" | "only">("any");
    const [destText, setDestText] = useState("");
    const proxy = scopes.includes("proxy:use");
    const destinations = proxy ? destinationsValue(destMode, destText) : null;
    const shownDestinations = proxy && destMode === "only" ? parseDestinations(destText).list : null;
    const valid = name.trim() !== "" && scopes.length > 0 && expiresAt !== undefined && (mode === "all" || picked.length > 0) && destinations !== undefined;

    const submit = async () => {
        if (!valid || !expiresAt) return;
        setBusy(true);
        setMessage(null);
        const r = await onCreate({ name: name.trim(), scopes, tunnel_ids: mode === "all" ? null : picked, expires_at: expiresAt, ...(proxy ? { proxy_destinations: destinations } : {}) });
        setBusy(false);
        if (r.ok) {
            setCreated({ name: r.token.name, secret: r.secret });
        } else if (!("cancelled" in r)) {
            setErrors(r.errors);
            setMessage(Object.keys(r.errors).length === 0 ? r.message ?? t("tokens.createFailed") : null);
        }
    };

    if (created) {
        const ex = tokenExamples(typeof window === "undefined" ? "" : window.location.origin, created.secret);
        return (
            <Modal
                isOpen={isOpen}
                onClose={onClose}
                title={t("tokens.secretTitle")}
                description={created.name}
                icon={<KeyRound />}
                size="2xl"
                footer={<Button onClick={onClose}>{t("tokens.done")}</Button>}
            >
                <div className="min-w-0 space-y-5">
                    <Callout tone="warning" icon={<TriangleAlert />}>
                        {t("tokens.secretWarning")}
                    </Callout>
                    <div className="flex items-center gap-2 rounded-lg border border-border bg-surface px-3 py-2">
                        <code className="min-w-0 flex-1 break-all font-mono text-sm text-foreground" data-testid="token-secret">
                            {created.secret}
                        </code>
                        <CopyButton value={created.secret} />
                    </div>
                    <Section as="h3" title={t("tokens.useCli")}>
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

    // 路徑圖的裝置那一站：全部通道，或勾了幾條。/ The diagram's device stop: every tunnel, or how many are picked.
    const reachTitle = mode === "all" ? t("tokens.reach.allTunnels", { count: tunnels.length }) : t("tokens.reach.someTunnels", { count: picked.length });
    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("tokens.createTitle")}
            description={t("tokens.createDescription")}
            icon={<KeyRound />}
            size="4xl"
            footer={
                <>
                    <Button variant="outline" onClick={onClose}>
                        {t("common.cancel")}
                    </Button>
                    <Button onClick={submit} disabled={!valid || busy}>
                        {busy ? t("tokens.creating") : t("tokens.create")}
                    </Button>
                </>
            }
        >
            {/* 寬的時候權限地圖在右邊一欄（勾的時候一直看得到），窄的時候在權限清單下面；跟通道 token 一樣。順序：名稱 → 通道 → 權限 → 代理目的地 → 到期。
                When wide the permission map sits in a column on the right (in view while ticking), when narrow under the permissions; as for tunnel tokens. Order: name → tunnels → permissions → proxy destinations → expiry. */}
            <div className="@container min-w-0">
                <div className="grid items-start gap-6 @3xl:grid-cols-[minmax(0,1fr)_15rem]">
            <div className="min-w-0 space-y-6">
                {message && <Callout tone="danger">{message}</Callout>}
                <Field label={t("tokens.name")} error={errors.name} required>
                    <Input value={name} maxLength={100} onChange={(e) => setName(e.target.value)} placeholder={t("tokens.namePlaceholder")} autoFocus />
                </Field>
                <TunnelChoice
                    all={tunnels}
                    shown={shown}
                    mode={mode}
                    selected={picked}
                    query={query}
                    onMode={setMode}
                    onToggle={(id) => setPicked((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]))}
                    onQuery={setQuery}
                    onShown={(on) => setPicked((prev) => (on ? Array.from(new Set([...prev, ...shown.map((x) => x.id)])) : prev.filter((id) => !shown.some((x) => x.id === id))))}
                    hint=""
                    emptyText={t("tokens.noTunnels")}
                />
                {errors.tunnel_ids && <p className="text-xs text-destructive">{errors.tunnel_ids}</p>}
                <ScopeChoices
                    scopes={TOKEN_SCOPES.map((s) => ({ name: s, description: "" }))}
                    selected={scopes}
                    onToggle={(s) => setScopes((prev) => (prev.includes(s) ? prev.filter((x) => x !== s) : TOKEN_SCOPES.filter((x) => x === s || prev.includes(x))))}
                    hint=""
                    needOne={t("tokens.needOneScope")}
                    showWhere={false}
                    warnBeyond={t("tokens.beyond")}
                />
                {errors.scopes && <p className="text-xs text-destructive">{errors.scopes}</p>}
                {proxy && <ProxyDestinationsField mode={destMode} text={destText} onMode={setDestMode} onText={setDestText} scopes={scopes} error={errors.proxy_destinations} />}
                <TokenMap from={t("tokens.reach.from")} deviceTitle={reachTitle} account={null} scopes={scopes} destinations={shownDestinations} guide="personal" className="@3xl:hidden" />
                <TokenExpiryField limits={limits} onChange={setExpiresAt} error={errors.expires_at} />
            </div>
                    <TokenMap from={t("tokens.reach.from")} deviceTitle={reachTitle} account={null} scopes={scopes} destinations={shownDestinations} guide="personal" className="sticky top-0 hidden @3xl:block" />
                </div>
            </div>
        </Modal>
    );
}
