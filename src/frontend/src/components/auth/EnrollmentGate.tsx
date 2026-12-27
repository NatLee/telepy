"use client";

/**
 * 登入後、能用 Telepy 之前要先完成的事，取代整個 app：
 *  - `password`：管理員設了臨時密碼 → 先換成自己的密碼（目前的臨時密碼 + 新密碼，`POST /api/auth/password`）；
 *  - `factor`：臨時密碼把兩步驟移除了 → 重新設一個（驗證器 App 或 passkey，哪一種都可以）；
 *  - `totp` / `passkey`：管理員要求的兩步驟（站台設定 mfa_require_*）。
 * 密碼一定排第一步；兩步以上時頂端有一排步驟。後端同時擋住其他 API（403 mfa_enrollment_required），這裡只是讓使用者
 * 有路可走：說明 + 表單或既有的 SecuritySettings + 登出。設好之後 SecuritySettings 會重抓 profile；不立刻放行，而是顯示
 * 「完成」與繼續按鈕，免得第一個因素的復原碼對話框被一起卸載。
 * Full-page screen shown instead of the app until the account is ready: `password` (an administrator set a temporary
 * password → choose your own), `factor` (the temporary password removed two-step sign-in → set one up again, either
 * kind), `totp` / `passkey` (required by the site). The password always comes first; with two or more stages a step
 * row sits on top. The backend refuses every other API meanwhile; this screen offers the form or SecuritySettings
 * plus sign-out. Once done it waits for "Continue" so the one-time recovery codes dialog is not unmounted.
 */
import React, { useState } from "react";
import { ArrowRight, Check, KeyRound, LogOut } from "lucide-react";
import { BrandMark } from "@/components/layout/BrandMark";
import { LanguageSwitcher } from "@/components/layout/LanguageSwitcher";
import { PageHeader } from "@/components/layout/PageHeader";
import { SecuritySettings } from "@/components/layout/SecuritySettings";
import { PasswordFormFields } from "@/components/passwords/ChangePasswordSection";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { useToast } from "@/components/ui/Toast";
import { usePasswordForm } from "@/hooks/usePasswordForm";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { RequiredFactor } from "@/types/auth";

/** 要求的因素 → 說明文字的 key。/ Required factors → the explanation key. */
export function requirementKey(missing: RequiredFactor[]) {
    const totp = missing.includes("totp");
    const passkey = missing.includes("passkey");
    if (totp && passkey) return "security.enrollNeedBoth" as const;
    if (!totp && !passkey && missing.includes("factor")) return "password.gate.factorNeed" as const;
    return passkey ? ("security.enrollNeedPasskey" as const) : ("security.enrollNeedTotp" as const);
}

/** 這一關有哪幾步：密碼、兩步驟（要求的或重設的算同一步）。/ The gate's stages: the password, then two-step sign-in. */
type Stage = "password" | "factor";

function stagesOf(missing: RequiredFactor[]): Stage[] {
    const out: Stage[] = [];
    if (missing.includes("password")) out.push("password");
    if (missing.some((m) => m !== "password")) out.push("factor");
    return out;
}

/** 頂端的步驟列（兩步以上才畫）：做完的打勾、目前的實心。/ The step row (two or more stages): done ticked, current filled. */
function GateSteps({ stages, current }: { stages: Stage[]; current: number }) {
    const { t } = useI18n();
    return (
        <ol className="flex flex-wrap items-center gap-x-3 gap-y-2 text-sm" aria-label={t("password.gate.stepsLabel")}>
            {stages.map((stage, i) => {
                const done = i < current;
                const now = i === current;
                return (
                    <li key={stage} className="flex items-center gap-3" aria-current={now ? "step" : undefined}>
                        {i > 0 && <span className={cn("h-px w-8", done || now ? "bg-success/60" : "bg-border")} aria-hidden />}
                        <span
                            className={cn(
                                "grid size-6 shrink-0 place-items-center rounded-full text-xs tabular-nums",
                                done ? "bg-success text-success-foreground" : now ? "bg-primary text-primary-foreground" : "bg-muted text-muted-foreground",
                            )}
                            aria-hidden
                        >
                            {done ? <Check size={13} strokeWidth={3} /> : i + 1}
                        </span>
                        <span className={now || done ? "text-foreground" : "text-muted-foreground"}>
                            {stage === "password" ? t("password.gate.stepPassword") : t("password.gate.stepFactor")}
                        </span>
                    </li>
                );
            })}
        </ol>
    );
}

/** 第一步：把臨時密碼換成自己的。/ Stage one: replace the temporary password with your own. */
function PasswordStep() {
    const { t } = useI18n();
    const { user, fetchUserProfile } = useAuth();
    const { showSuccess } = useToast();
    const username = user?.username ?? "";
    const form = usePasswordForm({
        mode: "temporary",
        username,
        onDone: async () => {
            showSuccess(t("password.changedToast"));
            await fetchUserProfile();
        },
    });
    return (
        <div className="rounded-xl border border-border bg-card p-4 shadow-card sm:p-5">
            <form onSubmit={form.submit} className="space-y-4">
                <PasswordFormFields form={form} username={username} idPrefix="gate-password" currentLabel={t("password.gate.temporary")} showSignOut={false} autoFocus />
                {!form.state.blocked && (
                    <Button type="submit" disabled={!form.state.canSubmit}>
                        <KeyRound size={15} aria-hidden />
                        {t("password.gate.save")}
                    </Button>
                )}
            </form>
            {form.reauthDialog}
        </div>
    );
}

export function EnrollmentGate({ missing, onDone }: { missing: RequiredFactor[]; onDone: () => void }) {
    const { t } = useI18n();
    const { logout } = useAuth();
    const done = missing.length === 0;
    // 看過的要求（設好一項後仍要知道當初要求了什麼）：只增不減，之後才多出來的要求也算進來，密碼排最前面。
    // What has been required so far (still known after one item is done): it only grows, so a requirement that shows up
    // later is counted too; the password stays first.
    const [required, setRequired] = useState<RequiredFactor[]>(missing);
    const unseen = missing.filter((m) => !required.includes(m));
    if (unseen.length > 0) {
        const all = [...required, ...unseen];
        setRequired([...all.filter((m) => m === "password"), ...all.filter((m) => m !== "password")]);
    }
    const stages = stagesOf(required);
    const onPassword = missing.includes("password");
    const current = done ? stages.length : onPassword ? 0 : stages.indexOf("factor");
    // 這一關只要換密碼（沒有兩步驟要設）。/ This gate only asked for a new password.
    const passwordOnly = stages.length === 1 && stages[0] === "password";
    const factors = missing.filter((m) => m !== "password");
    // 臨時密碼移除了兩步驟、網站沒有指定哪一種。/ Two-step sign-in was removed with the temporary password; any kind will do.
    const restoring = factors.includes("factor") && !factors.includes("totp") && !factors.includes("passkey");
    const passwordView = onPassword || (done && passwordOnly);

    return (
        <div className="min-h-screen bg-background font-sans">
            <header className="flex items-center justify-between gap-3 border-b border-border px-4 py-3 sm:px-6">
                <BrandMark />
                <div className="flex items-center gap-2">
                    <div className="hidden w-[8.5rem] sm:block">
                        <LanguageSwitcher />
                    </div>
                    <Button variant="outline" size="sm" onClick={() => logout()}>
                        <LogOut size={15} aria-hidden />
                        {t("nav.logout")}
                    </Button>
                </div>
            </header>

            <main className="mx-auto w-full max-w-2xl space-y-6 px-4 py-8 sm:px-6">
                {stages.length > 1 && <GateSteps stages={stages} current={current} />}
                <PageHeader
                    title={passwordView ? t("password.gate.passwordTitle") : restoring ? t("password.gate.factorTitle") : t("security.enrollTitle")}
                    description={passwordView ? t("password.gate.passwordDescription") : restoring ? t("password.gate.factorDescription") : t("security.enrollDescription")}
                />

                {done ? (
                    <Callout tone="tip">
                        <p>{passwordOnly ? t("password.gate.done") : t("security.enrollDone")}</p>
                        <Button className="mt-3" size="sm" onClick={onDone}>
                            {t("security.enrollContinue")}
                            <ArrowRight size={15} aria-hidden />
                        </Button>
                    </Callout>
                ) : onPassword ? (
                    stages.length > 1 && <Callout tone="info">{t("password.gate.thenFactor")}</Callout>
                ) : (
                    <Callout tone="warning">
                        <p>{t(requirementKey(factors))}</p>
                        {required.filter((m) => m === "totp" || m === "passkey").length > 1 && factors.length === 1 && (
                            <p className="mt-1 text-muted-foreground">{t("security.enrollOneLeft")}</p>
                        )}
                        {factors.includes("passkey") && <p className="mt-1 text-muted-foreground">{t("security.enrollPasskeyHint")}</p>}
                    </Callout>
                )}

                {onPassword ? (
                    <PasswordStep />
                ) : passwordOnly ? null : (
                    <div className="rounded-xl border border-border bg-card p-4 shadow-card sm:p-5">
                        <SecuritySettings place="gate" />
                    </div>
                )}

                <p className="text-xs text-muted-foreground">{passwordView ? t("password.gate.contactAdmin") : t("security.enrollContactAdmin")}</p>
            </main>
        </div>
    );
}
