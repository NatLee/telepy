---
paths:
  - "src/backend-api/src/ws/terminal.rs"
  - "src/backend-api/src/ssh/terminal.rs"
  - "src/backend-api/src/shell_history.rs"
  - "src/backend-api/src/terminal_detach.rs"
  - "src/backend-api/src/api/shell_history.rs"
  - "src/backend-api/src/api/terminal_*.rs"
  - "src/backend-api/src/api/snippets.rs"
  - "src/backend-api/src/db/shell_history.rs"
  - "src/backend-api/src/db/terminal_*.rs"
  - "src/backend-api/src/db/snippets.rs"
  - "src/backend-api/tests/terminal_e2e.rs"
  - "src/backend-api/tests/shell_history.rs"
  - "src/backend-api/tests/snippets.rs"
  - "src/frontend/src/lib/terminal*.ts"
  - "src/frontend/src/lib/ligatures*.ts"
  - "src/frontend/src/lib/xterm*.ts"
  - "src/frontend/src/lib/flow*.ts"
  - "src/frontend/src/lib/openTiles*.ts"
  - "src/frontend/src/lib/shellHistory*.ts"
  - "src/frontend/src/lib/shellHighlight*.ts"
  - "src/frontend/src/lib/snippets*.ts"
  - "src/frontend/src/hooks/useTerminal*.ts"
  - "src/frontend/src/hooks/useShellHistory.ts"
  - "src/frontend/src/hooks/useSnippets.ts"
  - "src/frontend/src/hooks/useKeyboard*.ts"
  - "src/frontend/src/lib/keyboardViewport*.ts"
  - "src/frontend/src/lib/stillPage*.ts"
  - "src/frontend/src/hooks/useStillPage.ts"
  - "src/frontend/src/components/tunnels/KeyboardReadout.tsx"
  - "src/frontend/src/app/tunnels/terminal/**"
  - "src/frontend/src/app/terminal-fonts.css"
  - "src/frontend/src/components/flow/**"
  - "src/frontend/src/components/toolbox/**"
  - "src/frontend/src/components/tunnels/Terminal*.tsx"
  - "src/frontend/src/components/tunnels/ShellHistory*.tsx"
  - "src/frontend/src/components/tunnels/ShellTabBar.tsx"
  - "src/frontend/src/components/tunnels/SchemeEditorDialog.tsx"
  - "src/frontend/src/components/tunnels/AppearanceLayers.tsx"
  - "src/frontend/src/components/tunnels/*Keyboard.tsx"
  - "src/frontend/src/components/tunnels/AccessoryBar.tsx"
---

# Web terminal — page, PTY sessions, shell history, appearance, toolbox

Covers: Terminal page + path pickers, terminal, shell history, terminal appearance, toolbox.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `terminal-history.md` | Shell history |
| `terminal-appearance.md` | Terminal appearance |
| `terminal-toolbox.md` | Toolbox: command snippets |
| `terminal-keyboard.md` | Phone keyboard |

- **Terminal page + path pickers (`app/tunnels/terminal/page.tsx`, `components/tunnels/TerminalConnectPanel.tsx`, `hooks/useTerminalConnect.ts`, `components/flow/PathFlow.tsx` + `ConnectNodes.tsx`, `components/desktop/DesktopPathPicker.tsx`, `lib/flow.ts` + `lib/terminalFlow.ts` (pure, tested), `components/tunnels/TerminalFlow.tsx` + `TerminalInfoDialog.tsx`):** `/tunnels/terminal` without `serverId` (sidebar "Terminal", `nav.terminal`) is a **connect picker**: the path diagram *is* the form — your browser ─ Telepy ─ device (device + account selects inside the node, live online / offline + tunnel RTT) ─ shell (the device itself or a LAN host from the topology, plus the login) — and "Open terminal" navigates to the same page with `serverId` (+ `lanHost` / `lanUser`); selection in `?tunnel=&lanHost=`, last device in localStorage `telepy.terminalPick`. The remote desktop page's form starts with the same picker (`DesktopPathPicker`: target select, protocol, port in the last node) and keeps quality / clipboard / login below. `components/flow/PathFlow.tsx` holds the diagram blocks (`FlowPath`, `FlowNode` with an optional `control` slot, `FlowLink`, `FlowSteps`, `FlowNow`; straight lines, `@3xl` row / column) used by the pickers and both info diagrams (`DesktopFlow`, `TerminalFlow`); generic copy is `flow.*`. The terminal page's header has an info button (`TerminalInfoDialog`: the active tab's phase from `ShellTab.status` + `closeCode` through `lib/terminalFlow.terminalPhase` / `closeFailure` — 4005 = tunnel, 4019 = device (did not answer the session open; `terminal.notAnsweringXterm`), LAN 4023 = reach (the device could not reach the LAN host), 4006 / device-4003 = device, LAN 4003 = target, LAN 4004 = reach, 1000 / 1005 = the shell ended, both round trips on the links) and "Another device" (back to the picker). The list's open buttons are Terminal / Files / Browser / **Desktop** (`/tunnels/desktop?tunnel=`), tiles four across only when the longest label fits on one line in a quarter of the row (measured in `TunnelOpenButtons` `useTilesAcross` with the pure, tested `lib/openTiles.tilesFitAcross`; labels never wrap), else 2×2 — the old fixed 19rem threshold broke Japanese 「デスクトップ」 per character.
- **A shell opens only when someone asks for one (`lib/tunnelUrls.opensShellOnArrival`, tested; `useTerminalPage` `shellAsked` / `idle`; the owner, 2026-12-26):** the list's Terminal button (no `mainView`) and `toolbox=1` connect at once; `mainView=files` / `browser` open none. The terminal view then shows a start card, and "+" starts one too. Shells this browser tab kept (sessionStorage) also wait for that press and are resumed by it: arriving must not log in to the device, or ask to confirm it's you, for a terminal nobody looked at; their grace keeps running. Production events before this: 63 of 74 browser opens had a shell opened on the same tunnel within two minutes. The view out of sight (`mainView`; under the files filling the window the whole page) is `inert`: a shell focuses itself when it opens and must not take the keyboard from what is on screen.
- **Terminal:** one PTY session channel per tab on the pooled connection (`ssh::terminal::PtySession`: pty-req `xterm` → shell, `window_change` on resize); tabs, the file manager and SFTP of the same (tunnel, OS account) share one SSH login, closing a tab closes only its channel, an offline device is refused with 4005 at once (the file manager too — no exec fallback for a device that isn't there). The terminal page mounts `FileManagerPanel` only while it is visible (desktop side panel open / phone files view): a mounted panel is a reconnecting `/ws/filemanager/` socket and counts as "Files" presence; `useFileManager` remembers the last directory per (tunnel, account) so reopening returns there. Only the LAN-host hop still spawns OpenSSH in a PTY (`openpty`; teardown = SIGTERM → SIGKILL of the direct child). Gate tests: `tests/terminal_e2e.rs`, `tests/socks_e2e.rs`. **Detach / reattach (`terminal_detach.rs` = pure `effective` + `Backlog` + the `Shells` registry in `state.shells`; `ws/terminal.rs` `Shell` / `attached` / `keep` / `finish`; tests in `tests/terminal_e2e.rs` on the echo-shell lab):** a shell outlives its socket. After auth the server sends a binary `{type:"shell", id, resumed, offset, reset, detach:{secs, by}, size}`; a socket that drops **without** `{action:"end"}` (network, reload, navigating away) leaves the shell running for the grace = the narrowest of the user setting `terminal_detach_secs` (0 / 60 / 300 / 900 / 1800 / 3600; **0 = end at once, the default**), the site ceiling `terminal_detach_max_secs` (default 1800, 0 = off) and the tunnel's `terminal_detach_policy` (`user` | `never`, owner / ADMIN `PUT /api/reverse/server/{id}/terminal-detach {policy, reauth?}`, relaxing to `user` needs `reauth`; `terminal_detach_setting` event), read again at drop time. While detached: PTY keeps being read (recording, command-rule screen model and pending approvals continue; outcomes are stashed and sent on reattach), the last 256 KiB of output stay in `Backlog` (chunks = text frames, offsets in UTF-16 units like JS string lengths), presence carries `detached: {since, ends_at}` (Live sessions page shows "Detached · ends …", ending it there ends the shell), ≤ 10 detached per user (oldest ended). Reattach = auth frame `resume: <id>` (+ `offset` the browser has seen): same user, tunnel, account and LAN host only (else 4004), unknown / expired = **4015** `shell_gone`; the holder (attached socket or keeper) hands the shell over through a oneshot, an attached old socket gets **4016**; replay = everything after `offset`, or `reset: true` + the whole buffer (from the first newline after a trimmed start) when the offset is unknown or gone. Explicit ends never keep: `{action:"end"}` (closing a tab, switching account, a fresh shell), 4009 from the live sessions page, 4010 sign-out, the shell exiting; on expiry the `terminal_close` event says "ended after N s detached". **Losing access ends shells, attached or detached** (test `tests/terminal_e2e.rs` `losing_access_…` / `turning_…_off_…` / `a_never_policy_…` / `signing_out_…`): the access recheck (see **Access loss** in `sessions-access-loss.md`; for shells the pure `access_recheck::lost()` checks account disabled → feature → no VIEW → account off the allow-list → detached while the tunnel policy / site now says 0; the user's own later 0 keeps what is kept) ends them via `Presence::end_because(id, ENDED_BY, why)` — the live-session path, so the shell's own `finish` closes PTY / OpenSSH child, recording, pending approval and presence and `terminal_close` reads "ended by … [while detached]: <why>"; attached sockets get 4009 with reason `Telepy (access changed)`, the user `SESSION-ENDED {reason: access_removed|login_removed|account_disabled|detach_off, detached}`. Frontend: pure `lib/terminalDetach.ts` (tested: policy mirror, shell frame, `canResume` = drop codes 1001/1006/1011–1014 within the grace, sessionStorage list per `shellStoreKey(tunnel, account[, lanHost, lanUser])`, timeline states), `hooks/useTerminalDetach.ts` (store + localStorage `telepy.terminalDetach`), `lib/terminalShellSocket.ts` `endKeptShell` (ends a kept shell when the tab has no open socket); `useTerminalPage` and `LanTerminal` (dock list in sessionStorage `telepy.lanDock`, `lanShellEnders` for explicit closes) resume in place with a `ReconnectBanner` ("Reconnecting… (shell kept for N)", "Why?", "Retry now"), reload re-attaches the stored shells (offset unknown → redraw), 4015 opens a fresh shell with a notice; `components/tunnels/DetachTimeline.tsx` (`DetachInfoDialog`: connected ─ drop ─ kept N ─ reattach | time's up, plus which layer decides) behind the Preferences → Terminal info button (`TerminalDetachPref`) and the banner's "Why?" (`ReconnectWhy`, page-level); `TerminalDetachSetting` in the tunnel page; copy under `detach.*`.
