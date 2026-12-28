"use client";

/**
 * 偏好設定 modal:由 sidebar 左下角的齒輪按鈕開啟。版面是「左側欄 + 內容」:桌面上左欄是帳號與分頁,
 * 手機上分頁變成內容上方的一列;對話框高度固定,切換分頁時大小不變(內容多的分頁自己捲動)。
 * - 一般:帳號資訊(手機)、介面語言、關於。
 * - 通知:這個瀏覽器的桌面通知開關、哪些事件要提示(事件 × 管道,蓋在網站預設上)、靜音的隧道。
 * - 外觀:主題(系統/淺色/深色)、顯示大小(小/中/大 + 細調滑桿)、各頁的卡片 / 列表(存在帳號上)。
 * - 終端機:預設字型 / 字級 / 配色(單一裝置的覆寫在終端機頁的「外觀」按鈕)、斷線後保留 shell。
 * - 遠端桌面:剪貼簿方向(存在帳號上,站台設定是上限)、畫質與聲音的預設(這台瀏覽器)。
 *   變更即時套用並寫入本機(cookie/localStorage),帳號層的值同步到後端 UserSettings(跨裝置)。
 * - 安全性:登入安全性(passkey / 驗證器 App / 復原碼)。
 * - 已連接的應用程式:授權過的 MCP / AI 客戶端(OAuth grants),可撤銷;另有連到 MCP 頁的設定入口。
 * User preferences modal, opened from the sidebar footer gear button. A rail + content layout: on
 * desktop the rail holds the account and the tabs, on phones the tabs become a row above the content;
 * the dialog has a fixed height, so switching tabs never resizes it (long tabs scroll). Tabs:
 * - General: account (phones), language, about.
 * - Notifications: this browser's desktop switch, which events notify (event × channel over the site defaults),
 *   muted tunnels.
 * - Appearance: theme, display size (S/M/L + fine slider), card / list per page (on the account).
 * - Terminal: default font / size / colour scheme (a device's own override lives behind the terminal page's
 *   Appearance button), keeping shells after a disconnect.
 * - Remote desktop: clipboard direction (on the account, capped by the site setting), quality, display (scaling,
 *   resolution, HiDPI) and sound defaults
 *   (this browser). Changes apply instantly; account-level values sync to the backend UserSettings.
 * - Security: sign-in security (passkeys, authenticator app, recovery codes).
 * - Connected apps: authorized MCP / AI clients with revoke, plus a pointer to the MCP page.
 */
import React, { useState } from "react";
import Link from "next/link";
import { ALargeSmall, AppWindow, ArrowRight, Bell, Bot, Braces, ClipboardPaste, Gauge, Globe, Info, LayoutGrid, List, Monitor, MonitorPlay, Moon, Palette, Plug, ShieldCheck, SlidersHorizontal, Sun, Terminal as TerminalIcon, KeyRound, Volume2, VolumeX, ZoomIn } from "lucide-react";
import { NotifyPrefsPanel } from "@/components/notify/NotifyPrefsPanel";
import { InstallAppPanel } from "@/components/app/InstallAppPanel";
import { Modal } from "@/components/ui/Modal";
import { NavTabs } from "@/components/ui/nav-tabs";
import { Segmented } from "@/components/ui/segmented";
import { Section } from "@/components/ui/section";
import { AboutTelepy } from "@/components/brand/AboutTelepy";
import { useAuth } from "@/lib/auth";
import { useI18n, LOCALE_NATIVE_NAMES, SUPPORTED_LOCALES, type LanguagePreference } from "@/lib/i18n";
import {
    UI_SCALE_MAX,
    UI_SCALE_MIN,
    UI_SCALE_PRESET_ORDER,
    UI_SCALE_PRESETS,
    UI_SCALE_STEP,
    uiScalePreset,
    type Theme,
    type UiScalePreset,
} from "@/lib/userPrefs";
import { useThemePreference } from "@/hooks/useThemePreference";
import { useUiScale } from "@/hooks/useUiScale";
import { useTerminalDefaults } from "@/hooks/useTerminalDefaults";
import { useDesktopClipboard } from "@/hooks/useDesktopClipboard";
import { useViewModes } from "@/hooks/useViewMode";
import { VIEW_PAGES, viewModeOf } from "@/lib/viewModes";
import { DisplaySettings } from "@/components/desktop/DisplaySettings";
import { useDesktopDisplay } from "@/hooks/useDesktopDisplay";
import { CLIPBOARD_LABEL, CLIPBOARD_VALUES, clipboardAllowed, QUALITY_HINT, QUALITY_LABEL, QUALITY_VALUES, type AudioPref, type DesktopQuality } from "@/lib/desktop";
import { resolveTerminalAppearance } from "@/lib/terminalAppearance";
import { defaultsPatch, TerminalAppearanceFields, TerminalPreview } from "@/components/tunnels/TerminalAppearance";
import { useCustomSchemes } from "@/hooks/useTerminalSchemes";
import type { TranslationKey } from "@/locales/en";
import { SavedLogins } from "@/components/layout/SavedLogins";
import { hasFeature } from "@/lib/features";
import { TerminalDetachPref } from "@/components/tunnels/TerminalDetachPref";
import { ShellHistoryPref } from "@/components/tunnels/ShellHistoryPref";
import { ConnectedApps } from "./ConnectedApps";
import { SecuritySettings } from "./SecuritySettings";
import { ChangePasswordSection } from "@/components/passwords/ChangePasswordSection";
import { SsoLinks } from "@/components/layout/SsoLinks";
import { SignInHistory } from "./SignInHistory";
import { SignInDevices } from "./SignInDevices";
import type { PrefsTab } from "@/lib/prefsLink";

// 分頁的清單在 lib（`?prefs=<分頁>` 的連結也用它）。/ The tab list lives in lib (the `?prefs=<tab>` link uses it too).
export type { PrefsTab };

/** 從別的頁打開偏好設定的某個分頁。/ Open Preferences at a tab from another page. */
export const OPEN_PREFS_EVENT = "telepy:open-prefs";

export function openPreferences(tab: PrefsTab) {
    window.dispatchEvent(new CustomEvent(OPEN_PREFS_EVENT, { detail: tab }));
}

const SCALE_LABEL: Record<UiScalePreset, TranslationKey> = {
    small: "prefs.uiScaleSmall",
    medium: "prefs.uiScaleMedium",
    large: "prefs.uiScaleLarge",
};

export function UserPreferencesModal({ isOpen, onClose, initialTab }: { isOpen: boolean; onClose: () => void; initialTab?: PrefsTab }) {
    const { user } = useAuth();
    const { t, language, setLanguage } = useI18n();
    // THEME_EVENT / UI_SCALE_EVENT 同步:sidebar 的切換器改了,這裡的選取狀態也會跟著動(反之亦然)。
    // Synced over THEME_EVENT / UI_SCALE_EVENT so this modal and the sidebar switchers never disagree.
    const [theme, changeTheme] = useThemePreference();
    const [scale, changeScale] = useUiScale();
    const [terminalDefaults, changeTerminalDefaults] = useTerminalDefaults();
    const customSchemes = useCustomSchemes();
    const terminalLook = resolveTerminalAppearance(terminalDefaults, null, customSchemes);
    const clipboard = useDesktopClipboard();
    const [viewModes, setViewModeFor] = useViewModes();
    // 遠端桌面的偏好(存在帳號上;桌面頁讀寫同一份)。/ The remote desktop preferences, on the account (shared with the desktop page).
    const [desktopPrefs, setDesktopPrefs] = useDesktopDisplay();
    const quality = desktopPrefs.quality;
    const setQuality = (q: DesktopQuality) => setDesktopPrefs({ quality: q });
    const audio: AudioPref = desktopPrefs.audio ? "on" : "off";
    const setAudio = (a: AudioPref) => setDesktopPrefs({ audio: a === "on" });
    const [chosenTab, setTab] = useState<PrefsTab>("general");
    // 從別的頁指定分頁打開。/ Opened at a given tab from another page.
    React.useEffect(() => {
        if (isOpen && initialTab) setTab(initialTab);
    }, [isOpen, initialTab]);

    const tabs = [
        { value: "general" as const, label: t("prefs.tabGeneral"), hint: t("prefs.tabGeneralHint"), icon: <SlidersHorizontal /> },
        { value: "notify" as const, label: t("notifyPrefs.tab"), hint: t("notifyPrefs.tabHint"), icon: <Bell /> },
        { value: "appearance" as const, label: t("prefs.tabAppearance"), hint: t("prefs.tabAppearanceHint"), icon: <Palette /> },
        // 功能被關掉就不顯示那一頁。/ A tab of a turned-off feature is hidden.
        ...(hasFeature(user, "terminal") ? [{ value: "terminal" as const, label: t("prefs.tabTerminal"), hint: t("prefs.tabTerminalHint"), icon: <TerminalIcon /> }] : []),
        ...(hasFeature(user, "remote_desktop") ? [{ value: "desktop" as const, label: t("prefs.tabDesktop"), hint: t("prefs.tabDesktopHint"), icon: <MonitorPlay /> }] : []),
        { value: "security" as const, label: t("prefs.tabSecurity"), hint: t("prefs.tabSecurityHint"), icon: <ShieldCheck /> },
        // 存好的登入只給遠端桌面用；那個功能被關掉就不顯示。/ Saved logins only serve remote desktops; hidden when that is off.
        ...(hasFeature(user, "remote_desktop") ? [{ value: "logins" as const, label: t("prefs.tabLogins"), hint: t("prefs.tabLoginsHint"), icon: <KeyRound /> }] : []),
        { value: "apps" as const, label: t("prefs.tabApps"), hint: t("prefs.tabAppsHint"), icon: <Bot /> },
        // 裝成 app（PWA）：這台瀏覽器怎麼裝、裝了有什麼不同。/ Install as an app (PWA): how, and what changes.
        { value: "install" as const, label: t("prefs.tabInstall"), hint: t("prefs.tabInstallHint"), icon: <AppWindow /> },
    ];

    // 選到的分頁被藏起來(功能剛被關掉)就回「一般」。/ Fall back to General when the chosen tab is hidden.
    const tab: PrefsTab = tabs.some((x) => x.value === chosenTab) ? chosenTab : "general";

    const initial = user?.username?.slice(0, 1);
    const role = (
        <span className={`shrink-0 rounded-sm px-1.5 py-px text-xs ${user?.is_superuser ? "bg-primary/10 text-primary" : "bg-muted text-muted-foreground"}`}>
            {user?.is_superuser ? t("settings.roleAdmin") : t("settings.roleUser")}
        </span>
    );

    const languageOptions: { value: LanguagePreference; label: string }[] = [
        { value: "auto", label: t("language.auto") },
        ...SUPPORTED_LOCALES.map((l) => ({ value: l, label: LOCALE_NATIVE_NAMES[l] })),
    ];

    // 窄的時候不放圖示，「システム」這類字才不會折成兩行。/ No icons when narrow, so labels like "システム" stay on one line.
    const themeIcon = (icon: React.ReactNode) => <span className="hidden @sm:inline-flex">{icon}</span>;
    const themeOptions: { value: Theme; label: string; icon: React.ReactNode }[] = [
        { value: "system", label: t("prefs.themeSystem"), icon: themeIcon(<Monitor size={14} />) },
        { value: "light", label: t("prefs.themeLight"), icon: themeIcon(<Sun size={14} />) },
        { value: "dark", label: t("prefs.themeDark"), icon: themeIcon(<Moon size={14} />) },
    ];

    // 預設值之外的百分比(滑桿細調過)沒有對應的分段,軌道上就不亮任何一格。
    // A percentage set by the slider that matches no preset leaves every segment unselected.
    const scalePreset = uiScalePreset(scale);
    // 窄的時候只寫小 / 中 / 大（百分比在下面的微調旁，也在滑過提示），一行放得下。
    // When narrow only Small / Medium / Large (the percentage sits next to the fine-tune below and in the hover text), so it stays on one line.
    const scaleOptions: { value: UiScalePreset | "custom"; label: React.ReactNode; title: string }[] = UI_SCALE_PRESET_ORDER.map((p) => ({
        value: p,
        label: (
            <>
                {t(SCALE_LABEL[p])}
                <span className="hidden @md:inline"> · {UI_SCALE_PRESETS[p]}%</span>
            </>
        ),
        title: `${t(SCALE_LABEL[p])} · ${UI_SCALE_PRESETS[p]}%`,
    }));

    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("prefs.title")}
            icon={<SlidersHorizontal />}
            size="5xl"
            fixedHeight
            nav={
                <div className="space-y-4">
                    {/* 帳號(桌面在側欄上方;手機放在「一般」分頁裡)。/ Account: top of the rail on desktop, in General on phones. */}
                    <div className="hidden items-center gap-2.5 px-1.5 sm:flex" aria-label={t("settings.accountTitle")}>
                        <span className="grid size-9 shrink-0 place-items-center rounded-full bg-foreground text-background uppercase" aria-hidden>
                            {initial}
                        </span>
                        <span className="min-w-0 flex-1">
                            <span className="block truncate text-sm text-foreground">{user?.username}</span>
                            {role}
                        </span>
                    </div>
                    <NavTabs tabs={tabs} value={tab} onChange={setTab} aria-label={t("prefs.title")} />
                </div>
            }
        >
            {tab === "general" && (
                // 手機上間距小一點、語言放得下就一排四個：這一頁內容固定，要整頁放得下，不能只差幾 px 要捲動。
                // Tighter on phones and the languages in one row of four when they fit: this tab's content is fixed,
                // so it must fit outright instead of scrolling by a few pixels.
                <div className="@container space-y-5 sm:space-y-6">
                    {/* 帳號:只在手機上(桌面在側欄)。/ Account: phones only (the rail shows it on desktop). */}
                    <section className="flex items-center gap-3 rounded-xl border border-border bg-surface p-3 sm:hidden" aria-label={t("settings.accountTitle")}>
                        <span className="grid size-10 shrink-0 place-items-center rounded-full bg-foreground text-lg text-background uppercase" aria-hidden>
                            {initial}
                        </span>
                        <div className="min-w-0 flex-1">
                            <p className="truncate text-foreground">{user?.username}</p>
                            {user?.email && <p className="truncate text-sm text-muted-foreground">{user.email}</p>}
                        </div>
                        {role}
                    </section>

                    {/* 語言 / Language */}
                    <Section icon={<Globe />} title={t("settings.languageTitle")} description={t("settings.languageDescription")}>
                        {/* 窄的時候 2×2（四欄放不下 CJK 標籤），夠寬就一排四個。/ 2×2 when narrow (four columns can't fit CJK labels), one row of four when wide. */}
                        <div className="grid grid-cols-2 gap-1 rounded-xl bg-muted p-1 @lg:grid-cols-4" role="group" aria-label={t("settings.languageTitle")}>
                            {languageOptions.map((option) => {
                                const isActive = language === option.value;
                                return (
                                    <button
                                        key={option.value}
                                        type="button"
                                        aria-pressed={isActive}
                                        onClick={() => setLanguage(option.value)}
                                        className={`rounded-lg px-3 py-1.5 text-sm transition-[color,background-color,box-shadow] ${isActive ? "bg-card text-foreground shadow-card" : "text-muted-foreground hover:text-foreground"}`}
                                    >
                                        {option.label}
                                    </button>
                                );
                            })}
                        </div>
                    </Section>

                    {/* 關於（授權、原始碼、字型、使用聲明；兩個彩蛋）/ About (licence, source, typeface, disclaimer; two easter eggs) */}
                    <Section icon={<Info />} title={t("about.title")}>
                        <AboutTelepy />
                    </Section>
                </div>
            )}

            {tab === "notify" && <NotifyPrefsPanel />}

            {tab === "install" && <InstallAppPanel />}

            {tab === "appearance" && (
                <div className="@container space-y-5 sm:space-y-6">
                    {/* 主題 / Theme */}
                    <Section icon={<Sun />} title={t("prefs.theme")} description={t("prefs.themeDescription")}>
                        <Segmented fullWidth options={themeOptions} value={theme} onChange={changeTheme} aria-label={t("prefs.theme")} />
                    </Section>

                    {/* 顯示大小 / Display size: S / M / L presets + fine slider */}
                    <Section icon={<ALargeSmall />} title={t("prefs.uiScale")} description={t("prefs.uiScaleDescription")}>
                        <Segmented
                            fullWidth
                            options={scaleOptions}
                            value={scalePreset ?? "custom"}
                            onChange={(v) => v !== "custom" && changeScale(UI_SCALE_PRESETS[v])}
                            aria-label={t("prefs.uiScale")}
                        />
                        <div className="flex items-center gap-3 rounded-xl bg-surface px-3.5 py-2.5 ring-1 ring-inset ring-border/80">
                            <span className="shrink-0 text-xs text-muted-foreground">{t("prefs.uiScaleFine")}</span>
                            <input
                                type="range"
                                min={UI_SCALE_MIN}
                                max={UI_SCALE_MAX}
                                step={UI_SCALE_STEP}
                                value={scale}
                                onChange={(e) => changeScale(parseInt(e.target.value, 10))}
                                className="min-w-0 flex-1 accent-primary"
                                aria-label={t("prefs.uiScaleFine")}
                                aria-valuetext={`${scale}%`}
                            />
                            <span className="w-14 shrink-0 rounded-lg bg-muted py-1 text-center font-mono text-sm tabular-nums">{scale}%</span>
                        </div>
                    </Section>

                    {/* 各頁的卡片 / 列表（存在帳號上；頁面上的切換鈕也改這裡）。/ Card / list per page (on the account; the pages' switches change it too). */}
                    <Section icon={<LayoutGrid />} title={t("prefs.views")} description={t("prefs.viewsDescription")}>
                        {/* 每頁一行：窄的時候切換鈕只剩圖示（字留給螢幕閱讀器與滑過提示），不再折成兩行。
                            One line per page: when narrow the toggle shows icons only (the words stay for screen readers and
                            the hover text) instead of folding onto a second line. */}
                        <div className="@container space-y-2">
                            {VIEW_PAGES.map((p) => (
                                <div key={p.id} className="flex items-center justify-between gap-x-3">
                                    <span className="min-w-0 text-sm text-foreground">{t(p.label)}</span>
                                    <Segmented
                                        size="sm"
                                        value={viewModeOf(viewModes, p.id)}
                                        onChange={(m) => setViewModeFor(p.id, m)}
                                        aria-label={t(p.label)}
                                        options={[
                                            { value: "card", label: <span className="sr-only @sm:not-sr-only">{t("ui.cardView")}</span>, title: t("ui.cardView"), icon: <LayoutGrid size={14} /> },
                                            { value: "list", label: <span className="sr-only @sm:not-sr-only">{t("ui.listView")}</span>, title: t("ui.listView"), icon: <List size={14} /> },
                                        ]}
                                    />
                                </div>
                            ))}
                        </div>
                    </Section>
                </div>
            )}

            {tab === "terminal" && (
                <div className="space-y-6">
                    {/* 終端機:預設字型 / 字級 / 配色(與終端機頁「外觀 → 我的預設」是同一份)。
                        Terminal: default font / size / colour scheme (the same values as the terminal's Appearance → My default). */}
                    <Section icon={<TerminalIcon />} title={t("prefs.terminal")} description={t("prefs.terminalDescription")}>
                        <TerminalPreview look={terminalLook} />
                        <TerminalAppearanceFields
                            value={terminalDefaults}
                            look={terminalLook}
                            onChange={(patch) => changeTerminalDefaults(defaultsPatch(patch))}
                        />
                    </Section>

                    {/* 網頁終端機斷線後 shell 留多久（存在帳號上；站台上限、裝置政策會再收窄）。
                        How long a web terminal's shell is kept after a drop (on the account; narrowed by the site and device). */}
                    <TerminalDetachPref />

                    {/* Telepy 的 shell 打的指令寫不寫進裝置的歷史檔（存在帳號上；每條隧道可個別覆寫）。
                        Whether commands typed in Telepy's shells go into the device's history (on the account; per-tunnel override). */}
                    <ShellHistoryPref />
                </div>
            )}

            {tab === "desktop" && (
                <div className="space-y-6">
                    {/* 遠端桌面剪貼簿（存在帳號上；超過站台上限的選項關掉）。/ Remote desktop clipboard (on the account; choices above the site's limit are disabled). */}
                    <Section wrapTitle icon={<ClipboardPaste />} title={t("prefs.desktopClipboard")} description={t("prefs.desktopClipboardDescription")}>
                        <Segmented
                            fullWidth
                            options={CLIPBOARD_VALUES.map((v) => ({ value: v, label: t(CLIPBOARD_LABEL[v]), disabled: !clipboardAllowed(v, clipboard.limit) }))}
                            value={clipboard.effective}
                            onChange={(v) => void clipboard.setChoice(v)}
                            aria-label={t("prefs.desktopClipboard")}
                        />
                        <p className="text-xs text-muted-foreground">
                            {t(clipboard.effective === "off" ? "desktop.clipboard.hint.off" : clipboard.effective === "to_remote" ? "desktop.flow.noteClipboardToRemote" : "desktop.flow.noteClipboardBoth")}
                            {clipboard.limit !== "both" && <> {t("desktop.clipboard.limited", { limit: t(CLIPBOARD_LABEL[clipboard.limit]) })}</>}
                        </p>
                    </Section>

                    {/* 畫質 / 聲音的預設:和遠端桌面頁的欄位是同一份(這台瀏覽器)。
                        Quality / sound defaults: the same values as the desktop page's fields (this browser). */}
                    <Section wrapTitle icon={<Gauge />} title={t("desktop.field.quality")} description={t("prefs.desktopQualityDescription")}>
                        <Segmented
                            fullWidth
                            options={QUALITY_VALUES.map((v) => ({ value: v, label: t(QUALITY_LABEL[v]) }))}
                            value={quality}
                            onChange={setQuality}
                            aria-label={t("desktop.field.quality")}
                        />
                        <p className="text-xs text-muted-foreground">{t(QUALITY_HINT[quality])}</p>
                    </Section>

                    {/* 顯示：縮放、解析度、HiDPI（這台瀏覽器；桌面頁的「設定」面板是同一份）。
                        Display: scaling, resolution, HiDPI (this browser; shared with the desktop page's Settings panel). */}
                    <Section wrapTitle icon={<ZoomIn />} title={t("desktop.display.title")} description={t("prefs.desktopDisplayDescription")}>
                        <DisplaySettings />
                    </Section>

                    <Section wrapTitle icon={<Volume2 />} title={t("desktop.field.sound")} description={t("prefs.desktopSoundDescription")}>
                        <Segmented
                            fullWidth
                            options={[
                                { value: "off" as const, label: t("desktop.sound.off"), icon: <VolumeX size={15} /> },
                                { value: "on" as const, label: t("desktop.sound.on"), icon: <Volume2 size={15} /> },
                            ]}
                            value={audio}
                            onChange={setAudio}
                            aria-label={t("desktop.field.sound")}
                        />
                    </Section>
                </div>
            )}

            {/* 密碼 + 登入安全性 + 最近的登入 / Password, sign-in security (passkeys, authenticator app, recovery codes) + recent sign-ins */}
            {tab === "security" && (
                <div className="space-y-6">
                    <ChangePasswordSection />
                    <SecuritySettings />
                    <SsoLinks />
                    <SignInDevices />
                    <SignInHistory endpoint="/api/auth/sign-ins" description={t("security.signInsDescription")} />
                </div>
            )}

            {tab === "logins" && <SavedLogins onNavigate={onClose} />}

            {tab === "apps" && (
                <div className="space-y-6">
                    {/* MCP app（AI 工具）；CLI 的瀏覽器登入不在這裡，指到 API 頁。/ MCP apps (AI clients); CLI sign-ins point to the API page. */}
                    <ConnectedApps onNavigate={onClose} />

                    {/* 新增 AI 工具的設定步驟在 MCP 頁。/ Setting up a new AI tool happens on the MCP page. */}
                    <Link
                        href="/tunnels/mcp"
                        prefetch={false}
                        onClick={onClose}
                        className="group flex items-center gap-3 rounded-xl border border-border bg-surface px-4 py-3 transition-colors hover:border-foreground/25 hover:bg-muted/50"
                    >
                        <span className="grid size-9 shrink-0 place-items-center rounded-md border border-border bg-card text-foreground/70">
                            <Plug size={16} />
                        </span>
                        <span className="min-w-0 flex-1">
                            <span className="block text-sm text-foreground">{t("prefs.mcpSetupTitle")}</span>
                            <span className="block text-xs text-muted-foreground">{t("prefs.mcpSetupDescription")}</span>
                        </span>
                        <ArrowRight size={15} className="shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5" />
                    </Link>
                    {/* 個人 API token 與 CLI 登入在 API 頁。/ Personal API tokens and CLI sign-ins live on the API page. */}
                    {(hasFeature(user, "api.tokens") || hasFeature(user, "mcp.connect")) && (
                        <Link
                            href={hasFeature(user, "api.tokens") ? "/tunnels/api" : "/tunnels/api?tab=cli"}
                            prefetch={false}
                            onClick={onClose}
                            className="group flex items-center gap-3 rounded-xl border border-border bg-surface px-4 py-3 transition-colors hover:border-foreground/25 hover:bg-muted/50"
                        >
                            <span className="grid size-9 shrink-0 place-items-center rounded-md border border-border bg-card text-foreground/70">
                                <Braces size={16} />
                            </span>
                            <span className="min-w-0 flex-1">
                                <span className="block text-sm text-foreground">{t("prefs.apiPageTitle")}</span>
                                <span className="block text-xs text-muted-foreground">{t("prefs.apiPageDescription")}</span>
                            </span>
                            <ArrowRight size={15} className="shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5" />
                        </Link>
                    )}
                </div>
            )}
        </Modal>
    );
}
