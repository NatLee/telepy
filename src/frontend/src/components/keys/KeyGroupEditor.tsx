/**
 * 建立 / 編輯金鑰群組：名稱 + 挑金鑰（`MemberPicker`：已選的籤、搜尋 / 分類 / 全選、分頁；一把金鑰可以在好幾組，
 * 也在別組的會寫「也在 X」，勾了只是多加進這組），金鑰再多視窗也不會變很長。
 * Create or edit a key group: a name plus the key picker (`MemberPicker`: selected chips, search / buckets / select
 * all, pages; a key may be in several groups — one also in another says "also in X", and ticking only adds it here
 * too), so many keys never make the dialog long.
 */
import React, { useMemo, useState } from "react";
import { KeyRound, Layers, Loader2 } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { MemberPicker, type MemberItem } from "@/components/groups/MemberPicker";
import { SelectionGone } from "@/components/ui/selection-gone";
import { GroupMetaFields, useGroupMetaForm } from "@/components/groups/GroupMetaFields";
import { NAME_PROBLEM } from "@/components/tunnels/TunnelGroupEditor";
import { useShownSelection } from "@/hooks/useShownSelection";
import { useI18n } from "@/lib/i18n";
import { shownOnly } from "@/lib/shownSelection";
import { groupNameProblem, MAX_GROUP_NAME, normalizeGroupName, sameIds } from "@/lib/groups";
import { keepUnseen, rebasePicks } from "@/lib/draft";
import type { GroupMeta, KeyGroup } from "@/types/groups";
import type { UserKey } from "@/types/keys";

export function KeyGroupEditor({
    group,
    groups,
    keys,
    onClose,
    onSubmit,
}: {
    group: KeyGroup | null;
    groups: KeyGroup[];
    keys: UserKey[];
    onClose: () => void;
    /** 回傳名稱欄位的錯誤（null = 成功）。`opened` = 打開時勾好的金鑰。/ Returns the name error (null = saved). `opened` = the keys ticked on opening. */
    onSubmit: (name: string, meta: GroupMeta, keyIds: number[], opened: number[]) => Promise<string | null>;
}) {
    const { t } = useI18n();
    const [name, setName] = useState(group?.name ?? "");
    // 群組記得、但已經不在你的金鑰裡的不算（畫面上沒有，伺服器也不收）。/ Keys the group remembers that are no longer yours don't count.
    const [ids, setIds] = useState<number[]>(() => {
        const stored = group?.key_ids ?? [];
        return keys.length > 0 ? shownOnly(stored, keys.map((k) => k.id)) : stored;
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
    const live = group ? (keys.length > 0 ? shownOnly(group.key_ids, keys.map((k) => k.id)) : group.key_ids) : null;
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
    // 每把金鑰也在哪些別的群組（多對多）。/ The other groups each key is in too (many-to-many).
    const othersOf = useMemo(() => {
        const m = new Map<number, string[]>();
        for (const g of groups) if (g.id !== group?.id) for (const k of g.key_ids) m.set(k, [...(m.get(k) ?? []), g.name]);
        return m;
    }, [groups, group?.id]);
    const problem = groupNameProblem(name, groups, group?.id);
    const nameError = serverError ?? (problem && (submitted || problem !== "empty") ? t(NAME_PROBLEM[problem]) : undefined);
    const items = useMemo<MemberItem[]>(
        () =>
            [...keys]
                .sort((a, b) => a.host_friendly_name.localeCompare(b.host_friendly_name, undefined, { numeric: true, sensitivity: "base" }))
                .map((k) => {
                    const others = othersOf.get(k.id) ?? [];
                    return {
                        id: k.id,
                        label: k.host_friendly_name,
                        text: [k.host_friendly_name, k.fingerprint, k.comment, k.key_type, ...others],
                        group: null,
                        groupName: null,
                        title: k.fingerprint ?? undefined,
                        icon: <KeyRound size={14} className="shrink-0 text-muted-foreground" aria-hidden />,
                        meta: (
                            <span className="flex shrink-0 items-center gap-2 text-xs text-muted-foreground">
                                {others.length > 0 && <span className="max-w-[12rem] truncate" title={others.join(", ")}>{t("groups.key.alsoIn", { names: others.join(", ") })}</span>}
                                <span className="font-mono">{k.key_type ?? "?"}</span>
                            </span>
                        ),
                    };
                }),
        [keys, othersOf, t]
    );
    // 金鑰在編輯器開著時被刪了（另一個分頁）：清單重讀後從選取裡拿掉並說是哪一把。空清單 = 還沒讀到，不動。
    // A key deleted while the editor is open (another tab) leaves the selection once the list is re-read, and is
    // named. An empty list counts as not read yet.
    const options = useMemo(() => (items.length > 0 ? items.map((i) => ({ id: i.id, name: i.label })) : null), [items]);
    const { gone } = useShownSelection(ids, setIds, options);

    const submit = async (e: React.FormEvent) => {
        e.preventDefault();
        setSubmitted(true);
        if (problem || !meta.valid) return;
        setSaving(true);
        // 群組裡、清單還沒讀到的成員照樣送回去（`keepUnseen`，#661）。/ Members the list has not shown yet go back as they are.
        const members = group?.key_ids ?? [];
        const shownIds = keys.map((k) => k.id);
        const err = await onSubmit(normalizeGroupName(name), meta.value, keepUnseen(ids, members, shownIds), keepUnseen(base, members, shownIds));
        setSaving(false);
        if (err !== null) setServerError(err || null);
        else onClose();
    };

    return (
        <Modal
            isOpen
            onClose={onClose}
            title={group ? t("groups.key.editTitle") : t("groups.key.newTitle")}
            description={t("groups.key.fieldHint")}
            icon={<Layers />}
            size="xl"
            footer={
                <>
                    <Button variant="outline" onClick={onClose} disabled={saving}>{t("common.cancel")}</Button>
                    <Button type="submit" form="key-group-form" disabled={saving || (submitted && !!problem) || !meta.valid}>
                        {saving && <Loader2 className="animate-spin" />} {t("common.save")}
                    </Button>
                </>
            }
        >
            <form id="key-group-form" onSubmit={submit} className="space-y-5">
                <Field id="key-group-name" label={t("groups.name")} required error={nameError}>
                    <Input
                        id="key-group-name"
                        autoFocus
                        value={name}
                        maxLength={MAX_GROUP_NAME * 2}
                        onChange={(e) => {
                            setName(e.target.value);
                            setServerError(null);
                        }}
                        placeholder={t("groups.example.group")}
                    />
                </Field>
                <GroupMetaFields form={meta} idPrefix="key-group" descriptionPlaceholder={t("groups.key.descriptionPlaceholder")} />
                <MemberPicker items={items} selected={ids} onChange={setIds} current={group?.id ?? null} title={t("groups.key.keys")} hint={t("groups.key.moveHint")} showFree={false} />
                <SelectionGone gone={gone} />
            </form>
        </Modal>
    );
}
