"use client";

/**
 * 通道的對話框狀態（SSH 設定、安裝腳本、登入帳號、分享、申請存取、刪除、離開）：通道列表和通道頁面共用，畫在
 * `components/tunnels/TunnelModals.tsx`。
 * The tunnel dialogs' state (SSH config, install script, login accounts, sharing, access requests, delete, leave),
 * shared by the tunnel list and the tunnel page; drawn by `components/tunnels/TunnelModals.tsx`.
 */
import { createElement, useState } from "react";
import { useShareChange } from "@/components/tunnels/ShareChange";
import { useAuth } from "@/lib/auth";
import { accessText, givenNow, parseFallback, type Fallback } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";
import { throughGroup } from "@/lib/sharedUsers";
import type { Tunnel } from "@/types/tunnel";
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
interface LeaveRefused {
    tunnelId: number;
    name: string;
    fallback: Fallback;
}

/**
 * 離開分享給我的通道。問一次就好：同一個視窗說還有誰會跟著變（我建的群組分享在這裡的話，裡面的人也會失去它）和哪些通道
 * token 會失效。群組給的通道沒有自己的分享可以結束，開 `leaveConfirm` 那個視窗說要離開的是群組。成功後呼叫 `after`：還能
 * 經由群組使用的話帶著那個群組給的。離開會變多就不離開（也不用先問），原因放在 `refused` 給對話框說；在那裡已經答應過要離開
 * 了，退出群組之後接著做的那一次（`agreed`）只有還會動到別人時才問。
 * Leave a tunnel shared with me, asked about once: the same dialog says who else would change (with a group of mine shared
 * on it, the people in it lose it too) and which tunnel tokens end. A tunnel that comes from a group has no share of one's
 * own to end: `leaveConfirm`'s dialog says that it is the group one would leave. `after` runs on success, with what a
 * group still gives if one does. When leaving would give more it is not done (and not asked about first), and `refused` holds the
 * reason to tell; leaving is agreed to there, so going on with it once the group is left (`agreed`) asks only when it reaches
 * somebody else.
 */
export function useLeaveTunnel(modals: Pick<TunnelModalsState, "setLeaveConfirm">, after: (still: Fallback | null) => void) {
    const { t, tn } = useI18n();
    const { user } = useAuth();
    const { showSuccess, showError } = useToast();
    const { make, dialog } = useShareChange();
    const [refused, setRefused] = useState<LeaveRefused | null>(null);

    const leave = async (tunnelId: number, name: string, agreed = false) => {
        if (!user?.id) return showError(t("tunnels.getCurrentUserFailed"));
        const question = () => ({ title: t("tunnels.leaveTitle"), message: tn("tunnels.leaveMessage", { name: createElement("strong", null, name) }), confirmText: t("tunnels.leave"), named: [] });
        try {
            const answer = await make({ method: "DELETE", always: !agreed, yourself: true, question, request: () => ({ path: `/tunnels/unshare/${tunnelId}/${user.id}` }) });
            if (!answer) return;
            if (answer.res.ok) {
                // 還在被分享的群組裡：不是沒有了，是改照群組的。/ Still in a group it is shared with: not gone, but the group's from now on.
                const still = givenNow((answer.data as { now_through?: unknown } | null)?.now_through);
                showSuccess(still ? t("tunnels.leftToGroup", { name, group: still.group, access: accessText(still, t) }) : t("tunnels.left", { name }));
                return after(still);
            }
            // 經由群組拿到的不能自己離開：說清楚要怎麼辦（個人群組可以在通道頁退出）。
            // A share through a group can't be left on its own: say what to do (a personal group can be left on the tunnel page).
            const data = answer.data as { code?: string; group?: string; personal?: boolean; now?: unknown } | null;
            const fallback = data?.code === "leave_gives_more" ? parseFallback(data.now) : null;
            if (fallback) return setRefused({ tunnelId, name, fallback });
            showError(data?.code === "via_group" ? t(data.personal ? "tunnels.leaveViaPersonal" : "tunnels.leaveViaGroup", { name: data.group ?? "" }) : t("tunnels.leaveFailed"));
        } catch (e) {
            showError((e instanceof Error && e.message) || t("tunnels.leaveFailed"));
        }
    };
    /** 按了「離開」。/ "Leave" was pressed. */
    const start = (tunnel: Tunnel | undefined) => {
        if (!tunnel) return;
        const [tunnelId, name] = [tunnel.id, tunnel.host_friendly_name];
        if (throughGroup(tunnel)) modals.setLeaveConfirm({ isOpen: true, tunnelId, name });
        else void leave(tunnelId, name);
    };
    return { start, leave, dialog, refused, forget: () => setRefused(null) };
}

export type LeavingTunnel = ReturnType<typeof useLeaveTunnel>;
