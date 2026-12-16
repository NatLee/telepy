---
paths:
  - "src/frontend/src/lib/sourceVersion*.ts"
  - "src/frontend/src/lib/tabId*.ts"
  - "src/frontend/src/hooks/useKeySourcesFollow.ts"
  - "src/frontend/src/hooks/useDraft.ts"
  - "src/backend-api/src/api/notify.rs"
  - "src/frontend/src/hooks/useTunnelGroups.ts"
  - "src/frontend/src/components/keys/KeysArea.tsx"
  - "src/frontend/src/hooks/useKeysPage.ts"
  - "src/frontend/src/components/keys/AddKeyModal.tsx"
  - "src/frontend/src/components/keys/KeyDetailsModal.tsx"
  - "src/frontend/src/components/keys/KeyGroupEditor.tsx"
  - "src/frontend/src/components/keys/KeyGroupGrantDialog.tsx"
  - "src/frontend/src/components/tunnels/MoveToGroupDialog.tsx"
  - "src/frontend/src/components/tunnels/TunnelGroupEditor.tsx"
  - "src/frontend/src/hooks/useBulkConfig.ts"
  - "src/frontend/src/hooks/useDeviceKeys.ts"
  - "src/frontend/src/hooks/useKeyGroups.ts"
  - "src/frontend/src/hooks/useSourceVersion.ts"
  - "src/frontend/src/lib/draft.ts"
  - "src/frontend/src/lib/draft.test.ts"
---

# Changes made elsewhere reach this tab

A part of `keys-sources.md`, which loads with every file of its area and lists the other parts.

- **Changes made elsewhere reach this tab (2026-12-16; another tab, the CLI, MCP, a share):** the backend's one middleware `api::notify::key_sources` (on the whole API; `source_scope(path)` knows the write paths, tested) sends the person `KEY-SOURCES-CHANGED {scope: keys | key-groups | tunnel-groups | device-keys, tab}` after every successful write to their keys, key groups, tunnel groups or a device's direct list — `AuthUser` fills the middleware's `Who` slot, so nothing authenticates twice and no handler has to remember to notify. Every request carries the tab's id in `X-Telepy-Tab` (`lib/tabId.ts`, set in `apiFetch`), echoed as `tab`, so the tab that made the change skips its own (`fromElsewhere`; a write by the CLI or MCP has no tab = always elsewhere). `hooks/useKeySourcesFollow.ts`, mounted once in `AppLayout` (so the SSH config dialogs and the device panel on the tunnels page follow too), does one thing — `sourceStore.touch()`, coalesced over 250 ms — on that notification, on `TUNNEL-SHARED / -UNSHARED / -PERMISSION-UPDATED / -USERNAMES-UPDATED` (a login account's rename now sends the last one), `UPDATED-TUNNELS` (a deleted tunnel drops grants and grouping), `ACCESS-REQUEST-DECIDED`, and when the notification connection returns after a drop (`useReconnect`, also used by the key list and tunnel groups); `useKeysPage` no longer re-reads the matrix on those itself. The key list is not version-driven: `useKeyListFollow` in `KeysArea` (scope `keys` / `key-groups` from elsewhere, or a reconnect). `useTunnelGroups` re-reads on scope `tunnel-groups`, an unshare and `UPDATED-TUNNELS`, applies reads in the order they started, and a change that arrives while its own write is on the way is read after that write. **Open forms follow instead of writing old sets back:** the group editors get the live group and replay the person's ticks on it (`lib/draft.rebasePicks`; `base` = the list the ticks are aligned with, handed to the save — untouched sends no member list, changed sends the live members with the person's ticks); key details' groups are a `useSetDraft` (the same replay, so a group the key was taken out of elsewhere is not put back); the add dialog and key details drop a ticked group that was deleted (`useShownSelection` on the loaded list — an empty one counts —, with the notice); "Move to group" follows the tunnel's current group until the person chooses; the SSH config dialog re-reads its accounts on `TUNNEL-USERNAMES-UPDATED`, keeping the ticked ones that still exist; the grant dialog's accounts follow one grant — the one "Change accounts…" brought in while it stays ticked, else the single pick — **as it is now** until the person touches them, and the accounts never widen by themselves: when that grant is taken back elsewhere, unticked, or more places are ticked, the last accounts followed stay (`followed`; cleared only with every pick). Rounds of review kept finding "another tab changed X" cases one at a time (a stale grant count at the cap, a renewed key read as expired, a rename dropping a member); this is the one rule for all of them. Checked in a browser with a second "tab" calling the API under another tab id: the card follows a rename + member change, an own write triggers no key list re-read, an open editor follows a member change (rename only → `{name}`; a tick + a change elsewhere → the merged set), key details saves only the group ticked here after the key left another elsewhere, an open grant dialog follows a narrowed grant and keeps its accounts when the grant is taken back, an untouched "Move to group" saves nothing after the tunnel was moved elsewhere, the tunnels page gains and loses a group made elsewhere; backend test `the_persons_other_tabs_hear_about_key_source_changes`.
