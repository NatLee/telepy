/**
 * 一個分享的改動怎麼做完。先問伺服器會改到誰（`dry_run`）：還有別人會跟著變、你自己會變、或有通道 token 會失效，就把清單拿給
 * 人看、問一次；都沒有就直接做。哪些改動會牽動別人由伺服器說，這裡不自己猜。做的時候帶著看過的那一份（`seen`）：這段時間裡
 * 變了的話什麼都不會做，拿新的清單再問一次；新的清單上沒有任何人會變，才照著它做。這裡沒有畫面，`shareChange.test.ts` 有測試；問句長什麼樣子在
 * `components/tunnels/ShareChange.tsx`。
 * How a change of a share is carried through. The server is first asked whom it would reach (`dry_run`): when somebody else
 * changes too, when you do, or when a tunnel token ends, the list is shown and asked about, once; otherwise it is simply made.
 * Which changes reach others is the server's to say, never guessed here. What was shown goes along (`seen`): if it is different
 * by then nothing is done, and the new list is asked about; only one on which nobody's access changes is gone by without asking. No screen in here, tested; what the
 * question looks like is in `components/tunnels/ShareChange.tsx`.
 */
import type { ReactNode } from "react";
import type { MachineTokenRef } from "@/components/tunnels/KeepMachineTokens";
import { parseLook, withQuery, worthAsking, type Look, type ReachedLine } from "./alsoReached.ts";

export interface ShareAnswer {
    res: Response;
    data: unknown;
}

/** 要問的話。/ How it is asked. */
export interface ShareQuestion {
    title: string;
    message: ReactNode;
    confirmText: string;
    /** 代替「你要改的」那一段。/ In place of the "what you are changing" part. */
    body?: ReactNode;
    /** 「你要改的」只列這幾行（沒給 = 全部）；空的 = 上面那句話已經說完了。/ The lines of "what you are changing" (not given = all of them); none = the message has said it. */
    named?: ReachedLine[];
}

export interface ShareChange {
    method: "POST" | "PATCH" | "DELETE";
    /** 送去哪裡、送什麼。`keep` = 勾著留下的通道 token；`look` = 看過的那一份（只是先問的時候沒有）。/ Where to and what. `keep` = the tunnel tokens ticked to stay; `look` = the list that was shown (none yet while only asking). */
    request: (keep: number[], look: Look | null) => { path: string; body?: object };
    /** 沒有別人會跟著變也要問；或照伺服器說的那份清單決定要不要。/ Ask even when nobody else changes; or go by the server's list for whether to. */
    always?: boolean | ((look: Look) => boolean);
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

/** 要拿給人看、等他決定的一份。/ What is shown to the person, for them to decide. */
export interface AboutToAsk {
    change: ShareChange;
    look: Look;
    /** 剛剛要做的時候發現變了，這是新的。/ It had changed by the time it was to be made; this is the new list. */
    stale: boolean;
}

interface Hands {
    /** 登入的人。/ Who is signed in. */
    me: number | undefined;
    call: (path: string, init: { method: string; body?: string }) => Promise<ShareAnswer>;
    /** 回勾著留下的通道 token；null = 不做。/ Resolves to the tunnel tokens ticked to stay; null = don't. */
    ask: (about: AboutToAsk) => Promise<number[] | null>;
}

export async function carryOut(change: ShareChange, { me, call, ask }: Hands): Promise<ShareAnswer | null> {
    const who = change.yourself ? undefined : me;
    const send = (keep: number[], look: Look | null, extra: string) => {
        const { path, body } = change.request(keep, look);
        return call(withQuery(path, extra), { method: change.method, body: body && JSON.stringify(body) });
    };
    const first = await send([], null, "dry_run=true");
    let look = first.res.ok ? parseLook(first.data, who) : null;
    // 連問都被拒絕（沒有權限、通道不在了…）：跟真的做被拒絕一樣，由呼叫的人說。/ Refused outright (no permission, the tunnel is gone…): the caller says so, as for the change itself.
    if (!look) return first;
    // 上一次沒有給人看就送的，也撞到別人改了：再有這樣的一次就不試了，不會一直自己送下去；有東西要看的還是拿去問。/ The one before was sent with nobody looking and met a change as well: no more of those, it never goes on and on by itself; what there is to read is still asked about.
    let met: ShareAnswer | null = null;
    let unseen = false;
    for (;;) {
        const shown: Look = look;
        const stale: boolean = met !== null;
        const always = typeof change.always === "function" ? change.always(shown) : change.always === true;
        // 看過之後變了，就再看一次新的；可是現在誰能做的都沒變的話，沒有東西可看，照說好的做。/ What changed since it was seen is shown again; yet with nobody's access differing by now there is nothing to show, and it is done as agreed.
        const asking = worthAsking(shown, always || (stale && shown.named.length > 0));
        if (met && !asking && unseen) return met;
        unseen = stale && !asking;
        const keep = asking ? await ask({ change, look: shown, stale }) : [];
        if (keep === null) return null;
        const go = () => send(keep, shown, `seen=${encodeURIComponent(shown.seen)}`);
        const done: ShareAnswer = await (change.sending ? change.sending(go) : go());
        const changed = done.res.status === 409 && (done.data as { code?: unknown } | null)?.code === "share_changed";
        look = changed ? parseLook(done.data, who) : null;
        if (!look) return done;
        met = done;
    }
}

/**
 * 一次只有一題在等答案。`answer` 回答的永遠是現在開著的那一題，不管是什麼時候拿到它的；開了新的一題，前一題就當作「不要」。
 * One question waits for an answer at a time. `answer` always answers the one that is open now, whenever it was handed out; a
 * new question takes the one before it for a no.
 */
export function openQuestion<T>() {
    let waiting: ((value: T | null) => void) | null = null;
    const answer = (value: T | null) => {
        const told = waiting;
        waiting = null;
        told?.(value);
    };
    const ask = () => {
        answer(null);
        return new Promise<T | null>((resolve) => {
            waiting = resolve;
        });
    };
    return { ask, answer };
}
