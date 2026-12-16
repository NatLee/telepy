---
paths:
  - "src/cli/src/examples/catalogue.rs"
  - "src/frontend/src/app/tunnels/cheatsheet/page.tsx"
  - "src/frontend/src/components/cheatsheet/SheetRail.tsx"
  - "src/frontend/src/lib/forwardRecipes.ts"
  - "src/frontend/src/lib/sheetCatalogue.test.ts"
  - "src/frontend/src/lib/sheetCatalogue.ts"
  - "src/frontend/src/lib/sheetTree.test.ts"
  - "src/frontend/src/lib/sheetTree.ts"
  - "src/frontend/src/hooks/useCheatsheetPage.ts"
---

# The tree and the selection

A part of `commands.md`, which loads with every file of its area and lists the other parts.

- **The tree (`components/cheatsheet/SheetRail.tsx`, pure + tested `lib/sheetTree.ts`):** `sheetTree(catalogue)` = a feature per CLI example topic, in `examples/catalogue.rs` order (Everyday, Port forwarding, VPN, Many devices, Files, …), and under it its items: the fill-in tasks first (`RecipeDef.short` where the title would wrap in the list; the ssh flag on the right), then the CLI's examples, plus the web-only GitHub Actions template under Scripts & CI (`CI_ACTIONS`). **A feature is one row** — tasks and "More with the telepy CLI" used to be two lists, so VPN appeared as "Reach the whole network" and "Whole network (VPN)". One feature is open at a time; clicking a feature opens it and shows its first item. Above them, under its own rule: **telepy CLI** (first, the owner asked 2026-12-10: it is where people who want the CLI start; a row like a feature, with a dot + "signed in" / "not signed in" from `checklist.cliReady`; it unfolds Install and sign in / All commands / Troubleshooting = `GUIDES`); at the bottom, pinned outside the scrolling part, a link to the SSH config editor. **telepy or ssh at a glance** (owner, 2026-12-10: the tree didn't say which items run with telepy and which with ssh): a legend line on top of the tree ("Everything runs with telepy · `ssh` plain ssh does it too"), and every item plain ssh can do carries a green `ssh` mark on the right (a task with its flag: `ssh -L`, `scp`); while "run with" is an ssh way (`alias` / `direct`) the legend says `ssh` runs with your ssh / `telepy` needs the telepy CLI, the telepy-only items fade and carry the `>_` icon of the telepy CLI row (an icon, not the word: `telepy` pushed a dozen 繁中 items onto two lines; `railwrap.mjs` with `?way=alias` checks it). The ways come from the catalogue's `ways` (the GitHub Actions extra counts as telepy); `SheetPicker` shows the same mark as the option's hint. `SheetPicker` puts the guides' optgroup first too, the features in their own. Narrow containers have no tree: `SheetPicker` = two `SelectBox`es (feature or guide; the item), both `wrapValue` so a long name wraps instead of being cut. Japanese / English item names may wrap in the tree; keep 繁中 ones under about 16 characters.
- **Selection:** `shown` (an item id `task:<recipe>` / `ex:<example>` / `extra:ciActions`) + `recipe` (the task picked last, so its values survive while an example is shown) + `guide` (`?guide=install|commands|help`, follows the URL and is written back on a pick, so a link clicked twice still works; not offered while `mcp.connect` and `api.tokens` are both off). Deep links: `?recipe=<id>` (+ same-named params prefill its fields; the old `?recipe=vpn&network=…` / `scope=network` links open `vpnNet`), `?example=<id>`, `?topic=<id>` (opens the feature's first item), `?q=`, `?compare=<tab>`, `?tunnel=`.
