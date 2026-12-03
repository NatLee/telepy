// script-src：頁面可以執行哪些 JavaScript。萬一哪天有 XSS，被塞進頁面的 <script>、on* 屬性、javascript: 連結都不會跑。
//
// 做法（為什麼不是全站 nonce：nonce 每個請求不同，所有頁面都得改成動態渲染）：
//   - 靜態頁：內嵌 script 每次建置固定，`scripts/csp.mjs` 在 `next build` 之後讀每一頁的 HTML、算出每段的 SHA-256，
//     寫成那一頁自己的 Content-Security-Policy（補進 `.next/routes-manifest.json` 的 headers）。頁面照樣是靜態的。
//   - 動態頁（NONCE_ROUTES）：內嵌內容帶路徑參數，雜湊算不出來，由 `src/proxy.ts` 每個請求給一個 nonce。
//   - 其餘路徑（404、靜態檔、worker 腳本）：只放行 404 頁與錯誤頁的雜湊。
// 這個檔只有純函式，建置腳本、proxy、next.config 與測試共用。
//
// script-src: which JavaScript a page may run. Should an XSS ever appear, an injected <script>, on* attribute or
// javascript: link does not run.
//
// How (and why not a nonce everywhere: a nonce differs per request, so every page would have to render dynamically):
//   - Static pages: their inline scripts are fixed per build, so `scripts/csp.mjs` reads each page's HTML after
//     `next build`, hashes every inline script and writes that page's own Content-Security-Policy (into the headers
//     of `.next/routes-manifest.json`). The pages stay static.
//   - Dynamic pages (NONCE_ROUTES): their inline payload carries the path parameter, so no hash can be known ahead;
//     `src/proxy.ts` hands each request a nonce.
//   - Every other path (404s, static files, worker scripts): only the hashes of the not-found and error pages.
// Pure functions only; the build script, the proxy, next.config and the tests share them.
import { createHash } from "node:crypto";

/** 每一頁原本就有的規則（next.config.ts 的全站標頭）。/ The policy every page already had (next.config.ts). */
export const BASE_POLICY = "frame-ancestors 'self'; object-src 'none'; base-uri 'self'";
/** 同意頁：不准被嵌進 iframe。/ The consent pages: never framed. */
export const OAUTH_POLICY = "frame-ancestors 'none'; object-src 'none'; base-uri 'self'";

/**
 * 雜湊 / nonce 以外放行的來源：
 *   - 'self'：自己的 chunk（/_next/static）、RustDesk 核心（/vendor）、service worker、KasmVNC 的解碼 worker。
 *   - 'wasm-unsafe-eval'：只允許編譯 WebAssembly（RustDesk 核心、KasmVNC 的 QOI 解碼器），不允許 eval / new Function。
 *     worker 用的是 worker 腳本那個回應的 CSP，所以每條路徑都要有。
 *   - Google 登入按鈕的腳本（Google 文件指定的寫法；沒設定 Google 登入時不會載入）。
 * What is allowed besides hashes / nonces: our own chunks, the RustDesk core, the service worker and KasmVNC's
 * decoder worker ('self'); compiling WebAssembly, which is not eval ('wasm-unsafe-eval' — a worker takes the CSP of
 * its own script's response, hence on every path); Google's sign-in button script (the form Google documents).
 */
export const SCRIPT_SOURCES = ["'self'", "'wasm-unsafe-eval'", "https://accounts.google.com/gsi/client"];

/** 內嵌內容帶路徑參數、只能用 nonce 的路由；`src/proxy.ts` 的 matcher 要涵蓋它們。/ Routes that need a nonce; the matcher in `src/proxy.ts` must cover them. */
export const NONCE_ROUTES = ["/tunnels/[id]"];

export const CSP_HEADER = "Content-Security-Policy";
export const CSP_REPORT_HEADER = "Content-Security-Policy-Report-Only";

/** enforce = 擋（預設）；report = 只在瀏覽器 console 回報、不擋；off = 不送 script-src。建置時由 NEXT_PUBLIC_CSP_SCRIPT_SRC 決定。 */
export type CspMode = "enforce" | "report" | "off";

export function cspMode(value: string | undefined): CspMode {
    const v = (value ?? "").trim().toLowerCase();
    return v === "report" || v === "off" ? v : "enforce";
}

/** CSP 用的雜湊來源：`'sha256-<base64>'`（對 script 元素的文字內容，UTF-8）。/ A CSP hash source for a script's text. */
export function scriptHash(text: string): string {
    return `'sha256-${createHash("sha256").update(text, "utf8").digest("base64")}'`;
}

/** HTML 裡每段內嵌 script 的文字（沒有 src 的 <script>）。/ The text of every inline script (a <script> without src) in the HTML. */
export function inlineScripts(html: string): string[] {
    const out: string[] = [];
    const re = /<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi;
    for (let m = re.exec(html); m; m = re.exec(html)) {
        if (/\ssrc\s*=/i.test(m[1])) continue;
        out.push(m[2]);
    }
    return out;
}

/** 一頁 HTML 需要的雜湊（去重、保持順序）。/ The hashes a page's HTML needs (deduplicated, in order). */
export function pageHashes(html: string): string[] {
    return [...new Set(inlineScripts(html).map(scriptHash))];
}

export function scriptSrc(extra: string[]): string {
    return `script-src ${[...SCRIPT_SOURCES, ...extra].join(" ")}`;
}

/**
 * `.next/server/app/` 底下的 HTML 檔對應的網址；`_not-found.html`、`_global-error.html` 這類沒有自己網址的回 null。
 * The URL of an HTML file under `.next/server/app/`; null for the ones without a URL of their own.
 */
export function routeOfHtml(relPath: string): string | null {
    const p = relPath.replace(/\\/g, "/").replace(/\.html$/, "");
    if (p.split("/").some((seg) => seg.startsWith("_"))) return null;
    return p === "index" ? "/" : `/${p}`;
}

/** 只比對這一個路徑（結尾的 / 可有可無）。/ Matches exactly this path (an optional trailing slash). */
export function routeRegex(route: string): string {
    const escaped = route.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
    return route === "/" ? "^/?$" : `^${escaped}(?:/)?$`;
}

export interface HeaderRule {
    source: string;
    regex: string;
    headers: { key: string; value: string }[];
    [more: string]: unknown;
}

export interface PageHashes {
    route: string;
    hashes: string[];
}

const cspOf = (rule: HeaderRule) => rule.headers.find((h) => h.key.toLowerCase() === CSP_HEADER.toLowerCase());

/**
 * 把 script-src 加進 routes-manifest 的 headers（同一個標頭，後面的規則蓋掉前面的）：
 *   - 原有每條帶 CSP 的規則都加上「其餘路徑」的 script-src（`fallback` = 404 頁與錯誤頁的雜湊）；
 *   - 每個靜態頁再加一條只比對它的規則：它原本拿到的 CSP（最後一條比對到它的規則）＋ 它自己的雜湊。
 * report 模式不動原有規則，另外送 Content-Security-Policy-Report-Only。
 * Adds script-src to the routes manifest's headers (for one header a later rule overrides an earlier one): every
 * existing rule with a CSP gains the fallback script-src (the not-found and error pages' hashes), then each static
 * page gets a rule matching only itself: the CSP it already received (the last rule matching it) plus its own hashes.
 * Report mode leaves the existing rules alone and sends Content-Security-Policy-Report-Only next to them.
 */
export function patchHeaderRules(rules: HeaderRule[], pages: PageHashes[], fallback: string[], mode: CspMode): HeaderRule[] {
    if (mode === "off") return rules;
    const report = mode === "report";
    const original = (route: string): string => {
        let value = "";
        for (const rule of rules) {
            const csp = cspOf(rule);
            if (csp && new RegExp(rule.regex).test(route)) value = csp.value;
        }
        return value;
    };
    const join = (base: string, src: string) => (report || !base ? src : `${base}; ${src}`);
    const key = report ? CSP_REPORT_HEADER : CSP_HEADER;
    const out: HeaderRule[] = rules.map((rule) => {
        if (report || !cspOf(rule)) return rule;
        return { ...rule, headers: rule.headers.map((h) => (h.key.toLowerCase() === CSP_HEADER.toLowerCase() ? { ...h, value: join(h.value, scriptSrc(fallback)) } : h)) };
    });
    // 沒有任何規則帶 CSP（或 report 模式）時，其餘路徑也要有一條。/ With no CSP rule to extend (or in report mode), the rest needs one too.
    if (report || !rules.some(cspOf)) {
        out.push({ source: "/:path*", regex: "^(?:/.*)?$", headers: [{ key, value: scriptSrc(fallback) }] });
    }
    for (const page of pages) {
        out.push({ source: page.route, regex: routeRegex(page.route), headers: [{ key, value: join(original(page.route), scriptSrc(page.hashes)) }] });
    }
    return out;
}

/** 這個回應的 script-src 是否放行這份 HTML 的每段內嵌 script；回沒被放行的雜湊。/ The hashes of the inline scripts this policy does not allow. */
export function missingHashes(policy: string, html: string): string[] {
    const directive = policy.split(";").map((d) => d.trim()).find((d) => d.startsWith("script-src ")) ?? "";
    const allowed = new Set(directive.split(/\s+/));
    const nonce = [...allowed].find((s) => s.startsWith("'nonce-"))?.slice(7, -1);
    const out: string[] = [];
    const re = /<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi;
    for (let m = re.exec(html); m; m = re.exec(html)) {
        if (/\ssrc\s*=/i.test(m[1])) continue;
        if (nonce && new RegExp(`\\snonce="${nonce.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&")}"`).test(m[1])) continue;
        const h = scriptHash(m[2]);
        if (!allowed.has(h)) out.push(h);
    }
    return out;
}
