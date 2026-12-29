---
paths:
  - "src/backend-api/src/permissions.rs"
  - "src/backend-api/src/features.rs"
  - "src/backend-api/src/expiry.rs"
  - "src/backend-api/src/step_up.rs"
  - "src/backend-api/src/api/access.rs"
  - "src/backend-api/src/api/access_requests.rs"
  - "src/backend-api/src/api/sharing.rs"
  - "src/backend-api/src/api/step_up.rs"
  - "src/backend-api/src/api/usernames.rs"
  - "src/backend-api/src/account_name.rs"
  - "src/backend-api/tests/account_names.rs"
  - "src/backend-api/src/api/users.rs"
  - "src/backend-api/src/api/serialize.rs"
  - "src/backend-api/src/db/features.rs"
  - "src/backend-api/src/db/access_requests.rs"
  - "src/backend-api/src/db/sharing.rs"
  - "src/backend-api/tests/features.rs"
  - "src/backend-api/tests/timed_sharing.rs"
  - "src/backend-api/tests/access_requests.rs"
  - "src/backend-api/tests/step_up.rs"
  - "src/backend-api/tests/tunnel_identity.rs"
  - "src/frontend/src/lib/features*.ts"
  - "src/frontend/src/lib/targetUsers*.ts"
  - "src/frontend/src/lib/accountName*.ts"
  - "src/frontend/src/components/tunnels/AccountNameHelp.tsx"
  - "src/frontend/src/lib/accessRequests*.ts"
  - "src/frontend/src/lib/shareExpiry*.ts"
  - "src/frontend/src/lib/shared*.ts"
  - "src/frontend/src/lib/stepUp*.ts"
  - "src/frontend/src/lib/adminAreas*.ts"
  - "src/frontend/src/lib/memberPicker*.ts"
  - "src/frontend/src/lib/peopleMembers*.ts"
  - "src/frontend/src/lib/managedUsers*.ts"
  - "src/frontend/src/hooks/useFeatures.ts"
  - "src/frontend/src/hooks/useAccessPage.ts"
  - "src/frontend/src/hooks/useAccessRequests.ts"
  - "src/frontend/src/hooks/useManageUsersModal.ts"
  - "src/frontend/src/hooks/useShareModal.ts"
  - "src/frontend/src/hooks/useUserManagement.ts"
  - "src/frontend/src/hooks/useReauth.tsx"
  - "src/frontend/src/components/access/**"
  - "src/frontend/src/components/users/**"
  - "src/frontend/src/components/layout/Admin*.tsx"
  - "src/frontend/src/components/tunnels/ManageUsersModal.tsx"
  - "src/frontend/src/components/tunnels/Share*.tsx"
  - "src/frontend/src/components/tunnels/AccessRequests.tsx"
  - "src/frontend/src/components/tunnels/StepUpSetting.tsx"
  - "src/frontend/src/components/tunnels/TargetUsersInfoDialog.tsx"
  - "src/frontend/src/app/tunnels/admin/**"
---

# Access model — permissions, roles, timed sharing, access requests, step-up

Covers: Target accounts dialog, permissions, tunnel identity, feature permissions / roles, people lists, timed sharing, access requests, step-up, mine vs admin.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `access-account-names.md` | Account names |
| `access-roles.md` | Feature permissions and roles |
| `access-requests.md` | Access requests |
| `access-change.md` | Changing who may use a tunnel: the one way in, its rules, "more", the log |
| `access-step-up.md` | Step-up for sensitive tunnels |

- **Target accounts dialog ("Manage target users", `components/tunnels/ManageUsersModal.tsx`, `hooks/useManageUsersModal.ts`, pure + tested `lib/targetUsers.ts`):** `GET /api/reverse/server/{id}/usernames` also returns `can_manage`, `admin_sharees` and per account `shared_with` (sharees whose unexpired allow-list holds it, `db::sharing::allowed_counts`; owner / ADMIN only, else null). The dialog sorts the default first, has search (account / who added it) + buckets (all / shared / not shared / default) from 7 accounts, pages through `usePagination` (`telepy.targetUsersPageSize`), a ★ per row to set / clear the default (`PATCH …/default-username`; the tunnel's REST create / update take `default_username` too, and every path accepts only one of **that tunnel's own** accounts — another tunnel's id and a missing id answer the same 400, create accepts none; test `the_default_account_has_to_be_one_of_the_tunnels_own`), and "What are these accounts for?" → `TargetUsersInfoDialog` (Telepy users ─ allow-list ─ accounts ─ the device's sshd with live counts, plus what / who / default / keys / remove). Copy under `manageUsers.*`.
- **Permissions:** hierarchical tunnel access — VIEW / EDIT / ADMIN — in `permissions.rs`. Target OS accounts (usernames) are managed only by the owner and ADMIN sharees (unique per tunnel); every other sharee may use **exactly** the allow-list the owner/ADMIN set (empty = none — creating a row never grants it). `permissions::allowed_usernames` is the single gate for terminal, files, SFTP, remote browser, scripts and MCP: the device can't tell Telepy users apart (every backend login to a device uses that tunnel's service key), so this list is the only boundary.
- **Tunnel identity is owner / ADMIN only (`api/tunnels.rs` `apply_update` / `single_json`, `api/serialize.rs`, `api/scripts.rs` `may_get_scripts`; test `tests/tunnel_identity.rs` on the SSH lab):** a sharee's job is to connect, not to look after the tunnel, and public keys add nothing to that. The device key (`key` in every tunnel JSON) and the tunnel's own service key (`service_key` in the single retrieve) are null for everyone below ADMIN; the connection scripts (`/tunnels/server/script/{kind}/…`, `POST …/one-time/token`, and the one-time URL itself, re-checked on use) answer 403 below ADMIN — the ssh config (`/tunnels/server/config*`) stays VIEW because sharees need it. **Changing the device key or `reverse_port`** (PUT / PATCH `/api/reverse/server/keys/{id}`) needs owner / ADMIN (EDIT keeps name, description and default account; sending the current value is not a change — a new key would point the tunnel at another machine). A new key goes through `reverse_keys::device_key_problem_except` (the create rules, its own tunnel excepted); a new key (not just a new comment) or port needs `reauth` once the account has a factor, writes `device_key_changed` (fingerprints only) / `reverse_port_changed` and drops the live connection (`AppState::publish_destination` → `Gateway::cut`). Frontend: the tunnel page's key section only for managers (`canChangeKey`; others get `tunnelDetails.keyManagersOnly`), a key change asks to confirm (`useReauth`), the install-script menu item shows for `can_share`, and the terminal's service-key window explains (`terminal.serviceKeysManagersOnly`) instead of falling back to the shared key.
- **People lists at scale (admin):** members of roles, admin-kept groups and personal groups are edited with `components/groups/PeopleMembers.tsx` (current members: search over username / email, pages, remove with undo; add: a type-ahead combobox (`TypeAhead`) and "Paste several" usernames / emails; pure + tested `lib/peopleMembers.ts`) and saved as a **delta** — `POST /api/access/groups/{id}/members`, `POST /api/access/share-groups/{id}/members`, `POST /api/user/groups/{id}/members` `{add?, remove?}` (one transaction; roles: `db::features::apply_role_delta` → `features::written`, groups: `Change::Members`, see `access-change.md`; personal: owner only, active / not yourself / ≤ 200 / adding needs `manages_any`), so two admins editing at once never overwrite each other (`MemberPicker` stays for tunnel / key groups). Role / group lists are compact, sortable, paged, with the selection pinned. Feature access has Everyone + a Roles | People switch, each searched and paged. The Users page filters by role / group, shows each person's role / group counts, selects rows (all matching across pages) for bulk add / remove to roles or groups (groups through the impact preview), its account column is "Account type" (not Role), and on phones the type / status / email fold under the name; the Manage-user modal has a Roles & groups tab (`components/users/UserMemberships.tsx`).
- **Always an administrator (`db::users::ANOTHER_ADMINISTRATOR`; tests `the_administrator_role_never_goes_from_the_last_one` in `db/users.rs`, `the_last_administrator_is_never_switched_off` in `db/access_world.rs`, `two_administrators_…_leave_one` in `tests/directory_log.rs`):** one active administrator is always left. The statement that switches an account off or takes the role carries the condition itself (`set_superuser` → `RoleWrite::LastAdministrator`, `access_world` → `Unfit::LastAdministrator`): the others used to be counted first, so a directory that switched off the last two at the same moment got both. A person is answered 409 `last_admin` (`settings.lastAdmin` on the Users page; only two administrators acting on each other at the same moment meet it, since nobody can do this to themselves). A directory gets the account as it is, still active, and a refusal would only make it try for ever; the log tells the first time it asked.
- **Disabled accounts in sharing (2026-12-15, user: "Alex was disabled and I had to dig to find out"):** `GET /tunnels/shared-users/{id}` rows, the tunnel list's `shared_with[]` and `GET /tunnels/available-users/{id}` carry `is_active` (from `auth_user`; a disabled account keeps its shares but cannot sign in). The share dialog's people list says "N of them have a disabled account" above the rows and marks each (`AccountDisabled` in `ShareModalSharedList.tsx`, also used by the tunnel list's "Shared with N" hover — whose chip gets an amber dot — and the tunnel page's Access tab); the add-person picker still lists disabled people (usable once enabled again), marked. Tested in `tests/rest_api.rs` `sharing_permissions_flow`. Extended the same day (user: "group member lists, access requests, the delete preview"): group shares carry `member_disabled` (names, managers only; `MemberNamesPopover` / `FoldedNames` take `disabled`, the group row says "N disabled"), personal groups mark `member_people[].is_active`, access requests' `requester` carries `is_active` (schema `Requester`; approving a disabled requester changes nothing for them), the delete preview's `sharees[]` and the membership impact preview's `gain` / `lose` people carry `is_active`. The mark is `components/tunnels/AccountDisabled.tsx`. A deleted requester (only possible from old data or a manual delete — the API has no account deletion) comes as `requester.deleted` with no name: shown as "#id · Account deleted" with Decline only. Member search suggestions when adding people to a group mark disabled accounts (`TypeAheadItem.badge`). Tested in `tests/group_shares.rs`, `access_requests.rs`, `tunnel_delete.rs`.
- **Timed sharing (`api/sharing.rs`, `expiry.rs`; test `tests/timed_sharing.rs`):** a share may carry `expires_at` (`tunnels_tunnelsharing.expires_at`, NULL = no end) — set on `POST /tunnels/share/{id}` or changed with `PATCH /tunnels/share/{id}/{uid}/expiry` (`{expires_at: <ISO> | null}`, owner / ADMIN; must be in the future). `sharing::run_expiry` ends a due share the moment its time comes, through the same function as revoke and leave (`access-change.md`): someone a group still gives the tunnel goes by the group from then on, in the same row; for anyone else usernames go back to the owner, the pin and the sharee's device key entries are dropped (keys leave the device). Either way `TUNNEL-UNSHARED` goes out with `expired: true` and says what is left (the tunnels page shows it as a warning). `crate::expiry::{parse_expiry, check_expiry}` (RFC 3339 or `YYYY-MM-DD` = end of that UTC day) is shared with personal key expiry. Owners see `expires_at` in `/tunnels/shared-users`; a sharee's list item carries `share_expires_at`. Frontend: `components/tunnels/ShareExpiry.tsx` (form choice, one-click popover on each shared row, the "Ends in …" chip on the sharee's card), pure helpers in `lib/shareExpiry.ts`; copy under `share.expiry.*`. **A share stops counting the moment `expires_at` passes**, not when `run_expiry` gets to it: every query that decides access reads only live rows. What one person holds on one tunnel is `permissions::effective_for` / `allowed_usernames`, which also see what a group gives once the row has run out and nobody has settled it yet (`access-change.md`); lists use the SQL condition `db::sharing::live(alias)` (`visible_to`, `usernames_visible_to`, `permission_context`, `user_has_any_share`, `tunnels_with_allowed_usernames`), and `db::sharing::get_live` is the same for a single row (the gateway's `reaches`, `ws/tunnel_connection`, `api/usernames`). `db::sharing::get` still returns a run-out row and is for managing it (share list, changing the end). A new access query asks `permissions`, or uses `live`.
- **Mine vs admin section (`components/layout/AdminViews.tsx`, `api::ViewScope`):** every personal page shows the same thing to everyone — an admin sees only their own there — and the site-wide views live in the sidebar's admin section, grouped into **five areas** (`lib/adminAreas.ts` `ADMIN_AREAS`, pure + tested — a test fails when an `app/tunnels/admin/*` page is in no area): **Users & access** (`/tunnels/admin/users` = the user list with search / filters (`lib/managedUsers.ts`) / paging + the Manage-user modal, `components/users/UsersList.tsx`; `/tunnels/admin/access` = feature access), **Site settings** (`/tunnels/settings`), **Rules & alerts** (`/tunnels/admin/commands`, `/notifications`, `/webhooks`), **Site activity** (`/tunnels/admin/logs`, `/sessions`, `/recordings`, `/activity`, `/api-activity`) and **Server health** (`/tunnels/admin/health`). An area with several pages is one sidebar row (`NavLink.children`, expanded only while inside it; `isLinkActive` also matches children that don't share the parent's URL, so the breadcrumb reads area › page) and `app/tunnels/admin/layout.tsx` hands `AdminAreaNav` (the area's pages as tabs; a select on phones) to every page's `PageHeader` through the `PageHeaderNav` context, so the shared views need no prop. New admin page: add it to `ADMIN_AREAS`. List endpoints take `?scope=mine|all` (`ViewScope::parse`: default mine, `all` from a non-admin = 403 `{code: admin_only}`). Admin pages wrap their view in `AdminGate` (non-admins get a note + a link to their own page) and show `AdminChip`; the personal page shows admins an `AdminViewLink` to the admin version. Copy under `admin.*`. `api::sessions::managed` (permission: admins = every tunnel) vs `managed_in(scope)` (what a list shows).
