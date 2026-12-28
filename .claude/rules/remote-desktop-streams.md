---
paths:
  - "src/backend-api/src/api/desktop.rs"
  - "src/backend-api/src/desktop/display.rs"
  - "src/backend-api/src/desktop/mod.rs"
  - "src/backend-api/src/ws/desktop.rs"
  - "src/backend-api/tests/desktop_api.rs"
  - "src/frontend/src/app/tunnels/desktop/page.tsx"
  - "src/frontend/src/components/desktop/DesktopStreams.tsx"
  - "src/frontend/src/components/desktop/DesktopViewer.tsx"
  - "src/frontend/src/components/desktop/DesktopSettingsPanel.tsx"
  - "src/frontend/src/components/desktop/DesktopToolbar.tsx"
  - "src/frontend/src/components/desktop/DisplaySettings.tsx"
  - "src/frontend/src/hooks/useDesktopDisplay.ts"
  - "src/frontend/src/hooks/useDesktopPage.ts"
  - "src/frontend/src/hooks/useDesktopZoom.ts"
  - "src/frontend/src/lib/desktop.test.ts"
  - "src/frontend/src/lib/desktop.ts"
  - "src/frontend/src/lib/desktopDisplay.test.ts"
  - "src/frontend/src/lib/desktopDisplay.ts"
  - "src/frontend/src/lib/desktopDisplayStore.ts"
  - "src/frontend/src/lib/desktopStreams.test.ts"
  - "src/frontend/src/lib/desktopStreams.ts"
  - "src/frontend/src/lib/desktopZoom.test.ts"
  - "src/frontend/src/lib/desktopZoom.ts"
  - "src/frontend/src/components/desktop/DesktopFlow.tsx"
---

# Streams diagram

A part of `remote-desktop.md`, which loads with every file of its area and lists the other parts.

- **Streams diagram (`lib/desktopStreams.ts` pure + tested, `components/desktop/DesktopStreams.tsx`):** under the info dialog's path, picture / input / clipboard / sound / files as parallel straight lines with direction arrows and a state each — on / oneWay / off (incl. muted) / blocked (site ceiling) / unsupported (not on this way) — plus why; `ROWS` gained sound and files. Close codes 4009 / 4010 have their own copy (`desktop.err.signedOut`). **Quality preset** `quality` on start (`auto` | `speed` = 16-bit, more VNC compression, no font smoothing | `sharp` = 24-bit, lossless), `desktop_display.quality`. **Display (`lib/desktopDisplay.ts` + `lib/desktopZoom.ts` pure + tested, `hooks/useDesktopDisplay.ts`, `hooks/useDesktopZoom.ts`, `components/desktop/DesktopSettingsPanel.tsx` (the toolbar's Settings) / `DisplaySettings.tsx` (Preferences → Remote desktop → Display); test `desktop_resolution_follows_the_window_within_the_site_limit`):** the user setting `desktop_display` (`user_management_usersettings`, `/api/user/settings` + the profile; one JSON object `{scale, percent, resolution, width, height, hidpi, vnc_resize, quality, audio}` checked by the pure `desktop::display::parse` — unknown fields / bad values = field error, percent clamped 25–400; empty = never chosen → null; mirrored by `lib/desktopDisplay.ts` `toServer` / `fromServer`; localStorage `telepy.desktopDisplay` is only the first-paint cache in `lib/desktopDisplayStore.ts`, and `UserSettingsSync` applies the account's value at sign-in or uploads this browser's (incl. the old `telepy.desktopQuality` / `telepy.desktopAudio` keys) while the account has none; test in `user_keys_settings_and_admin_users`) shared by Preferences, the connect form's Display field and the toolbar's Settings panel: scaling `fit` (fills the frame, small pictures grow; default) / `shrink` (never above 1:1, the old behaviour) / `actual` (1:1) / `custom` %, as sticky modes over an absolute scale (`Bounds {fit, unit}`, unit = 1 / devicePixelRatio with HiDPI); the menu has − / % / +, fit / shrink / 1:1, the resolution chain, HiDPI, Full screen, "Fill the browser window" and a link to Preferences (see **Full screen** in `remote-view.md`); mouse users pan a larger picture by moving to its edge (`edgePan`). RDP resolution = match the window (start `resize: true`, default; `resize-method display-update`, the viewer sends `size` 400 ms after the frame settles and at once when the resolution / HiDPI choice changes) or a fixed size (`resize: false`: no resize-method, the relay drops `size`); HiDPI is its own switch (default off: xrdp / most VNC ignore `dpi`, so text gets tiny). VNC: `resize` defaults to false → `disable-display-resize` (guacd 1.6 otherwise sends SetDesktopSize, at connect too); on = virtual desktops (TigerVNC Xvnc, KasmVNC) follow the window, real screens keep theirs. RustDesk: scaled in the browser only (the vendored core's `change_resolution` is unimplemented). `desktop::clamp_size` scales the handshake size and every browser `size` (`ws::desktop::browser_size`) down to `desktop_max_resolution` on the longer side keeping the shape; start answers `resize` + `max_resolution`; `desktop_open` notes `fixed size` / `resizes with the window` when not the protocol default. The frame is `100dvh − 8.5rem` and the card scrolls under the sticky header on connect.
