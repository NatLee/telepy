---
paths:
  - "docker-compose.yml"
  - ".env*"
  - "docker/**"
  - "src/configs/**"
  - "src/backend-api/Dockerfile"
  - "src/frontend/Dockerfile"
  - "src/frontend/next.config.ts"
  - "src/frontend/src/lib/csp.ts"
  - "src/frontend/src/lib/bootstrapScript.ts"
  - "src/frontend/src/proxy.ts"
  - "src/frontend/scripts/csp.mjs"
  - "src/backend-api/src/config.rs"
  - "src/backend-api/src/server_settings.rs"
  - "src/backend-api/src/ssh_host.rs"
  - "src/backend-api/src/doctor.rs"
  - "src/backend-api/src/keygen.rs"
  - "src/backend-api/src/api/site_settings.rs"
  - "src/backend-api/src/api/ssh_host.rs"
  - "src/backend-api/src/db/settings.rs"
  - "src/backend-api/tests/settings_env.rs"
  - "src/backend-api/tests/doctor.rs"
  - "src/backend-api/tests/ssh_check.rs"
  - "src/frontend/src/lib/settingSource*.ts"
  - "src/frontend/src/lib/sshHost*.ts"
  - "src/frontend/src/lib/siteSettingsTabs*.ts"
  - "src/frontend/src/hooks/useSettingsPage.ts"
  - "src/frontend/src/components/settings/**"
  - "src/frontend/src/app/tunnels/settings/**"
---

# Deployment — environment variables, TLS, SSH host, env-backed settings

Covers: More environment variables + the override model, TLS / deployment, SSH host vs web host, env-backed site settings, response headers + script policy (CSP).

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `deploy-ssh-host.md` | SSH host vs web host |
| `deploy-csp.md` | Script policy (CSP) |
| `deploy-install.md` | One-command install: release images, `deploy/install.sh`, upgrades |

## Environment variables: the core list

- `PROJECT_NAME` — container name suffix (default: `main`)
- `DEBUG` — debug logging (default: `false`); `LOG_LEVEL` overrides the level
- `SECRET_KEY` — JWT signing key and the root of every sealed secret (empty = generated once into `<DATA_DIR>/secret_key`; the variable wins over the file; see `secret_key.rs`)
- `WEB_SERVER_PORT` — Traefik exposed port (default: `8787`)
- `REVERSE_SERVER_SSH_PORT` — port devices connect their reverse SSH to (default: `24242`, published to the gateway's 2222)
- `SOCIAL_GOOGLE_CLIENT_ID` — Google OAuth client ID
- `SERVER_DOMAIN` — server hostname (default: `localhost`)
- `SSH_SERVER_DOMAIN` — optional separate name for SSH (devices' tunnels, laptops' `HostName`, the join's `GATEWAY_HOST`); empty = `SERVER_DOMAIN`. For a web name behind a proxy that only carries web ports (Cloudflare's orange cloud, another CDN, an HTTP load balancer)
- `INTERNAL_API_TOKEN` — secret for backend → kasm-browser session-manager calls

## Environment variables beyond the core list

**Many of these are optional overrides of Site settings → Server** (`server_settings.rs`, test `tests/settings_env.rs`): `TRUSTED_PROXY_HOPS`, `CLIENT_IP_HEADER`, `DEVICE_PROBE`, `GATEWAY_PROXY_PROTOCOL_FROM`, `LOG_LEVEL` / `DEBUG`, `OPENAPI_ENABLED`, `SOCIAL_GOOGLE_CLIENT_ID`, `PUBLIC_URL`, `SSH_SERVER_DOMAIN`, `PROXY_URL`. Precedence: a variable that is **set** (present, non-blank) wins and locks the field → else the saved site setting → else the built-in default (`Config::effective(key)` → `(value, Source::Env | Setting | Default)`; typed accessors `client_ip_hops()`, `public_base()`, `google_client()` …; read at use time, so a save needs no restart — log level through a `tracing_subscriber::reload` handle, OpenAPI by a per-request 404 layer, PROXY protocol per gateway connection, device probe per cycle). Keep compose passing them as `${VAR:-}` so an unset variable stays empty and doesn't lock anything. Only-in-.env (needed before start / read by Compose / shared with another container / secret): `SECRET_KEY`, `INTERNAL_API_TOKEN`, `WEB_SERVER_PORT`, `REVERSE_SERVER_SSH_PORT`, `SERVER_DOMAIN`, `PROJECT_NAME`, `GEOIP_DIR` / `OUI_DIR`.

- `TRUSTED_PROXY_HOPS` — which X-Forwarded-For entries are proxies: `auto` (default; every internal address at the right end — Traefik, an upstream Nginx Proxy Manager — is skipped, the first public one is the visitor) or a fixed count, Traefik included (`1` = Traefik only, `2` = plus an upstream TLS proxy / LB; needed when a proxy in front has a public IP); `CLIENT_IP_HEADER` — optional header to take the client IP from (e.g. `CF-Connecting-IP`)
- `CARRIER_DIR` (default `<DATA_DIR>/carriers`) / `TELEPY_RELEASES_URL` (default the GitHub releases page; a mirror for offline sites) — where the device carriers (`telepy-carrier` per platform) are cached and fetched from (`carriers.rs`); `TELEPY_RELEASE_KEYS` (public key lines, newline / `;` separated) replaces the built-in release public keys of `release_key.rs` for a mirror that re-signs releases
- `GEOIP_DIR` / `OUI_DIR` — offline GeoIP databases / IEEE vendor list, container paths (default `<DATA_DIR>/geoip` / `<DATA_DIR>/oui`; compose passes both, empty = default; `telepy-server geoip` / `oui` or the Server health panel download into them)
- `GATEWAY_PROXY_PROTOCOL_FROM` — IPs / CIDRs of an L4 proxy in front of the gateway that sends a PROXY protocol header (empty = off)
- `PROXY_PORT` (compose: the host port of the device proxy's standard endpoint; empty = none) → `PROXY_BIND` in the container, `PROXY_URL` (= the site setting `server_proxy_url`), `PROXY_TLS_CERT` / `PROXY_TLS_KEY` (PEM paths; both = the endpoint does TLS itself) — see `proxy.md`
## Deployment notes
- **TLS / deployment:** prod sits behind an upstream TLS-terminating proxy that forwards `http` to Traefik `:80`; Traefik believes `X-Forwarded-*` / `X-Real-IP` only from the addresses in `TRUSTED_PROXY_IPS` (`.env`, read by Compose → `--entryPoints.web.forwardedHeaders.trustedIPs`; empty = nobody, never `insecure`) and overwrites them for every other source, so a visitor cannot choose the address `client_ip.rs` reads (sign-in history, the password limit's key) nor the scheme / host; the backend uses `X-Forwarded-Proto` / `X-Forwarded-Host` for the one-time script URL, the OAuth issuer and `wss` detection, so a deployment behind a TLS proxy **must** list that proxy. Traefik's static configuration is command-line arguments in `docker-compose.yml` (there is no `traefik.yml`: Traefik takes a file or arguments, not both, and the value has to come from `.env`); `dynamic.yml` stays a file — restart Traefik after changing either. Docker Desktop / OrbStack rewrite every outside source to the bridge gateway, so there the trusted address is the gateway and the published port has to be reachable only from the proxy. Probe rig: `~/Library/Caches/telepy-traefik-fh/` (Traefik + whoami).
- **Env-backed site settings (Settings → Server, `?tab=server`; `server_settings.rs`, `api/site_settings.rs`; frontend `components/settings/ServerSettings.tsx`, `SettingRow.tsx`, `SettingSourceDialog.tsx`, pure + tested `lib/settingSource.ts`; tests `tests/settings_env.rs`, `settingSource.test.ts`):** keys `client_ip_hops` (auto / 0–10), `client_ip_header`, `client_ip_cloudflare` (`auto` default / `always` / `off`), `server_device_probe`, `server_gateway_proxy_protocol_from`, `server_log_level`, `server_openapi_enabled`, `server_google_client_id`, `server_public_url`, `server_ssh_host`; `lib/siteSettingsTabs.ts` sends `client_ip_` / `server_` to the Server group. `GET/POST /api/site/settings` (admins) add `env {key: {var, set, value}}`; saving a key whose variable is set = 400 `{key: ["Set by VAR in .env; …"]}`, nothing saved. The UI locks those fields ("Set by .env · VAR" chip + how to unlock), hints the variable on the others, and the info button opens `SettingSourceDialog`: `.env` ─ this page ─ built-in default ─▶ in effect with the deciding layer lit per key, a table of every env-backed key's source, and the only-in-.env list with reasons. **Cloudflare:** `CF-Connecting-IP` is used in `auto` only when the hop the chain would pick as the visitor is inside Cloudflare's published ranges (`server_settings::CLOUDFLARE_RANGES`, checked against cloudflare.com/ips-v4 + ips-v6 on 2026-10-30 — update both lists together), `always` = whenever present (spoofable unless only Cloudflare reaches the origin), `off` = never; the address check adds `cloudflare {mode, header, edge_seen, used}`, `sources` and `hints: ["cloudflare_masked"]` (header present but a proxy in front replaced Cloudflare's address — e.g. NPM in Docker). **Google client id at runtime:** the public `GET /api/auth/sign-in-page` answers `google_client_id` (effective value, "" = no Google sign-in); the sign-in / first-login pages and the preview read it through `useGoogleClientId()` (cached with the sign-in look) and fall back to the build-time `NEXT_PUBLIC_GOOGLE_CLIENT_ID` only when an older backend omits it.
- **`SECRET_KEY` (`secret_key.rs`; tests `tests/secret_key.rs` + unit tests; `main.rs` `ensure_secret_key` / `reseal`):** resolved as the variable (non-blank), else `<DATA_DIR>/secret_key` (`#` comment lines + the key), else — only until `serve` / `migrate` run — the old public Django default (`Source::Legacy`, `secret_key_is_default`). `serve` and `migrate` generate 48 random bytes (base64url) into that file (0600, tmp + rename) when neither exists. `Vault` and the TOTP `SecretBox` hold the primary key plus the public default as a fallback (`secret_key::fallback_for`, none when the primary *is* the default), and every start runs `reseal_all` over the `SEALED` table of columns (tunnel service keys, saved logins, OIDC client secrets and sessions, webhook secrets and headers, TOTP) so nothing stays sealed with the public key. JWTs use only the primary: tokens of the old key (and any forged with it) are refused. A sealed column added later must join `SEALED`. Doctor: Warn only before the first start; Ok "set in the environment" / "generated … back it up with the database". Upgrade order matters: setting `SECRET_KEY` while a release *without* the fallback runs breaks every sealed value.
- **Baseline response headers (two places, no Traefik middleware):** `src/frontend/next.config.ts` `headers()` sets, for every page and static file Next serves, `X-Content-Type-Options: nosniff`, `X-Frame-Options: SAMEORIGIN` + CSP `frame-ancestors 'self'; object-src 'none'; base-uri 'self'` (same-origin framing must keep working: the sign-in look preview is a same-origin iframe) and `Referrer-Policy: strict-origin-when-cross-origin` (the Google button needs the origin, on every page). The stricter `/oauth/:path*` rule (`DENY`, `frame-ancestors 'none'`, `strict-origin`: an authorization request's address goes to nobody, not even our own server; never `no-referrer`, see `auth.md`) comes **after** it, because a later rule overrides an earlier one for the same header. The backend (`app.rs` `build`) adds `nosniff` and `X-Frame-Options: DENY` to every response through `SetResponseHeaderLayer::if_not_present` (test `every_response_refuses_sniffing_and_framing` in `tests/rest_api.rs`). `script-src` is added to these rules after the build, see **Script policy** in `deploy-csp.md`.

## Maintenance = `telepy-server` inside the container (no host-side wrapper scripts; the same on every OS)

```bash
docker compose exec backend telepy-server doctor            # Read-only health check: config, keys, DB, guacd, kasm, GeoIP, audit chain (exit 1 on ✗); the admin Server health page runs the same
docker compose exec backend telepy-server create-superuser --username admin --password 1234   # (the first account is a superuser anyway)
docker compose exec backend telepy-server keygen            # Create missing gateway host keys (GATEWAY_HOST_KEYS_DIR); `serve` does the same at every start; existing keys are kept
docker compose exec backend telepy-server geoip             # Download DB-IP Lite (country + ASN) into GEOIP_DIR (`datasets.rs`; same as Server health's "IP and vendor data" panel); the backend picks the files up within an hour and keeps them current after that
docker compose exec backend telepy-server oui               # Download IEEE's OUI registry into OUI_DIR/oui.csv so LAN hosts show their NIC vendor; picked up and kept current the same way
docker compose exec backend telepy-server migrate           # Reconcile the DB schema (runs automatically on start)
docker compose logs -f backend                               # Follow the backend's logs
```
