---
paths:
  - "src/frontend/src/components/keys/KeySource.tsx"
  - "src/frontend/src/components/keys/KeyGroupGrantDialog.tsx"
  - "src/frontend/src/components/keys/KeyGroupEditor.tsx"
  - "src/frontend/src/components/tunnels/TunnelGroupEditor.tsx"
  - "src/frontend/src/components/tunnels/MoveToGroupDialog.tsx"
  - "src/frontend/src/lib/keySource*.ts"
  - "src/frontend/src/lib/sourceVersion*.ts"
  - "src/frontend/src/lib/freshness*.ts"
  - "src/frontend/src/lib/draft*.ts"
  - "src/frontend/src/lib/tabId*.ts"
  - "src/frontend/src/hooks/useSourceVersion.ts"
  - "src/frontend/src/hooks/useKeySourcesFollow.ts"
  - "src/frontend/src/hooks/useDraft.ts"
  - "src/frontend/src/hooks/useBulkConfig.ts"
  - "src/backend-api/src/api/notify.rs"
  - "src/frontend/src/hooks/useDeviceKeys.ts"
  - "src/frontend/src/hooks/useKeysPage.ts"
  - "src/frontend/src/hooks/useTunnelGroups.ts"
  - "src/frontend/src/hooks/useKeyGroups.ts"
  - "src/frontend/src/components/keys/DeviceMatrix.tsx"
  - "src/frontend/src/components/keys/KeyDetailsModal.tsx"
  - "src/frontend/src/components/keys/MyKeysOnDevice.tsx"
  - "src/frontend/src/components/keys/KeysArea.tsx"
  - "src/frontend/src/components/keys/AddKeyModal.tsx"
---

# Key sources — added directly vs granted, and following changes made elsewhere

Covers: Added directly vs granted by a key group, changes made elsewhere reach every tab.

The keys page's layout, dialogs, inspector and the shared key-source version itself: `keys-page.md` and `keys-page-inspector.md`. Key groups and their grants: **Tunnel groups + key groups** in `groups-tunnel-key.md`. What the log says when a source comes or goes: `logs-audit-keys.md`.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `keys-sources-freshness.md` | The panel's data is only as good as its newest answer |
| `keys-sources-follow.md` | Changes made elsewhere reach this tab |

Kept by every file here: an action that depends on key sources stays locked while a write is being sent and, after a change that went through, until a re-read at least as new has been applied (`keys-sources-freshness.md`).

- **Added directly vs granted by a key group (`components/keys/KeySource.tsx`, pure + tested `lib/keySource.ts`):** a key reaches a device by a **direct** entry (the person's own add, optional account ids), by **key group grants** (account names), or both; the two are separate and add up. Every place that shows my key on a device says which, from one judgement — `keySource` / `sourceOnDevice` → `kind` none / direct / group / both, each side's `Coverage` (all accounts or names, in the device's account order) and `widens` (the accounts a direct add — every account — would open beyond the groups). The key details' Devices tab and the device panel's Your keys rows have **no checkbox**: `SourceLine` ("Added directly · all accounts ＋ ≋ Granted by group Ops · only root"; the panel puts its account picker after "Added directly ·") and `DirectAction`, whose words follow the source — Add directly / **Also add directly** (group only; the tip says it outlives the grant) / Remove (direct only) / Undo direct add (both; the group's stays). The matrix keeps its tick (dense cells) = added directly, with `SourceLegend` above it while a shown key comes through a group, and group chips that name their accounts when limited ("Ops · root").
- **A direct add that would open more accounts asks first** (`useDirectAdd` + `WidenPopover` / `WidenConfirm`, a popover by the button or checkbox in all three places — an inline box grew the row, left `PageHold` holding the gap and let two stay open) — "Open more accounts on db-01? Group Ops grants only root … deploy and pi get it too, and it stays after the group grant ends" (`widenBodyNone` when the group grants none of my accounts there); a group for every account adds at once. The question keeps the source it was asked with (`sameSource`): once the data changes it is void and the confirm button sends nothing; the popover fades out showing that snapshot; focus goes to the text (Enter does nothing), back to the button / checkbox on cancel, and after confirm once `busy` ends.
