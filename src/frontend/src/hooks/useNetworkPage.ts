"use client";

/**
 * 網路拓撲頁（#20）：Telepy → 裝置 → 區網主機。資料來自 `GET /api/reverse/lan/topology`，掃描進度走通知
 * （`LAN-SCAN-*`，斷線時每 3 秒輪詢補上），主機表變動（`UPDATED-LAN-HOSTS`）就重抓。
 * Network topology page: Telepy → devices → LAN hosts, live scan progress and host edits.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";
import type { ConnectTarget } from "@/lib/forwardRecipes";
import type { TunnelConfigData } from "@/hooks/useCheatsheetPage";
import { hasSsh, scanRunning } from "@/lib/lanConnect";
import { hostKind, hostMatches, queryTerms, type HostKind } from "@/lib/lanHosts";
import { changeCounts, isOwn } from "@/lib/lanChanges";
import type { LanHost, LanScan, LanSchedule, TopologyTunnel } from "@/types/lan";
import { configPath } from "@/lib/configPath";
import { useOrderedList, type ListRead } from "@/hooks/useOrderedList";
import { changeById, patchById, removeById, upsertById } from "@/lib/listItems";

/** 喚醒的錯誤碼 → 翻譯；其餘用後端的說明。/ Wake error codes → messages. */
const WAKE_ERRORS: Record<string, TranslationKey> = {
    lan_wake_mac: "network.wake.errMac",
    no_account: "network.noDeviceUser",
    device_offline: "network.deviceOffline",
    username: "network.accountGone",
};

/** 「這台跑什麼系統」的錯誤碼。/ The OS check's error codes. */
const OS_ERRORS: Record<string, TranslationKey> = {
    lan_check_address: "network.os.blockAddress",
    lan_scan_forbidden: "network.os.blockPermission",
    lan_scan_disabled: "network.scanError.disabled",
    device_offline: "network.deviceOffline",
    lan_os_running: "network.os.errRunning",
    lan_os_failed: "network.os.errFailed",
    username: "network.accountGone",
};

/** 掃描錯誤碼 → 翻譯；其餘（subnet / ports）附上後端的說明。/ Scan error codes → messages. */
const SCAN_ERRORS: Record<string, TranslationKey> = {
    lan_scan_disabled: "network.scanError.disabled",
    lan_scan_forbidden: "network.scanError.forbidden",
    lan_scan_running: "network.scanError.running",
    device_offline: "network.scanError.offline",
    // 帳號一定是從清單選的；還是被拒 = 期間被拿掉了。/ The account comes from the list; refused = removed meanwhile.
    username: "network.accountGone",
};

/** 檢查 / 喚醒 / 辨識系統經哪個裝置帳號（面板選的那個）。/ The device account a check / wake / OS check goes through. */
function accountBody(username: string | null | undefined): string {
    return JSON.stringify(username ? { username } : {});
}

export interface ScanOptions {
    username?: string | null;
    subnets?: string[];
    ports?: number[];
    /** 網頁 port 送一個 GET / 認出機器（預設開）。/ One GET / per web port to recognise the machine (default on). */
    identify?: boolean;
}

export interface HostInput {
    address?: string;
    label?: string | null;
    username?: string | null;
    ssh_port?: number | null;
    notes?: string | null;
    labels?: string[];
}

/** 喚醒的結果：送出去了（用什麼、送到哪）或一句錯誤。/ Waking: sent (with what, where to) or an error sentence. */
export type WakeResult = { ok: true; tool: string; broadcast: string | null } | { ok: false; error: string };

/** 欄位錯誤（DRF 形狀 `{field: [msg]}`）或整體錯誤。/ Field errors or a general message. */
export type FormErrors = Record<string, string> & { _?: string };

function fieldErrors(data: unknown, fallback: string): FormErrors {
    const out: FormErrors = {};
    if (data && typeof data === "object") {
        for (const [k, v] of Object.entries(data as Record<string, unknown>)) {
            if (Array.isArray(v) && typeof v[0] === "string") out[k] = v[0];
            else if (k === "detail" || k === "error") out._ = String(v);
        }
    }
    if (Object.keys(out).length === 0) out._ = fallback;
    return out;
}

function sanitizeAlias(value: string): string {
    const v = value.trim().replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
    return v || "telepy-endpoint";
}

/** 寫入的答案：換掉一台裝置的掃描狀態。/ A write's answer: one device's scan state. */
function withScan(tunnelId: number, scan: LanScan) {
    return (prev: TopologyTunnel[]) => changeById(prev, tunnelId, (x) => ({ ...x, scan }));
}

/** 寫入的答案：改一台裝置底下的主機。/ A write's answer: a change to the hosts under one device. */
function inHosts(tunnelId: number, f: (hosts: LanHost[]) => LanHost[]) {
    return (prev: TopologyTunnel[]) => changeById(prev, tunnelId, (x) => ({ ...x, hosts: f(x.hosts) }));
}

export function useNetworkPage() {
    const { t } = useI18n();
    const { showError, showSuccess } = useToast();
    const { user } = useAuth();
    const me = user?.username ?? null;
    const searchParams = useSearchParams();
    const focusTunnel = searchParams.get("tunnel");

    // 即時上下線（通知帶 port → status）。/ Live online state keyed by reverse port.
    const [ports, setPorts] = useState<Record<string, boolean>>({});
    const [query, setQuery] = useState("");
    // 已經提示過完成的掃描（通知與輪詢都可能先看到）。/ Scans whose completion was already announced.
    const announced = useRef<Set<string>>(new Set());
    const firstLoad = useRef(true);

    const readTopology = async (): Promise<ListRead<TopologyTunnel[]>> => {
        const res = await apiFetch("/api/reverse/lan/topology");
        if (!res.ok) return { ok: false };
        const data = await readJson<{ tunnels?: TopologyTunnel[] }>(res);
        // 200 但內容壞了：讀不到，不是「沒有裝置」。/ A 200 with a broken body is a failure, not "no devices".
        if (!data || !Array.isArray(data.tunnels)) return { ok: false };
        const list = data.tunnels;
        // 第一次載入時已經結束的掃描不再提示。/ Scans already finished at the first load are not announced.
        if (firstLoad.current) {
            firstLoad.current = false;
            for (const tn of list) if (tn.scan && !scanRunning(tn.scan)) announced.current.add(tn.scan.scan_id);
        }
        return { ok: true, list };
    };
    // 拓撲（含每台的區網主機）照伺服器答案的順序（`useOrderedList`，#734）：主機的新增 / 修改 / 注意 / 刪除、開始掃描、
    // 存排程都是寫入，答案是「怎麼改那一台 / 那一筆」，跟讀取一起排順序——晚到的 PATCH 回答曾把較新的清單換回舊的，新增
    // 也曾在自己的通知先被讀到時多出一列（加上照 id 去重），開始掃描前送出的讀取晚到也曾把掃描狀態洗掉。掃描進度的輪詢與
    // 通知仍直接改畫面（`setLocal`）。
    // The topology (with each device's LAN hosts) follows the order of the server's answers (`useOrderedList`, #734):
    // adding / editing / watching / deleting a host, starting a scan and saving a schedule are writes whose answer is a
    // change to that device / item, ordered with the reads — a late PATCH answer once replaced a newer list, an add
    // showed twice when its own notification was read first (adds de-duplicate by id), and a read sent before a scan
    // started could wipe its state arriving late. Scan progress from polling and notifications still changes the screen
    // directly (`setLocal`).
    const topology = useOrderedList<TopologyTunnel[]>({
        initial: [],
        read: readTopology,
        // 讀不到、而且之後沒有更新的答案時才說。/ Said only while nothing newer was applied.
        onReadError: () => showError(t("network.loadFailed")),
    });
    const tunnels = topology.data;
    const loading = !topology.loaded;
    const { setLocal: setTunnels, write } = topology;
    // 回傳有沒有拿到（重新整理鈕的勾勾）。/ Answers whether it arrived (the Refresh button's check).
    const fetchTopology = topology.load;

    const announce = useCallback(
        (tn: TopologyTunnel, scan: LanScan) => {
            const name = tn.name;
            if (announced.current.has(scan.scan_id)) return;
            announced.current.add(scan.scan_id);
            // 定時重掃不吵（新機器 / 注意的主機另有提醒）。/ Scheduled rescans stay quiet (new / watched hosts have their own alerts).
            if (scan.trigger === "schedule") return;
            if (scan.trigger === "check") {
                const h = tn.hosts.find((x) => x.id === scan.host_id);
                const host = h ? h.label || h.hostname || h.address : "?";
                if (scan.phase === "failed") showError(t("network.checkFailed", { host, error: scan.error ?? "" }));
                else if (scan.hosts_found > 0) showSuccess(t("network.checkAnswered", { host }));
                else showError(t("network.checkNoAnswer", { host }));
                return;
            }
            if (scan.phase === "failed") showError(t("network.scanFailed", { name, error: scan.error ?? "" }));
            else {
                // 跟前一次比有變化就一起說。/ Mention what changed since the previous scan.
                const c = changeCounts(scan.changes);
                const done = t("network.scanDone", { name, count: scan.hosts_found });
                showSuccess(c && c.total > 0 ? `${done} ${t("network.scanDoneChanges", { new: c.new, gone: c.gone, changed: c.changed })}` : done);
            }
        },
        [showError, showSuccess, t]
    );

    const patchScan = useCallback((tunnelId: number, patch: Partial<LanScan>) => {
        setTunnels((prev) => prev.map((tn) => (tn.id === tunnelId && tn.scan ? { ...tn, scan: { ...tn.scan, ...patch } } : tn)));
    }, [setTunnels]);

    const refetchSoon = useRef<ReturnType<typeof setTimeout> | null>(null);
    const scheduleRefetch = useCallback(() => {
        if (refetchSoon.current) clearTimeout(refetchSoon.current);
        refetchSoon.current = setTimeout(() => void fetchTopology(), 300);
    }, [fetchTopology]);
    useEffect(() => () => { if (refetchSoon.current) clearTimeout(refetchSoon.current); }, []);

    const handlers = useMemo(
        () => ({
            [NOTIFICATION_ACTIONS.LAN_SCAN_PROGRESS]: (msg: NotificationPayload) => {
                if (typeof msg.tunnel_id !== "number") return;
                patchScan(msg.tunnel_id, { phase: msg.phase, probed: msg.probed, total: msg.total, hosts_found: msg.hosts_found });
            },
            [NOTIFICATION_ACTIONS.LAN_SCAN_DONE]: () => scheduleRefetch(),
            [NOTIFICATION_ACTIONS.UPDATED_LAN_HOSTS]: () => scheduleRefetch(),
            [NOTIFICATION_ACTIONS.LAN_NEW_HOSTS]: () => scheduleRefetch(),
            [NOTIFICATION_ACTIONS.LAN_HOST_WATCH]: () => scheduleRefetch(),
            [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: (msg: NotificationPayload) => {
                if (msg.port !== undefined) setPorts((prev) => ({ ...prev, [String(msg.port)]: msg.status === "connected" }));
            },
            [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA]: (msg: NotificationPayload) => {
                if (!Array.isArray(msg.data)) return;
                const map: Record<string, boolean> = {};
                for (const p of msg.data) map[String(p)] = true;
                setPorts(map);
            },
        }),
        [patchScan, scheduleRefetch]
    );
    useNotificationHandlers(handlers);

    // 掃描中：每 3 秒輪詢狀態（通知漏掉或 socket 斷線時也會前進）。/ Poll running scans every 3 s.
    const runningIds = tunnels.filter((tn) => scanRunning(tn.scan)).map((tn) => tn.id).join(",");
    useEffect(() => {
        if (!runningIds) return;
        const ids = runningIds.split(",").map(Number);
        const timer = setInterval(async () => {
            for (const id of ids) {
                try {
                    const res = await apiFetch(`/api/reverse/server/${id}/lan/scan`);
                    if (!res.ok) continue;
                    // 回傳的就是掃描狀態（沒有時是 null）。/ The body is the scan status itself, or null.
                    const scan = await readJson<LanScan | null>(res);
                    if (!scan) continue;
                    patchScan(id, scan);
                    if (!scanRunning(scan)) scheduleRefetch();
                } catch { /* 下一輪再試 / retry next tick */ }
            }
        }, 3000);
        return () => clearInterval(timer);
    }, [runningIds, patchScan, scheduleRefetch]);

    // 自己發起的掃描結束 → 提示一次。/ Announce each of my finished scans once.
    useEffect(() => {
        for (const tn of tunnels) if (tn.scan && !scanRunning(tn.scan) && tn.scan.started_by === me) announce(tn, tn.scan);
    }, [tunnels, announce, me]);

    const isOnline = useCallback(
        (tn: TopologyTunnel) => {
            const live = ports[String(tn.reverse_port)];
            return live !== undefined ? live : tn.online === true;
        },
        [ports]
    );

    const startScan = useCallback(
        (tn: TopologyTunnel, opts: ScanOptions): Promise<string | null> =>
            write<string | null>(async () => {
                try {
                    const res = await apiFetch(`/api/reverse/server/${tn.id}/lan/scan`, {
                        method: "POST",
                        body: JSON.stringify({
                            ...(opts.username ? { username: opts.username } : {}),
                            ...(opts.subnets && opts.subnets.length ? { subnets: opts.subnets } : {}),
                            ...(opts.ports && opts.ports.length ? { ports: opts.ports } : {}),
                            identify: opts.identify ?? true,
                        }),
                    });
                    // 202 的內容是剛開始的掃描狀態；錯誤是 {error, code}（409 另附正在跑的 scan）。
                    // 202 carries the new scan status; errors are {error, code} (409 adds the running scan).
                    const data = await readJson<LanScan & { error?: string; code?: string; scan?: LanScan }>(res);
                    if (res.ok && data?.scan_id) return { ok: true, change: withScan(tn.id, data), value: null };
                    const key = data?.code ? SCAN_ERRORS[data.code] : undefined;
                    const error = key ? t(key) : t("network.scanError.invalid", { detail: data?.error ?? t("api.unexpectedError") });
                    // 已經有一次在跑：答案是那一次的狀態。/ One is already running: the answer is its state.
                    if (data?.code === "lan_scan_running" && data.scan) return { ok: true, change: withScan(tn.id, data.scan), value: error };
                    return { ok: false, value: error };
                } catch {
                    return { ok: false, value: t("api.unexpectedError") };
                }
            }),
        [t, write]
    );

    /** 錯誤回應 → 一句話（跟開始掃描同一套錯誤碼）。/ An error response as one sentence (the scan's codes). */
    const scanErrorText = useCallback(
        (data: { error?: string; code?: string } | null) => {
            const key = data?.code ? SCAN_ERRORS[data.code] : undefined;
            if (key) return t(key);
            if (data?.code === "lan_check_address") return t("network.checkAddress");
            return t("network.scanError.invalid", { detail: data?.error ?? t("api.unexpectedError") });
        },
        [t]
    );

    /** 存（或停掉）定時重掃；`every` 0 = 停掉。回錯誤訊息或 null。/ Save (or stop) the schedule; `every` 0 stops it. */
    const saveSchedule = useCallback(
        (tn: TopologyTunnel, opts: ScanOptions & { every: number }): Promise<string | null> =>
            write<string | null>(async () => {
                try {
                    const path = `/api/reverse/server/${tn.id}/lan/schedule`;
                    const res = opts.every === 0
                        ? await apiFetch(path, { method: "DELETE" })
                        : await apiFetch(path, {
                            method: "PUT",
                            body: JSON.stringify({
                                every_secs: opts.every,
                                ...(opts.username ? { username: opts.username } : {}),
                                ...(opts.subnets && opts.subnets.length ? { subnets: opts.subnets } : {}),
                                ...(opts.ports && opts.ports.length ? { ports: opts.ports } : {}),
                                identify: opts.identify ?? true,
                            }),
                        });
                    if (res.ok) {
                        const schedule = opts.every === 0 ? null : await readJson<LanSchedule>(res);
                        return { ok: true, change: (prev) => changeById(prev, tn.id, (x) => ({ ...x, schedule })), value: null };
                    }
                    return { ok: false, value: scanErrorText(await readJson<{ error?: string; code?: string }>(res)) };
                } catch {
                    return { ok: false, value: t("api.unexpectedError") };
                }
            }),
        [scanErrorText, t, write]
    );

    /** 現在檢查這台（它的 port，不掃整個網段）。/ Check this host now (its ports, no network sweep). */
    const checkHost = useCallback(
        (h: LanHost, username?: string | null): Promise<string | null> =>
            write<string | null>(async () => {
                try {
                    const res = await apiFetch(`/api/reverse/server/${h.tunnel_id}/lan/hosts/${h.id}/check`, { method: "POST", body: accountBody(username) });
                    const data = await readJson<LanScan & { error?: string; code?: string; scan?: LanScan }>(res);
                    if (res.ok && data?.scan_id) return { ok: true, change: withScan(h.tunnel_id, data), value: null };
                    if (data?.code === "lan_scan_running" && data.scan) return { ok: true, change: withScan(h.tunnel_id, data.scan), value: scanErrorText(data) };
                    return { ok: false, value: scanErrorText(data) };
                } catch {
                    return { ok: false, value: t("api.unexpectedError") };
                }
            }),
        [scanErrorText, t, write]
    );

    /** 送 Wake-on-LAN 封包（裝置上跑）。/ Send a Wake-on-LAN packet (run on the device). */
    const wakeHost = useCallback(
        async (h: LanHost, username?: string | null): Promise<WakeResult> => {
            try {
                const res = await apiFetch(`/api/reverse/server/${h.tunnel_id}/lan/hosts/${h.id}/wake`, { method: "POST", body: accountBody(username) });
                const data = await readJson<{ tool?: string; broadcast?: string | null; error?: string; code?: string }>(res);
                if (res.ok && data?.tool) return { ok: true, tool: data.tool, broadcast: data.broadcast ?? null };
                const key = data?.code ? WAKE_ERRORS[data.code] : undefined;
                return { ok: false, error: key ? t(key) : (data?.error ?? t("api.unexpectedError")) };
            } catch {
                return { ok: false, error: t("api.unexpectedError") };
            }
        },
        [t]
    );

    /** 問這台跑什麼系統（對這一台，使用者按了才做）。/ Ask which OS this host runs (this host, on request). */
    const identifyOs = useCallback(
        async (h: LanHost, username?: string | null): Promise<{ ok: true } | { ok: false; error: string }> => {
            try {
                const res = await apiFetch(`/api/reverse/server/${h.tunnel_id}/lan/hosts/${h.id}/os`, { method: "POST", body: accountBody(username) });
                const data = await readJson<{ os_check?: unknown; error?: string; code?: string }>(res);
                if (res.ok && data?.os_check) {
                    await fetchTopology();
                    return { ok: true };
                }
                const key = data?.code ? OS_ERRORS[data.code] : undefined;
                const said = data?.error ?? t("api.unexpectedError");
                return { ok: false, error: key ? (data?.code === "lan_os_failed" ? `${t(key)} (${said})` : t(key)) : said };
            } catch {
                return { ok: false, error: t("api.unexpectedError") };
            }
        },
        [t, fetchTopology]
    );

    /** 注意 / 不再注意這台。/ Watch or stop watching a host. */
    const setWatch = useCallback(
        (h: LanHost, on: boolean): Promise<boolean> =>
            write<boolean>(async () => {
                try {
                    const res = await apiFetch(`/api/reverse/server/${h.tunnel_id}/lan/hosts/${h.id}/watch`, { method: on ? "PUT" : "DELETE" });
                    if (!res.ok) {
                        showError(t("network.watch.failed"));
                        return { ok: false, value: false };
                    }
                    return { ok: true, change: inHosts(h.tunnel_id, (hosts) => patchById(hosts, h.id, { watched: on })), value: true };
                } catch {
                    showError(t("network.watch.failed"));
                    return { ok: false, value: false };
                }
            }),
        [showError, t, write]
    );

    const addHost = useCallback(
        (tn: TopologyTunnel, input: HostInput): Promise<FormErrors | null> =>
            write<FormErrors | null>(async () => {
                try {
                    const res = await apiFetch(`/api/reverse/server/${tn.id}/lan/hosts`, { method: "POST", body: JSON.stringify(input) });
                    const data = await readJson<LanHost>(res);
                    // 照 id 加上：自己的通知可能已經把它讀進來了。/ Added by id: its own notification may have read it in already.
                    if (res.ok && data) return { ok: true, change: inHosts(tn.id, (hosts) => upsertById(hosts, data)), value: null };
                    return { ok: false, value: fieldErrors(data, t("api.unexpectedError")) };
                } catch {
                    return { ok: false, value: { _: t("api.unexpectedError") } };
                }
            }),
        [t, write]
    );

    const updateHost = useCallback(
        (h: LanHost, input: HostInput): Promise<FormErrors | null> =>
            write<FormErrors | null>(async () => {
                try {
                    const res = await apiFetch(`/api/reverse/server/${h.tunnel_id}/lan/hosts/${h.id}`, { method: "PATCH", body: JSON.stringify(input) });
                    const data = await readJson<LanHost>(res);
                    if (res.ok && data) return { ok: true, change: inHosts(h.tunnel_id, (hosts) => patchById(hosts, h.id, data)), value: null };
                    return { ok: false, value: fieldErrors(data, t("api.unexpectedError")) };
                } catch {
                    return { ok: false, value: { _: t("api.unexpectedError") } };
                }
            }),
        [t, write]
    );

    const deleteHost = useCallback(
        (h: LanHost): Promise<boolean> =>
            write<boolean>(async () => {
                try {
                    const res = await apiFetch(`/api/reverse/server/${h.tunnel_id}/lan/hosts/${h.id}`, { method: "DELETE" });
                    if (!res.ok && res.status !== 404) {
                        showError(t("network.deleteFailed"));
                        return { ok: false, value: false };
                    }
                    showSuccess(t("network.hostDeleted", { name: h.label || h.address }));
                    return { ok: true, change: inHosts(h.tunnel_id, (hosts) => removeById(hosts, h.id)), value: true };
                } catch {
                    showError(t("network.deleteFailed"));
                    return { ok: false, value: false };
                }
            }),
        [showError, showSuccess, t, write]
    );

    /**
     * 連線用的裝置別名 / 伺服器位址（跟指令速查頁一樣：多個帳號時取單一帳號的 config，別名才是隧道名稱）。
     * The device alias and server address, resolved like the command sheet does.
     */
    const loadConnectTarget = useCallback(async (tn: TopologyTunnel, deviceUser: string | null): Promise<ConnectTarget> => {
        const fallback: ConnectTarget = {
            tunnel: tn.name,
            alias: sanitizeAlias(tn.name),
            username: deviceUser ?? "USER",
            serverHost: typeof window !== "undefined" ? window.location.hostname : "telepy",
            serverPort: "",
            reversePort: tn.reverse_port,
            mode: "direct",
        };
        try {
            const res = await apiFetch(configPath(tn.id));
            if (!res.ok) return fallback;
            let data = (await res.json()) as TunnelConfigData;
            const users = data.usernames ?? [];
            const pick = users.find((u) => u.username === deviceUser) ?? users[0];
            if (users.length > 1 && pick) {
                const one = await apiFetch(configPath(tn.id, { username_id: pick.id }));
                if (one.ok) data = (await one.json()) as TunnelConfigData;
            }
            const host = data.hosts?.[0];
            return {
                ...fallback,
                alias: host?.alias ?? fallback.alias,
                username: deviceUser ?? host?.username ?? fallback.username,
                serverHost: data.server?.host || fallback.serverHost,
                serverPort: data.server?.port ?? "",
            };
        } catch {
            return fallback;
        }
    }, []);

    const q = query.trim().toLowerCase();
    const visible = useMemo(() => {
        if (!q) return tunnels;
        const terms = queryTerms(q);
        const kindLabel = (k: HostKind) => t(`network.kind.${k}` as TranslationKey);
        return tunnels
            .map((tn) => {
                // 裝置名稱或它自己的位址（內網網卡、外網 IP、hostname）符合 = 整台連主機一起顯示。
                // A match on the device's name or its own addresses keeps the device with every host.
                const ep = tn.endpoint;
                const own = [tn.name, ep?.hostname, ep?.public_ip, ep?.ip, ...(ep?.lan ?? []).map((a) => a.ip)];
                if (own.some((v) => v && v.toLowerCase().includes(q))) return tn;
                // 主機：每個詞都要符合（名稱、IP、MAC、廠商、種類、port、所在裝置）。/ Hosts: every word must match (name, IP, MAC, vendor, kind, port, device).
                const hosts = tn.hosts.filter((h) => hostMatches({ host: h, device: tn, kind: hostKind(h) }, terms, kindLabel));
                return hosts.length ? { ...tn, hosts } : null;
            })
            .filter((x): x is TopologyTunnel => x !== null);
    }, [tunnels, q, t]);

    const stats = useMemo(() => {
        // 裝置自己在聽的服務不算一台區網主機。/ The device's own services aren't a LAN host.
        const hosts = tunnels.flatMap((tn) => tn.hosts).filter((h) => !isOwn(h));
        return {
            devices: tunnels.length,
            online: tunnels.filter(isOnline).length,
            hosts: hosts.length,
            ssh: hosts.filter(hasSsh).length,
        };
    }, [tunnels, isOnline]);

    return {
        state: { tunnels: visible, allTunnels: tunnels, loading, query, stats, focusTunnel },
        actions: { setQuery, refresh: fetchTopology, isOnline, startScan, saveSchedule, checkHost, setWatch, wakeHost, identifyOs, addHost, updateHost, deleteHost, loadConnectTarget },
    };
}
