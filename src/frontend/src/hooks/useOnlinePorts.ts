/**
 * 這一頁的裝置哪些在線（規則在 `lib/onlinePorts.ts`）。讀清單之前呼叫 `asking()`，拿到答案時把它交給回傳的函式；之後它自己聽
 * 狀態通知，可能漏了通知時也自己再問一次，所以用它的頁面不會停在斷線前的狀態。
 * Which of this page's devices are online (the rule is `lib/onlinePorts.ts`). Call `asking()` before reading the list and
 * hand the answer to what it returns; from then on it hears the status notices itself, and asks again by itself when
 * some may have been missed, so a page using it is never left with what was true before the connection dropped.
 */
import { useCallback, useRef, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { answeredPorts, heardStatus, NONE_ONLINE, type Ports } from "@/lib/onlinePorts";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";

export function useOnlinePorts() {
    const [state, setState] = useState(NONE_ONLINE);
    const clock = useRef(0);
    const hear = useCallback((msg: NotificationPayload) => {
        const at = ++clock.current;
        setState((s) => heardStatus(s, at, msg));
    }, []);
    const asking = useCallback(() => {
        const at = ++clock.current;
        return (answer: Ports) => setState((s) => answeredPorts(s, at, answer));
    }, []);
    const askAgain = useCallback(async () => {
        const online = asking();
        const res = await apiFetch("/api/reverse/server/status/ports").catch(() => null);
        const ports = res?.ok ? await readJson<Ports>(res) : null;
        if (ports) online(ports);
    }, [asking]);
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: hear,
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA]: hear,
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => void askAgain(),
    });
    return { ports: state.ports, asking };
}
