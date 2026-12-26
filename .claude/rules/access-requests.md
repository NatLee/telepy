---
paths:
  - "src/frontend/src/lib/accessRequests*.ts"
  - "src/frontend/src/hooks/useAccessRequests.ts"
  - "src/frontend/src/components/tunnels/AccessRequests.tsx"
  - "src/backend-api/src/api/access_requests.rs"
  - "src/backend-api/src/api/sharing.rs"
  - "src/backend-api/src/db/access_requests.rs"
  - "src/backend-api/src/db/sharing.rs"
  - "src/backend-api/src/features.rs"
  - "src/backend-api/tests/access_requests.rs"
  - "src/frontend/src/components/tunnels/ShareModal.tsx"
  - "src/frontend/src/components/tunnels/ShareModalSharedList.tsx"
---

# Access requests

A part of `access.md`, which loads with every file of its area and lists the other parts.

- **Access requests (`api/access_requests.rs`, `db/access_requests.rs`; test `tests/access_requests.rs` on the SSH lab):** a sharee below ADMIN asks for accounts they can't use yet and/or a higher permission for 15 min – 7 days with an optional reason (`POST /api/reverse/server/{id}/access-requests` `{account_ids, permission, duration_secs, reason}`; one pending per person per tunnel, 409 `request_pending`); `GET` the same path = owner / ADMIN: pending + recent requests (`can_decide`), sharees: their own + every account of the tunnel with `allowed` / `until` (names are visible so they know what to ask for). Owner / ADMIN sharees decide with `POST /api/reverse/access-requests/{rid}/approve` (`{duration_secs?}` overrides) or `/deny`; the requester withdraws with `DELETE`. A request is decided once: approving happens inside the change it makes (`Change::Grant`, one transaction, see `access-change.md`), declining and withdrawing are compare-and-set on `status` (`db::access_requests::decide`). Whoever answers one that is no longer open gets 409 `already_decided` with `request`, the item as it is now: that is where the CLI takes "by whom, how, and how long ago" from (nobody in `decided_by` = it was closed because the share ended). On a tunnel that asks people to confirm it's them, approving asks for it, declining does not. An approval is a **temporary grant**: allow-list rows with `expires_at` (`tunnels_tunnelsharingallowedusername.expires_at`; a later grant extends, permanent rows are never touched) and a raised permission with `tunnels_tunnelsharing.base_permission` + `permission_until`. Both stop counting at their time even before the reaper runs (`Sharing::permission()`, the allow-list queries filter `expires_at`); `access_change::settle_due` deletes the rows / puts the permission back at that very time. A manual permission change (`Change::Edit` with a level) ends a raise; editing the allow-list keeps a temporary account temporary; ending a share cancels pending requests. Only one raise is remembered, so approving a higher permission for a shorter time replaces a lower, longer one. Notifications: `ACCESS-REQUEST-CREATED` (owner + ADMINs), `ACCESS-REQUEST-DECIDED` (requester), `ACCESS-REQUEST-UPDATED` (deciders, the actor included, so badges refresh); a grant ending sends `TUNNEL-PERMISSION-UPDATED` with `temporary_ended`. Every step is an `access_request` gateway event (the tunnel's Logs) that names the sign-in it was made with; the person the request is about gets no second `share` line. List items carry `access_requests` (pending count, owner / ADMIN only). Frontend: `components/tunnels/AccessRequests.tsx` — `RequestAccessDialog` (tunnel menu "Request access" for sharees below ADMIN, and the terminal page's no-accounts screen, which reloads once approved), `AccessRequestsPanel` at the top of the share dialog, `TemporaryGrantText` on shared rows; the card's "N to review" chip opens the share dialog; `hooks/useAccessRequests.ts`, pure helpers in `lib/accessRequests.ts`; copy under `share.request.*`.
