---
paths:
  - "src/frontend/src/lib/tunnelQuery*.ts"
  - "src/frontend/src/lib/tunnelPage*.ts"
  - "src/frontend/src/lib/sectionOutline*.ts"
  - "src/frontend/src/lib/rowLink*.ts"
  - "src/frontend/src/lib/view*.ts"
  - "src/frontend/src/hooks/useTunnelsPage.ts"
  - "src/frontend/src/hooks/useTunnelPage.ts"
  - "src/frontend/src/hooks/useTunnelDetails.ts"
  - "src/frontend/src/hooks/useTunnelModals.ts"
  - "src/frontend/src/hooks/useTunnelConnect.ts"
  - "src/frontend/src/lib/connectData.ts"
  - "src/frontend/src/components/connect/**"
  - "src/frontend/src/hooks/useStoredChoice.ts"
  - "src/frontend/src/hooks/useViewMode.ts"
  - "src/frontend/src/hooks/useRowLink.ts"
  - "src/frontend/src/components/tunnels/**"
  - "src/frontend/src/app/tunnels/page.tsx"
  - "src/frontend/src/app/tunnels/?id?/**"
---

# Tunnels list and tunnel page (frontend)

Covers: Tunnels list data, dense rows, tunnel page + quick-access menu, list search.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `tunnels-ui-page.md` | Tunnel page and quick-access menu |
| `tunnels-ui-connect.md` | Connecting to a device |

- **Tunnels list data:** `GET /api/reverse/server/dashboard` returns `{tunnels, ports, latency}` in one round-trip; the list serializer uses a precomputed permission map + share counts (no per-row queries). Owner / ADMIN viewers also get `shared_with [{id, username, permission}]` (one query for all tunnels, sharing order, the permission in force; `null` for everyone else), which the "Shared with N" chip shows on hover / focus / tap (`components/tunnels/SharedWithChip.tsx`: up to 8 names, then "… and N more").
- **Tunnels list rows are dense (`components/tunnels/TunnelTableRow.tsx`, `components/tunnels/quiet.ts`):** the list view (≥1200px) gives the data columns a primary line plus a quiet one where there is something to say (status and device details may wrap), and the actions one line (name + pin / labels + description truncated; status + latency / last seen + way in; port + OS / public + LAN IP + what needs attention; relation + sharing / who is using it) — because stacking every fact as its own chip made a row ~170px of grey boxes. The chip components (`TunnelEndpointChip`, `TunnelLanChip`, `DeviceOsChip`, `TransportBadge`, `DeviceWarningChip`, `DeviceNameChip`, `SshNameChip`, `TunnelAccessBadges`, `TunnelPresenceButton`, `TunnelLabels`) take `variant="text"` = `quiet(tone, …)` (icon + words, no border / background, warning / danger only as text colour); cards keep the default `chip`. Only the host-key alert stays a red chip (rare, must-see). The row's actions are the compact open buttons — labelled only from an `@[84rem]` table container (the wrapper div in `app/tunnels/page.tsx` is the `@container`), icons with `title` / `aria-label` below — and `TunnelActions variant="icon"` (a bare `…`). When adding a fact to the row, add it as quiet text on the matching line, never a new chip.
- **Tunnels list search (`lib/tunnelQuery.ts`, tests `tunnelQuery.test.ts` via `npm test` = `node --test`, Node strips the types; tsconfig has `allowImportingTsExtensions`):** Tailscale-style terms, ANDed: `status:online|degraded|offline|never|up|down`, `shared:in|out|no`, `port:N|A-B|>N|<N`, `lastseen:>3h|<1d|never` (connected = now), `ip:` prefix (the device's public IP as the row shows it = `lib/geo.devicePublicIp`, never the gateway's internal peer), `user:` (live presence), `warn:disk|memory|load|reboot|any` (device facts warnings), `key:a,b` = OR, leading `-` negates; other words match name / description / port / IP (public + every LAN interface) / users. Filter-looking terms with an unknown key or bad value are listed as ignored instead of becoming text. `components/tunnels/TunnelSearchBar.tsx` = input + "Filters" menu of clickable examples + sort (`name` / `status` = degraded first, pinned tunnels ahead of the rest in every sort / `lastseen` / `port`, kept in localStorage `telepy.tunnelSort` via `hooks/useStoredChoice`), ANDed with the filter tiles. The result is paged after all of that (`Pagination`, 12 / 24 / 48 / 96 per page = `CARD_PAGE_SIZES`, so the 1–4 column card grid fills whole rows; localStorage `telepy.tunnelsPageSize`; back to page 1 when the query / tile / sort / grouping changes); in the grouped view each group pages on its own (`useSectionPages`), so every group header stays visible. Keep the parser pure and add a test for every new key.
