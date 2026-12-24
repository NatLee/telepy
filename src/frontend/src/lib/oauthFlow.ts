/**
 * MCP 應用程式連接（OAuth）流程的純函式：哪個登入頁、同意頁的 URL、隧道搜尋與日期顯示。
 * 一般登入是 /login；從同意頁（/oauth/authorize）來的登入走 /oauth/login，畫面講的是「有個 app 要連你的帳號」，
 * 兩個才不會搞混。
 * Pure helpers for the app-connection (OAuth) flow: which sign-in page, the consent URL, tunnel search.
 * A normal sign-in is /login; one that comes from the consent page goes to /oauth/login, which is about the
 * app asking to connect, so the two are never confused.
 */

export const OAUTH_AUTHORIZE_PATH = "/oauth/authorize";
export const OAUTH_LOGIN_PATH = "/oauth/login";
/** 用代碼登入 CLI（RFC 8628 device flow）的核可頁。/ The page that approves a CLI sign-in with a code (RFC 8628). */
export const OAUTH_DEVICE_PATH = "/oauth/device";

/** 解析時拿來當底的站：任何解析結果離開它 = 不是站內路徑。/ The base a path is resolved against; leaving it = not same-origin. */
const SAFE_BASE = "http://same-origin.invalid";

/**
 * 站內路徑才算數（後端 `oidc::safe_next` 同一條規則）。除了 `//host` 與 `/\host`，還要擋：
 * - 控制字元（tab、換行…）：瀏覽器解析網址時會直接丟掉它們，`/<tab>/evil.example` 就成了 `//evil.example`；
 * - 任何位置的反斜線：瀏覽器把它當成 `/`；
 * 最後再用瀏覽器自己的解析器確認一次，結果還在同一個站才放行。
 * Same-origin paths only (the rule of the backend's `oidc::safe_next`). Besides `//host` and `/\host` it refuses
 * control characters (URL parsing drops tabs and newlines, turning `/<tab>/evil.example` into `//evil.example`) and
 * backslashes anywhere (browsers read them as `/`), then asks the URL parser itself whether the result stays put.
 */
export function isSafePath(path: string | null | undefined): path is string {
    if (!path || path.length > 2048 || !path.startsWith("/") || path.startsWith("//")) return false;
    if (/[\u0000-\u001f\u007f\\]/.test(path)) return false;
    try {
        return new URL(path, SAFE_BASE).origin === SAFE_BASE;
    } catch {
        return false;
    }
}

/** 這個 next 是同意頁嗎？/ Is this `next` the consent page? */
export function isAuthorizePath(path: string | null | undefined): path is string {
    if (!isSafePath(path)) return false;
    const pathname = path.split(/[?#]/, 1)[0];
    return pathname === OAUTH_AUTHORIZE_PATH || pathname === `${OAUTH_AUTHORIZE_PATH}/`;
}

/** 同意頁 URL 的查詢字串（授權請求本身）；不是同意頁 → null。/ The authorization request inside a consent URL. */
export function authorizeQuery(path: string | null | undefined): string | null {
    if (!isAuthorizePath(path)) return null;
    const q = path.indexOf("?");
    if (q < 0) return "";
    return path.slice(q + 1).split("#", 1)[0];
}

/**
 * 登入失效或換帳號時，登入後要回到哪裡：同意頁回到同一個授權請求；代碼核可頁回到 /oauth/device（不帶查詢字串——
 * 代碼一定要自己輸入，網址帶的不算）；其他頁 → undefined（一般登入頁的預設）。
 * Where to come back to after the sign-in ends on this page: the consent page returns to the same request, the code
 * page to /oauth/device without its query (the code is always typed, never taken from the URL), others → undefined.
 */
export function returnAfterSignIn(here: string | null | undefined): string | undefined {
    if (!isSafePath(here)) return undefined;
    const pathname = here.split(/[?#]/, 1)[0];
    if (pathname === OAUTH_DEVICE_PATH || pathname === `${OAUTH_DEVICE_PATH}/`) return OAUTH_DEVICE_PATH;
    return isAuthorizePath(here) ? here : undefined;
}

/**
 * 登入頁網址：要回同意頁的走 OAuth 登入頁，其他走一般登入頁；沒有 next 就是一般登入頁。
 * The sign-in URL: OAuth sign-in for the consent page, the normal one otherwise.
 */
export function loginPathFor(next?: string | null): string {
    if (!isSafePath(next)) return "/login";
    const base = isAuthorizePath(next) ? OAUTH_LOGIN_PATH : "/login";
    return `${base}?next=${encodeURIComponent(next)}`;
}

/** 隧道清單的搜尋：名稱不分大小寫的子字串，空白隔開的每個字都要符合。/ Every word must appear in the name. */
export function matchesTunnel(name: string, query: string): boolean {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const hay = name.toLowerCase();
    return words.every((w) => hay.includes(w));
}

/** 這麼多條以上才顯示隧道搜尋框。/ Show the tunnel search from this many tunnels. */
export const TUNNEL_SEARCH_FROM = 7;

/** 同意畫面上的選擇（權限與通道範圍）。/ What the person picked on a consent screen (scopes and tunnel scope). */
export interface ConsentChoiceState {
    selectedScopes: readonly string[];
    /** all = 全部通道（含之後才有的）；some = 只限勾選的。/ all = every tunnel, later ones too; some = only the ticked ones. */
    tunnelMode: "all" | "some";
    tunnelIds: readonly number[];
}

/** 伺服器提出的權限（只用到名稱與是否要明說）。/ A scope the server offers (only its name and opt-in flag matter here). */
export interface OfferedScope {
    name: string;
    opt_in?: boolean;
}

/**
 * 一開始勾哪些：除了要明說的（加入指令 `tunnels:join`）全部勾——那些讓人自己決定。
 * The starting ticks: every scope but the opt-in ones (join commands), which the person decides on.
 */
export function startingScopes(offered: readonly OfferedScope[]): string[] {
    return offered.filter((s) => !s.opt_in).map((s) => s.name);
}

/** 這個 app（或這台電腦上的 telepy）現在有的存取。/ What this app (or telepy on this computer) holds now. */
export interface HeldAccess {
    scopes: readonly string[];
    /** null = 全部通道；舊伺服器沒有這個欄位。/ null = every tunnel; older servers leave it out. */
    tunnel_ids?: readonly number[] | null;
}

export interface StartingChoices {
    selectedScopes: string[];
    tunnelMode: "all" | "some";
    tunnelIds: number[];
    /** 現在就有、但要明說才給的：這次沒勾就沒有了，畫面要說。/ Held now but opt-in: gone unless ticked again, which the page says. */
    had: string[];
    /** 現在只限幾條通道：還在的、已經不在的；null = 沒有限制。/ Limited to some tunnels now: those left and those gone; null = no limit. */
    limited: { left: number; gone: number } | null;
}

/**
 * 重新登入時從哪裡開始：通道照現在的那一份（`held` 第一個 = 最新的），不擴大——限定的都不在了就要人重選，不是變成全部。
 * 要明說的權限照舊不先勾，即使現在有：每次都由人親手給（只說它現在有）。
 * Where signing in again starts: the tunnels of what is held now (the first of `held` is the newest), never widened —
 * when every one of them is gone the person picks again, it does not become every tunnel. Opt-in permissions start
 * unticked even when they are held: they are given by hand each time (that they are held is said).
 */
export function startingChoices(offered: readonly OfferedScope[], held: readonly HeldAccess[], tunnelIds: readonly number[]): StartingChoices {
    const now = held[0];
    const limit = now?.tunnel_ids ?? null;
    const left = (limit ?? []).filter((id) => tunnelIds.includes(id));
    return {
        selectedScopes: startingScopes(offered),
        tunnelMode: limit ? "some" : "all",
        tunnelIds: left,
        had: offered.filter((s) => s.opt_in && now?.scopes.includes(s.name)).map((s) => s.name),
        limited: limit ? { left: left.length, gone: limit.length - left.length } : null,
    };
}

/**
 * 同一個請求重新載入（例如選的通道不見了）：留下還有效的選擇，絕不擴大——取消勾的權限不會回來、只限某些通道仍然只限
 * （不見的那些拿掉，剩零條就得重選）。
 * The same request reloaded (a picked tunnel vanished, say): keep what is still valid and never widen — an unticked
 * permission stays unticked, a tunnel restriction stays a restriction (the vanished ones dropped; none left = pick again).
 */
export function keptChoices(
    picked: { selectedScopes: readonly string[]; tunnelMode: "all" | "some"; tunnelIds: readonly number[] },
    offered: readonly OfferedScope[],
    tunnelIds: readonly number[]
): { selectedScopes: string[]; tunnelMode: "all" | "some"; tunnelIds: number[] } {
    return {
        selectedScopes: picked.selectedScopes.filter((s) => offered.some((o) => o.name === s)),
        tunnelMode: picked.tunnelMode,
        tunnelIds: picked.tunnelIds.filter((id) => tunnelIds.includes(id)),
    };
}

/**
 * 核可時送出的選擇（同意頁與代碼核可頁同一份）：勾的權限、要明說的那幾個再點名一次（伺服器只給兩邊都有的，舊頁面不送
 * 就不會被順手勾走）、通道（全部 = null）。
 * The choices an approval sends (the consent page and the code page alike): the ticked scopes, the opt-in ones named
 * once more (the server gives only those listed in both, so an older page that sends none never gets them), and the
 * tunnels (every tunnel = null).
 */
export function decisionChoices(offered: readonly OfferedScope[], c: ConsentChoiceState): { scopes: string[]; opt_in: string[]; tunnel_ids: number[] | null } {
    const optIn = new Set(offered.filter((s) => s.opt_in).map((s) => s.name));
    return {
        scopes: [...c.selectedScopes],
        opt_in: c.selectedScopes.filter((s) => optIn.has(s)),
        tunnel_ids: c.tunnelMode === "all" ? null : [...c.tunnelIds],
    };
}

/** 至少一個權限，且「只限勾選的」時至少一條通道。/ At least one scope, and a tunnel when only ticked ones count. */
export function choicesReady(c: ConsentChoiceState): boolean {
    return c.selectedScopes.length > 0 && (c.tunnelMode === "all" || c.tunnelIds.length > 0);
}

export type CliDoneOutcome = { kind: "ok" } | { kind: "denied" } | { kind: "failed"; reason: "state" | "exchange" | "error" };

/**
 * 完成頁的查詢參數 → 結果。只認 CLI 送的那幾個固定的字（頁面從不顯示網址裡的任意文字，免得被拿來騙人）；
 * 看不懂的一律當作「沒完成」。
 * The done page's query → the outcome. Only the CLI's fixed words are recognised (the page never shows free text
 * from the URL, so it can't be used to mislead); anything else counts as "didn't finish".
 */
export function parseCliDone(params: { get(name: string): string | null }): { clientId: string | null; outcome: CliDoneOutcome } {
    const clientId = params.get("client_id")?.trim() || null;
    const result = params.get("result");
    if (result === "ok") return { clientId, outcome: { kind: "ok" } };
    if (result === "denied") return { clientId, outcome: { kind: "denied" } };
    const reason = params.get("reason");
    return { clientId, outcome: { kind: "failed", reason: reason === "state" || reason === "exchange" ? reason : "error" } };
}
