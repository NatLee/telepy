"use client";

/**
 * 「怎麼幫人回到帳號」說明圖：兩條路，跟著這個人現在的情形亮起來（lib/passwordReset.resetLanes，有測試）——
 *  重設連結：你 ─ 連結 ─ 對方設密碼 ─ 對方用兩步驟登入（兩步驟保留）；
 *  臨時密碼：你 ─ 臨時密碼 ─ 兩步驟移除 ─ 對方登入 ─ 選自己的密碼 ─ 重新設兩步驟。
 * 上面一行說現在走到哪，下面是「該用哪一個」對照表。路線圖畫法（FlowStop，只用直線）。
 * "Helping someone back in": two lanes lit from the person's current state (lib/passwordReset.resetLanes, tested):
 * reset link (you ─ link ─ they set a password ─ they sign in with two-step, kept) and temporary password (you ─
 * temporary password ─ two-step removed ─ they sign in ─ their own password ─ two-step again). A line on top says
 * where things stand; a "which to use" table below. Drawn as route maps (FlowStop, straight lines only).
 */
import React from "react";
import { KeyRound, Link2, LogIn, ShieldCheck, ShieldOff, UserCog } from "lucide-react";
import { FlowLink, FlowNow, FlowPath, FlowStop } from "@/components/flow/PathFlow";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/ui/Modal";
import { Section } from "@/components/ui/section";
import { useI18n } from "@/lib/i18n";
import { resetLanes, type UserPasswordState } from "@/lib/passwordReset";
import type { SpotState } from "@/lib/flow";
import type { TranslationKey } from "@/locales/en";
import { cn } from "@/lib/utils";

const COMPARE: { row: TranslationKey; link: TranslationKey; temp: TranslationKey }[] = [
    { row: "password.info.cmp.when", link: "password.info.cmp.whenLink", temp: "password.info.cmp.whenTemp" },
    { row: "password.info.cmp.factor", link: "password.info.cmp.factorLink", temp: "password.info.cmp.factorTemp" },
    { row: "password.info.cmp.handOver", link: "password.info.cmp.handOverLink", temp: "password.info.cmp.handOverTemp" },
    { row: "password.info.cmp.until", link: "password.info.cmp.untilLink", temp: "password.info.cmp.untilTemp" },
    { row: "password.info.cmp.signOut", link: "password.info.cmp.signOutLink", temp: "password.info.cmp.signOutTemp" },
    { row: "password.info.cmp.tokens", link: "password.info.cmp.tokensLink", temp: "password.info.cmp.tokensTemp" },
];

interface Stop {
    icon: typeof KeyRound;
    title: string;
    sub: string;
}

/** 一條路：標題、一句說明、路線圖；正在走的那條加框色。/ One lane: title, one line, the route; the one in progress is outlined. */
function Lane({ title, hint, active, stops, states }: { title: string; hint: string; active: boolean; stops: Stop[]; states: SpotState[] }) {
    return (
        <section className={cn("space-y-3 rounded-xl border p-3 sm:p-4", active ? "border-primary/50" : "border-border")} aria-label={title}>
            <div>
                <p className="text-sm text-foreground">{title}</p>
                <p className="text-xs leading-relaxed text-muted-foreground">{hint}</p>
            </div>
            <FlowPath top>
                {stops.map((s, i) => (
                    <React.Fragment key={i}>
                        {i > 0 && <FlowLink rail label="" state={states[i]} />}
                        <FlowStop icon={s.icon} title={s.title} sub={s.sub} state={states[i]} />
                    </React.Fragment>
                ))}
            </FlowPath>
        </section>
    );
}

export function PasswordResetInfoDialog({ isOpen, onClose, username, state }: { isOpen: boolean; onClose: () => void; username: string; state: UserPasswordState | null }) {
    const { t, tn, locale } = useI18n();
    const lanes = resetLanes(state);
    const when = (iso: string) => {
        const d = new Date(iso);
        return isNaN(d.getTime()) ? iso : new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(d);
    };
    const factor = state?.second_factor ?? true;

    const now =
        lanes.now === "link" && state?.link
            ? t("password.info.nowLink", { user: username, time: when(state.link.expires_at) })
            : lanes.now === "password"
              ? t("password.info.nowPassword", { user: username })
              : lanes.now === "factor"
                ? t("password.info.nowFactor", { user: username })
                : t("password.info.nowIdle", { user: username });

    const linkStops: Stop[] = [
        { icon: UserCog, title: t("password.info.you"), sub: t("password.info.youLink") },
        { icon: Link2, title: t("password.info.link"), sub: state?.link ? t("password.info.linkUntil", { time: when(state.link.expires_at) }) : t("password.info.linkSub") },
        { icon: KeyRound, title: t("password.info.newPassword"), sub: t("password.info.newPasswordLink") },
        { icon: LogIn, title: t("password.info.signIn"), sub: factor ? t("password.info.signInFactor") : t("password.info.signInPassword") },
    ];
    const tempStops: Stop[] = [
        { icon: UserCog, title: t("password.info.you"), sub: t("password.info.youTemp") },
        { icon: KeyRound, title: t("password.info.temp"), sub: t("password.info.tempSub") },
        { icon: ShieldOff, title: t("password.info.removed"), sub: t("password.info.removedSub") },
        { icon: LogIn, title: t("password.info.signIn"), sub: t("password.info.signInTemp") },
        { icon: KeyRound, title: t("password.info.ownPassword"), sub: t("password.info.ownPasswordSub") },
        { icon: ShieldCheck, title: t("password.info.factorAgain"), sub: t("password.info.factorAgainSub") },
    ];

    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("password.info.title")}
            description={t("password.info.description")}
            icon={<KeyRound />}
            size="5xl"
            footer={
                <Button variant="outline" onClick={onClose}>
                    {t("common.close")}
                </Button>
            }
        >
            <div className="space-y-5">
                <FlowNow failed={false}>{now}</FlowNow>
                <Lane title={t("password.info.laneLink")} hint={t("password.info.laneLinkHint")} active={lanes.now === "link"} stops={linkStops} states={lanes.link} />
                <Lane
                    title={t("password.info.laneTemp")}
                    hint={t("password.info.laneTempHint")}
                    active={lanes.now === "password" || lanes.now === "factor"}
                    stops={tempStops}
                    states={lanes.temporary}
                />

                <Section title={t("password.info.cmp.title")}>
                    <div className="overflow-x-auto rounded-lg ring-1 ring-inset ring-border/80">
                        <table className="w-full min-w-[34rem] text-left text-sm">
                            <thead className="bg-surface text-xs text-muted-foreground">
                                <tr>
                                    <th className="px-3 py-2 font-normal" />
                                    <th className="whitespace-nowrap px-3 py-2 font-normal">{t("password.info.laneLink")}</th>
                                    <th className="whitespace-nowrap px-3 py-2 font-normal">{t("password.info.laneTemp")}</th>
                                </tr>
                            </thead>
                            <tbody className="divide-y divide-border/70">
                                {COMPARE.map((c) => (
                                    <tr key={c.row}>
                                        <th className="px-3 py-2 align-top text-xs font-normal text-muted-foreground">{t(c.row)}</th>
                                        <td className="px-3 py-2 align-top text-foreground">{t(c.link)}</td>
                                        <td className="px-3 py-2 align-top text-foreground">{t(c.temp)}</td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                    <p className="text-xs leading-relaxed text-muted-foreground">{t("password.info.noEmail")}</p>
                    <p className="text-xs leading-relaxed text-muted-foreground">
                        {tn("password.info.server", { command: <code className="rounded-sm bg-muted px-1 font-mono">telepy-server reset-password</code> })}
                    </p>
                </Section>
            </div>
        </Modal>
    );
}
