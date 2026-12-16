---
paths:
  - "src/backend-api/src/db/audit_chain.rs"
  - "src/backend-api/src/db/retention.rs"
  - "src/backend-api/src/api/logs.rs"
  - "src/backend-api/src/gateway/logfile.rs"
  - "src/backend-api/tests/audit_chain.rs"
  - "src/backend-api/tests/audit_reseal.rs"
  - "src/frontend/src/app/tunnels/logs/**"
  - "src/frontend/src/app/tunnels/admin/logs/**"
  - "src/frontend/src/components/logs/**"
  - "src/frontend/src/components/health/AuditResealDialog.tsx"
  - "src/frontend/src/components/ui/timeline.tsx"
  - "src/frontend/src/hooks/useLogsPage.ts"
  - "src/frontend/src/hooks/useStickyBar.ts"
  - "src/frontend/src/lib/gatewayLogs*.ts"
  - "src/frontend/src/lib/timeline*.ts"
  - "src/frontend/src/lib/auditReseal*.ts"
  - "src/backend-api/src/gateway/mod.rs"
  - "src/backend-api/src/db/sign_ins.rs"
  - "src/backend-api/src/db/ai_audit.rs"
  - "src/backend-api/src/api/health.rs"
  - "src/backend-api/src/doctor.rs"
  - "src/backend-api/src/api/schemas/health.rs"
  - "src/backend-api/tests/logs_api.rs"
  - "src/frontend/src/hooks/useServerHealth.ts"
  - "src/frontend/src/components/health/ServerHealthView.tsx"
  - "src/frontend/src/components/activity/AiActivityView.tsx"
  - "src/backend-api/tests/doctor.rs"
---

# Logs and the audit trail — gateway events, the Logs pages, tamper evidence

Covers: Gateway events, the Logs / Audit log pages, the tamper-evident chain, re-sealing.

- **Gateway events and the two Logs pages:** Gateway events (accepted / forward / disconnect / refused …) go to the `telepy_gateway_event` table (capped at 100k rows; 90 days via `db::retention` — rows carry source IPs) and are also appended sshd-style to `/logs/ssh-gateway.log`; `/api/log/ssh/events?limit=&tunnel_id=` returns them as JSON (what the Logs page uses; oldest first) and `/api/log/ssh` renders the last 500 as sshd-style text (200 with an empty string when there are none). **Both are scoped by `?scope=`:** `mine` (default, **admins too**) = events of tunnels you own or that are shared with you (a foreign `tunnel_id` is a 404, except that an admin may name any tunnel); `all` = admins only (403 `admin_only`): every event incl. the tunnel-less ones (`listening`, groups, tokens…; `tunnel_id=none` = only those). Events carry `tunnel_name`; `GET /api/log/tunnels` (admins) lists every tunnel with its owner for the admin filters. The Logs page (`/tunnels/logs?tunnel=<id>`, mine) and the admin section's **Audit log** (`/tunnels/admin/logs`, all: owners in the tunnel select, a "Site events" choice / chip, Verify integrity) share `components/logs/LogsView.tsx` (`useLogsPage(scope)`); keeps the tunnel filter in the URL and the tunnel actions menu deep-links to it; event badges key off the structured `event` field (`logs.event.*` i18n keys), not message text; the kind → badge tone / category table (needs attention / connections / sessions / settings & actions) and the filters are pure helpers in `lib/gatewayLogs.ts` (`gatewayLogs.test.ts`) — add every new gateway event kind there.
- **Day-grouped event lists** (the Logs and AI activity pages) share `lib/timeline.ts` (local day keys, today / yesterday headings, search-hit segments; `timeline.test.ts`), `components/ui/timeline.tsx` (`TimelineDay`, `Highlighted`) and `hooks/useStickyBar.ts`: the page scrolls as a whole (no inner scroll box — the card is `overflow-clip`, which keeps sticky working), the filter bar sticks under the header from `sm`, each day heading under the bar (`--sticky-bar`, measured), and "Load older" raises `limit` (Logs: steps of 500 up to 5000); a refresh / load keeps the list and the scroll position, and the end text waits until the larger page arrived.
- **Tamper evidence (`db/audit_chain.rs`; tests in the module + `tests/audit_chain.rs`):** `telepy_gateway_event`, `telepy_sign_in_event` and `telepy_ai_audit_event` are SHA-256 hash chains (`prev_hash` / `hash` = length-prefixed fields + row id + previous hash; pre-upgrade rows stay NULL and count as `unhashed_before`); **every insert goes through `audit_chain::append`** (per-table mutex, one transaction) and every delete through `audit_chain::prune_through`, which first writes a `prune` row to `telepy_audit_anchor` so verification resumes from it. **Database identity in the anchors file:** each DB has a random chain id (a `kind='chain'` row in `telepy_audit_anchor`, created idempotently by `ensure_chain_id` before the first checkpoint) and every checkpoint line carries it as `db`; verification skips lines of another database (`checkpoints_foreign`) and still compares lines without `db` (written before) — a DB restored / replaced under the same log dir used to report `checkpoint_mismatch` on rows of the old one (production 2026-10-30, row 58). `TableReport` also has `chain_broken_at` / `chain_reason` / `chain_issues` and `checkpoint_broken_at` / `checkpoint_reason` besides the first-issue `broken_at` / `reason`. The chain heads are appended every 10 min and after each prune to `<log_root>/audit-anchors.log` (JSON lines; ship it elsewhere) plus a `checkpoint` anchor row, so a fully recomputed chain is still caught; `GET /api/log/audit/verify` (superusers) walks all three tables and those checkpoints, and the Logs page's "Verify integrity" action shows the result (plus each table's last re-seal and the lines it set aside).
- **Re-seal (`audit_chain::reseal` / `reseal_plan`, `split_retired` pure; `GET /api/site/health/audit` = dry run, `POST /api/site/health/audit/reseal {fingerprint, note, reauth?}`; tests `tests/audit_reseal.rs` + unit tests incl. 100k rows):** once an admin knows why the chain fails (restored / replaced database, a known edit), the failing tables are re-hashed from the rows as they are (`rehash` walk from the newest prune anchor; edited rows are **not** changed back), and the anchors file gets a `reseal` line (`CheckpointLine.reseal` id + `by` + `note`; the table's head) — verification then sets aside every earlier line of that table (`checkpoints_retired`) and compares from the reseal line on. A reseal line only counts when `telepy_audit_reseal` has the same id (one row per table: rehashed, from_row, retired, the doctor's problem text, who, note; kept for good), so a hand-added line does nothing. Order per table under its head lock: re-hash in a write transaction → append the file line → insert the record → commit (a failed file write rolls back; a line left by a failed commit is unknown to the DB). The endpoint needs superuser + note (1–500) + reauth + the audit-log fingerprint the page showed (409 `changed`, 400 `not_a_problem` unless it fails) and writes an `audit_reseal` gateway event after the new head; any later edit — before or after the re-seal — fails the check again. Not offered by the CLI (the server's cached chain heads would go stale). Frontend: `components/health/AuditResealDialog.tsx` (the card's "Re-seal…" next to Acknowledge; path found ─ re-seal ─ new baseline ─ on record ─ red again, per-table plan, when-to-use / what stays callouts, earlier re-seals paged 5 / 10 / 25 in `telepy.resealHistoryPageSize`), pure + tested `lib/auditReseal.ts`; copy under `health.reseal.*`.
