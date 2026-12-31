/**
 * 個人群組（`/api/user/groups`）：自己做、只有自己看得到、只用來分享通道。每個寫入都回整份清單。
 * 清單照答案的順序（`useOrderedList`）：晚到的寫入回答不會蓋過更新的讀取。
 * Personal groups: made by you, seen only by you, used only for sharing tunnels. Every write answers the whole list,
 * applied in the order of the answers (`useOrderedList`): a late write answer never replaces a newer read.
 */
import { useState } from "react";
import { useOrderedList } from "@/hooks/useOrderedList";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS } from "@/lib/notificationActions";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useI18n } from "@/lib/i18n";
import { parseImpact, parsePersonalGroups, type Impact, type PersonalGroupList } from "@/lib/peopleGroups";

export interface PersonalGroupDraft {
    name?: string;
    description?: string;
    members?: number[];
}

export type PersonalPreviewBody = { members: number[] } | { delete: true };

/** 回答裡屬於清單的部分（不含 `created_id`）。/ The list part of an answer (without `created_id`). */
function listOf(p: PersonalGroupList): PersonalGroupList {
    return { groups: p.groups, member_of: p.member_of, users: p.users, can_share: p.can_share, limit: p.limit, max_members: p.max_members };
}

/** 回答看起來是一份群組清單。/ The answer looks like a group list. */
function validList(data: unknown): boolean {
    return !!data && typeof data === "object" && Array.isArray((data as { groups?: unknown }).groups);
}

/** `enabled` = 用得到才讀（分享視窗開著群組分頁）。/ Read only while it is needed (the share dialog on its Groups tab). */
export function usePersonalGroups(enabled: boolean, onChanged?: () => void) {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const [busy, setBusy] = useState(false);

    // 讀不到就留著現有的，下次打開再抓。/ A failed read keeps what is shown, fetched again next time.
    const groups = useOrderedList<PersonalGroupList | null>({
        initial: null,
        auto: enabled,
        read: async () => {
            const res = await apiFetch("/api/user/groups");
            if (!res.ok) return { ok: false };
            // 200 但內容壞了：讀不到，不是「沒有群組」。/ A 200 with a broken body is a failure, not "no groups".
            const data = await readJson(res);
            return validList(data) ? { ok: true, list: listOf(parsePersonalGroups(data)) } : { ok: false };
        },
    });
    const { load, write: ordered } = groups;

    // 有人退出我的群組：畫著它的地方都重讀。/ Somebody left a group of mine: read again wherever it is shown.
    useNotificationHandlers({
        [NOTIFICATION_ACTIONS.PERSONAL_GROUP_LEFT]: () => {
            if (enabled) void load();
        },
        [NOTIFICATION_ACTIONS.NOTICES_MISSED]: () => {
            if (enabled) void load();
        },
    });

    /** 寫入：成功時回答（整份清單）照順序放上去，回傳新建的 id（或 true）；失敗 = null。/ A write: its answer (the whole
     *  list) is applied in order; returns the created id (or true), null on failure. */
    const write = async (url: string, method: string, body: unknown, ok: string | null, failed: string): Promise<number | true | null> => {
        setBusy(true);
        try {
            return await ordered<number | true | null>(async () => {
                try {
                    const res = await apiFetch(url, { method, body: body === undefined ? undefined : JSON.stringify(body) });
                    const data = await readJson(res);
                    if (!res.ok) {
                        showError(responseError(res, data, failed));
                        return { ok: false, value: null };
                    }
                    const parsed = parsePersonalGroups(data);
                    if (ok) showSuccess(ok);
                    onChanged?.();
                    // 回答看不懂就不放，照規則重讀。/ An unreadable answer is not applied; the rule reads again.
                    return { ok: true, list: validList(data) ? listOf(parsed) : null, value: parsed.created_id ?? true };
                } catch (e) {
                    showError(e instanceof Error ? e.message : failed);
                    return { ok: false, value: null };
                }
            });
        } finally {
            setBusy(false);
        }
    };

    const create = (draft: PersonalGroupDraft) => write("/api/user/groups", "POST", draft, t("personalGroups.created", { name: draft.name ?? "" }), t("personalGroups.saveFailed"));
    const update = (id: number, draft: PersonalGroupDraft, quiet = false) =>
        write(`/api/user/groups/${id}`, "PATCH", draft, quiet ? null : t("personalGroups.saved"), t("personalGroups.saveFailed"));
    /** 成員的增減（只送差別，不蓋掉整份）。/ Add / remove members (only the difference is sent). */
    const members = (id: number, delta: { add?: number[]; remove?: number[] }) =>
        write(`/api/user/groups/${id}/members`, "POST", delta, t("personalGroups.saved"), t("personalGroups.saveFailed"));
    const remove = (id: number) => write(`/api/user/groups/${id}`, "DELETE", undefined, t("personalGroups.deleted"), t("personalGroups.deleteFailed"));

    const preview = async (id: number, body: PersonalPreviewBody): Promise<Impact | null> => {
        try {
            const res = await apiFetch(`/api/user/groups/${id}/preview`, { method: "POST", body: JSON.stringify(body) });
            const data = await readJson(res);
            if (!res.ok) {
                showError(responseError(res, data, t("impact.previewFailed")));
                return null;
            }
            return parseImpact(data);
        } catch (e) {
            showError(e instanceof Error ? e.message : t("impact.previewFailed"));
            return null;
        }
    };

    return { list: groups.data, busy, reload: load, create, update, members, remove, preview };
}
