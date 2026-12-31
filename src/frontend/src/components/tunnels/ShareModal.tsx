"use client";

/**
 * 分享通道彈窗，左側分頁：已分享的人（權限、帳號、到期日）/ 分享給別人 / 權限對照表；等待中的存取申請放在每一頁最上面。
 * Share tunnel modal with side tabs: who it's shared with / share with someone / the permission table; pending
 * access requests sit on top of every tab.
 */
import React, { useState } from "react";
import { Share2, Table2, UserPlus, Users, UsersRound } from "lucide-react";
import { useList } from "@/components/keys/KeySource";
import { NavTabLabel, NavTabs } from "@/components/ui/nav-tabs";
import { Modal } from "@/components/ui/Modal";
import { BackToGroup } from "@/components/tunnels/BackToGroup";
import { useShareModal, type UnshareRow } from "@/hooks/useShareModal";
import { ShareModalPermissionMatrix } from "@/components/tunnels/ShareModalPermissionMatrix";
import { ShareModalShareForm } from "@/components/tunnels/ShareModalShareForm";
import { ShareModalSharedList, type SharedUserRow } from "@/components/tunnels/ShareModalSharedList";
import { ShareModalEditTargetUsersModal } from "@/components/tunnels/ShareModalEditTargetUsersModal";
import { ShareModalGroups } from "@/components/tunnels/ShareModalGroups";
import { AccessRequestsPanel } from "@/components/tunnels/AccessRequests";
import { TunnelModalProps } from "@/types/tunnel";
import type { GoesBack } from "@/lib/alsoReached";
import type { ShareQuestion } from "@/lib/shareChange";
import { useI18n } from "@/lib/i18n";
import { useFeatures } from "@/hooks/useFeatures";
import { useAuth } from "@/lib/auth";
import { ownGroupShare } from "@/lib/sharedUsers";
import { accountsUpTo, stillHeld } from "@/lib/shareLevels";
import { Callout } from "@/components/ui/callout";
import { Button } from "@/components/ui/button";

type ShareTab = "people" | "add" | "groups" | "matrix";

interface ShareModalProps extends TunnelModalProps {
    readOnly?: boolean;
}

export function ShareModal({ isOpen, onClose, tunnelId, readOnly = false }: ShareModalProps) {
    const { t } = useI18n();
    const list = useList();
    // 「分享通道」被管理員關掉：現有的分享看得到、改得少、取消得了，就是不能再給。/ Sharing turned off: existing shares can be seen, made smaller and removed, but nothing more can be given.
    const canShare = useFeatures().has("tunnels.share");
    const me = useAuth().user?.id;
    const { state, actions, waiting, dialog, cancel } = useShareModal(tunnelId, isOpen, canShare && !readOnly);
    const {
        sharedUsers,
        availableUsers,
        selectedUser,
        setSelectedUser,
        loading,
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
    // 左側分頁：分享給誰（清單）/ 新增分享（給得了的人才有）/ 權限對照。看權限的人（唯讀）先看對照表。
    // Side tabs: who it's shared with / share with someone (for those who can) / the permission table. Read-only viewers start on the table.
    const canAdd = !readOnly && canShare;
    const lessOnly = !canShare;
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
    // 對方還在被分享的群組裡：取消之後不是進不來，是改照群組的，所以問的是這件事。/ Still in a group it is shared with: they go by
    // the group instead of losing it, so that is what is asked.
    const toGroups = () => {
        cancel();
        setTab("groups");
    };
    const askToStop = ({ username }: UnshareRow) => (back: GoesBack | null): ShareQuestion => {
        if (!back) return { title: t("share.unshareTitle"), message: t("share.unshareMessage", { username }), confirmText: t("share.unshare"), named: [] };
        return {
            title: t("share.backToGroup.title", { username }),
            message: t("share.backToGroup.message", { username, group: back.then.group }),
            confirmText: t("share.backToGroup.confirm"),
            body: <BackToGroup username={username} back={back} onGroups={toGroups} />,
        };
    };
    // 期限改早了，那之後群組給得更多：同一張圖，問的是這件事。/ An end made sooner, with a group that gives more after it: the same picture, and this is what is asked.
    // 讓對方進得來的群組有好幾個的話，每一個都寫：多出來的可能是其中一個給的，也可能要合起來才有。/ Where several groups let them in, all of them are named: what is more may come from any one, or only from all of them together.
    const askToEndSooner = (username: string) => (back: GoesBack): ShareQuestion => ({
        title: t("share.backToGroup.soonerTitle", { username }),
        message:
            back.groups.length > 1
                ? t("share.backToGroup.soonerMessages", { username, groups: list(back.groups.map((group) => group.name)) })
                : t("share.backToGroup.soonerMessage", { username, group: back.then.group }),
        confirmText: t("share.backToGroup.soonerConfirm"),
        body: <BackToGroup username={username} back={back} onGroups={toGroups} />,
    });
    // 正在改誰的帳號：選得到的（分享被關掉的人只有對方現在有的），和其中勾著的。/ Whose accounts are being changed: those to choose from (for somebody whose sharing is turned off, what they have now), and the ticked ones of them.
    const held = lessOnly ? accountsUpTo((sharedUsers as SharedUserRow[]).find((row) => row.id === editTargetUsersModal?.userId)) : undefined;
    const ticked = stillHeld(editTargetUsersModal?.allowedIds ?? [], held);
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
                isLoading={loading || waiting}
            >
                <div className="space-y-5">
                    {!readOnly && lessOnly && tab !== "matrix" && <Callout tone="warning">{t("access.shareOff")}</Callout>}
                    {/* 等待決定的存取申請（owner / ADMIN；沒有就不顯示），放在每一頁最上面。/ Pending access requests, on top of every tab. */}
                    <AccessRequestsPanel tunnelId={tunnelId} enabled={isOpen} lessOnly={lessOnly} onDecided={refresh} />

                    <div role="tabpanel" hidden={tab !== "add"} className="space-y-5">
                    {canAdd && (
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
                        lessOnly={lessOnly}
                        tunnelUsernames={tunnelUsernames}
                        onEditTargetUsers={(payload) =>
                            setEditTargetUsersModal({
                                userId: payload.userId,
                                username: payload.username,
                                allowedIds: payload.allowedIds,
                            })
                        }
                        onUpdatePermission={handleUpdatePermission}
                        onUpdateExpiry={({ id, username }, expiresAt) => handleUpdateExpiry(id, expiresAt, askToEndSooner(username))}
                        onUnshare={(row) => handleUnshare(row, askToStop(row))}
                        onOwnShare={handleOwnShare}
                        onGroups={() => setTab("groups")}
                    />
                    {canAdd && sharedUsers.length === 0 && !loading && (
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
                            lessOnly={lessOnly}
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

            <ShareModalEditTargetUsersModal
                isOpen={editTargetUsersModal !== null}
                username={editTargetUsersModal?.username ?? null}
                allowedIds={ticked}
                held={held}
                tunnelUsernames={tunnelUsernames}
                onClose={() => setEditTargetUsersModal(null)}
                onSave={() => handleSaveAllowed(ticked)}
                onAllowedIdsChange={(allowedIds) =>
                    setEditTargetUsersModal((prev) => (prev ? { ...prev, allowedIds } : null))
                }
            />
            {/* 放在最後：從上面的視窗送出時蓋在它上面。/ Last, so it covers the dialog above when asked from there. */}
            {dialog}
        </>
    );
}
