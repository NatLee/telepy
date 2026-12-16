---
paths:
  - "src/backend-api/src/api/browser.rs"
  - "src/frontend/src/components/mcp/**"
  - "src/backend-api/src/ai/browser.rs"
  - "src/backend-api/src/ai/mod.rs"
  - "src/backend-api/src/ai/shell.rs"
  - "src/backend-api/src/mcp/server.rs"
  - "src/backend-api/src/mcp/tools.rs"
  - "src/backend-api/src/oauth/mod.rs"
  - "src/backend-api/tests/mcp_api.rs"
  - "src/frontend/src/components/activity/AiActivityView.tsx"
  - "src/frontend/src/lib/aiAccess.test.ts"
  - "src/frontend/src/lib/aiAccess.ts"
  - "src/backend-api/src/mcp/args.rs"
  - "src/frontend/src/app/tunnels/mcp/page.tsx"
  - "src/frontend/src/components/activity/CallRow.tsx"
  - "src/frontend/src/components/oauth/ConnectFlow.tsx"
  - "src/frontend/src/lib/aiActivity.ts"
  - "src/frontend/src/lib/aiActivity.test.ts"
  - "docker/kasm-browser/Dockerfile"
  - "docker/kasm-browser/cdp.py"
  - "docker/kasm-browser/session_manager.py"
  - "docker/kasm-browser/tests/test_cdp.py"
  - "docker/kasm-browser/tests/test_session_manager.py"
  - "docker/kasm-browser/tests/isolation_probe.py"
---

# Interactive shells and agent browsers over MCP

A part of `mcp.md`, which loads with every file of its area and lists the other parts.

- **Interactive shells + agent browsers over MCP (#107; `ai/shell.rs`, `ai/browser.rs`, `docker/kasm-browser/cdp.py`; tests `tests/mcp_api.rs` (fake sshd PTY echo shell + fake session-manager), `docker/kasm-browser/tests/test_cdp.py`):** `shell_open/send/read/resize/close` (scope `ssh:exec`): a PTY channel (`xterm-256color`) on the AI session's `DeviceConn`, ≤ 2 per session and counted against its 4-channel semaphore; a reader task feeds a `TerminalGuard` (the web terminal's vt100 `LineTracker`, + `screen_text()` / `cursor()`), the recorder and a 256 KiB unread buffer; `shell_read` = raw `output` since the last read + `screen` text + cursor, waiting ≤ 10 s. `AiShell::send` gates every Enter like the web terminal (`split` → `read_at` echo wait → `candidates` → `command_rules::check`): block → `\x03` + tool error, approve → `agent_approval` (45 s; still waiting leaves the line on the prompt and a later `""` + Enter reuses the approval), input after a stopped Enter is dropped (`unsent`). Shells close with the session (`session_closed`), on `shell_close`, or after the session's idle timeout (reaper); shell use touches the session. Audit rows `shell_*` (input only via `describe_input`, 200 chars); recorded tunnels record agent shells (`telepy_terminal_recording.kind = agent`, `Recorder::start_kind`); `/api/sessions` (kind ai) and `/api/ai/sessions` carry `shells`. `browser_open/navigate/read/screenshot/click/type/close` (new scope `browser:use`): `AiBrowser` wraps an ordinary `RemoteBrowser::start` session (same SOCKS, same kasm session, `remote_browser_max_sessions`) in `state.ai.browsers`, counted with SSH sessions in `ai_max_sessions_per_user`, same idle / lifetime / revocation / permission / device-offline reaper (+ `remote_browser.ping` keeps it alive and detects it gone), step-up refused, presence kind `browser` with client = app, `browser_open` / `browser_close` gateway events, `AI-SESSION-OPENED/CLOSED` + `mcp.session_*` webhooks with `kind: "browser"`; ending it from Live sessions closes it there (`ai::browser::close(.., by)`) and later tools say "ended by <user>" (`closed_reason`). Actions go backend → session-manager `POST /sessions/<id>/cdp` (X-Internal-Token, ≤ 30 s) → `cdp.py` (stdlib, own minimal WebSocket client) → Chromium's `--remote-debugging-port=<CDP_BASE 9300 + display>` on the container's loopback only; the backend never talks CDP. URLs pass `ai::browser::normalize_url` (http / https only — `file:` would read the container). Screenshots are MCP image blocks (≤ 1280 px), never stored; `browser_type` text is audited by length unless `sensitive: false`. Frontend: `lib/aiAccess.ts` (`SCOPES`, `TOOL_LABELS`, `REACH_BRANCHES` + pure `reachFor`, tested), the MCP page's "What can an app reach?" button → `components/mcp/AgentReachDialog.tsx` (app ─ Telepy ─ device ─ LAN / internet, branches lit by the picked connected app's scopes), `SCOPE_META['browser:use']` (can change), activity category `browser` + screenshot note, Live sessions "N shells" chip, Recordings "MCP agent" chip; copy under `mcp.reach.*`, `activity.tool.*`.
