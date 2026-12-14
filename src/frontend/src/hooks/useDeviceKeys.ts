/**
 * 一台裝置的金鑰視窗：清單與裝置上實際的 authorized_keys 合在同一個畫面（每個帳號一張卡）。
 * 打開時若最近沒檢查過就自動「同步」一次（套用清單 + 重讀每個帳號）；之後清單變動由背景同步完成，
 * 收到 DEVICE-KEYS-UPDATED 再重抓（不連裝置）。只有一個「立即同步」動作。
 * One device's key panel: the key list and the accounts' actual authorized_keys in one view. On open it
 * syncs once if the device wasn't checked recently (apply the list + re-read every account); later changes
 * are applied by the background sync and DEVICE-KEYS-UPDATED triggers a cheap refetch. One "sync now" action.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { freshness } from "@/lib/freshness";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import type { DeviceKeys, KeyRemoval } from "@/types/keys";
import { deviceKeyError, errorCode } from "@/lib/deviceKeyErrors";
import { planIsEmpty, type KeyPlan } from "@/lib/bulkSshConfig";

/** 剛做完的一次批次移除（頁尾的「還原」）。/ The bulk removal just made (the footer's undo). */
export interface LastRemoval {
    /** 每個帳號一筆紀錄。/ One record per account. */
    ids: number[];
    keys: number;
    accounts: string[];
}

/** 打開時，超過這麼久沒檢查就自動同步。/ Auto-sync on open when the last check is older than this. */
const STALE_MS = 60_000;

/** 最舊的一次檢查；有帳號沒讀過就是 null。/ Oldest check; null when some account was never read. */
export function oldestCheck(d: DeviceKeys | null): number | null {
    const accounts = d?.view.accounts ?? [];
    if (accounts.length === 0 || accounts.some((a) => !a.checked_at && !a.error)) return null;
    const times = accounts.filter((a) => a.checked_at).map((a) => Date.parse(a.checked_at!));
    return times.length ? Math.min(...times) : null;
}

/**
 * `onChanged(confirmed)`：清單可能變了，外面要重讀；`confirmed` = 這是一個確定成功的變更（重讀失敗時才值得說）。
 * `onChanged(confirmed)`: the list may have changed, re-read outside; `confirmed` = a change known to have gone
 * through (only then is a failed re-read worth saying).
 */
export function useDeviceKeys(tunnelId: number | null, onChanged?: (confirmed?: boolean) => void) {
    const { showError, showSuccess } = useToast();
    const { t } = useI18n();
    const [data, setData] = useState<DeviceKeys | null>(null);
    const [loading, setLoading] = useState(false);
    const [notFound, setNotFound] = useState(false);
    // 進行中的操作記在發出它的那台裝置上：換台之後，上一台還沒跑完的不會讓這一台看起來在忙或被鎖住。
    // Operations in flight are kept with the device that sent them: after a switch, the previous device's unfinished
    // ones neither show as busy here nor lock this one.
    // `busy` = 寫入本身還在送（等重讀是 `locked` 的事）；`id` 讓舊操作收尾時不會清掉後來同名的那個。
    // `busy` = the write itself is still being sent (waiting for the re-read is `locked`'s job); `id` keeps an old
    // operation's finish from clearing a later one with the same label.
    const [busyAt, setBusyAt] = useState<{ base: string; label: string; id: number } | null>(null);
    const opId = useRef(0);
    /** 正在同步 / 重讀裝置。/ A sync (apply + re-read) is running. */
    const [syncing, setSyncing] = useState(false);
    const autoSynced = useRef<number | null>(null);
    const [lastRemoval, setLastRemoval] = useState<LastRemoval | null>(null);
    /** 最近的移除（「最近的移除」浮層）。/ Recent removals (the "Recent removals" popover). */
    const [removals, setRemovals] = useState<{ days: number; items: KeyRemoval[] } | null>(null);

    const base = tunnelId ? `/api/reverse/server/${tunnelId}` : null;
    // 現在開著哪台：換了裝置之後，上一台晚到的回應不能蓋掉這台的資料（否則確認框說的是一台、送出的是另一台）。
    // The device open now: a late answer for the previous one must not overwrite this one's data (a confirmation
    // would then describe one device while the request goes to another).
    const current = useRef(base);
    useEffect(() => {
        current.current = base;
    }, [base]);
    // 資料的新舊：每個讀取 / 變更出發時拿一個號碼，回應只有比已套用的更新才套用（晚到的舊回應不能把新資料蓋回去，
    // 例如撤回群組授予之後，撤回前就發出的讀取）。打開或重開一台時，之前發出的全部作廢。
    // How fresh the data is: every read / change takes a number when it starts, and an answer is applied only when it
    // is newer than what is applied (a late older answer cannot put back data a change replaced — e.g. a read sent
    // before a group grant was withdrawn). Opening or reopening a device voids everything sent before.
    const answers = useRef(freshness());
    // 進行中的變更有幾個；變更成功但沒讀到新資料（`stale`）。兩者之一成立時，依賴目前來源的操作先鎖住。
    // Changes in flight, and "a change went through but no fresh data came back" (`stale`): while either holds,
    // actions that depend on the current source wait.
    // 寫入還在送的數量（每台）；變更後在等哪個號碼的重讀（每台）；已套用到哪個號碼。等的那份（或更新的）一套用就不鎖了，
    // 不必等那個重讀本身回來（例如中途按了同步、已經拿到更新的資料）。
    // Writes still being sent (per device); the re-read number a change waits for (per device); the newest number
    // applied. Once that answer (or a newer one) is applied the lock ends — the re-read itself need not come back
    // (a sync in between may already have brought newer data).
    const [changingAt, setChangingAt] = useState<Record<string, number>>({});
    const [awaitingAt, setAwaitingAt] = useState<Record<string, number>>({});
    const [appliedSeq, setAppliedSeq] = useState(0);
    const [stale, setStale] = useState(false);
    // 目前這次同步的號碼：只有它能把「同步中」清掉。/ The current sync's number: only it clears "syncing".
    const syncRun = useRef(0);
    /** 套用號碼 n 的回應（比已套用的新才算）。/ Apply answer n (only when newer than what is applied). */
    const accept = useCallback((n: number) => {
        if (!answers.current.accept(n)) return false;
        setAppliedSeq(n);
        return true;
    }, []);

    /**
     * 讀一次。`applied` = 套用了；`void` = 已經不算數（換了台、有更新的、或之後有變更完成）；`failed` = 真的沒讀到，
     * 而且這個答案本來還算數。
     * One read. `applied`; `void` = no longer counts (another device, something newer, or a change finished since);
     * `failed` = it really failed while its answer still counted.
     */
    const read = useCallback(async (given?: number): Promise<{ data: DeviceKeys | null; status: "applied" | "void" | "failed" }> => {
        if (!base) return { data: null, status: "void" };
        const n = given ?? answers.current.take();
        try {
            const res = await apiFetch(`${base}/device-keys`);
            if (current.current !== base) return { data: null, status: "void" };
            if (res.status === 404) {
                if (!accept(n)) return { data: null, status: "void" };
                setNotFound(true);
                setData(null);
                return { data: null, status: "applied" };
            }
            if (res.ok) {
                const body: DeviceKeys = await res.json();
                if (current.current !== base || !accept(n)) return { data: null, status: "void" };
                setNotFound(false);
                setData(body);
                setStale(false);
                return { data: body, status: "applied" };
            }
        } catch {
            /* keep the last state */
        }
        return { data: null, status: current.current === base && answers.current.wanted(n) ? "failed" : "void" };
    }, [base, accept]);
    const load = useCallback(async () => (await read()).data, [read]);

    /** 套用清單並重讀每個帳號（後端限制 5 秒內不重讀）。/ Apply the list and re-read every account. */
    const sync = useCallback(
        async (quiet = false) => {
            if (!base) return;
            const mine = ++syncRun.current;
            const n = answers.current.take();
            setSyncing(true);
            try {
                const res = await apiFetch(`${base}/device-keys/sync`, { method: "POST" });
                const body = await readJson(res);
                if (current.current !== base) return;
                if (res.ok && body && typeof body === "object" && "view" in body) {
                    if (accept(n)) {
                        setData(body as DeviceKeys);
                        setStale(false);
                    }
                    // 同步途中發出的讀取（例如它自己的通知觸發的）可能是同步讀檔之前的樣子，不管先到後到都作廢，
                    // 同步完再讀一次。/ Reads sent during the sync (its own notification's, say) may predate its final read
                    // of the device: void them whichever arrives first, and read once more now that it is done.
                    answers.current.reset();
                    if ((await read()).status === "failed") {
                        // 讀不到：照變更後重讀失敗的方式鎖住並說出來（不然會無聲地一直鎖著）。
                        // Not read: lock and say so like a failed re-read after a change (else it stays locked silently).
                        setStale(true);
                        showError(t("keys.refreshFailed"));
                    }
                    onChanged?.();
                } else if (errorCode(body) === "device_offline") {
                    await load();
                } else if (!quiet) {
                    showError(deviceKeyError(res, body, t("keys.syncFailed")));
                }
            } catch (e) {
                if (!quiet) showError(e instanceof Error ? e.message : t("keys.syncFailed"));
            } finally {
                if (syncRun.current === mine) setSyncing(false);
            }
        },
        [accept, base, load, read, onChanged, showError, t]
    );

    useEffect(() => {
        setData(null);
        setNotFound(false);
        setLastRemoval(null);
        setRemovals(null);
        // 之前發出的讀取 / 同步都不算數了；這台要重新決定要不要自動同步（換台時不一定經過「關閉」）。
        // Nothing sent before counts any more; this device decides about the auto sync afresh (switching need not pass "closed").
        answers.current.reset();
        autoSynced.current = null;
        syncRun.current += 1;
        setSyncing(false);
        setStale(false);
        if (!base || tunnelId === null) return;
        let cancelled = false;
        setLoading(true);
        load().finally(() => !cancelled && setLoading(false));
        return () => {
            cancelled = true;
        };
    }, [base, load, tunnelId]);

    // 打開時自動檢查一次（太久沒讀過的話）：看這次打開後第一份套用的資料決定（第一個讀取可能被更新的蓋過）。
    // Check once on open when stale, decided by the first data applied after opening (the first read may be superseded).
    useEffect(() => {
        if (!data || tunnelId === null || data.tunnel.id !== tunnelId || autoSynced.current === tunnelId) return;
        autoSynced.current = tunnelId;
        if (!data.tunnel.online) return;
        const oldest = oldestCheck(data);
        if (oldest === null || Date.now() - oldest > STALE_MS) sync(true);
    }, [data, tunnelId, sync]);

    // 關掉再打開同一台時要能再自動檢查。/ Re-arm the auto check after the panel closes.
    useEffect(() => {
        if (tunnelId === null) autoSynced.current = null;
    }, [tunnelId]);

    const onEvent = useCallback(
        (msg: NotificationPayload) => {
            if (msg.tunnel_id === tunnelId || msg.tunnel_id === undefined) load();
        },
        [load, tunnelId]
    );
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.DEVICE_KEYS_UPDATED]: onEvent,
        [NOTIFICATION_ACTIONS.TUNNEL_USERNAMES_UPDATED]: onEvent,
        [NOTIFICATION_ACTIONS.TUNNEL_PERMISSION_UPDATED]: onEvent,
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: onEvent,
    });

    /** 共用：送出請求 → 成功用回應更新畫面，失敗顯示在地化錯誤。/ Shared request runner. */
    const run = useCallback(
        async (label: string, req: () => Promise<Response>, fallback: string) => {
            if (!base) return false;
            const at = base;
            const id = ++opId.current;
            const done = () => setBusyAt((b) => (b && b.id === id ? null : b));
            setBusyAt({ base: at, label, id });
            setChangingAt((m) => ({ ...m, [at]: (m[at] ?? 0) + 1 }));
            let sent = false;
            try {
                const res = await req();
                const body = await readJson(res);
                // 寫入送完了；之後鎖不鎖看重讀。/ The write is done; from here the lock follows the re-read.
                sent = true;
                done();
                setChangingAt((m) => ({ ...m, [at]: Math.max(0, (m[at] ?? 1) - 1) }));
                if (!res.ok) {
                    showError(deviceKeyError(res, body, fallback));
                    return false;
                }
                // 變更成功：外面（矩陣）一定要重讀，就算面板已經換台或關了。/ It went through: the page re-reads even if the panel moved on.
                onChanged?.(true);
                if (current.current !== base) return true;
                // 它完成前發出的讀取都不算數了，接著一律重讀：它自己的回應可能比另一個已經完成的變更還舊
                // （兩個變更重疊時），直接套用會把那個變更蓋掉（例如剛加的帳號）。重讀完之前一直鎖著。
                // Reads sent before it finished no longer count, and it always re-reads: its own answer may be older than
                // another change that already finished (overlapping changes), and applying it would undo that one (an
                // account just added, say). Locked until the re-read is in.
                answers.current.reset();
                const n = answers.current.take();
                setAwaitingAt((m) => ({ ...m, [at]: Math.max(m[at] ?? 0, n) }));
                if ((await read(n)).status === "failed") {
                    // 改了卻沒讀到新資料：畫面可能是舊的，先鎖住再說。/ Changed but not re-read: the screen may be old, so lock.
                    setStale(true);
                    showError(t("keys.refreshFailed"));
                }
                return true;
            } catch (e) {
                showError(e instanceof Error ? e.message : fallback);
                return false;
            } finally {
                // 重疊的操作：只清自己的標籤。/ Overlapping changes: clear only our own label.
                done();
                if (!sent) setChangingAt((m) => ({ ...m, [at]: Math.max(0, (m[at] ?? 1) - 1) }));
            }
        },
        [base, read, onChanged, showError, t]
    );

    const toggleMine = useCallback(
        (keyId: number, on: boolean) =>
            base &&
            run(
                `key:${keyId}`,
                () =>
                    on
                        ? apiFetch(`${base}/device-keys`, { method: "POST", body: JSON.stringify({ user_key_ids: [keyId] }) })
                        : apiFetch(`${base}/device-keys/${keyId}`, { method: "DELETE" }),
                t("keys.toggleFailed")
            ),
        [base, run, t]
    );

    const addAllMine = useCallback(
        (keyIds: number[]) =>
            base && keyIds.length > 0 && run("all", () => apiFetch(`${base}/device-keys`, { method: "POST", body: JSON.stringify({ user_key_ids: keyIds }) }), t("keys.toggleFailed")),
        [base, run, t]
    );

    /**
     * 照計畫把我的金鑰放上去（SSH config 對話框、指令速查）：沒在清單上的一次加、只裝到 config 用的帳號，帳號不夠的加寬。
     * Place my keys by a plan (SSH config dialog, command sheet): unlisted ones added for the config's accounts only,
     * listed ones with too few accounts widened.
     */
    const placeMine = useCallback(
        (plan: KeyPlan) => {
            if (!base || planIsEmpty(plan)) return false;
            const requests: (() => Promise<Response>)[] = [
                ...(plan.add.length > 0
                    ? [() => apiFetch(`${base}/device-keys`, { method: "POST", body: JSON.stringify({ user_key_ids: plan.add, accounts: plan.addAccounts }) })]
                    : []),
                ...plan.widen.map((w) => () => apiFetch(`${base}/device-keys/${w.keyId}`, { method: "PATCH", body: JSON.stringify({ accounts: w.accounts }) })),
            ];
            // 一個失敗就停在那個回應上（run 會顯示錯誤）。/ Stop at the first failure (run shows it).
            return run("all", async () => {
                let last: Response | null = null;
                for (const request of requests) {
                    last = await request();
                    if (!last.ok) break;
                }
                return last!;
            }, t("keys.toggleFailed"));
        },
        [base, run, t]
    );

    const removeEntry = useCallback(
        (keyId: number) => base && run(`entry:${keyId}`, () => apiFetch(`${base}/device-keys/${keyId}`, { method: "DELETE" }), t("keys.toggleFailed")),
        [base, run, t]
    );

    /** 這把金鑰只裝到這些帳號（null = 全部）。/ Limit a listed key to these accounts (null = all). */
    const setAccounts = useCallback(
        (keyId: number, accounts: number[] | null) =>
            base && run(`accounts:${keyId}`, () => apiFetch(`${base}/device-keys/${keyId}`, { method: "PATCH", body: JSON.stringify({ accounts }) }), t("keys.accounts.saveFailed")),
        [base, run, t]
    );

    /**
     * 把我的金鑰群組直接授予這台（或收回）；回應是群組清單，所以之後重抓這台的狀態。
     * Grant one of my key groups to this device directly (or revoke it); the reply is the group list, so reload.
     */
    const toggleGroup = useCallback(
        (groupId: number, on: boolean, grantId?: number) =>
            tunnelId !== null &&
            run(
                `group:${groupId}`,
                () =>
                    on
                        ? apiFetch(`/api/reverse/user/key-groups/${groupId}/grants`, { method: "POST", body: JSON.stringify({ tunnel_id: tunnelId, accounts: null }) })
                        : apiFetch(`/api/reverse/user/key-groups/${groupId}/grants/${grantId}`, { method: "DELETE" }),
                t("groups.saveFailed")
            ),
        [run, t, tunnelId]
    );

    const loadRemovals = useCallback(async () => {
        if (!base) return;
        try {
            const res = await apiFetch(`${base}/authorized-keys/removals`);
            const body = await readJson(res);
            if (res.ok && body && typeof body === "object") {
                const b = body as { retention_days: number; removals: KeyRemoval[] };
                setRemovals({ days: b.retention_days, items: b.removals });
            }
        } catch {
            /* keep the last list */
        }
    }, [base]);

    /** 把一次移除接回去。/ Put one removal back. */
    const restore = useCallback(
        async (ids: number[]) => {
            if (!base || ids.length === 0) return false;
            const at = base;
            const id = ++opId.current;
            setBusyAt({ base: at, label: "restore", id });
            let restored = 0;
            let skipped = 0;
            let account = "";
            let failed: string | null = null;
            try {
                for (const id of ids) {
                    const res = await apiFetch(`${base}/authorized-keys/restore/${id}`, { method: "POST" });
                    const body = await readJson(res);
                    if (!res.ok) {
                        failed = deviceKeyError(res, body, t("keys.undo.failed"));
                        break;
                    }
                    const r = body as { restored?: number; skipped?: number; username?: string } | null;
                    restored += r?.restored ?? 0;
                    skipped += r?.skipped ?? 0;
                    account = r?.username ?? account;
                }
            } catch (e) {
                failed = e instanceof Error ? e.message : t("keys.undo.failed");
            } finally {
                setBusyAt((b) => (b && b.id === id ? null : b));
            }
            await load();
            await loadRemovals();
            onChanged?.();
            if (failed) {
                showError(failed);
                return false;
            }
            setLastRemoval((l) => (l && l.ids.some((id) => ids.includes(id)) ? null : l));
            showSuccess(skipped > 0 ? t("keys.undo.restoredSkipped", { count: restored, skipped, account }) : t("keys.undo.restored", { count: restored, account }));
            return true;
        },
        [base, load, loadRemovals, onChanged, showError, showSuccess, t]
    );

    /** 從某個帳號移除一把不在清單上的金鑰。/ Remove a key that is not on the list from one account. */
    const removeLine = useCallback(
        (username: string, fingerprint: string) =>
            base &&
            run(
                `line:${username}:${fingerprint}`,
                () => apiFetch(`${base}/authorized-keys/remove`, { method: "POST", body: JSON.stringify({ username, fingerprint }) }),
                t("keys.row.removeFailed")
            ),
        [base, run, t]
    );

    /**
     * 一次移除很多把（帳號 → 指紋）：每個帳號一個請求、檔案只改寫一次；不能移的（服務金鑰 / 清單上的 / 已不在）後端會略過。
     * Bulk removal: one request per account, each rewriting the file once; the backend skips keys it must keep.
     */
    const removeLines = useCallback(
        async (groups: Map<string, string[]>) => {
            if (!base || groups.size === 0) return false;
            const at = base;
            const id = ++opId.current;
            setBusyAt({ base: at, label: "bulk", id });
            let keys = 0;
            let skipped = 0;
            let failed: string | null = null;
            const ids: number[] = [];
            const accounts: string[] = [];
            try {
                for (const [username, fingerprints] of groups) {
                    const res = await apiFetch(`${base}/authorized-keys/remove`, { method: "POST", body: JSON.stringify({ username, fingerprints }) });
                    const body = await readJson(res);
                    if (!res.ok) {
                        failed = deviceKeyError(res, body, t("keys.row.removeFailed"));
                        break;
                    }
                    const r = body as { keys?: number; skipped?: unknown[]; removal_id?: number | null } | null;
                    keys += r?.keys ?? 0;
                    skipped += r?.skipped?.length ?? 0;
                    if (typeof r?.removal_id === "number") {
                        ids.push(r.removal_id);
                        accounts.push(username);
                    }
                }
            } catch (e) {
                failed = e instanceof Error ? e.message : t("keys.row.removeFailed");
            } finally {
                setBusyAt((b) => (b && b.id === id ? null : b));
            }
            await load();
            onChanged?.();
            if (failed) showError(failed);
            // 成功的移除留在頁尾可以還原（不是會消失的 toast）。/ A successful removal stays in the footer with an undo.
            if (ids.length > 0) setLastRemoval({ ids, keys, accounts });
            else if (keys > 0 || !failed) showSuccess(skipped > 0 ? t("keys.rows.removedSkipped", { count: keys, skipped }) : t("keys.rows.removedToast", { count: keys }));
            return !failed;
        },
        [base, load, onChanged, showError, showSuccess, t]
    );

    const dismissRemoval = useCallback(() => setLastRemoval(null), []);

    /** 依賴目前來源的操作（直接加入）要先等：有變更還在跑，或變更後沒讀到新資料。/ Source-dependent actions wait. */
    const busy = busyAt && busyAt.base === base ? busyAt.label : null;
    const locked = !!base && ((changingAt[base] ?? 0) > 0 || (awaitingAt[base] ?? 0) > appliedSeq || stale);
    return { data, loading, notFound, busy, locked, syncing, load, sync, toggleMine, addAllMine, placeMine, removeEntry, setAccounts, toggleGroup, removeLine, removeLines, lastRemoval, dismissRemoval, removals, loadRemovals, restore };
}
