/**
 * 一頁知道的「哪些裝置在線」：伺服器的答案，加上問了之後聽到的通知。每一次詢問、每一則通知都有一個號碼（`at`，越晚越大）。
 * 純邏輯，`onlinePorts.test.ts` 有測試；React 的部分在 `hooks/useOnlinePorts.ts`。
 * Which devices are online, as a page knows it: the server's answer plus the notices heard since it was asked. Every
 * question and every notice has a number (`at`, later = larger). Pure, tested; the React half is `hooks/useOnlinePorts.ts`.
 *
 * - 答案說的是問的那一刻：之前聽到的都不算了（斷線時漏掉的也一樣，所以再問一次就對了），之後聽到的比它新，留著。
 *   An answer tells of the moment it was asked: everything heard before it is over (so is whatever was missed, which is
 *   why asking once more puts a page right), what was heard after it is newer and stays.
 * - 比畫面上那份更早問的答案，晚到也不算。/ An answer asked earlier than the one shown does not count, however late it comes.
 * - 通知有兩種：一個埠變了，或一份完整的清單——不在上面的就是離線。
 *   A notice is one port that changed, or the whole list — what is not on it is offline.
 */
import { NOTIFICATION_ACTIONS } from "../types/notification.ts";

/** 反向埠 → 在線嗎；沒有的就是離線。/ Reverse port → online; one that is not there is offline. */
export type Ports = Readonly<Record<string, boolean>>;

export interface OnlinePorts {
    ports: Ports;
    /** `ports` 裡的答案是第幾號問的。/ The number of the question `ports` answers. */
    asked: number;
    /** 最後一份完整的清單，與它之後個別變了的埠。/ The last whole list, and the ports that changed after it one by one. */
    list: { at: number; ports: Ports };
    changes: Readonly<Record<string, { at: number; online: boolean }>>;
}

export const NONE_ONLINE: OnlinePorts = { ports: {}, asked: 0, list: { at: 0, ports: {} }, changes: {} };

/** 聽到一則狀態通知（`UPDATE-TUNNEL-STATUS` 或 `-STATUS-DATA`）。/ A status notice was heard. */
export function heardStatus(s: OnlinePorts, at: number, msg: { action: string; port?: unknown; status?: unknown; data?: unknown }): OnlinePorts {
    if (msg.action === NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA) {
        if (!Array.isArray(msg.data)) return s;
        const ports = Object.fromEntries(msg.data.map((port) => [String(port), true]));
        return { ...s, ports, list: { at, ports }, changes: {} };
    }
    if (msg.port === undefined) return s;
    const port = String(msg.port);
    const online = msg.status === "connected";
    return { ...s, ports: { ...s.ports, [port]: online }, changes: { ...s.changes, [port]: { at, online } } };
}

/** `at` 號那次詢問的答案到了。/ The answer to question `at` arrived. */
export function answeredPorts(s: OnlinePorts, at: number, answer: Ports): OnlinePorts {
    if (at < s.asked) return s;
    const base = s.list.at > at ? s.list.ports : answer;
    const since = Object.entries(s.changes).filter(([, c]) => c.at > at);
    return { ...s, asked: at, ports: { ...base, ...Object.fromEntries(since.map(([port, c]) => [port, c.online])) } };
}

/** 每台自己帶著 `online` 的清單 → 一份答案。/ A list whose devices each carry `online` → an answer. */
export function portsOf(devices: readonly { reverse_port: number; online?: boolean | null }[]): Ports {
    return Object.fromEntries(devices.map((d) => [String(d.reverse_port), d.online === true]));
}

/** 同一份清單，`online` 換成現在的（沒變的那台還是同一個物件）。/ The same list with `online` as it is now (a device that did not change stays the same object). */
export function withOnline<T extends { reverse_port: number; online?: boolean | null }>(devices: readonly T[], ports: Ports): T[] {
    return devices.map((d) => {
        const online = ports[String(d.reverse_port)] === true;
        return d.online === online ? d : { ...d, online };
    });
}
