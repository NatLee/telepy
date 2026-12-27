import type { NextConfig } from "next";
import { BASE_POLICY, OAUTH_POLICY } from "./src/lib/csp";

const isDev = process.env.NODE_ENV !== 'production';
const BACKEND_URL = process.env.NEXT_DEV_BACKEND_URL || 'http://localhost:8787';

const nextConfig: NextConfig = {
  output: 'standalone',

  // radix-ui 以「傘狀」barrel（`import { Dialog } from "radix-ui"`）被多個 UI primitive 匯入，
  // 但它不在 Next 內建的 optimizePackageImports 清單（lucide-react 已內建、無需再加）。加進來可確保
  // 每個 primitive 各自 code-split、縮短編譯時間。react-syntax-highlighter 不吃這個選項，已於
  // components/ui/CodeBlock.tsx 改用 PrismAsyncLight 處理。
  // radix-ui is imported as an umbrella barrel and isn't in Next's built-in list; add it so each
  // primitive is split individually.
  experimental: {
    optimizePackageImports: ['radix-ui'],
  },

  // 每一頁的基本標頭（Traefik 與後端各管各的回應，這裡管 Next 送出的頁面與靜態檔）：
  //   - nosniff：瀏覽器不猜內容型別。
  //   - 只有同源的頁面能把 Telepy 放進 iframe（登入頁樣式的預覽就是同源的 iframe），別的網站不行（clickjacking）；
  //     舊瀏覽器看 X-Frame-Options，新的看 CSP 的 frame-ancestors。
  //   - object-src 'none'、base-uri 'self'：頁面不用 <object> / <embed>，也沒有 <base>，關掉這兩個注入後的出路。
  //   - Referrer-Policy：連到別的網站時只帶來源，不帶路徑與查詢字串。來源一定要帶：Google 看不到就不給登入按鈕，
  //     而每一頁都可能出現它（登入、確認是本人）。/oauth 的網址是應用程式的授權請求，連自己的伺服器也只給來源。
  // script-src 不在這裡：每一頁的內嵌 script 雜湊要建置完才知道，由 scripts/csp.mjs 在 `next build` 之後補進這些規則
  // （做法與原因在 src/lib/csp.ts）。
  // 同一個標頭後面的規則蓋掉前面的，所以更嚴的 /oauth 放在後面。
  // Baseline headers for every page and static file Next serves (Traefik and the backend set their own): no MIME
  // sniffing; only same-origin pages may frame Telepy (the sign-in look preview is a same-origin iframe), never
  // another site; no <object> / <embed> and no <base>; cross-site requests carry the origin only, not paths or
  // queries. The origin has to go along: Google gives no sign-in button without it, and any page may show one (signing
  // in, confirming it's them). An /oauth address is an app's authorization request, so there even our own server is
  // told the origin only. script-src is not set here: each page's inline-script hashes are only known
  // after the build, so scripts/csp.mjs adds it to these rules after `next build` (how and why: src/lib/csp.ts). A later rule overrides an earlier one for the same
  // header, hence the stricter /oauth rule comes last.
  async headers() {
    return [
      {
        source: '/:path*',
        headers: [
          { key: 'X-Content-Type-Options', value: 'nosniff' },
          { key: 'X-Frame-Options', value: 'SAMEORIGIN' },
          { key: 'Content-Security-Policy', value: BASE_POLICY },
          { key: 'Referrer-Policy', value: 'strict-origin-when-cross-origin' },
        ],
      },
      // 同意頁不准被嵌進 iframe（clickjacking）。/ The consent page must never be framed.
      {
        source: '/oauth/:path*',
        headers: [
          { key: 'X-Frame-Options', value: 'DENY' },
          { key: 'Content-Security-Policy', value: OAUTH_POLICY },
          { key: 'Referrer-Policy', value: 'strict-origin' },
        ],
      },
    ];
  },

  // Only proxy to backend in dev mode.
  // In production, Traefik handles routing of /api and /ws to the backend.
  ...(isDev && {
    async rewrites() {
      return [
        {
          source: '/api/:path*',
          destination: `${BACKEND_URL}/api/:path*`,
        },
        {
          source: '/ws/:path*',
          destination: `${BACKEND_URL}/ws/:path*`,
        },
        {
          // MCP 頁讀 RFC 9728 discovery 取得 MCP 端點網址。/ The MCP page reads the discovery doc for its URL.
          source: '/.well-known/:path*',
          destination: `${BACKEND_URL}/.well-known/:path*`,
        },
        {
          source: '/tunnels/share/:path*',
          destination: `${BACKEND_URL}/tunnels/share/:path*`,
        },
        {
          source: '/tunnels/unshare/:path*',
          destination: `${BACKEND_URL}/tunnels/unshare/:path*`,
        },
        {
          source: '/tunnels/shared-users/:path*',
          destination: `${BACKEND_URL}/tunnels/shared-users/:path*`,
        },
        {
          source: '/tunnels/available-users/:path*',
          destination: `${BACKEND_URL}/tunnels/available-users/:path*`,
        },
        {
          source: '/tunnels/update-permission/:path*',
          destination: `${BACKEND_URL}/tunnels/update-permission/:path*`,
        },
        {
          source: '/tunnels/server/:path*',
          destination: `${BACKEND_URL}/tunnels/server/:path*`,
        },
        // OAuth discovery + MCP endpoint (Traefik does the same in production).
        {
          source: '/.well-known/:path*',
          destination: `${BACKEND_URL}/.well-known/:path*`,
        },
        {
          source: '/mcp',
          destination: `${BACKEND_URL}/mcp`,
        },
        {
          source: '/mcp/:path*',
          destination: `${BACKEND_URL}/mcp/:path*`,
        },
      ];
    },
  }),
};

export default nextConfig;

