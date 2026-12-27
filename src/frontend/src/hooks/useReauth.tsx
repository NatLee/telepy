/**
 * 「確認是你本人」，把 `dialog` 放進畫面。
 *  - `run(send)`：送出；伺服器說要先證明，就問它要的（第二因素、Telepy 的密碼、或由登入的提供者確認）再送。新的地方都用這個。
 *  - `request(methods)`：只問第二因素，回傳證明（取消回 null），由呼叫的人自己送。
 * "Confirm it's you"; put `dialog` in the page.
 *  - `run(send)`: sends; when the server wants a proof first, asks for the one it wants (a second factor, the Telepy
 *    password, or a sign-in provider's confirmation) and sends again. New places use this one.
 *  - `request(methods)`: asks for a second factor only and resolves with the proof (null when cancelled); the caller sends it.
 */
import React, { useCallback, useState } from "react";
import { FirstProofDialog } from "@/components/auth/FirstProofDialog";
import { ReauthDialog } from "@/components/auth/ReauthDialog";
import { readJson } from "@/lib/api";
import { passwordRefusal, type SetupPlace } from "@/lib/firstProof";
import { useI18n } from "@/lib/i18n";
import { askedFor, type Confirmer, type MfaMethod, type MfaProof } from "@/lib/mfa";

/** 請求裡用來證明是本人的欄位；提供者確認過的，記在這次登入上，不用帶。/ The part of a request that proves it's them; a provider's confirmation is kept on this sign-in and needs none. */
export interface Proof {
    reauth?: MfaProof;
    password?: string;
}

/** 沒送出去也是一種回答（`Response.error()`，狀態 0）：由問的人在自己的地方說出來。/ A request that never went out is an answer too (`Response.error()`, status 0): whoever asked says so in its own place. */
export interface Answer {
    res: Response;
    data: unknown;
}

type Pending =
    | { ask: "factor"; methods: MfaMethod[]; description?: string; resolve: (proof: MfaProof | null) => void }
    | { ask: "password" | "provider"; nth: number; providers: Confirmer[]; send: (proof: Proof) => Promise<Answer>; resolve: (answer: Answer | null) => void };

/** `place`：設定是從哪裡開始的，單一登入確認完回到那裡。/ `place`: where the setup was started; single sign-on comes back there once it confirmed. */
export function useReauth(place: SetupPlace = "preferences") {
    const { t } = useI18n();
    const [pending, setPending] = useState<Pending | null>(null);

    const request = useCallback(
        (methods: MfaMethod[], description?: string) => new Promise<MfaProof | null>((resolve) => setPending({ ask: "factor", methods, description, resolve })),
        [],
    );

    /**
     * 一定先送、照伺服器的回答問，不先猜：頁面記得「有第二因素」時，它可能剛被管理員清掉，先問就是在要一個已經沒有的東西。
     * 取消回 null。
     * Always sends first and asks for what the answer says, never guessing ahead: a second factor the page remembers may just
     * have been cleared by an administrator, and asking for it would demand something that no longer exists. Null when
     * cancelled.
     */
    const run = useCallback(
        async (send: (proof: Proof) => Promise<Response>, description?: string): Promise<Answer | null> => {
            const attempt = async (proof: Proof): Promise<Answer> => {
                try {
                    const res = await send(proof);
                    return { res, data: await readJson(res) };
                } catch {
                    return { res: Response.error(), data: null };
                }
            };
            let answer: Answer | null = await attempt({});
            // 第二因素只問一次：帶著它還說要，就是真的不行。/ The factor is asked for once: refused with it, it really is a no.
            let factorAsked = false;
            for (let nth = 0; answer; nth++) {
                const asked = askedFor(answer.res.status, answer.data);
                if (!asked || (asked.kind === "factor" && factorAsked)) return answer;
                if (asked.kind === "factor") {
                    factorAsked = true;
                    const proof = await request(asked.methods, description);
                    answer = proof && (await attempt({ reauth: proof }));
                } else {
                    const { kind: ask, providers } = asked;
                    answer = await new Promise<Answer | null>((resolve) => setPending({ ask, nth, providers, send: attempt, resolve }));
                }
            }
            return null;
        },
        [request],
    );

    // 只關自己這一個：取消之後才回來的檢查結果，不能關掉後來開的。/ Closes this one only: a check that answers after Cancel mustn't close a dialog opened since.
    const close = () => setPending((now) => (now === pending ? null : now));
    let dialog: React.ReactNode = null;
    if (pending?.ask === "factor") {
        dialog = (
            <ReauthDialog
                methods={pending.methods}
                description={pending.description}
                onDone={(proof) => {
                    pending.resolve(proof);
                    close();
                }}
            />
        );
    } else if (pending) {
        dialog = (
            <FirstProofDialog
                key={pending.nth} // 緊接著又問一次：從頭開始。/ Asked again straight away: it starts over.
                ask={pending.ask}
                providers={pending.providers}
                place={place}
                again={async (password) => {
                    const answer = await pending.send(password === undefined ? {} : { password });
                    const refusal = passwordRefusal(t, answer.res.status, answer.data);
                    if (refusal !== null) return refusal;
                    pending.resolve(answer);
                    close();
                    return null;
                }}
                onClose={() => {
                    pending.resolve(null);
                    close();
                }}
            />
        );
    }

    return { request, run, dialog };
}
