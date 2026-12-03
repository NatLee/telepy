// `next build` 之後跑（`npm run build` 會接著跑）：讀每個預先產生的頁面，算出內嵌 script 的雜湊，把每一頁自己的
// script-src 寫進 routes-manifest 的 headers。規則與原因在 src/lib/csp.ts。
//   node scripts/csp.mjs                          補 .next（與 .next/standalone/.next）的 routes-manifest.json
//   node scripts/csp.mjs --check http://host:port 對跑起來的伺服器逐頁檢查：回應的 script-src 放行那一頁每段內嵌 script
// Runs after `next build` (`npm run build` chains it): reads every prerendered page, hashes its inline scripts and
// writes each page's own script-src into the routes manifest's headers. The rules and the reasons: src/lib/csp.ts.
// `--check <origin>` asks a running server for every page and verifies the script-src it answers with allows every
// inline script of that page.
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { CSP_HEADER, CSP_REPORT_HEADER, NONCE_ROUTES, cspMode, missingHashes, pageHashes, patchHeaderRules, routeOfHtml } from "../src/lib/csp.ts";

const root = fileURLToPath(new URL("..", import.meta.url));
const appDir = join(root, ".next/server/app");
const mode = cspMode(process.env.NEXT_PUBLIC_CSP_SCRIPT_SRC);
const fail = (msg) => {
    console.error(`csp: ${msg}`);
    process.exit(1);
};

function htmlFiles(dir) {
    return readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? htmlFiles(join(dir, e.name)) : e.name.endsWith(".html") ? [join(dir, e.name)] : []));
}

if (!existsSync(appDir)) fail("no .next/server/app — run `next build` first");
const pages = [];
const fallback = new Set();
for (const file of htmlFiles(appDir).sort()) {
    const hashes = pageHashes(readFileSync(file, "utf8"));
    const route = routeOfHtml(relative(appDir, file));
    if (route === null) hashes.forEach((h) => fallback.add(h));
    else pages.push({ route, hashes });
}
if (pages.length === 0) fail("no prerendered pages found");

const check = process.argv.indexOf("--check");
if (check >= 0) {
    const origin = process.argv[check + 1] ?? fail("--check needs an origin, e.g. http://127.0.0.1:3000");
    const key = mode === "report" ? CSP_REPORT_HEADER : CSP_HEADER;
    // 靜態頁、一個不存在的路徑（404 頁），以及每個 nonce 路由（參數換成 1）。
    // Every static page, a path that does not exist (the not-found page), and each nonce route (parameters → 1).
    const paths = [...pages.map((p) => p.route), "/no-such-page-csp-check", ...NONCE_ROUTES.map((r) => r.replace(/\[[^\]]+\]/g, "1"))];
    let bad = 0;
    for (const path of paths) {
        const res = await fetch(origin + path, { redirect: "manual" });
        const html = await res.text();
        const policy = res.headers.get(key) ?? "";
        const missing = mode === "off" ? [] : missingHashes(policy, html);
        const noPolicy = mode !== "off" && !/(^|;\s*)script-src /.test(policy);
        if (noPolicy || missing.length) {
            bad += 1;
            console.error(`csp: ${path} (${res.status}): ${noPolicy ? "no script-src in the response" : `${missing.length} inline script(s) not allowed`}`);
        }
    }
    if (bad) fail(`${bad} of ${paths.length} paths would have scripts blocked`);
    console.log(`csp: ${paths.length} paths checked against ${origin}, every inline script is allowed (${mode})`);
    process.exit(0);
}

let patched = 0;
for (const manifestPath of [join(root, ".next/routes-manifest.json"), join(root, ".next/standalone/.next/routes-manifest.json")]) {
    if (!existsSync(manifestPath)) continue;
    const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
    // 這是 Next 的建置輸出格式；版本或形狀變了就停下來，不要猜。/ This is Next's build output; stop rather than guess when it changes.
    if (manifest.version !== 3 || !Array.isArray(manifest.headers) || manifest.headers.some((r) => typeof r.regex !== "string" || !Array.isArray(r.headers))) {
        fail(`${manifestPath}: unexpected routes-manifest format (version ${manifest.version}); update scripts/csp.mjs for this Next version`);
    }
    if (manifest.headers.some((r) => r.headers.some((h) => /script-src /.test(h.value)))) fail(`${manifestPath} already has a script-src; run \`next build\` again first`);
    // 動態頁只能靠 nonce；沒登記在 NONCE_ROUTES（與 src/proxy.ts 的 matcher）的動態頁會被整頁擋掉。
    // A dynamic page can only use a nonce; one missing from NONCE_ROUTES (and the matcher in src/proxy.ts) would be blocked whole.
    const dynamic = (manifest.dynamicRoutes ?? []).map((r) => r.page).filter((p) => existsSync(join(appDir, `${p.slice(1)}/page.js`)) || existsSync(join(appDir, `${p.slice(1)}/page_client-reference-manifest.js`)));
    const unknown = dynamic.filter((p) => !NONCE_ROUTES.includes(p));
    if (unknown.length && mode !== "off") fail(`dynamic page(s) ${unknown.join(", ")} have no nonce: add them to NONCE_ROUTES in src/lib/csp.ts and to the matcher in src/proxy.ts`);
    manifest.headers = patchHeaderRules(manifest.headers, pages, [...fallback], mode);
    writeFileSync(manifestPath, JSON.stringify(manifest));
    patched += 1;
}
if (patched === 0) fail("no routes-manifest.json found");
console.log(`csp: script-src ${mode === "off" ? "left out (off)" : `written for ${pages.length} pages (${mode})`} in ${patched} manifest(s)`);
