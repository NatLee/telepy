# Remote desktop: during a session

<p align="center"><b>English</b> | <a href="./remote-desktop-using.zh-TW.md">繁體中文</a> | <a href="./remote-desktop-using.ja.md">日本語</a></p>

The settings you choose when connecting and what you can do during a session: the picture, screens, clipboard, sound, keyboard, and the live view of the connection. Choosing a way in and connecting are on [Remote desktop](remote-desktop.md), RustDesk is on [RustDesk in the browser](remote-desktop-rustdesk.md), and troubleshooting is on [Troubleshooting and reference](remote-desktop-reference.md).

## The picture

### Quality

| Preset | RDP | VNC |
|---|---|---|
| **Auto** (default) | Smooth fonts; guacd decides | Tight (JPEG) compression when the server has it |
| **Faster** | 16-bit colour, no font smoothing | 16-bit colour, Tight (JPEG), more compression |
| **Sharper** | 24-bit colour, lossless only | 24-bit colour, best quality, lossless only |

Faster is for a slow tunnel; Sharper costs bandwidth. Sharper text on a HiDPI screen is a separate switch, under Display. Your choice is saved on your account, and Preferences → Remote desktop shows the same setting.

### Scaling

Display settings live in three places that share one value: Preferences → Remote desktop → Display, the **Display** field on the connect form, and the **Settings** button in the toolbar while you're connected. They're saved on your account, so every browser you sign in to uses them.

- **Fit to window** (default): the whole picture fills the frame, and a small remote screen is enlarged too.
- **Shrink only**: a big screen shrinks to fit, a smaller one stays at 1:1.
- **Actual size (1:1)**: one remote pixel per screen pixel (per device pixel with HiDPI). Move the mouse to an edge of the picture, or drag with two fingers, to see the rest.
- **Custom %**: anything from 25 to 400 %.

Modes stick: when the window changes size, Fit fits again and 1:1 stays 1:1. The − / % / + buttons under Settings and pinching switch to a fixed percentage.

### Resolution and HiDPI

- **RDP resolution**: **Match the window** (default) makes the remote desktop the size of the picture frame. It follows when you resize the window, fill the window or go full screen; Telepy waits until the frame has been still for 400 ms before asking. **Fixed size** (1280×720, 1600×900, 1920×1080, 2560×1440 or custom) keeps that size and scales it in the browser, from the next connection on. **Settings** in the toolbar has the same choice as a switch, **Resolution follows the window**: in an RDP session that started following it takes effect at once, both ways; in a session that started at a fixed size, and for VNC, it applies from the next connection, and the panel says so.
- **HiDPI (device pixels)**: on a Retina / HiDPI screen, ask for the screen's real pixels (up to 2×) so text is sharper. Off by default: Windows enlarges its interface to match, but xrdp and most VNC servers don't, so text gets tiny. Flipping it mid-session resizes a window-following session right away. The ⓘ beside the switch (**What is HiDPI?**) shows what it means on the screen you're sitting at: its points and real pixels, what off and on would each ask the remote for, the same letter drawn both ways, and what happens when the remote doesn't enlarge its interface. On a screen with one pixel per point it simply says the switch changes nothing there.
- **Resize VNC desktops too** (off by default): asks the VNC server to take the window's size. Only virtual desktops (TigerVNC Xvnc, KasmVNC) follow; real screens (x11vnc, macOS Screen Sharing, most Windows servers) keep theirs. It's off because quietly changing the resolution of someone's real monitor is rarely the surprise they were hoping for.
- **RustDesk**: the remote decides its resolution, and Telepy only scales the picture in the browser.
- **The site's ceiling**: an administrator sets a maximum resolution (longer side, 2560 by default). A bigger request is scaled down keeping its shape, both at connect and whenever the window changes.

### Full screen and filling the window

**Full screen** (the toolbar button) gives the remote your whole screen, and nothing else is on it:

- The toolbar leaves the layout and becomes a **connection bar** at the top edge. It tucks itself away and leaves a small handle at the top centre; rest the pointer on the handle, or tap it, to bring the bar back. The pin keeps it in view. Only the handle listens, not the whole edge, because the remote keeps its own things up there (browser tabs, the macOS menu bar) and you'll want to click them.
- The picture frame is therefore exactly your screen. An RDP desktop, or a VNC desktop that resizes, becomes your screen's resolution: a 1920×1080 screen gets a 1920×1080 remote, where it used to get 1920×1031 because the toolbar kept its 49 pixels.
- In Chrome and Edge, Esc and the shortcuts your browser normally keeps for itself (Ctrl+W, Ctrl+T, Alt+Tab) go to the remote. Hold Esc to leave. Firefox and Safari don't offer that, so there Esc leaves full screen and never reaches the remote; the bar says which one you have.
- A browser that can't put a page in full screen (Safari on an iPhone) fills the window instead and tucks the toolbar away the same way.

**Fill the browser window** under **Settings** only covers the sidebar and page header. The toolbar stays, and so does your browser's own frame; Esc goes to the remote in every browser. **Back to the page** in the toolbar leaves it. If you then press your browser's own full-screen key, Telepy notices and switches to the connection bar, which is the way to keep Esc for the remote in Firefox.

**Why isn't it my screen's resolution?** Open **Settings → Why this size?** in the toolbar: a small drawing of your screen, the picture frame and the remote picture to scale, then the chain from your screen to the frame, to what Telepy asked for, to what the remote really has. The link that lost pixels is marked, with the reason: not full screen yet, HiDPI off on a Retina screen, the site's ceiling, a fixed size you chose, or a remote that decides for itself.

### Touch screens and phones

On a phone a new session fills the window, since the frame inside the page would be a thin strip under the title. **More → Back to the page** puts it back.

Touch devices get two extra toolbar buttons: a **keyboard** button and a **pointer / touch** switch. The switch is the remote browser's, so one choice covers both, and it stays on the device you made it on.

- **Pointer mode** (the default) turns the screen into a touchpad. Slide one finger to move the remote cursor, tap to click where the cursor is, long-press then slide to drag, tap with two fingers to right-click, slide two fingers to scroll. A pinch zooms the picture, and the view follows the cursor when it leaves the visible part.
- **Touch mode** presses where your finger lands: tap = click, long-press = right click. Two fingers pinch to zoom and drag to pan.
- Tapping the picture never brings up the keyboard. The keyboard button does, and you type with your phone's own keyboard, input methods included. A row above it adds what that keyboard lacks: Esc, Tab, Ctrl, Alt, Shift, Win or ⌘, the arrows, Home / End, PgUp / PgDn, Del and, behind **Fn**, F1 to F12. Tap a modifier once and it applies to the next key only; tap it twice quickly and it stays down until you tap it again.
- While the keyboard is up the picture moves into the part of the screen that is still visible. The remote keeps its size.
- A small − / % / + / 100% pill sits at the top right. Tap the percentage to go back to fit, or 100% for one remote pixel per screen pixel. Zoom goes up to at least 4×.
- On a phone, a shrunk picture (VNC, or RustDesk at a fixed resolution) opens at 1.5× from the top-left corner so the text is readable. RDP isn't enlarged, because its resolution already follows the frame. This starting zoom comes back on a new connection, another screen or area, or a new resolution.
- With only a mouse, nothing changes.

### When the phone locks or the connection drops

A phone that locks, or a browser you leave for another app, loses its connection to Telepy after a short while. The desktop itself is fine; only your view of it is gone.

- While a remote desktop is open, Telepy keeps the screen on so the phone doesn't lock while you watch. The phone can refuse, for example in Low Power Mode, and the power button always wins.
- Come back to the page and it connects again by itself if you used a **saved login**. It tries for about 17 seconds, and only if you were away less than 15 minutes.
- A password you typed isn't kept once you are connected, so the page asks for it again.
- **Disconnect** stays disconnected.

## One screen out of several (VNC)

A VNC server sends every monitor stitched into one big picture (macOS Screen Sharing, x11vnc and TightVNC all do this). With three monitors, that's one very wide desktop with very small text. guacd can't pick a monitor, so Telepy crops in your browser instead, and clicks still land in the right place.

**Settings → Screen** in the toolbar offers:

- **Whole desktop**
- each detected screen, with its name, size and which one is main
- **Split evenly**: left / right half, thirds, top / bottom half; always available
- **Custom area**: choose **Select an area…** and drag across the part you want (at least 64 px). Esc or Cancel gives up, and while you select, keys and clicks stay on your side.
- **Detect screens again**

On connect, Telepy asks the device once where its screens are. That only works for the device itself, not for a computer on its network. When the device has nothing useful to say, Telepy guesses from the picture's shape (monitors come in a handful of common aspect ratios) and marks those entries **Guessed from the picture's shape**. Your choice is remembered per device or computer, in this browser.

RDP doesn't need any of this: Telepy sets the size of an RDP session, and it is always one screen.

## Clipboard

Pick a direction with the **Clipboard** field on the connect form, or in Preferences → Remote desktop. It's saved on your account.

- **Both ways**: text you send goes over, and text copied on the remote desktop comes to your clipboard.
- **Paste in only**: text goes to the remote desktop; anything copied there stays there.
- **Off**: nothing crosses in either direction.

With RDP / VNC you send text with the **Paste** button. With RustDesk, text you copy on your computer is sent while the tab has focus, and text copied on the remote shows up below the toolbar.

An administrator sets a ceiling (**Desktop clipboard limit**). The narrower of the two applies, and options above the ceiling are greyed out. For RDP / VNC, guacd enforces it on the server. The server can't see inside RustDesk's stream, so there the RustDesk engine in your tab applies it: off asks that RustDesk to disable its clipboard, and paste-in-only ignores whatever the remote sends back.

## Sound

Sound works with RDP and RustDesk. VNC never carries sound: the protocol only knows pictures and input. It's a silent film by design. macOS Screen Sharing is VNC, so to hear a Mac, use RustDesk.

Turn **Sound** on in the connect form. It's off by default because audio costs bandwidth, and the choice is saved on your account.

- **RDP**: decided at connect. Off means guacd doesn't even load the sound channel; while connected, the toolbar can only mute it.
- **RustDesk**: you can also switch it from the toolbar while connected. Off asks the device not to send sound at all.
- Your microphone never goes the other way.

### The sound button

| State | What it means |
|---|---|
| **Playing** | Sound is arriving and playing. |
| **Quiet** | The sound channel is open, but nothing is playing on the remote. |
| **Waiting for sound** | Just connected; waiting for the remote to open its sound channel. |
| **Sound held back** | Sound arrives, but the browser holds it until you click the page. Click **Click to enable sound**. |
| **No sound** | 10 seconds after connecting, the remote still hasn't opened a sound channel. |
| **Muted** | You muted it in this tab. Sound still arrives and is dropped, so unmuting doesn't replay a backlog. |

The button's tooltip, and the Sound line in the info dialog, say why.

### Turned it on and hear nothing?

Browsers only let a page make noise after you've clicked something on it. It's the rule that keeps ads from autoplaying, and now and then it catches you too. Telepy unlocks audio during your **Connect** click, so normally it just plays. If it's still held back (Safari is the strictest), the button says **Sound held back** and offers **Click to enable sound**.

If the button says **No sound**, the remote isn't sending any. The tunnel's Logs say so as well: the session's close line reads `no sound channel from the RDP server`. Check the remote computer:

- **Windows (RDP)**: sound is redirected unless a policy turns off "Allow audio and video playback redirection".
- **Linux (xrdp)**: needs `pulseaudio-module-xrdp` (not packaged for Debian / Ubuntu; build it from source following its instructions) or `pipewire-module-xrdp`.
- **RustDesk on Linux**: records the sound server (PulseAudio / PipeWire) of the signed-in desktop session. If nobody is signed in to the desktop, there's no sound.
- **RustDesk on Windows**: records whatever the default output plays.
- **RustDesk on an Apple silicon Mac**: records system sound through the Screen Recording permission it needs anyway.
- **RustDesk on an Intel Mac**: records only its Audio input device, which is the microphone by default, so you'd hear the room rather than the music. Install a loopback device such as BlackHole and pick it in RustDesk's Settings → General → Audio input device.

RustDesk sound also needs a browser that can decode audio with WebCodecs. Without it, the sound button is disabled and says why.

## Keyboard and input methods

- **Input methods just work.** Chinese, Japanese and other composed text reaches the remote, even across systems, say from a Windows browser into a Mac's Screen Sharing. It's sent as Unicode characters, which RDP and the common VNC servers (macOS Screen Sharing, x11vnc, TigerVNC, TightVNC) accept.
- **Keyboard → Type text…**: if a remote still ignores composed text, write in this dialog with your own input method. Each character is sent as a key press, and line breaks as Enter. Nothing is stored.
- **Paste**: the last resort; it sends text to the remote clipboard.
- **Send Ctrl as ⌘ Command** (RDP / VNC): for macOS desktops, Ctrl+C arrives as ⌘C. It's on by default when the device is a Mac and your browser isn't, and this browser remembers your choice. Switching it while holding a key never leaves a modifier stuck.
- **Ctrl+Alt+Del** is in the Keyboard menu for RDP and RustDesk.

## Seeing what is going on

![The live path of a remote desktop session and the streams on it](images/en/desktop-flow.png)

The page's info button (**How it works**) shows the live path: your browser ─ Telepy ─ device ─ desktop. Each spot reads waiting, active, OK or failed, so when something breaks you can see which hop it stopped at. While connected, each link shows its round trip and the slowest one turns yellow. For RustDesk in the browser, and for the app route, the diagram changes to match.

Below it, **What travels on this connection** draws five lines (picture, keyboard & mouse, clipboard, sound, files), each with a state and a one-line reason:

- **On**, or **One way** (clipboard set to paste in only)
- **Off**: you turned it off, or muted it in this tab
- **Blocked by the site**: the administrator's ceiling
- **Not on this way**: VNC has no sound, RDP / VNC can't move files, the browser has no WebCodecs audio
- for sound also **Waiting** and **Not getting through**; for RustDesk files, the state of download, upload, rename and delete

### Latency and stream status

The toolbar's latency button shows signal bars, the frame round trip and one word: **Streaming**, **Lagging**, **No data** or **Idle**. Open it for the numbers:

- **Frame round trip**: from a frame leaving Telepy until your browser has drawn it and answered. This is the lag you feel. It's blank when the desktop is still.
- **Network round trip**: your browser ↔ Telepy, without drawing.
- **Telepy ↔ device**: the tunnel, measured every 15 seconds.
- Frames per second, picture data, your input, sound data, **Frames waiting** (sent but not drawn yet), and how many frames guacd merged because the browser fell behind.
- The remote screen's size and the zoom, plus one sentence on where most of the delay is: the network, the tunnel, or your browser drawing slowly (a smaller window, **Faster** or closing other tabs helps).

For RustDesk, the engine decodes in the browser, so there's no frame round trip or frames waiting. The network round trip is the browser ↔ device figure that RustDesk measures itself.
