---
paths:
  - "src/frontend/src/lib/terminalWatch*.ts"
  - "src/frontend/src/hooks/useTerminalWatch.ts"
  - "src/backend-api/src/api/sessions.rs"
  - "src/backend-api/src/command_rules/line.rs"
  - "src/backend-api/src/command_rules/terminal.rs"
  - "src/backend-api/src/presence.rs"
  - "src/backend-api/src/terminal_watch.rs"
  - "src/backend-api/src/ws/terminal_watch.rs"
  - "src/backend-api/tests/terminal_watch.rs"
  - "src/frontend/src/components/watch/WatchFlow.tsx"
  - "src/frontend/src/components/watch/WatchInfoDialog.tsx"
  - "src/frontend/src/components/watch/WatchersBar.tsx"
  - "src/frontend/src/lib/liveSessions.test.ts"
  - "src/frontend/src/lib/liveSessions.ts"
  - "src/frontend/src/app/tunnels/sessions/watch/page.tsx"
  - "src/frontend/src/components/sessions/LiveSessionsView.tsx"
---

# Terminal watching

A part of `sessions.md`, which loads with every file of its area and lists the other parts.

- **Terminal watching — moderated sessions (`terminal_watch.rs` = pure `Watchers` state machine (one typist at a time), notice texts, `change_event`, `may_watch` / `may_force`; `ws/terminal_watch.rs` = the watcher socket; the shell side in `ws/terminal.rs` `Shell::on_watch` / `answer` / `revoke`; test `tests/terminal_watch.rs` on the echo-shell lab):** the tunnel's owner, ADMIN sharees and superusers (never on their own shell) watch a web terminal (LAN terminals too) at `GET /ws/terminal-watch/{shell_id}/` (auth frame + optional `step_up`; needs the `terminal` feature (4012; `Feature::for_presence(Watch)` = terminal, `PAGE_FEATURES` gates the page, `shell_id` is only listed with it); unknown = **4015** `shell_gone`, not allowed = 4004, 4008 step-up). The shell id is the detach one (`Shells::watch_target` / `by_presence`; each slot carries an `mpsc::Sender<terminal_watch::Cmd>` the shell's loops — attached and kept — `select!` on, so a detached shell can be watched too). Join is answered inside the shell task (subscribe to the shell's `broadcast::Sender<Frame>` + `LineTracker::screen_formatted()` at one instant): binary `{type:"watch", shell, you, user, tunnel, account, lan_host, size, detached, can_force, recorded, watchers, reset}`, one text frame = the vt100 redraw, then live output (text) and binary `resize` / `watchers` / `detached` / `command` (can_decide forced false); a lagging watcher rejoins (`reset: true`); the shell ending = 4015 `ended`, 4009 / 4010 as usual. Watchers are presence kind `watch` (`Entry.watching {shell, user_id, username}`); `GET /api/sessions` adds `shell_id` (managers, not yours), `watched_by`, `watching`. The watched user is told: a grey `[Telepy] <name> is watching this session.` line (`Shell::announce`: notice + `redraw_cursor_row` so the prompt and half-typed text reappear; skipped in full-screen apps; goes into the backlog, the recording and to watchers), a `watchers` binary frame (re-sent on reattach), `TERMINAL-WATCHED {tunnel_id, tunnel_name, shell_id, by, watching}` and the personal webhook `session.watched` (audience = the watched user). **Control:** watcher `{type:"control", want}` asks / gives back / withdraws, `{type:"control", force:true}` takes it (tunnel owner / ADMIN only — superusers not on the tunnel only ask); the watched user answers `{action:"watch_answer", watcher, allow}` / `{action:"watch_revoke"}` on `/ws/terminal/`; with control the watcher's `pty_input` goes through the same `Shell::input` and **command rules attribute the line to the typist** (`Shell::controller` → `line_requester`). Gateway events `terminal_watch` / `terminal_watch_end` (with duration) / `terminal_control_granted` / `terminal_control_revoked`; the device sees one SSH login. MCP agent shells (`ai/shell.rs`) can't be watched (not in `state.shells`). Frontend: `/tunnels/sessions/watch?shell=<id>` (`hooks/useTerminalWatch.ts`: xterm at the session's size, scaled to fit like `CastPlayer`, keys sent only with control; ask / withdraw / give back / take control with a confirm), the Live sessions row's Watch button + "Watched by" chip + `watch` kind, `components/watch/WatchersBar.tsx` (`WatchersChip` in `TerminalHeader` and the LAN terminal overlay, `WatchRequestBanner` Allow / Deny / shared-control bar next to the command banner), toast in `SessionEndedNotice`, `components/watch/WatchFlow.tsx` + `WatchInfoDialog` (their browser ─ Telepy ─ device with your browser branching straight down from Telepy; states from the pure `lib/terminalWatch.ts` `watchPhase` / `watchSpots`, tested) behind the watch page's and the Live sessions page's info buttons; copy under `watch.*`.
