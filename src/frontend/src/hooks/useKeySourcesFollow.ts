/**
 * 金鑰「來源」在別處變了就跟上。掛在登入後的整個版面（`AppLayout`）一次，所以不只金鑰頁——通道頁上的 SSH config 視窗、
 * 裝置金鑰面板也是照同一個來源版本判斷的。會讓版本加一的事：
 * - 同一個人在另一個分頁（或 CLI、MCP）改了金鑰 / 金鑰群組 / 通道群組 / 裝置清單（`KEY-SOURCES-CHANGED`；自己這個分頁
 *   發的略過）；
 * - 某條通道的分享、權限、登入帳號變了，或通道本身變了 / 被刪了（授予與分組會被收掉、能用的帳號會變），或我的存取申請有了結果
 *   （暫時多了帳號）；
 * - 通知的連線斷過又接上：中間漏掉什麼不知道，重讀一次。
 * 做的事只有一件：共用的來源版本加一（`lib/sourceVersion.ts`）——矩陣、金鑰群組、裝置面板都跟著版本自己重讀、落後時先鎖住。
 * 通知常常一次來好幾則，合併成一次。金鑰清單不跟版本：`useKeyListFollow`。
 *
 * Follow key "sources" changing elsewhere. Mounted once on the whole signed-in layout (`AppLayout`), so not only on
 * the keys page — the SSH config dialogs and the device keys panel on the tunnels page judge by the same source
 * version. What bumps the version:
 * - the same person changed keys, key groups, tunnel groups or a device's list in another tab (or the CLI, or over
 *   MCP) (`KEY-SOURCES-CHANGED`; this tab's own are skipped);
 * - a tunnel's share, permission or login accounts changed, or the tunnel itself changed or was deleted (grants and
 *   grouping get dropped, usable accounts change), or my access request was decided (accounts for a while);
 * - the notification connection dropped and came back: whatever was missed is unknown, so read again.
 * It does one thing: bump the shared source version (`lib/sourceVersion.ts`) — the matrix, key groups and the device
 * panel read again by themselves and lock while behind. Notifications come in bursts and are coalesced into one. The
 * key list does not follow the version: `useKeyListFollow`.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { reconnectStart, reconnectStep } from "@/lib/reconnect";
import { sourceStore } from "@/lib/sourceVersion";
import { fromElsewhere, tabId } from "@/lib/tabId";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";

/** 把一串緊接著來的呼叫合併成一次（最後一次之後 `ms` 毫秒）。/ Coalesce a burst of calls into one, `ms` after the last. */
function useCoalesced(run: () => void, ms: number) {
    const latest = useRef(run);
    useEffect(() => {
        latest.current = run;
    }, [run]);
    const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
    useEffect(
        () => () => {
            if (timer.current) clearTimeout(timer.current);
        },
        []
    );
    return useCallback(() => {
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(() => {
            timer.current = null;
            latest.current();
        }, ms);
    }, [ms]);
}

const touch = () => sourceStore.touch();

/**
 * 收不到通知的一段之後連上時呼叫 `onReturn`（`lib/reconnect.ts`）：斷線又接上，或頁面打開時還沒連上、後來才第一次連上——
 * 那段時間漏掉了什麼通知不知道，靠通知保持最新的資料要重讀一次。頁面打開時已經連著就不算（資料才剛讀）。
 * Call `onReturn` when the notification connection is up after a stretch without it (`lib/reconnect.ts`): back after a
 * drop, or connected for the first time after the page opened while it was down — which notifications were missed is
 * unknown, so data kept current by notifications is read again. Opened while connected does not count (just read).
 */
export function useReconnect(connected: boolean, onReturn: () => void) {
    const latest = useRef(onReturn);
    useEffect(() => {
        latest.current = onReturn;
    }, [onReturn]);
    const [start] = useState(() => reconnectStart(connected));
    const state = useRef(start);
    useEffect(() => {
        const step = reconnectStep(state.current, connected);
        state.current = step.state;
        if (step.reread) latest.current();
    }, [connected]);
}

/** `connected` = 通知連線現在接著嗎（斷過又接上會重讀一次）。/ `connected` = whether the notification connection is up (a drop and return reads again). */
export function useKeySourcesFollow(connected: boolean) {
    const schedule = useCoalesced(touch, 250);
    const fromOthers = useCallback(
        (msg: NotificationPayload) => {
            if (fromElsewhere(msg, tabId())) schedule();
        },
        [schedule]
    );
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.KEY_SOURCES_CHANGED]: fromOthers,
        [NOTIFICATION_ACTIONS.TUNNEL_SHARED]: schedule,
        [NOTIFICATION_ACTIONS.TUNNEL_UNSHARED]: schedule,
        [NOTIFICATION_ACTIONS.TUNNEL_PERMISSION_UPDATED]: schedule,
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: schedule,
        [NOTIFICATION_ACTIONS.UPDATED_TUNNELS]: schedule,
        [NOTIFICATION_ACTIONS.ACCESS_REQUEST_DECIDED]: schedule,
    });
    useReconnect(connected, schedule);
}

/**
 * 金鑰清單不跟來源版本，另外跟：別處改了金鑰或金鑰群組（金鑰在哪些群組寫在金鑰上），或連線斷過又接上，就重讀。
 * The key list does not follow the source version, so it follows separately: keys or key groups changed elsewhere (a
 * key's groups are on the key), or the connection dropped and returned.
 */
export function useKeyListFollow(reload: () => void, connected: boolean) {
    const schedule = useCoalesced(reload, 250);
    const fromOthers = useCallback(
        (msg: NotificationPayload) => {
            if ((msg.scope === "keys" || msg.scope === "key-groups") && fromElsewhere(msg, tabId())) schedule();
        },
        [schedule]
    );
    useNotificationHandlers({ [NOTIFICATION_ACTIONS.KEY_SOURCES_CHANGED]: fromOthers });
    useReconnect(connected, schedule);
}
