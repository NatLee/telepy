/**
 * 刪除隧道對話框的邏輯:開啟時讀 `GET /api/reverse/server/{id}/delete-check`(誰失去存取、Telepy 在裝置上裝過
 * 哪些金鑰、哪些 MCP 授權 / AI session 受影響),讓使用者選要不要移除金鑰 / 服務金鑰,以及每個 app 的處理方式
 * (只拿掉這條隧道,或整個撤銷),再以 query 帶選項 DELETE。請求跑的時候(移除服務要幾十秒)後端每一步開始 / 結束都送
 * `TUNNEL-DELETE-PROGRESS`,收進 `events`;回來的報告(含 `steps`)顯示在同一個對話框。
 * Delete-tunnel dialog logic: load the delete check on open, let the user pick what to clean up, DELETE with those
 * options as query parameters. While the request runs (tens of seconds when the service goes) every step's start / end
 * arrives as `TUNNEL-DELETE-PROGRESS` and is kept in `events`; the returned report (with `steps`) is shown in place.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { formatApiError } from "@/lib/formatApiError";
import { LongRequestLost, longFetch } from "@/lib/longFetch";
import { useI18n } from "@/lib/i18n";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import { DELETE_STEPS, deleteQuery, deviceStateChanged, planDiffers, reportBeforeWatch, unseenDevice, type DeleteStepEvent, type UnseenAccount } from "@/lib/deleteTunnel";
import type { RunPhase } from "@/lib/progressSteps";
import type { AiSession } from "@/hooks/useAiActivityPage";

export interface DeleteCheckKey {
    fingerprint: string;
    owner: string | null;
    /** null = 已經離開清單、等著被移除。/ null = already left the list, pending removal. */
    name: string | null;
    in_list: boolean;
    /** 現在讀著它的登入帳號。/ Login accounts that read it now. */
    accounts: string[];
    /** 留在這些共用檔裡、原本的帳號已經不讀（Windows 管理員被降級）。/ Shared files it was left in by an account that no
     *  longer reads them (a demoted Windows administrator). */
    stranded_files?: string[];
}

export interface DeleteCheckGrant {
    id: number;
    client_name: string;
    /** `telepy login` 的登入還是 MCP app（舊後端沒有：看名字，見 `isCliGrant`）。/ A CLI sign-in or an MCP app (absent on older backends: told by the name, `isCliGrant`). */
    kind?: "cli" | "app";
    cli_host?: string | null;
    device?: boolean;
    user: { id: number; username: string };
    mine: boolean;
    /** only = 只限這條;shared = 這條 + 其他;all = 不限隧道。/ only / shared / all tunnels. */
    coverage: "only" | "shared" | "all";
    other_tunnels: number;
    /** 能不能整個撤銷(自己的、管理員,或只限這條)。/ Whether the whole grant may be revoked here. */
    can_revoke: boolean;
}

/** 每個 app 怎麼處理:revoke = 整個撤銷;keep = 只拿掉這條隧道(其他照舊)。/ Per-app choice. */
export type GrantChoice = "revoke" | "keep";

/** 預設:只限這條的撤銷(留著也沒用),其他的只拿掉這條。/ Default: revoke single-tunnel grants, keep the rest. */
export function defaultGrantChoice(g: DeleteCheckGrant): GrantChoice {
    return g.coverage === "only" && g.can_revoke ? "revoke" : "keep";
}

export interface DeleteCheck {
    tunnel: { id: number; name: string; reverse_port: number };
    /** 一行指令安裝留下的移除腳本(舊後端沒有)。/ The one-command install's uninstall script (absent on older backends). */
    uninstall_script?: string;
    /** 裝置說過它那邊的通道服務已經移除（清單上的同一個記號）；沒有、或正連著 = null。較舊的後端沒有這一欄。
     *  The device said its tunnel service was uninstalled there (the list's own mark); null when it never did or is
     *  connected. An older backend has no such field. */
    left_at?: string | null;
    online: boolean;
    /** 這台機器上沒有別的通道了（沒有其他通道釘選同一把 host key）。/ No other tunnel pins this machine's host key. */
    last_on_machine: boolean;
    /** 同一台機器上我看得到的其他通道。/ My other tunnels on this machine. */
    same_machine: { id: number; name: string }[];
    accounts: string[];
    sharees: { id: number; username: string; permission: string; is_active?: boolean }[];
    in_use: number;
    lan_hosts: number;
    device_keys: DeleteCheckKey[];
    grants: DeleteCheckGrant[];
    ai_sessions: AiSession[];
}

/** 裝置端移除腳本回報的一行。/ One line reported by the device-side removal script. */
export interface ServiceItem {
    kind: string;
    what: string;
    detail: string;
}

/** 把隧道服務從裝置移除的結果(每個登入帳號一份)。/ Removing the tunnel service from the device. */
export interface ServiceRemoval {
    accounts: { account: string; platform: "posix" | "windows" | null; os: string | null; items: ServiceItem[]; error: string | null }[];
    found: boolean;
    launched: boolean;
    /** 裝置自己斷線了(真的停了)。/ The device dropped the tunnel by itself. */
    stopped: boolean;
    /** 停了又連回來(還有東西在重啟它)。/ It came back: something still restarts it. */
    came_back: boolean;
}

export interface DeleteReport {
    deleted: boolean;
    online: boolean;
    accounts: { account: string; removed: number; service_key_removed: boolean; error: string | null }[];
    keys_left: number;
    grants_revoked: number;
    grants_detached: number;
    ai_sessions_closed: number;
    device_disconnected: boolean;
    /** null = 沒要求或裝置離線。/ null = not asked for, or the device was offline. */
    service: ServiceRemoval | null;
    /** 每一步怎麼結束(舊後端沒有)。/ How each step ended (absent on older backends). */
    steps?: DeleteStepEvent[];
}

export interface DeleteOptions {
    removeDeviceKeys: boolean;
    /** 把裝置上跑這條隧道的服務也移除。/ Also remove what runs the tunnel on the device. */
    removeService: boolean;
}

export function useDeleteTunnel(tunnelId: number | null, isOpen: boolean, onDeleted: () => void) {
    const { t } = useI18n();
    // `changed`：視窗開著時裝置的狀態變了，這是重新檢查後的結果。/ `changed`: the device's state changed while the dialog
    // was open, and this is what the new check says.
    const [check, setCheck] = useState<{ id: number; data: DeleteCheck | null; error: string | null; changed: boolean } | null>(null);
    // 收到裝置狀態變了的通知就加一，檢查重跑一次。/ Raised by a notification that the device's state changed: the check runs again.
    const [recheck, setRecheck] = useState(0);
    // 這次開啟期間畫面上的那一次檢查（關掉就清空）。/ The check on screen during this opening (cleared on close).
    const shown = useRef<{ id: number; data: DeleteCheck } | null>(null);
    // 按下刪除之後（先再看一次、再刪）到結束為止：這段期間畫面上的檢查不換，也不能再按一次。/ From Delete being
    // pressed (one more look, then the delete) to its end: the check on screen is not replaced meanwhile, and a second
    // press does nothing.
    const starting = useRef(false);
    // 第幾次刪除：人在最後一步先走了，那一次之後回來的結果就不再放進畫面。/ Which delete this is: once the person has
    // left during the last step, what that one still brings back no longer goes on screen.
    const run = useRef(0);
    const [options, setOptions] = useState<DeleteOptions>({ removeDeviceKeys: true, removeService: true });
    // 使用者改過的 app 選擇;沒改過的用預設。/ Per-app choices the user changed; the rest use the default.
    const [grantChoices, setGrantChoices] = useState<Record<number, GrantChoice>>({});
    const [deleting, setDeleting] = useState(false);
    const [error, setError] = useState<string | null>(null);
    // 看裝置時斷了，伺服器停下來沒有刪：哪些帳號，讓人選再試一次或照刪。/ The look at the device broke off and the server
    // stopped without deleting: which accounts; the person picks another try or deleting anyway.
    const [unseen, setUnseen] = useState<UnseenAccount[] | null>(null);
    const [report, setReport] = useState<DeleteReport | null>(null);
    // 開始看裝置會不會又來時伺服器先說的報告（只差那一件事）：人在那幾秒就看得到要自己動手的事，不必等到最後。
    // The report the server tells as it starts watching whether the device comes back (all but that): what is left to
    // do by hand is on screen during those seconds, not only at the end.
    const [soFar, setSoFar] = useState<DeleteReport | null>(null);
    // 這次刪除收到的進度(收到的時間記在 `at`,倒數用)與開始的時間。/ Progress received for this delete, and when it started.
    const [events, setEvents] = useState<DeleteStepEvent[]>([]);
    const [startedAt, setStartedAt] = useState<number | null>(null);
    // 前面的代理切斷了請求（狀態碼；0 = 連線斷掉）：伺服器照樣做完，這裡改等它的通知。
    // A proxy in front cut the request (status; 0 = the connection dropped): the server still finishes, we wait for it.
    const [cut, setCut] = useState<number | null>(null);
    // 叫刪除不再等裝置了。/ The delete was told to stop waiting for the device.
    const [skipping, setSkipping] = useState(false);
    // 每次打開都從頭來：上一次開啟留下的檢查（和它的提示）、失敗訊息、進度都不拿來先顯示。執行中關不掉，報告顯示中
    // 不會重新打開，所以這裡清掉的都是結束了的東西。使用者的選擇（開關、app）留著。/ Each opening starts afresh: the
    // check the last opening left (and its notice), its failure and its progress are not shown first. A running delete
    // cannot be closed and a report is never reopened, so only finished things are cleared. The person's choices (the
    // switches, the apps) stay.
    const [wasOpen, setWasOpen] = useState(isOpen);
    if (wasOpen !== isOpen) {
        setWasOpen(isOpen);
        if (isOpen) {
            setCheck(null);
            setError(null);
            setUnseen(null);
            setReport(null);
            setSoFar(null);
            setEvents([]);
            setStartedAt(null);
            setCut(null);
        }
    }

    useEffect(() => {
        if (!isOpen || tunnelId === null) return;
        let cancelled = false;
        (async () => {
            let next: { id: number; data: DeleteCheck | null; error: string | null };
            try {
                const res = await apiFetch(`/api/reverse/server/${tunnelId}/delete-check`);
                const body = await readJson<DeleteCheck>(res);
                next = res.ok && body ? { id: tunnelId, data: body, error: null } : { id: tunnelId, data: null, error: responseError(res, body, t("deleteTunnel.checkFailed")) };
            } catch (e) {
                next = { id: tunnelId, data: null, error: e instanceof Error ? e.message : t("deleteTunnel.checkFailed") };
            }
            if (cancelled) return;
            // 這次開啟期間已經有一份在畫面上：這是重新檢查。/ One is on screen already during this opening: a re-check.
            const before = shown.current !== null && shown.current.id === next.id ? shown.current.data : null;
            // 重新檢查失敗：畫面上原本那一份留著（按下刪除時仍由伺服器判斷）。/ A failed re-check keeps the one on
            // screen (the server still judges at the moment of the delete).
            if (before && (!next.data || starting.current)) return;
            if (next.data) shown.current = { id: next.id, data: next.data };
            const differs = before !== null && next.data !== null && planDiffers(before, next.data);
            setCheck((prev) => ({ ...next, changed: before !== null && (differs || (prev?.id === next.id && prev.changed)) }));
        })();
        return () => {
            cancelled = true;
        };
    }, [isOpen, tunnelId, t, recheck]);
    useEffect(() => {
        if (!isOpen) shown.current = null;
    }, [isOpen]);

    const current = check && check.id === tunnelId ? check : null;
    const data = current?.data ?? null;

    const choiceFor = useCallback((g: DeleteCheckGrant): GrantChoice => (g.can_revoke ? (grantChoices[g.id] ?? defaultGrantChoice(g)) : "keep"), [grantChoices]);
    const setGrantChoice = useCallback((id: number, choice: GrantChoice) => setGrantChoices((c) => ({ ...c, [id]: choice })), []);

    const watching = isOpen && tunnelId !== null && !deleting && !report;
    const again = useCallback(
        (action: string, msg: NotificationPayload) => {
            if (watching && tunnelId !== null && deviceStateChanged(action, msg as Record<string, unknown>, tunnelId, data)) setRecheck((n) => n + 1);
        },
        [watching, tunnelId, data],
    );
    const handlers = useMemo(
        () => ({
            [NOTIFICATION_ACTIONS.TUNNEL_DELETE_PROGRESS]: (msg: NotificationPayload) => {
                if (!deleting || msg.tunnel_id !== tunnelId) return;
                const step = msg.step as DeleteStepEvent["step"] | undefined;
                if (!step || !(DELETE_STEPS as readonly string[]).includes(step)) return;
                // 報告另外收著，不跟著每一步的進度走。/ The report is kept apart from the step's own progress.
                const event: Record<string, unknown> = { ...msg };
                delete event.report;
                const told = reportBeforeWatch<DeleteReport>(msg as Record<string, unknown>);
                if (told) setSoFar(told);
                setEvents((prev) => [...prev, { ...(event as unknown as DeleteStepEvent), step, at: Date.now() }]);
            },
            // 視窗開著、還沒按下刪除時裝置連上、斷線或在裝置上被移除：圖和計畫照新的狀態重畫。
            // The device connects, drops or is removed on its side while the dialog is open and Delete is not pressed
            // yet: the diagram and the plan are drawn again from the new state.
            [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: (msg: NotificationPayload) => again(NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS, msg),
            [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA]: (msg: NotificationPayload) => again(NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA, msg),
            [NOTIFICATION_ACTIONS.TUNNEL_LEFT]: (msg: NotificationPayload) => again(NOTIFICATION_ACTIONS.TUNNEL_LEFT, msg),
            [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => {
                if (watching) setRecheck((n) => n + 1);
            },
        }),
        [deleting, tunnelId, again, watching],
    );
    useNotificationHandlers(handlers);

    const submit = useCallback(async (anyway = false) => {
        if (tunnelId === null || !data || starting.current) return;
        // 從按下的這一刻起就是執行中（視窗關不掉、按鈕不能再按），包含先再看一次的那一小段。
        // Running from the moment of the press (the dialog cannot be closed, the button not pressed again), the look
        // that comes first included.
        starting.current = true;
        const mine = ++run.current;
        setDeleting(true);
        setError(null);
        setUnseen(null);
        setSoFar(null);
        setEvents([]);
        setCut(null);
        setSkipping(false);
        setStartedAt(Date.now());
        try {
            // 先再看一次：裝置的狀態跟畫面上的不一樣（通知沒到、剛好連回來）就不刪，回到計畫、換成新的給人看，再按一次
            // 才刪。看不到（網路）就照刪：在不在線上最後由伺服器判斷。/ One more look first: when the device's state is
            // not what the screen shows (a notification that never came, a device just back), nothing is deleted, the
            // dialog goes back to the plan with the new one, and a second press deletes. A look that fails goes on to
            // the delete: the server has the last word on whether the device is there.
            let fresh: DeleteCheck | null = null;
            try {
                const res = await apiFetch(`/api/reverse/server/${tunnelId}/delete-check`);
                fresh = res.ok ? await readJson<DeleteCheck>(res) : null;
            } catch {
                fresh = null;
            }
            if (fresh && planDiffers(data, fresh)) {
                shown.current = { id: tunnelId, data: fresh };
                setCheck({ id: tunnelId, data: fresh, error: null, changed: true });
                setStartedAt(null);
                return;
            }
            const qs = deleteQuery(options, data.grants.filter((g) => choiceFor(g) === "revoke").map((g) => g.id), anyway);
            const r = await longFetch<DeleteReport>(`/api/reverse/server/keys/${tunnelId}?${qs.toString()}`, { method: "DELETE" }, { onCut: (status) => mine === run.current && setCut(status) });
            if (mine !== run.current) return;
            if (r.ok && r.body) {
                setReport(r.body);
                onDeleted();
            } else if (unseenDevice(r.status, r.body)) {
                // 通道還在：回到計畫，不是「做到一半失敗」。/ The tunnel is still there: back to the plan, not "failed halfway".
                setUnseen(unseenDevice(r.status, r.body));
                setEvents([]);
                setStartedAt(null);
                // 斷線的通知在刪除途中沒有收：現在再看一次，裝置真的離線了就換成離線的計畫。/ A notification that it dropped
                // was not taken during the delete: look again now, so that a device really gone gets the offline plan.
                setRecheck((n) => n + 1);
            } else {
                setError(formatApiError(r.body, "") || `${t("tunnels.deleteFailed")} (${r.status})`);
            }
        } catch (e) {
            if (mine !== run.current) return;
            setError(e instanceof LongRequestLost ? t("api.cutNoResult") : e instanceof Error ? e.message : t("tunnels.deleteFailed"));
        } finally {
            if (mine === run.current) {
                setDeleting(false);
                starting.current = false;
            }
        }
    }, [tunnelId, data, options, choiceFor, onDeleted, t]);

    /** 不等最後那一步了（通道已經刪掉，只是在看裝置會不會又來）。/ Don't wait for the last step (the tunnel is gone, only
     *  its device is still being watched). */
    const leave = useCallback(() => {
        run.current++;
        starting.current = false;
        setDeleting(false);
        onDeleted();
    }, [onDeleted]);

    /** 不再等裝置（強制刪除）：還沒做完的裝置步驟結束成「跳過」，Telepy 自己的部分照做。/ Stop waiting for the device. */
    const skipDevice = useCallback(async () => {
        if (tunnelId === null || !deleting || skipping) return;
        setSkipping(true);
        try {
            const res = await apiFetch(`/api/reverse/server/${tunnelId}/delete/skip-device`, { method: "POST" });
            // 409 = 刪除還在等別的工作、或剛好做完了：前者可以再按，後者這個畫面馬上就換掉。
            // 409 = the delete is still waiting for its turn, or just finished: press again, or this view is gone in a moment.
            if (!res.ok) setSkipping(false);
        } catch {
            setSkipping(false);
        }
    }, [tunnelId, deleting, skipping]);

    const setOption = useCallback(<K extends keyof DeleteOptions>(key: K, value: DeleteOptions[K]) => setOptions((o) => ({ ...o, [key]: value })), []);

    return {
        check: data,
        /** 視窗開著時裝置的狀態變過，畫面是重新檢查後的。/ The device's state changed while open; this is the new check. */
        planChanged: current?.changed ?? false,
        checkError: current?.error ?? null,
        loading: isOpen && tunnelId !== null && current === null,
        options,
        setOption,
        choiceFor,
        setGrantChoice,
        deleting,
        error,
        unseen,
        report,
        /** 還在看裝置會不會又來時已經知道的報告（做完之後看 `report`）。/ The report as known while the device is still
         *  watched (once finished, `report`). */
        soFar,
        submit,
        leave,
        events,
        startedAt,
        cut,
        skipping,
        skipDevice,
        /** 整件事在哪:沒開始 / 跑著 / 做完 / 請求失敗。/ Where the run is. */
        phase: (report ? "done" : deleting ? "running" : error && startedAt ? "failed" : "idle") as RunPhase,
    };
}
