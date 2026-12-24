import React, { useState } from "react";
import { UsersRound } from "lucide-react";
import { LeaveGroupDialog } from "@/components/groups/LeaveGroupButton";
import { ConfigModal } from "@/components/tunnels/ConfigModal";
import { ServerScriptModal } from "@/components/tunnels/ServerScriptModal";
import { ManageUsersModal } from "@/components/tunnels/ManageUsersModal";
import { ShareModal } from "@/components/tunnels/ShareModal";
import { RequestAccessDialog } from "@/components/tunnels/AccessRequests";
import { DeleteTunnelDialog } from "@/components/tunnels/DeleteTunnelDialog";
import { LeaveRefusedDialog } from "@/components/tunnels/LeaveRefusedDialog";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Modal } from "@/components/ui/Modal";
import { Tunnel } from "@/types/tunnel";
import type { LeaveRefused, TunnelModalsState } from "@/hooks/useTunnelModals";
import { useI18n } from "@/lib/i18n";
import { throughGroup } from "@/lib/sharedUsers";

interface TunnelModalsProps {
    modals: TunnelModalsState;
    tunnels: Tunnel[];
    fetchData: () => void;
    /** 刪掉之後（預設 = 重抓列表；通道頁面回列表）。/ After a delete (default: refetch; the tunnel page goes back to the list). */
    onDeleted?: () => void;
    /** 退出通道經由的群組之後（預設 = 重抓列表；通道頁面沒有這條了就回列表）。/ After leaving the group a tunnel came through (default: refetch; the tunnel page goes back to the list once the tunnel is gone). */
    onLeftGroup?: () => void;
    /** 離開會讓人拿到更多時沒有離開，回傳原因。/ Not done when leaving would give more; the reason is returned. */
    handleLeaveTunnel: (tunnelId: number, name: string) => Promise<LeaveRefused | null>;
    /** 從單台的 SSH config 跳到多台的。/ Switch from one device's SSH config to the bulk one. */
    onBulkConfig?: () => void;
}

export function TunnelModals({ modals, tunnels, fetchData, onDeleted, onLeftGroup, handleLeaveTunnel, onBulkConfig }: TunnelModalsProps) {
    const { t, tn } = useI18n();
    const {
        configModal, setConfigModal,
        scriptModal, setScriptModal,
        usersModal, setUsersModal,
        shareModal, setShareModal,
        requestModal, setRequestModal,
        deleteConfirm, setDeleteConfirm,
        leaveConfirm, setLeaveConfirm
    } = modals;
    const [refused, setRefused] = useState<LeaveRefused | null>(null);
    const leave = async (tunnelId: number, name: string) => setRefused(await handleLeaveTunnel(tunnelId, name));
    // 要離開的通道是群組給的：沒有自己的分享可以結束，要離開的是那個群組。/ The tunnel to leave comes from a group: there is no
    // share of their own to end, it is the group they would leave.
    const leaving = tunnels.find((x) => x.id === leaveConfirm.tunnelId);
    const through = leaving ? throughGroup(leaving) : null;
    const closeLeave = () => setLeaveConfirm({ ...leaveConfirm, isOpen: false });

    return (
        <>
            <ConfigModal
                isOpen={configModal.isOpen}
                onClose={() => setConfigModal({ isOpen: false, tunnelId: null })}
                tunnelId={configModal.tunnelId}
                tunnel={tunnels.find((x) => x.id === configModal.tunnelId) ?? null}
                onBulk={
                    onBulkConfig &&
                    (() => {
                        setConfigModal({ isOpen: false, tunnelId: null });
                        onBulkConfig();
                    })
                }
            />
            <ServerScriptModal
                isOpen={scriptModal.isOpen}
                onClose={() => setScriptModal({ isOpen: false, tunnelId: null, sshPort: null })}
                tunnelId={scriptModal.tunnelId}
                sshPort={scriptModal.sshPort}
            />
            <ManageUsersModal
                isOpen={usersModal.isOpen}
                onClose={() => setUsersModal({ isOpen: false, tunnelId: null, readOnly: usersModal.readOnly })}
                tunnelId={usersModal.tunnelId}
                readOnly={usersModal.readOnly}
            />
            <ShareModal
                isOpen={shareModal.isOpen}
                onClose={() => setShareModal({ isOpen: false, tunnelId: null })}
                tunnelId={shareModal.tunnelId}
                // 擁有者和「管理」都能改；其他人只能看。/ The owner and ADMIN change it; anyone else only looks.
                readOnly={shareModal.tunnelId ? !tunnels.find((x) => x.id === shareModal.tunnelId)?.can_share : false}
            />

            <RequestAccessDialog
                isOpen={requestModal.isOpen}
                onClose={() => setRequestModal({ ...requestModal, isOpen: false })}
                tunnelId={requestModal.tunnelId}
                tunnelName={tunnels.find((tn) => tn.id === requestModal.tunnelId)?.host_friendly_name}
            />

            {/* 關閉時保留 id / 名稱，關閉動畫期間內容不會消失；換一條隧道就重新掛載（選項與結果重來）。
                Keep id / name while closing so the content survives the close animation; remount per tunnel. */}
            <DeleteTunnelDialog
                key={deleteConfirm.tunnelId ?? "none"}
                isOpen={deleteConfirm.isOpen}
                tunnelId={deleteConfirm.tunnelId}
                name={deleteConfirm.name}
                onClose={() => setDeleteConfirm({ ...deleteConfirm, isOpen: false })}
                onDeleted={onDeleted ?? fetchData}
            />
            {through?.leave ? (
                <LeaveGroupDialog isOpen={leaveConfirm.isOpen} onClose={closeLeave} {...through.leave} name={through.name} onLeft={onLeftGroup ?? fetchData} />
            ) : through ? (
                <Modal
                    isOpen={leaveConfirm.isOpen}
                    onClose={closeLeave}
                    title={t("tunnels.leaveTitle")}
                    description={t("tunnels.leaveViaGroup", { name: through.name })}
                    icon={<UsersRound />}
                    size="md"
                    footer={
                        <Button type="button" variant="outline" onClick={closeLeave}>
                            {t("common.close")}
                        </Button>
                    }
                />
            ) : (
                <ConfirmDialog
                    isOpen={leaveConfirm.isOpen}
                    onClose={closeLeave}
                    onConfirm={() => {
                        if (leaveConfirm.tunnelId && leaveConfirm.name) {
                            void leave(leaveConfirm.tunnelId, leaveConfirm.name);
                        }
                    }}
                    title={t("tunnels.leaveTitle")}
                    message={
                        <span>
                            {tn("tunnels.leaveMessage", { name: <strong>{leaveConfirm.name}</strong> })}
                        </span>
                    }
                    confirmText={t("tunnels.leave")}
                    isDestructive={true}
                />
            )}
            {refused && (
                <LeaveRefusedDialog
                    refused={refused}
                    onClose={() => setRefused(null)}
                    onLeftGroup={() => {
                        // 本來就是要離開這條通道：退出群組之後接著做。/ Leaving this tunnel is what they came for: go on with it once the group is left.
                        setRefused(null);
                        void leave(refused.tunnelId, refused.name);
                    }}
                />
            )}
        </>
    );
}
