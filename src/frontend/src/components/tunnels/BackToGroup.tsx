/**
 * 取消一個人自己的分享，而對方還在被分享的群組裡：不是進不來，而是改照群組的。左邊是現在有什麼、右邊是之後有什麼，
 * 下面說要找誰才能讓對方完全進不來。
 * Someone's own share is stopped while a group still gives: they are not locked out, they go by the group. What they
 * have now on the left, what they have afterwards on the right, and below whom to ask to keep them out altogether.
 */
import React from "react";
import { ArrowRight, User, Users, type LucideIcon } from "lucide-react";
import { Chip } from "@/components/ui/section";
import { ShareExpiryText } from "@/components/tunnels/ShareExpiry";
import { useAuth } from "@/lib/auth";
import { accessText, momentText, type Fallback, type Held } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";

function Side({ icon: Icon, title, access, expiresAt, children }: { icon: LucideIcon; title: string; access: string; expiresAt: string | null; children?: React.ReactNode }) {
    return (
        <div className="min-w-0 space-y-1 rounded-lg bg-surface px-3 py-2.5 ring-1 ring-inset ring-border/80">
            <p className="flex items-start gap-1.5 text-xs text-muted-foreground">
                <Icon size={13} className="mt-0.5 shrink-0" aria-hidden />
                <span className="min-w-0 [overflow-wrap:anywhere]">{title}</span>
            </p>
            <p className="text-sm text-foreground [overflow-wrap:anywhere]">{access}</p>
            <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
                {children}
                <ShareExpiryText expiresAt={expiresAt} showNone />
            </p>
        </div>
    );
}

/** 之後：群組給什麼。/ Afterwards: what the group gives. */
export function GroupGives({ fallback }: { fallback: Fallback }) {
    const { t, locale } = useI18n();
    return (
        <Side icon={Users} title={t("share.backToGroup.then", { group: fallback.group })} access={accessText(fallback, t)} expiresAt={fallback.expiresAt}>
            {fallback.more && <Chip tone="warning">{t("share.backToGroup.more")}</Chip>}
            {fallback.from && <span className="text-muted-foreground">{t("share.backToGroup.from", { when: momentText(fallback.from, locale) })}</span>}
        </Side>
    );
}

export function BackToGroup({ username, held, expiresAt, fallback, onGroups }: { username: string; held: Held; expiresAt: string | null; fallback: Fallback; onGroups: () => void }) {
    const { t } = useI18n();
    const me = useAuth().user?.username;
    const { group, owner } = fallback;
    const out = owner === null ? "share.backToGroup.outAdmins" : owner === me ? "share.backToGroup.outMine" : "share.backToGroup.outOwner";
    return (
        <div className="@container space-y-3">
            {/* 放得下就左右並排，窄的（手機）上下排、箭頭朝下。/ Side by side where there is room; stacked on a phone, the arrow pointing down. */}
            <div className="grid gap-2 @sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
                <Side icon={User} title={t("share.backToGroup.now")} access={accessText(held, t)} expiresAt={expiresAt} />
                <ArrowRight size={16} className="mx-auto rotate-90 self-center text-muted-foreground @sm:rotate-0" aria-hidden />
                <GroupGives fallback={fallback} />
            </div>
            <p className="text-xs leading-relaxed text-muted-foreground">
                {t(out, { username, group, owner: owner ?? "" })}{" "}
                <button type="button" onClick={onGroups} className="text-info underline-offset-2 hover:underline">
                    {t("share.backToGroup.groups")}
                </button>
            </p>
        </div>
    );
}
