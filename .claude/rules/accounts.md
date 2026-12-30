---
paths:
  - "src/backend-api/src/password_rules.rs"
  - "src/backend-api/src/ways_in.rs"
  - "src/backend-api/tests/ways_in.rs"
  - "src/frontend/src/lib/waysIn*.ts"
  - "src/backend-api/tests/create_users.rs"
  - "src/backend-api/tests/cli_account.rs"
  - "src/cli/src/account.rs"
  - "src/cli/src/admin_users.rs"
  - "src/backend-api/src/api/admin_cli.rs"
  - "src/backend-api/tests/cli_admin.rs"
  - "src/frontend/src/components/users/CreateUser*.tsx"
  - "src/frontend/src/hooks/useCreateUser.ts"
  - "src/frontend/src/lib/createUser*.ts"
  - "src/backend-api/src/api/registrations.rs"
  - "src/backend-api/src/db/registrations.rs"
  - "src/backend-api/tests/registration.rs"
  - "src/frontend/src/app/register/**"
  - "src/frontend/src/hooks/useRegister*.ts"
  - "src/frontend/src/lib/registration*.ts"
  - "src/frontend/src/components/users/Registration*.tsx"
  - "src/frontend/src/components/users/MembershipPick.tsx"
  - "src/frontend/src/components/settings/RegistrationMode.tsx"
  - "src/frontend/src/hooks/useRegisterQueue.ts"
  - "src/backend-api/src/api/passwords.rs"
  - "src/backend-api/src/db/passwords.rs"
  - "src/backend-api/tests/passwords.rs"
  - "src/backend-api/tests/data/password_rules.json"
  - "src/frontend/src/lib/passwordRules*.ts"
  - "src/frontend/src/lib/passwordReset*.ts"
  - "src/frontend/src/app/account-setup/**"
  - "src/frontend/src/components/passwords/**"
  - "src/frontend/src/hooks/usePassword*.ts"
  - "src/frontend/src/hooks/useAccountSetup.ts"
  - "docs/accounts*.md"
---

# Accounts — passwords, reset links, temporary passwords

Covers: Passwords (change, first password, reset links, temporary passwords, the server command), the #569 plan.

Issue #569 asked for admin-made accounts with registration closed. The plan, in this order: (1) passwords — this note; (2) admins create users (setup link, roles and groups); (3) registration closed / requires approval / open; (4) `telepy password` + `telepy mfa`; (5) `telepy admin users`. Decisions (the user, 2026-12-08): a reset sends a **one-time link** by default, and a **temporary password** button exists too — it removes the person's second factors, and at the next sign-in they must choose their own password and, if they had two-step sign-in, set one up again; self-registration defaults to approval, an admin may choose open (direct); declined requests are kept 7 days; SSO providers get no approval step for now.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `accounts-registration.md` | Admins create accounts; registration closed / approval / open |
| `accounts-cli.md` | `telepy password`, `telepy mfa`, `telepy admin users` |
| `accounts-passwords.md` | Passwords: your own, reset links, temporary passwords |

- **Password rules (`password_rules.rs` pure + unit tests, mirrored by `lib/passwordRules.ts`; shared cases `src/backend-api/tests/data/password_rules.json` read by both):** `problem(password, username, current) → None | too_short | too_long | same_as_username | unchanged`, checked in that order: fewer than 8 or more than 1024 **characters** (Unicode scalar values: Rust `chars().count()`, JS `[...s].length`, never `.length`); equal to the username (trimmed) ignoring **ASCII** case only (`eq_ignore_ascii_case`; JS folds A–Z by hand, not `toLowerCase`, so `À` ≠ `à` on both sides); equal to the password being replaced. Every path that sets a password goes through it: change, link, temporary password, `telepy-server reset-password --temporary`. The first-login page uses the same helper. Strength (`passwordStrength`) stays a frontend hint, never a rule.
- **Data (`db/passwords.rs`):** `telepy_password_link` (id, user_id, token_hash = SHA-256 hex of the secret (`oauth::hash_token`), created_by NULL = the server command, created_at, expires_at, used_at, revoked_at) — at most one live link per account: issuing one revokes the others; `telepy_account_pending` (user_id PK, must_change_password, reenroll_factor, set_by, set_at) — the temporary-password state, deleted once nothing is pending. Both read through `state.mfa.pending` (the whole pending map, cached ≤ 5 s, invalidated on every write) so a request costs no extra DB read. `db::retention` drops links 30 days after they ended. **A password is never written by itself**: `db::users::set_password_on(conn, …)` only exists inside a transaction, and the ways to write one are `db::passwords::redeem_link` (use the link up — compare-and-set — + password + end "replace it first"; `None` = the link was no longer usable and nothing was written), `change_password` (password + older links revoked + to-do ended), `set_temporary_password` (password + `db::mfa::reset_on` + links revoked + the to-do, whose `set_at` is also where the 7 days count from) and, for a new account, `api::users::create_user` (`set_pending_on` in the write that makes it). Written as separate statements, a stop in between left a spent link with the old password, or a temporary password in force with neither "must be replaced" nor an end date. Session sign-outs, the pending-map invalidation and the event stay after the commit. Test `a_password_write_that_fails_halfway_changes_nothing` (`RAISE(ABORT)` triggers, `tests/passwords.rs`).
- **Always a way in (`ways_in.rs` pure `WaysIn` + `of` / `stranded_by_provider`, mirrored by `lib/waysIn.ts`; tests `tests/ways_in.rs` + unit tests in both):** the user's rule 「使用者一定要有一個方法能登入」. A way in = a usable password, a passkey, a Google link while the server has Google sign-in, or a link to an SSO provider that is switched on; TOTP and recovery codes are not. Refused with 400 `last_sign_in_method`: deleting your last passkey (`api::mfa::passkey_delete`), an admin's two-step reset when passkeys are the only way in (`admin_reset`; the temporary password is the way), unlinking your last SSO (`api::oidc::unlink`, replaced `db::oidc::other_ways_in`; `links_json` reports Google from `ways_in` so `lib/sso.canUnlink` agrees). Deleting an SSO provider = 409 `would_lock_out` + `users` (≤ 20) + `count` while active accounts sign in only through it (disabled ones don't count; the old test now disables `frank` first); switching it off = the same 409 unless `confirm_lock_out: true` (kept for emergencies; the `sso_provider` event names who, up to 20 as in the question). **A provider that is off is no way in and keeps no password to itself either** (`passwords::managed_by` asks the same `sso_on`): that is how an administrator helps those it leaves outside, and how a provider is retired (off → a reset link or temporary password each → delete; test `a_provider_can_be_retired_without_leaving_anybody_outside`). While passwords stayed "managed" with the provider off, its delete asked for something the server refused, and those people could not be helped at all. The profile and the admin password state carry `ways_in {password, passkeys, google, sso [{id, name}]}`; the Security tab disables the last passkey's Remove with `security.lastWayPasskey`, the Manage modal disables Reset two-step with `security.adminResetLastWay` (it learns the ways from `UserPasswordSection`'s `onState`), the providers list asks once more (`sso.admin.lockOut*`), from its switch and from the editor alike (`useOidcProviders.change`: the 409's `users` once passed for a field error there, so the editor neither saved nor said why).
- **The gate reuses two-step enrolment:** `api::mfa::enrollment_missing` puts `"password"` first while `must_change_password`, and `"factor"` while `reenroll_factor` and the account has no factor (left out when a site requirement already asks for `totp` / `passkey`). So the `AuthUser` extractor (403 `mfa_enrollment_required` + `missing`; the error text says to choose a password when `password` is missing), WebSockets (4007), personal / OAuth tokens (invalid), the profile's `mfa_missing` and the frontend's `EnrollmentGate` all follow without a second mechanism. `POST /api/auth/password` is on `mfa::allowed_while_enrolling`. `reenroll_factor` is cleared by `recovery_after_change` once a factor exists, so removing every factor later does not bring the gate back.
- **Server command:** `telepy-server reset-password <username> [--expires 72h] [--keep-sign-ins]` prints the link (the path alone when `PUBLIC_URL` is unknown); `--temporary` reads a password from `TELEPY_TEMPORARY_PASSWORD` or a prompt and does what the temporary-password button does. For when no administrator can sign in.
- **Events (tunnel-less, admin Audit log; how they are written: `logs-audit-changes.md`):** `user_created`, `registration`, `admin_role`, `user_disabled` / `user_enabled`, `user_signed_out`, `password_changed`, `password_link` (sent / revoked / used, with who and until when), `password_temporary`, `mfa_changed`, `mfa_reset`, `user_key`, `api_token`, `connected_app`, `cli_sign_in`.
