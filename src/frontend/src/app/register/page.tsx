"use client";

/**
 * 註冊頁：登入頁的「建立帳號」連到這裡。外框照登入頁的樣子（一般 / 低調 / Tapi）；還不知道樣子時只畫空的外框
 * （SignInPending），所以靜態 HTML 不會有產品介紹。註冊關閉就只說「請管理員建立帳號」；要核准時送出的是一個申請，
 * 開放時直接建好。邏輯在 hooks/useRegister，規則在 lib/registration。
 * The sign-up page, linked from the sign-in page's "Create an account". The frame follows the sign-in page's look
 * (standard / discreet / Tapi); until the look is known it paints the empty frame (SignInPending), so the static HTML
 * carries no product copy. Closed = only "ask an administrator"; with approval the form sends a request, open creates
 * the account at once. Logic in hooks/useRegister, rules in lib/registration.
 */
import React from "react";
import Link from "next/link";
import { ArrowRight, CircleCheck, Hourglass, RotateCw, UserPlus, UserX, WifiOff } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { AuthHeading, AuthShell, AuthSpinner } from "@/components/auth/AuthShell";
import { FlowSteps } from "@/components/auth/AuthPanels";
import { DiscreetShell, SignInPending } from "@/components/auth/DiscreetShell";
import { TapiShell } from "@/components/auth/TapiShell";
import { NewPasswordFields } from "@/components/passwords/NewPasswordFields";
import { useRegister, type RegisterPhase } from "@/hooks/useRegister";
import { useSignInLook } from "@/hooks/useSignInLook";
import { useI18n } from "@/lib/i18n";
import { USERNAME_MAX, badUsernameChars, type UsernameProblem } from "@/lib/createUser";
import { trimLikeRust } from "@/lib/passwordRules";
import { NOTE_MAX, noteLength, signInHref, type RegistrationMode } from "@/lib/registration";
import type { TranslationKey } from "@/locales/en";
import { cn } from "@/lib/utils";

type Register = ReturnType<typeof useRegister>;

const NAME_KEY: Record<Exclude<UsernameProblem, "empty" | "taken">, TranslationKey> = {
    space: "createUser.name.space",
    chars: "createUser.name.chars",
    dash: "createUser.name.dash",
    too_long: "createUser.name.tooLong",
};

export default function RegisterPage() {
    const look = useSignInLook();
    const register = useRegister();
    if (!look) return <SignInPending />;
    const body = <RegisterBody register={register} />;
    if (look.style === "discreet") return <DiscreetShell message={look.message}>{body}</DiscreetShell>;
    if (look.style === "tapi") return <TapiShell scene="tea" message={look.message}>{body}</TapiShell>;
    return <AuthShell aside={<SignUpSteps mode={register.state.mode} phase={register.state.phase} />}>{body}</AuthShell>;
}

/**
 * 一般樣子的左側：要核准時三步（填表 ─ 管理員核准 ─ 登入），開放時兩步，目前在哪一步跟著結果走。
 * The standard look's side panel: three steps with approval (fill in ─ an administrator approves ─ sign in), two when
 * open; the current one follows the result.
 */
function SignUpSteps({ mode, phase }: { mode: RegistrationMode | null; phase: RegisterPhase }) {
    const { t } = useI18n();
    const approval = mode !== "open";
    const steps = [
        { title: t("signUp.steps.form"), body: t(approval ? "signUp.steps.formBodyApproval" : "signUp.steps.formBody") },
        ...(approval ? [{ title: t("signUp.steps.review"), body: t("signUp.steps.reviewBody") }] : []),
        { title: t("signUp.steps.signIn"), body: t(approval ? "signUp.steps.signInBodyApproval" : "signUp.steps.signInBody") },
    ];
    const current = phase === "pending" ? 1 : phase === "created" ? steps.length - 1 : 0;
    return (
        <div>
            <h2 className="text-3xl font-semibold leading-tight tracking-tight xl:text-4xl">{t("signUp.panelTitle")}</h2>
            <p className="mt-4 text-base leading-relaxed text-muted-foreground">{t(approval ? "signUp.panelBodyApproval" : "signUp.panelBody")}</p>
            <div className="mt-10">
                <FlowSteps steps={steps} current={current} />
            </div>
        </div>
    );
}

/** 一個結果畫面：圖示、標題、說明、按鈕。/ A result screen: icon, title, text, buttons. */
function Outcome({ icon, tone = "neutral", title, description, children }: { icon: React.ReactNode; tone?: "neutral" | "success" | "warning"; title: string; description: string; children: React.ReactNode }) {
    return (
        <>
            <AuthHeading
                badge={
                    <span
                        className={cn(
                            "mb-4 grid size-11 place-items-center rounded-xl",
                            tone === "success" ? "bg-success/12 text-success" : tone === "warning" ? "bg-warning/12 text-warning" : "bg-muted text-muted-foreground",
                        )}
                    >
                        {icon}
                    </span>
                }
                title={title}
                description={description}
            />
            <div className="flex flex-col gap-3">{children}</div>
        </>
    );
}

function BackToSignIn({ variant = "default", username, label }: { variant?: "default" | "outline" | "ghost"; username?: string; label?: string }) {
    const { t } = useI18n();
    return (
        <Button asChild className="h-11 w-full" size="lg" variant={variant}>
            <Link href={username ? signInHref(username) : "/login"}>{label ?? t("signUp.toSignIn")}</Link>
        </Button>
    );
}

function RegisterBody({ register }: { register: Register }) {
    const { t } = useI18n();
    const { state, actions } = register;
    const { phase, mode, done } = state;

    if (phase === "checking") {
        return (
            <p className="flex items-center gap-2 text-sm text-muted-foreground" role="status">
                <AuthSpinner />
                {t("signUp.checking")}
            </p>
        );
    }
    if (phase === "closed") {
        return (
            <Outcome icon={<UserX size={22} />} title={t("signUp.closedTitle")} description={t("signUp.closedBody")}>
                <BackToSignIn />
            </Outcome>
        );
    }
    if (phase === "unknown") {
        return (
            <Outcome icon={<WifiOff size={22} />} title={t("signUp.unknownTitle")} description={t("signUp.unknownBody")}>
                <Button type="button" variant="outline" className="h-11 w-full" size="lg" onClick={actions.retry}>
                    <RotateCw size={16} />
                    {t("signUp.retry")}
                </Button>
                <BackToSignIn variant="ghost" />
            </Outcome>
        );
    }
    if (phase === "created" && done) {
        return (
            <Outcome icon={<CircleCheck size={22} />} tone="success" title={t("signUp.createdTitle")} description={t("signUp.createdBody", { user: done.username })}>
                <BackToSignIn username={done.username} label={t("signUp.signInNow")} />
            </Outcome>
        );
    }
    if (phase === "pending" && done) {
        return (
            <Outcome icon={<Hourglass size={22} />} tone="warning" title={t("signUp.pendingTitle")} description={t("signUp.pendingBody", { user: done.username })}>
                <p className="rounded-lg bg-surface p-3.5 text-sm leading-relaxed text-muted-foreground">{t("signUp.pendingNext")}</p>
                <BackToSignIn variant="outline" username={done.username} />
            </Outcome>
        );
    }
    return <SignUpForm register={register} approval={mode === "approval"} />;
}

function SignUpForm({ register, approval }: { register: Register; approval: boolean }) {
    const { t } = useI18n();
    const { state, actions } = register;
    const { username, password, confirm, email, note, nameTouched, emailTouched, problems, errors, busy, ready } = state;

    // 名稱的規則只在打了不能用的字時才說；結尾的 - 可能還在打字，離開欄位才說。
    // The name's rule only when a character is refused; a trailing dash may be mid-typing, so on blur.
    const nameError = (() => {
        if (errors.username) return errors.username;
        const p = problems.username;
        if (!p || p === "empty" || p === "taken" || (p === "dash" && !nameTouched)) return null;
        return t(NAME_KEY[p], { chars: badUsernameChars(username).slice(0, 6).join(" "), n: USERNAME_MAX });
    })();
    const emailError = errors.email ?? (problems.email && emailTouched ? t("createUser.err.emailInvalid") : null);
    const noteCount = noteLength(note);

    return (
        <>
            <AuthHeading
                badge={
                    <span className="mb-4 grid size-11 place-items-center rounded-xl bg-primary/12 text-primary ring-1 ring-inset ring-primary/25">
                        <UserPlus size={22} />
                    </span>
                }
                title={t("signUp.title")}
                description={t(approval ? "signUp.subtitleApproval" : "signUp.subtitle")}
            />
            <form onSubmit={actions.submit} noValidate className="space-y-5">
                {/* id 跟登入頁一樣：Tapi 版的 Tapi 會跟著焦點換表情。/ Same ids as the sign-in form, so the Tapi look's moods follow. */}
                <Field id="login-username" label={t("login.username")} error={nameError}>
                    <Input
                        type="text"
                        required
                        autoFocus
                        autoComplete="username"
                        autoCapitalize="none"
                        spellCheck={false}
                        value={username}
                        onChange={(e) => actions.setUsername(e.target.value)}
                        onBlur={() => actions.setNameTouched(true)}
                        className="h-11"
                        placeholder={t("signUp.namePlaceholder")}
                        disabled={busy}
                    />
                </Field>

                <NewPasswordFields
                    idPrefix="login"
                    large
                    password={password}
                    onPasswordChange={actions.setPassword}
                    confirm={confirm}
                    onConfirmChange={actions.setConfirm}
                    username={trimLikeRust(username)}
                    label={t("login.password")}
                    disabled={busy}
                />
                {errors.password && (
                    <p className="-mt-3 text-xs leading-relaxed text-destructive" role="alert">
                        {errors.password}
                    </p>
                )}

                <Field label={t("createUser.email.label")} addon={t("createUser.optional")} error={emailError} hint={emailError ? undefined : t(approval ? "signUp.emailHintApproval" : "signUp.emailHint")}>
                    <Input
                        type="email"
                        autoComplete="email"
                        spellCheck={false}
                        value={email}
                        onChange={(e) => actions.setEmail(e.target.value)}
                        onBlur={() => actions.setEmailTouched(true)}
                        className="h-11"
                        placeholder="alice@example.com"
                        disabled={busy}
                    />
                </Field>

                {approval && (
                    <Field
                        label={t("signUp.noteLabel")}
                        addon={
                            <span className={cn("tabular-nums", noteCount >= NOTE_MAX && "text-warning")}>
                                {t("createUser.optional")} · {noteCount} / {NOTE_MAX}
                            </span>
                        }
                        hint={t("signUp.noteHint")}
                    >
                        <Textarea value={note} onChange={(e) => actions.setNote(e.target.value)} rows={3} placeholder={t("signUp.notePlaceholder")} disabled={busy} />
                    </Field>
                )}

                {errors.general && (
                    <Callout tone="danger" role="alert">
                        {errors.general}
                    </Callout>
                )}

                <Button type="submit" disabled={!ready} className="h-11 w-full font-semibold" size="lg">
                    {busy ? (
                        <>
                            <AuthSpinner />
                            {t("signUp.sending")}
                        </>
                    ) : (
                        <>
                            {t(approval ? "signUp.submitApproval" : "signUp.submit")}
                            <ArrowRight size={16} />
                        </>
                    )}
                </Button>
            </form>
            <p className="mt-6 text-center text-sm text-muted-foreground">
                {t("signUp.haveAccount")}{" "}
                <Link href="/login" prefetch={false} className="text-foreground underline underline-offset-2 hover:text-primary">
                    {t("signUp.signInLink")}
                </Link>
            </p>
        </>
    );
}
