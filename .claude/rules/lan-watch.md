---
paths:
  - "src/backend-api/src/api/lan.rs"
  - "src/backend-api/src/db/lan.rs"
  - "src/backend-api/src/lan/mod.rs"
  - "src/backend-api/src/lan/scan.rs"
  - "src/backend-api/src/lan/schedule.rs"
  - "src/backend-api/src/lan/watch.rs"
  - "src/backend-api/tests/lan_api.rs"
  - "src/frontend/src/components/network/HostAlerts.tsx"
  - "src/frontend/src/components/network/LanAlertNotice.tsx"
  - "src/frontend/src/components/network/ScanChanges.tsx"
  - "src/frontend/src/components/network/ScheduleTimeline.tsx"
  - "src/frontend/src/lib/lanAlerts.test.ts"
  - "src/frontend/src/lib/lanAlerts.ts"
  - "src/frontend/src/lib/lanSchedule.test.ts"
  - "src/frontend/src/lib/lanSchedule.ts"
  - "src/frontend/src/components/network/ScanDialog.tsx"
  - "src/frontend/src/components/network/HostPanel.tsx"
  - "src/frontend/src/lib/lanHosts.ts"
---

# Scheduled rescans, checks, watched hosts and alerts

A part of `lan.md`, which loads with every file of its area and lists the other parts.

- **Scheduled rescans, checks, watched hosts and alerts (`lan/watch.rs` pure: `EVERY` (1 h / 6 h / 12 h / 1 d / 1 w, mirrored by `lib/lanSchedule.ts` whose test reads it), `transition`, `was_seen`; `lan/schedule.rs` loop (60 s, spawned in `main.rs`; `run_once` for tests); test `schedules_checks_and_watched_hosts` in `tests/lan_api.rs` — hub messages are `{"message": …}`, unwrap before matching; CLI `lan_scan_recognises_and_shows`):** `telepy_lan_schedule` (one per tunnel: who set it, interval, account, subnets / ports / identify, `next_at`, `last_at`, `last_error`; deleted with the tunnel) — `GET/PUT/DELETE /api/reverse/server/{id}/lan/schedule` (PUT = owner / ADMIN + site switch + step-up, 400 `every`; DELETE = owner / ADMIN even with scanning off; a `lan_schedule` line says what changed of it, and one saved again as it was keeps `next_at`). Due schedules run through the same `prepare_scan` as the button (`scan::Trigger::Schedule`, as their person, permission + feature `network` re-checked each run; losing owner / ADMIN or a disabled account deletes the schedule with an event; offline / scan running = retry in `RETRY_SECS` 300; the next run is set before the scan starts). **Check this host** = `POST …/lan/hosts/{host_id}/check {ports?}` (same rules as a scan; private IPv4 only, 400 `lan_check_address`; ports = its open ones then the defaults, ≤ 32) = `Trigger::Check(host_id)`: a /32 scan — **any single-address scan probes every port, not just the lowest** —, no `self` phase, and the network summary (`telepy_lan_meta`) is left alone. Every scan writes `telepy_lan_host.checked_at` for every host it covered (found or not); `missing` = `last_seen < checked_at` (older rows: the meta rule). Scan status / `LAN-SCAN-DONE` carry `trigger` + `host_id`; the web stays quiet for scheduled scans and toasts a check's answer. **Alerts (`scan::announce`, after saving):** `lan.new_hosts` = full scans only, only when a previous meta existed, addresses the list didn't have → owner + ADMIN sharees (`LAN-NEW-HOSTS {count, hosts [{id, address, name}]}`, webhook, `lan_new_hosts` event, link `/tunnels/network?tunnel=`); `lan.watched_host` → people in `telepy_lan_watch` (`PUT/DELETE …/lan/hosts/{host_id}/watch`, anyone with VIEW; deleted with the host / tunnel) who can still see the tunnel, when `transition(was_seen, found, opened, closed)` says down / up / ports (`LAN-HOST-WATCH {host_id, host, address, state, opened, closed}`). **Both only to people who have the feature `network` (`Features::who_may`, asked before anything is said; unreadable = nobody is told):** somebody whose role turns LAN discovery off was still told the addresses it hides. Both kinds: catalogue group `network`, audience `managers` / new `watchers`, `lan.new_hosts` also site-wide, toast + desktop channels (so pushed; push tags `lan-<tunnel>` / `lanhost-<host>`), sentences in `webhooks/text.rs`. Host JSON adds `watched` (per viewer, `api::lan::hosts_json`) and `checked_at`; list / topology / MCP add `schedule` (`schedule_json`). Token allow-list: schedule GET = `tunnels:read`, PUT/DELETE + check = `network:scan`, watch = `tunnels:manage` (like pins). MCP `lan_check(tunnel_id, host, ports?)` (`network:scan`). UI: the scan dialog's **Repeat this scan** (select + `ScheduleTimeline`: last ─ now ─ the next three, labels placed by `labelled` so they never collide; "Save schedule only" when it differs (`scheduleChanged`), "Scan now" saves a changed schedule too; opened from the device card's `ScheduleLine` it scrolls there), the host panel's bell (`WatchButton`), `CheckRow` (last seen / checked + Check now) and **How alerts work** (`LanAlertsInfoDialog`: scan ─ compare ─ you on `PathFlow`, the two lanes with whether you're in them and the watch switch), `ChangeText` shows "Watching", search `is:watched`, global toasts `components/network/LanAlertNotice.tsx` (gated by `allowNotification`), desktop notifications in `useDesktopNotifications`, sentences in pure `lib/lanAlerts.ts`. CLI: `lan check`, `lan schedule [--every 1h|6h|12h|1d|1w|off]`, `lan watch [--off]`, NOTE `watched`, the schedule above `lan ls`. Copy `network.schedule.*` / `network.watch.*` / `network.check.*` / `network.alerts.*` / `network.alert.*`.
