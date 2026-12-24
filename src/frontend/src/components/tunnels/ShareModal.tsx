"use client";

/**
 * 分享通道彈窗，左側分頁：已分享的人（權限、帳號、到期日）/ 分享給別人 / 權限對照表；等待中的存取申請放在每一頁最上面。
 * Share tunnel modal with side tabs: who it's shared with / share with someone / the permission table; pending
 * access requests sit on top of every tab.
 */
import React, { useState } from "react";
import { Share2, Table2, UserPlus, Users, UsersRound } from "lucide-react";
import { NavTabLabel, NavTabs } from "@/components/ui/nav-tabs";
import { Modal } from "@/components/ui/Modal";
import { BackToGroup } from "@/components/tunnels/BackToGroup";
import { KeepMachineTokens, toggleId } from "@/components/tunnels/KeepMachineTokens";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { useShareModal } from "@/hooks/useShareModal";
import { ShareModalPermissionMatrix } from "@/components/tunnels/ShareModalPermissionMatrix";
import { ShareModalShareForm } from "@/components/tunnels/ShareModalShareForm";
import { ShareModalSharedList, type SharedUserRow } from "@/components/tunnels/ShareModalSharedList";
import { ShareModalEditTargetUsersModal } from "@/components/tunnels/ShareModalEditTargetUsersModal";
import { ShareModalGroups } from "@/components/tunnels/ShareModalGroups";
import { AccessRequestsPanel } from "@/components/tunnels/AccessRequests";
import { TunnelModalProps } from "@/types/tunnel";
import { keepsManaging } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";
import { useFeatures } from "@/hooks/useFeatures";
import { useAuth } from "@/lib/auth";
import { ownGroupShare } from "@/lib/sharedUsers";
import { Callout } from "@/components/ui/callout";
import { Button } from "@/components/ui/button";

type ShareTab = "people" | "add" | "groups" | "matrix";

interface ShareModalProps extends TunnelModalProps {
    readOnly?: boolean;
}

export function ShareModal({ isOpen, onClose, tunnelId, readOnly = false }: ShareModalProps) {
    const { t } = useI18n();
    // 「分享隧道」被管理員關掉：只看得到、取消得了現有的分享。/ Sharing turned off: existing shares can be seen and removed only.
    const canShare = useFeatures().has("tunnels.share");
    const me = useAuth().user?.id;
    const { state, actions } = useShareModal(tunnelId, isOpen, canShare && !readOnly);
    const {
        sharedUsers,
        availableUsers,
        selectedUser,
        setSelectedUser,
        loading,
        unshareConfirm,
        setUnshareConfirm,
        downgradeConfirm,
        setDowngradeConfirm,
        tunnelUsernames,
        selectedAllowedIds,
        setSelectedAllowedIds,
        editTargetUsersModal,
        setEditTargetUsersModal,
        expiryPreset,
        setExpiryPreset,
        expiryDate,
        setExpiryDate,
    } = state;
    const { handleShare, handleUpdatePermission, handleUnshare, handleSaveAllowed, handleUpdateExpiry, handleOwnShare, refresh } = actions;
    // 左側分頁：分享給誰（清單）/ 新增分享 / 權限對照。看權限的人（唯讀）先看對照表。
    // Side tabs: who it's shared with / share with someone / the permission table. Read-only viewers start on the table.
    const canAdd = !readOnly;
    const start: ShareTab = readOnly ? "matrix" : "people";
    const [picked, setTab] = useState<ShareTab>(start);
    // 這個彈窗一直掛著：每次打開（或換一條通道）都從那條通道的起始分頁開始，不沿用上一條停在哪一頁。
    // The modal stays mounted: every open (or another tunnel) starts on that tunnel's first tab, not where the last one was left.
    const opened = isOpen ? tunnelId : null;
    const [seenOpen, setSeenOpen] = useState(opened);
    if (seenOpen !== opened) {
        setSeenOpen(opened);
        if (opened !== null) setTab(start);
    }
    // 沒有「新增分享」那一頁的人不會停在它上面（空白）。/ Without the "share" tab it is never the current one (an empty panel).
    const tab: ShareTab = picked === "add" && !canAdd ? start : picked;
    const fallback = unshareConfirm?.fallback ?? null;
    // 對方建的通道 token 會結束，要問留哪些；改照群組後還是「管理」就不會。/ The tunnel tokens they made end, so ask which to keep; not when the group leaves them ADMIN.
    const endsTokens = (unshareConfirm?.tokens.length ?? 0) > 0 && !keepsManaging(fallback);
    const tabs = [
        { value: "people" as const, icon: <Users />, label: <NavTabLabel label={t("share.tab.people", { count: sharedUsers.length })} mark={null} />, hint: t("share.tab.peopleHint") },
        ...(canAdd ? [{ value: "add" as const, icon: <UserPlus />, label: t("share.tab.add"), hint: t("share.tab.addHint") }] : []),
        { value: "groups" as const, icon: <UsersRound />, label: t("share.tab.groups"), hint: t("share.tab.groupsHint") },
        { value: "matrix" as const, icon: <Table2 />, label: t("share.matrixTitle"), hint: t("share.tab.matrixHint") },
    ];

    return (
        <>
            <Modal
                isOpen={isOpen}
                onClose={onClose}
                title={readOnly ? t("share.permissionsTitle") : t("share.shareTitle")}
                icon={<Share2 />}
                size="4xl"
                fixedHeight
                nav={<NavTabs aria-label={t("share.tab.aria")} tabs={tabs} value={tab} onChange={setTab} />}
                isLoading={loading}
            >
                <div className="space-y-5">
                    {/* 等待決定的存取申請（owner / ADMIN；沒有就不顯示），放在每一頁最上面。/ Pending access requests, on top of every tab. */}
                    <AccessRequestsPanel tunnelId={tunnelId} enabled={isOpen} onDecided={refresh} />

                    <div role="tabpanel" hidden={tab !== "add"} className="space-y-5">
                    {!readOnly && !canShare && <Callout tone="warning">{t("access.shareOff")}</Callout>}
                    {!readOnly && canShare && (
                        <ShareModalShareForm
                            selectedUser={selectedUser}
                            setSelectedUser={setSelectedUser}
                            availableUsers={availableUsers}
                            tunnelUsernames={tunnelUsernames}
                            selectedAllowedIds={selectedAllowedIds}
                            setSelectedAllowedIds={setSelectedAllowedIds}
                            expiryPreset={expiryPreset}
                            setExpiryPreset={setExpiryPreset}
                            expiryDate={expiryDate}
                            setExpiryDate={setExpiryDate}
                            onShare={handleShare}
                        />
                    )}
                    </div>

                    <div role="tabpanel" hidden={tab !== "people"}>
                    <ShareModalSharedList
                        loading={loading}
                        sharedUsers={sharedUsers as SharedUserRow[]}
                        readOnly={readOnly}
                        locked={!canShare}
                        tunnelUsernames={tunnelUsernames}
                        onEditTargetUsers={(payload) =>
                            setEditTargetUsersModal({
                                userId: payload.userId,
                                username: payload.username,
                                allowedIds: payload.allowedIds,
                            })
                        }
                        onUpdatePermission={handleUpdatePermission}
                        onUpdateExpiry={handleUpdateExpiry}
                        onUnshare={(payload) => setUnshareConfirm({ ...payload, keep: [] })}
                        onOwnShare={handleOwnShare}
                        onGroups={() => setTab("groups")}
                    />
                    {canAdd && canShare && sharedUsers.length === 0 && !loading && (
                        <Button type="button" variant="outline" size="sm" onClick={() => setTab("add")}>
                            <UserPlus size={15} />
                            {t("share.tab.add")}
                        </Button>
                    )}
                    </div>

                    {/* 分享給使用者群組：成員跟著群組。/ Shared with user groups: members follow the group. */}
                    <div role="tabpanel" hidden={tab !== "groups"}>
                        {/* 每次打開、每條通道一份：上一條通道挑的群組、勾的帳號不會跟著送到這一條。*/}
                        {/* One per open and per tunnel: a group picked or accounts ticked for the last tunnel never go out with this one. */}
                        <ShareModalGroups
                            key={isOpen ? `open:${tunnelId}` : "closed"}
                            tunnelId={tunnelId}
                            isOpen={isOpen && tab === "groups"}
                            tunnelUsernames={tunnelUsernames}
                            readOnly={readOnly}
                            locked={!canShare}
                            ownShare={ownGroupShare(sharedUsers as SharedUserRow[], me)}
                            onChanged={refresh}
                        />
                    </div>

                    {/* 權限對照表：自己一頁，直接展開。/ The permission table: its own tab, open. */}
                    <div role="tabpanel" hidden={tab !== "matrix"}>
                        <ShareModalPermissionMatrix defaultOpen />
                    </div>
                </div>
            </Modal>

            {/* 對方還在被分享的群組裡：取消之後不是進不來，是改照群組的，所以問的是這件事。/ Still in a group it is shared with: they
                go by the group instead of losing it, so that is what is asked. */}
            <ConfirmDialog
                isOpen={unshareConfirm !== null}
                onClose={() => setUnshareConfirm(null)}
                onConfirm={handleUnshare}
                title={fallback ? t("share.backToGroup.title", { username: unshareConfirm?.username ?? "" }) : t("share.unshareTitle")}
                message={fallback ? t("share.backToGroup.message", { username: unshareConfirm?.username ?? "", group: fallback.group }) : t("share.unshareMessage", { username: unshareConfirm?.username ?? "" })}
                confirmText={t(fallback ? "share.backToGroup.confirm" : "share.unshare")}
                isDestructive={true}
            >
                {unshareConfirm && (fallback || endsTokens) ? (
                    <div className="space-y-4">
                        {fallback && (
                            <BackToGroup
                                username={unshareConfirm.username}
                                held={unshareConfirm.held}
                                expiresAt={unshareConfirm.expiresAt}
                                fallback={fallback}
                                onGroups={() => {
                                    setUnshareConfirm(null);
                                    setTab("groups");
                                }}
                            />
                        )}
                        {endsTokens && (
                            <KeepMachineTokens
                                username={unshareConfirm.username}
                                tokens={unshareConfirm.tokens}
                                keep={unshareConfirm.keep}
                                onToggle={(id) => setUnshareConfirm((c) => (c ? { ...c, keep: toggleId(c.keep, id) } : c))}
                            />
                        )}
                    </div>
                ) : undefined}
            </ConfirmDialog>

            {/* 從 ADMIN 降級：他建的通道 token 會結束，先問要留哪些。/ Dropping below ADMIN ends their tunnel tokens: ask which to keep. */}
            <ConfirmDialog
                isOpen={downgradeConfirm !== null}
                onClose={() => setDowngradeConfirm(null)}
                onConfirm={() => {
                    if (downgradeConfirm?.permission) void handleUpdatePermission(downgradeConfirm.userId, downgradeConfirm.permission, downgradeConfirm.keep);
                }}
                title={t("share.machineTokens.downgradeTitle", { username: downgradeConfirm?.username ?? "" })}
                message={t("share.machineTokens.downgradeMessage")}
                confirmText={t("share.machineTokens.downgradeConfirm")}
                isDestructive={true}
            >
                {downgradeConfirm ? (
                    <KeepMachineTokens
                        username={downgradeConfirm.username}
                        tokens={downgradeConfirm.tokens}
                        keep={downgradeConfirm.keep}
                        onToggle={(id) => setDowngradeConfirm((c) => (c ? { ...c, keep: toggleId(c.keep, id) } : c))}
                    />
                ) : undefined}
            </ConfirmDialog>

            <ShareModalEditTargetUsersModal
                isOpen={editTargetUsersModal !== null}
                username={editTargetUsersModal?.username ?? null}
                allowedIds={editTargetUsersModal?.allowedIds ?? []}
                tunnelUsernames={tunnelUsernames}
                onClose={() => setEditTargetUsersModal(null)}
                onSave={handleSaveAllowed}
                onAllowedIdsChange={(allowedIds) =>
                    setEditTargetUsersModal((prev) => (prev ? { ...prev, allowedIds } : null))
                }
            />
        </>
    );
}
