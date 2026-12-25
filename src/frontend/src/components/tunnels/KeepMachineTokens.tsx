"use client";

/**
 * 取消分享 / 降到 ADMIN 以下之前：列出這個人在這條通道建的通道 token，每一把可以勾「留著」。沒勾的跟著結束；
 * 留下的交給擁有者照顧（之後跟這個人無關）。
 * Before unsharing or dropping someone below ADMIN: the tunnel tokens they made on this tunnel, each with a "keep"
 * tick. Unticked ones end with their access; kept ones are looked after by the owner from then on.
 */
import React from "react";
import { KeyRound } from "lucide-react";
import { useI18n } from "@/lib/i18n";

export interface MachineTokenRef {
    id: number;
    name: string;
    prefix: string;
}

export function KeepMachineTokens({ username, tokens, keep, onToggle }: { username: string; tokens: MachineTokenRef[]; keep: number[]; onToggle: (id: number) => void }) {
    const { t } = useI18n();
    if (tokens.length === 0) return null;
    return (
        <div className="space-y-2 border-t border-border pt-3">
            <p className="text-sm text-foreground">{t("share.machineTokens.title", { username, count: tokens.length })}</p>
            <p className="text-xs leading-snug text-muted-foreground">{t("share.machineTokens.hint", { username })}</p>
            <ul className="space-y-1">
                {tokens.map((k) => (
                    <li key={k.id}>
                        <label className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-muted">
                            <input type="checkbox" className="accent-primary" checked={keep.includes(k.id)} onChange={() => onToggle(k.id)} />
                            <KeyRound size={14} className="shrink-0 text-muted-foreground" aria-hidden />
                            {/* 名字要完整：放不下時開頭那段換到下一行。/ The name stays whole: without room, the token's start goes to the next line. */}
                            <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                                {k.name} <code className="whitespace-nowrap text-xs text-muted-foreground">{k.prefix}…</code>
                            </span>
                            <span className="shrink-0 text-xs text-muted-foreground">{keep.includes(k.id) ? t("share.machineTokens.keep") : t("share.machineTokens.ends")}</span>
                        </label>
                    </li>
                ))}
            </ul>
        </div>
    );
}

/** 勾 / 取消勾一個 id。/ Toggle one id. */
export function toggleId(list: number[], id: number): number[] {
    return list.includes(id) ? list.filter((x) => x !== id) : [...list, id];
}
