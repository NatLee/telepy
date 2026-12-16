---
paths:
  - "src/backend-api/src/db/tunnel_sessions.rs"
  - "src/backend-api/tests/tunnel_connections.rs"
  - "src/frontend/src/components/tunnels/TunnelConnections.tsx"
  - "src/backend-api/src/gateway/mod.rs"
---

# Connection history and uptime

A part of `gateway.md`, which loads with every file of its area and lists the other parts.

- **Connection history + uptime (`db/tunnel_sessions.rs`, test `tests/tunnel_connections.rs`):** `telepy_tunnel_session` holds one row per forward (ip, connected_at, disconnected_at), opened next to `remember_endpoint` (closing any row still open for that tunnel) and closed in `remember_release`; rows left open are closed at startup (`close_orphans`, at the tunnel's last-seen time); ≤ 500 rows per tunnel, 90-day retention (`db::retention`, IPs), deleted with the tunnel. Uptime is pure math over those spans (`spans` / `covered` / `uptime` / `buckets`, unit-tested) counted **from the first recorded session** (before that there is no data, not downtime). `GET /api/reverse/server/{id}/connections` (anyone who can see the tunnel) → `{tracked_since, uptime {h24, d7}, hourly [24 × 0..1|null], sessions [20 × {ip, geo, public_ip, public_source, public_geo, connected_at, disconnected_at, seconds}]}`, IPs only per `permissions::can_see_endpoint`; MCP `tunnel_status` adds `uptime_24h`. **Behind an internal peer** (SSH-port devices behind Docker / OrbStack port publishing, an LB or a proxy all arrive from one internal address): `device_info::store` also writes the device-reported public IP onto the tunnel's open row (`tunnel_sessions::set_public_ip`, columns `public_ip` / `public_source`), so each row keeps where that connection really came from; web-port (WSS) devices get their `ip` from `ClientMeta` (`0.0.0.0` when it has none). Frontend: the "Connections" section of the tunnel page (`components/tunnels/TunnelConnections.tsx`, `hooks/useTunnelConnections.ts`): pure + tested `lib/connectionAddress.ts` picks direct / reported (shows the public IP with "Telepy saw <peer>") / internal, and "Why an internal address?" opens `PeerAddressDialog` (device ─ internet ─ the hop in front of the SSH port ─✗ source replaced ─ gateway, how the device's own report fills it in, admins: PROXY protocol / `GATEWAY_PROXY_PROTOCOL_FROM`); copy under `tunnelDetails.peer*`.
