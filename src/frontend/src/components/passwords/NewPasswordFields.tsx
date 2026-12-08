"use client";

/**
 * 新密碼的欄位：密碼 + 強度條 + 規則清單（字數、不能是帳號名稱、跟目前的不同）+ 再輸入一次。規則來自 lib/passwordRules，
 * 跟後端同一套。首次設定頁、重設連結頁、自己改密碼、第一次登入要換的臨時密碼都用它；管理員的臨時密碼對話框只用上半部
 * （`onConfirmChange` 不給就沒有確認欄）。回傳兩個區塊（fragment），間距由外層決定。
 * New-password fields: password + strength meter + rule list (length, not the username, different from the current
 * one) + confirmation. Rules come from lib/passwordRules, the backend's rule set. Used by the first-run page, the
 * reset-link page, changing your own password and replacing a temporary one; the admin's temporary-password dialog
 * uses the top half only (no `onConfirmChange` = no confirmation field). Returns two blocks; the parent spaces them.
 */
import React from "react";
import { Check, Circle, X } from "lucide-react";
import { Label } from "@/components/ui/label";
import { PasswordInput } from "@/components/auth/PasswordInput";
import { useI18n } from "@/lib/i18n";
import { MAX_PASSWORD_LENGTH, MIN_PASSWORD_LENGTH, passwordChecks, passwordStrength } from "@/lib/passwordRules";
import type { TranslationKey } from "@/locales/en";
import { cn } from "@/lib/utils";

const STRENGTH: Record<1 | 2 | 3, { label: TranslationKey; bar: string; text: string }> = {
    1: { label: "password.strengthWeak", bar: "bg-destructive", text: "text-destructive" },
    2: { label: "password.strengthModerate", bar: "bg-warning", text: "text-warning" },
    3: { label: "password.strengthStrong", bar: "bg-success", text: "text-success" },
};

type RuleState = "ok" | "failed" | "pending";

/** 規則的一列：未輸入是灰圈、通過是勾、違反（例如太長）是叉。/ One rule: grey circle until typed, a check once met, a cross when broken. */
export function PasswordRule({ state, touched, children }: { state: RuleState; touched: boolean; children: React.ReactNode }) {
    return (
        <li
            className={cn(
                "flex items-center gap-2 transition-colors",
                state === "ok" ? "text-success" : state === "failed" ? "text-destructive" : touched ? "text-foreground" : "text-muted-foreground",
            )}
        >
            {state === "ok" ? (
                <Check size={14} strokeWidth={2.5} className="shrink-0" />
            ) : state === "failed" ? (
                <X size={14} strokeWidth={2.5} className="shrink-0" />
            ) : (
                <Circle size={14} className="shrink-0 text-muted-foreground/60" />
            )}
            {children}
        </li>
    );
}

/** 三格強度條 + 標籤。/ The three-segment strength meter with its label. */
export function StrengthMeter({ password }: { password: string }) {
    const { t } = useI18n();
    const strength = passwordStrength(password);
    return (
        <div className="flex items-center gap-3 pt-1" aria-live="polite">
            <div className="grid flex-1 grid-cols-3 gap-1.5">
                {[1, 2, 3].map((level) => (
                    <span
                        key={level}
                        className={cn("h-1 rounded-full transition-colors duration-300", strength >= level ? STRENGTH[strength as 1 | 2 | 3].bar : "bg-muted")}
                    />
                ))}
            </div>
            <span className={cn("w-16 text-right text-xs font-medium", strength ? STRENGTH[strength as 1 | 2 | 3].text : "text-muted-foreground")}>
                {strength ? t(STRENGTH[strength as 1 | 2 | 3].label) : ""}
            </span>
        </div>
    );
}

/** 規則清單（給沒有確認欄的地方單獨用）。/ The rule list on its own (for places without a confirmation field). */
export function PasswordRules({ id, password, username, current }: { id?: string; password: string; username: string; current?: string | null }) {
    const { t } = useI18n();
    const checks = passwordChecks(password, username, current);
    const touched = password.length > 0;
    return (
        <ul id={id} className="space-y-1 text-xs">
            <PasswordRule state={checks.length === "ok" ? "ok" : checks.length === "long" ? "failed" : "pending"} touched={touched}>
                {checks.length === "long" ? t("password.ruleMax", { n: MAX_PASSWORD_LENGTH }) : t("password.ruleLength", { n: MIN_PASSWORD_LENGTH })}
            </PasswordRule>
            <PasswordRule state={checks.notUsername ? "ok" : touched && username.trim() ? "failed" : "pending"} touched={touched}>
                {t("password.ruleNotUsername")}
            </PasswordRule>
            {current ? (
                <PasswordRule state={checks.changed ? "ok" : touched ? "failed" : "pending"} touched={touched}>
                    {t("password.ruleChanged")}
                </PasswordRule>
            ) : null}
        </ul>
    );
}

export interface NewPasswordFieldsProps {
    password: string;
    onPasswordChange: (value: string) => void;
    /** 沒給 `onConfirmChange` = 不畫確認欄。/ Without `onConfirmChange` there is no confirmation field. */
    confirm?: string;
    onConfirmChange?: (value: string) => void;
    /** 帳號名稱（「不能是帳號名稱」那條）。/ The account name, for the "not the username" rule. */
    username: string;
    /** 要被換掉的密碼（有值才畫「跟目前的不同」那條）。/ The password being replaced; draws the "different" rule when set. */
    current?: string | null;
    /** 欄位 id 的前綴。/ Prefix for the field ids. */
    idPrefix: string;
    /** 登入類頁面的大欄位（h-11）。/ The tall fields of the sign-in pages. */
    large?: boolean;
    label?: string;
    placeholder?: string;
    confirmLabel?: string;
    confirmPlaceholder?: string;
    /** 標籤右邊的東西（例如「產生」）。/ Something right of the label (e.g. Generate). */
    labelAddon?: React.ReactNode;
    autoFocus?: boolean;
    disabled?: boolean;
    /** 由外面決定是否顯示密碼。/ Controlled visibility of the password. */
    visible?: boolean;
    onVisibleChange?: (visible: boolean) => void;
    /** 密碼欄位的 autoComplete（預設 new-password）。/ The password field's autoComplete (default new-password). */
    autoComplete?: string;
}

export function NewPasswordFields({
    password,
    onPasswordChange,
    confirm = "",
    onConfirmChange,
    username,
    current,
    idPrefix,
    large = false,
    label,
    placeholder,
    confirmLabel,
    confirmPlaceholder,
    labelAddon,
    autoFocus,
    disabled,
    visible,
    onVisibleChange,
    autoComplete = "new-password",
}: NewPasswordFieldsProps) {
    const { t } = useI18n();
    const passwordsMatch = confirm.length > 0 && password === confirm;
    const mismatch = confirm.length > 0 && !passwordsMatch;
    const height = large ? "h-11" : undefined;

    return (
        <>
            <div className="space-y-2">
                <div className="flex items-center justify-between gap-2">
                    <Label htmlFor={`${idPrefix}-password`}>{label ?? t("password.newPassword")}</Label>
                    {labelAddon}
                </div>
                <PasswordInput
                    id={`${idPrefix}-password`}
                    required
                    autoFocus={autoFocus}
                    disabled={disabled}
                    autoComplete={autoComplete}
                    spellCheck={false}
                    aria-describedby={`${idPrefix}-rules`}
                    value={password}
                    onChange={(e) => onPasswordChange(e.target.value)}
                    visible={visible}
                    onVisibleChange={onVisibleChange}
                    className={cn(height, visible && "font-mono")}
                    placeholder={placeholder}
                />
                <StrengthMeter password={password} />
                <PasswordRules id={`${idPrefix}-rules`} password={password} username={username} current={current} />
            </div>

            {onConfirmChange && (
                <div className="space-y-2">
                    <Label htmlFor={`${idPrefix}-confirm`}>{confirmLabel ?? t("password.confirm")}</Label>
                    <PasswordInput
                        id={`${idPrefix}-confirm`}
                        required
                        disabled={disabled}
                        autoComplete="new-password"
                        aria-invalid={mismatch || undefined}
                        aria-describedby={`${idPrefix}-confirm-hint`}
                        value={confirm}
                        onChange={(e) => onConfirmChange(e.target.value)}
                        className={height}
                        placeholder={confirmPlaceholder}
                    />
                    <p id={`${idPrefix}-confirm-hint`} className="min-h-4 text-xs font-medium" aria-live="polite">
                        {mismatch && (
                            <span className="inline-flex items-center gap-1.5 text-destructive">
                                <X size={14} strokeWidth={2.5} />
                                {t("password.mismatch")}
                            </span>
                        )}
                        {passwordsMatch && (
                            <span className="inline-flex items-center gap-1.5 text-success">
                                <Check size={14} strokeWidth={2.5} />
                                {t("password.match")}
                            </span>
                        )}
                    </p>
                </div>
            )}
        </>
    );
}
