/**
 * 網站設定頁的分頁與分組。設定依 key 前綴分頁；沒有前綴的 key 在 `KEY_HOMES` 寫明放哪一頁——以前它們全掉進
 * 「帳號與註冊」，所以那頁混著 LAN 掃描、裝置公網 IP 查詢和錄影保留天數。測試會讀後端的設定清單，新設定沒有
 * 家就失敗，不會再默默落到第一頁。
 * The site settings page's tabs and groups. Settings go to a tab by key prefix; keys without a feature prefix are
 * placed explicitly in `KEY_HOMES` — they all used to fall into "Account & registration", which is how LAN
 * discovery, the device IP lookup and recording retention ended up there. The test reads the backend's list, so a
 * new setting without a home fails instead of quietly landing on the first tab.
 */
import type { TranslationKey } from "../locales/en.ts";

export type SiteTabId = "general" | "signin" | "commands" | "desktop" | "browser" | "proxy" | "devices" | "ai" | "notify" | "app" | "server";
export type SiteTabGroupId = "accounts" | "features" | "server";

/** 左側欄的分組（手機上是下拉選單的 optgroup）。/ The rail's groups (optgroups of the phone select). */
export const SITE_TAB_GROUPS: readonly { id: SiteTabGroupId; key: TranslationKey; tabs: readonly SiteTabId[] }[] = [
    { id: "accounts", key: "settings.railAccounts", tabs: ["general", "signin"] },
    // App：裝成 app（PWA）時的名稱。/ App: what an installed app (PWA) is called.
    { id: "features", key: "settings.railFeatures", tabs: ["commands", "desktop", "browser", "proxy", "devices", "ai", "notify", "app"] },
    // 伺服器：訪客位址與原本只能寫在 .env 的設定（.env > 這頁 > 預設，一張說明圖）。/ Server: visitor addresses and the former .env-only settings.
    { id: "server", key: "settings.railServer", tabs: ["server"] },
];

export const SITE_TAB_IDS: readonly SiteTabId[] = SITE_TAB_GROUPS.flatMap((g) => g.tabs);

/** 沒有功能前綴的 key 各自的家。/ Homes for keys without a feature prefix. */
const KEY_HOMES: Record<string, SiteTabId> = {
    allow_registration: "general",
    // 註冊要不要先核准（跟 allow_registration 合成一個三選一）。/ Whether sign-ups wait for approval (one choice with allow_registration).
    registration_approval: "general",
    valid_register_domains: "general",
    // 個人 SSH 金鑰的效期：帳號的事。/ Personal SSH key lifetime: an account matter.
    user_key_max_days: "general",
    // API token 的效期：一樣是帳號的事。/ API token lifetime: an account matter too.
    api_token_max_days: "general",
    api_token_allow_never: "general",
    machine_token_allow_never: "general",
    // API 呼叫紀錄留多少：跟 token 放在一起。/ How much of the API call log is kept: next to the tokens.
    api_call_rows_per_credential: "general",
    api_call_rows_total: "general",
    api_call_hourly_days: "general",
    lan_scan_enabled: "devices",
    device_ip_lookup_url: "devices",
    // 區網掃描辨識網頁時帶的 User-Agent。/ The LAN scan's identify User-Agent.
    lan_scan_user_agent: "devices",
    carrier_auto_update: "devices",
    carrier_device_update: "devices",
    // 裝置載體走網頁 port 時帶的 User-Agent。/ The User-Agent device carriers send on the web port.
    carrier_user_agent: "devices",
    // GeoIP 與網卡廠商表的每月更新（面板在伺服器健康頁）。/ Monthly GeoIP and vendor data updates (the panel is on Server health).
    datasets_auto_update: "devices",
    // 終端機錄影檔留幾天。/ How long terminal recordings are kept.
    recording_retention_days: "commands",
};

const PREFIX_HOMES: readonly [string, SiteTabId][] = [
    ["signin_", "signin"],
    ["mfa_", "signin"],
    ["remote_browser_", "browser"],
    ["proxy_", "proxy"],
    ["desktop_", "desktop"],
    ["ai_", "ai"],
    ["notify_", "notify"],
    ["command_", "commands"],
    ["terminal_", "commands"],
    ["client_ip_", "server"],
    ["server_", "server"],
    ["app_", "app"],
];

/** 這個 key 明確的家；沒寫到 = null。/ The key's declared home, or null when none is declared. */
export function declaredTab(key: string): SiteTabId | null {
    if (key in KEY_HOMES) return KEY_HOMES[key];
    return PREFIX_HOMES.find(([prefix]) => key.startsWith(prefix))?.[1] ?? null;
}

/** 這個 key 顯示在哪一頁；新後端多出來、前端還不認得的放第一頁，總比看不到好。/ Where a key shows; unknown ones go to the first tab rather than nowhere. */
export function siteTabOf(key: string): SiteTabId {
    return declaredTab(key) ?? "general";
}

/** `?tab=` 的值；不認得 = 第一頁。/ The `?tab=` value; anything unknown is the first tab. */
export function parseSiteTab(raw: string | null): SiteTabId {
    return SITE_TAB_IDS.find((id) => id === raw) ?? "general";
}

/** 這一頁在哪一組。/ The group a tab sits in. */
export function groupOfTab(tab: SiteTabId): SiteTabGroupId {
    return SITE_TAB_GROUPS.find((g) => g.tabs.includes(tab))!.id;
}
