"use client";

/**
 * token 的到期欄位（個人 token 與機器 token 的建立對話框共用）：7 / 30 / 90 天 / 1 年 / 自選 / 不會到期，站台設了最長
 * 效期或關掉「可以不到期」就只剩範圍內的選項並說明原因。選「不會到期」要先讀風險說明並勾選確認。往上回報要送給後端
 * 的 `expires_at`；還不能送（日期不合法、還沒勾確認）= undefined。
 * The expiry field shared by the personal and the machine token dialogs: 7 / 30 / 90 days / 1 year / a date / never,
 * narrowed (with the reason) by the site's lifetime or its "may never expire" switch. "Never" shows what it risks and
 * needs a tick. Reports the `expires_at` to send; undefined while it cannot be sent yet.
 */
import React, { useEffect, useState } from "react";
import { TriangleAlert } from "lucide-react";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { Section } from "@/components/ui/section";
import { useI18n } from "@/lib/i18n";
import { addDays } from "@/lib/keyExpiry";
import { UNUSED_DAYS, tokenExpiryPresets, tokenExpiryValue, type TokenExpiryPreset, type TokenLimits } from "@/lib/apiTokens";
import type { TranslationKey } from "@/locales/en";

const PRESET_LABEL: Record<TokenExpiryPreset, TranslationKey> = {
    "7": "tokens.expiry7",
    "30": "tokens.expiry30",
    "90": "tokens.expiry90",
    "365": "tokens.expiry365",
    custom: "tokens.expiryCustom",
    never: "tokens.expiryNever",
};

export function TokenExpiryField({ limits, onChange, error }: { limits: TokenLimits | null; onChange: (expiresAt: string | undefined) => void; error?: string }) {
    const { t } = useI18n();
    const [preset, setPreset] = useState<TokenExpiryPreset>("30");
    const [customDate, setCustomDate] = useState("");
    // 選了「不會到期」要勾過確認。/ "Never" needs the tick.
    const [neverOk, setNeverOk] = useState(false);
    const maxDays = limits?.max_days ?? 0;
    // 規則還沒載到之前不給「不會到期」（寧可晚一點出現，也不要給了又收回）；舊後端沒有 `allow_never`：照最長效期判斷。
    // Until the rules load "never" is not offered (better late than offered and taken back); an older backend has no `allow_never`: go by the lifetime.
    const allowNever = limits !== null && (limits.allow_never ?? maxDays === 0);
    const presets = tokenExpiryPresets(maxDays, allowNever);
    // 站台的上限比現在選的短：退到範圍內最長的那個。/ The site's limit is shorter than the choice: fall back to the longest one inside it.
    const chosen: TokenExpiryPreset = presets.includes(preset) ? preset : (presets.filter((p) => p !== "custom" && p !== "never").at(-1) ?? "custom");
    const expiresAt = tokenExpiryValue(chosen, customDate, new Date(), maxDays, allowNever);
    const ready = chosen === "never" && !neverOk ? undefined : expiresAt;
    useEffect(() => {
        onChange(ready);
    }, [ready, onChange]);
    return (
        <Section as="h2" title={t("tokens.expiry")} description={maxDays > 0 ? `${t("tokens.expiryHint")} ${t("tokens.expiryLimit", { days: maxDays })}` : limits !== null && !allowNever ? `${t("tokens.expiryHint")} ${t("tokens.expiryNoNever")}` : t("tokens.expiryHint")}>
            {/* 窄的時候排成三欄（六個選項擠一列會把字折成三行）；用 container query，放大顯示時也對。
                Three columns when narrow (six choices in one row fold their labels into three lines); a container query, so it also holds at larger display sizes. */}
            <div className="@container">
                <Segmented
                    fullWidth
                    size="sm"
                    aria-label={t("tokens.expiry")}
                    value={chosen}
                    onChange={(p) => {
                        setPreset(p);
                        setNeverOk(false);
                    }}
                    options={presets.map((p) => ({ value: p, label: t(PRESET_LABEL[p]) }))}
                    className={presets.length > 4 ? "@max-md:grid-flow-row @max-md:grid-cols-3" : undefined}
                />
            </div>
            {chosen === "custom" && (
                <Field
                    label={t("tokens.expiryDate")}
                    error={customDate && expiresAt === undefined ? (maxDays > 0 ? t("tokens.expiryInvalidLimit", { days: maxDays }) : t("tokens.expiryInvalid")) : error}
                >
                    <Input type="date" value={customDate} min={addDays(1)} max={maxDays > 0 ? addDays(maxDays) : undefined} onChange={(e) => setCustomDate(e.target.value)} className="w-auto" />
                </Field>
            )}
            {chosen === "never" && (
                <Callout tone="warning" icon={<TriangleAlert />} title={t("tokens.neverWarningTitle")} data-testid="token-never-warning">
                    <p>{t("tokens.neverWarning")}</p>
                    <p className="mt-1">{t("tokens.neverNotice", { days: limits?.unused_days ?? UNUSED_DAYS })}</p>
                    <label className="mt-2 flex cursor-pointer items-start gap-2 text-foreground">
                        <input type="checkbox" className="mt-1 accent-primary" checked={neverOk} onChange={(e) => setNeverOk(e.target.checked)} data-testid="token-never-confirm" />
                        <span>{t("tokens.neverConfirm")}</span>
                    </label>
                </Callout>
            )}
            {chosen !== "custom" && error && <p className="text-xs text-destructive">{error}</p>}
        </Section>
    );
}
