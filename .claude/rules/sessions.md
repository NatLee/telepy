---
paths:
  - "src/backend-api/src/command_rules/**"
  - "src/backend-api/src/recording/**"
  - "src/backend-api/src/terminal_watch.rs"
  - "src/backend-api/src/presence.rs"
  - "src/backend-api/src/access_recheck.rs"
  - "src/backend-api/src/session_audit.rs"
  - "src/backend-api/src/ws/terminal_watch.rs"
  - "src/backend-api/src/api/command_rules.rs"
  - "src/backend-api/src/api/recordings.rs"
  - "src/backend-api/src/api/sessions.rs"
  - "src/backend-api/src/db/command_rules.rs"
  - "src/backend-api/src/db/recordings.rs"
  - "src/backend-api/tests/command_rules.rs"
  - "src/backend-api/tests/terminal_watch.rs"
  - "src/backend-api/tests/terminal_recording.rs"
  - "src/backend-api/tests/presence.rs"
  - "src/backend-api/tests/live_sessions.rs"
  - "src/backend-api/tests/access_loss.rs"
  - "src/backend-api/tests/session_events.rs"
  - "src/frontend/src/lib/commandRules*.ts"
  - "src/frontend/src/lib/terminalWatch*.ts"
  - "src/frontend/src/lib/asciicast*.ts"
  - "src/frontend/src/lib/liveSessions*.ts"
  - "src/frontend/src/hooks/useCommandRulesPage.ts"
  - "src/frontend/src/hooks/useTerminalWatch.ts"
  - "src/frontend/src/hooks/useRecordings.ts"
  - "src/frontend/src/hooks/useLiveSessions.ts"
  - "src/frontend/src/components/commands/**"
  - "src/frontend/src/components/watch/**"
  - "src/frontend/src/components/recordings/**"
  - "src/frontend/src/components/sessions/**"
  - "src/frontend/src/components/tunnels/TunnelPresence.tsx"
  - "src/frontend/src/components/tunnels/RecordingSetting.tsx"
  - "src/frontend/src/app/tunnels/commands/**"
  - "src/frontend/src/app/tunnels/recordings/**"
  - "src/frontend/src/app/tunnels/sessions/**"
---

# Live sessions — presence, access loss, watching, recording, command rules

Covers: Console session events, presence, live sessions, access loss, terminal watching, terminal recording, command rules.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `sessions-access-loss.md` | Access loss ends every kind of session |
| `sessions-watching.md` | Terminal watching |
| `sessions-recording.md` | Terminal recording |
| `sessions-command-rules.md` | Command rules |

- **Console session events (`session_audit.rs`; test `tests/session_events.rs`):** the web terminal, file manager and remote browser write `terminal_open` (`lan_terminal` for a LAN hop) / `files_open` / `browser_open` when a session starts and `terminal_close` / `files_close` / `browser_close` with the duration ("… closed after 12m03s (session <id>)") when it ends, into the tunnel's gateway events (Logs, badges `logs.event.*`); remote desktop has its own `desktop_open` / `desktop_close`. `util::fmt_duration` formats the durations.
- **Presence — who is using a tunnel (`presence.rs`; test `tests/presence.rs`):** in-memory registry; every live session holds a `PresenceGuard` (drop = leave; handlers drop it as soon as their loop ends, before the teardown; dead browsers are caught by the WS heartbeat, a dead laptop by the gateway's SSH keepalive): web terminal / file manager / remote-browser WS (IP from `ClientMeta` at the upgrade), a laptop's ssh through the gateway (user-key `direct-tcpip`, IP = gateway peer, `via` = the port it came in on from `gateway::Transport::via`: `ssh` / `wss` / `ws` — `/api/sessions` returns it, the Live sessions row says "on the SSH port" / "through the web port (WSS)", `telepy sessions` has a last `VIA` column, the SSH config dialogs list your own under the "Reach Telepy" row via `components/sshconfig/MySshWay.tsx` + pure `lib/liveSessions.mySshWays`; tests `transports_name_the_port`, `live_sessions_can_be_seen_and_ended` (ssh), the CLI e2e (`--via web` = ws)) and an AI session (`AiSession._presence`, IP = the MCP request's, `client` = app name: only what an agent opened has one, and `end_entry` goes by it; a LAN host's files say which host in `lan_host`, and lists show either as `client`). Changed tunnels are marked dirty; `monitor::runner::dispatch_presence` (1 s loop) pushes `UPDATE-TUNNEL-PRESENCE {tunnel_id, count}` to owner + sharees. List items carry `presence {count, sessions}`: the count (distinct users) for everyone, `sessions [{user, kind, ip, since, client}]` only for owner / ADMIN / superuser (`permissions::can_see_presence_details`; other users' IPs can't be learned from the device, so this is stricter than `endpoint`). Frontend `TunnelPresenceButton` (a "N using" button beside the access badges; a click opens a popover — sessions grouped per user, identical kind + IP + app folded into ×N, scrolling inside the popover with a "More below" cue so the list never grows; count-only viewers get a one-line note); the page updates the count from the notification and quietly reloads when it can see details. The MCP middleware stores the client IP on `McpPrincipal.ip`; `telepy_ai_audit_event.ip` records it (shown on the AI activity page).
- **Live sessions — see and end them (`api/sessions.rs`; test `tests/live_sessions.rs` on the SSH lab):** every presence entry has an `id` and can be ended: `Presence::end(id, by)` (only the first one ends it, `Ending`) signals the connection, whose loop waits on `PresenceGuard::ended()` in its `select!` — web terminal (incl. LAN), file manager, remote-browser and desktop sockets close with **4009** and the reason = who ended it; a laptop's ssh through the gateway has its `direct-tcpip` bridge dropped (the ssh is cut at once); an MCP agent session is closed as `closed_by_user`. `GET /api/sessions` lists your own sessions plus everyone's on tunnels you own or ADMIN (`?scope=mine`, the default — admins too; `scope=all` = everything, admins only; ending / watching still follow the permission, so admins may end any) with tunnel, user, kind, IP + geo, since, client, `mine`; `DELETE /api/sessions/{id}` ends one under the same rule (404 otherwise), notifies that user (`SESSION-ENDED {tunnel_id, kind, by}`) and, when it was somebody else's, writes a `session_ended` gateway event (`logs-audit-tunnels.md`). Ending is not revoking: they can reconnect. **`GET /api/sessions/ended`** (own only, token scope `tunnels:read`, a token's tunnel limit applies) lists what `Presence` remembers of ended sessions (`presence::EndedSession`, recorded in `signal` for `end` and `end_because`, 10 min, ≤ 4096 and ≤ 32 per person so one account's flood only pushes out its own) newest first: `{ended [{id, tunnel {id, name}, kind, by, by_me, reason, ms_ago, lived_ms}]}` (both by the server's monotonic clock; `lived_ms` = `Entry.started` → the end, what a client matches against its own connection's life) — for clients that reconnect by themselves: `telepy vpn` asks it when its ssh drops and stops instead of reconnecting (see `cli-vpn-ended.md`). MCP agent sessions and agent browsers are not in it (they close through `ai::close`). Frontend: `/tunnels/sessions` (nav "Live sessions", mine) and `/tunnels/admin/sessions` (admin section, all, + a user filter; Watch adds `&from=admin` so the watch page's back link returns there), one `components/sessions/LiveSessionsView.tsx` with `scope` (`hooks/useLiveSessions.ts` refetches on presence / AI-session / SESSION-ENDED notifications and every 15 s; filters kind / tunnel (`?tunnel=`) / mine, pure helpers in `lib/liveSessions.ts`), the presence popover's "Manage sessions" link, `components/layout/SessionEndedNotice.tsx` (toast on any page), 4009 is non-retryable (`lib/wsCommon.ts`) and the terminal / LAN terminal print who ended it; copy under `sessions.*`.
