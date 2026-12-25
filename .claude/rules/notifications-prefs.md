---
paths:
  - "src/frontend/src/lib/notifyPrefs*.ts"
  - "src/frontend/src/hooks/useNotifyPrefs.ts"
  - "src/backend-api/src/api/notify_prefs.rs"
  - "src/backend-api/src/db/notify_prefs.rs"
  - "src/backend-api/src/notify_prefs.rs"
  - "src/backend-api/src/webhooks/catalog.rs"
  - "src/backend-api/tests/notify_prefs.rs"
  - "src/frontend/src/components/notify/NotifyFlow.tsx"
  - "src/frontend/src/components/notify/NotifyPrefsPanel.tsx"
  - "src/frontend/src/components/notify/NotifyMatrix.tsx"
  - "src/frontend/src/hooks/useDesktopNotifications.ts"
  - "src/backend-api/src/push/mod.rs"
---

# Notification preferences

A part of `notifications.md`, which loads with every file of its area and lists the other parts.

- **Notification preferences — in-app toasts and desktop notifications (`notify_prefs.rs` pure + unit tests, `db/notify_prefs.rs`, `api/notify_prefs.rs`; test `tests/notify_prefs.rs` on the lab; frontend pure + tested `lib/notifyPrefs.ts`, store `hooks/useNotifyPrefs.ts`, `components/notify/`):** per catalogue event (`webhooks::catalog::Kind`, only those with an in-app notification: `notify_prefs::channels` — online / offline / command awaiting approval are desktop-only) × channel `toast` | `desktop`, four layers: built-in on → **site default** (`telepy_notify_default (event, channel, enabled NULL = built-in, locked)`; per event "Let people override" = `locked` false, off = **Enforced**) → **my default** (`telepy_notify_pref`, only overrides stored) → **this tunnel** (`telepy_notify_tunnel_mute (user_id, tunnel_id, scope all|status)`, deleted with the tunnel; status = online / offline / degraded / recovered; account events ignore mutes, `share.by_credential` too although it names a tunnel). Effective = locked ? on : (mute covers ? off : mine ?? site ?? on), with the deciding layer as `source` (`locked | muted | mine | site | builtin`) — `notify_prefs::resolve` and `lib/notifyPrefs.resolveNotify` must agree. API: `GET/PUT /api/notifications/preferences` (`{events [{event, group, audience, tunnel, status, channels, locked, site, mine, effective, source}], mutes [{tunnel_id, tunnel_name, scope}]}`; PUT `{prefs: [{event, channel, value: on|off|inherit}]}` changes only what is sent, turning off an enforced event = 400 `{code: locked, event}` and nothing is written), `PUT/DELETE /api/notifications/mute/{tunnel_id}` (`{scope}`; anyone who can see the tunnel, else 404), admins `GET/PUT /api/notifications/defaults` (`{defaults: [...], locks: [{event, locked}]}`; 403 `admin_only`; writes a tunnel-less `notify_default` gateway event). **Only the showing is gated, in the browser:** hub notifications are still sent (pages refresh on them); every toast that surfaces a notification and every desktop notification calls `allowNotification(msg, channel)` / `shouldNotify(kind, channel, tunnelId)` (`notificationKind` maps `action` → event; refresh-only actions are never gated; not loaded yet = shown); desktop also needs the per-browser switch. Personal webhooks are unaffected. UI: Preferences → **Notifications** tab (`NotifyPrefsPanel`: the desktop switch, `NotifyMatrix mode="mine"` with "Follows site default" / "Overrides" chips, 🔒 "Enforced" only on locked rows, reset per row, muted tunnels), the tunnel menu's "Notifications" submenu (show all / mute status / mute all), the admin page `/tunnels/admin/notifications` (nav "Site notifications", `NotifyMatrix mode="site"`), and "How it works" on both = `NotifyFlowDialog` (event ─ site ─ my default ─ this tunnel ─ result on `PathFlow`, from `notifyFlow`). Copy under `notifyPrefs.*`. When adding an in-app notification for a catalogue event: `notify_prefs::channels`, `notificationKind`, and gate its toast / desktop call.
