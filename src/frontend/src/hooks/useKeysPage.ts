/**
 * SSH 金鑰頁邏輯：我的金鑰（含指紋 / 最後使用）、我能用的裝置 × 我的金鑰（裝置金鑰清單）、新增 / 刪除 / 改說明、
 * 勾選把金鑰放進某台裝置的清單、立即同步；`?device=<id>` 直接打開那台裝置的管理視窗；`?add=<公鑰>&name=…&from=cli`
 * 打開先填好的「新增金鑰」（`telepy keys add` 開的，使用者在這裡按下去——token 不能登記金鑰）。
 * Keys page: my keys, the device × key matrix (device key lists), add / delete / describe, toggling a key on a
 * device, sync now; `?device=<id>` opens that device's panel; `?add=<public key>&name=…&from=cli` opens the add
 * dialog prefilled (what `telepy keys add` opens: the person confirms it here — tokens can't register keys).
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { freshness } from "@/lib/freshness";
import { sourceFresh, sourceStore } from "@/lib/sourceVersion";
import { useSourceVersion } from "@/hooks/useSourceVersion";
import { useWaits } from "@/hooks/useWaits";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { longFetch, LongRequestLost } from "@/lib/longFetch";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import type { DeviceKeys, KeyDevice, UserKey } from "@/types/keys";
import { deviceKeyError } from "@/lib/deviceKeyErrors";
import { accountsFailed } from "@/lib/keyRows";
import { useOrderedList, type ListRead } from "@/hooks/useOrderedList";
import { patchById, removeById, upsertById } from "@/lib/listItems";

/** 金鑰可改的欄位(PATCH 只送有改的)。/ Editable key fields (PATCH sends only what changed). */
export type KeyPatch = Partial<{ host_friendly_name: string; key: string; description: string; expires_at: string | null; group_ids: number[] }>;
export type KeyPatchErrors = Partial<Record<keyof KeyPatch, string>>;

export interface NewKey {
    key: string;
    name: string;
    description: string;
    /** 建好後要放進哪些裝置的清單。/ Devices whose key list gets the new key. */
    deviceIds: number[];
    /** null = 不到期；undefined = 不送，讓伺服器用站台預設。/ null = never; undefined = omitted, the server applies the site default. */
    expiresAt?: string | null;
    /** 放進這些金鑰群組（它們授予的裝置都會裝上）。/ Put it in these key groups (it goes wherever they are given). */
    groupIds?: number[];
    /** `telepy keys add` 要的：成功時說可以回終端機了。/ Asked for by `telepy keys add`: the success toast says so. */
    fromCli?: boolean;
}

/** 網址帶來的「新增金鑰」請求（`?add=`）。/ An add-key request from the URL (`?add=`). */
export interface AddRequest {
    key: string;
    name: string;
    fromCli: boolean;
}

export function useKeysPage() {
    const { showSuccess, showError } = useToast();
    const { t } = useI18n();
    const router = useRouter();
    const pathname = usePathname();
    const searchParams = useSearchParams();

    const [devices, setDevices] = useState<KeyDevice[]>([]);
    const [loading, setLoading] = useState(true);
    /** 第一次載完了（金鑰與裝置都讀過一輪）。之前不知道有沒有金鑰、有沒有裝置。/ The first load finished (keys and devices were read once); before it nothing is known about either. */
    const [ready, setReady] = useState(false);
    /** 正在切換的 `${tunnelId}:${keyId}`。/ Cells being toggled. */
    const [pending, setPending] = useState<Set<string>>(new Set());
    /** 正在同步的裝置，伺服器說各做到哪；矩陣和單台面板同一份。/ The devices being synced, and how far the server says each is; one for the matrix and the device panel. */
    const syncs = useWaits<number>();
    const { start: startSync } = syncs;

    // 金鑰清單照伺服器答案的順序（`useOrderedList`，#734）：新增 / 改 / 刪除是寫入，答案是「怎麼改那一把」，跟讀取一起排
    // 順序——晚到的存檔回答曾把舊名稱蓋回去；新增的金鑰要在換版本之前就在清單上（群組清單會跟著重讀，它先看到新金鑰、金鑰
    // 清單卻還沒有，群組編輯器曾以為它不存在而把它拿掉）。讀不到只有在之後沒有更新的答案時才說。
    // The key list follows the order of the server's answers (`useOrderedList`, #734): adding / editing / deleting is a
    // write whose answer is a change to that key, ordered with the reads — a late save answer once put the old name
    // back; a new key must be in the list before the version changes (the group list re-reads with it, and seeing the
    // new key before the key list did, the group editor took it for gone and removed it). A failed read is reported
    // only while nothing newer was applied.
    const keyList = useOrderedList<UserKey[]>({
        initial: [],
        auto: false,
        read: async (): Promise<ListRead<UserKey[]>> => {
            const res = await apiFetch("/api/reverse/user/keys");
            if (!res.ok) return { ok: false };
            // 200 但內容壞了：讀不到，不是「沒有金鑰」。/ A 200 with a broken body is a failure, not "no keys".
            const body = await readJson<UserKey[]>(res);
            return Array.isArray(body) ? { ok: true, list: body } : { ok: false };
        },
        onReadError: (error) => showError(error ?? t("keys.fetchFailed")),
    });
    const keys = keyList.data;
    /** 讀金鑰清單；回答這次的答案有沒有真的放上畫面。/ Read the key list; answers whether this very answer was applied. */
    const fetchKeys = keyList.loadApplied;
    const { write: keysWrite } = keyList;

    // 矩陣的讀取也照出發順序：晚到的舊回應（例如變更前就發出的）不能把變更後的資料蓋回去。
    // The matrix's reads apply in the order they started: a late older answer (one sent before a change) cannot
    // put back the data from after the change.
    const deviceAnswers = useRef(freshness());
    // 矩陣資料是在金鑰來源的哪一版開始讀的；落後或有寫入在跑，依賴來源的操作（金鑰詳細資訊的直接加入、矩陣的勾選）都鎖著，
    // 版本一變就重讀（`lib/sourceVersion.ts`）。/ The key-source version the matrix data's read started under; behind, or
    // with a write running, source-dependent actions (key details' direct adds, matrix ticks) stay locked, and a new
    // version reads again (`lib/sourceVersion.ts`).
    const shared = useSourceVersion();
    const [devicesVersion, setDevicesVersion] = useState(-1);
    /** 讀矩陣；回答有沒有讀到（被更新的取代也算）。/ Read the matrix; answers whether it worked (superseded counts). */
    const fetchDevices = useCallback(async () => {
        const n = deviceAnswers.current.take();
        const v = sourceStore.get().version;
        try {
            const res = await apiFetch("/api/reverse/user/keys/devices");
            if (res.ok) {
                const body = await res.json();
                if (deviceAnswers.current.accept(n)) {
                    setDevices(body);
                    setDevicesVersion((a) => Math.max(a, v));
                }
                return true;
            }
        } catch {
            /* the matrix just stays as it was */
        }
        return !deviceAnswers.current.wanted(n);
    }, []);
    /**
     * 裝置面板改了東西之後重讀矩陣；讀不到就說（矩陣上的直接加入是照舊資料判斷的）。
     * Re-read the matrix after the device panel changed something, and say so when it fails (the matrix's direct adds
     * would be judged on old data).
     */
    const fetchDevicesAfterChange = useCallback(async () => {
        if (!(await fetchDevices())) showError(t("keys.refreshFailed"));
    }, [fetchDevices, showError, t]);
    // 金鑰來源換版本了（任何地方的寫入完成）：矩陣重讀，讀不到就說（不然只是一直鎖著）。
    // A new key-source version (a write finished anywhere): re-read the matrix and say so when that fails (else it just stays locked).
    const sharedVersion = shared.version;
    useEffect(() => {
        if (sharedVersion > 0) void fetchDevicesAfterChange();
    }, [sharedVersion, fetchDevicesAfterChange]);

    // 金鑰來源換版本了（任何地方的寫入完成）：矩陣重讀。/ A new key-source version (a write finished anywhere): re-read the matrix.

    // 回傳金鑰有沒有拿到（裝置矩陣失敗時維持原樣，不算失敗）。/ Answers whether the keys arrived (a failed matrix keeps its rows).
    const refresh = useCallback(async () => {
        setLoading(true);
        const [ok] = await Promise.all([fetchKeys(), fetchDevices()]);
        setLoading(false);
        setReady(true);
        return ok;
    }, [fetchKeys, fetchDevices]);

    useEffect(() => {
        refresh();
    }, [refresh]);

    // 通知可能一次來好幾則（同步完每台裝置各一則）：合併成一次重抓。
    // Notifications arrive in bursts (one per synced device); coalesce them into one refetch.
    const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
    const scheduleDevices = useCallback(() => {
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(fetchDevices, 250);
    }, [fetchDevices]);
    useEffect(() => () => {
        if (timer.current) clearTimeout(timer.current);
    }, []);
    useNotificationHandlers({
        // 分享 / 權限 / 帳號 / 通道本身的變動會改金鑰的來源（授予被收掉、能用的帳號變了）：由版面上的 `useKeySourcesFollow`
        // 把來源版本加一，這份矩陣跟著版本重讀，所以不列在這裡。/ Share, permission, account and tunnel changes alter key
        // sources (grants get dropped, usable accounts change): `useKeySourcesFollow` on the layout bumps the source
        // version and this matrix re-reads with it, so they are not listed here.
        [NOTIFICATION_ACTIONS.DEVICE_KEYS_UPDATED]: scheduleDevices,
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS]: scheduleDevices,
    });

    /** 金鑰 id → 在哪些裝置的清單上（含每個帳號的狀態）。/ Key id → devices whose list has it. */
    const placements = useMemo(() => {
        const map = new Map<number, { device: KeyDevice; targets: KeyDevice["keys"][number]["targets"] }[]>();
        for (const d of devices) {
            for (const k of d.keys) {
                const list = map.get(k.user_key_id) ?? [];
                list.push({ device: d, targets: k.targets });
                map.set(k.user_key_id, list);
            }
        }
        return map;
    }, [devices]);

    /** `track` = 自己算一筆寫入（新增金鑰時整批算一筆，由外面算）。/ `track` = counts as its own write (a key add counts the batch once). */
    const addToDevice = useCallback(async (tunnelId: number, keyIds: number[], track = true) => {
        const end = track ? sourceStore.begin() : () => {};
        try {
            const res = await apiFetch(`/api/reverse/server/${tunnelId}/device-keys`, { method: "POST", body: JSON.stringify({ user_key_ids: keyIds }) });
            end(res.ok);
            if (!res.ok) throw new Error(deviceKeyError(res, await readJson(res), t("keys.toggleFailed")));
        } finally {
            end(false);
        }
    }, [t]);

    const addKey = useCallback(
        async (k: NewKey): Promise<boolean> => {
            const end = sourceStore.begin();
            try {
                const added = await keysWrite<{ body: UserKey; failed: string[] } | null>(async () => {
                    const res = await apiFetch("/api/reverse/user/keys", {
                        method: "POST",
                        body: JSON.stringify({
                            key: k.key.trim(),
                            host_friendly_name: k.name.trim(),
                            description: k.description,
                            ...(k.expiresAt !== undefined ? { expires_at: k.expiresAt } : {}),
                            ...(k.groupIds && k.groupIds.length > 0 ? { group_ids: k.groupIds } : {}),
                        }),
                    });
                    const body = await readJson<UserKey>(res);
                    if (!res.ok || !body) {
                        end(false);
                        showError(responseError(res, body, t("keys.addFailed")));
                        return { ok: false, value: null };
                    }
                    const failed: string[] = [];
                    for (const id of k.deviceIds) {
                        try {
                            await addToDevice(id, [body.id], false);
                        } catch {
                            failed.push(devices.find((d) => d.tunnel_id === id)?.host_friendly_name ?? String(id));
                        }
                    }
                    return { ok: true, change: (prev) => upsertById(prev, body), value: { body, failed } };
                    // `fresh`：要重讀時等它讀完，版本才在新金鑰真的在清單上之後才換。/ `fresh`: when a re-read is due it is
                    // awaited, so the version changes only once the new key really is listed.
                }, { fresh: true });
                if (!added) return false;
                const { body, failed } = added;
                // 新增與放到各台算一筆寫入：寫入完成時新金鑰已經在清單上（有更新的答案先到時，等重讀帶來），才換一次版本
                // （不然放五台就重讀五次）。/ Adding and placing count as one write: when the write is done the new key is
                // listed (or, when something newer came first, the re-read brings it), and only then does the version
                // change once (not once per device).
                end(true);
                if (failed.length) showError(t("keys.addedButNotOn", { devices: failed.join(", ") }));
                else if (body.device_of?.length) showSuccess(t("keys.addedAlsoDevice", { name: body.device_of.map((d) => d.name).join(", ") }));
                else if (k.fromCli) showSuccess(t("keys.addedFromCli", { name: body.host_friendly_name }));
                else showSuccess(k.deviceIds.length ? t("keys.addedAndQueued", { count: k.deviceIds.length }) : t("keys.added"));
                return true;
            } catch (e) {
                end(false);
                showError(e instanceof Error ? e.message : t("keys.addFailed"));
                return false;
            }
        },
        [addToDevice, devices, keysWrite, showError, showSuccess, t]
    );

    const deleteKey = useCallback(
        async (key: UserKey): Promise<boolean> => {
            const end = sourceStore.begin();
            try {
                return await keysWrite<boolean>(async () => {
                    const res = await apiFetch(`/api/reverse/user/keys/${key.id}`, { method: "DELETE" });
                    end(res.ok);
                    if (!res.ok) {
                        showError(t("keys.deleteFailed"));
                        return { ok: false, value: false };
                    }
                    showSuccess(t("keys.deleted", { name: key.host_friendly_name }));
                    return { ok: true, change: (prev) => removeById(prev, key.id), value: true };
                });
            } catch (e) {
                end(false);
                showError(e instanceof Error ? e.message : t("keys.deleteFailed"));
                return false;
            }
        },
        [keysWrite, showError, showSuccess, t]
    );

    /**
     * 改名稱 / 公鑰 / 說明。回傳欄位錯誤(null = 成功):重複的公鑰翻成好懂的句子,其餘照後端文字。
     * 成功就換金鑰來源的版本,裝置矩陣跟著重讀。
     * Rename / replace key material / describe. Returns field errors (null on success): a duplicate key
     * gets a friendly sentence, anything else is shown verbatim. New key material re-syncs devices.
     */
    const updateKey = useCallback(
        async (key: UserKey, patch: KeyPatch): Promise<KeyPatchErrors | null> => {
            const end = sourceStore.begin();
            try {
                return await keysWrite<KeyPatchErrors | null>(async () => {
                    const res = await apiFetch(`/api/reverse/user/keys/${key.id}`, { method: "PATCH", body: JSON.stringify(patch) });
                    const body = await readJson<Record<string, unknown>>(res);
                    end(res.ok && !!body);
                    if (res.ok && body) {
                        showSuccess(t("keys.updated"));
                        const saved = body as unknown as UserKey;
                        return { ok: true, change: (prev) => patchById(prev, key.id, saved), value: null };
                    }
                    const errors: KeyPatchErrors = {};
                    for (const field of ["host_friendly_name", "key", "description", "expires_at"] as const) {
                        const v = body?.[field];
                        const msg = Array.isArray(v) ? String(v[0] ?? "") : typeof v === "string" ? v : "";
                        if (!msg) continue;
                        errors[field] =
                            field === "key" && msg.includes("already exists") ? t("keys.keyTaken")
                                : field === "key" && msg.includes("already used by a tunnel") ? t("keys.keyUsedElsewhere")
                                    : msg;
                    }
                    if (Object.keys(errors).length) return { ok: false, value: errors };
                    showError(responseError(res, body, t("keys.updateFailed")));
                    return { ok: false, value: {} };
                });
            } catch (e) {
                end(false);
                showError(e instanceof Error ? e.message : t("keys.updateFailed"));
                return {};
            }
        },
        [keysWrite, showError, showSuccess, t]
    );

    /** 勾選 / 取消：把我的金鑰放進或移出某台裝置的清單。/ Put a key on, or take it off, a device's list. */
    const toggle = useCallback(
        async (device: KeyDevice, key: UserKey, on: boolean) => {
            const cell = `${device.tunnel_id}:${key.id}`;
            setPending((s) => new Set(s).add(cell));
            try {
                if (on) {
                    await addToDevice(device.tunnel_id, [key.id]);
                } else {
                    const end = sourceStore.begin();
                    try {
                        const res = await apiFetch(`/api/reverse/server/${device.tunnel_id}/device-keys/${key.id}`, { method: "DELETE" });
                        end(res.ok);
                        if (!res.ok) throw new Error(deviceKeyError(res, await readJson(res), t("keys.toggleFailed")));
                    } finally {
                        end(false);
                    }
                }
            } catch (e) {
                showError(e instanceof Error ? e.message : t("keys.toggleFailed"));
            } finally {
                setPending((s) => {
                    const next = new Set(s);
                    next.delete(cell);
                    return next;
                });
            }
        },
        [addToDevice, showError, t]
    );

    const syncDevice = useCallback(
        async (device: KeyDevice) => {
            const { told, end } = startSync(device.tunnel_id);
            try {
                const res = await longFetch<DeviceKeys>(`/api/reverse/server/${device.tunnel_id}/device-keys/sync`, { method: "POST" }, told);
                end();
                // 同步做完了，不一定每個帳號都做成了。/ The sync ran to its end; that doesn't say every account came out right.
                const failed = res.ok && res.body ? accountsFailed(res.body) : 0;
                if (!res.ok) showError(deviceKeyError(res, res.body, t("keys.syncFailed")));
                else if (failed) showError(t("keys.syncedPartly", { device: device.host_friendly_name, count: failed }));
                else showSuccess(t("keys.synced", { device: device.host_friendly_name }));
                await fetchDevices();
            } catch (e) {
                showError(e instanceof LongRequestLost ? t("api.cutNoResult") : e instanceof Error ? e.message : t("keys.syncFailed"));
            } finally {
                end();
            }
        },
        [startSync, fetchDevices, showError, showSuccess, t]
    );

    // ?add=<公鑰>&name=…&from=cli：`telepy keys add` 開的。只拿第一行、限長度（網址是別人也能做的連結，按下去的仍是使用者）。
    // ?add=<public key>&name=…&from=cli from `telepy keys add`. First line only, length-capped (anyone can craft a link;
    // the person still has to confirm it).
    const addParam = searchParams.get("add");
    const nameParam = searchParams.get("name");
    const fromParam = searchParams.get("from");
    const addRequest = useMemo<AddRequest | null>(() => {
        const key = (addParam ?? "").split(/\r?\n/, 1)[0].trim().slice(0, 16384);
        if (!key) return null;
        return { key, name: (nameParam ?? "").trim().slice(0, 64), fromCli: fromParam === "cli" };
    }, [addParam, nameParam, fromParam]);
    const clearAddRequest = useCallback(() => {
        const params = new URLSearchParams(searchParams.toString());
        for (const k of ["add", "name", "from"]) params.delete(k);
        const qs = params.toString();
        router.replace(qs ? `${pathname}?${qs}` : pathname, { scroll: false });
    }, [pathname, router, searchParams]);

    return {
        keys,
        devices,
        loading,
        ready,
        placements,
        pending,
        syncs,
        addRequest,
        clearAddRequest,
        refresh,
        fetchKeys,
        followKeys: keyList.loadQuietly,
        fetchDevices,
        fetchDevicesAfterChange,
        /** 矩陣資料落後（或有寫入在跑）。/ The matrix data is behind (or a write is running). */
        devicesBehind: !sourceFresh(shared, devicesVersion),
        addKey,
        deleteKey,
        updateKey,
        toggle,
        syncDevice,
    };
}
