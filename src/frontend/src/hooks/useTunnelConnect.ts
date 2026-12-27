/**
 * 通道頁面「連到裝置」分頁的資料：這條通道的 ssh config（別名、可用的帳號）、個人金鑰數、`telepy login` 過的電腦、選的
 * 跑法（跟指令速查共用同一個記住的選擇），以及由它們算出來的設定清單與要貼的那一行指令。
 * Data for the tunnel page's "Connect to it" tab: this tunnel's ssh config (alias, the accounts I may use), my key
 * count, the computers `telepy login` ran on, the chosen way (the same remembered choice as the command sheet), and
 * from those the setup checklist and the one command to paste.
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { hasFeature } from "@/lib/features";
import { fetchCliSignIns, fetchTunnelConfig, readSavedMode, sanitizeAlias, saveMode, type TunnelConfigData } from "@/lib/connectData";
import { segmentsToString, shellSegments, type ConnectMode, type ConnectTarget } from "@/lib/forwardRecipes";
import { useSetupChecklist } from "@/hooks/useSetupChecklist";
import { reportPrefix, saveAliasPrefix } from "@/lib/aliasPrefix";
import { useAliasPrefixHistory } from "@/hooks/useAliasPrefixHistory";
import { useI18n } from "@/lib/i18n";
import type { Tunnel } from "@/types/tunnel";

export function useTunnelConnect(tunnel: Pick<Tunnel, "id" | "host_friendly_name" | "reverse_port">, online: boolean) {
    const { user } = useAuth();
    const canSeeSignIns = hasFeature(user, "mcp.connect");
    const tunnelId = tunnel.id;
    const { t } = useI18n();
    // 前綴一存（這裡，或這一頁上開著的對話框）別名都變了：設定跟著重讀。/ A saved prefix (here, or in a dialog open
    // over this page) changes every alias: the config is read again with it.
    const { version: round } = useAliasPrefixHistory();
    const savePrefix = useCallback((prefix: string) => saveAliasPrefix(prefix, t("config.prefix.saveFailed")), [t]);

    const [config, setConfig] = useState<{ tunnelId: number; data: TunnelConfigData | null } | null>(null);
    const [usernameChoice, setUsernameChoice] = useState<number | null>(null);
    const [keyCount, setKeyCount] = useState<number | null>(null);
    const [cliSignIns, setCliSignIns] = useState<string[] | null>(null);
    // 這一頁在通道資料讀到之後才出現（只在瀏覽器），所以可以直接讀 localStorage。/ The tab mounts after the tunnel loaded (browser only), so localStorage can be read up front.
    const [chosenMode, setChosenMode] = useState<ConnectMode | null>(readSavedMode);
    const setMode = useCallback((m: ConnectMode) => {
        setChosenMode(m);
        saveMode(m);
    }, []);

    useEffect(() => {
        let cancelled = false;
        (async () => {
            const [keys, signIns] = await Promise.all([apiFetch("/api/reverse/user/keys").catch(() => null), fetchCliSignIns(canSeeSignIns).catch(() => [])]);
            if (cancelled) return;
            if (keys?.ok) {
                const list = await readJson<unknown[]>(keys);
                if (!cancelled) setKeyCount(Array.isArray(list) ? list.length : 0);
            }
            setCliSignIns(signIns);
        })();
        return () => {
            cancelled = true;
        };
    }, [canSeeSignIns]);

    useEffect(() => {
        let cancelled = false;
        (async () => {
            const data = await fetchTunnelConfig(tunnelId, usernameChoice).catch(() => null);
            if (cancelled) return;
            setConfig({ tunnelId, data });
            if (data) reportPrefix(round, data.alias_prefix ?? "");
        })();
        return () => {
            cancelled = true;
        };
    }, [tunnelId, usernameChoice, round]);

    // 換了通道、新的還沒回來時不拿上一條的。/ Never the previous tunnel's config while the new one loads.
    const loaded = config !== null && config.tunnelId === tunnelId;
    const data = loaded ? config.data : null;
    const host = data?.hosts?.[0] ?? null;
    const mode: ConnectMode = chosenMode ?? (cliSignIns && cliSignIns.length > 0 ? "telepy" : "alias");
    const target: ConnectTarget = {
        tunnel: tunnel.host_friendly_name,
        alias: host?.alias ?? sanitizeAlias(tunnel.host_friendly_name),
        username: host?.username ?? "USER",
        serverHost: data?.server?.host || (typeof window !== "undefined" ? window.location.hostname : "telepy"),
        serverPort: data?.server?.port ?? "",
        reversePort: tunnel.reverse_port,
        mode,
    };
    const username = host?.username ?? null;
    const checklist = useSetupChecklist({ tunnelId, username, keyCount, online, mode, cliSignIns });

    return {
        loading: !loaded,
        /** 讀不到 config（沒有權限、伺服器錯誤）。/ The config could not be read. */
        failed: loaded && data === null,
        config: data,
        accounts: data?.usernames ?? [],
        usernameId: host?.username_id ?? null,
        setUsernameId: setUsernameChoice,
        /** 目前的帳號（這條通道沒有我能用的帳號 = null）。/ The selected account (null = none I may use). */
        username,
        alias: target.alias,
        mode,
        setMode,
        savePrefix,
        /** 開一個 shell 的那一行。/ The one line that opens a shell. */
        command: segmentsToString(shellSegments(target)),
        checklist,
    };
}

export type TunnelConnect = ReturnType<typeof useTunnelConnect>;
