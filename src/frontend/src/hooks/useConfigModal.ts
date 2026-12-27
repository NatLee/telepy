import { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { apiFetch } from "@/lib/api";
import { configPath } from "@/lib/configPath";
import { useToast } from "@/components/ui/Toast";
import { TargetUser } from "@/types/tunnel";
import { useI18n } from "@/lib/i18n";
import { useDeviceKeys } from "@/hooks/useDeviceKeys";
import { parseServerStanzas, splitServer } from "@/lib/sshConfig";
import { firstAccount, toggleAccount } from "@/lib/bulkSshConfig";
import { prefixStore, reportPrefix, saveAliasPrefix } from "@/lib/aliasPrefix";
import { useAliasPrefixHistory } from "@/hooks/useAliasPrefixHistory";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import type { TunnelConfigData } from "@/hooks/useCheatsheetPage";

/**
 * 「反向伺服器設定」視窗：勾選帳號的 ~/.ssh/config 區塊（伺服器 + 每個帳號一個裝置區塊；只勾一個時別名就是裝置名稱），
 * 加上「金鑰進不進得去」與裝置是否在線（裝置金鑰清單，跟著通知即時更新）。一開始勾隧道的預設帳號（能用時），否則第一個。
 * The SSH config dialog: stanzas for the ticked accounts (server + one device stanza per account; one ticked = the
 * device name as the alias), plus whether your key can get in and whether the device is online (device key list,
 * kept live by notifications). Starts with the tunnel's default account when usable, else the first.
 */
export function useConfigModal(isOpen: boolean, tunnelId: number | null) {
    const { t } = useI18n();
    const [data, setData] = useState<TunnelConfigData | null>(null);
    const [loading, setLoading] = useState(false);
    const [targetUsers, setTargetUsers] = useState<TargetUser[]>([]);
    const [selectedIds, setSelectedIds] = useState<number[]>([]);
    const { showError } = useToast();
    const deviceKeys = useDeviceKeys(isOpen ? tunnelId : null);

    /** `ids` = null：第一次，拿帳號清單並決定先勾哪個。/ `ids` = null: the first load, which picks the first account. */
    const fetchConfig = useCallback(async (ids: number[] | null) => {
        if (!tunnelId) return;
        setLoading(true);
        // 出發時的前綴版本：回來時告訴整頁「這一版讀到的前綴是什麼」。/ The prefix version at the start: the answer
        // tells the page what prefix was read under it.
        const asked = prefixStore.get().version;
        try {
            const res = await apiFetch(configPath(tunnelId, { username_ids: ids?.join(",") }));
            if (!res.ok) {
                showError(t("config.loadFailed"));
                return;
            }
            const body: TunnelConfigData = await res.json();
            if (ids === null) {
                const users: TargetUser[] = body.usernames ?? [];
                setTargetUsers(users);
                const first = firstAccount(users.map((u) => u.id), body.default_username_id);
                setSelectedIds(first);
                if (first.length > 0) {
                    // 用選好的帳號再抓一次。/ Fetch again with the picked account.
                    setLoading(false);
                    fetchConfig(first);
                    return;
                }
            }
            setData(body);
            reportPrefix(asked, body.alias_prefix ?? "");
        } catch (e) {
            showError((e instanceof Error && e.message) || t("config.loadFailedGeneric"));
        } finally {
            setLoading(false);
        }
    }, [tunnelId, showError, t]);

    useEffect(() => {
        if (isOpen && tunnelId) {
            setTargetUsers([]);
            setSelectedIds([]);
            setData(null);
            fetchConfig(null);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [isOpen, tunnelId]);

    // 視窗開著時這條通道的登入帳號被改名 / 增刪：帳號清單與產生的設定重讀（不然按鈕上還是舊名字，送出的 id 卻已經是另一個名字）。
    // The tunnel's login accounts were renamed, added or removed while the dialog is open: the account list and the
    // generated config are read again (else a button still shows the old name while its id now means another).
    // 勾著的帳號裡還在的留著；一個都不剩才回到預設的那個。/ The ticked accounts that still exist stay ticked; only when
    // none is left does it go back to the default one.
    const selectedNow = useRef(selectedIds);
    useEffect(() => {
        selectedNow.current = selectedIds;
    }, [selectedIds]);
    const refreshAccounts = useCallback(async () => {
        if (!tunnelId) return;
        try {
            const res = await apiFetch(configPath(tunnelId, {}));
            if (!res.ok) return;
            const body: TunnelConfigData = await res.json();
            const users: TargetUser[] = body.usernames ?? [];
            setTargetUsers(users);
            const kept = selectedNow.current.filter((id) => users.some((u) => u.id === id));
            const next = kept.length > 0 ? kept : firstAccount(users.map((u) => u.id), body.default_username_id);
            setSelectedIds(next);
            if (next.length > 0) await fetchConfig(next);
            else setData(body);
        } catch {
            /* 下次打開會重讀。/ The next open reads again. */
        }
    }, [tunnelId, fetchConfig]);
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: (msg) => {
            if (isOpen && tunnelId && msg.tunnel_id === tunnelId) void refreshAccounts();
        },
    });

    const order = useMemo(() => targetUsers.map((u) => u.id), [targetUsers]);
    const choose = (ids: number[]) => {
        setSelectedIds(ids);
        fetchConfig(ids);
    };
    const toggleUser = (id: number) => choose(toggleAccount(selectedIds, id, order));
    const selectAllUsers = () => choose(order);

    /** 存前綴；成功後下面的 effect 用新的別名重抓。/ Save the prefix; on success the effect below reads again with the new aliases. */
    const savePrefix = (prefix: string) => saveAliasPrefix(prefix, t("config.prefix.saveFailed"));
    // 前綴存了（這裡或這一頁別的地方）：別名都變了，照現在勾的帳號重抓。/ The prefix was saved (here or elsewhere on
    // this page): every alias changed, so read again for the accounts ticked now.
    const { version: prefixVersion } = useAliasPrefixHistory();
    const prefixSeen = useRef(prefixVersion);
    useEffect(() => {
        if (prefixSeen.current === prefixVersion) return;
        prefixSeen.current = prefixVersion;
        if (isOpen && tunnelId) void fetchConfig(selectedNow.current.length ? selectedNow.current : null);
    }, [prefixVersion, isOpen, tunnelId, fetchConfig]);

    // 伺服器區塊 = 別名等於後端給的 server.alias，其餘是裝置區塊（每個帳號一個）。
    // The server stanza is the one named server.alias; the rest are device stanzas (one per account).
    const stanzas = useMemo(() => (data ? parseServerStanzas(data.config, [data.server.alias, ...(data.hosts ?? []).map((h) => h.alias)]) : []), [data]);
    const { server: serverStanza, devices: deviceStanzas } = useMemo(() => splitServer(stanzas, data?.server.alias), [stanzas, data]);

    return {
        state: {
            data,
            loading,
            targetUsers,
            selectedIds,
            stanzas,
            serverStanza,
            deviceStanzas,
            deviceKeys,
        },
        actions: {
            toggleUser,
            selectAllUsers,
            savePrefix,
        }
    };
}
