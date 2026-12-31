"use client";

/**
 * 通道頁面的資料：跟列表同一支 `GET /api/reverse/server/dashboard`（列表項目才有健康、在用、分享對象、裝置上的安裝
 * 摘要），挑出這一條；在線 / 延遲 / 健康 / 在用人數跟列表一樣由通知即時更新，其他變動靜默重抓。看不到（刪了、取消分享、
 * id 不對）= `missing`。
 * The tunnel page's data: the list's own `GET /api/reverse/server/dashboard` (only list items carry health, presence,
 * sharees and the install summary), picking this tunnel; online / latency / health / presence follow the notifications
 * live like the list, other changes refetch quietly. Not visible (deleted, unshared, wrong id) = `missing`.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useOnlinePorts } from "@/hooks/useOnlinePorts";
import { useReads } from "@/hooks/useReads";
import type { Ports } from "@/lib/onlinePorts";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import type { Tunnel } from "@/types/tunnel";

export type TunnelPageState = "loading" | "ok" | "missing" | "error";

/** 這些通知一來就靜默重抓（只要跟這條有關，或沒說是哪條）。/ These refetch quietly when about this tunnel (or none named). */
const RELOAD_ON = [
    NOTIFICATION_ACTIONS.TUNNEL_IP_CHANGED,
    NOTIFICATION_ACTIONS.TUNNEL_LEFT,
    NOTIFICATION_ACTIONS.DEVICE_WARNING,
    NOTIFICATION_ACTIONS.DEVICE_FACTS_UPDATED,
    NOTIFICATION_ACTIONS.TUNNEL_SHARED,
    NOTIFICATION_ACTIONS.TUNNEL_UNSHARED,
    NOTIFICATION_ACTIONS.TUNNEL_PERMISSION_UPDATED,
    NOTIFICATION_ACTIONS.ACCESS_REQUEST_CREATED,
    NOTIFICATION_ACTIONS.ACCESS_REQUEST_DECIDED,
    NOTIFICATION_ACTIONS.ACCESS_REQUEST_UPDATED,
    NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED,
    NOTIFICATION_ACTIONS.UPDATED_TUNNELS,
    NOTIFICATION_ACTIONS.HOST_KEY_CHANGED,
    NOTIFICATION_ACTIONS.DEVICE_CLAIM_ATTEMPT,
    NOTIFICATION_ACTIONS.DEVICE_INSTALL_UPDATED,
] as const;

type Fetched = { kind: "ok"; tunnel: Tunnel; ports: Ports; latency: number | null } | { kind: "missing" } | { kind: "error" };

/** 讀列表、挑出這一條（不碰 React 狀態）。/ Read the list and pick this tunnel (no React state). */
async function fetchTunnel(id: number): Promise<Fetched> {
    try {
        const res = await apiFetch("/api/reverse/server/dashboard");
        const data = await readJson<{ tunnels?: Tunnel[]; ports?: Record<string, boolean>; latency?: Record<string, number> }>(res);
        if (!res.ok || !data) return { kind: "error" };
        const found = (data.tunnels ?? []).find((t) => t.id === id);
        if (!found) return { kind: "missing" };
        const rtt = data.latency?.[String(found.reverse_port)];
        return { kind: "ok", tunnel: found, ports: data.ports ?? {}, latency: typeof rtt === "number" ? rtt : null };
    } catch {
        return { kind: "error" };
    }
}

export function useTunnelPage(id: number | null) {
    const [tunnel, setTunnel] = useState<Tunnel | null>(null);
    const [state, setState] = useState<TunnelPageState>("loading");
    // 讀到的是哪條：換了 id 就先當作載入中，不必在 effect 裡清空。/ Which id was loaded: another id reads as loading.
    const [loadedId, setLoadedId] = useState<number | null>(null);
    const { ports, asking } = useOnlinePorts();
    const [latency, setLatency] = useState<number | null>(null);
    const portRef = useRef<number | null>(null);

    const { read, changed, reset } = useReads();
    // 畫面上的那一份說的是什麼。/ What the answer on screen said.
    const onScreen = useRef<Fetched["kind"]>("error");
    const fetchPage = useCallback(
        async (quiet: boolean): Promise<Fetched["kind"]> => {
            if (!id) return "missing";
            const online = asking();
            let kind: Fetched["kind"] = "error";
            const outcome = await read(
                async () => {
                    const r = await fetchTunnel(id);
                    kind = r.kind;
                    return r.kind === "error" ? null : r;
                },
                (r) => {
                    onScreen.current = r.kind;
                    setLoadedId(id);
                    if (r.kind === "missing") {
                        setTunnel(null);
                        setState("missing");
                        return;
                    }
                    portRef.current = r.tunnel.reverse_port;
                    setTunnel(r.tunnel);
                    online(r.ports);
                    setLatency(r.latency);
                    setState("ok");
                },
                { quiet, failed: () => setState((s) => (s === "ok" ? s : "error")) },
            );
            // 有更新的答案在畫面上：這一次說的不算了。/ A newer answer is on screen: what this one says no longer counts.
            return outcome === "overtaken" ? onScreen.current : kind;
        },
        [id, read, asking],
    );
    /** 重讀，並說讀到了什麼（`error` 時畫面照舊）。/ Read again and say what came back (on `error` the page stays as it was). */
    const load = useCallback(() => fetchPage(true), [fetchPage]);

    useEffect(() => {
        if (!id) return;
        void fetchPage(false);
        // 換了一條通道：還在路上的是另一條的。/ Another tunnel: what is on its way is the other one's.
        return reset;
    }, [id, fetchPage, reset]);

    // 連續的通知合併成一次重抓。/ Bursts coalesce into one refetch.
    const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
    const reloadSoon = useCallback(() => {
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(() => {
            timer.current = null;
            void load();
        }, 600);
    }, [load]);
    useEffect(() => () => {
        if (timer.current) clearTimeout(timer.current);
    }, [reloadSoon]);

    const handlers: Record<string, (msg: Record<string, unknown>) => void> = {
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => void load(),
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: (msg) => {
            if (String(msg.port) === String(portRef.current)) reloadSoon();
        },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_LATENCY]: (msg) => {
            const map = msg.latency as Record<string, number> | undefined;
            const rtt = map && portRef.current !== null ? map[String(portRef.current)] : undefined;
            if (typeof rtt === "number") changed(() => setLatency(rtt));
        },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_HEALTH]: (msg) => {
            const health = msg.health;
            if (msg.tunnel_id === id && (health === "online" || health === "degraded" || health === "offline")) changed(() => setTunnel((t) => (t ? { ...t, health } : t)));
        },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_PRESENCE]: (msg) => {
            if (msg.tunnel_id !== id || typeof msg.count !== "number") return;
            const count = msg.count;
            changed(() => setTunnel((t) => (t ? { ...t, presence: { count, sessions: t.presence?.sessions ?? null } } : t)));
            reloadSoon();
        },
    };
    for (const action of RELOAD_ON) {
        handlers[action] = (msg) => {
            if (msg.tunnel_id === undefined || msg.tunnel_id === id) reloadSoon();
        };
    }
    useNotificationHandlers(handlers);

    const online = tunnel !== null && ports[String(tunnel.reverse_port)] === true;
    const current = loadedId === id;
    return { tunnel: current ? tunnel : null, state: current ? state : !id ? "missing" : state === "error" ? "error" : "loading", online, latency, reload: load };
}
