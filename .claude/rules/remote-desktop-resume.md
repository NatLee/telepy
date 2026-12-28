---
paths:
  - "src/frontend/src/lib/desktopResume*.ts"
  - "src/frontend/src/hooks/useWakeLock.ts"
  - "src/frontend/src/hooks/usePageVisible.ts"
  - "src/frontend/src/hooks/useDesktopPage.ts"
  - "src/frontend/src/components/desktop/DesktopConnectForm.tsx"
  - "src/backend-api/src/ws/desktop.rs"
  - "src/backend-api/src/ws/rustdesk.rs"
---

# Remote desktop: the browser loses its connection

Covers: Keeping the screen on, connecting again, who ended a session.

- **Why it exists (2026-12-28):** "the Mac's VNC drops by itself" was an iPhone: iOS closes a page's sockets, without a word to the page or to us, when the phone locks or another app comes up. The page then blamed the desktop's port, and the log said `user` as for a real Disconnect. **guacd's `Error handling message from VNC server` right after our close is the end of our own teardown, not its cause**: compare the times. Never seen on a real phone, only with the browser's TCP connection cut; the logs can't tell a lock from an app switch.
- **Screen on (`useWakeLock`)** while a session is live and the page visible. Safari grants it only right after a tap, and drops it when the page is hidden: a refusal waits for the next tap or key instead of giving up.
- **Connecting again (`lib/desktopResume.ts`, pure + tested; the effect in `useDesktopPage`)** only for a lost connection (`DesktopFailure.lost`: the socket closed with no code of ours after the picture was up), only with a saved login (a typed password is dropped once connected, on purpose), only for the desktop that was lost, and only while the page is visible. How long ago is measured from the last statistics, which arrive every second: a frozen page hears of the close only when it wakes.
- **A lost session is ended before the next start (`endLost`)**: the site has few slots (4 by default), and an unused ticket holds one for 60 s, a connection dead without a FIN until the relay notices. Without it three failed tries beside one open session filled a site: `desktop_busy` for everyone (measured).
- **Who ended it (`desktop_close`):** `user` = the Disconnect instruction (RustDesk: a Close frame, the core has nothing else), `the page closed it` = a Close frame, `the connection to the browser was lost` = neither; `stopped` just before the same person's next session = the page ended its own lost one. `last input … before the end` tells someone watching from someone working. Sends to the browser have a limit (`ws::send`): a sleeping phone neither reads nor closes, and stuck there the loop never saw a stop or the idle limit.
- **Tests:** `desktop_close_tells_a_lost_browser_from_a_disconnect` (`tests/desktop_api.rs`); in the browser `~/Library/Caches/telepy-workspace/pw/resume.mjs` (a proxy per scenario, WebSockets cut).
