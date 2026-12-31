/**
 * 長請求（刪通道、盤點 / 改名 / 換裝置上的服務、同步金鑰）的純規則：前面的代理（Nginx 60 s、Nginx Proxy Manager ~90 s、
 * Cloudflare 100 s）會先放棄請求回 502 / 504 / 52x，伺服器卻照樣做完（後端 `api::detached`）。頁面在請求帶一個代號
 * （`X-Telepy-Request`，Telepy 的回應會帶著同一個），被切斷時改等 `REQUEST-FINISHED {request, status, body}`；做的途中聽得到
 * `REQUEST-PROGRESS {request, told}`。I/O 在 `lib/longFetch.ts`。
 *
 * Pure rules for long requests (deleting a tunnel, surveying / renaming / switching a device's service, syncing its
 * keys): a proxy in front gives up first with 502 / 504 / 52x while the server still finishes (backend `api::detached`).
 * The page tags the request (`X-Telepy-Request`; an answer of Telepy's own carries the same id) and, when it is cut,
 * waits for `REQUEST-FINISHED {request, status, body}` instead; while the work runs it hears `REQUEST-PROGRESS
 * {request, told}`. The I/O lives in `lib/longFetch.ts`.
 */

export const REQUEST_HEADER = "X-Telepy-Request";

export interface Finished {
    status: number;
    body: unknown;
}

/** HTTP 的回應。/ The HTTP answer. */
export interface Answer extends Finished {
    /** 帶著這個請求的代號：Telepy 回的，不是前面的代理。/ It carries this request's id: from Telepy, not from a proxy in front. */
    ours: boolean;
}

/**
 * 請求是不是被代理切斷了（伺服器多半還在做）：代理自己回的 502 / 504，或 Cloudflare 的 520–524。Telepy 自己回的 502 / 504（裝置沒回應）
 * 就是答案；503 不算，那是後端沒在跑。
 * Whether a proxy cut the request (the server is most likely still working): a 502 / 504 of the proxy's own, or
 * Cloudflare's 520–524. A 502 / 504 from Telepy itself (a device that didn't answer) is the answer, and 503 is no cut:
 * that is the backend being down.
 */
export function isCut({ status, ours }: Pick<Answer, "status" | "ours">): boolean {
    return !ours && (status === 502 || status === 504 || (status >= 520 && status <= 524));
}

/**
 * HTTP 的回應變成一個答案。代理自己的錯誤頁不用讀（它可能一直送不完）；別的要整份讀到才算：讀到一半斷了，或說做好了卻讀不懂，是沒有收到
 * 結果，不是空的結果。
 * An HTTP response as an answer. A proxy's own error page isn't read (it may never end). Anything else counts only once it is read in
 * full: one that breaks off half way, or says that it worked and can't be read, is no result, not an empty one.
 */
export async function answerTo(id: string, res: Response): Promise<Answer> {
    const head = { status: res.status, ours: res.headers.get(REQUEST_HEADER) === id };
    if (isCut(head)) return { ...head, body: null };
    const text = await res.text().catch(() => null);
    try {
        if (text !== null) return { ...head, body: JSON.parse(text) };
    } catch {
        if (!res.ok) return { ...head, body: null };
    }
    throw new LongRequestLost(`the answer (${res.status}) broke off`);
}

/** 這個請求的代號（`[a-z0-9-]`，後端只收 1–64 個字）。/ An id for the request (the backend takes 1–64 safe characters). */
export function newRequestId(random: () => number = Math.random): string {
    let s = "r-";
    for (let i = 0; i < 16; i++) s += Math.floor(random() * 36).toString(36);
    return s;
}

/** 一則通知裡，這裡會看的欄位。/ What is looked at here in a notification. */
type Notice = { action?: unknown; request?: unknown; status?: unknown; body?: unknown; told?: unknown };

/** 這則通知是不是這個請求做完了。/ Is this notification the finish of this request? */
export function finishedFor(msg: Notice, id: string): Finished | null {
    if (msg.action !== "REQUEST-FINISHED" || msg.request !== id) return null;
    return { status: typeof msg.status === "number" ? msg.status : 500, body: msg.body ?? null };
}

/** 伺服器說它正在做什麼；其他欄位看是哪一件事（`lib/waits.ts`）。/ What the server says it is doing; the other fields depend on the work (`lib/waits.ts`). */
export type ToldStep = { step: string } & Record<string, unknown>;

/** 這則通知說的是不是這個請求做到哪。/ What this notification says about how far this request is, if it is about it. */
export function stepFor(msg: Notice, id: string): ToldStep | null {
    if (msg.action !== "REQUEST-PROGRESS" || msg.request !== id) return null;
    const told = msg.told as ToldStep | null | undefined;
    return typeof told === "object" && told !== null && typeof told.step === "string" ? told : null;
}

/** 被切斷之後，多久沒聽到它的任何消息就不等了（改名的交接最長約四分鐘，那段時間沒有聲音）。/ After a cut: how long without
 *  hearing anything of it before the wait ends (a rename's handover takes up to ~4 min, in silence). */
export const CUT_WAIT_MS = 6 * 60_000;

/** 安靜了 `ms` 就結束的等待；每聽到一次（`heard`）重新算。/ A wait that is over after `ms` of silence; each `heard` starts the count again. */
export function silence(ms: number): { over: Promise<null>; heard: () => void; stop: () => void } {
    let end: (v: null) => void = () => {};
    let timer: ReturnType<typeof setTimeout> | undefined;
    const over = new Promise<null>((r) => (end = r));
    const stop = () => clearTimeout(timer);
    const heard = () => {
        stop();
        timer = setTimeout(() => end(null), ms);
    };
    heard();
    return { over, heard, stop };
}

export interface LongResult<T> {
    ok: boolean;
    status: number;
    body: T | null;
    /** 請求被切斷過，結果是從通知來的。/ The request was cut; the result came from the notification. */
    cut: boolean;
}

export interface LongOptions {
    onCut?: (status: number) => void;
    /**
     * 給了就表示這件事邊做邊說（後端 `run_telling`，一收到請求就先說一聲）：切斷時一句都還沒聽到，那請求就是沒有送到、沒有人在做，
     * 回來的就是答案，不等。那段時間可能漏了通知（`missed`），就不知道有沒有送到，算收不到結果。
     * Given for work that says what it does (the backend's `run_telling`, which speaks up the moment the request arrives): when
     * nothing was heard before the cut, the request never arrived and nobody works on it, so what came back is the answer
     * and nothing is waited for. When notices may have been `missed` by then, nobody knows whether it arrived: no result.
     */
    onStep?: (step: ToldStep) => void;
    waitMs?: number;
}

/** 收不到結果（回應斷在半路；被切斷又等太久，或不知道有沒有送到）。/ No result arrived (the answer broke off; the request was cut and nothing came in time, or nobody knows whether it arrived). */
export class LongRequestLost extends Error {}

/**
 * 一個長請求，從送出到有結果：`hear` 收每一則通知，`missed` = 可能漏了幾則，`result` 等結果。HTTP 的回應（`asked`）和做完的通知是同一份，哪個先到就用哪個；請求被切斷
 * （代理放棄了、連線斷掉）就只剩通知可等，等到安靜太久為止。
 * One long request, from being sent to its result: `hear` takes every notification, `missed` = some may not have come, `result` waits. The
 * HTTP answer (`asked`) and the finish notification are the same thing, so whichever comes first is the result; once the request is cut (a proxy gave up, the
 * connection dropped) only the notification is left to wait for, until it has been silent for too long.
 */
export function follow<T>(id: string, { onCut, onStep, waitMs = CUT_WAIT_MS }: LongOptions = {}) {
    let finish: (a: Answer) => void = () => {};
    const finished = new Promise<Answer>((r) => (finish = r));
    let underWay = !onStep;
    let unsure = false;
    let quiet: ReturnType<typeof silence> | null = null;

    const missed = () => void (unsure = true);
    const hear = (msg: Notice) => {
        if (msg.action === "NOTICES-MISSED") missed();
        const end = finishedFor(msg, id);
        if (end) finish({ ...end, ours: true });
        const step = stepFor(msg, id);
        if (step) {
            underWay = true;
            quiet?.heard();
            onStep?.(step);
        }
    };

    const result = async (asked: Promise<Answer>): Promise<LongResult<T>> => {
        const as = ({ status, body }: Finished, cut: boolean) => ({ ok: status >= 200 && status < 300, status, body: body as T | null, cut });
        let status = 0;
        try {
            const first = await Promise.race([finished, asked]);
            if (!isCut(first) || !(underWay || unsure)) return as(first, false);
            status = first.status;
        } catch (e) {
            // 連線斷掉（離線、代理關掉連線）：伺服器可能還在做。/ The connection dropped: the server may still be working.
            if (!(underWay || unsure)) throw e;
        }
        if (!underWay) throw new LongRequestLost(`request cut (${status}), and whether it had arrived was missed`);
        onCut?.(status);
        quiet = silence(waitMs);
        const end = await Promise.race([finished, quiet.over]);
        quiet.stop();
        if (!end) throw new LongRequestLost(`request cut (${status}) and no result arrived`);
        return as(end, true);
    };

    return { hear, missed, result };
}
