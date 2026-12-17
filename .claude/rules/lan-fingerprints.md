---
paths:
  - "src/backend-api/src/lan/fingerprint.rs"
  - "src/backend-api/src/lan/identify.rs"
  - "src/backend-api/src/lan/mod.rs"
  - "src/backend-api/src/lan/tls.rs"
  - "src/backend-api/tests/lan_api.rs"
  - "src/frontend/src/components/network/HostServices.tsx"
  - "src/frontend/src/components/network/NetworkTypes.tsx"
  - "src/frontend/src/components/network/TopologyTree.tsx"
  - "src/frontend/src/components/network/deviceIcons.tsx"
  - "src/frontend/src/lib/lanHosts.test.ts"
  - "src/frontend/src/lib/lanIdentity.test.ts"
  - "src/frontend/src/lib/lanIdentity.ts"
  - "src/frontend/src/lib/lanPorts.test.ts"
  - "src/frontend/src/lib/lanPorts.ts"
  - "src/backend-api/src/lan/scan.rs"
  - "src/backend-api/src/api/lan.rs"
  - "src/frontend/src/lib/lanHosts.ts"
---

# What a host is (fingerprints)

A part of `lan.md`, which loads with every file of its area and lists the other parts.

- **What a host is (fingerprints; `lan/fingerprint.rs` (request / HTTP / banner / certificate parsing, `NEVER_SEND`, `worth_a_get`), `lan/identify.rs` (product table `RULES`, `VENDOR_KINDS`, `KINDS` mirrored by `lib/lanIdentity.ts` whose test reads it), `lan/tls.rs` (read-only-certificate rustls config, scan only); test `a_scan_recognises_web_pages_and_only_listens_elsewhere` in `tests/lan_api.rs`, `lan_scan_recognises_and_shows` in `src/cli/tests/e2e.rs`):** probes now listen for a first line on non-web ports only (SSH / FTP / SMTP / VNC / MySQL banners → `services`), never sending; the scan's `identify` phase (body / MCP `identify`, default true; the hosts log it as an ordinary browser visit: User-Agent = site setting `lan_scan_user_agent`, blank = `fingerprint::DEFAULT_USER_AGENT` (desktop Chrome on Windows); `check_user_agent` allows one line of visible ASCII ≤ 256 because it goes into the raw request, `user_agent()` falls back to the default for anything else; meta sends it as `default`, so the settings row shows it as the placeholder with "Use the default" — any blank-able string setting with a meta `default` gets that) sends one `GET /` per open web-table port, or per silent port the person added beyond `DEFAULT_PORTS` (never to `NEVER_SEND`, e.g. 9100 raw print), https-table ports TLS first, any plain 400 retries TLS and TLS wins if it answers (nginx says "plain HTTP to HTTPS port" in its title, Go answers one untitled text line; `either_scheme`, shared with the browser panel's check), a timeout stops (5 s, 16 at once), an answer is read for at most 3 s and what arrived is parsed. `telepy_lan_host.services` (JSON) is replaced by each scan; host JSON adds `services` and `identity {product, kind, os, by {source, text}}` computed at read time (a better table needs no rescan) and `web` takes the scheme the scan saw. `DEFAULT_PORTS` grew admin / printer / camera ports (mirrored by `lib/lanHosts.DEFAULT_SCAN_PORTS`, tested). Frontend: type icons (`deviceIcons.tsx`, `hostIcon` in `TopologyTree.tsx`) and the product line in the tree / table / panel, `NetworkTypes.tsx` ("What's on the network" bar list, a click = search `type:<kind>`), `HostServices.tsx` in Details (identity + clue, per-port title / Server / realm / redirect / certificate with days left), search `type:` and product / title words; copy `network.type.*` / `network.types.*` / `network.svc.*`. CLI `telepy lan scan` (waits, progress lines, WHAT column) and `telepy lan show`.
