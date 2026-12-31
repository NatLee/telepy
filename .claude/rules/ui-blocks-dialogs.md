---
paths:
  - "src/frontend/src/components/groups/GroupSearch.tsx"
  - "src/frontend/src/hooks/useMediaQuery.ts"
  - "src/frontend/src/components/ui/ConfirmDialog.tsx"
  - "src/frontend/src/components/ui/Modal.tsx"
  - "src/frontend/src/components/ui/nav-tabs.tsx"
  - "src/frontend/src/components/ui/page-hold.tsx"
  - "src/frontend/src/components/ui/select-box.tsx"
  - "src/frontend/src/components/ui/step-tabs.tsx"
  - "src/frontend/src/lib/pagination.test.ts"
  - "src/frontend/src/lib/pagination.ts"
  - "src/frontend/src/lib/pageHold.ts"
  - "src/frontend/src/lib/pageHold.test.ts"
  - "src/frontend/src/lib/snugBody.ts"
  - "src/frontend/src/lib/snugBody.test.ts"
  - "src/frontend/src/components/ui/dialog.tsx"
---

# Dialogs, confirmations, paged lists inside a dialog

A part of `ui-blocks.md`, which loads with every file of its area and lists the other parts.

- **Dialogs:** every dialog is `components/ui/Modal.tsx` (`ModalShell` = a frame that stays open while the `<Modal>` inside it changes — the keys area's inspector, **One inspector** in `keys-page-inspector.md`; a `<Modal>` inside one draws only its layout, and `back` puts "← previous" above the title; `title`, optional `description` / `icon` / `tone="danger"`, `toolbar` for tabs / filters — a fixed row between header and body, **never put tabs inside the scrolling body** (they get squashed when the body is a shrinking flex child), `footer` for the buttons; the body is the dialog's only scroll area — no fixed-height `max-h-* overflow-auto` boxes inside it — and a built-in "More below" pill (`ui.moreBelow`) appears while it overflows; where only the bottom padding would be hidden, the padding gives way by exactly what is missing (`lib/snugBody.ts`): all of it at once made a dialog with a growing footer 25 px shorter in one frame; sizes sm…5xl incl. `xl`; settings-style dialogs pass `nav` (`components/ui/nav-tabs.tsx` `NavTabs`: a left rail from `sm` up, a row above the body on phones, outside the scroll area) plus `fixedHeight` so switching tabs never resizes the dialog (a dialog may be as tall as the window minus 4rem, fixed-height ones `min(100dvh − 4rem, 54rem)`; the ones whose tabs show long one-line values — keys, fingerprints, scripts — are `5xl`; content that fits must never show a sliver of scrollbar, so measure `scrollHeight − clientHeight` per tab in all three languages at 1440×900 when adding content) — the preferences modal, the key details dialog (Overview / Edit / Devices) and the device keys panel do; it focuses the panel on open instead of the close button, and becomes a bottom sheet on phones; **on phones the fixed chrome stays small** — the description moves to the top of the scrolling body (rendered in one place only, via `useMediaQuery`, since descriptions can hold buttons), the icon tile is hidden except for `tone="danger"`, and `fixedHeight` dialogs fill the screen without the grabber; `StepFooter` drops its progress text and Back's label on phones so the footer is one row. Measured with real dialogs at 360 / 375 / 402 px × 100 / 115 / 130 %: the worst body share went from 23 % to 61 % of the screen. Filter rows of several segments become a one-line `SelectBox` on phones (target accounts))
- **Confirmations:** confirmations are `ConfirmDialog`
- **Paged lists in a dialog:** a paged list inside a dialog goes in `components/ui/page-hold.tsx` `PageHold` (keeps the tallest page's height, so the shorter last page neither moves the pager nor shrinks the dialog; `HeightHold` = the same grow-only hold for a whole step form, with Modal `fixedHeight="phone"`; see `keys-page.md`). **Every paged list in a dialog or popover uses it**: share (people, groups, a group's members), target accounts, move to group, the tunnel token's account picker, member pickers and people lists of group editors, membership pickers, the impact confirmation, the audit reseal history, the key dialogs. A list framed with a ring or border puts the frame classes on `PageHold` (`className`), not on the `ul`, so the kept room sits inside the frame; the frame's own border is added to the held height. Single-choice group lists render through `components/groups/GroupSearch.tsx` `GroupSearchRows item={(g, ghost) => …}`: the choice is appended on other pages, so on its own page an invisible inert copy keeps that row's room (its radio gets no `name`) — pure in `lib/pagination.ts` `choicePage`. Measured by paging every one of them at 402 / 1440 px: dialog height and pager position equal on every page (without the hold, move to group went 963 → 583 px on its last page).
