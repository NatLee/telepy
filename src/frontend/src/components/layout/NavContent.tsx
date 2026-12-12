"use client";

import React, { useEffect, useState } from "react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { Network, Key, FileText, Settings, LogOut, SlidersHorizontal, SquareTerminal, Bot, Plug, Waypoints, ScreenShare, Activity, Clapperboard, ShieldCheck, ShieldAlert, Webhook, TerminalSquare, ScrollText, Braces, HeartPulse, UsersRound, FileCode2 } from "lucide-react";
import { useAuth } from "@/lib/auth";
import { hasFeature, type FeatureId } from "@/lib/features";
import { ADMIN_AREAS, type AdminAreaId } from "@/lib/adminAreas";
import { useCommandApprovals } from "@/components/commands/CommandApprovals";
import { useRegisterQueue } from "@/hooks/useRegisterQueue";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";
import { LanguageSwitcher } from "./LanguageSwitcher";
import { ScaleSwitcher } from "./ScaleSwitcher";
import { ThemeSwitcher } from "./ThemeSwitcher";
import { OPEN_PREFS_EVENT, openPreferences, UserPreferencesModal, type PrefsTab } from "./UserPreferencesModal";
import { isTunnelPagePath } from "@/lib/tunnelPage";
import { Download, X } from "lucide-react";
import { useInstallApp } from "@/hooks/useInstallApp";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { useStoredChoice } from "@/hooks/useStoredChoice";
import { showInstallEntry } from "@/lib/installApp";
import { prefsTabFromSearch, withoutPrefsParam } from "@/lib/prefsLink";

interface NavLink {
    key: TranslationKey;
    href: string;
    icon: React.ReactNode;
    /**
     * 這個頁面屬於哪個功能；管理員替這個人關掉了就不顯示。給一串 = 其中一個開著就顯示（CLI：瀏覽器登入或 API token）。
     * The feature this page belongs to; hidden when turned off. A list = shown while any of them is on (the CLI).
     */
    feature?: FeatureId | FeatureId[];
    /** 子頁：在這區裡時展開在下面（側欄收合時不顯示，頁面上有分頁）。/ Sub-pages, shown below while inside the area (not when collapsed; the page has tabs). */
    children?: { key: TranslationKey; href: string }[];
}

/** 使用者頁（「使用者與權限」的第一頁）：等核准的註冊數掛在這裡。/ The Users page, where the waiting sign-ups count shows. */
const USERS_HREF = "/tunnels/admin/users";

/** 管理區每一區的圖示。/ The icon of each admin area. */
const ADMIN_AREA_ICONS: Record<AdminAreaId, React.ReactNode> = {
    people: <UsersRound size={18} />,
    settings: <Settings size={18} />,
    rules: <ShieldAlert size={18} />,
    activity: <ScrollText size={18} />,
    health: <HeartPulse size={18} />,
};

// 導覽連結以翻譯 key 定義,依區段分組;Header 用攤平後的 navLinks 反查目前頁面標題。
// 依「拿來做什麼」分四區：連線（通道、連進去的畫面，以及在自己電腦上打的指令）、紀錄（誰連著、錄影、日誌）、
// 存取（金鑰、群組、指令規則）、整合（API、MCP、AI 活動、Webhook）。「指令」以前自己一區三條連結（速查、CLI、
// SSH config 編輯器）；速查和 CLI 現在是同一頁（「指令」：找到要做的事，想用 telepy CLI 的話同一頁教你裝），所以收進
// 連線區，剩「指令」與「SSH config 編輯器」兩行。
// Nav links carry translation keys and are grouped by section; the Header resolves the current page title from the
// flattened navLinks. Four sections by what they are for: connect (tunnels, the screens that get you in, and the
// commands you type on your own computer), records (who is connected, recordings, logs), access (keys, groups,
// command rules) and integrations (API, MCP, agent activity, webhooks). Commands used to be a section of three links
// (the sheet, the CLI, the SSH config editor); the sheet and the CLI are one page now ("Commands": find the thing to
// do, and the same page shows how to install the telepy CLI if you want it), so they moved into Connect as two rows:
// Commands and the SSH config editor.
export const navSections: { key: TranslationKey; links: NavLink[]; /** 只有管理員看得到。/ Admins only. */ admin?: boolean }[] = [
    {
        key: "nav.sectionConnect",
        links: [
            { key: "nav.tunnels", href: "/tunnels", icon: <Network size={18} /> },
            { key: "nav.terminal", href: "/tunnels/terminal", icon: <TerminalSquare size={18} />, feature: "terminal" },
            { key: "nav.desktop", href: "/tunnels/desktop", icon: <ScreenShare size={18} />, feature: "remote_desktop" },
            { key: "nav.network", href: "/tunnels/network", icon: <Waypoints size={18} />, feature: "network" },
            { key: "nav.cheatsheet", href: "/tunnels/cheatsheet", icon: <SquareTerminal size={18} /> },
            { key: "nav.sshTidy", href: "/tunnels/ssh-config", icon: <FileCode2 size={18} /> },
        ],
    },
    {
        key: "nav.sectionRecords",
        links: [
            { key: "nav.sessions", href: "/tunnels/sessions", icon: <Activity size={18} /> },
            { key: "nav.recordings", href: "/tunnels/recordings", icon: <Clapperboard size={18} />, feature: "recordings.manage" },
            { key: "nav.logs", href: "/tunnels/logs", icon: <FileText size={18} /> },
        ],
    },
    {
        key: "nav.sectionAccess",
        links: [
            {
                key: "nav.keys",
                href: "/tunnels/keys",
                icon: <Key size={18} />,
                children: [
                    { key: "keys.mine", href: "/tunnels/keys" },
                    { key: "keys.devices", href: "/tunnels/keys/devices" },
                    { key: "groups.key.title", href: "/tunnels/keys/groups" },
                ],
            },
            // 分享用的「人」的群組：自己的個人群組與自己所在的群組。/ People groups for sharing: mine and the ones I'm in.
            { key: "nav.peopleGroups", href: "/tunnels/groups", icon: <UsersRound size={18} /> },
            { key: "nav.commands", href: "/tunnels/commands", icon: <ShieldCheck size={18} />, feature: "command_rules.manage" },
        ],
    },
    {
        // 整合：從別的程式用 Telepy——API（token、可呼叫的端點、呼叫紀錄）、MCP（連線設定 + 已連接的 app）與 AI 開的
        // session、Webhook。/ Integrations: Telepy from other programs — the API, MCP and the agents' sessions, webhooks.
        key: "nav.sectionIntegrations",
        links: [
            { key: "nav.api", href: "/tunnels/api", icon: <Braces size={18} />, feature: ["api.tokens", "mcp.connect"] },
            { key: "nav.mcp", href: "/tunnels/mcp", icon: <Plug size={18} />, feature: "mcp.connect" },
            { key: "nav.activity", href: "/tunnels/activity", icon: <Bot size={18} /> },
            { key: "nav.webhooks", href: "/tunnels/webhooks", icon: <Webhook size={18} />, feature: "webhooks.personal" },
        ],
    },
    {
        // 管理區：上面的頁面只放「我的」，全站的在這裡。以前是十條平的連結，現在依 lib/adminAreas 分成五區（使用者與
        // 權限、網站設定、規則與通知、全站活動、伺服器狀態）；有好幾頁的區進去才展開子頁。
        // The admin section: the pages above only hold "mine"; everyone's live here. It used to be ten flat links;
        // now it is the five areas of lib/adminAreas, and an area with several pages expands only while you're in it.
        key: "nav.admin",
        admin: true,
        links: ADMIN_AREAS.map((area) => ({
            key: area.key,
            href: area.pages[0].href,
            icon: ADMIN_AREA_ICONS[area.id],
            children: area.pages.length > 1 ? area.pages.map((p) => ({ key: p.key, href: p.href })) : undefined,
        })),
    },
];

export const navLinks: NavLink[] = navSections.flatMap((section) => section.links);

/** /tunnels 只比對自己,其他連結比對前綴。/ /tunnels matches exactly; the others match by prefix. */
export function isNavActive(pathname: string, href: string) {
    // 通道頁面（`/tunnels/<id>`）算在「通道」底下。/ A tunnel's page counts under Tunnels.
    if (href === "/tunnels") return pathname === href || isTunnelPagePath(pathname);
    return pathname === href || pathname.startsWith(href);
}

/**
 * 這一行是不是目前的區：它自己，或它的任何一個子頁（管理區的子頁不在父項網址底下）。
 * Whether this row is the current area: itself or any of its sub-pages (admin sub-pages don't share the parent's URL).
 */
export function isLinkActive(link: NavLink, pathname: string) {
    return isNavActive(pathname, link.href) || !!link.children?.some((c) => isNavActive(pathname, c.href));
}

/** 目前的子頁：和父頁同網址的那個只比對自己。/ The current sub-page; the one sharing the parent's URL matches exactly. */
export function activeChild(link: NavLink, pathname: string) {
    return link.children?.find((c) => (c.href === link.href ? pathname === c.href : isNavActive(pathname, c.href)));
}

interface NavContentProps {
    onNavigate?: () => void;
    className?: string; // Used to style the bottom user section
    /** 桌面版 sidebar 收合時只顯示 icon。/ Icon-only rendering for the collapsed desktop sidebar. */
    collapsed?: boolean;
}

/** 目前頁面是淡灰底 + 主色圖示(不浮起、沒有陰影),其餘是安靜的灰字。/ The current page is a flat tinted row with a primary icon — no raised pill. */
function navItemClass(active: boolean, collapsed: boolean, parentOfCurrent = false) {
    return cn(
        "group relative flex items-center gap-3 py-1.5 rounded-md text-sm transition-[color,background-color] duration-150",
        collapsed ? "justify-center px-2" : "px-3",
        // 子頁展開時底色只給子項，父項只留深色字。/ With sub-pages open only the sub-item gets the fill; the parent keeps dark text.
        parentOfCurrent
            ? "text-foreground hover:bg-sidebar-accent [&_svg]:text-primary"
            : active
              ? "bg-sidebar-accent text-foreground [&>svg]:text-primary"
              : "text-muted-foreground hover:bg-sidebar-accent hover:text-foreground"
    );
}

function SectionLabel({ children, collapsed }: { children: React.ReactNode; collapsed: boolean }) {
    if (collapsed) return <div className="my-3 mx-2 border-t border-sidebar-border" />;
    // 五區各有標題：上距收一點，第一個貼著頂端，多兩個標題也不會讓側欄長太多。
    // Five headed sections: a little less space above, none above the first, so the extra headings add little height.
    return (
        <p className="px-3 pt-4 pb-1 text-xs text-muted-foreground/80 first:pt-1">
            {children}
        </p>
    );
}

export function NavContent({ onNavigate, className = "", collapsed = false }: NavContentProps) {
    const pathname = usePathname();
    const { user, logout } = useAuth();
    const { t } = useI18n();
    const approvals = useCommandApprovals();
    // 等管理員核准的註冊數（只有管理員讀）。/ Sign-ups waiting for an administrator (read by admins only).
    const signUps = useRegisterQueue(!!user?.is_superuser)?.pending ?? 0;
    const [prefsOpen, setPrefsOpen] = useState(false);
    // 「安裝 App」的入口（手機 / 平板、還沒裝、沒關掉）。/ The "Install app" entry (phone or tablet, not installed, not dismissed).
    const { guide: installWay, install } = useInstallApp();
    const coarse = useMediaQuery("(pointer: coarse)") === true;
    const [installHidden, setInstallHidden] = useStoredChoice<"0" | "1">("telepy.installEntryHidden", ["0", "1"], "0");
    const offerInstall = showInstallEntry(installWay, coarse, installHidden === "1");
    const onInstall = () => {
        if (installWay === "prompt") void install();
        else openPreferences("install");
    };
    const [prefsTab, setPrefsTab] = useState<PrefsTab | undefined>(undefined);
    // 別的頁要求打開某個分頁（`openPreferences`）。/ Another page asked for a tab (`openPreferences`).
    useEffect(() => {
        const open = (e: Event) => {
            setPrefsTab((e as CustomEvent<PrefsTab>).detail);
            setPrefsOpen(true);
        };
        window.addEventListener(OPEN_PREFS_EVENT, open);
        // 網址帶 `?prefs=<分頁>`（`telepy mfa passkey add` 開的 `/tunnels?prefs=security`）：先把參數從網址拿掉，再照
        // `openPreferences` 的路打開那一頁。側欄在手機上只是藏起來、一直都在（對話框 portal 到 body），所以手機上也是這裡
        // 打開；抽屜裡那一份要等人點開才掛上，那時參數早就拿掉了，不會開兩次。
        // `?prefs=<tab>` in the address (`telepy mfa passkey add` opens `/tunnels?prefs=security`): drop the parameter,
        // then open that tab the way `openPreferences` does. The sidebar is only hidden on phones, never unmounted (the
        // dialog portals to body), so phones open it here too; the drawer's copy mounts only once opened, by when the
        // parameter is gone, so it never opens twice.
        const linked = prefsTabFromSearch(window.location.search);
        if (linked) {
            window.history.replaceState(window.history.state, "", withoutPrefsParam(window.location.pathname, window.location.search, window.location.hash));
            openPreferences(linked);
        }
        return () => window.removeEventListener(OPEN_PREFS_EVENT, open);
    }, []);

    const handleLogout = () => {
        onNavigate?.();
        logout();
    };

    return (
        <>
            <nav className="flex-1 overflow-y-auto px-3 pb-4 space-y-0.5">
                {navSections
                    .filter((section) => !section.admin || user?.is_superuser)
                    // 功能全被關掉的區連標題都不顯示。/ A section whose pages are all turned off shows no heading either.
                    .map((section) => ({ ...section, links: section.links.filter((link) => !link.feature || [link.feature].flat().some((f) => hasFeature(user, f))) }))
                    .filter((section) => section.links.length > 0)
                    .map((section) => (
                    <React.Fragment key={section.key}>
                        <SectionLabel collapsed={collapsed}>{t(section.key)}</SectionLabel>
                        {section.links.map((link) => {
                            const active = isLinkActive(link, pathname);
                            // 等我核准的指令數。/ Commands waiting for my approval.
                            // 使用者與權限：等核准的註冊數（展開時改掛在「使用者」子項上）。/ Users & access: waiting sign-ups (on the Users sub-item while expanded).
                            const badge =
                                link.href === "/tunnels/commands" && approvals.pending.length > 0
                                    ? approvals.pending.length
                                    : link.href === USERS_HREF && signUps > 0 && !(active && !collapsed && link.children)
                                      ? signUps
                                      : null;
                            const badgeTitle = link.href === USERS_HREF ? t("registrations.navPill", { count: badge ?? 0 }) : t("commands.waitingPill", { count: badge ?? 0 });
                            const linkEl = (
                                <Link
                                    key={link.key}
                                    href={link.href}
                                    // prefetch={false}：側邊欄常駐，主頁每 ~5s 因 WebSocket 延遲更新而 re-render，
                                    // Next 的 router-tree hash 隨之改變會「反覆重抓」這幾條 nav 的 RSC(每條 route 一次
                                    // 載入被抓 4~6 次),整批湧出把連線塞爆、拖慢真正在等的 dashboard/profile。內部工具
                                    // 點導覽是刻意行為,點擊時才抓(多幾百毫秒)划算。See TunnelOpenButtons for the same rationale.
                                    // Persistent sidebar × frequent re-renders made these nav routes re-prefetch
                                    // repeatedly, flooding the connection; fetch on click instead.
                                    prefetch={false}
                                    onClick={onNavigate}
                                    title={collapsed ? t(link.key) : undefined}
                                    aria-current={active && !(link.children && !collapsed) ? "page" : undefined}
                                    className={navItemClass(active, collapsed, active && !collapsed && !!link.children)}
                                >
                                    <span className="relative inline-flex">
                                        {link.icon}
                                        {badge !== null && collapsed && <span className="absolute -right-1 -top-1 size-2 rounded-full bg-warning" aria-hidden />}
                                    </span>
                                    {!collapsed && t(link.key)}
                                    {badge !== null && !collapsed && (
                                        <span className="ml-auto rounded-sm bg-warning/15 px-1.5 text-xs leading-5 text-warning tabular-nums" title={badgeTitle}>
                                            {badge}
                                        </span>
                                    )}
                                </Link>
                            );
                            // 在這區裡時，子頁以一條細線掛在父項下面。/ Inside the area, sub-pages hang below the parent on a hairline.
                            const current = active && !collapsed ? activeChild(link, pathname) : undefined;
                            const item = current !== undefined || (active && !collapsed && link.children) ? (
                                <React.Fragment key={link.key}>
                                    {linkEl}
                                    <div className="ml-[1.3rem] space-y-0.5 border-l border-sidebar-border py-0.5 pl-2">
                                        {link.children!.map((c) => {
                                            const on = c === current;
                                            return (
                                                <Link
                                                    key={c.href}
                                                    href={c.href}
                                                    prefetch={false}
                                                    onClick={onNavigate}
                                                    aria-current={on ? "page" : undefined}
                                                    className={cn(
                                                        "flex items-center rounded-md px-2.5 py-1 text-sm transition-colors",
                                                        on ? "bg-sidebar-accent text-foreground" : "text-muted-foreground hover:bg-sidebar-accent hover:text-foreground"
                                                    )}
                                                >
                                                    {t(c.key)}
                                                    {c.href === USERS_HREF && signUps > 0 && (
                                                        <span className="ml-auto rounded-sm bg-warning/15 px-1.5 text-xs leading-5 text-warning tabular-nums" title={t("registrations.navPill", { count: signUps })}>
                                                            {signUps}
                                                        </span>
                                                    )}
                                                </Link>
                                            );
                                        })}
                                    </div>
                                </React.Fragment>
                            ) : (
                                linkEl
                            );
                            return item;
                        })}
                    </React.Fragment>
                ))}
            </nav>

            <div className={`p-3 border-t border-sidebar-border space-y-2.5 ${className}`}>
                {/* 語言(Auto/EN/繁/日)一列,主題(系統/淺色/深色)與顯示大小(小/中/大)並排第二列,
                    都是一鍵切換的分段軌道;收合時各自變成下拉選單。
                    Language (Auto/EN/繁/日) on one row, theme (system/light/dark) and display size
                    (S/M/L) side by side on the next, all one-click segmented tracks; each becomes a
                    dropdown when collapsed. */}
                <div className={collapsed ? "space-y-2" : "space-y-1.5"}>
                    <LanguageSwitcher collapsed={collapsed} />
                    <div className={collapsed ? "space-y-2" : "grid grid-cols-2 gap-1.5"}>
                        <ThemeSwitcher collapsed={collapsed} />
                        <ScaleSwitcher collapsed={collapsed} />
                    </div>
                </div>

                {/* 手機 / 平板上還沒裝成 app：一顆「安裝 App」。瀏覽器給了安裝鈕（Android、Chromium）就直接跳出安裝；iPhone / iPad
                    沒有那種 API，打開偏好設定的安裝分頁（畫著要點的三步）。可以關掉，之後偏好設定裡還有。
                    A phone or tablet that has not installed the app gets "Install app". Where the browser gave a prompt
                    (Android, Chromium) it installs right away; iPhone and iPad have no such API, so it opens the
                    Preferences tab that draws the three taps. It can be dismissed; Preferences keeps it. */}
                {user && offerInstall && !collapsed && (
                    <div className="flex items-center gap-1 rounded-lg border border-sidebar-border bg-card p-1">
                        <button type="button" onClick={onInstall} className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm text-foreground hover:bg-sidebar-accent transition-colors">
                            <Download size={16} className="shrink-0 text-primary" aria-hidden />
                            <span className="min-w-0 [overflow-wrap:anywhere]">{t("app.installShort")}</span>
                        </button>
                        <button type="button" onClick={() => setInstallHidden("1")} title={t("app.installHide")} aria-label={t("app.installHide")} className="grid size-8 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-sidebar-accent hover:text-foreground transition-colors">
                            <X size={14} />
                        </button>
                    </div>
                )}
                {user && offerInstall && collapsed && (
                    <button type="button" onClick={onInstall} title={t("app.installShort")} aria-label={t("app.installShort")} className="flex w-full items-center justify-center px-2 py-2 rounded-lg text-sm font-medium text-primary hover:bg-sidebar-accent transition-colors">
                        <Download size={18} />
                    </button>
                )}

                {/* 使用者列 + 偏好設定齒輪 + 登出 / User row + preferences gear + logout */}
                {user && !collapsed && (
                    <div className="flex items-center gap-2.5 rounded-lg border border-sidebar-border bg-card p-2">
                        <span className="grid place-items-center size-8 rounded-full bg-foreground text-background text-sm shrink-0 uppercase" aria-hidden>
                            {(user.username ?? "?").slice(0, 1)}
                        </span>
                        <div className="flex-1 min-w-0">
                            <p className="text-sm text-foreground truncate leading-tight">{user.username}</p>
                            <p className="text-[0.75rem] text-muted-foreground truncate leading-tight mt-0.5">{user.is_superuser ? t("nav.roleAdministrator") : t("nav.roleUser")}</p>
                        </div>
                        <button
                            type="button"
                            onClick={() => setPrefsOpen(true)}
                            title={t("nav.preferences")}
                            aria-label={t("nav.preferences")}
                            className="grid size-8 place-items-center rounded-md text-muted-foreground hover:bg-sidebar-accent hover:text-foreground transition-colors shrink-0"
                        >
                            <SlidersHorizontal size={16} />
                        </button>
                        <button
                            type="button"
                            onClick={handleLogout}
                            title={t("nav.logout")}
                            aria-label={t("nav.logout")}
                            className="grid size-8 place-items-center rounded-md text-muted-foreground hover:bg-destructive/10 hover:text-destructive transition-colors shrink-0"
                        >
                            <LogOut size={16} />
                        </button>
                    </div>
                )}
                {user && collapsed && (
                    <>
                        <button
                            type="button"
                            onClick={() => setPrefsOpen(true)}
                            title={t("nav.preferences")}
                            aria-label={t("nav.preferences")}
                            className="flex w-full items-center justify-center px-2 py-2 rounded-lg text-sm font-medium text-muted-foreground hover:bg-sidebar-accent hover:text-foreground transition-colors"
                        >
                            <SlidersHorizontal size={18} />
                        </button>
                        <button
                            type="button"
                            onClick={handleLogout}
                            title={t("nav.logout")}
                            aria-label={t("nav.logout")}
                            className="flex w-full items-center justify-center px-2 py-2 rounded-lg text-sm font-medium text-muted-foreground hover:bg-destructive/10 hover:text-destructive transition-colors"
                        >
                            <LogOut size={18} />
                        </button>
                    </>
                )}
            </div>

            <UserPreferencesModal
                isOpen={prefsOpen}
                initialTab={prefsTab}
                onClose={() => {
                    setPrefsOpen(false);
                    setPrefsTab(undefined);
                }}
            />
        </>
    );
}
