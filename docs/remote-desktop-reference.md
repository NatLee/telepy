# Remote desktop: troubleshooting and reference

<p align="center"><b>English</b> | <a href="./remote-desktop-reference.zh-TW.md">繁體中文</a> | <a href="./remote-desktop-reference.ja.md">日本語</a></p>

What to do when a remote desktop won't connect or misbehaves, the site settings and guacd for administrators, and how it works underneath, with the API. Using the feature is covered on [Remote desktop](remote-desktop.md), [During a session](remote-desktop-using.md) and [RustDesk in the browser](remote-desktop-rustdesk.md).

## Troubleshooting

### Connect fails right away

Telepy opens the path to the desktop before any picture starts, so most problems show up the moment you click Connect:

| The page says | What to do |
|---|---|
| The device is offline | Its tunnel to Telepy isn't connected. Bring the device back. |
| The device refused Telepy's key for the account | Add Telepy's service key to that account's `authorized_keys`. |
| The device's SSH server does not allow port forwarding | Set `AllowTcpForwarding yes` in its `sshd_config` and restart sshd. |
| The device presented a different SSH host key | Review it on the tunnel's page (Keys & identity) before trusting it. |
| The device could not reach the address | Check that the RDP / VNC server runs and listens on that port. |
| All remote desktop slots are in use | The site's limit is reached. Try again in a moment. |
| Remote desktop is turned off on this server | An administrator switched it off. |
| Telepy's desktop engine (guacd) is not running | Ask an administrator to start it. |
| The desktop rejected the login | Check the user, password and domain. |
| … took the connection and closed it without answering like a Remote Desktop server | Nothing that speaks RDP is on that port. Start the RDP server (xrdp on Linux; on Windows, Settings → System → Remote Desktop — Windows Home has none). |
| … is an SSH server / a web server, not a Remote Desktop server | Wrong port: RDP is usually 3389. |
| The Remote Desktop server answered Telepy's check, but the connection broke during sign-in | It is an RDP server; check the account, the password, and that it allows the security it asks for (NLA, TLS). |

**Before guacd starts, Telepy checks the RDP port itself.** guacd answers "Server refused connection (wrong security type?)" whenever no RDP server answers properly — nothing on the port, a connection closed at once, another service — so the security type is rarely the problem. Telepy sends the first RDP message over the tunnel first and says which case it is, or notes the security the server asked for (NLA, TLS) in the Logs line.

**WSL devices:** a device that is WSL inside Windows connects to `127.0.0.1` inside WSL. Only an RDP server running in WSL answers there, or — with WSL's mirrored networking — Windows' own Remote Desktop if it is turned on. For the Windows desktop, add Windows by its LAN address as a LAN host and connect to that; for a desktop inside WSL, run xrdp there on another port, such as 3390. The page says so when it sees a WSL kernel in the device's facts.

### The picture or the text is too small

- Use **Fit to window** rather than **Shrink only**.
- If **HiDPI** is on and the remote is xrdp or VNC, turn it off: those servers don't enlarge their interface.
- A fixed RDP size is scaled into the frame; switch to **Match the window**.

### Chinese or Japanese doesn't arrive

Try **Keyboard → Type text…**. With RustDesk on Linux, check that RustDesk runs with a locale (`LANG`) set: in the C locale it refuses multibyte text, and its log says `Invalid multi-byte sequence encountered`. That's the device's environment, not something Telepy can fix from here.

### RustDesk won't connect

- **Nothing answers on port 21118**: RustDesk is closed, or **Enable direct IP access** is off.
- **The password is rejected**: use the permanent password, and check the password setting isn't **Use one-time password**.
- **No screen to show, or a black picture**: nobody is signed in to a desktop session, or (on a Mac) Screen Recording / Accessibility is missing.
- **The engine won't start**: the browser needs WebCodecs (a current Chrome, Edge or Safari).

For sound, see [Turned it on and hear nothing?](remote-desktop-using.md#turned-it-on-and-hear-nothing).

### Why did the session end?

When a session closes, the page tells you why. This is the code behind it:

| Code | RDP / VNC | RustDesk |
|---|---|---|
| 4404 | The session or its ticket is invalid or expired | The ticket is invalid or expired |
| 4403 | You lost access (the tunnel or the device account) | Refused by permissions or by the login guard |
| 4011 | guacd unreachable, or its handshake failed | — |
| 4013 | guacd disconnected or sent something broken | The device closed the connection |
| 4014 | Ended by the server: idle, or stopped | Stopped by the server; a files connection also ends when its screen ends, file transfer is turned off, or a newer one replaces it |
| 4400 | The browser sent something unreadable | Protocol error |
| 4009 | Ended from Live sessions (the reason names who), or access lost (`Telepy (access changed)`). The reason starts with the code | Same, without the code in the reason |
| 4010 | The browser sign-in that opened it was signed out (reason: the code, then user / admin / logout / reuse / disabled) | Same, without the code in the reason |
| 4020 | VNC: the server signs in with a user and a password, and no user was given | — |
| 4021 | VNC: the server only offers RSA-AES, which Telepy can't use | — |
| 4022 | VNC: the server rejected the user or the password | — |

Errors from guacd itself, such as 0x0203 / 0x0301 (RDP login refused), are translated on the page and pinned to the hop where things stopped.

## For administrators

### Site settings

Site settings → Remote desktop:

| Setting | Default | What it does |
|---|---|---|
| Allow remote desktop (`desktop_enabled`) | on | Off = no new sessions. Open ones aren't affected. |
| Max concurrent desktops (`desktop_max_sessions`) | 4 | Across the whole site, RDP / VNC and RustDesk together, connections still starting included. 0 = no limit. |
| Desktop idle timeout (`desktop_session_idle_timeout`) | 900 s | Disconnect after this long without keyboard, mouse or clipboard input. 0 = never. RDP / VNC only. |
| Desktop clipboard limit (`desktop_clipboard`) | both | The most anyone may allow: `both` / `to_remote` / `off`. Each person picks within it. The remote browser follows it too. |
| Maximum resolution (`desktop_max_resolution`) | 2560 | Longer side in pixels (640–16384). Bigger requests are scaled down keeping their shape, at connect and during the session. |
| RustDesk file transfer (`desktop_file_transfer`) | on | Off hides the Files panel, refuses file-transfer logins at the relay and closes open file connections. |

### Running guacd

`docker-compose.yml` runs `guacamole/guacd:1.6.0` as the `guacd` service, on an internal network (`telepy-desktop-${PROJECT_NAME}`) that only the backend shares with it. Two environment variables matter:

- `GUACD_ADDR`: where the backend finds guacd (default `guacd:4822`).
- `DESKTOP_CALLBACK_HOST`: the name guacd uses to connect back to the backend (`backend` in compose; unset = the container's `HOSTNAME`).

## Under the hood

An RDP / VNC session, in plain words:

1. Your browser asks Telepy to start. Telepy checks your access, then opens the path through the device to the desktop straight away. That's why "device offline" or "nothing on that port" shows up instantly. The browser gets a one-time ticket, valid for 60 seconds.
2. The browser opens a WebSocket with the ticket. Telepy checks again, logs in to the desktop through guacd on the server (the password never travels back to the browser), and joins guacd to the path from step 1.
3. Pictures flow to the browser; keys, mouse and clipboard flow back. The browser can only send input, never instructions of its own to guacd.

guacd sits on an internal network only the backend can reach, and it never dials the device. For each session it connects back to a one-time port on the backend, and the backend pipes that into an SSH channel on the device's existing connection. On the device, sshd connects to `127.0.0.1:<port>` for its own desktop, or to a network computer's address, the same way as `ssh -J` and the LAN scan.

RustDesk in the browser works differently. RustDesk's engine (a community TypeScript port of RustDesk's web client, AGPL-3.0, shipped with Telepy) believes it is talking to an ID server and a relay. Both are really the same WebSocket on Telepy, which hands the relay half to the device's Direct IP port. Telepy runs no RustDesk server of its own.

The rest of this section is reference material for API users and contributors.

<details>
<summary>Architecture diagram (RDP / VNC)</summary>

```
Browser (guacamole-common-js)
  │ wss /ws/desktop/<session>/?ticket=…&width=&height=&dpi=   subprotocol guacamole; ticket valid 60 s, single use
  ▼
backend (desktop WebSocket)
  │  browser → guacd: only key / mouse / touch / size / sync / nop / disconnect / clipboard / blob / end / ack pass
  │  guacd → browser: passed through (lengths re-encoded: guacd counts code points, the browser UTF-16 units)
  │  TCP guacd:4822: the Guacamole handshake is done in the backend; credentials never reach the browser
  ▼
guacd container (internal network shared only with the backend)
  │  dials back to this session's own rendezvous port on the backend (guacd's address only, one connection, then closed)
  ▼
backend bridge
  │  copied both ways ⇄ a direct-tcpip channel on the device's pooled SSH connection (takes no session slot)
  ▼
device sshd ──► 127.0.0.1:<port> (the device's own desktop) or <LAN address>:<port> (a computer on its network)
```

After the handshake the backend first sends `0.,<uuid>;` (guacamole-common-js marks the tunnel open only then), followed by any instructions it already read during the handshake (guacd often packs `ready` and the first screen updates together).

</details>

<details>
<summary>API reference</summary>

**RDP / VNC**

- `POST /api/reverse/server/{id}/desktop/start` with `{protocol, username?, port?, lan_host_id?, login?, password?, domain?, credential_id?, quality?, clipboard?, audio?, resize?}`.
  - Checks: remote desktop enabled, VIEW on the tunnel, step-up on sensitive tunnels, `username` among your allowed device accounts (omitted = the default one), the LAN host belongs to this tunnel, and the site limit.
  - Errors: 502 `device_offline` / `device_auth` / `host_key_changed` / `forwarding_disabled` / `target_unreachable` / `device_unreachable`; 503 `desktop_disabled` / `desktop_busy`; a field error on `credential_id` when the saved login belongs to another target; a field error when `audio` isn't a boolean.
  - Returns `{session_id, ws_path, ticket, expires_in, protocol, clipboard, clipboard_limit, quality, audio, resize, max_resolution, target, username}`. `clipboard` and `audio` are the values in effect (VNC always has `audio: false`).
  - `clipboard` omitted = your personal setting, capped by the site's. `credential_id` replaces `login` / `password` / `domain`.
  - `quality`: `auto` / `speed` / `sharp`. `resize: false` = fixed size; for VNC, `resize: true` asks the server to follow the window.
- `/ws/desktop/<session>/?ticket=…&width=&height=&dpi=`: the WebSocket, subprotocol `guacamole`. The close code is repeated as the close reason, because guacamole-common-js only reads the reason.
- `POST /api/reverse/server/desktop/{sid}/stop`: ends a session (4014).
- `GET /api/reverse/server/{id}/desktop/screens?username=`: the device's screens, same gate as start. Returns `{os, source, screens: [{name, x, y, width, height, primary}], username}`; not knowing is not an error (`screens: []`).
- `GET /api/reverse/server/{id}/desktop/probe?port=&username=&lan_host_id=`: checks from the device whether a port answers. Same gate and path as start, closed at once; it doesn't look at `desktop_enabled`.

**RustDesk**

- `POST /api/reverse/server/{id}/rustdesk/start` with `{username?, port?, lan_host_id?, credential_id?, clipboard?}`. Same gate as desktop start; the site limit counts RDP / VNC and RustDesk together. Returns `{session_id, ws_path: "/ws/rustdesk/{sid}/", ticket, expires_in, target, username, clipboard, clipboard_limit, file_transfer}`, plus `password` when `credential_id` was sent.
- `/ws/rustdesk/{sid}/?ticket=`: the WebSocket the engine connects to (twice).
- `POST /api/reverse/server/rustdesk/{sid}/stop`: ends a session (4014).
- `POST /api/reverse/server/rustdesk/{sid}/files`: opens a files connection under a connected screen session. 409 `not_connected`, 503 `file_transfer_disabled` / `desktop_disabled`, 502 as for start.

**Saved logins**

- `GET /api/credentials` (filter with `tunnel_id` / `lan_host_id` / `protocol`), `POST`, `PATCH /api/credentials/{id}`, `DELETE`. Owner only.
- Fields: `protocol` (`rdp` / `vnc` / `rustdesk`; `ssh` rows belong to the terminal), `tunnel_id`, optional `lan_host_id` / `port`, `label`, `login` (empty for RustDesk), `domain`, and the password. Responses carry `has_password` (and `has_key` for `ssh` rows), never the password.

**Your preferences** (`/api/user/settings`)

- `desktop_clipboard`: `both` / `to_remote` / `off`; the response also carries the read-only `desktop_clipboard_limit` (the site's ceiling).
- `desktop_display`: one JSON object `{scale, percent, resolution, width, height, hidpi, vnc_resize, quality, audio}`. `scale` is `fit` / `shrink` / `actual` / `custom`. Unknown fields or out-of-range values are field errors, `percent` is clamped to 25–400, and empty means never chosen. On sign-in the account's value wins; an account without one takes this browser's earlier choice.

</details>

<details>
<summary>What guacd is asked for</summary>

| Choice | Sent to guacd |
|---|---|
| Quality Auto | RDP as it always was (smooth fonts); VNC with no extra parameters |
| Quality Faster | RDP `color-depth 16`, no font smoothing; VNC `color-depth 16`, `compress-level 6`, `quality-level 5` |
| Quality Sharper | RDP `color-depth 24`, `force-lossless`; VNC `color-depth 24`, `quality-level 9`, `force-lossless` |
| Match the window (RDP) | `resize-method display-update`; the browser's `size` is sent once the frame has been still for 400 ms |
| Fixed size (RDP) | no resize method; the relay drops the browser's `size` |
| HiDPI | devicePixelRatio (≤ 2) times the pixels, plus `dpi` |
| VNC resize off | `disable-display-resize` (guacd 1.6 would otherwise send SetDesktopSize at connect) |
| Clipboard | `disable-copy` / `disable-paste` |
| Sound on (RDP) | the handshake's `audio` instruction offers `audio/L8` and `audio/L16` |
| Sound off (RDP) | `disable-audio=true`, so rdpsnd is never loaded |

Every requested size, at connect and during the session, is scaled down so its longer side fits the site's maximum. guacd's audio streams (`audio` / `blob` / `end`) pass through untouched and the browser may answer with `ack`; an `audio` from the browser (a microphone) is dropped.

</details>

<details>
<summary>Stream statistics on the wire</summary>

Every second the relay sends the browser two instructions of its own. guacamole-common-js ignores unknown opcodes, and the page picks them out before the Guacamole client sees them.

| Instruction | Content |
|---|---|
| `telepy-ping <n>` | The browser answers `telepy-pong <n>` at once; the relay settles the network round trip and never forwards it to guacd. |
| `telepy-stats <json>` | `{ms, frame_ms, net_ms, tunnel_ms, frames, merged, down, up, behind, audio}` |

- `frame_ms`: guacd ends each frame with `sync <ts>`, and the browser echoes it only after drawing that frame. Null after 3 seconds without a new sample.
- `net_ms`: ping / pong, without drawing.
- `tunnel_ms`: the device sshd round trip the monitor measures every 15 seconds.
- `frames` per second; `merged` = how many frames one `sync` combined (guacd 1.6's second argument; above 1 = the browser can't keep up); `behind` = frames sent but not echoed; `down` / `up` = bytes this second.
- `audio`: bytes on guacd's sound streams; null if none was ever opened.

</details>

<details>
<summary>How screens are detected and guessed</summary>

The device is asked over its SSH connection:

- `uname -s`; on Darwin `system_profiler SPDisplaysDataType -json` (sizes only, no positions);
- other POSIX systems `xrandr --listmonitors` (trying `$DISPLAY`, `:0`, `:1`);
- no `uname`: PowerShell `[System.Windows.Forms.Screen]::AllScreens`.

Placing them: screens with positions are shifted to (0,0) and, when the total has the picture's shape but not its size (Windows display scaling), scaled. Sizes without positions (macOS) are laid out from the picture: widths that add up to its width sit side by side, heights that add up to its height are stacked, and the black areas of the picture decide whether a shorter screen sits at the top or the bottom.

Guessing is for when the device reports nothing usable (a computer on its network, detection failed, Xvfb reporting one screen for everything). Monitors only come in a few aspect ratios (16:9, 16:10, MacBook ≈ 1.545, 3:2, 4:3, 5:4, 21:9), so:

- Telepy splits the width into 2–4 equal-height screens of those ratios (or the height into stacked ones), within 0.5 %. It prefers the closest fit, then equal ratios, then fewer screens, and tries every order.
- A screen shorter than the picture is measured from a black band. The band has to agree across 9 sampled columns and form a common ratio, so a black wallpaper can't fool it.
- When no equal-height split fits (a MacBook 1728×1117 next to a 2560×1440), it tries one equal-height screen plus one shorter one.
- A picture with a single common ratio, 21:9 included, is one screen. 3840×1080 counts as two 16:9.

The choice is kept in this browser's localStorage under `telepy.desktopScreen.<tunnel>.<lanHost|device>`, a custom area under `telepy.desktopArea.<…>`.

</details>

<details>
<summary>RustDesk relay and login guard</summary>

The engine connects to `/ws/rustdesk/{sid}/` twice, because both its ID server and its relay server are set to that URL. The first binary message decides the role:

- `punch_hole_request` = the ID-server role. The backend answers `relay_response` naming the same URL, then waits, answering any further punch the same way.
- `request_relay` = the relay role. It takes over the channel opened at start; from then on every WebSocket message is re-framed into RustDesk's TCP framing (a 1–4 byte length prefix) and back, up to 16 MiB per frame.

The **login guard** is the only thing the relay parses, and only the outer layer of what the browser sends the device:

- `login_request` must be remote control on a screen session and file transfer on a files session. Anything else (port forwarding, camera, terminal, the wrong kind) closes with 4403, and the close line in Logs says `refused: …`.
- A `public_key` with content (a request for encryption) is refused. Telepy's stand-in ID server never hands out the device's key, so only a modified client would ask, and once encrypted the relay couldn't see what it logs in as. The whole path is inside TLS and SSH anyway.
- `file_action` / `file_response` on a screen session are refused (the engine only uses the file-transfer connection for those).
- More than 32 messages before a login are refused.

That's why turning file transfer off is enforced by the server, not just by a missing button.

Other details: the RustDesk password is answered by the engine and never passes the backend, except a saved one, which is returned in that start response only (over TLS, not logged). Sound off = RustDesk's `disable-audio` option sent before login, so the device never starts its audio service; the toolbar switch goes through the engine's option toggle. Clipboard off = that peer's `disable-clipboard`; paste in only = clipboard events from the remote are dropped. Logs lines are `rustdesk_open` / `rustdesk_close`.

Measured while choosing this design (1280×800, lots of motion): the engine through the relay ran at 28 fps / about 645 KB/s, guacd's VNC at 4–5 fps / 0.5–1.3 MB/s. Notes in [`rustdesk-spike.md`](engineering/rustdesk-spike.md).

</details>

<details>
<summary>RustDesk files: how the panel works</summary>

- RustDesk moves files on a separate connection whose login asks for file transfer. The panel asks for a child session under the screen session: same target and account, its own ticket and SSH channel. It doesn't count toward the site limit, has no entry in Live sessions and sends no webhook. A screen has at most two; opening another closes the oldest (a reload overlaps briefly). It ends with its screen.
- Inside one RustDesk engine only the top session gets video, so a files session there froze the picture. The panel therefore loads a second copy of the engine in a hidden iframe on the same page and drives its file API (`read_remote_dir`, `send_files`, `select_files` + `send_local_files`, `confirm_override_file`, `cancel_job`).
- File pickers need your click: the save dialog opens in the page and its handle is passed into the iframe, and uploads come from the page's own file input or drop.
- Folder as .zip (built in the tab with client-zip, MIT, streaming + ZIP64): the panel lists the folder recursively, then asks for its empty folders with `ReadEmptyDirs`, a message the engine understands the answer to but can't send, so the panel encodes it and sends it on the engine's WebSocket (an older RustDesk stays silent; after 4 seconds that counts as none). The engine's folder download writes into a stand-in folder handle that streams each file into the zip. The engine never opens a handle for a 0-byte file, so empty files and folders are added from the listing.
- Deleting a folder: list it recursively (hidden files included), remove each file, then remove the emptied folders (RustDesk only deletes empty trees).
- Rename: the device joins the new name to the old parent folder, which is why `../` or an absolute path moves the item.
- Each action waits for the device's done or error answer for its own job.
- Audit: the files connection isn't encrypted (the guard sees to that), so the relay reads the browser's requests and the device's answers and writes `rustdesk_file_delete` / `rustdesk_file_rename` lines. Deleting a folder becomes one line ("deleted folder /x (12 files)", with the count and the first error on failure); single files and renames get one line each once answered; anything unanswered when the session ends is written too.

</details>

<details>
<summary>Notes for contributors</summary>

- **Why the display works this way.** Measured against a real guacd 1.6 with xrdp, x11vnc and Xvnc. Before the rework:
  - the picture frame was `100dvh − 15rem` and didn't scroll into view (it is now `100dvh − 8.5rem`);
  - fit was capped at 1:1, so small VNC pictures never grew;
  - Sharper also asked for HiDPI, so on Retina an x11vnc 1024×768 picture was drawn at 512×384 and xrdp text came out half size;
  - the maximum resolution clamped width and height separately (3080×1916 → 2560×1916, wrong shape), and in-session `size` messages skipped it;
  - zoom buttons existed only on touch devices.
- **Sound autoplay.** guacamole-common-js and the RustDesk engine create their AudioContext inside a WebSocket message, with no user gesture, so browsers keep it suspended (Safari always). The Connect click (before its first await) creates and resumes one shared context; guacd's player gets it as its AudioContext factory, and the RustDesk engine gets the same one while the viewer is mounted. Checked with real sound (440 Hz through xrdp + pulseaudio-module-xrdp, and a Linux RustDesk 1.5) in Chromium and WebKit.
- **RustDesk confirm pitfall.** The engine fires its "insecure connection" message box synchronously and only afterwards records who waits for the answer, so answering inside the event handler is lost: the connection hangs, the device closes after 30 seconds, and the stats show "0 B to the device". The viewer answers on the next tick.
- **RustDesk resolution, maybe later.** The web engine's `change_resolution` isn't implemented (`setByName change_resolution not implemented (phase 2)`). Encoding a `Misc.change_resolution` ourselves and sending it like `ReadEmptyDirs` would let RustDesk follow the window (its Windows / Linux X11 side supports it).
- **The Ways to connect dialog** keeps its fact table in the frontend; update it when a fact in [Which way to connect](remote-desktop.md#which-way-to-connect) changes.
- **A road not taken.** A mode where Telepy acted as RustDesk's own ID / relay server (no tunnel needed) was built in #201–#208 and removed in #212, leaving only the path through the tunnel that every other feature uses. Research notes: [`rustdesk-id-server.md`](engineering/rustdesk-id-server.md). The data migration `2026-10-26-drop-rustdesk-server-devices` deleted the logins and the two tables that mode stored.
- **Tests.** `tests/desktop_api.rs` (a fake guacd: handshake, sound, clipboard, resolution, access loss), `tests/rustdesk_api.rs` (a fake RustDesk device, the login guard, files and their audit) and `tests/credentials_api.rs`. Browser end-to-end runs against real RustDesk / guacd were done by hand and aren't in the repository.

</details>
