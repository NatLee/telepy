"use client";

/**
 * 有人自己註冊、在等核准：任何頁面跳提醒，並重讀等待清單（側欄的數字、開著的使用者頁跟著變）。後端只送給管理員。
 * 這個事件在通知偏好裡沒有站內管道（`notify_prefs::channels` 沒列），所以跟裝置載體的提醒一樣不經過偏好。
 * Someone signed up and waits for approval: a heads-up on any page, and the waiting list is re-read (the sidebar count
 * and an open Users page follow). The backend sends it to administrators only. The event has no in-app channel in
 * the notification preferences (`notify_prefs::channels` doesn't list it), so like the carrier notices it isn't gated.
 */
import { useToast } from "@/components/ui/Toast";
import { reloadRegisterQueue } from "@/hooks/useRegisterQueue";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useNotificationHandlers } from "@/lib/websocket";

export function RegistrationNotice() {
    const { t } = useI18n();
    const { showToast } = useToast();
    const { user: me } = useAuth();
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.REGISTRATION_REQUESTED]: (msg) => {
            const user = String(msg.username ?? "");
            showToast(t(msg.method === "google" ? "registrations.toastGoogle" : "registrations.toast", { user }), "info");
            void reloadRegisterQueue();
        },
        // 等待清單只有管理員讀得到。/ Only administrators can read the waiting list.
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => {
            if (me?.is_superuser) void reloadRegisterQueue();
        },
    });
    return null;
}
