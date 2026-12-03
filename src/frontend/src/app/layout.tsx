/**
 * 根版面：字型、i18n / Auth / Toast Provider、全域 metadata。
 * Root layout: fonts, i18n / Auth / Toast providers, global metadata.
 *
 * i18n 初始語言在 client 端解析(cookie → navigator.language),不在 server 讀 cookie:
 * 曾用 cookies()/headers() 做 SSR 語言,但那會讓**所有路由變 dynamic**,Link prefetch 失效、
 * 每次導覽都要等 server RSC 往返(頁面切換慢好幾秒)。現在路由保持 static;
 * <head> 的 inline script 會在第一次繪製前把 <html lang> 設對,I18nProvider 再以
 * useLayoutEffect 在 hydration 後、瀏覽器繪製前套用正確語言,登入後頁面都先顯示
 * auth spinner,實際上看不到語言閃爍。
 * Locale resolves client-side (cookie → navigator.language). Reading cookies() here made every
 * route dynamic (no full Link prefetch; slow navigations). Routes stay static; an inline script
 * sets <html lang> pre-paint and the provider applies the locale in a layout effect.
 */
import { SshHostGate } from "@/components/auth/SshHostGate";
import type { Metadata } from "next";
import localFont from "next/font/local";
import "./huninn.css";
import "./terminal-fonts.css";
import "./globals.css";
import { AuthProvider } from "@/lib/auth";
import { ToastProvider } from "@/components/ui/Toast";
import { I18nProvider, UserSettingsSync } from "@/lib/i18n";
import { ConsoleHello } from "@/components/brand/ConsoleHello";
import { AppBoot } from "@/components/app/AppBoot";
import { BOOTSTRAP_SCRIPT } from "@/lib/bootstrapScript";

// 粉圓(jf-openhuninn)不走 next/font:整顆 2.2MB,會讓每頁都等它下載完才從系統字換過來。改由
// scripts/subset-huninn.py 切成 unicode-range 子集(huninn.css),瀏覽器只抓頁面上出現的字所在的區塊,
// 介面文字全在約 230KB 的 "ui" 區塊裡,所以第一次開站也幾乎立刻是粉圓。
// jf-openhuninn skips next/font: the whole 2.2MB file delayed the swap away from the system font on
// every first visit. scripts/subset-huninn.py splits it into unicode-range subsets (huninn.css); the
// browser fetches only the slices a page needs, and all UI text sits in the ~230KB "ui" slice.
//
// 等寬字型:WOFF2 + display:swap + preload:false。next/font 預設會在每個路由用高優先權 preload 字型,
// 跟決定可互動時間的 JS 搶頻寬;swap 已經先用系統字顯示文字,preload 對首屏毫無幫助。終端機在初始化前
// 會自行 await document.fonts.load(見 useTerminalPage)。
// Monospace font: WOFF2 + display:swap + preload:false — next/font would otherwise preload it at high
// priority on every route, competing with the JS that gates interactivity. xterm awaits
// document.fonts.load itself before initialising (see useTerminalPage).
// 0xProto 的 Bold / Italic 是給網頁終端機的真實字體(見 src/app/terminal-fonts.css 的說明);沒有 Bold Italic,
// 由瀏覽器合成。一樣只在有文字用到該 weight / style 時才下載。
// 0xProto's Bold / Italic are the real faces for the web terminal (see src/app/terminal-fonts.css); there is no
// Bold Italic, the browser synthesises it. Like the rest, each downloads only once text uses that weight / style.
const protoNerd = localFont({
  src: [
    { path: "../fonts/0xProtoNerdFont-Regular.woff2", weight: "400", style: "normal" },
    { path: "../fonts/0xProtoNerdFont-Bold.woff2", weight: "700", style: "normal" },
    { path: "../fonts/0xProtoNerdFont-Italic.woff2", weight: "400", style: "italic" },
  ],
  variable: "--font-0xproto",
  display: "swap",
  preload: false,
});

export const metadata: Metadata = {
  title: "Telepy",
  // 每一頁（含登入頁）的 HTML 都帶著這行，低調登入頁也是，所以不寫產品在做什麼。
  // Every page's HTML carries this line, the discreet sign-in page too, so it doesn't say what the product does.
  description: "Telepy",
  // 裝成 app（PWA）：manifest 由後端依網站設定的 App 名稱產生（只有名字與圖示，同樣不寫產品在做什麼）。
  // Installing as an app (PWA): the backend builds the manifest from the App name site setting (name and icons only).
  manifest: "/api/app/manifest.webmanifest",
  appleWebApp: { capable: true, statusBarStyle: "default" },
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html lang="en" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: BOOTSTRAP_SCRIPT }} />
      </head>
      <body className={`${protoNerd.variable} font-sans antialiased`}>
        <I18nProvider>
          <ToastProvider>
            <AuthProvider>
              <UserSettingsSync />
              <ConsoleHello />
              <AppBoot />
              <SshHostGate>{children}</SshHostGate>
            </AuthProvider>
          </ToastProvider>
        </I18nProvider>
      </body>
    </html>
  );
}
