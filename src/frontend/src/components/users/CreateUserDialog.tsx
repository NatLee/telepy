"use client";

/**
 * 「使用者」頁的「新增使用者」：帳號名稱（不能用的字才說規則）、email、第一次怎麼登入（設定連結 / Google / 臨時密碼）、
 * 是否為管理員、一開始就在哪些角色（功能權限）與群組（通道分享）。送出後同一個視窗換成結果：設定連結（只顯示這一次）、
 * 等第一次 Google 登入、或臨時密碼。不管有沒有開放註冊都能用；每個新帳號一定有一個登入方式。規則與錯誤對應在
 * lib/createUser，送出在 hooks/useCreateUser。
 * The Users page's "New user": account name (the rule shows only when a character is refused), email, how they sign
 * in the first time (a setup link / Google / a temporary password), administrator or not, and the roles (feature
 * permissions) and groups (tunnel sharing) they start in. After submitting, the same dialog shows the result: the
 * setup link (shown once), waiting for the first Google sign-in, or the temporary password. Works whether or not
 * registration is open; every new account starts with a way in. Rules and error mapping in lib/createUser, the
 * request in hooks/useCreateUser.
 */
import React, { useMemo, useState } from "react";
import Link from "next/link";
import { Check, Sparkles, UserCheck, UserPlus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { CopyButton } from "@/components/ui/CopyButton";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Modal } from "@/components/ui/Modal";
import { Segmented } from "@/components/ui/segmented";
import { LinkReady } from "@/components/passwords/LinkReady";
import { NewPasswordFields } from "@/components/passwords/NewPasswordFields";
import type { ChoiceItem } from "@/components/users/UserMemberships";
import { StartingAccess, type MembershipChoices } from "@/components/users/MembershipPick";
import { useCreateUser, useGoogleReadiness, type CreatedUser } from "@/hooks/useCreateUser";
import type { ManagedUser } from "@/hooks/useUserManagement";
import { useI18n } from "@/lib/i18n";
import { DEFAULT_LINK_SECONDS, LINK_PRESETS, TEMPORARY_PASSWORD_DAYS } from "@/lib/passwordReset";
import { generatePassword, trimLikeRust } from "@/lib/passwordRules";
import {
    FIRST_SIGN_INS,
    USERNAME_MAX,
    badUsernameChars,
    canCreate,
    cleanEmail,
    draftProblems,
    emailDomain,
    waitingEmails,
    type CreateUserDraft,
    type FirstSignIn,
    type UsernameProblem,
} from "@/lib/createUser";
import type { TranslationKey } from "@/locales/en";

const FORM_ID = "create-user-form";

const FIRST_KEY: Record<FirstSignIn, { label: TranslationKey; hint: TranslationKey }> = {
    link: { label: "createUser.first.link", hint: "createUser.first.linkHint" },
    google: { label: "createUser.first.google", hint: "createUser.first.googleHint" },
    temporary: { label: "createUser.first.temporary", hint: "createUser.first.temporaryHint" },
};

const NAME_KEY: Record<Exclude<UsernameProblem, "empty">, TranslationKey> = {
    space: "createUser.name.space",
    chars: "createUser.name.chars",
    dash: "createUser.name.dash",
    too_long: "createUser.name.tooLong",
    taken: "createUser.err.taken",
};

export type { MembershipChoices };

export function CreateUserDialog({
    users,
    choices,
    onClose,
    onCreated,
    onManage,
}: {
    users: ManagedUser[];
    choices: MembershipChoices;
    onClose: () => void;
    /** 建好了：重新整理清單。/ Created: refresh the list. */
    onCreated: (user: ManagedUser) => void;
    /** 結果畫面的「管理」。/ The result's "Manage". */
    onManage: (user: ManagedUser) => void;
}) {
    const { t } = useI18n();
    const create = useCreateUser(onCreated);
    const [username, setUsername] = useState("");
    const [nameTouched, setNameTouched] = useState(false);
    const [email, setEmail] = useState("");
    const [emailTouched, setEmailTouched] = useState(false);
    const [signIn, setSignIn] = useState<FirstSignIn>("link");
    const [seconds, setSeconds] = useState(String(DEFAULT_LINK_SECONDS));
    const [password, setPassword] = useState("");
    const [visible, setVisible] = useState(false);
    const [isSuperuser, setSuperuser] = useState(false);
    const [roles, setRoles] = useState<number[]>([]);
    const [groups, setGroups] = useState<number[]>([]);
    const google = useGoogleReadiness(signIn === "google");
    const taken = useMemo(() => new Set(users.map((u) => u.username)), [users]);
    const waiting = useMemo(() => waitingEmails(users), [users]);

    const draft: CreateUserDraft = { username, email, signIn, expiresIn: Number(seconds), password, isSuperuser, roles, groups };
    const problems = draftProblems(draft, { taken, waiting, domains: google.domains, googleOn: google.googleOn });
    const ready = canCreate(problems) && !create.busy;
    const errors = create.errors;
    const name = trimLikeRust(username);

    const nameError = (() => {
        if (errors.username) return errors.username;
        const p = problems.username;
        // 結尾的 - 可能還在打字（alice-smith）：離開欄位才說。/ A trailing dash may be mid-typing: say so on blur.
        if (!p || p === "empty" || (p === "dash" && !nameTouched)) return null;
        return t(NAME_KEY[p], { chars: badUsernameChars(username).slice(0, 6).join(" "), n: USERNAME_MAX });
    })();

    const settingsLink = (tab: string, key: TranslationKey) => (
        <Link href={`/tunnels/settings?tab=${tab}`} prefetch={false} className="whitespace-nowrap text-foreground underline underline-offset-2">
            {t(key)}
        </Link>
    );

    const emailError = (() => {
        if (errors.email) return errors.email;
        const p = problems.email;
        if (!p || p === "required" || !emailTouched) return null;
        if (p === "invalid") return t("createUser.err.emailInvalid");
        if (p === "waiting") return t("createUser.err.waiting");
        return (
            <>
                {t("createUser.err.domain", { domain: emailDomain(email) })} {settingsLink("general", "createUser.domainLink")}
            </>
        );
    })();
    // 網域清單已知而且放行：安靜地說一聲。/ The list is known and lets it through: say so quietly.
    const domainOk = signIn === "google" && google.domains !== null && !!cleanEmail(email) && problems.email === null;
    const emailHint = domainOk ? (
        <span className="inline-flex items-center gap-1 text-success">
            <Check size={13} aria-hidden /> {t("createUser.domainOk", { domain: emailDomain(email) })}
        </span>
    ) : signIn === "google" ? (
        t("createUser.email.hintGoogle")
    ) : (
        t("createUser.email.hint")
    );

    const submit = (e?: React.FormEvent) => {
        e?.preventDefault();
        setNameTouched(true);
        setEmailTouched(true);
        if (ready) void create.submit(draft);
    };

    const generate = () => {
        setPassword(generatePassword(name));
        setVisible(true);
        create.clearError("password");
    };

    if (create.created) {
        const done = create.created;
        return (
            <Modal
                isOpen
                onClose={onClose}
                title={t("createUser.done.title", { user: done.user.username })}
                icon={<UserCheck />}
                size="xl"
                footer={
                    <>
                        <Button type="button" variant="outline" onClick={() => onManage(done.user)}>
                            {t("createUser.done.manage", { user: done.user.username })}
                        </Button>
                        <Button type="button" onClick={onClose}>
                            {t("common.close")}
                        </Button>
                    </>
                }
            >
                <CreatedBody created={done} choices={choices} />
            </Modal>
        );
    }

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("createUser.title")}
            description={t("createUser.description")}
            icon={<UserPlus />}
            size="xl"
            isLoading={create.busy}
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>
                        {t("common.cancel")}
                    </Button>
                    <Button type="submit" form={FORM_ID} disabled={!ready}>
                        <UserPlus size={15} aria-hidden />
                        {t("createUser.create")}
                    </Button>
                </>
            }
        >
            <form id={FORM_ID} noValidate onSubmit={submit} className="space-y-5">
                <Field label={t("createUser.name.label")} required error={nameError} hint={nameError ? undefined : t("createUser.name.hint")}>
                    <Input
                        value={username}
                        autoFocus
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        placeholder={t("createUser.name.placeholder")}
                        onChange={(e) => {
                            setUsername(e.target.value);
                            create.clearError("username");
                        }}
                        onBlur={() => setNameTouched(true)}
                    />
                </Field>

                <Field
                    label={t("createUser.email.label")}
                    required={signIn === "google"}
                    addon={signIn === "google" ? undefined : t("createUser.optional")}
                    error={emailError}
                    hint={emailHint}
                >
                    <Input
                        type="email"
                        value={email}
                        autoComplete="off"
                        spellCheck={false}
                        placeholder="alice@example.com"
                        onChange={(e) => {
                            setEmail(e.target.value);
                            create.clearError("email");
                        }}
                        onBlur={() => setEmailTouched(true)}
                    />
                </Field>

                <div role="group" aria-labelledby="create-user-first" className="space-y-2">
                    <p id="create-user-first" className="text-sm font-medium leading-none text-foreground">
                        {t("createUser.first.label")}
                    </p>
                    <div className="@container">
                        <Segmented
                            fullWidth
                            size="sm"
                            aria-label={t("createUser.first.label")}
                            value={signIn}
                            onChange={(v) => {
                                setSignIn(v);
                                create.clearError("general");
                            }}
                            options={FIRST_SIGN_INS.map((v) => ({ value: v, label: t(FIRST_KEY[v].label) }))}
                        />
                    </div>
                    <div className="space-y-4 rounded-lg bg-surface p-3.5">
                        <p className="text-sm leading-relaxed text-muted-foreground">{t(FIRST_KEY[signIn].hint)}</p>
                        {signIn === "link" && (
                            <Field label={t("password.link.lifetime")} hint={t("password.link.lifetimeHint")}>
                                <div className="@container">
                                    <Segmented
                                        size="sm"
                                        fullWidth
                                        aria-label={t("password.link.lifetime")}
                                        value={seconds}
                                        onChange={setSeconds}
                                        options={LINK_PRESETS.map((p) => ({ value: String(p.seconds), label: t(p.key) }))}
                                    />
                                </div>
                            </Field>
                        )}
                        {signIn === "google" && problems.googleOff && (
                            <Callout tone="warning">
                                {t("createUser.googleOff")} {settingsLink("server", "createUser.googleOffLink")}
                            </Callout>
                        )}
                        {signIn === "temporary" && (
                            <div className="space-y-2">
                                <NewPasswordFields
                                    idPrefix="create-user"
                                    label={t("password.temp.field")}
                                    password={password}
                                    onPasswordChange={(v) => {
                                        setPassword(v);
                                        create.clearError("password");
                                    }}
                                    username={name}
                                    visible={visible}
                                    onVisibleChange={setVisible}
                                    autoComplete="off"
                                    labelAddon={
                                        <span className="flex items-center gap-1">
                                            {password && <CopyButton value={password} className="size-7" />}
                                            <Button type="button" variant="ghost" size="xs" onClick={generate}>
                                                <Sparkles aria-hidden />
                                                {t("password.temp.generate")}
                                            </Button>
                                        </span>
                                    }
                                />
                                {errors.password && (
                                    <p className="text-xs leading-relaxed text-destructive" role="alert">
                                        {errors.password}
                                    </p>
                                )}
                            </div>
                        )}
                    </div>
                </div>

                <StartingAccess
                    choices={choices}
                    isSuperuser={isSuperuser}
                    onSuperuser={setSuperuser}
                    roles={roles}
                    onRoles={(next) => {
                        setRoles(next);
                        create.clearError("roles");
                    }}
                    groups={groups}
                    onGroups={(next) => {
                        setGroups(next);
                        create.clearError("groups");
                    }}
                    errors={errors}
                />

                {errors.general && <Callout tone="danger">{errors.general}</Callout>}
            </form>
            {create.reauthDialog}
        </Modal>
    );
}

/** 建好之後：設定連結 / 等 Google / 臨時密碼，加上一行角色與群組。/ The result: link / Google / temporary, plus roles and groups. */
function CreatedBody({ created, choices }: { created: CreatedUser; choices: MembershipChoices }) {
    const { t } = useI18n();
    const { user, view } = created;
    const names = (ids: number[], items: ChoiceItem[]) => ids.map((id) => items.find((g) => g.id === id)?.name ?? `#${id}`).join(", ");
    const summary = [
        user.is_superuser ? t("settings.roleAdmin") : null,
        created.roles.length > 0 ? t("createUser.done.roles", { names: names(created.roles, choices.roles) }) : null,
        created.groups.length > 0 ? t("createUser.done.groups", { names: names(created.groups, choices.groups) }) : null,
    ].filter((x): x is string => !!x);

    return (
        <div className="space-y-4">
            {summary.length > 0 && <p className="text-sm text-muted-foreground">{summary.join(" · ")}</p>}
            {view?.kind === "link" && (
                <>
                    <p className="text-sm leading-relaxed text-foreground">{t("createUser.done.linkDescription")}</p>
                    <LinkReady link={view.link} once={t("createUser.done.linkOnce")} />
                </>
            )}
            {view?.kind === "google" && (
                <div className="space-y-2 rounded-lg bg-surface p-3.5">
                    <p className="flex items-baseline gap-2 text-sm text-foreground">
                        <span className="size-2 shrink-0 translate-y-[-0.1em] rounded-full bg-warning" aria-hidden />
                        <span className="min-w-0 break-words">{t("createUser.done.google", { email: view.email })}</span>
                    </p>
                    <p className="text-sm leading-relaxed text-muted-foreground">{t("createUser.done.googleBody")}</p>
                </div>
            )}
            {view?.kind === "temporary" && (
                <>
                    {created.password && (
                        <Field label={t("createUser.done.password")}>
                            <div className="flex items-center gap-1 rounded-md bg-surface py-1.5 pl-3 pr-1">
                                <code className="min-w-0 flex-1 break-all font-mono text-sm">{created.password}</code>
                                <CopyButton value={created.password} />
                            </div>
                        </Field>
                    )}
                    <Callout tone="warning">{t("createUser.done.temporary", { days: TEMPORARY_PASSWORD_DAYS })}</Callout>
                </>
            )}
            {!view && <p className="text-sm text-muted-foreground">{t("createUser.done.plain", { user: user.username })}</p>}
        </div>
    );
}
