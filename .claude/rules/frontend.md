---
paths:
  - "src/frontend/**"
---

# Frontend — what every page and component follows

Loaded with every frontend file, so it holds only what every change needs: where things are, how text gets on the screen, which building blocks to use, and the look. The details are in narrower notes that load with their own files; read one directly before working on its subject.

| Notes | Read it for |
|---|---|
| `ui-blocks.md` | how each building block works (`Modal`, `SelectBox`, `PageHold`, `Section`, `PageHeader`, …), the "no squeezed text" rules and how they were measured |
| `forms.md` | a form that holds ids of server objects, drafts of values the server can change, a dialog reused for several targets |
| `preferences.md` | language / theme / display size / card-or-list: where each is kept, the pre-paint script, the preferences dialog |
| `site-settings.md` | the Site settings page, adding a site setting |

## Where the code is (`src/frontend/src/`)

- `app/` — the routes (App Router); a page is thin, and most get their data and actions from a `hooks/use…Page.ts`.
- `components/ui/` — the building blocks below; `components/layout/` — the frame around the signed-in pages (sidebar, header, `PageHeader`); every other directory under `components/` is one feature.
- `lib/` — helpers; a pure one usually has its `*.test.ts` beside it (`npm test`); `lib/api.ts` = `apiFetch()`, `lib/i18n.tsx` = `useI18n()`, `lib/translate.ts` = `translate()` outside React.
- `locales/` — the dictionaries; `types/` — API shapes; `vendor/` — vendored code with its license; `fonts/` — local font files.
- `proxy.ts` and `../scripts/csp.mjs` — the script policy (**Script policy** in `deploy.md`).

## Text on the screen

- **Dictionaries:** `src/frontend/src/locales/` — `en.ts` is the **source of truth** for keys
  (`export const en = {...} as const` → `TranslationKey = keyof typeof en`). `zh-TW.ts` and `ja.ts`
  are typed `Record<TranslationKey, string>`, so a missing or extra key is a **compile error**.
  Keys are flat `namespace.camelCase` (e.g. `tunnels.deleteMessage`), namespaced by feature
  (`common`, `nav`, `api`, `login`, `firstLogin`, `tunnels`, `tunnelActions`, `tunnelDetails`,
  `wizard`, `tidy`, `platforms`, `wayIn`, `tunnelPage`, `datasets`, `discreet`, `tapiLook`, `signinLook`, `cliSignIns`, `deviceInstall`, `terminal`, `detach`, `shellHistory`, `watch`, `latency`, `kbd`, `files`, `browser`, `scripts`, `config`, `share`, `webhooks`,
  `manageUsers`, `keys`, `groups`, `orgGroups`, `personalGroups`, `peopleGroups`, `impact`, `sso`, `logs`, `deviceFacts`, `settings`, `security`, `siteSettings`, `prefs`, `password`, `createUser`, `signUp`, `registrations`, `apps`, `deleteTunnel`, `steps`, `language`, `network`, `join`, `commands`, `toolbox`, `apiPage`, `cli`, `clientIp`, `tunnelName`, `eggs`, `notFound`, `about`, `remoteView`, `ui`).
- **In components/hooks:** `const { t, tn, locale, language, setLanguage } = useI18n()` from
  `@/lib/i18n`. `t(key, vars?)` returns a string; `{var}` placeholders interpolate
  (`t("tunnels.deleted", { name })`). `tn(key, vars)` accepts ReactNode values so sentences keep
  inline `<code>`/`<strong>` without splitting the translation.
- **Outside React** (e.g. `lib/api.ts` error builders): use `translate()` from `@/lib/translate`
  (module-level; the provider keeps its locale in sync).
- **Type scale:** `globals.css` overrides Tailwind's `--text-*` tokens so every step is 1px larger than
  stock (xs 13 / sm 15 / base 17 / lg 19 / xl 21 / 2xl 25) — jf-openhuninn reads small. Never use
  `text-[Npx]` for UI text: px ignores the display scale; use the tokens or `text-[Nrem]`.

## Building blocks: use these, never hand-roll

What to reach for, and the rules that are easy to break; how each block works is in `ui-blocks.md`.

- **Dialog:** `Modal` (`components/ui/Modal.tsx`); confirmations are `ConfirmDialog`. Tabs and filters go in `toolbar` or `nav`, never inside the scrolling body; the body is the dialog's only scroll area. A settings-style dialog passes `nav` together with `fixedHeight`, so switching tabs never resizes it.
- **Paged list:** long lists page with `Pagination` + `usePagination`; search and filters run over everything first, then the result is paged, and the search / filter / sort is passed as `resetKey` so a change goes back to page 1 (card grids pass `CARD_PAGE_SIZES`). Inside a dialog or popover the list also sits in `PageHold`, which takes the list's frame classes.
- **A button inside a `<form>` that does not submit says `type="button"`.**
- **Dropdown:** `SelectBox`, never a raw `<select>`; a tunnel menu builds its options with `tunnelOption`; options that hold more than text compose the parts in `components/ui/select.tsx`. **Field:** `Field` around `Input` / `Textarea` / `SelectBox`.
- **Refresh:** `RefreshButton`; its `onRefresh` answers `false` on failure (a caught error that returns normally shows the check). **Notice:** `Callout`. **Tabs / small single choice:** `Segmented`; URL-changing page tabs: `NavTabs as="nav"`. **On / off:** `Switch`. **Panel anchored to a control:** `components/ui/popover.tsx`. **Nothing matches:** `NoMatch`; **failed to load:** `LoadFailed`.
- **Page:** starts with `PageHeader` (`back` = one level up, on the left; the right side is for actions); stacked `Section`s go inside `SectionPanels`; `label : value` lists are `PropertyList`, small pills `Chip`; a page adds its own last breadcrumb with `usePageCrumb`.
- **Text is never squeezed:** a title next to actions keeps a minimum width and the actions wrap below; choose columns by the container (`@container`), not the viewport; a table keeps `whitespace-nowrap` headers and a minimum width on its main cell inside `overflow-x-auto`; segments that may not fit go inside `max-w-full overflow-x-auto`.
- **Forms** (`forms.md`): a form that holds ids of server objects must not keep one that is no longer offered: `useShownSelection` (options `null` while they are still loading, never `[]`), or a row per gone item that can be removed. A value the server can change under a mounted component is a `useDraft` / `useDraftFields`, never `useState(prop)`. A dialog reused for several targets mounts a keyed form only while open, or resets in its open effect.

## Look

- **Design language** (modelled on the Cloudflare / Tailscale / Teleport consoles, deliberately not their copy): warm-grey neutrals plus one persimmon-orange `primary` (light `#bf511a` with white text, dark apricot `#f88a3d` with dark text) used only for primary actions, focus, the current item and Telepy itself; `success` (green) / `warning` (yellow-leaning amber) / `info` / `destructive` are separate hues — use them for status, never `primary`, and never Tailwind `emerald-*` / `amber-*` / `red-*` classes. Flat surfaces: hairline borders do the elevation, no glows (`shadow-glow` is gone), no `backdrop-blur`, no hover lifts, no gradient tiles — `bg-brand-gradient` is only for the Telepy glyph tile. Radius scale from `--radius: 0.5rem`: `rounded-xl` cards / panels / dialogs, `rounded-md` buttons / inputs / segmented tracks, `rounded-sm` badges / chips / segments. Status is a dot + text, not a glowing pill; avatars are `bg-foreground text-background`; dialog icon tiles are neutral unless `tone="danger"`. No uppercase-tracked eyebrow labels.
- Design tokens live in `globals.css`: surfaces `bg-card` (raised) / `bg-surface` (wells inside cards and dialogs) / `bg-muted` (tracks, chips), shadows `shadow-card` / `shadow-card-hover` / `shadow-pop` (menus, selects, tooltips, toasts) / `shadow-dialog`, overlay `bg-(--overlay)`; animations `animate-pop-in/out`, `animate-sheet-*`, `animate-toast-in` (there is no tw-animate plugin — `animate-in` / `slide-in-from-*` classes do nothing)
