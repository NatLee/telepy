"use client";

/**
 * 分享的每一個改動都先問伺服器會改到誰（`dry_run`）。還有別人會跟著變、你自己會變、或有通道 token 會失效，就先把清單拿出來
 * 問一次；都沒有就直接做。哪些改動會牽動別人由伺服器說，這裡不自己猜。做的時候帶著看過的那一份（`seen`）：這段時間裡變了
 * 的話什麼都不會做，拿新的清單再問一次，不自己重送。
 * Every change of a share first asks the server whom it would reach (`dry_run`). When somebody else changes too, when you do,
 * or when a tunnel token ends, the list is shown and asked about; otherwise it is simply done. Which changes reach others is
 * the server's to say, never guessed here. What was shown goes along (`seen`): if it is different by then nothing is done, and
 * the new list is asked about, never resent on our own.
 */
import React, { useRef, useState } from "react";
import { KeyRound, UserCog, Users } from "lucide-react";
import { FoldedNames } from "@/components/groups/MemberNames";
import { AccessMove } from "@/components/tunnels/AccessMove";
import { KeepMachineTokens, toggleId, type MachineTokenRef } from "@/components/tunnels/KeepMachineTokens";
import { Callout } from "@/components/ui/callout";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Section } from "@/components/ui/section";
import { parseLook, whoText, withQuery, worthAsking, type EndingToken, type Look, type ReachedLine } from "@/lib/alsoReached";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";

export interface ShareAnswer {
    res: Response;
    data: unknown;
}

/** 要問的話。/ How it is asked. */
export interface ShareQuestion {
    title: string;
    message: React.ReactNode;
    confirmText: string;
    /** 代替「你要改的」那一段；null = 上面那句話已經說完了。/ In place of the "what you are changing" part; null = the message has said it. */
    body?: React.ReactNode;
}

export interface ShareChange {
    method: "POST" | "PATCH" | "DELETE";
    /** 送去哪裡、送什麼。`keep` = 勾著留下的通道 token；`look` = 看過的那一份（只是先問的時候沒有）。/ Where to and what. `keep` = the tunnel tokens ticked to stay; `look` = the list that was shown (none yet while only asking). */
    request: (keep: number[], look: Look | null) => { path: string; body?: object };
    /** 沒有別人會跟著變也要問。/ Ask even when nobody else changes. */
    always?: boolean;
    /** 自己的問法；null = 用一般的。/ Its own way of asking; null = the general one. */
    question?: (look: Look) => ShareQuestion | null;
    /** 被點名的那個人在這條通道建的通道 token：會失效的可以勾著留下。/ The tunnel tokens the named person made here: the ones that would end can be kept. */
    theirTokens?: { username: string; tokens: MachineTokenRef[] };
    /** 改的就是你自己（離開）：你的那一行不用再提醒。/ It is about yourself (leaving): your own line needs no warning. */
    yourself?: boolean;
    /** 包住真正送出的那一次（照送出順序放上答案的清單用）。/ Wraps the request that is really made (for a list that applies answers in the order sent). */
    sending?: (go: () => Promise<ShareAnswer>) => Promise<ShareAnswer>;
}

/** 送一個改動；null = 沒有做（看過清單決定不要，或上一個還沒做完）。/ Make a change; null = not made (decided against it, or the last one is still running). */
export type MakeShareChange = (change: ShareChange) => Promise<ShareAnswer | null>;

interface Asking {
    /** 第幾次問：每一次都是新的一份，上一次勾的 token 不會留到這一次。/ Which question it is: each starts afresh, and what was ticked in the last one never carries over. */
    nth: number;
    change: ShareChange;
    look: Look;
    /** 剛剛要做的時候發現變了，這是新的。/ It had changed by the time it was to be made; this is the new list. */
    stale: boolean;
    answer: (keep: number[] | null) => void;
}

/** 回傳 `make`、`busy`（正在問或正在做）、要放進畫面的 `dialog`，和把問句收起來的 `cancel`。/ Returns `make`, `busy` (asking or making), the `dialog` to render, and `cancel` to put the question away. */
export function useShareChange() {
    const me = useAuth().user?.id;
    const [asking, setAsking] = useState<Asking | null>(null);
    const [isOpen, setIsOpen] = useState(false);
    const [busy, setBusy] = useState(false);
    const running = useRef(false);
    const asked = useRef(0);

    const ask = (change: ShareChange, look: Look, stale: boolean) =>
        new Promise<number[] | null>((resolve) => {
            // 收起來時內容留著，關閉的動畫才不會先變空。/ The content stays while it closes, so the animation doesn't empty it first.
            const answer = (keep: number[] | null) => {
                setIsOpen(false);
                resolve(keep);
            };
            asked.current += 1;
            setAsking({ nth: asked.current, change, look, stale, answer });
            setIsOpen(true);
        });

    const steps: MakeShareChange = async (change) => {
        const who = change.yourself ? undefined : me;
        const send = async (keep: number[], look: Look | null, extra: string): Promise<ShareAnswer> => {
            const { path, body } = change.request(keep, look);
            const res = await apiFetch(withQuery(path, extra), { method: change.method, body: body && JSON.stringify(body) });
            return { res, data: await readJson(res) };
        };
        const first = await send([], null, "dry_run=true");
        let look = first.res.ok ? parseLook(first.data, who) : null;
        // 連問都被拒絕（沒有權限、通道不在了…）：跟真的做被拒絕一樣，由呼叫的人說。/ Refused outright (no permission, the tunnel is gone…): the caller says so, as for the change itself.
        if (!look) return first;
        for (let stale = false; ; stale = true) {
            const shown: Look = look;
            const keep = stale || change.always || worthAsking(shown) ? await ask(change, shown, stale) : [];
            if (keep === null) return null;
            const go = () => send(keep, shown, `seen=${encodeURIComponent(shown.seen)}`);
            const done = await (change.sending ? change.sending(go) : go());
            const changed = done.res.status === 409 && (done.data as { code?: unknown } | null)?.code === "share_changed";
            look = changed ? parseLook(done.data, who) : null;
            if (!look) return done;
        }
    };
    const make: MakeShareChange = async (change) => {
        // 連按兩下：第一次的還在做。/ Pressed twice: the first is still being made.
        if (running.current) return null;
        running.current = true;
        setBusy(true);
        try {
            return await steps(change);
        } finally {
            running.current = false;
            setBusy(false);
        }
    };

    const dialog = asking && <ShareQuestionDialog key={asking.nth} isOpen={isOpen} {...asking} />;
    return { make, busy, dialog, cancel: () => asking?.answer(null) };
}

function ShareQuestionDialog({ isOpen, change, look, stale, answer }: Asking & { isOpen: boolean }) {
    const { t } = useI18n();
    const [keep, setKeep] = useState<number[]>([]);
    const ends = (id: number) => look.tokens.some((k) => k.id === id);
    const theirs = change.theirTokens?.tokens.filter((k) => ends(k.id)) ?? [];
    const rest = look.tokens.filter((k) => !theirs.some((own) => own.id === k.id));
    const others = look.others.length > 0 || look.you.length > 0;
    const { title, message, confirmText, body } = change.question?.(look) ?? {
        title: t("share.also.title"),
        message: others ? t("share.also.why") : "",
        confirmText: t("share.also.confirm"),
    };
    const managing = look.you.every((move) => move.after.permission === "admin");
    // 只會多、沒有東西失效：不是危險的動作。/ Everyone only gets more and nothing ends: not a dangerous step.
    const gives = look.tokens.length === 0 && [...look.you, ...look.named, ...look.others].every((move) => move.more);
    const parts = [
        stale && <Callout key="stale" tone="info">{t("share.backToGroup.stale")}</Callout>,
        look.you.length > 0 && (
            <Callout key="you" tone="warning" title={t("share.also.you")}>
                {look.you.map((move, i) => (
                    <AccessMove key={i} move={move} />
                ))}
                {!managing && <p className="mt-1">{t("share.also.stuck")}</p>}
            </Callout>
        ),
        body !== undefined ? body && <React.Fragment key="named">{body}</React.Fragment> : look.named.length > 0 && <Lines key="named" icon={<UserCog />} title={t("share.also.named")} lines={look.named} />,
        look.others.length > 0 && <Lines key="others" icon={<Users />} title={t("share.also.others")} lines={look.others} />,
        theirs.length > 0 && <KeepMachineTokens key="theirs" username={change.theirTokens?.username ?? ""} tokens={theirs} keep={keep} onToggle={(id) => setKeep((ids) => toggleId(ids, id))} />,
        rest.length > 0 && <Ending key="rest" tokens={rest} />,
    ].filter(Boolean);
    return (
        <ConfirmDialog isOpen={isOpen} onClose={() => answer(null)} onConfirm={() => answer(keep)} title={title} message={message} confirmText={confirmText} isDestructive={change.always || !gives}>
            {/* 上面那句話已經說完了：不留一塊空的。/ The message has said it all: no empty strip under it. */}
            {parts.length > 0 && <div className="space-y-4">{parts}</div>}
        </ConfirmDialog>
    );
}

function Lines({ icon, title, lines }: { icon: React.ReactNode; title: string; lines: ReachedLine[] }) {
    const { t } = useI18n();
    return (
        <Section title={title} icon={icon}>
            <ul className="space-y-2 text-sm leading-relaxed">
                {lines.map((line, i) => (
                    <li key={i}>
                        <AccessMove move={line}>{whoText(line, t)}</AccessMove>
                        {line.people.length > 1 && (
                            <p className="pl-5">
                                <FoldedNames title={whoText(line, t)} names={line.people} />
                            </p>
                        )}
                    </li>
                ))}
            </ul>
        </Section>
    );
}

/** 跟著失效、又不是這個人的，留不下來：說是哪幾把、誰建的。/ Those that end and aren't theirs can't be kept: say which, and who made them. */
function Ending({ tokens }: { tokens: EndingToken[] }) {
    const { t } = useI18n();
    return (
        <Section title={t("share.also.tokens")} icon={<KeyRound />}>
            <ul className="space-y-1 text-sm">
                {tokens.map((k) => (
                    <li key={k.id} className="[overflow-wrap:anywhere]">
                        {k.name} <span className="text-xs text-muted-foreground">{t("share.also.madeBy", { owner: k.madeBy })}</span>
                    </li>
                ))}
            </ul>
        </Section>
    );
}
