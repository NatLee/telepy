---
paths:
  - "src/backend-api/src/relay.rs"
  - "src/backend-api/src/ssh/terminal.rs"
  - "src/backend-api/src/ssh/socks.rs"
  - "src/backend-api/src/ssh/bridge.rs"
  - "src/backend-api/src/desktop/bridge.rs"
  - "src/backend-api/src/ws/rustdesk.rs"
  - "src/backend-api/src/gateway/**"
  - "src/backend-api/tests/relay_end.rs"
  - "src/backend-api/src/proxy/mod.rs"
  - "src/backend-api/src/ws/terminal.rs"
  - "src/backend-api/tests/socks_e2e.rs"
---

# Relays — two byte streams, both ways, with an end

Covers: Relaying two byte streams: `relay::both`, stuck writes, what was and was not reproduced.

- **Relays (`relay.rs`: `both` / `Moved` / `HALF_CLOSED` 120 s, in force as `Config::relay_half_closed` (a test shortens it through `Lab::start_with`, for its own app only) / `write_all_moving` / `WRITE_STALL` 60 s, unit tests there; `ssh/terminal.rs` `Shell::write` + `INPUT_STALL` 30 s; `tests/relay_end.rs`):** found by a review of every relay after the VPN's leak (#606). **Never `tokio::io::copy_bidirectional` on a russh channel, and never an unbounded write to one inside a `select!` arm.** russh 0.64's `ChannelTx` (and `ChannelWriteHalf::data*`) waits for a WINDOW_ADJUST when the peer's receive window is 0 (`channels/io/tx.rs` `poll_writable`, `channels/mod.rs` `reserve_writable_chunk`), and nothing wakes it when that SSH connection dies; `copy_bidirectional` returns only when both directions are done, so one side gone + the other direction resting on a window of 0 = a task that never ends, holding its channel, its `Lease`, its proxy slot or its Live sessions row. `relay::both(a, b, config.relay_half_closed)` ends when both directions ended, at once on an error, or when one side has ended and nothing passed for the limit (the VPN engine's rule; a connection open both ways has no limit); it returns the byte counts. Used by the gateway's laptop ⇄ device bridge (`bridge_channels`), `ProxyConn::relay` (inside its `stop` select), the remote browser's SOCKS (`ssh/socks.rs`), the one-time LAN hop bridge (`ssh/bridge.rs`) and the RDP bridge (`desktop/bridge.rs`). Two writes to the device sat inside a `select!` arm, where a stuck one keeps every other arm out: RustDesk's frame write (`ws/rustdesk.rs`; stuck = stop / End / sign-out never seen, a `desktop_max_sessions` slot held for good) now goes through `write_all_moving` (32 KiB pieces, `WRITE_STALL` each, then "device"), and the terminal's input (`Shell::write`; 16 KiB pieces, `INPUT_STALL`, then the rest of that input is dropped with an error — `pty_write` logs it, MCP shells return it). **What was shown:** the unit test `a_relay_with_one_side_gone_and_a_stuck_write_still_ends` (a stream whose writes never complete: `copy_bidirectional` is asserted to hang, `both` ends after the limit) and russh's source. **Not reproduced end to end:** `tests/relay_end.rs` (a real laptop ssh downloading `/dev/zero` through the gateway, stopped reading, then both ssh processes killed) passes before and after — the inner SSH connection's own flow control drains the path, so the gateway's channel does not rest on a window of 0; it needs the laptop's link to be the bottleneck at the moment it drops. The test stays as a check that a vanished laptop leaves no session row. **Known, left:** both sides gone with both directions resting on a window of 0 (no read ever returns); (`/ws/proxy/`'s keepalive, its half-closes and the standard endpoint's head limit came right after: `proxy.md`); the remote browser's SOCKS connections are now tasks of the accepting task's `JoinSet` (`ssh/socks.rs`), so dropping `SocksProxy` at a session's stop aborts them too — they used to run on, each holding a lease, until Chromium's sockets closed (shown by the end of `socks_proxy_only_serves_the_browser_container`, which fails on the old code); a failed accept now pauses 200 ms instead of ending the task, because ending it would abort every connection. Not reported to russh (it would go out under the owner's account).
