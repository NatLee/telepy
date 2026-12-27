# The way in: from device to gateway

<p align="center"><b>English</b> | <a href="./device-connections-gateway.zh-TW.md">繁體中文</a> | <a href="./device-connections-gateway.ja.md">日本語</a></p>

Part of [How the backend reaches devices](./device-connections.md). This page covers the ways a device can come in: the SSH port, SSH inside a WebSocket on the web port, the automatic choice between them, the built-in client, a carrier of your own, and an L4 proxy in front. How the backend then recognises the tunnel and the machine is in [Keys, machine identity and shared connections](./device-connections-identity.md).

## How a device reaches the gateway

![How your computer reaches Telepy, next to how the device connects](images/en/transport-info.png)

A device can come in on the SSH port, on the web port inside a WebSocket, or try the SSH port first and fall back to the web port. Whatever the way in, the SSH inside is the same, with the same keys and rules.

### The SSH port

This is the default. Devices connect to `REVERSE_SERVER_SSH_PORT` (24242; 2222 inside the container).

The name they dial is `SSH_SERVER_DOMAIN`, which you can also set under Site settings → Server → "SSH host". Left empty, it is the same name as the web UI.

### A separate name for SSH

![Why SSH can need its own name](images/en/ssh-host.png)

When the web name sits behind a proxy that only carries web ports (Cloudflare's orange cloud, another CDN, an HTTP load balancer), that name can't reach the SSH port. Give SSH its own name that goes straight to the server.

- The known_hosts alias (`telepy-<domain>-<port>`) keeps using the web domain, so changing the SSH host doesn't make Telepy look like a different server.
- Devices already installed keep dialling the name they were set up with.
- The settings page looks up both names and recognises Cloudflare's addresses. It can't recognise other proxies. `doctor`'s `ssh_host` check does the same.

The SSH name should not serve the web UI. When `PUBLIC_URL` is set and the SSH host is a different name:

- a sign-in that arrives under the SSH name is answered with 421 (`ssh_host`), and the frontend shows a page pointing back to the proper address;
- the settings page won't save the name you are browsing on, because that would lock you out.

This catches wrong addresses and configuration mistakes. It doesn't stop a forged `Host` header; for that, lock the origin so that only the proxy can reach it.

### The web port (WebSocket)

For networks that only let web ports out: corporate networks, hotels, 4G routers.

The device's ssh gets `ProxyCommand ~/.ssh/telepy-<install id>-ws.sh`. That small wrapper runs a **carrier**, a program that wraps ssh's bytes in binary WebSocket frames and sends them to the web port.

Inside is the very same SSH session: the same host key, the same key login and forward rules. Nothing extra is trusted, and there is no separate auth message, because authentication happens in the SSH inside.

Every new device gets it: the wizard and the one-command join always install the automatic way, and there is nothing to choose. What got installed shows up on the tunnel page's Device to Telepy tab as the `carrier` fact: `binary <target>`, `python3` or `none`.

#### Which carrier a device gets

1. **The prebuilt `telepy-carrier`** (preferred): a static Rust binary, built on every release for x86_64, aarch64, armv7 and armv6 Linux, macOS and Windows.
2. **`python3` with `telepy-ws.py`** (standard library only, served at `GET /api/join/telepy-ws.py`): for CPUs without a prebuilt binary, such as MIPS routers.

The join script's `--carrier binary|python` forces one or the other.

How the binary gets to the device:

- The device downloads it from your own server at `GET /api/join/carrier/<target>` and checks it against the sha256 the server publishes at `…/sha256`.
- When the server fetches it from a release, it checks the release's archive against `SHA256SUMS`, which it accepts only with a valid `SHA256SUMS.sig` from a Telepy release key, and unpacks the carrier. The sha256 it publishes is the unpacked file's, so you won't find it in `SHA256SUMS`.
- The server fetches a platform from the release page the first time a device asks for it, and caches it in `CARRIER_DIR` (`<DATA_DIR>/carriers`). `telepy-server fetch-carriers` fills the cache in advance.
- With the site setting "Keep device carriers up to date" (on by default), the server checks the release page once a day, replaces older copies in the background, and tells every admin and the site-wide webhooks (`carriers.updated` / `carriers.update_failed`).
- Server health → Companion services → Device carriers shows each platform's version and lets you update by hand.
- With "Update carriers on devices" (also on by default), devices that already have a carrier get the newer one too: once a day, while the device is online, the server sends it over the device's current connection (no SFTP, and the device needn't reach the web port), checks its sha256, runs it once and only then renames it into place. The running copy carries on and the next reconnect uses the new one. Only the file Telepy installed is touched, it is never replaced by an older version, and a file whose version can't be read is left alone. The python3 carrier is put back to the server's copy when it differs. On Windows, which won't replace a running program, the running copy is renamed aside first and the launcher deletes it once its connection has ended. The tunnel page's **Device to Telepy** tab shows the device's carrier, the last result and a **Check for an update** button.

Both carriers go through an HTTP CONNECT proxy when the device has one (`HTTPS_PROXY` or `--proxy`; `NO_PROXY` is honoured). The join script bakes the proxy from its own environment into the wrapper, because services don't get an environment of their own.

#### What the gateway sees

- The source IP comes from `X-Forwarded-For`. Which entries count as proxies is set by Site settings → Server → "Trusted proxies" (or `TRUSTED_PROXY_HOPS`); the default `auto` treats every internal address at the right end as a proxy. Traefik itself only keeps the header when it comes from a proxy listed in `TRUSTED_PROXY_IPS` (`.env`); from anyone else it is replaced with the address Traefik saw, so a client cannot write its own.
- The port is recorded as 0. The connection info, the `accepted` event and the tunnel list's `endpoint.transport` say `websocket`.
- The connection cap (`GATEWAY_MAX_CONNECTIONS`) counts both entry points together.
- Connections that haven't logged in yet have an allowance of their own, also shared by both entry points: 64 at once from one source address and 1,024 over all sources (an IPv6 /64 counts as one source). Past half of the overall number the gateway drops new ones at random, more the fuller it gets, the way sshd's `MaxStartups` does; a device that retries still gets in. A connection that sends nothing is closed after 20 seconds. Once a device has logged in it no longer counts here, so a crowd knocking on the port can't push connected devices out or keep them from reconnecting. The Logs page lists only the first few of such attempts per address each minute and sums the rest up in one line.

#### Laptops on the web port

Laptops come in the same way, with nothing to choose. Every install command the web shows (the SSH config dialogs, the Commands page's setup steps) first saves this computer's prebuilt `telepy-carrier` as `~/.ssh/telepy-carrier` (on Windows `%LOCALAPPDATA%\telepy\telepy-carrier.exe`, a folder it adds to your PATH, since Windows' ssh understands neither `~` nor `%d` in a ProxyCommand: the block you paste by hand names just `telepy-carrier`, while the one command writes the full path), checks that it runs, and only then writes the config; the server block's ProxyCommand runs it with `--tcp`, so it tries the SSH port first and takes the web port when that doesn't answer. No python3 is needed. If the carrier can't be fetched, the command leaves the config exactly as it was. The telepy CLI's `config install` writes the same thing with `telepy` itself as the carrier.

`telepy ssh / scp / sftp` don't use this helper: `telepy` itself is their ProxyCommand, and it does the same thing, the SSH port first and the web port when that doesn't answer (see [Web port or SSH port](./cli-commands.md#web-port-or-ssh-port)).

### Automatic: SSH port first

`transport: auto` is the default in the wizard and in the one-command join.

- The carrier gets `--tcp <SSH host>:<port>`. Each connection tries the SSH port directly first, and only counts it once the gateway's `SSH-` banner arrives.
- If that fails (a firewall, or a web name behind a proxy that only carries web ports), it falls back to the WebSocket.
- A working WebSocket is remembered for 30 minutes (a small file in the temp directory). After that, the SSH port is tried first again.
- On the WebSocket, the SSH port is tried again during the connection's first 10 minutes or so (after 10 s, 30 s, 70 s and so on, six tries). Once it answers, the carrier ends the connection and forgets the WebSocket, so the service reconnects over the SSH port a few seconds later. Why: right after a server restart, its SSH port can open a few seconds after its web port (port publishing in front of a container lags behind the containers' own network). A device that reconnects in that gap would otherwise stay on the slower way until its connection next drops. After those tries it stops, so a connection in use is never cut later.
- Which way it took is written to stderr, which ends up in the service's log.
- A device with no carrier at all (no prebuilt binary for its CPU and no python3) uses only the SSH port, and the join says so.

The one-command join uses `--auto` and reports what it actually installed at registration (`facts.transport`, `facts.carrier`). Telepy stores that as the tunnel's way in (`way_in`).

### Switching a device that is already installed

A device keeps the way in it was set up with. Devices installed before every device became automatic may still use one port only; the tunnel's owner and Admins do that on the **Device to Telepy** tab of the tunnel's page (click the tunnel's name in the list). Other ways there: **Way in** in the tunnel's ⋯ menu, and the popover of the SSH / SSH over WSS badge on the tunnel list. The device has to be online.

The tab shows the way it was set up with, how it is connected right now and the two-lane diagram lit by that: an automatic device that is on the web port at the moment gets its SSH lane drawn blocked. Everyone who can see the tunnel sees this part; only owners and Admins get the button and the "On the device" section below it.

- A device on one port only gets **Switch to automatic**. There is no way back to one port from the web; the install script's `--via-ssh` / `--via-web` are for running it by hand.
- A device already on automatic gets **Reinstall**: the new service dials the server's current SSH host with the current helper. That is handy after changing the SSH host, or to pick up a newer carrier.
- It is make-before-break. The new service starts next to the old one under a new install id, and takes over only once Telepy has logged in through it. Then the old one and its helper files are removed.
- If the new service can't connect, Telepy removes the new service again and nothing changes. Trying is safe, just slightly slower than not trying.
- **How does it connect?** opens a diagram of both paths. Two "what if" switches block the SSH port or the web port, and the diagram shows where the device ends up. The same dialog opens from the SSH / SSH over WSS badge on the tunnel list.
- It works wherever Telepy understood the service running the tunnel: systemd, launchd, a reconnect loop, OpenWrt's procd, and on Windows the one-command join's task that starts at boot. A Windows install that starts at sign-in (added from a normal window) and a hand-written line in `/etc/rc.local` are listed but not switched: the first would have to start inside the person's own sign-in, which Telepy can't reach, so run the one command again on the PC (from a window opened as administrator it starts at boot, and can be switched after that).

### The built-in client

Some devices have no OpenSSH client (stock OpenWrt only has Dropbear's dbclient), or no SSH client at all. There, the same `telepy-carrier` binary runs the whole tunnel itself, and dbclient does on a CPU Telepy builds no carrier for. The one-command join picks it (`--client builtin`) when the device has no OpenSSH client:

```
telepy-carrier tunnel --identity <key> --known-hosts <file> --server <SSH host>:<port> [--ws <url>] --forward 0:<sshd>
```

- It speaks SSH to the gateway on its own: host keys pinned, key login, `tcpip-forward` 0.
- It connects every channel the gateway opens to the device's sshd.
- It keeps its own 30-second keepalive, and exits when the link drops so the service manager restarts it.
- The way in (SSH port, web port or automatic) and the CONNECT proxy work as above. The service runs `~/.ssh/telepy-<install id>-ws.bin` directly.

Details and limits are in [device-join](device-join.md#1b-the-built-in-ssh-client-telepy-carrier-tunnel).

### Bring your own carrier

Telepy's carriers are helpers, not requirements. Any program that turns ssh's stdin / stdout into a TCP connection to the gateway can be a device's `ProxyCommand`.

For networks that even the web port can't cross as is (SNI-based filtering, throttled TCP), a general-purpose tunnel such as [wstunnel](https://github.com/erebe/wstunnel) does the job without any change to Telepy:

1. Run `wstunnel server` as one more container on the backend's network, with `--restrict-to backend:2222` (and a secret path through `--restrict-http-upgrade-path-prefix`).
2. Route one path to it in Traefik.
3. Give the device `ProxyCommand wstunnel client -L stdio://backend:2222 wss://<host>/<path>`.

The SSH inside is still Telepy's: the same keys, host-key pinning and forward rules.

What you give up:

- The gateway sees the wstunnel container as the peer, so the device's public address only shows up later, from the daily probe.
- The way-in badge reads SSH instead of SSH over WSS.
- The Device to Telepy tab knows nothing about a service you installed by hand.

What you must get right:

- A wstunnel server allows everything by default. Without `--restrict-to` it is an open relay into the compose network, guacd and the remote browser's session manager included.
- Telepy neither ships nor manages it. wstunnel's protocol changes between major versions, so the client on every device has to move with the container.

### Behind an L4 proxy: PROXY protocol

When an L4 proxy sits in front of the gateway (nginx stream, HAProxy `mode tcp`, a cloud NLB), every connection seems to come from the proxy.

List the proxy under Site settings → Server → "PROXY protocol sources for the SSH gateway", or in `GATEWAY_PROXY_PROTOCOL_FROM` in `.env`:

- IPs or CIDRs, separated by commas or spaces. Empty means off.
- If `.env` sets it, `.env` wins and the page locks the field.
- The source in the proxy's v1 / v2 header then replaces the peer everywhere: events, endpoint, who is using the tunnel, IP-change alerts.

How the gateway handles it:

- **Optional and auto-detected**: the gateway peeks at the first byte. SSH always starts with `S`, a PROXY header with `P` or `\r`. If nothing arrives for 5 seconds, the peer is treated as a direct client waiting for the banner.
- **Byte-exact**: reading stops at the end of the header and never touches the SSH after it, so a wrong setting never locks out a device that connects directly.
- v1 `UNKNOWN` and v2 `LOCAL` keep the peer. A malformed header, or one not finished within 5 seconds, is refused and logged as a `refused_proxy` event. A connect-and-close (a health check) isn't logged.
- **Unlisted sources never have a header read.** Otherwise anyone could claim any IP, and the IP-change alert would mean nothing.

Scripts on the device need no change.
