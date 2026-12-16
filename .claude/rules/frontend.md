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
