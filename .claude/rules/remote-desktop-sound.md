---
paths:
  - "src/frontend/src/lib/soundTap*.ts"
  - "src/backend-api/src/api/desktop.rs"
  - "src/backend-api/src/desktop/mod.rs"
  - "src/backend-api/src/desktop/stats.rs"
  - "src/backend-api/src/ws/desktop.rs"
  - "src/backend-api/tests/desktop_api.rs"
  - "src/frontend/src/app/tunnels/desktop/page.tsx"
  - "src/frontend/src/components/desktop/DesktopViewer.tsx"
  - "src/frontend/src/components/desktop/SoundButton.tsx"
  - "src/frontend/src/lib/desktop.test.ts"
  - "src/frontend/src/lib/desktop.ts"
  - "src/frontend/src/lib/desktopSound.test.ts"
  - "src/frontend/src/lib/desktopSound.ts"
  - "src/backend-api/src/desktop/guac.rs"
  - "src/frontend/src/components/desktop/RustDeskViewer.tsx"
  - "src/frontend/src/components/desktop/DesktopStats.tsx"
  - "src/frontend/src/hooks/useDesktopPage.ts"
  - "src/frontend/src/lib/desktopStats.ts"
  - "src/frontend/src/lib/desktopStats.test.ts"
---

# Sound

A part of `remote-desktop.md`, which loads with every file of its area and lists the other parts.

- **Sound (RDP only):** start takes `audio` (bool, default false; VNC always false — guacd's VNC audio needs PulseAudio) and answers it; on = the handshake's `audio` instruction offers `audio/L8` + `audio/L16` (`desktop::AUDIO_MIMETYPES`, what guacamole-common-js's RawAudioPlayer plays), off = `disable-audio=true` so guacd never loads rdpsnd; guacd → browser is passed through untouched (`audio` / `blob` / `end`), the browser's `ack` is allowed and a browser `audio` (a microphone) is dropped; `desktop_open` says `(RDP, sound)`. The form's Sound switch (RDP + RustDesk, hidden for VNC; `desktop_display.audio`, off by default), the toolbar's sound button (`DesktopViewer` wraps the default player, drops blobs while muted and measures each blob's peak). **Sound diagnostics + autoplay (`lib/desktopSound.ts` pure + tested, `lib/soundTap.ts`, `components/desktop/SoundButton.tsx`):** browsers only let an AudioContext created / resumed inside a user gesture play (Safari strictly; it creates contexts `suspended`), but guacd's player and the RustDesk core create theirs in a WebSocket message — so `primeAudio()` creates + resumes one shared context synchronously in the Connect click (before any await) and in the sound-on click; guacd gets it as `Guacamole.AudioContextFactory.singleton`, the RustDesk core via `installRustDeskTap` (wraps `window.AudioContext` / `AudioDecoder` while the viewer is mounted: the core's `new AudioContext()` returns the shared one, decoded blocks are measured, restored on unmount). Viewers report a `SoundSnapshot` (channel opened, data within 2 s, audible, context state) via `onSound`; `soundReport` classifies off / unsupported / muted / waiting / blocked (data arrives, context not running → a "Click to enable sound" button that resumes it) / playing / quiet (channel open, silent) / none (no channel after 10 s; reason per path: RDP server without audio redirection — Windows policy, xrdp without pulseaudio-module-xrdp; RustDesk on Linux without a signed-in session's sound server; Intel-Mac RustDesk). The streams diagram's sound line follows it (`waiting` / `problem` states). The relay counts bytes on guacd's audio streams (`desktop/stats.rs`: `audio` in `telepy-stats`, null until a stream opened; "Sound data" in the stats popover; `desktop_close` says `sound N` or `no sound channel from the RDP server`). Verified with real sound (440 Hz through xrdp + pulseaudio-module-xrdp, and a Linux RustDesk) in Chromium and WebKit. Tests `desktop_rdp_sound_is_offered_and_relayed`, `desktopSound.test.ts`.
