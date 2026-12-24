"use client";

/**
 * 通道的對話框狀態（SSH 設定、安裝腳本、登入帳號、分享、申請存取、刪除、離開）：通道列表和通道頁面共用，畫在
 * `components/tunnels/TunnelModals.tsx`。
 * The tunnel dialogs' state (SSH config, install script, login accounts, sharing, access requests, delete, leave),
 * shared by the tunnel list and the tunnel page; drawn by `components/tunnels/TunnelModals.tsx`.
 */
import { useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { accessText, parseFallback, type Fallback } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";
import { useToast } from "@/components/ui/Toast";

export function useTunnelModals() {
    const [configModal, setConfigModal] = useState<{ isOpen: boolean; tunnelId: number | null }>({ isOpen: false, tunnelId: null });
    const [scriptModal, setScriptModal] = useState<{ isOpen: boolean; tunnelId: number | null; sshPort: number | null }>({ isOpen: false, tunnelId: null, sshPort: null });
    const [usersModal, setUsersModal] = useState<{ isOpen: boolean; tunnelId: number | null; readOnly: boolean }>({ isOpen: false, tunnelId: null, readOnly: false });
    const [shareModal, setShareModal] = useState<{ isOpen: boolean; tunnelId: number | null }>({ isOpen: false, tunnelId: null });
    const [requestModal, setRequestModal] = useState<{ isOpen: boolean; tunnelId: number | null }>({ isOpen: false, tunnelId: null });
    const [deleteConfirm, setDeleteConfirm] = useState<{ isOpen: boolean; tunnelId: number | null; name: string }>({ isOpen: false, tunnelId: null, name: "" });
    const [leaveConfirm, setLeaveConfirm] = useState<{ isOpen: boolean; tunnelId: number | null; name: string }>({ isOpen: false, tunnelId: null, name: "" });
    return {
        configModal, setConfigModal,
        scriptModal, setScriptModal,
        usersModal, setUsersModal,
        shareModal, setShareModal,
        requestModal, setRequestModal,
        deleteConfirm, setDeleteConfirm,
        leaveConfirm, setLeaveConfirm,
    };
}

export type TunnelModalsState = ReturnType<typeof useTunnelModals>;

/** 離開的話照群組的反而更多，所以沒有離開。/ Leaving would have given more through a group, so nothing was done. */
export interface LeaveRefused {
    tunnelId: number;
    name: string;
    fallback: Fallback;
}

/**
 * 離開分享給我的通道。成功後呼叫 `after`：還能經由群組使用的話帶著那個群組給的。離開會變多就不離開，回傳原因給對話框說。
 * Leave a tunnel shared with me. `after` runs on success, with what a group still gives if one does. When leaving would
 * give more it is not done, and the reason is returned for the dialog to tell.
 */
export function useLeaveTunnel(after: (still: Fallback | null) => void) {
    const { t } = useI18n();
    const { user } = useAuth();
    const { showSuccess, showError } = useToast();
    return async (tunnelId: number, tunnelName: string): Promise<LeaveRefused | null> => {
        if (!user?.id) {
            showError(t("tunnels.getCurrentUserFailed"));
            return null;
        }
        try {
            const res = await apiFetch(`/tunnels/unshare/${tunnelId}/${user.id}`, { method: "DELETE" });
            if (res.ok) {
                // 還在被分享的群組裡：不是沒有了，是改照群組的。/ Still in a group it is shared with: not gone, but the group's from now on.
                const still = parseFallback(((await readJson(res)) as { now_through?: unknown } | null)?.now_through);
                showSuccess(still ? t("tunnels.leftToGroup", { name: tunnelName, group: still.group, access: accessText(still, t) }) : t("tunnels.left", { name: tunnelName }));
                after(still);
                return null;
            }
            // 經由群組拿到的不能自己離開：說清楚要怎麼辦（個人群組可以在通道頁退出）。
            // A share through a group can't be left on its own: say what to do (a personal group can be left on the tunnel page).
            const data = (await readJson(res)) as { code?: string; group?: string; personal?: boolean; now?: unknown } | null;
            const fallback = data?.code === "leave_gives_more" ? parseFallback(data.now) : null;
            if (fallback) return { tunnelId, name: tunnelName, fallback };
            if (data?.code === "via_group") {
                showError(t(data.personal ? "tunnels.leaveViaPersonal" : "tunnels.leaveViaGroup", { name: data.group ?? "" }));
            } else {
                showError(t("tunnels.leaveFailed"));
            }
        } catch (e) {
            showError((e instanceof Error && e.message) || t("tunnels.leaveFailed"));
        }
        return null;
    };
}
