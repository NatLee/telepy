// 動態頁的 script-src：內嵌內容帶路徑參數（/tunnels/<id> 的 id），建置時算不出雜湊，所以每個請求給一個 nonce。
// Next 從請求標頭的 CSP 讀出 nonce，自己加到它產生的每個 <script> 上。靜態頁不經過這裡（見 lib/csp.ts）。
// matcher 要涵蓋 lib/csp.ts 的 NONCE_ROUTES，而且不能比對到靜態頁（/tunnels/keys 這些沒有 nonce，套了會全擋）；
// 新增動態路由時兩邊一起改，`scripts/csp.mjs` 會在建置時檢查。
// script-src for dynamic pages: their inline payload carries the path parameter (the id in /tunnels/<id>), so no hash
// can be known at build time and each request gets a nonce instead. Next reads the nonce from the request's CSP
// header and puts it on every <script> it emits. Static pages never come through here (see lib/csp.ts).
// The matcher has to cover NONCE_ROUTES in lib/csp.ts and must not match a static page (/tunnels/keys and the like
// carry no nonce and would be blocked entirely); change both when adding a dynamic route — `scripts/csp.mjs` checks
// at build time.
import { NextResponse, type NextRequest } from "next/server";
import { BOOTSTRAP_SCRIPT } from "@/lib/bootstrapScript";
import { BASE_POLICY, CSP_HEADER, CSP_REPORT_HEADER, cspMode, scriptHash, scriptSrc } from "@/lib/csp";

const MODE = cspMode(process.env.NEXT_PUBLIC_CSP_SCRIPT_SRC);
// layout 自己那段 inline script 沒有 nonce（要拿 nonce 就得讀請求標頭，整個 layout 會變動態），靠雜湊放行。
// The layout's own inline script has no nonce (taking one means reading request headers, which would make the whole
// layout dynamic); its hash lets it through.
const BOOTSTRAP_HASH = scriptHash(BOOTSTRAP_SCRIPT);

export function proxy(request: NextRequest) {
    // dev 的熱更新需要 eval，不套。/ Dev's hot reload needs eval; leave it alone.
    if (MODE === "off" || process.env.NODE_ENV !== "production") return NextResponse.next();
    const nonce = Buffer.from(crypto.getRandomValues(new Uint8Array(16))).toString("base64");
    const src = scriptSrc([`'nonce-${nonce}'`, BOOTSTRAP_HASH]);
    const [key, value] = MODE === "report" ? [CSP_REPORT_HEADER, src] : [CSP_HEADER, `${BASE_POLICY}; ${src}`];
    const headers = new Headers(request.headers);
    headers.set(key, value);
    const response = NextResponse.next({ request: { headers } });
    response.headers.set(key, value);
    return response;
}

export const config = { matcher: ["/tunnels/:id(\\d+)"] };
