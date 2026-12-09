"use client";

/**
 * 個人金鑰的到期欄位（新增與詳細資訊的「編輯」共用，比照 token 的 `TokenExpiryField`）：一排選項——30 / 90 / 180 天 /
 * 1 年 / 自選日期 / 不到期。「不到期」是明講的一個選項：選了就在下面說它的風險（不必打勾，只是提醒）。站台設了最長效期
 * 時沒有「不到期」，比上限長的天數也不出現，多一個「N 天（上限）」，並在標題旁說明原因。選項與要送的值在
 * `lib/keyExpiry.ts`；這裡只管畫面，選了什麼由外面保存。
 * The expiry field for a personal key (shared by the add dialog and the details' Edit tab; modelled on the tokens'
 * `TokenExpiryField`): one row of choices — 30 / 90 / 180 days / 1 year / a date / never. "Never" is a choice in its
 * own words: picking it shows what it risks underneath (no tick, a reminder). Under a site limit there is no "never",
 * the lifetimes past the limit go, "N days (the limit)" is added, and the reason sits beside the title. The choices
 * and the value to send live in `lib/keyExpiry.ts`; this only draws them, the caller keeps what was picked.
 */
import React from "react";
import { TriangleAlert } from "lucide-react";
import { Callout } from "@/components/ui/callout";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { useI18n } from "@/lib/i18n";
import { addDays, KEY_SOON_DAYS, keyExpiryChoices, lastKeyDate, type KeyExpiryChoice, type KeyLimits } from "@/lib/keyExpiry";

export function KeyExpiryField({
    id,
    label,
    limits,
    choice,
    customDate,
    onChoice,
    onCustomDate,
    hint,
    error,
    warnNever = true,
    untouched = false,
}: {
    id: string;
    label: string;
    /** 站台的規則；null = 還沒讀到（當成沒有上限，伺服器仍會把關）。/ The site's rule; null = not read yet (treated as no limit; the server still checks). */
    limits: KeyLimits | null;
    /** 目前選的；不在這個站台的選項裡時沒有一格亮著（例如上限設定之前就不到期的金鑰）。/ The current choice; none is lit when the site does not offer it. */
    choice: KeyExpiryChoice;
    customDate: string;
    onChoice: (choice: KeyExpiryChoice) => void;
    onCustomDate: (date: string) => void;
    hint?: React.ReactNode;
    error?: React.ReactNode;
    /** 選「不到期」時說明風險。/ Say what "never" risks while it is the choice. */
    warnNever?: boolean;
    /**
     * 顯示的是存著的效期、還沒人動過（詳細資訊的「編輯」）：日期不檢查、也不限範圍——存著的日期可以在現在的上限之外
     * （上限是後來才設的，或它就是用滿上限的那一天）。
     * What shows is the saved expiry, not yet changed (the details' Edit tab): the date is neither checked nor bounded —
     * a saved date may lie outside today's limit (the limit came later, or it is the very day the whole lifetime ends).
     */
    untouched?: boolean;
}) {
    const { t } = useI18n();
    const maxDays = limits?.max_days ?? 0;
    const choices = keyExpiryChoices(maxDays);
    const text = (c: KeyExpiryChoice) =>
        c === "max" ? t("keys.expiry.max", { days: maxDays }) : c === "custom" ? t("keys.expiry.custom") : c === "never" ? t("keys.expiry.never") : t(`keys.expiry.d${c}`);
    // 最早明天；上限只有 1 天時最晚也只到今天，那就從今天起。/ From tomorrow; under a 1-day limit the last date is today, so from today.
    const first = addDays(maxDays === 1 ? 0 : 1);
    const last = lastKeyDate(maxDays);
    const dateInvalid = !untouched && choice === "custom" && customDate !== "" && (customDate < first || (last !== undefined && customDate > last));
    return (
        <div className="space-y-2" role="group" aria-labelledby={`${id}-label`}>
            <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
                <span id={`${id}-label`} className="text-sm text-foreground">{label}</span>
                {maxDays > 0 && <span className="text-xs text-muted-foreground">{t("keys.expiry.limit", { days: maxDays })}</span>}
            </div>
            {/* 窄的時候六個選項排成三欄（擠在一列會把字折成好幾行）；container query，放大顯示時也對。
                Six choices take three columns when narrow (one row would fold the labels); a container query, so it holds at larger display sizes too. */}
            <div className="@container">
                <Segmented
                    fullWidth
                    size="sm"
                    aria-label={label}
                    value={choice}
                    onChange={onChoice}
                    options={choices.map((c) => ({ value: c, label: text(c) }))}
                    className={choices.length > 4 ? "@max-lg:grid-flow-row @max-lg:grid-cols-3" : choices.length > 2 ? "@max-xs:grid-flow-row @max-xs:grid-cols-2" : undefined}
                />
            </div>
            {choice === "custom" && (
                <Input
                    id={id}
                    type="date"
                    value={customDate}
                    min={untouched ? undefined : first}
                    max={untouched ? undefined : last}
                    onChange={(e) => onCustomDate(e.target.value)}
                    aria-label={t("keys.expiry.date")}
                    aria-invalid={dateInvalid || !!error}
                    className="h-9 w-44"
                />
            )}
            {choice === "never" && warnNever && maxDays <= 0 && (
                <Callout tone="warning" icon={<TriangleAlert />} title={t("keys.expiry.neverTitle")} data-testid="key-never-warning">
                    {t("keys.expiry.neverBody", { days: limits?.soon_days ?? KEY_SOON_DAYS })}
                </Callout>
            )}
            {error ? (
                <p className="text-xs leading-relaxed text-destructive" role="alert">{error}</p>
            ) : dateInvalid ? (
                <p className="text-xs leading-relaxed text-destructive" role="alert">{maxDays > 0 ? t("keys.expiry.dateInvalidLimit", { days: maxDays }) : t("keys.expiry.dateInvalid")}</p>
            ) : hint ? (
                <p className="text-xs leading-relaxed text-muted-foreground">{hint}</p>
            ) : null}
        </div>
    );
}
