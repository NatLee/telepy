---
paths:
  - "src/backend-api/src/remote_browser/**"
  - "src/backend-api/src/api/remote_browser.rs"
  - "docker/kasm-browser/**"
  - "src/backend-api/src/lan/device_self.rs"
  - "src/backend-api/src/ws/remote_browser.rs"
  - "src/frontend/src/components/tunnels/RemoteBrowserPanel.tsx"
  - "src/frontend/src/lib/browserView*.ts"
  - "src/frontend/src/components/tunnels/DevicePorts.tsx"
  - "src/frontend/src/components/tunnels/BrowserStartPath.tsx"
  - "src/frontend/src/lib/browserStart*.ts"
  - "src/frontend/src/lib/pageZoom*.ts"
  - "src/frontend/src/hooks/useVisualZoom.ts"
  - "src/frontend/src/components/tunnels/ZoomOverlay.tsx"
  - "src/frontend/src/lib/keyboardSteady*.ts"
  - "src/frontend/src/hooks/useKeyboardSteady.ts"
  - "src/frontend/src/lib/touchpad*.ts"
  - "src/frontend/src/hooks/useTouchpad.ts"
  - "src/frontend/src/hooks/useDevicePorts.ts"
  - "src/frontend/src/lib/devicePorts*.ts"
  - "docs/remote-browser*.md"
---

# Remote browser panel

Covers: Remote browser panel, the device's own ports.

Design and internals are in `docs/remote-browser.md`; scripted browsers (MCP `browser_*`, `/api/browser/sessions*`) are in `mcp.md` and `api-tokens.md`; LAN web pages and the dock's browser tab are in `lan.md` and `network-page.md`.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `remote-browser-isolation.md` | Session isolation in the browser container |
| `remote-browser-ports.md` | The device's own ports |
| `remote-browser-size.md` | Size, full screen, resolution follows the window |

- **"The tunnel changed" is said as such (#764; `remote_browser::start_observed`, `lib/browserStart.ts` `browserLine`, tested):** a `Superseded` while starting stops the attempts and answers `device_changed` with the progress reason `changed` (`browser.deviceChanged`, `browser.step.proxyChanged`), not `device_offline` with a count of attempts that never ran; the AI browser passes the same message on.
- **A link never starts a remote browser by itself (`lib/browserStartIntent.ts`, tested; `app/tunnels/terminal/page.tsx`, `RemoteBrowserPanel` `autoStart` / the "asked" card):** the terminal page accepts `?mainView=browser&browserUrl=…` so the network page's "browser page ↗" can open a LAN host's web page in one click. Anyone can write that address, though: a link sent by someone else used to start a session without asking and load **their** page through the victim's device (tunnel ids are small integers; the page then sits inside the device's network, where it can reach LAN admin pages). Now the page starts by itself only when Telepy's own button asked for it: the two buttons (`HostPorts` `WebOpenPair`, the dock's "open as a page") call `rememberBrowserStart(tunnelId, url)` on click / middle-click, which leaves a one-time entry in this origin's localStorage (tunnel, exact address, time; 60 s; at most 8), and the terminal page calls `takeBrowserStart` once at mount. No other site can write that storage, so an outside link, a bookmark, a reload or "copy link address" finds no entry — the panel then shows the address in a card ("Open this page in the proxy browser?" with **Open it** / **Not now**) and nothing starts until the person agrees. A new in-app entry point that should open in one click must call `rememberBrowserStart` too; never add a query parameter that means "skip the question".
- **A session belongs to whoever started it (`remote_browser::Session.user_id`, `RemoteBrowser::get_own`; test `tests/remote_browser_api.rs`):** the session id is not a pass. `stop` / `ping` / `open` and the `/ws/remote-browser/{sid}/` relay answer "Session not found" (404 / close 4404) to anyone else, an ADMIN sharee of the same tunnel included; agent browsers pass the principal's user id. Admins end other people's sessions from the live sessions list, not through these routes.
- **The per-session SOCKS proxy only serves the browser container (`ssh/socks.rs` `listen_for` / `Listen` / `source_allowed`; tests in `socks.rs` + `socks_proxy_only_serves_the_browser_container` in `tests/socks_e2e.rs`):** Chromium's SOCKS has no credentials, so the listener is narrowed instead. `listen_for(KASM_BROWSER_HOST)` resolves the container's addresses (= the only sources accepted; anything else is closed unread, logged at debug) and binds to the local address the system routes to it with (a UDP `connect` + `local_addr`, no packet sent) — not `0.0.0.0`, so the guacd network and other interfaces never see the port; 127.0.0.1 on a developer machine. A name that does not resolve fails the start (no fallback to accept-all). The proxy URL handed to the session manager is that very address (`HOSTNAME` is no longer used for it). `ping` asks `SocksProxy::alive()` instead of dialing the port. **Residue:** every session's Chromium shares one container and one source address, so the filter keeps out the other containers (frontend, Traefik, guacd) but not a compromised session probing another session's port; only a container per session would, and that was decided against.
- **Clipboard direction (`remote_browser::clipboard_for` → `start_observed` → `kasm::create_session` → `session_manager.py` `clipboard_flags`; tests `remote_browser_api.rs` `the_clipboard_follows_the_site_limit_and_the_persons_choice`, `test_session_manager.py` `ClipboardTest`):** the remote browser has no setting of its own; it uses `desktop::Clipboard::effective(site desktop_clipboard, None, the person's desktop_clipboard)`, the same rule as remote desktops (the narrower wins; an unreadable value = off). The value goes to the session manager as `clipboard` and comes back in the start response. **The display server enforces it**: `to_remote` adds `-SendCutText 0` to Xkasmvnc (nothing copied in the remote browser leaves), `off` adds `-AcceptCutText 0` as well; a missing value (an older backend) = both, an unknown one = off. The panel only mirrors it (`rfb.clipboardUp` / `clipboardDown` / `clipboardSeamless`) so the tab doesn't ask for clipboard permission it can't use. Both ways in share one function, `remote_browser::clipboard_for(db, user_id)`: the web panel and the browsers MCP agents open (`ai/browser.rs`). Read the running server's values with `kasmvncconfig -display :N -get SendCutText`. Before this a remote browser was always both ways whatever the site limit said.
