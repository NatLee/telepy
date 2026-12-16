---
paths:
  - "src/backend-api/src/group_shares.rs"
  - "src/backend-api/src/scim/**"
  - "src/backend-api/src/api/groups.rs"
  - "src/backend-api/src/api/personal_groups.rs"
  - "src/backend-api/src/db/groups.rs"
  - "src/backend-api/src/db/group_shares.rs"
  - "src/backend-api/src/db/scim.rs"
  - "src/backend-api/src/db/tunnel_tags.rs"
  - "src/backend-api/tests/group_shares.rs"
  - "src/backend-api/tests/groups.rs"
  - "src/backend-api/tests/tunnel_tags.rs"
  - "src/frontend/src/lib/groups*.ts"
  - "src/frontend/src/components/keys/KeyGroupsPick.tsx"
  - "src/frontend/src/components/keys/KeyGroupList.tsx"
  - "src/frontend/src/components/keys/KeyGroupGrantDialog.tsx"
  - "src/frontend/src/components/keys/KeyGroupCard.tsx"
  - "src/frontend/src/lib/grantPlan*.ts"
  - "src/frontend/src/app/tunnels/keys/groups/**"
  - "src/frontend/src/lib/groupShares*.ts"
  - "src/frontend/src/lib/peopleGroups*.ts"
  - "src/frontend/src/lib/tunnelLabels*.ts"
  - "src/frontend/src/hooks/useGroupShares.ts"
  - "src/frontend/src/hooks/usePersonalGroups.ts"
  - "src/frontend/src/hooks/useKeyGroups.ts"
  - "src/frontend/src/hooks/useTunnelGroups*.ts"
  - "src/frontend/src/components/groups/**"
  - "src/frontend/src/components/tunnels/TunnelGroup*.tsx"
  - "src/frontend/src/components/tunnels/MoveToGroupDialog.tsx"
  - "src/frontend/src/components/tunnels/TunnelTags.tsx"
  - "src/frontend/src/components/tunnels/ShareModalGroups.tsx"
  - "src/frontend/src/components/settings/OidcScim.tsx"
  - "src/frontend/src/app/tunnels/groups/**"
---

# Groups — sharing with groups, tunnel groups + key groups, pins and labels

Covers: Sharing with groups (admin-kept and personal), pins and labels, tunnel groups + key groups.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `groups-sharing.md` | Sharing with groups |
| `groups-tunnel-key.md` | Tunnel groups and key groups |

- **Pins and labels (`db/tunnel_tags.rs`, test `tests/tunnel_tags.rs`):** pins are per user (`telepy_tunnel_pin`; `PUT/DELETE /api/reverse/server/{id}/pin`, anyone who can see the tunnel); labels are shared (`telepy_tunnel_label`; `PUT /api/reverse/server/{id}/labels {labels}` replaces the set, EDIT and up, then `UPDATED-TUNNELS` to the audience). Labels: `[a-z0-9][a-z0-9._=-]{0,31}`, ≤ 12, lower-cased / de-duplicated / sorted by `normalize_labels` (mirrored client-side in `lib/tunnelLabels.ts`); errors are `{labels: [msg]}`. Both are deleted with the tunnel; unsharing drops the sharee's pin. List items (and the single retrieve) carry `pinned` + `labels`; MCP `list_tunnels` returns `labels` and `health`. Frontend: `components/tunnels/TunnelTags.tsx` (`PinButton`, clickable `TunnelLabels` that add `label:x` to the search), pinned tunnels sort first under any sort, `label:` / `tag:` (also the labels of the tunnel's group) and `pinned:yes|no` query keys, label editing in the tunnel page.
