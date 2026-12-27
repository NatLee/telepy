import { reportPrefix, saveAliasPrefix } from "@/lib/aliasPrefix";
import { useAliasPrefixHistory } from "@/hooks/useAliasPrefixHistory";
import { useCallback, useEffect, useMemo, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { apiFetch, readJson } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import { Tunnel } from "@/types/tunnel";
import { CONNECT_MODES, type ConnectMode, type ConnectTarget } from "@/lib/forwardRecipes";
import { fetchCliSignIns, fetchTunnelConfig, readSavedMode, sanitizeAlias, saveMode, type TunnelConfigData } from "@/lib/connectData";
import { useAuth } from "@/lib/auth";
import { hasFeature } from "@/lib/features";

export type { TunnelConfigData };

/** `?way=` 的值 → 跑法（CLI 頁的連結帶 `way=telepy`）。/ `?way=` → the mode (the CLI page links with `way=telepy`). */
function wayParam(v: string | null): ConnectMode | null {
    if (v === "ssh") return "alias";
    return v && (CONNECT_MODES as readonly string[]).includes(v) ? (v as ConnectMode) : null;
}

/**
 * 指令速查頁的資料：隧道清單 + 線上狀態、個人金鑰數量、選定隧道的 ssh config / 別名 / 伺服器位址。
 * 選定的隧道放在 URL（?tunnel=<id>），隧道列表的「埠轉發」可以直接深連結過來。
 * Data for the command sheet: tunnels + online state, personal key count, and the selected tunnel's ssh config /
 * alias / server address. The selection lives in the URL (?tunnel=<id>) so the tunnel list can deep-link here.
 */
export function useCheatsheetPage() {
    const router = useRouter();
    const pathname = usePathname();
    const searchParams = useSearchParams();
    const tunnelParam = searchParams.get("tunnel");
    const wayFromUrl = wayParam(searchParams.get("way"));
    const { t } = useI18n();
    const { user } = useAuth();
    const browserSignIn = hasFeature(user, "mcp.connect");
    const { showError } = useToast();

    const [tunnels, setTunnels] = useState<Tunnel[]>([]);
    const [portsMap, setPortsMap] = useState<Record<string, boolean>>({});
    const [loadingTunnels, setLoadingTunnels] = useState(true);
    const [keyCount, setKeyCount] = useState<number | null>(null);
    const [config, setConfig] = useState<TunnelConfigData | null>(null);
    // 前綴一存（這裡，或這一頁上開著的對話框）別名都變了：設定跟著重讀。/ A saved prefix (here, or in a dialog open
    // over this page) changes every alias: the config is read again with it.
    const { version: configRound } = useAliasPrefixHistory();
    const [loadingConfig, setLoadingConfig] = useState(false);
    // 使用者在「目標使用者」下拉選的值；只對選它時的那條隧道有效。/ The user's pick, valid only for the tunnel it was made on.
    const [userChoice, setUserChoice] = useState<{ tunnelId: number; usernameId: number } | null>(null);
    // 跑法：網址的 `?way=` → 存過的選擇 → 有 CLI 登入就用 telepy，否則 ~/.ssh/config。
    // The mode: `?way=` → the saved choice → telepy when the CLI is signed in somewhere, else ~/.ssh/config.
    const [chosenMode, setModeState] = useState<ConnectMode | null>(wayFromUrl);
    // 這個人 `telepy login` 過幾台電腦（null = 還在讀；看不到瀏覽器登入時是 0）。/ Computers the CLI signed in from.
    const [cliSignIns, setCliSignIns] = useState<string[] | null>(null);

    useEffect(() => {
        if (wayFromUrl) return;
        const saved = readSavedMode();
        if (saved) setModeState(saved);
    }, [wayFromUrl]);

    const setMode = useCallback((m: ConnectMode) => {
        setModeState(m);
        saveMode(m);
    }, []);

    useEffect(() => {
        let cancelled = false;
        (async () => {
            try {
                const [dash, keys, signIns] = await Promise.all([
                    apiFetch("/api/reverse/server/dashboard"),
                    apiFetch("/api/reverse/user/keys"),
                    fetchCliSignIns(browserSignIn),
                ]);
                if (cancelled) return;
                if (dash.ok) {
                    const data = await readJson<{ tunnels?: Tunnel[]; ports?: Record<string, boolean> }>(dash);
                    setTunnels(Array.isArray(data?.tunnels) ? data!.tunnels : []);
                    setPortsMap(data?.ports && typeof data.ports === "object" ? data.ports : {});
                } else {
                    showError(t("tunnels.fetchFailed"));
                }
                if (keys.ok) {
                    const list = await readJson<unknown[]>(keys);
                    setKeyCount(Array.isArray(list) ? list.length : 0);
                }
                setCliSignIns(signIns);
            } catch (e: unknown) {
                if (!cancelled) showError(e instanceof Error ? e.message : t("tunnels.fetchFailed"));
            } finally {
                if (!cancelled) {
                    setLoadingTunnels(false);
                    setCliSignIns((x) => x ?? []);
                }
            }
        })();
        return () => { cancelled = true; };
    }, [showError, t, browserSignIn]);

    const mode: ConnectMode = chosenMode ?? (cliSignIns && cliSignIns.length > 0 ? "telepy" : "alias");

    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA]: (msg) => {
            if (Array.isArray(msg.data)) {
                const map: Record<string, boolean> = {};
                for (const p of msg.data) map[String(p)] = true;
                setPortsMap(map);
            }
        },
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: (msg) => {
            if (msg.port !== undefined) {
                setPortsMap(prev => ({ ...prev, [String(msg.port)]: msg.status === "connected" }));
            }
        },
    });

    const selected = useMemo(
        () => tunnels.find(tn => String(tn.id) === tunnelParam) ?? null,
        [tunnels, tunnelParam],
    );

    const setTunnel = useCallback((id: number) => {
        const params = new URLSearchParams(searchParams.toString());
        params.set("tunnel", String(id));
        router.replace(`${pathname}?${params.toString()}`, { scroll: false });
    }, [pathname, router, searchParams]);

    // 沒帶 / 帶錯 ?tunnel= 時，預設選第一條線上的隧道（沒有就第一條）。
    // No or unknown ?tunnel=: default to the first online tunnel (else the first one).
    useEffect(() => {
        if (loadingTunnels || tunnels.length === 0 || selected) return;
        const fallback = tunnels.find(tn => portsMap[String(tn.reverse_port)] === true) ?? tunnels[0];
        setTunnel(fallback.id);
    }, [loadingTunnels, tunnels, selected, portsMap, setTunnel]);

    const selectedId = selected?.id ?? null;
    const requestedUsernameId = userChoice && userChoice.tunnelId === selectedId ? userChoice.usernameId : null;

    useEffect(() => {
        if (selectedId === null) return;
        let cancelled = false;
        (async () => {
            setLoadingConfig(true);
            try {
                const data = await fetchTunnelConfig(selectedId, requestedUsernameId);
                if (!data) {
                    if (!cancelled) { showError(t("config.loadFailed")); setConfig(null); }
                    return;
                }
                if (cancelled) return;
                setConfig(data);
                reportPrefix(configRound, data.alias_prefix ?? "");
            } catch (e: unknown) {
                if (!cancelled) showError(e instanceof Error ? e.message : t("config.loadFailedGeneric"));
            } finally {
                if (!cancelled) setLoadingConfig(false);
            }
        })();
        return () => { cancelled = true; };
    }, [selectedId, requestedUsernameId, showError, t, configRound]);

    /** 存前綴，成功就用新的別名重讀設定（整頁的指令跟著換）。/ Save the prefix and read the config again with the new aliases (every command on the page follows). */
    const savePrefix = useCallback((prefix: string) => saveAliasPrefix(prefix, t("config.prefix.saveFailed")), [t]);

    const setUsernameId = useCallback((usernameId: number) => {
        if (selectedId !== null) setUserChoice({ tunnelId: selectedId, usernameId });
    }, [selectedId]);

    // config 屬於目前選的隧道才拿來用（切換隧道時避免短暫顯示上一條的資料）。
    // Only use the config when it belongs to the selected tunnel (avoids flashing the previous one).
    const currentConfig = config && selected && config.reverse_port === selected.reverse_port ? config : null;
    const host = currentConfig?.hosts?.[0] ?? null;

    const target: ConnectTarget | null = selected
        ? {
            tunnel: selected.host_friendly_name,
            alias: host?.alias ?? sanitizeAlias(selected.host_friendly_name),
            username: host?.username ?? "USER",
            serverHost: currentConfig?.server?.host || (typeof window !== "undefined" ? window.location.hostname : "telepy"),
            serverPort: currentConfig?.server?.port ?? "",
            reversePort: selected.reverse_port,
            mode,
        }
        : null;

    return {
        state: {
            tunnels,
            loadingTunnels,
            portsMap,
            selected,
            online: selected ? portsMap[String(selected.reverse_port)] === true : false,
            keyCount,
            config: currentConfig,
            loadingConfig,
            usernameId: host?.username_id ?? null,
            hasTargetUser: (currentConfig?.usernames?.length ?? 0) > 0,
            target,
            mode,
            cliSignIns,
        },
        actions: { setTunnel, setUsernameId, setMode, savePrefix },
    };
}
