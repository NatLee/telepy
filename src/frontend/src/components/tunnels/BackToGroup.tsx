/**
 * 取消一個人自己的分享，而對方還在被分享的群組裡：不是進不來，而是改照群組的。左邊是現在有什麼、右邊是之後有什麼；再之後還會
 * 不一樣的，一次一行；最下面說怎樣才能讓對方完全進不來：讓對方進得來的群組有好幾個的話，每一個都列出來。
 * Someone's own share is stopped while a group still gives: they are not locked out, they go by the group. What they have now on
 * the left, what they have afterwards on the right; what differs later on, a line each; and at the bottom what keeps them out
 * altogether: where several groups let them in, every one of them is listed.
 */
import React from "react";
import { ArrowRight, User, Users, type LucideIcon } from "lucide-react";
import { Chip } from "@/components/ui/section";
import { AccessMove, EachChange } from "@/components/tunnels/AccessMove";
import { ShareExpiryText } from "@/components/tunnels/ShareExpiry";
import { whoText, type GoesBack, type WayIn } from "@/lib/alsoReached";
import { useAuth } from "@/lib/auth";
import { accessText, momentText, type Fallback } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";
import type { Lasts } from "@/lib/moments";

/** 一邊：能用什麼，和到什麼時候為止；那之後變成別的就說那一刻，不說「結束」。/ One side: what they can use, and until when; when it turns into something else then, that moment is told, not an end. */
function Side({ icon: Icon, title, access, until, turns, children }: Lasts & { icon: LucideIcon; title: string; access: string; children?: React.ReactNode }) {
    const { t, locale } = useI18n();
    return (
        <div className="min-w-0 space-y-1 rounded-lg bg-surface px-3 py-2.5 ring-1 ring-inset ring-border/80">
            <p className="flex items-start gap-1.5 text-xs text-muted-foreground">
                <Icon size={13} className="mt-0.5 shrink-0" aria-hidden />
                <span className="min-w-0 [overflow-wrap:anywhere]">{title}</span>
            </p>
            <p className="text-sm text-foreground [overflow-wrap:anywhere]">{access}</p>
            <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
                {children}
                {turns && until ? <span className="text-muted-foreground">{t("impact.until", { when: momentText(until, locale) })}</span> : <ShareExpiryText expiresAt={until} showNone />}
            </p>
        </div>
    );
}

/** 之後：群組給什麼。/ Afterwards: what the group gives. */
export function GroupGives({ fallback, until = fallback.expiresAt, turns = false }: { fallback: Fallback } & Partial<Lasts>) {
    const { t, locale } = useI18n();
    return (
        <Side icon={Users} title={t("share.backToGroup.then", { group: fallback.group })} access={accessText(fallback, t)} until={until} turns={turns}>
            {fallback.more && <Chip tone="warning">{t("share.backToGroup.more")}</Chip>}
            {fallback.from && <span className="text-muted-foreground">{t("share.backToGroup.from", { when: momentText(fallback.from, locale) })}</span>}
        </Side>
    );
}

/** 誰能把人移出群組：只有一個群組時的那句話，和好幾個時各自的說明。/ Who can take somebody out of a group: the sentence where it is the only one, and what is said of each of several. */
const OUT = {
    admins: ["share.backToGroup.outAdmins", "share.backToGroup.eachAdmins"],
    mine: ["share.backToGroup.outMine", "share.backToGroup.eachMine"],
    owner: ["share.backToGroup.outOwner", "share.backToGroup.eachOwner"],
} as const;

/** 怎樣才能讓對方完全進不來。/ What keeps them out altogether. */
function KeepOut({ username, groups, children }: { username: string; groups: WayIn[]; children: React.ReactNode }) {
    const { t } = useI18n();
    const me = useAuth().user?.username;
    const out = ({ owner }: WayIn) => OUT[owner === null ? "admins" : owner === me ? "mine" : "owner"];
    if (groups.length === 1) {
        const [{ name, owner }] = groups;
        return (
            <p className="text-xs leading-relaxed text-muted-foreground">
                {t(out(groups[0])[0], { username, group: name, owner: owner ?? "" })} {children}
            </p>
        );
    }
    return (
        <div className="space-y-1.5 text-xs leading-relaxed text-muted-foreground">
            <p>{t("share.backToGroup.outEach", { username })}</p>
            <ul className="space-y-1">
                {groups.map((group) => (
                    <li key={group.id} className="flex items-start gap-1.5">
                        <Users size={13} className="mt-0.5 shrink-0" aria-hidden />
                        <span className="min-w-0 [overflow-wrap:anywhere]">
                            <span className="text-foreground">{group.name}</span> {t(out(group)[1], { owner: group.owner ?? "" })}
                        </span>
                    </li>
                ))}
            </ul>
            {children}
        </div>
    );
}

export function BackToGroup({ username, back, onGroups }: { username: string; back: GoesBack; onGroups: () => void }) {
    const { t } = useI18n();
    const { now, then, later, groups } = back;
    return (
        <div className="@container space-y-3">
            {/* 放得下就左右並排，窄的（手機）上下排、箭頭朝下。/ Side by side where there is room; stacked on a phone, the arrow pointing down. */}
            <div className="grid gap-2 @sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
                <Side icon={User} title={t("share.backToGroup.now")} access={accessText(now, t)} until={now.until} turns={now.turns} />
                <ArrowRight size={16} className="mx-auto rotate-90 self-center text-muted-foreground @sm:rotate-0" aria-hidden />
                <GroupGives fallback={then} until={then.until} turns={then.turns} />
            </div>
            {later.length > 0 && (
                <div className="space-y-1 text-xs leading-relaxed">
                    <EachChange all={later} className="ml-5">
                        {(move) => <AccessMove move={move}>{whoText({ people: [username], group: move.group }, t)}</AccessMove>}
                    </EachChange>
                </div>
            )}
            <KeepOut username={username} groups={groups}>
                <button type="button" onClick={onGroups} className="text-info underline-offset-2 hover:underline">
                    {t("share.backToGroup.groups")}
                </button>
            </KeepOut>
        </div>
    );
}
