/**
 * 離開一條通道，結果照群組的反而更多：所以沒有離開。說是哪個群組、會變成什麼；別人建立的群組可以在這裡退出（退出之後
 * 接著離開通道），管理員維護的要請管理員。
 * Leaving a tunnel would give more through a group, so nothing was done. Says which group and what it gives; a group
 * someone made can be left right here (and the tunnel is left after it), one admins keep needs an admin.
 */
import React from "react";
import { UsersRound } from "lucide-react";
import { LeaveGroupButton } from "@/components/groups/LeaveGroupButton";
import { GroupGives } from "@/components/tunnels/BackToGroup";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/ui/Modal";
import type { LeavingTunnel } from "@/hooks/useTunnelModals";
import { useI18n } from "@/lib/i18n";

export function LeaveRefusedDialog({ refused, onClose, onLeftGroup }: { refused: NonNullable<LeavingTunnel["refused"]>; onClose: () => void; onLeftGroup: () => void }) {
    const { t } = useI18n();
    const { name, fallback } = refused;
    const { group, groupId, owner } = fallback;
    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("tunnels.leaveMoreTitle")}
            description={owner === null ? t("tunnels.leaveMoreAdmins", { name, group }) : t("tunnels.leaveMorePersonal", { name, group, owner })}
            icon={<UsersRound />}
            size="md"
            footer={
                <>
                    <Button type="button" variant="outline" onClick={onClose}>
                        {t("common.close")}
                    </Button>
                    {owner !== null && groupId !== null && <LeaveGroupButton size="default" groupId={groupId} name={group} owner={owner} thenLeave={name} onLeft={onLeftGroup} />}
                </>
            }
        >
            <GroupGives fallback={fallback} />
        </Modal>
    );
}
