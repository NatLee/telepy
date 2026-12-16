---
paths:
  - "src/backend-api/src/api/lan.rs"
  - "src/backend-api/src/lan/device_self.rs"
  - "src/backend-api/src/lan/fingerprint.rs"
  - "src/backend-api/src/lan/identify.rs"
  - "src/backend-api/tests/lan_api.rs"
  - "src/frontend/src/components/network/ScanChanges.tsx"
  - "src/frontend/src/components/network/TopologyTree.tsx"
  - "src/frontend/src/lib/lanChanges.test.ts"
  - "src/frontend/src/lib/lanChanges.ts"
  - "src/frontend/src/lib/lanHosts.test.ts"
  - "src/frontend/src/lib/lanHosts.ts"
  - "src/backend-api/src/lan/scan.rs"
  - "src/backend-api/src/db/lan.rs"
  - "src/frontend/src/components/network/HostPanel.tsx"
  - "src/frontend/src/components/network/HostPorts.tsx"
  - "src/frontend/src/components/network/HostTable.tsx"
---

# The device itself, its gateway, what changed

A part of `lan.md`, which loads with every file of its area and lists the other parts.

- **The device itself, its gateway, what changed (`lan/device_self.rs` pure: `parse_listening` / `local_ports` / `parse_gateway` / `changes`; test `a_scan_lists_the_devices_own_services_its_gateway_and_what_changed` in `tests/lan_api.rs` (a real-shell lab device with stub `ss` / `ip` in `<home>/bin` — never the developer's own listeners), `lan_scan_recognises_and_shows` in `src/cli/tests/e2e.rs`; frontend pure + tested `lib/lanChanges.ts`, `components/network/ScanChanges.tsx`):** each scan ends with a `self` phase: `LISTEN_POSIX` (`sh -c` loop over `ss -ltnH` / `netstat -ltn` / `netstat -an -p tcp` / `lsof`, first output that really lists LISTEN — macOS' `netstat -ltn` exits 0 without any, so never a `||` chain; PowerShell `Get-NetTCPConnection` fallback) → ports bound to every address or loopback (≤ 64) are probed at 127.0.0.1 through the device's sshd like LAN hosts, and with `identify` every silent one gets the single `GET /` (`worth_a_get(.., listed = true, ..)`, `NEVER_SEND` still holds); stored as one `telepy_lan_host` row with address `localhost`, `source = self` (never counted as new). `GATEWAY_POSIX` (`ip -4 route show default; route -n get default; netstat -rn`, first gateway parsed wins) / PowerShell `Get-NetRoute`. `telepy_lan_meta` (one row per tunnel, deleted with it) keeps the last scan's `networks`, `gateway`, `scanned_at` (the same instant `upsert_scanned(.., now)` writes as `last_seen`) and `changes {new, gone, changed [{address, opened, closed}]}` — only within the scanned networks; "before" = hosts a scan has seen (manual ones included), "new" = an address the list doesn't have at all, ports compared only where probed this time (the backend sorts ports, discovery probes the **lowest** one). Host JSON adds `own`, `gateway` (identity falls back to router), `missing` (seen before, its network scanned, not seen this time) and `since_last {new, opened, closed} | null`; list / topology / MCP `lan_hosts` add `lan` (`api::lan::meta_json`); scan status adds `changes` + `gateway`; the `lan_scan` event says `N gone, N with port changes`. UI: the device's own row is the first branch under the device (`OwnChip`, Cpu icon, not paged, left out of host counts, kind summary, type chart and the "with hosts" filter); its panel's SSH row opens the device's own terminal page and desktop rows the device itself (`desktopUrl(.., null, ..)`), the login settings / edit section are hidden and the Commands tab keeps only forwards; host chips / table rows get quiet `ChangeText` (gateway, new, `+443` / struck `80`, not seen = dashed + faded); `splitOwn` orders gateway first, not-seen last; the panel opens with `HostChangeNote`; the device card's `ScanLine` (how long ago — warning after `STALE_DAYS` 7 —, networks, change counts) opens `ScanChangesDialog` (scan before ─ compared ─ last scan, three lanes new / not seen / ports changed, each host opens the panel); search `is:new|missing|changed|gateway|self` (`IS_KEYS` in `lib/lanHosts.ts`); the scan-done toast adds the counts. CLI: `lan ls` / `lan scan` table NOTE column (`lan_note`), `lan ls` starts with `lan_meta_line`, `lan scan` ends with `lan_changes_line`, `lan show` says this device / gateway / new / ports / not seen. Copy `network.own.*` / `network.change.*` / `network.changes.*`.
