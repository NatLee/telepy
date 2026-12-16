---
paths:
  - "src/frontend/src/lib/textFit*.ts"
  - "src/frontend/src/components/passwords/PasswordResetInfoDialog.tsx"
  - "src/frontend/src/components/flow/PathFlow.tsx"
  - "src/frontend/src/components/layout/PageHeader.tsx"
  - "src/frontend/src/components/ui/clamped-text.tsx"
  - "src/frontend/src/components/ui/section.tsx"
  - "src/frontend/src/components/users/UsersList.tsx"
  - "src/frontend/src/components/cli/CliReference.tsx"
  - "src/frontend/src/components/settings/SettingRow.tsx"
---

# No squeezed text

A part of `ui-blocks.md`, which loads with every file of its area and lists the other parts.

## Layout
- **No squeezed text (2026-12-03, after "機器 token" stacked one character a line on a phone):** a title next to actions keeps a minimum and the actions wrap below instead — `Section` card headers (`flex-wrap`, title block `flex-[1_1_12rem]`, action `ml-auto`), `SectionHeading` (same, and titles wrap instead of `truncate`), `PageHeader` (title block `sm:flex-[1_1_20rem]`, actions `max-w-full flex-wrap sm:ml-auto`), tunnel cards (name `flex-[1_1_10rem]`, the status wraps), API catalogue rows (route `flex-[1_1_12rem]`). Never give a text column `minmax(0,1fr)` next to a fixed or `auto` column at a viewport breakpoint: decide by the container (`@container` + `@4xl:grid-cols-…`, the CLI reference) — at 820px the window is `md` but the content area is not. Tables: `whitespace-nowrap` on headers, pills and dates plus a min width on the main cell, inside `overflow-x-auto` (Users). Segments that may not fit go inside `max-w-full overflow-x-auto`. Unit selects size to their widest option (`w-auto min-w-28`). **Path diagrams** (`FlowPath`): a link is as wide as its label (`@3xl:w-max`, 6–12rem; the line is `w-0 min-w-full` so its SVG adds no width), and when the row makes a label wrap, splits a word (`tws-` / `database`) or squeezes text to under 2.5 characters a line — or the row overflows, or a `FlowStop` note (`[data-flow-sub]`) wraps narrower than seven characters — the diagram goes vertical by holding its container below `@3xl`, and tries the row again once it is wider (`columnBelow`); several lanes in one diagram that must keep one orientation pass `onColumn` (each reports its own measurement) and `forceColumn` (any one vertical = all vertical), as `PasswordResetInfoDialog` does; measured on `[data-flow-label]` / `[data-flow-text]` with the pure, tested `lib/textFit.ts` (`lineCount` merges boxes that overlap vertically, so an inline code chip is not a second line; `squeezed`; `words`). How it was checked: `~/Library/Caches/telepy-wt/wf-rig/sweep.mjs` (every page and tab × 360 / 402 / 820 / 1280 / 1440 × 100 / 130 % × 3 languages against a scratch backend; reports word splits not at a hyphen, stacked text, wrapping diagram labels, ellipsis and page overflow) went from dozens of findings to none; the ellipses left are deliberate (breadcrumbs, long names, URLs, fingerprints).
