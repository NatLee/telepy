"use client";

/**
 * 分享的每一個改動做之前的那一題：會改到誰、你自己會變什麼、哪些通道 token 會失效。什麼時候問、怎麼做完在
 * `lib/shareChange.ts`，這裡是它的畫面。
 * The question before a change of a share is made: whom it reaches, what changes for yourself, which tunnel tokens end. When it
 * is asked and how the change is carried through is in `lib/shareChange.ts`; this is its screen.
 */
import React, { useCallback, useEffect, useRef, useState } from "react";
import { KeyRound, UserCog, Users } from "lucide-react";
import { FoldedNames } from "@/components/groups/MemberNames";
import { AccessMove } from "@/components/tunnels/AccessMove";
import { KeepMachineTokens, toggleId } from "@/components/tunnels/KeepMachineTokens";
import { Callout } from "@/components/ui/callout";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Section } from "@/components/ui/section";
import { whoText, type EndingToken, type ReachedLine } from "@/lib/alsoReached";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { carryOut, openQuestion, type AboutToAsk, type MakeShareChange } from "@/lib/shareChange";

/** 送一個請求，連內容一起回來。/ Sends one request and brings the body back with it. */
const call = async (path: string, init: RequestInit) => {
    const res = await apiFetch(path, init);
    return { res, data: await readJson(res) };
};

/**
 * 回傳 `make`、`busy`（正在問或正在做）、`waiting`（在等伺服器，不是在等人）、要放進畫面的 `dialog`（跟問的那個按鈕是不是還在
 * 沒有關係，要一直畫著），和把問句收起來的 `cancel`。
 * Returns `make`, `busy` (asking or making), `waiting` (for the server, not for the person), the `dialog` to render (always,
 * whether or not the button that asked is still there), and `cancel` to put the question away.
 */
export function useShareChange() {
    const me = useAuth().user?.id;
    const [question] = useState(() => openQuestion<number[]>());
    const [asking, setAsking] = useState<(AboutToAsk & { nth: number }) | null>(null);
    const [isOpen, setIsOpen] = useState(false);
    const [busy, setBusy] = useState(false);
    const running = useRef(false);

    // 收起來時內容留著，關閉的動畫才不會先變空。/ The content stays while it closes, so the animation doesn't empty it first.
    const answer = useCallback(
        (keep: number[] | null) => {
            setIsOpen(false);
            question.answer(keep);
        },
        [question],
    );
    // 整個畫面不在了，就沒有人會回答了。/ With the whole screen gone, nobody is left to answer.
    useEffect(() => () => question.answer(null), [question]);

    const ask = (about: AboutToAsk) => {
        // 每一次都是新的一題：上一次勾的 token 不會留到這一次。/ Each question starts afresh: what was ticked in the last one never carries over.
        setAsking((last) => ({ ...about, nth: (last?.nth ?? 0) + 1 }));
        setIsOpen(true);
        return question.ask();
    };
    const make: MakeShareChange = async (change) => {
        // 連按兩下：第一次的還在做。/ Pressed twice: the first is still being made.
        if (running.current) return null;
        running.current = true;
        setBusy(true);
        try {
            return await carryOut(change, { me, call, ask });
        } finally {
            running.current = false;
            setBusy(false);
        }
    };

    const dialog = asking && <ShareQuestionDialog key={asking.nth} isOpen={isOpen} {...asking} answer={answer} />;
    return { make, busy, waiting: busy && !isOpen, dialog, cancel: () => answer(null) };
}

function ShareQuestionDialog({ isOpen, change, look, stale, answer }: AboutToAsk & { isOpen: boolean; answer: (keep: number[] | null) => void }) {
    const { t } = useI18n();
    const [keep, setKeep] = useState<number[]>([]);
    const ends = (id: number) => look.tokens.some((k) => k.id === id);
    const theirs = change.theirTokens?.tokens.filter((k) => ends(k.id)) ?? [];
    const rest = look.tokens.filter((k) => !theirs.some((own) => own.id === k.id));
    const others = look.others.length > 0 || look.you.length > 0;
    const { title, message, confirmText, body, named = look.named } = change.question?.(look) ?? {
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
        body ? <React.Fragment key="named">{body}</React.Fragment> : named.length > 0 && <Lines key="named" icon={<UserCog />} title={t("share.also.named")} lines={named} />,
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
