/**
 * 我的通道群組（每個人自己的資料夾）：讀取、建立、編輯（名稱 / 說明 / 標籤 / 成員，一個請求）、刪除、排序、把一條通道換組。
 * 每次改動後端都回整份清單，直接換掉；換組先改畫面再送出，失敗就重抓。
 * My tunnel groups (personal folders): load, create, edit (name / description / labels / members, in one request), delete, reorder, move one tunnel.
 * Every write answers the whole list, which replaces ours; moving a tunnel updates the screen first.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { freshness } from "@/lib/freshness";
import { fromElsewhere, tabId } from "@/lib/tabId";
import { useReconnect } from "@/hooks/useKeySourcesFollow";
import { useNotificationWsStatus } from "@/components/layout/AppLayout";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/types/notification";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import type { GroupPatch } from "@/lib/groups";
import type { GroupMeta, GroupsReply, TunnelGroup } from "@/types/groups";

/** 寫入的結果：成功時有剛改到的群組，失敗時有錯誤訊息（`name` 欄位的錯另外給，表單顯示在欄位下）。 */
export interface GroupWrite<T> {
    ok: boolean;
    group: T | null;
    nameError?: string;
}

/** 後端的 `{field: [msg]}` 取第一句。/ First message of a `{field: [msg]}` error. */
export function fieldMessage(body: unknown, field: string): string | undefined {
    const v = (body as Record<string, unknown> | null)?.[field];
    if (Array.isArray(v) && v.length) return String(v[0]);
    return undefined;
}

export function useTunnelGroups() {
    const { t } = useI18n();
    const { showError } = useToast();
    const [groups, setGroups] = useState<TunnelGroup[]>([]);
    const [loaded, setLoaded] = useState(false);

    // 讀取照出發順序套用；寫入成功時之前發出的讀取都不算了（晚到的舊清單不會把剛改的群組蓋回去）——別處的變更現在也會
    // 觸發讀取，所以要有這個順序。同 `useKeyGroups`。
    // Reads apply in the order they started, and a successful write voids the reads sent before it (a late old list
    // never puts back a group just changed) — changes elsewhere trigger reads now, so the order matters. As `useKeyGroups`.
    const answers = useRef(freshness());
    // 讀不到的時候過一下再試（2 秒起、每次加倍、最多 30 秒）：不然畫面一直停在舊的分組，直到下一則通知——例如別的分頁剛把
    // 一台裝置換了組，那一次重讀卻失敗（#661）。讀到了、或已經有更新的讀取，就停。
    // When a read fails it is tried again a little later (from 2 s, doubling, at most 30 s): otherwise the screen keeps
    // the old grouping until the next notification — say another tab just moved a device and that re-read failed (#661).
    // It stops once a read gets through or a newer one is under way.
    const retry = useRef<ReturnType<typeof setTimeout> | null>(null);
    const retryIn = useRef(2000);
    const loadRef = useRef<() => Promise<boolean>>(async () => true);
    const mounted = useRef(true);
    /** 讀取；回答有沒有讀到（被更新的讀取取代也算）。/ Read; answers whether it got through (superseded counts). */
    const load = useCallback(async (): Promise<boolean> => {
        if (retry.current) {
            clearTimeout(retry.current);
            retry.current = null;
        }
        const n = answers.current.take();
        let ok = false;
        try {
            const res = await apiFetch("/api/reverse/tunnel-groups");
            const body = await readJson<GroupsReply<TunnelGroup>>(res);
            if (res.ok && body) {
                ok = true;
                if (answers.current.accept(n)) setGroups(body.groups);
            }
        } catch {
            /* 沒有群組就是一個平的列表；下面再試。/ Without groups the list is simply flat; tried again below. */
        } finally {
            setLoaded(true);
        }
        if (ok || !answers.current.wanted(n)) {
            retryIn.current = 2000;
            return true;
        }
        // 已經離開這一頁（元件卸載）就不再試；同時只有一個計時器。/ Not after the page is gone (unmounted); one timer at a time.
        if (!mounted.current) return false;
        if (retry.current) clearTimeout(retry.current);
        const wait = retryIn.current;
        retryIn.current = Math.min(wait * 2, 30000);
        retry.current = setTimeout(() => {
            retry.current = null;
            void loadRef.current();
        }, wait);
        return false;
    }, []);
    useEffect(() => {
        loadRef.current = load;
    }, [load]);
    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
            if (retry.current) clearTimeout(retry.current);
        };
    }, []);

    useEffect(() => {
        void load();
    }, [load]);
    // 別處改了通道群組（另一個分頁、CLI），或某條通道不再分享給我（它會離開我的群組）：重讀。
    // Tunnel groups changed elsewhere (another tab, the CLI), or a tunnel is no longer shared with me (it leaves my
    // group): read again.
    // 自己的寫入還在路上時收到的：寫入的回覆會讓更早發出的讀取作廢，而回覆本身可能比別處的變更舊，所以先記著，
    // 寫完再讀一次。
    // One that arrives while a write of our own is on its way: the write's reply voids reads sent before it, and the
    // reply itself may be older than the change elsewhere, so it is noted and read once the write is done.
    const writing = useRef(0);
    const missed = useRef(false);
    const follow = useCallback(() => {
        if (writing.current > 0) missed.current = true;
        else void load();
    }, [load]);
    // 通知的連線斷過又接上：中間的變更沒收到，重讀。/ The notification connection dropped and returned: changes in
    // between were missed, so read again.
    useReconnect(useNotificationWsStatus().isConnected, follow);
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.KEY_SOURCES_CHANGED]: (msg) => {
            if (msg.scope === "tunnel-groups" && fromElsewhere(msg, tabId())) follow();
        },
        // 通道不再分享給我、或被刪掉 / 改了：它會離開我的群組。/ A tunnel no longer shared with me, deleted or changed: it leaves my group.
        [NOTIFICATION_ACTIONS.TUNNEL_UNSHARED]: follow,
        [NOTIFICATION_ACTIONS.UPDATED_TUNNELS]: follow,
    });

    const write = useCallback(
        async (path: string, method: string, body?: unknown): Promise<GroupWrite<TunnelGroup>> => {
            writing.current += 1;
            try {
                const res = await apiFetch(path, { method, body: body === undefined ? undefined : JSON.stringify(body) });
                const reply = await readJson<GroupsReply<TunnelGroup>>(res);
                if (res.ok && reply) {
                    answers.current.reset();
                    setGroups(reply.groups);
                    return { ok: true, group: reply.group };
                }
                const nameError = fieldMessage(reply, "name");
                if (!nameError) showError(responseError(res, reply, t("groups.saveFailed")));
                return { ok: false, group: null, nameError };
            } catch (e) {
                showError(e instanceof Error ? e.message : t("groups.saveFailed"));
                return { ok: false, group: null };
            } finally {
                writing.current -= 1;
                if (writing.current === 0 && missed.current) {
                    missed.current = false;
                    void load();
                }
            }
        },
        [load, showError, t]
    );

    const create = useCallback((name: string, tunnelIds: number[] = [], meta?: GroupMeta) => write("/api/reverse/tunnel-groups", "POST", { name, tunnel_ids: tunnelIds, ...meta }), [write]);
    /** 只送有改的欄位；`tunnel_ids` = 順便把成員整組換掉（一個請求，後端全部檢查過才寫）。/ Sends only the fields that changed; `tunnel_ids` also replaces the members (one request, checked whole before it is written). */
    const update = useCallback((id: number, patch: GroupPatch<"tunnel_ids">) => write(`/api/reverse/tunnel-groups/${id}`, "PATCH", patch), [write]);
    const remove = useCallback((id: number) => write(`/api/reverse/tunnel-groups/${id}`, "DELETE"), [write]);

    const reorder = useCallback(
        async (ids: number[]) => {
            // 先照新順序排，回應再換成後端的。/ Show the new order at once; the reply replaces it.
            setGroups((prev) => ids.flatMap((id, position) => prev.filter((g) => g.id === id).map((g) => ({ ...g, position }))));
            const r = await write("/api/reverse/tunnel-groups/order", "PUT", { ids });
            if (!r.ok) void load();
            return r;
        },
        [load, write]
    );

    const moveTunnel = useCallback(
        async (tunnelId: number, groupId: number | null) => {
            setGroups((prev) =>
                prev.map((g) => {
                    const without = g.tunnel_ids.filter((id) => id !== tunnelId);
                    return { ...g, tunnel_ids: g.id === groupId ? [...without, tunnelId] : without };
                })
            );
            const r = await write(`/api/reverse/server/${tunnelId}/group`, "PUT", { group_id: groupId });
            if (!r.ok) void load();
            return r;
        },
        [load, write]
    );

    return { groups, loaded, load, create, update, remove, reorder, moveTunnel };
}
