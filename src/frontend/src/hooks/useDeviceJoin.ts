"use client";

/**
 * 一行指令加入裝置（#14）：發 join 指令、顯示倒數、追進度（每 2 秒查一次 + `JOIN-UPDATED` 通知）。
 * One-command device join: mint the command, count down its expiry and follow the progress
 * (a 2 s poll plus `JOIN-UPDATED` notifications).
 * `rejoinTunnelId`：通道頁的「重新加入這條通道」，指令只認那條通道（`POST …/server/<id>/rejoin`）。
 * `rejoinTunnelId`: "Rejoin this tunnel" on its page; the command accepts that tunnel only.
 * `name`：表單一開始的名稱。/ `name`: the name the form starts with.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { runOver, runSettled, type RejoinRun } from "@/lib/rejoin";
import { serverNameErrorKey, tunnelNameProblem } from "@/lib/tunnelName";
import { apiFetch, readJson } from "@/lib/api";
import { longFetch } from "@/lib/longFetch";
import { useNotificationHandlers, useTunnelConnectionWebSocket } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/lib/notificationActions";
import { useI18n } from "@/lib/i18n";
import type { JoinFacts, JoinKind, JoinPhase, JoinTransport } from "@/lib/joinScript";
import { summonTapi } from "@/lib/tapiCameos";

export type { JoinPhase } from "@/lib/joinScript";

export interface JoinTicket {
    id: string;
    name: string | null;
    key_list_mine: boolean;
    /** auto（SSH port 優先，不通走網頁 port）、ssh（24242）或 websocket（只開網頁 port 的網路）。/ How the device reaches the gateway. */
    transport: JoinTransport;
    phase: JoinPhase;
    detail: string | null;
    tunnel_id: number | null;
    tunnel_name: string | null;
    reverse_port: number | null;
    username: string | null;
    ssh_port: number | null;
    hostname: string | null;
    os: string | null;
    /** 這台機器已經是我的另一條隧道（同一組 SSH host key）。/ My other tunnel on this very machine (same host key). */
    same_machine_as: { id: number; name: string } | null;
    /** 腳本偵測到的環境（shell、SSH client / server、服務管理器、keepalive）。/ What the script found on the device. */
    facts: JoinFacts | null;
    created_at: string;
    expires_at: string;
    /** Telepy 在裝置上代跑的（`rejoin/run`）；貼指令的沒有。/ Run by Telepy on the device; none for a pasted command. */
    run?: RejoinRun | null;
}

/** 指令欄位：代跑的票沒有（token 從不離開伺服器到瀏覽器）。/ The command fields: a run's ticket has none (its token never
 * reaches the browser). */
export interface JoinCommand extends JoinTicket {
    token: string;
    install_url: string;
    command: string;
    command_no_sudo: string;
    /** Windows 的腳本與一行指令（PowerShell 或 cmd 都能貼；舊的後端沒有）。/ The Windows script and command (an older backend has none). */
    install_url_windows?: string;
    command_windows?: string;
    /** OpenWrt 路由器的（wget、不帶 sudo；舊的後端沒有，網頁自己組）。/ For an OpenWrt router (wget, no sudo; an older backend
     * has none, and the page builds it). */
    command_openwrt?: string;
    /** 通道在 Docker 容器裡：同一支腳本加 `--service docker` / `compose`（舊的後端沒有）。/ The tunnel in a Docker container: the
     * same script with `--service docker` / `compose` (an older backend has none). */
    command_docker?: string;
    command_compose?: string;
    /** 重新加入的是哪條通道（只有通道頁發的才有）。/ The tunnel a rejoin command is bound to. */
    rejoin?: number | null;
    /** 上次盤點看到的服務層級：system 要 sudo、user 不必、null 不知道。/ The service level the last survey saw. */
    level?: "system" | "user" | null;
    /** 這台裝置是哪一種（伺服器的 `rejoin_service`：上次加入時是容器、Windows、OpenWrt 路由器）：重新加入預設給那一種；
     * null = 一般的 sh 指令。/ Which kind this device is (the server's `rejoin_service`: last joined as a container,
     * Windows, an OpenWrt router): a rejoin starts with that kind; null = the usual sh command. */
    service?: Exclude<JoinKind, "posix"> | null;
}

const DONE: JoinPhase[] = ["verified", "failed"];

export function useDeviceJoin(opts: { rejoinTunnelId?: number; name?: string } = {}) {
    const rejoinTunnelId = opts.rejoinTunnelId;
    const { t } = useI18n();
    const [name, setName] = useState(opts.name ?? "");
    const [keyList, setKeyList] = useState<"mine" | "empty">("mine");
    const [myKeyCount, setMyKeyCount] = useState<number | null>(null);
    const [creating, setCreating] = useState(false);
    // 伺服器對名稱的拒絕，連同它說的是哪個名稱：欄位裡的字不是那個名稱了就不顯示（改了名稱、或回應在改了之後才到）。
    // The server's refusal of a name, with the name it is about: it is not shown once the field holds another text
    // (the name was edited, or the answer arrived after it was).
    const [nameRefusal, setNameRefusal] = useState<{ about: string; text: string } | null>(null);
    const nameError = nameRefusal && nameRefusal.about === name.trim() ? nameRefusal.text : null;
    const [error, setError] = useState<string | null>(null);
    const [ticket, setTicket] = useState<JoinCommand | null>(null);
    const [running, setRunning] = useState(false);
    const [expired, setExpired] = useState(false);
    const [now, setNow] = useState(() => Date.now());

    useEffect(() => {
        let cancelled = false;
        apiFetch("/api/reverse/user/keys")
            .then((r) => (r.ok ? readJson<unknown[]>(r) : null))
            .then((list) => { if (!cancelled) setMyKeyCount(Array.isArray(list) ? list.length : 0); })
            .catch(() => { if (!cancelled) setMyKeyCount(0); });
        return () => { cancelled = true; };
    }, []);

    const create = useCallback(async () => {
        // 名稱不合規則：欄位下面已經說了哪裡不行，不送出。/ An invalid name: the field already says why; don't send.
        const trimmed = name.trim();
        if (trimmed && tunnelNameProblem(trimmed)) return;
        setCreating(true);
        setError(null);
        setNameRefusal(null);
        try {
            const res = rejoinTunnelId
                ? await apiFetch(`/api/reverse/server/${rejoinTunnelId}/rejoin`, { method: "POST", body: JSON.stringify({}) })
                : await apiFetch("/api/reverse/join", {
                      method: "POST",
                      body: JSON.stringify({ name: name.trim() || undefined, key_list: keyList === "mine" && (myKeyCount ?? 0) > 0 ? "mine" : "empty", transport: "auto" }),
                  });
            const data = await readJson<JoinCommand & { name?: string[] | string | null; error?: string; code?: string }>(res);
            if (res.ok && data?.token) {
                setTicket(data);
                setExpired(false);
                setNow(Date.now());
                return;
            }
            if (Array.isArray(data?.name)) {
                // 管理員的名單擋下的名稱：換成使用者的語言。/ A name the administrators' list refuses, in the person's language.
                const refused = serverNameErrorKey(data.name[0]);
                setNameRefusal({ about: trimmed, text: refused ? t(refused) : data.name[0] });
            }
            else if (data?.code === "too_many_join_tokens") setError(t("join.tooMany"));
            else setError(data?.error ?? t("api.unexpectedError"));
        } catch {
            setError(t("api.unexpectedError"));
        } finally {
            setCreating(false);
        }
    }, [name, keyList, myKeyCount, rejoinTunnelId, t]);

    /** 請 Telepy 在裝置上代跑這次重新加入（只有通道頁的重新加入；確認過才呼叫）。/ Have Telepy run this rejoin on the
     * device (the tunnel page's rejoin only; called once confirmed). */
    // 送出中就不再送（確認視窗收起的動畫期間連點）。/ Never twice while one is on its way (a double click while the
    // confirmation closes).
    const inflight = useRef(false);
    const runNow = useCallback(async () => {
        if (!rejoinTunnelId || inflight.current) return;
        inflight.current = true;
        setRunning(true);
        setError(null);
        try {
            // 盤點加上傳可能比前面的代理等得久：請求被切斷時，從伺服器的完成通知拿結果（後端照樣做完）。
            // A survey plus the upload may outlast a proxy in front: when the request is cut, the result comes from the
            // server's finish notification (the backend carries on).
            const r = await longFetch<JoinTicket & { error?: string; detail?: string; code?: string }>(`/api/reverse/server/${rejoinTunnelId}/rejoin/run`, { method: "POST", body: JSON.stringify({}) });
            const data = r.body;
            if (r.ok && data?.id) {
                // 沒有 token 與指令：這張票只能看，不能貼。/ No token or command: this ticket is followed, never pasted.
                setTicket({ ...data, token: "", install_url: "", command: "", command_no_sudo: "" });
                setExpired(false);
                setNow(Date.now());
                return;
            }
            if (data?.code === "too_many_join_tokens") setError(t("join.tooMany"));
            else setError(data?.error ?? data?.detail ?? t("api.unexpectedError"));
        } catch {
            setError(t("api.unexpectedError"));
        } finally {
            inflight.current = false;
            setRunning(false);
        }
    }, [rejoinTunnelId, t]);

    // 現在這張票（晚到的 404 只算它自己那張：取消後換了新票，舊票的回應不能把新的標成過期）。/ The current ticket: a
    // late 404 counts for its own ticket only, never for the one made after a cancel.
    const currentId = useRef<string | null>(null);
    useEffect(() => {
        currentId.current = ticket?.id ?? null;
    }, [ticket?.id]);
    // 輪詢和通知會同時查：先問的晚到，不能把後問的（已連線）蓋回「等待」。/ The poll and the notification may ask at once: an
    // earlier question answered late must not put "waiting" back over what a later one said.
    const asked = useRef(0);
    const answered = useRef(0);
    const refresh = useCallback(async (id: string) => {
        const turn = ++asked.current;
        try {
            const res = await apiFetch(`/api/reverse/join/${id}`);
            const data = await readJson<JoinTicket>(res);
            // 讀完內容才比先後：標頭先到的不一定先讀完。/ Compared once read: the first to answer need not be the first read.
            if (turn < answered.current) return;
            answered.current = turn;
            if (res.status === 404) {
                if (currentId.current === id) setExpired(true);
                return;
            }
            if (res.ok && data) setTicket((prev) => (prev && prev.id === data.id ? { ...prev, ...data } : prev));
        } catch { /* 下次再查 / next tick */ }
    }, []);

    // 進行中：每 2 秒查一次，倒數每秒更新。/ While in progress: poll every 2 s and tick the countdown.
    const ticketId = ticket?.id ?? null;
    // 代跑的：驗證完還要等 Telepy 從裝置收回紀錄；代跑失敗就算結束（票可能永遠等不到裝置）。/ A run: after the check,
    // Telepy still collects the device's log; a failed run is the end (the ticket may never hear from the device).
    // 代跑看不出結果、但票已經登記到通道（registered / connected）：照樣看，新服務晚點連上時查詢才會推它去驗證。
    // A run whose outcome is unknown while the ticket already reached the tunnel: keep looking, since a look is what
    // moves a late new service on to its check.
    const halfway = !!ticket && (ticket.phase === "registered" || ticket.phase === "connected");
    const finished = !ticket || expired || (DONE.includes(ticket.phase) && runSettled(ticket.run)) || (runOver(ticket.run) && !halfway);
    // 驗證成功：Tapi 出來恭喜一次（一個瀏覽器一次、找到 Tapi 之後才有）。/ Verified: Tapi cheers once.
    const verified = ticket?.phase === "verified";
    useEffect(() => {
        if (verified) summonTapi("tunnelUp");
    }, [verified]);
    useEffect(() => {
        if (!ticketId || finished) return;
        const poll = setInterval(() => void refresh(ticketId), 2000);
        const tick = setInterval(() => setNow(Date.now()), 1000);
        return () => { clearInterval(poll); clearInterval(tick); };
    }, [ticketId, finished, refresh]);

    const handlers = useMemo(() => ({
        [NOTIFICATION_ACTIONS.JOIN_UPDATED]: (msg: NotificationPayload) => {
            if (ticketId && msg.join_id === ticketId) void refresh(ticketId);
        },
    }), [ticketId, refresh]);
    useNotificationHandlers(handlers);

    const cancel = useCallback(async () => {
        // 連按兩次時，第二次晚到的回應只能清掉它自己那張，不能清掉之後新產生的。/ Pressed twice, the late second answer may
        // clear its own ticket only, never one made since.
        const id = ticket?.id;
        const res = id ? await apiFetch(`/api/reverse/join/${id}`, { method: "DELETE" }).catch(() => null) : null;
        if (id && currentId.current !== id) return;
        // 沒取消成功的指令還能用：留著它，說出來。/ A command that was not cancelled still works: keep it here and say so.
        if (id && res?.status === 404) return void refresh(id);
        if (id && !res?.ok) return setError(t("api.unexpectedError"));
        setError(null);
        setTicket(null);
        setExpired(false);
    }, [ticket, refresh, t]);

    /** 再來一台（保留選項）。/ Start over, keeping the options. */
    const reset = useCallback(() => {
        setTicket(null);
        setExpired(false);
        setError(null);
    }, []);

    const msLeft = ticket ? new Date(ticket.expires_at).getTime() - now : 0;
    const waitingExpired = !!ticket && ticket.phase === "waiting" && msLeft <= 0;

    // 連上後的即時延遲（給拓撲圖）。/ Live RTT once the tunnel exists (for the diagram).
    // 重新加入不畫延遲，也就不開這條 websocket（通道頁自己有即時狀態）。/ A rejoin draws no RTT, so no websocket for it.
    const { status } = useTunnelConnectionWebSocket(!rejoinTunnelId && ticket?.tunnel_id ? String(ticket.tunnel_id) : null);
    const rttMs: number | null = typeof status?.rtt_ms === "number" ? status.rtt_ms : null;

    return {
        form: { name, setName, keyList, setKeyList, myKeyCount, creating, running, nameError, error },
        ticket,
        expired: expired || waitingExpired,
        msLeft: Math.max(0, msLeft),
        rttMs,
        actions: { create, cancel, reset, runNow },
    };
}

export type DeviceJoin = ReturnType<typeof useDeviceJoin>;
