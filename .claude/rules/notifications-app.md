---
paths:
  - "src/backend-api/src/app_manifest.rs"
  - "src/backend-api/tests/app_manifest.rs"
  - "src/frontend/src/lib/serviceWorker*.ts"
  - "src/frontend/src/lib/installApp*.ts"
  - "src/frontend/src/hooks/useInstallApp.ts"
  - "src/frontend/src/hooks/useAppName.ts"
  - "src/frontend/src/hooks/useLeaveGuard.ts"
  - "src/frontend/src/components/app/**"
  - "src/frontend/src/components/settings/AppNamePanel.tsx"
  - "src/backend-api/src/api/app.rs"
  - "src/backend-api/src/push/mod.rs"
  - "src/frontend/public/sw.js"
  - "src/frontend/src/hooks/usePush.ts"
  - "src/frontend/src/components/notify/NotifyPrefsPanel.tsx"
  - "src/frontend/src/hooks/useDesktopNotifications.ts"
---

# Installable app (PWA)

A part of `notifications.md`, which loads with every file of its area and lists the other parts.

- **Installable app (PWA, phase 1; `app_manifest.rs` pure + unit tests, `api/app.rs`; test `tests/app_manifest.rs`; frontend `public/sw.js`, `lib/serviceWorker.ts`, pure + tested `lib/installApp.ts`, `hooks/useInstallApp.ts` / `useAppName.ts` / `useLeaveGuard.ts`, `components/app/` (`AppBoot` in the root layout, `InstallAppPanel`, `InstallAppInfoDialog`), `components/settings/AppNamePanel.tsx`):** `GET /api/app/manifest.webmanifest` is public (`application/manifest+json`, `no-cache`; linked from every page's `<head>`), so it carries only name, icons, `standalone`, `start_url` / `scope` `/` and the light background — never a description (discreet sign-in rule). Its name follows the site settings `app_name_mode` (`telepy` default | `domain` = PUBLIC_URL's host, else the request's host, else `SERVER_DOMAIN` | `custom` = `app_name`, tidied, ≤ 30 characters; custom without a name = 400 field error on `app_name`), edited on Site settings → **App** (`?tab=app`, keys `app_*`; segmented choice + preview of a home-screen label and a notification); desktop notifications use it as their title (`useAppName`, cached in localStorage `telepy.appName`). **The service worker caches nothing and intercepts no request** (no fetch handler — installing doesn't need one since Chrome 108/112, and a caching worker would pin old builds); it only shows notifications (`registration.showNotification`, the fallback when `new Notification` throws, i.e. Chrome on Android) and on `notificationclick` focuses an open window and posts `telepy:open` so `AppBoot` navigates in place (no reload — terminals survive). `AppBoot` also keeps `beforeinstallprompt` (preventDefault: no Chrome install bar on the sign-in page; the Install button lives in Preferences). **Install entry in the sidebar (`showInstallEntry`, `NavContent`):** on a phone or tablet (`pointer: coarse`) that has not installed the app and can (`prompt` / `ios` / `android`), the sidebar footer has **Install app**: with a caught prompt it calls `install()` at once (Android, Chromium), otherwise it opens Preferences on the install tab; its × hides it for good on that device (`telepy.installEntryHidden`); computers keep it in Preferences only. **iPhone / iPad have no API a page can install itself with** (no `beforeinstallprompt`, and `navigator.share()`'s sheet has no "Add to Home Screen"), so `ios` and `android`-without-a-prompt draw the three taps instead of a sentence (`INSTALL_STEPS`, `InstallSteps` in `InstallAppPanel`: share → Add to Home Screen → Add; menu → Install app → confirm; one step a row below a 28rem container, three columns above, since at 130 % on a 360 px phone a column wrapped a sentence into eight lines), with a line saying why there is no one-tap button. Preferences → **Install as an app** (tab id `install`): install button or per-platform steps (`installGuide`: installed / insecure (http://, no install) / prompt / ios / android / macSafari / chromium / firefox / other), what changes (Ctrl+W/T/N reach the shell on Windows / Linux; Ctrl+W outside the terminal closes the window; iOS apps have their own sign-in and open new-window links in Safari) and the "Where Ctrl+W goes" diagram (`keyPath`). The terminal page and the LAN dock ask before the tab / window closes while a connected shell would end with it (`terminalDetach.endsWhenLeaving`: no grace / 0 s; `useLeaveGuard`). Per device, Preferences → Notifications → "Show the command in notifications on this device" (localStorage `telepy.notifyDetails`, off by default): off = the approval notification names the person and tunnel only (`notify.commandApprovalHidden`). `<meta name="theme-color">` follows the theme (bootstrap script + `userPrefs.setThemeColor`, `THEME_COLORS` = the Rust `BACKGROUND_*`, checked by `installApp.test.ts`). Icons: `public/icons/icon-192.png`, `icon-512.png`, `icon-maskable-512.png` from `scripts/app-icons.mjs`. Push: see `notifications-push.md`. Copy under `app.*` / `appName.*`.
