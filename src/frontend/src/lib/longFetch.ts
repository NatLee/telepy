/**
 * 送一個長請求；前面的代理把它切斷（502 / 504 / 52x、連線斷掉）時，改等伺服器做完的通知。做的途中伺服器會說做到哪的，
 * `onStep` 一直聽得到，切斷之後也是。規則在 `lib/longRequest.ts`。
 * Send a long request; when a proxy in front cuts it (502 / 504 / 52x, a dropped connection), wait for the server's
 * finish notification instead. For work that says how far it is, `onStep` hears it all along, after a cut too. The rules
 * are in `lib/longRequest.ts`.
 */
import { apiFetch } from "@/lib/api";
import { answerTo, follow, newRequestId, REQUEST_HEADER, type LongOptions, type LongResult } from "@/lib/longRequest";
import { onNotification } from "@/lib/websocket";

export { LongRequestLost, type LongOptions, type LongResult } from "@/lib/longRequest";

export async function longFetch<T>(endpoint: string, init: RequestInit = {}, opts: LongOptions = {}): Promise<LongResult<T>> {
    const id = newRequestId();
    const headers = new Headers(init.headers);
    headers.set(REQUEST_HEADER, id);
    const { hear, missed, result } = follow<T>(id, opts);
    // 先聽再送：做完的通知可能比回應先到。/ Listen before sending: the finish may come before the answer does.
    const stop = onNotification(hear, missed);
    try {
        return await result(apiFetch(endpoint, { ...init, headers }).then((res) => answerTo(id, res)));
    } finally {
        stop();
    }
}
