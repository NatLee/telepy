/**
 * 「從你的電腦連到裝置」要的資料，指令速查頁與通道頁面的「連到裝置」分頁共用一份：某條通道的 ssh config（別名、帳號、
 * 伺服器位址）、這個人 `telepy login` 過哪些電腦、以及上次選的跑法。
 * What "connect to the device from your computer" needs, one copy for the command sheet and the tunnel page's
 * "Connect to it" tab: a tunnel's ssh config (aliases, accounts, server address), the computers this person ran
 * `telepy login` on, and the way they picked last time.
 */
import { apiFetch, readJson } from "@/lib/api";
import { grantHost } from "@/lib/cliSignIns";
import { CONNECT_MODES, type ConnectMode } from "@/lib/forwardRecipes";
import type { OAuthGrant } from "@/types/oauth";
import type { TargetUser } from "@/types/tunnel";
import { configPath } from "@/lib/configPath";

/** `/tunnels/server/config/{id}` 的回應（含指令速查用的結構化欄位）。/ Config endpoint response. */
export interface TunnelConfigData {
    config: string;
    usernames: TargetUser[];
    /** alias = telepy-<網域>-<port>；legacy_alias = 舊版共用的名稱。/ alias = telepy-<domain>-<port>; legacy_alias = the old shared one. */
    server: { alias: string; host: string; port: string; legacy_alias?: string };
    /** 隧道的預設帳號（我能用時）。/ The tunnel's default account, when I may use it. */
    default_username_id?: number | null;
    /** 我的裝置別名前綴（個人設定，空 = 不加）。/ My device alias prefix (personal setting; empty = none). */
    alias_prefix?: string;
    /** `also`：這個字在電腦上還有別的意思（`lib/hostNames.ts`）。/ `also`: the word means something else on a computer. */
    hosts: { alias: string; username: string; username_id: number; also?: string | null }[];
    reverse_port: number;
    /** 筆電要存成 known_hosts_path 的行（Telepy 的主機金鑰）；gateway 沒有金鑰時是空字串。/ Lines to save as known_hosts_path. */
    known_hosts: string;
    known_hosts_path: string;
    /** 網頁一律要 auto（`configPath`）：伺服器區塊的 ProxyCommand 是 telepy-carrier。/ The web always asks for auto (`configPath`). */
    transport: "ssh" | "auto" | "websocket";
    ws_url: string;
    /** telepy-carrier 從哪下載（加 `/<target>`）。/ Where telepy-carrier comes from (plus `/<target>`). */
    carrier_url: string;
    carrier_path: string;
}

/**
 * 一條通道、一個帳號的 config（`usernameId` 不是它的帳號就用預設的，沒有預設用第一個）；讀不到 = null。
 * 多個目標使用者時，未篩選的別名是 name-user；跟 SSH config 視窗一樣只取一位，別名才是通道名稱。
 * One tunnel's config for one account (`usernameId` when it is one of its accounts, else the default, else the first);
 * null when it can't be read. With several accounts the unfiltered aliases are name-user, so one account is asked for,
 * like the SSH config dialog does, and the alias is the tunnel's name.
 */
export async function fetchTunnelConfig(tunnelId: number, usernameId: number | null): Promise<TunnelConfigData | null> {
    const res = await apiFetch(configPath(tunnelId));
    if (!res.ok) return null;
    let data = (await res.json()) as TunnelConfigData;
    const users = data.usernames ?? [];
    if (users.length > 1) {
        const uid = users.some((u) => u.id === usernameId) ? usernameId! : users.some((u) => u.id === data.default_username_id) ? data.default_username_id! : users[0].id;
        const one = await apiFetch(configPath(tunnelId, { username_id: uid }));
        if (one.ok) data = (await one.json()) as TunnelConfigData;
    }
    return data;
}

/**
 * `telepy login` 過的電腦名稱（"" = 沒報名稱）；看不到連線的 app（沒有 `mcp.connect`）或讀不到 = 空。
 * The computers `telepy login` ran on ("" = unnamed); empty when connected apps can't be seen or read.
 */
export async function fetchCliSignIns(canSee: boolean): Promise<string[]> {
    if (!canSee) return [];
    const res = await apiFetch("/api/oauth/grants").catch(() => null);
    const list = res?.ok ? await readJson<OAuthGrant[]>(res) : null;
    return (Array.isArray(list) ? list : []).map(grantHost).filter((h): h is string => h !== null);
}

const MODE_STORAGE_KEY = "telepy.cheatsheetMode";

/** 上次選的跑法（沒有 = null）。/ The way picked last time (none = null). */
export function readSavedMode(): ConnectMode | null {
    try {
        const saved = localStorage.getItem(MODE_STORAGE_KEY);
        return saved && (CONNECT_MODES as readonly string[]).includes(saved) ? (saved as ConnectMode) : null;
    } catch {
        return null;
    }
}

export function saveMode(mode: ConnectMode): void {
    try {
        localStorage.setItem(MODE_STORAGE_KEY, mode);
    } catch {
        /* 忽略 / ignore */
    }
}

/** 與後端 sanitize_host_alias 相同（沒有目標使用者、config 裡沒有裝置區塊時才用到）。/ Mirrors the backend alias sanitizer. */
export function sanitizeAlias(value: string): string {
    const v = value.trim().replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
    return v || "telepy-endpoint";
}
