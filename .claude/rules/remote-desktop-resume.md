---
paths:
  - "src/frontend/src/lib/desktopResume*.ts"
  - "src/frontend/src/hooks/useWakeLock.ts"
  - "src/frontend/src/hooks/usePageVisible.ts"
  - "src/frontend/src/hooks/useDesktopPage.ts"
  - "src/frontend/src/components/desktop/DesktopConnectForm.tsx"
  - "src/frontend/src/app/tunnels/desktop/page.tsx"
  - "src/backend-api/src/ws/desktop.rs"
  - "src/backend-api/src/ws/rustdesk.rs"
---

# Remote desktop: the browser loses its connection

Covers: Keeping the screen on, connecting again, who ended a session.

- **Why it exists (2026-12-28):** "the Mac's VNC drops by itself" was an iPhone: iOS closes a page's sockets, without a word to the page or to us, when the phone locks or another app comes up. The page then blamed the desktop's port, and the log said `user` as for a real Disconnect. **guacd's `Error handling message from VNC server` right after our close is the end of our own teardown, not its cause**: compare the times. Never seen on a real phone, only with the browser's TCP connection cut; the logs can't tell a lock from an app switch.
- **Screen on (`useWakeLock`)** from the tap on Connect until the session is over, and while the page is visible. Safari grants the first one only right after a tap (by the time the picture is up that may be over) and drops it when the page is hidden: a refusal waits for the next tap or key instead of giving up.
- **Connecting again (`lib/desktopResume.ts`, pure + tested; the effect in `useDesktopPage`)** takes up **the connection that was lost, never what the form says by now**: `originOf` (protocol, target, account, port, saved login) is taken when Connect is pressed and must equal the form's own. Without that a port edited while connecting was connected to, and a half-typed password was sent. No saved login = no origin: a typed password is not saved, and none is guessed. Only for `DesktopFailure.lost` (the socket closed with no word from us after the picture was up), only while visible, and until 15 min after the last statistics (they arrive every second; a frozen page hears of the close only when it wakes).
- **Every await in `connect` checks `attempt`:** a disconnect, a leave or another connect meanwhile makes the answer out of date, and the ticket it brought is stopped.
- **A lost session is ended before the next start (`endLost`, forgotten only on a 2xx or 404)**: the site has few slots (4 by default), and an unused ticket holds one for 60 s, a connection dead without a FIN until the relay notices. Without it three failed tries beside one open session filled a site: `desktop_busy` for everyone (measured). On the relay's side a stop cuts a stuck send short (`ws::send_until_stop`) the desktop's side ends (some VNC servers take one viewer) and the slot goes back **before** the close frame, which a sleeping phone can hold up.
- **A close reason must start with the code on `/ws/desktop`** (`4009 <who>`, `4010 <why>`): guacamole-common-js shows the page `parseInt(reason)`, not the code. A reason without a number counts as a lost connection (proxies send "Service Restart"), so a bare name would make an administrator's Disconnect undo itself. **Left as it is:** a phone asleep at that moment never gets the close frame and connects again on waking, as its owner could by pressing Connect; where access was taken away, start refuses. The RustDesk core reports the code, but only when no `error` came first: `rustdeskSocketFailure` knows its other words for a dead socket.
- **Who ended it (`desktop_close`):** `user` = the Disconnect instruction (RustDesk: a Close frame, the core has nothing else), `the page closed it` = a Close frame, `the connection to the browser was lost` = neither; `stopped` just before the same person's next session = the page ended its own lost one. `last input … before the end` / `no input` tells someone watching from someone working.
- **Tests:** `desktop_close_tells_a_lost_browser_from_a_disconnect` and `a_sleeping_browser_gives_its_slot_back_when_stopped` (`tests/desktop_api.rs`); in the browser `~/Library/Caches/telepy-workspace/pw/resume.mjs` and `resume-rdp.mjs` (a proxy per scenario, WebSockets cut). RustDesk was not run.
