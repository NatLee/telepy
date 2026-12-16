---
paths:
  - "src/frontend/src/components/tokens/TokenGuide.tsx"
  - "src/frontend/src/lib/scopeMap*.ts"
  - "src/frontend/src/components/tokens/TokenMap.tsx"
  - "src/frontend/src/components/tokens/ApiTokenCreateDialog.tsx"
  - "src/frontend/src/components/tokens/MachineTokenCreateDialog.tsx"
  - "src/frontend/src/components/oauth/ConsentSections.tsx"
---

# Token dialogs: the permission map

A part of `tokens.md`, which loads with every file of its area and lists the other parts.

- **Token dialogs: the permission map (`components/tokens/TokenMap.tsx`, `TokenGuide.tsx`, pure + tested `lib/scopeMap.ts`):** the owner found the create dialogs wordy and saw "以你的帳號登入：" with nothing after the colon when only `tunnels:manage` was ticked (2026-12-04: "less text, nicer, an info button with the explaining is fine"). Both dialogs (personal and tunnel token) now keep only labels in the form: no hints under name / account / permissions / tunnels, expiry only states the site's limits, permission rows show name + code (`ScopeChoices showWhere={false}`; the consent page keeps the where notes), the proxy destination field is title + choice + box + one format line (the browser / scan warning only when a list is on and they are ticked). Order in the personal dialog: name → tunnels → permissions → destinations → expiry. The right column (sticky from container `@3xl`, under the permissions when narrower) is the **permission map**: holder ─ Telepy ─ device ┄ its network ┄ internet, each ticked code drawn at the stop where it acts (`scopeMap`: Telepy = `tunnels:read` / `tunnels:manage`; device lit only when something logs in — `tunnels:manage` alone gives "No login", which fixed the dangling colon; "As {account}" / "As your accounts" / "Pick an account"; "forwarding only, no shell" when only scan / browser / proxy log in; onward stops warning-toned; a destination list makes a stop say "Only a, b and N more" unless the browser / scan also reach it). Lines run from each tile down to the next tile in the next stop's tone (stops differ in height). The map's ⓘ opens `TokenGuide` (3xl; the owner found the first version's big blocks too tall, 2026-12-04, so it must fit 1440×900 at 100 % without scrolling, measured 677–762 px in the three languages): a row of five stops (holder ─ Telepy ─ device ─ network ─ internet, every scope's code under its stop, one line of short notes — Telepy "No device login", device "Logs in as the account", one bracketed note for the last two), then two thin lanes for the destination list (small tiles + names below; on the list → through to postgres:5432; not on it → refused at Telepy with a red ring, the rest dashed), the browser / scan note, and one line on whose token it is. Below container `@2xl` (stops) / `@lg` (lanes) both turn into compact rows. Copy `tokens.map.*`, `tokens.guide.*`.
