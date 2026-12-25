"use client";

/**
 * 跟你的帳號有關、不管在哪一頁都要看到的提醒：從 90 天內沒見過的國家或瀏覽器登入（`SIGN-IN-NEW-DEVICE`），和你的 CLI 登入、
 * API token 或連接的 app 改了分享（`SHARE-BY-CREDENTIAL`）。
 * Heads-ups about your account, shown on any page: a sign-in from a country or browser not seen in 90 days, and sharing
 * changed by one of your CLI sign-ins, API tokens or connected apps.
 */
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { useNotificationHandlers } from "@/lib/websocket";
import { allowNotification } from "@/hooks/useNotifyPrefs";
import { noticeText } from "@/lib/notifyPrefs";
import { placeLabel, type IpGeo } from "@/lib/geo";

export function AccountNotices() {
    const { t, locale } = useI18n();
    const { showToast } = useToast();
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.SIGN_IN_NEW_DEVICE]: (msg) => {
            if (!allowNotification(msg, "toast")) return;
            const geo = (msg.geo ?? null) as IpGeo | null;
            const ip = typeof msg.ip === "string" ? msg.ip : "";
            const place = [ip, placeLabel(geo, locale)].filter(Boolean).join(", ") || "?";
            const device = typeof msg.device === "string" && msg.device ? msg.device : t("security.unknownDevice");
            showToast(t("security.newDeviceToast", { device, place }), "warning");
        },
        [NOTIFICATION_ACTIONS.SHARE_BY_CREDENTIAL]: (msg) => {
            if (allowNotification(msg, "toast")) showToast(noticeText(msg, locale), "warning");
        },
    });
    return null;
}
