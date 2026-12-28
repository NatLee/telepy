"use client";

/**
 * 偏好設定「安全性」分頁的「密碼」：一行狀態 + 按鈕，表單在對話框裡（分頁本身已經很長，不再攤開一張表單）。
 * 有密碼 → 改密碼（目前的密碼 + 新密碼 + 是否登出其他瀏覽器）；沒有密碼（Google / passkey / 單一登入）→ 設第一個密碼
 * （不問目前的密碼，改用第二因素，或由登入的提供者確認是本人）；由身分提供者管理的帳號只顯示說明。邏輯在 hooks/usePasswordForm.ts。
 * `PasswordFormFields` 也給兩步驟關卡的「換掉臨時密碼」用。
 * The Security tab's "Password": one status line + a button; the form lives in a dialog (the tab is long already).
 * With a password → change it (current + new + sign out other browsers); without (Google / passkey / SSO) → set a
 * first one (no current field; a second factor or the sign-in provider's confirmation instead); an account an identity
 * provider manages only gets a note. Logic in hooks/usePasswordForm.ts. `PasswordFormFields` also serves the enrolment
 * gate's "replace the temporary password" step.
 */
import React, { useEffect, useRef, useState } from "react";
import { KeyRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Modal } from "@/components/ui/Modal";
import { SectionHeading } from "@/components/ui/section";
import { Switch } from "@/components/ui/switch";
import { useToast } from "@/components/ui/Toast";
import { PasswordInput } from "@/components/auth/PasswordInput";
import { NewPasswordFields } from "@/components/passwords/NewPasswordFields";
import { usePasswordForm, type PasswordBlock, type PasswordForm, type PasswordFormMode } from "@/hooks/usePasswordForm";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { managedNote } from "@/lib/passwordReset";

/** 表單不能用時的說明。/ The note shown when the form cannot be used. */
export function PasswordBlockNote({ block }: { block: PasswordBlock }) {
    const { t } = useI18n();
    return <Callout tone="info">{managedNote(t, block)}</Callout>;
}

/**
 * 表單的欄位（不含送出鈕）：目前的密碼（有的話）、隱藏的帳號欄位（給密碼管理器）、新密碼 + 確認、登出其他瀏覽器、錯誤。
 * The form's fields (without the submit button): current password when there is one, a hidden username for password
 * managers, the new password + confirmation, sign out other browsers, the error.
 */
export function PasswordFormFields({
    form,
    username,
    idPrefix,
    large = false,
    currentLabel,
    showSignOut = true,
    autoFocus = false,
}: {
    form: PasswordForm;
    username: string;
    idPrefix: string;
    large?: boolean;
    currentLabel?: string;
    showSignOut?: boolean;
    autoFocus?: boolean;
}) {
    const { t } = useI18n();
    const s = form.state;
    if (s.blocked) return <PasswordBlockNote block={s.blocked} />;
    return (
        <div className={large ? "space-y-5" : "space-y-4"}>
            {/* 密碼管理器靠它知道這是哪個帳號的密碼。/ Lets password managers know whose password this is. */}
            <input type="text" name="username" autoComplete="username" value={username} readOnly hidden aria-hidden />
            {s.needsCurrent && (
                <Field label={currentLabel ?? t("password.current")} error={s.wrongCurrent ? s.error : undefined}>
                    <PasswordInput
                        id={`${idPrefix}-current`}
                        required
                        autoFocus={autoFocus}
                        autoComplete="current-password"
                        value={s.current}
                        onChange={(e) => s.setCurrent(e.target.value)}
                        disabled={s.busy}
                        className={large ? "h-11" : undefined}
                    />
                </Field>
            )}
            <NewPasswordFields
                idPrefix={idPrefix}
                large={large}
                autoFocus={autoFocus && !s.needsCurrent}
                password={s.password}
                onPasswordChange={s.setPassword}
                confirm={s.confirm}
                onConfirmChange={s.setConfirm}
                username={username}
                current={s.needsCurrent ? s.current : null}
                disabled={s.busy}
            />
            {showSignOut && (
                <div>
                    <Switch size="sm" checked={s.signOutOthers} onCheckedChange={s.setSignOutOthers} disabled={s.busy}>
                        <span className="text-sm text-foreground">{t("password.signOutOthers")}</span>
                    </Switch>
                    <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("password.signOutOthersHint")}</p>
                </div>
            )}
            {s.error && !s.wrongCurrent && <Callout tone="danger">{s.error}</Callout>}
        </div>
    );
}

export function ChangePasswordSection() {
    const { t } = useI18n();
    const { user, fetchUserProfile } = useAuth();
    const { showSuccess } = useToast();
    const [open, setOpen] = useState(false);
    // 頁面可能開很久了，這中間管理員開或關了提供者，密碼由誰管就變了：分頁一打開就重讀。（context 的這個函式每次 render 都是新的，
    // 放進相依會一直讀，所以放在 ref。）/ The page may have been open for long, and with a provider switched on or off meanwhile the
    // password is somebody else's to manage: read again as the tab opens. (The context's function is a new one on every
    // render; as a dependency it would read without end, hence the ref.)
    const readAgain = useRef(fetchUserProfile);
    useEffect(() => {
        void readAgain.current();
    }, []);
    // 由身分提供者管理：只說明，不給按鈕。/ An identity provider manages it: a note, no button.
    const managed = user?.password_managed_by;
    // 舊後端沒有這個欄位：當作有密碼。/ An older backend lacks the field: assume a password.
    const has = user?.has_password !== false;
    const mode: PasswordFormMode = has ? "change" : "first";
    const username = user?.username ?? "";
    const form = usePasswordForm({
        mode,
        username,
        onDone: async (signedOut) => {
            setOpen(false);
            const done = has ? t("password.changedToast") : t("password.setToast");
            showSuccess(signedOut > 0 ? `${done} ${t("password.signedOutOthersToast", { count: signedOut })}` : done);
            await fetchUserProfile();
        },
    });

    const close = () => {
        // 打開之後才改由提供者管理：重讀，這裡就換成說明。/ Managed since the page was read: read it again, and the note takes over.
        if (form.state.blocked) void fetchUserProfile();
        form.reset();
        setOpen(false);
    };

    return (
        <section className="space-y-3">
            <SectionHeading
                icon={<KeyRound />}
                title={t("password.title")}
                description={has ? t("password.descriptionHas") : t("password.descriptionNone")}
                action={
                    managed ? undefined : (
                        <Button type="button" size="sm" variant="outline" onClick={() => setOpen(true)}>
                            {has ? t("password.change") : t("password.setFirst")}
                        </Button>
                    )
                }
            />
            {managed && <PasswordBlockNote block={managed} />}

            <Modal
                isOpen={open}
                onClose={close}
                title={has ? t("password.changeTitle") : t("password.setFirstTitle")}
                description={has ? undefined : t("password.setFirstDescription")}
                icon={<KeyRound />}
                size="md"
                isLoading={form.state.busy}
                footer={
                    <>
                        <Button type="button" variant="outline" onClick={close}>
                            {form.state.blocked ? t("common.close") : t("common.cancel")}
                        </Button>
                        {!form.state.blocked && (
                            <Button type="submit" form="own-password-form" disabled={!form.state.canSubmit}>
                                {has ? t("password.change") : t("password.setFirst")}
                            </Button>
                        )}
                    </>
                }
            >
                <form id="own-password-form" onSubmit={form.submit}>
                    <PasswordFormFields form={form} username={username} idPrefix="own-password" autoFocus />
                </form>
            </Modal>
            {form.reauthDialog}
        </section>
    );
}
