"use client";

/**
 * 首次設定頁：伺服器還沒有任何帳號時建立第一位管理員（帳密或 Google）。
 * First-run page: create the first administrator (credentials or Google) while the server has no accounts.
 */
import React from "react";
import Link from "next/link";
import { ArrowRight, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { AuthDivider, AuthHeading, AuthShell, AuthSpinner } from "@/components/auth/AuthShell";
import { SetupSteps } from "@/components/auth/AuthPanels";
import { GoogleSignIn } from "@/components/auth/GoogleSignIn";
import { NewPasswordFields } from "@/components/passwords/NewPasswordFields";
import { useFirstLogin } from "@/hooks/useFirstLogin";
import { useI18n } from "@/lib/i18n";

export default function FirstLoginPage() {
    const { t } = useI18n();
    const { state, actions } = useFirstLogin();
    const {
        username, setUsername,
        password, setPassword,
        confirmPassword, setConfirmPassword,
        isSubmitting,
        canSubmit,
        googleClientId
    } = state;
    const { handleSubmit } = actions;

    return (
        <AuthShell aside={<SetupSteps />}>
            <AuthHeading
                badge={
                    <span className="mb-4 inline-flex items-center gap-1.5 rounded-full border border-primary/30 bg-primary/10 px-2.5 py-1 text-xs font-medium text-primary">
                        <Sparkles size={12} />
                        {t("firstLogin.badge")}
                    </span>
                }
                title={t("firstLogin.title")}
                description={t("firstLogin.subtitle")}
            />

            <form onSubmit={handleSubmit} className="space-y-5">
                <div className="space-y-2">
                    <Label htmlFor="setup-username">{t("login.username")}</Label>
                    <Input
                        id="setup-username"
                        type="text"
                        required
                        autoFocus
                        autoComplete="username"
                        autoCapitalize="none"
                        spellCheck={false}
                        value={username}
                        onChange={(e) => setUsername(e.target.value)}
                        className="h-11"
                        placeholder={t("firstLogin.usernamePlaceholder")}
                    />
                </div>

                <NewPasswordFields
                    idPrefix="setup"
                    large
                    password={password}
                    onPasswordChange={setPassword}
                    confirm={confirmPassword}
                    onConfirmChange={setConfirmPassword}
                    username={username}
                    label={t("login.password")}
                    placeholder={t("firstLogin.passwordPlaceholder")}
                    confirmLabel={t("firstLogin.confirmPassword")}
                    confirmPlaceholder={t("firstLogin.confirmPasswordPlaceholder")}
                />

                <Button type="submit" disabled={!canSubmit} className="h-11 w-full font-semibold" size="lg">
                    {isSubmitting ? (
                        <>
                            <AuthSpinner />
                            {t("firstLogin.creating")}
                        </>
                    ) : (
                        <>
                            {t("firstLogin.createAccount")}
                            <ArrowRight size={16} />
                        </>
                    )}
                </Button>
            </form>

            {googleClientId && (
                <>
                    <AuthDivider label={t("auth.or")} />
                    <GoogleSignIn clientId={googleClientId} text="continue_with" />
                    <p className="mt-3 text-center text-xs text-muted-foreground">{t("firstLogin.googleHint")}</p>
                </>
            )}

            <p className="mt-8 text-center text-sm text-muted-foreground">
                <Link href="/login" className="font-medium transition-colors hover:text-primary">
                    {t("firstLogin.alreadyHaveAccount")}
                </Link>
            </p>
        </AuthShell>
    );
}
