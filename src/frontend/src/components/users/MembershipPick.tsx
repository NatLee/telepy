"use client";

/**
 * 新帳號一開始就在的角色（功能權限）與群組（通道分享）：已選的一列一個（可移除），下面打字加入。「新增使用者」與
 * 核准註冊共用（兩邊送的都是 `roles` / `groups` 的 id）。
 * The roles (feature permissions) and groups (tunnel sharing) a new account starts in: picked rows (removable) and a
 * type-ahead below. Shared by "New user" and approving a sign-up (both send `roles` / `groups` ids).
 */
import React from "react";
import { BadgeCheck, Server, Users, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { TypeAhead } from "@/components/groups/PeopleMembers";
import { searchChoices, type ChoiceItem, type MembershipKind } from "@/components/users/UserMemberships";
import { useI18n } from "@/lib/i18n";

const KIND_ICON = { role: BadgeCheck, group: Users } as const;

/** 角色 / 群組的狀態（UsersList 已經載入）。/ The roles / groups as UsersList loaded them. */
export interface MembershipChoices {
    roles: ChoiceItem[];
    groups: ChoiceItem[];
    /** 還在載入 / 載入失敗 / 好了。/ Loading, failed or ready. */
    state: "loading" | "failed" | "ready";
}

/** 一開始就在的角色或群組：已選的一列一個（可移除），下面打字加入。/ Roles or groups to start in: picked rows (removable) and a type-ahead. */
export function MembershipPick({
    kind,
    items,
    picked,
    onChange,
    hint,
    error,
}: {
    kind: MembershipKind;
    items: ChoiceItem[];
    picked: number[];
    onChange: (next: number[]) => void;
    hint: string;
    error?: string;
}) {
    const { t } = useI18n();
    const Icon = KIND_ICON[kind];
    const chosen = picked.map((id) => items.find((g) => g.id === id)).filter((g): g is ChoiceItem => !!g);
    const others = items.filter((g) => !picked.includes(g.id));
    const sub = (g: ChoiceItem) => (kind === "group" ? t("adminGroups.tunnelCount", { count: g.tunnels ?? 0 }) : t("access.memberCount", { count: g.members.length }));
    return (
        <div className="space-y-2">
            <div>
                <p className="text-sm text-foreground">{t(kind === "role" ? "createUser.roles.label" : "createUser.groups.label")}</p>
                <p className="text-xs leading-relaxed text-muted-foreground">{hint}</p>
            </div>
            {chosen.length > 0 && (
                <ul className="divide-y divide-border/70 rounded-md ring-1 ring-inset ring-border/80">
                    {chosen.map((g) => (
                        <li key={g.id} className="flex min-w-0 items-center gap-2 px-3 py-1.5 text-sm">
                            <Icon size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                            <span className="min-w-0 flex-1 truncate text-foreground">{g.name}</span>
                            {kind === "group" && (g.tunnels ?? 0) > 0 && (
                                <span className="inline-flex shrink-0 items-center gap-0.5 text-xs text-muted-foreground" title={sub(g)}>
                                    <Server size={12} aria-hidden />
                                    {g.tunnels}
                                </span>
                            )}
                            <Button
                                type="button"
                                variant="ghost"
                                size="icon-xs"
                                className="text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
                                onClick={() => onChange(picked.filter((id) => id !== g.id))}
                                aria-label={t("members.remove", { name: g.name })}
                                title={t("members.remove", { name: g.name })}
                            >
                                <X />
                            </Button>
                        </li>
                    ))}
                </ul>
            )}
            {items.length === 0 ? (
                <p className="text-sm text-muted-foreground">{t(kind === "role" ? "roles.none" : "adminGroups.none")}</p>
            ) : (
                others.length > 0 && (
                    <TypeAhead
                        showOnFocus
                        icon={<Icon />}
                        placeholder={t(kind === "role" ? "members.addToRole" : "members.addToGroup")}
                        emptyText={t("access.noMatch")}
                        onPick={(id) => onChange([...picked, id])}
                        search={(q) =>
                            searchChoices(others, q)
                                .slice(0, 8)
                                .map((g) => ({ id: g.id, label: g.name, sub: sub(g), icon: <Icon size={14} className="shrink-0 text-muted-foreground" aria-hidden /> }))
                        }
                    />
                )
            )}
            {error && (
                <p className="text-xs leading-relaxed text-destructive" role="alert">
                    {error}
                </p>
            )}
        </div>
    );
}

/**
 * 新帳號一開始的權限：管理員開關 + 角色與群組（載入中 / 載入失敗也照顧到）。「新增使用者」與「核准」共用。
 * Where a new account starts: the administrator switch plus roles and groups (loading / failed handled). Shared by
 * "New user" and "Approve".
 */
export function StartingAccess({
    choices,
    isSuperuser,
    onSuperuser,
    roles,
    onRoles,
    groups,
    onGroups,
    errors,
}: {
    choices: MembershipChoices;
    isSuperuser: boolean;
    onSuperuser: (on: boolean) => void;
    roles: number[];
    onRoles: (next: number[]) => void;
    groups: number[];
    onGroups: (next: number[]) => void;
    errors?: { roles?: string; groups?: string };
}) {
    const { t } = useI18n();
    return (
        <>
            <div>
                <Switch size="sm" checked={isSuperuser} onCheckedChange={onSuperuser}>
                    <span className="text-sm text-foreground">{t("createUser.admin.label")}</span>
                </Switch>
                <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("settings.userSuperuserDescription")}</p>
            </div>

            <div className="space-y-4 border-t border-border/70 pt-5">
                <p className="flex items-baseline justify-between gap-2 text-sm text-foreground">
                    {t("createUser.membership.title")}
                    <span className="text-xs text-muted-foreground">{t("createUser.optional")}</span>
                </p>
                {choices.state === "loading" ? (
                    <p className="text-sm text-muted-foreground">{t("access.loading")}</p>
                ) : choices.state === "failed" ? (
                    <p className="text-sm text-muted-foreground">{t("access.loadFailed")}</p>
                ) : (
                    <>
                        <MembershipPick
                            kind="role"
                            items={choices.roles}
                            picked={roles}
                            onChange={onRoles}
                            hint={isSuperuser ? t("members.rolesAdminNote") : t("createUser.roles.hint")}
                            error={errors?.roles}
                        />
                        <MembershipPick kind="group" items={choices.groups} picked={groups} onChange={onGroups} hint={t("createUser.groups.hint")} error={errors?.groups} />
                    </>
                )}
            </div>
        </>
    );
}
