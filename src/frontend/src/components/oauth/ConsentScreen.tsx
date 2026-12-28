"use client";

/**
 * 授權（同意）頁的畫面，依網站設定的樣子（網站設定 → 登入 → 授權頁）畫外框：一般 = 「連接一個 app」的流程面板 +
 * 步驟條；低調 = 只寫 Telepy 的低調外框，卡片寬一點；Tapi = 審核櫃台（戴墨鏡的 Tapi 盯著權限、允許時蓋章）。內容（誰在要求、導回哪裡、帳號、先前的連線、權限、隧道、
 * 決定列）兩種樣子都一樣——同意要看清楚。真的頁面與網站設定的預覽共用這組元件（預覽給範例資料、不做事的動作）。
 * The approval (consent) page for each look (Site settings → Sign-in → approval page): standard = the
 * "connect an app" flow panel and step strip; discreet = the plain "Telepy" frame with a wider card; Tapi = the
 * counter (Tapi in sunglasses watching the scopes, a stamp on approve). The content (who
 * is asking, where it returns, the account, earlier connections, scopes, tunnels, the decision bar) is the same in
 * both — consent must stay readable. The real page and the settings preview share these components (the preview
 * passes sample data and inert actions).
 */
import React from "react";
import { Check, ShieldCheck } from "lucide-react";
import { AuthShell } from "@/components/auth/AuthShell";
import { DiscreetShell } from "@/components/auth/DiscreetShell";
import { TapiShell } from "@/components/auth/TapiShell";
import { AppTile, ConnectAppAside, ConnectProgress, ReturnsTo, type ConnectStep } from "@/components/oauth/ConnectFlow";
import { AccountRow, ExistingConnection, ScopeChoices, TunnelChoice } from "@/components/oauth/ConsentSections";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { APP_SCOPE } from "@/lib/aiAccess";
import { cliHost } from "@/lib/cliClient";
import type { ConsentInfo, ConsentScope, ConsentTunnel } from "@/hooks/useOAuthConsent";
import { useI18n } from "@/lib/i18n";
import type { StartingChoices } from "@/lib/oauthFlow";
import type { SignInStyle } from "@/lib/signinLook";
import { cn } from "@/lib/utils";

/** 授權頁的外框。`pin` = 設定頁預覽正在看的那句。/ The approval page's frame; `pin` = the line the settings preview shows. */
export function ConsentFrame({
    style,
    message,
    pin,
    step,
    appName,
    asideBody,
    children,
}: {
    style: SignInStyle;
    message: string;
    pin?: number | null;
    step: ConnectStep;
    appName?: string | null;
    /** 一般樣子左側面板的說明（不給 = app / CLI 的預設說法）。/ The standard look's side-panel paragraph (default: the app / CLI wording). */
    asideBody?: string;
    children: React.ReactNode;
}) {
    if (style === "discreet") {
        return (
            <DiscreetShell message={message} pin={pin} wide>
                {children}
            </DiscreetShell>
        );
    }
    // Tapi 版：審核櫃台，戴墨鏡的 Tapi 盯著權限，按允許就蓋章。/ The Tapi look: the counter, Tapi in sunglasses, a stamp on approve.
    if (style === "tapi") {
        return (
            <TapiShell scene="desk" message={message} pin={pin} wide>
                {children}
            </TapiShell>
        );
    }
    return (
        <AuthShell wide aside={<ConnectAppAside step={step} appName={appName || null} body={asideBody} />}>
            <ConnectProgress step={step} appName={appName || null} />
            {children}
        </AuthShell>
    );
}

/** 權限與通道的選擇（`useConsentChoices` 的 state）。/ The scope and tunnel choices (`useConsentChoices`' state). */
export interface ChoicesState {
    selectedScopes: string[];
    tunnelMode: "all" | "some";
    tunnelIds: number[];
    tunnelQuery: string;
    allTunnels: ConsentTunnel[];
    shownTunnels: ConsentTunnel[];
    /** 重新登入時，現在有的（`startingChoices`）。/ When signing in again, what is held now (`startingChoices`). */
    held?: Pick<StartingChoices, "had" | "limited"> | null;
}

export interface ChoicesActions {
    toggleScope: (name: string) => void;
    setTunnelMode: (m: "all" | "some") => void;
    toggleTunnel: (id: number) => void;
    setTunnelQuery: (q: string) => void;
    setShownTunnels: (on: boolean) => void;
}

export interface ConsentFormState extends ChoicesState {
    info: ConsentInfo;
    replace: boolean;
    submitting: boolean;
    canApprove: boolean;
    stepUpError: string | null;
}

export interface ConsentFormActions extends ChoicesActions {
    switchAccount: () => void;
    setReplace: (v: boolean) => void;
    approve: () => void;
    deny: () => void;
}

/**
 * 權限 + 通道兩個區塊（同意頁與代碼核可頁共用）；`cli` = 講 CLI 而不是 app。
 * The permissions and tunnels sections (the consent page and the code page alike); `cli` = speak of the CLI, not an app.
 */
export function ConsentChoices({ scopes, state, actions, cli }: { scopes: ConsentScope[]; state: ChoicesState; actions: ChoicesActions; cli: boolean }) {
    const { t } = useI18n();
    return (
        <div className="space-y-8">
            <ScopeChoices scopes={scopes} selected={state.selectedScopes} onToggle={actions.toggleScope} cli={cli} hint={cli ? t("oauth.cli.permissionsHint") : undefined} copy={cli ? undefined : APP_SCOPE} had={state.held?.had} />
            <TunnelChoice
                hint={cli ? t("oauth.cli.tunnelsHint") : undefined}
                emptyText={cli ? t("oauth.cli.noTunnels") : undefined}
                limited={state.held?.limited}
                all={state.allTunnels}
                shown={state.shownTunnels}
                mode={state.tunnelMode}
                selected={state.tunnelIds}
                query={state.tunnelQuery}
                onMode={actions.setTunnelMode}
                onToggle={actions.toggleTunnel}
                onQuery={actions.setTunnelQuery}
                onShown={actions.setShownTunnels}
            />
        </div>
    );
}

/**
 * 黏在視窗底部的決定列：摘要（幾個權限、哪些通道）+ 拒絕 / 允許；清單再長，按鈕與摘要都看得到。`surface` = 外框的底色，
 * 蓋住捲過去的內容。`data-tapi-decision` 給 Tapi 版的審核櫃台看。
 * The decision bar stuck to the bottom of the viewport: a summary (how many scopes, which tunnels) and Deny / Allow,
 * visible however long the lists get. `surface` = the frame's background, covering what scrolls under it.
 * `data-tapi-decision` is for the Tapi look's counter.
 */
export function DecisionBar({
    state,
    total,
    surface,
    submitting,
    canApprove,
    stepUpError,
    approveLabel,
    onDeny,
    onApprove,
}: {
    state: Pick<ChoicesState, "selectedScopes" | "tunnelMode" | "tunnelIds">;
    total: number;
    surface: "background" | "card";
    submitting: boolean;
    canApprove: boolean;
    stepUpError: string | null;
    approveLabel?: string;
    onDeny: () => void;
    onApprove: () => void;
}) {
    const { t } = useI18n();
    const tunnelSummary = state.tunnelMode === "all" ? t("oauth.summaryAllTunnels") : t("oauth.summarySomeTunnels", { count: state.tunnelIds.length });
    return (
        <div className={cn("sticky bottom-0 z-10 mt-6 border-t border-border pt-3 pb-4", surface === "card" ? "bg-card" : "bg-background")}>
            {stepUpError && <p className="mb-2 text-sm text-destructive">{stepUpError}</p>}
            <p className="mb-2 text-xs text-muted-foreground">{t("oauth.summary", { scopes: state.selectedScopes.length, total, tunnels: tunnelSummary })}</p>
            <div className="flex gap-3">
                <Button variant="outline" className="h-11 flex-1" disabled={submitting} onClick={onDeny} data-tapi-decision="deny">
                    {t("oauth.deny")}
                </Button>
                <Button className="h-11 flex-[2] font-semibold" disabled={!canApprove} onClick={onApprove} data-tapi-decision="approve">
                    {submitting ? (
                        <span className="size-5 animate-spin rounded-full border-2 border-primary-foreground border-t-transparent" aria-hidden />
                    ) : (
                        <>
                            <Check size={16} aria-hidden /> {approveLabel ?? t("oauth.approve")}
                        </>
                    )}
                </Button>
            </div>
        </div>
    );
}

/**
 * 同意的內容與決定列。`surface` = 外框的底色（低調卡片是 card），黏在底部的決定列要蓋住捲過去的內容。
 * The consent content and decision bar. `surface` = the frame's background (the discreet card is `card`), so the
 * sticky decision bar covers what scrolls under it.
 */
export function ConsentForm({ state, actions, surface = "background" }: { state: ConsentFormState; actions: ConsentFormActions; surface?: "background" | "card" }) {
    const { t } = useI18n();
    const { info, replace, submitting, canApprove, stepUpError } = state;
    const appName = info.client.client_name;
    // `telepy` CLI（`telepy login`）在要求：同一套 OAuth，但不是 AI app——標題、說明、取代與上限都講 CLI。
    // The CLI asking: the same OAuth, but not an AI app, so the title, notes, replace and limit speak of the CLI.
    const host = info.cli ? info.cli.host : cliHost(appName);
    const isCli = host !== null;
    // CLI 登入的上限：這次核可後會有幾個（取代的不算），超過就說最久沒用的那個會登出。
    // The CLI limit: how many sign-ins there will be after this approval (replaced ones gone); over it, the oldest goes.
    const existingCount = info.existing?.length ?? 0;
    const cliAfter = info.cli ? info.cli.signed_in + 1 - (replace ? existingCount : 0) : 0;
    const cliOver = !!info.cli && cliAfter > info.cli.limit;
    return (
        <div>
            {/* 誰在要求、會導回哪裡（防冒名）。/ Who is asking and where it returns (anti-impersonation). */}
            <header className="flex items-start gap-3">
                <AppTile appName={appName} />
                <div className="min-w-0">
                    <h1 className="text-2xl font-semibold tracking-tight break-words text-foreground">{isCli ? "telepy CLI" : appName}</h1>
                    <p className="mt-0.5 text-sm text-muted-foreground [overflow-wrap:anywhere]">{isCli ? t("oauth.cli.wantsAccess", { host: host || t("oauth.cli.thisComputer") }) : t("oauth.wantsAccess")}</p>
                </div>
            </header>
            {isCli && (
                <Callout tone="info" title={t("oauth.cli.notAppTitle")} className="mt-4">
                    {t("oauth.cli.notAppBody")}
                </Callout>
            )}
            <div className="mt-3 space-y-1">
                <ReturnsTo host={info.redirect_host} />
                <p className="text-xs leading-relaxed text-muted-foreground">{t("oauth.redirectHostHint")}</p>
            </div>

            <div className="mt-6">
                <AccountRow username={info.user.username} onSwitch={actions.switchAccount} disabled={submitting} />
            </div>

            {info.existing && info.existing.length > 0 && (
                <div className="mt-4">
                    <ExistingConnection app={appName} existing={info.existing} replace={replace} onReplace={actions.setReplace} cliHost={isCli ? host : null} />
                </div>
            )}

            <div className="mt-8">
                <ConsentChoices scopes={info.scopes} state={state} actions={actions} cli={isCli} />
            </div>

            <div className="mt-8 space-y-2 text-xs leading-relaxed text-muted-foreground">
                {isCli ? (
                    <p>{info.cli ? t("oauth.cli.limitNote", { count: info.cli.signed_in, limit: info.cli.limit }) : t("oauth.cli.sessionNote")}</p>
                ) : (
                    <p>{t("oauth.sessionNote")}</p>
                )}
                {cliOver && info.cli && <p className="text-warning">{t("oauth.cli.limitFull", { limit: info.cli.limit })}</p>}
                {info.reauth?.required && (
                    <p className="flex items-start gap-1.5">
                        <ShieldCheck size={14} className="mt-px shrink-0" aria-hidden />
                        {t("oauth.reauthHint")}
                    </p>
                )}
            </div>

            {/* 決定列黏在視窗底部：清單再長，按鈕與摘要都看得到。/ The decision bar sticks to the bottom of the viewport. */}
            <DecisionBar state={state} total={info.scopes.length} surface={surface} submitting={submitting} canApprove={canApprove} stepUpError={stepUpError} onDeny={actions.deny} onApprove={actions.approve} />
        </div>
    );
}
