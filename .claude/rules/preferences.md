---
paths:
  - "src/frontend/src/lib/i18n.tsx"
  - "src/frontend/src/lib/bootstrapScript.ts"
  - "src/frontend/src/lib/userPrefs*.ts"
  - "src/frontend/src/lib/viewModes*.ts"
  - "src/frontend/src/lib/viewModeStore*.ts"
  - "src/frontend/src/app/layout.tsx"
  - "src/frontend/src/components/layout/LanguageSwitcher.tsx"
  - "src/frontend/src/components/layout/ScaleSwitcher.tsx"
  - "src/frontend/src/components/layout/UserPreferencesModal.tsx"
  - "src/frontend/src/components/ui/ViewToggle.tsx"
  - "src/frontend/src/hooks/useViewMode.ts"
  - "src/frontend/src/hooks/useThemePreference.ts"
  - "src/frontend/src/hooks/useUiScale.ts"
  - "src/frontend/src/lib/locale.ts"
  - "src/frontend/src/lib/translate.ts"
  - "src/frontend/src/components/layout/ThemeSwitcher.tsx"
  - "src/frontend/src/components/layout/NavContent.tsx"
  - "src/frontend/src/components/layout/Sidebar.tsx"
  - "src/frontend/src/components/users/UsersList.tsx"
  - "src/frontend/src/app/tunnels/page.tsx"
  - "src/frontend/src/app/tunnels/keys/page.tsx"
  - "src/frontend/src/components/tokens/ApiTokens.tsx"
  - "src/frontend/src/components/tokens/CliSignIns.tsx"
  - "src/frontend/src/hooks/useTerminalDefaults.ts"
  - "src/frontend/src/lib/prefsLink*.ts"
---

# Personal preferences — language, theme, display size, card or list

Covers: User preferences: language, theme, display size, card / list; the preferences dialog.

Where each preference is kept, how it is applied before the first paint, and where a person changes it.

- **Preference resolution:** `"auto" | "en" | "zh-TW" | "ja"` stored in the `telepy.language`
  cookie, resolved **client-side**: a pre-paint inline script (`lib/bootstrapScript.ts`, rendered by `app/layout.tsx`;
  a fixed string, the CSP lets it run by hash — **Script policy** in `deploy-csp.md`) sets
  `<html lang>`, and `I18nProvider` applies the locale in a `useLayoutEffect` before the hydrated
  frame paints. **Never read `cookies()`/`headers()` in the root layout** — that makes every
  route dynamic, disables full Link prefetch, and made page navigation take seconds (real
  regression, since reverted). After login the preference syncs with the backend `UserSettings`
  (`/api/user/settings`; also included in `/api/auth/user/profile` as `language`,
  `null` = never chosen → the frontend pushes its local preference up; see `UserSettingsSync`
  in `lib/i18n.tsx`).
- **Switcher locations:** sidebar footer — four inline buttons (Auto/EN/繁/日,
  `components/layout/LanguageSwitcher.tsx`; the sidebar is collapsible — state in localStorage
  `telepy.sidebarCollapsed`) — and the user-preferences modal (gear button in the sidebar
  footer, `components/layout/UserPreferencesModal.tsx`). Admins can also set a user's language
  via Admin → Users & access → Users → Manage modal (`/api/user/users`, `/api/user/users/<id>`).
- **Other user preferences** (`lib/userPrefs.ts` + the `user_management_usersettings` row): `theme` **Card / list per page** (`view_modes` in `/api/user/settings` and the profile: a JSON map page id → `card` | `list`, replaced whole, validated by `api::users::parse_view_modes`; pages in `lib/viewModes.ts` `VIEW_PAGES` = tunnels, your SSH keys, the API page's API tokens and CLI sign-ins (`api_tokens` / `cli_signins`, list by default)) follows the account: `hooks/useViewMode.ts` + `lib/viewModeStore.ts` cache it in localStorage `telepy.viewModes` for the first paint, `UserSettingsSync` applies the server's at sign-in (or uploads the local one, including the old tunnels page's `tunnels-view`, while the account has none), Preferences → Appearance lists every page; `ViewToggle` only draws the two buttons. The tunnels page still shows cards below 1200px without changing the choice.
  (system/light/dark; class-based Tailwind dark mode, applied pre-paint by the same inline
  script from localStorage `telepy.theme`), the terminal defaults `terminal_font` / `terminal_font_size` /
  `terminal_scheme` / `terminal_bold` / `terminal_ligatures` (see **Terminal appearance** in `terminal-appearance.md`) and `ui_scale` (display size in percent, 85–130, step 5;
  localStorage `telepy.uiScale`; applied pre-paint as the `<html>` `font-size` so every rem-based size
  scales together while Tailwind's rem breakpoints stay put; presets small/medium/large = 90/100/115 in
  the sidebar footer `ScaleSwitcher`, the finer slider in the preferences modal; `hooks/useUiScale.ts`
  mirrors `useThemePreference`). All of them sync server-side via `/api/user/settings`.
- **The preferences dialog:** Personal preferences live in the sidebar gear modal (`5xl`; tabs: General = language / Notifications / Appearance = theme + display size / Terminal / Remote desktop (the last two hidden when that feature is off) / Security / Saved logins / Connected apps / Install as an app; API tokens are on the API page).
