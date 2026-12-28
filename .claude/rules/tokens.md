---
paths:
  - "src/backend-api/src/webhooks/tokens.rs"
  - "src/backend-api/src/api/api_tokens.rs"
  - "src/frontend/src/components/tokens/ApiTokenCreateDialog.tsx"
  - "src/frontend/src/components/tokens/ApiTokenFlow.tsx"
  - "src/frontend/src/components/tokens/TokenExpiryField.tsx"
  - "src/frontend/src/components/tokens/Machine*.tsx"
  - "src/frontend/src/components/tokens/AccountPicker.tsx"
  - "src/frontend/src/components/tokens/ManagedMachineTokens.tsx"
  - "src/frontend/src/components/tokens/machineTokenItem.tsx"
  - "src/frontend/src/hooks/useManagedMachineTokens.ts"
  - "src/frontend/src/components/api/ApiCallsChart.tsx"
  - "src/frontend/src/lib/apiCallStats*.ts"
  - "src/frontend/src/hooks/useApiCallStats.ts"
  - "src/backend-api/src/api/machine_tokens.rs"
  - "src/backend-api/src/db/machines.rs"
  - "src/backend-api/tests/machine_tokens.rs"
  - "src/frontend/src/lib/machineTokens*.ts"
  - "src/frontend/src/hooks/useMachineTokens.ts"
  - "src/frontend/src/lib/scopeWhere*.ts"
  - "src/frontend/src/components/oauth/ConsentSections.tsx"
  - "src/frontend/src/components/tokens/TokenMap.tsx"
  - "src/frontend/src/components/tokens/TokenGuide.tsx"
  - "src/frontend/src/lib/scopeMap*.ts"
---

# API tokens — expiry and lifetime rules, tunnel tokens

Covers: API token expiry (never-expiring tokens, site lifetime settings, the unused notice), tunnel tokens (formerly machine tokens, the code's `machine_*`).

The token model itself (scopes, allow-list, call log, the API page) is in `api-tokens.md`; the CLI in `cli.md`.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `tokens-tunnel.md` | Tunnel tokens |
| `tokens-call-log.md` | Call log volume |
| `tokens-dialogs.md` | Token dialogs: the permission map |

- **Token expiry (`api::api_tokens::check_expiry` pure + unit-tested, `auth::api_tokens::{NEVER, NEVER_WORD, UNUSED_DAYS}`, `webhooks/tokens.rs`; tests `tokens_may_never_expire_unless_the_site_sets_a_lifetime` in `tests/api_tokens.rs`, `a_never_expiring_token_unused_for_long_is_announced_once` in `tests/webhooks.rs`):** `expires_at` must be stated on create: a date in the future or the word `"never"` — missing / null / `""` is a field error, so no token loses its expiry by accident. "Never" is stored as the sentinel `9999-12-31 23:59:59.999999` because the column is NOT NULL and every liveness check compares it as text; JSON gives `expires_at: null` + `never_expires: true` (`ApiToken::expires_iso`), also in the profile's `credential`. Two site settings: `api_token_max_days` (0 = no limit, the default; ≤ 3650): above 0 new tokens must expire within it (a day of slack: the web sends the end of the local day) and "never" is refused; `api_token_allow_never` (bool, default on): off = "never" is refused for personal tokens (`NEVER_OFF`), any date stays fine. Existing tokens are untouched by both. `GET /api/auth/tokens/routes` carries `limits {max_days, allow_never (= the switch and no max_days), unused_days, max_tokens}` for the create dialog. **Unused notice:** token JSON has `idle_days` (since last use, else creation) and `unused_too_long` (never expires + not revoked + ≥ 90 days); `webhooks::tokens::run` (hourly) emits `token.unused` (Account group; a personal token's owner, or for a tunnel token its creator and the tunnel's owner; push too) once per token (`unused_notice_at`, cleared by `db::api_tokens::touch`, so a later silence is announced again). A notice only, never a revocation. Frontend (`lib/apiTokens.ts`, tested): `tokenExpiryPresets(maxDays)` / `tokenExpiryValue(.., maxDays)`; the create dialog offers Never only after `limits` loaded, shows a warning callout and needs the tick; six choices fold to three columns by container query; list rows show "Never expires" in the warning tone and an "Unused for N days" note; the info dialog's second diagram `TokenLifeFlow` (`tokenLife`: with a date = created ─ in use ─ the date, red; never = created ─ in use ─ N days unused ─ you revoke it, both waiting). CLI: `telepy api tokens` EXPIRES `never`, `whoami` / `doctor` say so. Copy `tokens.expiry*`, `tokens.never*`, `tokens.life.*`, `webhooks.ev.tokenUnused*`, `siteSettings.api_token_max_days.*`.
- **Tunnel tokens — the name:** what people see (UI, docs, CLI output and `--help`, backend messages, log lines, the OpenAPI tag) says **tunnel token** / zh-TW **通道 token** / ja **トンネルトークン** since 2026-12-03; it was "machine token" before, and the owner found it unclear (machine already means LAN hosts and "this machine" all over the product, and the token's point is that it belongs to a tunnel, the pair of a personal token). The code keeps the old name so nothing breaks: API paths `…/machine-tokens`, `machine_token_allow_never`, `keep_machine_tokens` / `machine_tokens_revoked`, the `machine_token` event kind, profile `kind: machine_token` + `machine {…}`, `Feature::MachineTokens`, locale keys `machineTokens.*`, file and function names, the hidden *machine identity*. Below, "machine token" in an identifier is the same thing. New user-facing text says tunnel token.
- **CLI conveniences for tokens (`src/cli`; e2e `a_machine_token_needs_no_tunnel_name_reads_from_files_and_says_when_it_ends`):** **the tunnel name may be left out** when the credential sees exactly one tunnel (always so for a machine token): `resolve("")` / `resolve("@account")` take the only one; `exec` with no target, label or group; `status` / `run` / `vpn` targets are optional (`vpn::split_target`: a first word that is not a tunnel name or id but reads as a network is the first network); `cp` takes `:path` (`target::parse_remote` returns an empty tunnel); `proxy` without a target starts on a machine token's own tunnel instead of listing. **Token sources:** `--token` / `TELEPY_TOKEN`, then `--token-file` / `TELEPY_TOKEN_FILE` (trimmed, one `tpt_` token, `token_from_text` pure), and `login --with-token -` reads standard input. **Expiry notice:** delegated REST answers carry `Telepy-Token-Expires` (`McpPrincipal.token_expires` = `ApiToken::expires_iso`, None for never / OAuth / web; set by `app::token_calls` from `TokenCall.token_expires`); `api::read` prints the notice (`note_expiry`) once per process on stderr when ≤ 7 days remain — no extra request. **Exit codes:** `exit_code` maps a 401 (an `HttpError` or an `Explained`), and a refused sign-in (`SignInGone`), → 3 and a 403 → 4 (through context), else 1; `exec` with one job keeps the remote code (255 when the job failed; with no code, 124 for a timeout, else 1), with several jobs it is 0 only when all succeeded.
- **Scope codes and where they act (`lib/scopeWhere.ts` `SCOPE_WHERE` / `whereNote` / `scopeBeyond` / `deviceUses`, tested; `ScopeCode` / `ScopeChip` in `components/oauth/ConnectFlow.tsx`):** the owner could not tell which row was which scope nor on which machine each one acts (2026-12-04: "is proxy:use a way through the tunnel, or a way into it, or running commands?"). So **every place that grants or shows a scope shows its code** (`proxy:use`) in small muted monospace that takes no room of its own: at the right end of a row (`ScopeChoices` on the consent page and both token dialogs, the connected-app dialog), at the end of a chip (`ScopeChip`: the OAuth sign-in card, the CLI done page; `ApiTokenFlow`), after the name on credential cards, in the strip's tooltip; the API catalogue and the MCP reach dialog already had it. And **every scope row says where it acts** on the consent page (`oauth.where.*`, after the name, ticked or not; the two token dialogs pass `showWhere={false}` and leave it to their `TokenMap`): in Telepy only (`tunnels:read` for an app, `tunnels:join`, `tunnels:share`; `tunnels:manage` is a token-only scope) · in Telepy, and a key check on the device before ssh (`tunnels:read` for the CLI, `whereNote(scope, cli)`: that check has Telepy look at a key file there, and no app can ask for it) · in Telepy, and on the device to clean it (`tunnels:delete`, for the CLI and apps alike; the map draws it at both stops) · a shell on the device (`ssh:exec`) · SFTP on the device (`ssh:files`) · from the device to its network (`network:scan`) · a browser in Telepy, online via the device (`browser:use`) · from the device onwards, no shell (`proxy:use`); the onward ones carry an arrow there, and with `warnBeyond` (both token dialogs: `machineTokens.beyond` / `tokens.beyond`) turn warning-toned once ticked. The consent page stays neutral (a CLI sign-in asks for everything). Descriptions say what a scope does *not* do (`proxy:use`: no shell, no commands, no files; `browser:use`: runs on the Telepy server). User doc: `docs/cli-tokens.md` Scopes table has a "Where it happens" column.
