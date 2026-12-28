"use client";

/**
 * 遠端桌面頁的資料與流程。裝置、可用帳號、區網主機與上線狀態都來自 `GET /api/reverse/lan/topology`；
 * 選定的裝置 / 主機記在網址（`?tunnel=<id>&lanHost=<id>`），隧道選單與網路頁的主機對話框都深連結過來。
 * 連線：`POST …/desktop/start`（帳密只送這一次、連上後就從頁面狀態清掉）→ DesktopViewer 用票證開 WS。
 * 連線中：中繼每秒的串流統計（`stats`）、tunnel 不穩旗標、整張畫面的大小；VNC 連到裝置自己時向
 * `GET …/desktop/screens` 問螢幕配置，選的螢幕記在 localStorage（每個目標一個）。
 * Data and flow for the remote desktop page. Devices, allowed accounts, LAN hosts and online state come from the
 * topology endpoint; the selection lives in the URL. Credentials are sent once and cleared once connected.
 * While connected: the relay's per-second stats, the tunnel's unstable flag, the framebuffer size and, for VNC
 * on the device itself, the detected screen layout; a custom crop area and the chosen screen are remembered per target.
 * RustDesk 模式：預設在瀏覽器裡連（`POST …/rustdesk/start` 發票證 → RustDeskViewer 裡的 RustDesk 核心經 Telepy 的中繼連上
 * 裝置的 Direct IP 埠；密碼只交給核心，不送後端）；另有用 app 的路：從裝置探測埠（`GET …/desktop/probe`）並給出 `ssh -L`
 * 指令（別名來自 `/tunnels/server/config/{id}`，和命令表同一套）。/ RustDesk: in the browser by default (a ticket from
 * `…/rustdesk/start`; the vendored core connects through Telepy's relay and the password stays in the browser), or the
 * native app with a port probe plus the ssh -L command.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/lib/notificationActions";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import {
    CTRL_MODE_VALUES,
    ctrlAsCmd,
    DEFAULT_PORT,
    desktopPorts,
    isMacBrowser,
    isValidPort,
    startFailure,
    type AudioPref,
    type CtrlAsCmdMode,
    type DesktopFailure,
    type DesktopMode,
    type DesktopPhase,
    type DesktopProbe,
    type DesktopQuality,
    type DesktopStart,
} from "@/lib/desktop";
import type { StreamStats } from "@/lib/desktopStats";
import type { RustDeskPeerInfo, RustDeskStart } from "@/lib/rustdesk";
import { parseStoredArea, type DetectedScreen, type Framebuffer, type Viewport } from "@/lib/desktopScreens";
import type { ConnectMode, ConnectTarget } from "@/lib/forwardRecipes";
import type { TunnelConfigData } from "@/hooks/useCheatsheetPage";
import type { LanHost, TopologyTunnel } from "@/types/lan";
import { useSavedLogins } from "@/hooks/useSavedLogins";
import { useDesktopDisplay } from "@/hooks/useDesktopDisplay";
import { followsWindow, pixelRatioFor } from "@/lib/desktopDisplay";
import { useStoredChoice } from "@/hooks/useStoredChoice";
import { useDesktopClipboard } from "@/hooks/useDesktopClipboard";
import { primeAudio } from "@/lib/soundTap";
import { configPath } from "@/lib/configPath";
import { nextTry, originOf, resumeAfter, type Resume } from "@/lib/desktopResume";
import { usePageVisible } from "@/hooks/usePageVisible";

export interface DesktopForm {
    account: string;
    protocol: DesktopMode;
    port: string;
    login: string;
    password: string;
    domain: string;
    /** 用憑證庫的哪一筆（null = 自己輸入）。/ Saved login to use (null = type it in). */
    savedId: number | null;
    /** 連線前把輸入的登入存進憑證庫。/ Save the typed login to the vault before connecting. */
    save: boolean;
    saveLabel: string;
}

export interface ScreensState {
    state: "idle" | "loading" | "done" | "failed" | "changed";
    os: string | null;
    list: DetectedScreen[];
}

export interface ProbeState {
    state: "idle" | "checking" | "ok" | "failed";
    failure: DesktopFailure | null;
    result: DesktopProbe | null;
}

const EMPTY_FORM: DesktopForm = { account: "", protocol: "rdp", port: String(DEFAULT_PORT.rdp), login: "", password: "", domain: "", savedId: null, save: false, saveLabel: "" };
const NO_SCREENS: ScreensState = { state: "idle", os: null, list: [] };
const NO_PROBE: ProbeState = { state: "idle", failure: null, result: null };

/** 每個目標記住選的螢幕。/ The chosen screen, remembered per target. */
function screenStorageKey(tunnelId: number, hostId: number | null): string {
    return `telepy.desktopScreen.${tunnelId}.${hostId ?? "device"}`;
}

/** 每個目標記住框選的區域（JSON）。/ The custom area, remembered per target. */
function areaStorageKey(tunnelId: number, hostId: number | null): string {
    return `telepy.desktopArea.${tunnelId}.${hostId ?? "device"}`;
}

/** 與後端 sanitize_host_alias 相同（config 還沒載入時的別名）。/ Mirrors the backend alias sanitizer. */
function stopPath(sid: string, rustdesk: boolean): string {
    return `/api/reverse/server/${rustdesk ? "rustdesk" : "desktop"}/${sid}/stop`;
}

function sanitizeAlias(value: string): string {
    const v = value.trim().replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
    return v || "telepy-endpoint";
}

export function useDesktopPage() {
    const router = useRouter();
    const pathname = usePathname();
    const searchParams = useSearchParams();
    const tunnelParam = searchParams.get("tunnel");
    const hostParam = searchParams.get("lanHost");
    // 網路頁的服務清單帶來的協定與 port（換主機 / 裝置時清掉）。/ Protocol and port from the network page's services list (cleared on another host / device).
    const protocolParam = searchParams.get("protocol");
    const portParam = searchParams.get("port");
    // 網路頁面板選的裝置帳號（換裝置時清掉）。/ The device account picked in the network page's panel (cleared on another device).
    const accountParam = searchParams.get("account");
    const { t } = useI18n();
    const { showError } = useToast();

    const [tunnels, setTunnels] = useState<TopologyTunnel[]>([]);
    const [loading, setLoading] = useState(true);
    const [ports, setPorts] = useState<Record<string, boolean>>({});
    const [form, setForm] = useState<DesktopForm>(EMPTY_FORM);
    const [phase, setPhase] = useState<DesktopPhase>("idle");
    const [failure, setFailure] = useState<DesktopFailure | null>(null);
    const [session, setSession] = useState<DesktopStart | null>(null);
    const [connectedAt, setConnectedAt] = useState<number | null>(null);
    const [endedNormally, setEndedNormally] = useState(false);
    // 瀏覽器的連線斷了之後自己接回（lib/desktopResume.ts）。手打的密碼連上後就丟了，那種只能請人再輸入。
    // Taking a session up again after the browser lost its connection (lib/desktopResume.ts). A typed password is dropped once
    // connected, so that kind has to be entered again.
    const [resume, setResume] = useState<Resume | null>(null);
    /** 這一次連線是什麼（按下連線時記的；null = 沒有存好的登入）。/ What this connection is, taken when Connect was pressed (null: no saved login). */
    const originRef = useRef<string | null>(null);
    /** 每按一次連線 / 中斷、離開頁面就加一：晚到的回應認得出自己過期了。/ Raised by every connect, disconnect and leave, so a late answer knows it is out of date. */
    const attempt = useRef(0);
    const outdate = useCallback(() => { attempt.current++; }, []);
    const typedPassword = useRef(false);
    const lastHeard = useRef(0);
    const upSince = useRef(0);
    const visible = usePageVisible();

    // 顯示偏好（縮放、解析度、HiDPI；這台瀏覽器）。/ Display preferences (scaling, resolution, HiDPI; this browser).
    const [display, setDisplay] = useDesktopDisplay();
    // 畫質與聲音的預設也在這份帳號偏好裡。/ The quality and sound defaults live in the same account preferences.
    const quality = display.quality;
    const setQuality = useCallback((q: DesktopQuality) => setDisplay({ quality: q }), [setDisplay]);
    const audioPref: AudioPref = display.audio ? "on" : "off";
    const [ctrlMode, setCtrlMode] = useStoredChoice<CtrlAsCmdMode>("telepy.desktopCtrlAsCmd", CTRL_MODE_VALUES, "auto");
    // 聲音：RDP 是每次連線的選項，RustDesk 連線中也能切；預設關（吃頻寬）。/ Sound: per RDP start, live for RustDesk; off by default.
    // 剪貼簿方向：個人設定（跟著帳號走），站台設定是上限。還沒讀到就不帶，後端用存著的值。
    // The clipboard direction is a per-account setting capped by the site; omitted until loaded so the backend uses the saved one.
    const clipboardPref = useDesktopClipboard();
    const clipboardBody = useMemo(() => (clipboardPref.loaded ? { clipboard: clipboardPref.choice } : {}), [clipboardPref.loaded, clipboardPref.choice]);
    const [stats, setStats] = useState<StreamStats | null>(null);
    const [unstable, setUnstable] = useState(false);
    const [framebuffer, setFramebuffer] = useState<Framebuffer | null>(null);
    const [scale, setScale] = useState<number | null>(null);
    const [screens, setScreens] = useState<ScreensState>(NO_SCREENS);
    const [viewportId, setViewportIdState] = useState<string>("");
    // 框選的區域存成 JSON，畫面大小知道了才解析（區域要在畫面裡才算數）。/ The custom area as stored JSON; parsed once the size is known.
    const [areaRaw, setAreaRaw] = useState<string | null>(null);
    const [selecting, setSelecting] = useState(false);
    const [probeState, setProbeState] = useState<ProbeState>(NO_PROBE);
    const [config, setConfig] = useState<TunnelConfigData | null>(null);
    // 網頁內 RustDesk 的 session（和 guacd 的 `session` 互斥）與對方回報的資訊（螢幕清單、目前螢幕）。
    // The in-browser RustDesk session (never alongside a guacd one) and what the peer reported (its displays).
    const [rdSession, setRdSession] = useState<RustDeskStart | null>(null);
    const [rdInfo, setRdInfoState] = useState<RustDeskPeerInfo | null>(null);
    // 最後一次連到的 RustDesk 是什麼平台（session 結束後還記得，給準備清單的「Mac 的聲音」）。/ Remembered after the session ends.
    const [rdPlatform, setRdPlatform] = useState<{ key: string; platform: string } | null>(null);
    const rdSessionRef = useRef<RustDeskStart | null>(null);
    rdSessionRef.current = rdSession;
    // 交給 RustDesk 核心的密碼：手打的，或 start 回應裡解開的存檔；session 結束就清掉。
    // The password for the RustDesk core: typed, or the saved one unsealed in the start response; cleared with the session.
    const [rdPassword, setRdPassword] = useState("");
    // 隧道延遲（monitor 量的）：RustDesk 的統計沒有這一段，從通知補上。/ The monitor's tunnel RTT, merged into RustDesk's stats.
    const [tunnelMs, setTunnelMs] = useState<number | null>(null);
    const tunnelMsRef = useRef<number | null>(null);
    tunnelMsRef.current = tunnelMs;
    const tunnelRef = useRef<TopologyTunnel | null>(null);
    const sessionRef = useRef<DesktopStart | null>(null);
    sessionRef.current = session;
    const connectedRef = useRef(false);
    connectedRef.current = phase === "connected";

    useEffect(() => {
        let cancelled = false;
        (async () => {
            try {
                const res = await apiFetch("/api/reverse/lan/topology");
                const data = res.ok ? await readJson<{ tunnels?: TopologyTunnel[] }>(res) : null;
                if (cancelled) return;
                if (!res.ok) showError(t("desktop.loadFailed"));
                setTunnels(Array.isArray(data?.tunnels) ? data!.tunnels : []);
            } catch {
                if (!cancelled) showError(t("desktop.loadFailed"));
            } finally {
                if (!cancelled) setLoading(false);
            }
        })();
        return () => { cancelled = true; };
    }, [showError, t]);

    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: (msg: NotificationPayload) => {
            if (msg.port !== undefined) setPorts((prev) => ({ ...prev, [String(msg.port)]: msg.status === "connected" }));
        },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA]: (msg: NotificationPayload) => {
            if (!Array.isArray(msg.data)) return;
            const map: Record<string, boolean> = {};
            for (const p of msg.data) map[String(p)] = true;
            setPorts(map);
        },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_LATENCY]: (msg: NotificationPayload) => {
            const latency = (msg as { latency?: Record<string, number> }).latency;
            const port = tunnelRef.current?.reverse_port;
            if (latency && port !== undefined && typeof latency[String(port)] === "number") setTunnelMs(latency[String(port)]);
        },
    });

    const tunnel = useMemo(() => tunnels.find((tn) => String(tn.id) === tunnelParam) ?? null, [tunnels, tunnelParam]);
    tunnelRef.current = tunnel;
    const host: LanHost | null = useMemo(() => (tunnel && hostParam ? tunnel.hosts.find((h) => String(h.id) === hostParam) ?? null : null), [tunnel, hostParam]);
    const online = tunnel ? (ports[String(tunnel.reverse_port)] ?? tunnel.online ?? false) : false;

    const replaceQuery = useCallback((patch: Record<string, string | null>) => {
        const params = new URLSearchParams(searchParams.toString());
        for (const [k, v] of Object.entries(patch)) {
            if (v === null) params.delete(k);
            else params.set(k, v);
        }
        router.replace(`${pathname}?${params.toString()}`, { scroll: false });
    }, [pathname, router, searchParams]);

    // 沒帶 / 帶錯 ?tunnel=：選第一台線上、有帳號的裝置。/ Default to the first online device with an account.
    useEffect(() => {
        if (loading || tunnels.length === 0 || tunnel) return;
        const pick = tunnels.find((tn) => tn.online && tn.usernames.length > 0) ?? tunnels.find((tn) => tn.usernames.length > 0) ?? tunnels[0];
        replaceQuery({ tunnel: String(pick.id), lanHost: null });
    }, [loading, tunnels, tunnel, replaceQuery]);

    // 換裝置 → 預設帳號；換主機 → 依掃描到的桌面服務預填協定與埠。
    // New device → its default account; new host → protocol and port from the desktop services it was seen with.
    useEffect(() => {
        if (!tunnel) return;
        const allowed = (u: string | null | undefined): u is string => !!u && tunnel.usernames.includes(u);
        setForm((f) => ({ ...f, account: allowed(f.account) ? f.account : allowed(accountParam) ? accountParam : allowed(tunnel.default_username) ? tunnel.default_username : tunnel.usernames[0] ?? "" }));
    }, [tunnel, accountParam]);
    useEffect(() => {
        const wanted = protocolParam === "rdp" || protocolParam === "vnc" || protocolParam === "rustdesk" ? protocolParam : null;
        if (host && wanted) {
            setForm((f) => ({ ...f, protocol: wanted, port: portParam && isValidPort(portParam) ? portParam : String(DEFAULT_PORT[wanted]) }));
            return;
        }
        const seen = host ? desktopPorts(host.open_ports) : [];
        if (seen.length > 0) setForm((f) => ({ ...f, protocol: seen[0].protocol, port: String(seen[0].port) }));
    }, [host, protocolParam, portParam]);

    const setTunnel = useCallback((id: number) => replaceQuery({ tunnel: String(id), lanHost: null, protocol: null, port: null, account: null }), [replaceQuery]);
    const setHost = useCallback((id: number | null) => replaceQuery({ lanHost: id === null ? null : String(id), protocol: null, port: null }), [replaceQuery]);
    const update = useCallback((patch: Partial<DesktopForm>) => setForm((f) => ({ ...f, ...patch })), []);
    const setProtocol = useCallback((protocol: DesktopMode) => {
        setForm((f) => {
            // 埠還是別種模式的預設（或打壞了）→ 換成新模式的預設；自己改過的留著。進出 RustDesk 一律換成預設
            // （21118 對 RDP / VNC 沒意義，反過來也是）。/ Swap default ports, keep a typed one; RustDesk always resets.
            const isOtherDefault = (Object.keys(DEFAULT_PORT) as DesktopMode[]).some((m) => m !== protocol && String(DEFAULT_PORT[m]) === f.port);
            const crossesRustDesk = protocol === "rustdesk" || f.protocol === "rustdesk";
            const port = crossesRustDesk || isOtherDefault || !isValidPort(f.port) ? String(DEFAULT_PORT[protocol]) : f.port;
            return { ...f, protocol, port };
        });
    }, []);

    const address = host ? `${host.address}:${form.port}` : `127.0.0.1:${form.port}`;
    const isRustDesk = form.protocol === "rustdesk";
    // 這個桌面（隧道 + 主機 + 協定）存過的登入；RustDesk 存的是固定密碼。/ Logins saved for this desktop (tunnel + host + protocol).
    const saved = useSavedLogins(tunnel ? { tunnelId: tunnel.id, hostId: host?.id ?? null, protocol: form.protocol } : null, !!tunnel);
    const savedLogin = saved.list.find((c) => c.id === form.savedId) ?? null;
    const canConnect = !!tunnel && online && !!form.account && isValidPort(form.port) && (phase === "idle" || phase === "failed");
    const canProbe = !!tunnel && online && !!form.account && isValidPort(form.port) && probeState.state !== "checking";

    /** 連線當下先讀一次隧道延遲（之後靠通知）。/ Read the tunnel RTT once at connect time (notifications keep it fresh). */
    const refreshTunnelMs = useCallback(async (port: number) => {
        try {
            const res = await apiFetch("/api/reverse/server/dashboard");
            const data = res.ok ? await readJson<{ latency?: Record<string, number> }>(res) : null;
            const v = data?.latency?.[String(port)];
            if (typeof v === "number") setTunnelMs(v);
        } catch {
            // 沒有就顯示「—」。/ Shown as unknown.
        }
    }, []);
    /** RustDesk 核心的統計沒有隧道那一段：補上 monitor 的數字。/ RustDesk's stats lack the tunnel hop: merge the monitor's RTT. */
    const rdTick = useRef({ last: 0, trustFrom: 0 });
    const onRdStats = useCallback((s: StreamStats) => {
        // 核心自己每秒算一次，不代表有收到東西：頁面睡醒的頭幾次可能是假的，等它自己發現斷線再說。
        // The core works these out by itself every second, whether or not anything arrived: right after a sleep they prove
        // nothing, so they don't count until the core has had time to notice a dead connection.
        // 兩分鐘：背景分頁的計時器會被降到每分鐘一次，那不是睡著。/ Two minutes: a tab in the background has its timers slowed to one a minute, which is not a sleep.
        const now = Date.now();
        const tick = rdTick.current;
        if (now - tick.last > 120_000) tick.trustFrom = tick.last === 0 ? now : now + 60_000;
        tick.last = now;
        if (now >= tick.trustFrom) lastHeard.current = now;
        setStats({ ...s, tunnelMs: tunnelMsRef.current });
    }, []);

    const postStop = useCallback((sid: string, rustdesk = false) => {
        void apiFetch(stopPath(sid, rustdesk), { method: "POST", body: "{}", keepalive: true }).catch(() => undefined);
    }, []);

    /**
     * 連線斷掉的 session 後端可能還留著（票證沒用到，或換了網路、舊連線還沒被發現已死），每個都佔全站的一個名額：
     * 斷掉時就請後端收掉；當下沒網路就留著，下一次連線之前再收。
     * The backend may still hold the session of a lost connection (its ticket never used, or the old connection not yet
     * noticed dead after a network change), and each takes one of the site's slots: it is ended when the connection is lost,
     * or, with no network right then, before the next start.
     */
    const lostSessions = useRef(new Set<string>());
    const endLost = useCallback(async () => {
        await Promise.all([...lostSessions.current].map(async (path) => {
            try {
                const res = await apiFetch(path, { method: "POST", body: "{}" });
                if (res.ok || res.status === 404) lostSessions.current.delete(path);
            } catch {
                // 還沒有網路：下一次連線之前再試。/ No network yet: tried again before the next start.
            }
        }));
    }, []);

    const connect = useCallback(async () => {
        if (!tunnel) return;
        // 自動播放限制：AudioContext 要在這一下點擊裡（第一個 await 之前）建好並 resume，之後 WebSocket 裡才來的聲音
        // 才放得出來（Safari 尤其嚴格）。/ Autoplay: create and resume the AudioContext inside this click, before any await.
        if (audioPref === "on" && form.protocol !== "vnc") primeAudio();
        setFailure(null);
        setEndedNormally(false);
        setPhase("starting");
        const mine = ++attempt.current;
        const origin = (loginId: number | null) => originOf({ protocol: form.protocol, tunnelId: tunnel.id, hostId: host?.id, account: form.account, port: form.port, loginId });
        await endLost();
        if (attempt.current !== mine) return;
        if (form.protocol === "rustdesk") {
            // 網頁內 RustDesk：只要票證；手打的密碼留在瀏覽器給核心，存檔的由後端解開放進回應。
            // In-browser RustDesk: a ticket; a typed password stays here, a saved one comes back unsealed in the response.
            typedPassword.current = !savedLogin && !form.save && form.password !== "";
            try {
                let credentialId = savedLogin?.id ?? null;
                if (!credentialId && form.save && form.password) {
                    const created = await saved.create({
                        label: form.saveLabel.trim() || `RustDesk@${host ? (host.label || host.hostname || host.address) : tunnel.name}`,
                        protocol: "rustdesk",
                        tunnel_id: tunnel.id,
                        lan_host_id: host?.id ?? null,
                        port: Number(form.port),
                        login: "",
                        domain: "",
                        password: form.password,
                    });
                    if (typeof created === "string") {
                        setFailure({ key: "desktop.err.saveLogin", vars: { message: created }, at: "telepy" });
                        setPhase("failed");
                        return;
                    }
                    credentialId = created.id;
                    setForm((f) => ({ ...f, savedId: created.id, save: false, saveLabel: "" }));
                }
                originRef.current = origin(credentialId);
                const res = await apiFetch(`/api/reverse/server/${tunnel.id}/rustdesk/start`, {
                    method: "POST",
                    body: JSON.stringify({ username: form.account, port: Number(form.port), lan_host_id: host?.id ?? null, ...clipboardBody, ...(credentialId ? { credential_id: credentialId } : {}) }),
                });
                const data = await readJson<RustDeskStart & { code?: string; credential_id?: string[]; password?: string }>(res);
                if (attempt.current !== mine) {
                    if (data?.session_id) postStop(data.session_id, true);
                    return;
                }
                if (!res.ok || !data?.ticket) {
                    if (data?.credential_id?.[0]) {
                        setFailure({ key: "desktop.err.savedLogin", vars: { message: data.credential_id[0] }, at: "telepy" });
                        setPhase("failed");
                        return;
                    }
                    setFailure(startFailure(data?.code, res.status, { account: form.account, address }, "rustdesk"));
                    setPhase("failed");
                    return;
                }
                setRdPassword(typeof data.password === "string" ? data.password : form.password);
                void refreshTunnelMs(tunnel.reverse_port);
                setStats(null);
                setUnstable(false);
                setFramebuffer(null);
                setScale(null);
                setScreens(NO_SCREENS);
                setSelecting(false);
                setRdInfoState(null);
                setRdSession(data);
                setPhase("connecting");
            } catch {
                if (attempt.current !== mine) return;
                setFailure({ key: "desktop.err.network", at: "web" });
                setPhase("failed");
            }
            return;
        }
        typedPassword.current = !savedLogin && !form.save && form.password !== "";
        try {
            // 要存的話先存，之後用存好的那筆開（密碼只送一次）。/ Save first, then start with the saved row.
            let credentialId = savedLogin?.id ?? null;
            if (!credentialId && form.save && form.password) {
                const created = await saved.create({
                    label: form.saveLabel.trim() || `${form.login.trim() || form.protocol.toUpperCase()}@${host ? (host.label || host.hostname || host.address) : tunnel.name}`,
                    protocol: form.protocol,
                    tunnel_id: tunnel.id,
                    lan_host_id: host?.id ?? null,
                    port: Number(form.port),
                    login: form.login.trim(),
                    domain: form.protocol === "rdp" ? form.domain.trim() : "",
                    password: form.password,
                });
                if (typeof created === "string") {
                    setFailure({ key: "desktop.err.saveLogin", vars: { message: created }, at: "telepy" });
                    setPhase("failed");
                    return;
                }
                credentialId = created.id;
                setForm((f) => ({ ...f, savedId: created.id, save: false, saveLabel: "" }));
            }
            originRef.current = origin(credentialId);
            const res = await apiFetch(`/api/reverse/server/${tunnel.id}/desktop/start`, {
                method: "POST",
                body: JSON.stringify({
                    protocol: form.protocol,
                    username: form.account,
                    port: Number(form.port),
                    lan_host_id: host?.id ?? null,
                    quality,
                    audio: form.protocol === "rdp" && audioPref === "on",
                    resize: followsWindow(display, form.protocol),
                    ...clipboardBody,
                    ...(credentialId
                        ? { credential_id: credentialId }
                        : { login: form.login.trim(), password: form.password, domain: form.protocol === "rdp" ? form.domain.trim() : "" }),
                }),
            });
            const data = await readJson<DesktopStart & { code?: string; error?: string; credential_id?: string[]; seen?: string | null; wsl?: boolean | null }>(res);
            if (attempt.current !== mine) {
                if (data?.session_id) postStop(data.session_id);
                return;
            }
            if (!res.ok || !data?.ticket) {
                if (data?.credential_id?.[0]) {
                    setFailure({ key: "desktop.err.savedLogin", vars: { message: data.credential_id[0] }, at: "telepy" });
                    setPhase("failed");
                    return;
                }
                setFailure(startFailure(data?.code, res.status, { account: form.account, address }, form.protocol === "vnc" ? "vnc" : "rdp", { seen: data?.seen, wsl: data?.wsl }));
                setPhase("failed");
                return;
            }
            // 新 session：統計、畫面大小、螢幕清單歸零；選過的螢幕從 localStorage 拿回來。
            // A new session: fresh stats, framebuffer and screens; the remembered screen choice comes back.
            setStats(null);
            setUnstable(false);
            setFramebuffer(null);
            setScale(null);
            setScreens(NO_SCREENS);
            let remembered = "";
            let area: string | null = null;
            try {
                remembered = localStorage.getItem(screenStorageKey(tunnel.id, host?.id ?? null)) ?? "";
                area = localStorage.getItem(areaStorageKey(tunnel.id, host?.id ?? null));
            } catch {
                // 私密模式：不記得就從整張畫面開始。/ Storage blocked: start from the whole desktop.
            }
            setViewportIdState(remembered);
            setAreaRaw(area);
            setSelecting(false);
            setSession(data);
            setPhase("connecting");
        } catch {
            if (attempt.current !== mine) return;
            setFailure({ key: "desktop.err.network", at: "web" });
            setPhase("failed");
        }
    }, [tunnel, host, form, address, savedLogin, saved, quality, refreshTunnelMs, clipboardBody, audioPref, display, endLost, postStop]);

    // RustDesk 清單用：這個目標（隧道 + 主機 + 帳號 + 埠）這次開頁以來連上過。/ For the RustDesk checklist.
    const [rdReadyKey, setRdReadyKey] = useState<string | null>(null);
    const protocolRef = useRef(form.protocol);
    useEffect(() => {
        protocolRef.current = form.protocol;
    }, [form.protocol]);

    const onConnected = useCallback(() => {
        if (protocolRef.current === "rustdesk") setRdReadyKey(probeKeyRef.current);
        setPhase("connected");
        setConnectedAt(Date.now());
        upSince.current = lastHeard.current = Date.now();
        rdTick.current = { last: Date.now(), trustFrom: 0 };
        // 連上了就不留密碼。/ Drop the password once connected.
        setForm((f) => ({ ...f, password: "" }));
    }, []);

    const onEnded = useCallback((f: DesktopFailure | null) => {
        if (f) {
            // 其他失敗後端多半已經收掉（404），但沒連上就失敗的票證還在。/ After other failures the backend has mostly ended it (404), but a ticket that never got through is still there.
            const s = sessionRef.current ?? rdSessionRef.current;
            if (s) lostSessions.current.add(stopPath(s.session_id, s === rdSessionRef.current));
            void endLost();
        }
        setSession(null);
        setRdSession(null);
        setRdInfoState(null);
        setRdPassword("");
        setConnectedAt(null);
        setStats(null);
        setSelecting(false);
        if (f) {
            if (f.lost) {
                const loss = { origin: originRef.current, heardAt: lastHeard.current, upSince: upSince.current };
                setResume((r) => resumeAfter(loss, r));
                setFailure(typedPassword.current ? { ...f, hint: { key: "desktop.resume.password" } } : f);
            } else {
                // 接回的途中網路還沒好：留著，等一下再試。/ The network isn't up yet while connecting again: keep it for the next try.
                if (f.key !== "desktop.err.network") setResume(null);
                setFailure(f);
            }
            setPhase("failed");
        } else {
            setPhase("idle");
            setEndedNormally(true);
        }
    }, [endLost]);

    /**
     * 使用者按「中斷連線」。連線中的 session 由 viewer 關掉的 WebSocket 結束（中繼立刻移除它，再 POST stop 只會 404）；
     * 還沒連上的（票證剛發、WS 還沒開）才請後端作廢。
     * User disconnect: a connected session ends with the WebSocket the viewer closes; only an unclaimed ticket
     * needs the REST stop. The same holds for an in-browser RustDesk session: the core closes its WebSocket
     * on `session_close`, which ends the relay.
     */
    const stop = useCallback(() => {
        outdate();
        setResume(null);
        const s = sessionRef.current;
        if (s && !connectedRef.current) postStop(s.session_id);
        const r = rdSessionRef.current;
        if (r && !connectedRef.current) postStop(r.session_id, true);
        setSession(null);
        setRdSession(null);
        setRdInfoState(null);
        setRdPassword("");
        setConnectedAt(null);
        setStats(null);
        setSelecting(false);
        setPhase("idle");
        setEndedNormally(true);
    }, [postStop, outdate]);

    useEffect(() => {
        const onUnload = () => { const s = sessionRef.current; if (s) postStop(s.session_id); const r = rdSessionRef.current; if (r) postStop(r.session_id, true); };
        window.addEventListener("beforeunload", onUnload);
        return () => {
            window.removeEventListener("beforeunload", onUnload);
            outdate();
            onUnload();
        };
    }, [postStop, outdate]);

    /** 問裝置的螢幕配置（只有桌面就是裝置自己時才問得到）。/ Ask the device for its screen layout (device desktops only). */
    const detectScreens = useCallback(async () => {
        const s = sessionRef.current;
        if (!tunnel || !s || s.target.lan_host_id !== null) return;
        setScreens((prev) => ({ ...prev, state: "loading" }));
        try {
            const res = await apiFetch(`/api/reverse/server/${tunnel.id}/desktop/screens?username=${encodeURIComponent(s.username)}`);
            const data = await readJson<{ os?: string; screens?: DetectedScreen[]; code?: string }>(res);
            if (sessionRef.current?.session_id !== s.session_id) return;
            // 通道這段時間換了 port 或裝置：說它換了，不說讀不到（#764）。/ The tunnel's port or device changed meanwhile:
            // say so, not that the screens could not be read (#764).
            if (res.status === 409 && data?.code === "device_changed") {
                setScreens({ state: "changed", os: null, list: [] });
                return;
            }
            if (!res.ok || !data) {
                setScreens({ state: "failed", os: null, list: [] });
                return;
            }
            setScreens({ state: "done", os: data.os ?? null, list: Array.isArray(data.screens) ? data.screens : [] });
        } catch {
            if (sessionRef.current?.session_id === s.session_id) setScreens({ state: "failed", os: null, list: [] });
        }
    }, [tunnel]);

    // VNC 連到裝置自己：連上就問一次（螢幕選單和 Ctrl→⌘ 的預設都要它）。/ VNC on the device: ask once when connected.
    useEffect(() => {
        if (phase === "connected" && session && session.protocol === "vnc" && session.target.lan_host_id === null && screens.state === "idle") void detectScreens();
    }, [phase, session, screens.state, detectScreens]);

    const setViewportId = useCallback((id: string) => {
        setViewportIdState(id);
        if (!tunnel) return;
        try {
            const key = screenStorageKey(tunnel.id, host?.id ?? null);
            if (id) localStorage.setItem(key, id);
            else localStorage.removeItem(key);
        } catch {
            // 記不住就算了。/ Not remembered, that's all.
        }
    }, [tunnel, host]);

    // 自訂區域：框選後存起來並選用；畫面大小變了（換 session）就重新驗證。/ The custom crop area.
    const customArea: Viewport | null = framebuffer ? parseStoredArea(areaRaw, framebuffer) : null;
    const startSelecting = useCallback(() => setSelecting(true), []);
    const finishSelecting = useCallback((area: Viewport | null) => {
        setSelecting(false);
        if (!area || !tunnel) return;
        const json = JSON.stringify(area);
        setAreaRaw(json);
        try {
            localStorage.setItem(areaStorageKey(tunnel.id, host?.id ?? null), json);
        } catch {
            // 記不住就這次用。/ Not remembered, used for this session.
        }
        setViewportId("custom");
    }, [tunnel, host, setViewportId]);
    const forgetArea = useCallback(() => {
        setAreaRaw(null);
        if (tunnel) {
            try {
                localStorage.removeItem(areaStorageKey(tunnel.id, host?.id ?? null));
            } catch {
                // 本來就沒存。/ Nothing stored anyway.
            }
        }
        setViewportIdState((id) => (id === "custom" ? "" : id));
        if (tunnel) {
            try {
                if (localStorage.getItem(screenStorageKey(tunnel.id, host?.id ?? null)) === "custom") localStorage.removeItem(screenStorageKey(tunnel.id, host?.id ?? null));
            } catch {
                // 同上。/ Same.
            }
        }
    }, [tunnel, host]);

    // RustDesk：從裝置探測 Direct IP 埠。目標 / 帳號 / 埠一變就歸零。/ RustDesk: probe the port from the device.
    const probeKey = `${tunnel?.id ?? ""}|${host?.id ?? ""}|${form.account}|${form.port}`;
    const probeKeyRef = useRef(probeKey);
    const setRdInfo = useCallback((info: RustDeskPeerInfo | null) => {
        setRdInfoState(info);
        if (info?.platform) setRdPlatform({ key: probeKeyRef.current, platform: info.platform });
    }, []);
    useEffect(() => {
        if (probeKeyRef.current !== probeKey) {
            probeKeyRef.current = probeKey;
            const id = setTimeout(() => setProbeState(NO_PROBE), 0);
            return () => clearTimeout(id);
        }
    }, [probeKey]);
    const runProbe = useCallback(async () => {
        if (!tunnel || !isValidPort(form.port)) return;
        setProbeState({ state: "checking", failure: null, result: null });
        const key = probeKey;
        try {
            const q = new URLSearchParams({ port: form.port, username: form.account });
            if (host) q.set("lan_host_id", String(host.id));
            const res = await apiFetch(`/api/reverse/server/${tunnel.id}/desktop/probe?${q.toString()}`);
            const data = await readJson<DesktopProbe & { code?: string }>(res);
            if (probeKeyRef.current !== key) return;
            if (!res.ok || !data?.reachable) {
                setProbeState({ state: "failed", failure: startFailure(data?.code, res.status, { account: form.account, address }, "rustdesk"), result: null });
                return;
            }
            setProbeState({ state: "ok", failure: null, result: data });
        } catch {
            if (probeKeyRef.current === key) setProbeState({ state: "failed", failure: { key: "desktop.err.network", at: "web" }, result: null });
        }
    }, [tunnel, host, form.port, form.account, address, probeKey]);

    // 接回：頁面看得到、通道在線上才試；表單換了內容就不試。/ Taking it up again: only while the page is on screen and the tunnel is up, and only as long as the form still says the same.
    const wait = nextTry(resume, originOf({ protocol: form.protocol, tunnelId: tunnel?.id, hostId: host?.id, account: form.account, port: form.port, loginId: savedLogin?.id ?? null }), failure);
    const resuming = wait !== null || (phase === "starting" && resume !== null);
    const connectRef = useRef(connect);
    useEffect(() => {
        connectRef.current = connect;
    }, [connect]);
    // 過了期限就不接（頁面藏著或通道離線時沒有別的東西會讓它停）。/ Not past its time: with the page hidden or the tunnel down nothing else would end it.
    // 已經在接的那一次不打斷。/ A try already under way is left alone.
    const until = resume?.until ?? null;
    useEffect(() => {
        if (until === null || phase !== "failed") return;
        const id = setTimeout(() => setResume(null), Math.max(0, until - Date.now()));
        return () => clearTimeout(id);
    }, [until, phase]);
    useEffect(() => {
        if (wait === null || until === null || !visible || !canConnect) return;
        let gone = false;
        const id = setTimeout(async () => {
            if (Date.now() >= until) return setResume(null);
            await endLost();
            // 等的時候頁面藏起來、離開了，或表單改了：這一次不算。/ Hidden, left or changed while waiting: this try does not count.
            if (gone) return;
            setResume((r) => (r ? { ...r, tries: r.tries + 1 } : r));
            void connectRef.current();
        }, wait);
        return () => {
            gone = true;
            clearTimeout(id);
        };
    }, [wait, until, visible, canConnect, endLost]);
    const connectNow = useCallback(() => {
        setResume(null);
        return connect();
    }, [connect]);
    // 中繼每秒都有統計進來：最後一次就是連線還活著的時候。/ Statistics arrive every second: the last one is when the connection was still alive.
    const heard = useCallback((s: StreamStats) => {
        lastHeard.current = Date.now();
        setStats(s);
    }, []);

    // RustDesk 模式一打開（或換了目標）就從裝置探一次，清單上的狀態才是真的。/ Probe once per target in RustDesk mode.
    const autoProbe = isRustDesk && canProbe && probeState.state === "idle" && phase === "idle";
    useEffect(() => {
        if (!autoProbe) return;
        const id = setTimeout(() => void runProbe(), 400);
        return () => clearTimeout(id);
    }, [autoProbe, runProbe]);

    // RustDesk 的 ssh 指令要別名：和命令表一樣讀 config（多個帳號時取這個帳號那一份）。/ The alias for the ssh command.
    const tunnelId = tunnel?.id ?? null;
    useEffect(() => {
        if (!isRustDesk || tunnelId === null) return;
        let cancelled = false;
        (async () => {
            try {
                const res = await apiFetch(configPath(tunnelId));
                if (!res.ok) return;
                let data = await readJson<TunnelConfigData>(res);
                if (!data) return;
                const users = data.usernames ?? [];
                if (users.length > 1) {
                    const one = users.find((u) => u.username === form.account) ?? users[0];
                    const r2 = await apiFetch(configPath(tunnelId, { username_id: one.id }));
                    if (r2.ok) data = (await readJson<TunnelConfigData>(r2)) ?? data;
                }
                if (!cancelled) setConfig(data);
            } catch {
                // 沒有別名就用隧道名稱推。/ Without the config the alias is derived from the name.
            }
        })();
        return () => { cancelled = true; };
    }, [isRustDesk, tunnelId, form.account]);
    let connectMode: ConnectMode = "alias";
    try {
        const m = typeof localStorage !== "undefined" ? localStorage.getItem("telepy.cheatsheetMode") : null;
        if (m === "direct") connectMode = "direct";
    } catch {
        // 預設用別名。/ Alias by default.
    }
    const currentConfig = config && tunnel && config.reverse_port === tunnel.reverse_port ? config : null;
    const configHost = currentConfig?.hosts?.find((h) => h.username === form.account) ?? currentConfig?.hosts?.[0] ?? null;
    const connectTarget: ConnectTarget | null = tunnel
        ? {
            tunnel: tunnel.name,
            alias: configHost?.alias ?? sanitizeAlias(tunnel.name),
            username: form.account || configHost?.username || "USER",
            serverHost: currentConfig?.server?.host || (typeof window !== "undefined" ? window.location.hostname : "telepy"),
            serverPort: currentConfig?.server?.port ?? "",
            reversePort: tunnel.reverse_port,
            mode: connectMode,
        }
        : null;

    const browserIsMac = typeof navigator !== "undefined" && isMacBrowser(navigator);
    const effectiveCtrlAsCmd = ctrlAsCmd(ctrlMode, screens.os, browserIsMac);
    const pixelRatio = pixelRatioFor(display.hidpi, typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1);

    return {
        state: {
            tunnels, loading, tunnel, host, online, form, phase, failure, resuming, resumed: resume !== null, session, connectedAt, endedNormally, canConnect, address, savedLogins: saved.list, savedLogin,
            quality, display, ctrlMode, ctrlAsCmd: effectiveCtrlAsCmd, pixelRatio, stats, unstable, framebuffer, scale, screens, viewportId,
            customArea, selecting, isRustDesk, canProbe, probeState, rdReady: rdReadyKey === probeKey, connectTarget, configLoaded: !!currentConfig, rdSession, rdInfo, rdPassword,
            clipboard: clipboardPref,
            audio: audioPref === "on",
            rdPlatform: rdPlatform && rdPlatform.key === probeKey ? rdPlatform.platform : null,
        },
        actions: {
            setTunnel, setHost, update, setProtocol, connect: connectNow, stop, onConnected, onEnded,
            setQuality, setDisplay, setCtrlMode, setClipboard: clipboardPref.setChoice, setAudio: (on: boolean) => {
                // 打開聲音也是一下點擊：順便解鎖 AudioContext。/ Turning sound on is a click too: unlock the context.
                if (on) primeAudio();
                setDisplay({ audio: on });
            }, detectScreens, setViewportId,
            startSelecting, finishSelecting, forgetArea, runProbe,
            onStats: heard, onTunnelUnstable: setUnstable, onDisplaySize: setFramebuffer, onScale: setScale, onRdPeerInfo: setRdInfo, onRdStats,
            dismissFailure: () => { setResume(null); setFailure(null); setPhase("idle"); },
            forgetSaved: async (id: number) => { if (await saved.remove(id)) setForm((f) => ({ ...f, savedId: null })); },
        },
    };
}
