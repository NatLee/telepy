"use client";

/**
 * 偏好設定 → 安全性：把自己的帳號連到管理員設定的單一登入（OIDC）。連結 = 先「確認是你」（還沒有第二因素的帳號打
 * Telepy 的密碼，或由已經連結的提供者確認），再整頁到身分提供者登入一次，回來就連好了（`/tunnels/sso` 說結果）；解除也要
 * 確認，最後一個登入方式不能拿掉。
 * 沒有任何身分提供者時整塊不畫。
 * Preferences → Security: link your account to the single sign-on providers an admin set up. Linking confirms it's
 * you (an account without a second factor types its Telepy password, or a provider it is linked to confirms), then signs
 * in once at the provider (`/tunnels/sso` says how it went); unlinking confirms too, and the last way in can't go.
 * Nothing is drawn when no provider exists.
 */
import React, { useEffect, useState } from "react";
import { Building2, Link2, Unlink } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Chip, SectionHeading } from "@/components/ui/section";
import { useToast } from "@/components/ui/Toast";
import { useOrderedList } from "@/hooks/useOrderedList";
import { useReauth, type Proof } from "@/hooks/useReauth";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { mfaErrorMessage } from "@/lib/mfa";
import { canUnlink, type SsoLinks as Links } from "@/lib/sso";

type Provider = Links["providers"][number];

/** 為什麼不能解除：開著的密碼歸它管，設不了密碼；關掉的就可以設。/ Why it can't be unlinked: one that is on keeps the password to itself; with one that is off you can set your own. */
const lastWayKey = (p: Provider) => (p.enabled ? "sso.links.lastWayIn" : "sso.links.lastWayInOff");

export function SsoLinks() {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const { user, fetchUserProfile } = useAuth();
    const { run, dialog: reauthDialog } = useReauth();
    // 照伺服器答案的順序（`useOrderedList`，#734）：解除之後才到的舊答案，不會把它放回來。讀不到（舊後端、連不上）：整塊不畫。
    // In the order of the server's answers (`useOrderedList`, #734): an old answer arriving after an unlink doesn't put it
    // back. Not readable (an older backend, unreachable): draw nothing.
    const { data: links, load, write } = useOrderedList<Links | null>({
        initial: null,
        auto: false,
        read: async () => {
            const res = await apiFetch("/api/auth/oidc/links");
            const data = res.ok ? await readJson<Links>(res) : null;
            return data ? { ok: true, list: data } : { ok: false };
        },
    });
    const [busy, setBusy] = useState<number | null>(null);
    const [unlinking, setUnlinking] = useState<Provider | null>(null);

    // 同一頁剛設好密碼、加了或拿掉 passkey：能不能解除跟著變，重讀一次。/ A password just set on this page, a passkey added or
    // removed: whether one can be unlinked changes with it, so read again.
    const ways = JSON.stringify(user?.ways_in);
    useEffect(() => {
        void load();
    }, [load, ways]);

    // 伺服器要先證明是本人的話，`run` 問了再送一次。/ When the server wants a proof that it's you first, `run` asks and sends again.
    const send = (method: "POST" | "DELETE", id: number, proof: Proof) => apiFetch(`/api/auth/oidc/links/${id}`, { method, body: JSON.stringify(proof) });

    const link = async (id: number) => {
        setBusy(id);
        try {
            const done = await run((proof) => send("POST", id, proof), t("sso.links.reauth"));
            if (!done) return;
            const url = (done.data as { url?: string } | null)?.url;
            if (done.res.ok && url) {
                // 整頁離開：到身分提供者登入，回來是 /tunnels/sso。/ Leave for the provider; we come back to /tunnels/sso.
                window.location.assign(url);
                return;
            }
            showError(mfaErrorMessage(t, done.data, responseError(done.res, done.data, t("sso.links.failed"))));
        } finally {
            setBusy(null);
        }
    };

    const unlink = async (p: Provider) => {
        setBusy(p.id);
        try {
            // 每送一次是一次寫入，中間問人的時候不算；成功的帶回整份清單。/ Each request is a write, the asking in between is
            // not; one that goes through brings back the whole list.
            const once = (proof: Proof) => write(async () => {
                const res = await send("DELETE", p.id, proof);
                return { ok: res.ok, list: res.ok ? await readJson<Links>(res.clone()) : null, value: res };
            });
            const done = await run(once, t("sso.links.reauth"));
            if (!done) return;
            if (done.res.ok) {
                showSuccess(t("sso.links.unlinked"));
                // 密碼那一塊可能還寫著由它管理。/ The password section may still say it is up to that provider.
                void fetchUserProfile();
            } else if ((done.data as { code?: string } | null)?.code === "last_sign_in_method") {
                showError(t(lastWayKey(p)));
            } else {
                showError(mfaErrorMessage(t, done.data, responseError(done.res, done.data, t("sso.links.failed"))));
            }
        } finally {
            setBusy(null);
        }
    };

    if (!links || links.providers.length === 0) return null;

    return (
        <section className="space-y-3">
            <SectionHeading icon={<Building2 />} title={t("sso.links.title")} description={t("sso.links.description")} />
            <ul className="divide-y divide-border/70 rounded-xl text-sm ring-1 ring-inset ring-border/80">
                {links.providers.map((p) => {
                    const lastOne = p.linked && !canUnlink(links, p.id);
                    return (
                        <li key={p.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
                            <span className="grid size-8 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground">
                                <Building2 size={16} />
                            </span>
                            <div className="min-w-0 flex-1 basis-28">
                                <p className="flex flex-wrap items-center gap-2">
                                    <span className="min-w-0 wrap-anywhere">{p.name}</span>
                                    {p.linked ? <Chip tone="success">{t("sso.links.linked")}</Chip> : <span className="text-xs text-muted-foreground">{t("sso.links.notLinked")}</span>}
                                    {!p.enabled && <Chip>{t("sso.links.off")}</Chip>}
                                </p>
                            </div>
                            {p.linked ? (
                                <Button size="sm" variant="outline" className="ml-auto" disabled={busy !== null || lastOne} onClick={() => setUnlinking(p)}>
                                    <Unlink size={14} />
                                    {t("sso.links.unlink")}
                                </Button>
                            ) : (
                                <Button size="sm" variant="outline" className="ml-auto" disabled={busy !== null || !p.enabled} onClick={() => void link(p.id)}>
                                    <Link2 size={14} />
                                    {t("sso.links.link")}
                                </Button>
                            )}
                            {/* 自己一行：手機上夾在圖示和按鈕中間只剩幾個字寬。/ A line of its own: on a phone, between the icon and the button, it was a few characters wide. */}
                            {lastOne && <p className="basis-full pl-11 text-xs text-muted-foreground">{t(lastWayKey(p))}</p>}
                        </li>
                    );
                })}
            </ul>
            {unlinking && (
                <ConfirmDialog
                    isOpen
                    title={t("sso.links.unlinkTitle", { name: unlinking.name })}
                    message={t("sso.links.unlinkMessage", { name: unlinking.name })}
                    confirmText={t("sso.links.unlink")}
                    isDestructive
                    onConfirm={() => {
                        setUnlinking(null);
                        void unlink(unlinking);
                    }}
                    onClose={() => setUnlinking(null)}
                />
            )}
            {reauthDialog}
        </section>
    );
}
