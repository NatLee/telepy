"use client";

/**
 * 偏好設定的「安裝成 app」分頁：這台瀏覽器能不能裝、怎麼裝（Chrome / Edge / Android 直接一個按鈕；iPhone / iPad 沒有
 * 任何讓網頁自己安裝的 API，所以畫出要點的三步；其他照平台說明選單在哪），
 * 裝起來叫什麼（網站設定的 App 名稱），以及裝了之後有什麼不同。資訊按鈕打開 Ctrl+W 會到哪裡的說明圖。
 * The Preferences "Install as an app" tab: whether and how this browser installs Telepy (a button in Chrome / Edge,
 * otherwise where the menu item is on each platform), what it will be called (the App name site setting) and what
 * changes once installed. The info button opens the "where Ctrl+W goes" diagram.
 */
import React, { useState } from "react";
import { AppWindow, Check, CheckCircle2, Download, EllipsisVertical, Info, Keyboard, ListChecks, Share, Smartphone, SquarePlus, XCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Section } from "@/components/ui/section";
import { useAppName } from "@/hooks/useAppName";
import { useInstallApp } from "@/hooks/useInstallApp";
import { useI18n } from "@/lib/i18n";
import { homeLabel, INSTALL_STEPS, type InstallGuide, type InstallStepIcon } from "@/lib/installApp";
import type { TranslationKey } from "@/locales/en";
import { InstallAppInfoDialog } from "./InstallAppInfoDialog";

const GUIDE_TEXT: Record<Exclude<InstallGuide, "installed" | "prompt" | "insecure" | "ios" | "android">, TranslationKey> = {
    macSafari: "app.guide.macSafari",
    chromium: "app.guide.chromium",
    firefox: "app.guide.firefox",
    other: "app.guide.other",
};

export function InstallAppPanel() {
    const { t } = useI18n();
    const name = useAppName();
    const { guide, install } = useInstallApp();
    const [outcome, setOutcome] = useState<"accepted" | "dismissed" | null>(null);
    const [infoOpen, setInfoOpen] = useState(false);

    const onInstall = async () => setOutcome(await install());

    return (
        <div className="space-y-6">
            <Section
                icon={<AppWindow />}
                title={t("app.title")}
                description={t("app.description")}
                action={
                    <Button type="button" size="sm" variant="outline" onClick={() => setInfoOpen(true)}>
                        <Info size={14} /> {t("app.howItWorks")}
                    </Button>
                }
            >
                {/* 裝起來的樣子：圖示 + 主畫面上的名字。/ What it will look like: the icon and the home-screen label. */}
                <div className="flex items-center gap-3 rounded-xl bg-surface p-3 ring-1 ring-inset ring-border/80">
                    {/* eslint-disable-next-line @next/next/no-img-element */}
                    <img src="/icons/icon-192.png" alt="" width={44} height={44} className="size-11 shrink-0 rounded-[0.7rem]" />
                    <div className="min-w-0">
                        <p className="truncate text-sm text-foreground">{homeLabel(name)}</p>
                        <p className="text-xs leading-snug text-muted-foreground">{t("app.nameFrom")}</p>
                    </div>
                </div>

                {guide === "installed" && (
                    <Callout tone="tip" icon={<CheckCircle2 size={17} className="mt-0.5 shrink-0" aria-hidden />}>
                        {t("app.installed")}
                    </Callout>
                )}
                {guide === "insecure" && <Callout tone="warning">{t("app.guide.insecure")}</Callout>}
                {guide === "prompt" && (
                    <div className="flex flex-wrap items-center gap-3">
                        <Button type="button" onClick={() => void onInstall()}>
                            <Download /> {t("app.install", { name })}
                        </Button>
                        {outcome === "dismissed" && <span className="text-sm text-muted-foreground">{t("app.installDismissed")}</span>}
                    </div>
                )}
                {(guide === "ios" || guide === "android") && <InstallSteps platform={guide} />}
                {guide !== "installed" && guide !== "insecure" && guide !== "prompt" && guide !== "ios" && guide !== "android" && (
                    <Callout tone={guide === "firefox" ? "warning" : "info"} icon={<Smartphone size={17} className="mt-0.5 shrink-0" aria-hidden />}>
                        {t(GUIDE_TEXT[guide])}
                    </Callout>
                )}
                {outcome === "accepted" && <Callout tone="tip">{t("app.installAccepted")}</Callout>}
            </Section>

            <Section icon={<ListChecks />} title={t("app.changesTitle")}>
                <ul className="space-y-3 text-sm leading-relaxed">
                    <Change icon={<Keyboard size={16} />}>{t("app.changeKeys")}</Change>
                    <Change icon={<XCircle size={16} />}>{t("app.changeClose")}</Change>
                    <Change icon={<Smartphone size={16} />}>{t("app.changeIos")}</Change>
                </ul>
            </Section>

            <InstallAppInfoDialog isOpen={infoOpen} onClose={() => setInfoOpen(false)} />
        </div>
    );
}

const STEP_ICON: Record<InstallStepIcon, React.ReactNode> = {
    share: <Share size={20} aria-hidden />,
    addToHome: <SquarePlus size={20} aria-hidden />,
    confirm: <Check size={20} aria-hidden />,
    menu: <EllipsisVertical size={20} aria-hidden />,
    install: <Download size={20} aria-hidden />,
};

/**
 * 沒有安裝鈕的手機：要點的三步，每一步畫出那顆按鈕長什麼樣子。iPhone / iPad 另外說一句為什麼這裡沒有一鍵安裝。
 * A phone without an install button: the three taps, each drawn as the button to look for. iPhone and iPad also get
 * one line on why there is no one-tap install here.
 */
function InstallSteps({ platform }: { platform: "ios" | "android" }) {
    const { t } = useI18n();
    return (
        // 窄的時候一步一列（圖示在左、文字在右），夠寬才三欄並排：三欄在手機 + 放大字級時每欄只剩幾個字寬，一句話會折成七八行。
        // One step a row while narrow (icon left, text right), three columns only when there is room: on a phone at a
        // large display size a column is a few characters wide and a sentence wrapped into seven or eight lines.
        <div className="@container space-y-2.5">
            <ol className="grid gap-2 @md:grid-cols-3" aria-label={t("app.steps.title")}>
                {INSTALL_STEPS[platform].map((icon, i) => (
                    <li key={icon} className="flex min-w-0 items-center gap-3 rounded-xl bg-surface px-3 py-2.5 ring-1 ring-inset ring-border/80 @md:flex-col @md:gap-1.5 @md:px-1.5 @md:py-3 @md:text-center">
                        <span className="w-3 shrink-0 text-center font-mono text-xs text-muted-foreground">{i + 1}</span>
                        <span className="grid size-10 shrink-0 place-items-center rounded-lg border border-border bg-background text-primary">{STEP_ICON[icon]}</span>
                        <span className="min-w-0 text-sm leading-snug text-foreground @md:text-xs @md:text-balance">{t(`app.steps.${platform}.${i + 1}` as TranslationKey)}</span>
                    </li>
                ))}
            </ol>
            {platform === "ios" && <p className="text-xs leading-relaxed text-muted-foreground">{t("app.steps.iosWhy")}</p>}
        </div>
    );
}

function Change({ icon, children }: { icon: React.ReactNode; children: React.ReactNode }) {
    return (
        <li className="flex gap-2.5">
            <span className="mt-0.5 shrink-0 text-muted-foreground" aria-hidden>
                {icon}
            </span>
            <span className="min-w-0 text-foreground">{children}</span>
        </li>
    );
}
