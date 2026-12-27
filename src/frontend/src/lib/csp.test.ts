import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
    BASE_POLICY, CSP_HEADER, CSP_REPORT_HEADER, NONCE_ROUTES, OAUTH_POLICY, SCRIPT_SOURCES, cspMode, inlineScripts, missingHashes, pageHashes,
    patchHeaderRules, routeOfHtml, routeRegex, scriptHash, scriptSrc, type HeaderRule,
} from "./csp.ts";
import { BOOTSTRAP_SCRIPT } from "./bootstrapScript.ts";

// next.config.ts 產生的兩條規則，regex 照 Next 寫進 routes-manifest 的樣子。/ The two rules from next.config.ts, with the regexes Next writes.
const rules = (): HeaderRule[] => [
    { source: "/:path*", regex: "^(?:/((?:[^/]+?)(?:/(?:[^/]+?))*))?(?:/)?$", headers: [{ key: "X-Frame-Options", value: "SAMEORIGIN" }, { key: CSP_HEADER, value: BASE_POLICY }] },
    { source: "/oauth/:path*", regex: "^/oauth(?:/((?:[^/]+?)(?:/(?:[^/]+?))*))?(?:/)?$", headers: [{ key: CSP_HEADER, value: OAUTH_POLICY }] },
];
// 瀏覽器的做法：比對到的規則裡，同一個標頭取最後一條。/ What the server does: of the matching rules, the last one wins per header.
const served = (all: HeaderRule[], path: string, key = CSP_HEADER) => {
    let value: string | undefined;
    for (const r of all) if (new RegExp(r.regex).test(path)) value = r.headers.find((h) => h.key === key)?.value ?? value;
    return value;
};

test("a script hash is the CSP form of the SHA-256 of the script's text", () => {
    // echo -n 'alert(1)' | openssl dgst -sha256 -binary | base64
    assert.equal(scriptHash("alert(1)"), "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='");
    assert.equal(scriptHash(""), "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='");
});

test("inline scripts are the ones without src; their text is taken exactly", () => {
    const html = `<head><script>a = 1</script><script src="/x.js" async=""></script><script id="k" type="application/json">{"a":1}</script>\n<SCRIPT>\n b </SCRIPT><script async src=/y.js></script></head>`;
    assert.deepEqual(inlineScripts(html), ["a = 1", `{"a":1}`, "\n b "]);
    assert.deepEqual(pageHashes("<script>a</script><script>a</script><script>b</script>"), [scriptHash("a"), scriptHash("b")]);
    assert.deepEqual(inlineScripts("<p>no scripts</p>"), []);
});

test("an HTML file maps to its URL; the pages without a URL of their own do not", () => {
    assert.equal(routeOfHtml("index.html"), "/");
    assert.equal(routeOfHtml("login.html"), "/login");
    assert.equal(routeOfHtml("tunnels/admin/users.html"), "/tunnels/admin/users");
    assert.equal(routeOfHtml("tunnels\\keys.html"), "/tunnels/keys");
    assert.equal(routeOfHtml("_not-found.html"), null);
    assert.equal(routeOfHtml("_global-error.html"), null);
});

test("a page's rule matches that page only", () => {
    const re = new RegExp(routeRegex("/tunnels/keys"));
    assert.ok(re.test("/tunnels/keys") && re.test("/tunnels/keys/"));
    for (const other of ["/tunnels/keys/devices", "/tunnels/keysx", "/x/tunnels/keys", "/tunnels"]) assert.ok(!re.test(other), other);
    const root = new RegExp(routeRegex("/"));
    assert.ok(root.test("/") && root.test("") && !root.test("/login"));
    assert.ok(new RegExp(routeRegex("/a.b")).test("/a.b") && !new RegExp(routeRegex("/a.b")).test("/axb"));
});

test("enforce: every page gets its own hashes on top of the policy it already had; the rest gets the fallback", () => {
    const pages = [{ route: "/login", hashes: ["'sha256-LOGIN'"] }, { route: "/oauth/authorize", hashes: ["'sha256-OAUTH'"] }, { route: "/", hashes: ["'sha256-ROOT'"] }];
    const out = patchHeaderRules(rules(), pages, ["'sha256-NOTFOUND'"], "enforce");
    assert.equal(served(out, "/login"), `${BASE_POLICY}; ${scriptSrc(["'sha256-LOGIN'"])}`);
    assert.equal(served(out, "/"), `${BASE_POLICY}; ${scriptSrc(["'sha256-ROOT'"])}`);
    // 同意頁保留「不准被嵌入」。/ The consent page keeps its "never framed".
    assert.equal(served(out, "/oauth/authorize"), `${OAUTH_POLICY}; ${scriptSrc(["'sha256-OAUTH'"])}`);
    // 沒有自己規則的路徑：404、靜態檔、worker 腳本。/ Paths without a rule of their own.
    for (const p of ["/nope", "/_next/static/chunks/a.js", "/sw.js", "/tunnels/7"]) assert.equal(served(out, p), `${BASE_POLICY}; ${scriptSrc(["'sha256-NOTFOUND'"])}`, p);
    assert.equal(served(out, "/oauth/other"), `${OAUTH_POLICY}; ${scriptSrc(["'sha256-NOTFOUND'"])}`);
    // 一頁的雜湊不會出現在別頁。/ One page's hashes never leak into another's policy.
    assert.ok(!served(out, "/")!.includes("LOGIN") && !served(out, "/nope")!.includes("LOGIN"));
    // 其他標頭不動。/ Other headers are untouched.
    assert.equal(served(out, "/login", "X-Frame-Options"), "SAMEORIGIN");
    // 沒有 unsafe-inline / unsafe-eval / 萬用字元。/ No unsafe-inline, unsafe-eval or wildcard anywhere.
    for (const r of out) for (const h of r.headers) assert.ok(!/unsafe-inline|'unsafe-eval'|\*|strict-dynamic|data:|blob:/.test(h.value), h.value);
});

test("report: the existing policy is left alone and script-src goes out as Report-Only", () => {
    const out = patchHeaderRules(rules(), [{ route: "/login", hashes: ["'sha256-LOGIN'"] }], ["'sha256-NOTFOUND'"], "report");
    assert.equal(served(out, "/login"), BASE_POLICY);
    assert.equal(served(out, "/oauth/x"), OAUTH_POLICY);
    assert.equal(served(out, "/login", CSP_REPORT_HEADER), scriptSrc(["'sha256-LOGIN'"]));
    assert.equal(served(out, "/nope", CSP_REPORT_HEADER), scriptSrc(["'sha256-NOTFOUND'"]));
});

test("off: nothing changes; and a config without any CSP rule still gets one", () => {
    assert.deepEqual(patchHeaderRules(rules(), [{ route: "/login", hashes: ["'sha256-L'"] }], ["'sha256-N'"], "off"), rules());
    const bare: HeaderRule[] = [{ source: "/:path*", regex: "^(?:/.*)?$", headers: [{ key: "X-Content-Type-Options", value: "nosniff" }] }];
    const out = patchHeaderRules(bare, [{ route: "/login", hashes: ["'sha256-L'"] }], ["'sha256-N'"], "enforce");
    assert.equal(served(out, "/nope"), scriptSrc(["'sha256-N'"]));
    assert.equal(served(out, "/login"), scriptSrc(["'sha256-L'"]));
});

test("the mode: anything but report / off enforces", () => {
    assert.equal(cspMode(undefined), "enforce");
    assert.equal(cspMode(""), "enforce");
    assert.equal(cspMode(" Report "), "report");
    assert.equal(cspMode("OFF"), "off");
    assert.equal(cspMode("nonsense"), "enforce");
});

test("checking a response: an inline script passes by hash or by the policy's nonce, nothing else", () => {
    const html = `<script>a</script><script nonce="N0nce+/=">b</script><script src="/x.js"></script>`;
    assert.deepEqual(missingHashes(`${BASE_POLICY}; ${scriptSrc([scriptHash("a"), scriptHash("b")])}`, html), []);
    assert.deepEqual(missingHashes(`${BASE_POLICY}; ${scriptSrc([scriptHash("a")])}`, html), [scriptHash("b")]);
    assert.deepEqual(missingHashes(scriptSrc(["'nonce-N0nce+/='", scriptHash("a")]), html), []);
    // 別人的 nonce 不算。/ Someone else's nonce does not count.
    assert.deepEqual(missingHashes(scriptSrc(["'nonce-other'", scriptHash("a")]), html), [scriptHash("b")]);
    assert.deepEqual(missingHashes(BASE_POLICY, html), [scriptHash("a"), scriptHash("b")]);
});

test("what is allowed besides hashes stays this short list", () => {
    assert.deepEqual(SCRIPT_SOURCES, ["'self'", "'wasm-unsafe-eval'", "https://accounts.google.com/gsi/client"]);
});

test("every page says which site it is, never which address", () => {
    // 不說是哪個站（no-referrer），Google 就不畫登入按鈕（400，origin is not allowed）；網址本身可能是應用程式的授權請求。
    // Google draws no sign-in button for a page that hides its site (no-referrer: 400, origin is not allowed); the address itself may be an app's authorization request.
    const config = readFileSync(new URL("../../next.config.ts", import.meta.url), "utf8");
    assert.deepEqual([...config.matchAll(/'Referrer-Policy', value: '([^']+)'/g)].map((m) => m[1]), ["strict-origin-when-cross-origin", "strict-origin"]);
});

test("the layout's inline script is a fixed string (its hash is what lets it run)", () => {
    // 內插任何每個請求不同的值，雜湊就對不上、整段被擋。/ Interpolating a per-request value breaks the hash and the script is blocked.
    const src = readFileSync(new URL("./bootstrapScript.ts", import.meta.url), "utf8");
    assert.ok(!/\$\{/.test(src), "bootstrapScript.ts must not interpolate anything into the script");
    assert.ok(BOOTSTRAP_SCRIPT.includes("document.documentElement.lang"));
    const layout = readFileSync(new URL("../app/layout.tsx", import.meta.url), "utf8");
    assert.equal((layout.match(/dangerouslySetInnerHTML/g) ?? []).length, 1, "the layout has exactly one inline script, the bootstrap one");
    assert.ok(layout.includes("__html: BOOTSTRAP_SCRIPT"));
});

test("the proxy's matcher covers the nonce routes and nothing static", () => {
    const proxy = readFileSync(new URL("../proxy.ts", import.meta.url), "utf8");
    assert.deepEqual(NONCE_ROUTES, ["/tunnels/[id]"]);
    assert.ok(proxy.includes(String.raw`matcher: ["/tunnels/:id(\\d+)"]`), "src/proxy.ts and NONCE_ROUTES must change together");
});
