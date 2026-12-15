"use client";

/**
 * 帳號被停用的標記：琥珀色小點 + 「帳號已停用」，提示說分享還在、但登不進來。分享名單、群組成員、存取申請、刪除通道的預覽、
 * 成員異動的影響預覽、通道列表的分享名單與通道頁的存取分頁共用。
 * The disabled-account mark: an amber dot and "Account disabled", with a tooltip saying the share stays but they cannot
 * sign in. Shared by the share list, group members, access requests, the delete preview, the membership impact
 * preview, the tunnel list's sharee hover and the tunnel page's Access tab.
 */
import React from "react";
import { useI18n } from "@/lib/i18n";

/** 帳號被停用的標記（分享名單、通道列表的名單、通道頁的存取分頁共用）。/ The disabled-account mark (share list, tunnel list's hover list, tunnel page's Access tab). */
export function AccountDisabled() {
    const { t } = useI18n();
    return (
        <span className="inline-flex shrink-0 items-center gap-1 text-xs text-warning" title={t("share.accountDisabledHint")}>
            <span className="size-1.5 rounded-full bg-warning" aria-hidden />
            {t("share.accountDisabled")}
        </span>
    );
}
