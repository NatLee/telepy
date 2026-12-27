"use client";

/**
 * 從單一登入確認回來時，那一家怎麼說（`FirstProofDialog` 出發、`api::oidc::confirm` 寫在網址上）：確認了就說可以接著做，沒確認
 * 就說為什麼。讀過就從網址拿掉，重新整理不會再說一次；設好第二因素之後也不用再說。
 * What single sign-on said when the page comes back from a confirmation (`FirstProofDialog` sets off, `api::oidc::confirm`
 * writes it into the address): confirmed, so carry on; or why not. Taken off the address once read, so a reload doesn't say it
 * again; and with a second factor set up it has nothing left to say.
 */
import React, { useEffect, useState } from "react";
import { Callout } from "@/components/ui/callout";
import { useSsoButtons } from "@/hooks/useSignInLook";
import { useAuth } from "@/lib/auth";
import { FRESH_MINUTES, readConfirmation, withoutConfirmation } from "@/lib/firstProof";
import { useI18n } from "@/lib/i18n";
import { providerName, ssoErrorKey } from "@/lib/sso";

const here = () => window.location.pathname + window.location.search + window.location.hash;

/** `children`：接下來要做的事，沒給就是接著設定。/ `children`: what to do next; without it, carry on with the setup. */
export function ConfirmationNote({ className, children }: { className?: string; children?: React.ReactNode }) {
    const { t } = useI18n();
    const { user } = useAuth();
    const buttons = useSsoButtons();
    // 只在登入之後的畫面掛上來（不會在伺服器上畫）。/ Only ever mounted once signed in, so never drawn on the server.
    const [said] = useState(() => readConfirmation(here()));
    useEffect(() => {
        if (said) window.history.replaceState(window.history.state, "", withoutConfirmation(here()));
    }, [said]);
    if (!said || user?.mfa_enabled) return null;
    const name = providerName(buttons, said.by) || t("sso.links.title");
    return (
        <Callout
            tone={said.error ? "danger" : "success"}
            role={said.error ? "alert" : "status"}
            title={t(said.error ? "security.prove.notConfirmedTitle" : "security.prove.confirmedTitle", { name })}
            className={className}
        >
            {said.error && <p>{t(ssoErrorKey(said.error), { name })}</p>}
            {children ? <p>{children}</p> : !said.error && <p>{t("security.prove.confirmedBody", { minutes: FRESH_MINUTES })}</p>}
        </Callout>
    );
}
