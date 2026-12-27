"use client";

/**
 * Google 登入按鈕：GSI 載入後用 renderButton 畫進容器——每次掛載都重畫（從 /login 換頁到 /first-login 也會出現），
 * 寬度對齊表單、語言跟介面、深色主題用深色按鈕；載不到時說出來，原地就能再試（重新整理會丟掉打到一半的東西）。
 * 登入結果交給 `onCredential`（確認是本人），沒給就交給
 * 登入頁 hook 掛在 window 上的 getTokenUsingGoogleCredential。
 * Google sign-in button drawn with renderButton once GSI is ready — on every mount, so it survives client-side
 * navigation — matching the form width, UI language and theme; says so when GSI can't be loaded, and tries again on the
 * spot (a reload would lose what is half typed). The credential goes to `onCredential` (confirming it's them), or, without
 * one, to the sign-in page hook's window.getTokenUsingGoogleCredential.
 */
import React, { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useThemePreference } from "@/hooks/useThemePreference";
import { useI18n } from "@/lib/i18n";
import { loadScript } from "@/lib/loadScript";

type CredentialResponse = { credential: string };

interface GoogleIdentity {
    initialize(options: { client_id: string; callback: (response: CredentialResponse) => void; ux_mode?: "popup"; auto_select?: boolean }): void;
    renderButton(parent: HTMLElement, options: Record<string, string | number>): void;
}

type GsiWindow = Window & {
    google?: { accounts?: { id?: GoogleIdentity } };
    getTokenUsingGoogleCredential?: (response: CredentialResponse) => Promise<void>;
};

const loadGoogleIdentity = () => loadScript("https://accounts.google.com/gsi/client", () => (window as GsiWindow).google?.accounts?.id);

export function GoogleSignIn({
    clientId,
    text = "signin_with",
    onCredential,
}: {
    clientId: string;
    text?: "signin_with" | "continue_with";
    onCredential?: (credential: string) => void;
}) {
    const container = useRef<HTMLDivElement>(null);
    /** 可以畫按鈕了；失敗 = "failed"。/ Ready to draw; "failed" = it couldn't be loaded. */
    const [google, setGoogle] = useState<{ id: GoogleIdentity } | "failed" | null>(null);
    const [attempt, setAttempt] = useState(0);
    const { t, locale } = useI18n();
    // GSI 只在 initialize 時拿回呼：經過 ref，永遠是最新的那個。/ GSI takes the callback once, in initialize; through a ref it is always the latest.
    const received = useRef(onCredential);
    useEffect(() => {
        received.current = onCredential;
    });
    // 主題切換時重畫按鈕。/ Re-render the button when the theme changes.
    const [theme] = useThemePreference();

    // 每次掛載 initialize 一次；按鈕則在語言 / 主題變動時重畫。
    // Initialize once per mount; the button itself redraws on language / theme changes.
    useEffect(() => {
        let mounted = true;
        loadGoogleIdentity().then(
            (id) => {
                if (!mounted) return;
                id.initialize({
                    client_id: clientId,
                    callback: (response) => {
                        if (received.current) received.current(response.credential);
                        else void (window as GsiWindow).getTokenUsingGoogleCredential?.(response);
                    },
                    ux_mode: "popup",
                    auto_select: false,
                });
                setGoogle({ id });
            },
            () => {
                if (mounted) setGoogle("failed");
            },
        );
        return () => {
            mounted = false;
        };
    }, [clientId, attempt]);

    useEffect(() => {
        const el = container.current;
        if (!google || google === "failed" || !el) return;
        el.replaceChildren();
        google.id.renderButton(el, {
            type: "standard",
            theme: document.documentElement.classList.contains("dark") ? "filled_black" : "outline",
            size: "large",
            text,
            shape: "rectangular",
            logo_alignment: "center",
            // GSI 只收 200–400 px。/ GSI accepts 200–400 px.
            width: Math.round(Math.min(400, Math.max(200, el.clientWidth))),
            locale,
        });
    }, [google, text, locale, theme]);

    if (google === "failed") {
        const again = () => {
            setGoogle(null);
            setAttempt((n) => n + 1);
        };
        return (
            <div role="status" className="space-y-2 text-center">
                <p className="text-xs leading-relaxed text-muted-foreground">{t("login.googleButtonFailed")}</p>
                <Button type="button" variant="outline" size="sm" onClick={again}>
                    {t("login.googleButtonRetry")}
                </Button>
            </div>
        );
    }
    return <div ref={container} className="flex min-h-10 w-full justify-center [color-scheme:normal]" />;
}
