---
paths:
  - "src/backend-api/src/client_ip.rs"
  - "src/backend-api/src/api/sign_ins.rs"
  - "src/backend-api/src/api/address_sources.rs"
  - "src/backend-api/src/api/health*.rs"
  - "src/backend-api/src/db/sign_ins.rs"
  - "src/backend-api/src/db/retention.rs"
  - "src/backend-api/src/db/audit_chain.rs"
  - "src/backend-api/src/db/server_stats.rs"
  - "src/backend-api/src/db/health_acks.rs"
  - "src/backend-api/tests/sign_ins.rs"
  - "src/backend-api/tests/audit_*.rs"
  - "src/backend-api/tests/server_stats.rs"
  - "src/backend-api/tests/health_ack.rs"
  - "src/backend-api/tests/proxy_protocol.rs"
  - "src/frontend/src/lib/clientIp*.ts"
  - "src/frontend/src/lib/proxySources*.ts"
  - "src/frontend/src/lib/serverHealth*.ts"
  - "src/frontend/src/lib/serverStats*.ts"
  - "src/frontend/src/lib/auditReseal*.ts"
  - "src/frontend/src/lib/healthAck*.ts"
  - "src/frontend/src/lib/signInSignal*.ts"
  - "src/frontend/src/hooks/useServerHealth.ts"
  - "src/frontend/src/hooks/useServerStats.ts"
  - "src/frontend/src/components/health/**"
  - "src/frontend/src/components/layout/SignInHistory.tsx"
  - "src/frontend/src/components/layout/NewSignInNotice.tsx"
  - "src/frontend/src/components/settings/AddressOptions.tsx"
---

# Client IP, sign-in history, IP retention

Covers: Client IP + sign-in history, IP retention.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `client-ip-health.md` | Server health: the audit chain in the background, checks, the live block |

- **Client IP + sign-in history (`client_ip.rs`, `api/sign_ins.rs`, `db/sign_ins.rs`; test `tests/sign_ins.rs`):** `ClientMeta` (extractor; `from_parts` / `from_headers` for WS and MCP) = IP + User-Agent. The IP walks `X-Forwarded-For` **from the right**: chain = XFF entries + socket peer (`ConnectInfo`, enabled in `main.rs`), skip `TRUSTED_PROXY_HOPS` — the leftmost entries are client-controlled, never take them; `CLIENT_IP_HEADER` wins when present. Every login path records one `telepy_sign_in_event` row through `sign_ins::record` (best effort): password / google / passkey, with the second factor (`LoginChallenge.first_factor` carries the first one into `mfa_verify`); failures for existing accounts only (`bad_password` / `inactive` / `mfa_failed` / `google_account_conflict`); 100k rows, 90 days via `db::retention`. `GET /api/auth/sign-ins` (own) and `GET /api/user/users/{id}/sign-ins` (admins) feed `components/layout/SignInHistory.tsx` (Security tab of the preferences modal, admin Manage-user modal; `lib/userAgent.ts` shortens the UA). **Each row also names the viewer's devices that were at that address** (`devices [{id, name}]`, ≤ 3 by name; `api/sign_ins.rs` `devices_at` pure + unit-tested, `device_spans`, `db::tunnel_sessions::from_addresses`): a public sign-in address is matched against connection-history rows whose address (`COALESCE(public_ip, ip)`) is the same **and whose time overlaps the sign-in** (± 60 min; an open row = until now) — never against a device's current address, because a dynamic address is handed to someone else later. Only tunnels whose `endpoint` the viewer may see count (`can_see_endpoint`; for the admin route the viewer is the admin, not the account owner); non-public sign-in addresses are never matched (a proxy's internal address is everyone's). The row shows "Same address as … at the time" (`security.signInSameAddress` + hint) — a statement of fact, not a verdict: the new-device check and its notification do not use it. **Every** request-side IP (sign-ins, web sessions incl. renewals and `note_use`, presence of web sockets, the API call log, MCP / AI audit via `McpPrincipal.ip`, the gateway-over-WebSocket, `/api/whoami`) goes through `ClientMeta` — never read `ConnectInfo` or `X-Forwarded-For` directly; a renewal or use without an address keeps the stored one (`COALESCE`). Laptop SSH presence uses the gateway peer (see PROXY protocol). **Diagnosing it (`client_ip::diagnose`, pure + unit-tested; `GET /api/auth/client-ip-check`, superusers, 403 `admin_only`; tests in `tests/sign_ins.rs`):** the same rule spelled out — `chain [{ip, scope, source: forwarded_for|peer, role: ignored|client|proxy}]`, the address headers present (`CANDIDATE_HEADERS`: X-Real-IP, Forwarded `for=`, CF-Connecting-IP, True-Client-IP, … plus `CLIENT_IP_HEADER`; also CloudFront-Viewer-Address, X-Azure-ClientIP, Fly-Client-IP, DO-Connecting-IP — CloudFront's is `address:port` with an unbracketed IPv6, so `part_ip` always cuts its last `:port`), `ip` / `scope` / `from: chain|header`, `trusted_proxy_hops`, `client_ip_header`, `verdict` (`ok` / `hops_too_low` / `hops_too_high` + `suggest.trusted_proxy_hops` / `use_header` + `suggest.client_ip_header` / `header_private` / `all_private` = the proxy in front already lost the address, nothing in Telepy can fix it / `unknown`), `short_chain` (fewer proxies than configured: the leftmost, client-writable entry is used) and `header_absent`. Frontend: Admin → **Server health** → "How Telepy sees your address" (`components/auth/ClientIpCheck.tsx`, `#client-ip` on `/tunnels/admin/health`; the Sign-in tab only points there; pure + tested `lib/clientIp.ts`): verdict, the hop path on `PathFlow` (always a column of `compact` rows; from a 56rem card (container query) it sits left and the right column holds verdict + fix, then the values — grid rows `auto 1fr` so no gap opens between them; the made-up-address test joins the right column unless the fix list shows), the proxy fix list for `all_private` (never suggests `CLIENT_IP_HEADER` there — a CDN header with a public address would be `use_header`; with no CDN header at all (`lib/clientIp.viaCdn`) it says the request did not pass a CDN, e.g. a Cloudflare record set to DNS only, plus "check from outside your network" for NAT loopback; a spoofable X-Real-IP under `all_private` is explained as the same cause), the raw values, and "Try a made-up address" (re-runs the check with `X-Forwarded-For: 203.0.113.77` + `X-Real-IP: 203.0.113.78`; Telepy recording either = a visitor can choose their address: `.78` = the proxy in front trusts X-Real-IP (nginx `real_ip`, Nginx Proxy Manager's default), `.77` = hops too high). `IpPlace` shows a non-public client address as a warning "Internal address" chip with a popover explaining it (admins get a link to the check) instead of a place. `telepy-server doctor` warns ("client addresses") when the last 50 sign-ins of 30 days all came from internal addresses.
- **`TRUSTED_PROXY_HOPS` is `client_ip::Hops`** (`Auto` default — `chosen_index` takes the rightmost public entry, none public = the leftmost; `Fixed(n)`); `Hops::parse` reads the env (unset / blank / `auto` / junk = auto); the check JSON carries `hops_mode`, `trusted_proxy_hops` (null in auto), `skipped_hops`, and in auto a public address left of the chosen one is `hops_too_low` (a public-IP proxy in front — the admin's own browser sends no XFF, so not a spoof) with a fixed count suggested; the made-up-address probe in auto with the admin on an internal address = `auto_internal` (only internal visitors, only their own record). Tests use `common::spawn_with(|c| c.trusted_proxy_hops = Hops::Fixed(1))`.
- **IP retention (`db/retention.rs`):** gateway events, sign-ins and AI audit rows carry IPs; an hourly task deletes rows older than 90 days (row caps stay with each insert). A sign-up still waiting for approval after 90 days is not deleted, only its `ip` is cleared (`db::registrations::forget_addresses`).
