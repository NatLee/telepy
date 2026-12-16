---
paths:
  - "src/backend-api/src/gateway/**"
  - "src/backend-api/src/monitor/**"
  - "src/backend-api/src/tunnel_name.rs"
  - "src/backend-api/src/tunnel_service.rs"
  - "src/backend-api/src/ws/gateway.rs"
  - "src/backend-api/src/ws/tunnel_connection.rs"
  - "src/backend-api/src/db/tunnel_sessions.rs"
  - "src/backend-api/src/db/tunnel_keys.rs"
  - "src/backend-api/src/db/keys.rs"
  - "src/backend-api/src/db/host_keys.rs"
  - "src/backend-api/src/ssh/tunnel_keys.rs"
  - "src/backend-api/src/ssh/host_keys.rs"
  - "src/backend-api/src/api/host_keys.rs"
  - "src/backend-api/src/api/user_keys.rs"
  - "src/backend-api/src/api/reverse_keys.rs"
  - "src/backend-api/src/api/logs.rs"
  - "src/backend-api/tests/gateway_*.rs"
  - "src/backend-api/tests/tunnel_names.rs"
  - "src/backend-api/tests/tunnel_connections.rs"
  - "src/backend-api/tests/key_expiry.rs"
  - "src/backend-api/tests/tunnel_health.rs"
  - "src/backend-api/tests/tunnel_service_keys.rs"
  - "src/backend-api/tests/host_keys.rs"
  - "src/backend-api/tests/proxy_protocol.rs"
  - "src/backend-api/tests/laptop_device_host_key.rs"
  - "src/frontend/src/lib/tunnelName*.ts"
  - "src/frontend/src/lib/tunnelHealth*.ts"
  - "src/frontend/src/lib/keyExpiry*.ts"
  - "src/frontend/src/lib/gatewayLogs*.ts"
  - "src/frontend/src/components/logs/**"
  - "src/frontend/src/components/tunnels/TunnelNameHelp.tsx"
  - "src/frontend/src/components/tunnels/TunnelConnections.tsx"
  - "src/frontend/src/components/tunnels/DeviceHostKeySection.tsx"
  - "src/frontend/src/components/tunnels/HostKeyAlert.tsx"
---

# SSH gateway, tunnel names, keys, health

Covers: Gateway, tunnel names, connection history, key expiry, tunnel health, per-tunnel service keys, host-key pinning.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `gateway-tunnel-names.md` | Tunnel names |
| `gateway-history.md` | Connection history and uptime |
| `gateway-key-expiry.md` | Personal key expiry |
| `gateway-preauth.md` | Before authentication |
| `gateway-service-keys.md` | Per-tunnel service keys |
| `gateway-host-keys.md` | Device host-key pinning |

Kept by every file here: a new event that a client can cause before it has authenticated goes through `Gateway::preauth_event` (`gateway-preauth.md`; `expired_key`, `failed_publickey` and `proxy_unlisted` are older and still call `event`).

- **Keys are matched case-sensitively (`db::tunnels::key_pattern`, test `a_key_that_differs_only_in_letter_case_is_another_key` in `tests/key_identified.rs`):** every "whose key is this" lookup (`by_key_prefix`, `user_key_owner(s)_by_prefix`, `tunnel_by_key_prefix`, …) is `key GLOB '<type base64>*'`, never `LIKE` — SQLite's `LIKE` ignores ASCII case, base64 does not, and an RSA public key can have letters' case flipped until its modulus is one an attacker holds a private key for. A new key lookup uses `key_pattern` too.
- **SSH gateway (`gateway/`):** the backend listens on 2222 (published as `REVERSE_SERVER_SSH_PORT`) with the host keys from `ssh/ssh_host_keys`. Only public-key auth (tunnel / user keys from the DB) and `tcpip-forward` are accepted — the service key is deliberately **not** accepted (the backend reaches devices in-process; that key sits in every device's `authorized_keys`), a tunnel key may only forward its own port and a user key only ports of tunnels the user owns; `tcpip-forward` only records port → connection — **nothing is bound on the host**, `reverse_port` is just a number; **a tunnel key identifies its tunnel** (test `tests/key_identified.rs`): whatever number the device asks for in `-R` (0 included) the forward is registered under the tunnel's own `reverse_port`, which is also the number the device is told (a user key still has to ask for the number of a tunnel it owns); **a key may be both its owner's tunnel key and their personal key** (the computer they work from is also a device; test `tests/own_device_key.rs`): `identify` then returns `Identity::Tunnel { person: true }` (only when the personal key is the same user's, unexpired, the account active and `keys.personal` on) — forwards follow the tunnel's rule, while the greeting, `direct-tcpip`, laptop presence, step-up and `last_used_at` go through `Identity::person()`; across users a key is never shared; `direct-tcpip` accepts `<tunnel name>:<any port>` as well as `localhost:<number>` (names are unique; matched **ignoring case** because OpenSSH lowercases `HostName` before ProxyCommand's `%h` — `gateway::port_by_name`: the exact match first, then the first case variant this identity may reach, else the exact / only one so the refusal is logged on it; test `a_tunnel_name_with_capitals_survives_ssh_lowercasing_it`), and the generated ssh config's device stanza is `HostName <tunnel name>` / `Port 22`; everything the backend does on a device opens a forwarded-tcpip channel in-process (`Gateway::open_stream`) and, except AI sessions and LAN scans (their own connection via `ssh::device::connect`), runs over `ssh::pool`: one connection per (tunnel, OS account), idle 5 min; **only session channels count** (that is all MaxSessions limits): ≤ 8 per connection via `session_channel` — web terminal tabs, exec (file-manager fallback, desktop screens), device key lists and the macOS resolver's lookups — and a MaxSessions refusal teaches that connection a lower limit for `RELEARN` (2 min); direct-tcpip users (remote-browser SOCKS, desktop / RustDesk, the LAN hop) hold a transport lease from `acquire` that takes no slot; SFTP REST and every file manager share **one** sftp channel per connection (`pool.sftp`, one slot) — except bulk transfers (downloads, zips, upload parts ≥ 1 MiB), which open their own short-lived one (`pool.bulk_sftp` → `TransferSftp`, falls back to the shared one) with a 120 s per-request limit (`BULK_REQUEST_TIMEOUT`: russh-sftp's deadline starts at *send*, so 16 pipelined ~255 KiB reads timed out at the default 10 s on device links under ~3 Mbit/s — measured: 12 MB at 200 KB/s died after 2 MB; and listings no longer queue behind them), replaced when `ssh::sftp_watch` sees it closed or with requests unanswered for 15 s (the device's sftp-server answers one request at a time), closed after 5 min unused; the file manager renews it on a failed listing. A bare `russh::Channel` sends no close when dropped — close it yourself (a `ChannelStream` does). **direct-tcpip targets that are names go through `ssh::resolve` first**: Apple's sshd-session aborts on a hostname direct-tcpip and drops the whole connection (every channel on the pool with it), so on Darwin devices (`uname -s`, once per connection) the name is resolved on the device with `/usr/bin/dscacheutil` and the channel opened to the IP — never send a name to a Mac; other OSes get the name as before. See "Macs and host names" in `docs/device-connections-identity.md`. `direct-tcpip` serves the generated ssh config's `ProxyCommand ssh -W` for user keys. **No shell:** a tunnel key's session channel is refused; a personal key gets ≤ 2 session channels per connection that only print a greeting (`gateway/greeting.rs`, pure: the user's language, how to reach devices — `ssh <device>` / `telepy ssh <tunnel>` — and up to 8 reachable devices by the `can_reach_device` rule; Tapi in colour with a pty, plain text for exec) and exit 1 — nothing is ever run, the exec command is ignored; subsystem (sftp), x11, env and agent requests fail (test `tests/gateway_greeting.rs`). **PROXY protocol (`gateway/proxy_protocol.rs`; test `tests/proxy_protocol.rs`):** from `GATEWAY_PROXY_PROTOCOL_FROM` (IPs / CIDRs) the header is **optional and auto-detected**: the gateway peeks at the first byte (`P` / `\r` = v1 / v2 header, SSH always starts with `S`; nothing within 5 s = a client waiting for our banner, treated as direct), reads the header byte-exactly before SSH, and its source replaces the peer everywhere (events, endpoint, presence); `UNKNOWN` / `LOCAL` keep the peer; a malformed header = `refused_proxy` event, a connect-and-close (health check) is dropped silently. Every other source never has a header read (never trust one from unlisted peers — anyone could claim any IP, defeating the IP-change alert). **Finding the sources (`gateway/peers.rs`, `api/address_sources.rs`; test `an_unlisted_proxy_is_recognised_but_never_trusted`):** the gateway counts, per raw peer address since start (memory, ≤ 512, stalest dropped), connections that sent data and how many began with a PROXY header — listed sources from the existing peek, unlisted ones through `FirstRead` (sees the first chunk once, detection only; russh accepts nothing before a client's banner, so an unlisted proxy's connections fail at the handshake) — and writes `proxy_unlisted` (at most hourly per address, a Logs "needs attention" kind). `GET /api/site/address-sources` (superusers, 403 `admin_only`) → `{since, peers [{ip, scope, connections, proxy_headers, first_at, last_at, last_header_at, listed}] (header senders, internal and listed addresses; other public ones only counted in `other_public`), presets [loopback | private | cloudflare (`server_settings::CLOUDFLARE_RANGES`)]}`. The Server tab's field is `components/settings/AddressOptions.tsx` `ProxySourcesControl` (seen addresses with advice add / trusted / idle / internal and one-click add, presets; pure `lib/proxySources.ts`); `ClientIpHeaderControl` does the same for `client_ip_header` from the address check's `headers` plus `lib/clientIpHeaders.ts` (who sends which header; its test reads `CANDIDATE_HEADERS`). Both only fill the input; `.env` locks them but the observations stay. `Lab::start_with(|config| …)` sets it in tests. Device-side scripts are unchanged.
- **Tunnel health (`monitor::health`, after Cloudflare's healthy / degraded / down / inactive; test `tests/tunnel_health.rs`):** `online` = forward up and the device's sshd banner comes back through it; `degraded` = forward up but `DEGRADED_AFTER` (2) probes in a row failed (`StatusState::record_probes` counts per port, reset on success) — sshd stopped, firewalled or hung behind a live tunnel; `offline` = connected before, no forward now; `never` = no connection on record (`telepy_tunnel_endpoint` ∪ forward/disconnect gateway events, because the endpoint table is newer than some tunnels). List items carry `health` and `last_seen_at` (time only, no IP, so every viewer gets them). The gateway writes `degraded` / `recovered` events (Logs page badges) and the runner pushes `UPDATE-TUNNEL-HEALTH {tunnel_id, port, health}` to the tunnel audience; MCP `tunnel_status` returns `health`. Frontend: `lib/tunnelHealth.liveHealth` merges the fetched `health` with the live `portsMap`; `TunnelStatusPill` / `StatusDot` (dot: solid green / amber / grey, dashed ring for never), `TunnelLastSeen`, open buttons look offline while degraded, a warning toast when a tunnel degrades.
