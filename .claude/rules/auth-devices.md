---
paths:
  - "src/backend-api/src/api/web_sessions.rs"
  - "src/backend-api/src/api/auth.rs"
  - "src/backend-api/src/api/oidc.rs"
  - "src/backend-api/src/auth/api_tokens.rs"
  - "src/backend-api/src/auth/devices.rs"
  - "src/backend-api/src/auth/extractor.rs"
  - "src/backend-api/src/auth/jwt.rs"
  - "src/backend-api/src/auth/sessions.rs"
  - "src/backend-api/src/db/oidc.rs"
  - "src/backend-api/tests/web_sessions.rs"
  - "src/frontend/src/components/layout/SignInDevices.tsx"
  - "src/frontend/src/lib/auth.tsx"
  - "src/frontend/src/lib/webSessions.test.ts"
  - "src/frontend/src/lib/webSessions.ts"
  - "src/backend-api/src/db/web_sessions.rs"
  - "src/frontend/src/components/layout/SessionLifeDiagram.tsx"
---

# Your devices

A part of `auth.md`, which loads with every file of its area and lists the other parts.

- **Your devices — list and sign out web sign-ins (`api/web_sessions.rs`, `auth/sessions.rs` `SessionGuard` / `revoke_sid` / `revoke_all`, `auth/devices.rs`; tests `tests/web_sessions.rs` + unit tests):** access tokens carry the session's `sid` too (`Jwt::access_in`; `Jwt::access` = no sid, tests / tools), and the rows keep `method` / `second_factor` (`token_pair(state, user, meta, method, second_factor)`). `GET /api/auth/sessions` → `{sessions [{id, ip, geo, user_agent, device, created_at, last_seen_at, expires_at, current, sign_in_method, mfa_method}], signin_lifetime, access_lifetime}` (`current` = the request's `sid`, via the `CurrentSession` extractor); `DELETE /api/auth/sessions/{id}` and `DELETE /api/auth/sessions?others=1` (without `others`: all, this one included) revoke with reason `user`; admins: `GET/DELETE /api/user/users/{id}/sessions[/{sid}]` (reason `admin`; an admin signing themselves out everywhere keeps the current browser). **A revocation bites at once:** `sessions::revoked` marks `state.sessions` (moka, 5 s TTL — another process sees a DB revocation within 5 s) so `session_from_access_token` (the `AuthUser` extractor and every WS auth frame) answers 401 `{code: token_not_valid, signed_out: <reason>}`, the refresh endpoint answers the same for `user` / `admin`, and `Hub::session_ended(sid)` closes that browser's sockets with **4010** (close reason = the reason): `ws::auth::first_message*` returns a `SessionWatch` (subscribe first, then re-check the cache) that every auth-frame socket selects on; desktop / RustDesk sessions remember the starting `web_session` and watch it too. Logout and refresh-token reuse go through the same path. `last_used_at` is written on every renewal and at most every 5 min on REST use (`note_use`, in the background). **New-device alert:** a successful sign-in whose country (GeoIP, from the stored IPs) or browser family (`auth::devices::ua_family`, the same table as `lib/userAgent.ts`) is absent from the account's successful sign-ins of the last 90 days (`is_new_device`, pure; an empty history never alerts, and the country only counts once the history has ever shown one — a history of internal addresses only, e.g. before `TRUSTED_PROXY_HOPS` was fixed or GeoIP installed, makes the first visible country no alert) sends `SIGN-IN-NEW-DEVICE {ip, geo, device, user_agent, method, second_factor, at}` to the user and the personal webhook `account.sign_in_new_device` (`sign_ins::record`). Frontend: `components/layout/SignInDevices.tsx` (Security tab above the sign-in history; admin Manage-user modal with `userId`): sessions grouped by browser + OS (`lib/webSessions.ts` `groupSessions`, pure + tested), "This browser" chip, IP + `IpPlace`, signed in / last active / ends, method, per-row sign-out (this browser = normal `logout()`), "Sign out everywhere else" under the list; the i button opens `SessionInfoDialog` (`SessionLifeDiagram.tsx`: sign in ─ this browser's sign-in, renews every N ─ N days unused ─ signed out, this browser's end, other browsers, and what sign-out cuts; data from `sessionDiagram`). `lib/api.ts` keeps the `signed_out` reason (`noteSignedOut` / `signedOut`), `ReconnectingSocket` turns 4010 into `api:unauthorized`, and `AuthProvider` then shows "signed out from another device / by an administrator"; terminals print `security.signedOutXterm`; `NewSignInNotice` (AppLayout) toasts the new-device notification. Copy under `security.devices.*`.
