"use client";

/**
 * 連結頁（重設連結，或新帳號的設定連結：`purpose` 只換文字）：管理員給的一次性連結（`/account-setup#<token>`）打開這裡，設一個新密碼，再去登入頁。連結無效 / 過期 /
 * 用過了就說清楚，請對方跟管理員要新的；密碼現在歸身分提供者管就說是誰。靜態頁（秘密在 `#` 後面，伺服器看不到），邏輯在 hooks/useAccountSetup.ts。
 * The link page (a reset link, or a new account's setup link: `purpose` only changes the wording): the one-time link an administrator hands over (`/account-setup#<token>`) opens here; choose a
 * new password, then sign in. An invalid / expired / used link says so and asks for a new one; when an identity provider
 * is in charge of the password now, it says which. A static page (the secret after `#` never reaches the server); logic in
 * hooks/useAccountSetup.ts.
 */
import React from "react";
import Link from "next/link";
import { ArrowRight, KeyRound, Link2Off, RotateCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { AuthHeading, AuthShell, AuthSpinner } from "@/components/auth/AuthShell";
import { FlowSteps } from "@/components/auth/AuthPanels";
import { NewPasswordFields } from "@/components/passwords/NewPasswordFields";
import { useAccountSetup, type LinkPurpose, type SetupPhase } from "@/hooks/useAccountSetup";
import { useI18n } from "@/lib/i18n";
import { managedNote } from "@/lib/passwordReset";
import type { TranslationKey } from "@/locales/en";

const BROKEN: Partial<Record<SetupPhase, { title: TranslationKey; body: TranslationKey }>> = {
    invalid: { title: "password.setup.invalidTitle", body: "password.setup.invalidBody" },
    expired: { title: "password.setup.expiredTitle", body: "password.setup.expiredBody" },
    used: { title: "password.setup.usedTitle", body: "password.setup.usedBody" },
};

/** 新帳號與重設的文字（其餘相同）。/ The words that differ between a new account and a reset. */
const WORDING: Record<LinkPurpose, { panelTitle: TranslationKey; panelBody: TranslationKey; step3Body: TranslationKey; title: TranslationKey; for: TranslationKey; forUntil: TranslationKey }> = {
    setup: {
        panelTitle: "password.setup.setupPanelTitle",
        panelBody: "password.setup.setupPanelBody",
        step3Body: "password.setup.setupStep3Body",
        title: "password.setup.setupTitle",
        for: "password.setup.setupFor",
        forUntil: "password.setup.setupForUntil",
    },
    reset: {
        panelTitle: "password.setup.panelTitle",
        panelBody: "password.setup.panelBody",
        step3Body: "password.setup.step3Body",
        title: "password.setup.title",
        for: "password.setup.for",
        forUntil: "password.setup.forUntil",
    },
};

/**
 * 左側：三步驟（開連結 ─ 設密碼 ─ 登入），目前在第二步。新帳號讀起來是歡迎，不是「回到你的帳號」。
 * The side panel: three steps, the second one current. For a new account it reads as a welcome, not "back in".
 */
function SetupLinkSteps({ done, purpose }: { done: boolean; purpose: LinkPurpose }) {
    const { t } = useI18n();
    const w = WORDING[purpose];
    return (
        <div>
            <h2 className="text-3xl font-semibold leading-tight tracking-tight xl:text-4xl">{t(w.panelTitle)}</h2>
            <p className="mt-4 text-base leading-relaxed text-muted-foreground">{t(w.panelBody)}</p>
            <div className="mt-10">
                <FlowSteps
                    steps={[
                        { title: t("password.setup.step1"), body: t("password.setup.step1Body") },
                        { title: t("password.setup.step2"), body: t("password.setup.step2Body") },
                        { title: t("password.setup.step3"), body: t(w.step3Body) },
                    ]}
                    current={done ? 1 : 0}
                />
            </div>
        </div>
    );
}

export default function AccountSetupPage() {
    const { t, locale } = useI18n();
    const { state, actions } = useAccountSetup();
    const { phase, manager, purpose, username, expiresAt, password, setPassword, confirm, setConfirm, busy, error, canSubmit } = state;
    const words = BROKEN[phase];
    const broken = manager && phase === "managed" ? { title: t("password.setup.managedTitle"), body: managedNote(t, manager) } : words && { title: t(words.title), body: t(words.body) };
    const w = WORDING[purpose];
    const until = (() => {
        if (!expiresAt) return null;
        const d = new Date(expiresAt);
        return isNaN(d.getTime()) ? null : new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(d);
    })();

    return (
        <AuthShell aside={<SetupLinkSteps done={phase === "ready"} purpose={purpose} />}>
            {phase === "checking" ? (
                <p className="flex items-center gap-2 text-sm text-muted-foreground" role="status">
                    <AuthSpinner />
                    {t("password.setup.checking")}
                </p>
            ) : phase === "ready" ? (
                <>
                    <AuthHeading
                        badge={
                            <span className="mb-4 grid size-11 place-items-center rounded-xl bg-primary/12 text-primary ring-1 ring-inset ring-primary/25">
                                <KeyRound size={22} />
                            </span>
                        }
                        title={t(w.title)}
                        description={until ? t(w.forUntil, { user: username, time: until }) : t(w.for, { user: username })}
                    />
                    <form onSubmit={actions.submit} className="space-y-5">
                        {/* 密碼管理器靠它存到對的帳號。/ Lets password managers save it under the right account. */}
                        <input type="text" name="username" autoComplete="username" value={username} readOnly hidden aria-hidden />
                        <NewPasswordFields
                            idPrefix="account-setup"
                            large
                            autoFocus
                            password={password}
                            onPasswordChange={setPassword}
                            confirm={confirm}
                            onConfirmChange={setConfirm}
                            username={username}
                            disabled={busy}
                        />
                        {error && <Callout tone="danger">{error}</Callout>}
                        <Button type="submit" disabled={!canSubmit} className="h-11 w-full font-semibold" size="lg">
                            {busy ? (
                                <>
                                    <AuthSpinner />
                                    {t("password.setup.saving")}
                                </>
                            ) : (
                                <>
                                    {t("password.setup.save")}
                                    <ArrowRight size={16} />
                                </>
                            )}
                        </Button>
                    </form>
                </>
            ) : (
                <>
                    <AuthHeading
                        badge={
                            <span className="mb-4 grid size-11 place-items-center rounded-xl bg-muted text-muted-foreground">
                                <Link2Off size={22} />
                            </span>
                        }
                        title={broken?.title ?? t("password.setup.errorTitle")}
                        description={broken?.body ?? t("password.setup.errorBody")}
                    />
                    <div className="flex flex-col gap-3">
                        {!broken && (
                            <Button type="button" variant="outline" className="h-11 w-full" size="lg" onClick={() => void actions.retry()}>
                                <RotateCw size={16} />
                                {t("password.setup.retry")}
                            </Button>
                        )}
                        <Button asChild className="h-11 w-full" size="lg" variant={broken ? "default" : "ghost"}>
                            <Link href="/login">{t("password.setup.toSignIn")}</Link>
                        </Button>
                    </div>
                </>
            )}
        </AuthShell>
    );
}
