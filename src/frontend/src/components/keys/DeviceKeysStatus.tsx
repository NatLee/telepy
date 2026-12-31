/**
 * 裝置金鑰視窗（`DeviceKeysModal`）每一頁都在的零件：頂端狀態列（是否同步完成、上次檢查、唯一的「立即同步」）、
 * 「金鑰去哪」視窗、頁尾的「已移除 N 把 — 還原」，以及「最近的移除」分頁。
 * The parts of the device keys panel (`DeviceKeysModal`) that are not rows: the status bar on every tab (in sync or
 * not, last check, the single "sync now"), the "where keys go" dialog, the footer's "Removed N keys — Undo", and the
 * Recent removals tab.
 */
import { useEffect, useState } from "react";
import {
    CircleAlert,
    CircleCheck,
    CircleDashed,
    Clock3,
    Info,
    Loader2,
    RefreshCw,
    Trash2,
    Undo2,
    WifiOff,
    X,
} from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { LoadFailed } from "@/components/ui/tapi-note";
import { SelectBox } from "@/components/ui/select-box";
import { Chip, SectionHeading } from "@/components/ui/section";
import { ServerWait } from "@/components/flow/ServerWait";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { formatRelativeTime } from "@/lib/relativeTime";
import { oldestCheck, type LastRemoval } from "@/hooks/useDeviceKeys";
import type { DeviceKeys, KeyRemoval } from "@/types/keys";
import { accountsFailed } from "@/lib/keyRows";
import { isHere, sourceOfMyKey } from "@/lib/keySource";
import type { Wait } from "@/lib/waits";
import { KeyReachDiagram } from "./KeyReachDiagram";
import { keyReach } from "@/lib/keyReach";

/** 「多久前檢查」：伺服器時間可能比瀏覽器快一點，未來的時間一律當成現在。
 *  "Checked … ago"; the server clock may run slightly ahead, so future times count as now. */
export function ago(at: string | number, now: number, locale: string) {
    const ms = typeof at === "number" ? at : Date.parse(at);
    return formatRelativeTime(new Date(Math.min(ms, now)).toISOString(), locale, now);
}

/** 每 15 秒重畫一次，讓「幾秒前檢查」跟著走。/ Re-render every 15 s so "checked … ago" stays current. */
export function useNow(ms: number) {
    const [now, setNow] = useState(() => Date.now());
    useEffect(() => {
        const id = setInterval(() => setNow(Date.now()), ms);
        return () => clearInterval(id);
    }, [ms]);
    return now;
}

/** 「最近的移除」分頁：7 天內的移除，每筆可還原。/ The "Recent removals" tab: the last 7 days, each restorable. */
export function RemovalsPanel({
    removals,
    failed,
    busy,
    online,
    onRestore,
    now,
}: {
    removals: { days: number; items: KeyRemoval[] } | null;
    /** 讀不到（還沒有清單時說出來，不要一直轉圈）。/ The read failed (said while there is no list, instead of spinning forever). */
    failed: boolean;
    busy: string | null;
    online: boolean;
    onRestore: (id: number) => void;
    now: number;
}) {
    const { t, locale } = useI18n();
    return (
        <section className="space-y-3">
            <SectionHeading title={t("keys.undo.recent")} description={t("keys.undo.recentHint", { days: removals?.days ?? 7 })} />
            {!removals && failed ? (
                <LoadFailed>{t("keys.undo.loadFailed")}</LoadFailed>
            ) : !removals ? (
                <p className="flex items-center gap-2 text-sm text-muted-foreground"><Loader2 size={14} className="animate-spin" aria-hidden /> {t("keys.loading")}</p>
            ) : removals.items.length === 0 ? (
                <p className="rounded-xl border border-dashed border-border px-4 py-4 text-center text-sm text-muted-foreground">{t("keys.undo.none", { days: removals.days })}</p>
            ) : (
                <ul className="divide-y divide-border/70 rounded-xl ring-1 ring-inset ring-border">
                    {removals.items.map((r) => (
                        <li key={r.id} className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5">
                            <span className="min-w-0">
                                <span className="block text-sm text-foreground">{t("keys.undo.item", { keys: r.keys, account: r.username })}</span>
                                <span className="block text-xs text-muted-foreground">
                                    {ago(r.removed_at, now, locale)} · {t("keys.undo.by", { user: r.removed_by })}
                                </span>
                            </span>
                            {r.restored_at ? (
                                <Chip tone="success"><CircleCheck aria-hidden /> {t("keys.undo.restoredAt")}</Chip>
                            ) : (
                                <Button size="xs" variant="outline" disabled={busy === "restore" || !online} onClick={() => onRestore(r.id)}>
                                    <Undo2 /> {t("keys.undo.restore")}
                                </Button>
                            )}
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );
}

/** 「金鑰去哪」：選一把在清單上的金鑰，看它在這台裝置會進哪些帳號、哪個檔案。/ The placement flow for this device. */
export function PlacementDialog({ d, isOpen, onClose }: { d: DeviceKeys; isOpen: boolean; onClose: () => void }) {
    const { t } = useI18n();
    // 這台有的金鑰（直接加入或群組授予），各自實際涵蓋的帳號。/ Keys here by either source, with what they cover.
    const listed = d.my_keys.map((k) => ({ ...k, source: sourceOfMyKey(k, d.account_ids) })).filter((k) => isHere(k.source));
    const [keyId, setKeyId] = useState<number | null>(null);
    const key = listed.find((k) => k.id === keyId) ?? listed[0] ?? null;
    return (
        <Modal isOpen={isOpen} onClose={onClose} title={t("keys.place.title")} description={t("keys.place.subtitle")} icon={<Info />} size="4xl" footer={<Button variant="outline" onClick={onClose}>{t("common.close")}</Button>}>
            {key ? (
                <div className="space-y-3">
                    {listed.length > 1 && (
                        <label className="flex items-center gap-2 text-sm text-muted-foreground">
                            {t("keys.place.pickKey")}
                            <SelectBox value={String(key.id)} onValueChange={(v) => setKeyId(Number(v))} className="h-8 max-w-xs">
                                {listed.map((k) => (
                                    <option key={k.id} value={k.id}>{k.name}</option>
                                ))}
                            </SelectBox>
                        </label>
                    )}
                    {/* 已到期的金鑰不在任何帳號上，不畫成裝好了。/ An expired key is on no account: not drawn as installed. */}
                    {key.expired ? (
                        <Callout tone="info">{t("keys.place.expired")}</Callout>
                    ) : (
                        <KeyReachDiagram
                            keyName={key.name}
                            deviceName={d.tunnel.host_friendly_name}
                            map={keyReach({ keyId: key.id, direct: key.in_list, directAccounts: key.accounts, groups: key.via_groups ?? [], allowed: d.account_ids, view: d.view.accounts })}
                        />
                    )}
                    {d.platform?.windows && <Callout tone="info">{t("keys.place.adminFileTip")}</Callout>}
                </div>
            ) : (
                <Callout tone="info">{t("keys.place.noKeys")}</Callout>
            )}
        </Modal>
    );
}

/** 頂端狀態列：一句話說明現況 + 唯一的同步按鈕（+ 資訊、最近的移除）。/ The fixed status bar with the one sync action. */
export function StatusBar({ d, syncing, onSync, now, onInfo }: { d: DeviceKeys; syncing: Wait | null; onSync: () => void; now: number; onInfo: () => void }) {
    const { t, locale } = useI18n();
    const rows = d.view.accounts.flatMap((a) => a.rows);
    const pending = rows.filter((r) => r.state === "pending" || r.state === "removing").length;
    const failed = accountsFailed(d);
    const oldest = oldestCheck(d);
    let tone: "success" | "warning" | "danger" | "muted" = "success";
    let icon = <CircleCheck size={16} aria-hidden />;
    let text: string;
    if (!d.tunnel.online) {
        tone = pending ? "warning" : "muted";
        icon = <WifiOff size={16} aria-hidden />;
        text = pending ? t("keys.device.statusOfflinePending", { count: pending }) : t("keys.device.statusOffline");
    } else if (failed) {
        tone = "danger";
        icon = <CircleAlert size={16} aria-hidden />;
        text = t("keys.device.statusFailed", { count: failed });
    } else if (pending) {
        tone = "warning";
        icon = <Clock3 size={16} className="animate-pulse" aria-hidden />;
        text = t("keys.device.statusPending", { count: pending });
    } else if (oldest === null) {
        tone = "muted";
        icon = <CircleDashed size={16} aria-hidden />;
        text = t("keys.device.statusNotChecked");
    } else {
        text = t("keys.device.statusUpToDate", { when: ago(oldest, now, locale) });
    }
    return (
        <div>
            <div className="flex flex-wrap items-center justify-between gap-2">
                <p
                    role="status"
                    className={cn(
                        "flex min-w-0 items-center gap-2 text-sm",
                        tone === "success" && "text-success",
                        tone === "warning" && "text-warning",
                        tone === "danger" && "text-destructive",
                        tone === "muted" && "text-muted-foreground"
                    )}
                >
                    {icon}
                    <span className="min-w-0">{text}</span>
                </p>
                <span className="flex flex-wrap items-center gap-1">
                    <Button size="sm" variant="ghost" onClick={onInfo} title={t("keys.place.open")} aria-label={t("keys.place.open")}>
                        <Info /> <span className="hidden sm:inline">{t("keys.place.open")}</span>
                    </Button>
                    <Button size="sm" variant="outline" onClick={onSync} disabled={!!syncing || !d.tunnel.online} title={t("keys.device.syncHint")}>
                        <RefreshCw className={cn(syncing && "animate-spin")} /> {t("keys.matrix.syncNow")}
                    </Button>
                </span>
            </div>
            {/* 自己一列：換掉上面那一句的話，窄螢幕上剛按下的按鈕會跑掉。/ A row of its own: in place of the sentence above it would push the button just pressed away on a narrow screen. */}
            <ServerWait what="keySync" wait={syncing} className="pt-2 text-sm" />
        </div>
    );
}

/** 頁尾的「已移除 N 把 — 還原」：留著直到還原、關閉或下一次移除。/ The footer's inline undo. */
export function UndoBar({ last, busy, online, onUndo, onDismiss }: { last: LastRemoval; busy: string | null; online: boolean; onUndo: () => void; onDismiss: () => void }) {
    const { t } = useI18n();
    return (
        <span role="status" className="mr-auto flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 rounded-md bg-surface px-2.5 py-1.5 ring-1 ring-inset ring-border">
            <Trash2 size={14} className="shrink-0 text-muted-foreground" aria-hidden />
            <span className="text-sm text-foreground">{t("keys.undo.removed", { count: last.keys, account: last.accounts.join(", ") })}</span>
            <Button size="xs" variant="outline" disabled={busy === "restore" || !online} onClick={onUndo}>
                {busy === "restore" ? <Loader2 className="animate-spin" /> : <Undo2 />} {t("keys.undo.button")}
            </Button>
            <Button size="xs" variant="ghost" onClick={onDismiss} aria-label={t("keys.undo.dismiss")} title={t("keys.undo.dismiss")}>
                <X />
            </Button>
        </span>
    );
}
