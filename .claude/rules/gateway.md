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
  - "src/backend-api/tests/tunnel_left.rs"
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
| `gateway-closing.md` | Closing a connection |
| `gateway-service-keys.md` | Per-tunnel service keys |
| `gateway-host-keys.md` | Device host-key pinning |
| `gateway-proxy-protocol.md` | PROXY protocol, finding the sources |

Kept by every file here: a new event that a client can cause before it has authenticated goes through `Gateway::preauth_event` (`gateway-preauth.md`; `expired_key`, `failed_publickey` and `proxy_unlisted` are older and still call `event`).
- **Keys are matched case-sensitively (`db::tunnels::key_pattern`, test `a_key_that_differs_only_in_letter_case_is_another_key` in `tests/key_identified.rs`):** every "whose key is this" lookup (`by_key_prefix`, `user_key_owner(s)_by_prefix`, `tunnel_by_key_prefix`, …) is `key GLOB '<type base64>*'`, never `LIKE` — SQLite's `LIKE` ignores ASCII case, base64 does not, and an RSA public key can have letters' case flipped until its modulus is one an attacker holds a private key for. A new key lookup uses `key_pattern` too.
- **SSH gateway (`gateway/`):** the backend listens on 2222 (published as `REVERSE_SERVER_SSH_PORT`) with the host keys from `ssh/ssh_host_keys`. Only public-key auth (tunnel / user keys from the DB) and `tcpip-forward` are accepted — the service key is deliberately **not** accepted (the backend reaches devices in-process; that key sits in every device's `authorized_keys`), a tunnel key may only forward its own port and a user key only ports of tunnels the user owns; `tcpip-forward` only records port → connection — **nothing is bound on the host**, `reverse_port` is just a number; **a tunnel key identifies its tunnel** (test `tests/key_identified.rs`): whatever number the device asks for in `-R` (0 included) the forward is registered under the tunnel's own `reverse_port`, which is also the number the device is told (a user key still has to ask for the number of a tunnel it owns); **a key may be both its owner's tunnel key and their personal key** (the computer they work from is also a device; test `tests/own_device_key.rs`): `identify` then returns `Identity::Tunnel { person: true }` (only when the personal key is the same user's, unexpired, the account active and `keys.personal` on) — forwards follow the tunnel's rule, while the greeting, `direct-tcpip`, laptop presence, step-up and `last_used_at` go through `Identity::person()`; across users a key is never shared; `direct-tcpip` accepts `<tunnel name>:<any port>` as well as `localhost:<number>` (names are unique; matched **ignoring case** because OpenSSH lowercases `HostName` before ProxyCommand's `%h` — `gateway::by_name`: the exact match first, then the first case variant this identity may reach, else the exact / only one so the refusal is logged on it; test `a_tunnel_name_with_capitals_survives_ssh_lowercasing_it`), and the generated ssh config's device stanza is `HostName <tunnel name>` / `Port 22`; everything the backend does on a device opens a forwarded-tcpip channel in-process (`Gateway::open_stream`) and, except AI sessions and LAN scans (their own connection via `ssh::device::connect`), runs over `ssh::pool`: one connection per (tunnel, OS account), idle 5 min; **only session channels count** (that is all MaxSessions limits): ≤ 8 per connection via `session_channel` — web terminal tabs, exec (file-manager fallback, desktop screens), device key lists and the macOS resolver's lookups — and a MaxSessions refusal teaches that connection a lower limit for `RELEARN` (2 min); direct-tcpip users (remote-browser SOCKS, desktop / RustDesk, the LAN hop) hold a transport lease from `acquire` that takes no slot; SFTP REST and every file manager share **one** sftp channel per connection (`pool.sftp`, one slot) — except bulk transfers (downloads, zips, upload parts ≥ 1 MiB), which open their own short-lived one (`pool.bulk_sftp` → `TransferSftp`, falls back to the shared one) with a 120 s per-request limit (`BULK_REQUEST_TIMEOUT`: russh-sftp's deadline starts at *send*, so 16 pipelined ~255 KiB reads timed out at the default 10 s on device links under ~3 Mbit/s — measured: 12 MB at 200 KB/s died after 2 MB; and listings no longer queue behind them), replaced when `ssh::sftp_watch` sees it closed or with requests unanswered for 15 s (the device's sftp-server answers one request at a time), closed after 5 min unused; the file manager renews it on a failed listing. A bare `russh::Channel` sends no close when dropped — close it yourself (a `ChannelStream` does). **direct-tcpip targets that are names go through `ssh::resolve` first**: Apple's sshd-session aborts on a hostname direct-tcpip and drops the whole connection (every channel on the pool with it), so on Darwin devices (`uname -s`, once per connection) the name is resolved on the device with `/usr/bin/dscacheutil` and the channel opened to the IP — never send a name to a Mac; other OSes get the name as before. See "Macs and host names" in `docs/device-connections-identity.md`. `direct-tcpip` serves the generated ssh config's `ProxyCommand ssh -W` for user keys. **No shell:** a tunnel key's session channel is refused; a personal key gets ≤ 2 session channels per connection that only print a greeting (`gateway/greeting.rs`, pure: the user's language, how to reach devices — `ssh <device>` / `telepy ssh <tunnel>` — and up to 8 reachable devices by the `can_reach_device` rule; Tapi in colour with a pty, plain text for exec) and exit 1 — nothing is ever run, the exec command is ignored; subsystem (sftp), x11, env and agent requests fail (test `tests/gateway_greeting.rs`).
- **Tunnel health (`monitor::health`, after Cloudflare's healthy / degraded / down / inactive; test `tests/tunnel_health.rs`):** `online` = forward up and the device's sshd banner comes back through it; `degraded` = forward up but `DEGRADED_AFTER` (2) probes in a row failed (`StatusState::record_probes` counts per port, reset on success) — sshd stopped, firewalled or hung behind a live tunnel; `offline` = connected before, no forward now; `never` = no connection on record (`telepy_tunnel_endpoint` ∪ forward/disconnect gateway events, because the endpoint table is newer than some tunnels). List items carry `health` and `last_seen_at` (time only, no IP, so every viewer gets them). The gateway writes `degraded` / `recovered` events (Logs page badges) and the runner pushes `UPDATE-TUNNEL-HEALTH {tunnel_id, port, health}` to the tunnel audience; MCP `tunnel_status` returns `health`. Frontend: `lib/tunnelHealth.liveHealth` merges the fetched `health` with the live `portsMap`; `TunnelStatusPill` / `StatusDot` (dot: solid green / amber / grey, dashed ring for never), `TunnelLastSeen`, open buttons look offline while degraded, a warning toast when a tunnel degrades.
- **A tunnel removed on its device (`gateway/leave.rs`, `db::tunnels::mark_left` / `clear_left`, columns `left_at` / `left_from`; device side `telepy_launcher.sh` `tell_telepy`, `telepy-carrier tunnel --leave`; tests `tests/tunnel_left.rs` on the SSH lab, the end of `the_join_script_checks_joins_and_uninstalls_for_real`; owner 2026-12-22):** an uninstall run on the device used to look like any offline tunnel. Now, once the service is stopped, the launcher logs in once more with the tunnel's key and runs `telepy-leave`: **the one thing a tunnel key's session can do** (one session at a time; a shell, any other command, a subsystem fail and close it; a person's key saying the word gets the greeting). Telepy answers `TELEPY|left|noted|known|connected|other|failed` with exit 0 for the first two.
  - **It only marks; it never deletes** (owner: whoever holds the device's account can take the tunnel offline, but must not take the shares, recordings and grants on the server with it). The list gives `left_at` to every viewer and `left_from` to managers, both null while the tunnel is connected; the web shows "Removed on device" in place of a plain offline (`TunnelStatusPill` `leftAt`, the page's `attentionItems` `left` → Settings, where delete is), `telepy ls` says `removed`, MCP `list_tunnels` / `tunnel_status` carry `left_at`. Health stays four-valued.
  - **Kept small against a key holder** (owner: 「要避免有心人士亂用」): nothing while a forward of the tunnel is up after 5 s (`Left::Connected`; evidence beats the word, and the stopped service's own forward needs that moment to drop); nothing unless the login carries the tunnel's current install id once it has one (`Left::Other`: a plain `telepy` login, an extra copy, a service from before a rename), and nothing for a tunnel deleted or given another port or key since the login; one `telepy-leave` a connection (`left_said`: the review found that "one session" was only "one at a time"), and one `leave_refused` event per tunnel per minute (`leave_refusals`: the event table keeps a fixed number of rows, and every refusal used to write one); a mark already there is not set again (`Left::Known`: no event, no notice); a forward that registers clears it in `db::periods::open`, and one that came while the mark was written wins; `TUNNEL-LEFT` goes to the owner and ADMIN sharees every time (the list must follow) with `notify: false` inside the hour, and the webhook / push `tunnel.left` once an hour per tunnel (`left_notices`: a holder of the key can connect and leave again and again). Events `left` / `leave_refused`.
  - **Never needed:** no answer in 25 s, an older Telepy (the session is refused), a container install (its client is in the container, gone by then) leave the tunnel as plain offline, and the uninstall says so. The built-in client needs a telepy-carrier that knows `--leave` (`device_install/plan/parse.rs` reads `--leave` as "not a running tunnel").
