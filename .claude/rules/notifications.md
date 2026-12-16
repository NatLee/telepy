---
paths:
  - "src/backend-api/src/webhooks/**"
  - "src/backend-api/src/push/**"
  - "src/backend-api/src/notify_prefs.rs"
  - "src/backend-api/src/app_manifest.rs"
  - "src/backend-api/src/hub.rs"
  - "src/backend-api/src/api/webhooks.rs"
  - "src/backend-api/src/api/notify.rs"
  - "src/backend-api/src/api/notify_prefs.rs"
  - "src/backend-api/src/api/app.rs"
  - "src/backend-api/src/api/push.rs"
  - "src/backend-api/src/db/webhooks.rs"
  - "src/backend-api/src/db/notify_prefs.rs"
  - "src/backend-api/src/db/push.rs"
  - "src/backend-api/src/ws/notifications.rs"
  - "src/backend-api/tests/webhooks.rs"
  - "src/backend-api/tests/notify_prefs.rs"
  - "src/backend-api/tests/app_manifest.rs"
  - "src/backend-api/tests/push.rs"
  - "src/frontend/public/sw.js"
  - "docs/webhooks*.md"
  - "src/frontend/src/lib/webhooks*.ts"
  - "src/frontend/src/lib/notifyPrefs*.ts"
  - "src/frontend/src/lib/notificationActions*.ts"
  - "src/frontend/src/lib/push*.ts"
  - "src/frontend/src/lib/serviceWorker*.ts"
  - "src/frontend/src/lib/installApp*.ts"
  - "src/frontend/src/hooks/useWebhooksPage.ts"
  - "src/frontend/src/hooks/useNotifyPrefs.ts"
  - "src/frontend/src/hooks/usePush.ts"
  - "src/frontend/src/hooks/useInstallApp.ts"
  - "src/frontend/src/hooks/useAppName.ts"
  - "src/frontend/src/hooks/useLeaveGuard.ts"
  - "src/frontend/src/hooks/useDesktopNotifications.ts"
  - "src/frontend/src/components/webhooks/**"
  - "src/frontend/src/components/notify/**"
  - "src/frontend/src/components/app/**"
  - "src/frontend/src/components/settings/AppNamePanel.tsx"
  - "src/frontend/src/app/tunnels/webhooks/**"
---

# Webhooks, notification preferences, installable app, push

Covers: Webhooks, notification preferences, installable app (PWA), push notifications.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `notifications-webhooks.md` | Webhooks |
| `notifications-prefs.md` | Notification preferences |
| `notifications-app.md` | Installable app (PWA) |
| `notifications-push.md` | Push notifications |

Kept by every file here: a personal webhook and a push go to the same audience as the in-app notification for that event; a site webhook ignores the audience (`notifications-webhooks.md`, `notifications-push.md`).
