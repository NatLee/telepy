import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { apiFetch } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useToast } from "@/components/ui/Toast";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import { pickParam, planIsEmpty, splitBulkConfig, type BulkAccounts, type BulkConfigData, type KeyPlan } from "@/lib/bulkSshConfig";
import { useAliasPrefixHistory } from "@/hooks/useAliasPrefixHistory";
import { reportPrefix, saveAliasPrefix } from "@/lib/aliasPrefix";
import type { KeyDevice, UserKey } from "@/types/keys";
import { configPath } from "@/lib/configPath";
import { freshness } from "@/lib/freshness";
import { sourceStore } from "@/lib/sourceVersion";
import { useSourceVersion } from "@/hooks/useSourceVersion";

const ACCOUNTS_KEY = "telepy.sshConfigAccounts";

function readAccounts(): BulkAccounts {
    try {
        return localStorage.getItem(ACCOUNTS_KEY) === "all" ? "all" : "default";
    } catch {
        return "default";
    }
}

/**
 * 「多台裝置的 SSH config」：一次抓我能登入的每一台（勾選在前端做，切換不必再問後端），加上金鑰矩陣（我的金鑰在每台
 * 的狀態，跟著 DEVICE-KEYS-UPDATED 重抓）與「把我的金鑰補到這些裝置」。對話框打開時才掛載，所以每次打開都重抓。
 * 帳號模式記在 localStorage。
 * The bulk SSH config: every device I can log in to in one request (ticking happens client-side, no refetch), the
 * key matrix (my keys on each device, refetched on DEVICE-KEYS-UPDATED) and "add my keys to these devices". Mounted
 * only while the dialog is open, so every open fetches afresh. The accounts mode is kept in localStorage.
 */
export function useBulkConfig() {
    const { t } = useI18n();
    const { showError, showSuccess } = useToast();
    const [accounts, setAccountsState] = useState<BulkAccounts>(readAccounts);
    // 哪個 (帳號模式, 逐台選擇) 的結果；跟目前的不同 = 載入中。/ Which (accounts, picks) a result is for.
    const [result, setResult] = useState<{ key: string; data: BulkConfigData } | null>(null);
    const [failedKey, setFailedKey] = useState<string | null>(null);
    const [devices, setDevices] = useState<KeyDevice[] | null>(null);
    const [myKeys, setMyKeys] = useState<UserKey[] | null>(null);
    const [adding, setAdding] = useState(false);
    // 逐台挑的帳號（只放改過的那幾台；其餘照上面的模式）。/ Per-device accounts (only the changed ones; others follow the mode).
    const [picks, setPicks] = useState<Record<number, number[]>>({});
    const pick = pickParam(picks);
    // 重抓的條件：再試一次（`reloadConfig`），或前綴存了（別名都變了；`lib/aliasPrefix.ts` 的版本，整頁共用）。
    // What makes it read again: a retry (`reloadConfig`), or a saved prefix (every alias changed; the version in
    // `lib/aliasPrefix.ts`, shared by the page).
    const [reload, setReload] = useState(0);
    const { version: prefixVersion } = useAliasPrefixHistory();
    const key = `${accounts}|${pick}|${reload}|${prefixVersion}`;

    const savePrefix = (prefix: string) => saveAliasPrefix(prefix, t("config.prefix.saveFailed"));

    const setDeviceAccounts = (tunnelId: number, ids: number[]) => setPicks((prev) => ({ ...prev, [tunnelId]: ids }));

    // 換模式 = 全部照新的模式重來，逐台的選擇清掉。/ A new mode starts every device over; per-device picks are cleared.
    const setAccounts = (v: BulkAccounts) => {
        setPicks({});
        setAccountsState(v);
        try {
            localStorage.setItem(ACCOUNTS_KEY, v);
        } catch { /* 忽略 / ignore */ }
    };

    useEffect(() => {
        let stale = false;
        apiFetch(configPath(null, { accounts, pick }))
            .then(async (res) => {
                if (stale) return;
                if (!res.ok) throw new Error(t("config.loadFailed"));
                const data: BulkConfigData = await res.json();
                if (stale) return;
                setResult({ key, data });
                reportPrefix(prefixVersion, data.alias_prefix ?? "");
            })
            .catch((e) => {
                if (stale) return;
                setFailedKey(key);
                showError((e instanceof Error && e.message) || t("config.loadFailedGeneric"));
            });
        return () => {
            stale = true;
        };
    }, [key, accounts, pick, showError, t, prefixVersion]);

    // 金鑰矩陣與金鑰清單跟著共用的金鑰來源版本（`lib/sourceVersion.ts`，同金鑰頁）：別處改了金鑰的來源（另一個分頁、CLI、
    // 分享變動）就重讀；讀取照出發順序套用；手上的矩陣落後時「補上金鑰」先停用——它是照這份矩陣算要送什麼的，照舊的算
    // 會把別處剛拿掉的帳號又加回去。
    // The key matrix and the key list follow the shared key-source version (`lib/sourceVersion.ts`, as the keys page):
    // a change to key sources elsewhere (another tab, the CLI, a share) reads them again; reads apply in the order they
    // started; and while the matrix in hand is behind, "add my keys" waits — it works out what to send from this
    // matrix, and an old one would put back an account just removed elsewhere.
    const shared = useSourceVersion();
    const answers = useRef({ devices: freshness(), keys: freshness() });
    // 套用了的那份資料是在哪一版開始讀的（矩陣與金鑰清單各記各的）。/ The version each applied read started under (the
    // matrix and the key list each keep their own).
    const [read, setRead] = useState({ devices: -1, keys: -1 });
    const loadDevices = useCallback(async (): Promise<boolean> => {
        const n = answers.current.devices.take();
        const version = sourceStore.get().version;
        try {
            const res = await apiFetch("/api/reverse/user/keys/devices");
            if (!res.ok) return false;
            const body = await res.json();
            if (!answers.current.devices.accept(n)) return true;
            setDevices(body);
            setRead((r) => ({ ...r, devices: version }));
            return true;
        } catch {
            return false;
        }
    }, []);
    const loadKeys = useCallback(async (): Promise<boolean> => {
        const n = answers.current.keys.take();
        const version = sourceStore.get().version;
        try {
            const res = await apiFetch("/api/reverse/user/keys");
            if (!res.ok) {
                setMyKeys((k) => k ?? []);
                return false;
            }
            const body = await res.json();
            if (!answers.current.keys.accept(n)) return true;
            setMyKeys(body);
            setRead((r) => ({ ...r, keys: version }));
            return true;
        } catch {
            setMyKeys((k) => k ?? []);
            return false;
        }
    }, []);

    const sharedVersion = shared.version;
    // 版本變了就兩份都重讀；沒讀到就說一聲、過幾秒再試一次（「補上金鑰」在讀到之前停用著，不能悄悄卡住）。
    // A new version reads both again; a read that fails says so and is tried once more a few seconds later ("add my
    // keys" stays off until it arrives, and must not be stuck without a word).
    const [retry, setRetry] = useState(0);
    useEffect(() => {
        let gone = false;
        let timer: ReturnType<typeof setTimeout> | null = null;
        const run = async () => {
            const [a, b] = await Promise.all([loadDevices(), loadKeys()]);
            if (gone || (a && b)) return;
            if (sharedVersion > 0 && retry === 0) showError(t("keys.refreshFailed"));
            if (retry < 3) timer = setTimeout(() => setRetry((n) => n + 1), 3000);
        };
        void run();
        return () => {
            gone = true;
            if (timer) clearTimeout(timer);
        };
        // `retry` 只是再跑一次的訊號。/ `retry` only asks for another run.
    }, [sharedVersion, retry, loadDevices, loadKeys, showError, t]);
    const [seenVersion, setSeenVersion] = useState(sharedVersion);
    if (seenVersion !== sharedVersion) {
        setSeenVersion(sharedVersion);
        setRetry(0);
    }
    const keysBehind = devices !== null && (shared.writes > 0 || read.devices < sharedVersion || read.keys < sharedVersion);

    // 通知一次來很多（每台一則），合併成一次重抓。/ Notifications arrive per device; fold them into one refetch.
    const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
    const scheduleDevices = useCallback(() => {
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(loadDevices, 600);
    }, [loadDevices]);
    useEffect(() => () => {
        if (timer.current) clearTimeout(timer.current);
    }, []);
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.DEVICE_KEYS_UPDATED]: scheduleDevices,
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: scheduleDevices,
    });

    const deviceMap = useMemo(() => new Map((devices ?? []).map((d) => [d.tunnel_id, d])), [devices]);
    const data = result?.data ?? null;
    const loading = result?.key !== key && failedKey !== key;
    // 手上的設定是照之前的選擇（帳號、前綴）產生的：新的還在路上，或沒讀到。這時它的指令不能拿去複製。
    // The config in hand was made for the earlier choices (accounts, prefix): the new one is on its way, or did not
    // arrive. Its command must not be copied meanwhile.
    const behind = result !== null && result.key !== key;
    const reloadConfig = () => {
        setFailedKey(null);
        setReload((n) => n + 1);
    };
    const split = useMemo(() => (data ? splitBulkConfig(data) : null), [data]);

    /**
     * 照每台的計畫把我的金鑰放上去（只裝到 config 用的帳號；帳號不夠的加寬），一次 4 台。
     * Place my keys on these devices by each one's plan (only the accounts the config uses; widen narrower ones), 4 at a time.
     */
    const addMyKeys = useCallback(
        async (plans: { id: number; plan: KeyPlan }[]) => {
            const jobs = plans.filter((j) => !planIsEmpty(j.plan));
            if (jobs.length === 0) return;
            setAdding(true);
            // 算進共用的寫入狀態：成功了來源版本加一，別的畫面（金鑰頁、裝置面板）跟著重讀。
            // Counted in the shared write state: a success bumps the source version and the other screens (the keys
            // page, the device panel) read again.
            const end = sourceStore.begin();
            let failed = 0;
            // 有任何一個請求成功就算變了（一台的新增成功、接著的加寬失敗，那台仍然變了）。/ Any request that went
            // through counts as a change (a device whose add succeeded and whose widening then failed did change).
            let changed = false;
            const queue = [...jobs];
            const send = async ({ id, plan }: { id: number; plan: KeyPlan }) => {
                if (plan.add.length > 0) {
                    const res = await apiFetch(`/api/reverse/server/${id}/device-keys`, { method: "POST", body: JSON.stringify({ user_key_ids: plan.add, accounts: plan.addAccounts }) });
                    if (!res.ok) return false;
                    changed = true;
                }
                for (const w of plan.widen) {
                    const res = await apiFetch(`/api/reverse/server/${id}/device-keys/${w.keyId}`, { method: "PATCH", body: JSON.stringify({ accounts: w.accounts }) });
                    if (!res.ok) return false;
                    changed = true;
                }
                return true;
            };
            const worker = async () => {
                for (let job = queue.shift(); job; job = queue.shift()) {
                    try {
                        if (!(await send(job))) failed += 1;
                    } catch {
                        failed += 1;
                    }
                }
            };
            await Promise.all(Array.from({ length: Math.min(4, jobs.length) }, worker));
            // 成功就讓版本加一：上面的 effect 會重讀（不必自己再讀一次）。/ A success bumps the version, and the effect
            // above reads again (no extra read here).
            end(changed);
            setAdding(false);
            if (!changed) await loadDevices();
            if (failed > 0) showError(t("config.bulk.addFailed", { count: failed }));
            else showSuccess(t("config.bulk.added", { count: jobs.length }));
        },
        [loadDevices, showError, showSuccess, t]
    );

    return { data, split, loading, behind, reloadConfig, accounts, setAccounts, picks, setDeviceAccounts, savePrefix, deviceMap, devicesLoaded: devices !== null, myKeys, adding, keysBehind, addMyKeys };
}
