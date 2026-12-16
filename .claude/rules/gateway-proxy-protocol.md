---
paths:
  - "src/backend-api/tests/proxy_protocol.rs"
  - "src/backend-api/src/gateway/peers.rs"
  - "src/backend-api/src/gateway/proxy_protocol.rs"
  - "src/backend-api/src/gateway/mod.rs"
  - "src/frontend/src/lib/gatewayLogs.ts"
---

# PROXY protocol, finding the sources

A part of `gateway.md`, which loads with every file of its area and lists the other parts.

- **PROXY protocol (`gateway/proxy_protocol.rs`; test `tests/proxy_protocol.rs`):** from `GATEWAY_PROXY_PROTOCOL_FROM` (IPs / CIDRs) the header is **optional and auto-detected**: the gateway peeks at the first byte (`P` / `\r` = v1 / v2 header, SSH always starts with `S`; nothing within 5 s = a client waiting for our banner, treated as direct), reads the header byte-exactly before SSH, and its source replaces the peer everywhere (events, endpoint, presence); `UNKNOWN` / `LOCAL` keep the peer; a malformed header = `refused_proxy` event, a connect-and-close (health check) is dropped silently. Every other source never has a header read (never trust one from unlisted peers — anyone could claim any IP, defeating the IP-change alert).
- **Finding the sources (`gateway/peers.rs`, `api/address_sources.rs`; test `an_unlisted_proxy_is_recognised_but_never_trusted`):** the gateway counts, per raw peer address since start (memory, ≤ 512, stalest dropped), connections that sent data and how many began with a PROXY header — listed sources from the existing peek, unlisted ones through `FirstRead` (sees the first chunk once, detection only; russh accepts nothing before a client's banner, so an unlisted proxy's connections fail at the handshake) — and writes `proxy_unlisted` (at most hourly per address, a Logs "needs attention" kind). `GET /api/site/address-sources` (superusers, 403 `admin_only`) → `{since, peers [{ip, scope, connections, proxy_headers, first_at, last_at, last_header_at, listed}] (header senders, internal and listed addresses; other public ones only counted in `other_public`), presets [loopback | private | cloudflare (`server_settings::CLOUDFLARE_RANGES`)]}`. The Server tab's field is `components/settings/AddressOptions.tsx` `ProxySourcesControl` (seen addresses with advice add / trusted / idle / internal and one-click add, presets; pure `lib/proxySources.ts`); `ClientIpHeaderControl` does the same for `client_ip_header` from the address check's `headers` plus `lib/clientIpHeaders.ts` (who sends which header; its test reads `CANDIDATE_HEADERS`). Both only fill the input; `.env` locks them but the observations stay. `Lab::start_with(|config| …)` sets it in tests. Device-side scripts are unchanged.
