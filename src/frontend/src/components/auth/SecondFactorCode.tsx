"use client";

/**
 * 第二因素的代碼欄：驗證器 App 的 6 位數，或一組復原碼。帳號兩種都有時上面是切換鈕；只有一種（設了 passkey、沒設驗證器）
 * 時沒有東西可切換，上面就是這一欄的名字，不是一顆按不出變化的按鈕。登入的第二步與「確認是你本人」共用。
 * The field for a second factor's code: six digits from the authenticator app, or a recovery code. An account with both gets a
 * switch above it; with one (a passkey and no authenticator app) there is nothing to switch, so the field's own name stands
 * there and not a button that changes nothing. Shared by the sign-in's second step and "Confirm it's you".
 */
import React from "react";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { CodeKind } from "@/lib/mfa";

interface SecondFactorCodeProps {
    kinds: readonly CodeKind[];
    kind: CodeKind;
    onKind: (kind: CodeKind) => void;
    code: string;
    onCode: (code: string) => void;
    autoFocus?: boolean;
    /** 輸入框的大小與字距（登入頁的比較大）。/ The box's size and letter spacing (larger on the sign-in page). */
    inputClassName?: string;
    /** 跟輸入框同一列的送出鈕。/ A submit button in the same row as the box. */
    action?: React.ReactNode;
}

export function SecondFactorCode({ kinds, kind, onKind, code, onCode, autoFocus, inputClassName, action }: SecondFactorCodeProps) {
    const { t } = useI18n();
    const onceId = React.useId();
    const name = (k: CodeKind) => t(k === "totp" ? "security.codeTotp" : "security.codeRecovery");
    const once = kind === "recovery_code" ? t("security.codeRecoveryOnce") : undefined;
    const box = (
        <CodeBox
            autoFocus={autoFocus}
            value={code}
            onChange={(e) => onCode(e.target.value)}
            inputMode={kind === "totp" ? "numeric" : "text"}
            autoComplete="one-time-code"
            placeholder={kind === "totp" ? t("security.codeTotpPlaceholder") : "xxxx-xxxx-xxxx"}
            className={cn("font-mono placeholder:font-sans placeholder:text-sm placeholder:tracking-normal", inputClassName)}
            action={action}
        />
    );
    if (kinds.length < 2) {
        return (
            <Field label={name(kind)} hint={once}>
                {box}
            </Field>
        );
    }
    return (
        <div className="space-y-2.5">
            <Segmented
                fullWidth
                size="sm"
                aria-label={t("security.codeKind")}
                options={kinds.map((k) => ({ value: k, label: name(k) }))}
                value={kind}
                // 再按一次已經選著的不算換：打到一半的代碼留著。/ Pressing the chosen one again is no change: what is typed stays.
                onChange={(k) => k !== kind && onKind(k)}
            />
            <div className="space-y-1.5">
                {React.cloneElement(box, { "aria-label": name(kind), "aria-describedby": once && onceId })}
                {once && <p id={onceId} className="text-xs leading-relaxed text-muted-foreground">{once}</p>}
            </div>
        </div>
    );
}

/**
 * `Field` 把 id 與說明交給它的子元件：在這裡轉給輸入框，不是外面那一列。放不下一整組復原碼時（窄的手機、放大的字），送出鈕
 * 換到下一行並撐滿。
 * `Field` hands its child the id and the description: passed on to the box, not to the row around it. Where a whole recovery
 * code wouldn't fit (a narrow phone, enlarged text) the submit button goes to a line of its own and fills it.
 */
function CodeBox({ action, className, ...input }: React.ComponentProps<typeof Input> & { action?: React.ReactNode }) {
    if (!action) return <Input className={className} {...input} />;
    return (
        <div className="flex flex-wrap gap-2">
            <Input className={cn("w-auto min-w-44 flex-[999]", className)} {...input} />
            <div className="grid grow">{action}</div>
        </div>
    );
}
