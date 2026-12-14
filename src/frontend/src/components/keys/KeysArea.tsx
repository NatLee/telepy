"use client";

/**
 * 金鑰區（`/tunnels/keys` 與它的子頁：我的金鑰、金鑰群組、裝置）共用的資料與視窗。放在 layout 裡，換子頁時不重抓、
 * 視窗狀態也不掉；新增 / 詳細資訊 / 刪除確認 / 單台裝置面板（`?device=<id>`，任何子頁都能開）各只有一份。
 * Data and dialogs shared by the keys area (`/tunnels/keys` and its sub-pages: your keys, key groups, devices).
 * Lives in the layout, so switching sub-pages neither refetches nor drops dialog state; the add / details / delete
 * dialogs and the per-device panel (`?device=<id>`, openable from any sub-page) exist once.
 */
import React, { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { AddKeyModal } from "@/components/keys/AddKeyModal";
import { DeviceKeysModal } from "@/components/keys/DeviceKeysModal";
import { KeyDetailsModal, type KeyDetailsTab } from "@/components/keys/KeyDetailsModal";
import { useKeyLimits } from "@/hooks/useKeyLimits";
import { useKeysPage } from "@/hooks/useKeysPage";
import { useKeyGroups } from "@/hooks/useKeyGroups";
import { useTunnelGroups } from "@/hooks/useTunnelGroups";
import { useI18n } from "@/lib/i18n";
import { useFeatures } from "@/hooks/useFeatures";
import type { UserKey } from "@/types/keys";

function useKeysAreaState() {
    const page = useKeysPage();
    // 金鑰群組（改動會裝 / 移除金鑰，所以重抓裝置矩陣）與通道群組（授予對象、矩陣分段）。
    // Key groups (writes move keys, so the device matrix is refetched) and tunnel groups (grant targets, matrix sections).
    const keyGroups = useKeyGroups(page.fetchDevices);
    const tunnelGroups = useTunnelGroups();
    const groupNameOf = useMemo(() => {
        const m = new Map<number, string>();
        for (const g of keyGroups.groups) for (const k of g.key_ids) m.set(k, g.name);
        return m;
    }, [keyGroups.groups]);
    const [addOpen, setAddOpen] = useState(false);
    // 詳細資訊開哪一把、先到哪一頁（清單上的「放到裝置」直接開「裝置」）。/ Which key's details, and the tab to open on (the list's "Put on devices" opens Devices).
    const [details, setDetails] = useState<{ id: number; tab: KeyDetailsTab } | null>(null);
    const openDetails = useCallback((id: number, tab: KeyDetailsTab = "overview") => setDetails({ id, tab }), []);
    const closeDetails = useCallback(() => setDetails(null), []);
    const [deleting, setDeleting] = useState<UserKey | null>(null);
    // 站台對金鑰效期的規則（新增 / 續期的表單用）。/ The site's rule for key lifetimes (for the add / renew forms).
    const keyLimits = useKeyLimits();
    return { page, keyGroups, tunnelGroups, groupNameOf, addOpen, setAddOpen, details, openDetails, closeDetails, deleting, setDeleting, keyLimits };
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
    const { page, keyGroups, details: open, closeDetails, deleting, setDeleting, keyLimits } = area;
    // `?add=`（`telepy keys add`）：打開先填好的新增視窗；「個人 SSH 金鑰」被關掉時不開（頁面上本來就有說明）。
    // `?add=` (`telepy keys add`) opens the prefilled add dialog; not while personal keys are turned off (the page says so).
    const keysOn = useFeatures().has("keys.personal");
    const request = page.addRequest;
    const { setAddOpen } = area;
    useEffect(() => {
        if (request && keysOn) setAddOpen(true);
    }, [request, keysOn, setAddOpen]);
    const details = page.keys.find((k) => k.id === open?.id) ?? null;
    // 打開表單時再讀一次站台的規則（管理員可能剛改）。/ Read the site's rule again when a form opens (an admin may just have changed it).
    const formOpen = area.addOpen || details !== null;
    const reloadLimits = keyLimits.reload;
    useEffect(() => {
        if (formOpen) reloadLimits();
    }, [formOpen, reloadLimits]);
    const deletingOn = deleting ? (page.placements.get(deleting.id) ?? []).length : 0;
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
                limits={keyLimits.limits}
                initial={request}
                onSubmit={async (k) => {
                    const ok = await page.addKey({ ...k, fromCli: request?.fromCli });
                    if (ok && k.groupId) void keyGroups.load();
                    return ok;
                }}
            />

            <KeyDetailsModal
                keyItem={details}
                initialTab={open?.tab}
                limits={keyLimits.limits}
                devices={page.devices}
                pending={page.pending}
                onToggle={page.toggle}
                onClose={closeDetails}
                keyGroups={keyGroups.groups}
                onSave={async (k, patch) => {
                    const errors = await page.updateKey(k, patch);
                    if (errors === null && patch.group_id !== undefined) void keyGroups.load();
                    return errors;
                }}
                onManageDevice={(d) => {
                    closeDetails();
                    page.openDevice(d.tunnel_id);
                }}
            />

            <DeviceKeysModal tunnelId={page.openDeviceId} onClose={() => page.openDevice(null)} onChanged={(confirmed) => void (confirmed ? page.fetchDevicesAfterChange() : page.fetchDevices())} />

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
