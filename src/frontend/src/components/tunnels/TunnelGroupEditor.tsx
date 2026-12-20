/**
 * 建立 / 編輯一個通道群組：名稱 + 挑通道（`MemberPicker`：已選的籤、7 條起有搜尋 / 分類 / 全選、分頁；在別組的會
 * 顯示「在 X」，勾了就移過來）。
 * Create or edit one tunnel group: a name plus the tunnel picker (`MemberPicker`: selected chips, search / buckets /
 * select all from 7 tunnels, pages; tunnels in another group say so and move here when ticked).
 */
import React, { useMemo, useState } from "react";
import { FolderPlus, Loader2, SquarePen } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { MemberPicker, type MemberItem } from "@/components/groups/MemberPicker";
import { SelectionGone } from "@/components/ui/selection-gone";
import { GroupMetaFields, useGroupMetaForm } from "@/components/groups/GroupMetaFields";
import { StatusDot } from "@/components/tunnels/TunnelStatus";
import { useShownSelection } from "@/hooks/useShownSelection";
import { useI18n } from "@/lib/i18n";
import { shownOnly } from "@/lib/shownSelection";
import { groupNameProblem, groupOf, MAX_GROUP_NAME, normalizeGroupName, sameIds, type GroupNameProblem } from "@/lib/groups";
import { keepUnseen, rebasePicks } from "@/lib/draft";
import type { TranslationKey } from "@/locales/en";
import type { GroupMeta, TunnelGroup } from "@/types/groups";
import type { Tunnel, TunnelHealth } from "@/types/tunnel";

export const NAME_PROBLEM: Record<Exclude<GroupNameProblem, null>, TranslationKey> = {
    empty: "groups.nameEmpty",
    tooLong: "groups.nameTooLong",
    taken: "groups.nameTaken",
};

export function TunnelGroupEditor({
    group,
    groups,
    tunnels,
    health,
    initialTunnelIds = [],
    onClose,
    onSubmit,
}: {
    /** null = 新增。/ null = a new group. */
    group: TunnelGroup | null;
    groups: TunnelGroup[];
    tunnels: Tunnel[];
    health: (t: Tunnel) => TunnelHealth;
    /** 新增時先勾好的通道。/ Tunnels ticked up front for a new group. */
    initialTunnelIds?: number[];
    onClose: () => void;
    /** 回傳名稱欄位的錯誤（null = 成功）。/ Returns the name field's error (null = saved). */
    onSubmit: (name: string, meta: GroupMeta, tunnelIds: number[], opened: number[]) => Promise<string | null>;
}) {
    const { t } = useI18n();
    const [name, setName] = useState(group?.name ?? "");
    // 群組記得的通道裡，已經刪掉或收回分享的不算：畫面上沒有它，送出去伺服器也不收（整個儲存會被拒絕）。
    // Tunnels the group remembers that were deleted or unshared since don't count: they are not on the screen, and the
    // server would refuse the whole save for them.
    const [ids, setIds] = useState<number[]>(() => {
        const stored = group?.tunnel_ids ?? initialTunnelIds;
        return tunnels.length > 0 ? shownOnly(stored, tunnels.map((tn) => tn.id)) : stored;
    });
    // 勾選對齊的成員清單（`base`）：一開始是打開時勾好的那些。視窗開著時這個群組的成員在別處變了（另一個分頁、CLI），就把
    // 人做過的勾選 / 取消重放在新的清單上（`rebasePicks`），`base` 換成新的——沒動過勾選的視窗跟著現況走，儲存時「成員有沒有
    // 動」跟 `base` 比：沒動就不送成員；動了，送出的那一組也包含別處剛加進來的。
    // The member list the ticks are aligned with (`base`): at first what was ticked on opening. When the group's
    // members change elsewhere while the editor is open (another tab, the CLI), the person's ticks and unticks are
    // replayed on the new list (`rebasePicks`) and `base` becomes it — an untouched editor follows what is there now,
    // and on save "did the members change" is judged against `base`: untouched, no member list is sent; changed, the
    // set sent includes what was just added elsewhere.
    const [base, setBase] = useState(ids);
    const live = group ? (tunnels.length > 0 ? shownOnly(group.tunnel_ids, tunnels.map((tn) => tn.id)) : group.tunnel_ids) : null;
    if (live && !sameIds(base, live)) {
        setIds(rebasePicks(ids, base, live));
        setBase(live);
    }
    // 空名稱只在按下儲存後才提示（不會一離開欄位、開始挑成員就變紅）；太長 / 重名打字時就提示。
    // An empty name is flagged only after Save (not when you leave the field to pick members); too long / taken show as you type.
    const [submitted, setSubmitted] = useState(false);
    const [serverError, setServerError] = useState<string | null>(null);
    const [saving, setSaving] = useState(false);
    const meta = useGroupMetaForm(group);
    const of = useMemo(() => groupOf(groups), [groups]);
    const names = useMemo(() => new Map(groups.map((g) => [g.id, g.name])), [groups]);

    const problem = groupNameProblem(name, groups, group?.id);
    const nameError = serverError ?? (problem && (submitted || problem !== "empty") ? t(NAME_PROBLEM[problem]) : undefined);
    const items = useMemo<MemberItem[]>(
        () =>
            [...tunnels]
                .sort((a, b) => a.host_friendly_name.localeCompare(b.host_friendly_name, undefined, { numeric: true, sensitivity: "base" }))
                .map((tn) => {
                    const g = of.get(tn.id);
                    return {
                        id: tn.id,
                        label: tn.host_friendly_name,
                        text: [tn.host_friendly_name, tn.description, String(tn.reverse_port), ...(tn.labels ?? [])],
                        group: g ?? null,
                        groupName: g !== undefined ? (names.get(g) ?? null) : null,
                        title: tn.host_friendly_name,
                        icon: <StatusDot health={health(tn)} />,
                    };
                }),
        [tunnels, of, names, health]
    );
    // 編輯器開著的時候通道不見了（刪除、收回分享）：從選取裡拿掉並說是哪一條。清單是空的 = 當作還沒讀到，不動。
    // A tunnel that goes away while the editor is open (deleted, unshared) leaves the selection and is named. An empty
    // list counts as not read yet: nothing is touched.
    const options = useMemo(() => (items.length > 0 ? items.map((i) => ({ id: i.id, name: i.label })) : null), [items]);
    const { gone } = useShownSelection(ids, setIds, options);

    const submit = async (e: React.FormEvent) => {
        e.preventDefault();
        setSubmitted(true);
        if (problem || !meta.valid) return;
        setSaving(true);
        // 群組裡、清單還沒讀到的成員照樣送回去（`keepUnseen`，#661）。/ Members the list has not shown yet go back as they are.
        const members = group?.tunnel_ids ?? [];
        const shownIds = tunnels.map((tn) => tn.id);
        const err = await onSubmit(normalizeGroupName(name), meta.value, keepUnseen(ids, members, shownIds), keepUnseen(base, members, shownIds));
        setSaving(false);
        // "" = 存不進去、已經用提示說了：視窗留著，打的東西不會不見。/ "" = refused and already said in a toast: the editor stays, nothing typed is lost.
        if (err !== null) setServerError(err || null);
        else onClose();
    };

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={group ? t("groups.edit") : t("groups.new")}
            description={t("groups.onlyYou")}
            icon={group ? <SquarePen /> : <FolderPlus />}
            size="xl"
            footer={
                <>
                    <Button variant="outline" onClick={onClose} disabled={saving}>{t("common.cancel")}</Button>
                    <Button type="submit" form="tunnel-group-form" disabled={saving || (submitted && !!problem) || !meta.valid}>
                        {saving && <Loader2 className="animate-spin" />} {t("common.save")}
                    </Button>
                </>
            }
        >
            <form id="tunnel-group-form" onSubmit={submit} className="space-y-5">
                <Field id="tunnel-group-name" label={t("groups.name")} required error={nameError}>
                    <Input
                        id="tunnel-group-name"
                        autoFocus
                        value={name}
                        maxLength={MAX_GROUP_NAME * 2}
                        onChange={(e) => {
                            setName(e.target.value);
                            setServerError(null);
                        }}
                        placeholder={t("groups.namePlaceholder")}
                    />
                </Field>
                <GroupMetaFields form={meta} idPrefix="tunnel-group" descriptionPlaceholder={t("groups.tunnel.descriptionPlaceholder")} />
                <MemberPicker items={items} selected={ids} onChange={setIds} current={group?.id ?? null} title={t("groups.tunnel.tunnels")} hint={t("groups.tunnel.moveHint")} />
                <SelectionGone gone={gone} />
            </form>
        </Modal>
    );
}
