/**
 * 個人 API token 的純函式：scope 清單（MCP 的 + tunnels:manage）、到期選項 → `expires_at`、卡片狀態、
 * 說明圖的三條路（網頁登入 / MCP app / token）與「撤銷切掉哪一段」、CLI / curl 範例。`apiTokens.test.ts` 有測試。
 * Pure helpers for personal API tokens: the scope list (MCP's plus tunnels:manage), expiry presets → `expires_at`,
 * the card state, the explainer's three lanes (web sign-in / MCP apps / token) and what a revoke cuts, and the
 * CLI / curl examples.
 */
import { addDays } from "./keyExpiry.ts";
import type { SpotState } from "./flow.ts";
import type { TranslationKey } from "../locales/en.ts";

/** 順序 = 後端 `auth::api_tokens::all_scopes`。/ Same order as the backend. */
export const TOKEN_SCOPES = ["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:join", "tunnels:share", "tunnels:delete", "tunnels:manage"] as const;
export type TokenScope = (typeof TOKEN_SCOPES)[number];

/** 新 token 預設勾的：只讀。/ Ticked by default for a new token: read-only. */
export const DEFAULT_SCOPES: TokenScope[] = ["tunnels:read"];

export const TOKEN_EXPIRY_PRESETS = ["7", "30", "90", "365", "custom", "never"] as const;
export type TokenExpiryPreset = (typeof TOKEN_EXPIRY_PRESETS)[number];
/** 送給後端表示「不會到期」的值（漏填不算，一定要明說）。/ What the backend takes for "never expires" (it has to be said). */
export const NEVER = "never";
/** 不會到期的 token 這麼多天沒用就標出來（後端 `UNUSED_DAYS`；清單用後端給的 `unused_too_long`）。
 *  A never-expiring token unused this long is flagged (the backend's `UNUSED_DAYS`; lists use its `unused_too_long`). */
export const UNUSED_DAYS = 90;

/** 站台的 token 規則（`GET /api/auth/tokens/routes` 的 `limits`）。`max_days` 0 = 不限，可以不到期。
 *  The site's token rules. `max_days` 0 = no limit, and a token may never expire. */
export interface TokenLimits {
    max_days: number;
    /** 個人 token 可以不到期嗎（站台開關開著、而且沒設最長效期）。/ Whether a personal token may never expire. */
    allow_never?: boolean;
    unused_days: number;
    max_tokens: number;
}

/**
 * 這個站台能選的到期選項：設了最長效期就拿掉「不會到期」和比它長的固定天數（自選日期留著，日期欄會擋）。
 * The expiry choices this site offers: with a longest lifetime, "never" and the longer presets go (the date choice
 * stays; its field enforces the limit).
 */
export function tokenExpiryPresets(maxDays: number, allowNever = true): TokenExpiryPreset[] {
    if (maxDays <= 0) return TOKEN_EXPIRY_PRESETS.filter((p) => allowNever || p !== "never");
    return TOKEN_EXPIRY_PRESETS.filter((p) => p === "custom" || (p !== "never" && Number(p) <= maxDays));
}

/**
 * 這把 token 的裝置代理連得到哪裡。沒有 `proxy:use` = null（沒有代理可言）；有、而清單是 null = `any`（裝置到得了的都行，
 * 要標出來：沒寫的話看起來跟有限制的一樣）；清單是空的 = `none`（存的清單讀不出來，後端一律拒絕）；其餘 = 那份清單。
 * Where this token's device proxy reaches. No `proxy:use` = null (there is no proxy to speak of); with it and a null
 * list = `any` (anywhere the device reaches — said out loud, or it reads like a limited one); an empty list = `none`
 * (the stored list was unreadable, and the backend refuses everything); otherwise the list.
 */
export type ProxyReach = { kind: "any" } | { kind: "none" } | { kind: "only"; list: readonly string[] };
export function proxyReach(scopes: readonly string[], list: readonly string[] | null | undefined): ProxyReach | null {
    if (!scopes.includes("proxy:use")) return null;
    if (list === null || list === undefined) return { kind: "any" };
    return list.length === 0 ? { kind: "none" } : { kind: "only", list };
}

/** 目的地清單管不到的 scope：瀏覽器在 Telepy 伺服器上跑、掃描只看裝置的網路（後端 `proxy/destinations.rs` 只擋代理）。
 *  The scopes a destination list does not limit: the browser runs on the Telepy server and scans look at the device's
 *  network (the backend's list only gates the proxy). */
export function unlistedScopes(scopes: readonly string[]): string[] {
    return scopes.filter((s) => s === "browser:use" || s === "network:scan");
}

export interface ApiToken {
    id: number;
    name: string;
    prefix: string;
    scopes: string[];
    tunnels: { id: number; name: string | null }[] | null;
    /** 裝置代理只准連到這些（null = 不限）。/ Where the device proxy may connect (null = anywhere). */
    proxy_destinations?: string[] | null;
    /** 清單才有：擁有者帳號停用了，這把現在每次使用都被拒絕。/ In lists: its owner's account is disabled, so it is refused for now. */
    owner_disabled?: boolean;
    /** null = 不會到期。/ null = it never expires. */
    expires_at: string | null;
    never_expires?: boolean;
    /** 上次使用（沒用過 = 建立）到現在幾天。/ Days since it was last used (never used: since it was made). */
    idle_days?: number | null;
    /** 不會到期又太久沒用：該撤銷了。/ Never expires and long unused: worth revoking. */
    unused_too_long?: boolean;
    created_at: string;
    last_used_at: string | null;
    last_used_ip: string | null;
    revoked_at: string | null;
    expired: boolean;
    active: boolean;
    sessions: number;
    /** 開著的腳本瀏覽器。/ Scripted browsers open right now. */
    browsers?: number;
    /** 建立以來的呼叫次數（紀錄只留 90 天）。/ Calls since it was created (the log keeps 90 days). */
    call_count?: number;
    /** 最近的呼叫摘要。/ The recent-call summary. */
    calls?: { calls_24h: number; calls_7d: number; errors_7d: number; last_call_at: string | null; last_status: number | null };
}

/** 選項 → 送給後端的 `expires_at`：「那天本地時間結束」的 ISO 時間，或 `"never"`。自選日期不合法、超過站台的最長效期
 *  （`maxDays` > 0）、或站台不准不到期 = undefined（還不能送）。
 *  Choice → the `expires_at` to send: the end of that local day as ISO, or `"never"`. An invalid custom date, one past
 *  the site's longest lifetime (`maxDays` > 0), or "never" where the site forbids it = undefined. */
export function tokenExpiryValue(preset: TokenExpiryPreset, customDate: string, now: Date = new Date(), maxDays = 0, allowNever = true): string | undefined {
    if (preset === "never") return maxDays > 0 || !allowNever ? undefined : NEVER;
    const date = preset === "custom" ? customDate : addDays(Number(preset), now);
    if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) return undefined;
    const [y, m, d] = date.split("-").map(Number);
    const end = new Date(y, m - 1, d, 23, 59, 59);
    if (end.getTime() <= now.getTime()) return undefined;
    if (maxDays > 0 && date > addDays(maxDays, now)) return undefined;
    return end.toISOString();
}

export type TokenState = "active" | "soon" | "expired" | "revoked";

/** 7 天內到期 = soon；不會到期的永遠不是 soon / expired。/ Within 7 days = soon; a token that never expires is neither soon nor expired. */
export function tokenState(t: Pick<ApiToken, "revoked_at" | "expires_at" | "never_expires">, now: number = Date.now()): TokenState {
    if (t.revoked_at) return "revoked";
    if (t.never_expires || t.expires_at === null) return "active";
    const at = Date.parse(t.expires_at);
    if (Number.isNaN(at) || at <= now) return "expired";
    return at - now <= 7 * 86_400_000 ? "soon" : "active";
}

/** 還能用：沒撤銷也沒到期。/ Still works: neither revoked nor expired. */
export function tokenWorks(t: Pick<ApiToken, "revoked_at" | "expires_at" | "never_expires">, now: number = Date.now()): boolean {
    const s = tokenState(t, now);
    return s === "active" || s === "soon";
}

/**
 * 一把還有效的 token 為什麼現在每次使用都被拒絕（沒被拒絕 = null）。後端沒有撤銷它，條件消失就恢復，所以清單不能只寫
 * 「有效」：
 *   `owner_disabled`  擁有者帳號停用了（管理員看別人的 token 時才看得到）
 *   `step_up`         通道 token 建好之後，通道才開「先確認身分」（機器沒有第二因素）：開不了新連線，查看通道還行
 *   `account_missing` 通道 token 綁的帳號已經從通道拿掉
 *   `no_tunnels`      個人 token 限定的通道全被刪掉了（`tunnels: []`）
 * 一次只回一個，由上而下：越上面越是「整把都不行」。
 * Why a token that still works is refused at every use right now (null = it is not). The backend did not revoke it and
 * it works again once the cause goes, so a list cannot just say "Active": the owner's account is disabled (seen by an
 * admin looking at someone's tokens); the tunnel turned "confirm first" on after the tunnel token was made (a machine
 * has no second factor); the tunnel token's account was removed from the tunnel; every tunnel a personal token was
 * limited to is gone (`tunnels: []`). One reason at a time, the broadest first.
 */
export type TokenRefusal = "owner_disabled" | "step_up" | "account_missing" | "no_tunnels";
export function tokenRefusal(t: Pick<ApiToken, "tunnels" | "owner_disabled"> & { step_up?: boolean; account_missing?: boolean }): TokenRefusal | null {
    if (t.owner_disabled === true) return "owner_disabled";
    if (t.step_up === true) return "step_up";
    if (t.account_missing === true) return "account_missing";
    return Array.isArray(t.tunnels) && t.tunnels.length === 0 ? "no_tunnels" : null;
}

/**
 * 這把 token 的代理現在真的走得通嗎：token 還能用、而且沒有被拒絕（`tokenRefusal`）。走不通就不必警告「可連到任何地方」——
 * 後端一律拒絕，也沒有東西要撤銷。
 * Whether this token's proxy can be used at all right now: the token works and nothing refuses it (`tokenRefusal`).
 * When it cannot, "reaches anywhere" is not a warning to give: the backend refuses everything.
 */
export function proxyUsable(t: Pick<ApiToken, "revoked_at" | "expires_at" | "never_expires" | "tunnels" | "owner_disabled"> & { step_up?: boolean; account_missing?: boolean }, now: number = Date.now()): boolean {
    return tokenWorks(t, now) && tokenRefusal(t) === null;
}

/** 可以撤銷的（還沒撤銷、還沒到期）在前，新的在前。/ Live ones first, newest first. */
export function sortTokens(list: ApiToken[], now: number = Date.now()): ApiToken[] {
    const live = (t: ApiToken) => (tokenState(t, now) === "active" || tokenState(t, now) === "soon" ? 0 : 1);
    return [...list].sort((a, b) => live(a) - live(b) || b.id - a.id);
}

/**
 * 建立 token 時勾 / 取消一個 scope。`tunnels:manage` 包含 `tunnels:join`（後端 `api_tokens::grants`），畫面照實顯示：
 * 勾 manage 就一起勾 join，取消 join 就連 manage 一起取消。結果照 `TOKEN_SCOPES` 的順序。
 * Tick or untick a scope when creating a token. `tunnels:manage` includes `tunnels:join` (backend `api_tokens::grants`),
 * and the page shows it as it is: ticking manage ticks join too, unticking join unticks manage. In `TOKEN_SCOPES` order.
 */
export function toggleTokenScope(prev: readonly string[], scope: string): string[] {
    const on = !prev.includes(scope);
    const next = new Set(prev);
    if (on) {
        next.add(scope);
        if (scope === "tunnels:manage") next.add("tunnels:join");
    } else {
        next.delete(scope);
        if (scope === "tunnels:join") next.delete("tunnels:manage");
    }
    return TOKEN_SCOPES.filter((s) => next.has(s));
}

/** 會改東西的 scope（其餘只讀）；跟 `SCOPE_META.changes` 一樣。/ Scopes that change things (the rest only read); as `SCOPE_META.changes`. */
export const CHANGING_SCOPES: readonly string[] = ["ssh:exec", "ssh:files", "browser:use", "proxy:use", "tunnels:join", "tunnels:share", "tunnels:delete", "tunnels:manage"];

/** 一個危險的 scope 自己的話：名稱旁邊的短註、勾的時候問什麼。/ A danger scope's own words: the short note by its name and what is asked when it is ticked. */
export interface DangerText {
    note: TranslationKey;
    title: TranslationKey;
    body: TranslationKey;
    confirm: TranslationKey;
}

/**
 * 後果特別重的 scope（後端 `oauth::DANGER_SCOPES`）：把存取權給別人、刪掉救不回來的通道。勾的時候畫面會再確認一次，各說
 * 各的後果；建立 token 時要在 `confirm` 裡再點名一次。`tunnels:manage` 都不包含：兩個都是另外給的。
 * The scopes with the heaviest consequences (backend `oauth::DANGER_SCOPES`): letting others in, and deleting what does
 * not come back. The page asks once more when one is ticked, each in its own words, and creating a token names it again
 * in `confirm`. `tunnels:manage` includes neither: both are given apart.
 */
export const DANGER_TEXT: Readonly<Record<string, DangerText>> = {
    "tunnels:share": { note: "oauth.danger.shareNote", title: "oauth.danger.shareTitle", body: "oauth.danger.shareBody", confirm: "oauth.danger.shareConfirm" },
    "tunnels:delete": { note: "oauth.danger.deleteNote", title: "oauth.danger.deleteTitle", body: "oauth.danger.deleteBody", confirm: "oauth.danger.deleteConfirm" },
};
export const DANGER_SCOPES: readonly string[] = Object.keys(DANGER_TEXT);

/** 建立 token 時 `confirm` 要帶的：選了的危險 scope。/ What `confirm` carries when a token is created: the danger scopes picked. */
export function confirmedScopes(scopes: readonly string[]): string[] {
    return scopes.filter((s) => DANGER_SCOPES.includes(s));
}

/** CLI 登入（OAuth）能拿到的 scope：沒有 tunnels:manage（tunnels:join、tunnels:share、tunnels:delete 有，要明說）。/ What a
 * CLI sign-in (OAuth) can hold: no tunnels:manage (tunnels:join, tunnels:share and tunnels:delete yes, asked for by name). */
export const OAUTH_SCOPES: readonly string[] = TOKEN_SCOPES.filter((s) => s !== "tunnels:manage");

export type ScopeSummary = { kind: "all" } | { kind: "readOnly" } | { kind: "some"; count: number; total: number };

/**
 * 清單上一句話講完權限：全部 / 只讀 / 幾項中的幾項。`slots` = 這種憑證可能有的全部 scope（不認得的 scope 不算）。
 * One phrase for a credential's scopes in a list: everything / read only / n of total. `slots` = every scope this
 * kind of credential can hold (unknown scopes don't count).
 */
export function scopeSummary(scopes: readonly string[], slots: readonly string[]): ScopeSummary {
    const held = slots.filter((s) => scopes.includes(s));
    if (held.length === slots.length) return { kind: "all" };
    if (held.length > 0 && held.every((s) => !CHANGING_SCOPES.includes(s))) return { kind: "readOnly" };
    return { kind: "some", count: held.length, total: slots.length };
}

// ---------------------------------------------------------------- explainer lanes

export type LaneId = "token" | "web" | "apps";

export interface Lane {
    id: LaneId;
    /** [你那端, 憑證那一段, Telepy, Telepy → 裝置] 的狀態。/ States of [your side, the credential hop, Telepy, Telepy → devices]. */
    from: SpotState;
    credential: SpotState;
    telepy: SpotState;
    devices: SpotState;
    /** 這條路被這次撤銷切掉了。/ This lane is the one the revoke cuts. */
    cut: boolean;
}

/**
 * 三條路：token（筆電 / 腳本 / CI）、網頁登入、MCP app。撤銷一把 token 只切掉 token 那條（它開的 session 一起關），
 * 另外兩條照常——這就是這張圖要說的事。
 * The three lanes; revoking a token cuts only the token lane (its sessions close with it), the other two keep working.
 */
export function tokenLanes(revoked: boolean): Lane[] {
    const up = (id: LaneId): Lane => ({ id, from: "ok", credential: "ok", telepy: "ok", devices: "ok", cut: false });
    const token: Lane = revoked ? { id: "token", from: "ok", credential: "failed", telepy: "waiting", devices: "waiting", cut: true } : up("token");
    return [token, up("web"), up("apps")];
}

// ---------------------------------------------------------------- how a token stops

export type TokenLifeKind = "dated" | "never";
export type LifeSpot = "made" | "used" | "expires" | "unused" | "revoke";

export interface TokenLife {
    kind: TokenLifeKind;
    /** 由左到右的節點；節點之間的線 = 後面那個節點的 `link`。/ Nodes left to right; the line into a node is its `link`. */
    spots: { id: LifeSpot; state: SpotState; link?: SpotState }[];
    /** 沒有人動手也會停嗎。/ Whether it stops with nobody doing anything. */
    endsByItself: boolean;
}

/**
 * 「token 怎麼停用」那張圖：有到期日的到那一天自己停（紅色的終點）；不會到期的沒有終點——太久沒用只會提醒
 * （照樣能用），真的要停只有撤銷，而那一步在等人動手（待命）。
 * The "how a token stops" diagram: a dated token ends by itself on its date (the red end); one that never expires
 * has no end — long disuse only sends a notice (it keeps working) and the one thing that stops it, a revoke, waits
 * for a person.
 */
export function tokenLife(kind: TokenLifeKind): TokenLife {
    if (kind === "dated") {
        return {
            kind,
            endsByItself: true,
            spots: [
                { id: "made", state: "ok" },
                { id: "used", state: "ok", link: "ok" },
                { id: "expires", state: "failed", link: "ok" },
            ],
        };
    }
    return {
        kind,
        endsByItself: false,
        spots: [
            { id: "made", state: "ok" },
            { id: "used", state: "ok", link: "ok" },
            { id: "unused", state: "waiting", link: "ok" },
            { id: "revoke", state: "waiting", link: "waiting" },
        ],
    };
}

/** 說明圖一開始顯示哪一種：開著一把不會到期的 token 就先看那種。/ Which kind the diagram opens on. */
export function lifeKindFor(token: Pick<ApiToken, "never_expires"> | null | undefined): TokenLifeKind {
    return token?.never_expires ? "never" : "dated";
}

/** token 能做的事（說明圖上 Telepy → 裝置那一段的標籤）。/ What the token may do, for the Telepy → devices link. */
export function scopeAbilities(scopes: readonly string[]): TokenScope[] {
    return TOKEN_SCOPES.filter((s) => scopes.includes(s));
}

// ---------------------------------------------------------------- examples

/** CLI 登入、curl、MCP 設定三種用法。/ The CLI login, a curl call and an MCP client config. */
export function tokenExamples(origin: string, secret: string): { cli: string; curl: string; mcp: string } {
    const base = origin.replace(/\/+$/, "");
    return {
        cli: `telepy login ${base} --token ${secret}`,
        curl: `curl -H "Authorization: Bearer ${secret}" ${base}/api/reverse/server/dashboard`,
        mcp: JSON.stringify({ mcpServers: { telepy: { url: `${base}/mcp`, headers: { Authorization: `Bearer ${secret}` } } } }, null, 2),
    };
}
