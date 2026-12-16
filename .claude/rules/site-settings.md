---
paths:
  - "src/frontend/src/app/tunnels/settings/**"
  - "src/frontend/src/components/settings/**"
  - "src/frontend/src/hooks/useSettingsPage.ts"
  - "src/frontend/src/lib/siteSettingsTabs*.ts"
  - "src/frontend/src/lib/registerDomains*.ts"
  - "src/backend-api/src/api/site_settings.rs"
  - "src/backend-api/src/db/settings.rs"
  - "src/frontend/src/lib/adminAreas*.ts"
  - "src/frontend/src/components/auth/SignInLookSettings.tsx"
  - "src/backend-api/src/db/schema/columns.rs"
  - "src/frontend/src/lib/registration*.ts"
---

# Site settings — the page, adding a setting

Covers: Site settings page layout, adding a site setting.

The admin-only Site settings page and what a new setting needs on both sides. Which settings an environment variable overrides is in `deploy.md`.

- **Site-setting labels/descriptions:** the settings page prefers dictionary keys
  `siteSettings.<field>.label` / `siteSettings.<field>.description` (localized), falling back
  to the backend `meta` (label/description embedded in `api/site_settings.rs`). **When adding a
  site setting, add the column in `db/schema/columns.rs`, the field in `db/settings.rs` + `api/site_settings.rs`,
  and these two keys to all three dictionaries.**
- The Settings page (`/tunnels/settings`, labelled **Site settings** / 網站設定 in the nav and title, with an "Admins only" chip) is admin-only, tabbed by `?tab=` in a grouped side rail (sticky from `lg`; a one-line select with optgroups below it), tabs and key → tab rules in the pure `lib/siteSettingsTabs.ts` (`SITE_TAB_GROUPS`, `siteTabOf`): **Accounts** = Registration & keys
  (default; `allow_registration`, `valid_register_domains`, `user_key_max_days`) / Sign-in (`signin_*` + `mfa_*`, + the sign-in page look panel with its preview); **Features** = Terminal & commands (`terminal_*` + `command_*` + `recording_retention_days`, + a link to the site-wide rules) / Remote desktop (`desktop_*`) / Remote browser (`remote_browser_*`) / Devices & network (`lan_scan_enabled`, `device_ip_lookup_url`) / AI access (`ai_*`, + MCP endpoint) / Notifications (`notify_*`: personal webhooks on / off, private targets, per-person limit; + a link to the Webhooks page). Users and feature access are pages of the admin section's Users & access area (the old `?tab=users` / `?tab=access` redirect, `adminAreas.movedSettingsTab`). **`allow_registration` + `registration_approval` are one three-way panel** (`components/settings/RegistrationMode.tsx`: Closed / Requires approval / Open writes both fields — choosing Closed also sets approval on, so registration comes back with approval; both keys are left out of the generic list). **`valid_register_domains` has its own panel** (`components/settings/RegisterDomains.tsx`, pure + tested `lib/registerDomains.ts`, left out of the generic list like the sign-in look): removable chips, Enter / comma / space / paste to add, a "Test an address" check, saves on every add / remove as the same comma-joined string. A change that would refuse existing active accounts (judged by email domain, `newlyRefused`; an empty list counts as `gmail.com`) opens a danger `ConfirmDialog` listing them (you first) before saving; each chip shows how many active accounts use that domain (`coverage`). Backend truth it states: the list gates **every Google sign-in, existing accounts included** (`google_sign_in` checks the domain before looking the account up), by **exact** domain (no subdomains / wildcards); a blank list = `Config.default_register_domains` (`gmail.com`, no env var); `allow_registration` only decides whether a *new* account may be created afterwards; password sign-in is unaffected. `api::site_settings::normalize_domains` (`Kind::Domains`: lower-case, strips `@` / local part, dedupes, valid hostname, blank allowed, ≤ 512) mirrors the frontend helper — change both together. Site
  settings land in a tab by key prefix (`PREFIX_HOMES`) or an explicit `KEY_HOMES` entry — `lib/siteSettingsTabs.test.ts` reads `api/site_settings.rs` and fails when a new key has neither, so nothing falls into the first tab by accident; integer keys ending in
  `_timeout` / `_lifetime` / `_delay` / `_secs` are seconds and are edited as a number plus a unit (`DurationField`).
