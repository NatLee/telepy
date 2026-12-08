"use client";

/**
 * 網站設定 → 註冊與金鑰 →「註冊」：`allow_registration` 與 `registration_approval` 合成一個三選一——關閉 / 要核准 / 開放——
 * 不是兩個互不相干的開關。選了就把兩個欄位一起存（lib/registration `settingsForMode`），並更新這個瀏覽器登入頁的
 * 「建立帳號」。要核准時順便說有幾個人在等、連到使用者頁。管理員自己建帳號不受這裡影響。
 * Site settings → Registration & keys → "Registration": `allow_registration` and `registration_approval` read as one
 * three-way choice (closed / approval / open), not two unrelated switches. A choice saves both fields together
 * (lib/registration `settingsForMode`) and refreshes this browser's "Create an account" link. With approval it also
 * says how many sign-ups wait, linking to the Users page. Administrators creating accounts are not affected.
 */
import React, { useState } from "react";
import Link from "next/link";
import { ArrowRight, UserPlus } from "lucide-react";
import { Segmented } from "@/components/ui/segmented";
import { SectionHeading } from "@/components/ui/section";
import { useToast } from "@/components/ui/Toast";
import { rememberRegistration } from "@/hooks/useSignInLook";
import { useRegisterQueue } from "@/hooks/useRegisterQueue";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { REGISTRATION_MODES, modeFromSettings, settingsForMode, type RegistrationMode } from "@/lib/registration";
import type { TranslationKey } from "@/locales/en";

/** 由這個面板編輯，一般的設定清單不列。/ Edited here, so the generic list leaves them out. */
export const REGISTRATION_KEYS = ["allow_registration", "registration_approval"];

const MODE_KEY: Record<RegistrationMode, { label: TranslationKey; hint: TranslationKey }> = {
    closed: { label: "registrations.mode.closed", hint: "registrations.mode.closedHint" },
    // 要核准的說明就是 `registration_approval` 這個設定的說明。/ Approval's hint is the `registration_approval` setting's description.
    approval: { label: "registrations.mode.approval", hint: "siteSettings.registration_approval.description" },
    open: { label: "registrations.mode.open", hint: "registrations.mode.openHint" },
};

export function RegistrationModePanel({ values, onSaved }: { values: Record<string, unknown>; onSaved: (values: unknown) => void }) {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const saved = modeFromSettings(values);
    /** 正在存的選擇（先畫上去，失敗就退回）。/ The choice being saved (shown at once, rolled back on failure). */
    const [saving, setSaving] = useState<RegistrationMode | null>(null);
    const mode = saving ?? saved;
    const queue = useRegisterQueue(mode === "approval");
    const waiting = queue?.pending ?? 0;

    const pick = async (next: RegistrationMode) => {
        if (next === saved || saving) return;
        setSaving(next);
        try {
            const res = await apiFetch("/api/site/settings", { method: "POST", body: JSON.stringify(settingsForMode(next)) });
            const answer = await readJson<{ values?: unknown }>(res);
            if (!res.ok) {
                showError(responseError(res, answer, t("settings.updateFailed")));
                return;
            }
            onSaved(answer?.values);
            rememberRegistration(next);
            showSuccess(t("settings.updated"));
        } catch (e: unknown) {
            showError(e instanceof Error ? e.message : t("settings.updateFailed"));
        } finally {
            setSaving(null);
        }
    };

    return (
        <section className="overflow-hidden rounded-xl border border-border/80 bg-card text-card-foreground shadow-card">
            <div className="flex flex-col gap-4 p-4 sm:px-6 sm:py-5">
                <SectionHeading icon={<UserPlus />} title={t("siteSettings.allow_registration.label")} description={t("siteSettings.allow_registration.description")} />
                <div className="@container">
                    <Segmented
                        fullWidth
                        size="sm"
                        aria-label={t("siteSettings.allow_registration.label")}
                        value={mode}
                        onChange={(v) => void pick(v)}
                        options={REGISTRATION_MODES.map((m) => ({ value: m, label: t(MODE_KEY[m].label) }))}
                    />
                </div>
                <div className="space-y-2 rounded-lg bg-surface p-3.5 text-sm leading-relaxed">
                    <p className="text-foreground">{t(MODE_KEY[mode].hint)}</p>
                    <p className="text-muted-foreground">{t("registrations.mode.always")}</p>
                    {mode === "approval" && waiting > 0 && (
                        <Link href="/tunnels/admin/users" prefetch={false} className="inline-flex items-center gap-1 text-foreground underline underline-offset-2">
                            {t("registrations.mode.waiting", { count: waiting })} <ArrowRight size={13} className="opacity-60" aria-hidden />
                        </Link>
                    )}
                </div>
                <p className="flex flex-wrap gap-1.5">
                    {REGISTRATION_KEYS.map((k) => (
                        <span key={k} className="inline-block rounded-md bg-muted px-1.5 py-px font-mono text-xs text-muted-foreground/80">
                            {k}
                        </span>
                    ))}
                </p>
            </div>
        </section>
    );
}
