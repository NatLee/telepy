# A device's network: `telepy vpn` and `telepy browse`

<p align="center"><b>English</b> | <a href="./cli-vpn.zh-TW.md">繁體中文</a> | <a href="./cli-vpn.ja.md">日本語</a></p>

Reaching the networks behind a device from your computer: the whole network with `telepy vpn`, or a browser that sits on the device's network with `telepy browse`. Installing and signing in are in the [CLI guide](cli.md), and how a target is written is at the top of [Everyday commands](cli-commands.md).

## A whole network (VPN)

```sh
telepy vpn box                                         # everything through the device: sites see its address
telepy vpn box 192.168.1.0/24                          # every machine on that network, by its own address
telepy vpn box --lan-only                              # the device's own networks Telepy knows (yours left out)
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan    # names under corp.lan too, found by the device
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan --dns-server 192.168.1.1   # …or asked of the network's DNS server
telepy vpn box 192.168.1.0/24 --no-carrier             # TCP and DNS only, and nothing runs on the device
telepy vpn box --check --probe 192.168.1.20:22         # try it first, without admin rights
```

`telepy vpn` makes the networks behind a device reachable from this computer until Ctrl+C: `ssh`, a browser, a database client or anything else that speaks TCP connects to `192.168.1.20` as if you were on that network. It adds a network device and routes on this computer, so it needs admin rights; the first run asks how you want to give them (more under **Admin rights** below).

**It leaves the device alone.** Nothing is installed, copied or run there: no shell, no script, no Python. Each connection is the same TCP forward the device's sshd already makes for `ssh -L` and `ssh -D`, so any sshd that allows TCP forwarding works (Dropbear on a router too), and the device's logs show one SSH login with forwards. sshuttle, the tool this resembles, runs a small Python program on the device. `telepy vpn` runs only Telepy's own carrier, when the device already has one (below), and only while the VPN runs; `--no-carrier` leaves even that out.

| | What happens |
| --- | --- |
| On this computer | a network device (`utun` / `tun`; on Windows a Wintun adapter named `telepy`) and a route per network; with `--dns-domain` also `/etc/resolver/<domain>` (macOS), that device's systemd-resolved settings (Linux) or a name resolution policy rule (Windows). Ctrl+C removes them all. If `telepy vpn` is killed instead (or the computer loses power), the network device and its routes go by themselves, and the next `telepy vpn` removes whatever else was left. |
| In between | one SSH connection through Telepy (`ssh -D` on 127.0.0.1). If it drops, `telepy vpn` reconnects after 1, 2, 4… up to 30 seconds, and the network device stays up meanwhile. Ended on Telepy's **Live sessions** page (by you or by someone who manages the tunnel), it stops instead: it says who ended it, takes the VPN down and exits 5. Nothing is revoked; the same command starts it again. When the connection was closed because your access was taken away, it stops with 4 and starting again is refused. |
| On the device | its sshd opens each connection, as the account you logged in with; and the carrier's `vpn-agent` when the device has one (not with `--no-carrier`), only while the VPN runs |
| Names (`--dns-domain`) | this computer answers a name under the domain with a stand-in address from 198.18.128.0/17; a connection to that address goes to the device by name, and the device's sshd looks the name up the device's own way (`/etc/hosts`, its DNS server…) |
| Names (`--dns-server`) | names under the domain are asked of that DNS server instead, over TCP through the device: real answers (every record type), and it works for a Mac device too |
| Connecting | the VPN connects from the device first and lets your program's connection through only once that worked, so a closed port answers "connection refused" at once instead of looking open |

**Admin rights.** Adding a network device and routes needs admin rights, and the first `telepy vpn` asks how it should get them. *Asked each time*: sudo asks for your password (macOS, Linux), or Windows shows its "allow this app" prompt; nothing is installed. *Touch ID* (macOS; offered, and the default, when this account has a fingerprint enrolled, so not on a Mac mini without a Touch ID keyboard): sudo takes your fingerprint instead; telepy turns that on for sudo on the whole Mac with one marked line in `/etc/pam.d/sudo_local`, so every use of sudo gets it, not only telepy. *The Telepy VPN service*: asked once to install it, never after that. `telepy config vpn-admin` shows the way in use and switches (`ask`, `touchid`, `password`, `service`), and `telepy doctor` lists it. Started as root or from an administrator terminal, `telepy vpn` asks nothing, and `--check` never needs any of this.

**The Telepy VPN service** (`telepy vpn-service install`, `remove`, or nothing for its status) is a small resident program that makes the network device for you: a system service on Windows, a LaunchDaemon on macOS, a systemd service on Linux. It starts with the computer, and the system starts it again if it is killed, so rights are never asked a second time. It runs its own copy of telepy in a folder only administrators can change (`C:\Program Files\Telepy`, `/Library/PrivilegedHelperTools/telepy-vpn`, `/usr/local/lib/telepy-vpn`), only the account that installed it can use it, and it carries one VPN at a time. It follows `telepy update`: the release goes to the service, which checks Telepy's signature itself and only moves to a newer version; a service that fell behind is caught up at the next `telepy vpn`. `remove` deletes the service, that folder and your key for it.

**On Windows.** The network device is made by `wintun.dll`, which sits beside `telepy.exe`: Wintun 0.14.1 from the WireGuard project, unchanged, under its own licence (`wintun-LICENSE.txt` in the release zip). It is not part of Telepy. When the file is missing (after a `telepy update` from a version older than this), `telepy vpn` takes it from the same signed Telepy release, and it checks the file's SHA-256 every time before loading it. Routes are added with `netsh`, and they go with the adapter when you press Ctrl+C or close the window. One VPN at a time.

Without networks on the command line, everything goes through the device, the internet included, as with most VPNs. `telepy vpn` says so when it starts; `--all` says the same thing in words. What that means for this computer is under **Everything through the device** below. (Up to v3.1.0 the default was what `--lan-only` does now. A script that relied on it needs that option, or its networks written out.)

**Only some networks.** Name them (`telepy vpn box 192.168.1.0/24`), or use `--lan-only` for the device's own networks Telepy learned from it. `--lan-only` leaves out any network this computer is on too (routing your own LAN away would cut it); name one to route it anyway. It covers only the networks the device's own interfaces are on. A device in a cloud network often reaches other subnets through its router: for those, write out every network you want instead of `--lan-only`, or let everything through. A network that contains the Telepy server itself is fine: the server's addresses keep their own path, so the VPN never routes its own connection into itself. Everything else, the internet included, still leaves from this computer, so a "what is my IP" site shows the same address as before; `telepy vpn` says so when it comes up.

**Everything through the device (the default, `--all`).** You leave through the device: sites see its address, a service that only lets that address in works, and so does every subnet the device can reach, not just the one its interface sits on. All of this computer's traffic then uses the device's connection, so its upload speed is your limit.

- Two routes (`0.0.0.0/1` and `128.0.0.0/1`) point at the VPN. Your default route is never touched, so a crash can't leave this computer without one, and Ctrl+C puts everything back.
- The Telepy server keeps its own path (one host route per address, looked up again every 30 seconds), because the VPN's own connection runs to it.
- Networks this computer is plugged into stay local: your printer and your router still answer.
- IPv6 is refused while it runs. Otherwise a computer with IPv6 would reach dual-stack sites from its own address, around the VPN. Programs fall back to IPv4 at once. When IPv6 is turned off on this computer (common in containers) there is nothing to refuse, and the VPN starts all the same. If IPv6 can't be taken in although this computer uses it, the VPN doesn't start and says why: sites that support IPv6 would see this computer's own address. `--keep-ipv6` starts it all the same, with IPv6 left on your own network.
- **Whoever connects to this computer still gets an answer.** A computer that also serves others would otherwise send its replies into the VPN, where they never arrive. The Telepy server itself is such a computer: every device's tunnel is a connection into it, the one this VPN rides included. So each address connected to a port this computer listens on gets a host route back the way it came: the ones already connected when the VPN starts, and new ones as they show up (a new caller's first connection takes about a second longer). While that route is there, this computer's own connections to that address stay outside the VPN too. It is removed ten minutes after the caller's last connection closes.
- Names are still looked up by your own DNS server when it is on your local network. A public DNS server (`1.1.1.1`) is reached through the device like everything else.
- A DNS server of your own network that sits behind your router (an office DNS server at a private address, say) is not something the device can reach. `telepy vpn` finds that out at the first lookup, which takes about six seconds, says so, and from then on that server keeps its own path outside the VPN.
- A DNS server the device can't ask for another reason (its network blocks it, or the server takes no lookups over TCP) is replaced by the device's own lookup: programs see stand-in addresses from 198.18.128.0/17, as with `--dns-domain`, and the name goes to the device when a connection is made. One line says so, and that server is tried again every five minutes. This needs a device whose sshd takes names, so not a Mac device without a carrier.

**The same network on both sides.** If the device's network is 192.168.1.0/24 and so is yours, routing it whole would cut your own network. `telepy vpn` leaves it out and routes the hosts Telepy knows there one by one instead (from `telepy lan scan` or `telepy lan add`), skipping the addresses that are your own computer, gateway or DNS server here. Name any other host yourself: `telepy vpn box 192.168.1.50`.

**Try it first (`--check`).** `telepy vpn box --check` starts nothing and needs no admin rights. It prints what would be routed, what is left out and why, and what keeps its own path, then opens the SSH connection and reaches a few hosts through the device: the ones a scan saw with an open port, plus any `--probe host:port`. If that works, so will the VPN; if not, the line says which host failed and how.

**Without an SSH key (`--over proxy`).** The VPN can ride Telepy's device proxy instead of your own SSH connection: `telepy vpn box --over proxy`. Each connection then goes to Telepy over the web port, and the device's sshd opens it as before, so nothing changes on the device. It needs `proxy:use` (and the device proxy turned on), not an SSH key; a tunnel token always goes this way, without the flag. Names under `--dns-domain` are looked up by Telepy the device's way, so a Mac device works without `--dns-server`. The device's carrier needs the SSH path, so it isn't used here. Telepy shows it as a proxy session on the tunnel, and the site's limit on connections at once applies (Site settings → **Device proxy** → **Connections per credential and tunnel**, 128 by default). `--check` works the same way.

TCP goes through, and so does DNS: a lookup sent to any DNS server behind the device (UDP port 53) is carried to it as TCP, which every DNS server also speaks. Without the device's carrier, ping and other UDP don't go through, because SSH carries TCP only; they get "packet filtered" at once instead of a silent timeout, and `telepy vpn` says so the first time. Names outside `--dns-domain` stay local. On a Mac device without a carrier `--dns-domain` needs `--dns-server`: Apple's sshd ends the whole SSH connection when asked to reach a name, so use the network's DNS server, addresses (`telepy lan ls box` lists them) or this computer's `/etc/hosts`. An idle connection stays open as long as both ends keep it (an SSH session left alone for an hour is fine). Access follows the same rules as `telepy ssh`: you need `tunnels:read`, your personal SSH key and an account you may use on the device, and the device's sshd must allow TCP forwarding (`telepy vpn` tells you when it doesn't). Telepy shows you as an SSH session on the tunnel while it runs.

**How connections end, and how many at once.** A connection your program closes is closed on the device right away. A half-close is passed on too, so a program that finishes sending and then waits for the answer gets it. Once one side has finished, the other may stay silent for two minutes before the VPN lets the connection go, the rule a Linux NAT router applies as well; a connection open both ways has no such limit. Every connection also takes a place in `ssh` on this computer. On macOS and Linux `telepy vpn` raises the number of files it and ssh may open, which leaves room for thousands. On Windows ssh can open 256 files and that number is fixed, so the VPN carries about 230 connections at once: past that a new connection is refused at once (one line says so) and gets through again as soon as others close. With `--over proxy` there is no ssh in the way, and the limit is the device proxy's (128 connections by default, a site setting). A connection whose far end never closes is kept by ssh itself until it does. If those fill ssh up and it stays full for 30 seconds, `telepy vpn` starts ssh again: the connections open through the VPN are cut at that moment, and programs reconnect. The device's SSH server has a limit of its own as well; when it is the one that is full, a line says so. With a carrier from v2.38.0 or newer on the device, connections don't go through ssh's forwarding at all, and none of ssh's limits apply: see below.

**The device's carrier: ping, UDP, and TCP in one session.** Devices added the automatic or web-port way (and those using the built-in SSH client) already have Telepy's carrier in the login account's `~/.ssh`. When the device has one, `telepy vpn` starts that carrier's `vpn-agent` for as long as the VPN runs, in a session of its own on the same SSH connection (on Windows, whose OpenSSH can't share a connection, a second one). It works only through that session's input and output, writes no files, needs no root, and ends with the session (Ctrl+C, a dropped connection, a killed `telepy`). `--no-carrier` leaves it out. It adds:

- **ping**, where the account may ping without root (Linux: `net.ipv4.ping_group_range`; macOS and Windows: always);
- **every kind of UDP** (NTP, SNMP, syslog, a LAN DNS server over UDP…), from the device's address;
- **names looked up by the device** for `--dns-domain`, also on a Mac device.
- **TCP connections inside that same session**, with a carrier from v2.38.0 or newer. They no longer each take a place in `ssh` on your computer or in the device's SSH server, so neither limit counts (the 256 files of ssh on Windows included). A connection is closed on the device the moment the VPN lets it go, even when its far end never closes. And one that can't be made says why: refused, no route from the device, or no answer. `telepy vpn` says "TCP connections … go through it" when this is in use; with an older carrier TCP stays on ssh's forwarding as before. When the device's sshd limits forwarding (`AllowTcpForwarding` off, or `PermitOpen` set), TCP stays on sshd's forwarding so those rules still decide, and one line says so; `telepy vpn` finds out at the start by asking the device to reach a port nobody uses.

Nothing is installed for it: when the device has no carrier, only the python3 helper some devices were set up with, or a carrier from before v2.18.0, `telepy vpn` says so and carries TCP and DNS through ssh as before. A device gets a current carrier when its service is set up again (the tunnel page's Device to Telepy tab). On this computer the engine reaches that session through a local port on 127.0.0.1 that only answers a one-time token kept in a file only you can read.

## A browser on the device's network

```sh
telepy browse ports box                        # what the device itself serves: ports and their URLs
ID=$(telepy browse box http://192.168.1.1/)   # a browser on the device's network (browser:use); prints its id
telepy browse text "$ID" --selector main
telepy browse shot "$ID" -o router.png
telepy browse click "$ID" --text "Status"
telepy browse type "$ID" "#q" "uptime" --enter
telepy browse go "$ID" http://192.168.1.1/logs
telepy browse ls
telepy browse close "$ID"
```

`browse` drives a **scripted browser**: a real Chromium that browses as if it sat on the device. It sees the device's LAN, its localhost and its public IP, so it can reach a router's admin page, an intranet dashboard, or a site that only allows that IP or region.

- One action at a time, each limited to 30 s.
- Each browser is a full Chromium and counts against your per-person session limit (**AI Sessions per User** in Site settings). It suits scripted checks, screenshots and small scraping jobs. It is not a crawler, and the server would like to keep it that way.
- Browsers close themselves when idle.
- Every action is in the AI activity log. Typed text is logged by its length only, unless you add `--show`.
- Tunnels that ask for step-up refuse them.
