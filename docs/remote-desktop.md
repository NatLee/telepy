# Remote desktop (RDP / VNC / RustDesk in the browser)

<p align="center"><b>English</b> | <a href="./remote-desktop.zh-TW.md">繁體中文</a> | <a href="./remote-desktop.ja.md">日本語</a></p>

See and control a computer's desktop right in the browser: Windows over RDP, any VNC server, or RustDesk. The computer can be a device with a Telepy tunnel, or another computer on that device's network.

Nothing gets installed on the device. Its own SSH server opens the connection to the desktop, and Telepy carries it through the tunnel to your browser.

You can open it from:

- **Remote desktop** in the sidebar,
- the tunnel menu, or the **Desktop** button in the tunnel list,
- a computer's panel on the **Network** page.

The feature sits behind the **Remote desktop** feature permission: if an administrator turns it off for you, the page explains that instead, and the API answers 403 `feature_disabled`.

This page covers choosing a way in, connecting, saved logins and who sees what. The rest has its own pages:

- [During a session](remote-desktop-using.md): the picture, one screen out of several, clipboard, sound, keyboard and input methods, seeing what is going on.
- [RustDesk in the browser](remote-desktop-rustdesk.md): getting RustDesk ready, connecting in the browser, files, the RustDesk app.
- [Troubleshooting and reference](remote-desktop-reference.md): troubleshooting, site settings and guacd, under the hood and the API.

## Which way to connect

![The two ways to connect, side by side](images/en/desktop-ways.png)

There are two ways in, and both go through the tunnel:

- **RDP / VNC**: Telepy's desktop engine (guacd) talks RDP or VNC to the desktop and sends your browser a stream of images.
- **RustDesk**: RustDesk's own engine runs in your browser tab and decodes RustDesk's video; Telepy only relays it. If you prefer the RustDesk app, Telepy can forward the port to your computer instead.

| | RDP / VNC | RustDesk through the tunnel |
|---|---|---|
| Runs on the target | An RDP or VNC server | RustDesk with Direct IP Access on |
| The picture | Telepy turns it into images | Video, decoded in your browser |
| Fast motion | Choppy (about 5 frames/s measured) | Smooth (about 28 frames/s measured) |
| Several screens | VNC: show one at a time; RDP: one screen | RustDesk's own screen switching |
| Sound | RDP only, when you turn it on; VNC has none | Yes |
| Files | Not in the viewer (use the terminal's file manager) | Files panel, up to 2 GB per file |
| Login | Windows or VNC login, can be saved | RustDesk password, can be saved |

The short version: Windows or a standard VNC server, use RDP / VNC. RustDesk already on the machine and you want smooth video, use RustDesk.

The **Ways to connect** button in the page header shows this comparison in the app, with who encrypts which hop and the way you're using marked. The protocol field's hint and the info dialog's footer open it too.

## What the remote computer needs

- **Forwarding on the device.** Its sshd must allow TCP forwarding (`AllowTcpForwarding`). OpenSSH and Win32-OpenSSH allow it by default.
- **A desktop server**, on the device itself or on a computer in its network:
  - Windows Remote Desktop: port 3389
  - xrdp on Linux: 3389
  - macOS Screen Sharing: 5900 (set a password under "VNC viewers may control screen with password")
  - TigerVNC / x11vnc: 5900 plus the display number (`:1` = 5901)
  - Raspberry Pi OS (wayvnc): 5900. Fill in **VNC user** and the password of an account on the Pi; wayvnc signs you in as that user. If nobody is signed in at the Pi, the first sign-in starts the desktop and wayvnc restarts about half a minute later, which drops that first session: connect again
  - RustDesk: Direct IP Access on port 21118 (see [RustDesk](remote-desktop-rustdesk.md#rustdesk))
- **A device account you may use.** It is only for the SSH hop into the device, not the desktop login. If you have none there, ask the tunnel's owner to allow one.

RDP connects with `security=any` and `ignore-cert=true`. If the Windows machine requires Network Level Authentication (NLA), the login has to be exactly right, domain included.

Some VNC servers only sign in with VeNCrypt over a certificate (X509Plain and its siblings); wayvnc on Raspberry Pi OS offers nothing else. guacd can't do that, so Telepy does it instead: the TLS and the login happen in Telepy, and guacd is handed a session that is already signed in. The certificate isn't checked, the same as RDP's `ignore-cert`: these certificates are self-signed when the server is installed, so there is nobody to check them against. A server that only offers RSA-AES (RealVNC's own scheme) can't be used.

## Connecting to RDP or VNC

1. Open **Remote desktop**. The strip at the top shows the path, live: your browser → Telepy → device → desktop. The form below it reads downwards, like the terminal page's.
2. Under **Connect to**, pick the device and the account on it, then **Desktop on** (the device itself or a computer on its network), the **Protocol** and the **Port**.
3. Fill in the login: **Desktop user**, **Password** and, for Windows, **Domain**. Or pick a **Saved login**.
4. The column at the right, **Desktop settings**, holds **Quality**, **Clipboard**, **Sound** and **Display** (what each does is in [During a session](remote-desktop-using.md)). They start from your saved preferences, so you can leave them alone. In a narrow window they fold into one line under the login.
5. Click **Connect**.

Telepy logs in to the desktop on the server side. Your password is sent for this connection only, kept in memory while the session lasts, and never stored, unless you tick **Save this login for this desktop**.

If the tunnel asks for a confirmation before sessions (step-up), Telepy asks for your second factor first.

Once connected, the page scrolls so the picture sits just under the header. Click the picture to type into it. Pasting and typing text have their own buttons in the toolbar; everything you can adjust is behind **Settings**, in a panel laid over the picture so the remote keeps its size. What only the next connection takes is listed at the bottom of it.

## Saved logins

Tick **Save this login for this desktop** when you connect, and next time pick it under **Saved login**. Preferences → Saved logins lists them and deletes them.

- **Yours only.** Nobody else can see or use them, administrators included.
- **One desktop each.** A saved login is tied to its tunnel and protocol and, if set, the computer on its network and the port. Telepy refuses to use it anywhere else, so a Windows password never wanders off to another machine.
- **Encrypted on the server** with a key derived from the server's `SECRET_KEY`. The password is never shown again; Telepy decrypts it only when you connect. If the administrator changes `SECRET_KEY`, old saved logins can't be opened any more: save them again.
- **RustDesk is the one exception.** RustDesk's password is checked by the engine in your browser, so for that one start Telepy decrypts it and hands it to the engine over TLS. It isn't logged or kept in the page.
- Deleting the tunnel or the network computer deletes its saved logins. The session's line in Logs names the saved login it used (the name only).

The same vault also keeps SSH logins for computers on a device's network. Those belong to the terminal and aren't covered here.

## Who sees what, and when sessions end

- **Logs**: every session writes an open and a close line to the tunnel's Logs: how long it ran, why it ended, what went to the browser (for example "12.3 MB to the browser, 2,340 frames, frame latency avg 48 ms (max 210 ms)"), how much sound, and guacd's last error. RustDesk lines carry the bytes in both directions, and RustDesk file deletes and renames get lines of their own.
- **"N using"**: the owner and Admin sharees see open desktops in the tunnel list, with the device account each one uses.
- **Live sessions** lists them and can end one; the person sees who ended it. Administrators have **All live sessions**.
- **Losing access ends the session.** Unsharing, a share expiring, a lower permission, a smaller account allow-list, a renamed or deleted device account, the feature turned off, a disabled account: Telepy checks right away, and again every 10 seconds. The session closes with `Telepy (access changed)`, the Logs line says why, and the person gets a notice.
- **Signing out ends it too.** When the browser sign-in that opened a desktop is signed out (from Your devices, by an administrator, or because the account was disabled), the desktop closes at once.
- Sessions also end when stopped from the server, and RDP / VNC ones after the site's idle timeout.
