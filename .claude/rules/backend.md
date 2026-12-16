---
paths:
  - "src/backend-api/**"
---

# Backend — general notes

Covers: Backend module map, startup, API docs, status / latency, log files.

Loaded with every backend file: the module map and what every handler needs. Narrower notes load with their own files:

| Notes | Read it for |
|---|---|
| `websocket.md` | the first-frame sign-in, close codes, pings and liveness of the browser's sockets (and which sockets sign in another way) |
| `relays.md` | relaying two byte streams; **never `tokio::io::copy_bidirectional` on a russh channel, never an unbounded write to one inside a `select!` arm** |
| `logs-audit.md` | gateway events, the Logs / Audit log pages, the tamper-evident chain and re-sealing |
| `rust-style.md` | what replaces `unwrap`, indexing, plain arithmetic, `print!` (loaded with every Rust file) |

## Where the code is (`src/backend-api/src/`)

```
      main.rs         # the command line: one `match` over every command (`serve` by default)
      config.rs       # env → Config (same variable names as before: DEBUG, SECRET_KEY, REVERSE_SERVER_SSH_PORT, …)
      app.rs          # axum Router: REST (+compression) merged with /ws routes, CORS mirror, tracing
      db/             # sqlx over the Django-named tables; schema/ = idempotent DDL (creates missing tables/columns, never alters existing; `tables.rs` / `columns.rs` / `indexes.rs` hold the three lists — a new column is appended to `COLUMNS` — and `migrations.rs` the data migrations with the list that runs them in order)
      auth/           # jwt.rs, password.rs (Django pbkdf2_sha256), google.rs (JWKS), extractor.rs (Bearer → AuthUser; API tokens / OAuth app tokens → `Delegated`), api_tokens.rs (personal API tokens: REST allow-list, lookup cache)
      api/            # REST handlers per former Django app: auth, tunnels, usernames, user_keys, reverse_keys, scripts, sharing, users, site_settings, logs, sftp, remote_browser, browser (scripted browsers for tokens), api_tokens (+ call log, endpoint catalogue)
      ws/             # WebSockets: auth.rs (first-message JWT), notifications, tunnel_connection, terminal (PTY), filemanager (SFTP), remote_browser (KasmVNC relay)
      gateway/        # in-process SSH server: pubkey auth from DB, tcpip-forward registry (binds nothing locally; `open_stream` = in-process channel), direct-tcpip, status + latency probes, sshd-style log
      monitor/        # StatusState (listening ports / latency), ports.rs (debounce + latency throttle), runner.rs (5 s cycle → notifications)
      relay.rs        # two byte streams relayed both ways with an end that needs neither side's help (`both`, `write_all_moving`); every bridge uses it
      hub.rs          # in-process notification hub (per-user / per-tunnel broadcast; replaced the Redis channel layer)
      ssh/            # device.rs (russh client, in-process via the gateway), pool.rs (one shared connection per tunnel + OS account), terminal.rs (PTY channel per tab), socks.rs (remote-browser SOCKS5), bridge.rs (one-shot entry for the LAN hop), resolve.rs (macOS: resolve direct-tcpip names on the device), exec.rs, process.rs (OpenSSH for the LAN hop's last leg + PTY spawn)
      sftp/           # path resolution, structured listing, zip download, upload
      remote_browser/ # session store (in-process SOCKS over the pool), kasm session-manager client, reaper
      desktop/        # RDP / VNC over guacd: guac.rs (protocol codec + handshake), bridge.rs (guacd rendezvous ⇄ device direct-tcpip), sessions + tickets + reaper
      scripts/        # connection-script / ssh-config rendering ($var substitution, templates/)
      permissions.rs  # VIEW/EDIT/ADMIN hierarchy, allowed target usernames
      oauth/          # OAuth 2.1 authorization server logic for MCP clients (scopes, PKCE, redirect URIs, metadata)
      oidc/           # OIDC single sign-on as a relying party: mod.rs (pure: PKCE, authorize URL, id_token checks, usernames), client.rs (discovery / JWKS / code exchange), flow.rs (pending sign-ins, tickets, intents)
      mcp/            # MCP server at /mcp (rmcp, stateless Streamable HTTP): tools + bearer middleware
      ai/             # SSH sessions opened by AI agents: registry, exec/SFTP, expiry, reaper
      command_rules/  # command rules for the web terminal + MCP exec: shell matcher, vt100 line reader, approvals
      webhooks/       # personal + site-wide webhooks: event catalogue, localized sentences, per-service formats, signing, SSRF guard, delivery
    templates/        # ssh / autossh / systemd / PowerShell / docker scripts, ssh_config
    tests/            # integration tests (router in-process, real listener for WS, real OpenSSH client for the gateway); common/lab.rs = reusable SSH topology
```

The map lists the shared layers. The rest is shared plumbing (`state.rs`, `util.rs`, `error.rs`) or belongs to one feature: `node scripts/check-notes.mjs --for <path>` lists the notes that load with a file, and `--list` prints what every notes file covers.

## Notes

- **Status / latency:** forward registration and release update `StatusState` immediately; a banner round-trip through a forwarded channel every 15 s measures RTT. `monitor/runner.rs` runs the 5 s cycle (debounce FLAP_THRESHOLD 2, latency throttle 5 ms / 6-cycle keep-alive) and emits the `UPDATE-TUNNEL-*` notifications through the in-process hub.
- **Startup / health:** the backend creates missing SSH keys (`keygen.rs`: the gateway host keys in `GATEWAY_HOST_KEYS_DIR` — ed25519 + rsa; nothing else: devices are logged in to with per-tunnel keys from the database; `ssh-keygen` when present, else russh ed25519; existing keys are never touched, a missing `.pub` is recomputed), reconciles the schema, seeds the `web-service` key from `/root/.ssh/id_rsa.pub` (the shared fallback key; new devices never get it), stops orphaned remote-browser sessions, starts the gateway and the monitor, then listens. `GET /api/auth/setup-status` is the public health endpoint used by the compose `healthcheck` and Traefik's `healthCheck`.
- **API docs (`api/doc.rs`, `api/schemas/` = one file per API area named after its handler module, plus `common.rs` for types several areas use; `mod.rs` re-exports all of them, so handlers keep writing `super::schemas::Name`):** every REST handler carries a `#[utoipa::path]` attribute and each `api/*::router()` is a `utoipa_axum::OpenApiRouter` (`routes!`), so the OpenAPI document is generated from the real routes; `app::openapi()` returns it without state. Swagger UI is at `/api/__hidden_swagger`, the spec at `/api/openapi.json`; **both need a login** — the spec takes a Bearer token (`AuthUser`), the page is a same-origin shell whose initializer verifies/refreshes the frontend's localStorage token and redirects to `/login` otherwise (`OPENAPI_ENABLED=false` removes them). Handlers still return `serde_json::Value`, so the `schemas/` structs are documentation only — **when you change a response/request shape, update the matching struct** (and `tests/openapi.rs` asserts the key paths/security). A PUT+PATCH pair needs two handler fns (`update` + `replace`), one per `#[utoipa::path]`.
- **Logging:** `tracing` → stdout + daily rolling `/logs/telepy.log` and `/logs/error.log` (a bare `LOG_LEVEL=debug` silences sqlx/hyper/russh internals; pass a full EnvFilter directive to override). A new gateway event kind is also added to the frontend's `lib/gatewayLogs.ts` (`EVENT_KINDS`): without it the badge is untranslated and the category filters miss it (`logs-audit.md`).
