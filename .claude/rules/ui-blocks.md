---
paths:
  - "src/frontend/src/components/ui/**"
  - "src/frontend/src/components/layout/PageHeader.tsx"
  - "src/frontend/src/components/layout/Header.tsx"
  - "src/frontend/src/components/flow/**"
  - "src/frontend/src/components/groups/GroupSearch.tsx"
  - "src/frontend/src/components/tunnels/tunnelOption.tsx"
  - "src/frontend/src/hooks/usePagination.ts"
  - "src/frontend/src/hooks/usePageCrumb.ts"
  - "src/frontend/src/hooks/useMediaQuery.ts"
  - "src/frontend/src/lib/pagination*.ts"
  - "src/frontend/src/lib/pageHold*.ts"
  - "src/frontend/src/lib/breadcrumbs*.ts"
  - "src/frontend/src/lib/refreshMotion*.ts"
  - "src/frontend/src/lib/selectOptions*.ts"
  - "src/frontend/src/lib/textFit*.ts"
  - "src/frontend/src/components/passwords/PasswordResetInfoDialog.tsx"
  - "src/frontend/src/components/users/UsersList.tsx"
  - "src/frontend/src/components/cli/CliReference.tsx"
  - "src/frontend/src/components/settings/SettingRow.tsx"
  - "src/frontend/src/lib/snugBody*.ts"
  - "src/frontend/src/components/keys/KeyDetailsModal.tsx"
  - "src/frontend/src/components/layout/UserPreferencesModal.tsx"
---

# UI building blocks — how each one works

Covers: How each UI building block works, no squeezed text.

`frontend-ui.md` says which block to use; this is how each behaves and why, for changing one or building a new kind. Paths are under `src/frontend/src/`.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `ui-blocks-dialogs.md` | Dialogs, confirmations, paged lists inside a dialog |
| `ui-blocks-select.md` | Form fields and dropdowns |
| `ui-blocks-squeezed.md` | No squeezed text |

## The blocks (use these instead of hand-rolling)
- **Buttons inside a form:** **`Pagination`'s buttons are `type="button"`**: inside a `<form>` a bare `Button` submits, and Next page saved and closed "Move to group" and the tunnel token dialog; shared controls that can land in a form (`RefreshButton`, `ViewToggle`, `CodeBlock`'s copy) say `type="button"` too
- **Long lists:** long lists page with `components/ui/pagination.tsx` `Pagination` + `hooks/usePagination.ts` (`usePagination(total, {storageKey, resetKey, sizes?})` — `sizes` defaults to 10 / 25 / 50 / 100, card grids pass `CARD_PAGE_SIZES` — the page size per list in localStorage, back to page 1 when `resetKey` (the search / filter / sort) changes; `useSectionPages` = each group section pages on its own with one size) and the pure `lib/pagination.ts` (tested): search and filters always run over everything first, then the result is paged
- **Refresh:** every Refresh button is `components/ui/refresh-button.tsx` `RefreshButton` (the icon turns at least once and stops only where a turn ends — a fast request no longer flickers —, then a check; `onRefresh` answers `false` on failure = no check, so page loaders return whether the data arrived; `busy` = the page's own background loads turn it without the check, and a refresh whose answer comes later over a socket (file manager, RustDesk files) only sends the request and turns until `busy` ends, `failed` = it came back as an error; not disabled while turning, repeat clicks ignored; reduced motion = no turn, the check once the data is in; `ripple={ref}` then fades the on-screen list items in that element back in one after another — items are `data-refresh-item` elements or the children of a `data-refresh-list` container (mark the `ol` / `tbody` / card grid; `TimelineDay` already is); timings + stagger pure in `lib/refreshMotion.ts`) — actions such as Sync now / Check again / New link keep their own icons
- **Popovers:** click-to-open panels anchored to a control are `components/ui/popover.tsx` (same surface as the dropdown menu; Modal's `MoreBelow` is exported for scroll areas inside one); `PopoverContent` never outgrows the space there is and scrolls by itself (a caller with its own scroll area passes `overflow-hidden`). Details longer than a few lines do not fit beside a control on a phone: below 640 px wide or 500 px high show them in a `Modal` (example: `SupportedDevices.tsx`)
- **Nothing matches / failed to load:** "nothing matches" after a search / filter is `components/ui/tapi-note.tsx` `NoMatch` and a block that failed to load is `LoadFailed` (same `className` a plain `<p>` would take, `as="li"` in lists; see `brand.md`)
- **Live steps:** a run the page watches step by step is `components/flow/StepRail.tsx` `StepRail` (states are `SpotState`): dots on one straight rail, solid green past a finished step, and the state as a tag right after the step's name — never pushed to the far end of a wide row, where "In progress / Done" sat half a screen from its step (rejoin panel, 2026-12-17); only In progress / Failed carry a tag — a done step has its check, a waiting one its number (both still read out). Callers keep the words few: the rejoin panel gives a hint to the step in progress only ("too many words", 2026-12-17). `across` = left to right where the container is at least 36rem (`@xl`, so a larger display scale falls back on its own), top to bottom below: the line fills green past finished steps and primary / red up to the current one, and the current step's hint or problem sits in one box under the line whose notch points at it — measured at 620–1000 px in three languages, titles wrap to two lines at most; keep step titles short (no tunnel name: it made three lines) `ProgressSteps` (framed rows, countdown bars, controls inside a step) stays for runs that need those (delete, remote-browser ports)
- **A wait without steps:** `components/flow/WaitLine.tsx` `WaitLine` = one line saying what is waited for and for how long, nothing during the first second, and after eight a sentence on why it can take long and what to do meanwhile (`lib/waitLine.ts`). A spinner alone over a wait of more than a few seconds reads as stuck. Work the server tells about (`websocket-long-requests.md`) is `components/flow/ServerWait.tsx`: `ServerWait` = that line with the server's own words, unfolding when it is due and folding away at the end (`FoldAway`), so nothing below jumps; it sits where what it is about is shown (the section, the row), inside a `space-y` too (`my-0`, its space comes in `className`). The sentence is in a `LineHold` (`components/ui/page-hold.tsx`): sentences that need one line and two in turn (390 px, 130 %) made everything below go up and down. **What a screen reader should say sits outside the fold**: nothing in an `inert` block is read out, nor what is already in it when it opens. Words that appear together with their `role="status"` may not be read either, so `WaitLine` puts the place first and the words a moment later (`Aloud`); the sentence that is seen is `aria-hidden`. `ServerWaitLine` = the line without the folding, for a place that has a sentence anyway (a status bar, an empty box). In a dialog it is `FooterWait`, above the buttons: at 360 px and 130 % the body of a tall dialog had scrolled it out of sight. `brief` for a narrow cell or a second copy on the page leaves out why it can take long; that the request was cut is still said, except by a `silent` copy (a screen reader hears it once)
- **Something that goes away folds** (`components/flow/FoldAway.tsx`): nothing on a page vanishes in one frame while somebody looks at what is below it
- **Notices:** notices are `components/ui/callout.tsx` (`tone` info / tip / warning / danger / success, optional `title` line and custom `icon` — no more `bg-blue-50` / 💡 / tinted `bg-warning/[0.07]` boxes; the create wizard's "Why this step?" cards are `info` callouts)
- **Tabs and toggles:** tabs and small single-choice toggles are `components/ui/segmented.tsx` (`fullWidth` labels wrap instead of truncating; `wrap` = hug content but wrap a label when the row does not fit, never a scrolling wrapper with a hidden scrollbar: it looked like a tab cut off (create page, ja 1024 px at 130 %, 2026-12-17); `size="sm"` for in-form toggles)
- **Choice cards:** a pick-one of a few options with one line about each is `components/ui/choice-cards.tsx` `ChoiceCards` (native radios sharing a `name`, so arrow keys and the form work as usual; two columns from `@md` of the nearest `@container`, which the caller provides along with the `fieldset` + `legend`); `CHOICE` is its card look, for cards with content of their own (the join page's device tiles)
- **Switches:** on/off switches are `components/ui/switch.tsx` `Switch` (`size="sm"`, children = a label inside the same button; all sizes in rem so the knob stays centred at every display size)
- **Sections:** section titles, `label : value` lists and small pills are `components/ui/section.tsx` (`Section` / `SectionHeading`, `PropertyList` / `Property`, `Chip`) — the tunnel page, the key details dialog, the preferences modal, Connected apps, Security and the MCP / settings panels all use them; **on a page, wrap stacked `Section`s in `SectionPanels`** and each becomes a card (header strip = icon tile + title + action, the description on the next row running under the action and from the left edge on phones, a hairline, the body; `tone="danger"` = red border + icon; `h2` by default; Sections inside a card, and inside every `Modal` (`SectionFlat` — context crosses portals), stay flat), optionally with `SectionOutlineProvider` + `SectionOutline` for an "on this page" list (tunnel page, Server health's overview uses the cards); `Property` stacks label over value below a 20rem list (container query) so a value never spills out on a phone at large text sizes
- **Page header:** every page starts with `components/layout/PageHeader.tsx` (text-only title + addon, description, actions; `icon` shows only on phones; **`back={{href, label}}` = the way one level up, a small "← label" link above the title on the left** — the sidebar is on the left, so going back is too; the right-hand actions are things you do to the page, never navigation back (tunnel page, watch page, create wizard))
- **Breadcrumb:** the header breadcrumb (`Header.tsx`, pure + tested `lib/breadcrumbs.shownCrumbs`) links every earlier crumb (`Telepy` → `/tunnels`, the section, an admin area / keys parent) and the last one too when its URL is not the current page; a page adds its own last crumb with `hooks/usePageCrumb.ts` (`usePageCrumb(name)`: tunnel page = tunnel name, terminal = device, watch = "Watching …"); phones show the last two crumbs
- **Page-level tabs:** page-level tabs that change the URL use `NavTabs as="nav"` (a navigation list with `aria-current`, optional `below` under the current item), dialogs keep the default tablist
