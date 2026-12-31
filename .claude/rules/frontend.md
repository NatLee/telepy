---
paths:
  - "src/frontend/**"
---

# Frontend — what every page and component follows

Covers: Frontend map, how i18n works.

Loaded with every frontend file, so it holds only what every change needs: where things are and how text gets on the screen. The rest is in narrower notes that load with their own files; read one directly before working on its subject.

| Notes | Read it for |
|---|---|
| `frontend-ui.md` | which building block to use and the rules that are easy to break, the type scale, the design language and tokens (loaded with every component and page) |
| `ui-blocks.md` | how each building block works (`Modal`, `SelectBox`, `PageHold`, `Section`, `PageHeader`, …), the "no squeezed text" rules and how they were measured |
| `forms.md` | a form that holds ids of server objects, drafts of values the server can change, a dialog reused for several targets |
| `preferences.md` | language / theme / display size / card-or-list: where each is kept, the pre-paint script, the preferences dialog |
| `site-settings.md` | the Site settings page, adding a site setting |

## Where the code is (`src/frontend/src/`)

- `app/` — the routes (App Router); a page is thin, and most get their data and actions from a `hooks/use…Page.ts`.
- `components/ui/` — the building blocks (which one to use: `frontend-ui.md`); `components/layout/` — the frame around the signed-in pages (sidebar, header, `PageHeader`); every other directory under `components/` is one feature.
- `lib/` — helpers; a pure one usually has its `*.test.ts` beside it (`npm test`); `lib/api.ts` = `apiFetch()`, `lib/i18n.tsx` = `useI18n()`, `lib/translate.ts` = `translate()` outside React.
- `locales/` — the dictionaries; `types/` — API shapes; `vendor/` — vendored code with its license; `fonts/` — local font files.
- `proxy.ts` and `../scripts/csp.mjs` — the script policy (**Script policy** in `deploy-csp.md`).

## Conventions

- Frontend uses centralized `apiFetch()` with auto JWT injection and 401 handling
- Pages run under a CSP `script-src` (hashes per static page, a nonce on `/tunnels/[id]`): no new inline scripts, no `eval`, and a new external script host or dynamic route needs the steps in **Script policy** (`.claude/rules/deploy-csp.md`)
- Frontend components follow Shadcn/Radix patterns with `class-variance-authority`
- **A list fetched from the server goes through `useOrderedList`** (`hooks/useOrderedList.ts`, rule and table tests in `lib/orderedList.ts`, #734): reads and list-returning writes apply in the order they were sent, a write's late answer never replaces a newer read, a write voids reads in flight and reads again when needed. A write that answers one item returns a `change` built with `lib/listItems.ts` (upsert by id — the add's own notification may already have brought it —, patch, remove); a read treats a 200 with an unreadable body as a failure, never an empty list. A page never sets the list from a write's answer by hand, and never keeps its own "write in flight" / "missed notification" flags; a notification just calls `load()` (`loadQuietly()` where the page says a failed read).
- **Whatever else a page or dialog reads more than once goes through `useReads`** (`hooks/useReads.ts`, rule and tests in `lib/reads.ts`): opening and Refresh read aloud (`waiting`, a failure is said), a notice reads `quiet`; what a notice or an own action changes on screen goes through `changed`, so an answer asked for before it cannot undo it; another subject, another filter or closing calls `reset()` first, so a late answer never lands in the next one.

## Commands

```bash
cd src/frontend
npm install
npm run dev    # Dev server (port 3000)
npm run build  # Production build
```

## Rules when changing UI text

1. **Add/change a string:** add or edit the key in `en/<namespace>.ts` FIRST (the namespace is the key's first
   part: `keys.addModalTitle` is in `en/keys.ts`), then mirror it in the same file under `zh-TW/` and `ja/`
   (TypeScript fails the build until all three agree). Then use `t("the.key")` in code.
2. **Wording:** in zh-TW a tunnel is always **通道** (never 隧道 — `src/locales/terms.test.ts` fails on it); 通道 also stays for a sound channel.
3. **Remove UI:** delete its keys from all three dictionaries (unused keys rot; the extra-key
   check only catches keys missing from zh-TW/ja, not orphans in en).
4. **Do NOT translate:** keycap glyphs (Esc/Tab/Ctrl/F1…), format examples in placeholders
   (`ssh-rsa AAAA…`, `22`), code/paths inside `<code>` (pass them as `tn()` vars), size units,
   product names (SSH, PowerShell, AutoSSH, Docker), the Telepy brand, and gateway log *messages*
   (rendered verbatim; the event badges next to them are translated via `logs.event.<kind>`).
4. Backend-provided text (server error `detail` fields, log lines) is NOT frontend-translated —
   it renders verbatim. Exceptions with a mapping layer: site-setting labels/descriptions use
   the `siteSettings.<field>.*` keys (fallback = backend meta), and remote-browser start
   errors with a machine-readable `code` (e.g. `device_offline`) map to `browser.*` keys, Google-login errors (`google_*`, `registration_closed`, `account_disabled`; `lib/loginErrors.ts`) map to `login.*` keys, and two-factor errors (`lib/mfa.ts`) map to `security.*` keys.
5. Locale-aware formatting: use `useI18n().locale` for `Date.toLocaleString()` /
   `Intl.DateTimeFormat` instead of hardcoding `'en-US'`.
6. `metadata` in `app/layout.tsx` deliberately stays English (localizing it would force dynamic
   rendering for every route).

## Text on the screen

- **Dictionaries:** `src/frontend/src/locales/`, one file per key namespace and language. `en/<namespace>.ts`
  is the **source of truth** for its keys (`export const keys = {...} as const`); `zh-TW/<namespace>.ts` and
  `ja/<namespace>.ts` are typed `Record<keyof typeof source, string>`, so a missing or extra key is a
  **compile error** in that file. `en.ts`, `zh-TW.ts` and `ja.ts` only spread the namespaces into the three
  dictionaries (`TranslationKey = keyof typeof en`). Keys are flat `namespace.camelCase`
  (e.g. `tunnels.deleteTitle` in `en/tunnels.ts`); the namespaces are the file names. A new namespace is a
  file in each language plus an import and a spread line in each of the three; `locales/parts.test.ts`
  names what is missing. To read or search one area's text, open its namespace file, not the dictionary.
- **In components/hooks:** `const { t, tn, locale, language, setLanguage } = useI18n()` from
  `@/lib/i18n`. `t(key, vars?)` returns a string; `{var}` placeholders interpolate
  (`t("tunnels.deleted", { name })`). `tn(key, vars)` accepts ReactNode values so sentences keep
  inline `<code>`/`<strong>` without splitting the translation.
- **Outside React** (e.g. `lib/api.ts` error builders): use `translate()` from `@/lib/translate`
  (module-level; the provider keeps its locale in sync).
