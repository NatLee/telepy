---
paths:
  - "src/backend-api/src/db/mfa.rs"
  - "src/backend-api/tests/mfa_api.rs"
  - "src/frontend/src/lib/mfa*.ts"
  - "src/frontend/src/lib/webauthn*.ts"
  - "src/frontend/src/hooks/useSecuritySettings.ts"
  - "src/frontend/src/components/layout/SecuritySettings.tsx"
  - "src/backend-api/src/api/mfa.rs"
  - "src/backend-api/src/auth/extractor.rs"
  - "src/backend-api/src/mfa/mod.rs"
  - "src/backend-api/src/mfa/passkey.rs"
  - "src/frontend/src/components/layout/SsoLinks.tsx"
  - "src/frontend/src/hooks/useLoginPage.ts"
  - "src/backend-api/src/api/auth.rs"
  - "src/backend-api/src/auth/mcp.rs"
---

# Two-factor sign-in

A part of `auth.md`, which loads with every file of its area and lists the other parts.

- **Two-factor sign-in (`mfa/`, `mfa/passkey.rs`, `api/mfa.rs`, `db/mfa.rs`; tests `tests/mfa_api.rs`):** an account has 2FA when it has an enabled TOTP or at least one passkey. `/api/auth/token` and `/api/auth/google/token` then answer `{mfa_required, mfa_token, methods}` instead of tokens (`api::mfa::complete_login`); `POST /api/auth/mfa/verify` finishes with `totp` / `recovery_code` / `passkey` (options from `/api/auth/mfa/passkey/options`). Passwordless: `POST /api/auth/passkey/options` (discoverable, `mediation: conditional`) → `POST /api/auth/passkey/login`. Management under `/api/auth/mfa*` and `/api/auth/passkeys*`; adding/removing a factor and regenerating recovery codes need a `reauth` proof once the account has any factor (`require_reauth`, 403 `code: reauth_required`), and so does approving an MCP app on the OAuth consent page. Admin reset: `DELETE /api/user/users/{id}/mfa`. TOTP = RFC 6238 SHA-1/6/30 s, ±1 step, last step stored (no replay, compare-and-set); the secret is AES-256-GCM-sealed with a key derived from `SECRET_KEY` (rotating it breaks existing TOTP — users fall back to passkeys / recovery codes / admin reset). Recovery codes: 10, SHA-256 only, issued with the first factor and cleared with the last. Lockout: 10 failures per user per 15 min (a success resets it), 5 tries per `mfa_token`, challenges and WebAuthn ceremonies live in memory for 5 min and are single use. Passkeys use `webauthn-rs` 0.5 (links OpenSSL; `libssl-dev` / `libssl3` in the Dockerfile), RP ID = host of `PUBLIC_URL` / forwarded headers (`localhost` allows any port; IP addresses are rejected because browsers refuse them); credentials are stored as the serialised `Passkey` with the counter updated on use. Error bodies are `{error, code}`. Frontend: `lib/webauthn.ts` converts the webauthn-rs JSON options to/from `navigator.credentials` (no library; registration asks for `residentKey: "preferred"` so autofill can find the passkey), `lib/mfa.ts` maps error codes to `security.*` keys, `hooks/useReauth.tsx` + `components/auth/ReauthDialog.tsx` are the promise-based "confirm it's you" step used by `components/layout/SecuritySettings.tsx` (the Security tab of the preferences modal) and the OAuth consent page, `RecoveryCodesDialog` shows codes once; the login page (`hooks/useLoginPage.ts`) handles `mfa_required`, the passkey button and conditional-UI autofill (`autocomplete="username webauthn"`, aborted before any modal passkey prompt); admins reset a user from Settings → Users → Manage. **Required factors:** two independent site switches `mfa_require_totp` / `mfa_require_passkey` (default off; an admin can only turn one on once their own account has that factor, 400 field error otherwise). While an account lacks a required factor (`api::mfa::enrollment_missing`, flags cached ≤ 5 s in `MfaStores.requirement`, invalidated on save) the `AuthUser` extractor answers 403 `{error, code: mfa_enrollment_required, missing}` everywhere except `mfa::allowed_while_enrolling` (profile, `/api/user/settings`, `/api/auth/mfa*`, `/api/auth/passkeys*`, `/api/auth/sign-ins`), WebSockets close with 4007 (notifications still connect), MCP tokens are `invalid_token`; logins still succeed. The profile carries `mfa_missing`, and `AppLayout` then shows `components/auth/EnrollmentGate.tsx` (explanation + `SecuritySettings` + sign-out, "Continue" once done so the recovery codes dialog survives); `apiFetch` refetches the profile on that 403.
