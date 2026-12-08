"use client";

/**
 * 一條剛發出的一次性連結（重設連結、新帳號的設定連結共用）：網址 + 複製、可用到什麼時候、「Telepy 不寄信，請自己轉交」、
 * 「只顯示這一次」。`once` 可以換掉最後那句（新帳號要說去哪裡再發一條）。
 * A one-time link just issued (shared by the reset link and a new account's setup link): the URL with a copy button,
 * until when it works, "Telepy doesn't email it, pass it on yourself" and "shown only now". `once` replaces that last
 * line (a new account says where to make another one).
 */
import React from "react";
import { Callout } from "@/components/ui/callout";
import { CopyButton } from "@/components/ui/CopyButton";
import { Field } from "@/components/ui/field";
import { useI18n } from "@/lib/i18n";
import { linkUrl, type IssuedLink } from "@/lib/passwordReset";

/** 時間 → 這個語言的日期與時間；看不懂就照原文。/ A time in this language's format; unreadable = as sent. */
export function useWhen() {
    const { locale } = useI18n();
    return (iso: string) => {
        const d = new Date(iso);
        return isNaN(d.getTime()) ? iso : new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(d);
    };
}

export function LinkReady({ link, once, children }: { link: IssuedLink; once?: string; children?: React.ReactNode }) {
    const { t } = useI18n();
    const when = useWhen();
    const url = linkUrl(link, window.location.origin);
    return (
        <div className="space-y-4">
            <Field label={t("password.link.url")} hint={t("password.link.until", { time: when(link.expires_at) })}>
                <div className="flex items-center gap-1 rounded-md bg-surface py-1.5 pl-3 pr-1">
                    <code className="min-w-0 flex-1 break-all font-mono text-xs">{url}</code>
                    <CopyButton value={url} />
                </div>
            </Field>
            <Callout tone="warning">
                <p>{t("password.link.handOver")}</p>
                <p className="mt-1 text-muted-foreground">{once ?? t("password.link.once")}</p>
            </Callout>
            {children}
        </div>
    );
}
