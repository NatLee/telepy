---
paths:
  - "src/backend-api/src/auth/**"
  - "src/backend-api/src/mfa/**"
  - "src/backend-api/src/oidc/**"
  - "src/backend-api/src/api/auth.rs"
  - "src/backend-api/src/api/mfa.rs"
  - "src/backend-api/src/api/oidc.rs"
  - "src/backend-api/src/api/web_sessions.rs"
  - "src/backend-api/src/db/mfa.rs"
  - "src/backend-api/src/db/oidc.rs"
  - "src/backend-api/src/db/web_sessions.rs"
  - "src/backend-api/tests/mfa_api.rs"
  - "src/backend-api/tests/oidc.rs"
  - "src/backend-api/tests/web_sessions.rs"
  - "src/backend-api/tests/auth_api.rs"
  - "src/backend-api/tests/google_login.rs"
  - "docs/sso*.md"
  - "src/frontend/src/lib/auth.tsx"
  - "src/frontend/src/lib/mfa*.ts"
  - "src/frontend/src/lib/sso*.ts"
  - "src/frontend/src/lib/webauthn*.ts"
  - "src/frontend/src/lib/webSessions*.ts"
  - "src/frontend/src/lib/session*.ts"
  - "src/frontend/src/lib/loginErrors*.ts"
  - "src/frontend/src/hooks/useOidcProviders.ts"
  - "src/frontend/src/hooks/useLoginPage.ts"
  - "src/frontend/src/hooks/useFirstLogin.ts"
  - "src/frontend/src/hooks/useSecuritySettings.ts"
  - "src/frontend/src/components/sso/**"
  - "src/frontend/src/components/auth/GoogleSignIn.tsx"
  - "src/frontend/src/components/settings/OidcProviders.tsx"
  - "src/frontend/src/components/layout/SsoLinks.tsx"
  - "src/frontend/src/components/layout/SecuritySettings.tsx"
  - "src/frontend/src/components/layout/SignInDevices.tsx"
  - "src/frontend/src/components/layout/Session*.tsx"
  - "src/frontend/src/app/login/**"
  - "src/frontend/src/app/first-login/**"
  - "src/frontend/src/app/tunnels/sso/**"
---

# Sign-in — two-factor, single sign-on, web sessions, your devices

Covers: Two-factor sign-in, single sign-on (OIDC), web sign-in sessions, your devices.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `auth-two-factor.md` | Two-factor sign-in |
| `auth-sso.md` | Single sign-on (OIDC) |
| `auth-sessions.md` | Web sign-in sessions |
| `auth-devices.md` | Your devices |

- **Google sign-in (`auth/google.rs` id_token check, `api::auth::google_sign_in`; tests `tests/google_login.rs`):** `email_verified` must be true (else 403 `google_email_unverified`), then the email's domain must be allowed. The account is found by the Google account first (`social_account` provider `google`, `unique_id` = `sub`, the same value the Django era stored), whatever the email is now. Only an unlinked `sub` falls back to the email's local part as the username: a same-named account linked to another Google account is refused (409 `google_account_taken`, sign-in history reason of the same name; it used to let e.g. `ada@corp.example` into the `ada` made by `ada@gmail.com`), a password account gives 409 `google_account_conflict`, no account creates one when registration is open. Frontend codes: `lib/loginErrors.ts`. **The button needs the page's origin** (`components/auth/GoogleSignIn.tsx`): under `Referrer-Policy: no-referrer` Google answers 400 "origin is not allowed" and draws nothing. `/oauth/*` had that until 2026-12-27, so nobody could use Google where an app or `telepy login` sends people to sign in (tried against the real Google; `strict-origin` works). Google can also confirm it's them: **The first second factor** in `auth-two-factor.md`.
- **Password sign-in limit (`signin_limit.rs` pure + unit tests, `api::auth::obtain_token`; test `too_many_wrong_passwords_lock_that_account_name_for_a_while` in `tests/auth_api.rs`):** attempts are counted per (account name **as given**, client source) in memory (`state.signin_limits`, moka, ≤ 1 day) — accounts are case-sensitive, so `Admin` signing in does not clear `admin`; a name over 256 bytes is keyed by its SHA-256 and an IPv6 address by its /64 (`name_key`, `source_key`). **Every attempt is charged before the password is checked** (`SignInLimits::begin`: lock check + count in one step under a mutex; a success clears it), so a burst of parallel requests gets only the cap's worth of password checks (test `a_burst_of_parallel_wrong_passwords_gets_only_the_caps_worth_of_checks`); `signin_max_failures` (site setting, default 5, 0 = off, ≤ 100) wrong passwords within a window as long as the lockout lock that pair for `signin_lockout_minutes` (default 15, 1–1440), lifting by itself. While locked the password is not checked: 429 `{detail, code: too_many_attempts, retry_after}` (the locking failure answers it too); a success clears the pair. Unknown names count as well and pay one PBKDF2 (`auth::password::burn`), as do accounts without a password (Google / SSO only), so timing doesn't reveal which accounts exist. Keyed on the pair so a guesser locks out only their own address — behind a proxy that hides client addresses (`TRUSTED_PROXY_HOPS` / `CLIENT_IP_HEADER` unset) every client shares one IP and a lockout hits everyone using that name. The locking failure writes sign-in history reason `locked`. Passkeys, SSO and the 2FA step have their own paths (2FA: `mfa::MAX_FAILURES`). Frontend: `lib/loginErrors.ts` `too_many_attempts` → `login.tooManyAttempts` with `{minutes}`; the fields sit on Site settings → Sign-in by their `signin_` prefix.
