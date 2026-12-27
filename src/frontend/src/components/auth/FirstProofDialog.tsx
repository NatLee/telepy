"use client";

/**
 * 帳號還沒有第二因素時的「確認是你本人」（伺服器說要什麼才開，`hooks/useReauth.tsx` 的 `run`），兩個畫面：
 *  - 密碼：打 Telepy 的密碼。檢查中與打錯時對話框都留著，錯誤說在那一格；有連結的提供者時，下面可以改由它確認。
 *  - 提供者（沒有密碼、或改由它確認）：先畫出會發生什麼。Google 的按鈕在對話框裡按，確認完設定接著走；單一登入整頁過去、
 *    回到這裡（`ConfirmationNote` 說結果）。人從頭到尾不會被登出，沒確認成功就什麼都沒變。
 * "Confirm it's you" for an account without a second factor yet; opened when the server says what it wants (`run` in
 * `hooks/useReauth.tsx`). Two views:
 *  - The password: the Telepy password. The dialog stays while it is checked and when it is wrong, which is said at the
 *    field; with a linked provider, letting that one confirm is offered below instead.
 *  - The provider (no password, or it was picked instead): first what is going to happen. Google's button works inside the
 *    dialog, and the setup goes on once it confirmed; single sign-on leaves the page and comes back here
 *    (`ConfirmationNote` says how it went). Nobody is signed out, and a confirmation that fails changes nothing.
 */
import React, { useEffect, useId, useRef, useState } from "react";
import { AppWindow, Building2, Loader2, LogIn, ShieldCheck, Undo2 } from "lucide-react";
import { GoogleSignIn } from "@/components/auth/GoogleSignIn";
import { PasswordInput } from "@/components/auth/PasswordInput";
import { FlowLink, FlowPath, FlowStop } from "@/components/flow/PathFlow";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Modal } from "@/components/ui/Modal";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { backToSetup, FRESH_MINUTES, type SetupPlace } from "@/lib/firstProof";
import { useI18n } from "@/lib/i18n";
import { loginErrorMessage } from "@/lib/loginErrors";
import type { Confirmer } from "@/lib/mfa";
import { ssoErrorKey } from "@/lib/sso";
import { cn } from "@/lib/utils";

/** 會經過的三站：這一頁 → 哪一家 → 回到這裡。/ The three stops on the way: this page → which provider → back here. */
function ConfirmRoute({ names }: { names: string }) {
    const { t } = useI18n();
    return (
        <FlowPath top>
            <FlowStop icon={AppWindow} title={t("security.prove.stopHere")} sub={t("security.prove.stopHereSub")} />
            <FlowLink rail label="" state="ok" />
            <FlowStop icon={LogIn} title={names} sub={t("security.prove.stopThereSub")} />
            <FlowLink rail label="" state="ok" />
            <FlowStop icon={Undo2} title={t("security.prove.stopBack")} sub={t("security.prove.stopBackSub", { minutes: FRESH_MINUTES })} />
        </FlowPath>
    );
}

export function FirstProofDialog({
    ask,
    providers,
    place,
    again,
    onClose,
}: {
    /** 伺服器要的：密碼，或提供者的確認。/ What the server wants: the password, or a provider's confirmation. */
    ask: "password" | "provider";
    /** 此刻能確認的；一家都沒有、又沒有密碼，就只能找管理員。/ Who can confirm right now; nobody, and no password either, leaves only an administrator. */
    providers: Confirmer[];
    place: SetupPlace;
    /** 再送一次（打的密碼；提供者確認過就不帶）；回傳留在對話框裡說的話，null = 不再需要這個對話框。/ Sends again (the typed password; none once a provider confirmed); answers what the dialog should say, null = it is done. */
    again: (password?: string) => Promise<string | null>;
    onClose: () => void;
}) {
    const { t } = useI18n();
    const { user } = useAuth();
    const formId = useId();
    const field = useRef<HTMLDivElement>(null);
    const [view, setView] = useState(ask);
    const [password, setPassword] = useState("");
    const [busy, setBusy] = useState<"password" | "google" | number | null>(null);
    const [error, setError] = useState<string | null>(null);
    // 關掉之後才回來的（Google 的視窗還開著）不算數。/ Whatever comes in after it was closed (Google's window was still open) doesn't count.
    const open = useRef(true);
    useEffect(() => {
        open.current = true;
        return () => {
            open.current = false;
        };
    }, []);

    const names = providers.map((p) => p.name).join(" / ");
    const google = providers.find((p) => p.kind === "google");
    const sso = providers.filter((p) => p.kind === "sso");

    /** 做一件事：做的時候標出來，做完說沒成功的原因。/ Does one thing: marked while it runs, and says why when it didn't work. */
    const act = async (what: "password" | "google" | number, work: () => Promise<string | null>) => {
        setBusy(what);
        setError(null);
        const problem = await work().catch(() => t("security.failed"));
        if (!open.current) return;
        setBusy(null);
        setError(problem);
        // 密碼打錯了：整格選起來，直接重打。/ A wrong password: select the whole field, ready to type again.
        if (problem && what === "password") requestAnimationFrame(() => field.current?.querySelector("input")?.select());
    };

    const submit = (e: React.FormEvent) => {
        e.preventDefault();
        // 這張表單可能在別的表單裡（portal 的事件照 React 的樹往上走）。/ The form may sit inside another one (events cross portals along React's tree).
        e.stopPropagation();
        if (busy === null && password) void act("password", () => again(password));
    };

    const googleConfirms = (credential: string) => {
        if (!open.current) return;
        void act("google", async () => {
            const res = await apiFetch("/api/auth/google/confirm", { method: "POST", body: JSON.stringify({ credential }) });
            const data = await readJson(res);
            if (!res.ok) return loginErrorMessage(t, data) ?? responseError(res, data, t("sso.links.failed"));
            // 先前打錯的密碼不跟著送。/ A password mistyped before isn't sent along.
            return open.current ? again() : null;
        });
    };

    const leaveFor = (id: number) =>
        act(id, async () => {
            const next = backToSetup(place, window.location.pathname + window.location.search + window.location.hash);
            const res = await apiFetch(`/api/auth/oidc/links/${id}/confirm`, { method: "POST", body: JSON.stringify({ next }) });
            const data = await readJson<{ url?: string; code?: string }>(res);
            if (!res.ok || !data?.url) return data?.code?.startsWith("sso_") ? t(ssoErrorKey(data.code)) : responseError(res, data, t("sso.links.failed"));
            if (open.current) window.location.assign(data.url);
            return null;
        });

    const asking = view === "password";
    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("security.reauthTitle")}
            description={asking ? t("security.prove.description") : providers.length ? t("security.prove.providerDescription", { providers: names }) : undefined}
            icon={<ShieldCheck />}
            size="md"
            footer={
                <>
                    <Button
                        type="button"
                        variant="outline"
                        onClick={() => {
                            if (view === ask) return onClose();
                            setError(null);
                            setView(ask);
                        }}
                    >
                        {t(view !== ask ? "common.back" : asking || providers.length ? "common.cancel" : "common.close")}
                    </Button>
                    {asking && (
                        <Button type="submit" form={formId} disabled={busy !== null || !password}>
                            {busy === "password" && <Loader2 className="animate-spin" aria-hidden />}
                            {t("security.prove.continue")}
                        </Button>
                    )}
                </>
            }
        >
            {asking ? (
                <form id={formId} onSubmit={submit} className="space-y-4">
                    {/* 密碼管理器靠它知道這是哪個帳號的密碼。/ Lets password managers know whose password this is. */}
                    <input type="text" name="username" autoComplete="username" value={user?.username ?? ""} readOnly hidden aria-hidden />
                    <div ref={field}>
                        <Field label={t("security.prove.password")} error={error ?? undefined}>
                            <PasswordInput autoFocus autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} readOnly={busy !== null} />
                        </Field>
                    </div>
                    {providers.length ? (
                        <Button
                            type="button"
                            variant="link"
                            className="h-auto justify-start whitespace-normal p-0 text-left"
                            disabled={busy !== null}
                            onClick={() => {
                                setError(null);
                                setView("provider");
                            }}
                        >
                            {t("security.prove.instead", { providers: names })}
                        </Button>
                    ) : (
                        <p className="text-xs leading-relaxed text-muted-foreground">{t("security.prove.forgotten")}</p>
                    )}
                </form>
            ) : providers.length ? (
                <div className="space-y-5">
                    <ConfirmRoute names={names} />
                    {error && (
                        <Callout tone="danger" role="alert">
                            {error}
                        </Callout>
                    )}
                    <div className={cn("space-y-2.5", busy !== null && "pointer-events-none opacity-60")} aria-busy={busy !== null || undefined}>
                        {sso.map((p) => (
                            <Button key={p.id} type="button" variant="outline" size="lg" className="h-11 w-full" onClick={() => void leaveFor(p.id)}>
                                {busy === p.id ? <Loader2 className="animate-spin" aria-hidden /> : <Building2 aria-hidden />}
                                <span className="truncate">{t("login.ssoWith", { name: p.name })}</span>
                            </Button>
                        ))}
                        {sso.length > 0 && <p className="text-xs leading-relaxed text-muted-foreground">{t("security.prove.leaves")}</p>}
                        {google && <GoogleSignIn clientId={google.client_id} text="continue_with" onCredential={googleConfirms} />}
                    </div>
                </div>
            ) : (
                <Callout tone="warning">{t("security.prove.noWay")}</Callout>
            )}
        </Modal>
    );
}
