---
paths:
  - "src/backend-api/src/oauth/**"
  - "src/backend-api/src/mcp/**"
  - "src/backend-api/src/ai/**"
  - "src/backend-api/src/auth/mcp.rs"
  - "src/backend-api/src/api/oauth.rs"
  - "src/backend-api/src/api/ai.rs"
  - "src/backend-api/src/api/browser.rs"
  - "src/backend-api/src/db/oauth.rs"
  - "src/backend-api/src/db/ai_audit.rs"
  - "src/backend-api/tests/oauth_api.rs"
  - "src/backend-api/tests/mcp_api.rs"
  - "docker/kasm-browser/**"
  - "docs/mcp*.md"
  - "src/frontend/src/lib/aiActivity*.ts"
  - "src/frontend/src/lib/aiAccess*.ts"
  - "src/frontend/src/lib/oauthFlow*.ts"
  - "src/frontend/src/lib/cliClient*.ts"
  - "src/frontend/src/lib/cliSignIns*.ts"
  - "src/frontend/src/hooks/useMcpPage.ts"
  - "src/frontend/src/hooks/useAiActivityPage.ts"
  - "src/frontend/src/hooks/useOAuth*.ts"
  - "src/frontend/src/hooks/useConnectedApp.ts"
  - "src/frontend/src/components/mcp/**"
  - "src/frontend/src/components/oauth/**"
  - "src/frontend/src/components/activity/**"
  - "src/frontend/src/components/layout/ConnectedApp*.tsx"
  - "src/frontend/src/app/oauth/**"
  - "src/frontend/src/app/tunnels/mcp/**"
  - "src/frontend/src/app/tunnels/activity/**"
---

# OAuth 2.1 for MCP clients, the MCP server, agent sessions

Covers: OAuth 2.1 (MCP connectors), MCP server + AI sessions, interactive shells + agent browsers over MCP.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `mcp-oauth.md` | OAuth 2.1 for MCP connectors |
| `mcp-shells.md` | Interactive shells and agent browsers over MCP |

Kept by every file here: the CLI's client name can only be registered by a client whose every redirect URI is loopback http, or by a device-only client (code sign-in) with none — whose computer name is unverified, so it is never a "CLI sign-in" for account management (`mcp-oauth.md`).

- **MCP server + AI sessions (`mcp/` — `mod.rs` the route, bearer check and call log, `args.rs` the tools' arguments, `server.rs` shared helpers + `open_session` / `exec_in_session`, `tools.rs` the tools and `INSTRUCTIONS`; rmcp lists tools to clients sorted by name —, `ai/`, `api/ai.rs`, `db/ai_audit.rs`; user doc `docs/mcp.md`):** `POST /mcp` is rmcp's Streamable HTTP service in stateless mode (`legacy_session_mode = false`, JSON responses, `NeverSessionManager`, host check disabled because every request needs a bearer) behind `require_token`, which calls `auth::mcp::resolve` and answers 401 + `WWW-Authenticate: Bearer resource_metadata=…` (Traefik router `backend-mcp`, no compression; rmcp rejects requests without a `Host` header). The `McpPrincipal` reaches tools through `Extension<http::request::Parts>`. The bearer is an OAuth access token or a personal API token, **never a tunnel token** (`McpAuthError::TunnelToken`, see **Tunnel tokens** in `tokens-tunnel.md`). Tools (the full list; keep `lib/aiAccess.ts` `SCOPES` / `TOOL_LABELS` and the docs/mcp.md tables in step): `list_tunnels`, `tunnel_status`, `lan_hosts` (`tunnels:read`); `ssh_session_open/exec/list/close`, `shell_*`, `lan_wake` (`ssh:exec`); `sftp_list/read/write`, `lan_files` (`ssh:files`); `lan_scan`, `lan_check`, `lan_os` (`network:scan`, owner / ADMIN; see `lan.md`); `browser_ports/open/navigate/read/screenshot/click/type/close` (`browser:use`); `proxy:use` has none (`/ws/proxy/`, `proxy.md`). `ssh_session_list` / `ssh_session_close` need no scope beyond owning the session. scope checks return a tool error (`isError`) that tells the agent what to ask for. An AI session is one russh `DeviceConn` reused by every command (exec channel per command, ≤ 4 at once, no PTY), owned by (user, grant) — MCP 2026-07-28 has no transport sessions — and closed by the agent, the web (`DELETE /api/ai/sessions/{id}`: user, tunnel owner, admin), idle / max-lifetime (site settings `ai_session_idle_timeout` 600, `ai_session_max_lifetime` 7200, `ai_max_sessions_per_user` 3), device offline, grant revocation (immediately, from `revoke_grant_by_id`) or lost permission/username (reaper every 30 s, `ai::reap_once`). Opening/closing notifies the user and the tunnel owner (`AI-SESSION-OPENED` / `AI-SESSION-CLOSED`); every tool call is a `telepy_ai_audit_event` row (100k cap) served by `GET /api/ai/activity` (admins all; others own + own tunnels). Tests: `tests/mcp_api.rs` runs a fake device sshd (russh server: `sh -c` exec + local `sftp-server`).
- **`delete_tunnel` (`mcp/tools.rs`, `DeleteTunnelArgs`; scope `tunnels:delete`, see **Deleting a tunnel is a scope of its own** in `mcp-oauth.md`):** REST's own delete (`api::tunnels::destroy_now`, run through `api::detached::to_the_end` so a client that stops waiting leaves nothing half done) with two more checks than REST: `confirm_name` must be the tunnel's name to the letter (a wrong name deletes nothing and is **not** answered with the right one, which an agent would just send back; it guards against a wrong id, it is not proof that a person agreed), and a tunnel that asks for a step-up is never deleted by an agent (nor by any other handed-out credential: `destroy_now`). `remove_service` / `remove_device_keys` default to true (REST's `remove_service` defaults to false for older callers). The reply is REST's report (`steps` included; live steps only go to a browser). A look at the device that broke off keeps the tunnel (`stop_when_unseen`; `delete_when_unseen` deletes anyway; see `tunnel-delete.md`). Test `an_app_deletes_a_tunnel_only_with_the_delete_scope_and_the_tunnels_name`.
