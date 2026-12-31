import React from "react";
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
import { Modal } from "@/components/ui/Modal";
import { Tunnel } from "@/types/tunnel";
import type { LeavingTunnel, TunnelModalsState } from "@/hooks/useTunnelModals";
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
    /** 離開一條通道：問句，和離開會讓人拿到更多、所以沒有離開的原因。/ Leaving a tunnel: its question, and why it was not done when leaving would give more. */
    leaving: LeavingTunnel;
    /** 從單台的 SSH config 跳到多台的。/ Switch from one device's SSH config to the bulk one. */
    onBulkConfig?: () => void;
}

export function TunnelModals({ modals, tunnels, fetchData, onDeleted, onLeftGroup, leaving, onBulkConfig }: TunnelModalsProps) {
    const { t } = useI18n();
    const {
        configModal, setConfigModal,
        scriptModal, setScriptModal,
        usersModal, setUsersModal,
        shareModal, setShareModal,
        requestModal, setRequestModal,
        deleteConfirm, setDeleteConfirm,
        leaveConfirm, setLeaveConfirm
    } = modals;
    const { refused } = leaving;
    // 要離開的通道是群組給的：沒有自己的分享可以結束，要離開的是那個群組。/ The tunnel to leave comes from a group: there is no
    // share of their own to end, it is the group they would leave.
    const given = tunnels.find((x) => x.id === leaveConfirm.tunnelId);
    const through = given ? throughGroup(given) : null;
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
            {/* 下面四個視窗關閉時保留是哪條通道（關閉動畫期間內容不會消失），換一條就重新掛載：在上一條按的儲存、送出晚回來，
                也不會把那一條的帳號、名單、申請放進這一條的視窗。
                These four keep their tunnel while closing (the content survives the close animation) and are remounted for
                another one: a save made on the last tunnel that comes back late cannot put its accounts, people or requests
                into this one's dialog. */}
            <ManageUsersModal
                key={`users-${usersModal.tunnelId}`}
                isOpen={usersModal.isOpen}
                onClose={() => setUsersModal({ ...usersModal, isOpen: false })}
                tunnelId={usersModal.tunnelId}
                readOnly={usersModal.readOnly}
            />
            <ShareModal
                key={`share-${shareModal.tunnelId}`}
                isOpen={shareModal.isOpen}
                onClose={() => setShareModal({ ...shareModal, isOpen: false })}
                tunnelId={shareModal.tunnelId}
                // 擁有者和「管理」都能改；其他人只能看。/ The owner and ADMIN change it; anyone else only looks.
                readOnly={shareModal.tunnelId ? !tunnels.find((x) => x.id === shareModal.tunnelId)?.can_share : false}
            />

            <RequestAccessDialog
                key={`request-${requestModal.tunnelId}`}
                isOpen={requestModal.isOpen}
                onClose={() => setRequestModal({ ...requestModal, isOpen: false })}
                tunnelId={requestModal.tunnelId}
                tunnelName={tunnels.find((tn) => tn.id === requestModal.tunnelId)?.host_friendly_name}
            />

            <DeleteTunnelDialog
                key={`delete-${deleteConfirm.tunnelId}`}
                isOpen={deleteConfirm.isOpen}
                tunnelId={deleteConfirm.tunnelId}
                name={deleteConfirm.name}
                onClose={() => setDeleteConfirm({ ...deleteConfirm, isOpen: false })}
                onDeleted={onDeleted ?? fetchData}
            />
            {through?.leave ? (
                <LeaveGroupDialog isOpen={leaveConfirm.isOpen} onClose={closeLeave} {...through.leave} name={through.name} onLeft={onLeftGroup ?? fetchData} />
            ) : through && (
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
            )}
            {refused && (
                <LeaveRefusedDialog
                    refused={refused}
                    onClose={leaving.forget}
                    onLeftGroup={() => {
                        // 本來就是要離開這條通道：退出群組之後接著做，不用再問一次。/ Leaving this tunnel is what they came for: go on with it once the group is left, without asking again.
                        leaving.forget();
                        void leaving.leave(refused.tunnelId, refused.name, true);
                    }}
                />
            )}
            {leaving.dialog}
        </>
    );
}
