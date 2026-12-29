---
paths:
  - "src/backend-api/src/db/web_sessions.rs"
  - "src/backend-api/src/api/auth.rs"
  - "src/backend-api/src/auth/sessions.rs"
  - "src/backend-api/tests/web_sessions.rs"
  - "src/frontend/src/components/layout/SignInDevices.tsx"
  - "src/frontend/src/lib/auth.tsx"
  - "src/frontend/src/lib/session.test.ts"
  - "src/frontend/src/lib/session.ts"
  - "src/backend-api/src/auth/jwt.rs"
---

# Web sign-in sessions

A part of `auth.md`, which loads with every file of its area and lists the other parts.

- **Web sign-in sessions (`auth/sessions.rs`, `db/web_sessions.rs`; test `tests/web_sessions.rs`):** every login opens a `telepy_web_session` row and the refresh token carries its id (`sid`). `POST /api/auth/token/refresh` **rotates**: it returns a new `access_token` **and** `refresh_token` and slides the row's expiry, so people who keep using Telepy never get logged out; the token just replaced still works for `ROTATION_GRACE` (60 s: two tabs renewing at once, a lost response) and gets the *same* new token back; used later, or one further back at any time = someone else may hold it → the whole session is revoked (`revoked_reason = reuse`) and the audit log says which browser it was and where the token was used (`sign_in_reused`). `POST /api/auth/logout {refresh}` revokes (public, no access token needed; always 200); a disabled account cannot renew (401 `signed_out: disabled`; disabling revokes every session with reason `disabled`, see **Access loss**, and `db::web_sessions::create` starts none for an account that is off: a sign-in that had passed its checks a moment before used to leave one that worked once the account was on again); pre-upgrade tokens (no `sid`) get a session on their first renewal. Lifetimes are the site settings `signin_lifetime` (default 30 days, 5 min – 365 d; the whole sign-in, sliding) and `signin_access_lifetime` (default 1 h, 1 min – 24 h), read at issue time (`sessions::lifetimes`); the old `ACCESS_TOKEN_LIFETIME_MINUTES` / `REFRESH_TOKEN_LIFETIME_DAYS` env vars are gone. `confirmed_at` = when Google or single sign-on last said it's them (**The first second factor** in `auth-two-factor.md`); a renewal leaves it. Expired / revoked rows are purged a day later by `db::retention`. Frontend: `lib/session.ts` (pure, tested: JWT `exp` / `iat`, the renewal lead = 2 min capped at half the lifetime, which 401s never renew), `lib/api.ts` `refreshSession({force})` = single flight + a Web Lock across tabs + re-reads localStorage after the lock (another tab may have renewed) and stores both tokens, outcome `ok | rejected | error`; `apiFetch` renews and retries **once** on a 401 (login endpoints and token-less requests excepted) and only a *rejected* renewal dispatches `api:unauthorized` (an unreachable server leaves the sign-in alone); `AuthProvider` renews in the background before expiry, at once when a tab becomes visible and is due, re-arms on `telepy:access-token` / `storage`, follows a sign-out from another tab, and calls `revokeSession` on logout. **The context's `accessToken` is not updated on background renewals** — the terminal / file-manager / remote-browser effects depend on it and would tear their sessions down — so anything that sends a token reads `localStorage` at send time (apiFetch, the sockets' auth frame; `RemoteBrowserPanel` uses `apiFetch`). Settings page: the **Sign-in** tab (`?tab=signin`, keys `signin_*` + `mfa_*`); seconds-based settings are edited with `DurationField` (number + seconds / minutes / hours / days, stored as seconds).
