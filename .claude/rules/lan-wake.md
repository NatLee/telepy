---
paths:
  - "src/backend-api/src/lan/wake.rs"
  - "src/backend-api/tests/lan_api.rs"
  - "src/frontend/src/components/network/HostPanel.tsx"
  - "src/frontend/src/components/network/HostWake.tsx"
  - "src/frontend/src/components/network/ScanChanges.tsx"
  - "src/backend-api/src/api/lan.rs"
  - "src/backend-api/src/db/lan.rs"
  - "src/frontend/src/lib/lanHosts.ts"
---

# Wake-on-LAN, notes and labels

A part of `lan.md`, which loads with every file of its area and lists the other parts.

- **Wake-on-LAN, notes and labels (`lan/wake.rs` pure: `parse_mac` (colon / dash / Cisco dots / bare hex; not zero, broadcast or multicast), `broadcast_for` (the meta network holding the host, else 255.255.255.255), `posix_command` (`sh -c`: `wakeonlan -i <bcast>` → `etherwake` / `ether-wake` and `sudo -n` of each → `python3` broadcast to the network and 255.255.255.255 on UDP 9 → `TELEPY_WAKE|none|` exit 1; unit tests run it in a real `sh` with a stub `wakeonlan` / only `sh` on PATH), `windows_command` (PowerShell UdpClient, not run here), `parse_result`; test `waking_a_host_and_its_notes_and_labels` in `tests/lan_api.rs` (stub `wakeonlan` — never send a real packet in a test)):** `POST …/lan/hosts/{host_id}/wake {username?}` = `api::lan::wake` (shared with MCP `lan_wake`, scope `ssh:exec`, and `telepy lan wake`): VIEW + an allowed account (403 `no_account`; the command runs as it over `pool.session_channel`) + a MAC (400 `lan_wake_mac`) + online; 502 `lan_wake_failed` when nothing could send it; `lan_wake` event; token route `ssh:exec`. `telepy_lan_host.notes` (≤ 2000) and `labels` (JSON, `tunnel_tags::normalize_labels`, ≤ 12) via PATCH (EDIT; field errors `notes` / `labels`), never touched by scans; host JSON / MCP carry them. UI: `components/network/HostWake.tsx` (`WakeRow` under Check now, only with a MAC; `WakeInfoDialog`: you ─ SSH ─ device (ran with …) ─ broadcast UDP 9 ─ machine, the tools in order with the one used; `WAKE_TOOLS` = the backend order), the Details tab's Labels + Notes (display: label chips search `label:x` via `onSearch`, notes with line breaks; the host's own `label` field reads "Display name"), `ChangeText` adds `#label` and a note mark, search `label:` / `tag:` and free text over notes + labels. CLI `lan wake`, `lan edit [--label --user --port --labels a,b --note]`, NOTE `#label`, `lan show` labels / note. The e2e rig's `shell.sh` intercepts `*TELEPY_WAKE*` so the dev Mac never broadcasts. Copy `network.wake.*`, `network.form.labels*` / `notesPlaceholder`.
