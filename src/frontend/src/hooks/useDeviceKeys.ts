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
import { longFetch, LongRequestLost } from "@/lib/longFetch";
import { sourceStore } from "@/lib/sourceVersion";
import { useSourceVersion } from "@/hooks/useSourceVersion";
import { useWaits, type WaitsOf } from "@/hooks/useWaits";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import type { DeviceKeys, KeyRemoval } from "@/types/keys";
import { deviceKeyError, errorCode } from "@/lib/deviceKeyErrors";
import { planIsEmpty, type KeyPlan } from "@/lib/bulkSshConfig";
import { batches, MAX_REMOVE_BATCH } from "@/lib/keyRows";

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
/**
 * `freshnessOpts.opened` = 第幾次打開這台（每次打開都重讀一次、自動同步每次打開判斷一次）。資料記著它是在哪一版開始讀的：
 * 版本 = 打開次數 + 金鑰來源的共用版本（`lib/sourceVersion.ts`，金鑰區任何會改來源的寫入完成就加一）；還沒讀到最新一版、
 * 或有寫入在跑，依賴來源的操作都鎖著，版本一變就重讀。
 * `freshnessOpts.opened` = which opening of this device this is (each opening reads again; the auto sync is decided
 * once per opening). The data remembers which version its read started under: the version = openings + the shared
 * key-source version (`lib/sourceVersion.ts`, up by one whenever a write in the keys area that can change sources
 * succeeds); until a read under the latest version is in, or while a write runs, source-dependent actions stay locked,
 * and a new version reads again.
 *
 * `syncs`：外面也能同步這台裝置（矩陣）時，兩邊同一份「正在同步」：那邊按下去的還沒做完就打開面板，看得到它做到哪，也不會再排一次。
 * `syncs`: where this device can also be synced from outside (the matrix), both share what is being synced: opening the panel
 * before that one is done shows how far it is, and doesn't queue another.
 */
export function useDeviceKeys(tunnelId: number | null, onChanged?: (confirmed?: boolean) => void, { opened, syncs }: { opened: number; syncs?: WaitsOf<number> } = { opened: 0 }) {
    const shared = useSourceVersion();
    const version = opened + shared.version;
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
    /** 正在同步 / 重讀這台裝置，伺服器說它做到哪。/ A sync (apply + re-read) of this device is running, and how far the server says it is. */
    const own = useWaits<number>();
    const { waits, start } = syncs ?? own;
    const syncing = (tunnelId !== null && waits.get(tunnelId)) || null;
    // 這次打開（裝置 + 第幾次打開）已經判斷過自動同步了沒有。/ Whether this opening (device + count) decided the auto sync.
    const autoSynced = useRef<string | null>(null);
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
    const [stale, setStale] = useState(false);
    // 換了台之後的第一次讀取（顯示載入中）。/ The first read after switching devices (shows loading).
    const firstRead = useRef(true);
    // 資料是在哪一版開始讀的（-1 = 還沒有）；`versionNow` 給讀取出發時記下。/ The version the data's read started under.
    const [readVersion, setReadVersion] = useState(-1);
    const versionNow = useRef(version);
    useEffect(() => {
        versionNow.current = version;
    });
    /** 套用號碼 n 的回應（比已套用的新才算）。/ Apply answer n (only when newer than what is applied). */
    const accept = useCallback((n: number) => {
        if (!answers.current.accept(n)) return false;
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
        const v = versionNow.current;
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
                setReadVersion((r) => Math.max(r, v));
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
            if (!base || tunnelId === null) return;
            const n = answers.current.take();
            const v = versionNow.current;
            const { told, end } = start(tunnelId);
            try {
                const res = await longFetch<unknown>(`${base}/device-keys/sync`, { method: "POST" }, told);
                end();
                const { body } = res;
                if (current.current !== base) return;
                if (res.ok && body && typeof body === "object" && "view" in body) {
                    if (accept(n)) {
                        setData(body as DeviceKeys);
                        setStale(false);
                        setReadVersion((r) => Math.max(r, v));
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
                if (!quiet) showError(e instanceof LongRequestLost ? t("api.cutNoResult") : e instanceof Error ? e.message : t("keys.syncFailed"));
            } finally {
                end();
            }
        },
        [accept, base, tunnelId, start, load, read, onChanged, showError, t]
    );

    useEffect(() => {
        setData(null);
        setNotFound(false);
        setLastRemoval(null);
        setRemovals(null);
        // 之前發出的讀取 / 同步都不算數了；這台要重新決定要不要自動同步（換台時不一定經過「關閉」）。
        // Nothing sent before counts any more; this device decides about the auto sync afresh (switching need not pass "closed").
        answers.current.reset();
        removalAnswers.current.reset();
        setReadVersion(-1);
        setRemovalsFailed(false);
        autoSynced.current = null;
        setStale(false);
        // 讀取交給下面的版本 effect（同一個入口，打開時不會讀兩次）；這裡只記下「這台的第一次讀取要顯示載入中」。
        // The read is left to the version effect below (one entry, no double read on opening); this only marks that
        // this device's first read shows the loading state.
        firstRead.current = true;
    }, [base, tunnelId]);

    // 打開時自動檢查一次（太久沒讀過的話）：看這次打開後第一份套用的資料決定（第一個讀取可能被更新的蓋過）。
    // Check once on open when stale, decided by the first data applied after opening (the first read may be superseded).
    useEffect(() => {
        const thisOpening = `${tunnelId}:${opened}`;
        // 要用這次打開之後讀到的資料判斷（上次留下的舊資料可能說它還離線）。/ Judged on data read since this opening.
        if (!data || tunnelId === null || data.tunnel.id !== tunnelId || readVersion < version || autoSynced.current === thisOpening) return;
        autoSynced.current = thisOpening;
        // 上次打開時、或在矩陣裡開始的還在做：做完會重讀，不再排一次。/ One started when it was open before, or in the matrix, still runs: the data is read again at its end, so none is queued behind it.
        if (!data.tunnel.online || syncing) return;
        const oldest = oldestCheck(data);
        if (oldest === null || Date.now() - oldest > STALE_MS) sync(true);
    }, [data, tunnelId, opened, readVersion, version, syncing, sync]);

    // 版本變了（重新打開、別處改了東西）：重讀。/ A new version (reopened, changed elsewhere): read again.
    useEffect(() => {
        if (!base) return;
        const first = firstRead.current;
        firstRead.current = false;
        let cancelled = false;
        if (first) setLoading(true);
        void read()
            .then((r) => {
                // 讀不到：繼續鎖著並說出來（不然只是一直不能按）。/ Not read: stay locked and say so (else it just stays unusable).
                if (r.status === "failed") {
                    setStale(true);
                    showError(t("keys.refreshFailed"));
                }
            })
            .finally(() => {
                if (first && !cancelled) setLoading(false);
            });
        return () => {
            cancelled = true;
        };
    }, [base, version, read, showError, t]);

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
        /**
         * `changedSoFar`：一批好幾個請求時，到目前為止有沒有哪一個成功（最後一個失敗也要換版本，不然下一個動作會拿舊資料）。
         * `changedSoFar`: for a batch, whether any request has succeeded so far (a failing last one must still bump the
         * version, else the next action works from old data).
         */
        async (label: string, req: () => Promise<Response>, fallback: string, changedSoFar?: () => boolean) => {
            if (!base) return false;
            const at = base;
            const id = ++opId.current;
            const done = () => setBusyAt((b) => (b && b.id === id ? null : b));
            setBusyAt({ base: at, label, id });
            // 共用的寫入狀態（跨元件、跨卸載）：成功就換版本，版本一變大家各自重讀一次（這裡不再自己重讀，免得兩個讀取互相蓋）。
            // The shared write state (across components and unmounts): a success bumps the version and every view reads
            // again once on that (no extra read here — two reads stepped on each other).
            const endWrite = sourceStore.begin();
            let ended = false;
            const end = (changed: boolean) => {
                if (ended) return;
                ended = true;
                // 它完成前發出的讀取都不算數了（它們可能是改之前的樣子）。/ Reads sent before it finished no longer count.
                if (changed && current.current === at) answers.current.reset();
                endWrite(changed);
            };
            try {
                const res = await req();
                const body = await readJson(res);
                done();
                const changed = res.ok || (changedSoFar?.() ?? false);
                end(changed);
                // 變更成功：外面（矩陣）跟著版本重讀，就算面板已經換台或關了。/ It went through: the page follows the version.
                if (changed) onChanged?.(true);
                if (!res.ok) {
                    showError(deviceKeyError(res, body, fallback));
                    return false;
                }
                return true;
            } catch (e) {
                showError(e instanceof Error ? e.message : fallback);
                return false;
            } finally {
                // 重疊的操作：只清自己的標籤。/ Overlapping changes: clear only our own label.
                done();
                end(changedSoFar?.() ?? false);
            }
        },
        [base, onChanged, showError]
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
            let anyChanged = false;
            return run(
                "all",
                async () => {
                    let last: Response | null = null;
                    for (const request of requests) {
                        last = await request();
                        if (!last.ok) break;
                        anyChanged = true;
                    }
                    return last!;
                },
                t("keys.toggleFailed"),
                () => anyChanged
            );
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

    // 最近的移除也照出發順序、而且只給還開著的那台（不然另一台的紀錄會被拿去還原）。
    // Recent removals also apply in the order they started, and only to the device still open (else another device's
    // record would be restored here).
    const removalAnswers = useRef(freshness());
    const [removalsFailed, setRemovalsFailed] = useState(false);
    const loadRemovals = useCallback(async () => {
        if (!base) return;
        const n = removalAnswers.current.take();
        try {
            const res = await apiFetch(`${base}/authorized-keys/removals`);
            const body = await readJson(res);
            if (current.current !== base) return;
            // 只有讀到的才算數：較新的失敗不能把較舊的成功作廢。/ Only a good answer counts: a newer failure must not void an older success.
            if (res.ok && body && typeof body === "object") {
                if (!removalAnswers.current.accept(n)) return;
                const b = body as { retention_days: number; removals: KeyRemoval[] };
                setRemovals({ days: b.retention_days, items: b.removals });
                setRemovalsFailed(false);
                return;
            }
        } catch {
            /* handled below */
        }
        if (current.current === base && removalAnswers.current.wanted(n)) setRemovalsFailed(true);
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
            // 還原前發出的讀取不算數了（不然已還原的又會顯示成可以還原）；換了台就不動那一台的。
            // Reads sent before the restore no longer count (unless another device is open by now).
            if (current.current === base) {
                removalAnswers.current.reset();
                await loadRemovals();
            }
            onChanged?.();
            if (failed) {
                showError(failed);
                return false;
            }
            if (current.current === base) setLastRemoval((l) => (l && l.ids.some((id) => ids.includes(id)) ? null : l));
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
                // 一個請求最多 `MAX_REMOVE_BATCH` 把（後端的上限）：更多就分幾次送，每次是那個帳號的檔案一次改寫。
                // At most `MAX_REMOVE_BATCH` keys a request (the backend's limit): more go in several requests, each one
                // rewrite of that account's file.
                const requests = [...groups].flatMap(([username, all]) => batches(all, MAX_REMOVE_BATCH).map((fingerprints) => ({ username, fingerprints })));
                for (const { username, fingerprints } of requests) {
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
                        // 一個帳號分好幾批送時只列一次。/ An account sent in several batches is named once.
                        if (!accounts.includes(username)) accounts.push(username);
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
            if (ids.length > 0 && current.current === base) setLastRemoval({ ids, keys, accounts });
            else if (keys > 0 || !failed) showSuccess(skipped > 0 ? t("keys.rows.removedSkipped", { count: keys, skipped }) : t("keys.rows.removedToast", { count: keys }));
            return !failed;
        },
        [base, load, onChanged, showError, showSuccess, t]
    );

    const dismissRemoval = useCallback(() => setLastRemoval(null), []);

    /** 依賴目前來源的操作（直接加入）要先等：有變更還在跑，或變更後沒讀到新資料。/ Source-dependent actions wait. */
    const busy = busyAt && busyAt.base === base ? busyAt.label : null;
    const locked = !!base && (shared.writes > 0 || stale || readVersion < version);
    return { data, loading, notFound, busy, locked, removalsFailed, syncing, load, sync, toggleMine, addAllMine, placeMine, removeEntry, setAccounts, toggleGroup, removeLine, removeLines, lastRemoval, dismissRemoval, removals, loadRemovals, restore };
}

export type DeviceKeysState = ReturnType<typeof useDeviceKeys>;
