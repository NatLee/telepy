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

/** `telepy login` 換完 token 後把瀏覽器送來的頁面（後端 metadata 的 `telepy_cli_done_page`）。/ Where `telepy login` sends the browser afterwards. */
export const OAUTH_DONE_PATH = "/oauth/done";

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
