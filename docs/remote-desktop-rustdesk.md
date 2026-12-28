# Remote desktop: RustDesk in the browser

<p align="center"><b>English</b> | <a href="./remote-desktop-rustdesk.zh-TW.md">繁體中文</a> | <a href="./remote-desktop-rustdesk.ja.md">日本語</a></p>

Reaching a computer's RustDesk through the tunnel: getting it ready, connecting in the browser, moving files, or using the RustDesk app instead. How it compares with RDP / VNC is in [Which way to connect](remote-desktop.md#which-way-to-connect); what the computer and your device account need first is in [What the remote computer needs](remote-desktop.md#what-the-remote-computer-needs); if it won't connect, see [RustDesk won't connect](remote-desktop-reference.md#rustdesk-wont-connect).

## RustDesk

RustDesk speaks its own protocol, which guacd doesn't understand. Telepy reaches it two ways, both through the tunnel: in the browser (the default once you pick **RustDesk** as the protocol), or with the RustDesk app through a forwarded port.

Either way, no RustDesk ID or relay server is involved: Telepy reaches the RustDesk on that machine through the device.

### Get that computer's RustDesk ready

When you pick RustDesk, the page checks from the device whether RustDesk answers and shows a checklist. Each step has a small picture of RustDesk's screen, in RustDesk's own words, showing where to click (**Show where**). Only the step to look at now is open; once a session connects, the list folds to one line.

1. **RustDesk is open and accepts direct connections.** In RustDesk: Settings → Security → **Unlock security settings**, then turn on **Enable direct IP access** (port 21118). RustDesk has to stay open.
2. **A permanent password RustDesk accepts.** On the same page, under Password, choose **Use both passwords** (not **Use one-time password**), then **Set permanent password**. A one-time password works beautifully, exactly once.
3. **Permission to show and control the screen** (Mac). System Settings → Privacy & Security: turn RustDesk on under **Screen Recording** and **Accessibility**. Without them the picture stays black or the mouse does nothing.
4. **Keep it reachable after it closes or restarts** (recommended). Install RustDesk's system service where RustDesk offers it. Without it, RustDesk stops when the app closes and doesn't come back after a restart.

With sound on, and if the last computer you reached was a Mac, a **Sound from a Mac** step appears too (see [Sound](remote-desktop-using.md#sound)).

### Connecting in the browser

Type the **RustDesk password** and click **Connect in the browser**. The password stays in your browser: the RustDesk engine in the tab answers RustDesk's challenge itself, and Telepy only relays it.

You get the picture, mouse and keyboard, clipboard text, screen switching, quality, sound and files. There's no terminal, remote printing or microphone; use the RustDesk app for those.

- **Settings** in the toolbar: the remote's own displays when it has several (RustDesk switches natively), zoom, and quality, which changes at once. Faster / Auto / Sharper map to RustDesk's own low / balanced / best.
- **Keyboard** menu: Type text… and Ctrl+Alt+Del.
- The latency button shows what RustDesk's engine measures (latency, frames per second, target bitrate) plus the tunnel's latency.
- RustDesk asks you to confirm an "unencrypted direct connection". Telepy confirms it for you, since the whole path already runs inside TLS and the SSH tunnel.
- One RustDesk screen per page.
- RustDesk sessions don't time out when idle; the site's idle timeout covers RDP / VNC only.

It needs a browser with WebCodecs: a current Chrome, Edge or Safari.

### Files

In-browser RustDesk sessions have a **Files** button in the toolbar. The panel sits to the right of the picture on a wide screen, below it on a phone. It uses RustDesk's own file transfer on a second connection, relayed through the tunnel, up to 2 GB per file.

- **Browse**: breadcrumbs (on Windows the top level lists the drives), **Up one folder**, **Home folder**, **Show hidden files**.
- **Upload** files, or **Upload a folder** (dropping a folder in works too and keeps empty folders). Folders are created first; one that already exists is fine.
- **Download** a file, or **Download as .zip** for a whole folder. Telepy counts what's inside first and asks before more than 500 files or 2 GB. Empty files and folders come along.
- **Rename**: type a new name, or a path such as `../archive/name` to move it on the same disk. The dialog shows where it ends up, and the button turns into **Move**.
- **New folder** and **Delete** (several at once works). Deleting a folder first shows how many files and how much, hidden files included. RustDesk has no trash, so delete means delete.
- **Transfers** show progress and speed, can be cancelled, and ask **Skip** or **Replace** when a name already exists.

Browser differences: Chrome and Edge save straight into the file you pick, even a big zip. Firefox and Safari have no save dialog, so a download is collected in memory first and a folder zip must stay under 2 GB. When the device reports an error, you see its message as it is.

The panel's info button (**How files travel**) draws the path: your browser ─ Telepy ─ tunnel ─ RustDesk on the device ─ disk.

Only the person who opened the screen can open its Files panel, and the file connection ends with the screen. An administrator can turn **RustDesk file transfer** off for the site; the panel disappears and the relay refuses file-transfer logins, so it's more than a hidden button. Deletes and renames are written to the tunnel's Logs (paths and counts, never content).

### Using the RustDesk app instead

Under **Prefer the RustDesk app?**, Telepy forwards RustDesk's Direct IP port to your computer and the app connects to `127.0.0.1`. RustDesk's own features (file transfer, sound, its toolbar) then work as usual.

1. Click **Check from the device** to see that the device reaches RustDesk.
2. Run the command shown on your computer and keep it open:

   ```
   ssh -L 21118:<host>:21118 <alias>
   ```

3. In the RustDesk app, enter `127.0.0.1` as the ID (`127.0.0.1:<port>` if your local port isn't 21118) and use the permanent password.

You need a device account on that device to forward the port. The **Use RustDesk** task on the Commands page (under Port forwarding) has the options (RustDesk host, RustDesk port, local port). The LAN scan looks for port 21118 too, and the Network page's Commands tab lists the `-L` command for a RustDesk machine.
