/**
 * 金鑰區的「金鑰群組」子頁內容：每組一張卡（或清單的一列，卡片 / 清單跟著帳號走）（裡面的金鑰、授予給哪裡、幾把 → 幾台），新增 / 編輯 / 刪除 / 授予，
 * 以及 info 按鈕打開的「金鑰群組怎麼運作」——三句話加上即時的 `KeyGroupFlow`（還沒有群組時用例子）。
 * The keys area's "Key groups" sub-page: one card per group (or a list row; card / list follows the account) (its keys, where it is given, keys → devices), with
 * create / edit / delete / grant, and the info button's "How key groups work": three lines plus the live
 * `KeyGroupFlow` (an example until there is a group).
 */
import React, { useMemo, useState } from "react";
import { CircleHelp, Info, KeyRound, Layers, MoreHorizontal, Plus, Send, SquarePen, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ViewToggle } from "@/components/ui/ViewToggle";
import { useViewMode } from "@/hooks/useViewMode";
import { Modal } from "@/components/ui/Modal";
import { SelectBox } from "@/components/ui/select-box";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Chip } from "@/components/ui/section";
import { TunnelLabels } from "@/components/tunnels/TunnelTags";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { useToast } from "@/components/ui/Toast";
import { KeyGroupEditor } from "@/components/keys/KeyGroupEditor";
import { KeyGroupGrantDialog } from "@/components/keys/KeyGroupGrantDialog";
import { GrantAccounts, GrantTarget, KeyGroupFlow } from "@/components/keys/KeyGroupFlow";
import { useI18n } from "@/lib/i18n";
import { groupPatch, keyGroupReach } from "@/lib/groups";
import type { useKeyGroups } from "@/hooks/useKeyGroups";
import type { GroupMeta, KeyGroup, KeyGroupGrant, TunnelGroup } from "@/types/groups";
import type { KeyDevice, UserKey } from "@/types/keys";

type KeyGroupsApi = ReturnType<typeof useKeyGroups>;

/** 卡片先顯示幾個金鑰籤、幾筆授予。/ Key chips and grants a card shows before folding the rest. */
const CHIPS_SHOWN = 6;
const GRANTS_SHOWN = 3;

/** 群組的「⋯」選單（編輯 / 刪除），卡片與清單共用。/ A group's "⋯" menu (edit / delete), shared by cards and rows. */
function GroupMenu({ name, onEdit, onDelete }: { name: string; onEdit: () => void; onDelete: () => void }) {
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

function KeyGroupCard({
    group,
    keys,
    tunnelGroups,
    devices,
    onEdit,
    onDelete,
    onGrant,
    onRevoke,
}: {
    group: KeyGroup;
    keys: UserKey[];
    tunnelGroups: TunnelGroup[];
    devices: KeyDevice[];
    onEdit: () => void;
    onDelete: () => void;
    onGrant: () => void;
    onRevoke: (g: KeyGroupGrant) => void;
}) {
    const { t } = useI18n();
    const [allGrants, setAllGrants] = useState(false);
    const members = keys.filter((k) => group.key_ids.includes(k.id));
    const reached = keyGroupReach(group, tunnelGroups).filter((r) => devices.some((d) => d.tunnel_id === r.tunnelId)).length;
    // 群組很大時卡片不跟著長：金鑰籤與授予先各顯示幾個。/ Big groups keep the card short: a few key chips and grants first.
    const shownKeys = members.length > CHIPS_SHOWN + 1 ? members.slice(0, CHIPS_SHOWN) : members;
    const restKeys = members.slice(shownKeys.length);
    const grants = allGrants || group.grants.length <= GRANTS_SHOWN + 1 ? group.grants : group.grants.slice(0, GRANTS_SHOWN);
    return (
        <article className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4 shadow-card">
            <header className="flex items-center gap-2">
                <Layers size={16} className="shrink-0 text-muted-foreground" aria-hidden />
                <h3 className="min-w-0 flex-1 truncate text-base text-foreground" title={group.name}>{group.name}</h3>
                <GroupMenu name={group.name} onEdit={onEdit} onDelete={onDelete} />
            </header>
            {(group.description || group.labels.length > 0) && (
                <div className="-mt-1.5 space-y-1.5">
                    {group.description && <p className="line-clamp-3 whitespace-pre-line text-sm text-muted-foreground" title={group.description}>{group.description}</p>}
                    <TunnelLabels labels={group.labels} />
                </div>
            )}
            <div className="flex flex-wrap gap-1.5">
                {members.length === 0 ? (
                    <span className="text-sm text-muted-foreground">{t("groups.key.noKeys")}</span>
                ) : (
                    <>
                        {shownKeys.map((k) => (
                            <Chip key={k.id} className="max-w-full" title={k.fingerprint ?? ""}>
                                <KeyRound aria-hidden /> <span className="truncate">{k.host_friendly_name}</span>
                            </Chip>
                        ))}
                        {restKeys.length > 0 && (
                            <Chip title={restKeys.map((k) => k.host_friendly_name).join(", ")} className="text-muted-foreground">
                                {t("groups.key.moreKeys", { count: restKeys.length })}
                            </Chip>
                        )}
                    </>
                )}
            </div>
            <div className="space-y-1.5">
                <p className="text-xs text-muted-foreground">{t("groups.key.goesTo")}</p>
                {group.grants.length === 0 ? (
                    <p className="text-sm text-muted-foreground">{t("groups.key.nowhere")}</p>
                ) : (
                    <ul className="flex flex-col gap-1">
                        {grants.map((g) => {
                            const target = g.tunnel_group?.name ?? g.tunnel?.name ?? "";
                            return (
                                <li key={g.id} className="flex min-w-0 items-center gap-2 rounded-lg bg-surface px-2 py-1.5 ring-1 ring-inset ring-border">
                                    <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1">
                                        <GrantTarget grant={g} tunnelGroups={tunnelGroups} />
                                        <GrantAccounts accounts={g.accounts} />
                                    </span>
                                    <Button
                                        variant="ghost"
                                        size="icon-xs"
                                        className="shrink-0 text-muted-foreground hover:text-destructive"
                                        onClick={() => onRevoke(g)}
                                        aria-label={t("groups.grant.remove", { group: group.name, target })}
                                        title={t("groups.grant.remove", { group: group.name, target })}
                                    >
                                        <X />
                                    </Button>
                                </li>
                            );
                        })}
                        {grants.length < group.grants.length && (
                            <li>
                                <Button variant="ghost" size="xs" className="text-primary hover:text-primary" onClick={() => setAllGrants(true)}>
                                    {t("groups.key.moreGrants", { count: group.grants.length - grants.length })}
                                </Button>
                            </li>
                        )}
                    </ul>
                )}
            </div>
            <footer className="mt-auto flex flex-wrap items-center gap-2 border-t border-border pt-3">
                <span className="text-xs text-muted-foreground">{t("groups.key.summary", { keys: members.length, devices: reached })}</span>
                <Button variant="outline" size="sm" className="ml-auto" onClick={onGrant}>
                    <Send /> {t("groups.grant.add")}
                </Button>
            </footer>
        </article>
    );
}

/**
 * 清單檢視的一列：名稱、裡面的金鑰（前幾把 + 「還有 N 把」）、授予給哪裡（前兩筆 + 「還有 N 筆」，可直接收回）、
 * 幾把 → 幾台、動作。容器夠寬（`@4xl`）時排成欄位，窄的時候疊成幾行。
 * A row of the list view: name, its keys (the first few + "N more"), where it is given (the first two + "N more",
 * revocable in place), keys → devices, actions. Columns from a wide container (`@4xl`), stacked lines below that.
 */
function KeyGroupRow({ group, keys, tunnelGroups, devices, onEdit, onDelete, onGrant, onRevoke }: Parameters<typeof KeyGroupCard>[0]) {
    const { t } = useI18n();
    const [allGrants, setAllGrants] = useState(false);
    const members = keys.filter((k) => group.key_ids.includes(k.id));
    const reached = keyGroupReach(group, tunnelGroups).filter((r) => devices.some((d) => d.tunnel_id === r.tunnelId)).length;
    const names = members.map((k) => k.host_friendly_name);
    const grants = allGrants || group.grants.length <= 3 ? group.grants : group.grants.slice(0, 2);
    return (
        <li className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-3 gap-y-1.5 px-3 py-2.5 @4xl:grid-cols-(--kg-cols) @4xl:items-center @4xl:px-4">
            <div className="flex min-w-0 items-center gap-2">
                <Layers size={16} className="shrink-0 text-muted-foreground" aria-hidden />
                <span className="truncate text-[0.9375rem] text-foreground" title={group.name}>{group.name}</span>
            </div>
            <div className="flex shrink-0 items-center gap-1 @4xl:order-last">
                <Button variant="outline" size="sm" onClick={onGrant}>
                    <Send /> <span className="hidden @md:inline">{t("groups.grant.add")}</span>
                </Button>
                <GroupMenu name={group.name} onEdit={onEdit} onDelete={onDelete} />
            </div>
            {/* 標籤與說明：窄的時候在名稱下面，寬的時候是整列下面的一行（名稱欄太窄放不下）。
                Labels and description: under the name when narrow, a full-width line under the row when wide (the name column is too narrow). */}
            {(group.description || group.labels.length > 0) && (
                <div className="col-span-2 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 pl-6 @4xl:order-last @4xl:col-span-full">
                    <TunnelLabels labels={group.labels} />
                    {group.description && (
                        <p className="line-clamp-2 min-w-[min(100%,16rem)] flex-1 text-xs text-muted-foreground" title={group.description}>{group.description.replace(/\s+/g, " ")}</p>
                    )}
                </div>
            )}
            <p className="col-span-2 min-w-0 truncate text-xs text-muted-foreground @4xl:col-span-1" title={names.join(", ")}>
                <KeyRound size={12} className="mr-1 inline align-[-0.125rem]" aria-hidden />
                {members.length === 0 ? t("groups.key.noKeys") : names.slice(0, 3).join(", ")}
                {members.length > 3 && ` ${t("groups.key.moreKeys", { count: members.length - 3 })}`}
            </p>
            <div className="col-span-2 flex min-w-0 flex-wrap items-center gap-1.5 @4xl:col-span-1">
                {group.grants.length === 0 ? (
                    <span className="text-xs text-muted-foreground">{t("groups.key.nowhere")}</span>
                ) : (
                    <>
                        {grants.map((g) => {
                            const target = g.tunnel_group?.name ?? g.tunnel?.name ?? "";
                            return (
                                <span key={g.id} className="inline-flex min-w-0 max-w-full items-center gap-1.5 rounded-md bg-surface py-0.5 pl-2 pr-0.5 ring-1 ring-inset ring-border">
                                    <GrantTarget grant={g} tunnelGroups={tunnelGroups} />
                                    {g.accounts !== null && <GrantAccounts accounts={g.accounts} />}
                                    <Button
                                        variant="ghost"
                                        size="icon-xs"
                                        className="shrink-0 text-muted-foreground hover:text-destructive"
                                        onClick={() => onRevoke(g)}
                                        aria-label={t("groups.grant.remove", { group: group.name, target })}
                                        title={t("groups.grant.remove", { group: group.name, target })}
                                    >
                                        <X />
                                    </Button>
                                </span>
                            );
                        })}
                        {grants.length < group.grants.length && (
                            <Button variant="ghost" size="xs" className="text-primary hover:text-primary" onClick={() => setAllGrants(true)}>
                                {t("groups.key.moreGrants", { count: group.grants.length - grants.length })}
                            </Button>
                        )}
                    </>
                )}
            </div>
            <span className="col-span-2 text-xs text-muted-foreground @4xl:col-span-1">{t("groups.key.summary", { keys: members.length, devices: reached })}</span>
        </li>
    );
}

/** 還沒有群組時 info 圖用的例子。/ The example the info diagram shows before there is a group. */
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

export function KeyGroupsSection({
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
    const [granting, setGranting] = useState<KeyGroup | null>(null);
    const [deleting, setDeleting] = useState<KeyGroup | null>(null);
    const [info, setInfo] = useState(false);
    // 卡片 / 清單跟著帳號（偏好設定也能改）。/ Card / list follows the account (also in Preferences).
    const [view, setView] = useViewMode("key_groups");
    const revoke = async (g: KeyGroup, gr: KeyGroupGrant) => {
        const target = gr.tunnel_group?.name ?? gr.tunnel?.name ?? "";
        if ((await api.revoke(g.id, gr.id)).ok) showSuccess(t("groups.grant.removed", { group: g.name, target }));
    };

    const save = async (name: string, meta: GroupMeta, ids: number[]): Promise<string | null> => {
        const g = editor?.group;
        if (!g) {
            const r = await api.create(name, ids, meta);
            return r.ok ? null : (r.nameError ?? "");
        }
        const patch = groupPatch(g, name, meta);
        if (patch) {
            const r = await api.update(g.id, patch);
            if (!r.ok) return r.nameError ?? "";
        }
        const same = ids.length === g.key_ids.length && ids.every((id) => g.key_ids.includes(id));
        if (!same && !(await api.setKeys(g.id, ids)).ok) return "";
        return null;
    };
    const saveOrReload = async (name: string, meta: GroupMeta, ids: number[]): Promise<string | null> => {
        const err = await save(name, meta, ids);
        if (err !== null) onRefused?.();
        return err;
    };

    const deletingReach = deleting ? keyGroupReach(deleting, tunnelGroups).length : 0;

    return (
        <section aria-label={t("groups.key.title")}>
            {/* 標題由金鑰區的分頁標出，這裡只放說明與動作。/ The sub-page tab names it; only the description and actions here. */}
            <div className="mb-3 flex flex-wrap items-start justify-between gap-3">
                <p className="max-w-3xl text-sm text-muted-foreground">{t("groups.key.description")}</p>
                <div className="flex min-w-0 flex-wrap items-center gap-2">
                    {api.groups.length > 0 && <ViewToggle value={view} onChange={setView} />}
                    <Button variant="outline" onClick={() => setInfo(true)}>
                        <Info /> {t("groups.key.howAria")}
                    </Button>
                    <Button variant="outline" onClick={() => setEditor({ group: null })}>
                        <Plus /> {t("groups.new")}
                    </Button>
                </div>
            </div>
            {api.loaded && api.groups.length === 0 ? (
                <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-input bg-card px-6 py-8 text-center">
                    <Layers size={28} className="text-muted-foreground/60" aria-hidden />
                    <p className="max-w-md text-sm text-muted-foreground">{t("groups.key.empty")}</p>
                    <Button size="sm" variant="outline" onClick={() => setInfo(true)}>
                        <CircleHelp /> {t("groups.key.howAria")}
                    </Button>
                </div>
            ) : view === "list" ? (
                <div
                    className="@container overflow-hidden rounded-xl border border-border bg-card shadow-card"
                    style={{ "--kg-cols": "minmax(0,1fr) minmax(0,1.4fr) minmax(0,1.8fr) minmax(0,0.9fr) auto" } as React.CSSProperties}
                >
                    {/* 欄位標題只在寬的時候。/ Column titles only when wide. */}
                    <div className="hidden grid-cols-(--kg-cols) gap-x-3 border-b border-border bg-surface px-4 py-2 text-xs text-muted-foreground @4xl:grid" aria-hidden>
                        <span className="pl-6">{t("groups.name")}</span>
                        <span>{t("groups.key.keys")}</span>
                        <span>{t("groups.key.goesTo")}</span>
                        <span>{t("groups.list.reach")}</span>
                        <span />
                    </div>
                    <ul data-refresh-list className="divide-y divide-border/70">
                        {api.groups.map((g) => (
                            <KeyGroupRow
                                key={g.id}
                                group={g}
                                keys={keys}
                                tunnelGroups={tunnelGroups}
                                devices={devices}
                                onEdit={() => setEditor({ group: g })}
                                onDelete={() => setDeleting(g)}
                                onGrant={() => setGranting(g)}
                                onRevoke={(gr) => void revoke(g, gr)}
                            />
                        ))}
                    </ul>
                </div>
            ) : (
                <div data-refresh-list className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
                    {api.groups.map((g) => (
                        <KeyGroupCard
                            key={g.id}
                            group={g}
                            keys={keys}
                            tunnelGroups={tunnelGroups}
                            devices={devices}
                            onEdit={() => setEditor({ group: g })}
                            onDelete={() => setDeleting(g)}
                            onGrant={() => setGranting(g)}
                            onRevoke={(gr) => void revoke(g, gr)}
                        />
                    ))}
                </div>
            )}

            {editor && <KeyGroupEditor group={editor.group} groups={api.groups} keys={keys} onClose={() => setEditor(null)} onSubmit={saveOrReload} />}
            {granting && (
                <KeyGroupGrantDialog
                    group={api.groups.find((g) => g.id === granting.id) ?? granting}
                    keys={keys}
                    tunnelGroups={tunnelGroups}
                    devices={devices}
                    onClose={() => setGranting(null)}
                    onSubmit={async (target, accounts) => {
                        const r = await api.grant(granting.id, target, accounts);
                        if (r.ok) {
                            const name = "tunnel_group_id" in target ? tunnelGroups.find((g) => g.id === target.tunnel_group_id)?.name : devices.find((d) => d.tunnel_id === target.tunnel_id)?.host_friendly_name;
                            showSuccess(t("groups.grant.given", { group: granting.name, target: name ?? "" }));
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
        </section>
    );
}
