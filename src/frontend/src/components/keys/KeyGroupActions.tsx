/**
 * 金鑰群組的動作與共用零件（「金鑰群組」分頁的每張群組卡）：新增 / 編輯 / 刪除 / 授予的視窗與它們的狀態
 * （`useKeyGroupActions`）、群組的「⋯」選單、「金鑰群組怎麼運作」——三句話加上即時的
 * `KeyGroupFlow`（還沒有群組時用例子）。
 * Key group actions and shared parts (each group card on the Key groups tab):
 * the create / edit / delete / grant dialogs and their state (`useKeyGroupActions`), a group's "⋯" menu, and "How
 * key groups work" — three lines plus the live `KeyGroupFlow` (an
 * example until there is a group).
 */
import React, { useMemo, useState } from "react";
import { CircleHelp, KeyRound, Layers, MoreHorizontal, Send, SquarePen, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/ui/Modal";
import { SelectBox } from "@/components/ui/select-box";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { useToast } from "@/components/ui/Toast";
import { KeyGroupEditor } from "@/components/keys/KeyGroupEditor";
import { KeyGroupGrantDialog } from "@/components/keys/KeyGroupGrantDialog";
import { KeyGroupFlow } from "@/components/keys/KeyGroupFlow";
import { useI18n } from "@/lib/i18n";
import { groupPatch, keyGroupReach } from "@/lib/groups";
import { refOf, type TargetRef } from "@/lib/grantPlan";
import type { useKeyGroups } from "@/hooks/useKeyGroups";
import type { GroupMeta, KeyGroup, KeyGroupGrant, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

type KeyGroupsApi = ReturnType<typeof useKeyGroups>;

/** 群組的「⋯」選單（編輯 / 刪除），卡片與清單共用。/ A group's "⋯" menu (edit / delete), shared by cards and rows. */
export function GroupMenu({ name, onEdit, onDelete }: { name: string; onEdit: () => void; onDelete: () => void }) {
    const { t } = useI18n();
    return (
        <DropdownMenu>
            <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon-sm" aria-label={t("groups.menuAria", { name })} className="data-[state=open]:bg-accent">
                    <MoreHorizontal />
                </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-44">
                <DropdownMenuItem onClick={onEdit}>
                    <SquarePen /> {t("groups.edit")}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem variant="destructive" onClick={onDelete}>
                    <Trash2 /> {t("groups.delete")}
                </DropdownMenuItem>
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

function exampleData(t: (k: "groups.example.group" | "groups.example.tunnelGroup") => string) {
    const tg: TunnelGroup = { id: -10, name: t("groups.example.tunnelGroup"), description: "", labels: [], position: 0, tunnel_ids: [-1, -2], created_at: "" };
    const keys = [
        { id: -1, host_friendly_name: "MacBook", key_type: "ED25519", fingerprint: null },
        { id: -2, host_friendly_name: "ThinkPad", key_type: "ED25519", fingerprint: null },
    ] as UserKey[];
    const target = (status: string) => [{ username: "deploy", status, error: null }];
    const devices = [
        { tunnel_id: -1, host_friendly_name: "web-1", online: true, role: "owner", accounts: ["deploy", "ubuntu"], account_list: [], keys: [{ user_key_id: -1, accounts: null, targets: target("installed") }, { user_key_id: -2, accounts: null, targets: target("installed") }] },
        { tunnel_id: -2, host_friendly_name: "web-2", online: false, role: "owner", accounts: ["deploy"], account_list: [], keys: [] },
    ] as KeyDevice[];
    const group: KeyGroup = { id: -5, name: t("groups.example.group"), description: "", labels: [], key_ids: [-1, -2], grants: [{ id: -7, tunnel: null, tunnel_group: { id: -10, name: tg.name }, accounts: ["deploy"], created_at: "" }], created_at: "" };
    return { tg, keys, devices, group };
}

function KeyGroupsInfo({ open, onClose, groups, keys, tunnelGroups, devices }: { open: boolean; onClose: () => void; groups: KeyGroup[]; keys: UserKey[]; tunnelGroups: TunnelGroup[]; devices: KeyDevice[] }) {
    const { t } = useI18n();
    const [picked, setPicked] = useState<number | null>(null);
    const example = useMemo(() => exampleData(t), [t]);
    // 預設先看已經授予出去的那組（圖上才有東西）。/ Default to a group that is given somewhere (so the picture shows something).
    const group = groups.find((g) => g.id === picked) ?? groups.find((g) => g.grants.length > 0) ?? groups[0];
    return (
        <Modal isOpen={open} onClose={onClose} title={t("groups.info.title")} description={t("groups.info.description")} icon={<CircleHelp />} size="4xl">
            <div className="space-y-5">
                <ul className="grid items-start gap-2 sm:grid-cols-3">
                    {[
                        { icon: KeyRound, text: t("groups.info.step1") },
                        { icon: Send, text: t("groups.info.step2") },
                        { icon: Layers, text: t("groups.info.step3") },
                    ].map(({ icon: Icon, text }) => (
                        <li key={text} className="flex gap-2 rounded-xl bg-surface p-3 text-sm leading-relaxed text-foreground ring-1 ring-border">
                            <Icon size={16} className="mt-0.5 shrink-0 text-primary" aria-hidden />
                            <span>{text}</span>
                        </li>
                    ))}
                </ul>
                {group ? (
                    <section className="space-y-2">
                        <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm text-foreground">{t("groups.info.yours")}</span>
                            {groups.length > 1 && (
                                <SelectBox value={group.id} onValueChange={(v) => setPicked(Number(v))} aria-label={t("groups.info.pick")} className="w-56">
                                    {groups.map((g) => (
                                        <option key={g.id} value={g.id}>{g.name}</option>
                                    ))}
                                </SelectBox>
                            )}
                        </div>
                        <KeyGroupFlow group={group} keys={keys} tunnelGroups={tunnelGroups} devices={devices} />
                    </section>
                ) : (
                    <section className="space-y-2">
                        <p className="text-sm text-muted-foreground">{t("groups.example.caption")}</p>
                        <KeyGroupFlow group={example.group} keys={example.keys} tunnelGroups={[example.tg]} devices={example.devices} />
                    </section>
                )}
            </div>
        </Modal>
    );
}

/**
 * 群組的動作：打開新增 / 編輯 / 授予 / 刪除 / 說明視窗，以及收回一筆授予；`dialogs` 放在頁面裡一次。
 * Group actions: open the create / edit / grant / delete / info dialogs and revoke a grant; render `dialogs` once on the page.
 */
export function useKeyGroupActions({
    api,
    keys,
    tunnelGroups,
    devices,
    onRefused,
}: {
    api: KeyGroupsApi;
    keys: UserKey[];
    tunnelGroups: TunnelGroup[];
    devices: KeyDevice[];
    /** 儲存被拒絕：金鑰清單可能舊了，重讀（編輯器會把已經不在的從選取裡拿掉）。/ A save was refused: the key list may be old, re-read it (the editor then drops what is gone). */
    onRefused?: () => void;
}) {
    const { t } = useI18n();
    const { showSuccess } = useToast();
    const [editor, setEditor] = useState<{ group: KeyGroup | null } | null>(null);
    // 正在授予的群組；`initial` = 打開時先勾好的對象（從某筆授予的「改帳號…」來）。/ The group being given; `initial` = targets ticked on open (from a grant's "Change accounts…").
    const [granting, setGranting] = useState<{ group: KeyGroup; initial: TargetRef[] } | null>(null);
    const [deleting, setDeleting] = useState<KeyGroup | null>(null);
    const [info, setInfo] = useState(false);
    const revoke = async (g: KeyGroup, gr: KeyGroupGrant) => {
        const target = gr.tunnel_group?.name ?? gr.tunnel?.name ?? "";
        if ((await api.revoke(g.id, gr.id)).ok) showSuccess(t("groups.grant.removed", { group: g.name, target }));
    };

    const save = async (name: string, meta: GroupMeta, ids: number[], opened: number[]): Promise<string | null> => {
        const g = editor?.group;
        if (!g) {
            const r = await api.create(name, ids, meta);
            return r.ok ? null : (r.nameError ?? "");
        }
        // 名稱、說明、標籤與金鑰一個請求：後端全部檢查過才寫，不會名稱改了、金鑰卻沒存到。
        // Name, description, labels and keys in one request: the backend checks it whole before writing, so the name
        // is never changed while the keys were refused.
        // 成員有沒有動，跟編輯器打開時勾好的（`opened`）比：沒動就不送成員。/ Whether the members changed is judged
        // against what the editor opened with ticked (`opened`): untouched, no member list is sent.
        const patch = groupPatch(g, name, meta, { field: "key_ids", saved: opened, picked: ids });
        if (!patch) return null;
        const r = await api.update(g.id, patch);
        return r.ok ? null : (r.nameError ?? "");
    };
    const saveOrReload = async (name: string, meta: GroupMeta, ids: number[], opened: number[]): Promise<string | null> => {
        const err = await save(name, meta, ids, opened);
        if (err !== null) onRefused?.();
        return err;
    };

    const deletingReach = deleting ? keyGroupReach(deleting, tunnelGroups).length : 0;

    const dialogs = (
        <>
                {/* 成員用現在的群組（別處改了會跟上）；名稱 / 說明 / 標籤有沒有改，仍跟打開時的那份比。/ Members come from the group as it is now (a change elsewhere is followed); whether name / description / labels changed is still judged against the one it opened with. */}
                {editor && <KeyGroupEditor group={editor.group ? (api.groups.find((g) => g.id === editor.group?.id) ?? editor.group) : null} groups={api.groups} keys={keys} onClose={() => setEditor(null)} onSubmit={saveOrReload} />}
            {granting && (
                <KeyGroupGrantDialog
                    group={api.groups.find((g) => g.id === granting.group.id) ?? granting.group}
                    initial={granting.initial}
                    keys={keys}
                    tunnelGroups={tunnelGroups}
                    devices={devices}
                    onClose={() => setGranting(null)}
                    onSubmit={async (targets, accounts, places) => {
                        const r = await api.grant(granting.group.id, targets, accounts);
                        if (r.ok) {
                            const [only] = targets;
                            if (places === 1 && only) {
                                const name = "tunnel_group_id" in only ? tunnelGroups.find((g) => g.id === only.tunnel_group_id)?.name : devices.find((d) => d.tunnel_id === only.tunnel_id)?.host_friendly_name;
                                showSuccess(t("groups.grant.given", { group: granting.group.name, target: name ?? "" }));
                            } else showSuccess(t("groups.grant.givenMany", { group: granting.group.name, count: places }));
                        }
                        return r.ok;
                    }}
                />
            )}
            <ConfirmDialog
                isOpen={!!deleting}
                onClose={() => setDeleting(null)}
                onConfirm={async () => {
                    if (deleting) await api.remove(deleting.id);
                    setDeleting(null);
                }}
                title={t("groups.key.deleteTitle")}
                message={deleting ? t("groups.key.deleteMessage", { name: deleting.name, count: deletingReach }) : ""}
                confirmText={t("common.delete")}
                isDestructive
            />
            <KeyGroupsInfo open={info} onClose={() => setInfo(false)} groups={api.groups} keys={keys} tunnelGroups={tunnelGroups} devices={devices} />

        </>
    );
    return {
        create: () => setEditor({ group: null }),
        edit: (g: KeyGroup) => setEditor({ group: g }),
        grant: (g: KeyGroup, from?: KeyGroupGrant) => {
            const ref = from ? refOf(from) : null;
            setGranting({ group: g, initial: ref ? [ref] : [] });
        },
        remove: (g: KeyGroup) => setDeleting(g),
        info: () => setInfo(true),
        revoke: (g: KeyGroup, gr: KeyGroupGrant) => void revoke(g, gr),
        dialogs,
    };
}
