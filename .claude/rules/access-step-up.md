---
paths:
  - "src/backend-api/src/step_up.rs"
  - "src/backend-api/src/api/step_up.rs"
  - "src/backend-api/tests/step_up.rs"
  - "src/frontend/src/components/tunnels/StepUpSetting.tsx"
  - "src/frontend/src/lib/stepUp.test.ts"
  - "src/frontend/src/lib/stepUp.ts"
---

# Step-up for sensitive tunnels

A part of `access.md`, which loads with every file of its area and lists the other parts.

- **Step-up for sensitive tunnels (`step_up.rs`, `api/step_up.rs`; test `tests/step_up.rs` on the SSH lab):** a tunnel with `require_step_up` (`authorized_keys_reverseserverauthorizedkeys.require_step_up`; owner / ADMIN `PUT /api/reverse/server/{id}/step-up {required, reauth?}` — turning it on needs a second factor of your own (400 `step_up_enroll`), turning it off needs `reauth`) asks **everyone, the owner included**, to confirm with a second factor before a session: `POST /api/auth/step-up {reauth}` → `{token, until, window_secs: 900}` (403 `reauth_required` + methods without a proof, 403 `step_up_enroll` without any factor). The token is browser-bound (SHA-256 in memory, `StepUps` owned by the gateway and shared as `state.step_up`; lost on restart) and travels as the `X-Telepy-Step-Up` header (REST) or the WebSocket auth field `step_up`. Gates: terminal (incl. LAN terminal) and file manager sockets close **4008**; SFTP REST, remote-browser start, desktop start and LAN scan answer 403 `step_up_required` (`api::step_up::check`); AI sessions and MCP `lan_scan` are refused (`mcp::STEP_UP_REFUSAL`; `list_tunnels` shows `requires_step_up`); laptop SSH through the gateway (user-key `direct-tcpip`) passes only while that user confirmed in the web within the window (`StepUps::recent`, like Tailscale SSH check mode), otherwise it is rejected with a `step_up_required` gateway event and a `STEP-UP-REQUIRED` notification. Every tunnel JSON carries `require_step_up`. Frontend: `lib/stepUp.ts` (token in this tab's sessionStorage `telepy.stepUp`, `requestStepUp()` shares one prompt between concurrent callers), `apiFetch` sends the header and retries once after a step-up on 403 `step_up_required`, `reconnectingSocket` / the terminal page / `LanTerminal` send `step_up` and reconnect after a step-up on 4008, `components/auth/StepUpProvider.tsx` (in AppLayout: `ReauthDialog` with a description, or SecuritySettings first when the account has no factor; on `STEP-UP-REQUIRED` the visible tab prompts right away), the card's open buttons confirm before navigating, `components/tunnels/StepUpSetting.tsx` on the tunnel page's Sessions tab, a "Confirm first" chip; copy under `stepUp.*`.
