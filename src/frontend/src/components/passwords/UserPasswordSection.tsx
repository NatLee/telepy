"use client";

/**
 * 「管理使用者」視窗安全性分頁的「密碼」：這個人的密碼狀態（有沒有密碼、兩步驟、還有效的重設連結、還沒換掉的臨時
 * 密碼）+ 兩個辦法：
 *  - 重設連結（預設）：選有效期、要不要立刻登出 → 連結只顯示這一次（Telepy 不寄信，由管理員自己交給對方）；兩步驟保留。
 *  - 臨時密碼：危險對話框，可產生一組、列出會發生什麼（兩步驟移除、全部登出、下次登入要換密碼並重設兩步驟；API token
 *    與 CLI 登入不受影響）。
 * 自己的帳號只放一行指向偏好設定的「安全性」；由身分提供者管理的帳號只放說明，和提供者關著時發的、還沒用掉的連結。標題旁的 i 打開說明圖。
 * The Manage-user modal's "Password" block: the person's password state (a password or not, two-step sign-in, a live
 * reset link, a temporary password not yet replaced) plus two ways back in: a reset link (default; lifetime + sign
 * out now → the link shown once, Telepy doesn't email it; two-step kept) and a temporary password (danger dialog
 * with a generator and what happens). Your own account gets a pointer to the Security tab; an account an identity
 * provider manages gets a note, and the unused link sent while that provider was off. The i button opens the explainer.
 */
import React, { useEffect, useState } from "react";
import { Info, KeyRound, Link2, ShieldAlert, Sparkles, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { CopyButton } from "@/components/ui/CopyButton";
import { Field } from "@/components/ui/field";
import { Modal } from "@/components/ui/Modal";
import { Property, PropertyList, SectionHeading } from "@/components/ui/section";
import { Segmented } from "@/components/ui/segmented";
import { Switch } from "@/components/ui/switch";
import { LoadFailed } from "@/components/ui/tapi-note";
import { useToast } from "@/components/ui/Toast";
import { LinkReady, useWhen } from "@/components/passwords/LinkReady";
import { NewPasswordFields } from "@/components/passwords/NewPasswordFields";
import { PasswordResetInfoDialog } from "@/components/passwords/PasswordResetInfoDialog";
import { usePasswordAdmin } from "@/hooks/usePasswordAdmin";
import { useI18n } from "@/lib/i18n";
import { DEFAULT_LINK_SECONDS, LINK_PRESETS, TEMPORARY_PASSWORD_DAYS, linkStanding, managedNote, temporaryHappens, temporaryState, type IssuedLink, type UserPasswordState } from "@/lib/passwordReset";
import { generatePassword, passwordProblem } from "@/lib/passwordRules";
import { cn } from "@/lib/utils";

type Admin = ReturnType<typeof usePasswordAdmin>;

/** 一行狀態：圓點 + 文字。/ One status line: a dot and text. */
function Status({ tone, children }: { tone: "success" | "warning" | "muted"; children: React.ReactNode }) {
    return (
        <span className="inline-flex items-baseline gap-2">
            <span
                className={cn("size-2 shrink-0 translate-y-[-0.1em] rounded-full", tone === "success" ? "bg-success" : tone === "warning" ? "bg-warning" : "bg-muted-foreground/40")}
                aria-hidden
            />
            <span>{children}</span>
        </span>
    );
}

/** 發重設連結：先選有效期與要不要登出，發出後只顯示這一次。/ Create a reset link: choose, then the link shown once. */
function CreateLinkDialog({ username, state, admin, onClose }: { username: string; state: UserPasswordState; admin: Admin; onClose: () => void }) {
    const { t } = useI18n();
    const when = useWhen();
    const [seconds, setSeconds] = useState(String(DEFAULT_LINK_SECONDS));
    const [signOut, setSignOut] = useState(true);
    const [issued, setIssued] = useState<IssuedLink | null>(null);

    const create = async () => {
        const link = await admin.createLink(Number(seconds), signOut);
        if (link) setIssued(link);
    };

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={issued ? t("password.link.readyTitle", { user: username }) : t("password.link.title", { user: username })}
            description={issued ? undefined : state.second_factor ? t("password.link.descriptionFactor") : t("password.link.description")}
            icon={<Link2 />}
            size="lg"
            isLoading={admin.busy}
            footer={
                issued ? (
                    <Button type="button" onClick={onClose}>
                        {t("common.close")}
                    </Button>
                ) : (
                    <>
                        <Button type="button" variant="outline" onClick={onClose}>
                            {t("common.cancel")}
                        </Button>
                        <Button type="button" disabled={admin.busy} onClick={create}>
                            <Link2 size={15} aria-hidden />
                            {t("password.link.create")}
                        </Button>
                    </>
                )
            }
        >
            {issued ? (
                <LinkReady link={issued}>
                    {issued.signed_out > 0 && <p className="text-sm text-muted-foreground">{t("password.admin.signedOut", { count: issued.signed_out, user: username })}</p>}
                </LinkReady>
            ) : (
                <div className="space-y-5">
                    {state.link && <Callout tone="info">{t("password.link.replaces", { time: when(state.link.expires_at) })}</Callout>}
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
                    <div>
                        <Switch size="sm" checked={signOut} onCheckedChange={setSignOut}>
                            <span className="text-sm text-foreground">{t("password.link.signOut")}</span>
                        </Switch>
                        <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("password.link.signOutHint")}</p>
                    </div>
                </div>
            )}
        </Modal>
    );
}

/** 設臨時密碼：產生一組、看規則、列出會發生什麼。/ Set a temporary password: generate one, check the rules, list what happens. */
function TemporaryPasswordDialog({ username, state, admin, onClose, onDone }: { username: string; state: UserPasswordState; admin: Admin; onClose: () => void; onDone: () => void }) {
    const { t } = useI18n();
    const when = useWhen();
    const [password, setPassword] = useState("");
    const [visible, setVisible] = useState(false);
    // 設好之後留在這個視窗把密碼再顯示一次：按了「產生」沒先複製就送出的話，不然就沒人知道這組密碼了
    // （而對方的兩步驟已經移除、瀏覽器全部登出）。
    // Once set, the dialog stays and shows the password one more time: after Generate without copying first,
    // nobody would know it otherwise (with the person's two-step sign-in already removed and every browser signed out).
    const [done, setDone] = useState<{ signedOut: number; expiresAt: string | null } | null>(null);
    const ok = passwordProblem(password, username) === null;

    const generate = () => {
        setPassword(generatePassword(username));
        setVisible(true);
    };

    const submit = async (e?: React.FormEvent) => {
        e?.preventDefault();
        if (!ok || admin.busy) return;
        const r = await admin.setTemporary(password);
        if (!r) return;
        setDone({ signedOut: r.signed_out, expiresAt: r.expires_at });
        onDone();
    };

    if (done)
        return (
            <Modal
                isOpen
                onClose={onClose}
                title={t("password.temp.title", { user: username })}
                icon={<KeyRound />}
                size="lg"
                footer={
                    <Button type="button" onClick={onClose}>
                        {t("common.close")}
                    </Button>
                }
            >
                <div className="space-y-4">
                    <p className="text-sm leading-relaxed text-foreground">
                        {t("password.temp.done", { user: username })}
                        {done.signedOut > 0 && <span className="text-muted-foreground"> {t("password.admin.signedOut", { count: done.signedOut, user: username })}</span>}
                    </p>
                    <Field label={t("password.temp.field")} hint={done.expiresAt ? t("password.temp.until", { time: when(done.expiresAt) }) : undefined}>
                        <div className="flex items-center gap-1 rounded-md bg-surface py-1.5 pl-3 pr-1">
                            <code className="min-w-0 flex-1 break-all font-mono text-sm">{password}</code>
                            <CopyButton value={password} />
                        </div>
                    </Field>
                    <Callout tone="warning">
                        <p>{t("password.temp.handOver")}</p>
                        <p className="mt-1 text-muted-foreground">{t("password.temp.once")}</p>
                    </Callout>
                </div>
            </Modal>
        );

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("password.temp.title", { user: username })}
            description={t("password.temp.description")}
            icon={<ShieldAlert />}
            tone="danger"
            size="lg"
            isLoading={admin.busy}
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>
                        {t("common.cancel")}
                    </Button>
                    <Button type="submit" form="temporary-password-form" variant="destructive" disabled={!ok || admin.busy}>
                        {t("password.temp.confirm")}
                    </Button>
                </>
            }
        >
            <form id="temporary-password-form" onSubmit={submit} className="space-y-5">
                <NewPasswordFields
                    idPrefix="temporary-password"
                    label={t("password.temp.field")}
                    password={password}
                    onPasswordChange={setPassword}
                    username={username}
                    visible={visible}
                    onVisibleChange={setVisible}
                    autoComplete="off"
                    autoFocus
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
                <div className="space-y-2">
                    <p className="text-sm text-foreground">{t("password.temp.what")}</p>
                    <ul className="list-disc space-y-1 pl-5 text-sm leading-relaxed text-muted-foreground">
                        {temporaryHappens(state).map((key) => (
                            <li key={key}>{t(key, { days: TEMPORARY_PASSWORD_DAYS })}</li>
                        ))}
                    </ul>
                </div>
            </form>
        </Modal>
    );
}

export function UserPasswordSection({
    userId,
    username,
    isSelf,
    onChanged,
    onState,
    firstSignIn,
}: {
    userId: number;
    username: string;
    isSelf: boolean;
    onChanged?: () => void;
    /** 讀到的狀態交給外層（「重設兩步驟驗證」要知道還有哪些登入方式）。/ Hands the state up (the two-step reset needs the ways in). */
    onState?: (state: UserPasswordState | null) => void;
    /** 還沒第一次登入的新帳號在等什麼（使用者清單的 `sign_in_pending`）。/ What a new account's first sign-in waits for. */
    firstSignIn?: { kind: string; email?: string } | null;
}) {
    const { t } = useI18n();
    const { showSuccess } = useToast();
    const when = useWhen();
    const admin = usePasswordAdmin(userId, !isSelf);
    const { state } = admin;
    useEffect(() => {
        onState?.(state);
    }, [onState, state]);
    const [dialog, setDialog] = useState<"link" | "temporary" | "info" | null>(null);

    const cancelLink = async () => {
        if (await admin.cancelLink()) showSuccess(t("password.link.cancelled", { user: username }));
    };

    const infoButton = !isSelf && state && !state.managed_by && (
        <Button variant="ghost" size="icon-sm" onClick={() => setDialog("info")} aria-label={t("password.info.open")} title={t("password.info.open")}>
            <Info size={16} />
        </Button>
    );

    // 還沒用掉的連結和作廢它的鈕：密碼歸提供者管時也在（連結只是先不能用）。/ The unused link and the button that cancels it: there
    // for a password a provider is in charge of as well (the link only can't be used for now).
    const link = state?.link && (
        <span className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
            {linkStanding(state) === "waits" ? (
                <Status tone="muted">{t("password.admin.linkWaits", { provider: state.managed_by?.provider || "?", time: when(state.link.expires_at) })}</Status>
            ) : (
                <Status tone="warning">
                    {state.link.created_by
                        ? t("password.admin.linkLiveBy", { time: when(state.link.expires_at), user: state.link.created_by })
                        : t("password.admin.linkLive", { time: when(state.link.expires_at) })}
                </Status>
            )}
            <Button type="button" variant="ghost" size="xs" disabled={admin.busy} onClick={cancelLink}>
                <X aria-hidden />
                {t("password.link.cancel")}
            </Button>
        </span>
    );

    let body: React.ReactNode;
    if (isSelf) body = <p className="text-sm text-muted-foreground">{t("password.admin.self")}</p>;
    else if (admin.failed && !state) body = <LoadFailed className="text-xs">{t("password.admin.loadFailed")}</LoadFailed>;
    else if (!state) body = <p className="text-xs text-muted-foreground">{t("common.loading")}</p>;
    else if (state.managed_by)
        body = (
            <>
                <Callout tone="info">{managedNote(t, state.managed_by)}</Callout>
                {link && (
                    <PropertyList>
                        <Property label={t("password.admin.link")}>{link}</Property>
                    </PropertyList>
                )}
            </>
        );
    else
        body = (
            <>
                <PropertyList>
                    <Property label={t("password.admin.password")}>
                        {temporaryState(state.pending) === "expired" ? (
                            <Status tone="warning">{t("password.admin.passwordTemporaryExpired", { time: when(state.pending.expires_at ?? "") })}</Status>
                        ) : state.pending.password ? (
                            <Status tone="warning">
                                {state.pending.expires_at ? t("password.admin.passwordTemporaryUntil", { time: when(state.pending.expires_at) }) : t("password.admin.passwordTemporary")}
                            </Status>
                        ) : state.has_password ? (
                            <Status tone="success">{t("password.admin.passwordSet")}</Status>
                        ) : firstSignIn?.kind === "google" ? (
                            <Status tone="muted">{t("password.admin.passwordGoogleInvite", { email: firstSignIn.email ?? "" })}</Status>
                        ) : firstSignIn?.kind === "link" ? (
                            <Status tone="muted">{t("password.admin.passwordNotChosen")}</Status>
                        ) : (
                            <Status tone="muted">{t("password.admin.passwordNone")}</Status>
                        )}
                    </Property>
                    <Property label={t("password.admin.factor")}>
                        {state.second_factor ? (
                            <Status tone="success">{t("password.admin.factorOn")}</Status>
                        ) : state.pending.factor ? (
                            <Status tone="warning">{t("password.admin.factorPending")}</Status>
                        ) : (
                            <Status tone="muted">{t("password.admin.factorOff")}</Status>
                        )}
                    </Property>
                    <Property label={t("password.admin.link")}>{link || <Status tone="muted">{t("password.admin.linkNone")}</Status>}</Property>
                </PropertyList>
                <div className="flex flex-wrap gap-2">
                    <Button type="button" size="sm" variant="outline" disabled={admin.busy} onClick={() => setDialog("link")}>
                        <Link2 size={14} aria-hidden />
                        {t("password.link.open")}
                    </Button>
                    <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        disabled={admin.busy}
                        onClick={() => setDialog("temporary")}
                        className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive"
                    >
                        <KeyRound size={14} aria-hidden />
                        {t("password.temp.open")}
                    </Button>
                </div>
            </>
        );

    return (
        <section className="space-y-3">
            <SectionHeading icon={<KeyRound />} title={t("password.title")} description={isSelf ? undefined : t("password.admin.description", { user: username })} action={infoButton || undefined} />
            {body}
            {state && dialog === "link" && <CreateLinkDialog username={username} state={state} admin={admin} onClose={() => setDialog(null)} />}
            {state && dialog === "temporary" && <TemporaryPasswordDialog username={username} state={state} admin={admin} onClose={() => setDialog(null)} onDone={() => onChanged?.()} />}
            {dialog === "info" && <PasswordResetInfoDialog isOpen onClose={() => setDialog(null)} username={username} state={state} />}
            {admin.reauthDialog}
        </section>
    );
}
