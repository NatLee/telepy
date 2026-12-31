---
paths:
  - "src/backend-api/src/ws/**"
  - "src/frontend/src/lib/websocket.ts"
  - "src/frontend/src/lib/wsCommon.ts"
  - "src/frontend/src/lib/reconnectingSocket.ts"
  - "src/frontend/src/lib/reconnect.ts"
  - "src/frontend/src/lib/noticesMissed.test.ts"
  - "src/frontend/src/lib/onlinePorts.ts"
  - "src/frontend/src/hooks/useOnlinePorts.ts"
  - "src/frontend/src/types/notification.ts"
  - "src/backend-api/src/monitor/**"
  - "src/frontend/src/lib/terminalShellSocket.ts"
  - "src/backend-api/src/config.rs"
  - "src/backend-api/tests/common/lab.rs"
  - "src/backend-api/tests/ws_api.rs"
  - "src/backend-api/tests/presence.rs"
  - "src/backend-api/tests/web_sessions.rs"
  - "src/frontend/src/hooks/useTerminalPage.ts"
  - "src/frontend/src/hooks/useTerminalWatch.ts"
  - "src/frontend/src/hooks/useFileManager.ts"
  - "src/frontend/src/components/network/LanTerminal.tsx"
  - "src/frontend/src/components/tunnels/RemoteBrowserPanel.tsx"
  - "src/backend-api/tests/terminal_e2e.rs"
  - "src/backend-api/tests/mfa_api.rs"
  - "src/backend-api/tests/proxy_api.rs"
---

# WebSockets — sign-in, close codes, liveness

Covers: First-frame sign-in, close codes, pings and liveness of the browser's sockets; missed notices and who is online.

Each socket's own messages are in its feature's notes (`terminal.md`, `files.md`, `remote-browser.md`, `remote-desktop.md`, `proxy.md`); this is what the browser's sockets have in common. Not every socket signs in with a first frame: the remote desktop and RustDesk sockets take a ticket in the query (RustDesk's is accepted once per role), `/ws/gateway/` carries SSH (the sign-in is SSH's), and `/ws/proxy/` signs in before the upgrade.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `websocket-long-requests.md` | Requests that take long: finished on the server, and saying how far they are |

- **WebSocket:** first frame `{type:"auth", token, …}` within 10 s; close codes 4000/4001 (auth), 4002/4003/4004/4005/4006 (terminal/file manager), 4010 (LAN terminal: the chosen saved login is missing / undecryptable), 4007 (2FA enrolment required), 4008 (step-up required), 4009 (ended from the live sessions page; reason = who), 4015 / 4016 (terminal: the shell to resume is gone / was resumed in another window), 4019 (terminal / file manager: the device is connected but did not answer the session open in time — not offline, retryable; `backend-device-ssh.md`), 4023 (LAN terminal: the device could not reach the LAN host — name, refusal, connect; not offline), 4010 (this browser's sign-in was revoked; reason = user / admin / logout / reuse), 4012 (the feature is turned off for this person — terminal / LAN terminal / file manager / remote browser; reason = feature id), 4403/4404/4011/4013 (remote browser), 4404/4403/4011/4013/4014/4024/4400 and 4020/4021/4022 for the VNC sign-in Telepy runs for guacd (remote desktop — no auth frame there: a one-time `?ticket=` and the `guacamole` subprotocol; the code is repeated as the close reason because guacamole-common-js only reads the reason), 4007 (the admin requires two-step sign-in and the account has not enrolled; every socket except `/ws/notifications/` — the desktop socket needs a ticket from the REST start, which is refused already). Terminal pong is a **binary** frame (so are the terminal's command-rule notices, see Command rules); the other sockets answer `{"type":"pong"}`. **Liveness:** the terminal, file-manager and remote-browser sockets read through `ws::Heartbeat` — a WebSocket Ping every `WS_PING_INTERVAL_SECS` (20; browsers answer on their own, background tabs too), and no frame within `WS_PEER_TIMEOUT_SECS` (40) of a ping ends the session; every send goes through `ws::send` (30 s timeout). Without it a client that vanished without a close frame (laptop asleep, network switch, dropped proxy) kept its session and its presence forever. **A socket's loop never waits for the device:** the browser takes a socket for dead 10 s after a ping (one every 25 s) that got no answer (a minute while it waits for an answer it asked for, `pongWithin`), so what takes long runs in a task and its answer comes back over a channel (`Asking` in `ws/filemanager.rs`). Test helpers that read a socket must skip `Ping`/`Pong` frames.
- **Missed notices (2026-12-31):** what a page keeps current from `/ws/notifications/` is wrong for ever once a notice is missed, so every stretch without them ends in one more read. `NOTICES-MISSED` is that moment: `lib/websocket.ts` calls the entry of every `useNotificationHandlers` that was there during a gap (the connection dropped, or the page opened before it was up; `lib/reconnect.ts`), and the server sends it when it had to drop notices (`RecvError::Lagged`: 256 waiting for one slow socket) — once, after the last of those it had kept (`Owed`: more of them coming meanwhile don't put it off), because what is read then has to be newer than all of them. A bare `onNotification()` gets no such call (only `lib/longFetch.ts`, which waits for one answer and has a time limit). The gap ends at the server's `{type:"ready"}`, sent once the socket is subscribed: a read started after it misses nothing, one started at the open could. **Every file that uses `useNotificationHandlers` handles `NOTICES_MISSED`, with the same silent read its other notices call, or says in `lib/noticesMissed.test.ts` why it need not.** No page watches the connection itself. That read comes at any moment, while somebody types or right after a newer answer: **Whatever else a page or dialog reads** in `frontend.md` is what keeps it harmless (found by reading: a denial's reason gone with its card, one tunnel's SSH config in another's dialog, a terminal page that reloaded the page after it).
- **Who is online, on a page (2026-12-31):** only `hooks/useOnlinePorts.ts` keeps it (rule and table test in `lib/onlinePorts.ts`): questions and notices are numbered, an answer replaces what was heard before it was asked and loses to what was heard after, and it asks `status/ports` again by itself on `NOTICES_MISSED`. A page that draws its devices from a list with `online` in it puts `withOnline` over the list instead of a second state; what a dialog read together with the device's state (`useDeviceInstall`, the delete check) is read again when it differs from what the page knows. **The other half is the server's:** a page reads the ports as they are at that moment, while a notice waits until a change has lasted (`FLAP_THRESHOLD`), so a page opened during a drop too short to be told used to say "offline" until the next change. `StatusState::take_moved` keeps the ports that moved, and `monitor/ports.rs` `back_as_before` finds those that are back without a notice: everybody who sees one gets the whole list. Tests: `tests/ws_api.rs`; checked in a browser with a device taken away while the notices were cut, on the list, the tunnel, terminal, desktop, network and Commands pages.
