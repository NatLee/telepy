"use client";

/**
 * 終端機頁沒帶 `serverId` 時的選擇器資料：裝置、可用帳號、區網主機與上線狀態都來自 `GET /api/reverse/lan/topology`
 * （和遠端桌面頁同一份）；選定的裝置 / 主機記在網址（`?tunnel=<id>&lanHost=<id>`），上次開的裝置記在
 * localStorage（`telepy.terminalPick`），沒帶參數時從那台開始。按「開啟終端機」= 導到帶 `serverId` 的終端機頁。
 * Data for the terminal page's picker (shown without `serverId`): devices, allowed accounts, LAN hosts and online
 * state from the topology endpoint (the same one the desktop page uses); the selection lives in the URL
 * (`?tunnel=&lanHost=`), the last device in localStorage. "Open terminal" navigates to the terminal page with `serverId`.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useOnlinePorts } from "@/hooks/useOnlinePorts";
import { useReads } from "@/hooks/useReads";
import { portsOf, withOnline } from "@/lib/onlinePorts";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/lib/notificationActions";
import { pickedTerminalUrl } from "@/lib/tunnelUrls";
import { isValidLogin } from "@/lib/lanConnect";
import { lanAuthFromValue, lanAuthParam, TELEPY_AUTH, type LanAuth } from "@/lib/lanAuth";
import type { LanHost, TopologyTunnel } from "@/types/lan";

const PICK_KEY = "telepy.terminalPick";

function readPick(): number | null {
    try {
        const v = Number(localStorage.getItem(PICK_KEY));
        return Number.isInteger(v) && v > 0 ? v : null;
    } catch {
        return null;
    }
}

export function useTerminalConnect() {
    const router = useRouter();
    const pathname = usePathname();
    const searchParams = useSearchParams();
    const tunnelParam = searchParams.get("tunnel");
    const hostParam = searchParams.get("lanHost");
    const authParam = searchParams.get("lanAuth");

    const [list, setList] = useState<TopologyTunnel[]>([]);
    const [failed, setFailed] = useState(false);
    // 清單上的 `online` 一直是現在的。/ The list's `online` is always the current one.
    const { ports, asking } = useOnlinePorts();
    const tunnels = useMemo(() => withOnline(list, ports), [list, ports]);
    const [latency, setLatency] = useState<Record<string, number>>({});
    const [chosenAccount, setAccount] = useState("");
    const [typedLogin, setTypedLogin] = useState({ of: "", login: "" });
    // 區網那一跳怎麼登入（網址帶的只用來起頭；換主機就回預設）。/ How the LAN hop logs in (the URL seeds it; a new host resets it).
    const [auth, setAuth] = useState<LanAuth>(() => lanAuthFromValue(authParam));

    const { waiting: loading, read } = useReads(true);
    // 背景的重讀讀不到就什麼都不動：選好的主機、打到一半的登入名都留著。/ A re-read in the background that fails changes nothing: the chosen host and the login being typed stay.
    const load = useCallback(async (quiet: boolean) => {
        const online = asking();
        await read(
            async () => {
                const res = await apiFetch("/api/reverse/lan/topology");
                const data = res.ok ? await readJson<{ tunnels?: TopologyTunnel[] }>(res) : null;
                return Array.isArray(data?.tunnels) ? data.tunnels : null;
            },
            (tunnels) => {
                setList(tunnels);
                online(portsOf(tunnels));
                setFailed(false);
            },
            { quiet, failed: () => setFailed(true) },
        );
    }, [asking, read]);
    useEffect(() => { void load(false); }, [load]);

    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => { void load(true); },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_LATENCY]: (msg: NotificationPayload) => {
            const map = (msg as { latency?: Record<string, number> }).latency;
            if (map) setLatency(map);
        },
        // 掃描完 / 主機被改了：重讀清單（主機選單才會跟上）。/ A scan or an edit changed the hosts: reload the list.
        [NOTIFICATION_ACTIONS.UPDATED_LAN_HOSTS]: () => { void load(true); },
    });

    const tunnel = useMemo(() => tunnels.find((tn) => String(tn.id) === tunnelParam) ?? null, [tunnels, tunnelParam]);
    const host: LanHost | null = useMemo(() => (tunnel && hostParam ? tunnel.hosts.find((h) => String(h.id) === hostParam) ?? null : null), [tunnel, hostParam]);
    const online = tunnel?.online === true;
    const rtt = tunnel ? latency[String(tunnel.reverse_port)] ?? tunnel.rtt_ms : null;

    const replaceQuery = useCallback((patch: Record<string, string | null>) => {
        const params = new URLSearchParams(searchParams.toString());
        for (const [k, v] of Object.entries(patch)) {
            if (v === null) params.delete(k);
            else params.set(k, v);
        }
        router.replace(`${pathname}?${params.toString()}`, { scroll: false });
    }, [pathname, router, searchParams]);

    // 沒帶 / 帶錯 ?tunnel=：上次開的那台，否則第一台線上、有帳號的裝置。/ Default: the last device, else the first online one with an account.
    useEffect(() => {
        if (loading || tunnels.length === 0 || tunnel) return;
        const remembered = readPick();
        const pick = tunnels.find((tn) => tn.id === remembered)
            ?? tunnels.find((tn) => tn.online && tn.usernames.length > 0)
            ?? tunnels.find((tn) => tn.usernames.length > 0)
            ?? tunnels[0];
        replaceQuery({ tunnel: String(pick.id), lanHost: null });
    }, [loading, tunnels, tunnel, replaceQuery]);

    // 選的帳號這台沒有 → 它的預設帳號；換主機（或主機記錄的登入名變了）→ 主機記錄的登入名。清單重讀後還是同一台：選好的、打到
    // 一半的都不動。/ An account this device does not have → its default one; another host (or another saved login) → the
    // saved login. The same device and host after a re-read: what was chosen and what is being typed stay.
    const defaultAccount = tunnel?.default_username && tunnel.usernames.includes(tunnel.default_username) ? tunnel.default_username : tunnel?.usernames[0] ?? "";
    const account = !tunnel || tunnel.usernames.includes(chosenAccount) ? chosenAccount : defaultAccount;
    // 畫面上的就是選的：原本選的那個後來才出現在這台，也不會自己換過去。/ What is shown is what is chosen: the one chosen before turning up on this device later does not switch it back.
    if (account !== chosenAccount) setAccount(account);
    const savedLogin = host?.username ?? "";
    const loginOf = `${host?.id ?? ""} ${savedLogin}`;
    const login = typedLogin.of === loginOf ? typedLogin.login : savedLogin;
    const setLogin = useCallback((value: string) => setTypedLogin({ of: loginOf, login: value }), [loginOf]);

    const setTunnel = useCallback((id: number) => replaceQuery({ tunnel: String(id), lanHost: null }), [replaceQuery]);
    const setHost = useCallback((id: number | null) => {
        setAuth(TELEPY_AUTH);
        replaceQuery({ lanHost: id === null ? null : String(id) });
    }, [replaceQuery]);

    const cleanLogin = login.trim();
    const loginOk = !host || isValidLogin(cleanLogin);
    const canOpen = !!tunnel && online && !!account && loginOk;
    const href = tunnel ? pickedTerminalUrl(tunnel, { account, lan: host ? { host: host.id, login: cleanLogin, auth: lanAuthParam(auth) } : undefined }) : null;

    const open = useCallback(() => {
        if (!href || !tunnel) return;
        try { localStorage.setItem(PICK_KEY, String(tunnel.id)); } catch { /* 無痕模式 / private mode */ }
        router.push(href);
    }, [href, tunnel, router]);

    return {
        state: { tunnels, loading, failed, tunnel, host, online, rtt, account, login, loginOk, canOpen, href, auth },
        actions: { setTunnel, setHost, setAccount, setLogin, setAuth, open, reload: load },
    };
}
