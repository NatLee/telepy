import { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { apiFetch } from "@/lib/api";
import { configPath } from "@/lib/configPath";
import { useToast } from "@/components/ui/Toast";
import { TargetUser } from "@/types/tunnel";
import { useI18n } from "@/lib/i18n";
import { useDeviceKeys } from "@/hooks/useDeviceKeys";
import { useReads } from "@/hooks/useReads";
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
    const [targetUsers, setTargetUsers] = useState<TargetUser[]>([]);
    const [selectedIds, setSelectedIds] = useState<number[]>([]);
    const { showError } = useToast();
    const deviceKeys = useDeviceKeys(isOpen ? tunnelId : null);

    const { waiting: loading, read, reset } = useReads();
    /**
     * 讀 `ids` 這幾個帳號的設定。答案都帶著現在的帳號清單：勾著的帳號裡還在的留著；一個都不剩（剛打開也是）就改用預設的那個再問
     * 一次。勾的帳號和它的設定一起放上畫面，不會勾著這個、設定卻是那個的。
     * Read the config for the accounts `ids`. The answer carries the account list as it is now: the ticked accounts that
     * still exist stay ticked; with none left (on opening too) it asks once more for the default one. What is ticked and
     * its config go on screen together, never one account ticked beside another's config.
     */
    const fetchConfig = useCallback(async (ids: number[], quiet = false) => {
        if (!tunnelId) return;
        const ask = async (ids: number[]) => {
            // 出發時的前綴版本：回來時告訴整頁「這一版讀到的前綴是什麼」。/ The prefix version at the start: the answer
            // tells the page what prefix was read under it.
            const asked = prefixStore.get().version;
            const res = await apiFetch(configPath(tunnelId, { username_ids: ids.join(",") }));
            if (!res.ok) throw new Error(t("config.loadFailed"));
            const body = (await res.json()) as TunnelConfigData;
            const order = (body.usernames ?? []).map((u) => u.id);
            return { asked, body, order, ticked: ids.filter((id) => order.includes(id)) };
        };
        await read(
            async () => {
                const answer = await ask(ids);
                const first = answer.ticked.length > 0 ? [] : firstAccount(answer.order, answer.body.default_username_id);
                return first.length > 0 ? await ask(first) : answer;
            },
            ({ asked, body, ticked }) => {
                setTargetUsers(body.usernames ?? []);
                setSelectedIds(ticked);
                setData(body);
                reportPrefix(asked, body.alias_prefix ?? "");
            },
            { quiet, failed: (message) => showError(message ?? t("config.loadFailedGeneric")) },
        );
    }, [tunnelId, read, showError, t]);

    useEffect(() => {
        if (!isOpen || !tunnelId) return;
        setTargetUsers([]);
        setSelectedIds([]);
        setData(null);
        void fetchConfig([]);
        // 關掉、或換了一條通道：還在路上的是那一條的設定，不能放進這個視窗。/ Closed, or another tunnel: what is on its way is that tunnel's config and must not land in this dialog.
        return reset;
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [isOpen, tunnelId]);

    // 視窗開著時這條通道的登入帳號被改名 / 增刪（或可能漏了這種通知）：安靜地重讀（不然按鈕上還是舊名字，送出的 id 卻已經是
    // 另一個名字）。/ The tunnel's login accounts were renamed, added or removed while the dialog is open (or such a notice
    // may have been missed): read again quietly (else a button still shows the old name while its id now means another).
    const selectedNow = useRef(selectedIds);
    useEffect(() => {
        selectedNow.current = selectedIds;
    }, [selectedIds]);
    const refresh = () => {
        if (isOpen && tunnelId) void fetchConfig(selectedNow.current, true);
    };
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: (msg) => {
            if (msg.tunnel_id === tunnelId) refresh();
        },
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: refresh,
    });

    const order = useMemo(() => targetUsers.map((u) => u.id), [targetUsers]);
    const choose = (ids: number[]) => {
        setSelectedIds(ids);
        // 還在路上的是之前勾的那幾個帳號的。/ What is on its way is for the accounts ticked before.
        reset();
        void fetchConfig(ids);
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
        if (isOpen && tunnelId) void fetchConfig(selectedNow.current);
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
