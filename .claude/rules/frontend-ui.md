---
paths:
  - "src/frontend/src/components/**"
  - "src/frontend/src/app/**"
  - "src/frontend/src/hooks/useReauth.tsx"
  - "src/frontend/src/hooks/usePagination.ts"
  - "src/frontend/src/hooks/usePageCrumb.ts"
  - "src/frontend/src/hooks/useShownSelection.ts"
  - "src/frontend/src/hooks/useDraft.ts"
  - "src/frontend/src/hooks/useWiderThan.ts"
  - "src/frontend/src/lib/userPrefs.ts"
  - "src/frontend/src/lib/bootstrapScript.ts"
---

# Frontend UI — which block to use, the type scale, the look

Covers: Which building block to use, type scale, design language, design tokens.

Loaded with every component and page, and with the few hooks and helpers that carry these rules (not with the other helpers, hooks or tests). How each building block works is in `ui-blocks.md`; the rules for forms are in `forms.md`.

## Building blocks: use these, never hand-roll

What to reach for, and the rules that are easy to break; how each block works is in `ui-blocks.md`.

- **Dialog:** `Modal` (`components/ui/Modal.tsx`); confirmations are `ConfirmDialog`. Tabs and filters go in `toolbar` or `nav`, never inside the scrolling body; the body is the dialog's only scroll area. A settings-style dialog passes `nav` together with `fixedHeight`, so switching tabs never resizes it. A field that should be typed into right away has `autoFocus` (`Input` / `Textarea` mark it in the DOM too): opened from a field of another dialog, that one's focus trap takes the focus back before this one is in charge, and `takeFocus` returns it. **Closing gives the focus back** to whatever had it when the dialog opened (`openerOf` in `Modal.tsx`; from a menu item, the menu's button; not to a text field on a touch device, that brings up the keyboard; not when something else took it meanwhile). Radix does this only for a `Dialog.Trigger`, which we don't use, so a dialog of its own must do it too.
- **Paged list:** long lists page with `Pagination` + `usePagination`; search and filters run over everything first, then the result is paged, and the search / filter / sort is passed as `resetKey` so a change goes back to page 1 (card grids pass `CARD_PAGE_SIZES`). Inside a dialog or popover the list also sits in `PageHold`, which takes the list's frame classes.
- **A button inside a `<form>` that does not submit says `type="button"`.**
- **A default-size button whose text may wrap** (`h-auto min-h-9 whitespace-normal`) also has `py-1.5`: with the default `py-2` one line is 38–40px, not 36, and it no longer lines up with the button next to it.
- **Dropdown:** `SelectBox`, never a raw `<select>`; a tunnel menu builds its options with `tunnelOption`; options that hold more than text compose the parts in `components/ui/select.tsx`. **Field:** `Field` around `Input` / `Textarea` / `SelectBox`.
- **Refresh:** `RefreshButton`; its `onRefresh` answers `false` on failure (a caught error that returns normally shows the check). **Notice:** `Callout`; one that appears in a dialog whose body may be scrolled away from it (an error after pressing the button in the footer) gets `ref={intoView} role="alert"`. **Tabs / small single choice:** `Segmented`; URL-changing page tabs: `NavTabs as="nav"`. **On / off:** `Switch`. **Panel anchored to a control:** `components/ui/popover.tsx`. **Nothing matches:** `NoMatch`; **failed to load:** `LoadFailed`.
- **Page:** starts with `PageHeader` (`back` = one level up, on the left; the right side is for actions); stacked `Section`s go inside `SectionPanels`; `label : value` lists are `PropertyList`, small pills `Chip`; a page adds its own last breadcrumb with `usePageCrumb`.
- **Text is never squeezed:** a title next to actions keeps a minimum width and the actions wrap below; choose columns by the container (`@container`), not the viewport; a table keeps `whitespace-nowrap` headers and a minimum width on its main cell inside `overflow-x-auto`; segments that may not fit go inside `max-w-full overflow-x-auto`.
- **Forms** (`forms.md`): a form that holds ids of server objects must not keep one that is no longer offered: `useShownSelection` (options `null` while they are still loading, never `[]`), or a row per gone item that can be removed. A value the server can change under a mounted component is a `useDraft` / `useDraftFields`, never `useState(prop)`. A dialog reused for several targets mounts a keyed form only while open, or resets in its open effect.

## Look

- **Design language** (modelled on the Cloudflare / Tailscale / Teleport consoles, deliberately not their copy): warm-grey neutrals plus one persimmon-orange `primary` (light `#bf511a` with white text, dark apricot `#f88a3d` with dark text) used only for primary actions, focus, the current item and Telepy itself; `success` (green) / `warning` (yellow-leaning amber) / `info` / `destructive` are separate hues — use them for status, never `primary`, and never Tailwind `emerald-*` / `amber-*` / `red-*` classes. Flat surfaces: hairline borders do the elevation, no glows (`shadow-glow` is gone), no `backdrop-blur`, no hover lifts, no gradient tiles — `bg-brand-gradient` is only for the Telepy glyph tile. Radius scale from `--radius: 0.5rem`: `rounded-xl` cards / panels / dialogs, `rounded-md` buttons / inputs / segmented tracks, `rounded-sm` badges / chips / segments. Status is a dot + text, not a glowing pill; avatars are `bg-foreground text-background`; dialog icon tiles are neutral unless `tone="danger"`. No uppercase-tracked eyebrow labels.
- Design tokens live in `globals.css`: surfaces `bg-card` (raised) / `bg-surface` (wells inside cards and dialogs) / `bg-muted` (tracks, chips), shadows `shadow-card` / `shadow-card-hover` / `shadow-pop` (menus, selects, tooltips, toasts) / `shadow-dialog`, overlay `bg-(--overlay)`; animations `animate-pop-in/out`, `animate-sheet-*`, `animate-toast-in` (there is no tw-animate plugin — `animate-in` / `slide-in-from-*` classes do nothing)

## Type

- **Type scale:** `globals.css` overrides Tailwind's `--text-*` tokens so every step is 1px larger than
  stock (xs 13 / sm 15 / base 17 / lg 19 / xl 21 / 2xl 25) — jf-openhuninn reads small. Never use
  `text-[Npx]` for UI text: px ignores the display scale; use the tokens or `text-[Nrem]`.

## Screenshots

When a screen shown in the README changes, retake its screenshots in all three languages (how: `docs/screenshots/README.md`).
