"use client";

/**
 * 金鑰區（`/tunnels/keys` 與它的子頁：我的金鑰、金鑰群組、裝置）共用的資料與視窗。放在 layout 裡，換子頁時不重抓、
 * 視窗狀態也不掉。金鑰詳細資訊與單台裝置面板是同一個檢視視窗（`?key=` / `?device=`，任何子頁都能開，`useInspector`）：
 * 從金鑰按某台裝置的「管理」會換成那台、上方有「← 這把金鑰」，瀏覽器上一頁也退得回來。新增與刪除確認各一份。
 * Data and dialogs shared by the keys area (`/tunnels/keys` and its sub-pages: your keys, key groups, devices).
 * Lives in the layout, so switching sub-pages neither refetches nor drops dialog state. Key details and the per-device
 * panel are one inspector (`?key=` / `?device=`, openable from any sub-page, `useInspector`): "Manage" on a key's
 * device switches to that device with "← this key" above it, and the browser's Back returns too. The add dialog and
 * the delete confirmation exist once.
 */
import React, { createContext, useCallback, useContext, useEffect, useState } from "react";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { AddKeyModal } from "@/components/keys/AddKeyModal";
import { DeviceKeysModal } from "@/components/keys/DeviceKeysModal";
import { KeyDetailsModal, type KeyDetailsTab } from "@/components/keys/KeyDetailsModal";
import { Modal, ModalShell } from "@/components/ui/Modal";
import { Callout } from "@/components/ui/callout";
import { Button } from "@/components/ui/button";
import { LoadFailed } from "@/components/ui/tapi-note";
import { KeyRound, Loader2 } from "lucide-react";
import { useInspector } from "@/hooks/useInspector";
import { entryFromParams } from "@/lib/inspector";
import { sourceStore } from "@/lib/sourceVersion";
import { useKeyLimits } from "@/hooks/useKeyLimits";
import { useKeysPage } from "@/hooks/useKeysPage";
import { useDeviceKeys } from "@/hooks/useDeviceKeys";
import { useKeyGroups } from "@/hooks/useKeyGroups";
import { useTunnelGroups } from "@/hooks/useTunnelGroups";
import { useKeyListFollow } from "@/hooks/useKeySourcesFollow";
import { useNotificationWsStatus } from "@/components/layout/AppLayout";
import { useI18n } from "@/lib/i18n";
import { useFeatures } from "@/hooks/useFeatures";
import type { UserKey } from "@/types/keys";

function useKeysAreaState() {
    const page = useKeysPage();
    // 金鑰群組（改動會裝 / 移除金鑰，所以重抓裝置矩陣）與通道群組（授予對象、矩陣分段）。
    // Key groups (writes move keys, so the device matrix is refetched) and tunnel groups (grant targets, matrix sections).
    const keyGroups = useKeyGroups(page.fetchDevices);
    const tunnelGroups = useTunnelGroups();
    // 別處（另一個分頁、CLI）改了金鑰或金鑰群組：金鑰清單重讀。來源版本由版面上的 `useKeySourcesFollow` 加一。
    // Keys or key groups changed elsewhere (another tab, the CLI): the key list reads again. The source version is
    // bumped by `useKeySourcesFollow` on the layout.
    const fetchKeys = page.fetchKeys;
    const { isConnected } = useNotificationWsStatus();
    useKeyListFollow(useCallback(() => void fetchKeys(), [fetchKeys]), isConnected);
    const [addOpen, setAddOpen] = useState(false);
    // 檢視視窗：開哪一把金鑰（先到哪一頁，清單上的「放到裝置」直接開「裝置」）或哪一台裝置。
    // The inspector: which key (and its tab — the list's "Put on devices" opens Devices) or which device is open.
    const inspector = useInspector();
    const { open: openEntry } = inspector;
    const openDetails = useCallback((id: number, tab: KeyDetailsTab = "overview") => openEntry({ kind: "key", id, tab }), [openEntry]);
    const openDevice = useCallback((tunnelId: number) => openEntry({ kind: "device", id: tunnelId, tab: null }), [openEntry]);
    const [deleting, setDeleting] = useState<UserKey | null>(null);
    // 站台對金鑰效期的規則（新增 / 續期的表單用）。/ The site's rule for key lifetimes (for the add / renew forms).
    const keyLimits = useKeyLimits();
    return { page, keyGroups, tunnelGroups, addOpen, setAddOpen, inspector, openDetails, openDevice, deleting, setDeleting, keyLimits };
}

type KeysArea = ReturnType<typeof useKeysAreaState>;

const Ctx = createContext<KeysArea | null>(null);

export function useKeysArea(): KeysArea {
    const v = useContext(Ctx);
    if (!v) throw new Error("useKeysArea outside KeysAreaProvider");
    return v;
}

function KeysAreaDialogs({ area }: { area: KeysArea }) {
    const { t } = useI18n();
    const { page, keyGroups, inspector, deleting, setDeleting, keyLimits } = area;
    // 網址帶著新增（`?add=`）時先處理新增，不同時開檢視視窗。/ An add from the URL (`?add=`) comes first; the inspector waits.
    const open = page.addRequest ? null : inspector.entry;
    // 關閉時內容留到動畫結束（不然卡片會空著淡出）。/ On close the content stays until the animation ends (else the card fades out empty).
    const openKey = open ? `${open.kind}:${open.id}:${open.tab ?? ""}` : null;
    const [last, setLast] = useState<{ key: string; entry: NonNullable<typeof open> } | null>(null);
    if (open && openKey && last?.key !== openKey) setLast({ key: openKey, entry: open });
    const shown = open ?? last?.entry ?? null;
    // 最後打開的那台裝置：它的資料與寫入狀態放在這裡（一直掛著），換到金鑰再退回來不會掉。
    // The device opened last: its data and write state live here (always mounted), so switching to a key and back keeps them.
    const [deviceFor, setDeviceFor] = useState<number | null>(null);
    if (open?.kind === "device" && open.id !== deviceFor) setDeviceFor(open.id);
    // 裝置資料的版本：每次（重新）打開一台加一、每次在金鑰詳細資訊存好一筆加一（可能換了群組）；面板讀到最新版之前，
    // 依賴來源的操作都鎖著。金鑰正在存的時候也鎖著。
    // The device data's version: up by one on every (re)opening of a device and on every save in key details (a group
    // may have changed); source-dependent actions stay locked until the panel has read the latest version, and while a
    // key is being saved.
    const openDeviceId = open?.kind === "device" ? open.id : null;
    const [openSeen, setOpenSeen] = useState<number | null>(null);
    const [openings, setOpenings] = useState(0);
    if (openDeviceId !== openSeen) {
        setOpenSeen(openDeviceId);
        if (openDeviceId !== null) setOpenings((n) => n + 1);
    }
    // 確定的變更由金鑰來源的版本帶動大家重讀；只有同步（不改來源）才在這裡重讀矩陣。
    // Confirmed changes make everyone read again through the key-source version; only a sync (no source change) re-reads the matrix here.
    const dk = useDeviceKeys(deviceFor, (confirmed) => void (confirmed ? undefined : page.fetchDevices()), { opened: openings });
    // 每次（重新）顯示一把金鑰的詳細資訊：先重讀金鑰清單與群組（別的分頁可能剛換了公鑰或群組），也讓裝置資料再讀一次；
    // 讀到之前直接加入先等。/ Each time a key's details come up: re-read the key list and groups first (another tab may
    // just have replaced the key or its group) and make the device data read again; direct adds wait until then.
    // 每次顯示一個號碼；只有這次讀到並套用了金鑰清單才解鎖（讀失敗就繼續鎖著，再試一次）。矩陣與群組跟著版本重讀。
    // A number per showing; only this showing's key list, read and applied, unlocks (a failed read keeps the lock and
    // tries once more). The matrix and groups follow the version.
    const openKeyId = open?.kind === "key" ? open.id : null;
    const [keySeen, setKeySeen] = useState<number | null>(null);
    const [keyCheck, setKeyCheck] = useState<{ id: number; seq: number } | null>(null);
    if (openKeyId !== keySeen) {
        setKeySeen(openKeyId);
        setKeyCheck((c) => (openKeyId === null ? null : { id: openKeyId, seq: (c?.seq ?? 0) + 1 }));
    }
    const fetchKeys = page.fetchKeys;
    const checkSeq = keyCheck?.seq ?? null;
    useEffect(() => {
        if (checkSeq === null) return;
        sourceStore.touch();
        void fetchKeys()
            .then((ok) => ok || fetchKeys())
            .then((ok) => {
                if (ok) setKeyCheck((c) => (c && c.seq === checkSeq ? null : c));
            });
    }, [checkSeq, fetchKeys]);
    // 現在真的開著的是哪一個（給晚到的回應判斷，不用它們被建立時的那一份）。/ What is really open now (for late answers).
    const openNow = React.useRef(open);
    useEffect(() => {
        openNow.current = open;
    });
    // `?add=`（`telepy keys add`）：打開先填好的新增視窗；「個人 SSH 金鑰」被關掉時不開（頁面上本來就有說明）。
    // `?add=` (`telepy keys add`) opens the prefilled add dialog; not while personal keys are turned off (the page says so).
    const keysOn = useFeatures().has("keys.personal");
    const request = page.addRequest;
    const { setAddOpen } = area;
    useEffect(() => {
        if (request && keysOn) setAddOpen(true);
    }, [request, keysOn, setAddOpen]);
    const details = shown?.kind === "key" ? (page.keys.find((k) => k.id === shown.id) ?? null) : null;
    // 裝置面板裡點了一把清單還沒有的金鑰（別的分頁剛加的）：重讀一次清單。/ A key the list does not have yet: re-read the list once.
    const missingKey = open?.kind === "key" && page.ready && !details ? open.id : null;
    // 讀了一次之後的結果：`ok` = 清單讀到了（還是沒有 = 真的不在）；讀失敗就給「再試一次」。離開那把金鑰就重來。
    // The re-read's outcome: `ok` = the list arrived (still absent = really gone); a failed read offers "Try again".
    // Leaving that key starts over.
    const asked = React.useRef<number | null>(null);
    // 每次重讀一個號碼：離開或再試一次就作廢舊的，晚到的失敗不會蓋掉現在這把的結果。
    // A number per re-read: leaving or Try again voids older ones, so a late failure never overwrites this key's result.
    const askSeq = React.useRef(0);
    const [refetched, setRefetched] = useState<{ id: number; ok: boolean } | null>(null);
    const [retries, setRetries] = useState(0);
    const refresh = page.refresh;
    const loadGroups = keyGroups.load;
    useEffect(() => {
        if (missingKey === null) {
            asked.current = null;
            askSeq.current += 1;
            return;
        }
        if (asked.current === missingKey) return;
        asked.current = missingKey;
        const mine = ++askSeq.current;
        // 群組也一起重讀（另一個分頁可能剛把它放進群組，不然編輯欄位會以為它不在任何群組）。
        // Groups too (another tab may just have put it in one; else the edit field thinks it is in none).
        void Promise.all([refresh(), loadGroups()]).then(([ok]) => {
            if (askSeq.current === mine) setRefetched({ id: missingKey, ok });
        });
    }, [missingKey, refresh, retries, loadGroups]);
    const retryMissing = () => {
        asked.current = null;
        setRefetched(null);
        setRetries((n) => n + 1);
    };
    // 打開表單時再讀一次站台的規則（管理員可能剛改）。/ Read the site's rule again when a form opens (an admin may just have changed it).
    // 內容裡的關閉 / 換頁只在真的開著時才算（關閉動畫中、晚回來的儲存結果不會又打開它或多退一步）。
    // Closing / tab changes from the content count only while really open (a save returning during the closing
    // animation neither reopens it nor goes back one more step).
    // 網址上還是這一個才關（瀏覽器上一頁剛退走、畫面還沒換時，晚到的儲存結果不會再多退一步）。
    // Close only while the URL still shows this one (a save landing right after Back, before the view changed, must not
    // go back one more step).
    const closeIfShown = (kind: "key" | "device", id: number) => {
        const now = entryFromParams(new URLSearchParams(window.location.search));
        if (openNow.current && now?.kind === kind && now.id === id) inspector.close();
    };
    const formOpen = area.addOpen || (open?.kind === "key" && details !== null);
    const reloadLimits = keyLimits.reload;
    useEffect(() => {
        if (formOpen) reloadLimits();
    }, [formOpen, reloadLimits]);
    const deletingOn = deleting ? (page.placements.get(deleting.id) ?? []).length : 0;
    // 「← 上一個」寫它的名字：金鑰名稱 / 裝置名稱（還沒讀到就寫編號）。/ "← previous" names it (the number until loaded).
    // 返回箭頭寫出是金鑰還是裝置（名字本身分不出來：natlee-macbook 可能是一把金鑰、也可能是一台裝置）。
    // The back arrow says key or device (a name alone does not: natlee-macbook can be a key or a device).
    const entryLabel = (e: NonNullable<typeof inspector.previous>) =>
        e.kind === "key"
            ? t("keys.inspector.backKey", { name: page.keys.find((k) => k.id === e.id)?.host_friendly_name ?? `#${e.id}` })
            : t("keys.inspector.backDevice", { name: page.devices.find((d) => d.tunnel_id === e.id)?.host_friendly_name ?? `#${e.id}` });
    return (
        <>
            {/* 網址帶來的新增（`?add=`）在第一次載完後才打開：之前還不知道有沒有裝置，視窗會先是一步、資料到了又變兩步。
                An add from the URL (`?add=`) opens once the first load is done: before it the devices are unknown, and the
                dialog would start with one step and turn into two when the data arrives. */}
            <AddKeyModal
                isOpen={area.addOpen && page.ready}
                onClose={() => {
                    area.setAddOpen(false);
                    if (request) page.clearAddRequest();
                }}
                devices={page.devices}
                keyGroups={keyGroups.groups}
                keyGroupsLoaded={keyGroups.loaded}
                tunnelGroups={area.tunnelGroups.groups}
                limits={keyLimits.limits}
                initial={request}
                onSubmit={async (k) => {
                    const ok = await page.addKey({ ...k, fromCli: request?.fromCli });
                    if (ok && k.groupIds && k.groupIds.length > 0) void keyGroups.load();
                    return ok;
                }}
            />

            {/* 一個檢視視窗輪流顯示金鑰與裝置：外框一直開著，換的只是裡面。/ One inspector shows a key or a device in turn: the frame stays, only the inside changes. */}
            <ModalShell
                open={open !== null}
                onClose={inspector.close}
                entry={shown ? `${shown.kind}:${shown.id}` : ""}
                back={inspector.previous ? { label: entryLabel(inspector.previous), onClick: inspector.back } : null}
            >
                {shown?.kind === "key" &&
                    (details ? (
                        <KeyDetailsModal
                            keyItem={details}
                            initialTab={shown.tab}
                            onTabChange={(tab) => openNow.current?.kind === "key" && openNow.current.id === shown.id && inspector.setTab({ kind: "key", id: shown.id, tab })}
                            limits={keyLimits.limits}
                            devices={page.devices}
                            pending={page.pending}
                            sourceLocked={page.devicesBehind || keyCheck?.id === shown.id}
                            onToggle={page.toggle}
                            onClose={() => closeIfShown("key", shown.id)}
                            keyGroups={keyGroups.groups}
                            keyGroupsLoaded={keyGroups.loaded}
                            onSave={async (k, patch) => {
                                const errors = await page.updateKey(k, patch);
                                if (errors === null && patch.group_ids !== undefined) void keyGroups.load();
                                return errors;
                            }}
                            onManageDevice={(d) => area.openDevice(d.tunnel_id)}
                        />
                    ) : (
                        // 還沒讀到（或已經不在了）：外框照樣開著，← / ✕ 都還能用。/ Not loaded yet (or gone): the frame stays, ← / ✕ still work.
                        <Modal isOpen onClose={inspector.close} title={`#${shown.id}`} icon={<KeyRound />} size="5xl" fixedHeight>
                            {page.loading || !page.ready || refetched?.id !== shown.id ? (
                                <p className="flex items-center gap-2 text-sm text-muted-foreground">
                                    <Loader2 size={16} className="animate-spin" aria-hidden /> {t("keys.loading")}
                                </p>
                            ) : refetched.ok ? (
                                <Callout tone="danger">{t("keys.details.notFound")}</Callout>
                            ) : (
                                <div className="flex flex-wrap items-center gap-3">
                                    <LoadFailed>{t("keys.fetchFailed")}</LoadFailed>
                                    <Button type="button" variant="outline" size="sm" onClick={retryMissing}>
                                        {t("deleteTunnel.retry")}
                                    </Button>
                                </div>
                            )}
                        </Modal>
                    ))}
                {shown?.kind === "device" && (
                    <DeviceKeysModal
                        key={shown.id}
                        tunnelId={shown.id}
                        dk={dk}
                        initialTab={shown.tab}
                        onTabChange={(tab) => openNow.current?.kind === "device" && openNow.current.id === shown.id && inspector.setTab({ kind: "device", id: shown.id, tab })}
                        onOpenKey={(keyId) => area.openDetails(keyId)}
                        onClose={() => closeIfShown("device", shown.id)}
                    />
                )}
            </ModalShell>

            <ConfirmDialog
                isOpen={!!deleting}
                onClose={() => setDeleting(null)}
                onConfirm={async () => {
                    if (deleting) await page.deleteKey(deleting);
                    setDeleting(null);
                }}
                title={t("keys.deleteTitle")}
                message={
                    deletingOn > 0
                        ? t("keys.deleteMessageDevices", { name: deleting?.host_friendly_name ?? "", count: deletingOn })
                        : t("keys.deleteMessage", { name: deleting?.host_friendly_name ?? "" })
                }
                confirmText={t("common.delete")}
                isDestructive
            />
        </>
    );
}

export function KeysAreaProvider({ children }: { children: React.ReactNode }) {
    const area = useKeysAreaState();
    return (
        <Ctx.Provider value={area}>
            {children}
            <KeysAreaDialogs area={area} />
        </Ctx.Provider>
    );
}
