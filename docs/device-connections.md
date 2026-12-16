# How the backend reaches devices

<p align="center"><b>English</b> | <a href="./device-connections.zh-TW.md">繁體中文</a> | <a href="./device-connections.ja.md">日本語</a></p>

This is the most technical of the user docs. It follows a connection from Telepy's backend to a device's sshd: which ways a device can come in, how the backend makes sure it is talking to the right machine, how it shares connections, which ports it uses, and what it leaves on the device.

It is written for admins who want to understand the moving parts, or who need to find out why something stopped working. If you came here with a problem, these sections are the usual suspects:

- Devices can't reach SSH because the web name sits behind Cloudflare or another web proxy: [A separate name for SSH](./device-connections-gateway.md#a-separate-name-for-ssh).
- Every device seems to come from your load balancer's address: [Behind an L4 proxy: PROXY protocol](./device-connections-gateway.md#behind-an-l4-proxy-proxy-protocol).
- A device's host key changed, or you see `device_claimed`: [Pinning the device's host key](./device-connections-identity.md#pinning-the-devices-host-key) and [One owner per machine](./device-connections-identity.md#one-owner-per-machine).
- A service on the device is marked "To change" or "Extra copy": [Names on the device](./device-connections-names.md#names-on-the-device).

This guide is split into four pages. This one keeps the big picture, the ports, what isn't done yet and the tests; the rest moved to:

- [The way in: from device to gateway](./device-connections-gateway.md): the SSH port, the web port, the automatic way, the built-in client, your own carrier, PROXY protocol.
- [Keys, machine identity and shared connections](./device-connections-identity.md): tunnels recognised by their key, host-key pinning, one owner per machine, service keys, the shared connection.
- [What Telepy leaves on the device](./device-connections-names.md): the install id, surveys, renaming without going offline, extra copies.

## The big picture

![The path of a terminal session: browser, Telepy, the device's sshd](images/en/terminal-flow.png)

The device side is plain OpenSSH. With its tunnel key, the device runs `ssh / autossh -NR '*:0:localhost:22' telepy@<server> -p 24242`.

- Current scripts always ask for `-R 0`. The gateway recognises the tunnel by its key and picks the number itself (see [The tunnel is identified by its key](./device-connections-identity.md#the-tunnel-is-identified-by-its-key)).
- The scripts pin the gateway's host key with `StrictHostKeyChecking=yes` and `HostKeyAlias=telepy-<host>-<port>`. Older scripts that carry a port number keep working.
- On networks that only let web ports out, the very same SSH travels inside a WebSocket (see [The web port](./device-connections-gateway.md#the-web-port-websocket)).

On the server, the connection lands on the gateway, an SSH server built into the backend process. (It used to be a separate OpenSSH container.)

```
Device
  sshd :22
     ▲
     │ ssh -NR with the tunnel key; every channel inside the tunnel is attached to localhost:22
     ▼
Telepy backend (one process)
  gateway :2222 (public 24242)
     │ forward table: reverse_port → this device's connection (no local port is bound)
     │
     ├─ connection pool: one SSH connection per device + OS account
     │    ├ web terminal: one PTY channel per tab
     │    ├ file manager / SFTP: one shared sftp channel (exec fallback: one channel per command)
     │    ├ remote browser: built-in SOCKS5, one direct-tcpip per CONNECT
     │    └ LAN host hop: one direct-tcpip (the last hop is still OpenSSH)
     ├─ AI sessions, LAN scans: their own connection each (channels still opened inside the backend)
     └─ laptops: ssh -W <tunnel name>:22 telepy@server (user key) → a channel
```

Whichever path a feature takes, it ends in **one SSH login to the device's sshd**. The backend logs in with the tunnel's own service key (see [One service key per tunnel](./device-connections-identity.md#one-service-key-per-tunnel)); a laptop logs in with the user's own key.

| Feature | How it reaches the device |
|---|---|
| Device → server | `ssh -NR` (`-R 0`) to the gateway inside the backend; can also be wrapped in a WebSocket at `/ws/gateway/` |
| Web terminal | A PTY channel on a shared connection. Tabs and the file manager for the same device and account share **one** SSH login |
| File manager / SFTP | SFTP REST and every file manager share **one** sftp channel on that connection. Without an sftp subsystem, the file manager runs `ls -la` over an exec channel |
| Remote browser | The backend's own SOCKS5 proxy (CONNECT only); each CONNECT is a direct-tcpip channel on the shared connection |
| LAN host terminal | A direct-tcpip channel on the shared connection, handed to OpenSSH through a one-shot local entry point. The last hop is OpenSSH, so it can ask for a password |
| Device key lists | Borrow a connection from the same pool and read / write `~/.ssh/authorized_keys` over SFTP |
| Laptop | `ProxyCommand ssh -W` through the gateway |

Before the Rust backend, every one of these went through the OpenSSH container, and every file operation started its own `ssh` or `scp`: two SSH hops each time.

## Ports: where they're used, and can they run out?

| Port | What it is for | How many | Can it run out? |
|---|---|---|---|
| 24242, 8787 | Public: device tunnels and the web UI (devices on the web port use 8787 too) | Fixed | No |
| `reverse_port` | One **number** per tunnel; the gateway files the device's forward under it. **No local port is bound** | 1 per tunnel | The number space allows about 64,500 tunnels |
| SOCKS port | One per remote-browser session; the browser container connects in, and only its address is accepted. Chromium's SOCKS takes no credentials, so one can't be shared | Up to the session cap | No |
| LAN host one-shot entry | For each LAN host terminal, `127.0.0.1:<ephemeral port>` waits for one connection (closed after 30 seconds if nobody comes) | Open LAN terminals | No |
| Remote desktop call-back port | One one-shot listener per RDP / VNC session (random port, accepts only guacd's address). When guacd connects, it is joined to the device's direct-tcpip and the listener closes | Open desktop sessions | No |

The backend never goes through loopback TCP to reach a device, so there are no ephemeral ports to run out of and no TIME_WAIT pile-ups. `reverse_port` is only a number, so it can't collide with anything in the container; handing one out just means skipping numbers already taken.

## Not done yet

- **AI sessions and LAN scans still open their own connection.** One AI session runs up to 4 channels at once (commands and interactive shells share them) plus SFTP, so counting it as a single session would make the pool underestimate the device's MaxSessions use. It already opens its channels inside the backend, with no port involved, so sharing a connection would save just one handshake. It hasn't been moved.
- **The `reverse_port` ceiling.** Tunnels are identified by their key, the number a device asks for in `-R` doesn't matter, and laptops use `ssh -W <tunnel name>:22`. But `reverse_port` is still an internal 16-bit number per tunnel. Past about 60,000 tunnels it has to widen to a bigger integer: a change to the type and the allocator only, with nothing to change on devices or laptops. It is a problem we'd be delighted to have.

## Tests

<details>
<summary>What the end-to-end tests cover (for contributors)</summary>

Every SSH path here is tested end to end on the SSH lab in `tests/common/lab.rs`: a real gateway, sshd machines and real OpenSSH clients. New SSH paths are built on it too.

- `tests/terminal_e2e.rs`:
  - PTY and echo (multi-byte characters included), resize sent as window-change, binary pong.
  - Five independent tabs; closing one leaves the rest working.
  - Tabs share one login, and a third tab still opens with MaxSessions 2.
  - Tabs close when the device drops and reopen after it reconnects; offline answers 4005 straight away.
  - The LAN host hop; the file manager's SFTP and exec fallback share the connection.
- `tests/socks_e2e.rs`:
  - A real SOCKS5 CONNECT through the device to a service on its LAN, several at once, and an unreachable target.
  - The proxy port closes after stop; `device_offline` when offline.
  - A fake macOS device that drops the connection on a direct-tcpip to a name, like Apple's crash: CONNECT by name still works, and a terminal tab on the same connection stays alive.
- `tests/device_pool.rs`:
  - Connection and sftp channel sharing, counted from the device sshd's logins and sftp start-ups.
  - A second connection when MaxSessions is below 8; leases take no slot.
  - A broken shared sftp is replaced and an unused one closed; the file manager swaps in its own.
  - A refused sftp subsystem leaves no channel behind on the device.
  - Device reconnect, idle reclaim, and a connection in use is not reclaimed.
- `tests/ssh_topology.rs`: several users and OS accounts on one device, multi-hop paths, and a sharee with no allowed account.
- `tests/gateway_ws.rs`: a device connecting through `/ws/gateway/`, with the real `telepy-ws.py` as ProxyCommand.
- `tests/proxy_protocol.rs`: the PROXY header from an L4 proxy (the lab sets the proxy address with `Lab::start_with(|config| …)`).
- `tests/key_identified.rs`, `tests/tunnel_delete.rs`: tunnels identified by key, and what delete finds on the device.
- `tests/host_keys.rs`: host-key pinning.
- `tests/laptop_device_host_key.rs`: the laptop side, with a fake sshd and a comparison with the old config.
- `tests/machine_identity.rs`: pointing a tunnel at someone else's machine, two ways around the rule, your own second tunnel, release after delete.
- `tests/join_api.rs`: refusal at registration, the same-machine note, the immediate pin.
- `tests/rest_api.rs`: device key de-duplication.
- `tests/tunnel_service_keys.rs`: a new device trusts only the tunnel key, an older device migrates, the wait for every tunnel on the same machine, removal on delete.
- `tests/device_install.rs`: a real `/bin/sh` device, with a real reconnect loop as the old service and fake `crontab` / `ssh` in `<home>/bin`.
  - The forward is never released during a rename, and a new service that can't connect is undone.
  - A deleted tunnel's leftover loop is found as an extra copy, traced through the ledger, and removed without a drop.
  - The planner and the naming code have unit tests of their own.

</details>
